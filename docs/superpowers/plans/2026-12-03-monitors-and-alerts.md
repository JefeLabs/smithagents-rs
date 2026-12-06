# Monitors and Alerts, the Daemon's Side, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-05.** Written on 2026-12-03 against `feat/agent-program-seam` (head `03fdd42`), then refreshed against `main` at `b426656`, after the cleanup of 2026-12-04/05 (see "Changed by the refresh against `b426656`"), then corrected by the pre-flight's rulings (see "Changed by the pre-flight (rulings 3)"); not built. This is the FIRST of two plans for part D5 of the roadmap. It is the daemon's side: monitors from a manifest and a user's own, their evaluation, alerts and their history, muting, the records-by-shape route, the routes and events, the client's calls, `PROTOCOL` and the guide's daemon part. **The second plan is written after this one is built:** the app's side, namely the "Alerts" tool (open alerts and monitors; how the generic table draws them is that plan's to settle, see Decision 20), "Save this filter as a monitor" on every table, the monitor's editor, mute, enable and disable buttons, the status-bar message and the operating-system notification when `alert_raised` arrives, and a mark in an alert's tone on the rail entry of each tool that shows the watched resource. Prompt-based operations (D7) and a monitor's follow-ups are in neither plan.

**Goal:** The daemon keeps watching filters over its plugins' records. A plugin ships monitors in its manifest (`[[monitors]]`, off until turned on); a person adds their own (stored, over one resource or over a shape across every plugin). After each sync that stored something, and once a minute for what time decides, the daemon evaluates the monitors that watch what changed, opens an alert when a monitor leaves `ok`, recovers it when the condition no longer holds, keeps recovered alerts 30 days, honours a mute, and publishes `alert_raised`, `alert_recovered` and `monitor_updated`. Nothing needs a client open. A monitor changes nothing in any service and starts nothing.

**Architecture:** The declaration is plugin-protocol's (`monitors.rs`: `MonitorDecl`, the rules a manifest's monitor and a person's own share, and the message template), read through the encapsulated `Manifest` (`Manifest::monitors()`). The wire types and the three events are core's (`monitor.rs`, with the wire's own copies of the three small enums so that the `schema` feature can describe them), and the generated wire files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) are made again by `tools/contractgen`. The store gets migration `0014_monitors.sql` in the state database (`smithagents.db`) and `store/monitors.rs` (a person's monitors, each monitor's state, alerts with a partial unique index that lets one live alert exist per monitor and record), plus two queries in `store/plugins.rs` that read the plugin records where they are, in the plugin cache database (`smithagents-cache.db`), with the items listing's own SQL (`count_matching`, `matching_among`). A new `crate::monitors` module holds everything else: `sources` (what the daemon needs of its plugins, as a small trait the plugin manager implements, so tests give a fake), `watch` (what a monitor watches, and the roles-to-fields translation of a shape's filter), `eval` (one evaluation of one monitor, the rules of `each`, `count`, `for`, levels, `no_data`), `service` (the list of every monitor, create, change, enable, mute, the events), and `engine` (the one task that wakes on a sync's event, on the minute and on a change, started with a cancellation token and stopped by its handle, as `ProgramService::start` is). The daemon builds the service at start and hands it to the routes as an `AppState` member (`monitors: Option<MonitorService>`), as it hands the limits monitor and the programs service since the cleanup. The routes, the client's calls and the guide close the plan.

**Tech Stack:** Rust stable, edition 2021; serde and serde_json, chrono, thiserror, sqlx (SQLite), tokio (a paused clock in tests), tokio-util (`CancellationToken`), axum, schemars (core's optional `schema` feature, as today); **no new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`: 4.4 (the one filter grammar), 4.5 (shapes and roles; a query by shape lists categories for `status` and tones for `health`), 4.7 ("Monitors and alerts", all of it), 4.9 ("Contract and compatibility": monitors need no new contract version), 4.10 ("API and events"), 4.12 (the catalog describes monitors with their state), 7 (plan 5: this plan is its daemon half), 9 (calls 11, 12, 22, 23) and the owner's unanswered questions, whose picks stand: a monitor holds no standing approval, an automatic prompt-based operation is not held to `intent`. Read it before any task. Context: `docs/plugins.md` (typed fields, views and filters, actions, command plugins, the API) and the plans it builds on: `docs/superpowers/plans/2026-11-28-plugin-typed-data-and-tools.md` (D1: the store's filter, the catalog), `2026-11-30-plugin-actions.md` and `2026-12-02-plugin-actions-in-the-app.md` (D3), `2026-12-02-command-plugins.md` (D4: `plugins/workbrokr`, the stand-in `work` and `CopiedDaemon` this plan's end-to-end test reuses). What the cleanup of 2026-12-04/05 changed: `docs/superpowers/specs/2026-12-04-architecture-remediation-index.md`, above all Area 2 (the forward-compatible manifest), Area 4 (how the daemon wires its services), Area 9 (`WIRE_SCHEMA_HASH`, `tools/contractgen`) and the cleanup's E2 (the plugin cache database).

## Global Constraints

- **Words.** A **monitor** is a filter the daemon keeps watching (never "watcher" for this); an **alert** is a monitor, and for `each` a record, being out of `ok`; a **prompt-based operation** is D7's and is never mixed with a Workspace routine. A plugin's command-line program is a **command**; a **tool** is an entry on the app's icon rail. The daemon and the core never name a Workspace (the vocabulary test `crates/server/tests/vocabulary.rs` reads every line of both): every sentence says "this daemon". The older name "singularity" is never used. A daemon is never a runtime.
- **A monitor never needs a client open.** Evaluation, opening, recovering and keeping an alert are the daemon's alone. Nothing in the app is required for any of them.
- **A monitor changes nothing in any service and starts nothing:** no action, no prompt-based operation (D7), no agent, no process, no HTTP request. An alert is a record the daemon keeps and an event it publishes. A monitor's evaluation reads the store and writes only monitors, their state and alerts. A manifest's monitor can never carry a follow-up: `on_alert` is not a key of `[[monitors]]`, so the daemon (`Manifest::parse`) loads such a manifest with the key ignored and noted (`ManifestNote::UnknownField`, as every key it does not know since the cleanup's Area 2) and the packer (`Manifest::parse_strict`) refuses it; this plan's routes refuse one outright (`NewMonitor` takes no unknown key; `on_alert` arrives with D7).
- **Limits and data are each daemon's own.** A monitor watches the records of the daemon that holds it; nothing is summed or shared across runtimes.
- **What the daemon's log may hold.** A monitor and an alert are logged by id and kind, never by a record's id, title or field values, a filter's typed values, a message, a label, or a secret's value or text from `secrets.toml`. These types implement `Debug` by hand and print ids, kinds and counts only, and a test pins each: `Monitor`, `Alert`, `AlertRecord`, `NewMonitor`, `ShapeRecord` and `ShapeRecords` (task 2), `StoredMonitor` (task 3), `Resolved` and `WatchedFilter` (task 5). Two kinds of type keep a derived `Debug`: a manifest's declarations (`MonitorDecl`, `Declared`), as `ViewDecl` and every manifest type on `main` do, whose text is file text, never record text, and is never logged; and the client's `ShapeQuery` (and `AlertFilter`), which the daemon never logs. A new log line carries the monitor's id (a plugin's `<plugin>:<id>` or a person's UUID), a fixed reason and a number at most.
- **A migration file is immutable once committed.** This plan's is `crates/server/migrations/0014_monitors.sql` (decision 127: the cleanup took `0011` and `0012`, E1's program hold takes `0013`). Never edit or renumber `0001` to `0013`, nor anything in `crates/server/migrations_cache/`.
- **Two databases.** The monitors' own tables are state: they live in `smithagents.db` (`crates/server/migrations/`), read through `self.state.reader()` and written through `self.state.writer()` or `self.state.begin_write()`. The plugin records a monitor reads live in the plugin cache database `smithagents-cache.db` (`crates/server/migrations_cache/`), read through `self.cache.reader()` only: no task of this plan writes the cache or adds a migration to it.
- **Numbers.** `smithagents_core::PROTOCOL` is raised ONCE, in task 2, to one more than `main`'s at the time that task is built: `10` on `main` as it is now (`9`; E1's program hold does not raise it, decision 122). The coordinator sets it again after the final rebase. This plan builds beside E1 plan 4 (the program hold), each in its own worktree: whichever merges second regenerates the generated wire files over the merged `main` and sets `PROTOCOL` (for this plan: that `main`'s number plus one). The plugin contract version is NOT raised: the design (4.9) says monitors are declarations the host alone reads, so `CONTRACT_VERSION` (`crates/plugin-sdk`) stays `3` and a contract-1 plugin may declare them. Limits (restated where used): 16 monitors per plugin, 200 per daemon, a message of at most 256 characters, 500 alerts opened by one `each` monitor, 30 days of history.
- **Compatibility.** A manifest without `[[monitors]]` loads as today, and a daemon built before this plan loads a manifest with `[[monitors]]`, ignoring the table with a `ManifestNote::UnknownField` note. The new routes and events are additions; `PROTOCOL` goes up because an enum on the wire gains variants (the number rule in `crates/core/src/lib.rs`), so an older app is stopped by the number (and by `WIRE_SCHEMA_HASH`) as for every raise, and nothing it knew changes. A newer daemon's stored `monitors`, `monitor_state` and `alerts` tables are read by no older build (a build before 0014 refuses the database, as for every migration).
- **The wire.** A task that changes what goes over the wire (task 2: types, events, `PROTOCOL`; task 9: routes) makes the generated files again with `cargo run -p contractgen -- generate` (it writes `crates/core/wire-schema.json`, `web/src/generated/wire.ts` and `crates/server/tests/fixtures/wire_golden.json`), commits them with the task, and sees `cargo run -p contractgen -- check` exit 0. `WIRE_SCHEMA_HASH` follows from `wire-schema.json` by `crates/core/build.rs`; `crates/core/tests/wire_schema.rs` and `crates/server/tests/api.rs`' `health_reports_wire_schema_hash` pin that. On a merge conflict in a generated file, take either side and generate again. Every new type on the wire derives `schemars::JsonSchema` under core's `schema` feature, as its neighbours do. Never edit a generated file by hand; never run `node`.
- **The lints.** The Cargo workspace's clippy lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`, at `warn`; the gate fails on every other lint and keeps these six as warnings that main does not meet yet, printed as `clippy baseline warnings N`: this plan's code never raises N, and each task's report gives N before and after the task (`main`: 2955 at `2fb1406`; decision 129): code outside tests has no `.unwrap()` and no `.expect()`. `clippy.toml`'s `allow-unwrap-in-tests` covers only `#[test]` functions and `#[cfg(test)]` modules, not a free function in a `tests/` file (which is why `crates/client/tests/actions.rs`' `install_with_actions` counts in N on `main`): so a helper in a `tests/` file never calls `unwrap` or `expect`; it returns a `Result` the test unwraps, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or lives in a `#[cfg(test)] mod` of the file. This holds for a helper copied from `main`, whatever `main`'s does (several unwrap there: `plugin_store.rs`' `file_store` and `apply`, `plugin_manager.rs`' `env`, `env_on` and `Env::clock`, `install_with_actions`): the copy does not. Every public function that returns a `Result` has a `# Errors` section in its doc, and no new function is over about 100 lines (split it into named helpers). Five functions on `main` are already over 100 lines and each already counts once in N: `collect_unknown_fields`, `Manifest::parse` and `ManifestError::rule` (`manifest.rs`), `routes()` (`api/mod.rs`) and the daemon's `run()` (`crates/smithagentsd/src/main.rs`). This plan adds lines to them and leaves them as they are, unsplit: adding to a function already over the limit does not raise N. No `allow` of these lints. Every code block of this plan is written that way.
- **Tests.** The plugin manager's scripted runtimes and the store's own tests (an in-memory store, with the helpers of `crates/server/tests/plugin_store.rs` written again, not shared); a fake `Sources` for the monitors module; **a paused clock for everything that waits**: `tokio::time::pause()` called after the store is opened, with the blocking `freeze()` of `crates/server/tests/plugin_manager.rs` held for the whole test (SQLite answers from its own thread, and a paused clock with nothing else to run would jump to the next timer, the minute), then `tokio::time::advance`; never `#[tokio::test(start_paused = true)]` around a store; the wall clock a test passes in is a closure it sets; never a real wait, with one exception: task 10's `a_daemon_with_an_enabled_monitor_does_not_exit_idle`, which runs a real daemon process and must see it still up after its idle seconds, waits real time, bounded as `crates/client/tests/actions.rs`' `the_daemon_stays_up_while_a_run_runs` is (one sleep of twice the idle seconds for "still up"; polls every 50 ms, for at most a minute, for "exited"); never a real `gh`, `work`, `claude`, `agy`, `codex`, `mise` or `node`; no network beyond loopback; a daemon a test starts is given every stand-in flag (`--claude-bin`, `--agy-bin`, `--codex-bin`, and `--work-bin` where `work` matters) and runs under both guard switches (`SMITHAGENTS_NO_PROGRAM_LOOKUP=1` and `SMITHAGENTS_NO_MISE_INSTALL=1`, which `.cargo/config.toml` sets); never the real home; no screen capture, window listing, native dialog or app launch. A test that searches the log uses `crates/server/tests/common/logs.rs` (`logs()`, the test binary's one global capture).
- **The repository is public:** made-up values that look made up (`octo/alpha`, `checkout`); no personal names, emails, tokens or home-directory paths in code, tests, fixtures, comments or docs.
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, run in the foreground with the longest timeout available and judged by `cargo test exit 0` and the three other exits it prints (clippy, fmt, themegen), never by adding up pass counts. If it prints `GATE BUSY` (exit 75), another check was running: run the very same command again, as often as it says so. Three unclean runs in a row: stop and report BLOCKED. No test `smithagentsd` may be left running.
- **One commit per task**, message in the style of `git log` (`feat(protocol): …`), ending with the co-author trailer your session gives. Never push, never open a pull request.

## Review Focus

1. **An alert must not open or recover because of what the evaluation could not see.** An `each` monitor with more than 500 matching records opens alerts for 500 and then recovers nothing by absence: a record that dropped out of the first 500 is asked about by id (`matching_among`) before its alert recovers. A watched resource whose plugin is off, signed out or silent, or that has no successful sync recorded (the plugin cache emptied under open alerts), reads `no_data` and its open alerts stay open. A shape monitor with only some sources stale keeps the alerts of those sources and does not take its count. A resource whose listing is under way across runs (the cache emptied, or a plugin's first listing) recovers only an alert whose record is back and no longer matches, and a count over it, `at_least` or `at_most`, is not taken and keeps its level. Pinned in task 6 (`more_than_500_matches_open_500_alerts_and_recover_only_what_stopped_matching`, `a_stale_resource_reads_no_data_and_keeps_its_open_alerts`, `a_source_mid_listing_keeps_the_alerts_whose_records_are_not_back`, `a_shape_monitor_over_two_plugins_evaluates_the_one_it_can_and_names_the_other`).
2. **A restart, a repeated event or two evaluations at once must not make a second alert.** One live alert per monitor and record is enforced by the store's partial unique index, an evaluation runs one at a time, and a daemon that starts with open alerts neither raises them again nor forgets a `for` that was counting. Pinned in task 3 (`a_second_live_alert_for_one_record_is_refused_by_the_store`) and task 8 (`a_restart_keeps_open_alerts_and_publishes_nothing_for_them`).
3. **A mute is silence, not blindness.** A muted monitor or alert is still evaluated and keeps its state; it publishes no `alert_raised` and no `alert_recovered`; an unmute never announces what was opened in silence; a mute that ends is cleared by the minute. Pinned in task 7.
4. **A monitor over a shape must not guess.** `status` lists categories and `health` lists tones; a resource of that shape whose role field cannot be filtered is left out and the monitor's notes name it; a category no value of a resource has matches nothing there, not everything. Pinned in task 5.
5. **What the log learns.** No record text, filter value, label or message reaches the log, on a success or on any failure of an evaluation, and a daemon with an enabled monitor does not exit for idleness (a monitor that needs a client open is a failure even when it "works"). Pinned in task 7 (`debug_and_log_hold_ids_and_counts_only`) and task 10 (`a_daemon_with_an_enabled_monitor_does_not_exit_idle`, through a real daemon).

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **The item is split in two plans; this is the daemon's.** The design's item 5 is one plan of about twenty tasks. The daemon's side works and is testable with `curl` alone; the app's side needs it. *If wrong:* the app waits for the second plan.
2. **No new contract version** (re-checked against `main` at `b426656`: `CONTRACT_VERSION` is `3`, `MIN_CONTRACT_VERSION` `1`, and the protocol crate's own doc says the `Manifest` and its declarations "can grow without a new contract version"). Design 4.9 says monitors need none and a contract-1 plugin may declare them; nothing here changes `Item`, the WIT worlds or the plugin's functions. `[[monitors]]` is a manifest declaration the host reads. *If wrong:* nothing is refused: a daemon built before this plan loads a manifest with `[[monitors]]` and ignores the table with a `ManifestNote::UnknownField` note (the cleanup's Area 2 made unknown keys a note under `Manifest::parse`), so such a plugin runs there without its monitors.
3. **Ids.** A plugin's monitor is `<plugin id>:<monitor id>` (`github:review-waiting`; the monitor id matches `^[a-z][a-z0-9-]{0,31}$` and is unique in the plugin); a person's is a UUID the daemon makes. Both never change once shipped or made. A plugin's monitors start **disabled**; a person's own are enabled when created. *If wrong:* a flag at creation.
4. **A person's monitors are stored in the daemon's state database** (`smithagents.db`, migration `0014`; never in the plugin cache database, which the cleanup's E2 made re-syncable), not in a file: the design says "in the Workspace's settings on the daemon's host", and the settings of the other services (limits, agent defaults) are database rows too. *If wrong:* an import.
5. **When a monitor is evaluated.** (a) The engine subscribes to the event bus and, on `resource_synced` for a resource, evaluates every enabled monitor that watches it; on a lagged subscription it evaluates every enabled monitor; (b) once a minute it evaluates every enabled monitor whose condition depends on time (a filter with `older_than` or `newer_than`, or a `for`) and re-reads every enabled monitor's `no_data`; (c) the call that creates, changes or enables a monitor evaluates that monitor before it answers; (d) the daemon evaluates every enabled monitor once when it starts. Evaluations run one at a time. *If wrong:* a monitor is a minute late.
6. **`no_data` and what it does.** A watched resource has no data when its last successful sync is older than three intervals and at least 15 minutes (`max(3 × interval_secs, 900)` seconds), and when it has no successful sync recorded at all (`last_ok_at` is `None`: it never synced, or its rows in the plugin cache are gone; changed by the refresh, item 12). A monitor over a resource whose plugin is turned off, or cannot run, has no data too. While every resource a monitor watches has no data, the monitor is **not evaluated** (stale data must not open or recover anything), its `stale` mark is on, its open alerts stay open, and its state is the highest level among its open alerts, else `no_data`. A shape monitor with some resources stale and some not is evaluated over the rest and its notes name the stale ones; the alerts of the stale ones are kept as they are, and a `count` monitor with any stale resource takes no count and keeps its level (changed by the pre-flight, W9). A resource whose listing is under way across runs (`listing_id` set in the cache's `resource_sync`) is not stale, but its missing records are not taken as gone: an `each` alert over it recovers only when its record exists and no longer matches, and a count over it, whichever `compare`, is not taken and keeps its level and alert (changed by the pre-flight, W1, extended to `at_least` by the coordinator's ruling). *If wrong:* an alert stays open while its service is unreachable; the design's own sentence ("a plugin that needs sign-in cannot look healthy") is kept.
7. **At most 500 alerts opened by one `each` monitor.** The matching records are read in `updated_at` order, oldest first, 500 at most; past that the monitor's notes say `more than 500 records match; alerts are kept for the first 500`. An open alert whose record is not among them is asked about by id before it recovers (`matching_among`), so a cap never recovers or loses an alert. *If wrong:* a monitor that matches thousands of records alerts on the oldest 500.
8. **Level changes.** An open alert whose level rises (a `count` monitor from `warn` to `alert`) is updated and announced again with `alert_raised`; one whose level falls is updated and announced with `monitor_updated` only. A count monitor's alert level is recomputed at each evaluation. *If wrong:* a de-escalation is silent.
9. **A mute.** A mute is `until` a time or for ever; an alert is muted by its own mute or its monitor's. A muted alert is opened, kept, shown and recovered like any other, and publishes `monitor_updated` only: `alert_raised` and `alert_recovered` are published for an alert that is not muted at that moment, so a client that notifies from them notifies nobody for a muted one. An unmute announces nothing: an alert opened in silence is not new when the silence ends; `renotify` is the only thing that speaks again. A mute whose time has passed is cleared by the minute (`monitor_updated`). *If wrong:* a client that wants every change reads `monitor_updated` and `GET /v1/alerts`.
10. **Disabling or deleting a monitor.** Disabling recovers every live alert it holds (`recovered`, kept 30 days; `monitor_updated`, no `alert_recovered`: nobody's condition changed) and forgets what is pending; deleting removes the monitor, its state and its alerts. Enabling evaluates at once. *If wrong:* alerts of a disabled monitor stay as history.
11. **A message.** `message` is the design's text with `{field}` placeholders; the keys are the resource's declared field keys and `title`, `url`, `updated_at` and `id`, plus `count` for a `count` monitor (a `count` monitor takes only `count`). A value reads as its text; a number as its shortest form; a bool `true` or `false`; a datetime as RFC 3339 in UTC; an enum as its label; tags joined with `, `; an absent value as nothing. The result is cleaned and cut to 256 characters (`smithagents_core::text::line`). A brace that is not a whole `{key}` refuses the monitor (no escape). Without a `message`, an `each` alert says the record's title and a `count` alert says `<label>: <count>`. *If wrong:* a text a person reads differs from what they wrote.
12. **A `count` monitor's thresholds.** `compare = "at_least"` (the default): `alert` when the count is at or above `alert_at`, else `warn` when at or above `warn_at`, else `ok`; `compare = "at_most"`: `alert` at or below `alert_at`, else `warn` at or below `warn_at`. At least one threshold; when both, `warn_at <= alert_at` for `at_least` and `warn_at >= alert_at` for `at_most`. An `each` monitor takes a `level` and no thresholds; a `count` monitor takes thresholds and no `level`. *If wrong:* a manifest edit.
13. **`for` and `renotify` are `Span`s** (`10m`, `1d`: the filter grammar's own form). `for` makes the first alert wait: the condition must hold that long, counted from when the daemon first saw it (a pending alert is kept in the store, so a restart does not reset it); recovery has no `for`. `renotify` publishes `alert_raised` again, by the minute, for an open alert that is not muted and whose last notification is older than that. *If wrong:* a `for` restarts when a record leaves and returns, which is the stand-in the design calls it.
14. **The records-by-shape route has no paging.** `GET /v1/records?shape=&filter=&sort=&limit=` answers the first `limit` (1 to 200, 50 by default) records in `title` or `updated_at` order, `more: true` when others match, and `left_out` for each resource of that shape it could not filter; the design lets `sort` name roles, and this version does not (it is refused). A client that needs more reads one resource's items route. *If wrong:* a tile reads at most 200 records of a shape.
15. **A shape's filter is read with the roles' meaning.** Its keys are role names or `updated_at`; for each resource of the shape, `status` takes categories and becomes that field's values of those categories, `health` takes tones and becomes its declared values of those tones (a value a manifest did not list has no tone and never matches a tone), any other role becomes the field that has it, and the condition then goes through `Filter::parse` for that resource. A resource whose role field is absent or not filterable, or whose field takes another kind of condition, is left out, named with its reason. A resource with no value of a listed category contributes nothing, never everything. *If wrong:* one resource of a shape drops out of a monitor, named.
16. **The daemon does not exit for idleness while any monitor is enabled** (accepted: ruling 1). "Evaluation happens in the daemon … No client needs to be open" is false of a daemon that exits ten minutes after the app closes. The idle monitor's busy count gains the number of enabled monitors (as it holds for running agents, runs and installs). With none enabled nothing changes. The guide says it in its monitors section and in the sentences that list what keeps a daemon up (task 12). *If wrong:* a daemon with an enabled monitor runs until stopped, as one started with `--no-idle-exit`.
17. **The service is a member of `AppState`, built by the daemon at start** (refreshed per ruling 5). On `main` the daemon builds every service it starts with before the router and hands each over by construction: since the cleanup's Area 4 there is no setter (`set_limits`, `set_programs` and their `Mutex<Option<…>>` are gone), the limits monitor and the programs service are given to `AgentService::new` through `AgentServiceConfig` because a turn uses them, and `AppState` carries them as `limits: Option<LimitsMonitor>` and `programs: Option<ProgramService>` for the routes. No turn and no intent uses the monitors, so `AppState` alone gains `monitors: Option<MonitorService>` (task 8), the daemon sets it, and the routes answer `503 monitors_unavailable` where it is `None`; `AgentServiceConfig` is not touched. The service takes its plugin data through a trait, `Sources`, that `PluginManager` implements (the manager never holds the service), so no cycle and no test of this plan needs a running plugin. *Cost:* every `AppState { … }` literal (eleven test files and the daemon) gains `monitors: None` or the service. *If wrong:* a field moves.
18. **A plugin's status does not carry its monitors; the catalog and `GET /v1/monitors?plugin=` do** (accepted: ruling 2). A monitor has stored state and a `plugin_updated` event would have to carry it. *If wrong:* one more field on the status.
19. **History and orphans.** Recovered alerts are kept 30 days from their recovery. A monitor that no loaded manifest declares and no person made (a plugin that stopped loading) keeps its state and alerts and is hidden; both are removed when it has not been seen for 30 days (`seen_at`, renewed by every save of its row and, for every monitor still known, by each purge: changed by the pre-flight, W3). The purge runs on the engine's first minute, then whenever the wall clock is an hour past the last purge (changed by the pre-flight, W5). *If wrong:* a plugin broken for a month loses its monitors' enabled marks.
20. **How the app draws alerts and monitors as records is the second plan's** (accepted: ruling 3). The design says they are typed records the generic table draws; this plan serves them through their own routes and the catalog's `monitors`. *If wrong:* the second plan reads a different shape.
21. **A mute's end** is an RFC 3339 time in the future; without one it is for ever. *If wrong:* a bound is added.

## Changed by the refresh against `b426656`

Every decision, text and ruling above is kept except where an item below says otherwise. Twelve tasks before, twelve after, in the same order.

1. **The migration is `0014_monitors.sql`** (ruling 4, decision 127), in `crates/server/migrations/` (the state database), and its test is `a_database_from_before_0014_gains_the_tables_and_loses_nothing` in `store/mod.rs`' `mod tests`, filtered `< 14`, with that module's `insert_repo_as_before`/`insert_agent_as_before` (an action run is no longer written: no such helper exists). *Why:* the cleanup took `0011` and `0012`, E1 plan 4 takes `0013`. *Cost if wrong:* a renumber before the first build that opens a real home.
2. **`PROTOCOL` goes from `9` to `10`**, and the clause "`11` if E1's program hold merged first" is gone. *Why:* E1 plan 4 does not raise it (decision 122, its Decision 1). *Cost if wrong:* the coordinator sets the number after the rebase, as the constraint already says.
3. **Decision 2 re-checked: the contract version stays `3`** (not `2`), and its "if wrong" now says a daemon built before this plan loads `[[monitors]]` and ignores it with a note. *Why:* `CONTRACT_VERSION` is `3` in `crates/plugin-sdk` and the protocol crate's doc says manifest declarations grow without a contract raise; since the cleanup's Area 2 an unknown key is a `ManifestNote::UnknownField` under `Manifest::parse`, no longer a refusal. *Cost if wrong:* a contract raise, which the design (4.9) rules out.
4. **A manifest monitor's unknown key is noted, not refused, by the daemon** (Global Constraints; task 1): `MonitorDecl` loses `deny_unknown_fields` (keeps `#[non_exhaustive]`), `"monitors"` joins `collect_unknown_fields`' `TOP_KEYS` with an inspector of its twelve keys, and `on_alert` and `shape` load ignored with a note under `Manifest::parse` and are refused by `Manifest::parse_strict` (the packer). Task 1's two "not valid TOML" cases become `an_unknown_monitor_key_is_noted_and_refused_when_strict`. *Why:* every other table of the manifest works so on `main`; a lone strict table would break that rule and the packer already refuses. Nothing of an ignored key is honoured, so a manifest's monitor still starts nothing. *Cost if wrong:* `deny_unknown_fields` back on one struct, and the two cases back.
5. **`Manifest` is encapsulated on `main`**: the plan adds a private field and `Manifest::monitors()` (tests call `m.monitors()`), `RawManifest::monitors`, `check_monitors` in `monitors.rs` called after `actions::check_actions`, and a variant `MonitorFilterTooLong` (`FilterError` has no too-long variant). *Why:* the fields are private behind accessors since the cleanup. *Cost if wrong:* none beyond a rename.
6. **Core has its own wire copies of `MonitorKind`, `AlertLevel` and `Compare`** with `From` both ways, in place of `pub use smithagents_plugin_protocol::{…}`; every new wire type derives `schemars::JsonSchema` under the `schema` feature. *Why:* `tools/contractgen` describes the wire from core's `JsonSchema`, and the protocol crate has no schemars. *Cost if wrong:* three small enums and six `From`s too many.
7. **The wire's generated files are made again in tasks 2 and 9** (`cargo run -p contractgen -- generate`, then `check`), `collect_schemas` gains five entries (54 to 59), and `WIRE_SCHEMA_HASH` follows. *Why:* the cleanup's Area 9 pins the wire by those files and their hash. *Cost if wrong:* `check` fails and the gate with it.
8. **Task 2 touches the app**: the exhaustive `match`es over `EventKind` in `crates/app/src/model.rs` (`apply_event`, `false`) and `crates/app/src/shell_state/domains.rs` (`dispatch_all`, nothing) gain the three kinds. *Why:* without them the app does not compile; the draft's "the app reads nothing" holds (they do nothing). *Cost if wrong:* a conflict with `feat/several-runtimes` (item 22), resolved by keeping both arms.
9. **Paths moved**: `store.rs` is `store/mod.rs` and `store/plugins.rs`; `api.rs` is `api/mod.rs` plus a new `api/monitors.rs` (and the catalog's handler in `api/plugins.rs`); the client's calls are a new `crates/client/src/api/monitors.rs`; the daemon is `crates/smithagentsd/src/main.rs`; `crates/server/src/service/` is not touched. *Why:* the cleanup made them folders and the daemon its own crate. *Cost if wrong:* none.
10. **`StoreError::MonitorOverBound(&'static str)`** ("a monitor's or an alert's {0} is over its bound, so it is not stored") is added for the store's bounds (task 3). *Why:* `OverBound`'s sentence names action runs. *Cost if wrong:* one variant.
11. **Task 4 reads the plugin cache database**: `count_matching` and `matching_among` run on `self.cache.reader()` with `.persistent(false)`, and `push_where` is taken out of `list_items`, which keeps its FTS `MATCH` before it and its `q` and parent terms after it; the records-by-shape query and `each` evaluation use `list_items`' keyset paging. *Why:* the records moved to `smithagents-cache.db` (the cleanup's E2). *Cost if wrong:* the listing's tests (`plugin_store.rs`, `store_scaling.rs`) fail, and the extraction is undone.
12. **Decision 6: a resource with no successful sync recorded (`last_ok_at` `None`) has no data at once**, with a new note in the Texts table, `no data: the resource has not synced yet`; the "counts from when the monitor was enabled, or the daemon started if later" rule and `evaluate`'s and `is_stale`'s `enabled_since` are gone. *Why:* the plugin cache can now be emptied under open alerts (the upgrade's `0012` drop), and a resource's `resource_sync` row deleted (a repair of unreadable state, `reset_plugin_state`, which keeps the items; a resource the manifest no longer declares, `delete_resource`; a settings change does not delete it: reason corrected by the pre-flight, S16), and the old rule would have evaluated an empty cache for up to 15 minutes after a restart and recovered every `each` alert by absence, which Review Focus 1 forbids. *Cost if wrong:* a new plugin's monitors read `no data` until its first sync (minutes), which is true.
13. **Decision 17 (ruling 5): the service is an `AppState` member, `monitors: Option<MonitorService>`**, set by the daemon; there is no `AgentService::set_monitors` and `AgentServiceConfig` is untouched. *Why:* since the cleanup's Area 4 `main` has no setter injection; a service the daemon builds at start is handed over by construction, and `AppState` carries `limits` and `programs` for the routes so. *Cost:* eleven server test files gain `monitors: None` (task 8), listed under Files. *Cost if wrong:* a field moves.
14. **The engine follows `ProgramService::start`**: `MonitorService::start(&self, cancel: CancellationToken) -> MonitorEngine`, `MonitorEngine::shutdown().await` and abort on drop; `MonitorService::new(store, bus, sources)` (the wall clock is `Utc::now`) and `with_clock(…, clock)` for the tests; the daemon's wiring is one helper `start_monitors` in `main.rs`, started with `tasks.child_token()` and shut down beside `program_handle`. *Why:* how `main` starts and stops a background service now; no `chrono` closure in the daemon. *Cost if wrong:* a signature.
15. **Paused-clock tests use `plugin_manager.rs`' environment** (store opened, then `tokio::time::pause()`, then `freeze()`), never `#[tokio::test(start_paused = true)]`. *Why:* the store's pool has a connect timer of its own (that file's comment: "Opened before pausing"), and SQLite answers from its own thread, so a paused clock with nothing else to run jumps to the next timer (the engine's minute); `start_paused` pauses before the store opens. *Cost if wrong:* none (the pattern is `main`'s own).
16. **The daemon-process idle test moves to task 10** (`a_daemon_with_an_enabled_monitor_does_not_exit_idle` in `crates/client/tests/monitors.rs`, in the shape of `the_daemon_stays_up_while_a_run_runs`), and `crates/server/tests/monitors_idle.rs` is not written; Review Focus 5 names task 10. *Why:* it makes a monitor through the client's `create_monitor`, which task 10 adds, and the client's tests already start a real daemon. *Cost if wrong:* the test moves back with a raw HTTP call.
17. **The new lints** (Global Constraints, one line): every public function returning a `Result` in the plan's interface blocks gains `# Errors`, no code outside tests unwraps or expects, and the long functions are split by name (`check_monitors`, `evaluate`, the engine's loop, `records_by_shape`). *Why:* the workspace's clippy lints since the cleanup. *Cost if wrong:* the gate's clippy fails.
18. **The log test uses `crates/server/tests/common/logs.rs`** (`mod common;`, `common::logs::logs()`), not `crates/server/src/test_log.rs`. *Why:* `main`'s one capture per test binary; `test_log.rs` exists (`lib.rs`: `#[cfg(test)] mod test_log;`) but is the crate's own unit-test capture, which a file in `tests/` cannot reach (reason corrected by the pre-flight, S17). *Cost if wrong:* none.
19. **Task 11 names `main`'s helpers**: `CopiedDaemon::start(&[(PLUGIN_ID, MANIFEST)], Some(&work.command_path()))`, `StandIn::with_pages`/`page`, `sync_plugin_resource`, `wait_for_resource_synced`; GitHub's manifest test also passes `Manifest::parse_strict`. *Why:* real names. *Cost if wrong:* none.
20. **Task 12 also edits `docs/workspaces.md`** (the sentence listing what keeps a daemon up gains "no monitor turned on", ruling 1), says in the manifest section that an older daemon ignores `[[monitors]]` with a note, and pins its examples with `the_guides_monitor_examples_parse` in the shape of `the_guides_command_manifest_example_parses` (no `host = "command"` block, which that test counts). *Why:* ruling 1 names the idle-exit sentence, which is in `docs/workspaces.md` on `main`. *Cost if wrong:* one sentence.
21. **Decisions 16, 18 and 20 carry their rulings** (1, 2, 3: accepted); the Tech Stack names `tokio-util` and `schemars`, already dependencies. *Why:* the rulings. *Cost if wrong:* none.
22. **Files shared with `feat/several-runtimes`** (the app only; its diff from its merge base `7c81503`): `crates/app/src/shell_state/` (that branch edits `shell_state.rs`, which `main` split; this plan edits `shell_state/domains.rs`'s `dispatch_all`, task 2), `docs/plugins.md` (task 12) and `docs/workspaces.md` (task 12). `crates/app/src/model.rs` is not in its list. *Cost if wrong:* a conflict in the rebase, resolved by keeping both.
23. **Files shared with the other drafted plans**: only the program hold (E1 plan 4, `2026-12-03-the-program-hold.md`); the other drafts in `drafts/` are built. Shared: `crates/core/src/event.rs` (both edit its tests), `crates/server/src/lib.rs` (a `pub mod` each), `crates/server/src/store/mod.rs` (a `mod` each and a migration test each), `crates/server/src/api/mod.rs` (a route each; this plan also `AppState`), `crates/smithagentsd/src/main.rs` (both change `run()` and the idle closure), `crates/server/tests/api.rs`, `crates/server/tests/store_scaling.rs` (theirs `RunUsageRow` literals, this plan's `AppState` literal), `crates/server/tests/route_tokens.rs` (run by theirs, edited by this plan), `crates/server/tests/vocabulary.rs` (run by both), and the three generated wire files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`), which both regenerate: whichever merges second takes either side and generates again. *Cost if wrong:* a rebase conflict, mechanical in each.

## Changed by the pre-flight (rulings 3)

The pre-flight is `drafts/d5p1-preflight.md`; its rulings are `d5-rulings-3.md`, every one accepted. Each line names where it is applied.

- **B1.** `crates/server/src/plugins/mod.rs` re-exports `WallClock` without the `test-util` gate (a type alias; `start_with_clock` keeps its gate): task 7's Files and Consumes, the Files table. Task 8's `cargo test -p smithagentsd` stays.
- **B2.** `evaluate_enabled` and `minute` move from task 7's Produces to task 8's Produces and Files; task 7 keeps `evaluate_one`.
- **W1.** `Watched.listing` (`sync.listing_id.is_some()`, copied by `monitor_inputs`; task 5). Task 6: while a source is mid-listing an `each` alert recovers only if its record exists and no longer matches (`matching_among` without and with the filter), an `at_most` count keeps its level; test `a_source_mid_listing_keeps_the_alerts_whose_records_are_not_back`. Review Focus 1 and Decision 6 updated. No change to the manager's run.
- **W1, extended (the coordinator's ruling on the open question).** While any source a count monitor watches is mid-listing, the count is not taken whichever `compare` (`at_least` or `at_most`): the monitor keeps its level and alert, as for a stale source (a partial listing counts too few after the cache is emptied, too many before the sweep). Task 6's count rule and its mid-listing test (an `at_least` count with an open alert and a mid-listing source holding fewer records keeps the alert open); Review Focus 1 and Decision 6.
- **W2.** Global Constraints' lint line: a helper in a `tests/` file never calls `unwrap`/`expect` (a `Result`, `unwrap_or_else(|e| panic!(…))`, or a `#[cfg(test)] mod`), copies of `main`'s helpers included; each task's report gives `clippy baseline warnings` before and after (`main`: 2955 at `2fb1406`). It holds for every helper of every `tests/` file; tasks 1, 3, 4, 5, 6, 7, 8, 10 and 11 also say it where they name helpers.
- **W3.** `seen_at` is renewed by every `save_monitor_row` (the service sets it) and, for every known id, first in `purge_monitors`' transaction (task 3; the migration's comment); the purge test gains the renewed row. Decision 19 updated.
- **W4.** Task 7: `evaluated_at` and `seen_at` saved after every evaluation; `MonitorUpdated` only when something else changed. Task 8's first test asserts the first monitor's `evaluated_at` moved and the second's did not.
- **W5.** `FakeSources` takes the test's wall clock and keeps `last_ok_at` at it unless a test sets it (task 5); the purge runs on the first minute, then an hour of wall clock after the last (task 8's step (4) and `history_is_purged_on_the_first_minute_and_then_hourly`); renotify speaks for a stale monitor's open alert. Decision 19 updated.
- **W6.** Global Constraints' log line names the hand-written `Debug` types (`Monitor`, `Alert`, `AlertRecord`, `NewMonitor`, `ShapeRecord`, `ShapeRecords`, `StoredMonitor`, `Resolved`, `WatchedFilter`), each marked in tasks 2, 3 and 5; `MonitorDecl`, `Declared` and the client's `ShapeQuery` keep derived `Debug` (tasks 1, 5, 10).
- **W7.** Global Constraints' test line names its one real wait, task 10's idle test, bounded as `the_daemon_stays_up_while_a_run_runs`; task 10's step 1 says so.
- **W8.** Task 3: an unreadable `monitors`, `monitor_state` or `alerts` row is left out of a listing and logged by id with a fixed reason; a single-row read answers `StoreError::Corrupt("a stored monitor or alert cannot be read")`, never `super::corrupt(e)`; a test; the Texts table.
- **W9.** Task 6: only a read source's alerts may recover or be deleted; a `count` with any stale source takes no count and keeps its level; the shape test asserts the off plugin's alert stays open. Review Focus 1 and Decision 6 updated.
- **W10.** Task 7: `watching()` counts what `list(None)` shows enabled; a test that an enabled row of an unknown monitor counts 0; task 8's idle closure points at it.
- **S1.** Task 4: `push_where(sql: &mut QueryBuilder<Sqlite>, …)`.
- **S2.** Task 1: `RuleError` declared and checked in the order `EachNeedsALevel` … `UnknownPlaceholder`.
- **S3.** Task 1: the sentences' numbers "as `actions.rs` does" (a `macro_rules!` used by the constant and the sentence).
- **S4.** Task 1: every new `ManifestError` variant's `#[error]`, `RuleError`'s `Display` by hand; task 5: `ShapeError`'s `#[error]`s; task 7: `MonitorError`'s `Display` is its `message()`; task 9 and the Texts table: `invalid_sort` and `invalid_filter` for `GET /v1/records`.
- **S5.** Task 1: `MonitorFilterText { monitor }` and `filter_shows_as_text` (views' `shows_as_text` made `pub(crate)`); task 5's `check_target` makes the same check; the Texts table.
- **S6.** Global Constraints' lint line: `collect_unknown_fields`, `Manifest::parse`, `ManifestError::rule`, `routes()` and `run()` stay as they are; task 1's inspector is its own `fn inspect_monitors`; tasks 8 and 9 say so of `run()` and `routes()`.
- **S7.** Task 6: an evaluation keeps at most 8 notes, seven then `and <n> more`; task 3's bound of 8 stays; the Texts table.
- **S8.** The Texts table's partly stale note, `no data from <plugin id>:<resource> (<reason>)`; task 6 uses it.
- **S9.** Tasks 5 and 7: `check_target` refuses a filter over `MAX_FILTER_BYTES` as compact JSON, `the filter is longer than 4096 bytes`.
- **S10.** Task 2: core's `MonitorKind::as_str`; tasks 6 and 7 log `kind = kind.as_str()`.
- **S11.** Task 7: `alerts(&self, q: &AlertsQuery<'_>)`.
- **S12.** Task 10: `crates/client/src/lib.rs` re-exports `AlertFilter` and `ShapeQuery`.
- **S13.** Task 12: the guides' vocabulary test is `crates/app/tests/vocabulary.rs`; the server's reads source only; both run.
- **S14.** Task 3: `enabled_at` is kept; the migration's comment says the app may show it ("on since").
- **S15.** Task 5: `tests/common/monitors.rs` starts with `#![allow(dead_code)]`.
- **S16.** Task 5's step 3, task 6's no-data rule, refresh item 12 and task 12's guide: a settings change does not delete `resource_sync`; a repair (`reset_plugin_state`) or a resource no longer declared (`delete_resource`) does.
- **S17.** Refresh item 18's reason: `test_log.rs` exists, as the crate's `#[cfg(test)]` capture, unreachable from `tests/`.
- **S18.** Task 6: an `each` evaluation's matches are a set keyed by record key; the cap of 500 counts distinct records.
- **S19.** Tasks 10 and 11: each test that enables a monitor disables it before it ends.
- **The order of the second build.** This plan builds beside E1 plan 4 in its own worktree; whichever merges second regenerates the wire files and sets `PROTOCOL` (this plan: `main`'s number plus one). Global Constraints' Numbers line and task 2.

## Texts

Every sentence a person reads from this plan. The daemon says "this daemon", never a Workspace.

| Where | Text |
| --- | --- |
| `no_data` note | `no data: no successful sync for three intervals (at least 15 minutes)` |
| plugin off note | `no data: the plugin is turned off` |
| unusable note | `no data: the plugin cannot run` |
| never-synced note (added by the refresh, item 12) | `no data: the resource has not synced yet` |
| partly stale note (pre-flight S8), one per stale resource of a monitor that is evaluated over the rest | `no data from <plugin id>:<resource> (<reason>)`; the reason is the tail of its `no data` sentence: `no successful sync for three intervals (at least 15 minutes)`, `the plugin is turned off`, `the plugin cannot run` or `the resource has not synced yet` |
| more notes (pre-flight S7), the eighth note when there are more than eight | `and <n> more` |
| broken filter note | `the filter no longer fits the resource's fields, so the monitor is not evaluated` |
| unloaded resource note | `the plugin or resource it watches is not loaded` |
| left-out note | `left out: <plugin id>:<resource> (<reason>)`; reasons: `its <role> field is not filterable`, `it has no <role> field`, `its <role> field takes another kind of condition` |
| cap note | `more than 500 records match; alerts are kept for the first 500` |
| `invalid_monitor` (400) | the rule's sentence from task 1 (`RuleError`), or `the monitor names a resource that no plugin declares`, `the monitor names a shape this daemon does not know`, `a filter on a shape names roles: one key is not a role`, `the filter is not valid: <FilterError>` (it names a field key, never a value), `the filter holds a text that is blank or has a hidden character` (pre-flight S5), `the filter is longer than 4096 bytes` (pre-flight S9: as compact JSON), `the label must be 1 to 128 characters with no hidden characters` |
| manifest monitor refusals (task 1, pre-flight S4) | `the manifest declares more than 16 monitors`; `monitor id "<id>": use a lower-case letter, then up to 31 lower-case letters, digits or single '-', not ending in '-'`; `duplicate monitor id "<id>"`; `monitor "<id>": its resource is not one of the manifest's resources`; `monitor "<id>": where: <FilterError>`; `monitor "<id>": where holds a text that is blank or has a hidden character`; `monitor "<id>": where is longer than 4096 bytes as compact JSON`; `monitor "<id>": <the rule's sentence>` |
| `invalid_sort` (400, `GET /v1/records`; pre-flight S4) | `sort is title, title:desc, updated_at or updated_at:desc` |
| `invalid_filter` (400, `GET /v1/records`; pre-flight S4) | `ShapeError::BadFilter`'s sentence (`a filter on a shape names roles: one key is not a role`, or the `FilterError`'s, naming a field key), or `the filter is longer than 4096 bytes` |
| `invalid_shape` (400, `GET /v1/records`) | `no such shape` |
| a stored row that cannot be read (5xx, pre-flight W8) | `a stored monitor or alert cannot be read` (`StoreError::Corrupt`, a fixed text; the log line names the id only) |
| `monitor_limit` (409) | `this daemon already has 200 monitors` |
| `monitor_not_editable` (409) | `a monitor a plugin ships cannot be changed or deleted: turn it on or off, or mute it` |
| `monitor_not_found` (404) | `no such monitor` |
| `alert_not_found` (404) | `no such alert` |
| `invalid_mute` (400) | `a mute ends at a time in the future` |
| `monitors_unavailable` (503) | `this daemon does not run monitors` |
| default `each` message | the record's title |
| default `count` message | `<label>: <count>` |

## Files

| File | What |
| --- | --- |
| `crates/plugin-protocol/src/monitors.rs` (new), `views.rs` | `MonitorDecl`, `MonitorKind`, `AlertLevel`, `Compare`, `Rules`, `CheckedRules`, `RuleError`, `check_rules`, `message_keys`, `render_message`, `filter_shows_as_text`, `check_monitors`, the limits; `views.rs`' `shows_as_text` becomes `pub(crate)` |
| `crates/plugin-protocol/src/manifest.rs`, `lib.rs` | `Manifest`'s private `monitors` and `Manifest::monitors()`, `RawManifest::monitors`, the parse check (last, after `actions::check_actions`), the new `ManifestError` variants and their `rule()` arms, `[[monitors]]` in `collect_unknown_fields`. **Other branches edit these files**: this plan only adds, theirs is kept |
| `crates/core/src/monitor.rs` (new), `ids.rs`, `event.rs`, `plugin.rs`, `lib.rs` | `Monitor`, `NewMonitor`, `Alert`, `Mute`, `ShapeRecords`, the wire's `MonitorKind`, `AlertLevel`, `Compare`, `AlertId`, three events, `Catalog::monitors`, `PROTOCOL` |
| `tools/contractgen/src/lib.rs`; generated: `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json` | five new types in `collect_schemas`; the three files made again in tasks 2 and 9 |
| `crates/app/src/model.rs`, `crates/app/src/shell_state/domains.rs` | the two exhaustive `match`es over `EventKind` gain the three new kinds, doing nothing (task 2; the app draws them in the second plan) |
| `crates/server/migrations/0014_monitors.sql` (new), `crates/server/src/store/monitors.rs` (new), `store/mod.rs` | the state database's tables and their queries, `StoreError::MonitorOverBound`, the migration test |
| `crates/server/src/store/plugins.rs` | `push_where` taken out of `list_items`; `count_matching`, `matching_among` over the plugin cache |
| `crates/server/src/monitors/{mod,sources,watch,eval,service,engine}.rs` (new), `lib.rs` | the module |
| `crates/server/src/plugins/manager.rs` | one method, `monitor_inputs`, and the `Catalog` literal's `monitors: Vec::new()`. Other plans edit this file: additions only |
| `crates/server/src/plugins/mod.rs` | `pub use manager::WallClock;` loses its `#[cfg(feature = "test-util")]` (task 7, pre-flight B1); `start_with_clock` keeps its gate |
| `crates/server/src/api/mod.rs`, `api/monitors.rs` (new), `api/plugins.rs` | `AppState::monitors`, the routes, their handlers, the catalog's monitors |
| `crates/smithagentsd/src/main.rs` | `start_monitors`, the `AppState` member, the idle count, the engine's shutdown |
| `crates/client/src/api/monitors.rs` (new), `api/mod.rs`, `crates/client/src/lib.rs` | the calls, `AlertFilter`, `ShapeQuery` |
| `plugins/github/plugin.toml`, `plugins/github/tests/manifest.rs` | one shipped monitor |
| `crates/server/tests/{api,compression,feedback_api,feedback_github,feedback_idea,plugin_actions,plugin_api,plugin_e2e,route_tokens,secrets_api,store_scaling}.rs` | each `AppState { … }` literal gains `monitors: None` (task 8), nothing else |
| `crates/server/tests/monitor_store.rs`, `monitor_matching.rs`, `monitor_watch.rs`, `monitor_eval.rs`, `monitor_service.rs`, `monitor_engine.rs`, `monitors_api.rs`, `monitors_e2e.rs`, `tests/common/monitors.rs` (new), `crates/plugin-protocol/tests/monitors.rs`, `crates/client/tests/monitors.rs` | tests |
| `docs/plugins.md`, `docs/workspaces.md` | the guide; the one sentence that lists what keeps a daemon up |

---

### Task 1: The declaration

A manifest can declare monitors and a person's own monitor is checked by the same rules. Nothing runs yet: the daemon loads and ignores them.

**Files:**
- Create: `crates/plugin-protocol/src/monitors.rs`
- Modify: `crates/plugin-protocol/src/views.rs` (`fn shows_as_text` becomes `pub(crate) fn shows_as_text`, nothing else), `crates/plugin-protocol/src/manifest.rs` (`Manifest` gains a private field `monitors: Vec<MonitorDecl>` and the accessor `Manifest::monitors()`, beside `actions`/`actions()`; `RawManifest` gains `#[serde(default)] monitors`; `Manifest::parse` moves it over and calls the check; `ManifestError` and `ManifestError::rule`; `collect_unknown_fields`), `crates/plugin-protocol/src/lib.rs` (`mod monitors;`, the re-exports, and `MonitorDecl` in the crate doc's list of the declarations that grow without a new contract version)
- Test: `crates/plugin-protocol/tests/monitors.rs` (new), unit tests in `monitors.rs`

**Interfaces:**
- Produces:
  ```rust
  // monitors.rs, all re-exported from the crate root
  pub const MAX_MONITORS_PER_PLUGIN: usize = 16;
  pub const MAX_MESSAGE_TEMPLATE_CHARS: usize = 256;
  /// The members every item has that a message may name besides its declared fields.
  pub const MESSAGE_BUILT_INS: [&str; 4] = ["id", "title", "url", "updated_at"];
  pub const COUNT_KEY: &str = "count";

  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum MonitorKind { Each, Count }
  #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum AlertLevel { Warn, Alert }          // Warn < Alert
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum Compare { AtLeast, AtMost }

  /// `[[monitors]]`: over one resource of the plugin. Like every part of a
  /// manifest, it can gain fields: outside this crate one is made by parsing,
  /// not written out. A key it does not have is a `ManifestNote::UnknownField`
  /// under `Manifest::parse` and refused by `Manifest::parse_strict`, as for
  /// every table (no `deny_unknown_fields`). Its `Debug` is derived, as every
  /// manifest declaration's (`ViewDecl`'s): its text is file text, never record
  /// text, and is never logged (Global Constraints).
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[non_exhaustive]
  pub struct MonitorDecl {
      /// `^[a-z][a-z0-9-]{0,31}$` with no `--` and no trailing `-`, unique in the plugin.
      pub id: String,
      pub label: String,
      pub resource: String,
      #[serde(default, rename = "where")] pub filter: Option<Value>,
      pub kind: MonitorKind,
      #[serde(default)] pub level: Option<AlertLevel>,
      #[serde(default)] pub warn_at: Option<u32>,
      #[serde(default)] pub alert_at: Option<u32>,
      #[serde(default)] pub compare: Option<Compare>,
      #[serde(default, rename = "for")] pub hold: Option<String>,
      #[serde(default)] pub renotify: Option<String>,
      #[serde(default)] pub message: Option<String>,
  }

  /// The rules of a monitor, the same for a manifest's and a person's own.
  #[derive(Debug, Clone, Copy)]
  pub struct Rules<'a> {
      pub kind: MonitorKind, pub level: Option<AlertLevel>,
      pub warn_at: Option<u32>, pub alert_at: Option<u32>, pub compare: Option<Compare>,
      pub hold: Option<&'a str>, pub renotify: Option<&'a str>, pub message: Option<&'a str>,
  }
  /// What `check_rules` found fit: the spans in seconds, the compare resolved.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct CheckedRules { pub compare: Compare, pub hold_secs: Option<u64>, pub renotify_secs: Option<u64> }

  /// Declared in the order `check_rules` checks them.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  #[non_exhaustive]
  pub enum RuleError {
      EachNeedsALevel, EachTakesNoThresholds, CountTakesNoLevel, CountNeedsAThreshold,
      ThresholdsOutOfOrder, BadHold, BadRenotify, BadMessage, CountMessageKeys, UnknownPlaceholder,
  }
  impl RuleError { pub fn rule(self) -> &'static str }
  // Its Display is its rule(): `impl fmt::Display` by hand (`f.write_str(self.rule())`), and
  // `impl std::error::Error for RuleError {}`.

  /// `declared` are the resource's field keys (empty for a shape: only the built-ins).
  ///
  /// # Errors
  ///
  /// The first rule `rules` breaks, as its [`RuleError`], checked in the enum's
  /// order: `EachNeedsALevel`, `EachTakesNoThresholds`, `CountTakesNoLevel`,
  /// `CountNeedsAThreshold`, `ThresholdsOutOfOrder`, `BadHold`, `BadRenotify`,
  /// `BadMessage`, `CountMessageKeys`, `UnknownPlaceholder`.
  pub fn check_rules(rules: &Rules<'_>, declared: &[&str]) -> Result<CheckedRules, RuleError>;
  /// The `{key}`s of `template`.
  ///
  /// # Errors
  ///
  /// [`RuleError::BadMessage`] for a brace that is not a whole `{key}`
  /// (`^[a-z][a-z0-9_]{0,63}$`), or a template over 256 characters or holding a
  /// hidden character (`smithagents_plugin_sdk::text::hidden`).
  pub fn message_keys(template: &str) -> Result<Vec<&str>, RuleError>;
  /// `template` with each `{key}` replaced by `value(key)` (`None`: nothing), then
  /// made one line and cut by `smithagents_plugin_sdk::text::line(&text, MAX_MESSAGE_TEMPLATE_CHARS)`.
  pub fn render_message(template: &str, value: &dyn Fn(&str) -> Option<String>) -> String;
  /// Whether every text in a filter is shown text: none blank, none with a hidden
  /// character. The check a view's `where` gets (`views.rs`' `shows_as_text`, made
  /// `pub(crate)` and called here), for a person's filter too (task 5's `check_target`).
  pub fn filter_shows_as_text(raw: &Value) -> bool;
  /// The manifest's `[[monitors]]` against its own resources (step 3).
  pub(crate) fn check_monitors(m: &Manifest) -> Result<(), ManifestError>;

  // manifest.rs: a private field and its accessor, as `actions` / `actions()` are
  pub struct Manifest { /* as before, and */ monitors: Vec<MonitorDecl> }
  impl Manifest { pub fn monitors(&self) -> &[MonitorDecl] }
  // RawManifest gains `#[serde(default)] monitors: Vec<MonitorDecl>`.
  // ManifestError::BadMonitor { monitor: String, why: RuleError } and the variants named in step 3
  ```
  `MonitorKind`, `AlertLevel` and `Compare` are not `#[non_exhaustive]`: core's wire copies of them (task 2) convert both ways with exhaustive `match`es.
  The sentences of `RuleError::rule` (fixed, no value quoted; a number a sentence states is never written twice: as `actions.rs` does, a `macro_rules!` gives the literal, and both the constant and the sentence (through `concat!`) use the macro; a test restates them): `EachNeedsALevel` "an each monitor needs a level, warn or alert"; `EachTakesNoThresholds` "an each monitor takes no warn_at, alert_at or compare"; `CountNeedsAThreshold` "a count monitor needs warn_at, alert_at or both"; `CountTakesNoLevel` "a count monitor takes no level: its thresholds decide"; `ThresholdsOutOfOrder` "warn_at must come before alert_at: not above it for at_least, not below it for at_most"; `BadHold` "for is a span: 1 to 9999 followed by m, h, d or w"; `BadRenotify` "renotify is a span: 1 to 9999 followed by m, h, d or w"; `BadMessage` "a message is at most 256 characters, with no hidden character, and a brace is only ever part of a whole {key}"; `UnknownPlaceholder` "a message names a key the resource does not declare"; `CountMessageKeys` "a count monitor's message may only name {count}".

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/monitors.rs`. The base manifest is a constant (the typed fixture's shape: `issue` with an enum `status` role and `updated_at` filter); each case edits its text.

  ```rust
  const BASE: &str = r#"
  id = "tracker"
  name = "Tracker"
  version = "0.1.0"
  contract = 1
  host = "in-process"

  [[resources]]
  kind = "issue"
  label = "Issues"
  interval_secs = 300
  shape = "ticket"

  [[resources.fields]]
  key = "status"
  label = "Status"
  type = "enum"
  role = "status"
  values = [
    { value = "open", label = "Open", tone = "ok", category = "todo" },
    { value = "closed", label = "Closed", tone = "neutral", category = "done" },
  ]

  [[monitors]]
  id = "stale-issues"
  label = "Issues waiting over two days"
  resource = "issue"
  where = { status = ["open"], updated_at = { older_than = "2d" } }
  kind = "each"
  level = "warn"
  for = "10m"
  renotify = "1d"
  message = "{title} has waited since {updated_at}"
  "#;

  #[test]
  fn a_monitor_parses_and_a_manifest_without_monitors_is_as_it_was() {
      let m = Manifest::parse_strict(BASE).unwrap();
      assert_eq!(m.monitors().len(), 1);
      assert!(m.notes().is_empty(), "{:?}", m.notes());
      let d = &m.monitors()[0];
      assert_eq!((d.kind, d.level, d.hold.as_deref()), (MonitorKind::Each, Some(AlertLevel::Warn), Some("10m")));
      let without = BASE.split("[[monitors]]").next().unwrap();
      assert!(Manifest::parse(without).unwrap().monitors().is_empty());
  }

  /// A key `[[monitors]]` does not have is noted and ignored by the daemon's
  /// parse, and refused by the packer's: `shape` (a person's own monitor
  /// only) and `on_alert` (D7's) above all. The filter's own keys are field
  /// keys, never noted.
  #[test]
  fn an_unknown_monitor_key_is_noted_and_refused_when_strict() {
      for (key, path) in [("shape = \"ticket\"", "monitors[0].shape"), ("on_alert = \"triage\"", "monitors[0].on_alert")] {
          let text = BASE.replace("resource = \"issue\"", &format!("resource = \"issue\"\n{key}"));
          let m = Manifest::parse(&text).unwrap();
          assert_eq!(m.monitors().len(), 1);
          assert!(m.notes().iter().any(|n| matches!(n, ManifestNote::UnknownField { path: p } if p == path)), "{path}");
          assert!(matches!(Manifest::parse_strict(&text), Err(ManifestError::UnknownField { path: p }) if p == path));
      }
  }

  #[test]
  fn the_rules_resolve_the_spans_and_the_default_compare() {
      let rules = Rules { kind: MonitorKind::Count, level: None, warn_at: Some(3), alert_at: Some(10),
          compare: None, hold: Some("10m"), renotify: Some("1d"), message: Some("{count}") };
      assert_eq!(check_rules(&rules, &[]).unwrap(),
          CheckedRules { compare: Compare::AtLeast, hold_secs: Some(600), renotify_secs: Some(86_400) });
      let at_most = Rules { warn_at: Some(2), alert_at: Some(0), compare: Some(Compare::AtMost), ..rules };
      assert!(check_rules(&at_most, &[]).is_ok());
      let wrong = Rules { warn_at: Some(10), alert_at: Some(3), ..rules };
      assert_eq!(check_rules(&wrong, &[]), Err(RuleError::ThresholdsOutOfOrder));
  }

  #[test]
  fn a_wrong_declaration_is_refused_with_its_rule() {
      // (what to change in BASE, the rule's words)
      for (edit, rule) in [
          (replace("level = \"warn\"", ""), "needs a level"),
          (replace("kind = \"each\"", "kind = \"each\"\nwarn_at = 3"), "takes no warn_at"),
          (replace("kind = \"each\"", "kind = \"count\""), "takes no level"),
          (replace("for = \"10m\"", "for = \"10\""), "for is a span"),
          (replace("renotify = \"1d\"", "renotify = \"1 day\""), "renotify is a span"),
          (replace("{title}", "{nope}"), "key the resource does not declare"),
          (replace("{title}", "{title"), "a brace is only ever part of a whole {key}"),
          (replace("resource = \"issue\"", "resource = \"nope\""), "is not one of the manifest's resources"),
          (replace("status = [\"open\"]", "status = 3"), "filter"),                 // Filter::parse's sentence
          (replace("status = [\"open\"]", "nope = [\"x\"]"), "filter"),
          (add_monitor_with_same_id(), "duplicate monitor id"),
          (replace("id = \"stale-issues\"", "id = \"Stale\""), "monitor id"),
          (seventeen_monitors(), "more than 16 monitors"),
          (replace("label = \"Issues waiting over two days\"", "label = \"\""), "label"), // BadText's sentence
      ] {
          let err = Manifest::parse(&edit).unwrap_err();
          assert!(err.to_string().contains(rule) || err.rule().contains(rule), "{rule}: {err}");
      }
  }

  #[test]
  fn a_message_is_rendered_cleaned_and_cut() {
      let value = |k: &str| match k { "title" => Some("Fix\u{202e}it".to_owned()), "n" => Some("3".into()), _ => None };
      assert_eq!(render_message("{title}: {n}{gone}!", &value), "Fix it: 3!");
      let long = render_message(&"x".repeat(400), &value);
      assert_eq!(long.chars().count(), 256);
  }
  ```
  The test file's imports: `use smithagents_plugin_protocol::{check_rules, render_message, AlertLevel, CheckedRules, Compare, Manifest, ManifestError, ManifestNote, MonitorKind, Rules, RuleError};`, and its helpers `replace(from, to) -> String` (`BASE.replacen(from, to, 1)`, asserting `from` is in `BASE`), `add_monitor_with_same_id()` (BASE with the `[[monitors]]` table appended again) and `seventeen_monitors()` (BASE's resources with 17 tables `id = "m1"` … `"m17"`), written in the test file without `unwrap` or `expect` (Global Constraints: a helper in a `tests/` file is not covered by `clippy.toml`'s test allowance). Also, in `monitors.rs`' unit tests, `filter_shows_as_text` is false for `json!({"status": ["a\u{202e}b"]})` and for a blank text, and true for `json!({"status": ["open"]})`; and a manifest case whose `where` passes `Filter::parse` but holds a hidden character (a text condition on a text field the case adds to BASE) is refused as `MonitorFilterText`, "blank or has a hidden character". `message_keys("{a}{b_1}")` is `["a", "b_1"]`; `"{}"`, `"{A}"`, `"{a b}"`, `"}"` and a hidden character are `Err(BadMessage)`. In `monitors.rs`, `the_sentences_restate_their_constants` (as `actions.rs`'s test of that name: a sentence that states a number contains the constant's).

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-plugin-protocol --test monitors 2>&1 | head -30`. Expected: `unresolved import … MonitorKind`.

- [ ] **Step 3: Add the types, the rules and the checks.** In `manifest.rs`: the private field `monitors: Vec<MonitorDecl>` on `Manifest` and `#[serde(default)] monitors: Vec<MonitorDecl>` on `RawManifest`, `monitors: raw.monitors` in `parse`'s `Manifest { … }`, and `pub fn monitors(&self) -> &[MonitorDecl]` beside `actions()`. `Manifest::parse` calls `crate::monitors::check_monitors(&m)?` right after `actions::check_actions(&m)?` and before the unknown-field collection. `check_monitors` checks: at most 16; each `id` passes `is_dashed_name` and has 1 to 32 characters, and is unique; `label` passes `check_text(&d.label, MAX_LABEL_CHARS, || format!("monitors[{i}].label"))`; `resource` is `m.resource(&d.resource)`; the filter, when present, is `Filter::parse(raw, resource)`d, then `filter_shows_as_text(raw)` (as a view's: `MonitorFilterText`), then its compact JSON (`serde_json::to_string`) is at most `MAX_FILTER_BYTES` (a `FilterError` becomes the manifest error, which names the field key only); `check_rules` runs with the resource's declared field keys (a `count` monitor's `declared` is passed empty and `message_keys` must be `[count]` or empty; an `each` monitor's keys must be among `declared` and `MESSAGE_BUILT_INS`). Split `check_monitors` into one helper per monitor (`check_monitor(i, d, m)`) so neither is near 100 lines; nothing in it unwraps. New `ManifestError` variants, each with its `#[error]` and its `rule()` arm in the exhaustive `match` (no wildcard), worded as the views' are, quoting the monitor's id (the manifest's own name, as a view's error quotes the view's) and never a filter value:
  - `TooManyMonitors`: `#[error("the manifest declares more than {max} monitors", max = MAX_MONITORS_PER_PLUGIN)]`;
  - `BadMonitorId(String)`: `#[error("monitor id {0:?}: use a lower-case letter, then up to 31 lower-case letters, digits or single '-', not ending in '-'")]`;
  - `DuplicateMonitorId(String)`: `#[error("duplicate monitor id {0:?}")]`;
  - `MonitorResource { monitor: String }`: `#[error("monitor {monitor:?}: its resource is not one of the manifest's resources")]`;
  - `MonitorFilter { monitor: String, why: FilterError }`: `#[error("monitor {monitor:?}: where: {why}")]` (the `BadFilter` form);
  - `MonitorFilterText { monitor: String }`: `#[error("monitor {monitor:?}: where holds a text that is blank or has a hidden character")]` (the `BadFilterText` form);
  - `MonitorFilterTooLong { monitor: String }`: `#[error("monitor {monitor:?}: where is longer than {max} bytes as compact JSON", max = MAX_FILTER_BYTES)]` (`FilterError` has no such variant);
  - `BadMonitor { monitor: String, why: RuleError }`: `#[error("monitor {monitor:?}: {why}")]`.

  Their `rule()` arms, fixed sentences worded as the views' three filter arms are: `TooManyMonitors` "a manifest declares more than 16 monitors"; `BadMonitorId` "a monitor id is a lower-case letter, then up to 31 lower-case letters, digits or single '-'"; `DuplicateMonitorId` "two monitors of a manifest share an id"; `MonitorResource` "a monitor's resource is not one of the manifest's resources"; `MonitorFilter` "a monitor's filter is not valid"; `MonitorFilterText` "a monitor's filter holds blank text or hidden characters"; `MonitorFilterTooLong` "a monitor's filter is longer than 4096 bytes as compact JSON"; `BadMonitor` its `why.rule()`. (So step 1's two `"filter"` cases hold whatever `FilterError` says.) `ManifestError::rule` is already over 100 lines on `main` and stays as it is: the new arms are added, it is not split. In `collect_unknown_fields` (also over 100 lines on `main`, and also left as it is, as is `Manifest::parse`): `"monitors"` joins `TOP_KEYS`, and its arm calls a new `fn inspect_monitors(value: &toml::Value, prefix: &str, out: &mut Vec<String>)` (its own function, beside `inspect_icon` and `inspect_enum_values`, whose shape it has), which is `inspect_array(val, path, out, |t, p, out| inspect_table(t, p, &["id", "label", "resource", "where", "kind", "level", "warn_at", "alert_at", "compare", "for", "renotify", "message"], out, |_, _, _, _| {}))` (never descending into `where`, whose keys are field keys). So `shape` and `on_alert` load ignored and noted under `Manifest::parse` and are refused by `Manifest::parse_strict` and the packer (a shape and a follow-up are a person's own, and D7's). In `lib.rs`: `mod monitors;`, `pub use monitors::{…}` for every public item above, and `MonitorDecl` added to the crate doc's sentence on what grows without a new contract version.

- [ ] **Step 4: Run the new tests and the crate's** — `cargo test -p smithagents-plugin-protocol 2>&1 | tail -20`. Expected: all pass, the existing manifest tests untouched (`contract_must_be_supported` still passes: `CONTRACT_VERSION` is not raised).

- [ ] **Step 5: The full check, then commit.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Commit `feat(protocol): monitors in a manifest`.

---

### Task 2: The wire

The core gets the monitor and alert types, the three events and the number; the generated wire files are made again. Nothing publishes the events yet.

**Files:**
- Create: `crates/core/src/monitor.rs`
- Modify: `crates/core/src/ids.rs` (`AlertId`), `crates/core/src/event.rs` (three kinds, `TYPES`, `type_name`, the tests' `every_kind()`), `crates/core/src/plugin.rs` (`Catalog::monitors`), `crates/core/src/lib.rs` (`pub mod monitor;`, `PROTOCOL` and its history line), `crates/server/src/plugins/manager.rs` (the `Catalog { … }` literal in `PluginManager::catalog` gains `monitors: Vec::new()`), `tools/contractgen/src/lib.rs` (`collect_schemas`), `crates/app/src/model.rs` and `crates/app/src/shell_state/domains.rs` (the two exhaustive `match`es over `EventKind`)
- Regenerate (never by hand): `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`
- Test: unit tests in `monitor.rs` and `event.rs`; `crates/core/tests/wire_schema.rs` and `tools/contractgen`'s own tests run unchanged

**Interfaces:**
- Produces (all `Serialize, Deserialize, Clone, PartialEq` and `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`, every `DateTime<Utc>` field with `#[cfg_attr(feature = "schema", schemars(schema_with = "crate::schema_helpers::date_time"))]` and every `Option<DateTime<Utc>>` with `…::opt_date_time`, as in `plugin.rs`; `Debug` by hand where marked, which is `Monitor`, `Alert`, `AlertRecord`, `NewMonitor`, `ShapeRecord` and `ShapeRecords`, the Global Constraints' list; the others derive it, holding no record text and no filter):
  ```rust
  // ids.rs
  id_type!(
      /// Identifies an alert.
      AlertId
  );

  // monitor.rs: the wire's own copies of the protocol's three enums (the
  // protocol crate has no schemars), the same names on the wire, and `From`
  // both ways with exhaustive matches:
  // impl From<smithagents_plugin_protocol::MonitorKind> for MonitorKind, and back; the same for the other two.
  #[serde(rename_all = "snake_case")] pub enum MonitorKind { Each, Count }               // Copy, Eq, Hash
  impl MonitorKind { /// "each" or "count", for the server's log lines (a `MonitorKind` is not a `tracing::Value`).
                     pub fn as_str(self) -> &'static str }
  #[serde(rename_all = "snake_case")] pub enum AlertLevel { Warn, Alert }               // Copy, Eq, Ord: Warn < Alert
  #[serde(rename_all = "snake_case")] pub enum Compare { AtLeast, AtMost }              // Copy, Eq
  pub const MAX_MONITORS: usize = 200;

  #[serde(rename_all = "snake_case")] pub enum MonitorState { Ok, Warn, Alert, NoData }   // Copy, Eq
  #[serde(tag = "kind", rename_all = "snake_case")]
  pub enum MonitorOrigin { Plugin { plugin_id: String }, User }
  #[serde(tag = "by", rename_all = "snake_case")]
  pub enum MonitorTarget { Resource { plugin_id: String, resource: String }, Shape { shape: String } }

  /// A person's monitor as POST and PUT take it. Unknown keys are refused (`on_alert` is D7's).
  /// `Debug` by hand: the target's plugin id and resource or shape, kind and level; never the label, filter or message.
  #[serde(deny_unknown_fields)]
  pub struct NewMonitor {
      pub label: String, pub target: MonitorTarget,
      #[serde(default = "empty_filter")] pub filter: serde_json::Value,   // an object; {} is no condition
      pub kind: MonitorKind,
      #[serde(default)] pub level: Option<AlertLevel>,
      #[serde(default)] pub warn_at: Option<u32>, #[serde(default)] pub alert_at: Option<u32>,
      #[serde(default)] pub compare: Option<Compare>,
      #[serde(default)] pub hold_secs: Option<u64>, #[serde(default)] pub renotify_secs: Option<u64>,
      #[serde(default)] pub message: Option<String>,
  }

  /// A monitor as the routes and `monitor_updated` give it: what it is and what the daemon has found. `Debug` by hand: id, origin kind, kind, state, counts.
  pub struct Monitor {
      pub id: String, pub origin: MonitorOrigin, pub label: String, pub target: MonitorTarget,
      pub filter: serde_json::Value, pub kind: MonitorKind, pub level: Option<AlertLevel>,
      pub warn_at: Option<u32>, pub alert_at: Option<u32>, pub compare: Compare,
      pub hold_secs: Option<u64>, pub renotify_secs: Option<u64>, pub message: Option<String>,
      pub enabled: bool,
      /// A mute is in force now (set and not past its end).
      pub muted: bool, pub muted_until: Option<DateTime<Utc>>,
      pub state: MonitorState, pub state_since: Option<DateTime<Utc>>,
      /// Every resource it watches has no data (task 6, Decision 6).
      pub stale: bool, pub open_alerts: u32,
      /// Why it is not fully honoured or watching all it names: the sentences of the Texts table.
      pub notes: Vec<String>,
      pub evaluated_at: Option<DateTime<Utc>>,
  }

  #[serde(rename_all = "snake_case")] pub enum AlertState { Open, Recovered }
  /// The record an `each` alert is about. `Debug` by hand: the resource's address, never the id or title.
  pub struct AlertRecord { pub plugin_id: String, pub resource: String, pub id: String, pub title: String }
  /// `Debug` by hand: ids, level and state.
  pub struct Alert {
      pub id: AlertId, pub monitor_id: String, pub level: AlertLevel, pub state: AlertState,
      pub record: Option<AlertRecord>, pub message: String,
      pub opened_at: DateTime<Utc>, pub recovered_at: Option<DateTime<Utc>>,
      pub muted: bool, pub muted_until: Option<DateTime<Utc>>, pub notified_at: Option<DateTime<Utc>>,
  }
  /// The body of a mute: no `until` is for ever.
  #[serde(deny_unknown_fields)] pub struct Mute { #[serde(default)] pub until: Option<DateTime<Utc>> }

  /// `GET /v1/records`. `Debug` by hand: the plugin id and resource, never the item (its derived `Debug` prints the title and values).
  pub struct ShapeRecord { pub plugin_id: String, pub resource: String, pub item: crate::plugin::ResourceItem }
  pub struct LeftOut { pub plugin_id: String, pub resource: String, pub reason: String }
  /// `Debug` by hand: the number of records, `more` and `left_out`.
  pub struct ShapeRecords { pub records: Vec<ShapeRecord>, pub more: bool, pub left_out: Vec<LeftOut> }

  // event.rs: EventKind gains
  AlertRaised(Alert), AlertRecovered(Alert), MonitorUpdated(Monitor),
  // TYPES: [&'static str; 16] gains "alert_raised", "alert_recovered", "monitor_updated"; type_name too.
  // plugin.rs: Catalog gains #[serde(default)] pub monitors: Vec<Monitor>.

  // tools/contractgen/src/lib.rs, collect_schemas: the entries array goes from 54 to 59, in its
  // alphabetical places: ("Alert", schema_entry::<Alert>()), ("Monitor", …), ("Mute", …),
  // ("NewMonitor", …), ("ShapeRecords", …), with their `use smithagents_core::monitor::{…}`.

  // crates/app/src/model.rs, apply_event: the app shows no monitor yet (the second plan's)
  EventKind::AlertRaised(_) | EventKind::AlertRecovered(_) | EventKind::MonitorUpdated(_) => false,
  // crates/app/src/shell_state/domains.rs, dispatch_all: joins the arm that does nothing
  | EventKind::AlertRaised(_) | EventKind::AlertRecovered(_) | EventKind::MonitorUpdated(_) => {}
  ```
- `PROTOCOL`: set to `main`'s plus one (`10`; E1's program hold does not raise it; if E1 plan 4, built beside this plan in its own worktree, merges first, this plan, merging second, regenerates the wire files over the merged `main` and sets `PROTOCOL` to that `main`'s number plus one) and append to the history comment in `lib.rs`: `10: monitors and alerts: their routes, the catalog's monitors and the events alert_raised, alert_recovered and monitor_updated.`

- [ ] **Step 1: Write the failing tests.** In `event.rs`'s `every_kind()` add one event of each new kind with its exact pinned JSON, as the neighbours do (`{"type":"alert_raised","data":{"id":"…","monitor_id":"github:review-waiting","level":"warn","state":"open","record":{…},"message":"…","opened_at":"…","recovered_at":null,"muted":false,"muted_until":null,"notified_at":null}}`; a `Monitor` event with `"state":"no_data"`); the existing `every_kind_has_its_pinned_json_and_round_trips` and `types_lists_exactly_the_type_of_every_kind` then cover them. In `monitor.rs`:

  ```rust
  #[test]
  fn a_new_monitor_refuses_an_unknown_key_and_defaults_its_filter() {
      let ok: NewMonitor = serde_json::from_str(
          r#"{"label":"Open","target":{"by":"shape","shape":"ticket"},"kind":"count","alert_at":5}"#).unwrap();
      assert_eq!(ok.filter, serde_json::json!({}));
      assert!(serde_json::from_str::<NewMonitor>(
          r#"{"label":"x","target":{"by":"shape","shape":"ticket"},"kind":"each","level":"warn","on_alert":"triage"}"#).is_err());
  }

  #[test]
  fn debug_holds_ids_and_kinds_only() {
      let alert = Alert { message: "SECRET-MESSAGE".into(), record: Some(AlertRecord {
          plugin_id: "github".into(), resource: "issue".into(), id: "SECRET-ID".into(), title: "SECRET-TITLE".into() }), ..sample_alert() };
      let monitor = Monitor { label: "SECRET-LABEL".into(), filter: serde_json::json!({"title": "SECRET-FILTER"}), ..sample_monitor() };
      // and a NewMonitor, a ShapeRecord and a ShapeRecords whose label, filter, message, item title and values hold "SECRET"
      for text in [format!("{alert:?}"), format!("{monitor:?}"), format!("{:?}", EventKind::AlertRaised(alert.clone()))] {
          assert!(!text.contains("SECRET"), "{text}");
      }
  }

  #[test]
  fn a_monitors_state_names_are_on_the_wire_as_snake_case() {
      assert_eq!(serde_json::to_string(&MonitorState::NoData).unwrap(), r#""no_data""#);
  }

  #[test]
  fn the_wire_enums_say_what_the_manifest_says() {
      use smithagents_plugin_protocol as p;
      for (wire, decl) in [(MonitorKind::Each, p::MonitorKind::Each), (MonitorKind::Count, p::MonitorKind::Count)] {
          assert_eq!(MonitorKind::from(decl), wire);
          assert_eq!(p::MonitorKind::from(wire), decl);
          assert_eq!(serde_json::to_value(wire).unwrap(), serde_json::to_value(decl).unwrap());
      }
      // the same two lines for AlertLevel { Warn, Alert } and Compare { AtLeast, AtMost }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core 2>&1 | head`. Expected: no `monitor` module.

- [ ] **Step 3: Add the types, the events, `Catalog::monitors` and the number.** `Catalog { … }` literals get `monitors: Vec::new()`: the one in `PluginManager::catalog` (`crates/server/src/plugins/manager.rs`) and any `git grep -n "Catalog {" -- crates` finds in a test. The app's two `match`es gain the arms above (no other app change). Raising the number touches no test literal on `main` (the `protocol: 9` literals in `crates/core/src/daemon.rs` and `crates/client/src/remote/check.rs` parse a version line and stay); run `cargo test --workspace --no-run` to be sure.

- [ ] **Step 4: Make the wire files again.** Add the five entries to `collect_schemas` (the array's length is in its type: `[(&str, Result<Value, String>); 59]`), then `cargo run -p contractgen -- generate`; it rewrites `crates/core/wire-schema.json` (the new types, the events, `"protocol": 10`), `web/src/generated/wire.ts` (`EVENT_TYPES` from `EventKind::TYPES`) and `crates/server/tests/fixtures/wire_golden.json`. Then `cargo run -p contractgen -- check` exits 0, and `cargo test -p smithagents-core --test wire_schema` passes (`WIRE_SCHEMA_HASH` is computed from the new `wire-schema.json` by `crates/core/build.rs`; nothing is written by hand).

- [ ] **Step 5: The full check, then commit** the code and the three generated files together. `feat(core): monitors, alerts and their events on the wire`, with `PROTOCOL` and the new `WIRE_SCHEMA_HASH` named in the body.

---

### Task 3: The store

Migration `0014_monitors.sql` in the state database (`smithagents.db`) and the queries for a person's monitors, each monitor's state and alerts. Nothing here touches the plugin cache database.

**Files:**
- Create: `crates/server/migrations/0014_monitors.sql`, `crates/server/src/store/monitors.rs`
- Modify: `crates/server/src/store/mod.rs` (`mod monitors;` beside the other `mod`s, `pub use monitors::{AlertsQuery, MonitorRow, Phase, Purged, StoredAlert, StoredMonitor};`, the variant `StoreError::MonitorOverBound`, and one test in its `mod tests`)
- Test: `crates/server/tests/monitor_store.rs` (new), and one test in `store/mod.rs`'s `mod tests` beside `agents_and_intents_made_before_0010_are_claude_code_s_and_the_default_program_s`

**Interfaces:**
- Produces the migration, exactly:
  ```sql
  -- A person's monitors, each monitor's state and the alerts. spec_json is a NewMonitor;
  -- alert_json is the Alert as the API shows it. The other columns are the queries'.
  CREATE TABLE monitors (
      id         TEXT PRIMARY KEY NOT NULL,
      spec_json  TEXT NOT NULL,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL
  );
  -- One row per monitor that has been enabled, muted or evaluated: a plugin's (by its
  -- <plugin>:<id>) and a person's alike. enabled_at is when it was last turned on; the
  -- daemon does not read it yet, the app may show it ("on since"). seen_at is renewed by
  -- every save and, for every monitor the daemon still knows, by the purge.
  CREATE TABLE monitor_state (
      monitor_id   TEXT PRIMARY KEY NOT NULL,
      enabled      INTEGER NOT NULL,
      enabled_at   TEXT,
      muted        INTEGER NOT NULL DEFAULT 0,
      muted_until  TEXT,
      state        TEXT NOT NULL,
      state_since  TEXT,
      stale        INTEGER NOT NULL DEFAULT 0,
      notes_json   TEXT NOT NULL DEFAULT '[]',
      evaluated_at TEXT,
      seen_at      TEXT NOT NULL
  );
  CREATE TABLE alerts (
      id           TEXT PRIMARY KEY NOT NULL,
      monitor_id   TEXT NOT NULL,
      record_key   TEXT NOT NULL,        -- the record's address, or '' for a count monitor
      phase        TEXT NOT NULL,        -- pending, open or recovered
      level        TEXT NOT NULL,
      since        TEXT NOT NULL,        -- when the condition was first seen
      opened_at    TEXT,
      recovered_at TEXT,
      muted        INTEGER NOT NULL DEFAULT 0,
      muted_until  TEXT,
      notified_at  TEXT,
      alert_json   TEXT NOT NULL
  );
  -- At most one live alert per monitor and record.
  CREATE UNIQUE INDEX alerts_live ON alerts (monitor_id, record_key) WHERE phase IN ('pending', 'open');
  CREATE INDEX alerts_phase   ON alerts (phase, opened_at, id);
  CREATE INDEX alerts_monitor ON alerts (monitor_id, phase, since);
  ```
- Produces (in `store/monitors.rs`, re-exported from `store`; every method below documents `# Errors`: "[`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`] for a row it cannot read", and for the writes also "[`StoreError::MonitorOverBound`], naming the member, for a value over its bound"):
  ```rust
  // store/mod.rs, StoreError gains (OverBound's sentence names action runs):
  /// A monitor's or an alert's member over the bound the store keeps, named; nothing of it was written.
  #[error("a monitor's or an alert's {0} is over its bound, so it is not stored")]
  MonitorOverBound(&'static str),

  /// `Debug` by hand: the id and times, never the spec (Global Constraints).
  pub struct StoredMonitor { pub id: String, pub spec: NewMonitor, pub created_at: DateTime<Utc>, pub updated_at: DateTime<Utc> }
  pub struct MonitorRow {
      pub id: String, pub enabled: bool, pub enabled_at: Option<DateTime<Utc>>,
      pub muted: bool, pub muted_until: Option<DateTime<Utc>>,
      pub state: MonitorState, pub state_since: Option<DateTime<Utc>>, pub stale: bool,
      pub notes: Vec<String>, pub evaluated_at: Option<DateTime<Utc>>, pub seen_at: DateTime<Utc>,
  }
  #[derive(Clone, Copy, PartialEq, Eq)] pub enum Phase { Pending, Open, Recovered }
  pub struct StoredAlert { pub alert: Alert, pub key: String, pub phase: Phase, pub since: DateTime<Utc> }
  pub struct AlertsQuery<'a> { pub state: Option<AlertState>, pub monitor: Option<&'a str>, pub before: Option<AlertId>, pub limit: u32 }
  pub struct Purged { pub alerts: u64, pub monitors: u64 }

  impl Store {
      pub async fn insert_user_monitor(&self, m: &StoredMonitor) -> Result<(), StoreError>;
      /// `false` when no such monitor.
      pub async fn update_user_monitor(&self, m: &StoredMonitor) -> Result<bool, StoreError>;
      pub async fn user_monitor(&self, id: &str) -> Result<Option<StoredMonitor>, StoreError>;
      pub async fn user_monitors(&self) -> Result<Vec<StoredMonitor>, StoreError>;   // by created_at, id
      /// Removes the monitor, its state row and its alerts in one transaction. `false` when none.
      pub async fn delete_user_monitor(&self, id: &str) -> Result<bool, StoreError>;
      pub async fn monitor_row(&self, id: &str) -> Result<Option<MonitorRow>, StoreError>;
      pub async fn monitor_rows(&self) -> Result<Vec<MonitorRow>, StoreError>;
      /// An upsert of every column, `seen_at` included: the service sets `row.seen_at = now` on every save (the store has no clock).
      pub async fn save_monitor_row(&self, row: &MonitorRow) -> Result<(), StoreError>;
      /// An upsert by `alert.id`. A second live alert (pending or open) for a monitor and key
      /// is refused by the index: the error is the store's.
      pub async fn save_alert(&self, a: &StoredAlert) -> Result<(), StoreError>;
      pub async fn alert(&self, id: AlertId) -> Result<Option<StoredAlert>, StoreError>;
      /// Pending and open alerts of `monitor_id`.
      pub async fn live_alerts(&self, monitor_id: &str) -> Result<Vec<StoredAlert>, StoreError>;
      /// Open alerts only, over every monitor, for the engine's renotify.
      pub async fn open_alerts(&self) -> Result<Vec<StoredAlert>, StoreError>;
      /// Newest first by (`opened_at`, id): pending alerts are never listed. `limit` 1 to 500.
      pub async fn list_alerts(&self, q: &AlertsQuery<'_>) -> Result<Vec<Alert>, StoreError>;
      pub async fn delete_alert(&self, id: AlertId) -> Result<(), StoreError>;
      /// Recovers every live alert of `monitor_id` at `at` (a pending one is deleted); the
      /// recovered ones are returned.
      pub async fn recover_live_alerts(&self, monitor_id: &str, at: DateTime<Utc>) -> Result<Vec<Alert>, StoreError>;
      /// In one transaction: first sets `seen_at = now` on the state row of every id in `known`
      /// that has one; then removes recovered alerts recovered before `now - 30 days`, and the
      /// state rows and alerts of monitors not in `known` whose `seen_at` is before `now - 30 days`.
      pub async fn purge_monitors(&self, now: DateTime<Utc>, known: &[String]) -> Result<Purged, StoreError>;
  }
  ```
  Times are stored as the store stores every time (`super::ts`, read back with the parse `action_runs.rs` uses). A row of `monitors`, `monitor_state` or `alerts` that does not parse (its `spec_json`, `alert_json`, `notes_json`, a time or an enum) is never a panic, never an `unwrap`, and never `super::corrupt(e)` (serde_json's message quotes the value it met, which can be a label, a title, a message or a filter value): a listing (`user_monitors`, `monitor_rows`, `live_alerts`, `open_alerts`, `list_alerts`) leaves it out and logs it by id with a fixed reason, `tracing::warn!(monitor = %id, "a stored row cannot be read")` (`alert = %id` for an alert), as `store/action_runs.rs`' `record_of` and `warn_unreadable` do; a single-row read (`user_monitor`, `monitor_row`, `alert`) answers `StoreError::Corrupt("a stored monitor or alert cannot be read".into())`, a fixed text. Reads go through `self.state.reader()`, single writes through `self.state.writer()`, and every write of more than one statement through `let mut tx = self.state.begin_write().await?; … tx.commit().await?;` (as `store/action_runs.rs` does). A dynamic statement (`list_alerts`) is built with `sqlx::QueryBuilder` and run with `.persistent(false)`, as `list_items` is.

- [ ] **Step 1: Write the failing tests** in `monitor_store.rs` (an in-memory store; its own small `monitor()`, `alert()`, `time()` and `live()` helpers, which never `unwrap` or `expect`: Global Constraints):

  ```rust
  #[tokio::test]
  async fn a_second_live_alert_for_one_record_is_refused_by_the_store() {
      let store = Store::open_in_memory().await.unwrap();
      store.save_alert(&live("m1", "github\0issue\0#1", Phase::Open)).await.unwrap();
      assert!(store.save_alert(&live("m1", "github\0issue\0#1", Phase::Pending)).await.is_err());
      // another record, another monitor, and a recovered one are all fine
      store.save_alert(&live("m1", "github\0issue\0#2", Phase::Open)).await.unwrap();
      store.save_alert(&live("m2", "github\0issue\0#1", Phase::Open)).await.unwrap();
      store.save_alert(&live("m1", "github\0issue\0#1", Phase::Recovered)).await.unwrap();
      assert_eq!(store.live_alerts("m1").await.unwrap().len(), 2);
  }

  #[tokio::test]
  async fn recovering_live_alerts_keeps_the_open_ones_as_history_and_drops_the_pending() {
      // one open, one pending: after recover_live_alerts the open is Recovered at `at`
      // (and listed as such), the pending is gone, and the recovered list is returned.
  }

  #[tokio::test]
  async fn the_purge_removes_only_what_is_old_enough() {
      // recovered 29 days ago stays, 31 days ago goes; an open alert never goes by age;
      // a state row of an unknown monitor seen 31 days ago goes with its alerts, one seen
      // 29 days ago stays, and a known monitor's row stays however old. That known row's
      // seen_at is renewed to `now` by the purge: purged again 29 days after it stops being
      // known, it stays; 31 days after, it goes.
  }

  #[tokio::test]
  async fn deleting_a_monitor_takes_its_state_and_alerts_and_nothing_else() { /* two monitors, one deleted */ }

  #[tokio::test]
  async fn listing_is_newest_first_filtered_by_state_and_monitor_and_pages_by_before() {
      // five alerts across two monitors and both states; a page of two, then `before` the
      // last one, until empty; pending alerts never appear.
  }
  ```
  Plus: a person's monitor round-trips (`spec` equal) and `update_user_monitor` of an unknown id is `Ok(false)`; a `MonitorRow` round-trips including `notes` and `seen_at`; an `alerts` row whose `alert_json` the test writes unreadable, holding "SECRET" (a file store, `Store::open` in a temporary directory, and a raw `UPDATE` through a second plain `SqlitePool` on the same file, as `crates/server/tests/feedback_store.rs`' `an_origin_of_a_kind_this_build_does_not_know_is_kept` does), is left out of `list_alerts` and `live_alerts`, `alert(id)` is `StoreError::Corrupt` whose text is the fixed one, and the error's text does not hold "SECRET"; `format!("{:?}", stored_monitor)` of a `StoredMonitor` whose spec's label, filter and message hold "SECRET" holds none of it; each bound of step 3 refuses with `StoreError::MonitorOverBound(<member>)` and writes nothing; and in `store/mod.rs`'s `mod tests`, `a_database_from_before_0014_gains_the_tables_and_loses_nothing`, in the shape of `agents_and_intents_made_before_0010_are_claude_code_s_and_the_default_program_s`: a `tempfile::tempdir()` database, `sqlx::migrate!("./migrations")` filtered to `.filter(|x| x.version < 14)` (the literal is this file's number) run on a plain `SqlitePool`, a repository and an agent written with the module's `insert_repo_as_before` and `insert_agent_as_before`, an assertion that `SELECT id FROM monitors` fails there (the filter held), then `Store::open(&db)` and both read back (`get_agent`), and `monitors`, `monitor_state` and `alerts` exist and are empty (`SELECT COUNT(*)` through the state pool).

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-server --test monitor_store 2>&1 | head`.

- [ ] **Step 3: Write the migration and `store/monitors.rs`**, in the shape of `store/action_runs.rs` (read its `save_action_run`, its bounds check that returns `StoreError::OverBound(member)` before any write, its `record_of` and `warn_unreadable` (an unreadable row left out and logged by id) and its listing). Bound what a record can put in a row: the store refuses with `StoreError::MonitorOverBound(member)` (never cutting, before anything is written) a monitor's `spec_json` over 16 KiB (`"spec"`), an alert's `message` over 1 KiB (`"message"`), a record title over 512 characters (`"title"`), a `notes` list over 8 entries or an entry over 512 characters (`"notes"`; task 6 keeps an evaluation's notes to 8, seven then `and <n> more`, so this bound is never met by a monitor's own notes). Keep each function under about 100 lines (the row-to-struct reads are their own `fn`s).

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test monitor_store 2>&1 | tail -20`, and the store's own: `cargo test -p smithagents-server --lib store 2>&1 | tail`.

- [ ] **Step 5: The full check, then commit.** `feat(server): the store of monitors and alerts (migration 0014)`.

---

### Task 4: What a monitor can ask of the store

Two queries beside the items listing, written with its SQL, so the grammar has one meaning in the daemon. The records are where the listing reads them since the cleanup's E2: the plugin cache database (`smithagents-cache.db`, tables `resource_items` and `resource_item_values` of `crates/server/migrations_cache/0001_plugin_cache_init.sql`), read through `self.cache.reader()`.

**Files:**
- Modify: `crates/server/src/store/plugins.rs` (the `impl Store` that holds `list_items`)
- Test: `crates/server/tests/monitor_matching.rs` (new)

**Interfaces:**
- Consumes: the items listing's condition builder in `store/plugins.rs` (`push_condition(&mut sql, decl, field, condition, now)`, `VALUE_EXISTS`), `Filter` (`Filter::conditions`, `Filter::is_empty`), `ResourceDecl`, `Store::apply_page`, `Store::list_items`, `MAX_ITEMS_LIMIT`, the reason constants of `StoreError::BadQuery`.
- Produces:
  ```rust
  impl Store {
      /// How many records of `resource` match `filter` (`None` or an empty filter: all), at `now`.
      ///
      /// # Errors
      ///
      /// [`StoreError::BadQuery`] for a condition `decl` does not allow;
      /// [`StoreError::Sqlx`] on a database failure.
      pub async fn count_matching(&self, id: &str, decl: &ResourceDecl, filter: Option<&Filter>,
                                  now: DateTime<Utc>) -> Result<u64, StoreError>;
      /// Of `ids`, those that still match `filter` (and exist), in `ids`' order. Used to ask
      /// whether an alert's record still matches.
      ///
      /// # Errors
      ///
      /// [`StoreError::BadQuery`] for more than 500 ids (`TOO_MANY_IDS`, "more than 500 ids"
      /// asked about at once) or a condition `decl` does not allow; [`StoreError::Sqlx`] on a
      /// database failure.
      pub async fn matching_among(&self, id: &str, decl: &ResourceDecl, filter: Option<&Filter>,
                                  ids: &[String], now: DateTime<Utc>) -> Result<Vec<String>, StoreError>;
  }

  /// `i.plugin_id = ? AND i.resource = ?` and each condition of `filter`, on a statement
  /// whose `resource_items` alias is `i` and that has just pushed its ` WHERE `.
  fn push_where(sql: &mut QueryBuilder<Sqlite>, id: &str, decl: &ResourceDecl,   // sqlx 0.9: no lifetime, as `push_condition`'s
                filter: Option<&Filter>, now: DateTime<Utc>) -> Result<(), StoreError>;
  ```
  Both build their `WHERE` with the helper `list_items` uses, extracted from it as `push_where`: in `list_items` the FTS `MATCH` stays before it (it must come first when `use_fts`), and the `q` `LIKE` and the parent's `VALUE_EXISTS` come after it (the terms are joined by `AND`, so the order is not the meaning; the existing listing tests in `crates/server/tests/plugin_store.rs` and `store_scaling.rs` are the proof). Both new statements are `SELECT … FROM resource_items i WHERE …`, built with `QueryBuilder::<Sqlite>`, run with `.persistent(false)` on `self.cache.reader()`; `matching_among` adds `AND i.item_id IN (…)` with `push_bind` per id (`separated`) and reorders in Rust. Neither reads a record's JSON, and neither touches the state database. The count's `i64` becomes `u64` with `u64::try_from(n).map_err(corrupt)` (no `as`).

- [ ] **Step 1: Write the failing tests** (`monitor_matching.rs`; a store in a temp directory (`Store::open(&dir.path().join("s.db"))`, which opens the state database and its cache beside it, as `plugin_store.rs`'s `file_store()` does) holding the typed fixture's `issue` (`include_str!("../../plugin-protocol/tests/fixtures/typed.toml")` parsed with `Manifest::parse`, as its `typed_manifest()` does), with items written through `Store::apply_page` as its `apply(store, m, kind, upserts, deletes)` does; those helpers are written again in this file, not shared, and without `unwrap` or `expect` (`file_store` and `apply` on `main` unwrap: here each returns a `Result` the test unwraps, or uses `unwrap_or_else(|e| panic!("…: {e}"))`; Global Constraints)):

  ```rust
  #[tokio::test]
  async fn count_matching_agrees_with_the_listing_for_every_kind_of_condition() {
      // For each filter in the grammar's table (an enum any-of, a bool, text contains, a number range,
      // datetime after/before and older_than/newer_than at a fixed `now`, a ref): the count equals the
      // length of every page of list_items walked to its end with the same filter.
  }

  #[tokio::test]
  async fn matching_among_keeps_the_order_of_its_ids_and_drops_the_gone_and_the_unmatched() {
      // ids: a matching one, a record that no longer matches, a deleted one, one that never existed.
      assert_eq!(kept, ["#3", "#1"]);   // in the ids' order
  }

  #[tokio::test]
  async fn more_than_500_ids_is_a_bad_query_and_another_plugins_records_never_match() { /* ... */ }
  ```
  A no-filter call counts every record of that resource only (another plugin's resource of the same kind does not mix: the `plugins_with_the_same_resource_kind_do_not_mix` pattern).

- [ ] **Step 2: Run them and see them fail to compile.**

- [ ] **Step 3: Extract `push_where` and add the two functions.**

- [ ] **Step 4: Run the new tests, then every store test** — `cargo test -p smithagents-server --test monitor_matching --test plugin_store 2>&1 | tail`.

- [ ] **Step 5: The full check, then commit.** `feat(server): count and re-check matching records for monitors`.

---

### Task 5: What a monitor watches

The trait the daemon's plugins give the monitors module, how a monitor's target and filter become, per resource, a checked `Filter`, and the records-by-shape query that uses the same translation.

**Files:**
- Create: `crates/server/src/monitors/mod.rs`, `sources.rs`, `watch.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod monitors;`), `crates/server/src/plugins/manager.rs` (`monitor_inputs`)
- Test: `crates/server/tests/monitor_watch.rs` (new), `crates/server/tests/common/monitors.rs` (new: `FakeSources`, `watched()`, `item()` helpers; declared with `#[path = "common/monitors.rs"] mod monitors_support;` in the test files that use it, not in `common/mod.rs`; it starts with `#![allow(dead_code)]`, as `common/copied_daemon.rs` and `common/work_standin.rs` do, since each test file uses part of it and an unused helper would fail the gate; its helpers never `unwrap` or `expect`, Global Constraints). `FakeSources::new(clock: WallClock)` takes the test's wall clock: each `Watched` it answers has `last_ok_at` at that clock's now unless the test set one (`set_last_ok_at`), so no monitor goes stale only because a test moved the clock (task 8)

**Interfaces:**
- Produces:
  ```rust
  // mod.rs
  pub const NO_DATA_INTERVALS: u32 = 3;
  pub const NO_DATA_MIN_SECS: u64 = 15 * 60;
  pub const MAX_EACH_ALERTS: usize = 500;
  pub const HISTORY_DAYS: i64 = 30;
  pub const MAX_RECORDS_LIMIT: u32 = 200;

  // sources.rs
  /// One resource of one plugin, as the monitors need it. Cloned out of the manager: no lock is held.
  #[derive(Debug, Clone)]
  pub struct Watched {
      pub plugin_id: String, pub decl: ResourceDecl, pub interval_secs: u32,
      /// Enabled, loaded and able to run.
      pub usable: bool, pub enabled: bool,
      pub last_ok_at: Option<DateTime<Utc>>,
      /// A listing of this resource is under way across runs (`sync.listing_id.is_some()`, kept in
      /// the cache's `resource_sync` row, so a restart mid-listing still sees it): records it has not
      /// reached yet may be missing from the cache (task 6).
      pub listing: bool,
  }
  #[derive(Debug, Clone)]   // derived: a manifest's declaration, file text (Global Constraints)
  pub struct Declared { pub plugin_id: String, pub decl: MonitorDecl }
  pub trait Sources: Send + Sync {
      fn watched(&self) -> Vec<Watched>;
      fn declared(&self) -> Vec<Declared>;
  }
  // plugins/manager.rs
  impl PluginManager { pub fn monitor_inputs(&self) -> (Vec<Watched>, Vec<Declared>) }   // in-memory: Live's enabled, can_run, resources' sync.last_ok_at and sync.listing_id
  // sources.rs: impl Sources for PluginManager (calls monitor_inputs)

  // watch.rs
  /// `Debug` by hand: the sources' plugin ids and resources, the left-out count and `broken`;
  /// never a `Filter` (its derived `Debug` prints the values).
  pub struct Resolved {
      /// Each resource the monitor looks at, with its checked filter. `None` filter: matches nothing there (a category no value has).
      pub sources: Vec<WatchedFilter>,
      pub left_out: Vec<LeftOut>,
      /// Set when the monitor cannot be evaluated at all (a Texts-table note).
      pub broken: Option<&'static str>,
  }
  /// `Debug` by hand: the plugin id, the resource and whether a filter is set.
  pub struct WatchedFilter { pub watched: Watched, pub filter: Option<Filter> }
  pub fn resolve(target: &MonitorTarget, raw: &Value, all: &[Watched]) -> Resolved;
  /// Validates a person's target and filter as `POST /v1/monitors` must: the target, the
  /// filter's parse, then, as a manifest's (task 1), `filter_shows_as_text(raw)` ("the filter
  /// holds a text that is blank or has a hidden character") and its compact JSON at most
  /// `MAX_FILTER_BYTES` ("the filter is longer than 4096 bytes").
  ///
  /// # Errors
  ///
  /// The sentence of the Texts table's `invalid_monitor` row that it breaks
  /// (a `String`: the `FilterError` one names a field key).
  pub fn check_target(target: &MonitorTarget, raw: &Value, all: &[Watched]) -> Result<(), String>;
  /// Whether anything the monitor watches depends on the clock.
  pub fn depends_on_time(sources: &[WatchedFilter]) -> bool;
  /// The first `limit` records of `shape` over every resource of it, in `sort`'s order.
  ///
  /// # Errors
  ///
  /// [`ShapeError::UnknownShape`] for a shape no `Shape::parse` knows,
  /// [`ShapeError::BadFilter`] with the sentence for a filter that is not a
  /// role filter, [`ShapeError::Store`] for the store's failure.
  pub async fn records_by_shape(store: &Store, all: &[Watched], shape: &str, raw: Option<&Value>,
                                sort: ShapeSort, limit: u32, now: DateTime<Utc>) -> Result<ShapeRecords, ShapeError>;
  pub enum ShapeSort { Title(SortDir), UpdatedAt(SortDir) }
  #[derive(Debug, thiserror::Error)]
  pub enum ShapeError {
      #[error("no such shape")] UnknownShape,
      /// The translation's or `Filter::parse`'s sentence, which names a role or a field key, never a value.
      #[error("{0}")] BadFilter(String),
      #[error(transparent)] Store(#[from] StoreError),
  }
  ```
  `records_by_shape` reads each resource through `Store::list_items` (one page of `limit` per resource, the plugin cache's keyset paging: `ItemsQuery { limit, after: None, q: None, sort: ("title" | "updated_at", dir), filter: Some(&filter), parent: None }`; `ItemsPage`'s `next` set means more), merges the pages in the order asked and cuts at `limit`; `more` is true when any page had a next cursor or the merge cut. It is split so that no function is over about 100 lines (`translate` per resource, `merge`).
  The translation (Decision 15): for a resource of the shape (`decl.shape == Some(shape)`; a plugin whose `usable` is false is still resolved, evaluation decides), each key of the raw filter is `updated_at` (kept) or a `Role` name (else the whole filter is `BadFilter`: "a filter on a shape names roles: one key is not a role"); `status` (an array of category names) becomes `{ <field key>: [every declared value of those categories] }`; `health` (tones) the same over tones; another role becomes `{ <field key>: <the condition as given> }`; the object then goes through `Filter::parse(.., decl)`. A resource with no field of a role the filter names is left out (`it has no <role> field`); a field that is not filterable (`its <role> field is not filterable`); a parse failure (`its <role> field takes another kind of condition`); an empty value list yields `filter: None` (matches nothing). For a `Resource` target: the one `Watched` with that plugin and kind, else `broken: "the plugin or resource it watches is not loaded"`, and `Filter::parse` failing is `broken: "the filter no longer fits the resource's fields, so the monitor is not evaluated"`.

- [ ] **Step 1: Write the failing tests** (`monitor_watch.rs`; a `FakeSources`-free test: `resolve` takes the `Watched` list directly; three plugins in it: `tracker` (a `ticket` with an enum `status` role), `forge` (a `change` whose `reference` text field is not filterable: a `status` field always is); and `plain` (a `ticket` with an enum `status` whose values carry no category)):

  ```rust
  #[test]
  fn status_takes_categories_and_becomes_that_resources_own_values() {
      let r = resolve(&shape("ticket"), &json!({"status": ["todo"]}), &all());
      let tracker = r.sources.iter().find(|s| s.watched.plugin_id == "tracker").unwrap();
      assert_eq!(tracker.filter.as_ref().unwrap().canonical(), r#"{"status":["open","reopened"]}"#);
  }

  #[test]
  fn a_category_no_value_has_matches_nothing_not_everything() {
      let r = resolve(&shape("ticket"), &json!({"status": ["todo"]}), &all());
      let plain = r.sources.iter().find(|s| s.watched.plugin_id == "plain").unwrap();
      assert!(plain.filter.is_none());
  }

  #[test]
  fn health_takes_tones_and_an_unlisted_value_never_matches_a_tone() { /* a `monitor` shape with ok/error values */ }

  #[test]
  fn a_resource_whose_role_field_cannot_be_filtered_is_left_out_and_named() {
      let r = resolve(&shape("change"), &json!({"reference": {"contains": "7"}}), &all());
      assert_eq!(r.left_out[0].reason, "its reference field is not filterable");
      assert!(r.sources.is_empty());
  }

  #[test]
  fn a_key_that_is_not_a_role_refuses_a_shape_filter_and_a_resource_filter_is_read_as_it_is() { /* ... */ }

  #[test]
  fn a_condition_on_a_clock_depends_on_time_and_one_on_a_value_does_not() { /* older_than vs status */ }

  #[test]
  fn a_persons_filter_with_a_hidden_character_or_over_4096_bytes_is_refused() { /* check_target's two sentences */ }

  #[test]
  fn debug_of_what_resolve_gives_holds_no_filter_value() {
      // a filter whose text condition is "SECRET": neither `{:?}` of the Resolved nor of a WatchedFilter holds it.
  }

  #[tokio::test]
  async fn records_by_shape_merges_the_resources_in_the_order_asked_and_says_what_it_left_out() {
      // Two plugins' tickets in a store in a temp directory (Store::open, apply_page), sorted updated_at desc and title asc;
      // limit 2 of 3 matches gives more == true; the third plugin appears in left_out; an unknown shape
      // is ShapeError::UnknownShape; `sort=status` is not a ShapeSort (the route refuses it, task 9).
  }
  ```

- [ ] **Step 2: Run them and see them fail to compile.**

- [ ] **Step 3: Write `sources.rs`, `watch.rs` and `PluginManager::monitor_inputs`.** `monitor_inputs` walks `self.inner.plugins.values()` (each a `Managed`) and holds each plugin's `plugin.live()` guard (a `std::sync::Mutex`, never held across an `.await`; there is none here) only to copy `live.enabled` and, per `ResourceLive` in `live.resources`, `sync.last_ok_at` and `sync.listing_id.is_some()` as `listing` (the in-memory mirror of the cache database's `resource_sync` row: `last_ok_at` is `None` when that row is gone, which a repair of unreadable state (`reset_plugin_state`, which keeps the items), a resource the manifest no longer declares (`delete_resource`) and an emptied cache do; a change of the plugin's settings does not). No change to the manager's run: the listing state is the one `SyncState` already keeps; `usable` is `live.enabled && plugin.can_run()`; `decl` and `interval_secs` are `plugin.manifest.resource(&kind)`'s. `Declared` is one entry per `plugin.manifest.monitors()` of every plugin, whatever its state. `MonitorDecl` is `#[non_exhaustive]`: the tests make one by parsing a manifest, never by a struct literal.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test monitor_watch 2>&1 | tail -20`.

- [ ] **Step 5: The full check, then commit.** `feat(server): what a monitor watches, and the records of a shape`.

---

### Task 6: One evaluation

The rules, as one function: given a monitor and the daemon's data at a time, bring its alerts to what the data says. It writes alerts; it publishes nothing and changes nothing else.

**Files:**
- Create: `crates/server/src/monitors/eval.rs`
- Test: `crates/server/tests/monitor_eval.rs` (new)

**Interfaces:**
- Consumes: tasks 1 to 5 (`Monitor`, `Resolved`, `Store::{count_matching, matching_among, list_items, live_alerts, save_alert, delete_alert}`).
- Produces:
  ```rust
  /// What one evaluation found and did.
  pub struct Evaluation {
      pub state: MonitorState,
      pub stale: bool,
      /// The Texts table's sentences, in this order: broken, stale, left out, cap. At most 8:
      /// seven, then `and <n> more` (the store refuses more than 8, task 3).
      pub notes: Vec<String>,
      pub changes: Vec<Change>,
  }
  pub enum Change {
      /// A pending alert became open, or a new one opened.
      Opened(Alert),
      /// An open alert's level rose.
      Escalated(Alert),
      /// An open alert's level fell, or its message changed.
      Updated(Alert),
      Recovered(Alert),
  }
  /// One evaluation of `monitor` at `now`.
  ///
  /// # Errors
  ///
  /// The store's error, as it is (a read or a write of an alert failed);
  /// what was written before it stays, and the next evaluation starts from it.
  pub async fn evaluate(store: &Store, all: &[Watched], monitor: &Monitor,
                        now: DateTime<Utc>) -> Result<Evaluation, StoreError>;
  /// Whether the monitor's data is stale at `now`, for the minute's re-reading (no store access).
  pub fn is_stale(resolved: &Resolved, now: DateTime<Utc>) -> bool;
  ```
  Behaviour (Decisions 6 to 8, 11 to 13):
  - Resolve the monitor; a `broken` monitor is not evaluated: its open alerts stay, its state follows the open alerts' highest level else `ok`, and the note says why.
  - A resource has no data (`is_stale`) when its plugin is not `usable`, when `last_ok_at` is `None` (it never synced, or its `resource_sync` row in the plugin cache is gone: a repair of unreadable state (`reset_plugin_state`, which keeps the items), a resource the manifest no longer declares (`delete_resource`), or a cache emptied and syncing again; its records may be missing, so nothing may recover by their absence; a change of the plugin's settings does not remove the row), or when `now - last_ok_at > max(3 × interval, 900 s)`. If every resource of the monitor has none, `stale` is true, nothing is evaluated, the notes carry the stale sentence (`no data: the plugin is turned off`, `no data: the plugin cannot run`, `no data: the resource has not synced yet`, or the three-intervals one; the first resource's reason). If only some are stale, the rest are evaluated, with the exceptions below for alerts of the stale ones and for `count`, and the notes name each stale one with the Texts table's partial sentence, `no data from <plugin id>:<resource> (<reason>)`, the reason being the tail of its `no data` sentence (`the plugin is turned off`, …).
  - A source is **read** in this evaluation when it is neither stale nor left out. A source is **mid-listing** when its `Watched.listing` is set (task 5: the cache's `resource_sync.listing_id`, so a restart in the middle of a listing still sees it): a run ends after `pages_per_run` pages even in the middle of a listing, sets `last_ok_at` and publishes `resource_synced`, while the records that listing has not reached yet are not back (after the cache is emptied, or on a plugin's first listing) and only its last page's sweep removes the ones gone upstream.
  - The notes are kept to 8: when there are more, the first seven, then `and <n> more` (`n` the number left out of the list).
  - `each`: read the matching records of each read source in `updated_at` ascending, id order through `Store::list_items` (`ItemsQuery { limit: 200, after: <the last page's next>, q: None, sort: ("updated_at", SortDir::Asc), filter, parent: None }`, the cache's keyset paging), until 500 distinct records are read in all; more is the cap note and sets `capped`. The matches are a set keyed by record key (`<plugin>\0<resource>\0<id>`), and the cap of 500 counts distinct records: a sync that commits between two pages can move a record later in the `(updated_at, id)` order, so it can be read twice, and it counts and alerts once. Records with an open or pending alert stay; a matching record with none gets a pending alert (`since: now`, level the monitor's), which is promoted to open at once when `hold_secs` is `None` or `now - since >= hold`. A live alert whose record is not in the matches changes only when its `record_key` belongs to a read source; the alerts of a stale or left-out source are kept as they are. For a read source's alert: when the source is mid-listing, `matching_among` with no filter answers which of those records still exist and `matching_among` with the filter which of them still match; only a record that exists and no longer matches recovers (open) or is deleted (pending), and an alert whose record is not back stays as it is until the listing's sweep. Otherwise, when not `capped`, it recovers (open) or is deleted (pending); when `capped`, `matching_among` asks about those records and only the ones that no longer match recover. Open alerts' messages are rendered again (Decision 11) and a changed message is an `Updated`.
  - `count`: when any watched source is stale, the count is not taken: the monitor keeps its level and its alert as they are (no `Change`), and the note names the stale source. When any watched source is mid-listing, likewise, whichever `compare` the monitor uses (`at_least` or `at_most`): the count is not taken, the level and the alert are kept (a partial listing is not a reading in either direction: it counts too few while records are not back after the cache is emptied, and too many before its sweep removes records deleted upstream). Otherwise the sum of `count_matching` over the sources; the level by Decision 12; one alert with key `""`, no record, message `render_message` (`{count}`) or the default. Not ok and no live alert: pending, promoted by `hold`; ok with a pending alert: deleted; ok with an open alert: `Recovered`; the level changed on an open one: `Escalated` or `Updated`.
  - `state` is the highest level among the open alerts after the changes, else `NoData` when stale, else `Ok`.
  - The alert's `record.title` and the message pass through `smithagents_core::text::line(text, max)` (512 and 256 characters).
  - Logging: none here except `tracing::debug!(monitor = %id, kind = kind.as_str(), "evaluated")` (`MonitorKind::as_str`, task 2).
  - `evaluate` is a short dispatcher over named helpers (`stale_of`, `evaluate_each`, `evaluate_count`, `settle` for the state), none over about 100 lines; no `unwrap`, no `expect`, no `as` cast that can wrap (a count is `u64`, a limit `u32::try_from` or a constant).

- [ ] **Step 1: Write the failing tests** (`monitor_eval.rs`; a `Store` in a temp directory (`Store::open`), as task 4's tests; `all` a one-plugin `Vec<Watched>` whose `decl` is the typed `issue`; `now` a fixed time the test moves; items through `apply_page`; the file's fixtures never `unwrap` or `expect`, Global Constraints). One test per rule, each named for what it pins; the ones below are the ones that must read as written:

  ```rust
  #[tokio::test]
  async fn an_each_monitor_opens_one_alert_per_matching_record_and_recovers_when_it_stops_matching() {
      // two open issues match `status = ["open"]`: Opened x2, state Warn. One is closed (apply_page again):
      // Recovered x1, state Warn still. The other is deleted: Recovered, state Ok. A repeat evaluation changes nothing.
  }

  #[tokio::test]
  async fn a_count_monitor_alerts_at_the_threshold_and_escalates_and_recovers() {
      // warn_at 2, alert_at 4, at_least: 1 record -> Ok; 2 -> Opened (Warn); 4 -> Escalated (Alert);
      // 3 -> Updated (Warn, no Escalated); 0 -> Recovered.
  }

  #[tokio::test]
  async fn at_most_alerts_on_too_few() {
      // compare at_most, alert_at 0, warn_at 2: 3 records Ok, 2 Warn, 0 Alert.
  }

  #[tokio::test]
  async fn for_makes_the_first_alert_wait_and_a_record_that_leaves_in_time_never_alerts() {
      // for = "10m": at t0 the alert is pending (no Opened, state Ok); at t0+9m still pending; at t0+10m Opened.
      // A second record that matches at t0 and stops at t0+5m never opens and its pending row is gone.
  }

  #[tokio::test]
  async fn more_than_500_matches_open_500_alerts_and_recover_only_what_stopped_matching() {
      // 600 matching records, oldest updated_at first: 500 Opened, the cap note present. Then one of the 500
      // stops matching and one of the other 100 (never alerted) stops: exactly one Recovered, none for the
      // 100. A second evaluation with 600 still matching opens nothing more and recovers nothing.
  }

  #[tokio::test]
  async fn a_stale_resource_reads_no_data_and_keeps_its_open_alerts() {
      // open an alert, then evaluate at now + 16 minutes with last_ok_at unchanged (interval 300 s: the
      // threshold is max(900, 900)): stale, state Warn because an alert is open, no change; with no open alert
      // the state is NoData; `last_ok_at: None` (never synced, or the cache's sync row gone) is stale at
      // once with its own note and an open alert stays open even though no record is in the store;
      // `usable: false` is stale at once with its own note; one fresh sync makes it evaluate again.
  }

  #[tokio::test]
  async fn a_source_mid_listing_keeps_the_alerts_whose_records_are_not_back() {
      // open two alerts, then `listing: true` with an empty store (the cache emptied, the first run of
      // its listing done): both stay open, no change. A record that is back and no longer matches
      // recovers. A count over a source mid-listing is not taken, whichever compare: an `at_least`
      // count (alert_at 3) with an open alert, its source mid-listing and holding 1 record, keeps the
      // alert open at its level (no Change); an `at_most` count keeps its level and alert likewise.
  }

  #[tokio::test]
  async fn a_shape_monitor_over_two_plugins_evaluates_the_one_it_can_and_names_the_other() {
      // the left_out note; and with one plugin turned off (`usable: false`): the off plugin's open
      // alert stays open, the note is `no data from <plugin id>:<resource> (the plugin is turned off)`,
      // and a count monitor over the two keeps its level and its alert.
  }

  #[tokio::test]
  async fn a_filter_that_no_longer_fits_is_broken_not_evaluated_and_keeps_its_alerts() { /* a field made unfilterable */ }

  #[tokio::test]
  async fn a_message_is_the_records_values_and_the_default_is_the_title() { /* tags joined ", ", enum label, datetime RFC 3339, absent nothing */ }
  ```

- [ ] **Step 2: Run them and see them fail to compile.**

- [ ] **Step 3: Write `eval.rs`.** Alerts are written through `Store::save_alert`; an `Opened` alert gets its `AlertId`, `opened_at: now` and `notified_at: None` (the service sets it when it announces). A unique-index refusal from a concurrent writer is impossible (evaluations run one at a time, task 8) and is returned as the store's error, never swallowed.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test monitor_eval 2>&1 | tail -30`.

- [ ] **Step 5: The full check, then commit.** `feat(server): the evaluation of a monitor`.

---

### Task 7: The service

Every monitor in one list, the calls that change them, mute, and the events, with what a mute silences.

**Files:**
- Create: `crates/server/src/monitors/service.rs`
- Modify: `crates/server/src/monitors/mod.rs` (re-exports), `crates/server/src/plugins/mod.rs` (the line `#[cfg(feature = "test-util")] pub use manager::WallClock;` loses its `#[cfg(feature = "test-util")]`: `WallClock` is a type alias, so the daemon has one name for its wall clock in every build; `PluginManager::start_with_clock` keeps its gate). Not `crates/server/src/service/` (Decision 17: the service is an `AppState` member, task 8).
- Test: `crates/server/tests/monitor_service.rs` (new)

**Interfaces:**
- Consumes: tasks 1 to 6, `crate::events::EventBus` (`publish(EventKind) -> Event`, `subscribe(None) -> Result<Subscription, BusError>`), `crate::plugins::WallClock` (`Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>`, the manager's own alias, defined in the private `plugins::manager` and re-exported by `crate::plugins` without a feature gate from this task on: on `main` the re-export is gated on `test-util`, which `smithagentsd` does not turn on, so without the change above `cargo build -p smithagentsd` fails from this task's commit).
- Produces (every `pub async fn` returning a `Result` documents `# Errors`: the `MonitorError` variants it can answer, by the Texts table, and `MonitorError::Store` for the store's failure):
  ```rust
  #[derive(Clone)]
  pub struct MonitorService { /* store, bus, sources, clock, the evaluation lock, the watching count */ }
  impl MonitorService {
      /// The daemon's: the wall clock is `Utc::now`.
      pub fn new(store: Store, bus: EventBus, sources: Arc<dyn Sources>) -> MonitorService;
      /// The tests': the clock is theirs.
      pub fn with_clock(store: Store, bus: EventBus, sources: Arc<dyn Sources>, clock: WallClock) -> MonitorService;
      /// Every monitor: the plugins' declared ones (disabled until turned on), then a person's, by id.
      /// `plugin`: only that plugin's. A monitor with no state row is `ok`, disabled (a person's: enabled).
      pub async fn list(&self, plugin: Option<&str>) -> Result<Vec<Monitor>, MonitorError>;
      pub async fn get(&self, id: &str) -> Result<Monitor, MonitorError>;
      /// Checks (Texts table), stores, enables, evaluates, publishes `monitor_updated`; answers the monitor.
      pub async fn create(&self, new: NewMonitor) -> Result<Monitor, MonitorError>;
      pub async fn update(&self, id: &str, new: NewMonitor) -> Result<Monitor, MonitorError>;   // a person's only
      pub async fn delete(&self, id: &str) -> Result<(), MonitorError>;                         // a person's only
      pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<Monitor, MonitorError>;
      pub async fn mute(&self, id: &str, until: Option<DateTime<Utc>>) -> Result<Monitor, MonitorError>;
      pub async fn unmute(&self, id: &str) -> Result<Monitor, MonitorError>;
      pub async fn alerts(&self, q: &AlertsQuery<'_>) -> Result<Vec<Alert>, MonitorError>;
      pub async fn mute_alert(&self, id: AlertId, until: Option<DateTime<Utc>>) -> Result<Alert, MonitorError>;
      pub async fn unmute_alert(&self, id: AlertId) -> Result<Alert, MonitorError>;
      /// The monitors `list(None)` shows with `enabled: true`, for the daemon's idle rule (Decision 16).
      pub fn watching(&self) -> usize;
      /// The catalog's monitors: `list(None)`.
      /// One monitor's evaluation, for `create`, `update` and `set_enabled(true)` (the engine's two, task 8).
      pub(crate) async fn evaluate_one(&self, id: &str) -> Result<(), MonitorError>;
  }
  #[derive(Debug)]
  pub enum MonitorError { Invalid(String), NotFound, AlertNotFound, NotEditable, TooMany, InvalidMute, Store(StoreError) }
  impl MonitorError { pub fn code(&self) -> &'static str; pub fn message(&self) -> String }   // the Texts table
  // Its Display is its message(): `impl fmt::Display` by hand (`f.write_str(&self.message())`; for
  // `Store`, the store error's own text), `impl std::error::Error` with `source()` giving the
  // `StoreError`, and `impl From<StoreError> for MonitorError`.
  ```
  `evaluate_enabled` and `minute` are task 8's (nothing calls them before the engine exists).
  `watching()` counts what `list(None)` shows with `enabled: true`: a person's monitors and the monitors a loaded plugin declares (a plugin turned off but still loaded keeps its enabled monitors counted, which is visible and can be undone), never an enabled state row of a monitor `list` hides (Decision 19's orphan, whose plugin no longer loads: nothing can evaluate it, and nobody could turn it off). It reads an `Arc<AtomicUsize>` the service sets after every call that changes the list or an enabled mark and at the end of every pass of the engine (task 8), whose first pass runs as it starts; it never touches the store, so the daemon's idle closure (a plain `Fn() -> usize`) may call it.
  What is published, from each evaluation's `Change`s, by the one function `announce(change, monitor, now)`:
  - `Opened` / `Escalated`: if the alert is not muted now (its own, or its monitor's) → set `notified_at: now`, save, publish `AlertRaised`; muted → publish nothing here.
  - `Recovered`: not muted → `AlertRecovered`; muted → nothing here. `Updated`: nothing here.
  - After every evaluation, save the monitor's row with `evaluated_at: now` and `seen_at: now`, whether or not anything changed, so that `evaluated_at` says when the daemon last looked. Publish `MonitorUpdated(monitor)` once only when something else changed (a `Change`, the state, `stale`, the notes, or `open_alerts`). Every `save_monitor_row` the service makes sets `row.seen_at = now` (the store has no clock: the service passes it). A mute, an unmute, an enable, a disable, a created or changed monitor and a deleted monitor also publish `MonitorUpdated` (a deleted one with `enabled: false`, `open_alerts: 0`, state `ok`).
  - `mute_alert` / `unmute_alert` change the alert and publish `MonitorUpdated` of its monitor, nothing else.
  - `set_enabled(false)` calls `recover_live_alerts` and publishes only `MonitorUpdated` (Decision 10); `set_enabled(true)` records `enabled_at: now` and evaluates.
  - `create` / `update` run the checks in this order and answer the first: the label (shown text, 1 to 128 characters), the total (`list` length at 200: `TooMany`), the target and filter (`watch::check_target`, which also refuses a filter over `MAX_FILTER_BYTES` (4096) as compact JSON, `the filter is longer than 4096 bytes`, and a filter holding a blank text or a hidden character, as a manifest's: task 5), `check_rules` with the declared keys of the target (a shape: none), a `hold_secs` or `renotify_secs` that is not a `Span` multiple is refused as `BadHold` / `BadRenotify` (the wire carries seconds; the check converts them to the `m`/`h`/`d`/`w` text). `update` of a plugin's monitor is `NotEditable`; `enable`, `mute` and `unmute` accept any monitor.
  - Logging: `tracing::info!(monitor = %id, kind = kind.as_str(), "alert opened")` / `"alert recovered"` / `"monitor created"` (`MonitorKind::as_str`, task 2: a `MonitorKind` is not a `tracing::Value`); nothing else; no label, filter, message or record text.

- [ ] **Step 1: Write the failing tests** (`monitor_service.rs`; `FakeSources` from `tests/common/monitors.rs`; the bus is subscribed first and its events read; a wall-clock closure the test sets):

  ```rust
  #[tokio::test]
  async fn creating_a_monitor_checks_it_stores_it_evaluates_it_and_publishes_it() {
      // a valid NewMonitor over `tracker:issue`, level warn, with two open issues stored:
      // the answer has enabled == true, state Warn, open_alerts 2; the bus saw two AlertRaised and one
      // MonitorUpdated. Each refusal of the Texts table is its own request: a missing resource, an unknown
      // shape, a key that is not a role, a filter of the wrong kind, `each` without a level, a message
      // placeholder the resource does not declare, a 129-character label, and the 201st monitor (TooMany).
  }

  #[tokio::test]
  async fn a_muted_monitor_is_evaluated_and_shows_its_state_but_publishes_no_alert_events() {
      // mute the monitor, then store a matching record and evaluate: the alert is open and listed
      // (muted == true), state Warn, a MonitorUpdated was published, and neither AlertRaised nor
      // AlertRecovered was. Recover the record: the alert is Recovered, still no AlertRecovered.
  }

  #[tokio::test]
  async fn an_unmute_announces_nothing_and_an_alerts_own_mute_works_alone() {
      // opened while muted, then unmute: no AlertRaised. Mute one alert of two: only the other's
      // recovery publishes AlertRecovered.
  }

  #[tokio::test]
  async fn a_plugins_monitor_starts_disabled_and_cannot_be_changed_or_deleted() {
      // list shows `tracker:stale-issues` disabled, state Ok; update/delete are NotEditable; set_enabled(true)
      // evaluates it; set_enabled(false) recovers its alerts without an AlertRecovered and keeps them as history.
  }

  #[tokio::test]
  async fn deleting_a_monitor_removes_its_alerts() { /* ... */ }

  #[tokio::test]
  async fn a_level_that_rises_announces_again_and_one_that_falls_does_not() { /* count monitor */ }

  #[tokio::test]
  async fn debug_and_log_hold_ids_and_counts_only() {
      // Every text of the test's records, labels, messages and filter values contains "SECRET"; the
      // test binary's one log capture (`mod common;` and `common::logs::logs()`, called once before
      // anything logs, as `crates/server/tests/api.rs` and `command_plugins.rs` do) and every `{:?}`
      // of what the service returns hold none of it: `logs().lines_with(&["SECRET"])` is empty.
  }
  ```
  Also: an alert list's `state`, `monitor` and `before` filters reach the store; `mute(until)` in the past is `InvalidMute`; a past `muted_until` reads as `muted: false` in the monitor and the alert; `watching()` counts the enabled monitors after create, disable and delete, and an enabled state row saved for a monitor no source declares and no person made counts 0; an evaluation that changes nothing moves `evaluated_at` and publishes no `MonitorUpdated`; a person's filter over 4096 bytes, or one holding a hidden character, is `Invalid` with its sentence. The service is built with `MonitorService::with_clock(store, EventBus::new(64), Arc::new(fake), clock)`, the bus subscribed (`bus.subscribe(None).unwrap().live`, in the `#[tokio::test]` itself) before the first call; the file's fixtures, as every helper in a `tests/` file, never `unwrap` or `expect` (Global Constraints).

- [ ] **Step 2: Run them and see them fail to compile.**

- [ ] **Step 3: Write `service.rs`.** The service holds the bus as `LimitsMonitor` does (a clone of `EventBus`; the engine of task 8 ends by its cancellation token, so nothing outlives the daemon). The evaluation lock is a `tokio::sync::Mutex<()>` the service holds (an `Arc` of it): every evaluation (a call's, the engine's) takes it, so two never run at once. A mute whose `until` has passed reads as not muted wherever it is read (`muted_until > now`), and the minute clears it (task 8). `announce` and each call are their own functions; none over about 100 lines, none with `unwrap` or `expect` (a poisoned `std::sync::Mutex`, if one is used, is read with `unwrap_or_else(PoisonError::into_inner)` as the crate does).

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test monitor_service 2>&1 | tail -30`.

- [ ] **Step 5: The full check, then commit.** `feat(server): the monitor service, its mutes and its events`.

---

### Task 8: The engine, and the daemon with it

One task wakes on a sync's event, on the minute and on a change; the daemon starts it, and does not exit idle while a monitor is enabled.

**Files:**
- Create: `crates/server/src/monitors/engine.rs`
- Modify: `crates/server/src/monitors/service.rs` (`evaluate_enabled` and `minute`, which this task produces (task 7 does not: nothing would call them there), `renotify`, mute expiry, the purge), `crates/server/src/monitors/mod.rs`, `crates/server/src/api/mod.rs` (`AppState` gains `pub monitors: Option<MonitorService>`, after `programs`), `crates/smithagentsd/src/main.rs` (`start_monitors`, the `AppState` member, the idle count, the engine's shutdown), and each `AppState { … }` literal of the server's tests, which gains `monitors: None` and nothing else: `crates/server/tests/{api,compression,feedback_api,feedback_github,feedback_idea,plugin_actions,plugin_api,plugin_e2e,route_tokens,secrets_api,store_scaling}.rs` (`git grep -n "AppState {" -- crates/server crates/smithagentsd` lists them; `crates/app`'s `AppState` is another type and is not touched)
- Test: `crates/server/tests/monitor_engine.rs` (new); the daemon-process test of the idle rule is written in task 10 (it creates a monitor through the client's call)

**Interfaces:**
- Produces:
  ```rust
  impl MonitorService {
      /// Starts the engine: evaluates every enabled monitor once, then waits on the bus, the minute and `wake`,
      /// until `cancel` is cancelled. Never waits itself. Follows `ProgramService::start`.
      pub fn start(&self, cancel: CancellationToken) -> MonitorEngine;
      /// Evaluates each enabled monitor that watches one of `only`'s `(plugin id, resource)` pairs; `None`: all.
      /// Called by the engine alone.
      pub(crate) async fn evaluate_enabled(&self, only: Option<&HashSet<(String, String)>>) -> Result<(), MonitorError>;
      /// The minute's work, (1) to (4) below. Called by the engine alone.
      pub(crate) async fn minute(&self) -> Result<(), MonitorError>;
  }
  /// Owns the engine's task.
  pub struct MonitorEngine { cancel: CancellationToken, task: Option<JoinHandle<()>> }
  impl MonitorEngine {
      /// Cancels the task and waits for it to end; a panic in it is logged (`tracing::error!`), never re-raised.
      pub async fn shutdown(mut self);
  }
  impl Drop for MonitorEngine { /* cancel, then abort the task if still held, as ProgramServiceHandle does */ }

  // crates/server/src/api/mod.rs
  pub struct AppState { /* as now, and after `programs`: */ pub monitors: Option<MonitorService>, }

  // crates/smithagentsd/src/main.rs
  /// The monitors over `plugins`, and their engine started under `tasks`.
  fn start_monitors(store: &Store, bus: &EventBus, plugins: &PluginManager, tasks: &TaskScope) -> (MonitorService, MonitorEngine);
  ```
  The loop: subscribe to the bus first (live only), then `evaluate_enabled(None)`; on `resource_synced { plugin_id, resource }` add the pair to a dirty set and wake; on `Lagged` mark everything dirty; on the minute (`tokio::time::interval(60 s)`, the first tick skipped) run `minute()`; on `wake` (a call's change) evaluate what is dirty. A pass takes the dirty set and evaluates each enabled monitor that watches a dirty resource (`resolve` and compare; `None` means all). `minute()` does, in order: (1) clear every mute whose `muted_until <= now` (`MonitorUpdated`); (2) for every enabled monitor, re-read `stale` (`is_stale`), and fully evaluate it when its filter depends on time, it has a `hold`, or `stale` changed; (3) `renotify`: for each open alert of an enabled monitor with `renotify_secs`, not muted, whose `notified_at` (or `opened_at` when never) is at least that old: set `notified_at: now`, publish `AlertRaised`; this holds for a stale monitor too (staleness changes nothing about an alert that is already open); (4) the purge, on the first minute after the engine starts and then whenever the wall clock is an hour or more past the last purge (the service keeps the last purge's wall time; never a count of ticks, since a paused clock's `advance` fires one tick however far it moves): `purge_monitors(now, known ids)` (`known`: the ids `list(None)` shows; the store first renews their `seen_at`, task 3) and log `tracing::info!(alerts, monitors, "monitor history purged")`. Every evaluation, by the minute or by a pass, saves the row's `evaluated_at` (and `seen_at`) as task 7 says. Errors of a pass are logged once by monitor id with a fixed reason (`"the store could not be read"`) and the pass goes on to the next monitor.
  The engine's loop is split (`next_wake` for the `select!`, `pass` for the dirty set, `minute` in the service), none over about 100 lines.
  The daemon (`run` in `crates/smithagentsd/src/main.rs`, which builds every service before the router since the cleanup's Area 4; `run()` is already over 100 lines on `main` and stays as it is, the new lines added, not split: adding to a function already over the limit does not raise the clippy baseline): right after `let program_handle = program_service.start(bus.clone(), tasks.child_token());`, `let (monitors, monitor_engine) = start_monitors(&store, &bus, &plugins, &tasks);`, where `start_monitors` is `MonitorService::new(store.clone(), bus.clone(), Arc::new(plugins.clone()))` and `monitors.start(tasks.child_token())`; the `AppState { … }` literal gains `monitors: Some(monitors.clone())`; the idle closure (`IdleMonitor::new(opts.idle_timeout, ws_clients, move || …)`) gains `+ watching.watching()` over a clone moved into it (`watching()` counts what `list(None)` shows enabled, task 7: a monitor whose plugin no longer loads keeps no daemon up); after `serve` returns, `monitor_engine.shutdown().await` beside `program_handle.shutdown().await`, before `plugins.shutdown()` and `store.close()`. `AgentServiceConfig` and `AgentService` are not touched. With no enabled monitor `watching()` is `0` and nothing changes.

- [ ] **Step 1: Write the failing tests.** `monitor_engine.rs` follows `crates/server/tests/plugin_manager.rs`' environment: the store opened first (`Store::open_in_memory()`: its pool's connect has a timer of its own), then `tokio::time::pause()`, then its `freeze()` (a `spawn_blocking` that waits on a channel, held in the environment, so the paused clock never jumps to the next timer while SQLite answers from its own thread), a wall clock `base + (Instant::now() - t0)` as its `Env::clock()` makes, and `tokio::time::advance` to move both. Written again in this file, not shared, and without `unwrap` or `expect` (`env`, `env_on` and `Env::clock` on `main` unwrap: here each returns a `Result` the test unwraps, or uses `unwrap_or_else(|e| panic!("…: {e}"))`; Global Constraints). Never `#[tokio::test(start_paused = true)]`: the store must open first. A `FakeSources` (task 5) given the test's wall clock, so each `Watched`'s `last_ok_at` stays at the wall clock's now unless a test sets it (no monitor goes stale just because the clock moved); `Watched` the test changes; items written with `apply_page`; the bus's `resource_synced` published by the test as the manager does; between steps the test yields (`until(what, cond)`, as that file's) rather than sleeping.

  ```rust
  #[tokio::test]
  async fn a_sync_that_stored_something_evaluates_the_monitors_that_watch_it_and_no_others() {
      // two monitors, one over tracker:issue and one over tracker:other; store an issue, publish
      // resource_synced for tracker:issue, advance one millisecond: the first has an alert and its
      // `evaluated_at` moved to now; the second was not evaluated (its `evaluated_at` did not move).
  }

  #[tokio::test]
  async fn the_minute_raises_an_alert_that_only_time_makes_true() {
      // `updated_at older_than 2d`: a record 47 hours old, no sync event at all (FakeSources keeps
      // last_ok_at at the wall clock, so the resource is not stale); advance the wall clock and the
      // paused clock by 2 hours and 1 minute together: AlertRaised, with no resource_synced ever.
  }

  #[tokio::test]
  async fn a_for_that_is_not_yet_up_raises_nothing_until_the_minute_it_is() { /* for = "10m": advance 9 min nothing, 10 min Opened */ }

  #[tokio::test]
  async fn renotify_announces_an_open_alert_again_unless_it_is_muted() { /* 1h: advance, AlertRaised again; mute: silence; unmute: still none until the next renotify age; a monitor made stale (last_ok_at set old) still renotifies its open alert */ }

  #[tokio::test]
  async fn a_mute_that_has_ended_is_cleared_by_the_minute() { /* monitor_updated, muted == false */ }

  #[tokio::test]
  async fn a_lagged_subscription_evaluates_every_enabled_monitor() { /* a bus of capacity 4, ten events published while the engine's task is not polled */ }

  #[tokio::test]
  async fn a_restart_keeps_open_alerts_and_publishes_nothing_for_them() {
      // open an alert, stop the engine, start a second service over the same store: its first pass
      // changes nothing, publishes no AlertRaised, and a `for` that was pending is still pending
      // with its original `since`.
  }

  #[tokio::test]
  async fn a_resource_that_goes_quiet_reads_no_data_by_the_minute() {
      // last_ok_at 1 hour old with interval 300 s: after one minute the monitor is stale, state NoData
      // (no open alert), one MonitorUpdated; a fresh last_ok_at and a minute later it is Ok again.
  }

  #[tokio::test]
  async fn history_is_purged_on_the_first_minute_and_then_hourly() {
      // a recovered alert 31 days old is gone after the first minute; one that reaches 31 days old
      // later is kept until the wall clock is an hour past that purge, then gone (one advance of an
      // hour fires one tick: the purge goes by the wall clock, not a tick count).
  }
  ```
  And `a_stopped_engine_ends_its_task`: `start(token)`, then `engine.shutdown().await` returns, and a cancelled token alone also ends it (a `resource_synced` published after evaluates nothing). The daemon-process test of the idle rule needs a monitor made through the API: it is written in task 10, with the client's `create_monitor`.

- [ ] **Step 2: Run them and see them fail to compile.**

- [ ] **Step 3: Write the engine, `minute()` and the wiring.** The engine's loop owns a `tokio::select!` over `cancel.cancelled()` (first: `return`), the bus receiver, the interval and a `Notify` the service wakes after a change; it never `await`s an evaluation inside the `select!`'s arms except as the arm's body (so a slow store does not lose a tick: a missed tick behaviour is `MissedTickBehavior::Delay`). Then the `AppState` member: add the field, add `monitors: None` to each test literal listed under Files (nothing else in them changes), and the daemon's wiring and `start_monitors` as above.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test monitor_engine 2>&1 | tail -30`, then `cargo test -p smithagents-server --no-run` (every test literal of `AppState` compiles) and `cargo test -p smithagentsd 2>&1 | tail`.

- [ ] **Step 5: The full check, then commit.** `feat(server): the monitor engine; the daemon stays up while a monitor is on`.

---

### Task 9: The routes

**Files:**
- Create: `crates/server/src/api/monitors.rs` (the handlers, `use super::*;` as `api/actions.rs` does; `impl From<MonitorError> for ApiError`)
- Modify: `crates/server/src/api/mod.rs` (`mod monitors;` beside the other `mod`s, `use monitors::*;`, and the `.route(` lines inside `routes()`), `crates/server/src/api/plugins.rs` (the catalog's handler sets `Catalog::monitors`); the route for records by shape calls `monitors::watch::records_by_shape` with `PluginManager::monitor_inputs`
- Regenerate (never by hand): `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json` (`tools/contractgen` reads the routes from `crates/server/src/api/mod.rs`)
- Test: `crates/server/tests/monitors_api.rs` (new; its fixture builds the `AppState` as `tests/route_tokens.rs`' `async fn state(tmp: &TempDir) -> AppState` does, with `monitors: Some(MonitorService::with_clock(..))`), and `route_tokens.rs` (run as it is; its `AppState` literal got `monitors: None` in task 8)

**Interfaces:**
- Produces, all behind the token, JSON bodies, errors `{ "error": <code>, "message": <text> }` with the Texts table's codes and sentences, no refusal quoting a value the client sent:

  | Route | What |
  | --- | --- |
  | `GET /v1/monitors?plugin=` | `Vec<Monitor>`: plugins' declared (disabled until on), then a person's |
  | `POST /v1/monitors` | `NewMonitor` body (at most 16 KiB) → `201` and the `Monitor` |
  | `GET /v1/monitors/{id}` | one monitor (`github:review-waiting` or a UUID) |
  | `PUT /v1/monitors/{id}` | `NewMonitor` → the monitor; a plugin's is `409 monitor_not_editable` |
  | `DELETE /v1/monitors/{id}` | `204`; a plugin's is `409 monitor_not_editable` |
  | `POST /v1/monitors/{id}/enable`, `/disable` | the monitor |
  | `POST /v1/monitors/{id}/mute`, `/unmute` | `Mute` body (`{}` is for ever) → the monitor |
  | `GET /v1/alerts?state=open\|recovered\|all&monitor=&before=&limit=` | `Vec<Alert>`; `state` defaults to `open`, `limit` 1 to 500 and 100 by default, `before` an alert id (as the runs listing's); a key twice, an unknown `state`, a `limit` that is not a whole number or `before` that is not an id is `400` |
  | `POST /v1/alerts/{id}/mute`, `/unmute` | `Mute` body → the alert |
  | `GET /v1/records?shape=&filter=&sort=&limit=` | `ShapeRecords` (Decision 14): `shape` required; `filter` JSON of at most 4096 bytes (longer: `400 invalid_filter`, `the filter is longer than 4096 bytes`; a filter `ShapeError::BadFilter` refuses: `400 invalid_filter` with its sentence); `sort` `title`, `title:desc`, `updated_at` or `updated_at:desc` (default `updated_at:desc`; anything else `400 invalid_sort`: `sort is title, title:desc, updated_at or updated_at:desc`); `limit` 1 to 200 (50); an unknown shape `400 invalid_shape`: `no such shape` |
  | `GET /v1/catalog` | gains `monitors` (the handler sets `Catalog::monitors` from the service when one is set; else empty) |

  Handlers follow `api/actions.rs`' patterns: the query read as `run_filter` reads its pairs (`axum::extract::Query::try_from_uri`, a key twice refused, a value over 4 KiB refused), `json_body(&body)?`, `detached(&s.tasks, …)` (`api/error.rs`) for the calls that change state (a client that gives up must not cancel a create or a mute), `ApiError::new(StatusCode::…, code, message)` for each Texts row. A `Mute`'s `until` not in the future is `400 invalid_mute`. With `s.monitors` `None` every monitor and alert route is `503 monitors_unavailable` (`this daemon does not run monitors`), through one helper `monitor_service(&s) -> Result<MonitorService, ApiError>` written as `api/intents.rs`' `program_status` is; `GET /v1/records` needs none (it reads the store and the manager). Each handler documents nothing public (they are `pub(super)`), and none unwraps.

- [ ] **Step 1: Write the failing tests** (`monitors_api.rs`; `tower::ServiceExt::oneshot` with the token as the neighbours do):

  ```rust
  #[tokio::test]
  async fn a_persons_monitor_is_made_read_changed_muted_and_deleted_through_the_routes() {
      // POST (201, the Monitor with an id that parses as a UUID, enabled, evaluated), GET list shows it after
      // the plugin's declared one, PUT changes its label, POST mute with {"until": <future>} then GET shows
      // muted == true, POST unmute, DELETE 204 and a second DELETE 404 monitor_not_found.
  }

  #[tokio::test]
  async fn every_refusal_has_its_status_code_and_sentence() {
      // table-driven: (method, path, body) -> (status, error code, message from the Texts table):
      // 400 invalid_monitor for each rule of task 1 and task 5; 409 monitor_limit; 409 monitor_not_editable;
      // 404 monitor_not_found / alert_not_found; 400 invalid_mute (a time in the past); unknown key `on_alert`
      // is 400 (the body's own parse); a body over 16 KiB is refused by the body limit; none quotes the value sent.
  }

  #[tokio::test]
  async fn the_alerts_list_defaults_to_open_and_pages_by_before() { /* ... */ }

  #[tokio::test]
  async fn records_by_shape_answers_sorted_limited_and_says_what_it_left_out() { /* two plugins; more == true */ }

  #[tokio::test]
  async fn the_catalog_carries_the_monitors_and_a_daemon_without_the_service_answers_503() { /* ... */ }
  ```
  `route_tokens.rs` is run as it is: it must pass with the new routes (it reads `routes()`; a route declared outside it fails its checks).

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test monitors_api 2>&1 | head -20`.

- [ ] **Step 3: Write the handlers and add the `.route(` lines inside `routes()` before the token layer.** `routes()` is already over 100 lines on `main` and stays as it is: the new lines are added, it is not split (adding to a function already over the limit does not raise the clippy baseline). `MonitorError` becomes an `ApiError` through `impl From<MonitorError> for ApiError` in `api/monitors.rs` (its `MonitorError::Store` through the existing `From<StoreError>`; a stored row that cannot be read is the fixed `Corrupt` text of task 3, never a stored value).

- [ ] **Step 4: Make the wire files again.** The routes are part of the contract `tools/contractgen` writes: `cargo run -p contractgen -- generate`, then `cargo run -p contractgen -- check` exits 0 and `cargo test -p smithagents-core --test wire_schema` passes; commit the three regenerated files with this task (`WIRE_SCHEMA_HASH` follows by itself). `PROTOCOL` is not raised again: task 2 raised it for this plan.

- [ ] **Step 5: Run the tests** — `cargo test -p smithagents-server --test monitors_api --test route_tokens 2>&1 | tail -30`.

- [ ] **Step 6: The full check, then commit.** `feat(server): the routes of monitors, alerts and records by shape`.

---

### Task 10: The client's calls

**Files:**
- Create: `crates/client/src/api/monitors.rs` (`impl Client { … }` as `api/actions.rs` is, with `use super::Client; use crate::error::ClientError;`)
- Modify: `crates/client/src/api/mod.rs` (`pub mod monitors;` beside `pub mod actions;`), `crates/client/src/lib.rs` (re-export `AlertFilter` and `ShapeQuery` beside the `pub use api::…` line: the client's `mod api;` is private, so a test can name them only through the re-export)
- Test: `crates/client/tests/monitors.rs` (new), against the real `smithagentsd` as `crates/client/tests/actions.rs` starts one (the packed wasm fixture installed by a copy of its `install_with_actions(home)`, written again without `unwrap` or `expect` (it returns a `Result` the test unwraps, or uses `unwrap_or_else(|e| panic!("…: {e}"))`; Global Constraints), that writes the manifest with a `[[monitors]]` table, a person's monitor over its resource `items`; the daemon is given every stand-in flag and runs under both guard switches; no network, the fixture's address is `fixture.invalid`); it holds the daemon-process test of the idle rule (Decision 16), moved here from task 8 by the refresh

**Interfaces:**
- Produces on `Client` (each documents `# Errors`: "[`ClientError`] when the daemon cannot be reached or answers an error, with its code (the Texts table)"; and `ClientError::InvalidPathSegment` for an empty, `.` or `..` id):
  ```rust
  pub async fn monitors(&self, plugin: Option<&str>) -> Result<Vec<Monitor>, ClientError>;
  pub async fn monitor(&self, id: &str) -> Result<Monitor, ClientError>;
  pub async fn create_monitor(&self, new: &NewMonitor) -> Result<Monitor, ClientError>;
  pub async fn update_monitor(&self, id: &str, new: &NewMonitor) -> Result<Monitor, ClientError>;
  pub async fn delete_monitor(&self, id: &str) -> Result<(), ClientError>;
  pub async fn set_monitor_enabled(&self, id: &str, enabled: bool) -> Result<Monitor, ClientError>;
  pub async fn mute_monitor(&self, id: &str, until: Option<DateTime<Utc>>) -> Result<Monitor, ClientError>;
  pub async fn unmute_monitor(&self, id: &str) -> Result<Monitor, ClientError>;
  pub async fn alerts(&self, filter: &AlertFilter) -> Result<Vec<Alert>, ClientError>;
  pub async fn mute_alert(&self, id: AlertId, until: Option<DateTime<Utc>>) -> Result<Alert, ClientError>;
  pub async fn unmute_alert(&self, id: AlertId) -> Result<Alert, ClientError>;
  pub async fn records_by_shape(&self, query: &ShapeQuery) -> Result<ShapeRecords, ClientError>;
  // client types, as RunFilter is core's: AlertFilter { state, monitor, before, limit }, ShapeQuery { shape, filter: Option<Value>, sort: Option<String>, limit: Option<u32> }
  ```
  A monitor id is put in the path through `self.segments_url("/v1/monitors", &[id, "mute"], &[])` (each segment percent-encoded by `reqwest::Url::path_segments_mut`; `github:review-waiting` keeps its `:`); an alert id, a UUID, with `self.url(&format!("/v1/alerts/{id}/mute"))`; query values through `self.parse_url(..)?` and `url.query_pairs_mut().extend_pairs(&params)`, as `action_runs` does. Reads go through `self.fetch_read`, changes through `self.fetch_mutation` (`delete_monitor` through `self.send_mutation`), so every answer is read within the client's timeouts and size limits.

- [ ] **Step 1: Write the failing tests** (`crates/client/tests/monitors.rs`): against the real daemon, create a person's monitor, read it back, `mute`, `unmute`, list `alerts` (empty), `records_by_shape` for a shape no plugin has (`ClientError` carrying `invalid_shape`), update, `delete`, and the refusal of a plugin's monitor (`monitor_not_editable`, with the fixture manifest of this test declaring one `[[monitors]]` over `items`, `kind = "count"`, `alert_at = 1000`). The ids and error codes match the Texts table. And `a_daemon_with_an_enabled_monitor_does_not_exit_idle`, in the shape of that file's `the_daemon_stays_up_while_a_run_runs`: a daemon started with `--idle-timeout-secs 3` (and every stand-in flag, under both guard switches) in a temporary home; with no monitor enabled it exits after its idle seconds (its lockfile gone, `read_lockfile` as that test reads it); in a second home, a person's monitor created through `create_monitor` (enabled on creation), every client dropped: the daemon is still up after twice its idle seconds (`health()` answers), and once `set_monitor_enabled(id, false)` is called and the client dropped, it exits. This is the plan's one test that waits real time (Global Constraints), bounded as `the_daemon_stays_up_while_a_run_runs` is: one `tokio::time::sleep` of twice the idle seconds for "still up", and polls every 50 ms, for at most a minute (as `until_ended` does), for "exited"; nothing else in it sleeps. Every test of this file that leaves a monitor enabled disables it before it ends (the idle test does so as its last step), so that a daemon left behind by a killed run still exits when idle.

- [ ] **Step 2: Run them and see them fail to compile.**

- [ ] **Step 3: Write the calls.** `AlertFilter` and `ShapeQuery` derive `Debug, Clone, Default, PartialEq` (a derived `Debug` is right for them: the daemon never logs a client's query; Global Constraints); nothing here unwraps.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-client --test monitors 2>&1 | tail -20`.

- [ ] **Step 5: The full check, then commit.** `feat(client): calls for monitors, alerts and records by shape`.

---

### Task 11: A monitor GitHub ships, and an alert through a real daemon

**Files:**
- Modify: `plugins/github/plugin.toml`, `plugins/github/tests/manifest.rs`
- Test: `crates/server/tests/monitors_e2e.rs` (new; uses `#[path = "common/copied_daemon.rs"] mod copied_daemon;` and `#[path = "common/work_standin.rs"] mod work_standin;` as `command_plugin_e2e.rs` does)

**Interfaces:**
- Produces: in the GitHub manifest, after its resources, the design's own example, shipped off:
  ```toml
  [[monitors]]
  id = "review-waiting"
  label = "Pull request waiting over two days"
  resource = "pull_request"
  where = { status = ["open"], updated_at = { older_than = "2d" } }
  kind = "each"
  level = "warn"
  message = "{title} has waited since {updated_at}"
  ```
  (`status` is the pull request's enum with the `status` role (`draft`, `open`, `merged`, `closed` on `main`), so it is filterable; `updated_at` always is.)

- [ ] **Step 1: Write the failing tests.** In `plugins/github/tests/manifest.rs`: `the_manifest_ships_one_monitor_and_it_parses` (that file's `manifest()` has `m.monitors().len() == 1`, id `review-waiting` (the daemon shows it as `github:review-waiting`), kind `each`, level `warn`, and `Manifest::parse_strict` of the same text succeeds: no unknown key). In `monitors_e2e.rs` (imports as `command_plugin_e2e.rs`': `use smithagents_plugin_workbrokr::{MANIFEST, PLUGIN_ID}; use copied_daemon::{CopiedDaemon, PATIENCE}; use work_standin::StandIn;`), a copy of this build's `smithagentsd` over a temporary home with the workbrokr plugin and the stand-in `work` (`let work = StandIn::with_pages(&[("effort", PAGE)]); let d = CopiedDaemon::start(&[(PLUGIN_ID, MANIFEST)], Some(&work.command_path())).await;`, which passes every stand-in flag and runs under both guard switches; never the real `work`), pages the test writes (two efforts, one `parked`, one `active`; `state` is the effort's enum with the `status` role), each later page set with `work.page("effort", None, json)` and the sync asked for with `d.client.sync_plugin_resource("workbrokr", "effort")`; the waits are that file's `wait_for_resource_synced(&d, &mut events, "effort")` pattern, written again here without `unwrap` or `expect` (a helper in a `tests/` file returns a `Result` the test unwraps, or uses `unwrap_or_else(|e| panic!("…: {e}"))`; Global Constraints). Each test that enables a monitor disables it before it ends, so that a daemon left behind by a killed run still exits when idle:

  ```rust
  #[tokio::test]
  async fn a_parked_effort_raises_an_alert_and_finishing_it_recovers_it_with_no_client_open() {
      // 1. start the daemon, sync efforts once (the stand-in's pages).
      // 2. create a person's monitor over `workbrokr:effort`, `{"state": ["parked"]}`, each, warn, through the client.
      // 3. open the event stream: expect AlertRaised for the parked effort, then MonitorUpdated (state warn, open_alerts 1).
      //    GET /v1/alerts?state=open has exactly one alert whose record is that effort.
      // 4. DROP every client and event stream; rewrite the stand-in's page so the effort is `finished`; ask the daemon to sync
      //    the resource by a request with a fresh client (the sync is the cause; the evaluation must need no one):
      //    read GET /v1/alerts?state=recovered: the alert is Recovered; the monitor is Ok.
      // 5. the daemon's log (`d.log()`) holds the monitor's id and the line it always writes
      //    ("marked agents left working"), and no effort id, title, branch or the filter's value.
      // 6. disable the monitor (`set_monitor_enabled(id, false)`) before the test ends.
  }

  #[tokio::test]
  async fn a_plugins_monitor_is_off_until_turned_on() { /* the github manifest is not loaded here: use workbrokr's
      MANIFEST with one `[[monitors]]` appended by this test (`format!("{MANIFEST}\n[[monitors]]\n…")`, handed to
      CopiedDaemon::start); GET shows it disabled; enable it; an alert appears; disable it before the end. */ }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-github --test manifest 2>&1 | tail`, then `cargo test -p smithagents-server --test monitors_e2e 2>&1 | tail -30`.

- [ ] **Step 3: Add the manifest block and write the end-to-end test.** The test waits only through bounded event or status polls (`wait_for_plugin` and `wait_for_resource_synced` of `command_plugin_e2e.rs`, each bounded by `PATIENCE`); never `sleep` for an outcome.

- [ ] **Step 4: Run the tests again.**

- [ ] **Step 5: The full check, then commit.** `feat(plugins): GitHub ships a monitor; an alert end to end`.

---

### Task 12: The guide

**Files:**
- Modify: `docs/plugins.md`
- Modify: `docs/workspaces.md` (one sentence: the list of what keeps a daemon up, "until it has been idle for ten minutes: no app connected to it, no agent working, no Feedback submission running and no intent waiting for a limit to end", gains "and no monitor turned on", per ruling 1)
- Test: `crates/app/tests/vocabulary.rs`, the test that reads the guides (`docs/*.md`); `crates/server/tests/vocabulary.rs` reads only the server's and core's source, and both run in the full check; and a new `the_guides_monitor_examples_parse` in `crates/plugin-protocol/tests/monitors.rs`

**What to write** (plain English, in the voice of the surrounding sections; no Workspace, "monitor" and "alert" only; made-up values):

- A new section `## Monitors and alerts` after `## Actions` (before `## Icons`): what a monitor is (a filter the daemon keeps watching, using the one filter grammar), the two kinds with a worked manifest example each (the design's `review-waiting`; a `count` monitor with `warn_at`, `alert_at` and `compare = "at_most"`), `for`, `renotify`, `message` and its keys, where monitors come from (a manifest's, off until turned on; a person's, over a resource or a shape across plugins, with the roles-to-fields rule and the left-out note), states (`ok`, `warn`, `alert`, `no_data` and `stale`), when evaluation happens (after a sync that stored something, once a minute for time, when a monitor is changed, at start) and that **no client is needed**, that **a daemon with an enabled monitor does not exit for idleness** (and how to stop it), alerts (open, recovered, kept 30 days, nobody resolves one by hand, the 500 cap), muting (what it silences and what it does not, unmute announces nothing), disabling and deleting, that a monitor **changes nothing and starts nothing**, the limits (16, 200, 256, 500), and what is not built (follow-ups: D7; the app's "Alerts" tool and notifications: the next plan).
- In `## The API`: a row per route of task 9 with its codes, the three events and what each carries and when it is NOT published (a muted alert), `GET /v1/records` and its cut (no paging, `title` and `updated_at` sorts), the catalog's `monitors`.
- In `## The manifest`: the `[[monitors]]` table's keys, that the contract version is unchanged (a contract-1 plugin may declare monitors), that a key the table does not have (`on_alert`, `shape`) is ignored with a note by the daemon and refused by the packer, and that a daemon built before monitors loads such a manifest and ignores its `[[monitors]]` (noted as an unknown field), so the plugin runs there without them.
- In `## Not built yet`: take out what this plan built and name what waits (follow-ups, the app, paging of records by shape, sorting by a role).
- The data this daemon keeps: the three tables, in the daemon's database (`smithagents.db`), not the plugin cache (`smithagents-cache.db`, which may be emptied and synced again: a monitor over a resource with no successful sync recorded reads `no data`, and its open alerts stay open; while a listing that spans runs is still going, an alert whose record is not back yet stays open), and that a person's monitors are in the database, not a file. The guide never says that a change of a plugin's settings forgets its sync: on `main` it does not (only a repair of unreadable state, and a resource the manifest no longer declares, remove a resource's sync record).

- [ ] **Step 1: Write the section and edits.** Every example manifest in the section parses: `the_guides_monitor_examples_parse`, in the shape of `crates/plugin-protocol/tests/manifest.rs`' `the_guides_command_manifest_example_parses`, reads the guide with `include_str!("../../../docs/plugins.md")`, takes the text after the heading `## Monitors and alerts` up to the next `\n## `, extracts its fenced `toml` blocks (`split("```toml\n")`) and `Manifest::parse_strict`s each after appending it to a base manifest the test writes, without monitors, that declares every resource the examples name with the fields they use (asserting at least two blocks). The examples hold only `[[monitors]]` tables, never a `host = "command"` line (`the_guides_command_manifest_example_parses` asserts the guide has exactly one such block).
- [ ] **Step 2: Run** `cargo test -p smithagents-plugin-protocol --test monitors 2>&1 | tail` and the guides' vocabulary test, `cargo test -p smithagents-app --test vocabulary 2>&1 | tail` (the server's, `cargo test -p smithagents-server --test vocabulary`, reads no guide but runs in the full check too).
- [ ] **Step 3: The full check, then commit.** `docs: monitors and alerts, the daemon's side`.
