# A Workspace and its runtimes, plan 1: the words, the model and the file

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-11-30.** All ten tasks are built and merged into `main`, with the fixes of the whole-branch review. Beyond this document: a name loses hidden characters before it is stored, shown or compared; saving an Edit or a Rename keeps a name nobody touched; the app's vocabulary test has eighteen phrases and also reads `crates/host-desktop/src`.

**Goal:** Everything the app, the guides and the daemon's sentences say of a Workspace and of a runtime is true, with one runtime per Workspace still: the app's list holds each Workspace's runtimes in a file an older app reads and keeps whole, and the page, the forms, the card, the banner and every failure name the runtime.

**Architecture:** `workspaces.rs` gains the design's model (a `Workspace` with an ordered, never empty list of `RuntimeEntry`, each a usable `Runtime { id, name, connect, place }` or one kept exactly as read), read and written in `version` 1 with the first runtime in `runtime` and the others in `more_runtimes`; this version uses the first only. A runtime has a shown name; the link is given it as it starts, and every sentence about that connection is made with it. The Workspaces page shows each Workspace with one row per runtime and two menus (the Workspace's, a runtime's); its forms are New (a name and the runtime's group), Rename, and a runtime's Edit. The card is two elements, the Workspace's button and the runtime's line with its popover. The daemon's sentences stop naming a Workspace, and two vocabulary tests keep the words.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` 0.11 (headless `#[gpui_kit::test]`), serde_json with `preserve_order`, uuid, tracing. No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-30-workspace-runtimes-design.md`, the section "The plans", item 1, and the decisions it names (D1 to D4, D6 to D10, D23, D28, D32, D34, D45, D46, D48 to D51). Read the design before any task: section 1's tables are the vocabulary every task's texts are held against. Context: `docs/superpowers/specs/2026-11-23-smithagents-architecture-design.md`, its glossary.

## Global Constraints

**The words** (the owner's, binding; the design's section 1):

- A **Workspace** is the grouping the owner makes in this app: a name and its runtimes, and with them their repositories, agents, intents, queues and routines. It lives in this app. It has, groups, shows; it is made, opened, renamed, removed from this app. It never "runs on", "is on", "is at" or "moves to" a machine; it is never called "local", "remote" or "SSH"; it has no "daemon", "token" or "machine" of its own. A phrase that describes a Workspace through its runtime is fine: "a Workspace whose runtime is this computer".
- A **runtime** is a destination where a daemon runs and manages its agents (the owner, 2026-11-30): this computer, or another machine reached over SSH. It runs agents, is on a machine, is reached, connected, added, removed; it has limits, sign-ins, secrets, repositories, a queue. The word is "runtime", never "space"; a daemon is never called a runtime.
- The **daemon** is the program on a runtime, named through it: "the daemon on build box". It knows nothing of a Workspace: no sentence of `crates/server` or `crates/core` names one.
- One Workspace is shown at a time. In this plan a Workspace **uses its first runtime only**; the others are read, kept and listed as not used.
- "Destination" is never a label for a runtime in the app: "SSH destination" stays the field's name, the labels are "Runtime" and "Runtime name".
- The product is SmithAgents; the grouping is never a "Space"; Cargo's is a "Cargo workspace", in full.

**The list's file** (`<app home>/app-workspaces.json`; the design's D8, D10, D50, D51 and "Compatibility"):

- It is real data on the owner's disk, and the owner runs builds of `main`. No task writes it in a shape an older app sets aside or loses a key from. Launching writes nothing; nothing is rewritten at launch.
- Always written: `version` 1; every entry has a `runtime` object with a `kind` in text; the entry `local` has `runtime.kind` `local`; every key the app does not know is written back with its value, in its place.
- `more_runtimes` is left out when a Workspace has one runtime; the app writes `id` inside `runtime` only when it differs from the Workspace's id; a runtime's `name` is left out when it has none, and `connect` when it is true. So a list in which no runtime was added, named or removed is written exactly as today's app writes it.
- A runtime id is a UUID in lower case with hyphens, unique across the whole file; a first runtime that carries none has its Workspace's id (`local` for the built-in one). The id keys the app's own state for that runtime; it is never a folder's name and never sent to a daemon.
- Only the file's own rules (as on `main`) set the file aside. Nothing about a runtime does: a runtime this version cannot read is kept exactly as read, listed, never connected, never edited, never handed to `ssh`.
- The built-in Workspace (`local`) always exists, is never removed, and its first runtime is always this computer, of id `local`, with the app home as its daemon's folder.
- `last_opened` stays a Workspace's id.
- Nothing in the file is a secret: no token, fingerprint, password or key. What the list's store, reader and writer log never holds a value of the file: a log line names an entry by its place and its id, and a runtime by its place. The link's existing debug lines (`link.rs`, which log a failure's sentence) stay as on `main`; no task adds a log line that holds a runtime's name or a destination.
- The older reader is frozen as a test fixture (`crates/app/tests/older_app/`), never in the shipped crate, and never edited to follow the app.
- `app-state.json` is read and written as built: this plan is, for that file, the design's D51 "older app", and honouring D51 (the top-level `last_repo_id` and `bottom_tool` belong to the runtime whose id is its Workspace's id) is the second plan's. Cost, as the pre-flight scan states it: a Workspace whose first runtime has an id of its own (a newer app removed the first) is offered, once, a remembered repository or tool of another daemon, which is ignored when it names nothing there.

**Texts:** every text a person reads is quoted exactly from the design, or, where the design gives none, written in the app's voice inside section 1's table; each lives in one constant or one function (`workspace_vm.rs`, `view_models.rs`, the daemon's own constants). A runtime's **shown name** is its own name, else "This computer" for this computer and its SSH destination for another machine; inside a sentence an unnamed this computer reads "this computer".

**The daemon:** its sentences change as text only: no behaviour, no error code, nothing on the wire, no protocol number (`smithagents_core::PROTOCOL` stays as `main` has it), no migration.

**Tests:**

- No test launches the app, captures the screen, lists windows or opens a native dialog; none runs a real `claude`, `agy`, `codex`, `gh`, `mise`, `ssh` or `git` host, or uses the network beyond loopback. Another machine is `fake-ssh` and `common::remote::FakeRemote`. No `#[ignore]` test that would run a paid tool.
- No test opens the real app home (`~/.smithagents`): every test passes a scratch one (`tempfile`).
- Sentences many tests assert change in this plan. A task that changes a sentence changes every test that asserts it in the same commit, lists those files in its report, and loosens none: an `assert_eq!` stays an `assert_eq!` (never becomes a `contains`), and no assertion is dropped.
- The repository is public: no personal names, emails, tokens, home-directory paths, private repository names or a real Workspace's name in code, tests, fixtures, comments or docs. Made-up names only: "Main", "Studio", "Lab", "build box", "gpu box", "Laptop", `dev@build.example`, `dev@gpu.example`, `/path/to/...`.

**Other builds touching the same files** (not merged; never read them as built):

- `feat/secrets-service` changes `crates/app/src/views/settings/`, `view_models.rs` (`SettingsSection`), `shell.rs` and `shell_state.rs` (small, at the ends), `views/intents/`, `tools_vm.rs`, `views/tool_view.rs`. `feat/remote-runtimes` changes `workspace_vm.rs` (`remote_failure_text`), `link.rs`, `crates/client/src/remote/`, and moves the tests' common helpers into `tools/test-support`.
- So, in a shared file: new members go at the end of what they extend (the struct, the group of accessors named in the task), except `use` lists, which follow rustfmt; nothing around them is reordered, renamed or reformatted; a task edits only the items it names.
- When one of those builds merges into `main` during this plan, the coordinator merges `main` into this branch between two tasks (never during one), and the next task is built on the merged code.
- A textual conflict with `feat/secrets-service` at the appended ends of `shell.rs` (`ShellOptions`, `Shell::new`'s destructuring and the state's setup) and `shell_state.rs` (`ShellState`'s struct and its `Self { … }`) is expected at the next merge of `main`, and is resolved by keeping both sides' additions.

**Hard rules:** work only in this worktree, on `feat/workspace-runtimes`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`. Never install anything. The owner's app and its daemon run on this computer: never launch, quit or signal the app or a process you did not start, and never read or write `~/.smithagents`. `unsafe` stays forbidden. Plain English in comments, docs and messages, in the voice of the surrounding code.

**The full check**, the last step before each task's commit, from the worktree's root, in the foreground with the longest timeout: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It runs `cargo test --workspace --no-fail-fast`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`, `cargo themegen check`, and checks that no test `smithagentsd` is left running. Judge it by `cargo test`'s exit 0 and the three other exits, never by pass counts. `GATE BUSY` (exit 75): run the very same command again. No test is known to be flaky on `main` (this binds over any older list of flakes): `main` is merged into this branch between tasks when another build merges, and a failure is real until shown otherwise; an unclean gate is the task's to fix.

**Commits:** one per task, in the style of `git log` (`feat(app): …`, `fix(server): …`, `docs: …`), with a body that says what changed and why and lists the test files whose expectations changed, ending with the co-author trailer your own session's instructions give.

## Review Focus

1. **A list whose runtime ids repeat or cannot be used** (a hand edit, a newer app): the first in the file's order keeps an id, whichever order the Workspaces stand in; the other is listed with "This version of SmithAgents cannot read this runtime.", never connected, and written back byte for byte; nothing is set aside. Pinned by Task 1 (`two_runtimes_never_end_with_one_id`, `the_reader_follows_the_rules_for_ids_names_and_connect`) and Task 5 (`a_workspace_is_listed_with_one_row_per_runtime`).
2. **The owner opens an older build of `main` after this one saved the list:** the older app sets nothing aside, and its save, after a rename and an edit, loses no runtime, name, id or kept item. Pinned by Task 1 (`an_older_app_reads_what_this_one_writes_and_keeps_every_runtime`).
3. **A runtime renamed while its link is connecting or has failed:** the card's line, the popover and the page show the new name at once; the banner's headline and the failure keep the name the link started with; no link restarts and no daemon is touched. Pinned by Task 8 (`a_runtime_renamed_while_its_link_fails_shows_its_new_name_where_it_is_a_label`).
4. **A Workspace whose first runtime this version cannot use** (a newer kind, a refused value, an id that cannot be used): listed, without Open, never handed to `ssh`; it can be renamed and removed, and a rename writes its runtime back exactly as read. Pinned by Task 5 (`a_workspace_whose_first_runtime_cannot_be_used_can_be_renamed_and_never_opens`).
5. **An existing home whose built-in Workspace is named "Local":** it keeps that name through launches, switches and saves; only a list that starts over (or a file without `local`) names it "Main"; launching writes nothing. Pinned by Task 2 (`a_new_home_names_the_built_in_workspace_main_and_an_old_one_keeps_its_name`).

## What the small wording fix's texts become

The fix on `main` (`fix/workspace-wording`) put "Runtime: …" (`shown_runtime_line`, `RUNTIME_LABEL`) in five places and drew the card's line bare. Per the design's table (D3, D23, D28, D45):

| Place | This plan |
|---|---|
| A row of the Workspaces page | builds on it: the runtime's own row reads "Runtime: <shown name>" (with a named runtime's default after " · "), under its Workspace (Task 5) |
| The Edit form's line | builds on it: a runtime's Edit form shows its kind as "Runtime: This computer" or "Runtime: Another machine, over SSH" (Task 5) |
| The card's tooltip | builds on it: "<Workspace name>\nRuntime: <shown name>" (Task 7) |
| The card's popover line | builds on it: its first line is "Runtime: <shown name>", a named runtime's default under it (Task 7) |
| The card's accessible names | replaced: the expanded card's is "Workspace <name>, connected", the runtime's line's "Runtime: <shown name>, connected"; kept in the compact card, whose marker is its one node: "Workspace <name>, Runtime: <shown name>, connected" (Task 7) |
| The card's drawn line | replaced: it reads "Runtime: <shown name>" and no longer says how another machine is reached (Task 7) |
| The New form's "Runtime" label | kept: the label over the choice, in the runtime's group (Task 6) |

The plugin tools' start question (`record_actions_vm.rs`, `StartPlace`) names the runtime from this plan on (Task 10; decision 9 below).

---

### Task 1: The list's model and file

The app's list holds each Workspace's runtimes, read and written by the design's rules; everything else behaves as on `main` (the page, the card and the forms still show and edit the first runtime as today). The older app's reader and writer are frozen in the test tree.

**Files:**
- Modify: `crates/app/src/workspaces.rs` (the types, the reader, the writer, the list's operations; the module's doc and its example become the design's D8 example, with the built-in Workspace named "Local" as `LOCAL_NAME` still is: Task 2 makes it "Main")
- Modify, callers only, no text changes: `crates/app/src/workspace_vm.rs` (`runtime_line`, `row_menu`, `workspace_rows`, `card_vm`, `card_vm_with`, `card_choices`), `crates/app/src/app_root.rs` (`create_workspace`, `edit_workspace`, `open_workspace`, `open_from_card`, `build_shell`, `runtime_refused`), `crates/app/src/lib.rs` (`shell_options`), `crates/app/src/views/workspaces/mod.rs` (`PageEvent`, `row_menu_button`), `crates/app/src/views/workspaces/form.rs` (`WorkspaceForm::edit`, `read`), `crates/app/src/views/workspaces/card.rs` (`WorkspaceCard`)
- Create: `crates/app/tests/older_app/mod.rs` (the frozen fixture), `crates/app/tests/workspaces_older_app.rs`, `crates/app/tests/workspace_runtimes.rs`, `crates/app/tests/workspaces_runtimes_log.rs`
- Modify, to the new types with behaviour unchanged: `crates/app/tests/workspaces.rs`, `workspace_vm.rs`, `app_root.rs` (which also gains `an_edit_refused_changes_nothing_in_the_list`), `workspaces_keys_log.rs`, and any other test the compiler names

**Interfaces:**
- Produces (`crates/app/src/workspaces.rs`; `WorkspaceId`, `SshRuntime`, `DataPathChoice`, the store and the folder functions are unchanged):
  ```rust
  /// A runtime's id: a UUID in lower case with hyphens, or the id of the Workspace whose
  /// first runtime carries none (`local` for the built-in one). Never a folder's name.
  #[derive(Debug, Clone, PartialEq, Eq, Hash)]
  pub struct RuntimeId(String);
  impl RuntimeId {
      pub fn random() -> Self;                          // a new UUID v4
      pub fn of_workspace(id: &WorkspaceId) -> Self;    // D7's default
      /// A UUID written exactly as `random` writes one; anything else (`local`, upper case,
      /// braces, no hyphens) is `None`.
      pub fn parse(text: &str) -> Option<Self>;
      pub fn as_str(&self) -> &str;
  }
  impl fmt::Display for RuntimeId;

  /// Where a runtime's daemon is: today's `Runtime` enum, renamed.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Place { ThisComputer, Ssh(SshRuntime) }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Runtime { pub id: RuntimeId, pub name: Option<String>, pub connect: bool, pub place: Place }
  impl Runtime {
      /// The first runtime of Workspace `workspace`: its id, no name, connected.
      pub fn first_of(workspace: &WorkspaceId, place: Place) -> Self;
  }

  /// Which of the two lines a kept runtime shows.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Kept { NewerKind, Unreadable }

  #[derive(Debug, Clone, PartialEq)]
  pub enum RuntimeEntry {
      Known(Runtime),
      /// Kept exactly as read and written back so (D10, D50). Found by its place; `id` is
      /// the one it took by D50's rule 7, if any; `name` is its `name` when that is a text.
      Kept { why: Kept, id: Option<RuntimeId>, name: Option<String>, raw: Value },
  }
  impl RuntimeEntry {
      pub fn id(&self) -> Option<&RuntimeId>;
      pub fn known(&self) -> Option<&Runtime>;
  }

  /// `runtimes` is never empty and in the file's order: `runtime`, then `more_runtimes`.
  #[derive(Debug, Clone, PartialEq)]
  pub struct Workspace { pub id: WorkspaceId, pub name: String, runtimes: Vec<RuntimeEntry> }
  impl Workspace {
      pub fn new(id: WorkspaceId, name: String, first: Runtime) -> Self;
      /// The built-in Workspace as a list that starts over has it: `local`, named
      /// `LOCAL_NAME`, its one runtime this computer of id `local`.
      pub fn local() -> Self;
      pub fn runtimes(&self) -> &[RuntimeEntry];
      pub fn first(&self) -> &RuntimeEntry;
      /// The runtime this version uses: the first, when it can use it; `None`: listed, never opened.
      pub fn runtime(&self) -> Option<&Runtime>;
  }

  impl WorkspaceList {
      pub fn local_only() -> Self;                                          // as before
      pub fn workspaces(&self) -> &[Workspace];                             // replaces `entries`
      pub fn get(&self, id: &WorkspaceId) -> Option<&Workspace>;            // any listed
      pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace>;      // one this version opens
      pub fn at_launch(&self) -> &Workspace;                                // as before
      pub fn set_last_opened(&mut self, id: &WorkspaceId);                  // as before
      /// Appends a Workspace with a new id; its one runtime takes that id (D7).
      pub fn add(&mut self, name: String, runtime_name: Option<String>, place: Place) -> WorkspaceId;
      pub fn add_local(&mut self, name: String) -> WorkspaceId;            // add(name, None, ThisComputer)
      /// Any listed Workspace, also one whose first runtime cannot be used.
      pub fn rename(&mut self, id: &WorkspaceId, name: String) -> bool;
      /// A usable runtime `runtime` of Workspace `workspace` gets `name` and `place`, never
      /// from one kind of place to the other; false, and nothing changes, otherwise.
      pub fn update_runtime(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId,
                            name: Option<String>, place: Place) -> bool;
      pub fn remove(&mut self, id: &WorkspaceId) -> bool;                  // as before
  }
  ```
  `Entry` and `WorkspaceList::{entries, update}` are removed. `card_choices` lists Workspaces that open; `workspace_rows` shows each Workspace from its first runtime exactly as `main` shows an entry (a kept first runtime reads `NEWER_KIND_TEXT` or `UNREADABLE_TEXT`, as `Entry::Newer` and `Entry::Unreadable` did). `PageEvent::{Create, Edit}` carry `runtime: Place`. `AppRoot::create_workspace(name, place, window, cx)` adds with no runtime name; `AppRoot::edit_workspace(id, name, place, cx)` keeps its refusals and is `update_runtime` of the first runtime (its current name kept), then `rename`, under one save: it refuses first a Workspace whose first runtime cannot be used (`NEWER_KIND_TEXT`, `UNREADABLE_TEXT`), and on any refusal it puts the list it cloned (`before`) back, so nothing in the list changes unless both calls succeed. `shell_options` builds the link from `workspace.runtime()`; `None` (never: the root opens only a Workspace this version opens) builds no link.

**The reader** runs after the file's own rules, which are unchanged (the same files are set aside as on `main`). D50 in code:

```text
reserved = the id of every entry of the file (each a Workspace id)          -- rule 1
taken    = {}
for each entry, in the file's order:
  its `runtime` (the file's rules made `kind` a text):
    entry `local`: id `local`, always usable (rule 2). Its `id` is not read: an unknown key, kept.
                   A `name` or `connect` not of rule 5's shapes is read as absent and kept as an
                   unknown key. -> Known(ThisComputer)
    any other:     id: absent or null -> the Workspace's id; a text equal to the Workspace's id ->
                   it; a text RuntimeId::parse takes, not in reserved, not in taken -> it; else
                   unusable                                                 -- rule 3
                   name: absent, null or a text; connect: absent, true or false; else unusable
                                                                            -- rule 5
  `more_runtimes`, when it is a list of at least one item, each item:       -- rule 4
                   not an object -> unusable; id: a text RuntimeId::parse takes, not in reserved,
                   not in taken, else unusable; name and connect as rule 5
  unusable -> Kept { why: Unreadable, id: None, name: the name when a text, raw: the object }
  usable   -> taken += id (rule 7), then by kind (rule 6):
                   "local" -> Known(ThisComputer)
                   "ssh"   -> parse_ssh accepts it and, for a first runtime, the Workspace's name is
                              not blank -> Known(Ssh); else Kept { Unreadable, Some(id), .. }
                   any other text -> Kept { NewerKind, Some(id), .. }
                   no kind, or not a text (an item) -> Kept { Unreadable, Some(id), .. }
```

A `more_runtimes` that is not a list of at least one item (`[]`, `null`, an object, a text) is a key this version does not know: kept with its value in its place, and the Workspace has its first runtime only. A blank name of a Workspace whose first runtime is `ssh` keeps that runtime unreadable, as `main` keeps such an entry; a rename repairs it (decision 5). Each kept runtime is logged once the list is kept, by the entry's place, the Workspace's id and the runtime's place (`runtime` or `more_runtimes[<n>]`) and a reason that holds no value ("its id cannot be used", "its id is taken", "its name or connect cannot be read", "no valid <key>", "a blank name", "a kind this version does not know").

**The writer** (`list_file`): the file as on `main`; each entry with `id`, `name`, `runtime`, then `more_runtimes` only when the Workspace has more than one runtime. An entry's layout is kept as on `main` (when it holds a key this version does not know), and always when its first runtime is kept, so such an entry keeps its keys' order as `main` kept a whole `raw` entry. A usable runtime is written with its kind's keys as on `main`, then `id` (always for an item of `more_runtimes`; for a first runtime only when it differs from the Workspace's id; never for `local`'s), `name` when it has one, `connect` only when false. A runtime object the file had that holds a key this version does not know keeps, as an entry does on `main`, its layout (its keys' order, the unknown keys with their values), by its runtime id; a new item is written `id`, `name`, `kind` and its keys, `connect`, as the design's D8 example. The kept runtime layout records which of `id`, `name` and `connect` it read as this version's own keys (a `null` in the layout does not say so: `local`'s `"id": null` is an unknown key, kept). Where the file had one of the three as this version's key and the writer leaves it out, the key is taken out (`Map::shift_remove`, which keeps the order of the others), never left as `null`. A kept runtime is written back as its `raw`, in its place. `connect` is read and written back; nothing in this plan acts on it (the third plan does).

- [ ] **Step 1: Write the failing tests**

  In `crates/app/tests/workspace_runtimes.rs` (a scratch app home each; the ids are the module's constants `A`, `B`, `R1`, `R2`, valid lower-case UUIDs):

  ```rust
  #[test]
  fn todays_entries_are_workspaces_of_one_runtime_with_their_own_ids() {
      // local, Studio (A, local), build box (B, ssh): as `main` writes them
      let list = load(file(vec![local(), studio(), build_box()]));
      let ids: Vec<_> = list.workspaces().iter()
          .map(|w| (w.runtimes().len(), w.first().id().unwrap().as_str().to_owned())).collect();
      assert_eq!(ids, [(1, "local".to_owned()), (1, A.to_owned()), (1, B.to_owned())]);
      assert_eq!(list.workspace(&id(B)).unwrap().runtime().unwrap().name, None);
      assert!(list.workspace(&id(B)).unwrap().runtime().unwrap().connect);
  }

  #[test]
  fn the_built_in_workspace_opens_whatever_its_runtime_holds() {
      // local's runtime: {"kind": "local", "id": "x", "name": 5, "connect": "no", "nice": 1}
      let runtime = list.at_launch().runtime().unwrap();
      assert_eq!((runtime.id.as_str(), &runtime.name, runtime.connect), ("local", &None, true));
      // saved after a rename of Studio: local's runtime is exactly as read
      assert_eq!(written["workspaces"][0]["runtime"],
                 json!({"kind": "local", "id": "x", "name": 5, "connect": "no", "nice": 1}));
  }

  #[test]
  fn the_reader_follows_the_rules_for_ids_names_and_connect() {
      // Studio (A) more_runtimes, in order; `ssh(x)` is a valid ssh object with extra keys x:
      //  0 {"id": R1, ..ssh}                    -> Known, id R1
      //  1 {"id": R1, ..ssh}                    -> Kept Unreadable, id None   (an id twice)
      //  2 {"id": A, ..ssh}                     -> Kept Unreadable            (its own Workspace's id)
      //  3 {"id": B, ..ssh}                     -> Kept Unreadable            (B's entry is later in the file)
      //  4 {"id": "local", ..ssh}               -> Kept Unreadable
      //  5 {..ssh} (no id); 6 {"id": 5, ..ssh}; 7 {"id": R2.to_uppercase(), ..ssh} -> Kept Unreadable
      //  8 {"id": <new>, "name": 5, ..ssh}; 9 {"id": <new>, "connect": "no", ..ssh} -> Kept Unreadable
      // 10 {"id": <new>, "name": null, "connect": false, ..ssh} -> Known, name None, connect false
      // 11 {"id": R2, "kind": "orbital"}        -> Kept NewerKind, id Some(R2)
      // 12 {"id": <new>, "kind": "ssh", "destination": "-bad"} -> Kept Unreadable, id Some(<new>)
      // 13 "dev@build.example" (not an object)  -> Kept Unreadable, id None
      // shape(entry): ("known", Some(id)), ("newer", id) or ("unreadable", id), id as text
      for (index, expected) in cases { assert_eq!(shape(&studio.runtimes()[index + 1]), expected, "{index}"); }
      assert!(list.workspace(&id(A)).is_some(), "Studio still opens");
  }

  #[test]
  fn two_runtimes_never_end_with_one_id() {
      // Studio's item has "id": R1, and build box's `runtime` has "id": R1.
      // Studio first in the file:
      assert_eq!(shape(&studio.runtimes()[1]), ("known", Some(R1.into())));
      assert_eq!(shape(build_box.first()), ("unreadable", None));
      assert!(list.workspace(&id(B)).is_none(), "build box does not open");
      // build box first in the file:
      assert_eq!(shape(build_box.first()), ("known", Some(R1.into())));
      assert_eq!(shape(&studio.runtimes()[1]), ("unreadable", None));
      // in both, the ids of the file's usable runtimes are all different
      assert_eq!(usable_ids(&list).len(), usable_ids(&list).iter().collect::<HashSet<_>>().len());
  }

  #[test]
  fn a_runtime_of_an_unknown_kind_in_more_runtimes_survives_a_save_and_its_workspace_opens() {
      let item = json!({"id": R2, "kind": "orbital", "zone": [1, 2], "name": "gpu box"});
      // Studio with more_runtimes [item]; load, rename Studio to "Lab", save
      assert!(list.workspace(&id(A)).is_some());
      assert_eq!(written["workspaces"][1]["more_runtimes"], json!([item]));
      assert_eq!(keys(&written["workspaces"][1]["more_runtimes"][0]), ["id", "kind", "zone", "name"]);
  }

  #[test]
  fn a_more_runtimes_that_is_not_a_list_of_runtimes_is_kept_as_read() {
      for value in [json!([]), json!(null), json!({"a": 1}), json!("x")] {
          // Studio has one runtime; after a save the key is there with `value`, in its place
      }
  }

  #[test]
  fn the_writer_adds_only_what_differs_from_todays_file() {
      // Studio's runtime read as {"kind": "local", "id": A, "nice": 1, "name": null,
      // "connect": true}: its layout is kept for "nice"; rename Studio, save:
      assert_eq!(written["workspaces"][1]["runtime"], json!({"kind": "local", "nice": 1}));
      assert_eq!(keys(&written["workspaces"][1]["runtime"]), ["kind", "nice"]);
      // load again, update_runtime(Studio, A, Some("Laptop"), ThisComputer), save:
      assert_eq!(keys(&written["workspaces"][1]["runtime"]), ["kind", "nice", "name"]);
      assert_eq!(written["workspaces"][1]["runtime"]["name"], "Laptop");
      assert!(written["workspaces"][1].get("more_runtimes").is_none());
      // build box's item read as {"id": R1, "kind": "ssh", .., "connect": false}: written with
      // "connect": false; the same item with "connect": true is written without "connect"
  }

  #[test]
  fn launching_writes_nothing_also_when_runtimes_carry_no_ids() {
      // a file whose Studio has two more_runtimes items without ids: load twice;
      // the file's bytes are unchanged and nothing else is in the app home
  }

  #[test]
  fn rename_and_update_runtime_keep_every_other_key() {
      // Studio with an unknown key on the entry, one inside its runtime, a usable item of
      // more_runtimes with an unknown key inside it, and a kept item:
      // rename and update_runtime (first runtime, name Some("Laptop")) then save:
      // every unknown key in place (the usable item's too), the kept item byte for byte,
      // "name": "Laptop" in `runtime`
      // update_runtime to the other kind of place, of a kept runtime, or of an id not listed: false
  }

  #[test]
  fn a_workspace_whose_first_runtime_is_kept_keeps_its_entrys_order() {
      // an entry written {"name": "far", "runtime": {"kind": "orbital"}, "id": <B>} (no key
      // this version does not know on it): rename another Workspace, save; the entry's keys
      // are still ["name", "runtime", "id"]
  }
  ```

  In `crates/app/tests/app_root.rs`:

  ```rust
  #[gpui_kit::test]
  fn an_edit_refused_changes_nothing_in_the_list(cx: &mut TestAppContext) {
      // newer (first runtime of kind "orbital"), not open:
      // root.edit_workspace(&newer, "Lab".into(), Place::ThisComputer, cx) -> Err(NEWER_KIND_TEXT)
      // listed_names still holds newer's own name; a create that saves afterwards writes newer's
      // entry exactly as it was read (the refused rename is not in memory either)
  }
  ```

  The writer's rule for a key it leaves out is exact: in `the_writer_adds_only_what_differs_from_todays_file`, each of `id`, `name` and `connect` was this version's key with nothing to write, so each is taken out of the kept layout, and "nice" keeps its place.

  In `crates/app/tests/workspaces_older_app.rs` (`#[allow(dead_code)] mod older_app;`):

  ```rust
  #[test]
  fn todays_file_read_and_saved_with_nothing_changed_is_what_todays_app_writes() {
      // a list of local, Studio, build box (ssh), a key at the top and one on an entry,
      // read by older_app::read and written by older_app::write: bytes W
      // W in a scratch home, WorkspacesStore::load then save: the file is W, byte for byte
  }

  #[test]
  fn an_older_app_reads_what_this_one_writes_and_keeps_every_runtime() {
      // One table of files, each loaded by the new store, a Workspace renamed, and saved.
      // Each holds local, Studio (STUDIO) and build box (BUILD_BOX, its first runtime a usable
      // ssh one) and, in Studio, one of: several runtimes; a named first runtime; a runtime
      // of an unknown kind, as an item of Studio's more_runtimes (a FIRST runtime of an
      // unknown kind is Step 8's `an_entry_of_a_newer_kind_is_kept_as_it_is`: the older app
      // reads such an entry as `Entry::Newer` and cannot rename it); a first runtime whose id
      // is its own UUID (the first was removed); `"connect": false`; and each case of D50 as
      // an item of Studio's more_runtimes: an id twice in one Workspace, its own Workspace's
      // id, another Workspace's id, `local`, no id, an id that is not text, a `name` and a
      // `connect` of another shape. Every file also has a key this version does not know on
      // Studio's entry, one inside Studio's first runtime, and one inside a usable item of
      // Studio's more_runtimes.
      // kept_items(file): the items of every more_runtimes the new reader keeps, as JSON.
      for (case, file) in table {
          let written = fs::read(store.path()).unwrap();                    // the new writer's bytes N
          // read whole: before any edit, the older app writes N back byte for byte
          assert_eq!(older_app::write(&older_app::read(&written).expect(case)), written, "{case}");
          let mut older = older_app::read(&written).expect(case);           // nothing set aside
          assert!(older.rename(&older_id(STUDIO), "Lab".into()), "{case}");
          assert!(older.update(&older_id(BUILD_BOX), "build box".into(), edited_ssh()), "{case}");
          fs::write(store.path(), older_app::write(&older)).unwrap();
          let again = WorkspacesStore::new(home).load();
          assert_eq!(again.notice, None, "{case}");
          // every runtime, name and id the new app read before is read again, the first
          // runtime of build box with its edited https_port, and Studio named "Lab"
          assert_eq!(runtimes_of(&again.list), runtimes_of(&before_with_edits), "{case}");
          // every kept item is in the file exactly as it was first read
          assert_eq!(kept_items(&read_json(&store.path())), kept_items(&file), "{case}");
      }
  }
  ```

  In `crates/app/tests/workspaces_runtimes_log.rs` (one test in its binary, as `workspaces_log.rs` explains, with its `Captured` writer):

  ```rust
  #[test]
  fn a_kept_runtime_is_logged_by_its_place_and_ids_only() {
      // Studio's more_runtimes: [0] and [1] both with id R1, [2] with "name": 5, and [3] with a
      // "destination" of "dev@logged-host.example" and "name" "logged name" but no id
      // the log has A, "more_runtimes[1]", "more_runtimes[2]" and "more_runtimes[3]"; never
      // "logged-host", "logged name", "build.example" or "~/.smithagents"
  }
  ```

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-app --test workspace_runtimes 2>&1 | head -30`. Expected: `cannot find type RuntimeId`.

- [ ] **Step 3: The types and the list's operations**, as under Interfaces. `Workspace::runtimes` stays private to the module, so nothing outside it can leave a Workspace with none. `WorkspaceList`'s private `Unknown` keeps the file's layout, each entry's layout by its Workspace id, and each usable runtime's layout by its runtime id; `remove` drops a Workspace's layouts with it.

- [ ] **Step 4: The reader**, by the block above, after the file's own rules (`parse_list`'s and `parse_entry`'s checks on `main`, unchanged in what they set aside). `last_opened` still names any listed Workspace, and `at_launch` opens it only when it opens.

- [ ] **Step 5: The writer**, by the rules above. `list_file` and the module's doc example say the design's D8 shape.

- [ ] **Step 6: The callers**, behaviour unchanged, as under Interfaces; the page's remove question reads the first runtime's place. `build_shell` sets `workspace_is_remote` from `workspace.runtime()`. `edit_workspace` keeps the list unchanged on every refusal (`an_edit_refused_changes_nothing_in_the_list`).

- [ ] **Step 7: The frozen older reader.** `crates/app/tests/older_app/mod.rs` is a copy of `crates/app/src/workspaces.rs` at commit `11c18e6` (`git show 11c18e6:crates/app/src/workspaces.rs`): the items `WorkspaceId` (with `InvalidWorkspaceId` and its conversions), `Runtime` with `same_kind`, `DataPathChoice`, `SshRuntime` (fields and `new`; its `Debug` may be derived; `remote_config` left out), `Workspace`, `Entry`, `WorkspaceList` with `entries`, `workspace`, `rename` and `update`, `Unknown`, the constants they use, and the functions `parse_list`, `parse_entry`, `parse_ssh`, `runtime_keys`, `runtime_values`, `kept_layout`, `layout`, `entry_layout`, `filled` and `list_file`. Allowed changes: visibility, `use` lines, and `tracing` calls left out. Its first lines say: "Frozen: the reader and writer of `app-workspaces.json` as an older SmithAgents has them (commit 11c18e6). Never edit it to follow the app. Its value checks are the client's as built (`Destination::parse`, `RemoteHome::parse`, `parse_address`), not frozen copies." Below a line `// ---- Not part of the copy ----`: `pub fn read(bytes: &[u8]) -> Result<WorkspaceList, String>` (`parse_list`) and `pub fn write(list: &WorkspaceList) -> Vec<u8>` (`serde_json::to_vec_pretty(&list_file(list))`).

- [ ] **Step 8: Update the existing tests to the new types**, their expectations unchanged except `an_entry_of_a_newer_kind_is_kept_as_it_is` in `workspaces.rs`: such a Workspace can now be renamed (`list.rename` is true), and its `runtime` is written back exactly as read. List every test file changed in the commit's body.

- [ ] **Step 9: Run the full check.** Expected: clean.

- [ ] **Step 10: Commit** — `feat(app): a Workspace's list holds its runtimes`.

---

### Task 2: A runtime's shown name, and "Main" for a new home

**Files:**
- Modify: `crates/app/src/workspaces.rs` (`LOCAL_NAME` becomes `BUILT_IN_NAME`; the module doc's example names the built-in Workspace "Main", as the design's D8 example does), `crates/app/src/workspace_vm.rs` (the functions below; `runtime_line` is replaced by `runtime_default_name`; `workspace_rows` and `card_vm_with` show `runtime_shown_name`), `crates/app/src/shell.rs` and `crates/app/src/shell_state.rs` (the constant's new name, in their doc and default only)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/workspaces.rs`, and every test that expects "Local" from a list that starts over (`workspaces.rs`, `app_root.rs`, `view_models.rs`, `shell_ui.rs`, `status_bar.rs`, as the compiler and the run name them)

**Interfaces:**
- Consumes: Task 1's `Runtime`, `Place`, `RuntimeEntry`, `Workspace::runtimes`.
- Produces:
  ```rust
  // workspaces
  pub const BUILT_IN_NAME: &str = "Main";      // replaces LOCAL_NAME = "Local"

  // workspace_vm
  pub const THIS_COMPUTER_IN_SENTENCE: &str = "this computer";
  /// "This computer" (THIS_COMPUTER), or the SSH destination.
  pub fn runtime_default_name(place: &Place) -> String;
  /// Its name as `shown_name` cleans it, else (no name, or nothing of it left) its default.
  pub fn runtime_shown_name(runtime: &Runtime) -> String;
  /// `runtime_shown_name`, but an unnamed this computer reads THIS_COMPUTER_IN_SENTENCE.
  pub fn runtime_in_sentence(runtime: &Runtime) -> String;
  /// A runtime this version cannot use, at `index` (from 0) in its Workspace: its name as
  /// shown when it has a text one with something left, else "Runtime {index + 1}".
  pub fn kept_shown_name(name: Option<&str>, index: usize) -> String;
  /// The shown name of the runtime at `index` of `workspace`, usable or kept.
  pub fn entry_shown_name(workspace: &Workspace, index: usize) -> String;
  /// The shown names of `workspace`'s runtimes but the one at `index`, in order.
  pub fn other_shown_names(workspace: &Workspace, index: usize) -> Vec<String>;
  /// The runtime name typed: `Ok(None)` when blank; else the name on one line, 1 to 60
  /// characters (`validate_name`'s rule and its NAME_TOO_LONG).
  pub fn validate_runtime_name(input: &str) -> Result<Option<String>, &'static str>;
  /// When `shown` is already the shown name of one of `others` (compared ignoring letter
  /// case), the sentence under the runtime's name, naming that other as it is shown.
  pub fn runtime_name_taken(others: &[String], shown: &str) -> Option<String>;
  ```
- Exact texts: `runtime_name_taken`: `Another runtime of this Workspace is shown as {other}. Give this one another name.`

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_runtime_is_shown_by_its_name_or_its_default() {
      let here = |name: Option<&str>| runtime(Place::ThisComputer, name);
      let far = |name: Option<&str>| runtime(Place::Ssh(SshRuntime::new(build_example())), name);
      assert_eq!(runtime_shown_name(&here(None)), "This computer");
      assert_eq!(runtime_in_sentence(&here(None)), "this computer");
      assert_eq!(runtime_shown_name(&far(None)), "dev@build.example");
      assert_eq!(runtime_in_sentence(&far(None)), "dev@build.example");
      assert_eq!(runtime_shown_name(&here(Some(" Laptop\n"))), "Laptop");
      assert_eq!(runtime_in_sentence(&here(Some("Laptop"))), "Laptop");
      assert_eq!(runtime_shown_name(&far(Some("\u{7}"))), "dev@build.example", "nothing left");
      assert_eq!(runtime_shown_name(&far(Some(&"é".repeat(70)))), "é".repeat(60));
      assert_eq!(kept_shown_name(Some("old box"), 2), "old box");
      assert_eq!(kept_shown_name(None, 1), "Runtime 2");
      assert_eq!(kept_shown_name(Some(" "), 0), "Runtime 1");
  }

  #[test]
  fn a_runtime_name_is_optional_and_one_line() {
      assert_eq!(validate_runtime_name("  \t"), Ok(None));
      assert_eq!(validate_runtime_name(" build\nbox "), Ok(Some("build box".into())));
      assert_eq!(validate_runtime_name(&"é".repeat(61)), Err(NAME_TOO_LONG));
  }

  #[test]
  fn shown_names_differ_within_a_workspace() {
      // Studio: first runtime dev@build.example (unnamed), more_runtimes: "build box" on
      // dev@gpu.example, and a kept item with no name (index 2)
      let others = other_shown_names(&studio, 0);
      assert_eq!(others, ["build box", "Runtime 3"]);
      assert_eq!(runtime_name_taken(&others, "Build Box").as_deref(), Some(
          "Another runtime of this Workspace is shown as build box. Give this one another name."));
      assert_eq!(runtime_name_taken(&others, "Laptop"), None);
  }

  // crates/app/tests/workspaces.rs
  #[test]
  fn a_new_home_names_the_built_in_workspace_main_and_an_old_one_keeps_its_name() {
      // no file: at_launch() is local named "Main", and nothing is written
      // a file without local: local is added first, named "Main"
      // a file whose local is named "Local": read as "Local"; after a launch, a switch's save
      // and a rename of Studio, the file still says "Local", and its bytes are unchanged by
      // the launch alone
  }
  ```

  A row of the page and the card show a named first runtime by its name: in `the_rows_say_which_workspace_is_open_and_which_cannot_be`, add a Workspace whose `runtime` is `{"kind": "local", "name": "Laptop"}`, whose row line is "Runtime: Laptop".

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm a_runtime 2>&1 | head -20`.

- [ ] **Step 3: The functions**, in `workspace_vm.rs` after `shown_runtime_line`; `workspace_rows` and `card_vm_with` show `runtime_shown_name` where they showed `runtime_line`.

- [ ] **Step 4: "Main".** `BUILT_IN_NAME` replaces `LOCAL_NAME` everywhere it is used; a name the file already holds is never changed.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): a runtime has a shown name, and a new home's built-in Workspace is Main`.

---

### Task 3: The link, the banner and every failure name the runtime

The link is given its runtime's name in a sentence when it starts (D48), and every sentence about that connection is made with it: the banner's headline, the status bar's connection status, the link's failures, the reasons for a port-forward, the repository path's label.

**Files:**
- Modify: `crates/app/src/link.rs` (`DaemonPlace::Remote`, `LinkConfig::remote`, `Source::open`, `RemoteSource` and its docs), `crates/app/src/workspace_vm.rs` (`remote_failure_text`, `forward_reason_text`, `repo_path_label`, `card_vm`, `card_vm_with`), `crates/app/src/view_models.rs` (`connection_banner`, `banner_text`, `status_to_show`: their first parameter is the runtime), `crates/app/src/shell.rs` (`ShellOptions.runtime_name`: a new last field), `crates/app/src/shell_state.rs` (a new last field `runtime_name`; `runtime_name` and `set_runtime_name` right after `set_workspace_is_remote`; `banner` and `status_message` say it), `crates/app/src/app_root.rs` (`build_shell`: one line after the one that sets `workspace_is_remote`), `crates/app/src/lib.rs` (`shell_options`), `crates/app/src/views/workspaces/card.rs` (passes `state.runtime_name()`), `crates/app/src/views/settings/repositories.rs` (the label's one call, line ~523, only)
- Test: `crates/app/tests/view_models.rs`, `workspace_vm.rs`, `link.rs`, `link_secrets.rs`, `shell_ui.rs`, `status_bar.rs`, `tabs_ui.rs`, `settings_pane.rs`, `app_root.rs`, `workspaces.rs` (the `DaemonPlace::Remote` pattern), and any other that asserts a sentence below

**Interfaces:**
- Consumes: Task 2's `runtime_in_sentence`, `THIS_COMPUTER_IN_SENTENCE`.
- Produces:
  ```rust
  // link
  pub enum DaemonPlace { Local { .. }, Remote { remote: Arc<dyn Remote>, runtime: String } }
  pub fn remote(remote: Arc<dyn Remote>, runtime: String, version: String) -> LinkConfig;
  // workspace_vm
  pub fn remote_failure_text(runtime: &str, destination: &str, error: &RemoteError) -> String;
  pub fn forward_reason_text(runtime: &str, reason: &ForwardReason) -> String;
  pub fn repo_path_label(runtime: &str, remote: bool) -> String;
  pub fn card_vm(workspace: &Workspace, runtime: &str, connection: &Connection,
                 failure: Option<&LinkFailure>, path: Option<&PathInUse>, held: bool) -> CardVm;
  pub fn card_vm_with(workspace: &Workspace, runtime: &str, status: CardStatus,
                      path: Option<&PathInUse>, held: bool) -> CardVm;
  // view_models
  pub fn connection_banner(runtime: &str, connection: &Connection, failure: Option<&LinkFailure>)
      -> Option<BannerVm>;   // banner_text and status_to_show alike
  // shell
  pub struct ShellOptions { /* …, as the last field: */
      /// The open runtime's name in a sentence, as its link starts with it
      /// (`runtime_in_sentence`); `None` is THIS_COMPUTER_IN_SENTENCE.
      pub runtime_name: Option<String> }
  // shell_state
  pub fn runtime_name(&self) -> &str;                    // THIS_COMPUTER_IN_SENTENCE unless set
  pub(crate) fn set_runtime_name(&mut self, name: String);
  ```
  `runtime` is always the name the link was started with: the root sets `options.runtime_name = workspace.runtime().map(runtime_in_sentence)`; `shell_options` gives `LinkConfig::remote` the same; nothing makes these sentences again from a name changed later.
- Exact texts (`<runtime>` is the runtime's name in a sentence; every sentence of `remote_failure_text` not below is unchanged):

  | Where | Text |
  |---|---|
  | banner headline | `Connecting to the daemon on <runtime>…`, `Reconnecting to the daemon on <runtime>…` |
  | `NotInstalled` | `SmithAgents is not installed on <runtime>.` |
  | `Unusable` | `The SmithAgents daemon on <runtime> cannot be used by this app.` |
  | `Older` | `<runtime> runs an older SmithAgents daemon (<v>, protocol <p>; this app needs <v>, protocol <p>).` |
  | `Newer` | `<runtime> runs a newer SmithAgents daemon (<v>, protocol <p>; this app has <v>, protocol <p>). Update this app to use it.` |
  | `DidNotStart`, a port | `The daemon on <runtime> could not listen on port <port>. Choose another HTTPS port for this runtime.` |
  | `DidNotStart`, else | `The daemon did not start on <runtime>.` |
  | `PortInUse` | `Port <port> is already in use on <runtime>. Choose another HTTPS port for this runtime.` |
  | `NotAnswering` | `The daemon on <runtime> is not answering.` |
  | `ForwardReason::Always` | `This runtime always uses an SSH port-forward.` |
  | `ForwardReason::NoHttps` | `The daemon on <runtime> was started without HTTPS. It uses HTTPS after its next start.` |
  | `ForwardReason::Proxied` | `<host> is reached through another machine, so this runtime uses an SSH port-forward.` |
  | `ForwardReason::Impostor` | `Port <port> on <host> is answered by something other than this runtime's daemon.` |
  | `repo_path_label` | `Repository path on <runtime>` (and `Repository path` on this computer, unchanged) |

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/view_models.rs
  #[test]
  fn the_banner_names_the_daemon_on_the_runtime() {
      assert_eq!(banner_text("this computer", &Connection::Connecting, None).as_deref(),
                 Some("Connecting to the daemon on this computer…"));
      assert_eq!(banner_text("build box", &Connection::Reconnecting, Some(&other("no answer"))).as_deref(),
                 Some("Reconnecting to the daemon on build box…\nno answer"));
  }

  // crates/app/tests/workspace_vm.rs: one assertion per row of the table above, with
  // runtime "build box" and destination "dev@build.example", for example
  assert_eq!(remote_failure_text("build box", "dev@build.example", &RemoteError::PortInUse { port: 7443 }),
             "Port 7443 is already in use on build box. Choose another HTTPS port for this runtime.");

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn the_banner_names_the_runtime_and_never_the_workspace(cx: &mut TestAppContext) {
      // Studio (this computer), Lab (`{"kind": "local", "name": "Laptop"}`) and build box
      // (ssh, unnamed); shells whose model stays Connecting
      // Studio open: banner "Connecting to the daemon on this computer…"
      // Lab open: "Connecting to the daemon on Laptop…"; build box: "…on dev@build.example…"
      // the state's runtime_name() is each, and no banner or status text holds "Studio",
      // "Lab" or "build box"
  }

  // crates/app/tests/workspaces.rs, in an_ssh_workspace_gets_a_remote_link_and_keeps_its_app_files_here
  let DaemonPlace::Remote { remote, runtime } = &link.daemon else { panic!() };
  assert_eq!(runtime, "dev@build.example");      // the Workspace is named "build box"
  ```

  `settings_pane.rs`'s remote fixture sets `runtime_name: Some("build box")`, and its label assertions stay "Repository path on build box".

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test view_models the_banner 2>&1 | head -20`.

- [ ] **Step 3: The link** carries the runtime's name, as under Interfaces; its doc says it is the name of the runtime at the link's start (D48). The link's existing debug lines (which log a failure's sentence, and so now its runtime's name) stay as on `main`; this task adds no log line that holds a runtime's name or a destination (`DaemonPlace`'s `Debug` keeps printing its field, renamed `runtime`, as it printed `workspace`).

- [ ] **Step 4: The sentences**, as the table says, and the shell's state and options as under Interfaces. `card_vm_with` gives `forward_reason_text` its `runtime`.

- [ ] **Step 5: Update every test that asserts a changed sentence** (the files listed above); list them in the commit's body.

- [ ] **Step 6: Run the full check.** Expected: clean.

- [ ] **Step 7: Commit** — `feat(app): the banner and the link's failures name the runtime`.

---

### Task 4: The daemon speaks of itself

**Files:**
- Modify: `crates/server/src/secrets/agent_env.rs` (`TOO_MANY_VARIABLES`, `INHERITED_POINTER`), `crates/server/src/secrets/mod.rs` (the unit test that pins `INHERITED_POINTER`, line ~1352), `crates/server/src/service.rs` (`RepoOverlaps`'s message, line ~78; the test comment, line ~1760), `crates/server/src/record_intent.rs` (`NO_REPOSITORY`), `crates/server/src/api.rs` (the doc comment of `repo_match`, line ~1081), `crates/server/src/bin/smithagentsd.rs` (the comment, line ~192), `crates/app/src/view_models.rs` (`repo_code_text`'s `repo_overlaps` only), `docs/plugins.md`: every quotation of those sentences, found by their words and not by line number (`A Workspace's agents are given at most 64 variables.`, `Agents of every Workspace started from the same environment`, and `the record's repository is not a source repository of this Workspace`, which is quoted twice: in the section **In the app** under "An intent from a ticket", where the quotation breaks across two lines before "of this Workspace", and in **An intent from a ticket** under the API), and the API table's row of `GET /v1/repos/match`, whose "Which source repository of this Workspace a record's repository is" becomes "Which source repository of this daemon a record's repository is"
- Create: `crates/server/tests/vocabulary.rs`
- Test: `crates/server/tests/secrets_api.rs`, `crates/server/tests/secrets.rs`, `crates/server/tests/plugin_e2e.rs`, `crates/app/tests/view_models.rs`

**Interfaces:**
- Produces: no new item; the texts below. No error code, status, behaviour or wire value changes.
- Exact texts:

  | Where | From this task on |
  |---|---|
  | `TOO_MANY_VARIABLES` | `This daemon's agents are given at most 64 variables.` |
  | `INHERITED_POINTER` | `Agents of every daemon started from the same environment can read the variable this points at. Point at a variable named SMITHAGENTS_SECRET_…, a command or a provider.` |
  | `ServiceError::RepoOverlaps` | `the folder overlaps another repository of this daemon, or the daemon's home` |
  | `NO_REPOSITORY` (decision 1) | `a repository is required: the record's repository is not a source repository of this daemon` |
  | the app's `repo_overlaps` | `That folder overlaps another repository of this runtime, or SmithAgents' own folder.` |

  The comments: `service.rs` "…a git repository that is not one of the daemon's keeps its own path…"; `api.rs` "Whether a source repository of this daemon is the record's…"; `smithagentsd.rs` "…and a daemon whose repositories are all plain folders needs none."

- [ ] **Step 1: Write the failing test**

  ```rust
  // crates/server/tests/vocabulary.rs
  //! A daemon knows nothing of a Workspace: no line of the daemon's or the core's
  //! source names one (the design's D49). "Cargo workspace" is Cargo's.

  #[test]
  fn the_daemon_and_the_core_never_name_a_workspace() {
      let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
      // every file under crates/server/src and crates/core/src, recursively, read as UTF-8
      // (a file that is not fails the test with its path); each line lower-cased, with every
      // "cargo workspace" taken out, must not contain "workspace"
      assert!(found.is_empty(), "these lines name a Workspace:\n{}", found.join("\n"));  // path:line: text
  }
  ```

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-server --test vocabulary 2>&1 | tail -20`. Expected: the eight lines above.

- [ ] **Step 3: Reword** the sentences and comments, the tests that pin them, and `docs/plugins.md`'s quotations and its `GET /v1/repos/match` row, as the table and the files list say. Then `grep -n -i "of this workspace" docs/plugins.md` finds no quotation of a daemon's sentence: its one hit left is in the paragraph **Start an agent from this branch…**, which Task 10 rewords.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `fix(server): the daemon's sentences speak of the daemon, never of a Workspace`.

---

### Task 5: The Workspaces page: each Workspace with its runtimes, two menus, Rename and a runtime's Edit

A Workspace on the page is a card: its name, **Open** (or **Back to it**) and its menu, and under them one row per runtime, each with its own line and, for the runtime this version uses, its own menu. **Rename…** changes a Workspace's name; a runtime's **Edit…** changes its name and how it is reached. On the open Workspace both stay disabled until Task 8.

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (`PAGE_INTRO`, `UNREADABLE_TEXT`, the row view models, the two menus, `rename_title`, `remove_text`; `row_menu` and `RowMenuVm` are replaced), `crates/app/src/views/workspaces/mod.rs` (the Workspace's card and its runtime rows, the two menus, `PageEvent`, `open_rename`, `open_edit_runtime`), `crates/app/src/views/workspaces/form.rs` (`FormKind::{New, Rename, EditRuntime}`, the "Runtime name" field), `crates/app/src/views/workspaces/remove.rs` (the question's text is the row's), `crates/app/src/app_root.rs` (`rename_workspace`, `edit_runtime`, `SAME_RUNTIME_TEXT`, a new private `RUNTIME_NOT_LISTED_TEXT` beside `NOT_LISTED_TEXT`; `edit_workspace` is removed; `list_on_page` passes the app home)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs` (every test of the page's rows, menus, Edit form and remove question; the helpers `row_texts`, `edit`, `listed_names`)

**Interfaces:**
- Consumes: Task 1's list operations; Task 2's shown names (`runtime_shown_name`, `entry_shown_name`, `kept_shown_name`), `validate_runtime_name`, `other_shown_names`, `runtime_name_taken`, `runtime_default_name`.
- Produces:
  ```rust
  // workspace_vm
  pub struct WorkspaceRowVm {
      pub id: WorkspaceId,
      pub name: String,                     // shown_name_or_id
      pub edit_name: String,                // what the Rename form's field starts with
      pub is_open: bool,
      pub open_label: Option<&'static str>, // None when its first runtime cannot be used
      pub menu: WorkspaceMenuVm,
      /// RUNTIMES_CAPTION over the rows when the Workspace has two or more runtimes.
      pub runtimes_caption: Option<&'static str>,
      pub runtimes: Vec<RuntimeRowVm>,      // in the file's order
      /// What the question before a remove says stays (`remove_text`).
      pub remove_text: String,
  }
  pub struct WorkspaceMenuVm { pub rename: bool, pub remove: Option<bool>, pub reason: Option<&'static str> }
  pub struct RuntimeRowVm {
      pub index: usize,                     // from 0, which the row's element ids carry
      pub shown: String,                    // entry_shown_name
      pub line: String,
      pub note: Option<&'static str>,
      /// The runtime this version uses, which its Edit form starts with; None for every other.
      pub runtime: Option<Runtime>,
      /// Its menu; None: no menu button (every row but the runtime in use, in this version).
      pub menu: Option<RuntimeMenuVm>,
      /// The other runtimes' shown names (`other_shown_names`), which the Edit form checks against.
      pub others: Vec<String>,
  }
  pub struct RuntimeMenuVm { pub edit: bool, pub reason: Option<&'static str> }
  pub fn workspace_rows(list: &WorkspaceList, open: &WorkspaceId, app_home: &Path) -> Vec<WorkspaceRowVm>;
  pub fn workspace_menu(workspace: &Workspace, open: &WorkspaceId) -> WorkspaceMenuVm;
  pub fn remove_text(workspace: &Workspace, app_home: &Path) -> String;
  pub fn rename_title(name: &str) -> String;     // "Rename {name}"
  // edit_title(name) stays "Edit {name}", given the runtime's shown name

  // views::workspaces
  pub enum PageEvent {
      Open(WorkspaceId), Back,
      Create { name: String, runtime: Place },
      Rename { id: WorkspaceId, name: String },
      EditRuntime { workspace: WorkspaceId, runtime: RuntimeId, name: Option<String>, place: Place },
      Remove(WorkspaceId),
  }
  pub fn runtime_row_id(workspace: &WorkspaceId, index: usize) -> ElementId;   // "workspace-runtime-{id}-{index}"
  pub fn runtime_menu_id(workspace: &WorkspaceId, index: usize) -> ElementId;  // "workspace-runtime-menu-{id}-{index}"
  pub const RUNTIMES_CAPTION_ID: &str = "workspace-runtimes-caption";
  pub const ROW_NOTE_ID: &str = "workspace-row-note";          // ROW_LINE_ID is now a runtime row's line
  pub const RUNTIME_NAME_INPUT_ID: &str = "workspace-runtime-name";
  pub const RUNTIME_NAME_ERROR_ID: &str = "workspace-runtime-name-error";
  impl WorkspacesPage {
      pub fn open_rename(&mut self, id: &WorkspaceId, title_name: &str, value: &str, window, cx);
      pub fn open_edit_runtime(&mut self, workspace: &WorkspaceId, row: &RuntimeRowVm, window, cx);
  }

  // app_root
  pub fn rename_workspace(&mut self, id: &WorkspaceId, name: String, cx) -> Result<(), String>;
  pub fn edit_runtime(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId,
                      name: Option<String>, place: Place, cx) -> Result<(), String>;
  ```
- The rows (D45, D2, D10):
  - One runtime: its row's `line` is `Runtime: <shown>` and, for a named usable runtime, ` · <default>` after it ("Runtime: build box · dev@build.example"); a runtime that cannot be used has its note as its line ("Needs a newer SmithAgents", "This version of SmithAgents cannot read this runtime."), as on `main`, and no note.
  - Two or more: the caption "Runtimes", then each row's `line` is `<shown>` (with ` · <default>` for a named usable one); its `note` is `None` for the first usable runtime, `NOT_USED_TEXT` for every other usable one, `NEWER_KIND_TEXT` or `UNREADABLE_TEXT` for one that cannot be used.
  - Open: `Open`, or `Back to it` on the open one; none when the first runtime cannot be used (whatever the others are).
  - The Workspace's menu: `Rename…` always (disabled on the open one in this task); `Remove…` on every Workspace but `local` (disabled on the open one); the line `Open another Workspace first.` above them on the open one. A menu's `reason` is set only when the menu shows a disabled item.
  - A runtime's menu, on the row of the runtime this version uses only: `Edit…` (disabled on the open Workspace, under `Open another Workspace first.`). No other row has a menu in this plan: a runtime's `Remove…` comes with the second plan.
- The forms (one open at a time; choosing the form already open keeps it, any other replaces it, as on `main`):
  - Rename: title `Rename <name>`, the `Name` field filled in, `Save` and `Cancel`.
  - A runtime's Edit: title `Edit <shown name>`; `Runtime name` (filled with its name as shown, empty when it has none, with the placeholder below); its kind as a line, `Runtime: This computer` or `Runtime: Another machine, over SSH`; for another machine the SSH fields filled in; `Save` and `Cancel`. Saving checks the name with `validate_runtime_name`, then `runtime_name_taken(&row.others, <the shown name it would have with the place the fields make>)`, whose sentence shows under the name field; the root checks both again.
  - The runtime name's placeholder, one rule for this form and the New form (Task 6): the default the runtime would have with what the form holds now, `This computer` for this computer, and for another machine the SSH destination as typed and trimmed, with no placeholder while that is blank (decision 12). It is set with `InputState::set_placeholder(text, window, cx)`, which needs the window: `field_changed` takes `window: &mut Window` (the inputs' subscription has it) and sets the placeholder again at each change of the SSH destination; the form sets it when it opens.
  - The remove question (D36): `remove_text` is today's sentence for the one runtime (`remove_local_text` of the Workspace's folder, `remove_ssh_text`, or `NEWER_REMOVE_TEXT` for one that cannot be used); with several runtimes, one line per runtime, `<shown>: <its sentence>`, joined by a line break.
- The root's refusals, each changing nothing: read-only (`LIST_READ_ONLY_TEXT`); the open Workspace (`OPEN_ANOTHER_FIRST`, until Task 8); a name the checks refuse (its sentence); a runtime not listed (`RUNTIME_NOT_LISTED_TEXT`: `That runtime is no longer in the list.`), one this version cannot use (`NEWER_KIND_TEXT`, `UNREADABLE_TEXT`); another kind of place (`SAME_RUNTIME_TEXT`); a shown name taken (Task 2's sentence); a port or address the file would not read back (`runtime_refused`). A save that fails takes the change back and answers `save_failed_text`.
- Exact texts:
  - `PAGE_INTRO`: `A Workspace groups repositories, agents, a queue and routines in this app. Its agents run on its runtime: this computer, or another machine.`
  - `UNREADABLE_TEXT`: `This version of SmithAgents cannot read this runtime.`
  - `NOT_USED_TEXT`: `Not used: this version of SmithAgents uses a Workspace's first runtime only.`
  - `RUNTIMES_CAPTION`: `Runtimes`; `RENAME_LABEL`: `Rename…`; `EDIT_LABEL`: `Edit…`; `REMOVE_LABEL`: `Remove…`; `RUNTIME_NAME_LABEL`: `Runtime name`
  - `SAME_RUNTIME_TEXT` (app_root): `A runtime cannot be changed from this computer to another machine, or back.`

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_workspace_is_listed_with_one_row_per_runtime() {
      // local; Studio: first this computer named "Laptop", more_runtimes: "build box" on
      // dev@build.example, an item of kind "orbital", an item whose id repeats
      let rows = workspace_rows(&list, &WorkspaceId::local(), home);
      let studio = &rows[1];
      assert_eq!(studio.runtimes_caption, Some("Runtimes"));
      let lines: Vec<_> = studio.runtimes.iter().map(|r| (r.line.as_str(), r.note)).collect();
      assert_eq!(lines, [
          ("Laptop · This computer", None),
          ("build box · dev@build.example", Some(NOT_USED_TEXT)),
          ("Runtime 3", Some("Needs a newer SmithAgents")),
          ("Runtime 4", Some("This version of SmithAgents cannot read this runtime.")),
      ]);
      assert!(studio.runtimes[0].menu.is_some() && studio.runtimes[1..].iter().all(|r| r.menu.is_none()));
      assert_eq!(rows[0].runtimes[0].line, "Runtime: This computer");
      assert_eq!(rows[0].runtimes_caption, None);
      assert_eq!(studio.open_label, Some("Open"));
  }

  #[test]
  fn the_workspace_menu_and_the_runtime_menu() {
      // open Studio: rename disabled, remove disabled, reason OPEN_ANOTHER_FIRST; its runtime's
      // Edit… disabled under the same reason; local (not open): rename enabled, no remove, no
      // reason; build box (not open): both enabled, no reason, Edit… enabled, no reason
  }

  #[test]
  fn the_remove_question_names_each_runtime_when_there_are_several() {
      assert_eq!(remove_text(&studio_with_build_box, home), format!(
          "Laptop: Its folder, {}, stays on disk with its intents and chats. Work it has queued \
           keeps running until it is done.\nbuild box: The daemon and everything in \
           ~/.smithagents on dev@build.example stay as they are. The daemon keeps running there \
           until you stop it.", folder.display()));
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn a_workspace_on_the_page_has_its_runtimes_rows_and_two_menus(cx: &mut TestAppContext) {
      // row_texts(studio) == ["Studio", "Open", "Runtime: This computer"]
      // its menu (workspace_menu_id): ["Rename…", "Remove…"]; its runtime's (runtime_menu_id 0): ["Edit…"]
      // a Workspace with more_runtimes: the caption and every row drawn, in order, and only the
      // first row has a menu button
  }

  #[gpui_kit::test]
  fn rename_saves_the_name_and_nothing_else(cx: &mut TestAppContext) {
      // Studio with an unknown key on its entry and a kept item in more_runtimes
      // Rename… -> title "Rename Studio", field "Studio"; type " Lab "; Save
      // file: name "Lab"; every other byte of Studio's entry as before; the row reads "Lab"
  }

  #[gpui_kit::test]
  fn editing_a_runtime_changes_its_name_and_how_it_is_reached(cx: &mut TestAppContext) {
      // build box (ssh, not open): Edit… -> title "Edit dev@build.example", the kind line
      // "Runtime: Another machine, over SSH", Runtime name empty with "dev@build.example" in grey
      // (its placeholder); the SSH destination changed to "dev@gpu.example" makes the
      // placeholder "dev@gpu.example", and cleared, none; the destination put back,
      // type "gpu box", HTTPS port 8443, Save: runtime {"name": "gpu box", "https_port": 8443}
      // in the file; the Workspace's name is unchanged; the row reads
      // "Runtime: gpu box · dev@build.example"
  }

  #[gpui_kit::test]
  fn a_runtime_name_another_runtime_shows_is_refused_under_the_field(cx: &mut TestAppContext) {
      // build box with more_runtimes ["Laptop" on dev@gpu.example]: Edit… of the first, name
      // "laptop", Save -> RUNTIME_NAME_ERROR_ID reads "Another runtime of this Workspace is
      // shown as Laptop. Give this one another name."; the file is unchanged
      // root.edit_runtime(..) with that name -> Err(the same sentence)
  }

  #[gpui_kit::test]
  fn a_workspace_whose_first_runtime_cannot_be_used_can_be_renamed_and_never_opens(cx: &mut TestAppContext) {
      // far: runtime {"kind": "ssh", "destination": "-bad", ...}; newer: runtime {"kind": "orbital", "zone": 1}
      // each row: no Open; line UNREADABLE_TEXT / NEEDS…; Workspace menu ["Rename…", "Remove…"]; no runtime menu
      // Rename newer to "Lab": the file's entry has "name": "Lab" and its `runtime` exactly as read
      // open_workspace and open_from_card on either do nothing: the shell factory is never
      // asked for it, and the open Workspace stays open
  }

  #[gpui_kit::test]
  fn a_runtime_never_changes_kind(cx: &mut TestAppContext) {
      // root.edit_runtime(studio, studio's runtime, None, Place::Ssh(..)) ->
      // Err("A runtime cannot be changed from this computer to another machine, or back.")
  }
  ```

  The existing page tests are rewritten to these menus and forms, their checks kept (the open Workspace's refusals, read-only, a save that fails is taken back, the form kept or replaced, Escape, focus): among them `the_open_workspace_cannot_be_edited_or_removed_and_local_is_never_removed`, `editing_renames_and_saves` (becomes Rename's), `editing_an_ssh_workspace_keeps_its_runtime` (becomes a runtime's Edit), `an_entry_of_a_newer_kind_can_only_be_removed` (now: Rename… and Remove…), `ssh_entries_this_version_cannot_read_are_kept_and_never_reach_ssh`, `the_edit_form_and_the_question_name_a_workspace_as_its_row_does`, `edit_on_the_row_being_edited_keeps_its_form_and_what_was_typed`, `edit_over_the_new_form_takes_its_place`, `a_rename_that_cannot_be_saved_is_taken_back`, `an_edit_in_a_second_app_process_is_refused_and_changes_nothing`. `row_texts` returns the name, the Open button's label, then each runtime row's line and note, in order.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm a_workspace_is_listed 2>&1 | head -20`.

- [ ] **Step 3: The view models and texts**, as under Interfaces.

- [ ] **Step 4: The page**: a Workspace's card (its name and Open on one line with its menu button, then the caption and the runtime rows, each its line, its note under it in the muted tone, and its menu button at its end). `set_list` closes a Rename or Edit form whose Workspace or runtime is no longer listed.

- [ ] **Step 5: The forms and the root**, as under Interfaces; `on_page_event` handles `Rename` and `EditRuntime` as `Edit` was.

- [ ] **Step 6: Run the full check.** Expected: clean.

- [ ] **Step 7: Commit** — `feat(app): the Workspaces page lists each Workspace's runtimes, with Rename and a runtime's Edit`.

---

### Task 6: The New form's runtime group

**Files:**
- Modify: `crates/app/src/views/workspaces/form.rs` (the New form shows `Runtime name` above `Runtime`; its placeholder follows the choice and the destination; `choose_where` and `step_choice` pass the window through), `crates/app/src/views/workspaces/mod.rs` (`PageEvent::Create`), `crates/app/src/app_root.rs` (`create_workspace`), `crates/app/src/workspace_vm.rs` (`HTTPS_HELP`)
- Test: `crates/app/tests/app_root.rs`, `crates/app/tests/workspace_vm.rs`

**Interfaces:**
- Consumes: Task 5's `RUNTIME_NAME_LABEL`, the form's runtime name field; Task 2's `validate_runtime_name`, `runtime_default_name`.
- Produces:
  ```rust
  PageEvent::Create { name: String, runtime_name: Option<String>, place: Place }
  pub fn create_workspace(&mut self, name: String, runtime_name: Option<String>, place: Place,
                          window: &mut Window, cx: &mut Context<Self>) -> Result<WorkspaceId, String>;
  ```
- The New form (D32): `Name`; then the runtime's fields as one group, with no caption in this plan: `Runtime name` (optional), `Runtime` (the choice, `This computer` chosen, or `Another machine, over SSH`), and for the second the SSH fields as built. The runtime name's placeholder follows Task 5's one rule for both forms: the default the runtime would have with what the form holds now, `This computer` for this computer, and for another machine the SSH destination as typed and trimmed, with no placeholder while that is blank. It is set with `InputState::set_placeholder(text, window, cx)`, which needs the window: besides `field_changed` (Task 5), `choose_where` takes `window: &mut Window`, passed from the radios' `on_change` and from `step_choice`, and sets it again at each change of the choice. A runtime name the checks refuse shows under its field and nothing is created.
- Exact text: `HTTPS_HELP`: `The daemon listens on this port on every network address of that machine (0.0.0.0) unless you change Listen address. It answers nothing without its daemon's token.`

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn a_new_workspace_can_name_its_first_runtime(cx: &mut TestAppContext) {
      // open the New form: the fields read, top to bottom, "Name", "Runtime name", "Runtime"
      // the runtime name's placeholder is "This computer"; choosing Another machine and typing
      // " dev@build.example " makes it "dev@build.example"
      // Name "Studio", Runtime name "Laptop", This computer, Create:
      // the file's new entry is {"id": <id>, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"}}
      // and the opened Workspace's row reads "Runtime: Laptop · This computer"
      // without a runtime name: {"kind": "local"}, as today's app writes it
  }

  #[gpui_kit::test]
  fn a_runtime_name_longer_than_60_characters_is_refused(cx: &mut TestAppContext) {
      // RUNTIME_NAME_ERROR_ID reads "A name has at most 60 characters."; nothing is created
  }

  // crates/app/tests/workspace_vm.rs, in the test that pins the form's texts
  assert_eq!(HTTPS_HELP, "The daemon listens on this port on every network address of that \
      machine (0.0.0.0) unless you change Listen address. It answers nothing without its daemon's token.");
  ```

  `a_new_ssh_workspace_is_saved_then_opened`, `the_form_refuses_under_each_field_and_sends_nothing` and `this_computer_hides_the_ssh_fields_and_their_refusals` keep their checks with the new field in its place.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test app_root a_new_workspace_can_name 2>&1 | head -20`.

- [ ] **Step 3: The New form and the root**, as under Interfaces: `create_workspace` checks the runtime name again and adds it with `WorkspaceList::add`.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a new Workspace's first runtime can be named`.

---

### Task 7: The card's two elements and the runtime's popover

The card at the top of the left pane is two elements: the Workspace's button (its dot, its name, its menu) and, under it, the runtime's line, a keyboard stop of its own outside the button, which carries the popover (D23 with one active runtime, D28). The line no longer says how another machine is reached: the popover does.

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (`CardVm`, `card_vm`, `card_vm_with`, the texts below), `crates/app/src/views/workspaces/card.rs` (the two elements; `info_lines`, `info_description`; its module doc)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs` (every card test: among them `the_card_of_a_remote_workspace_follows_its_path`, `a_long_runtime_line_is_cut_to_the_card`, `a_runtimes_readings_show_in_a_popover_on_its_line`, `the_runtimes_line_is_a_keyboard_stop_inside_the_card`, `a_held_queue_marks_the_runtimes_line`, `the_compact_card_carries_the_popover_and_the_mark`, `the_open_popover_says_what_is_true_now`, `the_dot_follows_the_connection`)

**Interfaces:**
- Consumes: Task 2's `runtime_shown_name`, `runtime_default_name`; Task 3's `runtime` sentence name and `forward_reason_text`; `smithagents_core::{VERSION, PROTOCOL}`.
- Produces:
  ```rust
  pub struct CardVm {
      pub name: String,                     // the Workspace's name as shown
      pub initial: String,
      pub status: CardStatus,
      pub held: bool,
      /// The runtime's line, drawn as it is: "Runtime: <shown name>".
      pub runtime_line: String,
      /// A named runtime's default, under its line in the popover.
      pub default_name: Option<String>,
      /// D28's item 2: the connection's lines, top to bottom.
      pub connection: Vec<String>,
      /// While connected, daemon_version_text().
      pub version: Option<String>,
      pub tooltip: String,                  // "{name}\nRuntime: {shown name}"
      /// The expanded card's button: "Workspace {name}, {state}".
      pub a11y_label: String,
      /// The expanded card's runtime line: "Runtime: {shown name}, {state}", and ", queue held" while held.
      pub runtime_a11y_label: String,
      /// The compact card, whose one node is its marker (no runtime line beside it):
      /// "Workspace {name}, Runtime: {shown name}, {state}", and ", queue held" while held.
      pub compact_a11y_label: String,
  }
  pub fn card_vm(workspace: &Workspace, runtime: &str, connection: &Connection,
                 banner: Option<&BannerVm>, path: Option<&PathInUse>, held: bool) -> CardVm;
  pub fn connected_text(path: Option<&PathInUse>) -> String;
  pub fn daemon_version_text() -> String;     // format!("Daemon {VERSION}, protocol {PROTOCOL}")
  ```
  `card_vm_with` is removed; `card_status`, `card_status_of`, `card_status_text`, `card_dot` stay. `runtime` is the link's sentence name (Task 3), for the reasons; the shown name and the default come from `workspace.runtime()`.
- The popover, top to bottom (in the compact pane after the Workspace's name, as on `main`):
  1. `Runtime: <shown name>`; for a named runtime, its default under it (`dev@build.example`, `This computer`).
  2. Connected: `connected_text(path)` (`Connected`; for another machine `Connected over HTTPS, port <port>` or `Connected through an SSH port-forward`), then on the forward its reason and the "still listens" sentence as built. Not connected: `Connecting…` or `Reconnecting…` (from the model's connection) while the banner is a warning, then the banner's lines after its headline; `Not connected` while it is an error, then the banner's text.
  3. Connected: `Daemon <VERSION>, protocol <PROTOCOL>`.
  4. Connected: a held queue, in `status-warn`, as built.
  5. Connected: the machine's readings as built, or `No readings yet.`
  The accessible description of the expanded runtime line is every popover line after its first; that of the compact card's marker is every popover line after the Workspace's title, so it starts with `Runtime: <shown name>`. In both, each line is said as drawn, ended with a `.` when it ends with neither `.` nor `…`, and the lines are joined by a space. For this computer, connected, with three readings, the expanded line's description is "Connected. Daemon 0.1.0, protocol 7. CPU 42%. Memory 6.1 GB free. Disk 120 GB free." (`0.1.0` and `7` being `VERSION` and `PROTOCOL`), and the compact marker's is the same after "Runtime: This computer. ".
- The elements: `CARD_ID` is the Workspace's button: its dot, its name (with `CARD_NAME_ID`'s tooltip) and its caret; a press anywhere on it opens the Workspace's menu, as built; expanded, its accessible name is `a11y_label`. `CARD_RUNTIME_ID` is under the button, outside it, inside the card's frame: a `Group` and a keyboard stop (Tab reaches the button, then the line), named `runtime_a11y_label`, reading `Runtime: <shown name>` on one line, cut with an ellipsis and never wrapped, with the held queue's mark at its end; the popover shows while the pointer rests on it or it has the focus, as built. A press, Enter or Space on it opens nothing. The compact card is as built: its marker (`CARD_MARKER_ID`) and the presentational button around it are both named `compact_a11y_label`, and the marker is described as above.
- Exact texts: `CONNECTED_TEXT` `Connected`; `Connected over HTTPS, port <port>`; `FORWARD_CONNECTED_TEXT` `Connected through an SSH port-forward`; `CONNECTING_TEXT` `Connecting…`; `RECONNECTING_TEXT` `Reconnecting…`; `CARD_NOT_CONNECTED_TEXT` `Not connected` (`view_models::NOT_CONNECTED_TEXT`, "Not connected to the daemon", is another text and stays as it is); the version line `Daemon <VERSION>, protocol <PROTOCOL>`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_card_says_the_workspace_and_its_runtime_apart() {
      // build box (ssh dev@build.example, runtime named "gpu box"), connected over the forward Always
      let vm = card_vm(&ws, "gpu box", &Connection::Connected, None, Some(&forward_always), false);
      assert_eq!(vm.runtime_line, "Runtime: gpu box");
      assert_eq!(vm.default_name.as_deref(), Some("dev@build.example"));
      assert_eq!(vm.connection, ["Connected through an SSH port-forward",
                                 "This runtime always uses an SSH port-forward."]);
      assert_eq!(vm.version, Some(format!("Daemon {}, protocol {}", VERSION, PROTOCOL)));
      assert_eq!(vm.a11y_label, "Workspace build box, connected");
      assert_eq!(vm.runtime_a11y_label, "Runtime: gpu box, connected");
      assert_eq!(vm.compact_a11y_label, "Workspace build box, Runtime: gpu box, connected");
      assert_eq!(vm.tooltip, "build box\nRuntime: gpu box");
      // HTTPS: ["Connected over HTTPS, port 7443"]; this computer: ["Connected"], no default
      // reconnecting with a warning banner "Reconnecting to the daemon on gpu box…\nno answer":
      //   connection ["Reconnecting…", "no answer"], version None, a11y "… connecting"
      // an error banner "SmithAgents is not installed on gpu box.":
      //   ["Not connected", "SmithAgents is not installed on gpu box."], "… not connected"
      // held: runtime_a11y_label "Runtime: gpu box, connected, queue held" and
      //   compact_a11y_label "Workspace build box, Runtime: gpu box, connected, queue held";
      //   a11y_label stays "Workspace build box, connected"
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn the_runtimes_line_is_its_own_element_under_the_workspaces_button(cx: &mut TestAppContext) {
      // texts_in(CARD_ID) == ["Studio"]; label(CARD_RUNTIME_ID) == "Runtime: This computer"
      // the line's bounds are below the button's and not inside them
      // Tab from the button gives the line the focus; a click, Enter and Space on the line
      // open no menu; a click on the button opens the Workspace's menu
      // node(CARD_RUNTIME_ID).label() == "Runtime: This computer, connected"
      // card_label == "Workspace Studio, connected"
      // rested_popover(CARD_RUNTIME_ID) == ["Runtime: This computer", "Connected",
      //     &format!("Daemon {VERSION}, protocol {PROTOCOL}"), NO_READINGS_TEXT]
  }
  ```

  `the_card_of_a_remote_workspace_follows_its_path` is rewritten to the new texts and keeps every step: the line stays `Runtime: dev@build.example` through every path; the popover says the path, its reason and the "still listens" sentence while connected, the connection's word and the failure's sentence while not.

  `the_compact_card_carries_the_popover_and_the_mark` keeps every assertion, in the new words (its Workspace is the built-in one of a new home, "Main" since Task 2):
  - `card_label` and the marker's label stay `"Workspace Main, Runtime: This computer, connected, queue held"` (now `compact_a11y_label`, the same text);
  - the marker's description is `format!("Runtime: This computer. Connected. Daemon {VERSION}, protocol {PROTOCOL}. Queue held: CPU use is at 91%. CPU 91%. Memory 6.1 GB free. Disk 120 GB free.")`, compared with `assert_eq!` as before;
  - the popover's lines are `["Main", "Runtime: This computer", "Connected", <the version line>, "Queue held: CPU use is at 91%", "CPU 91%", "Memory 6.1 GB free", "Disk 120 GB free"]`, by the pointer and by the keyboard;
  - the mark's place and paint, the marker's role, `CARD_ID`'s absent role, the popover under the card, the one keyboard stop, Escape, Enter and Space opening the menu and the focus coming back, and the Tab that leaves: unchanged.

  `a_long_runtime_line_is_cut_to_the_card` (a 255-character destination, the longest the file reads) asserts, in place of today's checks on `CARD_ID` (which the line has left):
  - (a) the whole text in the label: `label(CARD_RUNTIME_ID)` is `format!("Runtime: {destination}, connected")`;
  - (b) the drawn text (`test_support::texts`, the one reading `format!("Runtime: {destination}")`) has its right edge inside the left pane's frame (`bounds(LEFT_PANE_ID)`), and so has `CARD_RUNTIME_ID`;
  - (c) `CARD_RUNTIME_ID`'s height equals that of a short runtime line (`Runtime: This computer`, after opening the built-in Workspace): one line, cut with an ellipsis, never wrapped;
  - (d) `card_tooltip` (on `CARD_NAME_ID`) is `[format!("build box\nRuntime: {destination}")]`, and the rested popover's first line is `format!("Runtime: {destination}")`, both whole;
  - (e) the same four checks for a runtime named with 60 characters (`"w".repeat(60)`, the longest name), its line `Runtime: <the name>`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm the_card_says 2>&1 | head -20`.

- [ ] **Step 3: The view model**, as under Interfaces; the card reads its banner from `state.banner()` and its sentence name from `state.runtime_name()`.

- [ ] **Step 4: The card's two elements and its popover**, as under Interfaces; its module doc says them.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): the card shows the Workspace and its runtime as two elements`.

---

### Task 8: Renaming the open Workspace and its runtime

A name is a label (D4, D34, D48): **Rename…** works on the open Workspace, and a runtime's **Edit…** on the open Workspace changes its name, while its SSH fields stay disabled (D46). The new name shows at once where it is a label (the card, its tooltip, the runtime's line and popover, the page and its way back); every sentence about the connection keeps the name the link was started with.

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (`workspace_menu` and the runtime's menu on the open Workspace), `crates/app/src/views/workspaces/form.rs` (the Edit form of the open Workspace's runtime: its SSH fields and Connection choice drawn disabled under the line `Open another Workspace first.`), `crates/app/src/views/workspaces/mod.rs` (`open_edit_runtime` gives the form whether its Workspace is open), `crates/app/src/views/workspaces/card.rs` (`set_workspace`), `crates/app/src/app_root.rs` (a weak handle on the open shell's card; `rename_workspace` and `edit_runtime` on the open Workspace; `open_workspace_changed`)
- Test: `crates/app/tests/app_root.rs`, `crates/app/tests/workspace_vm.rs`

**Interfaces:**
- Consumes: Task 5's `rename_workspace`, `edit_runtime`, `RuntimeRowVm`; Task 7's `CardVm` and card.
- Produces:
  ```rust
  // views::workspaces::card
  impl WorkspaceCard { pub(crate) fn set_workspace(&mut self, workspace: Workspace, cx: &mut Context<Self>); }
  pub const SSH_FIELDS_REASON_ID: &str = "workspace-ssh-fields-reason";   // views::workspaces (form)
  // app_root (private)
  card: WeakEntity<WorkspaceCard>,          // the open shell's card, set by build_shell
  fn open_workspace_changed(&mut self, cx: &mut Context<Self>);
  ```
  `open_workspace_changed` gives the card the open Workspace as the list holds it now and the shell's state its shown name (`ShellState::set_workspace_name`, then a notify); `save_change` calls it after a saved change to the open Workspace. Nothing else changes in the shell: no link is stopped or started, and `ShellState::runtime_name` is never set again. After Tasks 3 and 10 nothing in `crates/app/src` reads `ShellState::workspace_name`: it is kept current all the same, for the later plans of the design (decision 14), and this task's test pins it.
- The menus on the open Workspace: the Workspace's `Rename…` enabled, `Remove…` disabled, the line `Open another Workspace first.` above them; its runtime's `Edit…` enabled, with no line. As in Task 5, a menu's `reason` is set only when the menu shows a disabled item: the open built-in Workspace's menu (`Rename…` only, enabled) has no line.
- `edit_runtime` on the open Workspace takes the name and refuses any other change of the place with `OPEN_ANOTHER_FIRST` (D46); the form sends the place it opened with.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn the_open_workspace_can_be_renamed_and_shows_it_at_once(cx: &mut TestAppContext) {
      // Studio open; Rename… -> "Lab", Save: the file says "Lab"; the card's name, its tooltip
      // ("Lab\nRuntime: This computer") and "Workspace Lab, connected" read Lab on the next
      // frame; the page's "Back to Lab"; the factory was asked for no new shell; the shell
      // state is the same entity; state.workspace_name() == "Lab"
  }

  #[gpui_kit::test]
  fn a_runtime_renamed_while_its_link_fails_shows_its_new_name_where_it_is_a_label(cx: &mut TestAppContext) {
      // build box open (ssh, unnamed), its shell Reconnecting with an Other failure "no answer"
      // banner: "Reconnecting to the daemon on dev@build.example…\nno answer"
      // its runtime's Edit…: the SSH fields are disabled, SSH_FIELDS_REASON_ID reads
      // "Open another Workspace first."; Runtime name "gpu box", Save
      // card: label(CARD_RUNTIME_ID) == "Runtime: gpu box"; the popover's first lines
      // "Runtime: gpu box", "dev@build.example"; the row "Runtime: gpu box · dev@build.example"
      // banner and status: still "…on dev@build.example…"; state.runtime_name() unchanged
      // no new shell and no link restarted: the factory was asked for no shell since, and the
      // shell's state is the same entity
      //
      // The stopped case, the design's own: the same steps with build box's link stopped on
      // LinkFailure::Stopped { message: "SmithAgents is not installed on dev@build.example.",
      // kind: NotInstalled } (an error banner). After the rename to "gpu box": the card's line
      // and the popover's first lines say "gpu box"; the banner and the popover's failure line
      // still read "SmithAgents is not installed on dev@build.example.", the sentence made
      // before the rename
  }

  #[gpui_kit::test]
  fn the_open_workspaces_runtime_keeps_how_it_is_reached(cx: &mut TestAppContext) {
      // root.edit_runtime(open, its runtime, Some("x"), <another https_port>) -> Err(OPEN_ANOTHER_FIRST)
      // and the file is unchanged; with the same place it is Ok and only the name changes
      // Remove… on the open Workspace is still refused
  }

  // crates/app/tests/workspace_vm.rs: Task 5's the_workspace_menu_and_the_runtime_menu, updated
  // open Studio: rename enabled, remove disabled, reason OPEN_ANOTHER_FIRST; its runtime's
  // Edit… enabled, no reason; the built-in Workspace open: rename enabled, no remove, no reason
  ```

  `the_open_workspace_cannot_be_edited_or_removed_and_local_is_never_removed` becomes `the_open_workspace_can_be_renamed_but_not_removed_and_local_is_never_removed`, with the same checks of what stays refused.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test app_root the_open_workspace_can_be_renamed 2>&1 | head -20`.

- [ ] **Step 3: The menus, the form and the root**, as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): the open Workspace and its runtime can be renamed`.

---

### Task 9: The guides and the design documents

**Files:**
- Modify: `docs/workspaces.md` (rewritten in section 1's words), `docs/limits.md` (lines ~7, ~34–36, ~65, ~113–118, ~145, ~232–236), `docs/plugins.md` (the opening paragraph of **In the app**, and lines ~1521, ~1753, ~1947, ~1969; not the paragraph **Start an agent from this branch…**, which Task 10 rewords), `docs/superpowers/specs/2026-11-23-smithagents-architecture-design.md` (the glossary's sentence at ~786–789, the roadmap's heading "Chain B  where a Workspace runs" at ~842, the open question at ~903–909), `docs/superpowers/specs/2026-11-28-workspaces-and-remote-runtimes-design.md` (its sentence "One daemon home is one Workspace")
- Test: none of its own (Task 10's test reads `docs/*.md`); every quoted text is the code's, so check each against its constant

**What the guides say** (each text quoted as the code has it after Tasks 1 to 8):

- `docs/workspaces.md`, in this order. **What a Workspace is**: the grouping you make in this app, a name and its runtimes, and with them their repositories, agents, intents, queues and routines; a **runtime** is a destination where a daemon runs and manages its agents: this computer, or another machine reached with `ssh`; this version uses a Workspace's first runtime only, and lists others a newer SmithAgents wrote as not used. **The built-in Workspace**: always there, never removed, its runtime this computer, whose daemon's folder is the app home; a new home names it "Main", and a home that had it named "Local" keeps that name. **The card and the start page**: the card's two elements (the Workspace's button, the runtime's line "Runtime: <shown name>"), the popover's lines in Task 7's order with each text, the names for assistive technology; the page's sentence (`PAGE_INTRO`), a Workspace's card with its runtimes' rows and its two menus as Task 5 and Task 8 have them, "Runtimes", "Not used: this version of SmithAgents uses a Workspace's first runtime only.", "Needs a newer SmithAgents", "This version of SmithAgents cannot read this runtime."; Rename… and a runtime's Edit…, and on the open Workspace what can and cannot change. **A runtime's name**: optional, 1 to 60 characters, shown by default as "This computer" or its SSH destination, unique among a Workspace's runtimes (the sentence), and a rename shows where the name is a label while the banner and a failure keep the name the connection started with until the Workspace is opened again. **A new Workspace**: Name, then Runtime name, Runtime and the SSH fields. **A runtime on another machine** (the chapter "A Workspace on another machine", reworded): every sentence of the banner and of a failure as Task 3's table has it, the reasons for a port-forward, "Repository path on <runtime>", `HTTPS_HELP`. **What a new runtime's daemon starts without**, **a sign-in per runtime** (was "per Workspace": each daemon reads its own `secrets.toml`), **limits** (each runtime's daemon owns its limits; never shared or added up), **switching and quitting** ("Connecting to the daemon on <runtime>…"), **removing a Workspace** (the question, with a line per runtime when there are several), **where the files are**, and **the list's file**: the design's D8 example with "Main", `runtime` and `more_runtimes`, a runtime's `id`, `name` and `connect`, what is kept as read and why, what an older SmithAgents does with the file (it opens each Workspace with its first runtime and keeps the rest), and that launching writes nothing. **When the list cannot be read**, **a second app process**, **another tool's files**, **not built / known gaps** (several runtimes in use: the second plan).
- `docs/limits.md`: "With several Workspaces" becomes "With several runtimes": each runtime's daemon keeps its own limits, token counts, plan readings and **Agents working at once**; two runtimes on this computer read the same machine; nothing is added up across them. The popover paragraph says Task 7's lines. `<home>` is a runtime's daemon folder: the app home for the built-in Workspace's runtime, and `~/.smithagents/app-workspaces/<id>/` for the runtime on this computer of any other Workspace. "(the daemon of a Workspace on another machine, with HTTPS)" becomes "(a daemon on another machine, with HTTPS)".
- `docs/plugins.md`: in the opening paragraph of **In the app**, "What the desktop app shows of a plugin comes from the open Workspace's daemon" becomes "What the desktop app shows of a plugin comes from the daemon on the open Workspace's runtime"; "Those decide which code a process loads or where it runs" becomes "Those decide which code a process loads, or where it finds its programs and its home"; "another Workspace's token variable" becomes "another runtime's token variable"; "the daemon of a Workspace on another machine" becomes "a daemon on another machine"; "on the machine the Workspace's daemon runs on" becomes "on the daemon's machine".
- The architecture design's glossary: "A Workspace has one or more runtimes. Each has its own daemon, with its own home and its own limits. The app's list holds a Workspace's runtimes in their order; until the second plan of 'A Workspace and its runtimes' the app uses the first only." The roadmap's heading: "Chain B  a Workspace's runtimes". The open question: marked resolved by `2026-11-30-workspace-runtimes-design.md` (peers put together in the app; the home-and-workers pick replaced). The older design's sentence: "A daemon's folder is one runtime of one Workspace."

- [ ] **Step 1: Write the guides**, as above. Then run Task 10's phrase list over `docs/*.md` (not `docs/superpowers/`), by Task 10's rule: each file's lines joined (trimmed, joined by one space, runs of white space made one), any case, a phrase counting only where the next character is not a letter or the text ends. The phrases: `Where it runs`, `Workspace on another machine`, `Workspace on this computer`, `Workspaces on this computer`, `Workspace runs`, `Workspace is on`, `remote Workspace`, `local Workspace`, `SSH Workspace`, `Workspace's daemon`, `Workspace's token`, `Workspace's machine`, `this Workspace on`, `Workspace's banner`. Expected: none found, so the guides leave Task 10 nothing.

- [ ] **Step 2: Check every quoted text against its constant or function** (`grep` each in `crates/app/src` and `crates/server/src`), and the guides' links and anchors (`#a-runtime-on-another-machine` and the other renamed headings, from every guide that links to them).

- [ ] **Step 3: Run the full check.** Expected: clean.

- [ ] **Step 4: Commit** — `docs: the guides speak of a Workspace and its runtimes`.

---

### Task 10: The remaining texts and the vocabulary test

**Files:**
- Create: `crates/app/tests/vocabulary.rs`
- Modify: `crates/app/src/record_actions_vm.rs` (`StartPlace`, `start_place`, `start_agent_question`), `crates/app/src/views/record_pane/actions.rs` (its one call of `start_place`, line ~622), `docs/plugins.md` (the paragraph **Start an agent from this branch…** under **In the app**, which quotes the question: below), and every comment and doc the test finds in `crates/app/src` and `crates/client/src` (on `main` today, in the app: `shell.rs`, `lib.rs`, `workspace_vm.rs`, `link.rs`, `app_state.rs`, `shell_state.rs`, `workspaces.rs`, `app_root.rs`, `views/record_pane.rs`, `views/settings/repositories.rs`, `views/workspaces/{mod.rs,form.rs}`, less what earlier tasks reworded). In the client, only what the test names: on `main` today that is the one doc comment of `ForwardReason::Impostor` in `crates/client/src/remote/connect.rs` ("this Workspace's daemon"); nothing else of the client is reworded, since `feat/remote-runtimes` changes it
- Test: `crates/app/tests/record_actions_vm.rs`, `crates/app/tests/record_pane.rs`

**Interfaces:**
- Produces:
  ```rust
  pub enum StartPlace { ThisComputer, AnotherMachine { runtime: String } }   // no longer Copy
  /// `runtime` is the open runtime's name in a sentence (ShellState::runtime_name).
  pub fn start_place(runtime: &str, remote: bool) -> StartPlace;
  ```
- Exact text (decision 9): for another machine, `<checks_out>` is `the branch of that name in the repository on <runtime>, as it is there now, into a new worktree on that machine`; everything else of the question is unchanged.
- `docs/plugins.md`, the paragraph **Start an agent from this branch…**: "once the daemon has said, for that record, that a source repository of this Workspace whose `origin` names" becomes "once the daemon has said, for that record, that one of its source repositories whose `origin` names"; "The match, the checkout and the agent's commands all happen on the Workspace's runtime (this computer, or another machine); the question says which ("on this computer", or "on this Workspace's runtime (another machine)" and then "on that machine")." becomes "The match, the checkout and the agent's commands all happen on the open Workspace's runtime (this computer, or another machine); the question says which: "on this computer", or "in the repository on <runtime>", the runtime's name as the banner says it, and then "on that machine"." Nothing else of the paragraph changes.
- The test's phrases, whatever the case (D3 and D47): `Where it runs`, `Workspace on another machine`, `Workspace on this computer`, `Workspaces on this computer`, `Workspace runs`, `Workspace is on`, `remote Workspace`, `local Workspace`, `SSH Workspace`, `Workspace's daemon`, `Workspace's token`, `Workspace's machine`, `this Workspace on`, `Workspace's banner`.
- If `main` brought the install over SSH's sentences into this branch (Global Constraints), they are reworded here by the design's second table: "The folder of this Workspace on <name> cannot be written, so the daemon cannot be put there. Choose another folder with Edit…, or make it writable there." becomes "The daemon's folder on <runtime> cannot be written, so the daemon cannot be put there. Choose another folder with Edit…, or make it writable there."; "Port <port> is this Workspace's daemon's." becomes "Port <port> is this runtime's daemon's."; "… Upgrade… on the Workspace's banner replaces it, after asking." becomes "… Upgrade… on this runtime's row replaces it, after asking."; every `<name>` there is the runtime's shown name. A sentence another merged build added is reworded in the app's voice inside section 1's table.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/vocabulary.rs
  //! Nothing the app, the client or a guide says has a Workspace run somewhere (the
  //! design's D3). `docs/superpowers/` is history and is not read.

  #[test]
  fn no_sentence_says_a_workspace_runs_somewhere() {
      // every file under crates/app/src and crates/client/src, recursively, and every
      // docs/*.md (not docs/superpowers/). Each file's lines are joined into one text: each
      // line trimmed, a leading `//!`, `///`, `//` or `*` taken off, a trailing `\` taken off,
      // joined by one space, runs of white space made one space, lower-cased; so a phrase
      // broken across lines of a comment, a string or a paragraph is found
      // each phrase, lower-cased, must not occur: an occurrence counts only when the next
      // character is not a letter, or the phrase ends the text (`occurs(text, phrase)`)
      assert!(found.is_empty(), "these files say a Workspace runs somewhere:\n{}", found.join("\n"));
      // `found`: "<path>: <phrase>: …<40 characters around it>…"
  }

  #[test]
  fn a_phrase_counts_only_as_a_whole_word_at_its_end() {
      assert!(!occurs("a workspace is only ever shown", "workspace is on"));
      assert!(!occurs("the workspace is one of them", "workspace is on"));
      assert!(occurs("a workspace is on build box", "workspace is on"));
      assert!(occurs("a workspace is on", "workspace is on"));
      assert!(occurs("where it runs.", "where it runs"));
  }

  // crates/app/tests/record_actions_vm.rs
  assert_eq!(start_place("dev@build.example", true),
             StartPlace::AnotherMachine { runtime: "dev@build.example".into() });
  // the question holds "the repository on dev@build.example, as it is there now, into a new
  // worktree on that machine" and not the Workspace's name "Build box"
  ```

  `record_pane.rs`'s remote fixture sets `runtime_name: Some("dev@build.example")` and asserts the same.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test vocabulary 2>&1 | tail -40`. Expected: the files and phrases left.

- [ ] **Step 3: Reword** `StartPlace`'s question, the guide's paragraph that quotes it (as above), and every comment and doc the test names (in the client, those only), each in section 1's words (a comment that said "a Workspace on another machine" says "a runtime on another machine", "the Workspace's daemon" says "the runtime's daemon", and so on).

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `fix(app): every remaining text speaks of a runtime, and a test keeps the words`.

---

## Decisions made while planning

1. **A daemon sentence the design did not list.** `NO_REPOSITORY` in `crates/server/src/record_intent.rs` (plugin tools' second plan, merged after the design was written) says "…not a source repository of this Workspace", and two comments (`api.rs`, `service.rs`) name a Workspace. Task 4 rewords them by D49's pattern ("…of this daemon"), with the guide's quotations of the sentence and its row of `GET /v1/repos/match`; the vocabulary test would refuse them otherwise. Cost if wrong: one constant, its two tests and two places of `docs/plugins.md`.
2. **The model's shape.** `Workspace { id, name, runtimes }` with `runtimes` private and never empty; today's `Runtime` enum becomes `Place`, and `Runtime` is the design's struct. `Entry` goes: a Workspace whose first runtime this version cannot use is a `Workspace` whose first entry is `Kept`. Why: the design's types, and one place for "never empty". Cost if wrong: names.
3. **`more_runtimes` that is not a list of runtimes** (`[]`, `null`, a value of another type) is a key this version does not know, kept with its value; the writer writes `more_runtimes` only when a Workspace has more than one runtime. Why: a placeholder `null` for an empty list would change what the file holds. Cost if wrong: the second plan, which adds runtimes, writes over such a value at the same place.
4. **A key the writer leaves out is taken out** (`shift_remove`), never written as `null`: a first runtime read as `{"kind": "local", "id": "<its Workspace's id>", "nice": 1, "name": null, "connect": true}` is written `{"kind": "local", "nice": 1}`. Why: D8's "left out". Cost if wrong: a hand-written `null` or `true` does not survive a save; both mean what absence means.
5. **A blank name of a Workspace whose first runtime is `ssh`** keeps that runtime unreadable, as `main` keeps such an entry; renaming the Workspace repairs it. Why: the file's rules stay as they are. Cost if wrong: one line of `parse_entry`.
6. **In this plan only the runtime in use has a menu** (`Edit…`). A runtime's `Remove…` is the second plan's, for usable and unusable runtimes alike; a Workspace is still removed whole. Cost if wrong: an unusable item of `more_runtimes` can be dropped only by removing its Workspace until then.
7. **Shown names are compared ignoring letter case**, and a kept runtime's shown name ("Runtime 3") counts. Why: "Build box" and "build box" would read as one runtime in a list. Cost if wrong: one comparison.
8. **The card's drawn line and the popover's first line read "Runtime: <shown name>"** with the word, as D23 draws it, replacing the small fix's bare drawn line; with one runtime the line carries no path any more (D23), which the popover says. Cost if wrong: one constant.
9. **The plugin tools' start question names the runtime** on another machine ("…in the repository on <runtime>, as it is there now…"), with the link's sentence name. Why: it is a safety question, and naming the machine is more exact than "this Workspace's runtime (another machine)"; with several runtimes (the fourth plan) it must name one anyway. Cost if wrong: one sentence.
10. **Rename… and a runtime's Edit… stay disabled on the open Workspace until Task 8**, which brings the path that shows a new name at once, so no task leaves a label that lags behind the list.
11. **The card gets a new name through a weak handle the root keeps** on the open shell's card (`AppRoot::card`), and the shell's state through `set_workspace_name`; the root still keeps no strong handle on either. Why: one explicit path (D4's cost), testable without a link.
12. **The runtime name's placeholder follows what the form holds, in the New form and the Edit form alike, and there is none while the SSH destination is blank.** Why: "user@host" there would read as a name to type. Cost if wrong: one condition.
13. **The vocabulary test joins each file's lines** (comment markers and a string's trailing `\` taken off) before it looks, so a phrase broken across two lines is found, and a phrase counts only when the next character is not a letter or it ends the text ("a Workspace is only" is not "a Workspace is on"). Cost if wrong: a rare false finding, reworded where it is.
14. **`ShellOptions.workspace_name` and `workspace_is_remote` keep their names and places**, and `runtime_name` is added at the end, so `feat/secrets-service`'s additions at the ends of `shell.rs` and `shell_state.rs` meet no rename (a textual conflict where both append is still expected, and both are kept). `ShellState::workspace_name` stays the open Workspace's name as shown, a label nothing reads after Task 10, kept current for the later plans.
15. **`Rename…` is offered for every Workspace**, also one whose first runtime this version cannot use (D45's table); on `main` such an entry could only be removed. Its runtime is written back exactly as read.
16. **The frozen older reader lives in `crates/app/tests/older_app/`**, a module of one test binary, so it is never compiled into the app.

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" list (the first plan's part), section 1's two tables and the Review Focus above.
- Nothing is pushed and no pull request is opened until the owner asks.
