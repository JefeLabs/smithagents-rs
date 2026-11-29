# Plugin Tools in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The tools a Workspace's plugins declare appear on that Workspace's icon rail; a tool opens its view in the bottom pane (or the right pane), one generic table of the plugin's records that sorts, filters, pages and expands to child records; a selected record shows its detail in the right pane.

**Architecture:** The first task is a daemon fix carried over from the daemon plan: a cascade restarts the listing of every resource whose records it removed. Then the link reads every plugin's status and the tools when it connects, merges each `plugin_updated` event into the status it holds (`PluginStatus::apply_event`) and reads the tools again after one; a new `PluginsModel` inside the shell's model keeps them, with a revision per resource that tells an open table to read again. Every text, cell and paging decision is a pure function or a pure state machine in new view-model files (`tools_vm.rs`, `table_vm.rs`, `filters_vm.rs`, `detail_vm.rs`), tested without a window; the views draw their answers, the table through gpui-component's virtual `DataTable`. The bottom pane is the shell's own flex child below the dock area, so it runs under the center and the right pane.

**Tech Stack:** Rust stable, edition 2021; GPUI and gpui-component through `gpui-kit` 0.11 (`DataTable`/`TableState`/`TableDelegate`, `Icon`, `resize_handle`, `DropdownMenu`, `Input`) and `gpui-kit-assets` (the Lucide catalog, `AllAssets`); tokio, axum and sqlx in the daemon; the crates `smithagents-core` and `smithagents-client`.

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`, plan 2 of its section 7 ("Tools in the app"), sections 4.2, 4.4, 4.11. What the daemon offers: `docs/superpowers/plans/2026-11-28-plugin-typed-data-and-tools.md` and `docs/plugins.md`. Several Workspaces: `docs/workspaces.md`. The three host actions and the new kind of intent origin are the second plan of this branch, `docs/superpowers/plans/2026-11-29-plugin-tools-host-actions.md`, built after this one.

## Scope

In this plan: the daemon fix; the rail from data; the bottom pane; the right pane for `right` tools; the table (cells by type, header sorting, filter chips, paging on scroll, rows that expand to children); the row detail; icons (any catalog name, files from the daemon, the generic fallback); the plugin guide's app side.

Not in this plan: the host actions and the record origin of an intent (the second plan); actions, runs, the approval sheet, the "Changes" tool and the form renderer (design plan 3); the selection bar and multi-select (they come with the first thing that acts on a selection, design plan 3); the "Alerts" tool and "Save this filter as a monitor" (plan 5); prompt-based operation buttons (plan 7); plugin settings and sign-in screens (a non-goal of the design).

## Global Constraints

**Words and the repository**
- The product is SmithAgents. The grouping is a **Workspace**, never a "Space". A plugin's command-line program is a **command**; a **tool** is an entry on the icon rail. An agent runtime is the machine or container where agents run, never a word for a daemon.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments, docs or commit messages. Test repositories are `octo/alpha`-style placeholders; paths in docs are `/path/to/...`.
- `unsafe` stays forbidden. Plain English in comments and docs, in the voice of the code around them.

**Hard rules**
- Work only in `.worktrees/plugin-tools-app` on `feat/plugin-tools-app`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`. Never install anything. No new crate dependency in this plan. Never stop or signal a process you did not start.
- Files several parts edit (`crates/app/src/shell.rs`, `shell_state.rs`, `model.rs`, `link.rs`, `view_models.rs`, `views/status_bar.rs`): each task's edits there are small and named in its Files list; new view models go in new files. Another branch edits `link.rs` (a remote daemon over SSH): keep `link.rs` edits to the lines this plan names.

**Tests**
- App view tests are pure, or headless with `#[gpui_kit::test]`, `open_shell_options`, the root helpers of `crates/app/tests/common/root.rs` and the fakes of `crates/app/tests/common` (this plan adds `common/tools.rs`). Link tests run the real daemon with `fake-claude`, as `crates/app/tests/link.rs` does. Daemon tests use the scripted runtimes, the fixture plugins and the loopback `FakeGitHub` of `crates/server/tests/plugin_e2e.rs`.
- No test runs a real `claude`, `gh`, `git` host, `mise` or `agent-browser`, uses the network beyond loopback, captures the screen, opens a native dialog or a real browser, or launches the app. A test's time is fixed (`ShellOptions::clock`), never the real clock.

**The full check**
- From the worktree's root, last before each task's commit, in the foreground with the longest timeout available: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It takes its turn by itself: `GATE BUSY` (exit 75) means run the very same command again at once. Judge it by `cargo test` exit 0 and the clippy, fmt and themegen exits, never by pass counts. There are no known flaky tests: a failing test is a real failure until shown otherwise.
- One commit per task, in the style of `git log` (`fix(server): …`, `feat(app): …`), with a body saying what changed and why, ending with the co-author trailer your session gives.

**Numbers**
- No migration and no change to `smithagents_core::PROTOCOL` in this plan: it changes no wire type and no route.
- A table reads pages of **100** (`limit=100`) and holds at most **2,000** records; an expanded row reads one page of at most **200** children. A filter menu shows the daemon's values (at most 200); a condition takes at most **50** values; a `contains` text is 1 to 256 characters.
- An icon file is at most **32 KiB** (the daemon's limit, checked again by the app).
- The bottom pane: **280 px** high at first, **120** to **1000 px** as saved or dragged; the dock area above it keeps at least **160 px**.
- A read after an event waits at most the link's existing 3 s (`LIMITS_READ_TIMEOUT`).

**What the daemon gives** (D1, on `main`)
- `smithagents_core::plugin`: `PluginStatus { id, name, state, resources, icon, tools, views, not_honoured, .. }`, `ResourceStatus { kind, label, item_count, last_ok_at, last_error, syncing, shape, fields, .. }`, `FieldInfo { key, label, ty, role, sortable, filterable, values, to, parent }`, `EnumValueInfo { value, label, tone, category }`, `ViewInfo { id, resource, columns, sort, filters, filter /* "where" */, children }`, `ChildrenInfo { resource, columns, sort }`, `SortInfo { by, dir }`, `ToolInfo { id, plugin_id, tool_id, label, icon, placement, view, state }`, `IconRef::{Name { name }, File { version }}`, `PluginState`, `ItemsPage { items, next }`, `ResourceItem { id, title, url, updated_at, version, fields, synced_at }`, `ValuesPage { values, more }`. `PluginStatus::for_event` and `PluginStatus::apply_event`.
- `smithagents_client::Client`: `plugins()`, `tools()`, `plugin_items(id, kind, &PluginItemsParams)`, `plugin_values(id, kind, field)`, `tool_icon(id, tool) -> (bytes, version)`; `PluginItemsParams { limit, after, q, sort, filter, parent }`.
- A page token belongs to its query (sort, filter, parent, `q`); used with another it answers `bad_cursor`. A sort is `<key>:asc` or `<key>:desc`. `ToolInfo.view.sort` is always filled.
- Events: `plugin_updated` carries a status without what the plugin declares (fields, shape, tools, views, not honoured); `resource_synced { plugin_id, resource, upserted, deleted, at }` is published for the resource that ran, never for the child resources a cascade emptied.
- A default view's id is its resource's kind and can equal a declared view's id. **The app keys a view, its table and its state by the tool's full id (`<plugin>:<tool>`), never by a view id.**
- An indexed `text`, `enum` or `link` value over 1024 bytes is stored and returned with its record but reads as no value in the daemon's sorts and filters. The table shows such a value as it is and never says it is missing.
- The GitHub plugin's icon is the catalog name `github`; its tools `github:pulls` (`git-pull-request`), `github:issues` (`circle-dot`), `github:repos` (`git-branch`), all `bottom`.

**Several Workspaces** (`docs/workspaces.md`)
- A shell belongs to one Workspace and has its own model, link and daemon. Tools, their records, their icons, the bottom pane's tool and the selected record live in that shell (its `ShellState` and views) and go with it at a switch: nothing of one Workspace shows in another.
- A failed read of the plugins or the tools never fails the connect.
- The start page covers the shell while it shows; the root keeps the focus out of the shell then, so no key reaches a tool's pane under it.

**Colours and sizes**
- Every colour is a theme token through `crate::theme_adapter` (`token_paint`, `region_paint`); no literal colour. Tones map to tokens: `ok` → `status-ok`, `warn` → `status-warn`, `error` → `status-error`, `info` → `status-info`, `neutral`, none or any other → `muted-foreground`. `cargo themegen check` is part of the full check.

**Texts a person reads** (the design gives none of these; they are this plan's, in the app's voice)
- A tool's button: tooltip and accessible name `<label>`, or `<label> (needs attention)` when its plugin is not ready.
- A tool's pane: heading `<label>`; a button `Close` (bottom pane only).
- Its plugin's state (`<name>` is the plugin's name, else its id; `<message>` the daemon's message on one line):

  | State | Sentence |
  |---|---|
  | `needs_auth` | `<name> cannot sign in: <message>` |
  | `needs_settings` | `<name> needs settings: <message> Plugins are configured through the daemon's API until the app has a screen for it.` |
  | `needs_setup` | `<name> cannot start: <message>` |
  | `failed` | `<name> has stopped: <message>` |
  | `load_failed` | `<name> did not load: <message>` |
  | `disabled` | `<name> is turned off.` |

- The resource's last sync, when it failed: `The last sync failed: <last_error>`.
- The table: `Loading…`; `Nothing listed yet.` (no rows, the resource never synced); `No records.` (no rows, no filter); `No records match these filters.` (no rows under a filter, the view's preset included); `Could not load the records: <reason>` with a button `Try again`; `Showing the first 2,000 records. Sort or filter to see the others.`
- Under an expanded row: `Loading…`, `None.`, `Showing the first 200.`, `Could not load these: <reason>`.
- A cell: a bool is `Yes` or `No`; a datetime its age as `age_text` writes it (`now`, `5m`, `4h`, `3d`); a number with `,` between thousands and at most two decimals (`1,234`, `2.5`); no value draws nothing.
- Filter chips (Task 7): `<Label>` while unset; `<Label>: Open, Draft` (more than three: `<Label>: bug, ui, docs and 2 more`); `<Label>: Yes`; `<Label> contains "octo"`; `<Label>: at least 5`, `<Label>: at most 9`, `<Label>: 5 to 9`; `<Label>: last 7 days`, `<Label>: last hour`, `<Label>: over 7 days ago`, `<Label>: over an hour ago`; `<Label>: after Jan 1, 2026`, `<Label>: before Jan 1, 2026`; `<Label>: github.com/octo/alpha`. Menu items `Last hour`, `Last day`, `Last 7 days`, `Last 30 days`, `Over an hour ago`, `Over a day ago`, `Over 7 days ago`, `Over 30 days ago`, `Any time`; `Yes`, `No`, `Any`; `Clear`; `Loading…`; `Could not load the values`; `More values are not listed.`. The editor line: placeholders `Contains…`, `At least`, `At most`; buttons `Apply`, `Clear`. A button `Reset filters`.
- The detail (Task 8): heading the record's title; each declared field as `<Label>` and its value; `URL` and `Updated` last; a collapsible `Other fields` holding the undeclared fields as JSON.

## Review Focus

1. **A sort or filter change while a page is in flight.** The late page is dropped, never mixed into the new order, and its token is never sent with the new query (Task 5, `a_sort_change_while_a_page_is_in_flight_drops_that_page`; Task 6, `clicking_a_sortable_header_sorts_in_the_daemon`).
2. **A parent removed and added again.** Its children all come back in the daemon (Task 1, `a_repository_removed_and_added_again_comes_back_with_its_issues_and_pull_requests`), and an open table of the children reads again although no `resource_synced` names them (Task 6, `a_cascade_refreshes_the_open_table`).
3. **Switching Workspaces.** Nothing of one Workspace's tools, rows, icons, bottom pane or detail shows in another (Task 2 and Task 4, `a_switch_drops_the_tools_and_the_bottom_pane_of_the_workspace_it_leaves`; Task 8, `a_switch_drops_the_detail`).
4. **What a plugin sends.** A catalog name with path characters, upper case or an unknown name draws the generic icon; an icon file is drawn as a one-colour mask from its bytes, never parsed into the app's views; a file over 32 KiB is not drawn (Task 3); a long text value reads as itself (Task 5, `a_long_text_is_shown_as_it_is`).
5. **Thousands of records.** The table reads pages as it is scrolled, holds at most 2,000 records and says so, and a refresh neither drops the place the user scrolled to nor shows half a refresh (Task 5, `pages_follow_their_token_and_stop_at_two_thousand_rows`, `a_refresh_reads_as_many_rows_as_are_held_and_swaps_them_in_at_the_end`).

## Decisions made while planning

1. **The bottom pane is the shell's own flex child, below the dock area and between the left pane and the rail**, not gpui-component's bottom dock: gpui-base 0.11 draws a `DockArea`'s bottom dock inside the center's column, between the left and right docks (`DockArea::render`), so it cannot run under the right pane as the parent spec's layout has it. This answers the parent spec's open risk. The left pane is the shell's own child for the same kind of reason. Cost if wrong: the layout code of one pane.
2. **What is remembered.** The bottom pane's open state and height go in `app-layout.json` as a `bottom_dock` entry the shell writes itself (as it writes `left_dock`), so they are app-wide like the right dock's width; no layout version change, since older files lack the entry (default) and older builds never read it. The tool the bottom pane shows goes in the Workspace's `app-state.json` as `"bottom_tool": "<plugin>:<tool>"`: tools belong to a Workspace. A right-placed tool and the record detail are not remembered; the right pane comes back on its last built-in entry, as today. A remembered tool shows once the tools are loaded and list it; until then, or when they do not, the pane is not drawn and the id is kept.
3. **How plugin data reaches the app.** At connect the link reads `GET /v1/plugins` and `GET /v1/tools` after the limits status and sends `Action::PluginsLoaded` before `Connected`; when either read fails it sends `Action::PluginsUnknown` (nothing of the plugins is drawn) and the connect goes on. After forwarding each `plugin_updated` event the link reads `GET /v1/tools` again and sends `Action::ToolsLoaded`; while the statuses are unknown it reads both and sends `PluginsLoaded`. A read that fails or takes over 3 s sends nothing. The model merges an event into the status it holds with `apply_event` and ignores one for a plugin it does not hold. Events replayed after the connect-time read may briefly show a state that read had already moved past; the next event corrects it.
4. **When a table reads again.** Each resource has a data revision in the model, raised by a `resource_synced` that names it, by a `resource_synced` with deletions for any resource it descends from (by its parent refs), by a `plugin_updated` that changes its `item_count`, and for every resource by each `PluginsLoaded`. An open table reads again when the revision of its resource (its rows) or of its children's resource (its expanded rows) moves.
5. **What a table holds.** The records of the pages read for its current query, at most 2,000, read 100 at a time as the end comes into view; for each expanded row, one page of at most 200 children. A sort or filter change drops the rows and the token, and starts a new generation: an answer of an older generation is dropped when it arrives. A refresh reads the query again from its first page until it holds as many records as before (or the end), keeps showing the old rows meanwhile and swaps the new ones in at once; a second change during a refresh asks for one more refresh after it. A `bad_cursor` answer to a next page starts a refresh. A failed refresh keeps the rows shown.
6. **Child rows are drawn in the parent's columns**, by position: the child's first column in the first slot (indented), each other child column as `<Label>: <value>` in the next slot, and any child columns past the parent's last slot joined into that slot with ` · `. The parent's header names only the parent's columns. Cost if wrong: how a child row looks.
7. **Icons.** The app's asset source serves the whole Lucide catalog bundled by `gpui-kit-assets` 0.11 (`gpui_kit::assets::AllAssets`, about 1 MiB more in the binary; the hand-kept `AppIcons` list goes), so any catalog name draws. A name is drawn only when it matches `^[a-z][a-z0-9-]{0,63}$` and the catalog has `icons/<name>.svg`; `github` is in it (one of gpui-kit's retained icons). Anything else draws the generic plugin icon, Lucide's `puzzle`. An icon file is fetched once per tool and version from `GET /v1/plugins/{id}/tools/{tool}/icon` and drawn by GPUI's SVG renderer from its bytes (`Icon::data`) as a one-colour mask in the rail's foreground, the design's "one shape in the theme's icon colour"; it is never parsed into the app's own elements. A fetch that fails, or bytes over 32 KiB, draw the generic icon and are not asked for again until the next connect.
8. **A plugin that is not ready keeps its tools on the rail, marked with a dot** (`status-warn` for `needs_auth`, `needs_settings`, `needs_setup`; `status-error` for `failed`, `load_failed`), and its view shows its state sentence above its table, which still lists the records stored. The fix is the daemon's message (it says what to run, such as `Run: gh auth login`); for missing settings the sentence adds that settings go through the daemon's API for now.
9. **The rail's plugin group** sits below the built-in entries after a divider, in the daemon's order, and scrolls when it does not fit.
10. **Filters.** The view's preset (`where`) is the table's starting filter: each of its conditions is a chip that can be changed or cleared, and `Reset filters` returns to it. A condition in effect on a field the view does not offer still has its chip. Enum, tags and ref fields take a menu of values (an enum's declared labels first, then the daemon's values for the field), bool a menu `Yes`/`No`/`Any`, datetimes a menu of spans, text and link fields a `contains` editor and numbers a `min`/`max` editor, each on one editor line under the chips.
11. **The detail leaves out fields with no value**, and a declared field whose stored value does not fit its type (stored before a declaration changed) is shown under `Other fields` instead.
12. **The texts under Global Constraints are this plan's**, in the app's voice: the design gives none for the rail, the panes, the plugin states, the table, the filters or the detail.
13. **The daemon fix restarts at once.** A resource a cascade restarted is due at once, as `Store::restart_listing` makes a resource; `apply_page` and `delete_unseen` say which resources they restarted (`Applied`), and `delete_unseen` takes the time to stamp. The cascade's restart is in the transaction that removes the rows.

---

## The test fixture of the app tests

Task 2 creates `crates/app/tests/common/tools.rs` and the later tasks use it, so they agree on what each field is. It holds:

- `github_status() -> PluginStatus`: a plugin `github` named `GitHub`, `ready`, icon `{"kind":"name","name":"github"}`, with four resources built by hand (the app does not parse manifests):
  - `repository`, label `Repositories`, shape `repository`: `repository` (text, `Repository`, role `repository`), `default_branch` (text, `Default branch`), `stars` (number, `Stars`, sortable), `private` (bool, `Private`, filterable).
  - `branch`, `Branches`, shape `branch`: `repository` (ref to `repository`, `Repository`, role `repository`, parent, filterable), `branch` (text, `Branch`, role `branch`), `protected` (bool, `Protected`, filterable), `commit` (text, `Commit`).
  - `issue`, `Issues`, shape `ticket`: `repository` (ref, `Repository`, role `repository`, parent, filterable), `reference` (text, `Reference`, role `reference`), `status` (enum, `Status`, role `status`, filterable; `open` "Open" tone `ok`, `completed` "Completed" `neutral`, `not_planned` "Not planned" `neutral`), `author` (text, `Author`, filterable), `labels` (tags, `Labels`, filterable), `comments` (number, `Comments`, sortable), `body` (text, `Body`, role `body`), `created_at` (datetime, `Created`, sortable).
  - `pull_request`, `Pull requests`, shape `change`: `repository` (ref, role `repository`, parent, filterable), `reference`, `status` (enum; `draft`, `open`, `merged` tone `info`, `closed`), `author`, `branch` (text, `Branch`, role `branch`), `base_branch` (text, `Base branch`, role `base_branch`).
  - Views: `issues` (columns `reference`, `title`, `status`, `author`, `labels`, `comments`, `updated_at`; filters `status`, `author`, `labels`, `repository`; where `{"status": ["open"]}`), `pulls` (columns `reference`, `title`, `status`, `author`, `branch`, `updated_at`; filters `status`, `author`; where `{"status": ["open", "draft"]}`), `repos` (columns `title`, `default_branch`, `stars`; filters `private`; children `branch` with columns `title`, `protected`, `commit`), each sort `updated_at:desc`.
  - Tools, in this order: `github:pulls` (`Pull requests`, `git-pull-request`, view `pulls`), `github:issues` (`Issues`, `circle-dot`, view `issues`), `github:repos` (`Repositories`, `git-branch`, view `repos`), all `bottom`, state `ready`.
- `github_tools() -> Vec<ToolInfo>` (the status's tools), `with_state(status, PluginState) -> PluginStatus` (the status and its tools in that state), `right_tool_status() -> PluginStatus` (a plugin `notes` named `Notes` with one resource `note` (`title` only), one tool `notes:recent`, `Recent notes`, placement `right`, no icon).
- `item(id, title, fields: serde_json::Value) -> ResourceItem` (no url, `updated_at` and `synced_at` at `2026-11-29T09:00:00Z`), `page(items, next: Option<&str>) -> ItemsPage`.
- `FakeTools`, implementing `ToolCommands` (Task 2): it records every call in `calls: RefCell<Vec<ToolCall>>` (`ToolCall::Items { plugin, resource, params }`, `Values { plugin, resource, field }`, `Icon { plugin, tool }`); an items or values call waits until the test answers it (`answer_items(Result<ItemsPage, LinkError>)`, `answer_values(Result<ValuesPage, LinkError>)`, oldest first, as `FakeIntents::answer` does); an icon call answers at once with what `set_icon(tool_id, Result<(Vec<u8>, String), LinkError>)` gave, else `icon_not_found`. `items_params(&self) -> Vec<(String, PluginItemsParams)>` lists the items calls' resources and params in order.

---

### Task 1: A cascade restarts the listing of the records it removed

D1 left this for this plan (its whole-branch review, finding 2): a repository removed and added again can come back without its child records, because the cascade that removes the children leaves the children resources' cursors in place.

**Files:**
- Modify: `crates/server/src/store.rs` (`Applied`; `delete_with_children` reports the kinds it removed rows of; `apply_page` and `delete_unseen` restart them in their transaction), `crates/server/src/plugins/manager/run.rs` (`store_page` and the sweep after a complete listing), `docs/plugins.md` (the parent rule's known limit, and the GitHub details)
- Modify, to keep compiling: the callers of `apply_page` and `delete_unseen` in `crates/server/tests/plugin_store.rs` (its `apply` helper maps an `Applied` to `(upserted, deleted)`, so its assertions keep their numbers), `crates/server/tests/plugin_manager.rs`, `crates/server/tests/plugin_e2e.rs`
- Test: `crates/server/tests/plugin_store.rs`, `crates/server/tests/plugin_manager.rs`, `crates/server/tests/plugin_e2e.rs`

**Interfaces:**
- Produces, in `smithagents_server::store`:
  ```rust
  /// What a page, or the sweep after a complete listing, changed.
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct Applied {
      /// Rows of the resource itself that changed.
      pub upserted: u32,
      /// Rows of the resource itself that were removed.
      pub deleted: u32,
      /// The other resources a cascade removed rows of, sorted and each once:
      /// each one's listing was restarted.
      pub restarted: Vec<String>,
  }
  pub async fn apply_page(&self, id: &str, resource: &str, run_id: &str, page: &SyncPage,
      at: DateTime<Utc>, listing_id: Option<&str>, listing_from_start: bool,
      manifest: &Manifest) -> Result<Applied, StoreError>;
  pub async fn delete_unseen(&self, id: &str, resource: &str, listing_id: &str,
      at: DateTime<Utc>, manifest: &Manifest) -> Result<Applied, StoreError>;
  ```
- A restart, in the transaction that removed the rows: `UPDATE resource_sync SET cursor = NULL, listing_id = NULL, listing_from_start = 1, next_due_at = <at> WHERE plugin_id = ? AND resource = ?` for each restarted kind. `schema`, `failures`, `last_error` and the run times stay. A resource with no sync row has no cursor to drop and still counts as restarted.
- In the manager, under `plugin.sync_writes` (the sweep takes it too now), each restarted resource's `ResourceLive` gets `sync.cursor = None`, `sync.listing_id = None`, `sync.listing_from_start = true`, `sync.next_due_at = Some(at)` and `due = Instant::now()`, the same `at` the store got; then `inner.wake.notify_one()`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/plugin_store.rs (org <- repository <- branch, as seed_three_levels makes them)
  #[tokio::test]
  async fn a_cascade_restarts_the_listing_of_every_resource_it_removed_rows_from() {
      let (store, m) = store_and_three_level_manifest().await;
      seed_three_levels(&store, &m).await;
      store.restart_listing("p", "branch", "fp-branch", time(AT)).await.unwrap();
      let midway = |cursor: &str| SyncState {
          cursor: Some(cursor.into()), listing_id: Some("L1".into()), listing_from_start: false,
          next_due_at: Some(time("2026-12-01T00:00:00Z")), ..SyncState::default()
      };
      store.save_sync_state("p", "repository", &midway("r-cur")).await.unwrap();
      store.save_sync_state("p", "branch", &midway("b-cur")).await.unwrap();

      // o2 has no stored repository: nothing below it goes, nothing restarts.
      let quiet = store.apply_page("p", "org", "run", &page(vec![], &["o2"], None),
          time(AT), None, false, &m).await.unwrap();
      assert_eq!((quiet.deleted, quiet.restarted.as_slice()), (1, &[] as &[String]));
      assert_eq!(store.sync_state("p", "branch").await.unwrap().cursor.as_deref(), Some("b-cur"));

      // o1 takes r1 and r2, and b1 and b2 with them.
      let applied = store.apply_page("p", "org", "run", &page(vec![], &["o1"], Some("o-cur")),
          time(AT), None, false, &m).await.unwrap();
      assert_eq!(applied.restarted, ["branch", "repository"]);
      for kind in ["repository", "branch"] {
          let s = store.sync_state("p", kind).await.unwrap();
          assert_eq!((s.cursor, s.listing_id, s.listing_from_start, s.next_due_at),
                     (None, None, true, Some(time(AT))), "{kind}");
      }
      assert_eq!(store.sync_state("p", "branch").await.unwrap().schema.as_deref(), Some("fp-branch"));
      assert_eq!(store.sync_state("p", "org").await.unwrap().cursor.as_deref(), Some("o-cur"));
  }

  #[tokio::test]
  async fn the_sweep_of_a_complete_listing_restarts_the_children_it_removed() {
      // as a_complete_listing_removes_the_children_of_what_it_no_longer_returns, with a branch
      // sync row whose cursor is "b-cur": the sweep of "L2" answers deleted 1 and
      // restarted ["branch"], and the branch row's cursor is None; a sweep that removes a
      // repository with no branch restarts nothing
  }

  // crates/server/tests/plugin_manager.rs (the typed fixture: issue's parent is repository)
  #[tokio::test]
  async fn a_cascade_restarts_the_childrens_listing_in_the_manager_too() {
      // `repository` lists r1 and r2 the first time, r2 only after that, each a complete
      // listing; `issue` answers typed_pages; two pages a run (two_pages_a_run)
      m.run_due().await;
      assert_eq!(issue_cursors(&rt), [None, Some("1".into())], "stopped at \"2\"");
      m.sync_now("typed", "repository").await.unwrap();
      m.run_due().await;
      // r1's issues a and d went with r1, and the issue listing, due at once, started again
      // from the beginning, not from the "2" it had stopped at (the script lists a and d
      // again: what this pins is where the listing starts)
      assert_eq!(issue_cursors(&rt)[2], None);
      assert_eq!(env.store.sync_state("typed", "issue").await.unwrap().cursor.as_deref(), Some("2"));
  }

  // crates/server/tests/plugin_e2e.rs
  #[tokio::test]
  async fn a_repository_removed_and_added_again_comes_back_with_its_issues_and_pull_requests() {
      // FakeGitHub serves the fixtures, and a second repository octo-org/gadgets (the widgets
      // repository answer with every "widgets" made "gadgets"; its issues and pulls `[]`).
      // Reply gains an optional gate (a tokio Semaphore the server acquires before it
      // answers): gadgets' branches answer `[]` only when the test opens the gate.
      // 1. settings [widgets]; until repository 1, branch 2, issue 2, pull_request 3.
      // 2. settings [gadgets]: until the repository list is [github.com/octo-org/gadgets], the
      //    issue and pull-request counts are 0, and the fake has seen gadgets' branches
      //    request (held): the plugin's one run is held there, so no issue run can start.
      // 3. settings [gadgets, widgets], then open the gate.
      // Inside that window the issue cursor would still hold widgets' mark; restarted, it
      // does not:
      gh.until("widgets is back whole", |p| item_counts(p)
          == [("repository".into(), 2), ("branch".into(), 2), ("issue".into(), 2), ("pull_request".into(), 3)]).await;
      assert_eq!(gh.item_ids("issue").await, [format!("{REPO_ID}#1"), format!("{REPO_ID}#3")]);
      assert_eq!(gh.item_ids("pull_request").await.len(), 3);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_store cascade_restarts 2>&1 | tail -20`. Expected: no field `restarted` (the tests do not compile).

- [ ] **Step 3: The store.** `delete_with_children` also returns the kinds other than `resource` of which it removed at least one row; `apply_page` and `delete_unseen` restart those kinds as under Interfaces before they commit and answer `Applied`. Update the doc comments of both.

- [ ] **Step 4: The manager.** `store_page` applies `restarted` to the live state under the lock it already holds; the sweep in `fetch` takes `plugin.sync_writes` around `delete_unseen` and does the same; both pass `inner.now()` as `at`.

- [ ] **Step 5: The guide.** In `docs/plugins.md`, replace the parent rule's "A known limit" bullet with: when a cascade removes records of a resource, that resource's listing starts again from the beginning (its cursor and listing are dropped in the same transaction, and it is due at once), so a plugin that keeps a mark in its cursor lists a returning parent's children in full. In the GitHub details, replace the known-limit sentences of "A repository removed from `repositories` goes with everything under it" with: the issue, pull-request and branch listings then start again from the beginning, so a repository added back lists all its issues and pull requests.

- [ ] **Step 6: Run the full check.** Expected: clean.

- [ ] **Step 7: Commit** — `fix(server): a cascade restarts the listing of the records it removed`.

---

### Task 2: Plugins and tools reach the shell's model

**Files:**
- Create: `crates/app/src/plugins_model.rs`, `crates/app/src/link/tools.rs`, `crates/app/tests/common/tools.rs` (the fixture above), `crates/app/tests/plugins_model.rs`
- Modify: `crates/app/src/model.rs` (one field, three actions, two event arms, one accessor), `crates/app/src/link.rs` (`mod tools;` and its re-export; the two reads in `connect_and_forward`'s fetch and their send; the `forward` hook), `crates/app/src/shell_state.rs` (the tool commands seam), `crates/app/src/shell.rs` (`ShellOptions::tool_commands`), `crates/app/src/lib.rs`, `crates/app/tests/common/mod.rs` (`pub mod tools;`)
- Test: `crates/app/tests/plugins_model.rs`, `crates/app/tests/link.rs` and `crates/app/tests/intent_link.rs` (their connect sequences), the unit tests in `crates/app/src/link.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: the core types and client methods under Global Constraints.
- Produces:
  ```rust
  // smithagents_app::plugins_model
  #[derive(Debug, Default)]
  pub struct PluginsModel { /* statuses: Option<Vec<PluginStatus>>, tools, revisions */ }
  impl PluginsModel {
      /// A `PluginsLoaded` was applied, and no `PluginsUnknown` since.
      pub fn known(&self) -> bool;
      /// The tools in the daemon's rail order; empty while not known.
      pub fn tools(&self) -> &[ToolInfo];
      /// A tool by its full id.
      pub fn tool(&self, id: &str) -> Option<&ToolInfo>;
      pub fn plugin(&self, id: &str) -> Option<&PluginStatus>;
      pub fn resource(&self, plugin: &str, kind: &str) -> Option<&ResourceStatus>;
      /// Moves when the resource's records may have changed (Decision 4); 0 before.
      pub fn data_revision(&self, plugin: &str, kind: &str) -> u64;
  }

  // smithagents_app::model
  Action::PluginsLoaded { plugins: Vec<PluginStatus>, tools: Vec<ToolInfo> }  // replaces both
  Action::PluginsUnknown                                                         // drops both
  Action::ToolsLoaded(Vec<ToolInfo>)                                            // replaces the tools; ignored while not known
  impl ShellModel { pub fn plugins(&self) -> &PluginsModel; }

  // smithagents_app::link (defined in link/tools.rs, re-exported)
  pub trait ToolCommands {
      fn plugin_items(&self, plugin: &str, resource: &str, params: PluginItemsParams)
          -> LocalBoxFuture<'static, Result<ItemsPage, LinkError>>;
      fn plugin_values(&self, plugin: &str, resource: &str, field: &str)
          -> LocalBoxFuture<'static, Result<ValuesPage, LinkError>>;
      /// The bytes and version of the icon file the tool shows.
      fn tool_icon(&self, plugin: &str, tool: &str)
          -> LocalBoxFuture<'static, Result<(Vec<u8>, String), LinkError>>;
  }
  impl ToolCommands for DaemonLink { /* through Commander::run, as the other commands */ }

  // smithagents_app::shell_state
  impl ShellState {
      /// The injected tool commands, else the link; `None` offline.
      pub fn tool_commands(&self) -> Option<&dyn ToolCommands>;
      pub(crate) fn set_tool_commands(&mut self, commands: Rc<dyn ToolCommands>);
  }
  // smithagents_app::shell
  pub struct ShellOptions { /* … */ pub tool_commands: Option<Rc<dyn ToolCommands>> }
  ```
- The model: `Action::Event` of `PluginUpdated(status)` is merged with `PluginStatus::apply_event` into the held status of that id (none held: ignored), and the state of that plugin's entries in `tools()` becomes the event's at once; `ResourceSynced` raises revisions as Decision 4 says. `PluginsLoaded`, `PluginsUnknown`, `ToolsLoaded` and a merged event count as changes (`revision`) when they change what is held. A reconnect keeps what was loaded until the next connect's `PluginsLoaded` or `PluginsUnknown`.
- The link: `connect_and_forward`'s fetch reads `client.plugins()` and `client.tools()` after the limits status, kept as results as the limits are; after `send_limits_at_connect` it sends `PluginsLoaded` (both read) or `PluginsUnknown` (logged as a warning), then `Connected`. `forward` gains `plugins_known: bool` and `reread: impl FnMut(bool) -> impl Future<Output = Option<Action>>`: after it sends an event whose kind is `PluginUpdated` it calls `reread(known)` under `LIMITS_READ_TIMEOUT`, sends its answer when there is one, and is known from a `PluginsLoaded` on. In `link/tools.rs`, `reread` answers `ToolsLoaded(client.tools())` when known, `PluginsLoaded` of both reads when not, `None` (a debug log) on a failure. `DaemonLink::start`'s doc lists the new actions.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/plugins_model.rs
  #[test]
  fn an_event_is_merged_into_the_held_status_and_keeps_its_declarations() {
      let mut m = connected();                          // a snapshot at seq 1, then Connected
      m.apply(Action::PluginsLoaded { plugins: vec![github_status()], tools: github_tools() });
      let held = m.plugins().plugin("github").unwrap().clone();
      let mut event = held.clone().for_event();
      event.state = PluginState::NeedsAuth { missing: vec!["token".into()],
          message: "GitHub CLI is not signed in. Run: gh auth login".into() };
      kind_mut(&mut event, "issue").item_count = 9;
      m.apply(ev(2, EventKind::PluginUpdated(event)));
      let now = m.plugins().plugin("github").unwrap();
      assert_eq!(kind(now, "issue").fields, kind(&held, "issue").fields, "declarations kept");
      assert_eq!(kind(now, "issue").item_count, 9);
      assert_eq!(now.views, held.views);
      assert!(matches!(m.plugins().tool("github:issues").unwrap().state, PluginState::NeedsAuth { .. }));
      // an event of a plugin the model does not hold changes nothing
      let r = m.revision();
      m.apply(ev(3, EventKind::PluginUpdated(right_tool_status().for_event())));
      assert_eq!((m.revision(), m.plugins().plugin("notes")), (r, None));
  }

  #[test]
  fn counts_and_syncs_move_a_resources_data_revision() {
      let mut m = loaded();                             // connected, then PluginsLoaded(github)
      let rev = |m: &ShellModel, k| m.plugins().data_revision("github", k);
      let base: Vec<u64> = KINDS.iter().map(|k| rev(&m, k)).collect();   // repository, branch, issue, pull_request
      assert!(base.iter().all(|r| *r > 0), "a load moves every resource");
      m.apply(ev(2, synced("issue", 1, 0)));
      assert_eq!(rev(&m, "issue"), base[2] + 1);
      assert_eq!(rev(&m, "branch"), base[1]);
      m.apply(ev(3, EventKind::PluginUpdated(github_status().for_event())));   // same counts
      assert_eq!(rev(&m, "pull_request"), base[3]);
      m.apply(ev(4, EventKind::PluginUpdated(with_count(github_status(), "pull_request", 7).for_event())));
      assert_eq!(rev(&m, "pull_request"), base[3] + 1);
      // a repository removed takes its children, though no event names them
      m.apply(ev(5, synced("repository", 0, 1)));
      for (i, k) in KINDS.iter().enumerate().skip(1) { assert!(rev(&m, k) > base[i], "{k}"); }
      // no deletion: only the resource itself
      let issue = rev(&m, "issue");
      m.apply(ev(6, synced("repository", 1, 0)));
      assert_eq!(rev(&m, "issue"), issue);
  }

  #[test]
  fn nothing_is_known_before_a_load_or_after_a_failed_one() {
      let mut m = connected();
      assert!(!m.plugins().known() && m.plugins().tools().is_empty());
      m.apply(Action::ToolsLoaded(github_tools()));
      assert!(m.plugins().tools().is_empty(), "tools alone are not taken while unknown");
      m.apply(Action::PluginsLoaded { plugins: vec![github_status()], tools: github_tools() });
      m.apply(Action::ConnectionChanged(Connection::Reconnecting));
      assert!(m.plugins().known(), "kept across a reconnect");
      m.apply(Action::ToolsLoaded(vec![]));
      assert!(m.plugins().tools().is_empty() && m.plugins().plugin("github").is_some());
      m.apply(Action::PluginsUnknown);
      assert!(!m.plugins().known() && m.plugins().plugin("github").is_none());
  }
  ```

  In `crates/app/tests/link.rs`, `loads_then_connected` takes `Action::PluginsLoaded { plugins, tools }` after the limits status and returns them too; `snapshot_then_connected` asserts that `plugins` holds `feedback` with `builtin` true and that every tool's `plugin_id` is a listed plugin. `crates/app/tests/intent_link.rs` expects `Action::PluginsLoaded { .. }` between the limits status and `Connected`.

  In the unit tests of `crates/app/src/link.rs` (the existing two calls of `forward` pass `true` and `|_| async { None }`):

  ```rust
  #[tokio::test]
  async fn a_plugin_event_is_followed_by_a_fresh_read_of_the_tools() {
      // events: plugin_updated (seq 1), agent_closed (2), plugin_updated (3); the reread
      // answers Some(ToolsLoaded(one tool)) the first time and None (a failure) the second,
      // and records the `known` it was called with
      // the UI sees, in order: "event 1", "tools 1", "event 2", "event 3", then the stream ends
      // reread was called twice, both times with known = true
  }

  #[tokio::test]
  async fn while_the_plugins_are_unknown_a_reread_asks_for_them_too() {
      // forward(.., plugins_known = false, ..); the first reread answers Some(PluginsLoaded);
      // the second is called with known = true
  }
  ```

  In `crates/app/tests/app_root.rs`, beside `a_switch_drops_the_limits_status_of_the_workspace_it_leaves`:

  ```rust
  #[gpui_kit::test]
  fn a_switch_drops_the_plugins_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
      // local's shell is given PluginsLoaded(github); open_workspace(studio)
      // studio's model: plugins().known() is false and tools() is empty
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test plugins_model 2>&1 | tail -20`. Expected: no variant named `PluginsLoaded`.

- [ ] **Step 3: The plugins model and the model's arms** as under Interfaces. The descendants of a resource for Decision 4 come from the held fields: a resource descends from `kind` when following its parent refs (`FieldInfo { parent: true, to }`) reaches `kind`.

- [ ] **Step 4: The link and the seam.** `link/tools.rs` holds `ToolCommands`, its implementation for `DaemonLink` and `reread`; `link.rs` gains only `mod tools; pub use tools::ToolCommands;`, the two reads and their send, and the `forward` hook. `ShellState::tool_commands` follows `intent_commands`.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): the link loads the plugins and tools, and the model follows their events`.

---

### Task 3: Tool icons

**Files:**
- Modify: `crates/app/src/assets.rs` (the whole catalog; `catalog_icon_path`; `GENERIC_TOOL_ICON`), `crates/app/src/views/rail.rs` (its doc line that names `AppIcons`), `crates/app/src/shell_state.rs` (an `IconCache` field, its accessor and the fetch after the tools change)
- Create: `crates/app/src/tool_icons.rs`
- Modify: `crates/app/src/lib.rs`
- Test: `crates/app/tests/assets.rs`, `crates/app/tests/tool_icons.rs`

**Interfaces:**
- Consumes: Task 2's `ToolCommands::tool_icon`, `ShellModel::plugins`, `ShellState::tool_commands`.
- Produces:
  ```rust
  // smithagents_app::assets
  /// The app's asset source: the whole catalog `gpui-kit-assets` bundles.
  pub struct AppAssets;                         // `AppIcons` is gone
  /// `icons/<name>.svg` when `name` matches ^[a-z][a-z0-9-]{0,63}$ and the catalog has it.
  pub fn catalog_icon_path(name: &str) -> Option<SharedString>;
  /// Drawn for a tool with no icon, an unknown name or a file not drawn.
  pub const GENERIC_TOOL_ICON: IconName = IconName::Puzzle;

  // smithagents_app::tool_icons
  pub const MAX_ICON_BYTES: usize = 32 * 1024;
  #[derive(Debug, Clone, PartialEq)]
  pub enum ToolIcon { Catalog(SharedString), File(Arc<[u8]>), Generic }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct IconWant { pub tool_id: String, pub plugin_id: String, pub tool: String, pub version: String }
  #[derive(Debug, Default)]
  pub struct IconCache { /* by tool id: the version held and its bytes, in flight, failed */ }
  impl IconCache {
      pub fn icon(&self, tool: &ToolInfo) -> ToolIcon;
      /// File icons neither held at their version, in flight, nor failed at it.
      pub fn wanted(&self, tools: &[ToolInfo]) -> Vec<IconWant>;
      pub fn started(&mut self, want: &IconWant);
      /// Bytes over MAX_ICON_BYTES count as a failure.
      pub fn answered(&mut self, want: &IconWant, bytes: Result<Vec<u8>, ()>);
      /// At each `PluginsLoaded`: failed icons are asked for again.
      pub fn forget_failures(&mut self);
  }
  /// `Icon::empty().path(..)`, `Icon::default().data(..)` or `Icon::new(GENERIC_TOOL_ICON)`, in `color`.
  pub fn icon_element(icon: &ToolIcon, color: Hsla) -> Icon;

  // smithagents_app::shell_state
  impl ShellState { pub fn tool_icons(&self) -> &IconCache; }
  ```
- After applying `PluginsLoaded` (first `forget_failures`) or `ToolsLoaded`, `ShellState` asks `tool_commands()` for each `wanted` icon, marks it started, and stores the answer under the version the tool names. Offline, nothing is asked.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/assets.rs (replaces the_app_source_serves_every_bundled_icon)
  #[test]
  fn the_app_source_serves_the_whole_catalog() {
      for icon in [IconName::Lightbulb, IconName::MessageSquarePlus, IconName::Settings,
                   IconName::GitPullRequest, IconName::CircleDot, IconName::GitBranch,
                   IconName::Github, IconName::Puzzle] {
          let bytes = AppAssets.load(&icon.path()).unwrap().expect("served");
          assert!(String::from_utf8_lossy(&bytes).contains("<svg"));
      }
      assert!(matches!(AppAssets.load("icons/no-such-icon.svg"), Ok(None)));
  }

  #[test]
  fn a_catalog_name_is_drawn_only_when_the_catalog_has_it() {
      assert_eq!(catalog_icon_path("git-pull-request").as_deref(), Some("icons/git-pull-request.svg"));
      assert_eq!(catalog_icon_path("github").as_deref(), Some("icons/github.svg"));
      let long = "a".repeat(65);
      for name in ["no-such-icon", "", "Git-Branch", "../settings", "icons/x", "git_branch", "x.svg", long.as_str()] {
          assert_eq!(catalog_icon_path(name), None, "{name:?}");
      }
  }

  // crates/app/tests/tool_icons.rs
  #[test]
  fn a_tool_shows_its_catalog_icon_its_file_or_the_generic_one() {
      let cache = IconCache::default();
      assert_eq!(cache.icon(&tool_with(name("circle-dot"))), ToolIcon::Catalog("icons/circle-dot.svg".into()));
      assert_eq!(cache.icon(&tool_with(name("no-such-icon"))), ToolIcon::Generic);
      assert_eq!(cache.icon(&tool_with(None)), ToolIcon::Generic);
      assert_eq!(cache.icon(&tool_with(file("v1"))), ToolIcon::Generic, "until its bytes come");
  }

  #[test]
  fn a_file_icon_is_fetched_once_per_version() {
      let mut cache = IconCache::default();
      let v1 = [file_tool("typed:issues", "v1")];
      let want = cache.wanted(&v1).remove(0);
      cache.started(&want);
      assert!(cache.wanted(&v1).is_empty(), "in flight");
      cache.answered(&want, Ok(SVG.to_vec()));
      assert_eq!(cache.icon(&v1[0]), ToolIcon::File(Arc::from(SVG)));
      assert!(cache.wanted(&v1).is_empty());
      let v2 = [file_tool("typed:issues", "v2")];
      assert_eq!(cache.wanted(&v2).len(), 1, "a new version is asked for");
  }

  #[test]
  fn a_failed_or_oversized_icon_draws_the_generic_one_until_the_next_connect() {
      // answered(Err(())) and answered(Ok(vec![b' '; MAX_ICON_BYTES + 1])): icon() is Generic,
      // wanted() is empty; after forget_failures() each is wanted again
  }

  #[gpui_kit::test]
  fn the_shell_fetches_each_file_icon_once(cx: &mut TestAppContext) {
      // FakeTools with set_icon("typed:issues", Ok((SVG, "v1"))); the shell is given
      // PluginsLoaded with a typed tool whose icon is File { version: "v1" }, then the same
      // ToolsLoaded twice: one Icon call in all, and state.tool_icons().icon(tool) is File(SVG)
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test tool_icons 2>&1 | tail -20`. Expected: unresolved import `smithagents_app::tool_icons`.

- [ ] **Step 3: The asset source.** `AppAssets::load` answers a path `AllAssets` has with its bytes and any other with `Ok(None)` (the Kit's source answers an unknown path with an error); `list` lists `AllAssets`'s. Drop `AppIcons` and update the module's doc (the license file stays).

- [ ] **Step 4: The cache, the element and the fetch** as under Interfaces.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): tool icons from the catalog or the daemon, with a generic fallback`.

---

### Task 4: Tools on the rail, and the panes that show them

A tool's pane shows its heading and its plugin's state; its table comes in Task 6.

**Files:**
- Create: `crates/app/src/tools_vm.rs`, `crates/app/src/views/bottom_pane.rs`, `crates/app/src/views/tool_view.rs`
- Modify: `crates/app/src/views/rail.rs` (the plugin group), `crates/app/src/views/mod.rs`, `crates/app/src/lib.rs`, `crates/app/src/app_state.rs` (`bottom_tool`), `crates/app/src/layout_store.rs` (the bottom pane's entry), `crates/app/src/shell_state.rs` (`RightView`, the bottom tool), `crates/app/src/shell.rs` (the bottom pane below the dock area, the `Tool` panel in the right dock's group, `select_tool`, its drag, its save), `crates/app/src/views/settings/mod.rs`, `crates/app/src/views/feedback/mod.rs` and `crates/app/src/views/intents/mod.rs` (each pane's `visible` reads `right_view`)
- Test: `crates/app/tests/tools_vm.rs`, `crates/app/tests/tools_pane.rs`, `crates/app/tests/layout_store.rs`, `crates/app/tests/app_state.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 2's model and seam; Task 3's `IconCache`, `ToolIcon`, `icon_element`.
- Produces:
  ```rust
  // smithagents_app::tools_vm
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Placement { Bottom, Right }
  /// `right` is Right; anything else Bottom.
  pub fn placement(tool: &ToolInfo) -> Placement;
  #[derive(Debug, Clone, PartialEq)]
  pub struct RailToolVm { pub id: String, pub label: String, pub icon: ToolIcon,
                          pub mark: Option<&'static str>, pub selected: bool }
  impl RailToolVm { pub fn accessible_label(&self) -> String; }
  /// The model's tools in its order; `shown` the ids whose pane is on screen.
  pub fn rail_tools(model: &ShellModel, icons: &IconCache, shown: &[String]) -> Vec<RailToolVm>;
  pub fn state_mark(state: &PluginState) -> Option<&'static str>;
  pub fn plugin_state_text(plugin_name: &str, state: &PluginState) -> Option<String>;
  pub fn sync_error_text(resource: &ResourceStatus) -> Option<String>;
  /// `rail-tool-<full id>`.
  pub fn tool_button_id(id: &str) -> ElementId;

  // smithagents_app::app_state
  pub struct AppState { /* … */ pub bottom_tool: Option<String> }   // `"bottom_tool"`; a value
      // that is not a string of the form `<plugin>:<tool>` is ignored

  // smithagents_app::layout_store
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub struct BottomPaneLayout { pub open: bool, pub height: Pixels }   // Default: closed, 280 px
  pub const DEFAULT_BOTTOM_PANE_HEIGHT: Pixels;   // 280
  pub const MIN_BOTTOM_PANE_HEIGHT: Pixels;       // 120
  pub const MAX_BOTTOM_PANE_HEIGHT: Pixels;       // 1000
  pub const MIN_CENTER_HEIGHT: Pixels;            // 160
  pub const BOTTOM_PANE_PANEL: &str = "Tools";    // never changed once shipped
  pub fn with_bottom_pane(state: DockAreaState, bottom: BottomPaneLayout) -> DockAreaState;
  /// Clamped to MIN..=MAX; None without a `bottom_dock` entry of this shape.
  pub fn saved_bottom_pane(state: &DockAreaState) -> Option<BottomPaneLayout>;
  /// The height drawn in `available` (the main row's height): the dock area keeps MIN_CENTER_HEIGHT.
  pub fn bottom_pane_extent(height: Pixels, available: Pixels) -> Pixels;

  // smithagents_app::shell_state
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum RightView { Entry(RailEntry), Tool(String) }
  impl ShellState {
      /// What the right dock shows; Entry(right_entry()) unless a right tool was shown since.
      pub fn right_view(&self) -> RightView;
      /// An Entry is saved as `set_right_entry` saves it; a Tool is not saved.
      pub fn set_right_view(&mut self, view: RightView, cx: &mut Context<Self>);
      pub fn bottom_tool(&self) -> Option<&str>;
      /// Saved in app-state.json.
      pub fn set_bottom_tool(&mut self, id: String, cx: &mut Context<Self>);
  }

  // smithagents_app::shell
  pub const TOOL_PANEL: &str = "Tool";            // never changed once shipped
  impl Shell {
      /// The rail's click on a plugin tool (below).
      pub fn select_tool(&mut self, id: &str, window: &mut Window, cx: &mut App);
      /// Whether the bottom pane is drawn: open, and its tool listed.
      pub fn bottom_pane_shown(&self, cx: &App) -> bool;
      pub fn bottom_layout(&self) -> BottomPaneLayout;
      /// The tools whose pane is on screen.
      pub fn shown_tools(&self, cx: &App) -> Vec<String>;
  }

  // smithagents_app::views::bottom_pane
  pub const BOTTOM_PANE_ID: &str = "bottom-pane";
  pub const BOTTOM_PANE_RESIZE_ID: &str = "bottom-pane-resize";
  // smithagents_app::views::tool_view
  pub const TOOL_TITLE_ID: &str = "tool-title";
  pub const TOOL_STATE_ID: &str = "tool-state";
  pub const TOOL_SYNC_ERROR_ID: &str = "tool-sync-error";
  pub const TOOL_CLOSE_ID: &str = "tool-close";
  pub struct ToolView;     // ToolView::new(state: Entity<ShellState>, tool_id: String, placement: Placement, window, cx)
  pub enum ToolViewEvent { Close }
  ```
- `rail(…)` gains `tools: Vec<RailToolVm>` and `on_tool: impl Fn(&str, &mut Window, &mut App) + Clone + 'static`: after the built-in entries, a divider and one button per tool (`icon_element` in the rail's foreground, a 6 px dot in the mark's token at its top right), the group scrolling when it does not fit. A button draws selected when its tool is shown.
- `Shell::select_tool`: a tool the model does not list does nothing. A bottom tool: shown in the bottom pane already → the pane closes; else it becomes the bottom tool (`set_bottom_tool`), the pane opens and its view takes the focus. A right tool: shown in the right dock already → the dock closes; else `set_right_view(Tool(id))`, the dock's `Tool` panel is selected and the dock opens and is fitted, as `show_rail_entry` does. Closing either gives the focus back to the shell. `ToolViewEvent::Close` closes the bottom pane.
- The body is `h_flex(left pane, v_flex(dock area, bottom pane), rail)`; the bottom pane is drawn while `bottom_pane_shown`, at `bottom_pane_extent`, with a resize handle on its top edge (`HandleEdge::Leading`), dragged as the left pane's edge is (a move without the left button ends the drag). The bottom pane keeps one `ToolView` per tool id it has shown while the shell lives; the right dock's `Tool` panel keeps its own. `save_layout` adds `with_bottom_pane`; `Shell::new` reads `saved_bottom_pane`. The panes' `visible` compare `right_view()` with their entry; the `Tool` panel is visible while `right_view()` is a `Tool`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/tools_vm.rs
  #[test]
  fn the_rail_lists_the_tools_in_the_daemons_order_each_marked_by_its_plugins_state() {
      let model = loaded_with(github_status());
      let rail = rail_tools(&model, &IconCache::default(), &["github:issues".into()]);
      assert_eq!(rail.iter().map(|t| (t.id.as_str(), t.label.as_str(), t.selected)).collect::<Vec<_>>(),
          [("github:pulls", "Pull requests", false), ("github:issues", "Issues", true),
           ("github:repos", "Repositories", false)]);
      assert_eq!(rail[0].icon, ToolIcon::Catalog("icons/git-pull-request.svg".into()));
      assert_eq!((rail[0].mark, rail[0].accessible_label()), (None, "Pull requests".to_string()));
      let model = loaded_with(with_state(github_status(), needs_auth()));
      let rail = rail_tools(&model, &IconCache::default(), &[]);
      assert_eq!((rail[0].mark, rail[0].accessible_label()),
                 (Some("status-warn"), "Pull requests (needs attention)".to_string()));
      assert_eq!(state_mark(&PluginState::Failed { message: "x".into() }), Some("status-error"));
      assert_eq!(state_mark(&PluginState::Ready), None);
  }

  #[test]
  fn a_plugin_that_is_not_ready_says_its_state_and_the_fix() {
      assert_eq!(plugin_state_text("GitHub", &needs_auth()).as_deref(),
          Some("GitHub cannot sign in: GitHub CLI is not signed in. Run: gh auth login"));
      assert_eq!(plugin_state_text("GitHub", &PluginState::NeedsSettings {
              message: "missing required setting \"repositories\"".into() }).as_deref(),
          Some("GitHub needs settings: missing required setting \"repositories\" Plugins are configured through the daemon's API until the app has a screen for it."));
      // needs_setup, failed, load_failed and disabled as the table under Global Constraints;
      // a message with line breaks reads on one line; Ready is None
      assert_eq!(placement(&tool_placed("right")), Placement::Right);
      assert_eq!(placement(&tool_placed("bottom")), Placement::Bottom);
      assert_eq!(placement(&tool_placed("dock")), Placement::Bottom);
  }

  // crates/app/tests/layout_store.rs
  #[test]
  fn the_bottom_pane_round_trips_and_is_clamped() {
      let open = BottomPaneLayout { open: true, height: px(320.) };
      assert_eq!(saved_bottom_pane(&with_bottom_pane(DockAreaState::default(), open)), Some(open));
      assert_eq!(saved_bottom_pane(&with_bottom_pane(DockAreaState::default(),
          BottomPaneLayout { open: false, height: px(5000.) })).unwrap().height, MAX_BOTTOM_PANE_HEIGHT);
      assert_eq!(saved_bottom_pane(&DockAreaState::default()), None);
      assert_eq!(bottom_pane_extent(px(600.), px(700.)), px(540.), "the center keeps 160");
      assert_eq!(bottom_pane_extent(px(280.), px(700.)), px(280.));
  }

  // crates/app/tests/app_state.rs: bottom_tool round-trips; `7`, `"no-colon"` and `""` are ignored

  // crates/app/tests/tools_pane.rs
  #[gpui_kit::test]
  fn a_bottom_tool_opens_under_the_center_and_the_right_pane(cx: &mut TestAppContext) {
      // offline shell, FakeTools, PluginsLoaded(github); three tool buttons below Intents
      click(cx, window, tool_button_id("github:issues"));
      with_window(cx, window, |window, _| {
          let pane = window.find(BOTTOM_PANE_ID).bounds();
          assert_eq!(pane.left(), window.find(LEFT_PANE_ID).bounds().right());
          assert_eq!(pane.right(), window.find(RAIL_ID).bounds().left());
          assert_eq!(window.find(TOOL_TITLE_ID).label(), Some("Issues"));
      });
      // the center rectangle the web tabs get ends above the pane (as
      // collapsing_either_dock_widens_the_reported_center reads it)
      click(cx, window, tool_button_id("github:issues"));
      assert!(!shell.read_with(cx, |s, cx| s.bottom_pane_shown(cx)), "the same tool closes it");
      click(cx, window, tool_button_id("github:pulls"));
      click(cx, window, tool_button_id("github:issues"));
      // shown, on Issues; Close closes it
  }

  #[gpui_kit::test]
  fn a_tool_whose_plugin_is_not_ready_is_marked_and_says_why(cx: &mut TestAppContext) {
      // PluginsLoaded(with_state(github_status(), needs_auth())); the button's label is
      // "Issues (needs attention)"; opened, TOOL_STATE_ID's text is plugin_state_text(..);
      // a resource whose last_error is "timed out" shows "The last sync failed: timed out"
  }

  #[gpui_kit::test]
  fn a_right_placed_tool_opens_in_the_right_pane(cx: &mut TestAppContext) {
      // PluginsLoaded(right_tool_status()); click notes:recent: the right dock is open on it,
      // its heading "Recent notes", rail_active() None, shown_tools() ["notes:recent"];
      // clicking Settings shows Settings; the tool again shows it; again closes the dock
  }

  #[gpui_kit::test]
  fn the_bottom_pane_and_its_tool_are_remembered(cx: &mut TestAppContext) {
      // a home with LayoutStore and AppStateStore; open github:issues, drag the pane's edge
      // to 320 px (as dragging_the_edge_stops_at_both_limits_and_saves_the_final_width drags
      // the left pane's); shut the shell down: app-layout.json's bottom_dock is open at 320,
      // app-state.json's bottom_tool is "github:issues"
      // a new shell on those files: no pane until PluginsLoaded, then Issues at 320 px
      // a new shell whose PluginsLoaded lists no github tool: no pane, bottom_tool kept
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn a_switch_drops_the_tools_and_the_bottom_pane_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
      // local: PluginsLoaded(github), github:issues opened in the bottom pane
      // open studio: no element tool_button_id("github:issues"), no BOTTOM_PANE_ID, and
      // studio's state.bottom_tool() is None
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test tools_vm 2>&1 | tail -20`. Expected: unresolved import `smithagents_app::tools_vm`.

- [ ] **Step 3: The view models, the state and the stores** as under Interfaces.

- [ ] **Step 4: The rail, the panes and the shell** as under Interfaces. `ToolView` reads its tool from the model at every render (its heading, `plugin_state_text` of the tool's state with the plugin's name, and `sync_error_text` of the view's resource).

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): plugin tools on the rail open in the bottom pane or the right pane`.

---

### Task 5: The table's view model

What a table shows and asks for, as pure functions and one state machine.

**Files:**
- Create: `crates/app/src/table_vm.rs`
- Modify: `crates/app/src/lib.rs`
- Test: `crates/app/tests/table_vm.rs`

**Interfaces:**
- Consumes: the core types; `smithagents_client::PluginItemsParams`; `crate::intent_vm::age_text`.
- Produces (`smithagents_app::table_vm`):
  ```rust
  pub const PAGE_SIZE: u32 = 100;
  pub const MAX_ROWS: usize = 2_000;
  pub const CHILDREN_LIMIT: u32 = 200;
  pub const LOADING_TEXT: &str; pub const NOTHING_YET_TEXT: &str; pub const NO_RECORDS_TEXT: &str;
  pub const NO_MATCH_TEXT: &str; pub const CAP_TEXT: &str; pub const TRY_AGAIN_LABEL: &str;
  pub const CHILDREN_NONE_TEXT: &str; pub const CHILDREN_CAP_TEXT: &str;   // texts under Global Constraints

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum CellKind { Text, Number, Bool, Datetime, Enum, Tags, Link, Ref }
  #[derive(Debug, Clone, PartialEq)]
  pub struct ColumnVm { pub key: String, pub label: String, pub kind: CellKind, pub sortable: bool }
  impl ColumnVm { pub fn right_aligned(&self) -> bool; }       // Number
  /// `title` (Text, "Title", sortable), `url` (Link, "URL"), `updated_at` (Datetime, "Updated", sortable),
  /// else the field's label, type and `sortable`; a key with no field: Text, its key, not sortable.
  pub fn columns(keys: &[String], fields: &[FieldInfo]) -> Vec<ColumnVm>;

  #[derive(Debug, Clone, PartialEq)]
  pub enum Cell { Empty, Text(String), Figure(String),
                  Chip { label: String, token: &'static str }, Chips(Vec<String>),
                  Labeled { label: String, value: Box<Cell> } }
  impl Cell { /// What a screen reader and `TableState::dump` read: chips joined with ", ",
              /// `Labeled` as "<label>: <value>", `Empty` as "".
              pub fn text(&self) -> String; }
  pub fn cell(item: &ResourceItem, column: &ColumnVm, fields: &[FieldInfo], now: DateTime<Utc>) -> Cell;
  /// A child row's cells in `slots` slots (Decision 6).
  pub fn child_cells(child: &ResourceItem, columns: &[ColumnVm], fields: &[FieldInfo],
                     slots: usize, now: DateTime<Utc>) -> Vec<Cell>;
  pub fn tone_token(tone: Option<&str>) -> &'static str;
  pub fn figure_text(n: f64) -> String;

  #[derive(Debug, Clone, PartialEq)]
  pub struct Query { pub sort: SortInfo, pub filter: serde_json::Map<String, Value> }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum FetchTarget { Rows, Children { parent: String } }
  #[derive(Debug, Clone, PartialEq)]
  pub struct Fetch { pub target: FetchTarget, pub generation: u64, pub resource: String,
                     pub params: PluginItemsParams }
  #[derive(Debug, Clone, PartialEq)]
  pub enum FetchFailure { BadCursor, Other(String) }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum RowRef { Record(usize), Child { parent: usize, index: usize }, ChildNote { parent: usize } }

  pub struct TableModel { /* query, generation, records, next, refresh, children by parent id */ }
  impl TableModel {
      /// The view's sort and preset, and the first page to ask for.
      pub fn new(view: &ViewInfo) -> (TableModel, Fetch);
      pub fn query(&self) -> &Query;
      pub fn records(&self) -> &[ResourceItem];
      /// Records, and under each expanded one its children or its note, in drawing order.
      pub fn rows(&self) -> Vec<RowRef>;
      pub fn child(&self, parent: usize, index: usize) -> Option<&ResourceItem>;
      pub fn child_note(&self, parent: usize) -> Option<String>;
      pub fn expanded(&self, parent: usize) -> bool;
      /// Expands (asking for its children) or collapses record `parent`.
      pub fn toggle(&mut self, parent: usize) -> Option<Fetch>;
      pub fn sort_by(&mut self, by: &str, dir: &str) -> Fetch;
      /// Back to the view's sort.
      pub fn reset_sort(&mut self) -> Fetch;
      pub fn set_filter(&mut self, filter: serde_json::Map<String, Value>) -> Fetch;
      /// The next page; None while one is in flight, during a refresh, at the end or at MAX_ROWS.
      pub fn more(&mut self) -> Option<Fetch>;
      pub fn has_more(&self) -> bool;
      pub fn at_cap(&self) -> bool;
      /// The revisions moved: a refresh of the rows, and of each expanded row's children.
      pub fn changed(&mut self, rows: bool, children: bool) -> Vec<Fetch>;
      /// Takes an answer; returns what to ask for next (a refresh's next page, or the
      /// refresh a `BadCursor` starts). An answer of an older generation, or for a parent no
      /// longer listed, changes nothing and returns None.
      pub fn answer(&mut self, fetch: &Fetch, page: Result<ItemsPage, FetchFailure>) -> Option<Fetch>;
      /// After a failure: the first page again.
      pub fn retry(&mut self) -> Fetch;
      /// The table's line: loading, empty (by `synced_once` and the filter), failed, or the cap.
      pub fn note(&self, synced_once: bool) -> Option<String>;
  }
  ```
- A rows `Fetch` asks `limit: Some(PAGE_SIZE)`, `sort: Some("<by>:<dir>")`, `filter: Some(<object>)` unless the filter is empty, and `after` for a next page. A children `Fetch` asks `parent: Some(<id>)`, `limit: Some(CHILDREN_LIMIT)`, and the children's sort when the view gives one. Expansion is kept by the parent's record id, so a refresh keeps it.
- A cell by type: enum → `Chip` with the value's label and `tone_token` of its tone, a value not listed → its own text with `muted-foreground`; tags → `Chips`; number → `Figure(figure_text)`; bool → `Text("Yes" | "No")`; datetime and `updated_at` → `Text(age_text(at, now))`; text, link, ref, `title`, `url` → `Text`; an absent key, `null`, or a value of another type → `Empty`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/table_vm.rs, over the fixture's issue fields and views
  #[test]
  fn columns_take_their_labels_and_kinds_from_the_fields() {
      let cols = columns(&keys(&issues_view()), &issue_fields());
      assert_eq!(cols.iter().map(|c| (c.label.as_str(), c.kind, c.sortable)).collect::<Vec<_>>(), [
          ("Reference", CellKind::Text, false), ("Title", CellKind::Text, true),
          ("Status", CellKind::Enum, false), ("Author", CellKind::Text, false),
          ("Labels", CellKind::Tags, false), ("Comments", CellKind::Number, true),
          ("Updated", CellKind::Datetime, true)]);
      assert!(cols[5].right_aligned() && !cols[1].right_aligned());
  }

  #[test]
  fn each_type_has_its_cell() {
      let now = t("2026-11-29T12:00:00Z");
      let it = item("github.com/octo/alpha#7", "Crash on save", json!({
          "reference": "#7", "status": "open", "labels": ["bug", "ui"], "comments": 1234,
          "created_at": "2026-11-29T09:00:00Z", "author": null }));
      assert_eq!(c(&it, "status", now), Cell::Chip { label: "Open".into(), token: "status-ok" });
      assert_eq!(c(&it, "labels", now), Cell::Chips(vec!["bug".into(), "ui".into()]));
      assert_eq!(c(&it, "comments", now), Cell::Figure("1,234".into()));
      assert_eq!(c(&it, "updated_at", now), Cell::Text("3h".into()));
      assert_eq!(c(&it, "author", now), Cell::Empty);
      assert_eq!(c(&with(&it, "status", json!("triaged")), "status", now),
                 Cell::Chip { label: "triaged".into(), token: "muted-foreground" });
      assert_eq!(c(&with(&it, "comments", json!("many")), "comments", now), Cell::Empty);
      assert_eq!((figure_text(2.5), figure_text(1.0 / 3.0), figure_text(-3.0)), ("2.5".into(), "0.33".into(), "-3".into()));
      assert_eq!(Cell::Chips(vec!["bug".into(), "ui".into()]).text(), "bug, ui");
  }

  #[test]
  fn a_long_text_is_shown_as_it_is() {
      let long = "x".repeat(2_000);          // over the 1024 bytes the daemon indexes
      let it = item("i", "T", json!({ "author": long }));
      assert_eq!(c(&it, "author", t("2026-11-29T12:00:00Z")), Cell::Text(long.clone()));
  }

  #[test]
  fn tones_map_to_status_tokens() {
      for (tone, token) in [(Some("ok"), "status-ok"), (Some("warn"), "status-warn"), (Some("error"), "status-error"),
                            (Some("info"), "status-info"), (Some("neutral"), "muted-foreground"),
                            (None, "muted-foreground"), (Some("loud"), "muted-foreground")] {
          assert_eq!(tone_token(tone), token, "{tone:?}");
      }
  }

  #[test]
  fn the_first_page_is_asked_with_the_views_sort_and_preset() {
      let (table, fetch) = TableModel::new(&issues_view());
      assert_eq!((fetch.target.clone(), fetch.resource.as_str()), (FetchTarget::Rows, "issue"));
      assert_eq!(fetch.params, PluginItemsParams { limit: Some(100), sort: Some("updated_at:desc".into()),
          filter: Some(json!({"status": ["open"]})), ..Default::default() });
      assert_eq!(table.note(true).as_deref(), Some("Loading…"));
  }

  #[test]
  fn pages_follow_their_token_and_stop_at_two_thousand_rows() {
      // page 1 (100, next "t1"); more() asks after "t1" with the same sort and filter, and
      // while it is in flight more() is None; after 20 full pages with a next token:
      // records().len() == 2_000, more() None, at_cap(), and
      // note(true) == Some("Showing the first 2,000 records. Sort or filter to see the others.")
  }

  #[test]
  fn a_sort_change_while_a_page_is_in_flight_drops_that_page() {
      let (mut table, first) = TableModel::new(&issues_view());
      table.answer(&first, Ok(page(three(), Some("t1"))));
      let next = table.more().unwrap();
      let sorted = table.sort_by("comments", "desc");
      assert_eq!((sorted.params.after.clone(), sorted.params.sort.as_deref()), (None, Some("comments:desc")));
      assert_eq!(sorted.params.filter, first.params.filter);
      assert!(table.records().is_empty());
      assert_eq!(table.answer(&next, Ok(page(three_more(), Some("t2")))), None);
      assert!(table.records().is_empty(), "the late page is dropped");
      table.answer(&sorted, Ok(page(two(), None)));
      assert_eq!(ids(table.records()), ["b", "a"]);
      assert_eq!(table.more(), None, "no token from the old query is ever sent");
  }

  #[test]
  fn a_filter_change_starts_from_the_first_page_and_an_empty_one_sends_none() {
      // set_filter({"status": ["completed"]}) → no after, filter {"status":["completed"]};
      // set_filter({}) → filter None; answered with no rows: note(true) == Some("No records.")
      // and with the preset back and no rows: Some("No records match these filters.");
      // note(false) with no filter and no rows: Some("Nothing listed yet.")
  }

  #[test]
  fn a_refresh_reads_as_many_rows_as_are_held_and_swaps_them_in_at_the_end() {
      // 250 records held (pages of 100, 100, 50, no next)
      // changed(true, false) → one fetch, no after; answered with 100 and next "r1" → the
      // follow-up fetch asks after "r1", and records() still holds the old 250
      // a second changed(true, false) meanwhile returns nothing
      // the refresh's last page (50, no next) → records() are the new 250; the answer also
      // returns the one more refresh the second change asked for
      // a refresh that fails keeps the records shown
  }

  #[test]
  fn a_bad_cursor_reads_again_from_the_first_page() {
      // more() → answer(Err(FetchFailure::BadCursor)) returns a fetch with no after
  }

  #[test]
  fn a_failed_listing_says_why_and_tries_again() {
      // answer(first, Err(Other("The daemon did not answer"))) →
      // note(true) == Some("Could not load the records: The daemon did not answer");
      // retry() asks the first page again
  }

  #[test]
  fn rows_expand_to_their_children() {
      let (mut table, first) = TableModel::new(&repos_view());
      table.answer(&first, Ok(page(vec![repo("github.com/octo/alpha"), repo("github.com/octo/beta")], None)));
      let kids = table.toggle(0).unwrap();
      assert_eq!(kids.target, FetchTarget::Children { parent: "github.com/octo/alpha".into() });
      assert_eq!((kids.resource.as_str(), kids.params.parent.as_deref(), kids.params.limit),
                 ("branch", Some("github.com/octo/alpha"), Some(200)));
      assert_eq!(table.rows(), [RowRef::Record(0), RowRef::ChildNote { parent: 0 }, RowRef::Record(1)]);
      assert_eq!(table.child_note(0).as_deref(), Some("Loading…"));
      table.answer(&kids, Ok(page(vec![branch("main"), branch("dev")], Some("more"))));
      assert_eq!(table.rows(), [RowRef::Record(0), RowRef::Child { parent: 0, index: 0 },
          RowRef::Child { parent: 0, index: 1 }, RowRef::ChildNote { parent: 0 }, RowRef::Record(1)]);
      assert_eq!(table.child_note(0).as_deref(), Some("Showing the first 200."));
      assert_eq!(table.toggle(0), None);
      assert_eq!(table.rows(), [RowRef::Record(0), RowRef::Record(1)]);
      // expanded again and answered empty: the note is "None."; changed(false, true) asks
      // once per expanded row; after a refresh that no longer lists alpha, its children's
      // late answer changes nothing
  }

  #[test]
  fn a_child_row_draws_its_own_columns_in_the_parents_slots() {
      let cells = child_cells(&branch_item("main", true, "abc1234"), &branch_columns(), &branch_fields(), 3, now());
      assert_eq!(cells.iter().map(Cell::text).collect::<Vec<_>>(), ["main", "Protected: Yes", "Commit: abc1234"]);
      let two = child_cells(&branch_item("main", true, "abc1234"), &branch_columns(), &branch_fields(), 2, now());
      assert_eq!(two[1].text(), "Protected: Yes · Commit: abc1234");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test table_vm 2>&1 | tail -20`. Expected: unresolved import `smithagents_app::table_vm`.

- [ ] **Step 3: Write `table_vm.rs`** as under Interfaces and Decision 5.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): the table's view model: cells by type, pages and refreshes`.

---

### Task 6: The table in a tool's view

**Files:**
- Create: `crates/app/src/views/tool_table.rs` (the `TableDelegate`)
- Modify: `crates/app/src/views/tool_view.rs` (the table under the heading and state lines; the refresh on revisions), `crates/app/src/views/mod.rs`, `crates/app/tests/common/root.rs` (a helper `offline_shells_with_tools`, as `offline_shells` with a `FakeTools` for each shell, which it also returns in the order the shells were built; `offline_shells` stays as it is)
- Test: `crates/app/tests/tool_table.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 5's `TableModel`, `columns`, `cell`, `child_cells`, `Fetch`; Task 2's `ToolCommands`, `PluginsModel::data_revision`; `view_models::command_error_text`.
- Produces:
  ```rust
  // smithagents_app::views::tool_table
  pub const TOOL_TABLE_ID: &str = "tool-table";
  pub const TOOL_NOTE_ID: &str = "tool-note";
  pub const TOOL_TRY_AGAIN_ID: &str = "tool-try-again";
  /// The disclosure of record row `row`.
  pub fn disclosure_id(row: usize) -> ElementId;
  pub struct ToolTable;                 // implements TableDelegate
  impl ToolView {
      /// The table's state, for tests (`TableState::dump`, `scroll_to_row`).
      pub fn table(&self) -> &Entity<TableState<ToolTable>>;
  }
  ```
- `ToolTable` holds the `TableModel`, the columns of the view, the fields of its resource and of its children's resource (from the held status), the plugin id, and a weak handle to the `ShellState` for `tool_commands()`. It keys nothing by view id: `ToolView` owns one per tool id.
- `columns_count`/`column`: the view's columns, sortable ones `.sortable()` with the current sort's direction shown; numbers `text_right()`. `perform_sort`: `Ascending` → `sort_by(key, "asc")`, `Descending` → `sort_by(key, "desc")`, `Default` → `reset_sort()`. `rows_count`: `rows().len()`. `render_td` and `cell_text` draw and read `cell`/`child_cells` (a `Chip` in its token over `muted`, `Chips` likewise in `muted-foreground`; a `ChildNote` row's first slot holds its note); the first cell of a record of a view with children starts with its disclosure (`chevron-right`, `chevron-down` when expanded), whose click toggles and does not select. `has_more`/`load_more` call `more()`; `loading` is true while the first page is in flight; `render_empty` draws `note()` (and `Try again` after a failure). The cap's note is drawn under the table.
- Each `Fetch` is sent with `tool_commands().plugin_items(plugin, fetch.resource, fetch.params)`; its answer goes back through `answer` (`bad_cursor` → `FetchFailure::BadCursor`, else `Other(command_error_text(&e))`), and what `answer` returns is sent the same way. Offline nothing is asked and the note is `Loading…`.
- `ToolView` observes the state and, when `data_revision` of the view's resource or its children's resource moved since it last looked, calls `changed(rows, children)` and sends the fetches.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/tool_table.rs (offline shell, FakeTools, PluginsLoaded(github), fixed clock 2026-11-29T12:00:00Z)
  #[gpui_kit::test]
  fn a_tool_lists_its_first_page_with_its_cells(cx: &mut TestAppContext) {
      open_tool(cx, "github:issues");
      assert_eq!(tools.items_params()[0], ("issue".into(), PluginItemsParams { limit: Some(100),
          sort: Some("updated_at:desc".into()), filter: Some(json!({"status": ["open"]})), ..Default::default() }));
      tools.answer_items(Ok(page(vec![issue7(), issue8()], None)));
      let (headers, rows) = dump(cx, &view);
      assert_eq!(headers, ["Reference", "Title", "Status", "Author", "Labels", "Comments", "Updated"]);
      assert_eq!(rows[0], ["#7", "Crash on save", "Open", "octo", "bug, ui", "1,234", "3h"]);
  }

  #[gpui_kit::test]
  fn clicking_a_sortable_header_sorts_in_the_daemon(cx: &mut TestAppContext) {
      // first page answered with next "t1"; the table scrolled to its end asks after "t1"
      // (left waiting); clicking the Comments header asks sort "comments:asc" with no after,
      // a second click "comments:desc"; the Status header is not sortable
      // the waiting "t1" page is answered late: the dump holds only the new query's rows
  }

  #[gpui_kit::test]
  fn scrolling_to_the_end_reads_the_next_page(cx: &mut TestAppContext) {
      // 100 rows with next "t1"; view.table().update(.., scroll_to_row(99)) → an items call
      // with after "t1"; answered with 30 and no next: 130 rows and no further call
  }

  #[gpui_kit::test]
  fn a_cascade_refreshes_the_open_table(cx: &mut TestAppContext) {
      // issues answered; a plugin_updated event whose issue count changed (and no
      // resource_synced) → a new items call for "issue" with no after
      // then resource_synced { resource: "repository", deleted: 1 } → another
  }

  #[gpui_kit::test]
  fn a_repositorys_row_expands_to_its_branches(cx: &mut TestAppContext) {
      // github:repos answered with github.com/octo/alpha; click disclosure_id(0) → an items
      // call ("branch", parent "github.com/octo/alpha", limit 200); answered with main →
      // the dump's second row is ["main", "Protected: Yes", "Commit: abc1234"]
  }

  #[gpui_kit::test]
  fn an_empty_or_failed_table_says_so_and_tries_again(cx: &mut TestAppContext) {
      // answered with no rows: TOOL_NOTE_ID reads "No records match these filters."
      // a failure (LinkError::NotConnected): "Could not load the records: Not connected to the
      // daemon", and TOOL_TRY_AGAIN_ID asks the first page again
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn keys_do_not_reach_a_tool_under_the_start_page(cx: &mut TestAppContext) {
      // local's shell: PluginsLoaded(github), github:issues open and answered with three rows,
      // row 0 selected; show the start page; press "down" twice; close the page:
      // the table's selected row is still 0
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test tool_table 2>&1 | tail -20`. Expected: unresolved import `views::tool_table`.

- [ ] **Step 3: Write the delegate and put the table in `ToolView`** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a tool's records in a table that sorts, pages and expands`.

---

### Task 7: Filter chips

**Files:**
- Create: `crates/app/src/filters_vm.rs`, `crates/app/src/views/filter_bar.rs`
- Modify: `crates/app/src/views/tool_view.rs` (the bar between the state lines and the table; a change goes to `TableModel::set_filter`), `crates/app/src/views/mod.rs`, `crates/app/src/lib.rs`
- Test: `crates/app/tests/filters_vm.rs`, `crates/app/tests/filter_bar.rs`

**Interfaces:**
- Consumes: Task 5's `TableModel::set_filter` and `query`; Task 2's `ToolCommands::plugin_values`; `intent_vm::created_text` (dates).
- Produces (`smithagents_app::filters_vm`):
  ```rust
  pub const SPANS: [&str; 4] = ["1h", "1d", "7d", "30d"];
  pub const MAX_CHOSEN: usize = 50;
  #[derive(Debug, Clone, PartialEq)]
  pub enum Condition {
      Values(Vec<String>), Bool(bool), Contains(String),
      Range { min: Option<f64>, max: Option<f64> },
      Within { newer_than: Option<String>, older_than: Option<String>,
               after: Option<String>, before: Option<String> },
      Record(String),
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Editor { Values, OneRecord, YesNo, Spans, Contains, Range }
  /// By the field's type: enum and tags Values, ref OneRecord, bool YesNo, datetime and
  /// `updated_at` Spans, text and link Contains, number Range.
  pub fn editor_for(key: &str, fields: &[FieldInfo]) -> Option<Editor>;
  pub fn condition_of(value: &Value) -> Option<Condition>;     // the grammar's JSON
  pub fn condition_json(condition: &Condition) -> Value;
  #[derive(Debug, Clone, PartialEq)]
  pub struct ChipVm { pub key: String, pub text: String, pub active: bool, pub editor: Editor }
  /// The view's offered filters in order, then any other condition in effect.
  pub fn chips(view: &ViewInfo, fields: &[FieldInfo], filter: &Map<String, Value>) -> Vec<ChipVm>;
  pub fn chip_text(label: &str, field: Option<&FieldInfo>, condition: Option<&Condition>) -> String;
  /// "last 7 days", "last hour"; "over 7 days ago", "over an hour ago".
  pub fn newer_text(span: &str) -> Option<String>;
  pub fn older_text(span: &str) -> Option<String>;
  /// An enum's declared values first (label, value), then the daemon's others as written.
  pub fn value_choices(field: &FieldInfo, daemon: &[String]) -> Vec<(String, String)>;
  /// The filter with `key`'s condition set (None: cleared).
  pub fn with_condition(filter: &Map<String, Value>, key: &str, condition: Option<Condition>) -> Map<String, Value>;
  pub fn differs_from_preset(view: &ViewInfo, filter: &Map<String, Value>) -> bool;

  // smithagents_app::views::filter_bar
  pub const RESET_FILTERS_ID: &str = "reset-filters";
  pub const FILTER_EDITOR_ID: &str = "filter-editor";
  /// `filter-<key>`.
  pub fn filter_chip_id(key: &str) -> ElementId;
  ```
- `views::filter_bar`: one chip per `ChipVm` (`filter_chip_id(key)`), active chips in the foreground and inactive ones in `muted-foreground`; `Reset filters` (`RESET_FILTERS_ID`) while `differs_from_preset`. A `Values`, `OneRecord`, `YesNo` or `Spans` chip opens a `DropdownMenu`: values with checks (toggling one; at most `MAX_CHOSEN` chosen), one record (choosing one), `Yes`/`No`/`Any`, or the span items, each with `Clear` last; a values menu asks `plugin_values` when it opens and shows `Loading…`, then the choices (scrolling), `More values are not listed.` when `more`, or `Could not load the values`. A `Contains` or `Range` chip opens the editor line (`FILTER_EDITOR_ID`) under the chips: one `Input` (`Contains…`) or two (`At least`, `At most`), `Apply` (disabled while the text is empty or over 256 characters, or a bound is not a finite number) and `Clear`. Every change calls `TableModel::set_filter(with_condition(..))` and sends its fetch.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/filters_vm.rs
  #[test]
  fn each_condition_reads_as_its_chip() {
      let f = issue_fields();
      let status = field(&f, "status");
      assert_eq!(chip_text("Status", Some(status), None), "Status");
      assert_eq!(chip_text("Status", Some(status), Some(&Condition::Values(vec!["open".into(), "completed".into()]))),
                 "Status: Open, Completed");
      assert_eq!(chip_text("Labels", None, Some(&Condition::Values(s(&["bug", "ui", "docs", "a", "b"])))),
                 "Labels: bug, ui, docs and 2 more");
      assert_eq!(chip_text("Private", None, Some(&Condition::Bool(true))), "Private: Yes");
      assert_eq!(chip_text("Author", None, Some(&Condition::Contains("octo".into()))), "Author contains \"octo\"");
      assert_eq!(chip_text("Comments", None, Some(&range(Some(5.0), None))), "Comments: at least 5");
      assert_eq!(chip_text("Comments", None, Some(&range(None, Some(9.0)))), "Comments: at most 9");
      assert_eq!(chip_text("Comments", None, Some(&range(Some(5.0), Some(9.0)))), "Comments: 5 to 9");
      assert_eq!(chip_text("Updated", None, Some(&newer("7d"))), "Updated: last 7 days");
      assert_eq!(chip_text("Updated", None, Some(&older("1h"))), "Updated: over an hour ago");
      assert_eq!(chip_text("Created", None, Some(&after("2026-01-01T00:00:00Z"))), "Created: after Jan 1, 2026");
      assert_eq!(chip_text("Repository", None, Some(&Condition::Record("github.com/octo/alpha".into()))),
                 "Repository: github.com/octo/alpha");
      assert_eq!((newer_text("1h"), newer_text("2d"), older_text("1w"), newer_text("9x")),
                 (Some("last hour".into()), Some("last 2 days".into()), Some("over a week ago".into()), None));
  }

  #[test]
  fn the_preset_is_the_first_filter_and_every_condition_has_a_chip() {
      let view = issues_view();
      let preset = view.filter.clone().unwrap().as_object().unwrap().clone();
      let chips = chips(&view, &issue_fields(), &preset);
      assert_eq!(chips.iter().map(|c| (c.key.as_str(), c.text.as_str(), c.active)).collect::<Vec<_>>(), [
          ("status", "Status: Open", true), ("author", "Author", false),
          ("labels", "Labels", false), ("repository", "Repository", false)]);
      assert!(!differs_from_preset(&view, &preset));
      let more = with_condition(&preset, "comments", Some(range(Some(5.0), None)));
      assert_eq!(chips(&view, &issue_fields(), &more).last().unwrap().text, "Comments: at least 5",
                 "a condition the view does not offer still has its chip");
      assert!(differs_from_preset(&view, &more));
      assert_eq!(with_condition(&preset, "status", None), Map::new());
  }

  #[test]
  fn conditions_round_trip_the_grammar() {
      for json in [json!(["open", "draft"]), json!(true), json!({"contains": "octo"}),
                   json!({"min": 5, "max": 9}), json!({"newer_than": "7d"}),
                   json!({"after": "2026-01-01T00:00:00Z"}), json!("github.com/octo/alpha")] {
          assert_eq!(condition_json(&condition_of(&json).unwrap()), json, "{json}");
      }
      assert_eq!(editor_for("repository", &issue_fields()), Some(Editor::OneRecord));
      assert_eq!(editor_for("updated_at", &issue_fields()), Some(Editor::Spans));
      assert_eq!(editor_for("nope", &issue_fields()), None);
      // value_choices: an enum's labels first in declared order, then a daemon value it does not list
  }

  // crates/app/tests/filter_bar.rs (as tool_table.rs opens github:issues)
  #[gpui_kit::test]
  fn choosing_a_value_reads_the_first_page_again_with_it(cx: &mut TestAppContext) {
      // open the Status chip's menu, check "Completed": an items call with filter
      // {"status": ["open", "completed"]} and no after; the chip reads "Status: Open, Completed";
      // Reset filters → filter {"status": ["open"]} again and the button is gone
  }

  #[gpui_kit::test]
  fn a_values_menu_asks_the_daemon_for_its_values(cx: &mut TestAppContext) {
      // open the Labels chip: a Values call ("issue", "labels"); before the answer the menu
      // shows "Loading…"; answered {values: ["bug", "ui"], more: true}: two items and
      // "More values are not listed."
  }

  #[gpui_kit::test]
  fn a_contains_filter_is_typed_on_the_editor_line(cx: &mut TestAppContext) {
      // open Author: FILTER_EDITOR_ID shows; Apply is disabled while empty; type "octo",
      // Apply → filter {"status": ["open"], "author": {"contains": "octo"}}; Clear removes it
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test filters_vm 2>&1 | tail -20`. Expected: unresolved import `smithagents_app::filters_vm`.

- [ ] **Step 3: Write `filters_vm.rs` and the bar** as under Interfaces and Decision 10.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): filter chips built from the field types`.

---

### Task 8: A record's detail in the right pane, and the guide

**Files:**
- Create: `crates/app/src/detail_vm.rs`, `crates/app/src/views/record_pane.rs`
- Modify: `crates/app/src/shell_state.rs` (`SelectedRecord`, `RightView::Record`, `ShellEvent::ShowRecord`), `crates/app/src/shell.rs` (the `Record` panel in the right dock's group; `ShowRecord` shows it), `crates/app/src/views/tool_table.rs` and `tool_view.rs` (a selected row becomes the shell's selected record; a refresh carries a newer copy into it), `crates/app/src/views/mod.rs`, `crates/app/src/lib.rs`, `docs/plugins.md`
- Test: `crates/app/tests/detail_vm.rs`, `crates/app/tests/record_pane.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 5's `cell` and `tone_token`; Task 6's selection (`TableEvent::SelectRow`); `intent_vm::created_text`; `ShellState::now`.
- Produces:
  ```rust
  // smithagents_app::detail_vm
  #[derive(Debug, Clone, PartialEq)]
  pub enum DetailValue { Text(String), Chip { label: String, token: &'static str }, Chips(Vec<String>) }
  #[derive(Debug, Clone, PartialEq)]
  pub struct DetailFieldVm { pub key: String, pub label: String, pub value: DetailValue }
  #[derive(Debug, Clone, PartialEq)]
  pub struct DetailVm { pub title: String, pub fields: Vec<DetailFieldVm>,
                        /// The undeclared fields (and those whose value does not fit), pretty JSON.
                        pub other: Option<String> }
  /// Declared fields with a value, in their order, as full text (a datetime as created_text
  /// writes it in `offset`, a number as figure_text, a bool Yes/No), then `url` ("URL") and
  /// `updated_at` ("Updated") when present.
  pub fn record_detail(item: &ResourceItem, fields: &[FieldInfo], offset: FixedOffset) -> DetailVm;

  // smithagents_app::shell_state
  #[derive(Debug, Clone, PartialEq)]
  pub struct SelectedRecord { pub tool_id: String, pub plugin_id: String, pub resource: String,
                              pub item: ResourceItem }
  pub enum RightView { Entry(RailEntry), Tool(String), Record }
  ShellEvent::ShowRecord
  impl ShellState {
      pub fn selected_record(&self) -> Option<&SelectedRecord>;
      /// Selects it and emits ShowRecord.
      pub fn select_record(&mut self, record: SelectedRecord, cx: &mut Context<Self>);
      /// A newer copy of the selected record (same plugin, resource and id); no event.
      pub fn refresh_selected(&mut self, item: &ResourceItem, cx: &mut Context<Self>);
  }

  // smithagents_app::shell
  pub const RECORD_PANEL: &str = "Record";       // never changed once shipped
  // smithagents_app::views::record_pane
  pub const RECORD_TITLE_ID: &str = "record-title";
  pub const RECORD_OTHER_ID: &str = "record-other";      // the "Other fields" toggle
  pub fn record_field_id(key: &str) -> ElementId;         // the row of one field
  ```
- Selecting a record row (or a child row: its resource is the children's) calls `select_record`; the shell shows the `Record` panel (`set_right_view(Record)`, the panel selected, the dock opened and fitted). The pane draws `record_detail` of the selected record with the fields of its resource from the held status; `Other fields` starts collapsed. The selected record goes with its shell.
- `docs/plugins.md`: a section "In the app" (the rail's plugin group and its marks; `bottom` and `right`; the bottom pane under the center and the right pane, remembered per Workspace; the table: header sorting, filter chips by type and the preset, pages of 100 up to 2,000 records, children one page of 200; the detail; what a plugin that is not ready shows; icons: the Lucide catalog bundled by `gpui-kit-assets` 0.11, the generic `puzzle`, files drawn as one shape in the theme's icon colour); the Tools, Views and Icons paragraphs say "the app shows" where they say "is to"; "Not built yet" keeps only the plugin settings and sign-in screens of its first bullet.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/detail_vm.rs
  #[test]
  fn a_detail_lists_the_declared_fields_then_the_others_as_json() {
      let it = item("github.com/octo/alpha#7", "Crash on save", json!({
          "reference": "#7", "status": "open", "labels": ["bug"], "comments": "many",
          "body": "It crashes.\nEvery time.", "node_id": "MDU6", "author": null }));
      let d = record_detail(&with_url(it, "https://github.com/octo/alpha/issues/7"), &issue_fields(), utc());
      assert_eq!(d.title, "Crash on save");
      assert_eq!(d.fields.iter().map(|f| (f.label.as_str(), &f.value)).collect::<Vec<_>>(), [
          ("Reference", &DetailValue::Text("#7".into())),
          ("Status", &DetailValue::Chip { label: "Open".into(), token: "status-ok" }),
          ("Labels", &DetailValue::Chips(vec!["bug".into()])),
          ("Body", &DetailValue::Text("It crashes.\nEvery time.".into())),
          ("URL", &DetailValue::Text("https://github.com/octo/alpha/issues/7".into())),
          ("Updated", &DetailValue::Text("Nov 29, 2026, 9:00 AM".into()))]);
      let other: Value = serde_json::from_str(d.other.as_deref().unwrap()).unwrap();
      assert_eq!(other, json!({"comments": "many", "node_id": "MDU6"}),
                 "undeclared, and a declared value that does not fit");
      // with every field declared and fitting, other is None
  }

  // crates/app/tests/record_pane.rs
  #[gpui_kit::test]
  fn selecting_a_row_shows_its_detail_in_the_right_pane(cx: &mut TestAppContext) {
      // github:issues answered with #7 and #8; click row 1: the right dock is open on the
      // Record panel, RECORD_TITLE_ID reads #8's title, record_field_id("status") is drawn,
      // RECORD_OTHER_ID is collapsed (the JSON is not drawn) and a click opens it
      // a refresh that answers #8 with another title: the heading follows
      // clicking the Settings entry shows Settings
  }

  #[gpui_kit::test]
  fn a_child_rows_detail_uses_the_childrens_fields(cx: &mut TestAppContext) {
      // github:repos, alpha expanded, its branch "main" clicked: the heading is "main" and
      // record_field_id("protected") reads "Yes"
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn a_switch_drops_the_detail(cx: &mut TestAppContext) {
      // local: a record selected and shown; open studio: no RECORD_TITLE_ID, and studio's
      // state.selected_record() is None
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test detail_vm 2>&1 | tail -20`. Expected: unresolved import `smithagents_app::detail_vm`.

- [ ] **Step 3: The view model, the state, the pane and the selection** as under Interfaces.

- [ ] **Step 4: The guide** as under Interfaces.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): a selected record's detail in the right pane`.

---

## After the last task

- The second plan, `docs/superpowers/plans/2026-11-29-plugin-tools-host-actions.md`, follows on the same branch.
- The whole-branch review reads the diff against the design's sections 4.2, 4.4 and 4.11, D1's carried-over findings (the brief's six) and the Review Focus above.
- Nothing is pushed and no pull request is opened until the owner asks.
