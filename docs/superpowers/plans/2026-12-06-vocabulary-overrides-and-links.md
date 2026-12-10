# Vocabulary Overrides and Links, Plan 1: the Daemon's Side, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-06.** Written against `main` at `0c7962c` (D1 to D5 plan 1 merged; `PROTOCOL` 11). **Built and merged into `main`** (`f0ba6dc`); plan 2, the app's side, was built and merged on 2026-12-09. This is the FIRST of two plans for part D6 of the roadmap, item 6 of the plugin design's "Suggested split into plans" ("Vocabulary overrides and links. The Workspace's overrides; links from records to agents and intents, and the 'open it' host action"). It is the daemon's side: the rules of an override, where each daemon keeps them, every reader of records reading through them, the routes `GET` and `PUT /v1/plugins/{id}/vocabulary`, the links of a stored record to this daemon's agents and intents (`GET /v1/plugins/{id}/resources/{kind}/links`), the client's calls and the guide. It touches no file of `crates/app`.
>
> **Plan 2, the app's side, holds:** (1) "Open agent" and "Open intent" in the record detail (`record_actions_vm.rs` gains `HostAction::OpenAgent` and `HostAction::OpenIntent`, offered when the daemon links the shown record; the links are asked when a record is shown and again on `agent_created`, `agent_updated` and the intent events while it stays shown; "Open agent" opens the agent's chat, "Open intent" the intent's view); (2) an editor of one plugin's overrides on the runtime shown (add a field: key, label, type; give a role to a field that has none; give a category to an enum value that has none; show `not_honoured` and `notes`; the pane names its runtime, "Runtime: build box", design D25 of the Workspace design), where it opens being plan 2's call; (3) the link's three calls, their fakes and the app's log (counts and codes); (4) the guide's "In the app" part; (5) after its own `PUT`, the app reads the plugin's status again (`GET /v1/plugins/{id}`), since `plugin_updated` carries no fields (Decision 16), and how it learns of a `PUT` another client made is plan 2's call (plan 1 changes no wire for it). It meets D5 plan 2 (`feat/monitors-in-the-app`) in `crates/app/src/views/record_pane*`, `crates/app/src/shell_state`, `crates/app/src/link` and `crates/app/src/views/tool_view.rs`. Neither plan builds: an agent's own views listing its records, links between two plugins' records, or writing one set of overrides to every runtime of a Workspace at once (Decisions 1 and 14).

**Goal:** Each daemon keeps, per plugin, a person's overrides of that plugin's vocabulary (a field the manifest does not declare, a role for a field that has none, a category for an enum value that has none), reads every stored record of the plugin through them without listing anything from the service again, and answers which of its open agents and which intents a stored record links to.

**Architecture:** The rules live beside the manifest's in `smithagents-plugin-protocol` (`overrides.rs`): `Manifest::with_overrides` makes the effective manifest and lists what it skipped (lenient: at a start), `Manifest::check_overrides` refuses at the first entry that does not fit (strict: on `PUT`), and both come from one walk over the entries. The daemon stores a plugin's overrides as JSON in a new state table (`0018_plugin_vocabulary.sql`), loads them before it brings the stored values in line at a start, and holds the effective manifest beside the plugin's own in `Managed`: every reader of stored records (the status and catalog, a page's store, a sweep, listings, a field's values, a ticket, the monitors' inputs and `GET /v1/records`) reads the effective one; what asks the plugin something (the item check, commands, actions, settings, sign-in) keeps the plugin's own. `resource_sync.schema` keeps the plugin's own fingerprint byte for byte and, after a newline, what the overrides add to the index, so a start tells a plugin's change (rebuild the values, list again) from an override's (rebuild the values, keep the listing). A link is a read made on request: `record_links::links` matches the stored record's `worktree`, `repository` and `branch` role values (as the effective declaration gives them) against this daemon's open agents, and finds the intents made from the record.

**Tech Stack:** Rust stable, edition 2021; serde, serde_json, schemars (core's `schema` feature), sqlx/SQLite, axum, tokio, futures, thiserror, tracing; `tools/contractgen` for the generated wire files. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`: 4.5 "The shared vocabulary" (roles, shapes, categories, "Links to the product's own objects", "Workspace overrides"), 4.6's host actions (the row "A record linked to an agent or intent | Open it"), the routes table (`GET`, `PUT /v1/plugins/{id}/vocabulary`: "The Workspace's overrides of section 4.5."), 7 (item 6), 8 "Left to the builder" and 9 "Calls the designer made". Read with it: `docs/superpowers/specs/2026-11-30-workspace-runtimes-design.md` (section 3's table: plugins, their settings and records are each daemon's; D18, D21, D25, D49; the non-goal "copying plugins or settings from one runtime to another"), `docs/plugins.md` "Typed fields, roles and shapes" (what is built: the fingerprint, the rebuild at a start), and `docs/superpowers/plans/2026-11-28-plugin-typed-data-and-tools.md` (how roles, shapes and the fingerprint were built). Read the "Decisions made while planning" below before any task.

## Global Constraints

- **Words.** A **Workspace** is the app's grouping of runtimes, never a "Space", and never "runs" anywhere; a **runtime** is where a daemon runs and manages its agents. The daemon and the core never name a Workspace at all: `crates/server/tests/vocabulary.rs` reads every line of `crates/server/src` and `crates/core/src` and fails on "workspace" (except "Cargo workspace"); the daemon says "this daemon" (Workspace design D49). A **tool** is an entry on the rail a plugin declares; "Alerts" is a built-in entry of the app, never a tool. A prompt run on records or by an alert is a **prompt-based operation** (D7) and appears nowhere here. The older name "singularity" is never used.
- **Plugins never map onto each other**: each maps onto the host's vocabulary (roles, shapes, categories, tones). An override maps one plugin's field onto that vocabulary; nothing here relates two plugins' records.
- **A plugin is not always a command-line integration.** Overrides and links are features of the contract's records, whatever fulfils the plugin (in-process, WebAssembly, a command): no code here asks how a plugin is bound. **workbrokr, pritty and storybrokr stay outside the backend**: the daemon calls them; their records link like any plugin's (a workbrokr effort's `worktree` role), and nothing of their features moves in.
- **The daemon's log** never holds a record's text, a field's value, a label a person typed, a path or a secret. A log line about overrides or links carries the plugin id, the resource kind, a repository's or agent's id and counts, nothing else; a refusal is logged (if at all) by its code. The daemon's token is never logged and never put in a URL.
- **A migration file is immutable once committed or run.** This plan adds `crates/server/migrations/0018_plugin_vocabulary.sql` and no other (`0015` is B4's, `0016` is reserved for B2, `0017` stays unused).
- **The wire.** `smithagents_core::PROTOCOL` is raised once, in Task 2, to **the number on `main` plus one** (11 at `0c7962c`, so 12), **which the coordinator sets again after the rebase**; its history line names everything this plan adds to the wire. A new wire type is ONE line in `wire_types!` (`tools/contractgen/src/lib.rs`), in name order. A task that changes a wire type or a route runs `cargo run -p contractgen -- generate`, commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) and sees `cargo run -p contractgen -- check` exit 0. Never edit a generated file by hand; never run `node`.
- **Tests run no real program, network or app.** No test runs `claude`, `agy`, `codex`, `gh`, `mise`, `ssh`, `docker` or `agent-browser`, not even `--version`; a daemon a test starts gets every program flag (`--claude-bin`, `--agy-bin`, `--codex-bin` naming files that do not exist, as `crates/client/tests/plugins.rs` does) and the guard variables are kept; stand-ins start with `#!` and have their guard line in their first five lines; nothing captures the screen, lists windows, opens a native dialog or launches the desktop app. `git` runs only on repositories a test makes in its own temporary folder, with made-up remotes that are never fetched from (as `repo_identity`'s and `plugin_e2e`'s tests do). No test opens the real `~/.smithagents`.
- **The repository is public:** no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Made-up values look made up (`octo/alpha`, `example.com`, `/path/to/...` in docs).
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden.
- **The lints.** The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) are kept as warnings and counted; this plan never raises the count (2942 on `main`), and each task's report gives it before and after. Code outside tests has no `.unwrap()` and no `.expect()`; a helper in a `tests/` file never calls them (it returns a `Result` the test unwraps, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module); every public function returning a `Result` has a `# Errors` section; no new function is over about 100 lines (split it into named helpers). `routes()` in `crates/server/src/api/mod.rs` is already over 100 lines: add to it, leave it unsplit.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, run in the foreground with the longest timeout available and judged by `cargo test exit 0` and the three other exits it prints (clippy, fmt, themegen), never by adding up pass counts. If it prints `GATE BUSY` (exit 75), run the very same command again, as often as it says so. Three unclean runs in a row: stop and report BLOCKED. No test `smithagentsd` may be left running. (Decision 136: where the coordinator's dispatch says the builder does not run the full check, the builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates it touched, and the coordinator runs the gate on the commit.)
- **One commit per task**, message in the style of `git log` (`feat(plugins): …`), ending with the co-author trailer your session gives. Never push, never open a pull request, never run `gh`, never merge, never force, never amend, never `git reset --hard`, never a bare `git stash`.

## Review Focus

1. **A change of overrides lists nothing from the service again.** A person who adds a role to a field of a 20,000-issue resource must not make the daemon list 20,000 issues again, and an upgrade to this build must not re-list every typed resource. The plugin's own fingerprint is kept in `schema` byte for byte; an override's change rebuilds the stored values and keeps the cursor, at a `PUT` and at a start that follows a `PUT` whose rebuild did not finish; a `PUT` while a page is on its way waits for the page's store, and the page is indexed by the new overrides; and a `PUT` never records a schema over a plugin's change that a start has not applied yet, so the re-listing that change is owed still comes. Pinned in Task 1 (`the_fingerprint_of_the_typed_issue_is_what_daemons_stored_before`, `a_health_role_indexes_its_field_and_the_schema_says_so`), Task 4 (`a_start_after_an_override_change_rebuilds_the_values_and_keeps_the_listing`, `a_plugin_without_overrides_keeps_its_stored_fingerprint`), Task 6 (`a_put_applies_at_once_and_keeps_every_cursor`, `a_page_fetched_before_a_put_and_stored_after_it_is_indexed_by_the_new_overrides`, `a_put_whose_rebuild_fails_keeps_the_overrides_and_the_next_start_rebuilds_them`, `a_put_under_a_changed_plugin_declaration_leaves_the_schema_to_the_next_start`).
2. **A stranger's value under an added field.** A record's field that an override declares `enum` may hold a number, a list or a megabyte of text: the page is stored, the value reads as "no value" for filters and values, and nothing of it reaches the log. The plugin's own check of its own fields is unchanged. Pinned in Task 5 (`a_value_that_does_not_fit_an_added_field_is_kept_and_reads_as_no_value`) and Task 6 (the log assertions of `a_put_applies_at_once_and_keeps_every_cursor`).
3. **An override taken away under a monitor or a filter.** A monitor whose filter names a field an override added, once that override is removed, resolves as broken (the monitors' existing note: it is not evaluated and says why, and opens no alert); the engine sees this at the resource's next sync, since a `PUT` asks for no sync and publishes no `resource_synced` (Decision 7), so until then an alert stays as it was. A listing that filters on the field is refused at once with the filter's existing sentence. Pinned in Task 6 (`removing_an_override_leaves_a_monitor_on_it_not_evaluated`), through `resolve`, not through the engine.
4. **A plugin's new version meets stored overrides.** The plugin now declares the field an override declared, gives the role itself, drops the resource, or gives the value a category: the start goes on, every entry that still fits is applied, each one that does not is listed in `not_honoured` with a sentence naming its resource and field (or its place), and the person's stored overrides are kept whole so the editor can show and change them. Pinned in Task 1 (`with_overrides_skips_what_does_not_fit_and_keeps_the_rest`) and Task 4 (`a_start_skips_overrides_that_no_longer_fit_and_says_which`, `unreadable_stored_overrides_apply_nothing_and_say_so`).
5. **A link that is not the agent's, or a remote that does not answer.** A closed agent, an agent on the same branch name in another repository, an agent working in place, a worktree named by a prefix or with a different case, and a relative path never link; a repository whose `origin` cannot be read in time is skipped and the answer still comes within `ALL_REMOTES_TIMEOUT`; no record value reaches the log. Pinned in Task 8 (`a_record_links_only_to_the_open_agents_it_names`, `a_repository_whose_remote_does_not_answer_is_skipped_by_the_links`) and Task 9 (`a_pull_request_links_to_the_agent_on_its_branch_and_an_issue_to_its_intent`).

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **Where the overrides live (accepted, decision 169).** The design's "Workspace overrides" predates B3, under which a Workspace is the app's grouping and each runtime's daemon owns its plugins, their settings and their records (Workspace design, section 3's row "Plugins, their settings, records and tools | each daemon", and D18: never merged). So **each daemon keeps its own overrides, per plugin, in its state database** (`plugin_vocabulary`, migration `0018`), read and replaced through the design's route, `GET` and `PUT /v1/plugins/{id}/vocabulary`, which the daemon describes as "this daemon's overrides" and never as a Workspace's. **The app (plan 2) edits the overrides of the runtime shown, one runtime at a time**, as it does a plugin's settings, and copies nothing from one runtime to another (the Workspace design's non-goal "copying plugins or settings from one runtime to another"). This rests on that row, D18, the non-goal and the rule that each daemon owns what it runs (decisions 37, 38 and 71), not on what the app connects to today: B3's D21 connects every active runtime at once. **When two runtimes of a Workspace disagree** (one gives `assignee` to a field, the other does not), each runtime's records read through its own daemon's overrides; a tool view shows one runtime's records at a time and names it (D25: "Runtime: build box"), so a person never sees two sets of overrides on one screen, and a person who switches runtime sees that runtime's. *Cost if wrong:* an owner with two runtimes that follow the same service enters the overrides twice. If the coordinator rules that the app should write a Workspace's overrides to every runtime that has the plugin, that is an app feature over this same route (plan 2 or later); the daemon side does not change.
2. **An override adds; it never replaces (accepted, decision 169; "correct a plugin's wrong role or category" is on the owner's list of later items).** The design says the overrides "can declare a field the manifest does not (key, label, type), give a field a role, and give an enum value a category. They cannot change the type of a field the manifest declares." It forbids only changing a type; this plan reads "give" as "give where the manifest gives none": an override may give a role only to a field whose manifest gives it none (a role word this build does not know counts as one: Decision 3), a category only to a value whose manifest gives it none, and never changes a label, a tone, `sortable`, `filterable`, `to` or `parent`, never removes anything, and never gives a shape (the design lists three kinds and a shape is not among them). *Cost if wrong:* a person cannot correct a plugin's wrong role or category; allowing it later is a change to one walk in `overrides.rs` (no store or wire change), and every override stored under this rule stays valid.
3. **A field whose manifest names a role this build does not know has a role (accepted, decision 169).** The typed fixture's `plain` has the role `mood`: `field_info` shows it with no role, but the plugin said something, and a later build may know the word. An override that gives it a role is refused (`… the manifest gives it a role already`). *Cost if wrong:* such a field cannot take a role until its plugin drops the word.
4. **What an override may declare.** A new field has a key (`FieldDecl::is_valid_key`, not one of `BUILT_IN_FIELDS`), a label (1 to 128 characters, shown text: the manifest's `is_shown_text`) and a type among `text`, `number`, `bool`, `datetime`, `enum`, `tags` and `link`: never `ref`, which needs `to` and the parent rule. It is never sortable, and filterable only when a `status` or `health` role makes it so (as the manifest's rule does: `Manifest::parse` makes a field with either role filterable), which counts toward the 8 filterable fields. The resource keeps at most 64 fields and a field at most 64 enum values. An added enum value's label is the one given, else the value itself; its tone is none.
   - **`health` by override (decision 169, W3 as reopened).** An override may give `health`, as the design says ("give a field a role"), to an added `enum` field or to a manifest `enum` field without a role: the field is filterable, and can be filtered and watched by a monitor in its own resource. Nothing on `main` needs a tone on each value of a `health` field (the manifest's check, `Role::types` and `monitors/watch.rs` read the values by name). But a query by shape (`GET /v1/records`, a shape monitor) maps a `{"health": [...]}` condition to the field's listed values that carry one of those tones (`monitors/watch.rs`, `condition_for`), so a value without a tone matches none. That is **said, not refused**: `GET …/vocabulary` answers, in `notes`, a sentence for each field an override gives `health`, on a resource with a shape (only those are reached by a query by shape), none of whose listed values carries a tone (`resource "issue" field "risk": matches no query by shape: its values carry no tone`), and the guide says so. An added field and an added value never carry a tone; a tone in `ValueOverride` is an owner's later item.
   - **The remaining limit, by name.** An added field is filterable only through a role (the design: "No other role changes how a field is stored"), and a resource holds each role once (`RoleTaken`). So an override makes at most one field filterable per role of `status` and `health` that the resource does not hold already: **one on every `ticket` and `change`** (their shape needs `status`, so only `health` is left), **none where the plugin declares a `health` field as well**, and two on a resource that declares neither (one `status`, one `health`). No shipped plugin declares `health` on a ticket or a change (GitHub's `issue` and `pull_request` have `status` only; workbrokr's `effort` has `status`).
   *Cost if wrong:* a second filterable custom field on a ticket needs the plugin to declare it; a later rule may let an override mark a field filterable within the 8.
5. **An override never refuses a page.** A page is checked against the plugin's own declaration (`ResourceDecl::check_item` on `plugin.manifest`), exactly as today, because the plugin answers for its own manifest and not for a person's reading of its fields. A value that does not fit an added field's type is stored with its item and reads as "no value" (`ResourceDecl::index_values` already leaves such a value out). *Cost if wrong:* none found: refusing would let one person's override stop a listing for everyone.
6. **What `resource_sync.schema` holds.** `stored_schema(declared, effective)` is the plugin's own `ResourceDecl::fingerprint()`, unchanged, when the overrides index nothing more; else that fingerprint, a newline, and the overlay: the fields indexed in the effective declaration that are not indexed in the plugin's own, in the fingerprint's own form and order. `split_schema` cuts at the first newline (a fingerprint never holds one: keys, type names and resource kinds have no newline, and `serde_json` writes none). At a start, `apply_declaration` compares the two parts: a different first part rebuilds the values and lists again, as today; the same first part and a different overlay rebuilds the values and records the new schema with `Store::record_schema`, keeping the cursor and the listing. So no stored schema of an earlier build changes meaning, and a plugin with no overrides stores what it stored before (pinned by a literal, not by calling `fingerprint()` twice). A `PUT` writes the schema under one more condition (Decision 7). *Cost if wrong:* one more rebuild of a resource's values at one start. **A downgrade re-lists:** an older build reads `F\nX` as a changed fingerprint and lists again, once, each resource that carries an overlay (resources without one are untouched).
7. **A `PUT` replaces the whole set and applies at once.** Order: the plugin must exist (`plugin_not_found`), then `Manifest::check_overrides` on the plugin's own manifest (400 `invalid_vocabulary` with the first refusal's sentence: nothing stored, nothing changed). Then **`set_vocabulary` takes the plugin's `config_writes` before it writes the row and holds it until the swap and the publish are done**, so two `PUT`s never interleave (one's row stored and the other's manifest served); `sync_writes` is taken inside it, the order `set_settings` and `repair` use. Under `config_writes`: the row is written (an empty set deletes it); then, under `sync_writes`, each resource of the plugin's own manifest whose stored schema is not `wanted = stored_schema(declared, new)` has its values rebuilt from the stored items, and its schema is recorded (`record_schema`, the cursor kept, and the live `sync.schema` set) **only when `split_schema(stored).0 == declared.fingerprint()`**; the effective manifest is swapped in while `sync_writes` is still held (so no page is stored under the old one after the rebuild); `sync_writes` is released and `plugin_updated` is published, as every change publishes it, without the resources' fields (Decision 16). Nothing is listed from the service, and **the `PUT` asks for no sync**: a monitor on the resource sees the change at the resource's next sync (the engine evaluates on `resource_synced` and on its minute's time-based pass, and a `PUT` publishes neither), so an alert on a field an override removed stays as it was until then.
   - **Why a `PUT` records only over the plugin's own fingerprint.** While the daemon runs, the stored schema's first part can differ from the plugin's fingerprint: a start that found the plugin's own declaration changed and whose rebuild failed keeps the old fingerprint and does not restart the listing ("the next start tries again": `apply_declaration`). A `PUT` that recorded `wanted` there would make the next start see the first part equal, and the re-listing the plugin's change is owed would never come. So the `PUT` rebuilds the values and leaves the stored schema, and the next start applies Decision 6 in full.
   - **The empty cases.** The stored schema `None` reads as `""`, as `apply_declaration` reads it (`Store::sync_state` gives `None` alike for a missing row, a NULL schema and a row of an older epoch). An untyped resource (fingerprint `""`) whose stored schema is `"\nX"`, `""` or none compares equal and records (a resource with no row gets one holding only the schema: Task 3's `record_schema`). A typed resource whose stored schema is none records nothing. While the daemon runs, that happens after a repair (it deletes the rows), or after a start whose rebuild failed for a resource whose plugin declared no fields for it before (`a_failed_rebuild_keeps_the_stored_fingerprint_and_the_next_start_tries_again`: the typed `issue` runs with no schema and its cursor); a start whose rebuild succeeds gives every typed resource its schema (`restart_listing`). A listing never writes `schema` (`save_sync_state` and `apply_page` keep it), so the next start finds none, rebuilds the values and restarts the listing, which writes the schema with the overlay.
   - A rebuild that fails leaves the row stored and the effective manifest swapped (what `GET` answers is what every reader serves), keeps that resource's old schema, logs the failure by plugin and resource, and answers 500 `vocabulary_not_rebuilt`; the next start rebuilds it under Decision 6, keeping its cursor. A plugin whose stored state could not be read (`Managed::is_unreadable`) has its row written and its effective manifest swapped, and nothing rebuilt: its next start does that (a repair drops the stored schema, so the next start rebuilds the values and lists again); `repair` is not changed. A `PUT` is taken in any state of the plugin (disabled, failed to load, needing settings), as its settings are. `Store::rebuild_values` commits a batch of items at a time (each batch's value rows deleted and written again in one transaction), so a failure part way leaves the earlier batches rebuilt and the later ones as they were; the plugin's own fields index the same under either set, so only the fields the change adds or removes differ. *Cost if wrong:* after a database failure only, and until the next start: a filter on a newly indexed field misses the records of the batches not rebuilt, and value rows of a field no longer indexed stay where no listing reads them (a field that is not filterable is refused as a filter and has no `values`).
8. **What is noted, and where.** Entries a start skips (Decision 2's rules, read leniently) are not dropped: the stored row keeps them, and `GET` answers the stored overrides whole with `not_honoured`, one sentence per skipped entry (the same sentences a `PUT` refuses with). A stored row that does not parse applies nothing and is noted `the stored overrides could not be read, so none is applied`. An entry that is applied but works only in part is not "not honoured": `GET` (and a `PUT`'s answer) lists it in its own member, `notes` (today one kind: a field given `health` whose values carry no tone, Decision 4). These notes are not added to `PluginStatus.not_honoured`, which stays about the manifest. The log says how many were skipped, never which or what. *Cost if wrong:* the status's list gains a line later; nothing else moves.
9. **Links.** The design: "The daemon links a record to an agent when the record's `worktree` equals the agent's worktree, or its `repository` and `branch` equal the agent's. It links a `ticket` to the intent created from it." Built so: the record's role values are read from the stored item through the effective declaration (so an override's roles link); only open agents link (`closed_at` none); **worktree**: the record's value, absolute (starting `/`) and at most 4,096 bytes, equals the agent's `worktree_path` as text, one trailing `/` taken off each side, never resolved on disk (a link, `..` or another case does not link); **repository and branch**: the agent's `branch` equals the record's byte for byte (an agent working in place has none, so never links this way) and the agent's repository has source control and an `origin` whose identity equals the record's repository, compared exactly as Decision 17 says; each such repository's remote is read once, at most `READS_AT_ONCE` at a time, each read bounded by `REMOTE_READ_TIMEOUT` and all of them by `ALL_REMOTES_TIMEOUT`, a repository not read in time being skipped with a debug line naming its id only (as `source_repo_for` does). **Intents**: every intent whose origin is the record (`IntentOrigin::Record`, any state), newest first, whatever the resource's shape (the design names a ticket because only a ticket makes one today). Each list holds at most `MAX_LINKS` (20), agents newest first. A link is read when asked, never stored, and has no event: plan 2 asks again on agent and intent events. Links never span runtimes: each daemon links its own records to its own agents. *Cost if wrong:* a record that names a folder by another spelling shows no "Open agent"; resolving paths on disk would read strangers' paths.
10. **The container agent (B4 plan 2, `feat/agent-isolation`).** A container agent has no worktree on the daemon's machine: its `worktree_path` is `<home>/containers/<id>/`, its `branch` is the agent's branch, its `repo_id` is the host repository whose `origin` its work is pushed to (B4 plan 2, Decisions 19 and 22). So **a record links to a container agent by `repository` and `branch`** (a pull request whose head is the branch Deliver pushed), never by worktree. This plan, written against `main`, has no `Agent::isolation`; **whichever of the two merges second** (a) excludes container agents from the worktree comparison in `record_links::agent_links` (`agent.isolation != Isolation::Container`, or the sandbox design's `works_on_host()` if that has landed), with a test that a record naming `<home>/containers/<id>/` does not link, and (b) gives every `Agent` literal of this plan's tests B4's two members: `isolation` (`Isolation::Folder` when `branch` is `None`, else `Isolation::Worktree`) and `delivery: None` (`feat/agent-isolation`, `crates/core/src/agent.rs`). The literals: `agent_at` in `crates/server/tests/record_links.rs`, in `crates/server/src/record_links.rs`'s `mod tests` and in `crates/server/tests/plugin_api.rs`, and the agents of Task 9's `plugin_e2e.rs` test (three). *Cost if wrong:* none until a plugin reports a container's folder as a worktree.
11. **Where this plan meets D5 plan 2 (`feat/monitors-in-the-app`, the app's side of monitors).** That plan changes no daemon, client, core or wire file; this plan changes no app file. Both edit `docs/plugins.md`: D5 plan 2 adds `### In the app` under "Monitors and alerts" and changes the monitors item of "Not built yet"; this plan adds two sections under "Typed fields, roles and shapes", three rows to "The API" table and changes the item "The Workspace's overrides of the vocabulary … and links from records to agents and intents." of "Not built yet". The later merge keeps both sides of each. D6's plan 2 builds on D5 plan 2's link and record views (above).
12. **Where this plan meets A2 plan 2 (`feat/sign-in-assignment`).** Both raise `PROTOCOL` to 12 with a history line in `crates/core/src/lib.rs`: the coordinator sets the number once after the rebase and keeps both lines. Both add routes to `routes()` in `crates/server/src/api/mod.rs` (different lines), one line each to `wire_types!` (A2: `SignInAgentsRequest`; this plan: four names, in name order, so the lines merge cleanly), and regenerate the three generated files: whichever merges second takes either side of each generated file and runs `contractgen generate` again. A2 changes the agent service, `intents/execution.rs` and `store/agents.rs` (`open_agents_of`); this plan only reads agents (`Store::list_agents(false)`) and intents (a new query in `store/intents.rs`, a file A2 does not change). *Cost if wrong:* a merge conflict in a generated file, settled by generating again.
13. **Where this plan meets B4 plan 2.** Decision 10, and: both add routes to `api/mod.rs`, lines to `wire_types!` (`CloseAgentRequest`, `DeliverAnswer`) and to the `PROTOCOL` history (B4 extends its plan 1's line and does not raise again), and regenerate the wire files; the same rule as Decision 12 applies.
14. **Not built here (accepted, decision 169).** "An agent's own views can list its records" (design 4.5) needs the reverse lookup: every stored record of every plugin whose `worktree`, or `repository` and `branch`, names one agent. Those role fields are rarely indexed (the GitHub plugin's `branch` is not filterable), so the lookup would read every stored item's JSON; it needs its own index and is left to a later plan, and the guide's "Not built yet" says so. Links between two plugins' records are "later" in the design. *Cost if wrong:* plan 2 has no list of records in an agent's view.
15. **Numbers.** Migration `0018_plugin_vocabulary.sql` (one table). `PROTOCOL` raised once in Task 2 (Global Constraints). `MAX_LINKS` 20; the body of a `PUT` at most 64 KiB (`MAX_VOCABULARY_BYTES`, as the settings' `MAX_SETTINGS_BYTES`); the `item` of a links query 1 to 4,096 bytes (`record_intent::MAX_RECORD_ID_BYTES`). No `CONTRACT_VERSION` change: plugins see nothing of this.
16. **No new event (decision 169, B1).** A `PUT` publishes `plugin_updated` as every change does (without fields); a client reads the new fields from `GET /v1/plugins/{id}`, and the `PUT`'s caller does so after its answer. The event cannot carry them: `PluginStatus::for_event` empties each resource's `fields` and `shape`, and `PluginStatus::apply_event`, which the app uses, keeps the fields a client holds for a resource it knows. Their docs and `EventKind::PluginUpdated`'s say these fields never change while the daemon runs; Task 2 corrects the three: they change at a change of this daemon's overrides, after which a client reads the status route again. The app's exhaustive matches over `EventKind` do not change, and no existing wire struct gains a member. Plan 2 carries the app's side (the status note's item 5). *Cost if wrong:* a second client shows a resource's old fields until it reads the status again.
17. **How a record's repository is compared with an agent's (written down for A3, whose draft design relies on this link as "the agent's pull request").** It is the comparison `main` already makes for an intent from a ticket (`record_intent::create`) and for `GET /v1/repos/match`, unchanged, so the daemon has one rule:
    - **The agent's side** is its repository's `origin` (the agent's `repo_id`, so for a B4 container agent the host repository its branch is pushed to), read by `git::origin_url` in the repository's folder: `git config --get-all remote.origin.pushurl`, else `git config --get-all remote.origin.url`; of the lines printed, the first that is not empty once trimmed, trimmed; as configured (a `url.<base>.insteadOf` rewrite is not applied); any user and password removed (`without_userinfo`). A folder that is not a git repository is an error, so no link. That URL is turned into an identity by `repo_identity::remote_identity`, in this order:
      1. The URL is trimmed (`str::trim`).
      2. A URL holding `://` is `scheme://authority/path`. The scheme is any URL scheme (`is_scheme`: a letter, then letters, digits, `+`, `-` or `.`), so not only `https`, `ssh`, `git` and `http`; `file`, in any case, gives no identity. The authority is everything before the first `/` after `://`, and the host is what follows its last `@`. A `:port` is removed when it is all digits, else there is no identity; a bracketed IPv6 host (`[::1]`) keeps its own colons. The path is everything from that `/` on.
      3. A URL without `://` is git's scp-like `[user@]host:path`, cut at its first `:`. No `:` at all, a `/` before it (a local path), or `file` before it gives no identity. The host is what follows the last `@` before it; no port is read here.
      4. An empty host, or a path that holds `@`, gives no identity.
      5. The path is put in lower case (`str::to_lowercase`, Unicode). Then every trailing `/` is removed (`trim_end_matches('/')`), then one trailing `.git`: both after lower-casing, so `.GIT` goes too. Then the path is cut at each `/` and empty parts are dropped (`a//b` is `a/b`). Fewer than two parts, or a part that is `.` or `..`, gives no identity.
      6. The identity is the host in lower case, a `/`, and the parts joined by `/`: `github.com/octo-org/widgets`, `gitlab.example.com/group/sub/name`.

      A repository without source control, without an `origin`, or whose `origin` is not read in time has no identity and links nothing. **A3's `host_of` uses `git::origin_url` and `remote_identity`; the rule lives in `remote_identity`.**
    - **The record's side** is the stored value of the field with the `repository` role (a `text` or a `ref`: for a `ref`, the id it holds, as the GitHub plugin's `github.com/octo/alpha`), a non-empty string of at most `MAX_REPOSITORY_BYTES` (4,096), put in lower case (`str::to_lowercase`) and **nothing else**: a record that writes a scheme, a `.git`, a trailing `/` or a port does not link. The role's own rule (`docs/plugins.md`, the roles table) says a plugin writes `<host>/<owner>/<name>` in lower case with no scheme and no `.git`; the daemon does not repair a value that breaks it.
    - **The two are compared whole**, as strings, after those two steps: no prefix, no host alias (`www.github.com` is not `github.com`), no redirect of a renamed repository.
    - **The branch** is compared byte for byte: the agent's `branch` (the local branch name, never `refs/heads/…`) with the record's `branch` role value as stored, no case folding, no trimming.
    *Cost if wrong:* a plugin that writes `.git` or a scheme into the role links nothing, as its tickets already make no intent in the right repository; loosening the record's side later is one function, which A3 can then share.

## Texts

Every sentence a person or a client reads that this plan adds, and every log line.

| Where | Text |
| --- | --- |
| `OverrideError` (Task 1), the `PUT`'s 400 `invalid_vocabulary` message and a `not_honoured` line. `{kind}` and `{key}` are written with `{:?}` (`"issue"`); `{at}` counts from 1 within its list; `{ty}` and `{role}` are the fixed words `FieldType::name` and `Role::name` give | `resource entry {at}: not a resource kind` · `resource {kind}: the plugin declares no such resource` · `resource {kind}: listed more than once` · `resource {kind} field entry {at}: not a field key` · `resource {kind} field {key}: every item has this member, so it is never declared` · `resource {kind} field {key}: listed more than once` · `resource {kind} field {key}: the manifest declares it, so its label and type stay the manifest's` · `resource {kind} field {key}: the manifest declares it and the entry gives no role` · `resource {kind} field {key}: the manifest gives it a role already` · `resource {kind} field {key}: the manifest does not declare it, so it needs a label and a type` · `resource {kind} field {key}: the type must be text, number, bool, datetime, enum, tags or link` · `resource {kind} field {key}: the label must be 1 to 128 characters, not blank, with no hidden character` · `resource {kind} field {key}: the resource would have more than 64 fields` · `resource {kind} field {key}: the role is not one this build knows` · `resource {kind} field {key}: a {ty} field cannot have the role {role}` · `resource {kind} field {key}: another field has the role {role}` · `resource {kind} field {key}: a status or health role makes it filterable, and the resource would have more than 8 filterable fields` · `resource {kind} value entry {at}: the field is not an enum field of the resource` · `resource {kind} value entry {at}: the value must be 1 to 128 characters, not blank, with no hidden character` · `resource {kind} value entry {at}: the category is not one this build knows` · `resource {kind} value entry {at}: the value is listed more than once` · `resource {kind} value entry {at}: the manifest gives this value a category already` · `resource {kind} value entry {at}: the manifest labels this value already` · `resource {kind} value entry {at}: the label must be 1 to 128 characters, not blank, with no hidden character` · `resource {kind} value entry {at}: the field would have more than 64 values` |
| `not_honoured`, a row that does not parse (Task 4) | `the stored overrides could not be read, so none is applied` |
| `notes`, a field an override gives `health`, on a resource with a shape, none of whose listed values carries a tone (Task 1's `Manifest::override_notes`), `{kind}` and `{key}` as above | `resource {kind} field {key}: matches no query by shape: its values carry no tone` |
| `PUT`, body too long (Task 7) | 413 `payload_too_large`: `overrides are at most 65536 bytes` |
| `PUT`, a body that is not the type (Task 7) | 400 `bad_request`: `invalid JSON: …` (the existing `json_body`) |
| `PUT`, rebuild failed (Task 6) | 500 `vocabulary_not_rebuilt`: `the overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them` (also `ManagerError::VocabularyNotRebuilt`'s `Display`) |
| links query (Task 9) | 400 `bad_request`: `item is required`, `item is at most 4096 bytes` (the existing `match_param`); a query that is not `item=`: `the query must be item=<record id>` |
| log, `info`, a start (Task 4), fields `plugin`, `resource`, `items` | `the fields this daemon's overrides index changed: rebuilt the resource's values and kept its listing` |
| log, `warn`, a start (Task 4), field `plugin` | `the stored overrides of the plugin's vocabulary cannot be read; none is applied` |
| log, `warn`, a start (Task 4), fields `plugin`, `skipped` | `some of the stored overrides of the plugin's vocabulary no longer fit its manifest and are not applied` |
| log, `error`, a start or a `PUT` (Tasks 4 and 6), fields `plugin`, `resource` | `cannot rebuild the values of the resource after its overrides changed; the next start tries again` (with `: {e}` only when the error is not an unreadable row, as `apply_declaration` does today) |
| log, `info`, a `PUT` (Task 6), fields `plugin`, `rebuilt` | `the overrides of the plugin's vocabulary changed` |
| `PROTOCOL` history (Task 2) | `N: vocabulary overrides and links: GET and PUT /v1/plugins/{id}/vocabulary, GET /v1/plugins/{id}/resources/{kind}/links, and their types.` (`N` the number `PROTOCOL` is raised to) |

## Files

| File | What |
| --- | --- |
| `crates/plugin-protocol/src/overrides.rs` (new), `lib.rs`, `manifest.rs` | the override types, `OverrideError`, `Manifest::with_overrides`, `Manifest::check_overrides`, `stored_schema`, `split_schema` (Task 1) |
| `crates/core/src/overrides.rs` (new), `crates/core/src/plugin.rs`, `crates/core/src/lib.rs`, `crates/core/src/event.rs` | the wire types, `PROTOCOL`, the docs of `for_event`, `apply_event` and `EventKind::PluginUpdated` (Task 2) |
| `tools/contractgen/src/lib.rs` and the three generated files | `wire_types!` lines (Task 2); regenerated in Tasks 2, 7 and 9 |
| `crates/server/migrations/0018_plugin_vocabulary.sql` (new), `crates/server/src/store/plugins.rs` | the table, `plugin_vocabulary`, `set_plugin_vocabulary`, `record_schema`, `SyncState`'s doc (Task 3) |
| `crates/server/src/plugins/manager/vocabulary.rs` (new), `crates/server/src/plugins/manager.rs` | `Effective`, loading at a start, `apply_declaration`, `PluginManager::vocabulary` (Task 4); `set_vocabulary` (Task 6); `link_keys` (Task 9) |
| `crates/server/src/plugins/manager/run.rs`, `crates/server/src/plugins/manager/status.rs` | the readers (Task 5) |
| `crates/server/src/api/error.rs`, `crates/server/src/api/plugins.rs`, `crates/server/src/api/mod.rs` | the error mapping (Task 6), the vocabulary routes (Task 7), the links route (Task 9) |
| `crates/server/src/repo_identity.rs`, `crates/server/src/store/intents.rs`, `crates/server/src/record_links.rs` (new), `crates/server/src/lib.rs` | `repos_named`, `intents_from_record`, `links` (Task 8) |
| `crates/client/src/api/plugins.rs` | the three calls (Task 10) |
| `docs/plugins.md`, `docs/workspaces.md` | the guide (Task 11) |
| tests | `crates/plugin-protocol/tests/overrides.rs` (new), `crates/core/tests/overrides.rs` (new), `crates/server/src/store/mod.rs`, `crates/server/tests/plugin_store.rs`, `crates/server/tests/plugin_manager.rs`, `crates/server/tests/plugin_api.rs`, `crates/server/tests/record_links.rs` (new), `crates/server/tests/plugin_e2e.rs`, `crates/server/src/repo_identity.rs`, `store/intents.rs` and `record_links.rs` (their `mod tests`), `crates/client/tests/plugins.rs` |

Nothing in `crates/app`, `crates/smithagentsd`, `plugins/` or `web/src` (besides the generated `wire.ts`) changes.

---

### Task 1: The rules of an override, in the plugin protocol

**Files:**
- Create: `crates/plugin-protocol/src/overrides.rs`
- Modify: `crates/plugin-protocol/src/lib.rs` (`pub mod overrides;` and the re-exports below), `crates/plugin-protocol/src/manifest.rs` (`MAX_FIELDS` and `MAX_FILTERABLE` become `pub(crate)`; `Manifest` gains `pub(crate) fn resources_mut(&mut self) -> &mut [ResourceDecl]`), `crates/plugin-protocol/src/fields.rs` (the private `StoredField` serialiser becomes a `pub(crate) fn stored_fields<'a>(fields: impl Iterator<Item = &'a FieldDecl>) -> String` that `ResourceDecl::fingerprint` and the overlay both call; the fingerprint's output is unchanged, which the golden test pins)
- Test: `crates/plugin-protocol/tests/overrides.rs` (new)

**Interfaces:**
- Consumes: `Manifest`, `ResourceDecl` (`fields`, `kind`, `fingerprint`, `is_valid_kind`), `FieldDecl` (`is_valid_key`, `indexed`), `FieldType::name`, `EnumValue`, `BUILT_IN_FIELDS`, `Role::{parse, name, accepts}`, `Category::parse`, `is_shown_text`, `MAX_LABEL_CHARS` (128), `MAX_ENUM_VALUES` (64), `MAX_FIELDS` (64), `MAX_FILTERABLE` (8).
- Produces (re-exported from the crate root):
  ```rust
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct Overrides { pub resources: Vec<ResourceOverrides> }
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct ResourceOverrides { pub kind: String, pub fields: Vec<FieldOverride>, pub values: Vec<ValueOverride> }
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct FieldOverride { pub key: String, pub label: Option<String>, pub ty: Option<String>, pub role: Option<String> }
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct ValueOverride { pub field: String, pub value: String, pub category: String, pub label: Option<String> }
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)] #[non_exhaustive]
  pub enum OverrideError { /* the 25 variants of the Texts table, in its order:
      NotAKind { at: usize }, UnknownResource { kind: String }, ResourceTwice { kind: String },
      NotAKey { kind: String, at: usize }, BuiltInKey { kind, key }, FieldTwice { kind, key },
      DeclaredByManifest { kind, key }, ChangesNothing { kind, key }, HasRole { kind, key },
      NeedsLabelAndType { kind, key }, BadType { kind, key }, BadLabel { kind, key },
      TooManyFields { kind, key }, UnknownRole { kind, key },
      RoleType { kind, key, ty: &'static str, role: &'static str }, RoleTaken { kind, key, role: &'static str },
      TooManyFilterable { kind, key }, NotAnEnum { kind, at }, BadValue { kind, at },
      UnknownCategory { kind, at }, ValueTwice { kind, at }, HasCategory { kind, at },
      LabelledByManifest { kind, at }, BadValueLabel { kind, at }, TooManyValues { kind, at } */ }
  impl Manifest {
      /// Lenient: every entry that fits is applied; each that does not is skipped and returned.
      pub fn with_overrides(&self, overrides: &Overrides) -> (Manifest, Vec<OverrideError>);
      /// Strict: the first entry that does not fit refuses the whole set.
      /// # Errors
      /// The first [`OverrideError`], in the entries' order.
      pub fn check_overrides(&self, overrides: &Overrides) -> Result<Manifest, OverrideError>;
      /// `self` the plugin's own manifest, `effective` it with overrides applied: a sentence
      /// (the Texts table's `notes` row) for each field of a resource with a shape that has the
      /// `health` role in `effective` but not in `self` and none of whose listed values carries a
      /// tone, in resource and field order. Such a field matches no `{"health": [...]}` condition
      /// of a query by shape (a resource without a shape is reached by none, so it is not noted).
      pub fn override_notes(&self, effective: &Manifest) -> Vec<String>;
  }
  pub fn stored_schema(declared: &ResourceDecl, effective: &ResourceDecl) -> String;
  pub fn split_schema(stored: &str) -> (&str, &str);
  ```
  A `kind` or `key` held by a variant has passed `ResourceDecl::is_valid_kind` or `FieldDecl::is_valid_key`; one that did not is named by its place (`at`). No variant holds a label, a value or a category word.

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/overrides.rs`, over `tests/fixtures/typed.toml` (its `issue`, shape `ticket`: `status` enum with role `status` and the values `open` (`todo`) and `closed` (`done`); `labels` tags; `private` bool; `comments` number; `summary` text; `created_at` datetime; `home` link; `plain` text with the unknown role `mood`; `repository` the parent `ref`. Its `repository`: no fields). Helpers `fields(kind, &[FieldOverride])`, `value(field, value, category, label)` build `Overrides`.

```rust
/// What `ResourceDecl::fingerprint` gave the typed fixture's `issue` before this plan: a daemon
/// that stored it must find it unchanged, or every typed resource is listed again at the upgrade.
const ISSUE_FINGERPRINT: &str = r#"[{"key":"comments","type":"number","sortable":true,"filterable":true},{"key":"created_at","type":"datetime","sortable":true,"filterable":true},{"key":"home","type":"link"},{"key":"labels","type":"tags","filterable":true},{"key":"plain","type":"text"},{"key":"private","type":"bool","filterable":true},{"key":"repository","type":"ref","filterable":true,"to":"repository","parent":true},{"key":"status","type":"enum","filterable":true},{"key":"summary","type":"text","filterable":true}]"#;

#[test]
fn the_fingerprint_of_the_typed_issue_is_what_daemons_stored_before() {
    let m = typed();
    let issue = m.resource("issue").unwrap();
    assert_eq!(issue.fingerprint(), ISSUE_FINGERPRINT);
    assert_eq!(stored_schema(issue, issue), ISSUE_FINGERPRINT);
    assert_eq!(split_schema(ISSUE_FINGERPRINT), (ISSUE_FINGERPRINT, ""));
}

#[test]
fn an_empty_set_changes_nothing() {
    let m = typed();
    assert_eq!(m.with_overrides(&Overrides::default()), (m.clone(), vec![]));
    assert_eq!(m.check_overrides(&Overrides::default()), Ok(m.clone()));
}

#[test]
fn a_new_field_a_role_and_a_category_are_added() {
    // team: a new text field with the assignee role; summary takes body; repository (a ref)
    // takes repository; the unlisted status value triaged-by-robot gets doing and a label.
    let o = /* issue: fields [team label "Team" type "text" role "assignee"], [summary role "body"],
               [repository role "repository"]; values [status triaged-by-robot doing "Triaged"] */;
    let (eff, skipped) = typed().with_overrides(&o);
    assert!(skipped.is_empty(), "{skipped:?}");
    let issue = eff.resource("issue").unwrap();
    let team = issue.fields.iter().find(|f| f.key == "team").unwrap();
    assert_eq!((team.label.as_str(), team.ty, team.role.as_deref()), ("Team", FieldType::Text, Some("assignee")));
    assert!(!team.sortable && !team.filterable && team.values.is_empty() && team.to.is_none() && !team.parent);
    assert_eq!(issue.role_field(Role::Body).unwrap().key, "summary");
    assert_eq!(issue.role_field(Role::Repository).unwrap().key, "repository");
    let status = issue.role_field(Role::Status).unwrap();
    assert_eq!(status.values.len(), 3);
    let added = &status.values[2];
    assert_eq!((added.value.as_str(), added.label.as_str(), added.tone, added.category.as_deref()),
               ("triaged-by-robot", "Triaged", None, Some("doing")));
    // Nothing more is indexed: the schema is the plugin's own.
    assert_eq!(stored_schema(typed().resource("issue").unwrap(), issue), ISSUE_FINGERPRINT);
    // Everything else of the manifest is as it was.
    assert_eq!(eff.views(), typed().views());
    assert_eq!(eff.tools(), typed().tools());
}

#[test]
fn a_health_role_indexes_its_field_and_the_schema_says_so() {
    // Decision 4 (decision 169, W3 as reopened): an override may give `health`; the field is indexed.
    let o = /* issue: fields [risk label "Risk" type "enum" role "health"] */;
    let eff = typed().check_overrides(&o).unwrap();
    let risk = eff.resource("issue").unwrap().fields.iter().find(|f| f.key == "risk").unwrap();
    assert!(risk.filterable && !risk.sortable);
    let overlay = r#"[{"key":"risk","type":"enum","filterable":true}]"#;
    let schema = stored_schema(typed().resource("issue").unwrap(), eff.resource("issue").unwrap());
    assert_eq!(schema, format!("{ISSUE_FINGERPRINT}\n{overlay}"));
    assert_eq!(split_schema(&schema), (ISSUE_FINGERPRINT, overlay));
    // Its values carry no tone, so it matches no query by shape: said, not refused.
    assert_eq!(typed().override_notes(&eff),
               [r#"resource "issue" field "risk": matches no query by shape: its values carry no tone"#]);
    // An unlabelled value is labelled by itself (a `status` value: a category means something there).
    let o = /* values [status queued doing None] */;
    let eff = typed().check_overrides(&o).unwrap();
    let status = eff.resource("issue").unwrap().role_field(Role::Status).unwrap();
    let queued = status.values.iter().find(|v| v.value == "queued").unwrap();
    assert_eq!((queued.label.as_str(), queued.tone, queued.category.as_deref()), ("queued", None, Some("doing")));
    assert!(typed().override_notes(&eff).is_empty());
    // An untyped resource's schema is the overlay alone, after an empty first part.
    let o = /* repository: fields [stage label "Stage" type "enum" role "status"] */;
    let eff = typed().check_overrides(&o).unwrap();
    let schema = stored_schema(typed().resource("repository").unwrap(), eff.resource("repository").unwrap());
    assert_eq!(schema, "\n[{\"key\":\"stage\",\"type\":\"enum\",\"filterable\":true}]");
    assert_eq!(split_schema(&schema).0, "");
}

#[test]
fn a_role_on_an_unindexed_field_of_the_manifest_is_in_the_overlay() {
    // An inline manifest: resource `check` with `phase`, an enum with no role and not filterable.
    let m = Manifest::parse(CHECK_TOML).unwrap();
    let o = /* check: fields [phase role "health"] */;
    let eff = m.check_overrides(&o).unwrap();
    assert_eq!(stored_schema(m.resource("check").unwrap(), eff.resource("check").unwrap()),
               format!("{}\n{}", m.resource("check").unwrap().fingerprint(),
                       r#"[{"key":"phase","type":"enum","filterable":true}]"#));
    // `check` has no shape, so no query by shape reaches it whatever its tones: nothing is noted.
    assert!(m.override_notes(&eff).is_empty());
    // On a shaped resource, one listed value with a tone is enough for a query by shape.
    let toned = Manifest::parse(TONED_TICKET_TOML).unwrap();
    assert!(toned.override_notes(&toned.check_overrides(&o).unwrap()).is_empty());
    // A manifest field of a shaped resource none of whose listed values has a tone is noted
    // (decision 169, S13): UNTONED_TICKET_TOML's `phase` lists only `idle`.
    let untoned = Manifest::parse(UNTONED_TICKET_TOML).unwrap();
    assert_eq!(untoned.override_notes(&untoned.check_overrides(&o).unwrap()),
               [r#"resource "check" field "phase": matches no query by shape: its values carry no tone"#]);
}

#[test]
fn every_refusal_names_the_entry_and_never_its_text() {
    // One case per variant: (the set, the exact sentence of the Texts table).
    // The labels, values and category words given hold "Sekrit", and the sentence never does.
    for (o, sentence) in [
        (resource("Not A Kind", ...), "resource entry 1: not a resource kind"),
        (resource("gone", ...), r#"resource "gone": the plugin declares no such resource"#),
        (two entries of "issue", r#"resource "issue": listed more than once"#),
        (fields("issue", [key "Sekrit Key"]), r#"resource "issue" field entry 1: not a field key"#),
        (fields("issue", [key "title" role "body"]), r#"resource "issue" field "title": every item has this member, so it is never declared"#),
        (fields("issue", [team new, team new]), r#"resource "issue" field "team": listed more than once"#),
        (fields("issue", [summary label "Sekrit"]), r#"resource "issue" field "summary": the manifest declares it, so its label and type stay the manifest's"#),
        (fields("issue", [summary]), r#"resource "issue" field "summary": the manifest declares it and the entry gives no role"#),
        (fields("issue", [plain role "body"]), r#"resource "issue" field "plain": the manifest gives it a role already"#),
        (fields("issue", [team label "Sekrit"]), r#"resource "issue" field "team": the manifest does not declare it, so it needs a label and a type"#),
        (fields("issue", [team label "Team" type "ref"]), r#"resource "issue" field "team": the type must be text, number, bool, datetime, enum, tags or link"#),
        (fields("issue", [team label "Sekrit\u{202e}" type "text"]), r#"resource "issue" field "team": the label must be 1 to 128 characters, not blank, with no hidden character"#),
        (65 fields on CHECK_TOML's one-field resource..., r#"resource "check" field "f64": the resource would have more than 64 fields"#),
        (fields("issue", [summary role "Sekrit"]), r#"resource "issue" field "summary": the role is not one this build knows"#),
        (fields("issue", [home role "body"]), r#"resource "issue" field "home": a link field cannot have the role body"#),
        (fields("issue", [team label "Team" type "enum" role "status"]), r#"resource "issue" field "team": another field has the role status"#),
        (on NINE_FILTERABLE_TOML: [phase role "health"], r#"resource "check" field "phase": a status or health role makes it filterable, and the resource would have more than 8 filterable fields"#),
        (values("issue", [summary x doing]), r#"resource "issue" value entry 1: the field is not an enum field of the resource"#),
        (values("issue", [status "" doing]), r#"resource "issue" value entry 1: the value must be 1 to 128 characters, not blank, with no hidden character"#),
        (values("issue", [status x "Sekrit"]), r#"resource "issue" value entry 1: the category is not one this build knows"#),
        (values("issue", [status x doing, status x done]), r#"resource "issue" value entry 2: the value is listed more than once"#),
        (values("issue", [status open doing]), r#"resource "issue" value entry 1: the manifest gives this value a category already"#),
        (an inline enum value listed with no category, given a label, ..., "… value entry 1: the manifest labels this value already"),
        (values("issue", [status x doing label " "]), r#"resource "issue" value entry 1: the label must be 1 to 128 characters, not blank, with no hidden character"#),
        (63 new values on status..., r#"resource "issue" value entry 63: the field would have more than 64 values"#),
    ] {
        let refused = typed_or_inline.check_overrides(&o).unwrap_err().to_string();
        assert_eq!(refused, sentence);
        assert!(!refused.contains("Sekrit"), "{refused}");
    }
}

#[test]
fn with_overrides_skips_what_does_not_fit_and_keeps_the_rest() {
    // A resource the plugin dropped, a field whose manifest now gives it a role, and one entry that fits.
    let o = /* resource "gone" [team label "Team" type "text"]; issue: fields [plain role "body"],
               [team label "Team" type "text"] */;
    let (eff, skipped) = typed().with_overrides(&o);
    assert!(eff.resource("issue").unwrap().fields.iter().any(|f| f.key == "team"));
    assert_eq!(skipped.iter().map(ToString::to_string).collect::<Vec<_>>(), [
        r#"resource "gone": the plugin declares no such resource"#,
        r#"resource "issue" field "plain": the manifest gives it a role already"#,
    ]);
    assert_eq!(typed().check_overrides(&o).unwrap_err().to_string(), skipped[0].to_string());
}
```

The rows written as `/* … */` and `…` above are built with the helpers; each row's set and sentence are as listed (the builder writes them out). `CHECK_TOML` is an inline manifest whose resource `check` declares one field, `phase`: an `enum` with no role, not filterable, listing the value `running` with no category and no tone, and no shape (`TONED_TICKET_TOML`: the same `check` with `shape = "ticket"`, a `state` enum with role `status` listing `open` (`todo`), and `phase` listing `running` with `tone = "warn"` and `idle` with none; `UNTONED_TICKET_TOML`: the same, `phase` listing only `idle`). The `LabelledByManifest` row gives `running` a category and a label (`values("check", [phase running doing label "Sekrit"])`); the `TooManyFields` row adds `f1` to `f64` as new `text` fields (the 64th, `f64`, is refused); the `TooManyFilterable` row uses a `check_toml(filterable: usize)` variant with 8 other filterable `text` fields and gives `phase` the role `health` (written as `NINE_FILTERABLE_TOML` above).

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-plugin-protocol --test overrides`. Expected: FAIL to compile (`Overrides`, `stored_schema` unknown).
- [ ] **Step 3: Implement** `overrides.rs`. One private walk, `fn apply(&self, overrides, mut on_refusal: impl FnMut(OverrideError) -> Flow) -> Manifest`, used by both public methods (lenient: record and go on; strict: stop at the first). The walk is the loops and nothing else; each kind of entry has its own private helper that checks one entry and, only when it fits, changes the resource: `fn resource_entry(…) -> Result<…, OverrideError>`, `fn field_entry(resource: &mut ResourceDecl, declared: &ResourceDecl, entry: &FieldOverride, at: usize, seen: &mut HashSet<String>) -> Result<(), OverrideError>` and `fn value_entry(resource: &mut ResourceDecl, entry: &ValueOverride, at: usize, seen: &mut HashSet<(String, String)>) -> Result<(), OverrideError>` (split further where one passes about 100 lines), so neither `too_many_lines` nor `cognitive_complexity` adds to the count. For each resource entry in order (1-based `at`): `is_valid_kind` (`NotAKind`), declared (`UnknownResource`), not seen before (`ResourceTwice`); a refused resource entry skips its fields and values. For each field entry: `is_valid_key` (`NotAKey`), not in `BUILT_IN_FIELDS` (`BuiltInKey`), not seen in this resource's entries (`FieldTwice`); then, **for a key the plugin's own declaration has**: a label or type given → `DeclaredByManifest`; no role → `ChangesNothing`; the manifest's field has any role word → `HasRole`; **for a new key**: label and type both given (`NeedsLabelAndType`), type one of the seven (`BadType`; parsed by name, never `ref`), label `is_shown_text(_, MAX_LABEL_CHARS)` (`BadLabel`), fields + 1 ≤ `MAX_FIELDS` (`TooManyFields`); then, when a role is given: `Role::parse` (`UnknownRole`), `accepts` the field's type (`RoleType`), no other field of the resource as it stands holds it (`RoleTaken`, comparing `Role::parse` of each field's role), and, for `status` or `health` on a field not yet filterable, filterable + 1 ≤ `MAX_FILTERABLE` (`TooManyFilterable`). A new field is pushed with `sortable: false`, `filterable` true only for a `status` or `health` role, no values, no `to`, not parent; a manifest field given either becomes filterable. Then each value entry: its field is an `enum` field of the resource as the field entries left it (`NotAnEnum`), `value` is shown text of at most 128 (`BadValue`), `Category::parse` (`UnknownCategory`), the pair not seen before (`ValueTwice`); a value the field lists: it has no category (`HasCategory`) and the entry gives no label (`LabelledByManifest`), and it gains the category; a value it does not list: a given label is shown text (`BadValueLabel`), the field has fewer than `MAX_ENUM_VALUES` values (`TooManyValues`), and `EnumValue { value, label: label or value, tone: None, category }` is pushed. A refused entry changes nothing. `stored_schema`: the declared fingerprint, plus `"\n"` and the overlay when the overlay is not empty; the overlay is the effective fields that are `indexed()` and whose key is not an indexed field of `declared`, serialised by `fields::stored_fields` (which `ResourceDecl::fingerprint` also calls, so the two cannot drift). `split_schema`: `stored.split_once('\n').unwrap_or((stored, ""))`. `override_notes`: for each resource of `effective` with a `shape` and each field whose role parses to `Role::Health`, when the same resource of `self` has no field of that key with that role, and no value of the effective field has a tone, the `notes` sentence of the Texts table.
- [ ] **Step 4: Run** `cargo test -p smithagents-plugin-protocol`: all pass, and the existing `manifest.rs` and `fields.rs` tests are unchanged. `cargo fmt --all --check`, clippy with the six lints (the count before and after).
- [ ] **Step 5: The full check**, then commit: `feat(plugin-protocol): the rules of a person's overrides of a plugin's vocabulary`.

---

### Task 2: The overrides and the links on the wire

**Files:**
- Create: `crates/core/src/overrides.rs`
- Modify: `crates/core/src/lib.rs` (`pub mod overrides;`, `PROTOCOL` and its history line), `crates/core/src/plugin.rs` (`RecordLinks`, `RecordLinksQuery`, beside `RecordRef`; the docs of `PluginStatus::for_event` and `PluginStatus::apply_event`), `crates/core/src/event.rs` (the doc of `EventKind::PluginUpdated`), `tools/contractgen/src/lib.rs` (four lines in `wire_types!`: `PluginVocabulary` after `PluginStatus`; `RecordLinks` and `RecordLinksQuery` after `RecordIntentRequest`; `VocabularyOverrides` after `ValuesQuery`), the three generated files
- Test: `crates/core/tests/overrides.rs` (new)

**Interfaces:**
- Consumes: Task 1's `smithagents_plugin_protocol::{Overrides, ResourceOverrides, FieldOverride, ValueOverride}`; `AgentId`, `IntentId`.
- Produces (each `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`, `Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize`):
  ```rust
  // crates/core/src/overrides.rs. The four override types are #[serde(deny_unknown_fields)]:
  // a misspelt member is refused, never dropped.
  pub struct VocabularyOverrides { #[serde(default)] pub resources: Vec<ResourceOverrides> }
  pub struct ResourceOverrides { pub kind: String, #[serde(default)] pub fields: Vec<FieldOverride>, #[serde(default)] pub values: Vec<ValueOverride> }
  pub struct FieldOverride { pub key: String,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub label: Option<String>,
      #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")] pub ty: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub role: Option<String> }
  /// A value of an `enum` field, listed with a category and a label. The category counts only on
  /// the field with the `status` role; on any other `enum` field (a `health` one included) it is
  /// still required, and nothing reads it (decision 169, S14).
  pub struct ValueOverride { pub field: String, pub value: String, pub category: String,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub label: Option<String> }
  /// `GET` and `PUT /v1/plugins/{id}/vocabulary`: this daemon's overrides of the plugin, as stored;
  /// a sentence for each entry this daemon does not apply now (`not_honoured`); and a sentence for
  /// each applied entry that works only in part (`notes`: a field given `health` whose values carry
  /// no tone matches no query by shape).
  pub struct PluginVocabulary { pub overrides: VocabularyOverrides, pub not_honoured: Vec<String>, pub notes: Vec<String> }
  impl VocabularyOverrides { /// No entry in any resource. 
      pub fn is_empty(&self) -> bool; }
  impl From<&VocabularyOverrides> for smithagents_plugin_protocol::Overrides { /* member for member */ }
  // crates/core/src/plugin.rs
  /// `GET /v1/plugins/{id}/resources/{kind}/links`: the open agents and the intents a stored record links to.
  pub struct RecordLinks { pub agents: Vec<AgentId>, pub intents: Vec<IntentId> }
  /// Its query, as `RepoMatchQuery` is written.
  pub struct RecordLinksQuery { #[serde(default, skip_serializing_if = "Option::is_none")] pub item: Option<String> }
  ```
  Core's `ResourceOverrides`, `FieldOverride` and `ValueOverride` share their names with the protocol's: `overrides.rs` and the test name the protocol's through an alias (`use smithagents_plugin_protocol as protocol;`, then `protocol::FieldOverride`), never by a second `use` of the same name. No doc comment in `crates/core/src` says "workspace".
- The three docs (Decision 16), corrected because a resource's `fields` now change while the daemon runs:
  - `PluginStatus::for_event`: "The status as a `plugin_updated` event carries it: without what the plugin declares, which is many times the rest (each resource's `fields` and `shape`, and the plugin's `tools`, `views`, `not_honoured`, `provides` and `actions`). Its state, counts, syncs, errors and icon stay. None of what it leaves out changes while the daemon runs, except each resource's `fields`, at a change of this daemon's vocabulary overrides: read the status route again after one."
  - `PluginStatus::apply_event`: its text stays, with one sentence added: "The `fields` it keeps are as the client last read them; they change at a change of this daemon's vocabulary overrides, after which the client reads the status route again."
  - `EventKind::PluginUpdated`: "… Read those from the status route, where they do not change while the daemon runs except each resource's `fields` at a change of this daemon's vocabulary overrides (read the route again after one), and merge the event in with [`PluginStatus::apply_event`]." This doc is in `crates/core/wire-schema.json` (it holds "never change while the daemon runs" twice on `main`), so the step's regeneration carries it.
  - And, in the same file as the first two, `ResourceStatus::fields` ("Its typed fields, in the manifest's order.") gains: "then those this daemon's vocabulary overrides add, in the overrides' order."

- [ ] **Step 1: Write the failing tests** in `crates/core/tests/overrides.rs`:

```rust
const BODY: &str = r#"{"resources":[{"kind":"issue","fields":[{"key":"team","label":"Team","type":"text","role":"assignee"},{"key":"summary","role":"body"}],"values":[{"field":"status","value":"triaged-by-robot","category":"doing","label":"Triaged"}]}]}"#;

#[test]
fn the_overrides_read_and_write_as_the_guide_shows() {
    let o: VocabularyOverrides = serde_json::from_str(BODY).unwrap();
    assert_eq!(o.resources[0].fields[0].ty.as_deref(), Some("text"));
    assert_eq!(o.resources[0].fields[1].label, None);
    assert_eq!(serde_json::to_string(&o).unwrap(), BODY);
    assert!(!o.is_empty());
}

#[test]
fn a_misspelt_member_is_refused() {
    for body in [r#"{"resources":[{"kind":"issue","feilds":[]}]}"#,
                 r#"{"resources":[{"kind":"issue","fields":[{"key":"a","lable":"A"}]}]}"#,
                 r#"{"resource":[]}"#] {
        assert!(serde_json::from_str::<VocabularyOverrides>(body).is_err(), "{body}");
    }
}

#[test]
fn an_empty_body_is_no_overrides() {
    for body in [r#"{}"#, r#"{"resources":[]}"#, r#"{"resources":[{"kind":"issue"}]}"#] {
        assert!(serde_json::from_str::<VocabularyOverrides>(body).unwrap().is_empty(), "{body}");
    }
}

#[test]
fn the_protocol_reads_every_member() {
    let o: VocabularyOverrides = serde_json::from_str(BODY).unwrap();
    let p = protocol::Overrides::from(&o); // `use smithagents_plugin_protocol as protocol;`
    assert_eq!(p.resources[0].kind, "issue");
    assert_eq!(p.resources[0].fields[0], protocol::FieldOverride { key: "team".into(), label: Some("Team".into()),
        ty: Some("text".into()), role: Some("assignee".into()) });
    assert_eq!(p.resources[0].values[0].category, "doing");
    assert_eq!(p.resources[0].values[0].label.as_deref(), Some("Triaged"));
}

#[test]
fn links_are_ids() {
    let links = RecordLinks { agents: vec![AgentId::new()], intents: vec![] };
    let back: RecordLinks = serde_json::from_value(serde_json::to_value(&links).unwrap()).unwrap();
    assert_eq!(back, links);
    assert_eq!(serde_json::to_value(RecordLinksQuery { item: None }).unwrap(), serde_json::json!({}));
}
```

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-core --test overrides`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** the types and `From`, correct the three docs, raise `PROTOCOL` to `main`'s number plus one with the Texts table's history line (which the coordinator sets again after the rebase), add the four `wire_types!` lines, run `cargo run -p contractgen -- generate`, then `cargo run -p contractgen -- check` (exit 0).
- [ ] **Step 4: Run** `cargo test -p smithagents-core` and `cargo test -p smithagents-server --test vocabulary` (the core's comments are read) and the wire's tests (`cargo test -p contractgen`, `cargo test -p smithagents-core --test wire_schema`): all pass. fmt, clippy (count before and after).
- [ ] **Step 5: The full check**, then commit (with the generated files): `feat(core): a plugin's vocabulary overrides and a record's links on the wire`.

---

### Task 3: Where a daemon keeps its overrides

**Files:**
- Create: `crates/server/migrations/0018_plugin_vocabulary.sql`
- Modify: `crates/server/src/store/plugins.rs` (the three functions, and `SyncState::schema`'s doc, which says `restart_listing` alone writes it: it becomes "[`Store::restart_listing`] and [`Store::record_schema`] write it; no listing does"), `crates/server/src/store/mod.rs` (its `mod tests`: the migration's test)
- Test: `crates/server/tests/plugin_store.rs`

**Interfaces:**
- Produces:
  ```sql
  -- A person's overrides of a plugin's vocabulary, as JSON (the wire's VocabularyOverrides).
  -- Kept in the state database, like the plugin's settings: the cache database may be dropped.
  CREATE TABLE plugin_vocabulary (
      plugin_id      TEXT PRIMARY KEY NOT NULL,
      overrides_json TEXT NOT NULL,
      updated_at     TEXT NOT NULL
  );
  ```
  ```rust
  impl Store {
      /// The stored overrides of plugin `id`, as written; `None` when it has none. The text is not parsed here.
      /// # Errors
      /// [`StoreError::Sqlx`] on a read failure.
      pub async fn plugin_vocabulary(&self, id: &str) -> Result<Option<String>, StoreError>;
      /// Replaces them with `overrides_json` (written at `at`), or removes the row for `None`.
      /// # Errors
      /// [`StoreError::Sqlx`] on a write failure.
      pub async fn set_plugin_vocabulary(&self, id: &str, overrides_json: Option<&str>, at: DateTime<Utc>) -> Result<(), StoreError>;
      /// Writes `schema` as the resource's stored fingerprint and nothing else: its cursor, its
      /// listing, its due time and its failures stay. A resource with no row gets one, of the plugin's
      /// current configuration epoch, that holds only the schema.
      /// # Errors
      /// [`StoreError::Sqlx`] on a write failure.
      pub async fn record_schema(&self, id: &str, resource: &str, schema: &str) -> Result<(), StoreError>;
  }
  ```

- [ ] **Step 1: Write the failing tests.** In `store/mod.rs`'s `mod tests`, beside `a_database_from_before_0014_gains_the_tables_and_loses_nothing` and in its form (every migration with `x.version < 18`, a repository and an agent written as before, `plugin_vocabulary` absent before and empty after, the agent and repository read back equal): `a_database_from_before_0018_gains_plugin_vocabulary_and_loses_nothing`. In `crates/server/tests/plugin_store.rs`:

```rust
#[tokio::test]
async fn a_plugin_s_overrides_are_kept_replaced_and_removed() {
    let store = Store::open_in_memory().await.unwrap();
    let at = Utc::now();
    assert_eq!(store.plugin_vocabulary("p").await.unwrap(), None);
    store.set_plugin_vocabulary("p", Some(r#"{"resources":[]}"#), at).await.unwrap();
    store.set_plugin_vocabulary("q", Some("{}"), at).await.unwrap();
    store.set_plugin_vocabulary("p", Some("{not json"), at).await.unwrap();
    assert_eq!(store.plugin_vocabulary("p").await.unwrap().as_deref(), Some("{not json"));
    store.set_plugin_vocabulary("p", None, at).await.unwrap();
    assert_eq!(store.plugin_vocabulary("p").await.unwrap(), None);
    assert_eq!(store.plugin_vocabulary("q").await.unwrap().as_deref(), Some("{}"));
}

#[tokio::test]
async fn the_overrides_outlive_a_reset_of_the_plugin_s_state() {
    // `reset_plugin_state` (a repair) drops the sync rows; a person's overrides are not sync state.
    store.set_plugin_vocabulary("p", Some("{}"), at).await.unwrap();
    store.reset_plugin_state("p", &PluginConfig { enabled: true, settings: json!({}) }).await.unwrap();
    assert_eq!(store.plugin_vocabulary("p").await.unwrap().as_deref(), Some("{}"));
}

#[tokio::test]
async fn record_schema_keeps_the_cursor_and_the_listing() {
    // `Store::apply_page` as the file's `apply` calls it, but with the page's next cursor `c1` and the
    // listing `run` (`page(upserts, &[], Some("c1"))`, `Some("run")`): a cursor and a listing are stored.
    let before = store.sync_state("p", "items").await.unwrap();
    assert!(before.cursor.is_some() && before.listing_id.is_some());
    store.record_schema("p", "items", "[]\n[{\"key\":\"x\",\"type\":\"enum\",\"filterable\":true}]").await.unwrap();
    let after = store.sync_state("p", "items").await.unwrap();
    assert_eq!(after.schema.as_deref(), Some("[]\n[{\"key\":\"x\",\"type\":\"enum\",\"filterable\":true}]"));
    assert_eq!(SyncState { schema: before.schema.clone(), ..after }, before);
}

#[tokio::test]
async fn record_schema_on_a_resource_never_run_makes_its_row() {
    store.record_schema("p", "fresh", "[]").await.unwrap();
    let s = store.sync_state("p", "fresh").await.unwrap();
    assert_eq!((s.schema.as_deref(), s.cursor, s.listing_id), (Some("[]"), None, None));
}
```

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-server --test plugin_store` and `cargo test -p smithagents-server --lib store::tests::a_database_from_before_0018`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** the migration and the three functions. `set_plugin_vocabulary` is one `INSERT … ON CONFLICT (plugin_id) DO UPDATE` or one `DELETE` on the state database's writer. `record_schema` reads the plugin's epoch with the private `plugin_config_epoch` (the state database), as `restart_listing` does, then makes one write on the cache database: `INSERT INTO resource_sync (plugin_id, resource, schema, config_epoch) VALUES (?, ?, ?, <the plugin's epoch>) ON CONFLICT (plugin_id, resource) DO UPDATE SET schema = excluded.schema` (a row of an older epoch keeps its epoch, so it still reads as absent, as every row of that epoch does). `SyncState` derives what the assertion needs or the test compares member by member.
- [ ] **Step 4: Run** `cargo test -p smithagents-server --test plugin_store --test store_scaling` and the store's unit tests: all pass. fmt, clippy.
- [ ] **Step 5: The full check**, then commit: `feat(store): a table for each plugin's vocabulary overrides, and a schema written alone`.

---

### Task 4: The effective declaration, loaded at a start

**Files:**
- Create: `crates/server/src/plugins/manager/vocabulary.rs`
- Modify: `crates/server/src/plugins/manager.rs` (`Managed`, the start, `prepare_stored`, `read_stored`, `apply_declaration`, `build_managed`, `PluginManager::vocabulary`)
- Test: `crates/server/tests/plugin_manager.rs` (a new section, "Overrides")

**Interfaces:**
- Consumes: Task 1 (`with_overrides`, `override_notes`, `stored_schema`, `split_schema`), Task 2 (`VocabularyOverrides`, `PluginVocabulary`), Task 3 (`plugin_vocabulary`, `record_schema`).
- Produces:
  ```rust
  // vocabulary.rs
  /// A plugin's manifest as this daemon reads its records: the plugin's own, with the overrides
  /// that fit applied. `Debug` is not derived (it would print labels a person typed).
  pub(super) struct Effective {
      pub(super) overrides: VocabularyOverrides, // as stored, whole, even the entries not applied
      pub(super) manifest: Manifest,
      pub(super) not_honoured: Vec<String>,
      pub(super) notes: Vec<String>, // `manifest.override_notes(&effective)`, Decision 4
  }
  pub(super) const UNREADABLE_OVERRIDES: &str = "the stored overrides could not be read, so none is applied";
  impl Effective {
      /// Lenient: `Manifest::with_overrides`, each skipped entry a sentence of `not_honoured`, and
      /// `Manifest::override_notes` for `notes`.
      pub(super) fn new(manifest: &Manifest, overrides: VocabularyOverrides) -> Effective;
  }
  /// The stored overrides of `id` over `manifest`. Never fails: a row that does not parse, or a read
  /// that fails, applies nothing and is noted (`UNREADABLE_OVERRIDES`) and logged by plugin id only;
  /// skipped entries are logged as a count.
  pub(super) async fn load(store: &Store, id: &str, manifest: &Manifest) -> Effective;
  // manager.rs
  struct Managed { …, vocabulary: std::sync::Mutex<Arc<Effective>>, … }
  impl Managed { /// The effective declaration now; the lock is held only to clone the `Arc`.
      fn effective(&self) -> Arc<Effective>; } // poison: `unwrap_or_else(PoisonError::into_inner)`, as `live()`
  async fn apply_declaration(store: &Store, id: &str, declared: &ResourceDecl, effective: &ResourceDecl,
                             sync: &mut SyncState, now: DateTime<Utc>) -> Result<(), StoreError>;
  impl PluginManager {
      /// This daemon's overrides of plugin `id`, as stored, with what is not applied now and the notes.
      /// # Errors
      /// `UnknownPlugin`.
      pub fn vocabulary(&self, id: &str) -> Result<PluginVocabulary, ManagerError>;
  }
  ```
  `prepare_stored` and `read_stored` gain an `effective: &Manifest` parameter (the resources dropped at a start are still those the plugin's own manifest no longer declares); `build_managed` takes the `Effective`. The start calls `vocabulary::load` for each plugin before `prepare_stored`.

`apply_declaration`'s rule (Decision 6), the stored schema `None` reading as `""` as today:
```text
wanted = stored_schema(declared, effective)
stored == wanted                                  -> nothing
split_schema(stored).0 != declared.fingerprint()  -> rebuild_values(id, effective); restart_listing(id, kind, &wanted, now); read sync again  (as today, its log line unchanged)
otherwise                                         -> rebuild_values(id, effective); record_schema(id, kind, &wanted); sync.schema = Some(wanted)   (info line of the Texts table)
a failed rebuild                                  -> logged as today (the Texts table's error line for the overlay case), nothing else changes
```

- [ ] **Step 1: Write the failing tests** in `plugin_manager.rs`, under a new heading comment "Overrides". Constants: `ISSUE_FINGERPRINT` (Task 1's literal), `RISK: &str` (`{"resources":[{"kind":"issue","fields":[{"key":"risk","label":"Sekrit Risk","type":"enum","role":"health"}]}]}`), `RISK_OVERLAY` (`[{"key":"risk","type":"enum","filterable":true}]`), `RISK_NOTE` (`resource "issue" field "risk": matches no query by shape: its values carry no tone`). A helper `risky_pages(req) -> SyncPage`: `typed_pages`, with issue `a` carrying `"risk": "sekrit-high"` and `b` `"risk": "sekrit-low"` (so one run of `two_pages_a_run` leaves `issue` at the cursor "2" with four items).

```rust
#[tokio::test]
async fn a_plugin_without_overrides_keeps_its_stored_fingerprint() {
    // Review Focus 1: the literal, not `issue_fingerprint()`, so a change of form is seen.
    let env = env().await;
    let rt = Scripted::new(|req| ok(typed_pages(&req)));
    let m = env.start_cfg(vec![builtin(typed_manifest(), rt.runtime())], no_secrets(), two_pages_a_run()).await;
    m.run_due().await;
    assert_eq!(env.store.sync_state("typed", "issue").await.unwrap().schema.as_deref(), Some(ISSUE_FINGERPRINT));
    assert_eq!(m.vocabulary("typed").unwrap(), PluginVocabulary { overrides: VocabularyOverrides::default(), not_honoured: vec![], notes: vec![] });
    assert!(matches!(m.vocabulary("nope"), Err(ManagerError::UnknownPlugin)));
}

#[tokio::test]
async fn a_start_after_an_override_change_rebuilds_the_values_and_keeps_the_listing() {
    // Review Focus 1. Two pages stored, the cursor "2"; then overrides are written while the daemon
    // is stopped (as after a PUT whose rebuild did not finish).
    let env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env.start_cfg(vec![builtin(typed_manifest(), rt.runtime())], no_secrets(), two_pages_a_run()).await;
    m.run_due().await;
    m.shutdown().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(before.cursor.as_deref(), Some("2"));
    env.store.set_plugin_vocabulary("typed", Some(RISK), env.now()).await.unwrap();

    let gate = Arc::new(Semaphore::new(0));
    let m = env.start_cfg(vec![builtin(typed_manifest(), gated_pages(&gate).runtime())], no_secrets(), two_pages_a_run()).await;
    let after = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(after.schema.as_deref(), Some(format!("{ISSUE_FINGERPRINT}\n{RISK_OVERLAY}").as_str()));
    assert_eq!((after.cursor, after.listing_id, after.next_due_at), (before.cursor, before.listing_id, before.next_due_at));
    assert_eq!(env.store.distinct_values("typed", "issue", "risk", 10).await.unwrap(), (vec!["sekrit-high".to_string(), "sekrit-low".to_string()], false));
    let v = m.vocabulary("typed").unwrap();
    assert_eq!(v.overrides, serde_json::from_str(RISK).unwrap());
    assert_eq!((v.not_honoured, v.notes), (vec![], vec![RISK_NOTE.to_string()])); // Decision 4: said, not refused
    let lines = daemon_log_lines();
    assert!(lines.iter().any(|l| l.contains("plugin=typed") && l.contains("resource=issue") && l.contains("kept its listing")), "{lines:?}");
    // The label and the values are sentinels: no other line of the log can hold "sekrit".
    assert!(!lines.iter().any(|l| l.to_lowercase().contains("sekrit")), "{lines:?}");
}

#[tokio::test]
async fn a_changed_plugin_declaration_under_overrides_still_lists_again() {
    // The untyped version stores the issues with a cursor; the typed version starts with RISK stored.
    // The plugin's own fingerprint changed, so the listing restarts, and the schema holds the overlay.
    …
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.cursor, None);
    assert_eq!(state.schema.as_deref(), Some(format!("{ISSUE_FINGERPRINT}\n{RISK_OVERLAY}").as_str()));
}

#[tokio::test]
async fn a_start_skips_overrides_that_no_longer_fit_and_says_which() {
    // Review Focus 4: a resource the plugin no longer declares, a field whose manifest gives a role,
    // and one entry that fits.
    let stored = r#"{"resources":[{"kind":"gone","fields":[{"key":"team","label":"Team","type":"text"}]},{"kind":"issue","fields":[{"key":"plain","role":"body"},{"key":"team","label":"Team","type":"text"}]}]}"#;
    env.store.set_plugin_vocabulary("typed", Some(stored), env.now()).await.unwrap();
    let m = /* start the typed plugin */;
    let v = m.vocabulary("typed").unwrap();
    assert_eq!(v.overrides, serde_json::from_str(stored).unwrap()); // kept whole
    assert_eq!(v.not_honoured, [
        r#"resource "gone": the plugin declares no such resource"#,
        r#"resource "issue" field "plain": the manifest gives it a role already"#,
    ]);
    assert_eq!(status(&m, "typed").await.state, PluginState::Ready);
    assert!(daemon_log_lines().iter().any(|l| l.contains("plugin=typed") && l.contains("skipped=2")));
}

#[tokio::test]
async fn unreadable_stored_overrides_apply_nothing_and_say_so() {
    env.store.set_plugin_vocabulary("typed", Some("{not json, Sekrit"), env.now()).await.unwrap();
    let m = /* start the typed plugin */;
    assert_eq!(m.vocabulary("typed").unwrap(), PluginVocabulary {
        overrides: VocabularyOverrides::default(),
        not_honoured: vec!["the stored overrides could not be read, so none is applied".into()], notes: vec![] });
    assert_eq!(env.store.sync_state("typed", "issue").await.unwrap().schema.as_deref(), Some(ISSUE_FINGERPRINT));
    assert!(!daemon_log_lines().iter().any(|l| l.to_lowercase().contains("sekrit")));
}
```

(`logs()` is called first in each test that reads `daemon_log_lines()`, as the file's other tests do.)

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-server --test plugin_manager overrides` (or the test names). Expected: FAIL to compile (`vocabulary` unknown).
- [ ] **Step 3: Implement** as the Interfaces say. The start's existing log line for a restarted listing and its failure lines stay word for word; the overlay case gets the Texts table's lines. Nothing that reads records changes in this task (Task 5): until Task 6, no route writes an override, so between the two tasks a daemon reads records exactly as before.
- [ ] **Step 4: Run** `cargo test -p smithagents-server --test plugin_manager`: the new tests and every existing one pass (`a_changed_declaration_restarts_the_listing_and_rebuilds_the_values`, `an_unchanged_declaration_restarts_nothing`, `an_untyped_resource_without_a_stored_fingerprint_keeps_its_listing` and `a_failed_rebuild_keeps_the_stored_fingerprint_and_the_next_start_tries_again` unchanged). `cargo test -p smithagents-server --test vocabulary`. fmt, clippy.
- [ ] **Step 5: The full check**, then commit: `feat(plugins): a start loads this daemon's overrides and rebuilds only what they index`.

---

### Task 5: Every reader of records reads the effective declaration

**Files:**
- Modify: `crates/server/src/plugins/manager/status.rs` (`status`: the resources' `fields` from the effective manifest; everything else of the status, `tool_infos`, views, settings, actions and commands from the plugin's own), `crates/server/src/plugins/manager/run.rs` (`store_page` passes `&plugin.effective().manifest` to `Store::apply_page`, and `sweep` to `Store::delete_unseen`, each reading `effective()` after it holds `sync_writes`; `fetch` keeps `plugin.manifest.resource(kind)` for the command binding and `check_item`, and `redaction_for` keeps it for the command binding's redaction), `crates/server/src/plugins/manager.rs` (`PluginManager::items`, `values`, `ticket` and `monitor_inputs` read the effective resource; `monitor_inputs` keeps `plugin.manifest.monitors()` for `Declared`)
- Test: `crates/server/tests/plugin_manager.rs`

**Interfaces:**
- Consumes: Task 4's `Managed::effective`.
- Produces: no new name. After this task the functions that read the plugin's own resources (`manifest.resource(…)` or `manifest.resources()` on `plugin.manifest` or a `manifest` parameter) are exactly the own-manifest readers: `fetch` (the item check and the command binding), `redaction_for` (the command binding's redaction), `read_stored` and `prepare_stored` (the resources a start drops, and the rows it reads), `build_managed` and `persist_all` (kinds and intervals, which overrides never change), `provides` and `settle_state` (whether the plugin has resources). The readers of records name `effective()`: `items`, `values`, `ticket`, `monitor_inputs`, `store_page`, `sweep` and `status` (its resources' fields). A source scan in the test pins both lists.

- [ ] **Step 1: Write the failing tests.** A helper `start_with_overrides(env, json, pages)` writes the row, starts the typed plugin and runs it once. The overrides `READERS`: issue fields `[summary role body]`, `[repository role repository]`, `[risk label "Sekrit Risk" type "enum" role "health"]`, `[team label "Team" type "text"]`; and, at the resource's level (`values` sits beside `fields`, never under a field), `values` `[{"field": "status", "value": "triaged-by-robot", "category": "doing", "label": "Triaged"}]`. The pages: `typed_listing` of `fixture_issues()` with `a` given `"risk": "sekrit-high", "team": "sekrit-core"`, `b` `"risk": "sekrit-low"`, `c` `"risk": 5`, `d` `"team": ["x"]`.

```rust
#[tokio::test]
async fn the_status_shows_what_the_overrides_add() {
    let issue = resource(&status(&m, "typed").await, "issue").clone();
    let field = |k: &str| issue.fields.iter().find(|f| f.key == k).unwrap().clone();
    assert_eq!((field("team").label.as_str(), field("team").ty.as_str(), field("team").role.clone(), field("team").filterable),
               ("Team", "text", None, false));
    assert_eq!((field("risk").role.as_deref(), field("risk").filterable), (Some("health"), true));
    assert_eq!(field("summary").role.as_deref(), Some("body"));
    assert!(field("status").values.iter().any(|v| v.value == "triaged-by-robot" && v.category.as_deref() == Some("doing")));
    // The catalog reads the same status.
    let catalog = m.catalog().await;
    assert!(catalog.plugins.iter().any(|p| p.id == "typed" && p.resources.iter().any(|r| r.fields.iter().any(|f| f.key == "risk"))));
}

#[tokio::test]
async fn listings_filter_and_list_values_by_an_added_field() {
    assert_eq!(issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await, ["a"]);
    assert_eq!(m.values("typed", "issue", "risk").await.unwrap(), (vec!["sekrit-high".to_string(), "sekrit-low".to_string()], false));
    // A field the overrides do not index is not a filter.
    assert!(matches!(m.items("typed", "issue", filtered(json!({"team": ["sekrit-core"]}))).await, Err(ManagerError::InvalidFilter(_))));
}

#[tokio::test]
async fn a_value_that_does_not_fit_an_added_field_is_kept_and_reads_as_no_value() {
    // Review Focus 2: `c`'s risk is a number and `d`'s team a list.
    assert_eq!(issue_ids(&m, limit(50)).await.len(), 4);
    assert_eq!(resource(&status(&m, "typed").await, "issue").last_error, None);
    assert!(!issue_ids(&m, filtered(json!({"risk": ["5"]}))).await.contains(&"c".to_string()));
    let lines = daemon_log_lines();
    assert!(!lines.iter().any(|l| l.to_lowercase().contains("sekrit")), "{lines:?}");
}

#[tokio::test]
async fn a_ticket_reads_its_roles_from_the_overrides() {
    let t = m.ticket("typed", "issue", "a").await.unwrap();
    assert_eq!((t.body.as_deref(), t.repository.as_deref()), (Some("Crash on save"), Some("r1")));
}

#[tokio::test]
async fn the_monitors_read_the_added_roles() {
    let (watched, _) = m.monitor_inputs();
    let issue = watched.iter().find(|w| w.plugin_id == "typed" && w.decl.kind == "issue").unwrap();
    assert_eq!(issue.decl.role_field(Role::Health).unwrap().key, "risk");
    // `GET /v1/records` reads the same inputs: a shape filter on the `repository` role, which only
    // the override gives the typed issue, finds the two issues of `r1` (a `ref` condition is the id).
    let found = records_by_shape(&env.store, &watched, "ticket", Some(&json!({"repository": "r1"})),
                                 ShapeSort::Title(SortDir::Asc), 50, env.now()).await.unwrap();
    assert_eq!(found.records.iter().map(|r| r.item.id.as_str()).collect::<Vec<_>>(), ["a", "d"]);
    // Decision 4: `risk`'s values carry no tone, so a `health` condition matches no record (no error).
    // The issue is not left out (its `health` field is filterable): it is not read (`watch.rs`, `translate`'s `Ok(None)`).
    let found = records_by_shape(&env.store, &watched, "ticket", Some(&json!({"health": ["warn", "ok"]})),
                                 ShapeSort::Title(SortDir::Asc), 50, env.now()).await.unwrap();
    assert!(found.records.is_empty() && found.left_out.is_empty());
}

#[tokio::test]
async fn a_sweep_takes_a_record_out_of_an_added_field_s_values() {
    // A second complete listing without `a`.
    …
    assert!(issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await.is_empty());
}

#[test]
fn only_the_item_check_and_the_kinds_read_the_plugin_s_own_resources() {
    // Reads `src/plugins/manager.rs`, `src/plugins/manager/run.rs` and `src/plugins/manager/status.rs`
    // (as `vocabulary.rs` reads sources), cut into functions at each line whose code starts one
    // (`fn `, after any `pub…` and `async `; the name is what follows up to `(` or `<`), each
    // function's text read with every whitespace character removed: rustfmt splits
    // `plugin.manifest.resource(resource)` over three lines (`manager.rs`'s `items`, `values`,
    // `ticket`; `manifest.resources()` in `build_managed`; `run.rs`'s `redaction_for`), which a line
    // match misses. Each function in which `manifest.resource(` or `manifest.resources()` appears is
    // either an own-manifest reader (`fetch`, `redaction_for`, `read_stored`, `prepare_stored`,
    // `build_managed`, `persist_all`, `provides`, `settle_state`) or a reader of records (`items`,
    // `values`, `ticket`, `monitor_inputs`, `store_page`, `sweep`, `status`) whose text names
    // `effective()` (so `plugin.effective().manifest.resource(` counts as the effective one); every
    // reader of records names `effective()`; and `store_page` and `sweep`, which on `main` hand
    // `&plugin.manifest` whole to `Store::apply_page` and `Store::delete_unseen`, no longer hold
    // `&plugin.manifest`. `live.resource(` matches no pattern. (`commands.rs` and `actions/carry.rs`
    // count resources only, and are not read.)
}
```

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-server --test plugin_manager`. Expected: the new tests fail (the readers use the plugin's own manifest).
- [ ] **Step 3: Implement** the switch, one reader at a time. `status` takes `plugin.effective()` once per call. `items`, `values`, `ticket`: the resource from `plugin.effective().manifest.resource(resource)`, the `Arc` kept for the call (never a lock held across an await). `monitor_inputs`: the `Watched.decl` from the effective manifest, copied under the same short hold.
- [ ] **Step 4: Run** `cargo test -p smithagents-server --test plugin_manager --test plugin_api --test monitor_watch --test monitors_api --test plugin_e2e`: all pass, the existing ones unchanged. fmt, clippy.
- [ ] **Step 5: The full check**, then commit: `feat(plugins): listings, tickets, the status and the monitors read the overrides`.

---

### Task 6: Replacing a plugin's overrides

**Files:**
- Modify: `crates/server/src/plugins/manager/vocabulary.rs` (`PluginManager::set_vocabulary` and its helpers), `crates/server/src/plugins/manager.rs` (`ManagerError`: two variants, its `Debug`), `crates/server/src/api/error.rs` (`From<ManagerError> for ApiError`), `crates/server/src/api/plugins.rs` (the exhaustive match of `sync_plugin_resource`: both new variants answer as `Store` does there, an internal error, since a sync never makes them)
- Test: `crates/server/tests/plugin_manager.rs`

**Interfaces:**
- Consumes: Tasks 1, 3, 4, 5.
- Produces:
  ```rust
  pub enum ManagerError { …,
      /// A refused set of overrides: the first refusal's sentence (`OverrideError`'s), which names a
      /// resource and a field or a place, never a label or a value.
      #[error("{0}")] InvalidVocabulary(String),
      /// Saved and applied, but some resource's values could not be rebuilt.
      #[error("the overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them")]
      VocabularyNotRebuilt,
  }
  // api/error.rs: InvalidVocabulary(m) => 400 "invalid_vocabulary" m; VocabularyNotRebuilt => 500 "vocabulary_not_rebuilt" (its Display)
  impl PluginManager {
      /// Replaces this daemon's overrides of plugin `id` with `overrides` (an empty set removes them),
      /// rebuilds the stored values of each resource whose indexed fields change, and publishes
      /// `plugin_updated`. Lists nothing from the service.
      /// # Errors
      /// `UnknownPlugin`; `InvalidVocabulary` (nothing changed); `Store` when the row cannot be written
      /// (nothing changed); `VocabularyNotRebuilt` (Decision 7).
      pub async fn set_vocabulary(&self, id: &str, overrides: VocabularyOverrides) -> Result<PluginVocabulary, ManagerError>;
  }
  ```
  The flow is Decision 7's, split into helpers so no function passes about 100 lines:
  - `check`: the plugin, then `check_overrides` on `plugin.manifest`. Nothing is locked yet.
  - `set_vocabulary` takes `plugin.config_writes` **before** `store_row` and holds it until the swap and the publish are done; every step below runs under it.
  - `store_row`: `serde_json::to_string`, or `None` for `is_empty()`, then `set_plugin_vocabulary`.
  - `rebuild_changed`, under `sync_writes` (taken inside `config_writes`, the order `set_settings` and `repair` use), for each resource of the plugin's own manifest: `wanted = stored_schema(declared, new_effective_decl)` and `stored = Store::sync_state(…).schema`, `None` read as `""` (as `apply_declaration` reads it). When `stored != wanted`: `rebuild_values(id, new_effective_decl)`; then, **only when `split_schema(stored).0 == declared.fingerprint()`**, `record_schema(id, kind, &wanted)` and the live `sync.schema = Some(wanted)`; otherwise the stored schema is left for the next start (Decision 7's "Why" and "The empty cases": an untyped resource compares equal and records; a typed one with no schema, or an older first part, records nothing). A failure is logged with the Texts table's line, remembered, and the next resource goes on. Then the swap of `Managed.vocabulary`, still under `sync_writes`, which is then released.
  - Still under `config_writes`: `publish_status` (the event without fields, as every `plugin_updated`) and the `info` line (`plugin`, `rebuilt` count: the resources whose values were rebuilt). Then `config_writes` is released.
  The answer is `PluginVocabulary { overrides, not_honoured: vec![], notes }`, `notes` the new `Effective`'s (Decision 4). No sync is asked for (Decision 7).

- [ ] **Step 1: Write the failing tests.**

```rust
#[tokio::test]
async fn a_put_applies_at_once_and_keeps_every_cursor() {
    // Review Focus 1 and 2. Two pages of `risky_pages` stored, the cursor "2".
    logs();
    let mut env = env().await;
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env.start_cfg(vec![builtin(typed_manifest(), rt.runtime())], no_secrets(), two_pages_a_run()).await;
    m.run_due().await;
    let before = env.store.sync_state("typed", "issue").await.unwrap();
    env.drain(); // the events of the run
    let risk: VocabularyOverrides = serde_json::from_str(RISK).unwrap();

    let answer = m.set_vocabulary("typed", risk.clone()).await.unwrap();
    assert_eq!(answer, PluginVocabulary { overrides: risk.clone(), not_honoured: vec![], notes: vec![RISK_NOTE.to_string()] });
    assert_eq!(m.vocabulary("typed").unwrap(), answer);
    assert_eq!(env.store.plugin_vocabulary("typed").await.unwrap().map(|j| serde_json::from_str::<VocabularyOverrides>(&j).unwrap()), Some(risk));
    let after = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(after.schema.as_deref(), Some(format!("{ISSUE_FINGERPRINT}\n{RISK_OVERLAY}").as_str()));
    assert_eq!((after.cursor, after.listing_id), (before.cursor, before.listing_id));
    assert_eq!(issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await, ["a"]);
    // Decision 16: `plugin_updated` is published, without fields as every one is; the status
    // (what `GET /v1/plugins/{id}` answers) shows the new field.
    let drained = env.drain();
    let updated = updates(&drained, "typed");
    assert!(!updated.is_empty(), "{drained:?}");
    assert!(updated.iter().all(|s| s.resources.iter().all(|r| r.fields.is_empty())));
    assert!(resource(&status(&m, "typed").await, "issue").fields.iter().any(|f| f.key == "risk"));
    // The next run goes on from the stored cursor.
    env.advance(secs(60)).await;
    m.run_due().await;
    assert_eq!(issue_cursors(&rt).last().cloned().flatten().as_deref(), Some("2"));
    // The log: counts and ids only.
    let lines = daemon_log_lines();
    assert!(lines.iter().any(|l| l.contains("plugin=typed") && l.contains("vocabulary changed") && l.contains("rebuilt=1")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.to_lowercase().contains("sekrit")), "{lines:?}");
}

#[tokio::test]
async fn a_refused_put_changes_nothing() {
    // After the start (and its run), `env.drain()`: the start's own `plugin_updated` events are not the PUT's.
    env.drain();
    let bad: VocabularyOverrides = serde_json::from_str(r#"{"resources":[{"kind":"issue","fields":[{"key":"plain","role":"body"}]}]}"#).unwrap();
    match m.set_vocabulary("typed", bad).await {
        Err(ManagerError::InvalidVocabulary(s)) => assert_eq!(s, r#"resource "issue" field "plain": the manifest gives it a role already"#),
        other => panic!("{other:?}"),
    }
    assert_eq!(env.store.plugin_vocabulary("typed").await.unwrap(), None);
    assert!(updates(&env.drain(), "typed").is_empty());
    assert!(matches!(m.set_vocabulary("nope", VocabularyOverrides::default()).await, Err(ManagerError::UnknownPlugin)));
}

#[tokio::test]
async fn an_empty_put_removes_the_row_and_what_it_added() {
    m.set_vocabulary("typed", risk).await.unwrap();
    m.set_vocabulary("typed", VocabularyOverrides::default()).await.unwrap();
    assert_eq!(env.store.plugin_vocabulary("typed").await.unwrap(), None);
    assert_eq!(env.store.sync_state("typed", "issue").await.unwrap().schema.as_deref(), Some(ISSUE_FINGERPRINT));
    assert_eq!(env.store.distinct_values("typed", "issue", "risk", 10).await.unwrap().0, Vec::<String>::new());
    assert!(!resource(&status(&m, "typed").await, "issue").fields.iter().any(|f| f.key == "risk"));
    assert!(m.vocabulary("typed").unwrap().notes.is_empty());
}

#[tokio::test]
async fn a_page_fetched_before_a_put_and_stored_after_it_is_indexed_by_the_new_overrides() {
    // Review Focus 1: the plugin's answer is held at the gate; the PUT goes through; then the page lands.
    let gate = Arc::new(Semaphore::new(0));
    // … a runtime that answers `risky_pages`, its `issue` replies held by `gate` (as `gated` holds
    // them) and every other reply given at once: a run takes two resources at a time
    // (`max_concurrent_per_plugin`), so a gate on every reply could hold `issue` back unasked …
    let m2 = m.clone(); // `PluginManager` is `Clone`
    let run = tokio::spawn(async move { m2.run_due().await });
    until("the issue page is asked for", || !issue_cursors(&rt).is_empty()).await;
    m.set_vocabulary("typed", risk).await.unwrap();
    gate.add_permits(100);
    within("the run to end", run).await.unwrap();
    assert_eq!(issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await, ["a"]);
}

#[tokio::test]
async fn removing_an_override_leaves_a_monitor_on_it_not_evaluated() {
    // Review Focus 3, through `resolve`: the engine sees it at the resource's next sync (Decision 7).
    m.set_vocabulary("typed", risk).await.unwrap();
    let target = MonitorTarget::Resource { plugin_id: "typed".into(), resource: "issue".into() };
    let filter = json!({"risk": ["sekrit-high"]});
    assert_eq!(resolve(&target, &filter, &m.monitor_inputs().0).broken, None);
    m.set_vocabulary("typed", VocabularyOverrides::default()).await.unwrap();
    assert_eq!(resolve(&target, &filter, &m.monitor_inputs().0).broken,
               Some("the filter no longer fits the resource's fields, so the monitor is not evaluated"));
    assert!(matches!(m.items("typed", "issue", filtered(filter)).await, Err(ManagerError::InvalidFilter(_))));
}

#[tokio::test]
async fn a_put_whose_rebuild_fails_keeps_the_overrides_and_the_next_start_rebuilds_them() {
    // In the form of `a_failed_rebuild_keeps_the_stored_fingerprint_and_the_next_start_tries_again`:
    // a file store, `risky_pages` run (cursor "2"), then the trigger that refuses value rows, made
    // while the daemon runs (no run is in flight).
    logs();
    match m.set_vocabulary("typed", risk.clone()).await {
        Err(ManagerError::VocabularyNotRebuilt) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(m.vocabulary("typed").unwrap().overrides, risk);  // what GET answers is what is served
    assert!(env.store.plugin_vocabulary("typed").await.unwrap().is_some());
    assert_eq!(env.store.sync_state("typed", "issue").await.unwrap().schema.as_deref(), Some(ISSUE_FINGERPRINT));
    assert!(daemon_log_lines().iter().any(|l| l.contains("ERROR") && l.contains("plugin=typed") && l.contains("resource=issue") && l.contains("overrides changed")));
    m.shutdown().await;
    fs.cache_exec("DROP TRIGGER refuse_values").await;
    // The next start (a gated runtime: nothing is listed) rebuilds and keeps the cursor.
    let state = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.schema.as_deref(), Some(format!("{ISSUE_FINGERPRINT}\n{RISK_OVERLAY}").as_str()));
    assert_eq!(state.cursor.as_deref(), Some("2"));
}

#[tokio::test]
async fn a_put_under_a_changed_plugin_declaration_leaves_the_schema_to_the_next_start() {
    // Decision 7 (decision 169, W2), on a file store so a row can be reached with SQL. One run of
    // `risky_pages`: `issue` at the cursor "2", `branch` and `repository` listed whole (one empty page each).
    // Then three stored schemas, each read as `apply_declaration` reads it (`None` is ""):
    // - issue: an older fingerprint, as a start leaves it when the plugin's own declaration changed and
    //   its rebuild failed (`a_failed_rebuild_keeps_the_stored_fingerprint_and_the_next_start_tries_again`);
    //   written with `record_schema`;
    // - branch (typed: its parent `repository`): none (`UPDATE resource_sync SET schema = NULL WHERE
    //   plugin_id = 'typed' AND resource = 'branch'`), which `sync_state` gives exactly as for a missing row;
    // - repository: none, as every untyped resource's: it declares no fields, so its fingerprint is "".
    const OLDER_ISSUE: &str = r#"[{"key":"status","type":"enum","filterable":true}]"#;
    const STAGE_OVERLAY: &str = r#"[{"key":"stage","type":"enum","filterable":true}]"#;
    // RISK on `issue`, and `stage` (enum, role status) on `repository`.
    const RISK_AND_STAGE: &str = r#"{"resources":[{"kind":"issue","fields":[{"key":"risk","label":"Sekrit Risk","type":"enum","role":"health"}]},{"kind":"repository","fields":[{"key":"stage","label":"Stage","type":"enum","role":"status"}]}]}"#;
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let rt = Scripted::new(|req| ok(risky_pages(&req)));
    let m = env.start_cfg(vec![builtin(typed_manifest(), rt.runtime())], no_secrets(), two_pages_a_run()).await;
    m.run_due().await;
    env.store.record_schema("typed", "issue", OLDER_ISSUE).await.unwrap();
    fs.cache_exec("UPDATE resource_sync SET schema = NULL WHERE plugin_id = 'typed' AND resource = 'branch'").await;
    let repository_before = env.store.sync_state("typed", "repository").await.unwrap();
    assert_eq!(repository_before.schema, None);

    m.set_vocabulary("typed", serde_json::from_str(RISK_AND_STAGE).unwrap()).await.unwrap();
    // issue and branch: the values are rebuilt, and the stored schema is left for the next start.
    assert_eq!(env.store.sync_state("typed", "issue").await.unwrap().schema.as_deref(), Some(OLDER_ISSUE));
    assert_eq!(env.store.sync_state("typed", "branch").await.unwrap().schema, None);
    assert_eq!(issue_ids(&m, filtered(json!({"risk": ["sekrit-high"]}))).await, ["a"]);
    // repository: "" is its own fingerprint, so it records, and nothing else of its row changes.
    let repository = env.store.sync_state("typed", "repository").await.unwrap();
    assert_eq!(repository.schema, Some(format!("\n{STAGE_OVERLAY}")));
    assert_eq!(SyncState { schema: None, ..repository.clone() }, repository_before);
    m.shutdown().await;

    // The next start (gated: nothing is listed) applies Decision 6 in full: issue and branch restart
    // their listings, each recording its schema (which only a restart writes); repository keeps its listing.
    let gate = Arc::new(Semaphore::new(0));
    let _m = env.start_cfg(vec![builtin(typed_manifest(), gated_pages(&gate).runtime())], no_secrets(), two_pages_a_run()).await;
    let issue = env.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!((issue.cursor, issue.schema), (None, Some(format!("{ISSUE_FINGERPRINT}\n{RISK_OVERLAY}"))));
    assert_eq!(env.store.sync_state("typed", "branch").await.unwrap().schema,
               Some(typed_manifest().resource("branch").unwrap().fingerprint()));
    let again = env.store.sync_state("typed", "repository").await.unwrap();
    assert_eq!((again.schema, again.next_due_at), (repository.schema, repository.next_due_at));
}
```

(`resolve` and `MonitorTarget` are `smithagents_server::monitors::resolve` and `smithagents_core::monitor::MonitorTarget`; `Env::drain` returns the events published since its last call; `env` is `let mut env` where it is drained.)

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-server --test plugin_manager`. Expected: FAIL to compile (`set_vocabulary` unknown).
- [ ] **Step 3: Implement** as the Interfaces say.
- [ ] **Step 4: Run** `cargo test -p smithagents-server --test plugin_manager --test plugin_api`: all pass. fmt, clippy.
- [ ] **Step 5: The full check**, then commit: `feat(plugins): a plugin's overrides are replaced at once, and its values rebuilt without listing again`.

---

### Task 7: The vocabulary routes

**Files:**
- Modify: `crates/server/src/api/plugins.rs` (`MAX_VOCABULARY_BYTES`, `get_plugin_vocabulary`, `put_plugin_vocabulary`), `crates/server/src/api/mod.rs` (`.route("/v1/plugins/{id}/vocabulary", get(get_plugin_vocabulary).put(put_plugin_vocabulary))`, beside the settings route), the three generated files
- Test: `crates/server/tests/plugin_api.rs` (two tests, the new helper `oversized_body`, two rows of `every_plugin_route_needs_the_token`)

**Interfaces:**
- Consumes: Task 4's `vocabulary`, Task 6's `set_vocabulary`.
- Produces:
  ```rust
  /// The body of `PUT /v1/plugins/{id}/vocabulary` is at most this long.
  pub(super) const MAX_VOCABULARY_BYTES: usize = 64 * 1024;
  /// `GET /v1/plugins/{id}/vocabulary`: this daemon's overrides of the plugin.
  pub(super) async fn get_plugin_vocabulary(State(s): State<AppState>, ApiPath(id): ApiPath<String>) -> Result<Json<PluginVocabulary>, ApiError>;
  /// `PUT /v1/plugins/{id}/vocabulary`: replaces them; detached, as the settings' PUT is.
  pub(super) async fn put_plugin_vocabulary(State(s): State<AppState>, ApiPath(id): ApiPath<String>, ApiBytes(body): ApiBytes) -> Result<Json<PluginVocabulary>, ApiError>;
  ```
  `put_plugin_vocabulary`: over `MAX_VOCABULARY_BYTES`, 413 `payload_too_large` with the Texts table's sentence; `json_body::<VocabularyOverrides>`; then `detached(&s.tasks, async move { plugins.set_vocabulary(&id, overrides).await })`.

- [ ] **Step 1: Write the failing tests** over `typed_fixture()`:

```rust
#[tokio::test]
async fn vocabulary_round_trips_and_refuses_with_a_sentence() {
    let fx = typed_fixture().await;
    assert_eq!(get(&fx, "/v1/plugins/typed/vocabulary").await, json!({"overrides": {"resources": []}, "not_honoured": [], "notes": []}));
    let body = json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text", "role": "assignee"}],
        "values": [{"field": "status", "value": "triaged-by-robot", "category": "doing", "label": "Triaged"}]}]});
    let (status, answer) = fx.call(Method::PUT, "/v1/plugins/typed/vocabulary", Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, json!({"overrides": body, "not_honoured": [], "notes": []}));
    assert_eq!(get(&fx, "/v1/plugins/typed/vocabulary").await["overrides"], body);
    let plugin = get(&fx, "/v1/plugins/typed").await;
    assert!(resource(&plugin, "issue")["fields"].as_array().unwrap().iter().any(|f| f["key"] == "team" && f["role"] == "assignee"));

    let (s, b) = fx.call(Method::PUT, "/v1/plugins/typed/vocabulary",
        Some(json!({"resources": [{"kind": "issue", "fields": [{"key": "plain", "role": "body"}]}]}))).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_vocabulary");
    assert_eq!(b["message"], r#"resource "issue" field "plain": the manifest gives it a role already"#);
    let (s, b) = fx.call(Method::PUT, "/v1/plugins/typed/vocabulary", Some(json!({"resources": [{"kind": "issue", "feilds": []}]}))).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_request");
    let (s, b) = fx.call(Method::PUT, "/v1/plugins/nope/vocabulary", Some(json!({}))).await;
    assert_error(s, &b, StatusCode::NOT_FOUND, "plugin_not_found");
    let (s, b) = fx.call(Method::GET, "/v1/plugins/nope/vocabulary", None).await;
    assert_error(s, &b, StatusCode::NOT_FOUND, "plugin_not_found");
    // One byte over 64 KiB: a label-sized string inside a valid body.
    let (s, b) = fx.call_raw(Method::PUT, "/v1/plugins/typed/vocabulary", oversized_body(64 * 1024 + 1)).await;
    assert_error(s, &b, StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large");
    assert_eq!(b["message"], "overrides are at most 65536 bytes");
    // The earlier set is still the one served; an empty one removes it.
    assert_eq!(get(&fx, "/v1/plugins/typed/vocabulary").await["overrides"], body);
    let (s, _) = fx.call(Method::PUT, "/v1/plugins/typed/vocabulary", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(get(&fx, "/v1/plugins/typed/vocabulary").await["overrides"], json!({"resources": []}));
}

#[tokio::test]
async fn a_put_publishes_plugin_updated_and_the_status_route_shows_the_new_fields() {
    // Decision 16. After the PUT of the round-trip test's body, `fx.events_until` (as
    // `an_events_status_leaves_out_what_the_plugin_declares` reads them) sees a `plugin_updated` for
    // `typed` published after the PUT, whose resources carry no `fields` (as every one); then
    // `GET /v1/plugins/typed` shows the issue's `team` with the role `assignee`.
}
```

`oversized_body` is a new helper of `plugin_api.rs`: `fn oversized_body(len: usize) -> Option<String>` (as `call_raw` takes it), a body of exactly `len` bytes that parses as `VocabularyOverrides` (one field entry whose label is padded to the length), so the 413 comes from the size and not from the JSON. `every_plugin_route_needs_the_token` gains `(Method::GET, "/v1/plugins/fixture/vocabulary")` and `(Method::PUT, "/v1/plugins/fixture/vocabulary")`. (`crates/server/tests/route_tokens.rs` reads `routes()` itself and needs no edit.)

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-server --test plugin_api`. Expected: 404/405 where 200 is wanted.
- [ ] **Step 3: Implement** the handlers and the route; run `cargo run -p contractgen -- generate`, then `-- check` (exit 0).
- [ ] **Step 4: Run** `cargo test -p smithagents-server --test plugin_api --test route_tokens --test vocabulary` and `cargo test -p contractgen`: all pass. fmt, clippy.
- [ ] **Step 5: The full check**, then commit (with the generated files): `feat(api): GET and PUT a plugin's vocabulary overrides`.

---

### Task 8: Which agents and intents a record links to

**Files:**
- Create: `crates/server/src/record_links.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod record_links;`), `crates/server/src/repo_identity.rs` (`repos_named`, `repos_named_within`, reusing the private `names`), `crates/server/src/store/intents.rs` (`intents_from_record`)
- Test: `crates/server/src/repo_identity.rs`'s, `crates/server/src/store/intents.rs`'s and `crates/server/src/record_links.rs`'s `mod tests` (the last new, with its own git helpers and `agent_at`); `crates/server/tests/record_links.rs` (new)

**Interfaces:**
- Consumes: Task 2's `RecordLinks`; `Store::list_agents`, `Store::get_repo`, `git::origin_url`, `remote_identity`, `READS_AT_ONCE`, `REMOTE_READ_TIMEOUT`, `ALL_REMOTES_TIMEOUT`, `RecordRef`.
- Produces:
  ```rust
  // repo_identity.rs
  /// The ids of those of `repos` that have source control and whose `origin` names `identity`
  /// (compared whole), each remote read as `source_repo_for` reads them: at most `READS_AT_ONCE`
  /// at a time, each for at most `REMOTE_READ_TIMEOUT`, all within `ALL_REMOTES_TIMEOUT`; one not
  /// read in time, or not readable, is left out with a debug line naming its id only.
  pub async fn repos_named(repos: Vec<Repo>, identity: &str) -> BTreeSet<RepoId>;
  /// `repos_named`, each remote read for at most `limit` and all of them within `overall`.
  /// `pub(crate)`: `record_links::agent_links` calls it.
  pub(crate) async fn repos_named_within(repos: Vec<Repo>, identity: &str, limit: Duration, overall: Duration) -> BTreeSet<RepoId>;
  // store/intents.rs
  /// The ids of the intents made from `record` (`IntentOrigin::Record`), newest first, at most
  /// `limit`. A row whose origin does not parse matches nothing.
  /// # Errors
  /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on a read failure.
  pub async fn intents_from_record(&self, record: &RecordRef, limit: u32) -> Result<Vec<IntentId>, StoreError>;
  // record_links.rs
  pub const MAX_LINKS: usize = 20;
  /// The values of a record's linking roles, read by the manager (Task 9). `Debug` is by hand:
  /// which are set, never their text.
  #[derive(Clone, Default, PartialEq, Eq)]
  pub struct LinkKeys { pub worktree: Option<String>, pub repository: Option<String>, pub branch: Option<String> }
  /// This daemon's open agents and the intents `record` links to (Decision 9).
  /// # Errors
  /// [`StoreError`] when the agents, a repository or the intents cannot be read.
  pub async fn links(store: &Store, record: &RecordRef, keys: &LinkKeys) -> Result<RecordLinks, StoreError>;
  /// The agents part, with the remote reads' limits given (for this module's own test of the time
  /// limits: nothing is public only for a test).
  async fn agent_links(store: &Store, keys: &LinkKeys, limit: Duration, overall: Duration) -> Result<Vec<AgentId>, StoreError>;
  ```
  `intents_from_record`: one query, `SELECT id FROM intents WHERE origin_json IS NOT NULL AND CASE WHEN json_valid(origin_json) THEN json_extract(origin_json, '$.record.plugin_id') = ? AND json_extract(origin_json, '$.record.resource') = ? AND json_extract(origin_json, '$.record.id') = ? ELSE 0 END ORDER BY created_at DESC, id DESC LIMIT ?` (the guard keeps a malformed row from failing the query). `agent_links`: `list_agents(false)`; by worktree as Decision 9 says; by repository and branch, the candidates are the agents whose `branch` equals the record's, their repositories read once each by `get_repo` and handed to `repos_named_within` with the record's repository in lower case; the union, newest `created_at` first, at most `MAX_LINKS`. With no linking value the agents are not read.

- [ ] **Step 1: Write the failing tests.** In `repo_identity.rs`'s `mod tests`, with its `repo_dir`, `add`, `append_config` and the `mkfifo` stuck remote of `a_repository_whose_remote_does_not_answer_is_skipped_in_its_time`:

```rust
#[tokio::test]
async fn repos_named_keeps_the_repositories_whose_remote_names_the_identity() {
    // alpha (https://github.com/Octo/Alpha.git), beta (git@github.com:octo/alpha.git), gamma (another), a plain folder, and stuck.
    let named = repos_named_within(vec![alpha.clone(), beta.clone(), gamma, plain, stuck], "github.com/octo/alpha",
                                   Duration::from_secs(3), ALL_REMOTES_TIMEOUT).await;
    assert_eq!(named, BTreeSet::from([alpha.id, beta.id]));
    // the stuck one is skipped within its time, with a debug line naming its id only (as the existing test asserts)
}
```

In `store/intents.rs`'s `mod tests`, with its `intent` and `store_with_repo` helpers: `intents_made_from_a_record_are_found_newest_first` (three intents from `github/issue/#7` made in order, one from `#8`, one from feedback, one with no origin, and a row whose `origin_json` is set to `'{not json'` by SQL: the answer is the three, newest first; `limit` 2 gives the two newest; `#9` gives none).

In `crates/server/tests/record_links.rs` (a `Store::open_in_memory`, repositories made with `git init` and `git remote add origin <made-up address>` in a `TempDir`, and one helper `agent_at(repo_id, worktree: &Path, branch: Option<&str>) -> Agent` that writes the one `Agent` literal of this file). `repo_identity`'s helpers (`repo_dir`, `add`, `append_config`, the `mkfifo` remote) are private to its `mod tests`, so this file, and `record_links.rs`'s own `mod tests`, write their own, in the same form:

```rust
#[tokio::test]
async fn a_record_links_only_to_the_open_agents_it_names() {
    // Review Focus 5. widgets: origin https://github.com/octo-org/widgets.git; other: https://example.com/octo/alpha.
    // on_knob (widgets, branch "knob"), elsewhere (other, "knob"), closed (widgets, "knob", closed), in_place
    // (widgets, no branch, its worktree the repository's folder), by_path (other, "x", worktree <tmp>/wt/by-path).
    let record = RecordRef { plugin_id: "github".into(), resource: "pull_request".into(), id: "#8".into() };
    let keys = |w: Option<&str>, r: Option<&str>, b: Option<&str>| LinkKeys { worktree: w.map(Into::into), repository: r.map(Into::into), branch: b.map(Into::into) };
    // References first, so each future the closure makes borrows them and the closure can be called again.
    let (store, record) = (&store, &record);
    let agents = |k| async move { links(store, record, &k).await.unwrap().agents };
    assert_eq!(agents(keys(None, Some("GitHub.com/Octo-Org/Widgets"), Some("knob"))).await, [on_knob.id]);
    assert_eq!(agents(keys(None, Some("github.com/octo-org/widgets"), Some("Knob"))).await, Vec::<AgentId>::new());
    // Decision 17: the record's side is only lower-cased; the remote's side drops `.git`, the scheme and the user.
    for spelt in ["github.com/octo-org/widgets.git", "https://github.com/octo-org/widgets", "github.com/octo-org/widgets/", "www.github.com/octo-org/widgets"] {
        assert_eq!(agents(keys(None, Some(spelt), Some("knob"))).await, Vec::<AgentId>::new(), "{spelt}");
    }
    assert_eq!(agents(keys(None, Some("github.com/octo-org/widgets"), None)).await, Vec::<AgentId>::new());
    let wt = by_path.worktree_path.to_str().unwrap();
    assert_eq!(agents(keys(Some(wt), None, None)).await, [by_path.id]);
    assert_eq!(agents(keys(Some(&format!("{wt}/")), None, None)).await, [by_path.id]);
    for not_it in [&wt[..wt.len() - 1], &wt.to_uppercase(), "wt/by-path", &format!("{wt}/..")] {
        assert_eq!(agents(keys(Some(not_it), None, None)).await, Vec::<AgentId>::new(), "{not_it}");
    }
    // The agent working in place links by its folder only.
    assert_eq!(agents(keys(Some(widgets_dir), None, None)).await, [in_place.id]);
    assert_eq!(links(store, record, &LinkKeys::default()).await.unwrap(), RecordLinks { agents: vec![], intents: vec![] });
}

#[tokio::test]
async fn a_record_links_to_the_intents_made_from_it() {
    // Two intents with origin `record`, one with another record's: the two, newest first.
}

#[tokio::test]
async fn links_are_capped_newest_first() {
    // 25 open agents on one worktree path's record… (by repository and branch: 25 agents on "knob"
    // in widgets): 20 ids, the newest first.
}
```

And in `crates/server/src/record_links.rs`'s own `#[cfg(test)] mod tests` (it calls the private `agent_links`):

```rust
#[tokio::test]
async fn a_repository_whose_remote_does_not_answer_is_skipped_by_the_links() {
    // An agent on "knob" in a repository whose configuration includes a pipe nobody writes to, and
    // on_knob: `agent_links(&store, &keys, Duration::from_secs(3), ALL_REMOTES_TIMEOUT)` answers
    // [on_knob.id] well within 20 s.
}
```

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-server --test record_links` and the three modules' tests (`cargo test -p smithagents-server --lib repo_identity`, `store::intents`, `record_links`). Expected: FAIL to compile.
- [ ] **Step 3: Implement** as the Interfaces say. `LinkKeys`'s `Debug` prints `LinkKeys { worktree: set, repository: set, branch: none }`. No log line names a value of the record or a path; the debug line for a skipped remote is `repo_identity`'s own.
- [ ] **Step 4: Run** `cargo test -p smithagents-server --test record_links --lib` and `--test vocabulary`: all pass. fmt, clippy.
- [ ] **Step 5: The full check**, then commit: `feat(links): which of this daemon's agents and intents a stored record links to`.

---

### Task 9: The links route, and the two halves together

**Files:**
- Modify: `crates/server/src/plugins/manager.rs` (`PluginManager::link_keys`), `crates/server/src/api/plugins.rs` (`record_links_route`, `LINKS_QUERY`), `crates/server/src/api/mod.rs` (`.route("/v1/plugins/{id}/resources/{kind}/links", get(record_links_route))`, beside the values route), the three generated files
- Test: `crates/server/tests/plugin_api.rs`, `crates/server/tests/plugin_e2e.rs`

**Interfaces:**
- Consumes: Task 5's effective resource, Task 8's `LinkKeys` and `links`, `match_param` (`api/repos_agents.rs`), `MAX_RECORD_ID_BYTES`, `MAX_REPOSITORY_BYTES`, `MAX_BRANCH_BYTES`.
- Produces:
  ```rust
  impl PluginManager {
      /// The values of the `worktree`, `repository` and `branch` roles of the stored record `item` of
      /// `resource`, through this daemon's overrides, whatever the resource's shape and the plugin's
      /// state. A value is kept only when it is a non-empty string within its bound (a worktree:
      /// absolute and at most 4,096 bytes; a repository: `MAX_REPOSITORY_BYTES`, lower-cased; a branch:
      /// `MAX_BRANCH_BYTES`).
      /// # Errors
      /// `UnknownPlugin`, `UnknownResource`, `UnknownRecord`, `Store`.
      pub async fn link_keys(&self, id: &str, resource: &str, item: &str) -> Result<LinkKeys, ManagerError>;
  }
  pub(super) const LINKS_QUERY: &str = "the query must be item=<record id>";
  /// `GET /v1/plugins/{id}/resources/{kind}/links?item=`: the open agents and intents of this daemon
  /// the stored record links to.
  pub(super) async fn record_links_route(State(s): State<AppState>, ApiPath((id, kind)): ApiPath<(String, String)>, uri: Uri) -> Result<Json<RecordLinks>, ApiError>;
  ```
  The route reads `RecordLinksQuery` from the URI (a query that does not read: 400 `LINKS_QUERY`), `match_param(item, "item", MAX_RECORD_ID_BYTES)`, then `link_keys`, then `record_links::links` (a `StoreError` answers as `ManagerError::Store` does).

- [ ] **Step 1: Write the failing tests.** In `plugin_api.rs`, a plugin of the test's own, `linked` (`host = "in-process"`, built in), whose resource `effort` declares `place`, `repo` and `head` as `text` with no role, and whose `Plugin::sync` answers one complete page: `e1` with `place` = agent A's worktree, `e2` with `repo` = `example.com/octo/alpha` and `head` = `agent/b`, `e3` with none. Repository B (a `git init` with `origin` `https://example.com/octo/alpha.git`) and agents A and B are written into `fx.state.store` (`agent_at`, the one `Agent` literal of this file).

```rust
#[tokio::test]
async fn overrides_give_a_record_its_roles_and_its_links_follow() {
    let links = |id: &str| format!("/v1/plugins/linked/resources/effort/links?item={id}");
    // No role: no link.
    assert_eq!(get(&fx, &links("e1")).await, json!({"agents": [], "intents": []}));
    let (s, b) = fx.call(Method::PUT, "/v1/plugins/linked/vocabulary", Some(json!({"resources": [{"kind": "effort",
        "fields": [{"key": "place", "role": "worktree"}, {"key": "repo", "role": "repository"}, {"key": "head", "role": "branch"}]}]}))).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(get(&fx, &links("e1")).await["agents"], json!([a.id]));
    assert_eq!(get(&fx, &links("e2")).await["agents"], json!([b.id]));
    assert_eq!(get(&fx, &links("e3")).await["agents"], json!([]));
    // Taken away, the links go with it.
    fx.call(Method::PUT, "/v1/plugins/linked/vocabulary", Some(json!({}))).await;
    assert_eq!(get(&fx, &links("e2")).await["agents"], json!([]));
}

#[tokio::test]
async fn the_links_route_refuses_what_names_no_record() {
    for (uri, status, code) in [
        ("/v1/plugins/nope/resources/effort/links?item=e1", StatusCode::NOT_FOUND, "plugin_not_found"),
        ("/v1/plugins/linked/resources/nope/links?item=e1", StatusCode::NOT_FOUND, "resource_not_found"),
        ("/v1/plugins/linked/resources/effort/links?item=zz", StatusCode::NOT_FOUND, "record_not_found"),
        ("/v1/plugins/linked/resources/effort/links", StatusCode::BAD_REQUEST, "bad_request"),
        ("/v1/plugins/linked/resources/effort/links?item=", StatusCode::BAD_REQUEST, "bad_request"),
    ] { let (s, b) = get_status(&fx, uri).await; assert_error(s, &b, status, code); }
    let long = "x".repeat(4097);
    let (s, b) = get_status(&fx, &format!("/v1/plugins/linked/resources/effort/links?item={long}")).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_request");
    assert_eq!(b["message"], "item is at most 4096 bytes");
}
```

and `every_plugin_route_needs_the_token` gains `(Method::GET, "/v1/plugins/fixture/resources/items/links?item=x")`. In `plugin_e2e.rs`, over `github()` (the GitHub plugin's own manifest, which gives a pull request its `repository` and `branch` roles):

```rust
#[tokio::test]
async fn a_pull_request_links_to_the_agent_on_its_branch_and_an_issue_to_its_intent() {
    let gh = github().await;
    gh.synced().await;
    let tmp = TempDir::new().unwrap();
    let widgets = gh.repo(&tmp, "widgets", Some("https://github.com/octo-org/widgets.git")).await;
    let other = gh.repo(&tmp, "other", Some("https://github.com/octo/alpha.git")).await;
    // Three agents on the head branch of the fixture's open pull request 8 (`knob`): `on_knob` in
    // widgets (open), one in other, one in widgets closed. Written into the store, three `Agent`
    // literals (Decision 10(b) gives each B4's two members when B4 is on `main`).
    let pr = /* the stored id of pull request 8, read from the items route */;
    let answer = gh.get(&format!("/v1/plugins/github/resources/pull_request/links?item={}", percent(&pr))).await;
    assert_eq!(answer, json!({"agents": [on_knob.id], "intents": []}));
    let (status, intent) = gh.make_from_record(record_request("issue", &issue_1, &widgets["id"])).await;
    assert_eq!(status, StatusCode::CREATED, "{intent}");
    let answer = gh.get(&format!("/v1/plugins/github/resources/issue/links?item={}", percent(&issue_1))).await;
    assert_eq!(answer, json!({"agents": [], "intents": [intent["id"]]}));
    gh.assert_token_nowhere();
}
```

(The builder uses the `Github` fixture's own call helpers by the names it has; `issue_1` is the stored id of the fixture's issue 1, as the file's from-record tests read it.)

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-server --test plugin_api --test plugin_e2e`. Expected: 404 where 200 is wanted.
- [ ] **Step 3: Implement** `link_keys` (in the form of `ticket`, reading the effective resource), the handler and the route; `cargo run -p contractgen -- generate`, then `-- check`.
- [ ] **Step 4: Run** `cargo test -p smithagents-server --test plugin_api --test plugin_e2e --test route_tokens --test vocabulary` and `cargo test -p contractgen`: all pass. fmt, clippy.
- [ ] **Step 5: The full check**, then commit (with the generated files): `feat(api): the agents and intents a stored record links to`.

---

### Task 10: The client's calls

**Files:**
- Modify: `crates/client/src/api/plugins.rs`
- Test: `crates/client/tests/plugins.rs` (`a_client_lists_enables_syncs_and_reads_a_wasm_plugin`, which already starts a real daemon with every program flag)

**Interfaces:**
- Consumes: Tasks 2, 7 and 9.
- Produces:
  ```rust
  impl Client {
      /// This daemon's overrides of plugin `id`'s vocabulary, with what it does not apply now.
      ///
      /// # Errors
      ///
      /// [`ClientError::Api`] with the daemon's code (`plugin_not_found`);
      /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id, before any request; or a
      /// transport error.
      pub async fn plugin_vocabulary(&self, id: &str) -> Result<PluginVocabulary, ClientError>;
      /// Replaces them; an empty set removes them. The answer is as `plugin_vocabulary`'s; read the
      /// plugin's status again for its new fields.
      ///
      /// # Errors
      ///
      /// [`ClientError::Api`] with the daemon's code (`invalid_vocabulary` with the refusal's
      /// sentence, `plugin_not_found`, `payload_too_large`, `vocabulary_not_rebuilt`);
      /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id, before any request; or a
      /// transport error.
      pub async fn set_plugin_vocabulary(&self, id: &str, overrides: &VocabularyOverrides) -> Result<PluginVocabulary, ClientError>;
      /// The open agents and intents of this daemon the stored record `item` of `kind` links to.
      ///
      /// # Errors
      ///
      /// [`ClientError::Api`] with the daemon's code (`plugin_not_found`, `resource_not_found`,
      /// `record_not_found`, `bad_request`); [`ClientError::InvalidPathSegment`] for an empty, `.`
      /// or `..` id or kind, before any request; or a transport error.
      pub async fn record_links(&self, id: &str, kind: &str, item: &str) -> Result<RecordLinks, ClientError>;
  }
  ```
  The client's existing calls in this file have no `# Errors`; these three have one each, so `missing_errors_doc` stays at its count.
  `plugin_url(&[id, "vocabulary"], &[])` with `fetch_read` and, for the `PUT`, `fetch_mutation(self.http.put(url).json(overrides))`; `plugin_url(&[id, "resources", kind, "links"], &[("item", item)])` with `fetch_read` (the item travels encoded in the query, never in the path).

- [ ] **Step 1: Write the failing steps** at the end of `a_client_lists_enables_syncs_and_reads_a_wasm_plugin` (after the six items are stored), and in its loop over odd names:

```rust
assert_eq!(client.plugin_vocabulary("fixture-wasm").await.unwrap(), PluginVocabulary { overrides: VocabularyOverrides::default(), not_honoured: vec![], notes: vec![] });
let body: VocabularyOverrides = serde_json::from_value(json!({"resources": [{"kind": "items", "fields": [{"key": "note", "role": "body"}]}]})).unwrap();
assert_eq!(client.set_plugin_vocabulary("fixture-wasm", &body).await.unwrap().overrides, body);
let status = client.plugin("fixture-wasm").await.unwrap();
assert_eq!(status.resources[0].fields.iter().find(|f| f.key == "note").unwrap().role.as_deref(), Some("body"));
let bad: VocabularyOverrides = serde_json::from_value(json!({"resources": [{"kind": "items", "fields": [{"key": "note", "role": "mood"}]}]})).unwrap();
let refused = client.set_plugin_vocabulary("fixture-wasm", &bad).await.unwrap_err();
assert!(matches!(&refused, ClientError::Api { status: 400, code, .. } if code == "invalid_vocabulary"), "{refused:?}");
let links = client.record_links("fixture-wasm", "items", "item-1").await.unwrap();
assert!(links.agents.is_empty() && links.intents.is_empty());
// An id with a `/` or a `#` reaches the route whole.
let missing = client.record_links("fixture-wasm", "items", "a/b#c").await.unwrap_err();
assert!(matches!(&missing, ClientError::Api { status: 404, code, .. } if code == "record_not_found"), "{missing:?}");
client.set_plugin_vocabulary("fixture-wasm", &VocabularyOverrides::default()).await.unwrap();
// In the loop over odd names: `plugin_vocabulary(odd)` and `record_links("fixture-wasm", odd, "item-1")`
// go through `not_found` as the other calls do.
```

- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-client --test plugins`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** the three calls.
- [ ] **Step 4: Run** `cargo test -p smithagents-client --test plugins`: passes, no test daemon left running. fmt, clippy.
- [ ] **Step 5: The full check**, then commit: `feat(client): a plugin's vocabulary overrides and a record's links`.

---

### Task 11: The guide

**Files:**
- Modify: `docs/plugins.md`, `docs/workspaces.md`
- Test: the vocabulary tests that read the guides (`cargo test -p smithagents-app --test vocabulary`) and the server's (`cargo test -p smithagents-server --test vocabulary`), and the plugin protocol's two tests that parse the guide's `toml` blocks (`--test manifest --test monitors`)

**Interfaces:** none.

- [ ] **Step 1: Write** in `docs/plugins.md`:
  - Under "Typed fields, roles and shapes", after "When a declaration changes", a section `### Overrides of the vocabulary`: what an override can do and what it cannot (Decisions 2 to 5, in the guide's voice: a field is filterable only through the `status` or `health` role, and a resource holds each role once, so an override makes at most one field filterable on a ticket or a change, and none where the plugin declares `health` too; a field given `health` whose values carry no tone, as every added field's and added value's, can be filtered and watched in its own resource but matches no `health` condition of a query by shape, which `notes` says; a value entry's category counts only on the `status` field: a value of any other field, a `health` one included, still takes one, and nothing reads it), the body with the Texts table's example (`team`, `summary`'s `body`, `triaged-by-robot`), that **each runtime's daemon keeps its own overrides of each of its plugins, and a Workspace with two runtimes has two sets, one per runtime** (Decision 1: the app edits the runtime shown; nothing is copied from one runtime to another), that a change applies at once and lists nothing from the service again (the values of the fields it indexes are rebuilt from the stored records), that the plugin's status shows the new fields when read again (`plugin_updated` carries no fields: Decision 16), that a monitor sees a change at the resource's next sync (a `PUT` asks for none: Decision 7), that a value which does not fit an added field reads as "no value" and never stops a listing, that an entry a new version of the plugin no longer fits is kept and listed in `not_honoured`, and the limits (64 KiB, 64 fields, 8 filterable, 64 values, labels 1 to 128 characters). Its examples are fenced `json` blocks, never `toml`: `crates/plugin-protocol/tests/manifest.rs` expects exactly one ```` ```toml ```` block holding `host = "command"` in the guide, and `tests/monitors.rs` reads the `toml` blocks of `## Monitors and alerts`.
  - In "When a declaration changes", one sentence: a resource that carries an overlay is listed again once by an older build the daemon is downgraded to (Decision 6).
  - A section `### Links to agents and intents`: Decision 9 in the guide's voice (worktree compared as written; repository and branch; open agents only; intents made from the record; at most 20 of each; a container agent links by its repository and branch once its branch is pushed, after B4 is merged: write this clause only if B4 is on `main` when this task is built, else leave it to B4's merge).
  - In "The API", three rows after the settings rows:
    - `GET /v1/plugins/{id}/vocabulary` | This daemon's overrides of the plugin's vocabulary, as stored: `{"overrides": {"resources": [...]}, "not_honoured": [...], "notes": [...]}`, a sentence for each entry not applied now, and one for each applied entry that works only in part (a `health` field whose values carry no tone).
    - `PUT /v1/plugins/{id}/vocabulary` | Replaces them (at most 64 KiB; `{}` removes them) and answers as `GET`; applied at once, nothing listed again. 400 `invalid_vocabulary` with the first refusal's sentence; 500 `vocabulary_not_rebuilt` when the overrides are saved but the stored values could not be rebuilt (the next start does it).
    - `GET /v1/plugins/{id}/resources/{kind}/links?item=` | The open agents and the intents of this daemon the stored record links to: `{"agents": [...], "intents": [...]}`, ids, newest first, at most 20 each; 404 `record_not_found`; 400 `bad_request` for a missing or over-long `item` (4,096 bytes).
  - In "Not built yet", the item "The Workspace's overrides of the vocabulary (…), and links from records to agents and intents." becomes: "In the app: editing a plugin's overrides, and **Open agent** and **Open intent** in a record's detail (the daemon's side is built: [overrides of the vocabulary](#overrides-of-the-vocabulary), [links](#links-to-agents-and-intents)). An agent's own list of the records that link to it, links between two plugins' records, and writing one set of overrides to every runtime of a Workspace at once."
  - In the "Typed fields" paragraph that lists what reads categories, add the overrides.
- [ ] **Step 2: Write** in `docs/workspaces.md`, "What a new runtime's daemon starts without": a bullet **Overrides of a plugin's vocabulary.** Each daemon keeps its own; give them again with that runtime shown. And in "Not built / known gaps", the bullet "Nothing is carried over …" names overrides beside repositories, plugins and secrets.
- [ ] **Step 3: Run** `cargo test -p smithagents-app --test vocabulary`, `cargo test -p smithagents-server --test vocabulary` and `cargo test -p smithagents-plugin-protocol --test manifest --test monitors` (both read `docs/plugins.md`'s fenced blocks): pass. No home path, personal name or private repository in the text.
- [ ] **Step 4: The full check**, then commit: `docs(plugins): overrides of a plugin's vocabulary and a record's links`.

## After the last task

- The coordinator sets `PROTOCOL` once after `main` (with A2 plan 2 and B4 merged, whichever came first) is merged into the branch, keeps every history line, and generates the wire files again.
- Whichever of this plan and B4 plan 2 merges second applies Decision 10 (container agents out of the worktree comparison; `isolation`, `Folder` when `branch` is `None` else `Worktree`, and `delivery: None` on every `Agent` literal of `tests/record_links.rs`, `src/record_links.rs`'s `mod tests`, `plugin_api.rs` and the three of `plugin_e2e.rs`).
- Plan 2's brief starts from this plan's status note, Decisions 1, 9 and 14, and the client calls of Task 10.
