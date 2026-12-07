# Monitors and Alerts in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-06.** Written against `main` at `fcc40ae`, which holds D5 plan 1 (merged at `e4e1860`, decision 157): not built. This is the SECOND of two plans for part D5 of the roadmap, the app's side of the plugin design's item 5. It builds the "Alerts" tool (open alerts and monitors, with the mute, turn on, turn off, edit and delete buttons), "Save this filter as a monitor" on every table, the status-bar message and the operating-system notification when `alert_raised` arrives, and a mark in an alert's tone on the rail entry of each tool that shows the watched resource. It changes nothing in the daemon, the wire or the database: no migration, no `PROTOCOL` change, no contract change. Prompt-based operations (D7) and a monitor's follow-ups are in neither plan.

**Goal:** A person sees what the daemon's monitors found without opening a table: a new alert shows as a line in the status bar and as an operating-system notification while the app is open, the "Alerts" tool lists the open alerts and the monitors (with their state, notes and mute), a tool's rail entry carries a dot in the tone of the worst open alert on what it shows, and any table's filter can be saved as a monitor.

**Architecture:** The app follows the pattern its "Changes" tool built (D3's app side). A GPUI-free `MonitorsModel` (`monitors.rs`) holds the daemon's monitors and open alerts inside `ShellModel` and `PluginsState`, beside `ActionRunsModel`, fed by `Action`s and by the three events; a new command trait `MonitorCommands` (the link, and a fake in the tests) carries the reads and the changes; an `AlertsWatch` view-less entity reads at connect and again after `monitor_updated` (decision 148), and tells a raised alert once through a `Notifier` seam; pure view models (`alert_notice_vm.rs`, `alerts_vm.rs`, `monitor_form_vm.rs`) make every sentence and row; the "Alerts" tool is a second built-in view of the bottom pane, drawn from its own rows with the table's cells and tones (`table_vm::Cell`, `tone_token`); the monitor's form is `form_vm`/`InputForm`, the one form renderer. The one operating-system call is `App::show_system_notification` of GPUI, made only by a `PlatformNotifier` that the production shell factory adds and no test builds. The watch, the model and the notice are per `ShellServices` (the model is in `PluginsState`, one per `ShellServices`), never a process global, so B3's plan 3 (every active runtime connected at once, one session each) can run one set per session without changing them.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (pinned `=0.11.0`; its `gpui-pre` 0.3.14 has `App::show_system_notification` and `SystemNotification`), `smithagents-core` and `smithagents-client` types as they are; chrono, serde_json, thiserror, tracing; **no new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`: 4.7 ("Monitors and alerts", all of it, above all "Notifying", "Seeing them", "Muting"), 4.10 (the routes and the three events), 4.11 ("The app": "The 'Alerts' tool, and 'Save this filter as a monitor' on every table", "Tones map to theme tokens. No view holds a colour", "No view is written for a particular plugin"), 7 (item 5), 8 and 9 (calls 11, 12, 22, 23, 24). Read it before any task. Context, read in this order: `docs/superpowers/plans/2026-12-03-monitors-and-alerts.md` (plan 1: its Decisions 8, 9, 10, 16, 18, 19, 20, the Texts table) and `docs/plugins.md`'s "Monitors and alerts" (what the daemon does, as built); `docs/superpowers/plans/2026-12-02-plugin-actions-in-the-app.md` (the pattern this plan copies: the model, the commands, the watch, the view models, the Changes tool, the form renderer); `docs/superpowers/plans/2026-11-29-plugin-tools-in-the-app.md` (the rail from data, the bottom pane, the table); `docs/superpowers/specs/2026-12-04-desktop-shell-architecture-design.md` (`ShellServices` and the domain entities).

## Global Constraints

- **Words.** A **monitor** is a filter the daemon keeps watching; an **alert** is a monitor, and for `each` a record, being out of `ok` (design 4.7). A **Workspace** is never a "Space". Where agents run is a **runtime**; a Workspace is never said to "run on" or "be on" a machine; the app says "the daemon on `<runtime>`", where `<runtime>` is `ShellState::runtime_name()` (already a name in a sentence), as the Changes tool does. A **tool** is an entry on the rail a plugin declares: "Alerts" is a built-in entry of the app, not a plugin's tool, and its sentences never call it one. A **prompt-based operation** is D7's and appears nowhere here. The older name "singularity" is never used. Two vocabulary tests read every sentence of the app and the guides (`crates/app/tests/vocabulary.rs`, and the server's `crates/server/tests/vocabulary.rs` over the daemon's source); both run in every gate.
- **Sentences.** Every sentence a person reads is the design's, one quoted in the Texts table below (the plan's decisions write them), or the daemon's own, shown as the daemon gave it (`command_error_text`, one line, cut by `shown_text`). A task invents no other sentence.
- **Nothing a plugin, a person or a service typed is drawn raw.** A monitor's label, an alert's message and record title, a monitor's note and a plugin's name are text the app does not control: each is shown through `crate::tools_vm::shown_text` (one line, hidden characters made spaces, cut to a bound), in a row, the status bar and the operating-system notification alike.
- **One daemon at a time.** The shell is connected to the shown runtime's daemon and to no other (`AppRoot::shown_runtime`). The monitors and alerts the app holds are that daemon's; each daemon owns its own, and nothing is summed or merged across runtimes. A switch of runtime drops the shell and with it everything held here.
- **Never the "none" of an unknown list.** The app never says "no alerts" or "no monitors" while the lists are not known (not connected, loading, or unreadable): it says which. It never reads the catalog's `monitors` for them (decision 157 e: an empty catalog `monitors` means "none, or unreadable now"); it reads `GET /v1/monitors` and `GET /v1/alerts`.
- **A notification is told from a live `alert_raised` only.** Never from a listing, a reload, a reconnect or a replayed event (events at or below the last `seq` are dropped by `ShellDispatcher::dispatch_all` before any domain sees them, and by `ShellModel::apply` for the facade's copy); never for an alert that is muted; never while the model does not know its alerts. A burst is counted, not repeated (Review Focus 1). The one counter is Task 4's: what gets a serial, what moves `told`, what a burst's total is and what is posted are stated once there.
- **The seam.** No test, check or gate shows an operating-system notification, asks the operating system for permission to notify, opens a native dialog, captures the screen, lists windows or launches the desktop app. The operating system is reached through `Notifier` only; `ShellOptions::notifier` is `None` by default and means `NoNotifier`; `PlatformNotifier` is built in one place, the production shell factory in `open_main_window` (`crates/app/src/lib.rs`), beside the real capturer and file picker, and a test (Task 4) reads the sources to pin that. Tests bring a recording `FakeNotifier`.
- **Never the screen or the real app in tests.** The app's tests drive its model and view models, and the headless windows the repository's tests already open (`common::ui::open_shell_options`).
- **No test opens the real `~/.smithagents`**; feature-branch builds never open it.
- **No test runs a real program** (`claude`, `agy`, `codex`, `gh`, `mise`, `agent-browser`, `ssh`, `docker`), not even `--version`; stand-ins start with `#!`, have their guard line in their first five lines, and are warmed only through `smithagents_test_support::warm` or written by `shell_script`; never clear a guard variable or drop a stand-in flag. No task of this plan starts a daemon or a stand-in at all.
- **The app's log** never holds a variable's name, a reference, a runtime's or Workspace's name, a destination, a folder, a path, a failure's sentence or error text, or what the owner typed. A monitor's label and filter, an alert's message and record text, a note and a notification's text are what the owner typed or a service sent: never logged. The app logs ids (a monitor's, an alert's), counts, a level, a kind and a refusal's status and code (`LinkError::logged`). Task 3 writes `crates/app/tests/monitors_log.rs`, a binary with ONE test (the process's global `tracing` subscriber can be set once, as `actions_log.rs` explains); Tasks 4, 7 and 10 add steps to that one test, as `actions_log.rs`'s header says its later tasks did, and the file's header lists every flow.
- **Colours are theme tokens.** `status-ok`, `status-warn`, `status-error`, `status-info`, `muted-foreground` and `destructive`, through `theme_adapter::token_paint`; no view holds a colour value. `themegen check` is part of the gate.
- **A migration file is immutable once committed or run.** This plan adds none. `smithagents_core::PROTOCOL` is not raised and no wire type changes; a task that finds it needs either stops and reports BLOCKED.
- **The lints.** The workspace's clippy lints include `unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines` and `cognitive_complexity` at `warn`; the gate keeps those six as warnings and prints `clippy baseline warnings N`; this plan never raises N, and each task's report gives N before and after. Code outside tests has no `.unwrap()` and no `.expect()`; a helper in a `tests/` file never calls them (it returns a `Result` the test unwraps, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module); every public function returning a `Result` has a `# Errors` section; no new function is over about 100 lines (split it into named helpers). Render and build functions of views are the usual place this bites: split them as `changes.rs` does.
- **Kit names in tests** are imported one by one: with `test-support` on, a glob import would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.
- **The repository is public:** made-up values that look made up (`octo/alpha`, `checkout`, `review-waiting`); no personal names, emails, tokens or home-directory paths in code, tests, fixtures, comments or docs.
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, run in the foreground with the longest timeout available and judged by `cargo test exit 0` and the three other exits it prints (clippy, fmt, themegen), never by adding up pass counts. If it prints `GATE BUSY` (exit 75), another check was running: run the very same command again, as often as it says so. Three unclean runs in a row: stop and report BLOCKED. No test `smithagentsd` may be left running. (Decision 136: where the coordinator's dispatch says the builder does not run the full check, the builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates it touched, and the coordinator runs the gate on the commit.)
- **One commit per task**, message in the style of `git log` (`feat(app): …`), ending with the co-author trailer your session gives. Never push, never open a pull request.

## Review Focus

1. **A raise that is never told, and a flood.** The daemon publishes `alert_raised` and then `monitor_updated` for the same evaluation, and `monitor_updated` starts a re-read whose answer can land before the tell window ends: a load must never swallow a live raise (`told` moves only when something is told). Pinned first in Task 4 (`a_raise_then_its_monitor_update_and_a_quick_re_read_still_tell_once`, `after_a_forget_one_new_raise_reads_as_one_alert`). The first evaluation of an `each` monitor can open hundreds of alerts at once, and a reconnect, a reload or a replayed event must not read as "new". The status bar says one line for a burst, the operating system gets at most three notifications and one that counts the rest, and a load tells nothing. Pinned in Task 1 (`a_load_tells_nothing_and_a_raise_after_it_tells_once`, `a_muted_raise_gets_no_news_and_no_serial`), Task 4 (`a_burst_of_raises_tells_three_and_counts_the_rest`, `a_muted_alert_tells_nobody`, `a_load_and_a_reconnect_tell_nothing`, which also replays a seq through the dispatcher) and Task 3 (`events_before_the_first_load_are_folded_into_it_and_told_to_nobody`).
2. **A row that is not true.** `monitor_updated` carries no alerts, and a delete looks like a turn off (`enabled: false`, no alerts, state `ok`), a turn off recovers its alerts with no `alert_recovered`, and an alert that opened muted recovers in silence (decision 148). So neither list is kept from events alone: `monitor_updated` re-reads both, at most one read at a time and one every two seconds, and an answer that began before an event never undoes it. Decision 148's other half, never on `alert_recovered` alone, is pinned by Task 1's `an_alert_recovered_alone_asks_for_no_re_read` and Task 3's `a_recovery_alone_reads_nothing_again`. Pinned in Task 1 (`a_monitor_with_no_open_alerts_drops_its_rows_at_once`, `a_read_that_began_before_an_event_does_not_undo_it`, `a_deleted_monitor_is_not_brought_back_by_its_late_update`) and Task 3 (`a_monitor_updated_reads_again_once_and_a_deleted_monitor_goes`, `a_burst_of_updates_is_read_once_and_then_once_more`).
3. **"None" while it is not known.** A daemon that cannot be read, a list still loading and a daemon never connected each say what they are and never "No open alerts." Decision 157's carry (the app reads `GET /v1/monitors`, never the catalog's `monitors`) is pinned by Task 3's `a_connected_shell_reads_the_monitors_and_the_first_page_of_alerts` (the calls sent are exactly `Monitors` and `OpenAlerts`) and its source scan `the_watch_reads_the_monitor_routes_and_never_the_catalog`, which Task 5 extends to `alerts_vm.rs`. Pinned in Task 6 (`the_pane_never_says_none_while_the_lists_are_not_known`).
4. **What a stranger typed.** An alert's message and a record's title may be a stranger's (an issue's title in a public repository): hidden characters, line breaks, bidirectional marks and very long text must be one clean, cut line in a row, in the status bar and in the notification. Pinned in Task 4 (`a_message_with_hidden_characters_is_one_clean_line_everywhere`) and Task 5.
5. **Silence is silence.** A muted alert or monitor notifies nobody and puts no dot on the rail (it is still listed, with its mute, as design 4.7 says: "a mark beside the state"); an unmute announces nothing; a recovery says nothing. And the log: no label, filter, message or note reaches it on any path. Pinned in Task 4, Task 8 (`a_muted_alert_marks_no_tool`) and Task 3's `monitors_log.rs`, extended by Tasks 4, 7 and 10.

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **The "Alerts" tool is a built-in view with its own rows, not the plugin table (a recorded departure from the design's 4.7 "Seeing them", the coordinator's decision 160, for the owner).** The design says monitors and alerts "are themselves records with typed fields, so the generic table draws that tool too" (4.7) and plan 1's Decision 20 left the how to this plan. Task 12's "not built" item names "monitors and alerts drawn through the generic table". `TableModel` is a paged reader of one plugin resource's `ResourceItem`s under a `ViewInfo` and a list of `FieldInfo`s the daemon's catalog gives; alerts and monitors come from their own routes, change by buttons and are not a plugin's resource, so drawing them through it would mean inventing a fake plugin, fake fields and a fake paging. The tool instead builds its rows (`AlertRowVm`, `MonitorRowVm`) from `Alert` and `Monitor` and draws their cells with the table's own pieces: `table_vm::Cell` (`Chip` for a level and a state), `table_vm::tone_token` for the tones the design names (`warn` → `status-warn`, `alert` → `status-error`, `no_data` → `muted-foreground`), `intent_vm::age_text` for ages and `tools_vm::shown_text` for text. It is a second built-in view of the bottom pane beside Changes (the precedent: a built-in with its own model, watch and view), not an entry in the plugins' tool list. *If wrong:* the tool's rows become a synthetic resource later; the model and the commands stay.
2. **How the lists are kept.** A removed monitor's id is kept by the model until a load lacks it, and a `monitor_updated` for it is ignored (a delete is published as a turn off, which would otherwise bring the row back as `Off`). Events fold in at once: `alert_raised` adds an open alert, `alert_recovered` drops it, `monitor_updated` replaces the monitor and, when it says `open_alerts` is 0, drops that monitor's rows (so a turn off or a delete empties its rows at once). Because the three events cannot tell a delete from a turn off or show a silent recovery, every `monitor_updated` also marks the lists "to be read again": `AlertsWatch` reads `GET /v1/monitors` and the open alerts again, one read at a time and at most one start every two seconds (`REREAD_GAP`, a timer on GPUI's background executor, so a test advances the executor's clock and waits for nothing real). This keeps plan 1's fix-list item 21 (c) off a hot path: a pass over 200 monitors reads the list once, not 200 times. A read that began before an event never undoes it: the model keeps the copies events changed since the read began ("touched") over the answer's. *If wrong:* a flicker for one answer's time, or one stale row until the next event.
3. **Where the state lives.** `MonitorsModel` is held by `ShellModel` and by `PluginsState`, as `ActionRunsModel` is, and driven by new `Action`s; no eighth domain entity. `dispatch_all` marks the plugins domain changed for them. *If wrong:* the model moves to its own entity; the VMs read it through an accessor either way.
4. **The commands are a trait of their own, `MonitorCommands`,** as `SecretCommands` is: the link implements it, `ShellOptions::monitor_commands` injects a fake. `ToolCommands` has exactly two implementations (the link and `FakeTools`); extending it would put eleven methods into `FakeTools` and its dozens of users for a feature that is not a plugin tool's command. *If wrong:* the eleven methods move into `ToolCommands`.
5. **The operating-system notification goes through GPUI, with no new crate.** `gpui-pre` 0.3.14 (what `gpui-kit` 0.11.0 resolves) has `App::show_system_notification(SystemNotification { tag, title, body, actions })`; its macOS platform posts through `UNUserNotificationCenter` lazily (nothing touches the notification center, so no permission prompt, until the first post), does nothing outside an app bundle ("system notifications disabled: not running from an app bundle") and needs no `set_app_identity` there. A notification's `tag` is `alert-<alert id>`, so a `renotify` replaces the earlier one for that alert. No action buttons and no response handler: a click brings the app forward and that is all; the design says nothing of a click opening the alert (4.7, 4.11), and GPUI 0.3.14 offers `App::on_system_notification_response` with the notice's `tag`, so a later plan can open the alert's row (the guide's "not built" item says so). *If wrong:* a crate (`notify-rust` is already in `Cargo.lock` through GPUI) behind the same `Notifier`.
6. **A burst.** One live `alert_raised` is one status-bar line and one notification. When one dispatch tells several (an evaluation raising 300 alerts), the status bar says `<n> new alerts, in Alerts` and the operating system gets the oldest three held (of the newest 64) as notifications of their own and one more, `More alerts`, that counts the rest (the shape of `MAX_DONE_NOTICES` in the Changes watch). *If wrong:* a constant.
7. **The status bar takes an `Info` line for both levels,** the level as its first word (`Warn: …`, `Alert: …`). `StatusKind::Error` is for failures: it stays until replaced and draws a red dot, which an alert that recovers in a minute must not leave behind; `StatusKind` has no warn kind and this plan does not add one. The tones are carried where the design carries them: the rail's dots, the rows' chips and the notice's title word. An alert line never replaces a standing `Error` in the status bar (the operating-system notice is still posted). Tells are gathered over a 250 ms window (`TELL_WINDOW`) so a burst the link's pump split across dispatches is still one line and one count. *If wrong:* a `Warn` kind in `StatusKind`.
8. **The rail.** The "Alerts" button follows the Changes button, with the dot of the worst open alert that is not muted (`warn` → `status-warn`, `alert` → `status-error`); each plugin tool's dot is the worse of its plugin state's mark and its alerts' tone, and its accessible label says both. An alert marks the tools whose view shows the resource it is about: an `each` alert by its record's plugin and resource, a `count` alert by its monitor's target, and a count over a shape every resource of that shape (`ResourceStatus::shape`). A tool shows a resource through its view's `resource` and its children's. **A muted alert marks nothing** (it notifies nobody; the Alerts entry still lists it with its mute). *If wrong:* muted alerts also mark.
9. **Only the shown runtime's daemon is heard (the coordinator's ruling 1, carried to B3 plan 3).** A Workspace's other runtimes have no shell and no link, so an alert on one of them notifies nobody until that runtime is shown; it is then in that runtime's Alerts list, and told only if it is new (no notice from a load, a reconnect or a replay). An alert raised as a person switches runtime is listed, not told. This plan builds the watch, the model and the notice per `ShellServices`, so B3's plan 3 runs one per connected runtime without changing them; it needs each session's own `MonitorsModel`, and the `alerts-more` tag made per runtime (carried to B3 plan 3's brief in the ledger by the coordinator).
10. **"Save this filter as a monitor" makes a monitor over one resource,** from a button that reads `Save this filter as a monitor…` (the design's words). The table's filter names that resource's field keys; a shape monitor's filter names roles, which a table cannot say. Shape monitors stay made through the API (the guide says how), and the Alerts entry shows, mutes, turns on and off and deletes them like any other (a shape monitor's target is shown as `shape <name>`, its notes as the daemon gave them). **Editing** a person's monitor changes its name, kind, thresholds, waits and message, never its target or filter; to change the filter, save the table's filter again and delete the old one. *If wrong:* a filter editor in the sheet, later.
11. **An empty filter is allowed,** as the daemon allows it (`{}` is no condition). The sheet says so in a line, `No condition: every record matches.`, rather than refusing. *If wrong:* the app refuses an empty filter.
12. **Spans are typed as the guide writes them** (`10m`, `2h`, `1d`, `1w`: 1 to 9999 followed by `m`, `h`, `d` or `w`) and sent as seconds (`hold_secs`, `renotify_secs`); an empty box is none. A monitor read back shows its span in the largest unit that divides it. *If wrong:* a choice list.
13. **Muting is three fixed choices** (`For an hour`, `For a day`, `Until I unmute`); the end time is the model clock (`ConnectionState::now`, a `DateTime<FixedOffset>`, taken `with_timezone(&Utc)`) plus the span, so a test fixes it. A mute on a monitor and on one alert are the same menu. *If wrong:* a date picker.
14. **Recovered history is read on demand,** not held in the model: `Show recovered` reads the newest 100 recovered alerts (`GET /v1/alerts?state=recovered&limit=100`) into the view, `Hide recovered` drops them, and a reload of the view reads again. Nothing is notified for them. The daemon keeps them 30 days (at most the newest 5,000 per monitor). *If wrong:* a per-monitor history later.
15. **Plan 1's fix-list item 21 is placed as follows** (each part is judged by "does a screen of this plan show something wrong because of it"): **(a) M4** (the minute re-reads only the all-stale mark): left on the list. The Alerts entry shows a monitor's `notes` and `evaluated_at` exactly as the daemon gives them, so a `no data from …` note that stays until a sync stores something is a late note the app shows truthfully with its age, never a wrong alert, state or notification; the fix is the daemon's engine and needs no field the app reads. **(b) M5** (no note for an unloaded plugin's kept alerts): left on the list. The app lists such an alert with its record's plugin and resource named (`record.plugin_id` and `record.resource`, as shown text), which tells a person where it is from; the note would be one more line on a row. **(c) M6** (the reads at the caps): left on the list, and not made worse: Decision 2's two-second gap keeps this plan to one `GET /v1/monitors` per two seconds at most, and the daemon's own pass is its cost. **(d)** (the purge's bound ordered by `recovered_at`): left on the list. It shows only in "Show recovered" and only for a monitor with over 5,000 recovered alerts in 30 days. **(e)** (two log pins shown failing): left on the list; they are the daemon's tests. A builder who finds a screen of this plan is wrong because of (a) or (b) says so in the report; none does by design. *If wrong:* (a) or (b) join a daemon fix batch.
16. **No daemon change.** Every field the app reads exists on `Monitor` and `Alert` as plan 1 built them. No migration (so no `0018`), no `PROTOCOL` raise, no `CONTRACT_VERSION` change; the wire files are not regenerated. *If wrong:* a task stops and reports BLOCKED.
17. **A plugin's monitor cannot be edited or deleted** (`monitor_not_editable`, plan 1's Texts table): its row offers `Turn on`/`Turn off` and the mutes only. A person's offers `Edit…` and `Delete…` too. A refusal the daemon still gives is shown as it gave it.
18. **The first read of open alerts is at most 1,000** (two pages of 500, `before` the last id of the first), with a one-line note when a third page may exist (the second page was full: `Showing the newest 1,000 open alerts.`); the button's count and the rail's marks then count only the 1,000 held, and the guide says so. The daemon allows 500 open alerts for each `each` monitor and 200 monitors; a list that long is not read to the end. *If wrong:* a constant.

## Texts

Every sentence a person reads that this plan adds. `<runtime>` is `ShellState::runtime_name()`.

| Where | Text |
| --- | --- |
| rail button, name and tooltip | `Alerts`; with open alerts that are not muted, `Alerts (<n> open)` |
| tool heading | `Alerts` |
| the line under it | `Alerts and monitors of the daemon on <runtime>.` |
| section headings | `Open alerts`, `Monitors` |
| level chip | `Warn`, `Alert` |
| state chip | `OK`, `Warn`, `Alert`, `No data`; a monitor that is turned off shows `Off` |
| no alerts | `No open alerts.` |
| no monitors | `No monitors yet. Turn on one a plugin ships, or save a table's filter as a monitor.` |
| lists unreadable (before the reason) | `Alerts and monitors could not be read: ` |
| cap note | `Showing the newest 1,000 open alerts.` |
| mute marks | `Muted`, `Muted until <time>` (`intent_vm::created_text(at, offset)`: `Dec 6, 2026, 9:15 AM`) |
| a monitor's row, its open alerts | `<n> open` (also in the row's accessible label, `, <n> open`) |
| checked | `Checked <age> ago` (`age_text`: `now` shows as `Checked now`) |
| since | `Open for <age>` (`now` shows as `Just opened`) |
| row buttons | `Mute`, `Unmute`, `Turn on`, `Turn off`, `Edit…`, `Delete…` |
| mute choices | `For an hour`, `For a day`, `Until I unmute` |
| history | `Show recovered`, `Hide recovered`, `Recovered alerts, newest first.`, `No recovered alerts.` |
| delete question, title | `Delete this monitor?` |
| delete question, body | `Its alerts and their history are removed from the daemon on <runtime>. This cannot be undone.` |
| delete question, buttons | `Delete`, `Cancel` (`question::ask`'s own) |
| a change that got no answer | `The daemon did not answer in time. Look at the monitor's row to see whether it changed.` |
| a save that got no answer | `The daemon did not answer in time. Look in Alerts to see whether the monitor was saved.` |
| status bar, one alert | `<Level>: <message>` with `Warn` or `Alert`, e.g. `Warn: Fix the build has waited since 2026-12-04T09:00:00Z` |
| status bar, a burst | `<n> new alerts, in Alerts` |
| notification title | `Warn: <monitor label>` or `Alert: <monitor label>`; with the monitor not in the model, `Warn` or `Alert` alone |
| notification body | the alert's message, one line, at most 200 characters |
| notification, the count of a burst | title `More alerts`, body `<n> more new alerts. Open Alerts to read them.` |
| sheet title, from a table | `Save this filter as a monitor` |
| sheet title, an edit | `Edit monitor` |
| the table button | `Save this filter as a monitor…` |
| the sheet's lines | `On <resource label>, in <plugin name>.` (for a shape monitor, `On shape <name>.`); `Matching: <the conditions, as the table's chips write them ("Status: Open"), joined by "; ">` or `No condition: every record matches.` |
| field labels | `Name`, `Alert on`, `Level`, `Warn at`, `Alert at`, `Alert when the number is`, `Wait before alerting`, `Tell me again after`, `Message` |
| `Alert on` choices | `Each record` (`each`), `The number of records` (`count`) |
| `Level` choices | `Warn`, `Alert` |
| `Alert when the number is` choices | `At least the thresholds` (`at_least`), `At most the thresholds` (`at_most`) |
| help under the waits | `Such as 10m, 2h, 1d or 1w. Leave empty for none.` |
| help under the message | `Use {title}, {updated_at} or a field's key in braces; for a number, {count}. Leave empty for the record's title.` |
| problems | `Type a number of minutes, hours, days or weeks, such as 10m, 2h, 1d or 1w.`; `Type a whole number, such as 5.`; `Give at least one of Warn at and Alert at.`; `Give a Level.`; `Name is required.` (`form_values`' own sentence for a required blank; Level is not a required field, so `Give a Level.` is the one it gets) (a field named by its label; never repeating what was typed) |
| sheet buttons | `Save monitor` (from a table), `Save changes` (an edit), `Cancel` |
| a saved monitor, status bar | `Saved the monitor <label>.` (`<label>` through `shown_text`) |
| a save while not connected, in the sheet | `NOT_CONNECTED_TEXT` (`Not connected to the daemon`) |

## File map

| File | What |
| --- | --- |
| `crates/app/src/monitors.rs` (new) | `MonitorsModel`, `AlertNews`, the limits (Task 1) |
| `crates/app/src/model.rs`, `crates/app/src/shell_state/domains.rs`, `crates/app/src/shell_state/facade.rs`, `crates/app/src/lib.rs` | the seven `Action`s, the three events, the model's field in `ShellModel` and `PluginsState`, `ShellState::dispatch_all` (Task 1) |
| `crates/app/src/link/monitors.rs` (new), `link.rs`, `shell.rs`, `shell_state/domains.rs`, `shell_state/facade.rs` | `MonitorCommands`, its link implementation, `ShellOptions::monitor_commands`, the accessors (Task 2) |
| `crates/app/src/views/alerts_watch.rs` (new), `views/mod.rs`, `shell.rs` | `AlertsWatch`: the reads, the re-read, the telling (Tasks 3 and 4) |
| `crates/app/src/alert_notice_vm.rs` (new), `crates/app/src/notifier.rs` (new), `crates/app/src/lib.rs` | what a raised alert says, the `Notifier` seam, `NoNotifier`, `PlatformNotifier`, `ShellOptions::notifier` (Task 4) |
| `crates/app/src/alerts_vm.rs` (new) | the rows of the Alerts entry, its sentences (Task 5) |
| `crates/app/src/views/alerts.rs` (new), `views/rail.rs`, `shell.rs`, `shell_state/domains.rs` | the Alerts view, the rail button, the pane plumbing (Task 6); the buttons (Task 7) |
| `crates/app/src/alert_marks.rs` (new), `tools_vm.rs`, `shell.rs` | the dots on the plugin tools (Task 8) |
| `crates/app/src/monitor_form_vm.rs` (new) | the monitor's fields, spans, the draft from a table (Task 9) |
| `crates/app/src/views/monitor_sheet.rs` (new), `views/input_form.rs` | the sheet, the form's initial values (Task 10) |
| `crates/app/src/views/tool_view.rs` | `Save this filter as a monitor…` on a table (Task 11) |
| `docs/plugins.md` (the new `### Alerts and monitors in the app`, and both "not built" places), `docs/workspaces.md` (the "One runtime shown at a time" bullet) | the guide (Task 12) |
| `crates/app/tests/…` | `monitors_model.rs`, `monitors_commands.rs`, `monitors_watch.rs`, `monitors_tell.rs`, `monitors_log.rs`, `alert_notice_vm.rs`, `notifier.rs`, `alerts_vm.rs`, `alerts_pane.rs`, `alerts_actions.rs`, `alert_marks.rs`, `monitor_form_vm.rs`, `monitor_sheet.rs`, `save_as_monitor.rs`, `monitors_guide.rs`, and `tests/common/monitors.rs` |

Nothing in `crates/core`, `crates/client`, `crates/server`, `crates/smithagentsd` or `web/` changes.

---

### Task 1: The monitors and alerts in the model

**Files:**
- Create: `crates/app/src/monitors.rs`, `crates/app/tests/monitors_model.rs`, `crates/app/tests/common/monitors.rs` (builders only; Task 2 adds the fake to it), and `pub mod monitors;` in `crates/app/tests/common/mod.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod monitors;`), `crates/app/src/model.rs` (`Action`, `ShellModel`, `apply`, `apply_event`), `crates/app/src/shell_state/domains.rs` (`PluginsState`, `dispatch_all`), `crates/app/src/shell_state/facade.rs` (`ShellState::dispatch_all`)
- Test: `crates/app/tests/monitors_model.rs`

**Interfaces:**
- Consumes: `smithagents_core::monitor::{Alert, AlertLevel, AlertState, Monitor, MonitorState, MonitorOrigin, MonitorTarget}`; `smithagents_core::ids::AlertId`; `smithagents_core::event::{Event, EventKind}`; the pattern of `crate::action_runs::ActionRunsModel` (news with serials, `load`/`forget`/`upsert` returning "changed").
- Produces:
  ```rust
  /// The most open alerts one read holds; a longer list is cut and `capped()` says so.
  pub const MAX_OPEN_ALERTS: usize = 1_000;
  /// The most news kept; past it the oldest is dropped.
  pub const MAX_NEWS: usize = 64;

  /// A raised alert the shell has not yet told, with the copy the event carried.
  #[derive(Debug, Clone, PartialEq)]
  pub struct AlertNews { pub serial: u64, pub alert: Alert }

  #[derive(Debug, Clone, Default)]
  pub struct MonitorsModel { /* private */ }
  impl MonitorsModel {
      /// A load was applied and no forget since: the lists are the daemon's, as of that read.
      pub fn known(&self) -> bool;
      /// In the daemon's order (a plugin's, then a person's); a monitor an event adds goes last.
      pub fn monitors(&self) -> &[Monitor];
      pub fn monitor(&self, id: &str) -> Option<&Monitor>;
      /// The open alerts, newest opened first.
      pub fn alerts(&self) -> &[Alert];
      pub fn alerts_of(&self, monitor_id: &str) -> Vec<&Alert>;
      /// The last read had more open alerts than `MAX_OPEN_ALERTS`.
      pub fn capped(&self) -> bool;
      /// An event says the lists may differ from the daemon's: read them again.
      pub fn reread_wanted(&self) -> bool;
      pub fn news(&self) -> &[AlertNews];
      pub fn last_serial(&self) -> u64;
      /// A read is starting: clears `reread_wanted` and what events touched.
      pub fn read_started(&mut self);
      /// A person's command may have left the lists wrong: asks for a re-read (`Action::MonitorsStale`).
      /// Returns true when it set `reread_wanted` (false when it was already set).
      pub fn mark_stale(&mut self) -> bool;
      pub fn load(&mut self, monitors: Vec<Monitor>, alerts: Vec<Alert>, capped: bool) -> bool;
      pub fn forget(&mut self) -> bool;
      pub fn upsert_monitor(&mut self, monitor: Monitor) -> bool;
      pub fn remove_monitor(&mut self, id: &str) -> bool;
      pub fn upsert_alert(&mut self, alert: Alert) -> bool;
      /// `alert_raised`, `alert_recovered` and `monitor_updated`; any other kind is `false`.
      pub fn apply_event(&mut self, kind: &EventKind) -> bool;
  }
  ```
  and in `crate::model::Action`:
  ```rust
  MonitorsReadStarted,
  MonitorsStale,              // sets reread_wanted; changes nothing drawn (a sheet whose create got no answer asks for a read)
  MonitorsLoaded { monitors: Vec<Monitor>, alerts: Vec<Alert>, capped: bool },
  MonitorsUnknown,
  MonitorUpserted(Monitor),   // a command's answer
  MonitorRemoved(String),     // a delete's answer
  AlertUpserted(Alert),       // a command's answer (a mute)
  ```
  with `ShellModel::monitors(&self) -> &MonitorsModel` and `PluginsState::monitors(&self) -> &MonitorsModel`, and in `shell_state/facade.rs` `ShellState::dispatch_all(&mut self, actions: Vec<Action>, cx)` (the pump's own entry, `ShellDispatcher::dispatch_all`, which `dispatch` wraps with one action), for the burst tests.
- The rules (each pinned below):
  - Removed monitors: `remove_monitor` keeps the removed id in a private `removed` set until a `load` whose monitors lack it; `apply_event(MonitorUpdated)` and `upsert_monitor` ignore a monitor whose id is in `removed`.
  - `load` replaces both lists with the answer's, in the answer's order, except that a monitor or an alert an event changed since `read_started` keeps the model's copy (or its absence, for a recovered or dropped alert or a removed monitor) over the answer's. It sets `known`, clears `touched`, and does not clear `reread_wanted` (an event during the read set it; `read_started` cleared the one before).
  - `apply_event(AlertRaised(alert))`: an `open` alert is inserted (or replaces its id) before the first held alert opened earlier; when `known`, pushes `AlertNews`; it marks the alert touched; it does not set `reread_wanted` (the monitor's own update follows). An alert whose `muted` is true is held but gets no `AlertNews` and no serial (the daemon publishes none; this keeps the burst count honest). `AlertRecovered(alert)` removes the alert by id, marks it touched and does NOT set `reread_wanted` (decision 148). `MonitorUpdated(monitor)` replaces the monitor by id (or adds it last, unless removed), marks it touched, sets `reread_wanted`, and when `monitor.open_alerts == 0` drops every held alert of that monitor and marks each dropped alert touched (so a read begun before the event cannot bring them back).
  - `upsert_alert` of a recovered alert removes it; of an open one inserts it as above and tells no news. `upsert_monitor` and `remove_monitor` mark touched and never set `reread_wanted` (the event the daemon publishes for the same change does).
  - The news is the live, not muted, raised alerts seen while `known`, at most `MAX_NEWS`, serials rising from 1 and never reused (kept by `forget`). `pub fn last_serial(&self) -> u64` is the newest serial given, held or dropped, so a burst past `MAX_NEWS` is still counted: the count of a burst is `last_serial - told`, and the notices shown are the oldest held ones above `told`.
  - `forget` drops both lists, `known`, `capped` and `reread_wanted`, not the news or its serial.
  - A load of more than `MAX_OPEN_ALERTS` alerts is cut to the first `MAX_OPEN_ALERTS` and is `capped` (the watch also passes `capped: true` for a third page it saw).

- `ShellState::dispatch_all(&mut self, actions: Vec<Action>, cx: &mut Context<Self>)` is produced HERE (it wraps `ShellDispatcher::dispatch_all` as `dispatch` does for one action, with the facade copy kept up to date); Task 4's burst tests consume it.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/monitors_model.rs`, pure; `common::monitors` builds `monitor(id)`, `alert(n, monitor_id)` (open, level `warn`, message `alert <n>`, opened `n` minutes after a fixed time), `alert_id(n)` (the id `alert(n, _)` has), `recovered(alert)`, `loaded_with(monitors, alerts) -> ShellModel` (applies `MonitorsLoaded`) and `event(seq, kind) -> Action`):

  ```rust
  #[test]
  fn a_load_tells_nothing_and_a_raise_after_it_tells_once() {
      let mut model = ShellModel::new();
      model.apply(Action::MonitorsLoaded {
          monitors: vec![monitor("github:review-waiting")],
          alerts: vec![alert(1, "github:review-waiting")],
          capped: false,
      });
      assert!(model.monitors().known());
      assert!(model.monitors().news().is_empty());
      model.apply(event(10, EventKind::AlertRaised(alert(2, "github:review-waiting"))));
      assert_eq!(model.monitors().news().len(), 1);
      assert_eq!(model.monitors().news()[0].serial, 1);
      // the same event again, as a reconnect replays it: dropped by the seq rule
      model.apply(event(10, EventKind::AlertRaised(alert(2, "github:review-waiting"))));
      assert_eq!(model.monitors().news().len(), 1);
      assert_eq!(model.monitors().alerts().len(), 2);
  }

  #[test]
  fn a_raise_before_the_first_load_is_kept_for_the_load_and_told_to_nobody() {
      let mut model = ShellModel::new();
      model.apply(Action::MonitorsReadStarted);
      model.apply(event(5, EventKind::AlertRaised(alert(7, "m1"))));
      assert!(model.monitors().news().is_empty());
      model.apply(Action::MonitorsLoaded { monitors: vec![monitor("m1")], alerts: vec![], capped: false });
      assert_eq!(model.monitors().alerts().len(), 1); // the event's copy survives an answer read before it
      assert!(model.monitors().news().is_empty());
  }

  #[test]
  fn a_read_that_began_before_an_event_does_not_undo_it() {
      let mut model = ShellModel::new();
      model.apply(Action::MonitorsLoaded {
          monitors: vec![monitor("m1")],
          alerts: vec![alert(1, "m1")],
          capped: false,
      });
      model.apply(Action::MonitorsReadStarted);
      model.apply(event(20, EventKind::AlertRecovered(recovered(alert(1, "m1")))));
      model.apply(event(21, EventKind::AlertRaised(alert(2, "m1"))));
      // the answer was made before both events: it still lists alert 1 and not alert 2
      model.apply(Action::MonitorsLoaded {
          monitors: vec![monitor("m1")],
          alerts: vec![alert(1, "m1")],
          capped: false,
      });
      let held: Vec<_> = model.monitors().alerts().iter().map(|a| a.id).collect();
      assert_eq!(held, [alert_id(2)]);
  }

  #[test]
  fn a_monitor_with_no_open_alerts_drops_its_rows_at_once() {
      let mut model = ShellModel::new();
      model.apply(Action::MonitorsLoaded {
          monitors: vec![monitor("m1"), monitor("m2")],
          alerts: vec![alert(1, "m1"), alert(2, "m1"), alert(3, "m2")],
          capped: false,
      });
      assert!(!model.monitors().reread_wanted());
      let mut off = monitor("m1");
      off.enabled = false;
      off.open_alerts = 0;
      model.apply(event(30, EventKind::MonitorUpdated(off.clone())));
      let held: Vec<_> = model.monitors().alerts().iter().map(|a| a.id).collect();
      assert_eq!(held, [alert_id(3)]);
      assert_eq!(model.monitors().monitor("m1"), Some(&off));
      assert!(model.monitors().reread_wanted());
      model.apply(Action::MonitorsReadStarted);
      assert!(!model.monitors().reread_wanted());
  }

  #[test]
  fn an_alert_raised_again_replaces_its_copy_and_is_told_again() {
      let mut model = loaded_with(vec![monitor("m1")], vec![]);
      let mut a = alert(1, "m1");
      model.apply(event(40, EventKind::AlertRaised(a.clone())));
      a.message = "still waiting".into();
      model.apply(event(41, EventKind::AlertRaised(a)));
      assert_eq!(model.monitors().alerts().len(), 1);
      assert_eq!(model.monitors().alerts()[0].message, "still waiting");
      let serials: Vec<_> = model.monitors().news().iter().map(|n| n.serial).collect();
      assert_eq!(serials, [1, 2]);
  }

  #[test]
  fn forget_drops_the_lists_and_keeps_the_news_serial() {
      let mut model = loaded_with(vec![monitor("m1")], vec![]);
      model.apply(event(50, EventKind::AlertRaised(alert(1, "m1"))));
      model.apply(Action::MonitorsUnknown);
      assert!(!model.monitors().known());
      assert!(model.monitors().alerts().is_empty() && model.monitors().monitors().is_empty());
      model.apply(Action::MonitorsLoaded { monitors: vec![monitor("m1")], alerts: vec![], capped: false });
      model.apply(event(51, EventKind::AlertRaised(alert(2, "m1"))));
      assert_eq!(model.monitors().news().last().map(|n| n.serial), Some(2));
  }

  #[test]
  fn a_load_longer_than_the_cap_is_cut_and_capped() {
      let alerts: Vec<_> = (0..(MAX_OPEN_ALERTS as u32 + 5)).map(|n| alert(n, "m1")).collect();
      let model = loaded_with(vec![monitor("m1")], alerts);
      assert_eq!(model.monitors().alerts().len(), MAX_OPEN_ALERTS);
      assert!(model.monitors().capped());
  }

  #[test]
  fn an_alert_recovered_alone_asks_for_no_re_read() {
      let mut model = loaded_with(vec![monitor("m1")], vec![alert(1, "m1")]);
      model.apply(event(60, EventKind::AlertRecovered(recovered(alert(1, "m1")))));
      assert!(model.monitors().alerts().is_empty());
      assert!(!model.monitors().reread_wanted());
  }

  #[test]
  fn a_muted_raise_gets_no_news_and_no_serial() {
      let mut model = loaded_with(vec![monitor("m1")], vec![]);
      let mut muted = alert(1, "m1");
      muted.muted = true;
      model.apply(event(70, EventKind::AlertRaised(muted)));
      model.apply(event(71, EventKind::AlertRaised(alert(2, "m1"))));
      assert_eq!(model.monitors().alerts().len(), 2); // held and listed
      let serials: Vec<_> = model.monitors().news().iter().map(|n| n.serial).collect();
      assert_eq!(serials, [1]);
      assert_eq!(model.monitors().last_serial(), 1);
  }

  #[test]
  fn a_deleted_monitor_is_not_brought_back_by_its_late_update() {
      let mut model = loaded_with(vec![monitor("m1")], vec![]);
      model.apply(Action::MonitorRemoved("m1".into()));
      let mut off = monitor("m1");
      off.enabled = false;
      off.open_alerts = 0;
      model.apply(event(80, EventKind::MonitorUpdated(off))); // the daemon publishes a delete as a turn off
      assert!(model.monitors().monitor("m1").is_none());
      model.apply(Action::MonitorsLoaded { monitors: vec![], alerts: vec![], capped: false });
      model.apply(event(81, EventKind::MonitorUpdated(monitor("m1")))); // a load lacked it: a new m1 is allowed again
      assert!(model.monitors().monitor("m1").is_some());
  }

  #[test]
  fn a_stale_mark_asks_for_a_re_read_and_changes_nothing_drawn() {
      let mut model = loaded_with(vec![monitor("m1")], vec![]);
      assert!(!model.monitors().reread_wanted());
      model.apply(Action::MonitorsStale);
      assert!(model.monitors().reread_wanted());
      assert!(model.monitors().alerts().is_empty() && model.monitors().news().is_empty()); // nothing else moved
  }

  #[test]
  fn a_command_answer_upserts_without_asking_for_a_re_read() {
      let mut model = loaded_with(vec![monitor("m1")], vec![alert(1, "m1")]);
      let mut muted = monitor("m1");
      muted.muted = true;
      model.apply(Action::MonitorUpserted(muted.clone()));
      assert_eq!(model.monitors().monitor("m1"), Some(&muted));
      model.apply(Action::AlertUpserted(recovered(alert(1, "m1"))));
      assert!(model.monitors().alerts().is_empty());
      model.apply(Action::MonitorRemoved("m1".into()));
      assert!(model.monitors().monitor("m1").is_none());
      assert!(!model.monitors().reread_wanted());
      assert!(model.monitors().news().is_empty());
  }
  ```

- [ ] **Step 2: Run the tests to see them fail.** Run: `cargo test -p smithagents-app --test monitors_model`. Expected: FAIL to compile (`smithagents_app::monitors` and the `Action` variants do not exist).
- [ ] **Step 3: Implement `crates/app/src/monitors.rs`** as the Interfaces say: the model's private fields are `monitors`, `alerts`, `known`, `capped`, `reread`, `touched_alerts: HashSet<AlertId>`, `touched_monitors: HashSet<String>`, `removed: HashSet<String>`, `news`, `serial`. An alert's place in `alerts` is before the first held alert whose `opened_at` is earlier (stable for equal times); a load keeps the answer's order. Every method returns whether anything the shell draws changed. No logging of an alert's or a monitor's text: a `tracing::debug!` line holds counts and ids only.
- [ ] **Step 4: Wire it.** In `model.rs` add the seven `Action` variants, the field `monitors: MonitorsModel`, the accessor, the `apply` arms (`MonitorsReadStarted` changes nothing the shell draws and returns `false`; `MonitorsStale` calls `mark_stale` and `ShellModel::apply` may return `false` for it), and replace the "The app shows no monitor yet" arm of `apply_event` with `AlertRaised(_) | AlertRecovered(_) | MonitorUpdated(_)` calling `self.monitors.apply_event(&event.kind)`. In `facade.rs`: `ShellState::dispatch_all`. In `domains.rs`: `PluginsState` gains the field `monitors`, `monitors()`, a line in `seed_from_model`, the same `apply_action` arms (the `Action::Event` arm gains the three kinds; **`PluginsState::apply_action(MonitorsStale)` returns what `mark_stale` returned**, so `dispatch_all` notifies the plugins entity and the watch, which observes it, wakes: a stale mark that returned false would never be read), and `dispatch_all` takes the three event kinds and the seven actions into the `plugins_changed` group (the `EventKind` arm that today says `AlertRaised(_) | AlertRecovered(_) | MonitorUpdated(_) => {}` is removed from the empty group).
- [ ] **Step 5: Run the app's tests** (`cargo test -p smithagents-app`): the new ones pass and no existing test changed. Run `cargo fmt --all --check` and clippy with the six lints; report `clippy baseline warnings N` before and after.
- [ ] **Step 6: The full check**, then commit: `feat(app): the monitors and alerts the daemon holds, in the shell's model`.

---

### Task 2: The monitor commands of the link

**Files:**
- Create: `crates/app/src/link/monitors.rs`, `crates/app/tests/monitors_commands.rs`
- Modify: `crates/app/src/link.rs` (`mod monitors; pub use monitors::MonitorCommands;`), `crates/app/src/shell.rs` (`ShellOptions::monitor_commands`, handing it to the connection and the facade), `crates/app/src/shell_state/domains.rs` (`ConnectionState`: field, `monitor_commands()`, `set_monitor_commands`), `crates/app/src/shell_state/facade.rs` (the same on `ShellState`), `crates/app/tests/common/monitors.rs` (`FakeMonitors`)
- Test: `crates/app/tests/monitors_commands.rs`

**Interfaces:**
- Consumes: the client's calls `Client::monitors(None)`, `create_monitor(&NewMonitor)`, `update_monitor(id, &NewMonitor)`, `delete_monitor(id)`, `set_monitor_enabled(id, bool)`, `mute_monitor(id, until)`, `unmute_monitor(id)`, `alerts(&AlertFilter)`, `mute_alert(id, until)`, `unmute_alert(id)` and `smithagents_client::{AlertFilter, AlertStates}`; `DaemonLink`'s `self.cmd.clone().run(move |c, _| async move { … })` as `link/tools.rs` uses it; `crate::link::LinkError`.
- Produces:
  ```rust
  pub trait MonitorCommands {
      fn monitors(&self) -> LocalBoxFuture<'static, Result<Vec<Monitor>, LinkError>>;
      /// Open alerts, newest first: `before` is the last of the page before, `limit` at most 500.
      fn open_alerts(&self, before: Option<AlertId>, limit: u32)
          -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>>;
      /// The newest recovered alerts, `limit` at most 500.
      fn recovered_alerts(&self, limit: u32)
          -> LocalBoxFuture<'static, Result<Vec<Alert>, LinkError>>;
      fn create_monitor(&self, new: NewMonitor) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
      fn update_monitor(&self, id: String, new: NewMonitor) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
      fn delete_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<(), LinkError>>;
      fn set_monitor_enabled(&self, id: String, enabled: bool) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
      fn mute_monitor(&self, id: String, until: Option<DateTime<Utc>>) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
      fn unmute_monitor(&self, id: String) -> LocalBoxFuture<'static, Result<Monitor, LinkError>>;
      fn mute_alert(&self, id: AlertId, until: Option<DateTime<Utc>>) -> LocalBoxFuture<'static, Result<Alert, LinkError>>;
      fn unmute_alert(&self, id: AlertId) -> LocalBoxFuture<'static, Result<Alert, LinkError>>;
  }
  impl MonitorCommands for DaemonLink { /* each sends the client's call through `self.cmd` */ }
  // ShellOptions:
  pub monitor_commands: Option<Rc<dyn MonitorCommands>>,
  // ConnectionState and ShellState:
  pub fn monitor_commands(&self) -> Option<&dyn MonitorCommands>;
  ```
  and in `tests/common/monitors.rs`:
  ```rust
  /// Records each call and answers it when the test says so (a queue of answers for each call).
  #[derive(Default)]
  pub struct FakeMonitors { /* RefCell state */ }
  impl FakeMonitors {
      /// The daemon's refusal with this status, code and message (as `FakeTools::api_error`).
      pub fn api_error(status: u16, code: &str, message: &str) -> LinkError;
      pub fn answer_monitors(&self, result: Result<Vec<Monitor>, LinkError>);
      pub fn answer_open_alerts(&self, result: Result<Vec<Alert>, LinkError>);   // one per page, in order
      pub fn answer_recovered(&self, result: Result<Vec<Alert>, LinkError>);
      pub fn answer_monitor(&self, result: Result<Monitor, LinkError>);           // create, update, enable, mute, unmute
      pub fn answer_alert(&self, result: Result<Alert, LinkError>);               // mute and unmute an alert
      pub fn answer_delete(&self, result: Result<(), LinkError>);
      /// Calls that have been made and not answered yet: held until the test answers.
      pub fn hold_answers(&self);
      pub fn release(&self);
      pub fn sent(&self) -> Vec<MonitorCall>;
  }
  #[derive(Debug, Clone, PartialEq)]
  pub enum MonitorCall {
      Monitors, OpenAlerts { before: Option<AlertId>, limit: u32 }, RecoveredAlerts { limit: u32 },
      Create(NewMonitor), Update { id: String, new: NewMonitor }, Delete(String),
      Enable { id: String, enabled: bool }, MuteMonitor { id: String, until: Option<DateTime<Utc>> },
      UnmuteMonitor(String), MuteAlert { id: AlertId, until: Option<DateTime<Utc>> }, UnmuteAlert(AlertId),
  }
  ```
  An unanswered call of a fake that holds answers never completes (so a test of the timeout advances the executor's clock, as `changes_pane.rs` does); a call with no answer queued and no hold answers `Err(FakeMonitors::api_error(500, "internal", "no answer queued"))`.
- The rules: `open_alerts` is the client's `AlertFilter { state: Some(AlertStates::Open), before, limit: Some(limit), monitor: None }`; `recovered_alerts` is `AlertFilter { state: Some(AlertStates::Recovered), limit: Some(limit), .. }`. The link's methods are thin and have no logic to test beyond their arguments; the logic is in the caller.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/monitors_commands.rs`):

  ```rust
  #[gpui_kit::test]
  fn a_shell_given_monitor_commands_uses_them(cx: &mut TestAppContext) {
      // open_shell_options with options.monitor_commands = Some(fake.clone()), connected.
      // state.read(cx).monitor_commands().is_some(); a call through it reaches the fake: MonitorCall::Monitors.
  }

  #[gpui_kit::test]
  fn a_shell_with_no_commands_and_no_link_has_none(cx: &mut TestAppContext) {
      // ShellOptions::default(): monitor_commands() is None, so a view says "not connected" instead of asking.
  }

  #[test]
  fn the_fake_holds_answers_until_released_and_records_what_was_sent() {
      let fake = FakeMonitors::default();
      fake.hold_answers();
      drop(fake.monitors());
      drop(fake.open_alerts(None, 500));
      assert_eq!(fake.sent(), vec![MonitorCall::Monitors, MonitorCall::OpenAlerts { before: None, limit: 500 }]);
  }
  ```

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test monitors_commands` (compile error: `MonitorCommands` unknown).
- [ ] **Step 3: Implement** the trait and the link's impl in `link/monitors.rs` (the client's calls are named above; each method builds its owned arguments and returns `self.cmd.clone().run(move |c, _| async move { Ok(c.<call>(…).await?) }).boxed_local()` as `link/tools.rs` does), and the plumbing: `ShellOptions::monitor_commands`, `ConnectionState::{monitor_commands, set_monitor_commands}`, `ShellState::{monitor_commands, set_monitor_commands}` and the two `if let Some(commands) = …` blocks in `Shell::new` (beside `secret_commands`'s), each as `secret_commands`' are. `FakeMonitors` in `tests/common/monitors.rs`.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report N before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the monitor commands of the link`.

---

### Task 3: The watch that reads the monitors and alerts

**Files:**
- Create: `crates/app/src/views/alerts_watch.rs`, `crates/app/tests/monitors_watch.rs`, `crates/app/tests/monitors_log.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod alerts_watch;`), `crates/app/src/shell.rs` (the shell builds the watch and keeps its `Entity<AlertsWatch>` in a field `alerts_watch`)
- Test: `crates/app/tests/monitors_watch.rs`, `crates/app/tests/monitors_log.rs`

**Interfaces:**
- Tests read the lists through `shell.services().plugins.read(cx).monitors()` (`PluginsState::monitors`; `ShellState::model()` is the facade's own copy, also updated); the watch through `shell.alerts_watch()`, `pub fn alerts_watch(&self) -> &Entity<AlertsWatch>` which this task adds next to `Shell::state()` and `services()` (`Shell` has no `runs_watch()` accessor to stand beside).
- Consumes: Task 1's `MonitorsModel` and `Action`s; Task 2's `MonitorCommands`; `crate::views::answered`; `ShellDispatcher::dispatch`; `ConnectionEvent::{Connected, Dropped}` (the watch subscribes to them; a test makes them happen by dispatching `Action::ConnectionChanged(Connection::Reconnecting)` and then `Connected`, as `changes_pane.rs` and `actions_log.rs` do); `LinkError::logged`, `crate::view_models::{command_error_text, DAEMON_SILENT_TEXT}`; `crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS}`. The pattern is `ActionRunsWatch` (`views/action_runs_watch.rs`): copy its shape, not its text.
- Produces:
  ```rust
  /// The least time between the starts of two reads: a pass of the daemon that updates every monitor reads once.
  pub const REREAD_GAP: Duration = Duration::from_secs(2);
  /// How many open alerts one page asks for, and how many pages are read.
  pub const ALERTS_PAGE: u32 = 500;
  pub const ALERTS_PAGES: usize = 2;

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum AlertsRead { Idle, Reading, Failed(String) }

  pub struct AlertsWatch { /* services, read state, tasks, last start, subscriptions */ }
  impl AlertsWatch {
      pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self;
      /// Where the last read stands; `Failed` carries the reason as a person reads it.
      pub fn read(&self) -> &AlertsRead;
      /// Reads now (a person's `Try again`): does nothing while a read is out, not connected, or with no commands.
      pub fn read_again(&mut self, cx: &mut Context<Self>);
  }
  ```
- The rules:
  - When the connection becomes `Connected` (and when the watch is made while it already is) the watch reads. A read is: `Action::MonitorsReadStarted`, then `monitors()` and the first page of `open_alerts(None, 500)` at once, each given up after the command timeout; when the first page holds 500 alerts it asks `open_alerts(Some(last id), 500)`; when that page holds 500 too, it is `capped` (the cut is the model's). Both answers in: `Action::MonitorsLoaded { monitors, alerts, capped }`; either refused or silent: `Action::MonitorsUnknown` and `AlertsRead::Failed(reason)`, the reason the daemon's sentence (`command_error_text`, `shown_text`, at most 1,024) or `DAEMON_SILENT_TEXT`. A failed read is not retried by itself; a connect, a `monitor_updated` or `read_again` reads again.
  - The watch observes `services.plugins`. When `monitors().reread_wanted()`, no read is out and the connection is up, it reads again, but no sooner than `REREAD_GAP` after the last read started (a timer on `cx.background_executor()`; one timer at most is pending). An event during a read leaves `reread_wanted` set, so exactly one more read follows it. **Only while connected:** a stale mark (or a `monitor_updated`) that arrives while disconnected waits for the next connect, whose read's `MonitorsReadStarted` clears it (a read made while offline would fail with `NotConnected` and empty the lists).
  - When the connection drops, the reads in flight are given up and the watch is idle; what the model holds stays until the next connect's load or `MonitorsUnknown`.
  - The watch asks the daemon through `monitors()`, `open_alerts` and `recovered_alerts` only: never the catalog.
  - The log: a line per read with counts (`monitors`, `alerts`), a refusal's status and code (`LinkError::logged`), never a label, a message, a note or a record's text.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/monitors_watch.rs`, in the style of `changes_pane.rs`: `open_with`, `frame`, a fixed clock, the command timeout 5 s, `FakeMonitors`):

  ```rust
  #[gpui_kit::test]
  fn a_connected_shell_reads_the_monitors_and_the_first_page_of_alerts(cx: &mut TestAppContext) {
      // fake answers: monitors [m1], open alerts [a1]. After frame(): model.monitors().known(),
      // alerts().len() == 1, and fake.sent() == [Monitors, OpenAlerts { before: None, limit: 500 }].
  }

  #[test]
  fn the_watch_reads_the_monitor_routes_and_never_the_catalog() {
      // Reads crates/app/src/views/alerts_watch.rs and crates/app/src/monitors.rs
      // (Task 5 adds `crates/app/src/alerts_vm.rs` to the list) and asserts none contains `.catalog(` (any catalog
      // call) or `ToolCommands`; and that alerts_watch.rs calls `.monitors()` and `.open_alerts(`. The behavioural
      // pin above (the calls sent are exactly `Monitors` and `OpenAlerts`) stays the real one.
  }

  #[gpui_kit::test]
  fn a_full_first_page_asks_for_the_next_and_a_full_second_page_is_capped(cx: &mut TestAppContext) {
      // 500 alerts, then 500 more, then the model is capped() and holds 1_000: sent() has the second page's
      // `before` equal to the first page's last alert id.
  }

  #[gpui_kit::test]
  fn a_refused_read_says_why_and_the_model_drops_what_it_held(cx: &mut TestAppContext) {
      // answer_monitors(Err(api_error(500, "internal", "database is locked")))
      // watch.read() == &AlertsRead::Failed("database is locked"); model.monitors().known() == false
  }

  #[gpui_kit::test]
  fn a_silent_daemon_is_given_up_after_the_command_timeout(cx: &mut TestAppContext) {
      // hold_answers(); advance the executor's clock past TIMEOUT: Failed(DAEMON_SILENT_TEXT), no panic
  }

  #[gpui_kit::test]
  fn events_before_the_first_load_are_folded_into_it_and_told_to_nobody(cx: &mut TestAppContext) {
      // hold the first answer; dispatch an AlertRaised event; release an answer that lacks it:
      // the alert is held, model.monitors().news() is empty
  }

  #[gpui_kit::test]
  fn a_stale_mark_reads_again_once(cx: &mut TestAppContext) {
      // loaded (sent() is [Monitors, OpenAlerts]); dispatch Action::MonitorsStale; advance REREAD_GAP:
      assert_eq!(fake.sent().len(), 4); // exactly one more Monitors and one more OpenAlerts
      advance(cx, REREAD_GAP * 2);
      assert_eq!(fake.sent().len(), 4); // and no more: the read's start cleared the mark
      // while disconnected (ConnectionChanged(Reconnecting)): a stale mark reads nothing until Connected
  }

  #[gpui_kit::test]
  fn a_recovery_alone_reads_nothing_again(cx: &mut TestAppContext) {
      // loaded; AlertRecovered dispatched; advance REREAD_GAP * 2:
      assert_eq!(fake.sent().len(), 2); // still only the connect's Monitors and OpenAlerts
  }

  #[gpui_kit::test]
  fn a_monitor_updated_reads_again_once_and_a_deleted_monitor_goes(cx: &mut TestAppContext) {
      // loaded with m1 (a person's) and a1. MonitorUpdated(m1 enabled:false, open_alerts 0) arrives:
      // m1 is shown disabled at once; after REREAD_GAP the watch reads again and the answer lacks m1:
      // model.monitors().monitor("m1") is None
  }

  #[gpui_kit::test]
  fn a_burst_of_updates_is_read_once_and_then_once_more(cx: &mut TestAppContext) {
      // 200 MonitorUpdated events in one frame start no read before REREAD_GAP has passed since the last;
      // then exactly one read starts (sent() grows by one Monitors + one OpenAlerts); an event that arrives
      // while that read is out makes exactly one more, and no event then makes none.
  }

  #[gpui_kit::test]
  fn a_dropped_connection_gives_the_reads_up_and_a_reconnect_reads_again(cx: &mut TestAppContext) {
      // connected, answers held; Action::ConnectionChanged(Connection::Reconnecting) is dispatched: watch.read() == &AlertsRead::Idle and a late answer
      // released afterwards changes nothing (the model still holds what it held); then Connected + new answers:
      // fake.sent() gains exactly one Monitors and one OpenAlerts, and the model is known() with the new lists
      assert_eq!(watch_read(cx), AlertsRead::Idle);
      assert_eq!(fake.sent().iter().filter(|c| **c == MonitorCall::Monitors).count(), 2);
  }
  ```
  and `crates/app/tests/monitors_log.rs` (the process-wide capture `actions_log.rs` builds at its top, a global `tracing` subscriber at TRACE writing into an `Arc<Mutex<Vec<u8>>>`, which this file copies; ONE test in the binary, `the_log_holds_counts_and_codes_and_nothing_a_monitor_said`, whose steps Tasks 4, 7 and 10 add to; the header lists every flow):
  ```rust
  #[gpui_kit::test]
  fn the_log_holds_counts_and_codes_and_nothing_a_monitor_said(cx: &mut TestAppContext) {
      // labels "SECRET-LABEL", messages "SECRET-MESSAGE", notes "SECRET-NOTE", a record title "SECRET-TITLE";
      // one read that loads them, one that is refused with the message "SECRET-REFUSAL";
      // none of the four words is in the captured log; the line "alerts read" with counts is.
      // (Step 2, Task 4: a raised alert told. Step 3, Task 7: a change and a refusal. Step 4, Task 10: a saved monitor.)
  }
  ```
  Show the log test failing first by making the watch log `%monitor.label` once (`Monitor`'s `Debug` is redacted, so `{:?}` would not fail), then revert it.
- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-app --test monitors_watch --test monitors_log`.
- [ ] **Step 3: Implement `AlertsWatch`** in `views/alerts_watch.rs` as above, and in `Shell::new` build it beside `runs_watch`: `let alerts_watch = cx.new(|cx| AlertsWatch::new(services.clone(), cx));`, kept in the field `alerts_watch` (Task 6 gives it to the view).
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report N before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the watch that reads a daemon's monitors and alerts`.

---

### Task 4: Telling a raised alert: the status bar and the operating system

*One builder and one reviewer, at the upper bound. The risk sits in about 40 lines, the timer and the counter: the reviewer reads those against the one-counter paragraph below first, then the rest.*

**Files:**
- Create: `crates/app/src/alert_notice_vm.rs`, `crates/app/src/notifier.rs`, `crates/app/tests/alert_notice_vm.rs`, `crates/app/tests/notifier.rs`, `crates/app/tests/monitors_tell.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod alert_notice_vm; pub mod notifier;`, the production shell factory), `crates/app/src/shell.rs` (`ShellOptions::notifier`, handed to the watch), `crates/app/src/views/alerts_watch.rs` (`tell_news`), `crates/app/tests/common/monitors.rs` (`FakeNotifier`), `crates/app/tests/monitors_log.rs` (a step of its one test); it consumes `ShellState::dispatch_all` from Task 1
- Test: `crates/app/tests/alert_notice_vm.rs` (pure), `crates/app/tests/monitors_tell.rs`, `crates/app/tests/notifier.rs`

**Interfaces:**
- Consumes: Task 1's `MonitorsModel::news`, `AlertNews`, `last_serial` and `ShellState::dispatch_all(&mut self, actions: Vec<Action>, cx)` (Task 1 produces it, so a test can give one dispatch several actions as the pump does); Task 3's `AlertsWatch` (it gains the notifier at construction: `AlertsWatch::new(services, notifier: Rc<dyn Notifier>, cx)`); `crate::tools_vm::shown_text`; `ChromeState::status()` and `ChromeState::set_status(StatusMessage::info(text), false, cx)` through `services.chrome`; GPUI's `SystemNotification { tag, title, body, actions }` (`gpui_kit::SystemNotification`) and `App::show_system_notification`.
- Produces:
  ```rust
  // alert_notice_vm.rs
  /// The most notifications of their own one dispatch gives the operating system.
  pub const MAX_OS_NOTICES: usize = 3;
  pub const OS_NOTICE_BODY_CHARS: usize = 200;
  pub const MORE_TITLE: &str = "More alerts";

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct AlertNotice { pub tag: String, pub title: String, pub body: String, pub line: String }
  /// `monitor` is the monitor the model holds for `alert.monitor_id`, if any.
  pub fn notice_of(alert: &Alert, monitor: Option<&Monitor>) -> AlertNotice;
  /// The one status-bar line for a burst of `total` alerts told, of which `notices` are the ones held (`total` can be
  /// larger than the list: the model keeps at most `MAX_NEWS`). `None` for `total == 0`.
  pub fn status_line(notices: &[AlertNotice], total: u64) -> Option<String>;
  /// The notifications to post: the first `MAX_OS_NOTICES` of `notices`, then, when `total` is more, one that
  /// counts the rest (`total - posted`).
  pub fn os_notices(notices: &[AlertNotice], total: u64) -> Vec<OsNotice>;

  // notifier.rs
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct OsNotice { pub tag: String, pub title: String, pub body: String }
  pub trait Notifier { fn notify(&self, notice: OsNotice, cx: &mut App); }
  /// What a shell runs with unless given another: does nothing.
  #[derive(Debug, Clone, Copy, Default)]
  pub struct NoNotifier;
  /// The production one: the system call with no actions. Built only by the production shell factory.
  #[derive(Debug, Clone, Copy, Default)]
  pub struct PlatformNotifier;
  /// The pure builder `PlatformNotifier::notify` posts; `pub` so a test reads it.
  pub fn system_notification(notice: &OsNotice) -> SystemNotification;
  // ShellOptions: pub notifier: Option<Rc<dyn Notifier>>,
  // AlertsWatch: pub const TELL_WINDOW: Duration = Duration::from_millis(250);  pub(crate) fn tell_news(&mut self, cx: &mut Context<Self>);
  ```
  and in `tests/common/monitors.rs`: `pub struct FakeNotifier` with `pub fn posted(&self) -> Vec<OsNotice>`.
- The rules (pinned below):
  - `notice_of`: `line` is `<Level>: <message>` (`Warn` or `Alert`), `title` `<Level>: <monitor label>` (the level alone with no monitor), `body` the message at most `OS_NOTICE_BODY_CHARS`, `tag` `alert-<alert id>`; every text through `shown_text`, and a message that is nothing after cleaning is the record's title, else the level.
  - `status_line`: `total == 1`, the one notice's `line`; `total > 1`, `<total> new alerts, in Alerts`; `0`, `None`.
  - `os_notices`: at most `MAX_OS_NOTICES` of the first notices, then, when `total` is more than were posted, one with the tag `alerts-more`, title `More alerts`, body `<total - posted> more new alerts. Open Alerts to read them.`
  - **The one counter (stated once; every test of this task cites it).** What gets a serial: a live, not muted `alert_raised` seen while `known` (Task 1); a load, a muted raise, a recovery, an unmute and a replay get none. What moves `told` (the watch's remembered serial): ONLY a tell, which sets `told = last_serial`; a load never moves it (a load adds no news, and a re-read's answer can land before the window ends, so moving `told` on a load would swallow a live raise: the daemon publishes `alert_raised` and then `monitor_updated`, which starts a re-read). The one exception is a forget (an unreadable re-read, or a direct `Action::MonitorsUnknown`, drops the untold news with the lists): the watch's observer of `services.plugins` sets `told = last_serial` whenever it sees `!known()`, so every way of forgetting is covered (a refused re-read, a direct `MonitorsUnknown`, and the time before the first load, when there is no news), and the next burst never counts what was dropped. A burst's total is `last_serial - told` when the timer fires; the notices are the held news above `told` (the oldest held first, at most `MAX_NEWS`); what is posted is the first `MAX_OS_NOTICES` of them and, when `total` is more, one `More alerts`; the status line is `status_line(notices, total)`. A shell dropped while news is untold (a runtime switched in the window) never tells it: it is listed, not told, when that runtime is shown.
  - **Coalescing.** The link's pump (`pump_actions` in `domains.rs`) hands every action waiting in its channel to one `ShellDispatcher::dispatch_all`, so an evaluation's raises usually arrive in one dispatch, but a slow reader can split them. So `AlertsWatch` does not tell on each change: on the first untold news it starts one timer on the background executor (`TELL_WINDOW`, 250 ms), and when it fires it tells everything above the last serial told in one go. A test advances the executor's clock.
  - `tell_news` (run when that timer fires): when `monitors().known()`, it takes the held news whose serial is above the last told, counts the burst by the rule above, drops an alert that is `muted` from the notices (belt and braces: the model gives a muted raise no serial), makes the notices, sets the status line and posts the `os_notices` through the notifier, then sets `told = last_serial`. While `!known` it tells nothing (the forget has already moved `told`, by the observer rule above).
  - **The status bar and a standing error.** `ChromeState::set_status` replaces whatever is shown. An alert's `Info` line is set only when `ChromeState::status()` is not an `Error`; an `Error` (a failure the person has not yet seen replaced) is never wiped by an alert line. The notification of the operating system is posted either way.
  - `ShellOptions::notifier` is `None` by default and means `Rc::new(NoNotifier)`. `PlatformNotifier::notify` calls `cx.show_system_notification(SystemNotification { tag, title, body, actions: Vec::new() })` and nothing else. The production shell factory in `open_main_window` sets `options.notifier = Some(Rc::new(PlatformNotifier))` (next to the real capturer and picker) and `shell_options` does not.

- [ ] **Step 1: Write the failing tests.**

  `tests/alert_notice_vm.rs` (pure):
  ```rust
  #[test]
  fn a_notice_names_the_level_the_monitor_and_the_message() {
      let n = notice_of(&alert_with(AlertLevel::Warn, "Fix the build has waited"), Some(&monitor_labelled("Reviews waiting")));
      assert_eq!(n.line, "Warn: Fix the build has waited");
      assert_eq!(n.title, "Warn: Reviews waiting");
      assert_eq!(n.body, "Fix the build has waited");
      assert!(n.tag.starts_with("alert-"));
  }

  #[test]
  fn a_message_with_hidden_characters_is_one_clean_line_everywhere() {
      let n = notice_of(&alert_with(AlertLevel::Alert, "pay\u{202e}load\nsecond line\t\u{200b}x"), None);
      for text in [&n.line, &n.title, &n.body] {
          assert!(!text.contains('\n') && !text.contains('\u{202e}') && !text.contains('\u{200b}'));
      }
      assert_eq!(n.title, "Alert");
      let long = notice_of(&alert_with(AlertLevel::Warn, &"x".repeat(5_000)), None);
      assert!(long.body.chars().count() <= OS_NOTICE_BODY_CHARS);
  }

  #[test]
  fn a_burst_is_one_line_and_three_notices_and_a_count() {
      let notices: Vec<_> = (0..7).map(|n| notice_of(&alert(n, "m1"), None)).collect();
      assert_eq!(status_line(&notices, 7).as_deref(), Some("7 new alerts, in Alerts"));
      let posted = os_notices(&notices, 7);
      assert_eq!(posted.len(), 4);
      assert_eq!(posted[3].title, "More alerts");
      assert_eq!(posted[3].body, "4 more new alerts. Open Alerts to read them.");
      assert_eq!(os_notices(&notices[..3], 3).len(), 3);
      // the total can be larger than the list the model kept (at most MAX_NEWS)
      let held: Vec<_> = notices.iter().take(3).cloned().collect();
      assert_eq!(os_notices(&held, 300)[3].body, "297 more new alerts. Open Alerts to read them.");
      assert_eq!(status_line(&held, 300).as_deref(), Some("300 new alerts, in Alerts"));
      assert_eq!(status_line(&notices[..1], 1).as_deref(), Some(notices[0].line.as_str()));
      assert_eq!(status_line(&[], 0), None);
  }
  ```
  `tests/monitors_tell.rs` (headless shell, `FakeMonitors`, `FakeNotifier` in `options.notifier`):
  ```rust
  #[gpui_kit::test]
  fn a_raise_after_the_load_is_one_status_line_and_one_notification(cx: &mut TestAppContext) {
      // loaded with monitor "Reviews waiting"; one AlertRaised (warn, "Fix the build has waited"); advance TELL_WINDOW
      assert_eq!(status_text(cx), "Warn: Fix the build has waited");
      assert_eq!(notifier.posted(), vec![OsNotice { tag: format!("alert-{}", alert_id(1)),
          title: "Warn: Reviews waiting".into(), body: "Fix the build has waited".into() }]);
  }

  #[gpui_kit::test]
  fn a_load_and_a_reconnect_tell_nothing(cx: &mut TestAppContext) {
      // two loads holding open alerts (the second after Action::ConnectionChanged(Reconnecting) and Connected): after TELL_WINDOW * 2
      assert!(notifier.posted().is_empty());
      assert!(!status_text(cx).contains("Warn:") && !status_text(cx).contains("Alert:"));
      // a replay: through `state.dispatch_all` a Snapshot whose latest_seq covers a raise, then that raise again
      // (at or below ConnectionState::last_seq, so the dispatcher drops it before any domain sees it):
      advance(cx, TELL_WINDOW * 2);
      assert!(notifier.posted().is_empty());
  }

  #[gpui_kit::test]
  fn a_burst_of_raises_tells_three_and_counts_the_rest(cx: &mut TestAppContext) {
      // loaded, then 300 AlertRaised events: 200 in one `state.dispatch_all` and 100 in a second one 10 ms later
      // (a slow reader split the burst): nothing is told before TELL_WINDOW; after it:
      let posted = notifier.posted();
      assert_eq!(posted.len(), 4);
      assert_eq!(posted[3].title, "More alerts");
      assert_eq!(posted[3].body, "297 more new alerts. Open Alerts to read them.");
      assert_eq!(status_text(cx), "300 new alerts, in Alerts");
      // 300 > MAX_NEWS: the total is last_serial - told, and the three posted are the oldest held
      advance(cx, TELL_WINDOW * 4);
      assert_eq!(notifier.posted().len(), 4); // told once
  }

  #[gpui_kit::test]
  fn a_raise_then_its_monitor_update_and_a_quick_re_read_still_tell_once(cx: &mut TestAppContext) {
      // the one-counter rule: loaded; advance REREAD_GAP; ONE `state.dispatch_all` holding AlertRaised and a
      // MonitorUpdated with open_alerts: 1 (as the daemon's carries; 0 would drop the raised alert's row)
      // (the re-read starts at once); answer the re-read at once (it lists the new alert); advance TELL_WINDOW:
      assert!(model_lists(cx, alert_id(1))); // the alert is still listed after the re-read's load
      assert_eq!(notifier.posted().len(), 1);
      assert!(status_text(cx).starts_with("Warn: "));
      advance(cx, TELL_WINDOW * 4);
      assert_eq!(notifier.posted().len(), 1); // told once
  }

  #[gpui_kit::test]
  fn after_a_forget_one_new_raise_reads_as_one_alert(cx: &mut TestAppContext) {
      // loaded; one raise (not yet told); an unreadable re-read (MonitorsUnknown) drops it; a good load; one new raise;
      // advance TELL_WINDOW: the status line is that alert's own line, not "2 new alerts, in Alerts", and posted().len() == 1
  }

  #[gpui_kit::test]
  fn an_alert_line_never_wipes_a_standing_error(cx: &mut TestAppContext) {
      // chrome.set_status(StatusMessage::error("…"), ..); one raise; after TELL_WINDOW the status is still the error
      // and the notifier still posted one notice
  }

  #[gpui_kit::test]
  fn a_muted_alert_tells_nobody(cx: &mut TestAppContext) {
      // an AlertRaised whose alert has muted = true; after TELL_WINDOW: posted() is empty, no alert line in the status bar
  }

  #[gpui_kit::test]
  fn a_renotify_tells_again_under_the_same_tag(cx: &mut TestAppContext) {
      // the same alert id raised, TELL_WINDOW, raised again, TELL_WINDOW
      let posted = notifier.posted();
      assert_eq!(posted.len(), 2);
      assert_eq!(posted[0].tag, posted[1].tag);
  }

  #[gpui_kit::test]
  fn a_recovery_and_an_unmute_tell_nothing(cx: &mut TestAppContext) {
      // AlertRecovered, MonitorUpdated (unmuted) and an AlertUpserted (unmute answer): posted() empty, status unchanged
  }

  #[gpui_kit::test]
  fn a_shell_with_no_notifier_tells_the_status_bar_and_posts_nothing(cx: &mut TestAppContext) {
      // options.notifier = None; one raise: the status line is set; there is nothing to post to (no panic)
      assert_eq!(status_text(cx), "Warn: Fix the build has waited");
  }
  ```
  `tests/notifier.rs` (the seam is pinned, nothing is shown):
  ```rust
  #[test]
  fn no_notifier_is_the_default_and_the_platform_one_is_built_in_one_place() {
      // Reads every .rs file under crates/*/src and crates/*/tests. The needles are built in parts
      // (`concat!("Platform", "Notifier")` and `concat!("show_system", "_notification")`) so this file does not match
      // itself, and no comment in the app's sources or tests spells either whole outside notifier.rs and the factory:
      // a doc comment on `ShellOptions::notifier` says "the production notifier", and a comment in a seam test says
      // "the system call". The production notifier appears only in the app's notifier.rs and in `open_main_window`'s
      // shells factory in the app's lib.rs (the text between `fn open_main_window` and the next `\nfn `), never inside
      // `fn shell_options`, and in no tests/ file; the system call appears only in notifier.rs.
      // The failure names the file.
  }

  #[test]
  fn a_default_shell_option_names_no_notifier() { assert!(ShellOptions::default().notifier.is_none()); }

  #[test]
  fn a_platform_notice_carries_no_action_buttons() {
      let n = system_notification(&OsNotice { tag: "alert-1".into(), title: "T".into(), body: "B".into() });
      assert!(n.actions.is_empty());
      assert_eq!((n.tag.as_str(), n.title.as_str(), n.body.as_str()), ("alert-1", "T", "B"));
  }
  ```
  Add to `monitors_log.rs`'s one test a step (Step 2): a raised alert told (`SECRET-MESSAGE` as its message, `SECRET-LABEL` as its monitor's label) logs its id and level and nothing it said.
- [ ] **Step 2: Run to fail.**
- [ ] **Step 3: Implement** `alert_notice_vm.rs` (uses `shown_text` with the bounds `MAX_SHOWN_LABEL_CHARS` for the label, 256 for the line's message, `OS_NOTICE_BODY_CHARS` for the body), `notifier.rs` (the pure builder `fn system_notification(notice: &OsNotice) -> SystemNotification` is what the third test reads; `PlatformNotifier::notify` only calls it and `cx.show_system_notification`), `AlertsWatch::tell_news` called from the watch's observer of `services.plugins`, `ShellOptions::notifier`, and the production factory line.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report N before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): a raised alert in the status bar and, through a seam, the operating system`.

---

### Task 5: What the Alerts entry says: its rows

**Files:**
- Create: `crates/app/src/alerts_vm.rs`, `crates/app/tests/alerts_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod alerts_vm;`), `crates/app/tests/monitors_watch.rs` (the source scan of Task 3 gains `crates/app/src/alerts_vm.rs`)
- Test: `crates/app/tests/alerts_vm.rs` (pure)

**Interfaces:**
- Consumes: Task 1's `MonitorsModel`; `crate::plugins_model::PluginsModel`; `crate::tools_vm::{shown_text, plugin_name, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS}`; `crate::intent_vm::age_text` and `crate::intent_vm::created_text(at, offset)` for a date and time; `crate::table_vm::{Cell, tone_token}`.
- Produces:
  ```rust
  pub const ALERTS_LABEL: &str = "Alerts";
  pub const OPEN_ALERTS_HEADING: &str = "Open alerts";
  pub const MONITORS_HEADING: &str = "Monitors";
  pub const NO_ALERTS_TEXT: &str = "No open alerts.";
  pub const NO_MONITORS_TEXT: &str = "No monitors yet. Turn on one a plugin ships, or save a table's filter as a monitor.";
  pub const UNREAD_TEXT: &str = "Alerts and monitors could not be read: ";
  pub const CAP_TEXT: &str = "Showing the newest 1,000 open alerts.";
  pub fn alerts_of_text(runtime: &str) -> String;       // "Alerts and monitors of the daemon on <runtime>."
  pub fn alerts_button_label(open: usize) -> String;    // "Alerts" or "Alerts (<n> open)"

  #[derive(Debug, Clone, PartialEq)]
  pub struct AlertRowVm {
      pub id: AlertId,
      pub level: Cell,          // Cell::Chip { label: "Warn" | "Alert", token: "status-warn" | "status-error" }
      pub message: String,
      pub monitor: String,      // the monitor's label as shown, else its id
      pub record: String,       // "<plugin name>: <record title>", or "" for a count alert
      pub open_for: String,     // "Open for 3h" | "Just opened"
      pub mute: Option<String>, // "Muted" | "Muted until <time>"
      pub muted: bool,
  }
  impl AlertRowVm { pub fn accessible_label(&self) -> String; } // "<level>: <message>, <monitor>, <open_for>[, <mute>]"

  #[derive(Debug, Clone, PartialEq)]
  pub struct MonitorRowVm {
      pub id: String,
      pub label: String,
      pub target: String,       // "<plugin name>: <resource label>" or "shape <name>"
      pub state: Cell,          // OK, Warn, Alert, No data, or Off for a monitor turned off
      pub open_alerts: u32,
      pub checked: String,      // "Checked 5m ago" | "Checked now" | "" before the first evaluation
      pub mute: Option<String>,
      pub muted: bool,
      pub enabled: bool,
      pub editable: bool,       // a person's monitor
      pub notes: Vec<String>,   // each shown_text, at most 8, in the daemon's order
  }
  pub fn alert_rows(model: &MonitorsModel, plugins: &PluginsModel, now: DateTime<Utc>, offset: FixedOffset) -> Vec<AlertRowVm>;
  pub fn monitor_rows(model: &MonitorsModel, plugins: &PluginsModel, now: DateTime<Utc>, offset: FixedOffset) -> Vec<MonitorRowVm>;
  ```
- The rules: `level` Warn → token `status-warn` (`tone_token(Some("warn"))`, which returns a `&'static str`), Alert → `status-error` (`tone_token(Some("error"))`); a monitor's state `ok` → `status-ok`, `warn` → `status-warn`, `alert` → `status-error`, `no_data` → `muted-foreground`; a disabled monitor reads `Off` in `muted-foreground` whatever its stored state; every text goes through `shown_text` (labels, plugin names and a record's title at `MAX_SHOWN_LABEL_CHARS`, messages and notes at `MAX_SHOWN_MESSAGE_CHARS`); a record's plugin is `plugin_name(plugins, id)` (the id as shown when the model does not hold the plugin, which is how an unloaded plugin's kept alert names where it is from: Decision 15 b); an alert whose monitor the model does not hold names the monitor id as shown; alert rows keep the model's order, monitor rows the daemon's; `muted` for an alert is its own `muted` field (which already includes its monitor's mute, as the daemon sets it), and the mute's time text is `created_text(muted_until, offset)`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/alerts_vm.rs`):
  ```rust
  #[test]
  fn a_level_is_a_chip_in_its_tones_token() {
      let rows = alert_rows(&model_with(&[(AlertLevel::Warn, false), (AlertLevel::Alert, false)]), &plugins(), NOW, UTC);
      assert_eq!(rows[0].level, Cell::Chip { label: "Warn".into(), token: "status-warn" });
      assert_eq!(rows[1].level, Cell::Chip { label: "Alert".into(), token: "status-error" });
      assert_eq!(tone_token(Some("warn")), "status-warn");
      assert_eq!(tone_token(Some("error")), "status-error");
  }

  #[test]
  fn a_monitor_turned_off_reads_off_whatever_state_it_was_stored_in() {
      let mut m = monitor("m1");
      m.state = MonitorState::Alert;
      m.enabled = false;
      let rows = monitor_rows(&model_of(vec![m], vec![]), &plugins(), NOW, UTC);
      assert_eq!(rows[0].state, Cell::Chip { label: "Off".into(), token: "muted-foreground" });
  }

  #[test]
  fn the_states_take_the_designs_tones() {
      for (state, text, token) in [(MonitorState::Ok, "OK", "status-ok"), (MonitorState::Warn, "Warn", "status-warn"),
          (MonitorState::Alert, "Alert", "status-error"), (MonitorState::NoData, "No data", "muted-foreground")] {
          let mut m = monitor("m1");
          m.state = state;
          let rows = monitor_rows(&model_of(vec![m], vec![]), &plugins(), NOW, UTC);
          assert_eq!(rows[0].state, Cell::Chip { label: text.into(), token }, "{text}");
      }
  }

  #[test]
  fn an_alert_of_an_unloaded_plugin_names_where_it_is_from() {
      let mut a = alert(1, "m1");
      a.record = Some(AlertRecord { plugin_id: "octo-plugin".into(), resource: "issue".into(), id: "7".into(), title: "Fix the build".into() });
      let rows = alert_rows(&model_of(vec![monitor("m1")], vec![a]), &PluginsModel::default(), NOW, UTC);
      assert_eq!(rows[0].record, "octo-plugin: Fix the build");
  }

  #[test]
  fn text_from_a_service_is_one_clean_cut_line_in_every_row() {
      let dirty = "a\u{202e}b\nc\u{200b}d".to_owned() + &"x".repeat(5_000);
      let mut m = monitor("m1");
      m.label = dirty.clone();
      m.notes = vec![dirty.clone()];
      let mut a = alert(1, "m1");
      a.message = dirty.clone();
      a.record = Some(AlertRecord { plugin_id: "p".into(), resource: "r".into(), id: "1".into(), title: dirty });
      let model = model_of(vec![m], vec![a]);
      let (alerts, monitors) = (alert_rows(&model, &plugins(), NOW, UTC), monitor_rows(&model, &plugins(), NOW, UTC));
      for text in [&alerts[0].message, &alerts[0].monitor, &alerts[0].record, &monitors[0].label, &monitors[0].notes[0]] {
          assert!(!text.contains(['\n', '\u{202e}', '\u{200b}']));
          assert!(text.chars().count() <= MAX_SHOWN_MESSAGE_CHARS + 1); // the record line is a plugin name (<= 128) plus a title (<= 128)
      }
  }

  #[test]
  fn ages_and_mutes_read_as_the_texts_table_says() {
      // opened 3h before `now`, 20s before, a muted alert with and without muted_until, a monitor evaluated 5m before and never:
      let rows = alert_rows(&model_of(vec![monitor("m1")], vec![opened_ago(1, 3 * 3600), opened_ago(2, 20), muted(opened_ago(3, 60), Some(MUTE_END)), muted(opened_ago(4, 60), None)]), &plugins(), NOW, UTC);
      assert_eq!(rows[0].open_for, "Open for 3h");
      assert_eq!(rows[1].open_for, "Just opened");
      assert_eq!(rows[2].mute.as_deref(), Some("Muted until Dec 6, 2026, 9:15 AM"));
      assert_eq!(rows[3].mute.as_deref(), Some("Muted"));
      let m = monitor_rows(&model_of(vec![evaluated_ago("m1", 300), monitor("m2")], vec![]), &plugins(), NOW, UTC);
      assert_eq!((m[0].checked.as_str(), m[1].checked.as_str()), ("Checked 5m ago", ""));
  }

  #[test]
  fn a_plugins_monitor_is_not_editable_and_a_persons_is() {
      let mut plugin_owned = monitor("github:review-waiting");
      plugin_owned.origin = MonitorOrigin::Plugin { plugin_id: "github".into() };
      let rows = monitor_rows(&model_of(vec![plugin_owned, monitor("m2")], vec![]), &plugins(), NOW, UTC);
      assert_eq!((rows[0].editable, rows[1].editable), (false, true));
  }

  #[test]
  fn notes_are_kept_in_order_and_at_most_eight() {
      let mut m = monitor("m1");
      m.notes = (0..9).map(|n| format!("note {n}")).collect();
      let rows = monitor_rows(&model_of(vec![m], vec![]), &plugins(), NOW, UTC);
      assert_eq!(rows[0].notes.len(), 8);
      assert_eq!(rows[0].notes[0], "note 0");
      assert_eq!(rows[0].notes[7], "note 7");
  }

  #[test]
  fn the_sentences_are_the_texts_tables() {
      assert_eq!(alerts_of_text("this computer"), "Alerts and monitors of the daemon on this computer.");
      assert_eq!(alerts_button_label(0), "Alerts");
      assert_eq!(alerts_button_label(3), "Alerts (3 open)");
      assert_eq!(NO_ALERTS_TEXT, "No open alerts.");
      assert_eq!(UNREAD_TEXT, "Alerts and monitors could not be read: ");
      assert_eq!(CAP_TEXT, "Showing the newest 1,000 open alerts.");
  }
  ```
- [ ] **Step 2: Run to fail.** `cargo test -p smithagents-app --test alerts_vm`.
- [ ] **Step 3: Implement `alerts_vm.rs`** as above (no GPUI in it; `Cell` is `table_vm`'s).
- [ ] **Step 4: Run** `cargo test -p smithagents-app --test alerts_vm`, fmt, clippy (N before and after).
- [ ] **Step 5: The full check**, then commit: `feat(app): the rows of the Alerts entry, as view models`.

---

### Task 6: The Alerts entry, read only, and its button on the rail

**Files:**
- Create: `crates/app/src/views/alerts.rs`, `crates/app/tests/alerts_pane.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod alerts;`), `crates/app/src/views/rail.rs` (`AlertsButton`, the button after Changes; the tests that name `RAIL_CHANGES_ID` or `ChangesButton`, `changes_pane.rs`, `actions_log.rs` and `run_notices.rs`, only gain a sibling and need no edit), `crates/app/src/shell.rs` (the view `alerts`, `select_alerts`, `alerts_shown`, the bottom pane's choice among Changes, Alerts and a tool, focus and close), `crates/app/src/shell_state/domains.rs` (`ChromeState::{alerts_shown, set_alerts_shown}` and the hook `alerts_shown: Cell<bool>` beside `changes_shown`)
- Test: `crates/app/tests/alerts_pane.rs`

**Interfaces:**
- Consumes: Task 3's `AlertsWatch::{read, read_again}` and `AlertsRead`; Task 5's rows and texts; `views::changes::ChangesView` as the pattern (a view of its own, `EventEmitter<ToolViewEvent>`, `Focusable`, a heading row with `Close`, a note in the rows' place); `views::pane_heading`; `crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL}`; `crate::view_models::NOT_CONNECTED_TEXT`.
- Produces:
  ```rust
  pub const ALERTS_VIEW_ID: &str = "alerts-view";
  pub const ALERTS_TITLE_ID: &str = "alerts-title";
  pub const ALERTS_OF_ID: &str = "alerts-of";
  pub const ALERTS_NOTE_ID: &str = "alerts-note";
  pub const ALERTS_TRY_AGAIN_ID: &str = "alerts-try-again";
  pub const ALERTS_CLOSE_ID: &str = "alerts-close";
  pub fn alert_row_id(id: AlertId) -> ElementId;        // "alerts-alert-<id>"
  pub fn monitor_row_id(id: &str) -> ElementId;         // "alerts-monitor-<id>"
  pub const RAIL_ALERTS_ID: &str = "rail-alerts";       // views/rail.rs
  pub struct AlertsButton { pub selected: bool, pub open: usize, pub tone: Option<AlertLevel> } // views/rail.rs
  // Shell:
  pub fn alerts_shown(&self) -> bool;
  pub fn select_alerts(&mut self, window: &mut Window, cx: &mut App);
  ```
- The rules:
  - The pane has a heading row (`Alerts` and `Close`), the line `alerts_of_text(runtime)`, then one note or the two sections. A note never says "none" while the lists are unknown: no commands or not connected, `NOT_CONNECTED_TEXT`; loading, `LOADING_TEXT`; a failed read, `UNREAD_TEXT` + the reason with `Try again` (which is `AlertsWatch::read_again`); only when the model `known()` are `NO_ALERTS_TEXT` and `NO_MONITORS_TEXT` said, each under its own section heading, and the capped note under the alerts when `capped()`.
  - Each alert row shows its level chip in its token, its message, its monitor, its record, `Open for`, its mute mark and its monitor's name; each monitor row its label, target, state chip, the open count, `Checked …`, the mute mark and its notes, one line each. Rows are drawn as `Changes` draws its rows (one column that scrolls, each line cut with an ellipsis) and carry their accessible labels. No colour is a value: tokens only.
  - The Alerts button follows the Changes button: icon `IconName::Bell` (it exists in the catalog, `bell.svg`; no new icon asset), name and tooltip `alerts_button_label(open)` where `open` counts the open alerts that are not muted, a dot in the worst such alert's token while `open > 0`.
  - The pane is a second built-in view of the bottom pane, shown in place of Changes or a plugin tool and exclusive with both: `set_alerts_shown(true)` clears `changes_shown`, `set_changes_shown(true)` clears `alerts_shown`, and `show_bottom_tool` clears both. `select_alerts` mirrors `select_changes` (toggle, remember the focus before, open the pane, focus the view); `Close` and a second press of the button close the pane and give the focus back, as Changes does. Neither flag is persisted (as `changes_shown` is not).
  - Plugin tools' behaviour is unchanged: `select_tool` treats Alerts shown as it treats Changes shown.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/alerts_pane.rs`, as `changes_pane.rs`: `open_with` with `FakeMonitors`, a fixed clock):
  ```rust
  #[gpui_kit::test]
  fn the_rail_has_an_alerts_button_after_changes_and_it_opens_the_pane(cx: &mut TestAppContext) {
      // click RAIL_ALERTS_ID: drawn(ALERTS_VIEW_ID), text(ALERTS_OF_ID) == "Alerts and monitors of the daemon on this computer."
      // click again: the pane closes
  }

  #[gpui_kit::test]
  fn the_pane_never_says_none_while_the_lists_are_not_known(cx: &mut TestAppContext) {
      // not connected → NOT_CONNECTED_TEXT; connected and the answer held → "Loading…";
      // the monitors call refused → "Alerts and monitors could not be read: database is locked" and Try again,
      // and "No open alerts." is drawn in none of the three
  }

  #[gpui_kit::test]
  fn a_known_empty_daemon_says_none_and_how_to_make_a_monitor(cx: &mut TestAppContext) {
      // connected, monitors [] and open alerts [] answered:
      assert_eq!(text(cx, ALERTS_NOTE_ID), None);
      assert!(drawn_text(cx).contains(NO_ALERTS_TEXT) && drawn_text(cx).contains(NO_MONITORS_TEXT));
  }

  #[gpui_kit::test]
  fn alert_and_monitor_rows_show_their_cells_in_their_tokens(cx: &mut TestAppContext) {
      // two alerts (warn, alert) and two monitors (ok, off): the rows exist by alert_row_id / monitor_row_id,
      // their text (element label) is the row's accessible_label, and the chip backgrounds are
      // token_background(native, "status-warn") and "status-error"
  }

  #[gpui_kit::test]
  fn try_again_reads_again_and_a_good_answer_replaces_the_failure(cx: &mut TestAppContext) {
      // first read refused, then answers queued; click ALERTS_TRY_AGAIN_ID
      assert_eq!(fake.sent().iter().filter(|c| **c == MonitorCall::Monitors).count(), 2);
      assert!(!drawn(cx, ALERTS_TRY_AGAIN_ID) && drawn(cx, &alert_row_id(alert_id(1)).to_string()));
  }

  #[gpui_kit::test]
  fn the_button_counts_open_alerts_that_are_not_muted_and_dots_in_the_worst_tone(cx: &mut TestAppContext) {
      // one warn, one alert, one muted alert: name "Alerts (2 open)", dot token status-error; none open: "Alerts", no dot
  }

  #[gpui_kit::test]
  fn alerts_changes_and_a_tool_take_turns_in_the_bottom_pane(cx: &mut TestAppContext) {
      // open Changes, then Alerts: only Alerts is drawn; open a bottom tool: neither; close and reopen; the focus returns
  }

  #[gpui_kit::test]
  fn the_shell_without_commands_still_draws_the_pane_and_says_not_connected(cx: &mut TestAppContext) {
      // ShellOptions::default(), click RAIL_ALERTS_ID
      assert_eq!(text(cx, ALERTS_NOTE_ID).as_deref(), Some(NOT_CONNECTED_TEXT));
      assert!(!drawn_text(cx).contains(NO_ALERTS_TEXT));
  }
  ```
- [ ] **Step 2: Run to fail.**
- [ ] **Step 3: Implement** `views/alerts.rs` (`AlertsView::new(services, watch, cx)`, split `render` into `heading`, `note_or_rows`, `alert_section`, `monitor_section` helpers as `changes.rs` splits its render), `AlertsButton` and `alerts_button` in `rail.rs` (the `rail()` function gains the `alerts: AlertsButton` and `on_alerts` parameters after `changes`/`on_changes`; the function already carries `#[allow(clippy::too_many_arguments)]`), the shell's plumbing, and the chrome flag. `AlertsView` reads the model at each render and draws no colour value.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy (N before and after).
- [ ] **Step 5: The full check**, then commit: `feat(app): the Alerts entry, read only, and its button on the rail`.

---

### Task 7: Muting, turning on and off, and deleting; the recovered history

*The largest task of the plan (nine tests, a menu, a confirm, per-row commands and the recovered history, the design's 30-day history); accepted as one, and its reviewer is told so: read the commands first (the `CommandMap` rows and what they send), then the confirm, then the recovered rows. The risk is the 100-line limit on `alerts.rs`'s render helpers.*

**Files:**
- Modify: `crates/app/src/views/alerts.rs` (the buttons and what they do), `crates/app/src/alerts_vm.rs` (the labels and the mute menu), `crates/app/tests/monitors_log.rs`
- Create: `crates/app/tests/alerts_actions.rs`
- Test: `crates/app/tests/alerts_actions.rs`

**Interfaces:**
- Consumes: Task 2's `MonitorCommands` (through `conn.monitor_commands()`), Task 1's `Action::{MonitorUpserted, MonitorRemoved, AlertUpserted}`, Task 5's rows, `crate::views::question::{ask, Question}` (the confirm, with `confirm_ignores_enter: true` as every confirm of the app has), `crate::views::command_slot::{CommandMap, CommandSlot, CommandOutcome}` (the shell design's command pattern, as `action_start`, `record_pane`, settings, agents, feedback and intents use it), `crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT}`.
- Produces (in `alerts_vm.rs`):
  ```rust
  pub const MUTE_LABEL: &str = "Mute";            pub const UNMUTE_LABEL: &str = "Unmute";
  pub const TURN_ON_LABEL: &str = "Turn on";      pub const TURN_OFF_LABEL: &str = "Turn off";
  pub const EDIT_LABEL: &str = "Edit…";           pub const DELETE_LABEL: &str = "Delete…";
  pub const SHOW_RECOVERED_LABEL: &str = "Show recovered";   pub const HIDE_RECOVERED_LABEL: &str = "Hide recovered";
  pub const RECOVERED_NOTE: &str = "Recovered alerts, newest first.";
  pub const NO_RECOVERED_TEXT: &str = "No recovered alerts.";
  pub const CHANGE_SILENT_TEXT: &str = "The daemon did not answer in time. Look at the monitor's row to see whether it changed.";
  pub const DELETE_TITLE: &str = "Delete this monitor?";
  pub const DELETE_CONFIRM_LABEL: &str = "Delete";   // the cancel button is `question::ask`'s own "Cancel"
  pub fn delete_body(runtime: &str) -> String;    // "Its alerts and their history are removed from the daemon on <runtime>. This cannot be undone."
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum MuteFor { Hour, Day, Unmuted }          // "For an hour", "For a day", "Until I unmute"
  impl MuteFor { pub fn label(self) -> &'static str; pub fn until(self, now: DateTime<Utc>) -> Option<DateTime<Utc>>; }  // callers pass `conn.now().with_timezone(&Utc)`
  pub const MUTE_CHOICES: [MuteFor; 3];
  ```
  and element ids in `views/alerts.rs`: `alert_mute_id(id)`, `monitor_mute_id(id)`, `monitor_enable_id(id)`, `monitor_edit_id(id)`, `monitor_delete_id(id)`, `ALERTS_RECOVERED_ID`, `alert_mute_choice_id(MuteFor)`.
- The rules:
  - An alert row has `Mute` (a menu of `MUTE_CHOICES`) while it is not muted and `Unmute` while it is. While the alert's monitor is muted (the model holds the monitor, `monitor.muted`) the alert row draws no `Mute` or `Unmute` at all, so no press can visibly do nothing; the alert's mark says `Muted` and the monitor's row has the `Unmute` that ends it. Otherwise it has `Mute` or `Unmute` by the alert's own `muted`.
  - A monitor row has `Mute`/`Unmute`, `Turn on`/`Turn off` by `enabled`, and for `editable` ones `Delete…` (a confirm through `question::ask` with `DELETE_TITLE`, `delete_body(runtime)`, `Delete` as the confirm and the question's own `Cancel`; with `confirm_ignores_enter` Enter means Cancel and closes the dialog: only a click or Space on `Delete` deletes). **`Edit…` is Task 10's:** this task draws no Edit button at all, and Task 10 adds it.
  - A press sends one command through `CommandMap<RowKey>` (a key is a row and a kind of change), so the button is disabled while that row's command is out (no double send); `until` is `MuteFor::until(conn.now().with_timezone(&Utc))`. The answer is dispatched (`MonitorUpserted`, `AlertUpserted`, `MonitorRemoved`); the daemon's event follows and the model's seq rule and the re-read settle the rest. A refusal is shown on the row as the daemon gave it (`command_error_text`, `shown_text`), no answer after the command timeout, or a `Disconnected` outcome (the change may or may not have been made), as `CHANGE_SILENT_TEXT`; the row's command is then free again.
  - `Show recovered` reads `recovered_alerts(100)` through a `CommandSlot` into the view (not the model; a `Disconnected` outcome shows `NOT_CONNECTED_TEXT`) and draws them under the open alerts: the same cells as an open row (level chip, message, monitor, record) without `Open for` and without buttons, under the note `RECOVERED_NOTE` (or `NO_RECOVERED_TEXT` for an empty answer, or the failure sentence as above). `Hide recovered` drops them. A recovered alert is never told.
  - The log: ids, the kind of change and a refusal's status and code.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/alerts_actions.rs`):
  ```rust
  #[gpui_kit::test]
  fn muting_an_alert_for_an_hour_sends_the_end_time_from_the_clock(cx: &mut TestAppContext) {
      // fixed clock NOW; click the alert's mute, then the "For an hour" choice:
      // fake.sent() ends with MuteAlert { id, until: Some(NOW + 1h) }; the row then reads "Muted until …"
  }

  #[gpui_kit::test]
  fn until_i_unmute_sends_no_end_and_unmute_ends_it(cx: &mut TestAppContext) {
      // mute choice "Until I unmute", then the alert's Unmute
      assert_eq!(fake.sent()[fake.sent().len() - 2..], [MonitorCall::MuteAlert { id, until: None }, MonitorCall::UnmuteAlert(id)]);
  }

  #[gpui_kit::test]
  fn a_monitor_turns_off_and_on_and_reads_off_between(cx: &mut TestAppContext) {
      // press monitor_enable_id (a monitor that is on)
      assert_eq!(fake.sent().last(), Some(&MonitorCall::Enable { id: "m1".into(), enabled: false }));
      assert!(row_text(cx, monitor_row_id("m1")).contains("Off"));
      // press it again
      assert_eq!(fake.sent().last(), Some(&MonitorCall::Enable { id: "m1".into(), enabled: true }));
  }

  #[gpui_kit::test]
  fn a_plugins_monitor_has_no_edit_or_delete_and_a_person_s_has_delete(cx: &mut TestAppContext) {
      assert!(!drawn(cx, monitor_edit_id("github:review-waiting")) && !drawn(cx, monitor_delete_id("github:review-waiting")));
      assert!(drawn(cx, monitor_delete_id("m2")));
      assert!(!drawn(cx, monitor_edit_id("m2"))); // Edit… is Task 10's
      assert!(drawn(cx, monitor_enable_id("github:review-waiting")) && drawn(cx, monitor_mute_id("github:review-waiting")));
  }

  #[gpui_kit::test]
  fn delete_asks_first_and_enter_does_not_delete(cx: &mut TestAppContext) {
      // press the delete button: a dialog with DELETE_TITLE and delete_body("this computer"); press Enter: the dialog
      // closes (Enter means Cancel) and no Delete call was sent; open it again and press Cancel: none;
      // open it again and click Delete: Delete(id); the MonitorRemoved answer removes the row, and a late
      // MonitorUpdated for it does not bring it back
  }

  #[gpui_kit::test]
  fn a_refusal_is_shown_on_its_row_as_the_daemon_gave_it_and_the_button_is_free_again(cx: &mut TestAppContext) {
      // MonitorError "a monitor a plugin ships cannot be changed or deleted: turn it on or off, or mute it"
  }

  #[gpui_kit::test]
  fn a_silent_daemon_says_to_look_at_the_row(cx: &mut TestAppContext) {
      // hold_answers; press Turn off; advance past TIMEOUT
      assert!(row_text(cx, monitor_row_id("m2")).contains(CHANGE_SILENT_TEXT));
      assert!(enabled(cx, monitor_enable_id("m2"))); // the button is free again
  }

  #[gpui_kit::test]
  fn a_second_press_while_a_command_is_out_sends_nothing(cx: &mut TestAppContext) {
      fake.hold_answers();
      click(cx, monitor_enable_id("m2"));
      click(cx, monitor_enable_id("m2"));
      assert_eq!(fake.sent().iter().filter(|c| matches!(c, MonitorCall::Enable { .. })).count(), 1);
  }

  #[gpui_kit::test]
  fn show_recovered_reads_the_newest_hundred_and_hide_drops_them(cx: &mut TestAppContext) {
      // RecoveredAlerts { limit: 100 }; the rows are drawn; an empty answer says "No recovered alerts."; nothing is told
  }
  ```
  and add a step (Step 3) to `monitors_log.rs`'s one test: a change and a refusal log ids, the kind of change and the status and code, and never a label or message.
- [ ] **Step 2: Run to fail.**
- [ ] **Step 3: Implement** the buttons in `alerts.rs` (a `CommandMap<RowKey>` for the rows, a `CommandSlot` for the recovered read; split `render` helpers further; the menu is the Kit's dropdown as `filter_bar.rs` uses for its values menu) and the constants in `alerts_vm.rs`.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy (N before and after).
- [ ] **Step 5: The full check**, then commit: `feat(app): mute, turn on and off and delete a monitor, and the recovered history`.

---

### Task 8: Dots on the tools that show what an alert is about

**Files:**
- Create: `crates/app/src/alert_marks.rs`, `crates/app/tests/alert_marks.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod alert_marks;`), `crates/app/src/tools_vm.rs` (`RailToolVm` gains `alerts: Option<AlertMark>`; `rail_tools` and `rail_tools_from_plugins` gain a `&MonitorsModel` parameter; `accessible_label`), `crates/app/src/shell.rs` (the rail's call of `rail_tools_from_plugins`); `rail_tools(model, icons, shown)` keeps its signature (it reads `model.monitors()` itself), so `tests/tools_vm.rs` is untouched
- Test: `crates/app/tests/alert_marks.rs`, `crates/app/tests/alerts_pane.rs` (the one headless dot check)

**Interfaces:**
- Consumes: Task 1's `MonitorsModel`; `PluginsModel::{tools, plugin, resource}`; `ToolInfo::{plugin_id, view}` (`ViewInfo::resource`, `ChildrenInfo::resource`); `ResourceStatus::shape`; `crate::tools_vm::state_mark`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct AlertMark { pub level: AlertLevel, pub open: u32 }
  /// For each tool id the model lists, the worst open alert that is not muted and how many such alerts are about what the tool shows.
  pub fn alert_marks(plugins: &PluginsModel, monitors: &MonitorsModel) -> HashMap<String, AlertMark>;
  /// The token of an alert level: `status-warn` for `Warn`, `status-error` for `Alert`.
  pub fn level_token(level: AlertLevel) -> &'static str;
  // RailToolVm:
  pub needs_attention: bool,            // its plugin's state puts a dot on it (the plugin needs attention)
  pub alerts: Option<AlertMark>,        // `mark` is now the worse of the plugin state's token and level_token(alerts.level)
  // accessible_label: "<label> (<plugin>)", "<label> (<plugin>, needs attention)", "<label> (<plugin>, <n> open alert)" / "alerts",
  //                   or "<label> (<plugin>, needs attention, <n> open alerts)"
  ```
- The rules (Decision 8): an open, not muted alert is about the resources its `record` names (an `each` alert); with no record, the monitor's target: a resource (`plugin_id`, `resource`), or every resource of that `shape` over the plugins the model holds (`ResourceStatus::shape == Some(shape)`); a monitor the model does not hold marks nothing. A tool shows resource `(tool.plugin_id, tool.view.resource)` and `(tool.plugin_id, children.resource)` when its view has children. The tool's `mark` is the worse of its state's token (`status-error` > `status-warn` > none) and the alerts' `level_token`; `open` counts distinct alerts. A model that does not `known()` marks nothing.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/alert_marks.rs`, pure; `common::tools::{github_status, github_tools}` for the plugin and its tools):
  ```rust
  #[test]
  fn an_each_alert_marks_the_tool_that_shows_its_records_resource() {
      let marks = alert_marks(&github_plugins(), &model_with_alert(each_alert_for("github", "pull_request", AlertLevel::Warn)));
      assert_eq!(marks.get("github:pulls"), Some(&AlertMark { level: AlertLevel::Warn, open: 1 }));
      assert!(!marks.contains_key("github:issues"));
  }

  #[test]
  fn a_count_alert_marks_by_the_monitors_target() {
      let by_resource = alert_marks(&github_plugins(), &model_with_count_alert(MonitorTarget::Resource { plugin_id: "github".into(), resource: "issue".into() }));
      assert!(by_resource.contains_key("github:issues") && !by_resource.contains_key("github:pulls"));
      let by_shape = alert_marks(&github_plugins(), &model_with_count_alert(MonitorTarget::Shape { shape: "ticket".into() }));
      assert!(by_shape.contains_key("github:issues")); // every resource whose status has shape == Some("ticket")
  }

  #[test]
  fn the_tool_takes_the_worse_of_its_plugins_state_and_its_alerts() {
      // a plugin needing sign-in (status-warn) with an alert-level alert → status-error; a failed plugin (status-error) with a warn alert → status-error;
      // a ready plugin with a warn alert → status-warn
  }

  #[test]
  fn a_muted_alert_marks_no_tool() {
      let mut a = each_alert_for("github", "pull_request", AlertLevel::Alert);
      a.muted = true;
      assert!(alert_marks(&github_plugins(), &model_with_alert(a)).is_empty());
  }

  #[test]
  fn an_alert_of_a_monitor_the_model_does_not_hold_marks_nothing() {
      let mut model = MonitorsModel::default();
      model.load(vec![], vec![count_alert_of("gone")], false);
      assert!(alert_marks(&github_plugins(), &model).is_empty());
  }

  #[test]
  fn a_child_resource_marks_its_parents_tool() {
      let marks = alert_marks(&github_plugins(), &model_with_alert(each_alert_for("github", "branch", AlertLevel::Warn)));
      assert_eq!(marks.get("github:repos").map(|m| m.open), Some(1)); // the branch resource is the repos view's children
  }

  #[test]
  fn the_accessible_label_says_the_alerts_beside_the_state() {
      assert_eq!(label(None, false), "Issues (GitHub)");
      assert_eq!(label(None, true), "Issues (GitHub, needs attention)");
      assert_eq!(label(Some((AlertLevel::Warn, 1)), false), "Issues (GitHub, 1 open alert)");
      assert_eq!(label(Some((AlertLevel::Alert, 2)), true), "Issues (GitHub, needs attention, 2 open alerts)");
  }

  #[test]
  fn nothing_is_marked_while_the_lists_are_not_known() {
      let mut model = MonitorsModel::default();
      model.apply_event(&EventKind::AlertRaised(each_alert_for("github", "pull_request", AlertLevel::Warn)));
      assert!(!model.known());
      assert!(alert_marks(&github_plugins(), &model).is_empty());
  }
  ```
  plus one headless check in `alerts_pane.rs`: `a_tool_button_carries_the_dot_of_its_alerts` (the dot's paint is `token_background(native, "status-warn")`).
- [ ] **Step 2: Run to fail.**
- [ ] **Step 3: Implement** `alert_marks.rs`; `RailToolVm` gains the field and the merged `mark`; `rail_tools(model, icons, shown)` reads `model.monitors()` itself and `rail_tools_from_plugins(plugins, monitors, icons, shown)` takes it; the shell passes `self.services.plugins.read(cx).monitors()`; no test calls `rail_tools_from_plugins`.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy (N before and after).
- [ ] **Step 5: The full check**, then commit: `feat(app): a dot in the alert's tone on the tools that show what it is about`.

---

### Task 9: What a monitor's form asks, checks and sends

**Files:**
- Create: `crates/app/src/monitor_form_vm.rs`, `crates/app/tests/monitor_form_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod monitor_form_vm;`)
- Test: `crates/app/tests/monitor_form_vm.rs` (pure)

**Interfaces:**
- Consumes: `crate::form_vm::{FormField, FieldKind, Choice, Entry, Problem, form_values}`; `smithagents_core::monitor::{NewMonitor, Monitor, MonitorTarget, MonitorKind, AlertLevel, Compare}`; `smithagents_core::plugin::{ViewInfo, FieldInfo}`; `crate::filters_vm::chips`.
- Produces:
  ```rust
  pub const SAVE_AS_MONITOR_TITLE: &str = "Save this filter as a monitor";
  pub const EDIT_TITLE: &str = "Edit monitor";
  pub const SAVE_BUTTON_LABEL: &str = "Save monitor";   pub const SAVE_CHANGES_LABEL: &str = "Save changes";
  pub const CANCEL_LABEL: &str = "Cancel";
  pub const NO_CONDITION_TEXT: &str = "No condition: every record matches.";
  pub const WAIT_HELP: &str = "Such as 10m, 2h, 1d or 1w. Leave empty for none.";
  pub const MESSAGE_HELP: &str = "Use {title}, {updated_at} or a field's key in braces; for a number, {count}. Leave empty for the record's title.";
  pub const SPAN_PROBLEM: &str = "Type a number of minutes, hours, days or weeks, such as 10m, 2h, 1d or 1w.";
  pub const WHOLE_NUMBER_PROBLEM: &str = "Type a whole number, such as 5.";
  pub const THRESHOLD_PROBLEM: &str = "Give at least one of Warn at and Alert at.";
  pub const LEVEL_PROBLEM: &str = "Give a Level.";
  pub const CREATE_SILENT_TEXT: &str = "The daemon did not answer in time. Look in Alerts to see whether the monitor was saved.";

  /// What a monitor is made from: where a table's filter is saved from, or the monitor an edit starts from.
  #[derive(Debug, Clone, PartialEq)]
  pub struct MonitorDraft {
      pub target: MonitorTarget,
      pub filter: serde_json::Value,       // an object; {} is no condition
      pub context: Vec<String>,            // the sheet's two lines, as shown
      pub edit_of: Option<String>,         // the monitor's id, for an edit
      pub entries: DraftEntries,           // what the boxes start with
  }
  #[derive(Debug, Clone, PartialEq)] // no `Default`: `MonitorKind` and `Compare` derive none, and `crates/core` is out of scope; both builders fill every field
  pub struct DraftEntries { pub label: String, pub kind: MonitorKind, pub level: Option<AlertLevel>, pub warn_at: String,
      pub alert_at: String, pub compare: Compare, pub hold: String, pub renotify: String, pub message: String }

  /// The draft of saving `view`'s current `filter` (the table's), for `plugin_name` and the resource's `label`.
  pub fn draft_from_filter(plugin_id: &str, plugin_name: &str, view: &ViewInfo, resource_label: &str,
      fields: &[FieldInfo], filter: &serde_json::Map<String, serde_json::Value>) -> MonitorDraft;
  /// The draft of editing a person's monitor `monitor`; its target and filter are kept as they are.
  /// `plugin_name` and `resource_label` are what the app knows of the target (`PluginsModel::{plugin, resource}`); an
  /// unknown one is shown as the target's id or resource key, through `shown_text`. `fields` are the model's fields of the
  /// target's resource (none for a shape): the "Matching:" line reads the filter through them with `filters_vm::condition_read`
  /// as the create sheet does, and a key they lack is shown as it is sent.
  pub fn draft_from_monitor(monitor: &Monitor, plugin_name: Option<&str>, resource_label: Option<&str>, fields: &[FieldInfo]) -> MonitorDraft;
  /// The fields of the form for `kind`: `each` has Name, Level, waits, Message; `count` has Name, Warn at, Alert at, the comparison, waits, Message.
  pub fn fields_for(kind: MonitorKind) -> Vec<FormField>;
  /// The values the boxes hold → the monitor to send, or every problem in the fields' order.
  pub fn new_monitor(draft: &MonitorDraft, kind: MonitorKind, values: &serde_json::Value) -> Result<NewMonitor, Vec<Problem>>;
  /// `10m` → 600, `2h`, `1d`, `1w`; `None` for anything else (0, 10000 of anything, a blank unit, a sign, a fraction).
  pub fn span_secs(text: &str) -> Option<u64>;
  /// 600 → "10m", 7_200 → "2h", 86_400 → "1d", 604_800 → "1w", 5_400 → "90m"; the largest unit that divides.
  pub fn span_text(secs: u64) -> String;
  ```
- The rules: `draft_from_filter` keeps the table's filter as the daemon's grammar names it (the map, as given: the condition values were already checked by the filter bar), `context[0]` is `On <resource label>, in <plugin name>.`, `context[1]` is `Matching: ` + the texts of the chips that are `active`, as `filters_vm::chip_text` writes them (`Status: Open`), joined by `; `, an active chip whose condition the app cannot read (one `condition_of` cannot read, or one its field's editor refuses) is instead named by its field's label, or its key when it has none, as `<label>: <value as sent>` through `shown_text`, so "Matching" lists every condition the monitor will apply; or `NO_CONDITION_TEXT` when the filter is empty; the label starts as the resource label followed by the chips (`Pull requests`, cut to 128) and the kind as `each` with level `warn`. `new_monitor` sends `target` and `filter` of the draft untouched; `label` the Name box (a blank one is `form_values`' own required problem, `Name is required.`, never made by `new_monitor`, and Level is not a required field of the form, so a missing level is `LEVEL_PROBLEM`); `level` only for `each`; `warn_at`, `alert_at`, `compare` only for `count`; `hold_secs` and `renotify_secs` through `span_secs` (an empty box is `None`, anything else that is not a span is `SPAN_PROBLEM` under its field); a threshold is a whole number (`WHOLE_NUMBER_PROBLEM`), and a `count` with neither is `THRESHOLD_PROBLEM`; an `each` with no level is `LEVEL_PROBLEM`; an empty message is `None`. The daemon judges every other rule (a threshold order, a message's braces, 200 monitors) and its sentence is shown as it gave it.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/monitor_form_vm.rs`):
  ```rust
  #[test]
  fn spans_are_the_guides_form_and_read_back_in_the_largest_unit() {
      assert_eq!(span_secs("10m"), Some(600));
      assert_eq!(span_secs("2h"), Some(7_200));
      assert_eq!(span_secs("1d"), Some(86_400));
      assert_eq!(span_secs("1w"), Some(604_800));
      for bad in ["", "0m", "10", "m", "10x", "-5m", "1.5h", "10000m", " 10m", "10 m", "１０m"] { assert_eq!(span_secs(bad), None, "{bad:?}"); }
      assert_eq!(span_text(5_400), "90m");
      assert_eq!(span_text(86_400), "1d");
      assert_eq!(span_text(172_800), "2d");
  }

  #[test]
  fn a_tables_filter_becomes_a_draft_that_keeps_the_filter_exactly() {
      // the issues view (chips status, author, labels, repository) with filter {"status": ["open"], "comments": 3}:
      let draft = draft_from_filter("github", "GitHub", &issues_view(), "Issues", &fields(), &filter(json!({"status": ["open"], "comments": 3})));
      assert_eq!(draft.filter, json!({"status": ["open"], "comments": 3}));
      assert_eq!(draft.target, MonitorTarget::Resource { plugin_id: "github".into(), resource: "issue".into() });
      // `status` has a chip; `comments` has none (chips() walks only view.filters) and is named by its field's label
      assert_eq!(draft.context, vec!["On Issues, in GitHub.".to_string(), "Matching: Status: Open; Comments: 3".to_string()]);
  }

  #[test]
  fn an_empty_filter_says_no_condition_and_is_allowed() {
      let draft = draft_from_filter("github", "GitHub", &view(), "Pull requests", &fields(), &serde_json::Map::new());
      assert_eq!(draft.context[1], NO_CONDITION_TEXT);
      let sent = new_monitor(&draft, MonitorKind::Each, &values("Reviews", "warn", "", "")).unwrap_or_else(|p| panic!("{p:?}"));
      assert_eq!(sent.filter, serde_json::json!({}));
  }

  #[test]
  fn an_each_monitor_sends_a_level_and_no_thresholds_and_a_count_the_reverse() {
      let each = new_monitor(&draft(), MonitorKind::Each, &values("A", "alert", "", "")).unwrap_or_else(|p| panic!("{p:?}"));
      assert_eq!((each.level, each.warn_at, each.alert_at), (Some(AlertLevel::Alert), None, None));
      let count = new_monitor(&draft(), MonitorKind::Count, &count_values("A", "5", "10", "at_least")).unwrap_or_else(|p| panic!("{p:?}"));
      assert_eq!((count.level, count.warn_at, count.alert_at, count.compare), (None, Some(5), Some(10), Some(Compare::AtLeast)));
  }

  #[test]
  fn the_waits_go_as_seconds_and_an_empty_box_is_none() {
      let sent = new_monitor(&draft(), MonitorKind::Each, &values("A", "warn", "10m", "")).unwrap_or_else(|p| panic!("{p:?}"));
      assert_eq!((sent.hold_secs, sent.renotify_secs), (Some(600), None));
  }

  #[test]
  fn every_problem_is_returned_in_the_fields_order_and_none_repeats_what_was_typed() {
      // an each monitor with no level, a bad hold ("soon") and a bad "Tell me again after" ("later"): three problems
      let problems = new_monitor(&draft(), MonitorKind::Each, &values_with("A", None, "soon", "later")).unwrap_err();
      let texts: Vec<_> = problems.iter().map(|p| p.text.as_str()).collect();
      assert_eq!(texts, [LEVEL_PROBLEM, SPAN_PROBLEM, SPAN_PROBLEM]); // the fields' order: Level, Wait, Tell me again
      assert!(problems.iter().all(|p| !p.text.contains("soon") && !p.text.contains("later")));
      // the threshold sentence, pinned by a count case
      let count = new_monitor(&draft(), MonitorKind::Count, &count_values("A", "five", "", "at_least")).unwrap_err();
      assert_eq!(count.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), [WHOLE_NUMBER_PROBLEM]);
      // a blank name is `form_values`' own sentence, from one place; `new_monitor` is only reached once it passes
      let fields = fields_for(MonitorKind::Each);
      let entries: Vec<Entry> = fields.iter().map(|f| empty_entry(&f.kind)).collect();
      let blank = form_values(&fields, &entries).unwrap_err();
      assert_eq!(blank[0].text, "Name is required.");
      assert!(fields.iter().filter(|f| f.required).count() == 1); // only Name is required: a missing Level is LEVEL_PROBLEM
  }

  #[test]
  fn a_count_with_neither_threshold_is_refused_with_the_sentence() {
      let problems = new_monitor(&draft(), MonitorKind::Count, &count_values("A", "", "", "at_least")).unwrap_err();
      assert!(problems.iter().any(|p| p.text == THRESHOLD_PROBLEM));
  }

  #[test]
  fn an_edit_keeps_the_target_and_the_filter_and_starts_the_boxes_from_the_monitor() {
      // a shape monitor {"by":"shape","shape":"ticket"} with filter {"status":["doing"]}, hold_secs 600, renotify_secs 86_400:
      let draft = draft_from_monitor(&shape_monitor(), Some("GitHub"), None);
      assert_eq!(draft.target, MonitorTarget::Shape { shape: "ticket".into() });
      assert_eq!(draft.filter, json!({"status": ["doing"]}));
      assert_eq!((draft.entries.hold.as_str(), draft.entries.renotify.as_str()), ("10m", "1d"));
      assert_eq!(draft.context[0], "On shape ticket.");
      // a resource monitor names its resource by the label the caller gives, else by the key as shown text
      let by_label = draft_from_monitor(&resource_monitor(), Some("GitHub"), Some("Pull requests"));
      assert_eq!(by_label.context[0], "On Pull requests, in GitHub.");
      assert_eq!(draft_from_monitor(&resource_monitor(), None, None).context[0], "On pull_request, in github.");
  }

  #[test]
  fn a_hidden_character_in_the_name_is_the_daemons_to_refuse_and_the_app_cleans_the_chips() {
      let mut f = serde_json::Map::new();
      f.insert("status".into(), serde_json::json!(["open\u{202e}\nx"]));
      let draft = draft_from_filter("github", "Git\u{200b}Hub", &view(), "Pull\nrequests", &fields(), &f);
      assert!(draft.context.iter().all(|line| !line.contains(['\n', '\u{202e}', '\u{200b}'])));
  }
  ```
- [ ] **Step 2: Run to fail.**
- [ ] **Step 3: Implement** `monitor_form_vm.rs` (`fields_for` builds `FormField`s with `FieldKind::Text` for every box (a threshold is a whole number and `FieldKind::Number` accepts decimals, so the thresholds are text checked here), and `FieldKind::Choice` for `Level` and the comparison; only Name is `required: true` (its sentence is `form_values`' `Name is required.`), the rest are not, so a missing Level reaches `new_monitor`, which gives `LEVEL_PROBLEM`).
- [ ] **Step 4: Run** `cargo test -p smithagents-app --test monitor_form_vm`, fmt, clippy (N before and after).
- [ ] **Step 5: The full check**, then commit: `feat(app): what a monitor's form asks, checks and sends`.

---

### Task 10: The monitor's sheet, and Edit on a person's monitor

**Files:**
- Create: `crates/app/src/views/monitor_sheet.rs`, `crates/app/tests/monitor_sheet.rs`
- Modify: `crates/app/src/views/mod.rs`, `crates/app/src/views/input_form.rs` (initial values), `crates/app/src/views/alerts.rs` (Task 10 adds the `Edit…` button and what it does), `crates/app/tests/monitors_log.rs` (a step of its one test)
- Test: `crates/app/tests/monitor_sheet.rs`

**Interfaces:**
- Consumes: Task 9's `MonitorDraft`, `fields_for`, `new_monitor`, `draft_from_monitor` (the Edit button passes `PluginsModel::{plugin, resource}`'s name and label); Task 2's `create_monitor` and `update_monitor`; `crate::views::command_slot::CommandSlot` for the Save; `Action::MonitorsStale` from Task 1; `crate::views::overlay::open_dialog` as `ActionStarter::open_form` uses it (a dialog that an outside click does not close, Enter does not submit, Escape and `Cancel` close); `InputForm`.
- Produces:
  ```rust
  // views/input_form.rs
  impl InputForm {
      /// As `new`, with each box starting from `entries` (a missing or mismatched entry is the field's empty one).
      pub fn with_entries(services: ShellServices, fields: Vec<FormField>, entries: Vec<Entry>,
          window: &mut Window, cx: &mut Context<Self>) -> Self;
      /// What the boxes hold now, valid or not, in the fields' order (`values` validates and returns nothing for
      /// invalid text): what a kind change carries over.
      pub fn entries(&self, cx: &App) -> Vec<Entry>;
  }
  // views/monitor_sheet.rs
  pub const MONITOR_SHEET_TITLE_ID: &str = "monitor-sheet-title";
  pub const MONITOR_SHEET_KIND_ID: &str = "monitor-sheet-kind";        // the "Alert on" choice
  pub const MONITOR_SHEET_CONTEXT_ID: &str = "monitor-sheet-context";
  pub const MONITOR_SHEET_SAVE_ID: &str = "monitor-sheet-save";
  pub const MONITOR_SHEET_CANCEL_ID: &str = "monitor-sheet-cancel";
  pub const MONITOR_SHEET_NOTE_ID: &str = "monitor-sheet-note";        // the daemon's sentence, or the silent one
  pub fn open(services: ShellServices, draft: MonitorDraft, window: &mut Window, cx: &mut App);
  ```
- The rules:
  - The sheet shows the title (`SAVE_AS_MONITOR_TITLE` or `EDIT_TITLE` by `draft.edit_of`), the two context lines, the `Alert on` choice (`Each record`, `The number of records`; for an edit it is shown but the kind is part of the monitor and may change: the daemon accepts it) and the form of `fields_for(kind)`; changing the kind builds the form again and carries over, through `InputForm::entries`, the boxes the two kinds share (Name, the waits, Message) as typed, valid or not.
  - Save: `new_monitor` first; its problems are drawn under their fields and nothing is sent. Otherwise one `create_monitor` (or `update_monitor(id)` for an edit) is sent, the button is disabled while it is out, and the answer closes the sheet, is dispatched as `Action::MonitorUpserted`, and says `Saved the monitor <label>.` in the status bar. A refusal (`invalid_monitor`, `monitor_limit`, `monitor_not_editable`, anything) is shown in the sheet's note as the daemon gave it, the sheet stays open and the boxes keep what was typed; no answer after the command timeout says `CREATE_SILENT_TEXT`, `The daemon did not answer in time. Look in Alerts to see whether the monitor was saved.` (in `monitor_form_vm.rs`, and in the Texts table).
  - A create is not idempotent: while a create is out (a `CommandSlot`), a second Save sends nothing. A create that got no answer, or whose outcome is `Disconnected` (it may or may not have been made), shows `CREATE_SILENT_TEXT`, keeps the sheet open, and dispatches `Action::MonitorsStale`, which sets `reread_wanted` so the watch reads the lists within `REREAD_GAP`: a person sees whether the monitor exists, and there is never an automatic second create. No handle to the watch is threaded through `Shell` or `ToolView`.
  - The log holds the monitor's id, its kind, and a refusal's status and code; never the label, the filter, the message or the note.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/monitor_sheet.rs`):
  ```rust
  #[gpui_kit::test]
  fn the_sheet_opens_with_the_title_the_context_and_the_each_fields(cx: &mut TestAppContext) {
      open_sheet(cx, draft());
      assert_eq!(text(cx, MONITOR_SHEET_TITLE_ID).as_deref(), Some("Save this filter as a monitor"));
      assert_eq!(text(cx, MONITOR_SHEET_CONTEXT_ID).as_deref(), Some("On Issues, in GitHub.\nMatching: Status: Open")); // draft() is the issues view with {"status": ["open"]}, in `chip_text`'s words
      assert!(drawn(cx, form_control_id("level")) && !drawn(cx, form_control_id("warn_at")));
  }

  #[gpui_kit::test]
  fn choosing_the_number_of_records_shows_the_thresholds_and_keeps_the_name_and_waits(cx: &mut TestAppContext) {
      open_sheet(cx, draft());
      type_into(cx, form_control_id("label"), "Reviews");
      type_into(cx, form_control_id("hold"), "10m");
      choose(cx, MONITOR_SHEET_KIND_ID, "The number of records");
      assert!(drawn(cx, form_control_id("warn_at")) && !drawn(cx, form_control_id("level")));
      assert_eq!((value(cx, form_control_id("label")), value(cx, form_control_id("hold"))), ("Reviews".into(), "10m".into()));
  }

  #[gpui_kit::test]
  fn save_sends_one_create_with_the_tables_filter_and_closes_on_the_answer(cx: &mut TestAppContext) {
      // fake.sent() == [Create(NewMonitor { target: Resource, filter, kind: Each, level: Some(Warn), hold_secs: Some(600), .. })];
      // the sheet is gone, the model holds the monitor (MonitorUpserted), the status bar says "Saved the monitor <label>."
  }

  #[gpui_kit::test]
  fn a_problem_is_drawn_under_its_field_and_nothing_is_sent(cx: &mut TestAppContext) {
      open_sheet(cx, draft());
      type_into(cx, form_control_id("label"), "Reviews");
      type_into(cx, form_control_id("hold"), "soon");
      click(cx, MONITOR_SHEET_SAVE_ID);
      assert!(drawn_text(cx).contains(SPAN_PROBLEM) && !drawn_text(cx).contains("soon is"));
      assert!(fake.sent().is_empty());
  }

  #[gpui_kit::test]
  fn a_refusal_stays_in_the_sheet_as_the_daemon_gave_it_and_keeps_what_was_typed(cx: &mut TestAppContext) {
      fake.answer_monitor(Err(FakeMonitors::api_error(400, "invalid_monitor", "warn_at must be below alert_at")));
      // fill a valid form, Save
      assert_eq!(text(cx, MONITOR_SHEET_NOTE_ID).as_deref(), Some("warn_at must be below alert_at"));
      assert!(drawn(cx, MONITOR_SHEET_SAVE_ID));
      assert_eq!(value(cx, form_control_id("label")), "Reviews");
  }

  #[gpui_kit::test]
  fn a_second_save_while_one_is_out_sends_nothing_and_no_answer_reads_the_monitors(cx: &mut TestAppContext) {
      fake.hold_answers();
      // valid form; click Save twice
      assert_eq!(fake.sent().iter().filter(|c| matches!(c, MonitorCall::Create(_))).count(), 1);
      // advance past TIMEOUT, then REREAD_GAP
      assert_eq!(text(cx, MONITOR_SHEET_NOTE_ID).as_deref(), Some(CREATE_SILENT_TEXT));
      let sent = fake.sent();
      assert_eq!(sent.iter().filter(|c| matches!(c, MonitorCall::Create(_))).count(), 1); // never a second Create
      // the watch read once more after the connect's read: one more Monitors and one more OpenAlerts
      assert_eq!(sent.iter().filter(|c| **c == MonitorCall::Monitors).count(), 2);
      assert_eq!(sent.iter().filter(|c| matches!(c, MonitorCall::OpenAlerts { .. })).count(), 2);
  }

  #[gpui_kit::test]
  fn enter_and_an_outside_click_do_not_save_or_close_but_escape_and_cancel_close(cx: &mut TestAppContext) {
      open_sheet(cx, draft());
      press(cx, "enter");
      click_outside(cx);
      assert!(drawn(cx, MONITOR_SHEET_TITLE_ID) && fake.sent().is_empty());
      click(cx, MONITOR_SHEET_CANCEL_ID);
      assert!(!drawn(cx, MONITOR_SHEET_TITLE_ID));
      open_sheet(cx, draft());
      press(cx, "escape");
      assert!(!drawn(cx, MONITOR_SHEET_TITLE_ID));
  }

  #[gpui_kit::test]
  fn edit_on_a_persons_monitor_sends_an_update_with_its_target_and_filter_untouched(cx: &mut TestAppContext) {
      // Edit… IS drawn for a person's monitor (and not for a plugin's):
      assert!(drawn(cx, monitor_edit_id("m2")) && !drawn(cx, monitor_edit_id("github:review-waiting")));
      click(cx, monitor_edit_id("m2"));
      assert_eq!(text(cx, MONITOR_SHEET_TITLE_ID).as_deref(), Some("Edit monitor"));
      // the sheet opens with the monitor's values; Save sends Update { id, new } where new.target and new.filter equal the monitor's
      click(cx, MONITOR_SHEET_SAVE_ID);
      assert!(matches!(fake.sent().last(), Some(MonitorCall::Update { id, new }) if id == "m2" && new.target == m2.target && new.filter == m2.filter));
  }

  #[gpui_kit::test]
  fn a_drop_during_a_save_says_the_silent_sentence_and_asks_for_a_read(cx: &mut TestAppContext) {
      // hold_answers; Save; the connection drops (the outcome is Disconnected): the note is CREATE_SILENT_TEXT, the sheet stays,
      // one Create was sent, and the watch, idle while disconnected, has read nothing more
      let before = fake.sent().len();
      // dispatch ConnectionChanged(Connected) and advance REREAD_GAP: the connect's read (whose MonitorsReadStarted also clears the stale mark)
      let sent = fake.sent();
      assert_eq!(sent.len(), before + 2); // exactly one more Monitors and one more OpenAlerts
      assert_eq!(sent.iter().filter(|c| matches!(c, MonitorCall::Create(_))).count(), 1);
  }
  ```
  and a step (Step 4) in `monitors_log.rs`'s one test: a saved monitor logs its id and kind and never its label, filter or message.
- [ ] **Step 2: Run to fail.**
- [ ] **Step 3: Implement** `InputForm::with_entries` (the existing `new` stays and becomes a wrapper over `with_entries(.., vec![])`, so its callers `action_start` and `record_pane` are untouched; `entries` reads the boxes), `monitor_sheet::open` (a small `MonitorSheet` entity as `ActionForm` is: it owns the `InputForm`, the kind pick, the busy flag and the note; keep `render` in helpers), and the `Edit…` button (Task 7 draws none; this task adds it to the monitor rows' buttons in `alerts.rs`).
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy (N before and after).
- [ ] **Step 5: The full check**, then commit: `feat(app): the monitor sheet, to save a filter as a monitor and to edit one`.

---

### Task 11: "Save this filter as a monitor…" on every table

**Files:**
- Modify: `crates/app/src/views/tool_view.rs` (the button in the toolbar row and what it does; `toolbar()` also draws the row when the button is offered), `crates/app/src/views/filter_bar.rs` is not touched (`ToolTable::filter()` gives the table's filter)
- Create: `crates/app/tests/save_as_monitor.rs`
- Test: `crates/app/tests/save_as_monitor.rs`

**Interfaces:**
- Consumes: Task 9's `draft_from_filter`; Task 10's `monitor_sheet::open`; `ToolTable`'s `view()` (its `ViewInfo`), `fields()`, `plugin()` and `filter()` (the `Map` the table lists under now, `self.model.query().filter`; all `pub(crate)`, so the button's code in `views/tool_view.rs` reads them and the tests go through the window); `PluginsModel::resource(plugin, kind)` for the resource's `label` and `fields`; `plugin_name`.
- Produces: `pub const SAVE_AS_MONITOR_ID: &str = "tool-save-as-monitor";` and the button `Save this filter as a monitor…` in the tool view's toolbar row, after the plugin's own action buttons.
- The rules: `ToolView::toolbar()` returns `None` today when the plugin has no toolbar actions or is not ready, which would hide the button on the GitHub fixture (no actions): the row is drawn when the plugin has toolbar actions OR the button is offered, and the plugin's own buttons keep their not-ready rule (`selection_bar.rs`'s `!drawn(TOOL_ACTIONS_ID)` for a not-ready plugin still holds, since that shell has no monitor commands; the test says so in a comment). The button is drawn on every tool view (a plugin's tool in the bottom pane or the right dock) while the shell has monitor commands and is connected; it is not drawn on a view whose resource the model does not hold. A press opens the sheet with `draft_from_filter(...)` of the filter the table holds at that moment (the preset the view declares, with the chips' changes), so what the person sees filtered is what is saved; a view that is not filtered saves the empty filter. Nothing is sent by the press itself. It never acts on a stale view: it reads the table's filter and the model when pressed.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/save_as_monitor.rs`, a shell with the GitHub plugin from `common::tools`, `github:pulls` shown):
  ```rust
  #[gpui_kit::test]
  fn every_tool_view_offers_save_as_monitor_and_pressing_it_opens_the_sheet(cx: &mut TestAppContext) {
      // for the pulls tool (`github:pulls`) and the issues tool (`github:issues`): the GitHub fixture has no toolbar actions,
      // and the button is still drawn: assert!(drawn(cx, SAVE_AS_MONITOR_ID)); its label is
      // "Save this filter as a monitor…"; press → MONITOR_SHEET_TITLE_ID reads "Save this filter as a monitor";
      // the context lines name the resource and plugin ("On Pull requests, in GitHub.")
  }

  #[gpui_kit::test]
  fn the_saved_filter_is_the_one_the_table_shows_now(cx: &mut TestAppContext) {
      // choose a status chip value in the pulls table, then press; Save sends a Create whose filter equals the table's
      // filter now (the preset with the chip's change), not the view's preset alone
  }

  #[gpui_kit::test]
  fn an_unfiltered_table_saves_the_empty_filter_and_says_no_condition(cx: &mut TestAppContext) {
      // the repositories tool (`github:repos`; its view declares no preset, unlike issues and pulls); press SAVE_AS_MONITOR_ID
      assert!(text(cx, MONITOR_SHEET_CONTEXT_ID).unwrap_or_default().contains(NO_CONDITION_TEXT));
      // Save sends Create with filter {}
  }

  #[gpui_kit::test]
  fn the_button_is_not_drawn_without_commands_or_while_not_connected(cx: &mut TestAppContext) {
      // ShellOptions with no monitor_commands: not drawn; with them but not connected: not drawn; connected: drawn
      assert!(!drawn(cx, SAVE_AS_MONITOR_ID));
  }

  #[gpui_kit::test]
  fn a_table_of_a_plugin_that_is_not_ready_still_offers_it_but_the_daemon_judges(cx: &mut TestAppContext) {
      // a monitor can be saved for a plugin needing sign-in (it reads no data until it syncs); the daemon's answer is shown as given
  }
  ```
- [ ] **Step 2: Run to fail.**
- [ ] **Step 3: Implement** the button in `tool_view.rs`'s toolbar (a helper `save_as_monitor_button`, the press handler `ToolView::save_as_monitor(&mut self, window, cx)` building the draft from the table's state and the model and calling `monitor_sheet::open`).
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy (N before and after).
- [ ] **Step 5: The full check**, then commit: `feat(app): save a table's filter as a monitor`.

---

### Task 12: The guide, and the checks that hold it all

**Files:**
- Modify: `docs/plugins.md` (a part `### Alerts and monitors in the app` in "Monitors and alerts", placed before that section's own `### What is not built`; that item and the guide-wide "not built yet" list's item "In the app, for monitors: …" are both rewritten), `docs/workspaces.md` (one sentence in the "One runtime shown at a time" bullet)
- Create: `crates/app/tests/monitors_guide.rs`
- Test: `crates/app/tests/monitors_guide.rs`, and the existing `crates/app/tests/vocabulary.rs`

**Interfaces:**
- Consumes: everything above; the guide's existing sections (`### Muting`, `### Turning off and deleting`, `### Alerts`).
- Produces: the guide's part and a test that pins it to the app's constants.
- The guide says, in the words of the Texts table (a heading `### Alerts and monitors in the app` after "Turning off and deleting" and before "What is not built"): that the Alerts button on the rail opens the Alerts entry, which lists the daemon's open alerts and monitors as that daemon reports them; that a new alert shows in the status bar as one line and, while the app is open, as a notification of the operating system (at most three at a time and one that counts the rest; none for a muted alert, a recovery, an unmute or a list read again), and that the notification appears only in a built app, never in a run from `cargo`; that a tool's rail button carries a dot in the tone of its worst open alert that is not muted, the worse of it and its plugin's state; that **only the shown runtime's daemon is heard**, so an alert on a Workspace's other runtime notifies nobody until that runtime is shown, is in that runtime's Alerts list when it is, and is told then only if it is new; an alert raised as a person switches runtime is listed, not told; that when the note `Showing the newest 1,000 open alerts.` shows, the Alerts button's count and the rail's dots count only those 1,000; that "Save this filter as a monitor…" on any table saves its current filter as a monitor over that resource (a monitor over a shape is made through the API); that Edit changes a person's monitor's name, kind, thresholds, waits and message and never its target or filter; that a mute is for an hour, a day or until unmuted; that the app reads the monitors from `GET /v1/monitors` and never from the catalog's `monitors` (empty there can mean "unreadable now"); and that a plugin's own monitors can be turned on and off and muted, not edited or deleted. **What stays unbuilt** (both "not built" places, rewritten): monitors and alerts drawn through the generic table (a recorded departure from the design, decision 160), a notification's click opening its alert (GPUI 0.3.14 offers `App::on_system_notification_response` with the notice's `tag`, so a later plan can), the alerts of a runtime that is not shown, history beyond the newest 100 recovered alerts, and a count past 1,000.
- The test (`monitors_guide.rs`): every constant of the Texts table the guide quotes is read from `smithagents_app` (`alerts_vm`, `alert_notice_vm`, `monitor_form_vm`), so a changed sentence fails the guide's test; and the guide's `### Alerts and monitors in the app` part exists, mentions `Save this filter as a monitor…`, `Alerts`, `More alerts`, and the shown runtime, and has none of the phrases `crates/app/tests/vocabulary.rs` forbids; `on_system_notification_response` is found in the "Monitors and alerts" section's rewritten `### What is not built`; neither old sentence remains anywhere in `docs/plugins.md`: `The app's "Alerts" tool and notifications, and drawing monitors and alerts in the app.` and `In the app, for monitors: the "Alerts" tool, a notification when an alert opens`; and `docs/workspaces.md`'s "One runtime shown at a time" bullet holds the one sentence about an alert of a runtime that is not shown.

- [ ] **Step 1: Write the failing test** `monitors_guide.rs` as above (it fails: no `### Alerts and monitors in the app`).
- [ ] **Step 2: Write the guide's part** and the one sentence in `docs/workspaces.md`'s "One runtime shown at a time" bullet.
- [ ] **Step 3: Run** `cargo test -p smithagents-app --test monitors_guide --test vocabulary` and `cargo test -p smithagents-server --test vocabulary` (the guides are read by the app's; the server's reads source only): all pass.
- [ ] **Step 4: Read the whole plan's checks once more** against the constraints: `cargo test -p smithagents-app` (all tests of the crate), clippy with the Global Constraints' lint line (the gate's own, which forces the six lints to warnings and prints `clippy baseline warnings N`; a bare `-D warnings` fails on `main`'s baseline), `cargo fmt --all --check`, and `cargo themegen check`; report `clippy baseline warnings` at this head and the figure on `main` at the start (a branch never raises it).
- [ ] **Step 5: The full check**, then commit: `docs: monitors and alerts in the app`.

---

## After the last task

Not a task: the coordinator's merge. The notifier is the one thing no check can see. **What the owner should look for in their own run of a built app** (a bundle from `bundle-macos.sh`, beside a running app, with the real home never opened by a feature-branch build):

1. Turn on one monitor a plugin ships (or save a table's filter as a monitor over records that match). The status bar shows `Warn: …` or `Alert: …` for a few seconds, and a banner of the operating system appears with the monitor's label in its title and the alert's message under it, from the app's own bundle name. The first post may ask for permission to notify: that prompt is the operating system's, once.
2. Mute that monitor for an hour: a new matching record raises its alert with **no** banner and no status line; the Alerts entry lists it with `Muted until …`; the rail's dot is gone; unmuting says nothing.
3. A burst: a monitor whose filter matches many records, turned on, shows one status line (`<n> new alerts, in Alerts`), at most three banners and one `More alerts`, never one for each record.
4. A tool's rail button carries a dot in the tone of its worst open alert (`warn` amber, `alert` red) while its plugin is ready, and the Alerts button counts the open alerts that are not muted.
5. Run the same app from `cargo run` (no bundle): the status bar and the Alerts entry work and no banner appears (GPUI's own notice that system notifications are disabled goes through `log`, which the app never shows).
6. Turn a monitor off, and delete a person's monitor: their rows go within a couple of seconds and no ghost row is left (a deleted monitor does not come back as an `Off` row).
