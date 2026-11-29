# Plugin Tools in the App: Host Actions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A record's detail offers the product's own actions on it: open its address in the browser (built by the first plan: the detail's `URL` is a link); create an intent from a ticket, whose origin records the plugin, resource and record; start an agent on a new branch cut from a record's local branch. And a tool's table can be sorted, and its rows expanded, from the keyboard.

**Architecture:** The detail's actions are a pure function of the record, its resource's shape and its fields' roles (`record_actions_vm.rs`); opening the record's address stays the first plan's link (`detail_link`, `open_link`). An intent's origin becomes one of two kinds (`IntentOrigin::Feedback` or `IntentOrigin::Record`), stored in the same column, which a migration rewrites. The daemon does the rest from what it stores: it reads the ticket by its id and composes the seed from the fields' roles, finds the source repository whose `origin` remote names the record's repository, and cuts an agent's branch from a local branch without fetching. The Sort menu and the row keys go through the table's own paths: a header click's `perform_sort` and a disclosure's `toggle`.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite (bundled, with JSON functions), serde; real `git` in the daemon's tests as today; GPUI and gpui-component through `gpui-kit` 0.11 in the app.

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`, sections 4.5 (what the vocabulary is for) and 4.6 ("Host actions"), plan 2 of section 7 (second half). It builds on `docs/superpowers/plans/2026-11-29-plugin-tools-in-the-app.md`, whose eight tasks are built, reviewed, fixed and merged into `main` (`7f19bda`); this branch starts at `main` (`04429fa`). Its record detail (Task 8), `ToolCommands`, `FakeTools` and fixture (Task 2), table (Tasks 5 and 6) and filter bar (Task 7) are used here under the names they were built with (below). Task 7 here is the keyboard work that plan's whole-branch review (its finding 6) left to this one.

## Scope

In this plan: the two host actions of the design's plan 2 that are not built yet (create an intent from a `ticket`; start an agent from a record with `repository` and `branch`) and the new kind of intent origin. The third, opening a record's `url`, is the first plan's detail: Task 1 says what is built and what remains. Then sorting a table and expanding its rows from the keyboard (Task 7).

Not in this plan: "Open agent" and "Open intent" on a linked record, and links from records to agents and intents (design plan 6); "attach to an intent" and "add as a source repository" (the design defers both); prompt-based operations (plan 7); plugin actions (plan 3).

## Global Constraints

**Words and the repository**
- The product is SmithAgents. The grouping is a **Workspace**, never a "Space". A plugin's command-line program is a **command**; a **tool** is an entry on the icon rail.
- An **agent program** is the command-line agent an agent runs on: Claude Code, agy or Codex. Nothing new may assume Claude Code alone. The daemon runs agents through one seam (`Harness`, `crates/server/src/harness/mod.rs`); an agent this plan creates is created as "New agent" creates one (`AgentService::create_agent_with`), so it runs on the program a new agent gets: today the daemon's one harness, and the Workspace's default program once a Workspace can choose. Nothing in this plan names a program.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments, docs or commit messages. Test repositories are `octo/alpha`-style placeholders; paths in docs are `/path/to/...`.
- `unsafe` stays forbidden. Plain English in comments and docs, in the voice of the code around them.

**Hard rules**
- Work only in `.worktrees/plugin-tools-app` on `feat/plugin-tools-app`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`. Never install anything. No new crate dependency. Never stop or signal a process you did not start.
- Files several parts edit (`crates/app/src/shell.rs`, `shell_state.rs`, `model.rs`, `link.rs`, `view_models.rs`): this plan leaves `shell.rs`, `model.rs`, `link.rs` and `view_models.rs` alone; the app's new commands go in `crates/app/src/link/tools.rs`.

**Tests**
- App view tests are pure, or headless with `#[gpui_kit::test]`, `open_shell_options` and `crates/app/tests/common/tools.rs` (`FakeTools` and the fixture of the first plan). The daemon's tests use the API fixture of `crates/server/tests/api.rs`, the loopback `FakeGitHub` of `crates/server/tests/plugin_e2e.rs`, and real `git` on repositories the test makes (`common::init_repo`, `common::git`), as the existing tests do; a remote URL a test sets is never fetched from. The client's tests run the real daemon the crate's tests start (`crates/client/tests/common`, `ensure_ready`), whose agent program is the fake `claude` script there.
- No test runs a real `claude`, `agy` or `codex` (the daemon's tests use `FakeHarness`; starting an agent sends it nothing), `gh`, `mise`, `ssh` or `agent-browser`, uses the network beyond loopback, captures the screen, opens a native dialog or a real browser (the GPUI test platform records the URL `open_url` is given: `TestAppContext::opened_url`), or launches the app.

**The full check**
- From the worktree's root, last before each task's commit, in the foreground with the longest timeout available: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It takes its turn by itself: `GATE BUSY` (exit 75) means run the very same command again at once. Judge it by `cargo test` exit 0 and the clippy, fmt and themegen exits, never by pass counts. There are no known flaky tests: a failing test is a real failure until shown otherwise.
- One commit per task, in the style of `git log` (`feat(core): …`, `feat(server): …`, `feat(app): …`), with a body saying what changed and why, ending with the co-author trailer your session gives.

**Numbers**
- Migration: `crates/server/migrations/0008_intent_origin_kind.sql`. `0008` is the next free number on `main` today (`0007_limits.sql` is the last); another branch may take it first, so the coordinator confirms it at the rebase, and this file is then renamed.
- `smithagents_core::PROTOCOL` (`crates/core/src/lib.rs:14`): the number on `main` plus one, which the coordinator sets again after the rebase (Task 2 raises it). `main` is at 5 today. The secrets part's third plan has already taken 6 on its own branch, not merged yet: by this plan's rebase `main` may be at 6, and this plan's number then 7.
- A seed is at most `polish::MAX_SEED_BYTES` (200 KiB). A `repository` query value is at most 4096 bytes, a `branch` 1024.

**What the first plan gives** (as built; every name checked at `04429fa`)
- The selected record: `ShellState::selected_record() -> Option<&SelectedRecord>`, `SelectedRecord { tool_id, plugin_id, resource, item }` (`tool_id` the tool's full id `<plugin>:<tool>`; `resource` the children's for a child row); `ShellState::right_view() -> RightView`, `RightView::{Entry(RailEntry), Tool(String), Record}`. State is kept per tool's full id, and a record by its plugin, resource and id (`SelectedRecord`, the record pane's `RecordKey`); what this plan keeps of a record is keyed the same way.
- The record pane (`crates/app/src/views/record_pane.rs`, `RecordPanel`) draws `detail_vm::record_detail`: the heading `RECORD_TITLE_ID`, each field a row `record_field_id(key)`, `URL` and `Updated` last, then `Other fields` (`RECORD_OTHER_ID`). A value is a link (`record_link_id(key)`, a tab stop that a click, Enter or Space opens) only when `detail_vm::detail_link` returns its address: the record's `url` or a `link` field's value, through `table_vm::cell_link` and `table_vm::web_address`, shown exactly as it opens. The one call that opens anything of a plugin's data is `open_link` in that file (`cx.open_url(address)`, `record_pane.rs:74-77`). `crates/app/tests/tool_icons.rs` holds it: `what_plugins_supply_opens_one_link_and_draws_no_image` finds `open_url(` exactly once in the files of `PLAN_FILES`, inside `open_link`, and none of `img(`, `ImageSource`, `Image::` or `Command::new` in them.
- The model: `ShellModel::plugins()` (`PluginsModel::resource(plugin, kind)` gives a `ResourceStatus` with `shape` and `fields`; `tool(id)`), `ShellModel::repos()`, `ShellModel::agents()`.
- The commands: `ToolCommands` and its `DaemonLink` implementation in `crates/app/src/link/tools.rs` (`plugin_items`, `plugin_values`, `tool_icon`), reached with `ShellState::tool_commands() -> Option<&dyn ToolCommands>`. Its doc says the commands only read; Task 4, which adds the first that changes something, changes that doc. `DaemonLink::intent_command` (`link.rs:537`, private to `link` and so reachable from its child `link::tools`) hands an intent command's answer to the model as `Action::IntentUpserted`.
- The fakes (`crates/app/tests/common/tools.rs`): `FakeTools` records each call in `calls: RefCell<Vec<ToolCall>>` (there is no `last_call`: a test reads `tools.calls.borrow().last()`), holds each items or values call until `answer_items` or `answer_values` answers the oldest, and builds a refusal with `FakeTools::api_error(status, code, message)`. `github_status()`: an `issue` of shape `ticket` with roles `reference`, `status`, `body` and a parent `repository` ref; a `pull_request` of shape `change` with `reference`, `status`, `branch`, `base_branch` and a parent `repository` ref; a `branch` of shape `branch` with `branch` and a parent `repository` ref; a `repository` of shape `repository`; the bottom tools `github:pulls`, `github:issues` and `github:repos` (the last with the branches as children). Also `item(id, title, fields)` and `page(items, next)`. `crates/app/tests/detail_vm.rs` reads a resource's fields with a local `fields_of(kind)` over `github_status()`, and the new view-model tests do the same.
- Plugin text on screen: every text a plugin supplies is shown through `smithagents_core::text::line` (each `text::hidden` character a space, each run of white space one space, trimmed, cut with `…`), which the app calls `tools_vm::shown_text`, at a bound: `MAX_SHOWN_LABEL_CHARS` (128) for a label or a name, `MAX_SHOWN_MESSAGE_CHARS` (1,024) for a message. Every new button, menu, notification or sentence of this plan that carries a plugin's text (a label, a record's value, or a daemon's message that may quote one) goes through it and is bounded. A tool is named `<label> (<plugin name>)` (`RailToolVm::accessible_label`) wherever the app names it.
- The design's roles: `repository` is a repository's identity, `<host>/<owner>/<name>` in lower case with no scheme and no `.git` (the GitHub plugin's repository ids and parent refs are in that form: `github.com/octo/alpha`); `branch` a branch name; `reference` what people call the record (`#7`); `body` the long description.

**Texts a person reads** (the design names the actions; the labels are this plan's)
- Buttons, in this order, in a row under the fields and `Other fields`: `Create an intent from this`, `Start an agent from this branch`. Opening the record's address is the `URL` link the detail already draws: there is no button for it.
- A failed create: a notification `Could not create the intent` with `intent_error_text` of the error, or `Could not create the agent` with `command_error_text`, each through `shown_text(.., MAX_SHOWN_MESSAGE_CHARS)`, bounded as a message is (a daemon's message can quote a record's id or branch; `command_error_text` and `view_models.rs` are unchanged); a command that is not answered in the shell's command timeout says `The daemon did not answer` (`view_models::DAEMON_SILENT_TEXT`).
- An agent created: the status `Agent <name> created`, as "New agent" says it (`views/agents/new_agent.rs:116`).
- The daemon's refusals (code, status, message):

  | Code | Status | Message |
  |---|---|---|
  | `not_a_ticket` | 409 | `only a ticket's record can become an intent` |
  | `record_not_found` | 404 | `the plugin has no stored record with that id` |
  | `invalid` | 400 | `a repository is required: the record's repository is not a source repository of this Workspace` |
  | `invalid_branch` | 400 | `that is not a valid branch name` |
  | `branch_not_found` | 409 | `the repository has no local branch of that name` |

- A ticket's seed, each part only when the record has it, parts separated by one blank line: `<reference>: <title>` (or the title alone), then the body, then the URL. For the GitHub fixture's issue 1:

  ```
  #1: Widget does not spin

  The widget stops after one turn.

  https://github.com/octo-org/widgets/issues/1
  ```

- The Sort menu (Task 7): the button `Sort`, whose tooltip and accessible name are `Sort: <label>, descending` or `Sort: <label>, ascending`, then ` (the view's own sort)` while the table lists in the view's own sort. Its entries: for each sortable column `<label>, descending` and `<label>, ascending`, then `The view's own sort (<label>, descending)` (or `ascending`); exactly one is checked, the current one. `<label>` is a column's label as `table_vm::columns` reads it (cleaned, at most 128 characters); descending and ascending are the guide's words for the two ways.

## Review Focus

1. **A feedback intent after the migration.** Every feedback flow (the brief's feedback paragraph, the idea actions, the refusal to move a feedback intent to another repository or to start it on a plain folder, the hold on turning source control off) still treats it as feedback, and an intent made from a record is never taken for one (Task 2, `a_database_from_0007_keeps_its_feedback_origins`, `an_intent_from_a_record_is_not_a_feedback_intent`).
2. **An address from outside.** Only what `table_vm::web_address` accepts opens: an absolute `http` or `https` address read exactly as written. `javascript:`, `file:`, the app's own scheme, `mailto:`, a relative path or nothing are never handed to the system. The first plan built and holds this (`table_vm.rs` `only_an_absolute_web_address_opens`, `record_pane.rs` `a_link_opens_only_the_web_address_it_shows`); this plan adds no way to open anything, and the source scan still finds one opener (Task 1, Task 4).
3. **A remote of any spelling.** `git@host:owner/name.git`, `ssh://user@host:22/…`, `https://user:token@host/…`, upper case, a trailing slash or `.git` all name the same repository as the record's id, and a password in a remote never reaches an answer or a log (Task 3, `a_remote_names_its_repository_the_way_records_do`).
4. **A branch that is not here.** A record whose repository is not a source repository of this Workspace, or whose branch is not local, offers no agent, and the daemon fetches nothing and refuses a start from it (Task 5, `an_agent_starts_on_a_new_branch_cut_from_a_local_one`; Task 6, `a_branch_record_offers_an_agent_only_where_the_branch_is_local`).
5. **A stranger's ticket.** The seed is cut to its limit on a character boundary, the record's text is read by the daemon from what the plugin stored, and the intent goes through polish and the user's review: nothing starts an agent (Task 3, `a_long_ticket_is_cut_on_a_character_boundary`).
6. **Sorting and rows by the keyboard.** A Sort menu choice and a header click end in one path (`sort_to`: the same read, the same headers after), exactly one entry is checked, Right and Left move as in a tree and a collapse never leaves a selected child behind, the disclosures still expand on a click and keep their names, and no key reads the daemon unless it expands a row (Task 7).

## Decisions made while planning

1. **An intent's origin is one of two kinds on the member it has today**: `"origin": {"feedback": {…}}` or `"origin": {"record": {"plugin_id", "resource", "id"}}`. The migration wraps every stored feedback origin (`json_object('feedback', json(origin_json))`), so an older daemon refuses the database (sqlx reports the migration it lacks) rather than failing on a record origin it cannot read. This changes the wire incompatibly, so `PROTOCOL` goes up; the same number also covers the routes and members below that an older daemon would ignore or refuse (`POST /v1/agents` with `base` would otherwise start an agent off the default branch, silently). Every place that reads `origin` to mean "made by Feedback" asks `feedback_origin()`; the list is in Task 2. Cost if wrong: the shape of one member.
2. **The daemon composes a ticket's seed from the record it stores**, by the fields' roles (`reference`, `body`) and the item's `title` and `url`; the app sends only the record's address (`RecordRef`), so what becomes the seed is what the plugin stored, never text the app holds. A resource whose shape is not `ticket` (or not known) is refused.
3. **The repository of an intent from a ticket**: the source repository whose `origin` names the record's `repository` value, when one does; else the one the app sends (the create screen's default: the last used, else the oldest, `intent_vm::default_repo`); else the request is refused. The intent can be moved to another repository in its detail while it is a draft, as any intent that is not a feedback intent.
4. **A repository's identity is read from its `origin` remote** (`git config`, as Feedback reads it): the host and the path, in lower case, without the scheme, the user and password, the port, `.git` and a trailing slash; every path part is kept (`gitlab.example.com/group/sub/name`), at least two. A local path or `file:` remote has none. The oldest repository with source control that matches is used. Cost if wrong: which repository a record maps to when two share a remote.
5. **"Start an agent from this branch" is offered after a check, and asks nothing more.** When a record with `repository` and `branch` is shown, the app asks `GET /v1/repos/match`; the button shows only when a source repository matches and has that local branch. Pressing it creates an idle agent on a new branch (`agent/<name>-<id>`, as "New agent" names it) cut from `refs/heads/<branch>`, never the branch itself, and opens its chat; nothing is fetched and no message is sent, so no paid run starts. The agent is created as "New agent" creates one, so it runs on the agent program a new agent gets (Global Constraints): this action names none. The design asks no approval beyond the click for host actions, so there is no confirmation.
6. **Opening a record's address is the first plan's link, not a button.** The detail's `URL` (and a `link` field) opens through `detail_link`, `web_address` and `open_link`, the rule the first plan built, which is stricter than an intent body's `body_link_opens`: it also refuses a host the URL parser would rewrite, a user or a password, and anything not shown exactly as it opens. This plan adds no second rule and no second way to open an address. (This plan was written before the first was built, with an `Open in browser` button under its own rule; Task 1 records that it is not built and why.)
7. **The create buttons are disabled while their command is in flight**, one command per detail at a time; a refusal or a timeout is a notification, and the detail stays.
8. **The texts under Global Constraints are this plan's.** The button labels follow the design's own phrases ("Create an intent from it", "Start an agent from this branch"); the design gives no refusal sentences, no seed layout and no Sort menu.

---

### Task 1: The first plan's leftovers (opening a record's address is built: `open_link` in `views/record_pane.rs`)

This task was "Open a record's address". That is built, so its slot holds what the first plan's last review left for this plan's first task.

**Built.** All this task was to do is built by the first plan's Task 8 and its fix wave, under a stricter rule than this task planned (Decision 6):
- The record's `url`, and a `link` field's value, is a link in the detail (`record_link_id("url")`), opened by a click, Enter or Space through `detail_vm::detail_link`, `table_vm::cell_link`, `table_vm::web_address` and the one opener `open_link` (`views/record_pane.rs:74-77`).
- The tests this task planned are there under other names: `only_a_web_address_opens` is `crates/app/tests/table_vm.rs` `only_an_absolute_web_address_opens` (every address this task listed, and more); `a_record_with_a_web_address_offers_to_open_it` is `crates/app/tests/detail_vm.rs` `only_the_url_and_a_link_field_open_and_only_as_shown`; `open_in_browser_hands_the_address_to_the_system` is `crates/app/tests/record_pane.rs` `a_link_opens_only_the_web_address_it_shows` and `a_link_and_other_fields_work_from_the_keyboard`.
- The source scan that keeps it the one opener is `crates/app/tests/tool_icons.rs` `what_plugins_supply_opens_one_link_and_draws_no_image`.

Not built, and not to be built: `OPEN_IN_BROWSER_LABEL`, `HostAction::OpenUrl`, `opens_in_browser` (a second rule, the looser `body_link_opens`) and a button that opens the address (a second way). `record_actions_vm.rs` with `HostAction`, `host_actions` and `host_action_id`, and the actions row `RECORD_ACTIONS_ID`, are made by Task 4, the first task that offers an action.

**What remains: the first plan's last Minors.** The first plan's ledger records the Minors of its fix wave's re-review (`task-wave-rereview-1.md`, "New Breakage in the Fix Diff") "for the second plan's first task", and the coordinator ruled them into this task, with one more (Step 2). Each step has its own test; the task is ONE commit. One Minor is left as it is: plugin names are not unique, so a plugin that takes another's name still gets the name `<label> (<other plugin>)` for its tools; that is the ruled form.

**Files:**
- Modify: `crates/plugin-protocol/src/text.rs` (`line` reads a bounded part of its input), `crates/server/src/plugins/manager/status.rs` (`clean_message`'s doc), `crates/app/tests/tool_icons.rs` (`PLAN_FILES`; a test of the catalog), `crates/plugin-host/src/services.rs` (`log_text`), `crates/plugin-protocol/src/manifest.rs` (three refusals), `crates/server/tests/plugin_discovery.rs` (one expected sentence), `crates/app/src/views/filter_bar.rs` (reopening a text filter), `crates/app/src/detail_vm.rs` (`Other fields`' lines), `docs/plugins.md` (the cleaning sentence, `Other fields`' bound, the icon sentence)
- Test: `crates/plugin-protocol/src/text.rs` (unit tests), `crates/app/tests/tool_icons.rs`, `crates/plugin-protocol/tests/manifest.rs`, `crates/plugin-host/src/services.rs` (unit tests), `crates/app/tests/filter_bar.rs`, `crates/app/tests/detail_vm.rs`

**Interfaces:**
- Consumes: `smithagents_plugin_protocol::text::{hidden, line}` (the plugin host depends on that crate already); `smithagents_app::assets::AppAssets` (`list`, `load`); `smithagents_core::icon::check_svg`; `detail_vm::{MAX_DETAIL_LINES, MAX_OTHER_CHARS, more_text}`.
- Produces:
  ```rust
  // smithagents_plugin_protocol::text (re-exported as smithagents_core::text)
  /// The most characters of a text `line` reads, whatever they are.
  pub const MAX_READ_CHARS: usize = 65_536;
  ```

- [ ] **Step 1: The scan covers every file of the first plan that draws plugin data.** `PLAN_FILES` (`tool_icons.rs:213`) gains `views/rail.rs` and `shell.rs` (neither holds a scanned name today, so neither is edited), and its doc says "the files this plan added or changed". Its own test: `what_plugins_supply_opens_one_link_and_draws_no_image` also asserts that `PLAN_FILES` holds `views/rail.rs` and `shell.rs`, so dropping one fails it.
- [ ] **Step 2: `line` reads at most `MAX_READ_CHARS` characters of its input, whatever they are.** Today a long run of hidden characters or white space is read to its end (`text.rs:57-64` says so), since only what follows it says whether the line goes on. Past `MAX_READ_CHARS` the text is cut with `…` as at `max`: what was kept, its trailing space dropped, then `…`. Like the bound at `max`, it reads the one character after them that says the text goes on, so a text of exactly `MAX_READ_CHARS` characters is not cut. A text longer than that whose first 65,536 characters hold nothing visible reads as `…`, not as nothing. `line`'s doc says so, and `clean_message`'s doc (`status.rs:20-24`, "Reads no further than it keeps", false today for such a run) becomes true: it reads no further than it keeps, and never more than `MAX_READ_CHARS`. `clean_text`'s one caller (`feedback/issue.rs:313`) reads at most 2,000 characters, so it is not cut. The guide's sentence on cleaning (`docs/plugins.md:707-711`) says that nothing of a text past its first 65,536 characters is read. Its own test, in `text.rs`'s tests, beside `a_long_text_is_not_read_past_its_bound` and counting reads as that one does:

  ```rust
  #[test]
  fn a_megabyte_of_spaces_or_zero_width_characters_is_not_read_to_its_end() {
      for filler in [" ", "\u{200b}"] {
          let text = filler.repeat(1 << 20);
          let mut read = 0usize;
          let shown = line_of(text.chars().inspect(|_| read += 1), 128);
          assert_eq!(shown, "…", "{filler:?}");
          assert_eq!(read, MAX_READ_CHARS + 1, "{filler:?}");
      }
      // "x" then a megabyte of spaces: "x…"; exactly MAX_READ_CHARS characters: not cut
  }
  ```

- [ ] **Step 3: The manifest's refusals say what they refuse.** `manifest.rs:679`, `:849` and `:910` say "control characters", false since a zero-width character is refused too: each says "hidden characters" (`…with no hidden characters`, `…or holds hidden characters`, `…holds blank text or hidden characters`), and the sentence `plugin_discovery.rs:571` expects follows. Its own test, in `crates/plugin-protocol/tests/manifest.rs`: a tool label holding U+200B is refused, and the error's text says "hidden characters".
- [ ] **Step 4: The plugin host's log escaper takes the one rule.** `log_text` (`services.rs:277`) escapes `c` when `hidden(c)` (which holds for every control character), in the form it has (`escape_default`); `is_separator_or_bidi` goes. Its test `log_text_escapes_controls_and_bidi_marks` gains a zero-width space, U+061C and a tag character, each escaped; its last case changes, since U+2065 is hidden now:

  ```rust
  assert_eq!(log_text("é \u{2065}", 100), "é \\u{2065}");
  ```

- [ ] **Step 5: Reopening a text filter changes nothing by itself.** The editor opens on a cleaned copy of the condition in effect (`filter_bar.rs:552-555`, whose comment says "a preset's" but means any), so Enter on it unchanged turns a run of spaces into one and reads the table again. Enter or `Apply` on an editor whose text is still the text it opened with changes nothing and reads nothing. Test in `crates/app/tests/filter_bar.rs`:

  ```rust
  #[gpui_kit::test]
  fn reopening_a_text_filter_and_pressing_enter_changes_nothing(cx: &mut TestAppContext) {
      // github:issues with the preset {"author": {"contains": "a  b"}}: its chip opened, Enter
      assert_eq!(tools.items_params().len(), sent, "no read");
      assert_eq!(last_items(tools).filter, Some(json!({"author": {"contains": "a  b"}})));
  }
  ```

- [ ] **Step 6: `Other fields` is bounded in lines too.** Its JSON is cut at `MAX_OTHER_CHARS` characters but not in lines, and one array element per line lays out tens of thousands of lines in a pane that is not virtualized. It also stops at `MAX_DETAIL_LINES` lines, whichever comes first, and the `… (N more characters)` line counts what is not written, as today. Test in `crates/app/tests/detail_vm.rs`: an undeclared array of 10,000 numbers gives at most `MAX_DETAIL_LINES` lines and then that line. The guide's sentence on `Other fields` (`docs/plugins.md:695-697`) gives the bound.
- [ ] **Step 7: A test holds the guide's icon sentence** (`docs/plugins.md:569-574`), which rests on a run nobody committed:

  ```rust
  // crates/app/tests/tool_icons.rs
  #[test]
  fn every_catalog_icon_passes_the_daemons_check_but_the_kits_five() {
      // every "icons/*.svg" AppAssets lists, loaded, through check_svg (an XML reader in core,
      // never GPUI's SVG parser): the refused ones are exactly
      // resize-corner, window-close, window-maximize, window-minimize, window-restore
  }
  ```

  If the five are not those names, the test says which are, and the guide's sentence follows the test.
- [ ] **Step 8: Run the full check.** Expected: clean.
- [ ] **Step 9: Commit** — `fix: what the first plan's last review left for this plan`, ONE commit, the body naming the seven steps.

---

### Task 2: An intent's origin: a feedback submission or a plugin record

The types change shape, every user keeps compiling, and no behaviour changes for feedback intents.

**Files:**
- Modify: `crates/core/src/plugin.rs` (`RecordRef`), `crates/core/src/intent.rs` (`IntentOrigin`, `Intent::origin`, its three readers), `crates/core/src/lib.rs` (`PROTOCOL`)
- Create: `crates/server/migrations/0008_intent_origin_kind.sql`
- Modify, each place that reads an origin as a feedback origin, to `feedback_origin()` / `feedback_origin_mut()`: `crates/server/src/intents.rs` (`CreateExtras::origin` becomes `Option<IntentOrigin>`; the refusal to move a feedback intent to another repository, about line 684; the refusal to start one on a plain folder, about line 1264; the idea package's update, about line 1425), `crates/server/src/brief.rs` (about lines 91, 166, 173), `crates/server/src/polish.rs` (about line 140), `crates/server/src/service.rs` (the hold on turning source control off, about line 476), `crates/server/src/feedback/mod.rs` (about lines 1197 and 1241), `crates/server/src/feedback/idea.rs` (about lines 154, 419, 576, 722, 740, 762), `crates/app/src/intent_vm.rs` (`idea_actions_shown`, about line 700)
- Modify, to keep compiling and passing: the tests and test helpers that build or read an origin: `crates/server/src/service.rs` (unit tests, about line 1760), `crates/server/tests/{brief,polish,intents,feedback_store,feedback_idea}.rs`, `crates/client/tests/{feedback_form,feedback}.rs`, `crates/app/tests/common/feedback_submit.rs` and `crates/app/tests/idea_actions.rs` (about lines 224 and 504) (`Some(origin)` becomes `Some(origin.into())` where an origin is built; a reader asks `feedback_origin()`); and the tests that read the wire's `origin`, which gains its kind: `crates/server/tests/feedback_api.rs` (about lines 734 and 1808) and `crates/server/tests/feedback_idea.rs` (`body["origin"]["idea"]…`, about lines 1351, 1381, 1438, 1605, 1828 and 1871) read `["origin"]["feedback"]…`. A place that writes only `origin: None` (`crates/core/src/event.rs`, `crates/server/src/{queue,store}.rs`, `crates/server/tests/{queue,daemon_process}.rs`, `crates/client/tests/event_stream.rs`, `crates/app/tests/common/intents.rs`) compiles as it is.
- Test: `crates/core/src/intent.rs`, `crates/server/tests/feedback_store.rs`, `crates/server/tests/intents.rs`, `crates/server/tests/brief.rs`, `crates/server/src/service.rs`

**Interfaces:**
- Produces:
  ```rust
  // core::plugin
  /// A record of a plugin, by its address.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct RecordRef { pub plugin_id: String, pub resource: String, pub id: String }

  // core::intent
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum IntentOrigin { Feedback(FeedbackOrigin), Record(RecordRef) }
  impl From<FeedbackOrigin> for IntentOrigin;
  pub struct Intent { /* … */ pub origin: Option<IntentOrigin> }   // still skipped when None
  impl Intent {
      pub fn feedback_origin(&self) -> Option<&FeedbackOrigin>;
      pub fn feedback_origin_mut(&mut self) -> Option<&mut FeedbackOrigin>;
      pub fn record_origin(&self) -> Option<&RecordRef>;
  }

  // core
  pub const PROTOCOL: u32;   // the number on main plus one; the coordinator sets it again after the rebase

  // server::intents
  pub struct CreateExtras { /* … */ pub origin: Option<IntentOrigin> }
  ```
- The migration, exactly:
  ```sql
  UPDATE intents SET origin_json = json_object('feedback', json(origin_json))
  WHERE origin_json IS NOT NULL;
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/core/src/intent.rs
  #[test]
  fn an_origin_says_its_kind_on_the_wire() {
      let feedback = FeedbackOrigin { folder: "feedback/x".into(), branch: "feedback/x".into(),
                                      commit: "0123abcd".into(), idea: None };
      let record = RecordRef { plugin_id: "github".into(), resource: "issue".into(),
                               id: "github.com/octo/alpha#7".into() };
      let mut from_feedback = intent(Phase::Review, content());
      from_feedback.origin = Some(feedback.clone().into());
      let mut from_record = intent(Phase::Review, content());
      from_record.origin = Some(IntentOrigin::Record(record.clone()));
      assert_eq!(serde_json::to_value(&from_feedback).unwrap()["origin"],
          json!({"feedback": {"folder": "feedback/x", "branch": "feedback/x", "commit": "0123abcd"}}));
      assert_eq!(serde_json::to_value(&from_record).unwrap()["origin"],
          json!({"record": {"plugin_id": "github", "resource": "issue", "id": "github.com/octo/alpha#7"}}));
      assert_eq!((from_feedback.feedback_origin(), from_feedback.record_origin()), (Some(&feedback), None));
      assert_eq!((from_record.feedback_origin(), from_record.record_origin()), (None, Some(&record)));
      // each reads back equal to itself
  }

  // crates/server/tests/feedback_store.rs, in the style of a_database_from_0004_migrates_its_repositories_to_git
  #[tokio::test]
  async fn a_database_from_0007_keeps_its_feedback_origins() {
      // a database at 0007 with an intent whose origin_json is a feedback origin with an idea
      // package, and one with none; after opening it:
      assert_eq!(with_origin.feedback_origin().unwrap().idea, Some(package));
      assert_eq!(without.origin, None);
      // an intent saved with a Record origin reads back with it
  }

  // crates/server/tests/intents.rs
  #[tokio::test]
  async fn an_intent_from_a_record_is_not_a_feedback_intent() {
      // a draft created with CreateExtras { origin: Some(IntentOrigin::Record(..)), .. }:
      // a Patch moving it to another repository succeeds (a feedback intent's is refused, as
      // today), and on a plain repository it starts in place (a feedback intent's fails with
      // NeedsSourceControl, as today)
  }

  // crates/server/tests/brief.rs: an intent whose origin is a Record composes byte for byte
  // as one with no origin

  // crates/server/src/service.rs (unit tests), beside
  // source_control_stays_on_while_a_feedback_intent_is_unresolved
  #[tokio::test]
  async fn an_intent_from_a_record_does_not_hold_source_control_on() {
      // a Complete intent of fx.repo whose origin is a Record: set_source_control(false) succeeds
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core intent 2>&1 | tail -20`. Expected: cannot find type `IntentOrigin`.

- [ ] **Step 3: The types, the migration and the readers** as under Interfaces and Files. Every listed place that read `intent.origin` as feedback reads `feedback_origin()`; nothing else about it changes. `PROTOCOL` goes from `main`'s number to that number plus one (5 to 6 at `04429fa`; see Numbers for the rebase).

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(core): an intent's origin is a feedback submission or a plugin record`.

---

### Task 3: The daemon makes an intent from a ticket

**Files:**
- Create: `crates/server/src/repo_identity.rs`, `crates/server/src/record_intent.rs`
- Modify: `crates/server/src/store.rs` (`get_item`), `crates/server/src/plugins/manager.rs` (`Ticket`, `ticket`, two errors), `crates/server/src/api.rs` (the route and the errors' mapping), `crates/server/src/lib.rs`, `crates/core/src/intent.rs` (`RecordIntentRequest`), `crates/client/src/api.rs` (`create_intent_from_record`), `docs/plugins.md` (the API table)
- Test: `crates/server/src/repo_identity.rs` and `crates/server/src/record_intent.rs` (unit tests), `crates/server/tests/plugin_e2e.rs` (it gains `mod common;` for `common::init_repo` and `common::git`), `crates/server/tests/api.rs` (`intent_routes_require_a_token` lists the route), the client's tests

**Interfaces:**
- Consumes: Task 2's `RecordRef`, `IntentOrigin::Record`, `CreateExtras::origin`; `git::origin_url`; `IntentService::create_with`; `polish::MAX_SEED_BYTES`; the manifest's `ResourceDecl::{shape, role_field}` and `smithagents_plugin_protocol::vocabulary::{Role, Shape}` (`Shape::Ticket`, `Role::{Reference, Body, Repository}`).
- Produces:
  ```rust
  // core::intent
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct RecordIntentRequest {
      pub record: RecordRef,
      /// Used when no source repository is the record's own.
      #[serde(default)]
      pub repo_id: Option<RepoId>,
  }

  // server::store
  pub async fn get_item(&self, id: &str, resource: &str, item_id: &str)
      -> Result<Option<ResourceItem>, StoreError>;

  // server::plugins
  /// What a ticket gives an intent, read by its fields' roles; a role field whose value is
  /// not a non-empty string is None.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Ticket { pub title: String, pub reference: Option<String>, pub body: Option<String>,
                      pub url: Option<String>, pub repository: Option<String> }
  impl PluginManager {
      /// UnknownPlugin, UnknownResource, NotATicket (its shape is not `ticket`), UnknownRecord.
      pub async fn ticket(&self, id: &str, resource: &str, item: &str) -> Result<Ticket, ManagerError>;
  }
  ManagerError::NotATicket      // 409 not_a_ticket
  ManagerError::UnknownRecord   // 404 record_not_found

  // server::repo_identity
  /// Decision 4; None for a local path, `file:` or fewer than two path parts.
  pub fn remote_identity(url: &str) -> Option<String>;
  /// The oldest repository with source control whose `origin` names `identity`. A repository
  /// whose remote cannot be read is skipped (a debug log naming its id only).
  pub async fn source_repo_for(store: &Store, identity: &str) -> Result<Option<Repo>, StoreError>;

  // server::record_intent
  /// The seed under Global Constraints, at most MAX_SEED_BYTES: the body is cut first, on a
  /// character boundary.
  pub fn ticket_seed(ticket: &Ticket) -> String;

  // client
  pub async fn create_intent_from_record(&self, req: &RecordIntentRequest) -> Result<Intent, ClientError>;
  ```
- Route `POST /v1/intents/from-record`, body `RecordIntentRequest`, answer `201` and the `Intent`: the ticket (`ticket`), its repository (Decision 3; neither → `IntentError::Invalid` with the message under Global Constraints), then `create_with(CreateIntentRequest { repo_id: Some(repo), kind: None, seed: SeedInput::Text(ticket_seed(..)) }, CreateExtras { origin: Some(IntentOrigin::Record(record)), ..Default::default() })`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/repo_identity.rs
  #[test]
  fn a_remote_names_its_repository_the_way_records_do() {
      for (url, id) in [
          ("https://github.com/Octo/Alpha.git", "github.com/octo/alpha"),
          ("https://user:not-a-real-token@github.com/octo/alpha", "github.com/octo/alpha"),
          ("git@github.com:octo/alpha.git", "github.com/octo/alpha"),
          ("ssh://git@github.com:22/octo/alpha.git", "github.com/octo/alpha"),
          ("http://gitlab.example.com/group/sub/name/", "gitlab.example.com/group/sub/name"),
          ("git://example.com/octo/alpha", "example.com/octo/alpha"),
      ] {
          assert_eq!(remote_identity(url).as_deref(), Some(id), "{url}");
      }
      for url in ["/path/to/alpha", "file:///path/to/alpha", "../alpha", "https://github.com/alpha",
                  "https://github.com/", ""] {
          assert_eq!(remote_identity(url), None, "{url}");
      }
  }

  // crates/server/src/record_intent.rs
  #[test]
  fn a_ticket_seed_is_its_reference_title_body_and_address() {
      // the Global Constraints example, exactly; with no reference the first line is the
      // title; with no body and no url, the title line alone
  }

  #[test]
  fn a_long_ticket_is_cut_on_a_character_boundary() {
      // a body of "é" repeated past MAX_SEED_BYTES: the seed is at most MAX_SEED_BYTES, valid
      // UTF-8, still starts with "#1: Widget does not spin" and still ends with the URL
  }

  // crates/server/tests/plugin_e2e.rs (the fixtures synced, as the first GitHub test does)
  #[tokio::test]
  async fn a_ticket_becomes_an_intent_in_its_own_source_repository() {
      // a repository `other` (common::init_repo, no remote) is added with git
      let req = |repo: Option<RepoId>| json!({"record": {"plugin_id": "github", "resource": "issue",
          "id": format!("{REPO_ID}#1")}, "repo_id": repo});
      let (status, intent) = gh.call(Method::POST, "/v1/intents/from-record", Some(req(Some(other.id)))).await;
      assert_eq!(status, StatusCode::CREATED, "{intent}");
      assert_eq!(intent["repo_id"], json!(other.id), "no source repository is the record's own");
      assert_eq!(intent["seed"]["text"], "#1: Widget does not spin\n\nThe widget stops after one turn.\n\nhttps://github.com/octo-org/widgets/issues/1");
      assert_eq!(intent["origin"], json!({"record": {"plugin_id": "github", "resource": "issue", "id": format!("{REPO_ID}#1")}}));
      // a repository `widgets` whose origin is git@github.com:Octo-Org/Widgets.git is added:
      // the same request now makes an intent in `widgets`
      // with no repo_id and no matching repository: 400 invalid
      // a pull request (shape change): 409 not_a_ticket; "github.com/octo-org/widgets#99":
      // 404 record_not_found; plugin "nope": 404 plugin_not_found
  }
  ```

  The client's tests (`crates/client/tests/intents.rs`, against the daemon the crate's tests start): `create_intent_from_record` for a plugin the daemon does not have answers `ClientError::Api { status: 404, code: "plugin_not_found", .. }`, which shows the route and its body; `plugin_e2e.rs` makes a real one.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib repo_identity 2>&1 | tail -20`. Expected: unresolved module `repo_identity`.

- [ ] **Step 3: The store read, the manager's ticket, the identity and the seed** as under Interfaces. `remote_identity` takes what `git::origin_url` gives (already without user and password) and also anything else a test passes: it strips a user, a password and a port itself.

- [ ] **Step 4: The route, its errors, the client and the guide's API table** (`POST /v1/intents/from-record`, with its codes).

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): an intent from a ticket record`.

---

### Task 4: "Create an intent from this"

The first action of the record's detail: this task makes `record_actions_vm.rs` and the actions row (planned for Task 1, which the first plan made otherwise), and the first tool command that changes something.

**Files:**
- Create: `crates/app/src/record_actions_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod record_actions_vm`), `crates/app/src/views/record_pane.rs` (the actions row under the fields and `Other fields`; the button; the command; opening the intent; its notification), `crates/app/src/link/tools.rs` (`ToolCommands::record_intent` and the link's; the trait's and the module's doc: its commands no longer only read), `crates/app/tests/common/tools.rs` (`FakeTools` records and answers it), `crates/app/tests/tool_icons.rs` (`PLAN_FILES` gains `record_actions_vm.rs`, so the one-opener and no-image rules hold for it)
- Test: `crates/app/tests/record_actions_vm.rs`, `crates/app/tests/record_pane.rs`

**Interfaces:**
- Consumes: the first plan's `SelectedRecord`, `RecordPanel` and record pane ids; `ShellModel::plugins()` (`resource(plugin, kind)`'s `shape` and `fields`); Task 3's `RecordIntentRequest` and `Client::create_intent_from_record`; `DaemonLink::intent_command`; `intent_vm::{default_repo, intent_error_text}`; `tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS}`; `ShellState::{open_intent, last_repo_id, command_timeout, tool_commands}`; `views::answered`.
- Produces:
  ```rust
  // smithagents_app::record_actions_vm
  pub const CREATE_INTENT_LABEL: &str = "Create an intent from this";
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum HostAction { CreateIntent }   // for shape "ticket"
  /// The host actions that apply to `item`, in the order the pane draws them. Opening the
  /// record's address is not one: it is the detail's `URL` link.
  pub fn host_actions(item: &ResourceItem, shape: Option<&str>, fields: &[FieldInfo]) -> Vec<HostAction>;
  /// "record-create-intent" (Task 6: "record-start-agent").
  pub fn host_action_id(action: &HostAction) -> ElementId;

  // smithagents_app::views::record_pane
  pub const RECORD_ACTIONS_ID: &str = "record-actions";
  /// The text of the pane's notification (a `Label`), as the agents pane's `NOTICE_ID`.
  pub const RECORD_NOTICE_ID: &str = "record-notice";

  // smithagents_app::link::tools
  pub trait ToolCommands { /* … */
      /// The link upserts the answer into the model, as for every intent command
      /// (`DaemonLink::intent_command`).
      fn record_intent(&self, request: RecordIntentRequest) -> IntentAnswer;
  }
  // FakeTools: ToolCall::RecordIntent(RecordIntentRequest); answer_intent(Result<Intent, LinkError>),
  // which answers the oldest waiting, as answer_items does
  ```
- The actions row is drawn under the fields and `Other fields` only when `host_actions` gives something. Pressing sends `RecordIntentRequest { record: RecordRef { plugin_id, resource, id: item.id }, repo_id: default_repo(model.repos(), state.last_repo_id()) }` from the `SelectedRecord` and waits at most the command timeout, the button disabled (and loading, as New agent's) meanwhile. An answer opens the Intents pane on its detail (`ShellState::open_intent`); a refusal or no answer is a notification (Global Constraints), pushed as the agents pane pushes one (`views/agents/mod.rs:777`), its text through `shown_text(.., MAX_SHOWN_MESSAGE_CHARS)`.
- `ToolCommands`' doc (`link/tools.rs:28-32`) no longer says the commands only read: the reads tell the model nothing, and a command that changes something says how the model learns of it. The module's doc (`:1-4`) names the new command.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/record_actions_vm.rs (fields_of(kind) over github_status(), as tests/detail_vm.rs)
  #[test]
  fn a_ticket_offers_an_intent() {
      let url = "https://github.com/octo/alpha/issues/7";
      // with or without its address: opening it is the detail's link, not an action
      assert_eq!(host_actions(&with_url(issue7(), url), Some("ticket"), &issue_fields()),
                 [HostAction::CreateIntent]);
      assert_eq!(host_actions(&issue7(), Some("ticket"), &issue_fields()), [HostAction::CreateIntent]);
      assert!(!host_actions(&pull7(), Some("change"), &pull_fields()).contains(&HostAction::CreateIntent));
      assert_eq!(host_actions(&issue7(), None, &issue_fields()), [], "a shape the daemon does not know");
  }

  // crates/app/tests/record_pane.rs (a model with one repository `alpha`)
  #[gpui_kit::test]
  fn a_ticket_becomes_an_intent_and_its_detail_opens(cx: &mut TestAppContext) {
      // #7 selected; RECORD_ACTIONS_ID holds one button, "Create an intent from this"; pressed:
      assert_eq!(tools.calls.borrow().last(), Some(&ToolCall::RecordIntent(RecordIntentRequest {
          record: RecordRef { plugin_id: "github".into(), resource: "issue".into(),
                              id: "github.com/octo/alpha#7".into() },
          repo_id: Some(alpha.id) })));
      // the button is disabled until the answer; answered Ok(intent) (the test dispatches
      // IntentUpserted, as the link would): the right dock shows Intents on its detail
      // (views::intents::DETAIL_TITLE_ID present)
      // a refusal FakeTools::api_error(409, "not_a_ticket", "only a ticket's record can become an intent"):
      // a notification "Could not create the intent" (RECORD_NOTICE_ID), and the detail stays
      // a repository's record (shape "repository"): no RECORD_ACTIONS_ID
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test record_actions_vm ticket 2>&1 | tail -20`. Expected: unresolved import `smithagents_app::record_actions_vm`.

- [ ] **Step 3: The view model, the command, the actions row and the button** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean (the source scan among it: `record_actions_vm.rs` opens nothing).

- [ ] **Step 5: Commit** — `feat(app): create an intent from a ticket`.

---

### Task 5: The daemon starts an agent from a local branch

**Files:**
- Modify: `crates/core/src/agent.rs` (`RepoMatch`), `crates/server/src/service.rs` (`create_agent_from_branch`, two errors), `crates/server/src/api.rs` (`CreateAgentBody::base`, `GET /v1/repos/match`), `crates/client/src/api.rs` (`create_agent_from_branch`, `repo_match`)
- Test: `crates/server/tests/api.rs`, the client's tests

**Interfaces:**
- Consumes: Task 3's `source_repo_for`; `git::{is_valid_branch_name, branch_exists}`; `AgentService::create_agent_with` and `CreateAgentOptions::base` (both built: `service.rs:141-149, 545`; a base on a plain repository is already `NeedsSourceControl`).
- Produces:
  ```rust
  // core::agent
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct RepoMatch {
      /// The source repository whose `origin` names the identity (Decision 4).
      pub repo_id: Option<RepoId>,
      /// It has `refs/heads/<branch>`, a valid branch name.
      pub branch_exists: bool,
  }

  // server::service
  ServiceError::InvalidBranch    // 400 invalid_branch
  ServiceError::BranchNotFound   // 409 branch_not_found
  impl AgentService {
      /// An idle agent on a new branch cut from the local `refs/heads/<base>`, made by
      /// `create_agent_with` as every agent is (so on the program a new agent gets); nothing is
      /// fetched. RepoNotFound, NeedsSourceControl (a plain folder), InvalidBranch, BranchNotFound.
      pub async fn create_agent_from_branch(&self, repo_id: RepoId, base: &str) -> Result<Agent, ServiceError>;
  }

  // client
  pub async fn create_agent_from_branch(&self, repo_id: RepoId, base: &str) -> Result<Agent, ClientError>;
  pub async fn repo_match(&self, repository: &str, branch: &str) -> Result<RepoMatch, ClientError>;
  ```
- Routes: `POST /v1/agents` body `{ "repo_id", "base"? }` (with `base`: `create_agent_from_branch`; without: as today); `GET /v1/repos/match?repository=<identity>&branch=<name>` answering `RepoMatch` (`repository` and `branch` both required, else `400 bad_request`; over 4096 or 1024 bytes, `400 bad_request`). `intent_routes_require_a_token` lists the match route.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/api.rs
  #[tokio::test]
  async fn a_repository_is_matched_by_its_origin_and_a_local_branch() {
      // fx.repo_dir() with `git remote add origin git@github.com:Octo-Org/Widgets.git` and
      // `git branch feat/x`; added with git
      let m = |q: &str| fx.call(Method::GET, &format!("/v1/repos/match?{q}"), None);
      assert_eq!(m("repository=github.com/octo-org/widgets&branch=feat/x").await,
                 (StatusCode::OK, json!({"repo_id": repo.id, "branch_exists": true})));
      assert_eq!(m("repository=github.com/octo-org/widgets&branch=gone").await.1["branch_exists"], false);
      assert_eq!(m("repository=github.com/octo-org/widgets&branch=..bad").await.1["branch_exists"], false);
      assert_eq!(m("repository=github.com/octo/other&branch=feat/x").await.1,
                 json!({"repo_id": null, "branch_exists": false}));
      // a plain folder with the same origin is not a source repository: still repo.id only
      assert_eq!(m("repository=github.com/octo-org/widgets").await.0, StatusCode::BAD_REQUEST);
  }

  #[tokio::test]
  async fn an_agent_starts_on_a_new_branch_cut_from_a_local_one() {
      // the repository above; feat/x has one commit of its own
      let (status, agent) = fx.call(Method::POST, "/v1/agents",
          Some(json!({"repo_id": repo.id, "base": "feat/x"}))).await;
      assert_eq!(status, StatusCode::OK, "{agent}");
      let branch = agent["branch"].as_str().unwrap();
      assert!(branch.starts_with("agent/") && branch != "feat/x");
      // `git rev-parse <branch>` equals `git rev-parse feat/x`, and feat/x did not move
      assert!(fx.harness.requests().is_empty(), "no turn ran");
      // base "gone": 409 branch_not_found; base "..bad": 400 invalid_branch; a plain repository:
      // 409 needs_source_control. The origin points at no reachable host, and nothing failed:
      // nothing was fetched
  }
  ```

  The client's tests (against the daemon the crate's tests start, its agent program the fake `claude` script): `repo_match` for an identity no repository names answers `RepoMatch { repo_id: None, branch_exists: false }`; `create_agent_from_branch` on a repository the test adds with git, from a branch it made with `git branch`, answers an agent on another branch.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test api matched_by_its_origin 2>&1 | tail -20`. Expected: 404 for `/v1/repos/match`.

- [ ] **Step 3: The service, the routes and the client** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(server): an agent from a repository's local branch`.

---

### Task 6: "Start an agent from this branch", and the guide

**Files:**
- Modify: `crates/app/src/record_actions_vm.rs` (`HostAction::StartAgent`), `crates/app/src/views/record_pane.rs` (the match on showing a record; the button; creating; opening the chat), `crates/app/src/link/tools.rs` (`repo_match`, `create_agent_from_branch` and the link's), `crates/app/tests/common/tools.rs` (`FakeTools`), `docs/plugins.md`
- Test: `crates/app/tests/record_actions_vm.rs`, `crates/app/tests/record_pane.rs`

**Interfaces:**
- Consumes: Task 4's `record_actions_vm`, actions row and notification; Task 5's `RepoMatch` and client methods; `view_models::command_error_text`; `ShellState::set_status` (with `StatusMessage::info`); `Action::OpenTab`; `ShellModel::agents()`.
- Produces:
  ```rust
  // record_actions_vm
  pub const START_AGENT_LABEL: &str = "Start an agent from this branch";
  pub enum HostAction { CreateIntent,
                        /// From the fields with the roles `repository` and `branch`, both non-empty
                        /// strings within the match route's bounds (4096 and 1024 bytes).
                        StartAgent { repository: String, branch: String } }   // last

  // link::tools
  pub trait ToolCommands { /* … */
      /// Reads only.
      fn repo_match(&self, repository: &str, branch: &str) -> LocalBoxFuture<'static, Result<RepoMatch, LinkError>>;
      /// The model learns of the agent from its `agent_created` event, as for New agent.
      fn create_agent_from_branch(&self, repo_id: RepoId, base: &str) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
  }
  // FakeTools: ToolCall::RepoMatch { repository, branch }, ToolCall::AgentFromBranch { repo_id, base };
  // answer_match(Result<RepoMatch, LinkError>), answer_agent(Result<Agent, LinkError>)
  ```
- When the pane shows a record whose actions hold `StartAgent`, it asks `repo_match` once for that record (by plugin, resource and id; again only when a newer copy changes the repository or the branch); the button is drawn only after an answer with a `repo_id` and `branch_exists`. Pressing creates the agent (the button disabled meanwhile); an answer sets the status `Agent <name> created` and, as soon as the model has the agent (its event may come before or after the answer), dispatches `Action::OpenTab(agent.id)`; a refusal or no answer is a notification (Global Constraints).
- `docs/plugins.md`: a section "Host actions" under "In the app" (what each does and when it is offered: opening the record's address is the detail's link of **What opens**; the seed, the repository rule and the record origin `{"record": …}`; that starting an agent sends it nothing and the agent runs on the program a new agent gets), the API table's `GET /v1/repos/match` and `POST /v1/agents`'s `base`, and "Not built yet" without the host's own actions on records of a shape (links to agents and intents stay there).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/record_actions_vm.rs
  #[test]
  fn a_record_with_a_repository_and_a_branch_offers_an_agent() {
      let start = HostAction::StartAgent { repository: "github.com/octo/alpha".into(), branch: "feat/x".into() };
      assert_eq!(host_actions(&branch_item("github.com/octo/alpha", "feat/x"), Some("branch"), &branch_fields()), [start.clone()]);
      assert_eq!(host_actions(&pull_on("feat/x"), Some("change"), &pull_fields()), [start]);
      assert_eq!(host_actions(&branch_item("github.com/octo/alpha", ""), Some("branch"), &branch_fields()), []);
      assert_eq!(host_actions(&branch_item("github.com/octo/alpha", &"b".repeat(1025)), Some("branch"), &branch_fields()), []);
      assert_eq!(host_actions(&issue7(), Some("ticket"), &issue_fields()), [HostAction::CreateIntent]);
  }

  // crates/app/tests/record_pane.rs
  #[gpui_kit::test]
  fn a_branch_record_offers_an_agent_only_where_the_branch_is_local(cx: &mut TestAppContext) {
      // github:repos, alpha expanded, its branch feat/x clicked: one RepoMatch call
      // ("github.com/octo/alpha", "feat/x") and no button yet
      // answered { repo_id: Some(r), branch_exists: true }: "Start an agent from this branch"
      // the same record with { repo_id: None, .. }, with { branch_exists: false }, or a failure: no button
      // an issue's detail asks no match
  }

  #[gpui_kit::test]
  fn starting_an_agent_creates_it_on_the_branch_and_opens_its_chat(cx: &mut TestAppContext) {
      // ShellOptions::connection_info is common::ui::fake_connection(), as agents_pane.rs opens a chat
      // pressed: ToolCall::AgentFromBranch { repo_id: r, base: "feat/x" }; disabled until answered
      // answered Ok(Mercury): the status reads "Agent Mercury created"; the test dispatches
      // AgentCreated(Mercury): its chat tab opens (the model's tabs hold it, active) and it is selected
      // a refusal (409 branch_not_found): a notification "Could not create the agent"
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test record_actions_vm agent 2>&1 | tail -20`. Expected: no variant `StartAgent`.

- [ ] **Step 3: The action, the commands, the button and the guide** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): start an agent from a record's branch`.

---

### Task 7: Sorting and rows by the keyboard

The first plan's whole-branch review (finding 6) found that sorting a table needs the pointer: the kit's sort control is a `div` with a click listener and no focus (`gpui-component` 0.11 `table/state.rs`, `render_sort_icon`), and column selection is off (`views/tool_view.rs:117`). And each visible row's disclosure is a tab stop (`views/tool_table.rs:601-638`), about thirty stops to cross a tall pane. The guide says so today (`docs/plugins.md:647-649`). This task gives both a keyboard way, through the paths the pointer takes.

It touches the first plan's files only: `crates/app/src/views/filter_bar.rs`, `crates/app/src/views/tool_table.rs`, `crates/app/src/views/tool_view.rs` and the table's view model `crates/app/src/table_vm.rs` (the filter bar's own `filters_vm.rs` is not changed), with their tests and the guide.

**Files:**
- Modify: `crates/app/src/table_vm.rs` (the Sort menu's entries and the button's name), `crates/app/src/views/filter_bar.rs` (the `Sort` button and its menu at the end of the bar; the bar is drawn when a column is sortable), `crates/app/src/views/tool_table.rs` (one sort path for a header click and the menu; the disclosures leave the tab order; Right and Left on a drawn row; a selected child row whose parent collapses), `crates/app/src/views/tool_view.rs` (the keys on the table), `docs/plugins.md` (the sentence on sorting)
- Test: `crates/app/tests/table_vm.rs`, `crates/app/tests/filter_bar.rs`, `crates/app/tests/tool_table.rs`

**Interfaces:**
- Consumes: `table_vm::{columns, ColumnVm, RowRef, TableModel::{query, expanded, toggle, sort_by, reset_sort}}`; `ToolTable`'s `perform_sort` (`tool_table.rs:834-855`, where a header click ends: the kit's own `TableState::perform_sort`, private, steps its record of each column's sort and calls it), `refresh_columns` (`:787`, which reads every column's sort from `column()` again, keeping widths), `toggle` (`:431`, the disclosure's), `changed_model` and `follow_rows` (`:442`, `:762`, where the table puts its selection back after its rows change, marking that as its own with `following`); the kit's `TableState::{selected_row, set_selected_row, scroll_to_row}` (`set_selected_row` emits `TableEvent::SelectRow`, which the tool view turns into the shell's selected record); `gpui_kit::base::actions::{SelectNextColumn, SelectPrevColumn}`, which the kit's table binds to `right` and `left` in its `DataTable` key context, and which do nothing while column selection is off; the kit's `Button::tab_stop`; the filter menus' `dropdown_menu`, `entry_item` and their bounds (`filter_bar.rs:672-731`: `scrollable`, `MENU_WIDTH`, one line per entry, cut).
- Produces:
  ```rust
  // smithagents_app::table_vm
  pub const SORT_LABEL: &str = "Sort";
  /// The most sortable columns the Sort menu lists: a view has at most 16 columns
  /// (`plugin-protocol/src/views.rs:18`), and the app does not count on it.
  pub const MAX_SORT_COLUMNS: usize = 16;
  /// What a Sort menu entry, or a click on a header, sets.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SortChoice {
      /// By the sortable column at `col` of the view's columns; `dir` is "desc" or "asc".
      Column { col: usize, dir: &'static str },
      /// The view's own sort.
      ViewSort,
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct SortEntryVm { pub choice: SortChoice, pub text: String, pub checked: bool }
  /// For each sortable column of `columns`, in the view's order (the first MAX_SORT_COLUMNS),
  /// "<label>, descending" then "<label>, ascending"; then "The view's own sort (<label>,
  /// descending)" (or "ascending"), the view's sort said as `sort_name` says one. Exactly one is
  /// checked, the current one: the last while `sort` is `view_sort`, else the first that is
  /// `sort`. No sortable column: no entry at all.
  pub fn sort_entries(columns: &[ColumnVm], sort: &SortInfo, view_sort: &SortInfo,
                      fields: &[FieldInfo]) -> Vec<SortEntryVm>;
  /// The Sort button's tooltip and accessible name: "Sort: <label>, descending" (or
  /// "ascending"), then " (the view's own sort)" while `sort` is `view_sort`; <label> is the
  /// key's label as `columns` reads it.
  pub fn sort_name(sort: &SortInfo, view_sort: &SortInfo, fields: &[FieldInfo]) -> String;

  // smithagents_app::views::filter_bar
  /// Not `filter-…`, which names a chip.
  pub const SORT_BUTTON_ID: &str = "filters-sort";
  /// The `ix`th entry of the open Sort menu.
  pub fn sort_item_id(ix: usize) -> ElementId;   // ("filters-sort-item", ix)

  // smithagents_app::views::tool_table
  /// What Right or Left on the selected row does.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub(crate) enum KeyMove {
      Nothing,
      /// The row expanded or collapsed; the selection stays.
      Toggled,
      /// The selection moves to this drawn row.
      Select(usize),
  }
  impl ToolTable {
      pub(crate) fn columns(&self) -> &[ColumnVm];
      /// The sort the table lists in now.
      pub(crate) fn query_sort(&self) -> &SortInfo;
      /// Sets `choice`: what `perform_sort` does today (`sort_by` or `reset_sort`, the read
      /// from the first page), then `refresh_columns`, since only the kit's own header click
      /// updates the kit's record of each column's sort. `perform_sort` maps the kit's
      /// `ColumnSort` to a `SortChoice` and calls this; so does the Sort menu.
      pub(crate) fn sort_to(&mut self, choice: SortChoice, window: &mut Window,
                            cx: &mut Context<TableState<Self>>);
      /// Right on drawn row `row` (the tree's Right).
      pub(crate) fn right(&mut self, row: usize, cx: &mut Context<TableState<Self>>) -> KeyMove;
      /// Left on drawn row `row` (the tree's Left).
      pub(crate) fn left(&mut self, row: usize, cx: &mut Context<TableState<Self>>) -> KeyMove;
  }
  ```
- **The button.** `Sort` sits at the end of the filter bar's line, after the chips and `Reset filters` (`filter_bar.rs:950-960`), `flex_none`, so the bar stays one line. It is drawn while `sort_entries` gives an entry: a view with no sortable column has no `Sort` button, and its bar is as today. The bar is drawn when there is a chip, `Reset filters` or that button (today it draws nothing without the first two, `filter_bar.rs:884`). It opens its menu as a chip of values does (`dropdown_menu`), so it is used from the keyboard as the filter menus are: Enter or Space opens it, the arrows move, Enter chooses, Escape closes it and changes nothing, and the focus comes back to the button. The menu is bounded as the filter menus are: it scrolls, it is at most `MENU_WIDTH` wide, each entry is one line cut with an ellipsis, a label is at most 128 characters (`columns`' rule), and it holds at most `2 × MAX_SORT_COLUMNS + 1` entries. Choosing an entry sets that sort at once through `sort_to`, the path a header click ends in; there is no stepping through a cycle (the kit's menu closes after each choice). The table starts over from its first page, as after a header click. Its texts are under Global Constraints.
- **The row keys** follow a tree. The frame around the table (`TOOL_TABLE_ID`, `tool_view.rs:383`) takes `SelectNextColumn` (Right) and `SelectPrevColumn` (Left) before the kit's table does (a capture listener, since the kit's own listener is on the table inside the frame), hands the kit's selected row to `right` or `left`, and carries out a `KeyMove::Select(row)` with `set_selected_row` and `scroll_to_row`, as the person's own selection (not marked `following`), so the detail shows that row's record, as after Down. With no row selected, the keys do nothing. On the selected row:
  - Right on a collapsed record row of a view with `children` expands it (`Toggled`; the selection stays). Right on an expanded record row moves the selection to its first child row (`Select`); when what is drawn under it is a children note (`Loading…`, `None.`, a failure), it does nothing. Right on a row without children (a record row of a view without `children`, a child row, a children note) does nothing.
  - Left on an expanded record row collapses it (`Toggled`). Left on a child row or a children note moves the selection to its parent's row (`Select`). Left on a collapsed record row, which is a top-level row, does nothing.
  - Up and Down are unchanged. Nothing a key does reads the daemon but an expansion, which reads as a disclosure's click does.
  - The 20-row limit holds as it is: Right expands through the disclosure's own `toggle`, so expanding a 21st row collapses the one expanded longest ago (`MAX_EXPANDED`), and a selection on another record row stays on its record (`the_twenty_first_expansion_collapsing_a_row_above_the_selection_keeps_it`).
  - When a collapse removes the selected child row (or children note) — the 20-row limit collapsing the row expanded longest ago, or a click on that parent's disclosure — the selection moves to that parent's row, as the person's own selection, so the detail shows the parent. Today it is cleared (`follow_rows`, `tool_table.rs:782`). A child row a refresh no longer lists, under a parent still expanded, is cleared as today.
- **The disclosures leave the tab order** (`Button::tab_stop(false)`), and keep their click (which still does not select the row), their `Expand <title>` and `Collapse <title>` names and `aria_expanded`. The table is then one tab stop: the kit's table holds one focus handle, and its header's sort icons have none.
- **The guide** (`docs/plugins.md:647-649`): the sentence "In this version sorting needs the pointer, and each visible row's disclosure is a tab stop of its own." becomes what is then true: the `Sort` menu at the end of the filter bar sets a sort at once, two entries per sortable column (descending, ascending) and one for the view's own sort, the current one checked, its button's name saying the sort; the table is one tab stop; on its selected row Right expands a row with children and then moves into its first child, Left collapses a row and moves from a child to its parent, as in a tree; and a collapse that removes the selected child moves the selection to its parent.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/table_vm.rs
  #[test]
  fn the_sort_menu_lists_each_way_of_each_sortable_column_and_the_views_own() {
      // the issues view's columns: title, comments and updated_at are sortable (cols 1, 5, 6)
      let view_sort = SortInfo { by: "updated_at".into(), dir: "desc".into() };
      let entries = |sort: &SortInfo| sort_entries(&cols, sort, &view_sort, &fields).into_iter()
          .map(|e| (e.choice, e.text, e.checked)).collect::<Vec<_>>();
      use SortChoice::{Column, ViewSort};
      assert_eq!(entries(&view_sort), [
          (Column { col: 1, dir: "desc" }, "Title, descending".into(), false),
          (Column { col: 1, dir: "asc" }, "Title, ascending".into(), false),
          (Column { col: 5, dir: "desc" }, "Comments, descending".into(), false),
          (Column { col: 5, dir: "asc" }, "Comments, ascending".into(), false),
          (Column { col: 6, dir: "desc" }, "Updated, descending".into(), false),
          (Column { col: 6, dir: "asc" }, "Updated, ascending".into(), false),
          (ViewSort, "The view's own sort (Updated, descending)".into(), true),
      ]);
      let by_comments = SortInfo { by: "comments".into(), dir: "asc".into() };
      let checked: Vec<_> = entries(&by_comments).into_iter().filter(|e| e.2).map(|e| e.0).collect();
      assert_eq!(checked, [Column { col: 5, dir: "asc" }], "exactly one, the current one");
      assert_eq!(sort_name(&view_sort, &view_sort, &fields), "Sort: Updated, descending (the view's own sort)");
      assert_eq!(sort_name(&by_comments, &view_sort, &fields), "Sort: Comments, ascending");
      // no sortable column: no entry at all; twenty sortable columns: the first 16, twice
      // each, then the view's own (33 entries)
      // a sortable field whose label is 300 characters with a zero-width space in it: its
      // entries and the name hold it cut to 128 characters, the space plain (columns' own rule)
  }

  // crates/app/tests/filter_bar.rs
  #[gpui_kit::test]
  fn the_sort_menu_sets_a_sort_from_the_keyboard_through_the_headers_path(cx: &mut TestAppContext) {
      // github:issues, its first page answered; by the keyboard alone:
      // Tab reaches SORT_BUTTON_ID after the chips; its name is
      // "Sort: Updated, descending (the view's own sort)"
      // Enter opens the menu: the seven entries above, the last checked
      // Down four times (to "Comments, ascending"), Enter: the daemon is asked for the first
      // page sorted that way, at once
      assert_eq!(last_items(tools), PluginItemsParams { sort: Some("comments:asc".into()),
                                                        ..first_page(Some(json!({"status": ["open"]}))) });
      // the menu is closed, the focus is on Sort, its name "Sort: Comments, ascending"
      // a click on the Comments header ("icon-sort", 5) now asks the view's own sort, as after
      // a header click to ascending: the kit's headers took the menu's sort
      // the menu again, its last entry: the view's own sort's first page, "(the view's own sort)"
      // Space, then Escape: the menu closes and nothing more is asked
  }

  #[gpui_kit::test]
  fn a_view_without_filters_draws_only_its_sort(cx: &mut TestAppContext) {
      // replaces a_view_without_filters_draws_no_bar: github:repos with no filters draws the
      // bar with SORT_BUTTON_ID alone (Title and Stars are sortable), no RESET_FILTERS_ID;
      // with no sortable column either, no SORT_BUTTON_ID and no FILTER_BAR_ID
  }

  // crates/app/tests/tool_table.rs
  #[gpui_kit::test]
  fn right_and_left_move_through_the_rows_as_in_a_tree(cx: &mut TestAppContext) {
      // replaces a_rows_disclosure_works_from_the_keyboard (a disclosure is no tab stop now):
      // github:repos with alpha and beta; Tab to the table, Down selects alpha
      // Right: alpha's branches are asked (parent "github.com/octo/alpha"), disclosure_id(0) is
      // expanded and named "Collapse octo/alpha", the selection is still alpha
      // Right before they are answered (a "Loading…" note under it): nothing
      // answered main and feat/x; Right: the selection is main, the shell's selected record is
      // main (resource "branch"); Right on main: nothing
      // Left on main: the selection is alpha, the detail shows alpha; Left: collapsed, nothing
      // asked; Left again (a collapsed top-level row): nothing
      // github:issues (no children): Right and Left ask nothing and change nothing
      // a click on disclosure_id(1) still expands beta, and does not select it
  }

  #[gpui_kit::test]
  fn a_collapse_that_removes_the_selected_child_selects_its_parent(cx: &mut TestAppContext) {
      // github:repos with 21 repositories; repo00 expanded and its branch main answered, main
      // selected (a click on its cell); twenty more expanded by their disclosures: the 21st
      // collapses repo00, and the selection is repo00's row, the shell's selected record repo00
      // again with main selected: a click on repo00's disclosure collapses it, and repo00 is selected
  }

  #[gpui_kit::test]
  fn tab_crosses_the_table_in_one_stop(cx: &mut TestAppContext) {
      // github:repos with 30 repositories, their disclosures drawn: from SORT_BUTTON_ID one Tab
      // focuses the table and the next leaves it; no disclosure is ever focused
  }
  ```

  `clicking_a_sortable_header_sorts_in_the_daemon`, `a_repositorys_row_expands_to_its_branches`, `the_twenty_first_expansion_collapses_the_oldest_in_the_view`, `the_twenty_first_expansion_collapsing_a_row_above_the_selection_keeps_it`, `chips_menus_and_the_editor_line_work_from_the_keyboard` and `thirty_offered_filters_take_one_line_that_scrolls_in_the_smallest_bottom_pane` keep passing unchanged.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test table_vm sort_menu 2>&1 | tail -20`. Expected: unresolved imports `sort_entries`, `sort_name`, `SortChoice`.

- [ ] **Step 3: The view model, the one sort path, the button and its menu** as under Interfaces. A header click and the menu both reach `sort_to`; no second way to change the sort is written.

- [ ] **Step 4: The row keys, a selected child whose parent collapses, the disclosures out of the tab order, and the guide's sentence** as under Interfaces.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): sort a tool's table and open its rows from the keyboard`.

---

## After the last task

- The whole-branch review reads the diff of both plans against the design's sections 4.2, 4.4, 4.5, 4.6 ("Host actions") and 4.11, D1's carried-over findings, and both plans' Review Focus.
- At the rebase onto `main`, the coordinator confirms the migration's number (`0008`, renamed if another branch took it) and sets `PROTOCOL` to `main`'s number plus one (7 if the secrets part's 6 is on `main` by then).
- Nothing is pushed and no pull request is opened until the owner asks.
