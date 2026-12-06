# A Workspace and its runtimes, plan 2: several runtimes in a Workspace, one shown at a time

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One Workspace can use this computer and other machines: a runtime is added to a Workspace and removed from it on the Workspaces page, the root opens a Workspace at one of its runtimes, and a Runtime selector under the Workspace selector switches the runtime the shell shows, each runtime with its own daemon, limits, sign-ins and remembered values.

**Architecture:** `workspaces.rs` gains the list's two operations (add a runtime, remove one) with the design's rules, and a way to find a runtime again by its id, never by its place. `app_state.rs` keeps every key it does not know and holds, per runtime, the repository chosen last and the bottom pane's tool, with the runtime the shell showed last. The root (`AppRoot`) holds the open Workspace and the runtime shown: it builds the one shell for that runtime, and a switch of the shown runtime drops the shell and builds the next, as a switch of Workspaces does (so chat tabs close on it, in this plan only). The Workspaces page gives every runtime's row a menu (`Edit…`, `Remove…`, and the daemon's items the plan before this one built), a Workspace's menu `Add runtime…`, and one form group for a runtime that the New form and "Add a runtime to …" share. The card's runtime line becomes a menu button when the Workspace has two or more runtimes this version can use. Nothing of a daemon, the wire or the database changes.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (headless `#[gpui_kit::test]`); serde_json with `preserve_order`; uuid; tracing; `tools/test-support` (`ScriptedRemote`). No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-30-workspace-runtimes-design.md`: "The plans", item 2, and the decisions it names (D11 to D14, D20, D33 to D35, D51), with D2, D8 to D10, D23, D24, D28, D36, D45, D46, D50, "Partial states", "How it is tested", "Compatibility", "Left to the builder" and "Questions for the owner" (each with the decision taken meanwhile, which this plan builds). Read the design before any task: section 1's table is the vocabulary every text is held against. The plan before this one on the same files: `docs/superpowers/plans/2026-11-30-add-a-runtime-on-another-machine.md` (its Tasks 8 to 13, and "The plan after this one").

**Where it starts.** `main` after the branch `feat/remote-runtimes` ("add a runtime on another machine", all thirteen tasks) has merged. Names below are those of that merged tree; no line number is given. Task 1's first step checks what this plan assumes of it ("Decisions made while planning", 1).

## Global Constraints

### Words and the repository

- The product is SmithAgents; its older name is never used. The grouping is a **Workspace**, never a "Space"; Cargo's is a "Cargo workspace". A Workspace is made in this app, where the app is installed, and has one or more runtimes; it never "runs on", "is on", "is at" or "moves to" a machine, is never "local", "remote" or "SSH", and has no daemon, token or machine of its own: say it of its runtime.
- A **runtime** is a destination where a daemon runs and manages its agents: this computer, or another machine reached over SSH. The word is "runtime"; a **daemon** is never called a runtime and is named through its runtime ("the daemon on build box"). "Destination" is never a label for a runtime: "SSH destination" stays one field's name.
- One Workspace is shown at a time, and in this plan **one of its runtimes at a time**: the shell is connected to the runtime shown and to no other.
- Limits, sign-ins, secrets, queues, repositories and the machine's readings are each runtime's own. Nothing of two runtimes is ever added up or shared, in a view model or anywhere else.
- Every text a person reads is quoted from "Names and texts" below (the design's words; "planner" marks one this plan composed). An implementer composes none. Each lives in one constant or one function of `crates/app/src/workspace_vm.rs` unless the table names another file.
- Two vocabulary tests (`crates/app/tests/vocabulary.rs` and the daemon's) read `crates/app/src`, `crates/client/src`, `crates/host-desktop/src`, `crates/server/src`, `crates/core/src` and `docs/*.md`. Every comment, doc, test name and guide line a task writes passes them; test files too, which they do not read and reviewers check by eye. If the app's test fires on a `|` of a Rust closure (a known false hit), the task that meets it makes `|` a space only in `.md` files there, and says so in its report.
- The repository is public: no personal names, emails, tokens, home-directory paths, real host names or private repository names in code, tests, fixtures, comments or docs. Made-up values that look made up: "Main", "Studio", "Lab", "Laptop", "build box", "gpu box", `dev@build.example`, `dev@gpu.example`, `~/.smithagents`, `/path/to/...`.

### Files a person keeps

- `<app home>/app-workspaces.json` and each Workspace's `app-state.json` are real data on the owner's disk, and the owner also runs older builds. **Neither is ever lost or set aside by this version or an older one.** Launching writes nothing to either. Opening a Workspace, without a choice in the Runtime selector, writes nothing to `app-state.json`.
- The list is always written with `version` 1; every entry has a `runtime` object with a `kind` in text; the entry `local` has `runtime.kind` `local`; every key the app does not know is written back with its value, in its place. `more_runtimes` is left out when a Workspace has one runtime; `id` inside `runtime` is written only when it is not the Workspace's id; `name` is left out when a runtime has none, `connect` when it is true. A list in which no runtime was added, named or removed is written exactly as an older app writes it.
- A runtime id is a UUID in lower case with hyphens, unique across the whole file; a first runtime that carries none has its Workspace's id. **Every Workspace's id is kept for the first runtime that had it: a runtime that is added, or that takes the first place when the first is removed, has a UUID of its own.** The id keys the app's own state for that runtime; it is never a folder's name and never sent to a daemon.
- A runtime this version cannot use (`RuntimeEntry::Kept`) is kept exactly as read and written back so, never connected, never edited, never handed to `ssh`; `Remove…` is the one thing its menu offers. **An item that is not a JSON object, or has no `kind` in text, or took no id, never takes the first place**: an older app would set the whole file aside for it, so the remove that would put it there is refused.
- The built-in Workspace (`local`) always exists and is never removed; its first runtime is always this computer, of id `local`, never removed and never out of the first place.
- The older app's reader and writer are frozen in `crates/app/tests/older_app/` and **never edited**. A task that changes what the list's writer can produce adds its cases to `crates/app/tests/workspaces_older_app.rs`.
- `app-state.json`: the top-level `last_repo_id` and `bottom_tool` are the values of the runtime whose id is its Workspace's id, read and written there and nowhere else; every other runtime's are in `runtimes`, an object keyed by runtime id; `shown_runtime` is the id of the runtime the shell showed last (a later version may write `"all"`, which this one reads as no choice). The store writes back every key it does not know. An older app that saves the file drops `shown_runtime` and `runtimes` and nothing else: that loss is the design's, and nothing this version does may add to it.
- Nothing in either file is a secret: no token, fingerprint, password or key.

### What adding and removing do

- **Removing a runtime, or a Workspace, takes it out of this app's list and does nothing else.** No daemon is stopped, no file or folder is deleted or moved, here or on another machine, no `ssh` runs. The question says what keeps running. Cancel is the default and Enter is Cancel.
- Adding a runtime never disturbs the others and is allowed on the open Workspace. The shell stays connected to the runtime it shows.
- **At most one runtime on this computer per Workspace**; another machine once per SSH destination and SSH port as typed; one machine, SSH port and folder as typed once in the whole list (a daemon belongs to one Workspace); at most 16 runtimes in a Workspace (a limit on adding: a file that holds more is read whole). Each refusal has the design's sentence.
- Nothing is changed on another machine before a person has said yes to a question that names what will be changed and where: "Add runtime" for another machine saves the runtime and then asks the Install question the plan before this one built; its Cancel leaves the runtime listed.
- From the start of a run on a machine until it has ended, no link of this app starts or reaches the daemon of that machine and folder (that plan's S1). In this plan: the link held off is the one of the runtime the shell **shows**; a Workspace any of whose usable runtimes may reach that daemon (`SshRuntime::may_be_the_same_daemon`) is not opened meanwhile; and the Runtime selector does not switch to such a runtime meanwhile.
- `connect` is read and written back as it is and nothing acts on it (the third plan's): every runtime this version can use counts as active.

### A runtime is found by its id

- After this plan nothing finds a runtime by its place in a list where a removal could shift it: the page's rows, their element ids, the forms, the questions and the root's operations carry the runtime's id (`RuntimeRef::Id`). A kept runtime that took no id is found by its place **and** what it holds, checked again at the moment it is acted on (`RuntimeRef::Place`), so a place another runtime has since taken is never acted on.
- No element id is reused by another runtime after a removal: ids carry the row's `key` (the runtime's id, or for a kept runtime without one a key made from what it holds).
- A kept runtime's shown name stays the design's: its own `name` when that is a text, else "Runtime N" by its place at the moment it is shown.

### What the app logs

The app's log never holds a runtime's or a Workspace's name, a destination, a host, a folder, a value of either file, or anything the owner typed. It may hold ids (`workspace = %id`, `runtime = %id`), a kind, fixed words and an `io::ErrorKind`. `Runtime`, `RuntimeEntry`, `RuntimeRef`, `Workspace` and `PageEvent` print ids and kinds only; no task derives a `Debug` that prints more on a type of the model or an event that holds a name, and none logs `CheckTarget`, `SshRuntime`, a `WorkspaceList` or a form's values. **View models are exempt** (`CardVm`, `WorkspaceRowVm`, `RuntimeRowVm`, `SelectorVm`, `SelectorRowVm` and the like derive `Debug` and hold shown names): tests compare them and nothing logs them, and Task 9's test is the guard. It holds all of this over an add, a switch and a remove, at TRACE.

### Tests

- Headless app tests (`#[gpui_kit::test]`) and pure view-model tests. No test launches the app, captures the screen, lists windows or opens a native dialog; none runs a real `ssh`, `gh`, `claude`, `agy`, `codex`, `mise` or `node`, or uses the network; another machine is a `ScriptedRemote` (`common::root::scripted_remote`) or `common::root::no_remote`. No test opens the real app home: every app home is a `tempfile` folder. No implementer runs one of those programs by hand either, also not with `--version`.
- Where a test's body below is given as comments, each sentence of it is an assertion to write: the test is built with every one, and a reviewer rejects a test that stops at its comment.
- A task that gives a row a menu it did not have, or an item a menu did not have, turns the tests that asserted its absence around (`!drawn(..)` becomes `drawn(..)`, a menu's expected lines gain the item). That is a change of what is expected, said in the report with the files; it is not a loosening.
- A test whose runner or link thread hands it results calls `allow_link_threads(cx)` and waits with `common::page::until`, never with a bare sleep.
- A task that changes a sentence or a signature many tests use changes every such test in the same commit, lists those files in its report, and loosens none: an `assert_eq!` stays an `assert_eq!`, and no assertion is dropped.
- Tests give a Workspace and its runtimes different names ("Studio", "Laptop", "build box"), so a wrong name fails.

### Names and texts

Exact. `<runtime>` is a runtime's shown name (`runtime_shown_name`, or `kept_shown_name`), `<Workspace>` a Workspace's name as shown (`shown_name_or_id`), `<destination>` and `<folder>` an SSH runtime's values as typed.

| Where | Text | Source |
|---|---|---|
| the page's sentence (`PAGE_INTRO`) | `A Workspace groups repositories, agents, queues and routines in this app. Its agents run on its runtimes: this computer, and other machines you add.` | D3 |
| New form, the runtime group's caption and the line under it | `First runtime` / `You can add more runtimes later.` | D3 |
| a Workspace menu's item, and the Runtime selector's | `Add runtime…` | D45, D23 |
| the Add form's title and its button | `Add a runtime to <Workspace>` / `Add runtime` | D33 |
| the Runtime selector's last item | `Runtimes…` | D23 |
| a runtime menu's item | `Remove…` (`REMOVE_LABEL`, as built) | D45 |
| the question before a runtime is removed | `Remove <runtime> from <Workspace>?`; buttons `Remove` and `Cancel` | D35 |
| its text, this computer | `Its folder, <folder on this computer>, stays on disk with its intents and chats. Work it has queued keeps running until it is done. Adding This computer to this Workspace again uses that folder again.` | D35 |
| its text, another machine | `The daemon and everything in <folder> on <destination> stay as they are. The daemon keeps running there until you stop it. Adding that machine and folder again brings its agents and intents back.` | D35 |
| its text, a runtime this version cannot use | `Nothing on disk is deleted.` (`NEWER_REMOVE_TEXT`, as built) | D35 |
| after its text, when the runtime is the only one of its Workspace this version can use | ` <Workspace> then has no runtime this version of SmithAgents can open.` | coordinator's ruling (F14); the words planner |
| the root's own refusal of the built-in Workspace's first runtime (a guard of `AppRoot::remove_runtime`: no menu offers that remove, so a person reads it only if a caller asks) | `The built-in Workspace's first runtime is this computer and cannot be removed.` | planner |
| over a disabled `Remove…`: a Workspace's last runtime | `A Workspace has at least one runtime. Add another runtime first, or remove the Workspace.` | D35 |
| over a disabled `Remove…`, and over the disabled SSH fields of `Edit…`: the runtime the shell shows | `Show another runtime of this Workspace first, or open another Workspace.` | D46 |
| over a disabled `Remove…`: the next runtime cannot take the first place | `The next runtime of this Workspace cannot take the first place in this version of SmithAgents. Remove that one first.` | planner |
| over a disabled `Remove…` while an operation runs | `Wait for the steps under way to end.` (`ONE_OPERATION_TEXT`, as built) | as built |
| over a disabled `Add runtime…` | `A Workspace has at most 16 runtimes.` | D14 |
| under the disabled `This computer` of the Add form | `This computer is already a runtime of this Workspace.` | D12 |
| under SSH destination | `<destination> is already a runtime of this Workspace.` | D12 |
| under the folder | `<folder> on <destination> is already the runtime <runtime> of <Workspace>. A daemon belongs to one Workspace: choose another folder on that machine.` | D11 |
| under Runtime name | `Another runtime of this Workspace is shown as <runtime>. Give this one another name.` (`runtime_name_taken`, as built) | D2 |
| a runtime this version cannot use, in the Runtime selector's menu (dimmed, not choosable) | `<runtime> · Needs a newer SmithAgents` / `<runtime> · This version of SmithAgents cannot read this runtime.` | D23; the joining planner |
| after a sentence that says "with Edit…" when the runtime is the one the shell shows (`EDIT_ON_OPEN_TEXT` in `check_vm.rs`, reworded) | ` To change its SSH fields, show another runtime of this Workspace first, or open another Workspace.` | D46; planner |
| the status bar, when a switch to a runtime is refused because steps hold its machine | `Wait for the steps under way to end.` (`ONE_OPERATION_TEXT`) | as built |

Unchanged, among others: "Open another Workspace first." (a Workspace's `Remove…` on the open Workspace), "This Workspace is built in and cannot be removed.", "Needs a newer SmithAgents", "This version of SmithAgents cannot read this runtime.", the Workspace's Remove question (one line per runtime when there are several, D36, as built), every sentence of `remote_failure_text`, the questions and steps of the plan before this one. Gone: "Not used: this version of SmithAgents uses a Workspace's first runtime only." (`NOT_USED_TEXT`).

### Files other builds change

`crates/app/src/app_root.rs`, `app_root/runs.rs`, `views/workspaces/*`, `workspaces.rs`, `workspace_vm.rs`, `shell.rs` and `shell_state.rs` were just changed by the plan before this one, and other branches change `shell.rs`, `shell_state.rs` and `view_models.rs`. Keep every edit there to what the task names; never reorder, rename or reformat what a task does not change; new members go at the end of what they extend. Where a task changes a function the plan before this one built, the task says what it adds; everything else of that function is kept, with the tests that hold it.

### Hard rules, the full check and commits

- Work only in the worktree and on the branch the coordinator gives. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or `git stash` in any form. Never install anything (no `brew`, no Xcode, no global `rustup update`). The owner's app and its daemon run on this computer: never launch, quit or signal the app or a process you did not start, and never read or write the real `~/.smithagents`. `unsafe` is forbidden. Plain English in comments, docs and messages, in the voice of the surrounding code.
- No migration and no `smithagents_core::PROTOCOL` change: `crates/server` and `crates/core` are not touched. A task that finds one is needed stops and says so.
- The last step of every task, from the worktree's root, in the foreground with the longest timeout you have: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. If it prints `GATE BUSY` (exit 75), run the very same command again, as often as it says so; never look for another check with `pgrep` and never wait by other means. Judge it by `cargo test exit 0`, the clippy, fmt and themegen exits of 0, and no test `smithagentsd` left; never by pass counts. No test is known to be flaky on this base: a failing test is real until shown otherwise. Three unclean runs in a row: stop and report BLOCKED.
- One commit per task, in the style of `git log` (`feat(app): …`, `fix(app): …`, `docs: …`), with a body that says what changed and why and lists the test files whose expectations changed, ending with your session's co-author trailer. The committed tree is the checked tree.

## Review Focus

1. **The first runtime of a Workspace is removed.** The next takes the first place in the file, with its own id written inside `runtime`; an item an older app would set the file aside for never gets there (the remove is refused, with its sentence); the older app reads the result and loses nothing when it saves; and the runtime now first is **not** given the repository and the tool remembered at the top of `app-state.json`. Pinned in Task 1 (`removing_the_first_runtime_puts_the_next_in_its_place_with_its_own_id`, `an_item_an_older_app_would_set_the_file_aside_for_never_takes_the_first_place`, `a_runtime_that_would_stop_being_usable_in_the_first_place_stays_where_it_is`, `an_older_app_reads_a_list_whose_runtimes_were_added_and_removed`) and Task 2 (`the_runtime_that_takes_the_first_place_inherits_nothing`).
2. **A row acted on after the list changed under it**: a question or a form open on one runtime while another is removed, a kept runtime without an id whose place another has taken. Nothing but the runtime the person saw is removed or edited; a stale place never panics and never acts. Pinned in Task 1 (`a_kept_runtime_is_found_by_its_place_only_while_it_still_holds_what_it_held`) and Task 6 (`a_remove_confirmed_after_the_list_changed_removes_only_what_was_asked`).
3. **A switch of the shown runtime, or an Open, during steps that hold a machine** (the plan before this one's S1): the link of the runtime shown is held off when it may reach the same daemon; the selector does not switch to such a runtime; a held link's Workspace is opened again only when the same Workspace and the same runtime are still shown. Pinned in Task 4 (`a_switch_to_a_runtime_that_steps_hold_is_refused`, `a_run_on_a_runtime_that_is_not_shown_holds_nothing_and_reopens_nothing`).
4. **Two runtimes that read alike** (one default name on two SSH ports, names that differ by a hidden character, a hand edit): "Add runtime" is refused under the name until the new one is named; an Edit that leaves the runtime's shown name as it was is saved, also when it only changes a port. Pinned in Task 5 (`an_edit_that_leaves_a_shared_name_as_it_was_is_saved`) and Task 7 (`a_second_runtime_with_the_same_default_name_must_be_named`).
5. **An older build opened between two runs of this one.** It keeps every runtime of the list, also after its own rename, edit and save; it drops `shown_runtime` and `runtimes` from `app-state.json` and nothing else; this version then opens the Workspace at its first usable runtime, writes nothing at launch, and a remembered runtime that is gone, not usable any more, or `"all"` falls back the same way. Pinned in Task 2 (`an_older_apps_save_loses_the_shown_runtime_and_nothing_else`) and Task 3 (`a_remembered_runtime_that_is_gone_falls_back_to_the_first_usable_and_writes_nothing`).

---

### Task 1: The list adds and removes a runtime, by the design's rules

Tests: pure (`crates/app/tests/workspace_runtimes.rs`, `crates/app/tests/workspaces_older_app.rs`). Nothing on screen changes in this task.

**Files:**
- Modify: `crates/app/src/workspaces.rs` (the operations, `RuntimeRef`, the refusals, `Workspace`'s accessors and its `Debug`; the module's doc: "This version uses the first only" goes, and it says what an added and a removed runtime write)
- Test: `crates/app/tests/workspace_runtimes.rs`, `crates/app/tests/workspaces_older_app.rs`

**Interfaces:**
- Consumes (as built, unchanged): `Workspace`, `RuntimeEntry`, `Runtime`, `RuntimeId`, `Place`, `SshRuntime::same_place_and_folder`, `WorkspaceList`, its private `Unknown` and `Layout`, `list_file`, `runtime_value`, `filled`.
- Produces (`crates/app/src/workspaces.rs`):
  ```rust
  /// The most runtimes a Workspace is given: a limit on adding. A file that holds more is read whole.
  pub const MAX_RUNTIMES: usize = 16;

  /// How a runtime is found again in its Workspace, whatever was added or removed meanwhile.
  #[derive(Clone, PartialEq, Eq)]
  pub enum RuntimeRef {
      /// By its id: every usable runtime, and a kept one that took an id.
      Id(RuntimeId),
      /// A kept runtime that took no id: its place among its Workspace's runtimes (from 0) and
      /// what it holds, written out (`serde_json::to_string` of its value). It is found only
      /// while the item at that place is still a kept one without an id that holds exactly that.
      Place { index: usize, raw: String },
  }
  /// `Id(<id>)`, or exactly `Place { index: <n> }` (`debug_struct(..).finish()`, not
  /// `finish_non_exhaustive`): never what the item holds.
  impl fmt::Debug for RuntimeRef;

  impl RuntimeEntry {
      /// How this entry, at `index` of its Workspace, is found again.
      pub fn reference(&self, index: usize) -> RuntimeRef;
  }

  impl Workspace {
      /// Its runtimes this version can use, in order.
      pub fn usable(&self) -> impl Iterator<Item = &Runtime>;
      /// The first of them; `None`: the Workspace is listed and never opened.
      pub fn first_usable(&self) -> Option<&Runtime>;
      /// Its usable runtime of id `id`.
      pub fn find(&self, id: &RuntimeId) -> Option<&Runtime>;
      /// Where `runtime` stands now; `None` when it is no longer there (see `RuntimeRef`).
      pub fn position(&self, runtime: &RuntimeRef) -> Option<usize>;
  }
  /// Its id and its runtimes as their own `Debug` says them, never its name.
  impl fmt::Debug for Workspace;      // replaces the derive

  /// Why a runtime's place is refused.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum PlaceRefused {
      /// The Workspace has `MAX_RUNTIMES` runtimes or more (usable or kept).
      TooMany,
      /// The Workspace has a usable runtime on this computer.
      ThisComputerTaken,
      /// A usable runtime of the Workspace has the same destination and SSH port, as typed.
      MachineTaken,
      /// A usable runtime anywhere in the list has the same destination, SSH port and folder,
      /// as typed (`SshRuntime::same_place_and_folder`): that runtime and its Workspace.
      DaemonTaken { workspace: WorkspaceId, runtime: RuntimeId },
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum AddRefused { NotListed, Place(PlaceRefused) }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum RemoveRefused {
      /// The Workspace, or the runtime in it, is no longer listed.
      NotListed,
      /// The built-in Workspace's first runtime.
      BuiltInFirst,
      /// The Workspace's only runtime.
      Last,
      /// It is the first, and the next one cannot take the first place.
      NextCannotStandFirst,
  }

  impl WorkspaceList {
      /// Why a runtime at `place` cannot be put in Workspace `workspace` (`None`: in a new
      /// Workspace), or why the usable runtime `except` of it cannot be given `place` by an edit.
      /// Checked in this order: `TooMany` (only when adding to a listed Workspace),
      /// `ThisComputerTaken`, `MachineTaken`, `DaemonTaken`. `except` itself is never compared
      /// with, and an edit that leaves `except`'s destination and SSH port as they are is never
      /// `MachineTaken`, one that also leaves its folder never `DaemonTaken`: what the list
      /// already holds is not refused again. Kept runtimes are never compared with.
      pub fn place_refused(&self, workspace: Option<&WorkspaceId>, except: Option<&RuntimeId>,
                           place: &Place) -> Option<PlaceRefused>;
      /// Appends to Workspace `workspace` a runtime at `place` named `name`, connected, with a new
      /// id (a UUID that is no Workspace's id and no runtime's of the list), and answers that id.
      /// Refused, nothing changed: `place_refused(Some(workspace), None, &place)`.
      pub fn add_runtime(&mut self, workspace: &WorkspaceId, name: Option<String>, place: Place)
                         -> Result<RuntimeId, AddRefused>;
      /// Takes `runtime` out of Workspace `workspace`, from the list only. When it was the
      /// first, the next takes the first place. What the file held of it that this version
      /// does not know goes with it.
      pub fn remove_runtime(&mut self, workspace: &WorkspaceId, runtime: &RuntimeRef)
                            -> Result<(), RemoveRefused>;
      /// Whether `remove_runtime` would refuse, without changing anything.
      pub fn remove_refused(&self, workspace: &WorkspaceId, runtime: &RuntimeRef)
                            -> Option<RemoveRefused>;
  }
  ```
- **What may take the first place** (the design's "Left to the builder"; D8, D50's rule 1): a usable runtime; or a kept one that took an id and whose value is an object with a `kind` in text. Anything else (not an object, no `kind` in text, no id taken, which includes an item whose `id` is absent, `null` or a Workspace's id) would be read differently as `runtime` than it was as an item, or would make an older app set the file aside: `NextCannotStandFirst`. **And no usable runtime may while the Workspace's name is blank** (`name.trim().is_empty()`, a name edited by hand; such a Workspace's first runtime is never this computer, or the file would have been set aside): the file's own rules, here and in an older app, keep a first `ssh` runtime of such a Workspace as unreadable, and set the whole file aside for a first runtime on this computer. So a usable next runtime of either kind is `NextCannotStandFirst` there too; renaming the Workspace lifts it.
- **`more_runtimes` that was not a list** (the first plan's decision 3; seam 15): it is a key this version does not know until a runtime is added. `add_runtime` then makes that key this version's own in the entry's kept layout (its place kept, its old value dropped), so the writer writes the list at the same place, and a later remove down to one runtime takes the key out.
- `WorkspaceList::workspace`, `at_launch`, `set_last_opened` and `Workspace::runtime` stay as built in this task (Task 3 changes them).
- What keeps running: every test of `workspace_runtimes.rs`, `workspaces.rs` and `workspaces_older_app.rs` as it is; `todays_file_read_and_saved_with_nothing_changed_is_what_todays_app_writes` and `launching_writes_nothing_also_when_runtimes_carry_no_ids` pass unchanged.

- [ ] **Step 1: Check the base.** In the worktree, confirm by reading (no build): `SshRuntime::same_place_and_folder` and `SshRuntime::may_be_the_same_daemon` exist in `workspaces.rs`; `crates/app/src/app_root/runs.rs` has `AppRoot::run_steps`, `reopen`, `reconnect`, `ask_about`, `held_by_a_run`, `busy` and the private `reaches` and `open_reaches`; `views/workspaces/mod.rs` has `PageEvent::{Ask, Steps, TryAgain}` and `Busy { running, held, runs_elsewhere }`; `check_vm.rs` has `EDIT_ON_OPEN_TEXT` and `CheckTarget::Listed { workspace, runtime }`; `install_vm.rs` has `StepsContext { open, .. }` and `QuestionContext { holds_open, .. }`; `RuntimeMenuVm` has `edit`, `reason`, `daemon`. And of that plan's Tasks 9 to 11, which this plan edits around: the steps' "Connect" row and `ConnectState` (with how the row is ended when the shell it followed goes at a switch of Workspaces: note the function, Task 3 calls it), `PageEvent::{CancelCopy, ShowLog}`, `AppRoot::show_daemon_log`, and `Show daemon log` as the last of the daemon's items in a runtime's menu. A name that differs is used as the tree has it and said in the report; a thing that is missing stops the task (BLOCKED). (`may_be_the_same_daemon` came with that plan's Task 8: it is not in a tree cut before it.)

- [ ] **Step 2: Write the failing tests**
  ```rust
  // crates/app/tests/workspace_runtimes.rs (its helpers: file, load, saved, keys, local, studio, studio_with, ssh, A, B, R1, R2)
  fn build_example() -> SshRuntime { SshRuntime::new(Destination::parse("dev@build.example").unwrap()) }
  fn by_id(text: &str) -> RuntimeRef { RuntimeRef::Id(runtime_id(text)) }

  #[test]
  fn adding_a_runtime_appends_it_with_an_id_of_its_own_in_the_designs_shape() {
      let mut list = load(file(vec![local(), studio()]));
      let added = list.add_runtime(&id(A), Some("build box".into()), Place::Ssh(build_example())).unwrap();
      assert!(RuntimeId::parse(added.as_str()).is_some());
      assert_ne!(added.as_str(), A, "a Workspace's id is never given to an added runtime");
      let written = saved(&list);
      let studio = &written["workspaces"][1];
      assert_eq!(keys(studio), ["id", "name", "runtime", "more_runtimes"]);
      assert_eq!(studio["runtime"], json!({"kind": "local"}), "the first runtime is as it was");
      let item = &studio["more_runtimes"][0];
      assert_eq!(keys(item), ["id", "name", "kind", "destination", "port", "home", "data_path",
                              "https_port", "https_listen", "https_address"]);
      assert_eq!((&item["id"], &item["name"]), (&json!(added.as_str()), &json!("build box")));
      assert_eq!(written["workspaces"][0], local(), "every other entry is as it was");
      // The built-in Workspace is refused that same machine and folder (one daemon, in the whole list), and takes another:
      assert!(list.add_runtime(&WorkspaceId::local(), None, Place::Ssh(build_example())).is_err());
      let gpu = SshRuntime::new(Destination::parse("dev@gpu.example").unwrap());
      assert!(list.add_runtime(&WorkspaceId::local(), None, Place::Ssh(gpu)).is_ok());
      assert_eq!(saved(&list)["workspaces"][0]["runtime"], json!({"kind": "local"}), "its first runtime stays as it was");
  }

  #[test]
  fn the_rules_of_adding_each_have_their_refusal() {
      let other_port = SshRuntime { port: Some(2222), ..build_example() };
      let other_folder = SshRuntime { home: RemoteHome::parse("~/second").unwrap(), ..build_example() };
      let mut list = load(file(vec![local(), studio(), build_box()]));
      let refused = |list: &WorkspaceList, workspace: &str, place: Place| list.place_refused(Some(&id(workspace)), None, &place);
      assert_eq!(refused(&list, A, Place::ThisComputer), Some(PlaceRefused::ThisComputerTaken));
      assert_eq!(refused(&list, B, Place::ThisComputer), None, "build box has none on this computer");
      assert_eq!(refused(&list, B, Place::Ssh(other_folder.clone())), Some(PlaceRefused::MachineTaken),
                 "one machine is one runtime of a Workspace, whatever the folder");
      assert_eq!(refused(&list, B, Place::Ssh(other_port.clone())), None, "another SSH port is another machine as typed");
      assert_eq!(refused(&list, A, Place::Ssh(build_example())),
                 Some(PlaceRefused::DaemonTaken { workspace: id(B), runtime: RuntimeId::of_workspace(&id(B)) }));
      assert_eq!(refused(&list, A, Place::Ssh(other_folder)), None, "two Workspaces, one machine, two folders");
      assert_eq!(list.place_refused(None, None, &Place::Ssh(build_example())),
                 Some(PlaceRefused::DaemonTaken { workspace: id(B), runtime: RuntimeId::of_workspace(&id(B)) }),
                 "a new Workspace's first runtime too");
      // An edit of build box's own runtime that leaves its place, or changes only its HTTPS port, is not refused:
      let own = RuntimeId::of_workspace(&id(B));
      let edited = SshRuntime { https_port: 8443, ..build_example() };
      assert_eq!(list.place_refused(Some(&id(B)), Some(&own), &Place::Ssh(edited)), None);
      // Sixteen: fifteen more are added to Studio on dev@host-<n>.example; the next is TooMany, before any other rule.
      for n in 0..15 { /* add_runtime(&id(A), None, Place::Ssh(dev@host-<n>.example)).unwrap() */ }
      assert_eq!(refused(&list, A, Place::ThisComputer), Some(PlaceRefused::TooMany));
      assert_eq!(list.add_runtime(&id(A), None, Place::Ssh(other_port)), Err(AddRefused::Place(PlaceRefused::TooMany)));
      assert_eq!(list.add_runtime(&id(R1), None, Place::ThisComputer), Err(AddRefused::NotListed));
      // A file that holds seventeen is read whole: load(...) of it lists seventeen.
  }

  #[test]
  fn removing_a_runtime_takes_it_out_of_the_list_and_keeps_every_other_key() {
      let gpu = ssh(json!({"id": R1, "name": "gpu box", "zone": "west", "destination": "dev@gpu.example"}));
      let lab = ssh(json!({"id": R2, "destination": "dev@lab.example"}));
      let mut list = load(file(vec![local(), json!({"id": A, "pinned": true, "name": "Studio",
          "runtime": {"kind": "local", "nice": 1}, "more_runtimes": [gpu, lab.clone()]})]));
      assert_eq!(list.remove_runtime(&id(A), &by_id(R1)), Ok(()));
      let studio = &saved(&list)["workspaces"][1];
      assert_eq!(keys(studio), ["id", "pinned", "name", "runtime", "more_runtimes"]);
      assert_eq!(studio["more_runtimes"], json!([lab]));
      assert_eq!(list.remove_runtime(&id(A), &by_id(R1)), Err(RemoveRefused::NotListed), "it is gone");
      assert_eq!(list.remove_runtime(&id(A), &by_id(R2)), Ok(()));
      assert_eq!(keys(&saved(&list)["workspaces"][1]), ["id", "pinned", "name", "runtime"],
                 "one runtime: more_runtimes is left out");
      assert_eq!(list.remove_runtime(&id(A), &RuntimeRef::Id(RuntimeId::of_workspace(&id(A)))), Err(RemoveRefused::Last));
      assert_eq!(list.remove_refused(&id(A), &RuntimeRef::Id(RuntimeId::of_workspace(&id(A)))), Some(RemoveRefused::Last));
  }

  #[test]
  fn removing_the_first_runtime_puts_the_next_in_its_place_with_its_own_id() {
      let gpu = ssh(json!({"id": R1, "name": "gpu box", "zone": "west", "destination": "dev@gpu.example"}));
      let mut list = load(file(vec![local(), studio_with(vec![gpu])]));
      let first = RuntimeRef::Id(RuntimeId::of_workspace(&id(A)));
      assert_eq!(list.remove_runtime(&id(A), &first), Ok(()));
      let written = saved(&list);
      let studio = &written["workspaces"][1];
      assert_eq!(keys(studio), ["id", "name", "runtime"]);
      assert_eq!(studio["runtime"]["id"], R1, "its own id, written because it is not the Workspace's");
      assert_eq!((&studio["runtime"]["kind"], &studio["runtime"]["zone"]), (&json!("ssh"), &json!("west")));
      // Read again, it is the same runtime, and nothing has the Workspace's id any more:
      let again = load(written);
      assert_eq!(usable_ids(&again), usable_ids(&list));
      assert!(again.get(&id(A)).unwrap().find(&RuntimeId::of_workspace(&id(A))).is_none());
      // A runtime added afterwards never gets the Workspace's id either.
      // The built-in Workspace: its first runtime is never removed, its others are.
      let mut list = load(file(vec![json!({"id": "local", "name": "Main", "runtime": {"kind": "local"},
          "more_runtimes": [ssh(json!({"id": R2}))]})]));
      let built_in = RuntimeRef::Id(RuntimeId::of_workspace(&WorkspaceId::local()));
      assert_eq!(list.remove_runtime(&WorkspaceId::local(), &built_in), Err(RemoveRefused::BuiltInFirst));
      assert_eq!(list.remove_runtime(&WorkspaceId::local(), &by_id(R2)), Ok(()));
      assert_eq!(saved(&list)["workspaces"][0], json!({"id": "local", "name": "Main", "runtime": {"kind": "local"}}));
  }

  #[test]
  fn an_item_an_older_app_would_set_the_file_aside_for_never_takes_the_first_place() {
      // Each as the one item after Studio's first runtime: the remove of the first is refused, and the file is as it was.
      for next in [json!("not an object"), json!(7), json!({"id": R1, "zone": 1}) /* no kind */,
                   json!({"id": R1, "kind": 5}), ssh(json!({})) /* no id */, ssh(json!({"id": A})) /* its Workspace's id */,
                   ssh(json!({"id": "local"})), ssh(json!({"id": R1, "name": ["x"]})) /* took no id */] {
          let mut list = load(file(vec![local(), studio_with(vec![next.clone()])]));
          let before = saved(&list);
          let first = RuntimeRef::Id(RuntimeId::of_workspace(&id(A)));
          assert_eq!(list.remove_refused(&id(A), &first), Some(RemoveRefused::NextCannotStandFirst), "{next}");
          assert_eq!(list.remove_runtime(&id(A), &first), Err(RemoveRefused::NextCannotStandFirst), "{next}");
          assert_eq!(saved(&list), before, "{next}");
      }
      // A kept item that took an id and has a kind in text takes the first place, exactly as read:
      for next in [json!({"id": R1, "kind": "orbital", "zone": [1, 2]}), ssh(json!({"id": R1, "https_port": 0}))] {
          let mut list = load(file(vec![local(), studio_with(vec![next.clone()])]));
          assert_eq!(list.remove_runtime(&id(A), &RuntimeRef::Id(RuntimeId::of_workspace(&id(A)))), Ok(()), "{next}");
          let written = saved(&list);
          assert_eq!(written["workspaces"][1]["runtime"], next, "byte for byte");
          let again = load(written);
          assert_eq!(again.get(&id(A)).unwrap().runtimes(), list.get(&id(A)).unwrap().runtimes(), "read the same as `runtime`");
          assert!(again.workspace(&id(A)).is_none(), "listed, and never opened");
      }
  }

  #[test]
  fn a_runtime_that_would_stop_being_usable_in_the_first_place_stays_where_it_is() {
      // A Workspace whose name is blank in the file (a hand edit; its card shows its id). Its first runtime is of a kind
      // this version does not know (with this computer first and a blank name the file would have been set aside).
      for next in [ssh(json!({"id": R1})), json!({"id": R1, "kind": "local"})] {
          let blank = json!({"id": A, "name": " ", "runtime": {"kind": "orbital"}, "more_runtimes": [next.clone()]});
          let mut list = load(file(vec![local(), blank]));
          assert!(list.get(&id(A)).unwrap().find(&runtime_id(R1)).is_some(), "usable where it stands: {next}");
          let first = RuntimeRef::Id(RuntimeId::of_workspace(&id(A)));
          let before = saved(&list);
          assert_eq!(list.remove_runtime(&id(A), &first), Err(RemoveRefused::NextCannotStandFirst), "{next}");
          assert_eq!(saved(&list), before, "{next}");
          // Renamed, the same remove goes through, the file is read (never set aside), and the runtime is usable in the first place:
          assert!(list.rename(&id(A), "Studio".into()));
          assert_eq!(list.remove_runtime(&id(A), &first), Ok(()), "{next}");
          assert!(load(saved(&list)).get(&id(A)).unwrap().find(&runtime_id(R1)).is_some(), "{next}");
      }
      // In workspaces_older_app.rs (`a_blank_name_never_lets_a_remove_break_the_list_for_an_older_app`), the same files
      // through the frozen reader: `older_app::read` accepts what this version wrote after the refusal and after the
      // rename and the remove, sets nothing aside, and its own write of each is read back by this version with every runtime.
  }

  #[test]
  fn a_kept_runtime_is_found_by_its_place_only_while_it_still_holds_what_it_held() {
      let (no_id, other) = (ssh(json!({"destination": "dev@lab.example"})), ssh(json!({"destination": "dev@gpu.example"})));
      let mut list = load(file(vec![local(), studio_with(vec![ssh(json!({"id": R1})), no_id, other])]));
      let studio = list.get(&id(A)).unwrap().clone();
      let (at_2, at_3) = (studio.runtimes()[2].reference(2), studio.runtimes()[3].reference(3));
      assert!(matches!(at_2, RuntimeRef::Place { index: 2, .. }));
      assert_eq!(studio.runtimes()[1].reference(1), by_id(R1));
      assert_eq!(studio.position(&at_3), Some(3));
      assert_eq!(list.remove_runtime(&id(A), &by_id(R1)), Ok(()));
      // Every place shifted: neither is where it was, so neither is found, and nothing is removed.
      assert_eq!(list.get(&id(A)).unwrap().position(&at_2), None);
      assert_eq!(list.remove_runtime(&id(A), &at_3), Err(RemoveRefused::NotListed));
      assert_eq!(list.get(&id(A)).unwrap().runtimes().len(), 3);
      // As it stands now it is found and removed, and the other kept item is in the file as it was read.
      let now = list.get(&id(A)).unwrap().runtimes()[1].reference(1);
      assert_eq!(list.remove_runtime(&id(A), &now), Ok(()));
      assert_eq!(format!("{at_2:?}"), "Place { index: 2 }", "never what it holds");
  }

  #[test]
  fn adding_a_runtime_writes_its_list_over_a_more_runtimes_that_was_not_a_list() {
      for value in [json!([]), json!(null), json!({"a": 1}), json!("x")] {
          let entry = json!({"id": A, "name": "Studio", "more_runtimes": value, "runtime": {"kind": "local"}});
          let mut list = load(file(vec![local(), entry]));
          let added = list.add_runtime(&id(A), None, Place::Ssh(build_example())).unwrap();
          let studio = &saved(&list)["workspaces"][1];
          assert_eq!(keys(studio), ["id", "name", "more_runtimes", "runtime"], "at the same place: {value}");
          assert_eq!(studio["more_runtimes"].as_array().map(Vec::len), Some(1), "{value}");
          assert_eq!(studio["more_runtimes"][0]["id"], added.as_str(), "{value}");
          assert_eq!(list.remove_runtime(&id(A), &RuntimeRef::Id(added)), Ok(()));
          assert_eq!(keys(&saved(&list)["workspaces"][1]), ["id", "name", "runtime"], "the key is this version's now: {value}");
      }
  }

  #[test]
  fn a_workspace_prints_its_id_and_never_its_name() {
      let list = load(file(vec![local(), json!({"id": A, "name": "logged workspace name",
          "runtime": {"kind": "local", "name": "logged runtime name"}})]));
      let printed = format!("{:?}", list.get(&id(A)).unwrap());
      assert!(printed.contains(A) && !printed.contains("logged"), "{printed}");
  }

  // crates/app/tests/workspaces_older_app.rs
  #[test]
  fn an_older_app_reads_a_list_whose_runtimes_were_added_and_removed() {
      // From `today` of the first test: this version adds "gpu box" (dev@gpu.example) and "lab box" (dev@lab.example)
      // to Studio, saves; then removes Studio's first runtime, saves. After each save:
      //  - older_app::read accepts the file and its own write of it sets nothing aside when this version loads it;
      //  - the older app renames Studio and edits build box's first runtime (edited_ssh()), writes; this version then
      //    finds every runtime, name and id it had (runtimes_of equal but for that rename and that edit);
      //  - older_app_removes_studio(home, &list, case) holds.
      // Then a list with a kept item after the first ({"id": R3, "kind": "orbital"}) whose first is removed: the older
      // app lists Studio as a kind it does not know, keeps the entry whole, and its write is byte for byte this version's.
  }
  ```

- [ ] **Step 3: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_runtimes --test workspaces_older_app 2>&1 | tail -20` (they do not compile: `RuntimeRef`, `add_runtime`).

- [ ] **Step 4: Implement**, as under Interfaces. `add_runtime` draws a new id until it is no Workspace's id and no runtime's of the list. `remove_runtime` finds the place with `Workspace::position`, refuses in the order `NotListed`, `BuiltInFirst`, `Last`, `NextCannotStandFirst`, then removes the entry and its kept layout. The writer (`list_file`, `runtime_value`) is not changed: it already writes whatever stands first as `runtime`, with its id when that is not the Workspace's.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): the list of Workspaces adds a runtime and removes one`.

---

### Task 2: `app-state.json` keeps what it does not know, and each runtime's values

Tests: pure (`crates/app/tests/app_state.rs`). Nothing uses the new parts until Task 3: every shell still gets `AppStateStore::new(folder)`.

**Files:**
- Modify: `crates/app/src/app_state.rs` (the module's doc gains the design's shape and whose each value is)
- Test: `crates/app/tests/app_state.rs`

**Interfaces:**
- Consumes: `RuntimeId`, `WorkspaceId` (`crates/app/src/workspaces.rs`); `crate::atomic_file::write_private`.
- Produces (`crates/app/src/app_state.rs`; `AppState` and its four fields are unchanged):
  ```rust
  impl AppStateStore {
      /// As built: `last_repo_id` and `bottom_tool` are the two keys at the top of the file.
      pub fn new(home: &Path) -> Self;
      /// The store of the shell that shows `runtime` of Workspace `workspace`, whose folder is
      /// `home`. When the runtime's id is the Workspace's, it is `new(home)`: the two keys at the
      /// top are that runtime's (D51). For any other runtime, `last_repo_id` and `bottom_tool`
      /// are read from and written to `runtimes.<runtime id>`, and the two keys at the top are
      /// neither read nor changed.
      pub fn for_runtime(home: &Path, workspace: &WorkspaceId, runtime: &RuntimeId) -> Self;
      /// `shown_runtime` when it is a text of at most 64 characters, as it is; else `None`.
      /// (A later version may write "all"; the caller matches the text against ids.)
      pub fn shown_runtime(&self) -> Option<String>;
      /// Sets `shown_runtime` to `runtime`'s id and nothing else of the file.
      pub fn set_shown_runtime(&self, runtime: &RuntimeId) -> io::Result<()>;
  }
  ```
- **`save` and `set_shown_runtime` write over what the file holds, key by key.** They read the file; when it is a JSON object they keep it, each key in its place with its value, and set only their own keys (in place when the file has the key, else at the end, in the order `last_repo_id`, `collapsed_settings_sections`, `right_pane`, `bottom_tool`, `shown_runtime`, `runtimes`); a file that is missing, empty or not a JSON object is written anew, as built (`set_shown_runtime` then writes `{"shown_runtime": "<id>"}` alone, which an older app reads as nothing remembered). `save`'s own keys: `collapsed_settings_sections` and `right_pane` always, at the top; `last_repo_id` and `bottom_tool` at the top for a store of `new`, and inside `runtimes.<id>` for any other (an object with those two keys in that order, `null` when there is none, as the top has them; a key this version does not know inside that object, and every other runtime's object, are kept). `save` never touches `shown_runtime`; `set_shown_runtime` touches nothing else. A `runtimes`, or a runtime's value in it, that is not an object is read as nothing remembered and is written over by the first save of a store for that runtime.
- `load` for a store of another runtime reads `collapsed_settings_sections` and `right_pane` at the top and the two per-runtime values from `runtimes.<id>`, each field on its own, as leniently as built.
- So a file an older app wrote, loaded and saved by a store of `new` with nothing changed, is written byte for byte as that app writes it.
- What keeps running: every test of `crates/app/tests/app_state.rs`, unchanged, and `each_workspace_keeps_its_own_app_state` (`crates/app/tests/app_root.rs`).

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/app_state.rs
  const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
  const GPU: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
  const LAB: &str = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";
  fn studio() -> WorkspaceId { WorkspaceId::parse(STUDIO).unwrap() }
  fn runtime(text: &str) -> RuntimeId { RuntimeId::parse(text).unwrap() }
  fn first() -> RuntimeId { RuntimeId::of_workspace(&studio()) }
  fn file(home: &Path) -> Value { serde_json::from_str(&fs::read_to_string(home.join("app-state.json")).unwrap()).unwrap() }
  /// What an older app's save writes: its four keys, pretty, and nothing else.
  fn older_save(home: &Path, last_repo_id: Value, bottom_tool: Value) {
      let older = json!({"last_repo_id": last_repo_id, "collapsed_settings_sections": [], "right_pane": null, "bottom_tool": bottom_tool});
      fs::write(home.join("app-state.json"), serde_json::to_vec_pretty(&older).unwrap()).unwrap();
  }

  #[test]
  fn an_older_apps_file_saved_with_nothing_changed_is_written_as_that_app_writes_it() {
      let home = tempfile::tempdir().unwrap();
      older_save(home.path(), json!(REPO), json!("github:issues"));   // REPO: a RepoId's text, as the file's other tests make one
      let before = fs::read(home.path().join("app-state.json")).unwrap();
      for store in [AppStateStore::new(home.path()), AppStateStore::for_runtime(home.path(), &studio(), &first())] {
          let state = store.load();
          assert_eq!(state.bottom_tool.as_deref(), Some("github:issues"));
          store.save(&state).unwrap();
          assert_eq!(fs::read(home.path().join("app-state.json")).unwrap(), before, "byte for byte");
      }
  }

  #[test]
  fn each_runtime_has_its_own_repository_and_tool() {
      let home = tempfile::tempdir().unwrap();
      older_save(home.path(), json!(REPO), json!("github:issues"));
      let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
      let mut state = gpu.load();
      assert_eq!((state.last_repo_id, state.bottom_tool.clone()), (None, None), "nothing of the first runtime's");
      state.bottom_tool = Some("linear:issues".into());
      state.right_pane = Some(RailEntry::Intents);
      gpu.save(&state).unwrap();
      let written = file(home.path());
      assert_eq!(written["bottom_tool"], "github:issues", "the top is the first runtime's, untouched");
      assert_eq!(written["last_repo_id"], REPO);
      assert_eq!(written["right_pane"], "intents", "the right pane is the Workspace's");
      assert_eq!(written["runtimes"], json!({GPU: {"last_repo_id": null, "bottom_tool": "linear:issues"}}));
      // The first runtime's store reads the top, and the right pane the other shell chose:
      let state = AppStateStore::for_runtime(home.path(), &studio(), &first()).load();
      assert_eq!((state.bottom_tool.as_deref(), state.right_pane), (Some("github:issues"), Some(RailEntry::Intents)));
      // A third runtime's save keeps the second's object.
      let lab = AppStateStore::for_runtime(home.path(), &studio(), &runtime(LAB));
      lab.save(&AppState { bottom_tool: Some("jira:issues".into()), ..lab.load() }).unwrap();
      assert_eq!(file(home.path())["runtimes"][GPU]["bottom_tool"], "linear:issues");
  }

  #[test]
  fn the_runtime_that_takes_the_first_place_inherits_nothing() {
      // The first runtime (the Workspace's id) was removed; GPU now stands first. Its store is keyed by its own id:
      let home = tempfile::tempdir().unwrap();
      older_save(home.path(), json!(REPO), json!("github:issues"));
      let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
      assert_eq!(gpu.load(), AppState::default());
      gpu.save(&AppState { bottom_tool: Some("linear:issues".into()), ..AppState::default() }).unwrap();
      let written = file(home.path());
      assert_eq!((&written["last_repo_id"], &written["bottom_tool"]), (&json!(REPO), &json!("github:issues")),
                 "read for nobody, and written back as they are");
  }

  #[test]
  fn keys_this_version_does_not_know_are_written_back_in_their_places() {
      let home = tempfile::tempdir().unwrap();
      fs::write(home.path().join("app-state.json"), r#"{"zoom": 2, "last_repo_id": null, "pane": {"a": 1},
          "runtimes": {"other": 5, "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e": {"pinned": true, "bottom_tool": "github:issues"}},
          "shown_runtime": "all"}"#).unwrap();
      let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
      assert_eq!(gpu.load().bottom_tool.as_deref(), Some("github:issues"));
      assert_eq!(gpu.shown_runtime().as_deref(), Some("all"));
      gpu.save(&gpu.load()).unwrap();
      let written = file(home.path());
      let keys: Vec<&str> = written.as_object().unwrap().keys().map(String::as_str).collect();
      assert_eq!(keys, ["zoom", "last_repo_id", "pane", "runtimes", "shown_runtime", "collapsed_settings_sections", "right_pane"]);
      assert_eq!((&written["zoom"], &written["pane"], &written["shown_runtime"]), (&json!(2), &json!({"a": 1}), &json!("all")));
      assert_eq!(written["runtimes"]["other"], 5);
      assert_eq!(written["runtimes"][GPU], json!({"pinned": true, "bottom_tool": "github:issues", "last_repo_id": null}));
      assert!(written.get("bottom_tool").is_none(), "a store of another runtime adds no key of the first runtime's");
  }

  #[test]
  fn the_shown_runtime_is_set_alone_and_read_as_text() {
      let home = tempfile::tempdir().unwrap();
      let store = AppStateStore::new(home.path());
      assert_eq!(store.shown_runtime(), None, "no file");
      older_save(home.path(), json!(null), json!("github:issues"));
      store.set_shown_runtime(&runtime(GPU)).unwrap();
      let written = file(home.path());
      assert_eq!(written["shown_runtime"], GPU);
      assert_eq!(written["bottom_tool"], "github:issues");
      assert_eq!(store.shown_runtime().as_deref(), Some(GPU));
      // A save by a shell's store keeps it:
      store.save(&store.load()).unwrap();
      assert_eq!(store.shown_runtime().as_deref(), Some(GPU));
      // Not a text, or longer than 64 characters: None.
      for value in [json!(7), json!(["x"]), json!("x".repeat(65))] { /* written by hand, then */ assert_eq!(store.shown_runtime(), None, "{value}"); }
      // A log captured over a load of a file whose four own keys each hold junk ("junk-value") never holds "junk-value".
      assert_eq!(fs::metadata(home.path().join("app-state.json")).unwrap().permissions().mode() & 0o777, 0o600);
      // No file at all: set_shown_runtime writes one that holds that key alone, and AppStateStore::new(..).load() of it is AppState::default().
      let fresh = tempfile::tempdir().unwrap();
      AppStateStore::new(fresh.path()).set_shown_runtime(&runtime(GPU)).unwrap();
      assert_eq!(file(fresh.path()), json!({"shown_runtime": GPU}));
      assert_eq!(AppStateStore::new(fresh.path()).load(), AppState::default());
  }

  // The older app's save is the literal of `older_save`: it proves that this version reads that shape, and cannot
  // fail if the older writer were to change. That writer is frozen in the builds people run (four fields, pretty).
  #[test]
  fn an_older_apps_save_loses_the_shown_runtime_and_nothing_else() {
      let home = tempfile::tempdir().unwrap();
      let (first_store, gpu) = (AppStateStore::for_runtime(home.path(), &studio(), &first()),
                                AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU)));
      first_store.save(&AppState { bottom_tool: Some("github:issues".into()), ..AppState::default() }).unwrap();
      gpu.save(&AppState { bottom_tool: Some("linear:issues".into()), ..gpu.load() }).unwrap();
      gpu.set_shown_runtime(&runtime(GPU)).unwrap();
      // The older app loads (it reads the four keys at the top) and saves them:
      older_save(home.path(), json!(null), json!("github:issues"));
      assert_eq!(gpu.shown_runtime(), None);
      assert_eq!(gpu.load().bottom_tool, None, "what was remembered for the other runtime is forgotten");
      assert_eq!(first_store.load().bottom_tool.as_deref(), Some("github:issues"), "the first runtime's values are where both apps keep them");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test app_state 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces: the store holds which runtime's values it keeps (the top, or a runtime id's text); `load`, `save`, `shown_runtime` and `set_shown_runtime` work on the file's `serde_json::Value` (`preserve_order` keeps the keys' places). A write that fails is logged as built. No log line holds a value of the file: the four built lines of `load` that print one ("ignoring last_repo_id {id}", "ignoring collapsed section {name}", "ignoring right_pane {name}", "ignoring bottom_tool {id}") say the key and fixed words only ("ignoring a last_repo_id that is not a repository's id", and so on), with the file's path as built.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): app-state.json keeps unknown keys and each runtime's own values`.

---

### Task 3: The root opens a Workspace at a runtime

A Workspace opens when any of its runtimes can be used (D10), at the runtime it showed last or its first usable one; the root can show another of its runtimes, which builds the shell again. No control on screen switches yet (Task 8's selector calls `AppRoot::show_runtime`); the page's rows stop saying that a runtime is not used.

Tests: headless (`crates/app/tests/several_runtimes.rs`, new), pure (`crates/app/tests/workspace_vm.rs`, `crates/app/tests/workspace_runtimes.rs`).

**Files:**
- Create: `crates/app/tests/several_runtimes.rs`
- Modify: `crates/app/src/workspaces.rs` (`Workspace::runtime` goes; `WorkspaceList::workspace`), `crates/app/src/workspace_vm.rs` (`runtime_to_show`; `card_vm`, `card_choices`, `workspace_rows` and `runtime_row`; `NOT_USED_TEXT` goes), `crates/app/src/app_root.rs` (`ShellFactory`, `AppRoot::shown`, `shown_runtime`, `show_runtime`, `open_workspace`, `build_shell`, `open_workspace_changed`, `crates/app/src/app_root/runs.rs` (`reopen`; `reaches` and `open_reaches` only as far as `Workspace::runtime` going makes them change: see below), `crates/app/src/lib.rs` (`shell_options`, `open_main_window`'s factory), `crates/app/src/views/workspaces/card.rs` (`WorkspaceCard::new` and its `card_vm` call)
- Modify, to the new signatures with behaviour unchanged: `crates/app/tests/common/root.rs` (`offline_shells_asked`, `linked_shells`, `offline_shells_with_tools`, and `offline_shells_at`, new; each factory's shell now keeps its state with `AppStateStore::for_runtime(folder, &workspace.id, &runtime.id)`, which for a Workspace's first runtime is the store it had), `crates/app/tests/common/page.rs` (new, each as the helper of that name local to `app_root.rs` or `another_machine.rs`, which stay where they are: `status_text`, `read_json`, `chosen`, `block_the_list`, `tab_to`, `menu_open`), every test that builds a `ShellFactory` (about sixteen closures in `app_root.rs`, one in `another_machine.rs`) or calls `shell_options`, `card_vm` or `workspace_rows`, and every test that calls `Workspace::runtime` (`workspace_runtimes.rs`, `workspaces_older_app.rs`, `workspaces.rs`: each means the first runtime there, so `first_usable()`); the compiler names them all
- A test of `several_runtimes.rs` that needs both names `common::root::Asked` (the factories' alias) and `common::remote::Asked` (test-support's enum) by its path, as `common/root.rs` says
- Test: `crates/app/tests/several_runtimes.rs`, `crates/app/tests/workspace_vm.rs`

**Interfaces:**
- Consumes: Task 1's `Workspace::{usable, first_usable, find}`; Task 2's `AppStateStore::{for_runtime, shown_runtime, set_shown_runtime}`.
- Produces:
  ```rust
  // workspaces.rs
  impl Workspace { /* `runtime()` is removed: every caller says which runtime it means */ }
  impl WorkspaceList {
      /// A Workspace this version opens: one with a runtime it can use (`first_usable`).
      pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace>;   // `at_launch` and `set_last_opened` follow it
  }

  // workspace_vm.rs
  /// The runtime `workspace` is opened at: `remembered` (its `shown_runtime`) when it is the id
  /// of one of its usable runtimes, else its first usable one; `None` when it has none.
  pub fn runtime_to_show<'a>(workspace: &'a Workspace, remembered: Option<&str>) -> Option<&'a Runtime>;
  /// As built, with `shown`, the runtime the shell shows, in the place of "the first runtime".
  pub fn card_vm(workspace: &Workspace, shown: &RuntimeId, runtime: &str, connection: &Connection,
                 banner: Option<&BannerVm>, path: Option<&PathInUse>, held: bool) -> CardVm;
  /// As built, with `shown`, the runtime the open Workspace's shell shows.
  pub fn workspace_rows(list: &WorkspaceList, open: &WorkspaceId, shown: &RuntimeId, app_home: &Path) -> Vec<WorkspaceRowVm>;

  // app_root.rs
  /// Builds the options of the shell for a Workspace at one of its usable runtimes, given with
  /// the Workspace's folder on this computer.
  pub type ShellFactory = Box<dyn FnMut(&Workspace, &Runtime, &Path) -> ShellOptions>;
  impl AppRoot {
      /// The runtime of the open Workspace the shell shows, and is connected to.
      pub fn shown_runtime(&self) -> &RuntimeId;
      /// Shows `runtime` of the open Workspace: remembers the choice in the Workspace's
      /// `app-state.json` (`set_shown_runtime`; a failure is logged by its kind, and the switch
      /// goes on), shuts the shell down and builds it again at that runtime, as `reopen` does
      /// (its chat tabs close, its link stops and is joined, no daemon is stopped), and draws.
      /// While the start page is shown, what had the focus keeps it. Nothing, with a debug log:
      /// the runtime shown already; a runtime that is not a usable one of the open Workspace.
      /// The shell it drops "went", as at a switch of Workspaces: a steps panel's "Connect" row
      /// that followed it ends `ConnectState::Left` ("Not followed: …").
      pub fn show_runtime(&mut self, runtime: &RuntimeId, window: &mut Window, cx: &mut Context<Self>);
  }

  // lib.rs
  /// As built, for `runtime` of `workspace`: its link is to that runtime (this computer: the
  /// Workspace's folder is its daemon's home, whatever the runtime's id), and its `app_state` is
  /// `AppStateStore::for_runtime(folder, &workspace.id, &runtime.id)`.
  pub fn shell_options(app: &AppConfig, workspace: &Workspace, runtime: &Runtime, folder: &Path) -> ShellOptions;

  // views/workspaces/card.rs
  impl WorkspaceCard {
      pub fn new(root: WeakEntity<AppRoot>, state: Entity<ShellState>, workspace: Workspace,
                 shown: RuntimeId, cx: &mut Context<Self>) -> Self;
  }

  // tests/common/root.rs
  /// [`offline_shells`], and the Workspace's id and the runtime's it was asked for, in order.
  pub fn offline_shells_at(app_home: &Path, agents: impl Fn(&Path) -> Vec<Agent> + 'static)
      -> (ShellFactory, Asked<(WorkspaceId, RuntimeId)>);
  ```
- **Opening.** `AppRoot::new` and `open_workspace` read the Workspace's remembered runtime (`AppStateStore::new(&workspace_folder(app_home, id)).shown_runtime()`), open at `runtime_to_show`, and write nothing to `app-state.json`. `open_workspace` for the open Workspace still rebuilds nothing. `build_shell` takes the runtime: `workspace_is_remote` and `runtime_name` are that runtime's, and the card is given its id. `reopen` builds at `self.shown`; when that runtime is no longer a usable one of the Workspace it builds at `runtime_to_show(.., None)` and sets `self.shown` to that runtime's id, so the root, the card and the shell always name one runtime.
- **The page's rows.** `open_label` is `Some` when the Workspace has a usable runtime; `is_open` as built; the note "Not used: …" goes from every usable runtime's row (`NOT_USED_TEXT` and its doc lines are removed); every usable runtime's row carries its `runtime`. Menus stay as built in this task (the first row's only): Task 5 gives every row one. `card_choices` lists every Workspace with a usable runtime.
- **The card** shows the runtime `shown` (its line, tooltip, default, popover and names), not the first; a `shown` the Workspace no longer holds draws the line empty, as built for none.
- **`runs.rs`, only what `Workspace::runtime` going forces** (Task 4 is where the steps learn of several runtimes): `reaches(workspace, ssh)` reads `first_usable()` where it read `runtime()`, so it answers as built for every Workspace with one runtime; `open_reaches` reads the runtime shown (`find(&self.shown)`), which is the runtime the open link is of. Nothing else of that file changes in this task.
- **The "Connect" row** (the plan before this one's Task 9, S20): however that task ends the row when the shell it followed goes at a switch of Workspaces (Task 1's first step finds it), `show_runtime` does the same, by the same function. When that code is not in the tree yet, say so in the report and leave the test below out: the coordinator carries it.
- What keeps running: a Workspace with one runtime opens, switches and quits exactly as before (`the_app_opens_the_workspace_it_had_open_last`, `switching_drops_the_first_shell_and_stops_its_link`, `opening_records_last_opened_and_the_open_one_rebuilds_nothing`, `each_workspace_keeps_its_own_app_state`, `a_first_launch_opens_local_and_writes_no_list`); every test of the plan before this one's steps (`another_machine.rs`), unchanged but for the factory's signature.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_workspace_is_opened_at_the_runtime_it_showed_last_or_its_first_usable_one() {
      // Studio: [Laptop (this computer, the Workspace's id), {"id": R1, "kind": "orbital"}, build box (R2, ssh)]
      let studio = /* list_of(...) */;
      let shown = |remembered: Option<&str>| runtime_to_show(&studio, remembered).map(|runtime| runtime.id.to_string());
      assert_eq!(shown(None).as_deref(), Some(STUDIO));
      assert_eq!(shown(Some(R2)).as_deref(), Some(R2));
      for gone in ["all", R1 /* kept: not usable */, "9a8b7c6d-0000-4a3b-9c2d-1e0f9a8b7c6d", ""] {
          assert_eq!(shown(Some(gone)).as_deref(), Some(STUDIO), "{gone}");
      }
      // A Workspace whose first runtime cannot be used opens at its next usable one (D10):
      let kept_first = /* [{"kind": "orbital"}, build box (R2)] */;
      assert_eq!(runtime_to_show(&kept_first, None).map(|runtime| runtime.id.to_string()).as_deref(), Some(R2));
      // None of whose runtimes can be used: no runtime, no Open, not in the card's menu.
      let none = /* [{"kind": "orbital"}] */;
      assert!(runtime_to_show(&none, None).is_none());
      let rows = workspace_rows(&list, &WorkspaceId::local(), &RuntimeId::of_workspace(&WorkspaceId::local()), Path::new("/path/to/home"));
      assert_eq!(rows.iter().map(|row| row.open_label).collect::<Vec<_>>(),
                 [Some(BACK_TO_IT_LABEL) /* Main, open */, Some(OPEN_LABEL), Some(OPEN_LABEL), None]);
      assert!(rows[1].runtimes.iter().all(|row| row.note != Some("Not used: this version of SmithAgents uses a Workspace's first runtime only.")));
  }

  #[test]
  fn the_card_says_the_runtime_shown_not_the_first() {
      let vm = card_vm(&studio, &runtime_id(R2), "build box", &Connection::Connected, None, None, false);
      assert_eq!(vm.runtime_line, "Runtime: build box");
      assert_eq!(vm.default_name.as_deref(), Some("dev@build.example"));
      assert_eq!(vm.runtime_a11y_label, "Runtime: build box, connected");
      assert_eq!(vm.tooltip, "Studio\nRuntime: build box");
  }

  // crates/app/tests/several_runtimes.rs (common::page, common::root)
  /// Studio (STUDIO) with "Laptop" on this computer and "build box" (BUILD_BOX_RUNTIME) on dev@build.example; Main.
  fn two_runtimes() -> Value;
  fn asked_last(asked: &Asked<(WorkspaceId, RuntimeId)>) -> (String, String);

  #[gpui_kit::test]
  fn a_workspace_opens_at_its_first_usable_runtime_and_the_root_shows_another(cx: &mut TestAppContext) {
      // last_opened Studio; offline_shells_at; no_remote
      assert_eq!(asked_last(&asked), (STUDIO.into(), STUDIO.into()), "its first runtime has the Workspace's id");
      assert_eq!(label(cx, window, CARD_RUNTIME_ID), "Runtime: Laptop");
      let first_shell = current_shell(cx, &root);
      cx.update_window(window.into(), |_, window, cx| root.update(cx, |root, cx| root.show_runtime(&build_box(), window, cx))).unwrap();
      frame(cx, window);
      assert_ne!(current_shell(cx, &root), first_shell, "the shell is built again");
      assert_eq!(asked_last(&asked), (STUDIO.into(), BUILD_BOX_RUNTIME.into()));
      assert_eq!(root.read_with(cx, |root, _| root.shown_runtime().to_string()), BUILD_BOX_RUNTIME);
      assert_eq!(label(cx, window, CARD_RUNTIME_ID), "Runtime: build box");
      assert_eq!(open_id(cx, &root).as_str(), STUDIO, "the same Workspace");
      assert_eq!(read_json(&home.join("app-workspaces.json")), before_list, "the list is not written for it");
      assert_eq!(read_json(&studio_folder.join("app-state.json"))["shown_runtime"], BUILD_BOX_RUNTIME);
      // Shown again, it builds nothing; a runtime of another Workspace, or a kept one, builds nothing.
      // Main opened and Studio opened again: it opens at build box.
      // A new root on the same home (the app started again): Studio opens at build box.
  }

  #[gpui_kit::test]
  fn each_runtime_keeps_its_own_remembered_values(cx: &mut TestAppContext) {
      // At Laptop: shell_state.set_bottom_tool("github:issues"); show build box: bottom_tool() is None there;
      // set "linear:issues"; show Laptop again: "github:issues". The file: the top holds github, runtimes.<build box> linear.
      // The right pane chosen at Laptop is the one build box's shell opens with.
  }

  #[gpui_kit::test]
  fn a_remembered_runtime_that_is_gone_falls_back_to_the_first_usable_and_writes_nothing(cx: &mut TestAppContext) {
      // app-state.json of Studio written by hand, in turn: {"shown_runtime": "all"}, an id no runtime has, a kept
      // runtime's id, 7. Each: the root opens Studio at Laptop, and the file's bytes are as they were after launch.
  }

  #[gpui_kit::test]
  fn a_workspace_whose_first_runtime_cannot_be_used_opens_at_the_next(cx: &mut TestAppContext) {
      // Lab: runtime {"kind": "orbital"}, more_runtimes [build box]. Its card has Open; Open builds the shell at build box;
      // the card's menu lists Lab; the list's file after the switch holds Lab's runtimes exactly as read.
  }

  #[gpui_kit::test]
  fn a_switch_of_the_runtime_shown_ends_the_connect_row_as_a_switch_of_workspaces_does(cx: &mut TestAppContext) {
      // Studio open at build box (linked_shells), a Restart of build box run to its end: its steps have the "Connect" row,
      // running. root.show_runtime(&laptop()): the row's text is
      // (read as the row's name through `step_row_id` of the "Connect" row, the last)
      assert!(name(cx, window, step_row_id(connect_row)).ends_with("Not followed: another Workspace was opened."));
      // or whatever sentence the plan before this one's Task 9 gives that ending (its `ConnectState::Left`), read from its constant.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test several_runtimes --test workspace_vm 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. Removing `Workspace::runtime` makes the compiler name every caller: where it meant "can this Workspace be opened", `first_usable().is_some()`; where it meant the runtime the shell is connected to, the runtime shown; in a test helper that builds a link, the runtime the factory is given.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): the root opens a Workspace at one of its runtimes and can show another`.

---

### Task 4: Steps that hold a machine, with several runtimes

The plan before this one keeps every link of this app away from a machine and folder while steps change the daemon there (its S1), written for one runtime per Workspace. This task says it for several: the link held off is the one of the runtime shown; no Workspace that has a runtime on that machine and folder is opened meanwhile; the root does not switch to such a runtime; and a held link's Workspace is opened again only when the same runtime is still shown.

Tests: headless (`crates/app/tests/several_runtimes.rs`).

**Files:**
- Modify: `crates/app/src/app_root/runs.rs` (`reaches`, `open_reaches` becomes `shown_reaches`, `Held`, `reconnect`), `crates/app/src/app_root.rs` (`show_runtime`'s refusal)
- Test: `crates/app/tests/several_runtimes.rs`

**Interfaces:**
- Consumes: Task 3's `AppRoot::{shown_runtime, show_runtime}`, `Workspace::usable`; the plan before this one's `SshRuntime::may_be_the_same_daemon` (the one comparison: no second one is written), `held_by_a_run`, `busy`, `start_steps`, `ask_question`, `question_confirmed`, `reconnect`, `ONE_OPERATION_TEXT`.
- Produces (`runs.rs`, each changed only as said here; everything else of `run_check`, `run_steps`, the questions and the endings is kept, with its tests):
  - `reaches(workspace, ssh)`: whether **any** usable runtime of `workspace` on another machine `may_be_the_same_daemon(ssh)`. So `held_by_a_run`, `busy().held`, `open_workspace`, `open_from_card` and the page's disabled Open are of a Workspace any of whose runtimes the run holds.
  - `open_reaches` becomes `shown_reaches(ssh)`: whether the runtime **shown** is on another machine and may reach it. It decides the hold of the open link (`start_steps`) and the question's `holds_open` (`ask_question`, `question_confirmed`), as built otherwise.
  - `Held` gains `shown: RuntimeId`, the runtime shown as the hold began; `reconnect` opens the Workspace again only when `held.open == open_id` **and** `held.shown == shown`: a runtime switched to meanwhile is never reopened over.
  - `AppRoot::show_runtime` (Task 3) gains one refusal, before anything is written or built: steps under way hold a machine and folder that `runtime` may reach. The status bar says `ONE_OPERATION_TEXT`, and the shell, the runtime shown and `app-state.json` are as they were.
- What keeps running: the plan before this one's `the_open_runtimes_link_is_held_off_for_the_whole_run`, `a_switch_during_a_run_never_opens_the_held_runtime` and `two_runs_never_meet_on_one_machine_and_folder`, unchanged.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/several_runtimes.rs
  #[gpui_kit::test]
  fn a_switch_to_a_runtime_that_steps_hold_is_refused(cx: &mut TestAppContext) {
      // Studio open at Laptop; scripted remote; Lab (not open) has a runtime on dev@build.example, ~/.smithagents too.
      let check = scripted.hold(Asked::CheckMachine);
      // Lab's runtime: Restart daemon… → Restart. While it runs:
      // root.show_runtime(&build_box()): the shell is the same, and
      assert_eq!(status_text(cx, window), "Wait for the steps under way to end.");
      assert_eq!(root.read_with(cx, |root, _| root.shown_runtime().to_string()), STUDIO);
      // Studio's link was not held (Laptop reaches nothing there): shell_state.link() untouched, no reopen.
      check();
      // The run ended: show_runtime(&build_box()) now switches.
  }

  #[gpui_kit::test]
  fn a_run_on_a_runtime_that_is_not_shown_holds_nothing_and_reopens_nothing(cx: &mut TestAppContext) {
      // Studio here: build box first (only a first runtime's row has a menu until Task 5), then Laptop; its app-state.json
      // remembers Laptop, so it opens at Laptop. Upgrade… on build box's row (its question does NOT end with the chat
      // tabs' clause), Upgrade: the shell before and after the run is the same entity.
      // Studio open at build box (linked_shells): the same run holds the link from its start
      // (state.link().is_none()), its question ends " This window's chat tabs of Studio close, and this app connects
      // to the daemon there again when the steps end.", and the shell is built again at build box when it ends.
      // Held at build box, then show_runtime(Laptop) during the run (Laptop reaches nothing: allowed):
      // when the run ends the shell is NOT built again (the runtime shown changed).
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test several_runtimes run 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `fix(app): steps on a machine hold the runtime shown, and no runtime that reaches it is opened or shown`.

---

### Task 5: Every runtime's row has its menu, and a runtime is found by its id

On the Workspaces page every runtime has a menu: `Edit…` for one this version can use (with the daemon's items for one on another machine), nothing else yet (`Remove…` is Task 6's). A row, its element ids and its Edit form are found by the runtime's id. The Edit form of a runtime the shell does not show changes its SSH fields freely (D34); the runtime shown keeps how it is reached, under the design's sentence (D46).

Tests: pure (`crates/app/tests/workspace_vm.rs`), headless (`crates/app/tests/several_runtimes.rs`, `crates/app/tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (`RuntimeRowVm`, `RuntimeMenuVm`, `runtime_row`, `shown_names`, `entry_shown_name`, `other_shown_names`, `runtime_name_refused`, `SHOW_ANOTHER_FIRST`; the doc comment of `one_line`), `crates/app/src/check_vm.rs` (`EDIT_ON_OPEN_TEXT`'s text), `crates/app/src/app_root/runs.rs` (the four places that say whether a runtime is "the open Workspace's": the three that set `StepsContext::open`, in `start_steps`, `steps_told` and `steps_ended`, and `check_ended`'s `open`, which `check_sections` is given), `crates/app/src/views/workspaces/mod.rs` (`runtime_row_id`, `runtime_menu_id`, the rows, `runtime_menu_button`, `runtime_menu_items`, `open_edit_runtime`), `crates/app/src/views/workspaces/form.rs` (`FormKind::EditRuntime`, `edit_runtime`, `read`, `ssh_fields`' line), `crates/app/src/app_root.rs` (`edit_runtime`)
- Modify, to the new shapes with behaviour unchanged: `crates/app/tests/common/page.rs` (`open_runtime_menu`; `open_menu_of`, new), `crates/app/tests/app_root.rs`'s own `open_runtime_menu`, the tests that build a `RuntimeRowVm` or a `RuntimeMenuVm` (`workspace_vm.rs`'s `in_use`, `kept`, `runtime_menu`) or call `entry_shown_name`, and every caller of `runtime_row_id` and `runtime_menu_id`, which take a key where they took a place (about twenty, in `app_root.rs`, `another_machine.rs` and `workspaces_root_log.rs`: a first runtime's key is its Workspace's id)
- Modify, as a change of what is expected: the tests of `app_root.rs` that assert that a usable runtime after the first has no menu button; they now assert that it is drawn (a kept runtime's stays absent until Task 6)
- Modify, limited to the sentence: every test that asserts "Open another Workspace first." over the SSH fields of the open Workspace's runtime, or `EDIT_ON_OPEN_TEXT`'s clause (the compiler does not name them: search the tests for both texts and list the files in the report)

**Interfaces:**
- Consumes: Task 1's `RuntimeRef`, `RuntimeEntry::reference`, `WorkspaceList::place_refused`; Task 3's `workspace_rows(list, open, shown, app_home)`, `AppRoot::shown_runtime`.
- Produces:
  ```rust
  // workspace_vm.rs
  /// Over the SSH fields of the Edit form of the runtime the shell shows, and (Task 6) over its
  /// disabled Remove…: how the runtime the app is connected to is reached does not change.
  pub const SHOW_ANOTHER_FIRST: &str = "Show another runtime of this Workspace first, or open another Workspace.";
  /// The shown name of each runtime of `workspace`, in order (usable: `runtime_shown_name`;
  /// kept: `kept_shown_name` by its place now).
  pub fn shown_names(workspace: &Workspace) -> Vec<String>;
  /// `shown_names(workspace)[index]`; `None` when `index` is no place of it.
  pub fn entry_shown_name(workspace: &Workspace, index: usize) -> Option<String>;
  /// `shown_names` but the one at `index`; all of them when `index` is no place of it.
  pub fn other_shown_names(workspace: &Workspace, index: usize) -> Vec<String>;
  /// `runtime_name_taken(others, shown)`, unless `before` is the name the runtime was shown by
  /// until now and `shown` is still that name (compared ignoring letter case): a name it
  /// already shared with another is not refused again, so that the rest of an Edit is saved.
  /// `before` is `None` for a runtime being added.
  pub fn runtime_name_refused(others: &[String], before: Option<&str>, shown: &str) -> Option<String>;

  /// The items of a runtime's menu. Every row has one.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct RuntimeMenuVm {
      /// Whether `EDIT_LABEL` is in the menu: a runtime this version can use. It is never disabled.
      pub edit: bool,
      /// `REMOVE_LABEL`: `None`, not in the menu; `Some(enabled)`. `None` everywhere until Task 6.
      pub remove: Option<bool>,
      /// The line above the items, which says why `Remove…` is disabled; set only when it is.
      pub reason: Option<&'static str>,
      /// The daemon's items (a usable runtime on another machine), after a separator, as built.
      pub daemon: bool,
  }

  pub struct RuntimeRowVm {
      /// What its element ids carry, never reused by another runtime of the list: the runtime's
      /// id, or, for a kept one that took none, "kept-<16 hex digits>-<n>": a hash of what it
      /// holds (`std::hash::DefaultHasher` over its value written out) and its number, from 0,
      /// among the Workspace's kept runtimes without an id that hold exactly the same.
      pub key: String,
      /// How it is found again (`RuntimeEntry::reference`).
      pub target: RuntimeRef,
      pub shown: String,            // as built
      pub line: String,             // as built
      /// Under the line, one of several: the sentence of one this version cannot use.
      pub note: Option<&'static str>,
      /// The runtime, when this version can use it: every usable row, not only the first.
      pub runtime: Option<Runtime>,
      /// It is the runtime the open Workspace's shell shows.
      pub is_shown: bool,
      pub menu: RuntimeMenuVm,      // no longer an Option; `index` is gone
      pub others: Vec<String>,      // as built
  }

  // views/workspaces/mod.rs
  /// "workspace-runtime-<workspace>-<key>" and "workspace-runtime-menu-<workspace>-<key>".
  pub fn runtime_row_id(workspace: &WorkspaceId, key: &str) -> ElementId;
  pub fn runtime_menu_id(workspace: &WorkspaceId, key: &str) -> ElementId;

  // tests/common/page.rs
  /// As built: the menu of Workspace `id`'s first runtime (whose key is the Workspace's id while it has that id).
  pub fn open_runtime_menu(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId);
  /// The menu of the row `key` of Workspace `id`.
  pub fn open_menu_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &WorkspaceId, key: &str);
  ```
- **The menus.** A usable runtime: `Edit…`, and for one on another machine, after a separator, the daemon's items exactly as the plan before this one drew them (`Check the machine`, `Upgrade…`, `Restart daemon…`, `Reinstall daemon…`, `Show daemon log`, their busy lines and their disabling), now on every such row: its operations already take any listed runtime. A kept runtime: a menu with no item yet (its button is drawn from Task 6 on; in this task a row whose menu has no item draws no button).
- **`Edit…`** opens for any usable row. `WorkspaceForm::edit_runtime`'s `open` is `row.is_shown`: only the runtime the shell shows has its SSH fields and Connection drawn disabled, under `SHOW_ANOTHER_FIRST` (the line `SSH_FIELDS_REASON_ID` and the group's description), and the form sends the place it has. The form keeps the name the runtime was shown by as it opened, and `read` refuses a name with `runtime_name_refused(others, Some(that name), shown)`.
- **`AppRoot::edit_runtime`**, what it changes of the built rules: the guard that was on the whole open Workspace, with `OPEN_ANOTHER_FIRST`, is on the runtime shown (`workspace == open_id && runtime == shown`), with `SHOW_ANOTHER_FIRST`: any place but the one it has is refused there, whatever a form sends; a runtime the shell does not show takes any place of its kind. The name is refused by `runtime_name_refused`, with the name it was shown by before the edit. It finds the runtime by its id and never indexes the list with a place it was handed. (Whether a new place is another runtime's is Task 7's.)
- **`EDIT_ON_OPEN_TEXT`** (`check_vm.rs`) reads ` To change its SSH fields, show another runtime of this Workspace first, or open another Workspace.` It is appended only for **the runtime the shell shows** (`workspace == open_id && runtime == shown`), in the steps and in "Check the machine" alike: the three places of `runs.rs` that set `StepsContext::open` and `check_ended`'s `open` all make that one comparison, where they compared the Workspace alone. A runtime of the open Workspace that is not shown is edited freely, so its check and its steps never say the clause.
- **`one_line`'s doc comment** (`workspace_vm.rs`): its last sentence becomes "So no character that draws nothing makes two names differ that read the same, and a joined emoji is shown as its parts." No code of it changes.
- What keeps running: `a_workspace_on_the_page_has_its_runtimes_rows_and_two_menus`, `the_keyboard_goes_through_a_card_open_then_its_menu_then_its_runtimes`, `a_runtime_renamed_while_its_link_fails_shows_its_new_name_where_it_is_a_label`, and the plan before this one's menu tests (`restart_asks_first_and_cancel_is_the_default`), each unchanged but for the ids' helper and the two reworded sentences.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn every_runtime_has_a_row_found_by_its_id_and_a_menu() {
      // Studio open at Laptop: [Laptop (this computer), build box (R1, ssh), {"id": R2, "kind": "orbital", "name": "far"},
      //                         ssh without an id (kept), the same item again (kept)]
      let rows = workspace_rows(&list, &id(STUDIO), &RuntimeId::of_workspace(&id(STUDIO)), Path::new("/path/to/home"));
      let studio = &rows[1].runtimes;
      assert_eq!(studio.iter().map(|row| row.shown.as_str()).collect::<Vec<_>>(), ["Laptop", "build box", "far", "Runtime 4", "Runtime 5"]);
      assert_eq!(studio[0].key, STUDIO);
      assert_eq!(studio[1].key, R1);
      assert_eq!(studio[2].key, R2);
      assert!(studio[3].key.starts_with("kept-") && studio[3].key.ends_with("-0"));
      assert!(studio[4].key.ends_with("-1"), "two that hold the same never share a key");
      assert_eq!(studio[3].key[..21], studio[4].key[..21]);
      assert_eq!(studio[1].target, RuntimeRef::Id(runtime_id(R1)));
      assert!(matches!(studio[3].target, RuntimeRef::Place { index: 3, .. }));
      assert_eq!(studio.iter().map(|row| row.is_shown).collect::<Vec<_>>(), [true, false, false, false, false]);
      assert_eq!(studio[0].menu, RuntimeMenuVm { edit: true, remove: None, reason: None, daemon: false });
      assert_eq!(studio[1].menu, RuntimeMenuVm { edit: true, remove: None, reason: None, daemon: true });
      assert_eq!(studio[2].menu, RuntimeMenuVm { edit: false, remove: None, reason: None, daemon: false });
      assert!(studio[1].runtime.is_some() && studio[2].runtime.is_none());
      assert_eq!(studio[2].note, Some("Needs a newer SmithAgents"));
      // After build box is removed from the list, the others keep their keys:
      // rows again: ["Laptop", "far", "Runtime 3", "Runtime 4"], keys [STUDIO, R2, the same two "kept-…" keys].
  }

  #[test]
  fn a_place_that_is_no_longer_there_names_nothing_and_never_panics() {
      assert_eq!(entry_shown_name(&studio, 9), None);
      assert_eq!(other_shown_names(&studio, 9), shown_names(&studio));
      assert_eq!(other_shown_names(&studio, 0), ["build box", "far", "Runtime 4", "Runtime 5"]);
  }

  #[test]
  fn a_name_a_runtime_already_shared_is_not_refused_again() {
      let others = ["dev@build.example".to_owned()];
      let taken = "Another runtime of this Workspace is shown as dev@build.example. Give this one another name.";
      assert_eq!(runtime_name_refused(&others, None, "dev@build.example").as_deref(), Some(taken), "a runtime being added");
      assert_eq!(runtime_name_refused(&others, Some("dev@build.example"), "DEV@build.example"), None, "as it was");
      assert_eq!(runtime_name_refused(&others, Some("gpu box"), "dev@build.example").as_deref(), Some(taken), "renamed into it");
      assert_eq!(runtime_name_refused(&others, Some("gpu box"), "lab box"), None);
  }

  // crates/app/tests/several_runtimes.rs
  #[gpui_kit::test]
  fn a_runtime_the_shell_does_not_show_is_edited_freely(cx: &mut TestAppContext) {
      // Studio open at Laptop, with build box. On the page, build box's menu (open_menu_of(.., BUILD_BOX_RUNTIME)):
      assert_eq!(menu_lines(cx, window), ["Edit…", "Check the machine", "Upgrade…", "Restart daemon…", "Reinstall daemon…", "Show daemon log"]);
      // Edit…: the SSH fields are enabled; HTTPS port 8443, Save: the file's item has "https_port": 8443, and the shell is the same entity.
      // The root shows build box; its Edit… now has the fields disabled, and
      assert_eq!(label(cx, window, SSH_FIELDS_REASON_ID), "Show another runtime of this Workspace first, or open another Workspace.");
      // its Runtime name still saves ("gpu box"): the card's line reads "Runtime: gpu box" at once.
      // root.edit_runtime(&studio, &build_box(), None, <another destination>) through cx.update_window:
      //   Err("Show another runtime of this Workspace first, or open another Workspace."), and the list is as it was.
      // Laptop's Edit… while build box is shown: only its name field; Save works.
  }

  #[gpui_kit::test]
  fn only_the_runtime_shown_is_told_to_show_another_before_its_ssh_fields_change(cx: &mut TestAppContext) {
      // Studio open at Laptop, with build box; the scripted remote's machine check has a bin that is not SmithAgents' own
      // (a Blocker whose sentence ends "Choose another folder with Edit….").
      // Check the machine on build box's row: no line of the panel holds "To change its SSH fields".
      // `check_lines`: the names of the panel's lines, read through `check_line_id(n)` (a helper of this file).
      let clause = " To change its SSH fields, show another runtime of this Workspace first, or open another Workspace.";
      assert!(check_lines(cx, window).iter().all(|line| !line.contains("To change its SSH fields")));
      // Upgrade… → Upgrade on it: the failed "Copy the daemon" row's text does not hold it either.
      // The root shows build box; Check again: the Blocker's line ends with `clause`; the same Upgrade: the row's text ends with it.
      assert!(check_lines(cx, window).iter().any(|line| line.ends_with(clause)));
  }

  #[gpui_kit::test]
  fn an_edit_that_leaves_a_shared_name_as_it_was_is_saved(cx: &mut TestAppContext) {
      // Lab (not open): two unnamed runtimes on dev@build.example, the second on SSH port 2222 (a list a hand wrote).
      // Edit… of the second: SSH port 2200, Save: saved (no refusal under Runtime name), the form closes.
      // Edit… of the second: Runtime name left blank, destination unchanged: Save again saves.
      // Edit… of the second, renamed "one": saved. Edit… of the first, Runtime name "ONE":
      assert_eq!(label(cx, window, RUNTIME_NAME_ERROR_ID), "Another runtime of this Workspace is shown as one. Give this one another name.");
  }

  #[gpui_kit::test]
  fn a_rows_element_ids_carry_its_runtimes_id(cx: &mut TestAppContext) {
      // Studio: Laptop, build box (BUILD_BOX_RUNTIME), gpu box (GPU_RUNTIME); the page shown.
      for key in [STUDIO, BUILD_BOX_RUNTIME, GPU_RUNTIME] {
          assert!(drawn(cx, window, runtime_row_id(&id(STUDIO), key)), "{key}");
          assert!(drawn(cx, window, runtime_menu_id(&id(STUDIO), key)), "{key}");
      }
      assert_eq!(name(cx, window, runtime_menu_id(&id(STUDIO), GPU_RUNTIME)), "gpu box menu, a runtime of Studio");
      // Tab from Studio's Open: its Workspace menu, then Laptop's, build box's and gpu box's menu buttons, in that order.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm --test several_runtimes 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. `follow` (the Edit form) finds its runtime among every usable row, as built by id, and takes `others` anew.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): every runtime's row has its menu and is found by its id`.

---

### Task 6: A runtime's `Remove…`

Tests: pure (`crates/app/tests/workspace_vm.rs`), headless (`crates/app/tests/several_runtimes.rs`).

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (the texts, `runtime_row`'s `remove`, `RuntimeRowVm::{remove_title, remove_text}`), `crates/app/src/views/workspaces/mod.rs` (`PageEvent::RemoveRuntime`, `PageEvent`'s `Debug`, the menu's item, a kept row's menu button), `crates/app/src/views/workspaces/remove.rs` (`confirm_remove` asks for a Workspace or a runtime), `crates/app/src/app_root.rs` (`remove_runtime`, `on_page_event`), `crates/app/src/app_root/runs.rs` (`operation_is_of`, new, and `busy()` sets `Busy::operation_of`; nothing else)
- Modify, to the new shape with behaviour unchanged: the tests that build a `RuntimeRowVm` (`workspace_vm.rs`'s `in_use` and `kept` helpers)
- Modify, as a change of what is expected (list the files in the report): the menus' expected lines where a runtime's menu gains `Remove…` after `Edit…` (among them the plan before this one's `restart_asks_first_and_cancel_is_the_default`); Task 5's `every_runtime_has_a_row_found_by_its_id_and_a_menu`, whose `remove: None` becomes what this task's rules give; and the tests of `app_root.rs` that assert a kept runtime has no menu button, which now assert it is drawn
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/several_runtimes.rs`

**Interfaces:**
- Consumes: Task 1's `remove_runtime`, `remove_refused`, `RemoveRefused`, `RuntimeRef`; Task 3's `shown_runtime`; Task 5's rows, keys and `SHOW_ANOTHER_FIRST`; `views::workspaces::remove::confirm_remove` and its four element ids; `AppRoot::save_change`.
- Produces:
  ```rust
  // workspace_vm.rs
  pub const LAST_RUNTIME_TEXT: &str = "A Workspace has at least one runtime. Add another runtime first, or remove the Workspace.";
  pub const NEXT_CANNOT_STAND_FIRST_TEXT: &str = "The next runtime of this Workspace cannot take the first place in this version of SmithAgents. Remove that one first.";
  /// "Remove <runtime> from <Workspace>?", each as shown.
  pub fn remove_runtime_title(runtime: &str, workspace: &str) -> String;
  /// What the question before `entry` is removed says stays ("Names and texts"): for this
  /// computer with `folder`, the Workspace's folder; for another machine with its folder and
  /// destination as typed; `NEWER_REMOVE_TEXT` for one this version cannot use.
  pub fn remove_runtime_text(entry: &RuntimeEntry, folder: &Path) -> String;
  /// " <Workspace> then has no runtime this version of SmithAgents can open."
  pub fn no_runtime_left_text(workspace: &str) -> String;
  /// `remove_text`: `remove_runtime_text`, and after it `no_runtime_left_text` when this runtime
  /// is the only one of its Workspace this version can use (and the Workspace has another, kept).
  pub struct RuntimeRowVm { /* plus */ pub remove_title: String, pub remove_text: String }

  // views/workspaces/mod.rs
  pub enum PageEvent { /* plus */
      /// The question's `Remove`, asked from a runtime's menu: `runtime` leaves Workspace `workspace`.
      RemoveRuntime { workspace: WorkspaceId, runtime: RuntimeRef },
  }
  /// The variant's name and the ids it holds, never a name, a place or a check's target.
  impl fmt::Debug for PageEvent;      // replaces the derive
  pub struct Busy { /* plus */
      /// The listed runtime the check or the steps under way are of; `None`: none runs, or it is the New form's check.
      pub operation_of: Option<(WorkspaceId, RuntimeId)> }

  // app_root.rs
  impl AppRoot {
      /// Takes `runtime` out of Workspace `workspace` and saves the list through the store that
      /// loaded it; the page lists the Workspaces again, and the open Workspace's card is given
      /// it anew. Only the list changes: no daemon is stopped, no `ssh` runs, nothing on disk
      /// but `app-workspaces.json` is touched (its folder, its daemon's home, `app-state.json`
      /// and everything on another machine stay). Refused, changing nothing:
      /// - in an app process that does not hold the app home's lock (`LIST_READ_ONLY_TEXT`);
      /// - the runtime the shell shows (`SHOW_ANOTHER_FIRST`);
      /// - while an operation of that very runtime runs, a check or steps (`ONE_OPERATION_TEXT`);
      /// - the list's own refusals: no longer listed (`NOT_LISTED_TEXT`, `RUNTIME_NOT_LISTED_TEXT`),
      ///   the built-in Workspace's first runtime (`BUILT_IN_RUNTIME_STAYS_TEXT`, private: "The
      ///   built-in Workspace's first runtime is this computer and cannot be removed."), the last
      ///   one (`LAST_RUNTIME_TEXT`), a next one that cannot take the first place.
      /// A save that fails puts the runtime back where it was and answers `save_failed_text`.
      pub fn remove_runtime(&mut self, workspace: &WorkspaceId, runtime: &RuntimeRef,
                            cx: &mut Context<Self>) -> Result<(), String>;
  }

  // app_root/runs.rs
  impl AppRoot {
      /// Whether the check or the steps under way are of the listed runtime `runtime` of `workspace`.
      pub(super) fn operation_is_of(&self, workspace: &WorkspaceId, runtime: &RuntimeId) -> bool;
  }
  ```
- **`Remove…` in a runtime's menu** (`RuntimeMenuVm::remove`), after `Edit…` and before the daemon's separator: not in the menu of the built-in Workspace's first runtime; in every other runtime's, usable or kept, so a kept runtime's menu is `Remove…` alone and its button is drawn. Disabled, with its line above the items (`reason`), by the first of these that holds: it is its Workspace's only runtime (`LAST_RUNTIME_TEXT`); it is the runtime the shell shows (`SHOW_ANOTHER_FIRST`); it is the first and the next cannot take the first place (`NEXT_CANNOT_STAND_FIRST_TEXT`). And, by the page as it draws the menu, while the check or the steps under way are of that very runtime (`Busy::operation_of`): `Remove…` is then disabled with no line of its own, because that menu already says `ONE_OPERATION_TEXT` over the daemon's items (such a runtime is always on another machine).
- **Removing the only usable runtime of a Workspace that is not open** is allowed (D10 allows a Workspace none of whose runtimes this version can use; nothing is lost): the question's text then ends with `no_runtime_left_text`, and afterwards the Workspace has no `Open`, is not in the card's menu, and can be renamed, removed or given a runtime with `Add runtime…`.
- **The question** is the Workspace's question's kind (`confirm_remove`, its ids, Cancel focused, Enter is Cancel, Escape dismisses it and only it), with `remove_runtime_title` and `remove_runtime_text`; its `Remove` says `PageEvent::RemoveRuntime` with the row's `target`. A failed remove shows above the rows as a Workspace's does (`remove_failed`).
- A removal changes no element id of the rows that stay, and a kept runtime after it is shown by its place as it is then ("Runtime 3" becomes "Runtime 2").
- What keeps running: a Workspace's `Remove…` and its question (`the_remove_question_gives_the_focus_back_to_the_open_form`, `the_remove_question_names_each_runtime_when_there_are_several`); the daemon's items after it.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_runtimes_menu_offers_remove_by_the_designs_rules() {
      // Main (built in): [This computer, build box]; Studio, open at Laptop: [Laptop, build box 2, "far" (kept, with an id)];
      // Lab: [one ssh runtime]; Annex: [Laptop 2, an item with no id (kept)]
      let menu = |workspace: usize, row: usize| rows[workspace].runtimes[row].menu;
      assert_eq!(menu(0, 0).remove, None, "the built-in Workspace's first runtime is never removed");
      assert_eq!((menu(0, 1).remove, menu(0, 1).reason), (Some(true), None));
      assert_eq!((menu(1, 0).remove, menu(1, 0).reason), (Some(false), Some("Show another runtime of this Workspace first, or open another Workspace.")));
      assert_eq!(menu(1, 1).remove, Some(true), "a runtime of the open Workspace that is not shown");
      assert_eq!(menu(1, 2), RuntimeMenuVm { edit: false, remove: Some(true), reason: None, daemon: false });
      assert_eq!((menu(2, 0).remove, menu(2, 0).reason),
                 (Some(false), Some("A Workspace has at least one runtime. Add another runtime first, or remove the Workspace.")));
      assert_eq!((menu(3, 0).remove, menu(3, 0).reason),
                 (Some(false), Some("The next runtime of this Workspace cannot take the first place in this version of SmithAgents. Remove that one first.")));
      assert_eq!(menu(3, 1).remove, Some(true));
  }

  #[test]
  fn the_question_before_a_runtime_is_removed_says_what_stays() {
      assert_eq!(remove_runtime_title("build box", "Studio"), "Remove build box from Studio?");
      assert_eq!(remove_runtime_text(&here, Path::new("/path/to/folder")),
          "Its folder, /path/to/folder, stays on disk with its intents and chats. Work it has queued keeps running until it is done. \
           Adding This computer to this Workspace again uses that folder again.");
      assert_eq!(remove_runtime_text(&build_box, Path::new("/path/to/folder")),
          "The daemon and everything in ~/.smithagents on dev@build.example stay as they are. The daemon keeps running there until you stop it. \
           Adding that machine and folder again brings its agents and intents back.");
      assert_eq!(remove_runtime_text(&kept, Path::new("/path/to/folder")), "Nothing on disk is deleted.");
      // The rows carry them: rows[1].runtimes[1].remove_title == "Remove build box 2 from Studio?", and Laptop's text names
      // workspace_folder(app_home, Studio), the app home for a runtime of Main.
  }

  // crates/app/tests/several_runtimes.rs
  #[gpui_kit::test]
  fn removing_a_runtime_asks_first_and_takes_it_out_of_the_list_only(cx: &mut TestAppContext) {
      // Studio open at Laptop, with build box and gpu box; scripted remote. The page; build box's menu:
      assert_eq!(menu_lines(cx, window), ["Edit…", "Remove…", "Check the machine", "Upgrade…", "Restart daemon…", "Reinstall daemon…", "Show daemon log"]);
      choose_in_menu(cx, window, "Remove…");
      assert_eq!(label(cx, window, REMOVE_TITLE_ID), "Remove build box from Studio?");
      assert!(label(cx, window, REMOVE_DESCRIPTION_ID).starts_with("The daemon and everything in ~/.smithagents on dev@build.example stay as they are."));
      assert!(has_focus(cx, window, REMOVE_CANCEL_ID));
      press(cx, window, "enter");
      assert_eq!(read_json(&list_path), before, "Enter is Cancel");
      // Again, and Remove (REMOVE_CONFIRM_ID):
      let studio = &read_json(&list_path)["workspaces"][1];
      assert_eq!(studio["more_runtimes"].as_array().unwrap().len(), 1);
      assert_eq!(studio["more_runtimes"][0]["id"], GPU_RUNTIME);
      assert!(!drawn(cx, window, runtime_row_id(&id(STUDIO), BUILD_BOX_RUNTIME)));
      assert!(drawn(cx, window, runtime_row_id(&id(STUDIO), GPU_RUNTIME)), "the row that stays keeps its id");
      assert!(scripted.asked().is_empty(), "nothing was asked of any machine");
      assert_eq!(current_shell(cx, &root), shell_before, "the shell, its tabs and its link are as they were");
      assert_eq!(fs::read(studio_folder.join("app-state.json")).unwrap(), state_before, "the app's state is not touched");
      assert!(studio_folder.is_dir());
      // Laptop's Remove… is disabled (it is shown); after show_runtime(gpu box), Laptop's Remove… removes the first runtime:
      // "runtime" is gpu box's object with its own "id", there is no more_runtimes, and Studio's folder and every file in it
      // are as they were (the list of its files, with their bytes, before and after).
  }

  #[gpui_kit::test]
  fn a_remove_confirmed_after_the_list_changed_removes_only_what_was_asked(cx: &mut TestAppContext) {
      // Lab (not open): [Laptop 2, build box (R1), an ssh item without an id, another ssh item without an id].
      // The menu of the first kept row ("Runtime 3"): Remove…; its question is open.
      // Meanwhile root.remove_runtime(&lab, &RuntimeRef::Id(R1)) through cx.update_window: every place shifted.
      click(cx, window, REMOVE_CONFIRM_ID);
      assert_eq!(label(cx, window, REMOVE_ERROR_ID), "That runtime is no longer in the list.");
      assert_eq!(read_json(&list_path)["workspaces"][2]["more_runtimes"].as_array().unwrap().len(), 2, "both kept items are there");
      // Its menu now ("Runtime 2"): Remove… removes that item and no other; the last kept item is in the file byte for byte.
      // A question open on a runtime with an id while another runtime is removed: its Remove removes the one it named.
  }

  #[gpui_kit::test]
  fn what_must_stay_is_not_removed_whatever_asks(cx: &mut TestAppContext) {
      // Through cx.update_window, each Err and the file as it was:
      // root.remove_runtime(&studio, &shown): "Show another runtime of this Workspace first, or open another Workspace.";
      // Main's first: "The built-in Workspace's first runtime is this computer and cannot be removed.";
      // Lab's only runtime: "A Workspace has at least one runtime. Add another runtime first, or remove the Workspace.";
      // a runtime whose check is held (scripted.hold(Asked::CheckMachine)): "Wait for the steps under way to end.", and on the
      // page its menu's Remove… is disabled meanwhile while another runtime's Remove… is not; after it ended, enabled, and Ok;
      // open_with(.., list_read_only: true): LIST_READ_ONLY_TEXT.
      // A list that cannot be saved (block_the_list): Err(save_failed_text), and the runtime is listed where it was.
  }

  #[gpui_kit::test]
  fn a_runtime_this_version_cannot_use_has_remove_alone(cx: &mut TestAppContext) {
      // Studio: [Laptop, {"id": R2, "kind": "orbital", "name": "far", "zone": [1, 2]}]: its menu reads ["Remove…"];
      // the question: "Remove far from Studio?" / "Nothing on disk is deleted."; Remove: the file has no more_runtimes.
      // The menu is reached by Tab and opened by Enter; its button is named "far menu, a runtime of Studio".
      // Lab (not open): [Laptop 2, "far" kept]. Laptop 2's Remove…: its question's text ends
      // " Lab then has no runtime this version of SmithAgents can open."; Remove: Lab's card has no Open and the card's menu no Lab.
      // Studio's build box (Studio has Laptop too): its question does not hold that sentence.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test several_runtimes remov 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. `remove_runtime` logs `tracing::info!(workspace = %workspace, "removing a runtime from the list; nothing else is touched")` and, for a `RuntimeRef::Id`, its id; never the `RuntimeRef`'s place value or a name.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a runtime is removed from its Workspace, after a question that says what stays`.

---

### Task 7: "Add runtime…", and the rules of a runtime's place

A Workspace's menu adds a runtime with the form group the New form uses; the same rules hold wherever a runtime's place is set (New, Add, Edit); the page's sentence and the New form's caption say that a Workspace has runtimes.

Tests: pure (`crates/app/tests/workspace_vm.rs`), headless (`crates/app/tests/several_runtimes.rs`, `crates/app/tests/another_machine.rs`).

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (the texts, `FormField`, `place_refused_text`, `WorkspaceMenuVm`, `WorkspaceRowVm`), `crates/app/src/views/workspaces/form.rs` (`FormKind::AddRuntime`, `WorkspaceForm::add_runtime`, the runtime's group, `read`, `render`), `crates/app/src/views/workspaces/mod.rs` (`PageEvent::AddRuntime`, `open_add_runtime`, `form_refused`, the Workspace menu's item, ids), `crates/app/src/app_root.rs` (`add_runtime`; `create_workspace` and `edit_runtime` refuse a taken place; `on_page_event`)
- Modify, to the new shape with behaviour unchanged: the tests that build a `WorkspaceMenuVm` or a `WorkspaceRowVm` (`workspace_vm.rs`'s `menu` and `row` helpers)
- Modify, limited to the sentence or the place: the tests that assert `PAGE_INTRO`'s old text (`the_page_says_what_a_workspace_is` and any other the search finds), and any test of the plan before this one that creates, through the New form, a second runtime on a destination, SSH port and folder the list already holds (it takes another folder, `~/second`; list the files in the report)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/several_runtimes.rs`

**Interfaces:**
- Consumes: Task 1's `add_runtime`, `place_refused`, `PlaceRefused`, `AddRefused`, `MAX_RUNTIMES`; Task 5's `runtime_name_refused`, `shown_names`; the plan before this one's `AppRoot::ask_about` (Install's question), `WorkspacesPage::show_form_check`, `check_form`, the New form's `Check the machine` and its busy rule; `make_workspace_folder`.
- Produces:
  ```rust
  // workspace_vm.rs
  pub const PAGE_INTRO: &str = "A Workspace groups repositories, agents, queues and routines in this app. \
       Its agents run on its runtimes: this computer, and other machines you add.";
  pub const FIRST_RUNTIME_CAPTION: &str = "First runtime";
  pub const MORE_RUNTIMES_LATER_TEXT: &str = "You can add more runtimes later.";
  pub const ADD_RUNTIME_ITEM: &str = "Add runtime…";
  pub const ADD_RUNTIME_BUTTON: &str = "Add runtime";
  pub const MAX_RUNTIMES_TEXT: &str = "A Workspace has at most 16 runtimes.";
  pub const THIS_COMPUTER_TAKEN_TEXT: &str = "This computer is already a runtime of this Workspace.";
  /// "Add a runtime to <Workspace>".
  pub fn add_runtime_title(workspace: &str) -> String;
  /// Where a refusal of a runtime shows in its form.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum FormField { RuntimeName, Where, Destination, Home, Buttons }
  /// `refused`'s sentence for a runtime at `place` ("Names and texts"), and the field it shows
  /// under: TooMany (Buttons), ThisComputerTaken (Where), MachineTaken (Destination: "<destination>
  /// is already a runtime of this Workspace."), DaemonTaken (Home: "<folder> on <destination> is
  /// already the runtime <runtime> of <Workspace>. A daemon belongs to one Workspace: choose
  /// another folder on that machine.", the runtime and its Workspace as `list` shows them).
  pub fn place_refused_text(list: &WorkspaceList, refused: &PlaceRefused, place: &Place) -> (FormField, String);
  pub struct WorkspaceMenuVm { /* plus */
      /// `ADD_RUNTIME_ITEM`, always in the menu, between Rename… and Remove…: whether it is enabled.
      pub add_runtime: bool,
      /// The line above it when it is disabled: `MAX_RUNTIMES_TEXT`.
      pub add_reason: Option<&'static str> }
  pub struct WorkspaceRowVm { /* plus */
      /// A usable runtime of it is this computer: the Add form's "This computer" is then disabled.
      pub has_this_computer: bool }

  // views/workspaces/mod.rs
  pub enum PageEvent { /* plus */
      /// The Add form's `Add runtime`: a runtime named `name` (checked; `None` when blank) at
      /// `place` (each field checked) for Workspace `workspace`.
      AddRuntime { workspace: WorkspaceId, name: Option<String>, place: Place } }
  // `PageEvent`'s `Debug` (Task 6) gains its arm: "AddRuntime" and the Workspace's id, never the name or the place.
  pub const RUNTIME_GROUP_ID: &str = "workspace-runtime-group";
  pub const RUNTIME_GROUP_NOTE_ID: &str = "workspace-runtime-group-note";
  pub const WHERE_LOCAL_REASON_ID: &str = "workspace-where-local-reason";
  pub const ADD_RUNTIME_ID: &str = "workspace-add-runtime";            // the Add form's primary button
  impl WorkspacesPage {
      /// The Add form of Workspace `workspace`, as the cards last given hold it: "Add a runtime to
      /// <its name>", the runtime's group, `Add runtime` and `Cancel`. It takes the place of
      /// another form; the Add form of that Workspace already open stays, with what was typed,
      /// and takes the focus. A Workspace no longer listed opens nothing.
      pub fn open_add_runtime(&mut self, workspace: &WorkspaceId, window: &mut Window, cx: &mut Context<Self>);
      /// The open form stays, with `text` under `field` (`Buttons`: under its buttons, as `form_failed`).
      pub fn form_refused(&mut self, field: FormField, text: String, cx: &mut Context<Self>);
  }

  // app_root.rs
  impl AppRoot {
      /// Adds to Workspace `workspace` a runtime named `name` (checked and trimmed again; blank or
      /// `None` is no name) at `place`, saves the list, and answers the new runtime's id; the
      /// page lists the Workspaces again and the open Workspace's card is given it anew. The
      /// shell, its link and the runtime it shows are not touched; no `ssh` runs. For this
      /// computer the Workspace's folder is made when it is missing (`make_workspace_folder`),
      /// and is the daemon's home as it stands, with what it holds (D13). Refused, the list as it
      /// was: no app home lock (`LIST_READ_ONLY_TEXT`); a list that cannot be written; a name or
      /// a value the checks refuse; a place the list refuses (`place_refused_text`'s sentence); a
      /// shown name another runtime of the Workspace has (`runtime_name_refused(.., None, ..)`); a
      /// folder that cannot be made (`folder_failed_text`); a save that fails (`save_failed_text`;
      /// a folder this call made, still empty, is removed again, as a create's is).
      pub fn add_runtime(&mut self, workspace: &WorkspaceId, name: Option<String>, place: Place,
                         window: &mut Window, cx: &mut Context<Self>) -> Result<RuntimeId, String>;
  }
  ```
- **The runtime's group** (seam 12) is one element, built once, in both forms (`RUNTIME_GROUP_ID`): `Runtime name`, the choice `Runtime` (`This computer` or `Another machine, over SSH`), and for the second the SSH fields, `Check the machine` and its list, exactly as built. In the New form it is a `Role::Group` named and captioned `First runtime`, with `You can add more runtimes later.` under the caption (`RUNTIME_GROUP_NOTE_ID`). In the Add form it has no caption and no role of its own: the form, named by its title, is its group. Wherever the built code asks whether the form is the New form to decide if it has that group (`show_form_check`, the check's button, its busy line, `Create` disabled for another machine while an operation runs), it asks `has_runtime_group()` (New or Add); `is_new` stays for what is the New form's alone.
- **The Add form.** `This computer` is selected when the Workspace has none; when it has one, that choice is drawn disabled, no Tab stop, with `THIS_COMPUTER_TAKEN_TEXT` under it (`WHERE_LOCAL_REASON_ID`, also its accessible description), and `Another machine, over SSH` is selected. Its name is checked against the Workspace's runtimes' shown names as the Edit form's is, with `runtime_name_refused(others, None, shown)`; it follows the cards given anew (a Workspace no longer listed closes it; `others` and the disabled choice are taken anew). Enter in a field is `Add runtime`.
- **The root, for `PageEvent::AddRuntime`, `Create` and `EditRuntime`**: before it acts, it asks the list (`place_refused(Some(workspace), None, ..)`, `place_refused(None, None, ..)`, `place_refused(Some(workspace), Some(runtime), ..)`), and a refusal goes to the page with `form_refused(field, text)`. `create_workspace`, `edit_runtime` and `add_runtime` refuse the same by themselves, with the same sentence, whatever a caller sends. After a saved add the form closes; for another machine the root then asks Install's question for the new runtime (`ask_about(workspace, &runtime, InstallKind::Install, ..)`), whose Cancel leaves the runtime listed and whose Install runs the steps the plan before this one built.
- **A Workspace's menu**: `Rename…`, `Add runtime…`, `Remove…`. `Add runtime…` is on every Workspace, the open one and the built-in one too; disabled, under `MAX_RUNTIMES_TEXT`, when it has 16 runtimes or more.
- What keeps running: the New form creates as before (`creating_a_workspace_makes_its_folder_and_saves_it_then_opens_it`, `a_new_workspace_whose_runtime_is_another_machine_is_saved_then_opened`, `the_form_refuses_under_each_field_and_sends_nothing`, the plan before this one's `a_new_workspace_on_another_machine_asks_then_installs_then_connects` and `a_folder_that_is_not_smithagents_own_is_said_before_create`); its element ids are unchanged, the group's is added around them.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn each_refusal_of_a_place_has_the_designs_sentence_and_its_field() {
      // Studio: Laptop, "build box" on dev@build.example; Lab: one runtime on dev@gpu.example, ~/.smithagents
      let text = |refused: PlaceRefused, place: &Place| place_refused_text(&list, &refused, place);
      assert_eq!(text(PlaceRefused::TooMany, &Place::ThisComputer), (FormField::Buttons, "A Workspace has at most 16 runtimes.".into()));
      assert_eq!(text(PlaceRefused::ThisComputerTaken, &Place::ThisComputer), (FormField::Where, "This computer is already a runtime of this Workspace.".into()));
      assert_eq!(text(PlaceRefused::MachineTaken, &build_example), (FormField::Destination, "dev@build.example is already a runtime of this Workspace.".into()));
      assert_eq!(text(PlaceRefused::DaemonTaken { workspace: id(STUDIO), runtime: runtime_id(R1) }, &build_example),
          (FormField::Home, "~/.smithagents on dev@build.example is already the runtime build box of Studio. \
                             A daemon belongs to one Workspace: choose another folder on that machine.".into()));
      assert_eq!(add_runtime_title("Studio"), "Add a runtime to Studio");
      assert_eq!(PAGE_INTRO, "A Workspace groups repositories, agents, queues and routines in this app. Its agents run on its runtimes: this computer, and other machines you add.");
  }

  #[test]
  fn a_workspaces_menu_adds_a_runtime_until_it_has_sixteen() {
      assert_eq!(rows[1].menu, WorkspaceMenuVm { rename: true, remove: Some(false), reason: Some(OPEN_ANOTHER_FIRST), add_runtime: true, add_reason: None });
      assert!(rows[0].menu.add_runtime, "the built-in Workspace too");
      // sixteen runtimes: add_runtime false, add_reason Some("A Workspace has at most 16 runtimes.")
      assert_eq!((rows[1].has_this_computer, rows[2].has_this_computer), (true, false));
  }

  // crates/app/tests/several_runtimes.rs
  #[gpui_kit::test]
  fn a_runtime_is_added_to_the_open_workspace_and_nothing_else_changes(cx: &mut TestAppContext) {
      // Lab open, its one runtime on dev@gpu.example ("gpu box"); no_remote. The page; Lab's menu:
      assert_eq!(menu_lines(cx, window), ["Open another Workspace first.", "Rename…", "Add runtime…", "Remove…"]);
      choose_in_menu(cx, window, "Add runtime…");
      assert_eq!(label(cx, window, FORM_TITLE_ID), "Add a runtime to Lab");
      assert!(!drawn(cx, window, NAME_INPUT_ID), "no Workspace name in it");
      assert!(chosen(cx, window, WHERE_ID).contains("This computer"));
      fill(cx, window, RUNTIME_NAME_INPUT_ID, "Laptop");
      click(cx, window, ADD_RUNTIME_ID);
      assert!(!drawn(cx, window, FORM_ID), "saved: the form closed");
      let lab = &read_json(&list_path)["workspaces"][1];
      assert_eq!(lab["runtime"], before["workspaces"][1]["runtime"], "its first runtime is as it was");
      assert_eq!(lab["more_runtimes"].as_array().unwrap().len(), 1);
      assert_eq!((&lab["more_runtimes"][0]["kind"], &lab["more_runtimes"][0]["name"]), (&json!("local"), &json!("Laptop")));
      assert_eq!(current_shell(cx, &root), shell_before, "the shell and what it shows are untouched");
      assert_eq!(root.read_with(cx, |root, _| root.shown_runtime().to_string()), LAB);
      assert!(!dialog_open(cx, window), "this computer asks nothing");
      // The card of Lab on the page lists "Runtimes": "gpu box · dev@gpu.example", "Laptop · This computer".
  }

  #[gpui_kit::test]
  fn adding_a_runtime_on_another_machine_saves_it_then_asks_to_install(cx: &mut TestAppContext) {
      // Studio open at Laptop; scripted remote. Add runtime…, Another machine, destination dev@build.example, name "build box":
      // Check the machine works from this form as from the New form (its list shows under the SSH fields);
      click(cx, window, ADD_RUNTIME_ID);
      assert_eq!(read_json(&list_path)["workspaces"][1]["more_runtimes"][0]["destination"], "dev@build.example", "saved before the question");
      assert_eq!(label(cx, window, DAEMON_QUESTION_TITLE_ID), "Install the daemon on build box?");
      assert!(!label(cx, window, DAEMON_QUESTION_TEXT_ID).contains("chat tabs"), "the runtime shown is another: nothing of this window closes");
      click(cx, window, DAEMON_QUESTION_CANCEL_ID);
      assert_eq!(scripted.times(Asked::Copy), 0);
      assert_eq!(read_json(&list_path)["workspaces"][1]["more_runtimes"].as_array().unwrap().len(), 1, "Cancel leaves it listed");
      // Again on another destination, and Install: the steps panel titled "Installing on <name>"; the shell is the same entity throughout.
      // While that run is held, Add runtime with "Another machine, over SSH" is disabled, under "Wait for the steps under way to end.".
  }

  #[gpui_kit::test]
  fn this_computer_is_offered_once_per_workspace(cx: &mut TestAppContext) {
      // Studio (it has Laptop): Add runtime…:
      assert!(disabled(cx, window, WHERE_LOCAL_ID));
      assert_eq!(label(cx, window, WHERE_LOCAL_REASON_ID), "This computer is already a runtime of this Workspace.");
      assert!(chosen(cx, window, WHERE_ID).contains("Another machine, over SSH"));
      // root.add_runtime(&studio, None, Place::ThisComputer) through cx.update_window: Err(that sentence), the file as it was.
      // After Laptop is removed (the root shows build box first): Add runtime… offers This computer again, and adding it
      // makes no new folder: Studio's folder and the files in it are the ones it had (D13), the new runtime has a new id.
  }

  #[gpui_kit::test]
  fn a_machine_and_a_daemon_are_each_one_runtime(cx: &mut TestAppContext) {
      // Studio has build box (dev@build.example, ~/.smithagents); Lab has gpu box (dev@gpu.example, ~/.smithagents).
      // Add to Studio, destination dev@build.example, folder ~/second:
      assert_eq!(label(cx, window, DESTINATION_ERROR_ID), "dev@build.example is already a runtime of this Workspace.");
      // destination dev@gpu.example, folder ~/.smithagents:
      assert_eq!(label(cx, window, HOME_ERROR_ID), "~/.smithagents on dev@gpu.example is already the runtime gpu box of Lab. \
          A daemon belongs to one Workspace: choose another folder on that machine.");
      // folder ~/second: saved. Each refusal goes once its field changes, and nothing was written while one showed.
      // The New form, a first runtime on dev@gpu.example and ~/.smithagents: the same sentence under its folder, nothing created.
      // Edit… of Lab's gpu box (Lab not open), destination dev@build.example and folder ~/.smithagents: the sentence naming
      // "build box of Studio" under the folder; its HTTPS port alone changed: saved.
  }

  #[gpui_kit::test]
  fn a_second_runtime_with_the_same_default_name_must_be_named(cx: &mut TestAppContext) {
      // Studio has an unnamed runtime on dev@build.example. Add: dev@build.example, SSH port 2222, folder ~/second, no name:
      assert_eq!(label(cx, window, RUNTIME_NAME_ERROR_ID), "Another runtime of this Workspace is shown as dev@build.example. Give this one another name.");
      assert!(has_focus(cx, window, RUNTIME_NAME_INPUT_ID), "the first field refused takes the focus");
      fill(cx, window, RUNTIME_NAME_INPUT_ID, "build box 2");
      click(cx, window, ADD_RUNTIME_ID);
      // saved, with "name": "build box 2" and "port": 2222
  }

  #[gpui_kit::test]
  fn the_new_form_captions_its_first_runtime(cx: &mut TestAppContext) {
      assert_eq!(name(cx, window, RUNTIME_GROUP_ID), "First runtime");
      assert_eq!(label(cx, window, RUNTIME_GROUP_NOTE_ID), "You can add more runtimes later.");
      assert_eq!(label(cx, window, INTRO_ID), "A Workspace groups repositories, agents, queues and routines in this app. Its agents run on its runtimes: this computer, and other machines you add.");
      // Tab goes Name, Runtime name, This computer, …, Cancel, Create Workspace, as before.
  }

  #[gpui_kit::test]
  fn an_add_that_cannot_be_kept_adds_nothing(cx: &mut TestAppContext) {
      // list_read_only: Add runtime: LIST_READ_ONLY_TEXT under the buttons, the file as it was.
      // block_the_list: "Could not save the list of Workspaces: …" under the buttons; the page lists what it listed.
      // A Workspace with sixteen runtimes: its menu's Add runtime… is disabled under "A Workspace has at most 16 runtimes.";
      // root.add_runtime there: Err(that sentence).
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test several_runtimes add 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. `add_runtime` logs `tracing::info!(workspace = %workspace, runtime = %id, "adding a runtime on this computer")` or "… on another machine", and nothing typed.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a runtime is added to a Workspace, with the rules of where a runtime may be`.

---

### Task 8: The Runtime selector

Under the Workspace selector, the runtime's line stays a line while the open Workspace has one runtime this version can use, and is a menu button when it has two or more: it lists them, switches the runtime shown, and reaches "Add runtime…" and the page. It carries the runtime's popover (by hover and by keyboard focus) and the held queue's mark, as the line does.

Tests: pure (`crates/app/tests/workspace_vm.rs`), headless (`crates/app/tests/several_runtimes.rs`).

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (`SelectorVm`, `SelectorRowVm`, `selector_vm`, `RUNTIMES_ITEM`; `CardVm::{selector, runtime_initial}`), `crates/app/src/views/workspaces/card.rs` (the selector in both pane modes, its menu, its ids; the module's doc), `crates/app/src/views/workspaces/mod.rs` (the new ids' re-export), `crates/app/src/app_root.rs` (`show_page_with_add_runtime`)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/several_runtimes.rs`

**Interfaces:**
- Consumes: Task 3's `AppRoot::show_runtime`, `card_vm(workspace, shown, ..)`, `WorkspaceCard`'s `shown`; Task 5's `shown_names` and row keys; Task 7's `WorkspacesPage::open_add_runtime`, `ADD_RUNTIME_ITEM`; the card's popover, its `info_focus` and `InfoState`, `CARD_RUNTIME_ID`, `CARD_RUNTIME_MARK_ID`, as built.
- Produces:
  ```rust
  // workspace_vm.rs
  pub const RUNTIMES_ITEM: &str = "Runtimes…";
  /// One runtime in the Runtime selector's menu.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct SelectorRowVm {
      /// As the page's row of it (`RuntimeRowVm::key`): what its element id carries.
      pub key: String,
      /// A usable runtime: its shown name. One this version cannot use: "<shown name> · <its
      /// sentence>" (`NEWER_KIND_TEXT` or `UNREADABLE_TEXT`).
      pub label: String,
      /// The runtime it switches to; `None`: drawn disabled, not choosable.
      pub runtime: Option<RuntimeId>,
      /// It is the runtime shown.
      pub checked: bool,
  }
  /// The Runtime selector as a menu: the Workspace's usable runtimes in their order, then its
  /// other runtimes in theirs.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct SelectorVm { pub rows: Vec<SelectorRowVm> }
  /// `Some` when `workspace` has two or more runtimes this version can use; `None`: the
  /// selector is the line, as built.
  pub fn selector_vm(workspace: &Workspace, shown: &RuntimeId) -> Option<SelectorVm>;
  pub struct CardVm { /* plus */
      pub selector: Option<SelectorVm>,
      /// The compact pane's runtime marker: `agent_initial` of the shown runtime's shown name.
      pub runtime_initial: String }

  // views/workspaces/card.rs
  /// Element id of the compact pane's runtime marker (two or more usable runtimes).
  pub const CARD_RUNTIME_MARKER_ID: &str = "workspace-runtime-marker";
  pub const ADD_RUNTIME_ITEM_ID: &str = "runtime-menu-add";
  pub const RUNTIMES_ITEM_ID: &str = "runtime-menu-page";
  /// "runtime-choice-<key>".
  pub fn runtime_choice_id(key: &str) -> ElementId;

  // app_root.rs
  impl AppRoot {
      /// The page, with the Add form of the open Workspace (the selector's "Add runtime…").
      pub fn show_page_with_add_runtime(&mut self, window: &mut Window, cx: &mut Context<Self>);
  }
  ```
- **One usable runtime:** everything of the card is as built (the line `CARD_RUNTIME_ID`, a keyboard stop that opens nothing; the compact card one marker).
- **Two or more:** `CARD_RUNTIME_ID` is a menu button in the line's place: the shown runtime's dot (the card's own status dot, the same token), its shown name where the line's text was, a caret, the held queue's mark at its end. Its accessible name is `CardVm::runtime_a11y_label` ("Runtime: build box, connected, queue held"), its description the popover's lines after the first, as the line's. A click, Enter or Space opens its menu, built as it opens from the root's list: one item per `SelectorRowVm` (`runtime_choice_id(key)`, the shown one checked, one that cannot be used disabled), a separator, `Add runtime…` (`ADD_RUNTIME_ITEM_ID`) and `Runtimes…` (`RUNTIMES_ITEM_ID`). A choice runs on the root after the menu's click (`window.defer`), outside any update of the shell, as the Workspace menu's does: a runtime, `AppRoot::show_runtime`; `Add runtime…`, `show_page_with_add_runtime`; `Runtimes…`, `AppRoot::show_page`.
- **The popover** (D28) hangs from the card as built and shows while the pointer rests on the selector, after the same delays, and while the selector has the keyboard's focus; never over either menu of the card (the selector's open menu sets `InfoState::menu_open` too), the start page or the annotator; Escape closes it. It says the shown runtime's lines, as built. The menu's rows carry no popover, no dot, no count and no word in this plan: only the runtime shown is connected.
- **The compact pane, two or more:** a second marker under the Workspace's (`CARD_RUNTIME_MARKER_ID`): the shown runtime's initial with its dot and, while its queue is held, the mark at its top right. It is a keyboard stop named `runtime_a11y_label`, opens the same menu and carries the popover and its description. The Workspace's marker is then named `CardVm::a11y_label` ("Workspace Studio, connected") and carries neither the popover nor the held mark. With one usable runtime the compact card is as built.
- Tab order, expanded: the Workspace's button, then the selector. The Workspace's dot and name are as built (both dots show the one connection there is).
- A runtime added to or removed from the open Workspace reaches the card as the Workspace anew (`set_workspace`, as built): the line becomes a button, or the button a line, on the next frame.
- What keeps running: every test of the card with one runtime (`the_card_says_the_workspace_and_its_runtime_apart`, `the_card_says_how_a_runtime_on_another_machine_is_reached`, `the_runtimes_popover_is_hidden_while_a_screenshot_is_annotated`, the popover's and the held mark's tests in `shell_ui.rs` and `limits` tests), unchanged.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_selector_is_a_line_for_one_usable_runtime_and_a_menu_for_several() {
      // Main: [This computer]; Lab: [gpu box, {"kind": "orbital"} kept]; Studio: [Laptop, {"id": R2, "kind": "orbital", "name": "far"},
      //        build box (R1), an ssh item with a refused port and no name (kept, "Runtime 4")]
      assert_eq!(selector_vm(&main, &first_of(&main)), None);
      assert_eq!(selector_vm(&lab, &first_of(&lab)), None, "one it can use: a runtime it cannot use does not make a menu");
      let rows = selector_vm(&studio, &runtime_id(R1)).unwrap().rows;
      assert_eq!(rows.iter().map(|row| (row.label.as_str(), row.runtime.is_some(), row.checked)).collect::<Vec<_>>(), [
          ("Laptop", true, false), ("build box", true, true),
          ("far · Needs a newer SmithAgents", false, false),
          ("Runtime 4 · This version of SmithAgents cannot read this runtime.", false, false)]);
      assert_eq!(rows[1].key, R1);
      let vm = card_vm(&studio, &runtime_id(R1), "build box", &Connection::Connected, None, None, true);
      assert!(vm.selector.is_some());
      assert_eq!(vm.runtime_initial, "B");
      assert_eq!(vm.runtime_a11y_label, "Runtime: build box, connected, queue held");
      assert_eq!(vm.a11y_label, "Workspace Studio, connected");
  }

  // crates/app/tests/several_runtimes.rs
  #[gpui_kit::test]
  fn the_runtime_selector_switches_the_runtime_shown(cx: &mut TestAppContext) {
      // Studio open at Laptop, with build box and a kept runtime "far"; offline_shells_at.
      assert_eq!(name(cx, window, CARD_RUNTIME_ID), "Runtime: Laptop, connected");
      click(cx, window, CARD_RUNTIME_ID);
      assert_eq!(menu_lines(cx, window), ["Laptop", "build box", "far · Needs a newer SmithAgents", "Add runtime…", "Runtimes…"]);
      // "Laptop" is checked; "far · …" is disabled: a click on it changes nothing and builds nothing.
      choose_in_menu(cx, window, "build box");
      assert_eq!(asked_last(&asked), (STUDIO.into(), BUILD_BOX_RUNTIME.into()));
      assert_eq!(name(cx, window, CARD_RUNTIME_ID), "Runtime: build box, connected");
      assert_eq!(name(cx, window, CARD_ID), "Workspace Studio, connected");
      assert_eq!(read_json(&studio_folder.join("app-state.json"))["shown_runtime"], BUILD_BOX_RUNTIME);
      // The chat tab that was open at Laptop is closed on the engine (closes(&host) grew by one), as a switch of Workspaces closes it.
      // The menu again: "build box" is checked. Main opened from the Workspace's menu: one runtime, CARD_RUNTIME_ID is the line
      // again (a click opens no menu).
  }

  #[gpui_kit::test]
  fn the_selector_is_worked_by_the_keyboard_and_carries_the_popover(cx: &mut TestAppContext) {
      // Tab from the Workspace's button reaches CARD_RUNTIME_ID: while it has the focus the popover shows
      assert!(drawn(cx, window, RUNTIME_INFO_ID));
      // (its first line "Runtime: Laptop"); Escape closes it and nothing else. Enter opens the menu: the popover is not
      // drawn over it; the arrow keys and Enter choose "build box": the shell is built again at it.
      // With the pointer: hover over the selector for OPEN_DELAY (advance_clock): the popover shows; it goes after the
      // pointer has left. A held queue (the model's limits status holds): CARD_RUNTIME_MARK_ID is drawn on the selector
      // and its name ends ", queue held".
  }

  #[gpui_kit::test]
  fn the_compact_pane_has_a_marker_for_the_runtime_shown(cx: &mut TestAppContext) {
      // Left pane compact; Studio with two usable runtimes:
      assert_eq!(name(cx, window, CARD_MARKER_ID), "Workspace Studio, connected");
      assert_eq!(name(cx, window, CARD_RUNTIME_MARKER_ID), "Runtime: Laptop, connected");
      // The runtime marker opens the same menu; choosing "build box" switches. Main (one runtime): no runtime marker,
      // and its one marker is named "Workspace Main, Runtime: This computer, connected", as built.
  }

  #[gpui_kit::test]
  fn the_selector_reaches_add_runtime_and_the_page(cx: &mut TestAppContext) {
      // Add runtime…: the page shows with the form "Add a runtime to Studio" focused; Escape, Escape returns.
      // Runtimes…: the page shows, no form.
      // On the page, a runtime added to Lab (open, one runtime) and Back: Lab's line is now a menu button listing both;
      // the added one removed again on the page: a line again.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test several_runtimes selector 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. The kit's menu button is the one the Workspace's button uses (`dropdown_menu_with_anchor`, `on_open_change`).

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a Runtime selector under the Workspace selector switches the runtime shown`.

---

### Task 9: The app's log over an add, a switch and a remove

Tests: a binary of its own with one test (`crates/app/tests/several_runtimes_log.rs`: a global subscriber at TRACE into a buffer, as `crates/app/tests/workspaces_root_log.rs` has one).

**Files:**
- Create: `crates/app/tests/several_runtimes_log.rs`
- Modify, each limited to a log line the test finds: whatever file of `crates/app/src` holds it

**Interfaces:**
- Consumes: everything this plan built. Produces: no product item.

- [ ] **Step 1: Write the test**
  ```rust
  #[gpui_kit::test]
  fn adding_switching_and_removing_log_no_name_destination_or_folder(cx: &mut TestAppContext) {
      // First: a line logged with tracing::info!("capture works") is in the buffer (the capture is proved).
      // Words of this binary's own (the plan before this one's log test uses "logged …"). A list written with a Workspace
      // "marked workspace name", its runtimes "marked runtime name" (this computer) and one on dev@marked-host.example with
      // the folder ~/marked-folder; a kept item {"kind": "marked-kind", "name": "marked kept name"} and a kept item without
      // an id; app-state.json with "shown_runtime": "marked-shown", "runtimes": {"marked-key": 1} and "bottom_tool": "marked-tool".
      // Through the page and the card, as a person: open it; Add runtime… typed as "marked typed name" on
      // dev@marked-typed.example, folder ~/marked-typed-folder, refused once for each rule (a taken machine, a taken daemon,
      // a taken name) and then saved; its Install question cancelled; the selector switched to it and back; Edit… of a runtime
      // not shown; Remove… of the added runtime, of the kept item without an id, and a remove refused.
      let text = captured.text().to_lowercase();
      for word in ["marked workspace name", "marked runtime name", "marked-host", "marked-folder", "marked-kind", "marked kept name",
                   "marked-shown", "marked-key", "marked-tool", "marked typed name", "marked-typed"] {
          assert!(!text.contains(word), "the log holds {word:?}");
      }
      // And it does hold the ids: the Workspace's and the added runtime's.
  }
  ```

- [ ] **Step 2: Run it** — `cargo test -p smithagents-app --test several_runtimes_log 2>&1 | tail -20`. It fails where a line of this plan, or a built one on these paths, holds one of the words.

- [ ] **Step 3: Change each line it finds** to ids, a kind and fixed words ("What the app logs"). When it passes at once, say so in the report with the words it searched: the test stays.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `test(app): adding, switching and removing a runtime log nothing a person typed`.

---

### Task 10: The guide

Tests: none of its own; the vocabulary test reads the guide.

**Files:**
- Modify: `docs/workspaces.md`; `docs/limits.md` and `docs/plugins.md` only where a sentence says a Workspace has one runtime, or that the first is the one used

**The guide**, in its voice, each sentence checked against the code before it is written, every quoted text the code's (`dev@build.example`, `/path/to/...`, nothing personal):
- **The opening**: the paragraph "This version uses a Workspace's first runtime only. …" goes. In its place: a Workspace can have several runtimes, this computer once and other machines; the app shows one of them at a time and is connected to that one alone; each has its own daemon, limits, sign-ins, secrets, repositories and queue, and nothing is added up across them.
- **The card and the start page**: the Runtime selector (a line for one runtime this version can use, a menu for two or more; what the menu lists; a runtime this version cannot use is dimmed with its sentence; "Add runtime…" and "Runtimes…"; the compact pane's second marker; the keyboard; the names for assistive technology; the popover and the held mark on the selector). **Switching the runtime shown** builds the window's panes again for that runtime, as opening another Workspace does: the chat tabs close and open again from the agents list, no daemon is stopped, and the Workspace remembers the runtime it showed. The page's sentence in its new words. The rows: the bullet "Two or more" loses "The first is the one this version uses; …". The menus' table: a Workspace's `Rename…`, `Add runtime…` (disabled under "A Workspace has at most 16 runtimes."), `Remove…`; a runtime's `Edit…`, `Remove…` and, for another machine, the daemon's items; a runtime this version cannot use, `Remove…` alone. **Edit…**: a runtime the app does not show is edited freely; the one it shows keeps how it is reached, under "Show another runtime of this Workspace first, or open another Workspace."
- **A runtime's name** (`## A runtime's name`): one sentence for both of the first plan's omissions: a character that draws nothing is taken out of a name too (it becomes a space between words, and a joined emoji is shown as its parts), and a name edited by hand in the file is kept by a Save that leaves it as shown. Then: names differ within a Workspace; a second runtime on the same destination must be named when it is added; two that already read alike (a list written by hand) can each still be edited, and are told apart once one is renamed.
- **A new Workspace**: "First runtime", "You can add more runtimes later."
- **Adding a runtime** (new section, after "A new Workspace"): where (a Workspace's menu, the selector); the form; what is refused and each sentence (this computer once, a machine once per Workspace, a daemon in one Workspace, sixteen, a name already shown); for another machine it is saved and then asks to install, and Cancel leaves it listed; the new runtime's daemon starts empty; adding never disturbs the runtime shown.
- **Removing a runtime** (new section, before "Removing a Workspace"): the question and its three texts; it deletes and stops nothing, and what keeps running where (the section's words for a Workspace, per runtime); what cannot be removed and why, each sentence; the first runtime removed: the next takes its place; "This computer" added again uses the Workspace's folder again, with what it holds; how to stop a daemon by hand ("Switching and quitting"). Removing the only runtime of a Workspace that this version can use is allowed when the Workspace is not open: the question says "… then has no runtime this version of SmithAgents can open.", and the Workspace is then listed without **Open** until a runtime is added.
- **Where the files are** and **The list's file**: `more_runtimes` as the app now writes it (the design's example); a runtime's id and which keeps the Workspace's; `app-state.json`: `shown_runtime`, `runtimes`, whose the two values at its top are, and that every key the app does not know is kept. **An older SmithAgents**: it opens each Workspace with its first runtime and keeps the others; saving `app-state.json` there forgets which runtime was shown and what was remembered for the other runtimes, and nothing else. `connect`: read and kept, and not acted on yet: this version connects to a runtime it shows whatever `connect` says.
- **What the plan before this one's guide says of a run** ("A runtime on another machine", "Switching and quitting"): every sentence that says the app does not connect to "the open Workspace's runtime" while steps work there is read again against the code and says the runtime **shown**; and that a Workspace with a runtime on that machine and folder is not opened, and the selector does not switch to such a runtime, until the steps end.
- **Not built / known gaps**: "Several runtimes in use." goes. Added: one runtime shown at a time (every runtime connected at once, the lists of the whole Workspace and "All runtimes" are not built); a switch closes the chat tabs; the runtime shown is not removed or reached another way until another is shown; a new name reaches a connection's sentences when the runtime is next shown or its Workspace opened; "Stop connecting" is not built; two entries that reach one daemon under two spellings are not caught; "Runtimes…" does not scroll to the Workspace's card.

- [ ] **Step 1: Write the guide's parts**, as above.

- [ ] **Step 2: Check them** against the code (every quoted sentence is the code's), against the design's sections they restate, and against the public-repository rule. No code changes in this task.

- [ ] **Step 3: Run the full check.** Expected: clean (the vocabulary test passes).

- [ ] **Step 4: Commit** — `docs: a Workspace with several runtimes, one shown at a time`.

---

## Decisions made while planning

Each: what, why, what it costs if wrong. Those marked **(to rule)** change what a person sees most and are named in the planner's reply.

1. **The base.** Planned against `main` with `feat/remote-runtimes` merged, which `main` does not have yet; its Tasks 1 to 8 were read as built and its Tasks 9 to 13 from their plan. Task 1's first step checks the names this plan uses. Cost if wrong: a name is used as the tree has it; a missing thing stops Task 1.
2. **Ten tasks**: the list, `app-state.json`, the root, the steps' hold, the rows, Remove, Add, the selector, the log, the guide. Each leaves the full check clean. Between Task 3 and Task 8 a second usable runtime is listed and nothing on screen switches to it yet (the root can); nothing false is said meanwhile.
3. **"Active" is "this version can use it".** The owner's condition for the selector is two or more active runtimes; the design makes "active" the app's own word (D29, "Stop connecting"), which is the third plan's, and says that before it every runtime is active. So here a runtime counts when it is usable, and `connect` is read, kept and not acted on, as in the first plan: a list a later version wrote with `"connect": false` on a runtime is connected to when that runtime is shown. Cost if wrong: honouring it now is one condition in `selector_vm` and `runtime_to_show`, but a file whose every runtime says `false` would then open nothing.
4. **(to rule) The runtime the shell shows is not removed: its `Remove…` is disabled under "Show another runtime of this Workspace first, or open another Workspace."** D35 says a runtime of the open Workspace can be removed, its tabs closing and its link stopping, with the selector falling back. A runtime that is not shown is removed freely, on the open Workspace too. For the one shown, this plan asks for one more step instead of closing a person's chat tabs from a question about a list; the third plan, which stops one link by itself, removes it in place. Why: the reading that keeps more of what a person has; the sentence is the design's own for the same runtime's SSH fields (D46). Cost if wrong: one more step for the owner; the fallback is `show_runtime` of the first usable runtime before the remove.
5. **What may take the first place** (the design left it to the builder): a usable runtime (but none while the Workspace's name is blank: the file's own rules would keep an `ssh` one as unreadable there and set the file aside for this computer), or a kept one that took an id and whose value is an object with a `kind` in text. A kept item without an id is excluded although an older app would keep it: read as `runtime` it would take its Workspace's id (D50's rule 3), become usable, and inherit the values at the top of `app-state.json`, which D50's rule 1 forbids. The refusal's sentence is the planner's. Cost if wrong: an owner must remove the unreadable item before the first runtime; nothing is lost.
6. **A runtime is found by `RuntimeRef`**: its id, or for a kept runtime without one its place together with what it holds. Why: a place alone names another runtime after a removal (seam 7). Element ids carry a key that no other runtime gets: the id, or a hash of a kept item's value with a number among identical items. A kept runtime is still shown as "Runtime N" by its place at that moment (D50). Cost if wrong: two kept items that hold exactly the same are told apart only by their number, which shifts when one of them goes; they are the same bytes.
7. **(to rule) The rules of a runtime's place hold wherever a place is set**: "Add runtime", the New form's first runtime, and an Edit that changes the destination, the SSH port or the folder. D11 and D12 speak of adding; on `main` two Workspaces can be created on one machine and folder, and an Edit can point a runtime at another's daemon. An Edit that leaves those three values as they are is never refused for them, so a list that already holds two (a hand edit, an older build) stays editable. Why: one daemon in two Workspaces shows the same agents in both, whichever form made it. Cost if wrong: a test of the plan before this one that creates a second runtime on a place the list already holds takes another folder (Task 7 names it); to narrow the rule to "Add runtime" is to drop two calls of `place_refused`.
8. **Two runtimes that read alike** (seam 8, and the first plan's last note 4): a name is refused only when the save would give the runtime a shown name another has **and** it did not have that name before (`runtime_name_refused`). Adding always refuses. Cost if wrong: two rows can go on reading alike until the owner renames one; the alternative blocked every Edit of either.
9. **`app-state.json`.** `shown_runtime` is read as a text and matched against ids, so `"all"` and anything else fall back without a rule of their own. Opening never writes it; only a choice in the selector does. Removing a runtime leaves the file as it is (its object in `runtimes` is never read again: ids are not reused). A `runtimes`, or a runtime's value in it, that is not an object is written over by the first save for that runtime. The older app's save is a literal in the test (its four keys), not a second frozen fixture: that writer is one `serde_json::to_vec_pretty` of four fields. Cost if wrong: a remembered choice is lost once.
10. **(to rule) The plan before this one's S1, with several runtimes.** A run holds the link of the runtime **shown** when it may reach the same daemon; a Workspace **any** of whose usable runtimes may reach it is not opened until the run ends (also when it would open at another of its runtimes); the selector does not switch to such a runtime; a held link's Workspace is opened again only when the same runtime is still shown. Why: the safe side of "no link meets a run", without reading each Workspace's `app-state.json` to learn where it would open. Cost if wrong: for the length of a run a Workspace with a runtime on that machine cannot be opened at its other runtimes.
11. **A runtime is not removed while a check or steps of that very runtime run**: its menu's `Remove…` is disabled meanwhile, under the line the daemon's items already have there, and the root refuses with "Wait for the steps under way to end." whatever asks. A Workspace's `Remove…` during a run of one of its runtimes is as the plan before this one left it. Cost if wrong: one more guard.
12. **The selector, in this plan.** Its rows are names only (no dot, count or word: only the runtime shown has a link); the Workspace's dot and the selector's dot both show that one connection; the popover is on the closed selector, by hover and by focus, not on the menu's rows (the design allows it); a runtime this version cannot use is one disabled item, "<name> · <its sentence>", the joining the planner's; "Runtimes…" shows the page and does not scroll to the Workspace's card; the selector keeps the line's element id (`CARD_RUNTIME_ID`) in both shapes. There is no "All runtimes" (D24: the fourth plan's). Cost if wrong: layout.
13. **`EDIT_ON_OPEN_TEXT`** (the plan before this one's S28 clause) follows D46: it speaks of the runtime the shell shows and reads " To change its SSH fields, show another runtime of this Workspace first, or open another Workspace." (planner's composition of the design's sentence). Cost if wrong: one constant.
14. **The Add form's group has no caption and no role of its own**; the form, named by its title, is its group. The New form's has both ("First runtime"). The root says under which field a refused place shows (`form_refused`), so the form holds no copy of the list's rules; only the name and the disabled "This computer" are the form's own, from its cards. Cost if wrong: a layout.
15. **"Add runtime…" does not offer the next free HTTPS port** when the list has another runtime on the same destination (the design left it to the builder): the second daemon says "Port 7443 is already in use", as today, and the form's field is there. Cost if wrong: a default.
16. **Left for the later plans, unchanged here**: the shell's state holds one runtime's facts as plain fields (seam 3; they are the shown runtime's, because the shell is built for it); a change to the open Workspace reaches the card as "the Workspace, anew" (seam 5); a rename reaches a link when it next starts, which a switch of the shown runtime now is (seam 6, D48); the Feedback draft stays per Workspace (seam 13's second half, D17). `PageEvent::Open(WorkspaceId)` and `PageEvent::Remove(WorkspaceId)` keep naming a Workspace alone: a Workspace is opened at the runtime it remembers, and removed whole (seam 14); every event about one runtime names both.
17. **A non-list `more_runtimes` loses its old value when a runtime is added** (the first plan's decision 3, seam 15): the key becomes this version's, at its place. Cost if wrong: a placeholder a hand wrote is gone after the first add.
18. **The first plan's last note 1**: the doc comment is corrected (Task 5). Its "cheap hardening" (collapsing all white space, comparing in NFC) is not done: NFC needs a new crate, and neither is in this plan's design. Its note 5 (a failing `assert_eq!` on a list prints ids and kinds only) is accepted and grows by `Workspace`'s own `Debug`.
19. **Where the owner's words and the design differ: nowhere found.** The selector is under the Workspace selector, shown as a menu for two or more; the readings and the held mark are on it, by hover and by keyboard focus, and not in the footer; nothing is summed; a Workspace is never said to be on a machine.
20. **No migration and no `PROTOCOL` change** was found to be needed.

### Ruled after the pre-flight scan (2026-12-02)

The coordinator accepted the four decisions marked "to rule" (4, 7, 10 and the planner's wordings) and every proposed ruling of the scan. What changed in this plan:

- **F1**: the clause of `EDIT_ON_OPEN_TEXT` is given only for the runtime shown, in the steps and in "Check the machine" (`check_ended` too): Task 5 owns all four places, with `only_the_runtime_shown_is_told_to_show_another_before_its_ssh_fields_change`.
- **F2**: `NextCannotStandFirst` also holds for a usable next runtime while the Workspace's name is blank (found while applying it: for this computer as well as `ssh`, since an older app sets the file aside for that one); Task 1, with a test through the frozen reader.
- **F3**: `show_runtime` ends a steps panel's "Connect" row as a switch of Workspaces does; Task 1's first step finds the function, Task 3 calls it and tests it.
- **F8**: Task 3 was split: Task 3 opens by runtime, Task 4 is the steps' hold with its two tests. Ten tasks.
- **F4, F5, F7, F10b, F10c**: Task 3 names the test factories' store, sets `self.shown` when `reopen` falls back, lists the test callers of `Workspace::runtime` and the helpers `several_runtimes.rs` needs.
- **F6**: Tasks 5 and 6 list the callers of the two id functions and the expectations that turn around; the Global Constraints say that is not a loosening.
- **F9**: a test given as comments is built with every stated assertion (Global Constraints).
- **F10a, F10d**: `PageEvent`'s `Debug` gains `AddRuntime`'s arm (Task 7); the built-in first runtime's refusal is called a guard no menu reaches.
- **F11, F18**: Task 1's comment says the refusal; its first step also checks the names of the plan before this one's Tasks 9 to 11.
- **F12**: Task 2 takes the file's values out of four built log lines, and says what `set_shown_runtime` writes where no file is.
- **F13**: `Remove…` is disabled while an operation of that runtime runs (`Busy::operation_of`); decision 11.
- **F14**: removing the only usable runtime of a Workspace that is not open is allowed; its question says so in one more sentence (Task 6), and the guide (Task 10).
- **F15**: view models are exempt from the `Debug` rule, Task 9 being the guard. **F16**: "Runtimes…" not scrolling stays decision 12. **F17**: the note that the literal cannot fail is beside the test.
- Also from the scan's tables: `RuntimeRef`'s `Debug` uses `finish()`; Task 9 compares in lower case, with words of its own; Task 10 reads the earlier guide's sentences about a run again.

## How the first plan's seams and notes are settled

| Seam | Settled |
|---|---|
| 1. Opening by Workspace; "usable" is the first runtime | Task 3 (`Workspace::runtime` goes; `workspace`, `at_launch`, `set_last_opened`, `card_choices`, `open_label`) |
| 2. The shell is built from a Workspace | Task 3 (`ShellFactory`, `shell_options`, `build_shell` take the runtime); the folder's two uses stay (D13) |
| 3. The shell's state holds one runtime's facts | decided: decision 16 |
| 4. The guard is on the Workspace | Task 5 (the root's and the form's are on the runtime shown) |
| 5. A change reaches the shell as "the Workspace, anew" | Tasks 3 and 8 (the card holds the runtime shown); the rest decided: decision 16 |
| 6. A rename never reaches a running link | decided: decision 16 |
| 7. Runtimes found by place | Tasks 1, 5 and 6 (`RuntimeRef`, keys, `shown_names`) |
| 8. Two unnamed runtimes with one default name | Task 5 (Edit) and Task 7 (Add) |
| 9. The writer writes whatever stands first | Task 1 (`NextCannotStandFirst`) |
| 10. `connect` is read and nothing acts on it | decided: decision 3; the guide says so (Task 10) |
| 11. Only the first row has a menu | Tasks 5 and 6 |
| 12. The New form's runtime part is not a group | Task 7 |
| 13. `app-state.json`'s two values; the Feedback draft | Task 2 and Task 3; the draft decided: decision 16 |
| 14. Events and types name a Workspace alone; `Debug` | Tasks 3, 6 and 7; `Debug` in Task 1 (`Workspace`, `RuntimeRef`) and Task 6 (`PageEvent`); the rest decided: decision 16 |
| 15. A non-list `more_runtimes` | Task 1, `adding_a_runtime_writes_its_list_over_a_more_runtimes_that_was_not_a_list` |

| Note | Settled |
|---|---|
| 1. A doc comment claims too much | Task 5; the hardening decided: decision 18 |
| 2. Two guide lines leave something out | Task 10 |
| 3. The vocabulary rule's false hit on `\|` | decided: fixed only if it fires ("Words and the repository") |
| 4. Another way into seam 8 | Task 5 (`runtime_name_refused`) |
| 5. A cost to test output | decided: decision 18 |

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" list (this plan's part: the removed first runtime and `app-state.json`; the entry `local` and its first runtime; an unknown kind inside `more_runtimes`; no token in either file or a log line), "Compatibility", the Review Focus above, section 1's table, and the plan before this one's S1 and its log rule.
- The third plan ("every active runtime connected at once") starts from here: `AppRoot::show_runtime` becomes a switch that builds nothing again; `reconnect`, `shown_reaches` and decision 4's disabled `Remove…` are where one link starts, restarts and stops; decision 3 is where "Stop connecting" lands.
- Nothing is pushed and no pull request is opened until the owner asks.
