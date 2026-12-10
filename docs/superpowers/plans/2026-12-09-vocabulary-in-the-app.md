# Vocabulary Overrides and Links, Plan 2: the App's Side, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-09.** Written against `main` at `31774e9b` and checked by its pre-flights against `37e41bef`, which changed nothing it names (D6 plan 1 merged at `f0ba6dc`, D5 plan 2, A2 plan 3, B3 plans 1 and 2, B4 plan 3; `PROTOCOL` 16). **Built** (all eleven tasks, reviewed whole, its fix wave and merge round approved; the branch took `main` with A3 at `c7f9d0b8`, so it sits on `main`'s `PROTOCOL` 17 with no raise of its own) **and merged into `main` on 2026-12-09.** Built on `feat/vocabulary-in-the-app` from `main` at `37e41bef`. This is the SECOND of two plans for part D6 of the roadmap, the app's side of the plugin design's item 6 ("Vocabulary overrides and links … and the 'open it' host action"). Its contents are plan 1's status note, items 1 to 5: "Open agent" and "Open intent" in a record's detail; an editor of one plugin's overrides on the runtime shown; the link's calls, their fakes and the app's log; the guide's "In the app" part; and how the app learns of a `PUT`, its own and another client's. Both pre-flights are ruled and applied here: the first (`.superpowers/roadmap/drafts/d6p2-preflight.md`: BLOCKS 1, WRONG 1, SMALL 11) in `.superpowers/roadmap/d6p2-rulings-1.md` (decision 249), with the coordinator's three later rulings; the second (`.superpowers/roadmap/drafts/d6p2-preflight2.md`: BLOCKS 0, WRONG 0, SMALL 7) with its seven SMALL as proposed. Tasks 1 to 10 change no daemon, core, client or wire file. Task 11 is the one daemon task, fix-list 53 (carried here by decision 190 (c), kept by decision 249 (a)); it changes no wire type. No migration, no `PROTOCOL` raise, no `CONTRACT_VERSION` change. Neither plan builds: an agent's own list of the records that link to it, links between two plugins' records, or one set of overrides written to every runtime of a Workspace at once (plan 1's Decisions 1 and 14).

**Goal:** A person opens a linked agent's chat or a linked intent from a record's detail, and gives a plugin's fields roles, its `status` values categories and new fields from a tool's view, on the runtime shown; every app connected to that runtime's daemon then shows the new fields.

**Architecture:** The link gains a record's links as a tool command (`ToolCommands::record_links`), and three calls in a trait of their own, `VocabularyCommands`: a plugin's overrides, a save of them (read, compare, then `PUT`) and the daemon's vocabulary (the catalog's `vocabulary`). The model takes a plugin's fields read again (`Action::PluginFieldsRead`) without touching counts, states or data revisions, and an open table takes new fields in place (`ToolTable::take_fields`), keeping its selection, marks, sort and every filter chip whose field is still filterable; when a chip goes, the table lists from its first page, which clears the selection and the marks. The link sends that action on one road only: after every `plugin_updated`, beside the tools, it reads the status of each plugin the events named (`forward`'s plugins reread). That road also carries this app's own saves, since every `PUT` that stores a set publishes `plugin_updated`. The Record panel asks the links of the record it shows once it has rested (`MATCH_REST`), again when the record, its fields or what a link depends on in the model changes (`LinkBasis`), and draws `Open agent` and `Open intent` (`HostAction::OpenAgent`, `HostAction::OpenIntent`) in its row of host actions. The editor is a sheet opened by `Edit fields…` on a tool's view. It is built from a pure view model (`fields_vm.rs`) over the plugin's whole stored set, and it shows one resource's fields and values and every stored entry with `Remove`.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` as pinned; `smithagents-core` (`overrides::{VocabularyOverrides, PluginVocabulary, …}`, `plugin::{RecordLinks, Vocabulary, RoleInfo, FieldInfo, PluginStatus}`) and `smithagents-client` (`plugin_vocabulary`, `set_plugin_vocabulary`, `record_links`, `catalog`, `plugin`) as plan 1 built them; futures, serde_json, tracing. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`: 4.5 "The shared vocabulary" ("Links to the product's own objects", "Workspace overrides", the roles and shapes tables), 4.6's host actions ("A record linked to an agent or intent | Open it", "no approval beyond the click"), 4.10's routes table, 4.11 ("No view is written for a particular plugin"), 7 (item 6), 8 and 9. With it: `docs/superpowers/specs/2026-11-30-workspace-runtimes-design.md` (section 3's table, D18, D25: "a plugin tool's view, its record … begins with a line 'Runtime: build box'"); plan 1, `docs/superpowers/plans/2026-12-06-vocabulary-overrides-and-links.md` (its status note, Decisions 1, 2, 4, 7, 8, 9, 14, 16, 17 and its Texts table; where the code differs, the code holds); `docs/plugins.md`'s "Overrides of the vocabulary" and "Links to agents and intents" (what the daemon does, as built). Read "Decisions made while planning" below before any task.

## Global Constraints

- **Words.** A **Workspace** groups runtimes and is never a "Space"; it never "runs" anywhere and is never "on" a machine. A **runtime** is where a daemon runs and manages its agents. A container or a sandbox is never a runtime. A **tool** is an entry on the rail a plugin declares. A prompt run on records or by an alert is a **prompt-based operation** and appears nowhere here. The older name "singularity" is never used. Comments and guides name no decision, plan, task, branch or review item. `crates/app/tests/vocabulary.rs` (every guide) and `crates/server/tests/vocabulary.rs` run in every gate.
- **Plugins never map onto each other**: each maps onto the host's vocabulary. An override maps one plugin's field onto it; nothing here relates two plugins' records. **No view is written for a particular plugin.** **A plugin is not always a command-line integration**: nothing here asks how a plugin is bound (a command is one binding among several). **workbrokr, pritty and storybrokr stay outside the backend**: their records link like any plugin's, and nothing of their features moves in.
- **One runtime at a time.** The shell is connected to the shown runtime's daemon and to no other. Overrides and links are that daemon's: nothing is copied from one runtime to another, summed or merged. The sheet names its runtime on its first line, `Runtime: <name>` (D25).
- **Sentences.** Every sentence a person reads is the design's, one in the Texts table below, or the daemon's own, shown as it gave it (`command_error_text`, then `shown_text` at `MAX_SHOWN_MESSAGE_CHARS`). A task invents no other.
- **What a plugin, a service or a person typed is drawn through `crate::tools_vm::shown_text`** (one line, hidden characters made spaces, cut): a field's label and key, a value and its label, a resource's label, a plugin's name, an agent's name, an intent's title, a stored entry's members, the daemon's `not_honoured` and `notes` sentences.
- **The app's log holds counts and codes only**: never a record's id or text, a field's value or key, a label a person typed, a plugin's or resource's name, a path or a secret, and never a daemon's message or a request's address (a record's id travels in the links URL). A failure is logged by `LinkError::logged()` (status and code, or a fixed sentence), never by `Display`. `VocabularySaved`, `FieldsDraft` and `PluginVocabulary` are never logged with `{:?}`: their `Debug` prints what a person typed. Task 6 writes `crates/app/tests/fields_and_links_log.rs`, ONE binary with ONE test (the process's `tracing` subscriber is set once, as `monitors_log.rs` explains); Tasks 8 and 9 add steps to that test and its header lists every flow.
- **Tests run no real program, network or app window outside the test harness.** No test runs `claude`, `agy`, `codex`, `gh`, `mise`, `ssh`, `docker` or `agent-browser`, not even `--version`. The daemon a test starts is this build's `smithagentsd`, through `tests/link.rs`' own `config` (every program flag, the stand-in Claude Code, no agy or Codex). Stand-ins start with `#!` and have their guard line in their first five lines; warm only through `smithagents_test_support::warm`. Nothing captures the screen, lists windows, opens a native dialog, posts a notification or launches the desktop app: the app's tests drive the model, the view models and the headless windows `common::ui::open_shell_options` opens. No test opens the real `~/.smithagents`.
- **Kit names in tests** are imported one by one: with `test-support` on, a glob import would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.
- **No `PluginStatus` literal in a test of this plan** (A3 adds a member to it): a test starts from `common::tools::github_status()` or `right_tool_status()` and changes members. Agents come from `common::ui::agent`, intents from `common::intents::intent`, models from `common::intents::model_with`. No test of this plan calls `host_actions` (A3 gives it a fourth argument) or uses `common/steps.rs` (A3 creates it): each new test file keeps its own `frame`, `with_window`, `click`, `press`, `drawn`, `label_of`, `disabled` and `dialog_open`, as `tests/record_pane.rs` keeps its own. A test reads the open tab through `ShellState::model().active_tab()` and the status bar through `ShellState::status_message()`.
- **The repository is public:** made-up values that look made up (`octo/alpha`, `feat/x`, `triaged`, `team`); no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs (`/path/to/...` in docs).
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden.
- **No wire, store or contract change.** No migration; `smithagents_core::PROTOCOL` is not raised; no wire type changes and the generated wire files are not regenerated; `CONTRACT_VERSION` stays. A task of 1 to 10 that finds it needs one stops and reports BLOCKED.
- **The lints.** The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) are kept as warnings and counted (`clippy baseline warnings N`, 2936 on `main` `31774e9b`); this plan never raises N. **Each builder records the count before its first edit** and gives it before and after in its report, counting unique `file:line` warnings as the gate does. Code outside tests has no `.unwrap()` or `.expect()`; a helper in a `tests/` file never calls them (it returns a `Result`, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module); every public function returning a `Result` has `# Errors`; no new function is over about 100 lines (render and build functions are where this bites: split them as `record_pane/actions.rs` does).
- **Test first.** Each step "Write the failing tests" is followed by a run that **shows each new test red on its subject** (a compile error names the missing item; an assertion fails on the value under test), before any code of the task.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, run in the foreground with the longest timeout available, judged by `cargo test exit 0` and the three other exits it prints (clippy, fmt, themegen), never by adding up pass counts. `GATE BUSY` (exit 75): run the very same command again. Three unclean runs in a row: stop and report BLOCKED. No test `smithagentsd` may be left running. (Decision 136: where the coordinator's dispatch says the builder does not run the full check, the builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates it touched, and the coordinator runs the gate on the commit.)
- **One commit per task**, message in the style of `git log` (`feat(app): …`), ending with the co-author trailer your session gives. Never push, never open a pull request, never run `gh`, never merge, never force, never amend, never `git reset --hard`, never a bare `git stash`.

## Review Focus

1. **A Save over a set the sheet did not read, or one the daemon can no longer take.** A `PUT` replaces the plugin's whole set and refuses it all at the first entry that does not fit. `GET` answers stored entries the daemon no longer applies (a resource the plugin dropped, a role the plugin now gives itself), and an unreadable row answers an empty set and a sentence. So the sheet edits the whole stored set. It shows every entry with `Remove` beside the `not_honoured` sentences, keeps untouched entries as read, and says `Save` replaces the set. At `Save` the link reads the set again: when it is neither what the sheet read nor what it would send (another app saved meanwhile), it sends nothing and the sheet says so. Pinned in Task 3 (`a_save_over_a_set_changed_meanwhile_sends_nothing`, `a_save_is_sent_only_over_the_set_read_or_the_set_wanted`), Task 7 (`every_stored_entry_is_listed_and_removable_whatever_its_resource`, `what_save_sends_keeps_the_entries_it_did_not_touch`, `an_empty_resource_entry_read_is_no_change`) and Task 8 (`a_set_changed_meanwhile_is_said_and_save_stays_off`).
2. **`vocabulary_not_rebuilt` is a save.** The daemon stored and applied the set; it could not rebuild every value. The sheet closes as for a save, the status bar says the daemon's sentence, and the fields arrive through the `plugin_updated` the daemon published before it answered. Every outcome is said: only a refusal or silence keeps what was typed, and a silent save may be sent again (a whole-set replace stores the same twice). Pinned in Task 3 (`the_daemon_s_answer_to_a_save_is_its_outcome`, the link's own mapping), Task 4 (`a_save_of_this_app_brings_its_fields_through_the_plugin_event`) and Task 8 (`a_save_the_daemon_could_not_fully_rebuild_closes_and_says_so`, `a_refusal_and_silence_keep_the_sheet_and_what_was_typed`).
3. **Fields that change under the person's eyes.**
   - Any app's `PUT` (this one's too) reaches this app through `plugin_updated`, after which the link reads that plugin's status.
   - The model takes only each resource's `fields`: a read begun before a later event must not undo its counts or state.
   - An open table takes the new fields in place. It keeps its selection, marks, sort and every filter chip whose field is still filterable, and drops only a chip whose field is gone or no longer filterable; then it lists from its first page, which clears the selection and the marks.
   - An unchanged read reads no page and wakes no view.
   - A slow status read must not cost the tools' read or the other plugins'.

   Pinned in Task 1 (`a_fields_read_takes_the_fields_and_nothing_else`, `an_unchanged_fields_read_changes_nothing`), Task 2 (`a_fields_read_keeps_the_view_and_reads_only_when_the_fields_differ`, `a_role_given_keeps_the_chips_the_selection_and_the_marks`, `a_chip_on_a_field_no_longer_filterable_goes`) and Task 4 (`each_plugin_an_event_names_is_read_again_with_the_tools`, `a_slow_status_read_loses_neither_the_tools_nor_the_others`, `another_client_s_vocabulary_change_brings_the_plugin_s_fields_again`, `a_save_of_this_app_brings_its_fields_through_the_plugin_event`). The real-daemon tests use the built-in `feedback`, which has no resource. They pin the status road (an event, then the plugin's status read and handed to the model), accepted as that road's pin; changed fields are pinned by the model's and the table's tests of Tasks 1 and 2.
4. **Links asked too often, too late or for the wrong record.** A record's links read git remotes, and agents change state at every turn. Rows the keys pass over ask nothing. A state change of an agent asks nothing; a new open agent, a closed one or a new intent asks again after the rest. A closed agent's button goes at once, before any answer. An answer is drawn only for the record and the copy it was asked for. A failed ask draws nothing and is asked again when the connection returns. Pinned in Task 5 (`an_agent_s_state_is_not_part_of_the_basis`) and Task 6 (`a_record_shown_asks_its_links_once_and_draws_both_buttons`, `an_agent_s_turn_asks_nothing_and_a_new_agent_asks_again`, `a_closed_agent_s_button_goes_at_once`, `an_answer_for_another_record_is_never_drawn`).
5. **What a record or a person typed, in the log.** The links URL holds the record's id, a refusal's sentence can quote a value, and the sheet holds labels, keys and values a person typed. Every new log line holds counts and codes only. Pinned in Task 6, Task 8 and Task 9 (the steps of `the_log_holds_counts_and_codes_and_nothing_a_record_or_a_person_wrote`).

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **Where the editor opens first: `Edit fields…` in a tool view's heading (the status note's open choice).** A ghost button beside the view's title (before `Close` in the bottom pane), offered while the shell is connected, has vocabulary commands and holds the view's resource, opens the sheet `Fields of <resource label>` for that resource. The design puts the overrides in "the Workspace's settings". Under B3 they are each daemon's (plan 1's Decision 1), and D25 lists both a tool's view and Settings' sections as panes of one runtime. The tool view changes less of what a person sees: one button in each tool's heading. Settings would gain a seventh section; `SettingsSection::ALL` and every test that counts sections or scrolls to the lower groups (which already need about 2600 of height) would change with it. The button is not in the toolbar row (`TOOL_ACTIONS_ID`): tests pin that row's absence when a plugin offers nothing. *Cost if wrong:* a resource that is not a tool view's own (one no tool shows, or one a view shows as its children) cannot be given a field, role or category from the app (its stored entries are still listed and removable in any of the plugin's tools' sheets; the guide says so). A Settings entry can open the same sheet later.
2. **What the sheet edits: the plugin's whole stored set, and what it needs of each read.**
   - It reads the set when it opens (`plugin_vocabulary`) and keeps two copies: `read`, as the daemon served it, and `draft`.
   - It lists **every** entry of the draft, any resource, one line each with `Remove`, and the daemon's `not_honoured` and `notes` sentences. `Save` sends the draft whole (`FieldsDraft::to_send`, empty resource entries dropped), so untouched entries go back as read and an entry the daemon no longer takes can be removed. The daemon's sentences cannot be matched to entries reliably, so the person matches them by the resource and key they name; the entries' lines name resources and fields by kind and key, as the sentences do.
   - A line above the buttons says that `Save` replaces the set. That also covers an unreadable stored row, which the daemon serves as an empty set with a sentence.
   - **The catalog (decision 249 (b)).** `PluginManager::catalog` joins `status::status` of every enabled plugin. A status never fails (a count it cannot read is 0), so no plugin can make the catalog fail. One plugin's command check can stall it, though: `settle_state` joins or runs the check of a plugin with no resources when its cached answer is older than `COMMAND_CHECK_TTL` (60 s), each `--version` bounded at 10 s. So **removing needs only the overrides read**. As soon as it answers, the entries list, `Remove`, the daemon's sentences and `Save` are drawn. The fields' and values' rows are drawn too, their roles and categories as text. While the catalog is still being read, the line `Reading the roles and categories…` stands where the menus and the `Add a field` form will be. Those come once the catalog answers, since the role and category words are the catalog's.
   - **A read that fails (S6 as amended by the coordinator).**
     - Only the overrides read failing (an error, or no answer within the command timeout) draws no editor and no `Save`; the state line says its sentence (`command_error_text`).
     - When the catalog read fails, or stalls past the same bound, a removal survives. The sheet keeps the list with `Remove` and `Save`, and the given roles and categories as text. It offers no role, category or `Add a field`. Its state line says the catalog's failure in `command_error_text`'s words.
     - The values read may fail alone (`VALUES_UNREAD_TEXT`).
   - *Cost if wrong:* a person removes a not-applied entry by reading a sentence, not by a mark on the entry; a catalog that answers after a stall of seconds delays only the menus; an entry that gave the very role the plugin now gives its field is read as applied, because the status cannot tell the two apart, so such a field shows `Given` for the plugin's own role while the entry stays, offers `Give a role` after `Remove`, and does not hold the role among those other fields may be given.
3. **How the app learns of a `PUT` (status note item 5): one road, the event (decision 249, S7).**
   - The daemon publishes `plugin_updated` before it answers every `PUT` that stores a set: saved, and `vocabulary_not_rebuilt` (`set_vocabulary` calls `publish_status` before its `done.failed` return). After Task 11 a refused mark stores and publishes nothing, so there is nothing to read.
   - `forward` already wakes the single-flight plugins reread on that event. It now also keeps the ids the events named, and the reread reads each one's status (`GET /v1/plugins/{id}`) at once with the tools (`tools::reread`).
   - So the status is read after this app's own `PUT` as after another client's, and every fields read goes through that one single-flight task: two reads of one status can never land out of order. The save command reads no status of its own.
   - Each read is bounded on its own, so a slow status never drops the tools; a status that got no answer is read again at the next limits tick (every 15 s), or with the next event's, whichever is first.
   - The model takes **only each resource's `fields`**, matched by kind (`PluginsModel::take_fields`). No count, state or sync time comes from the read, which may have begun before a later event, and no data revision moves.
   - No daemon change and no new event: an event would change a wire type and raise `PROTOCOL`. *Cost:* one more `GET /v1/plugins/{id}` per plugin a burst of events names, coalesced by the existing single-flight task. The route counts each resource's items and answers a command check from its cache (`COMMAND_CHECK_TTL`), work the daemon's own publish already does once.
4. **The calls: `record_links` in `ToolCommands`, the other three in `VocabularyCommands` (decision 249 (c), D5 plan 2's Decision 4).**
   - `record_links` is a record detail's read, of the family of `repo_match`, and joins `ToolCommands` ("the commands a tool's view and a record's detail send"). `FakeTools` records it in `link_calls`, never in `calls`, which existing tests read by position and by `last()`.
   - `plugin_vocabulary`, `save_plugin_vocabulary` and `host_vocabulary` are a plugin's configuration and the daemon's words, not a tool's command. They go into a trait of their own, `VocabularyCommands` (`crates/app/src/link/vocabulary.rs`). It is injected through `ShellOptions::vocabulary_commands`, and `ConnectionState::vocabulary_commands` falls back to the link, as `MonitorCommands` and `SecretCommands` are. Its fake is `FakeVocabulary` (`crates/app/tests/common/vocabulary.rs`).
   - Every hunk of that plumbing sits beside one A3 adds for `host_commands`: see "Files shared with other branches". The sheet's tests pass two fakes, `tool_commands` (for `plugin_values`) and `vocabulary_commands`.
   - **`host_vocabulary` is a fourth call, accepted (decision 249 (b)):** the roles each field type may take and the categories are the daemon's (the design: "the list of roles, shapes and categories is the host's"). The catalog serves its own build's words, a remote runtime's daemon may be another build, and the app does not depend on `smithagents-plugin-protocol`. It is read at each opening of the sheet; openings are rare.
5. **The values a category is given to are those the field lists and those its stored records hold.** The guide's own example is "a status the plugin never listed". So the sheet also reads the `status` field's values (`plugin_values`, the filter menu's read, at most 200) and offers `Give a category` for each value without one. A value that no stored record holds yet cannot be given a category in the app. A field given `status` in the sheet shows its values after a save, once it is filterable. Categories only count on the `status` field, so the sheet offers none for another field: a stored value entry of another field is listed and removable. *Cost if wrong:* a typed value box, later.
6. **Links: `HostAction::OpenAgent` and `HostAction::OpenIntent` (the status note's names), made by `link_actions`, never by `host_actions`.** `host_actions` reads only the record, and A3 gives it a fourth argument. `link_actions` reads the daemon's answer and the model.
   - **Asking.** The Record panel asks once the record has rested `MATCH_REST`, as the match does. It asks again when the record as drawn (its key and item), its resource's fields, or the `LinkBasis` changes. The basis is each open agent's id, repository, branch and folder, and each intent's id.
   - **A narrowing of the status note, said (S11).** The note names `agent_created`, `agent_updated` and the intent events. This plan asks again only when the basis moves, so an `agent_updated` that changes only an agent's state, name or messages asks nothing, and neither does an `intent_updated`. A link reads only an agent's openness, repository, branch and folder, and an intent's origin is set when it is made and never changes. So none of those events can change a link, and each would read git remotes for nothing.
   - **Never another runtime's agent.** A daemon links only its own agents and intents. A switch of runtime replaces the shell and its Record panel (`AppRoot::show_runtime` → `replace_shell`), so an answer is never drawn over another runtime's model.
   - **Drawing.** Only agents and intents the model holds are offered, filtered at each frame, so a closed agent's button goes at once. One linked agent or intent is a button that opens it; several are the same button opening a menu of their names or titles, in the daemon's order (newest first).
   - **Pressing.** `Open agent` dispatches `Action::OpenTab` (the agent's chat); `Open intent` calls `ChromeState::open_intent` (the intent's view). Neither asks first (design 4.6: "no approval beyond the click"). Their buttons follow the host actions already in the row.
   - "Start an agent from this branch…" makes an agent on a new branch cut from the record's, which never links to that record: no test expects it.
   - *Cost if wrong:* the menu is one more control; a later plan can show the newest only.
7. **What new fields do to an open table: taken in place (decision 249 (d)).** On `main` an open view is rebuilt only when its tool's view, placement or listing changes, never on a `plugin_updated`. This plan keeps that. `prune_views` no longer compares fields (`ToolTable::built_for` reads the plugin and the view only), and the view gives its table the new fields (`ToolTable::take_fields`, called from `ToolView::follow_state`) when they differ from the ones it holds.
   - The columns are made again from the view's own (the same count, so the widths stay).
   - The selection, the marks and the sort stay, and every filter chip whose field is still filterable stays. The rows and the expanded rows are read again.
   - A chip whose field is no longer filterable (an added field removed, a role that made it filterable taken away) goes. The table then lists from its first page under what is left, as a person's own change of the chips does, which clears the selection and the marks.
   - Fields that do not differ read no page and wake no view.
   - The record shown in the Record panel stays, its detail drawn by the new fields.

   Task 2 builds this, and the coordinator accepted its place after Task 1: nothing sends `PluginFieldsRead` before Task 4, so no commit ships a rebuild on new fields, and Task 2's `tools_pane.rs` test is written once, for this behaviour. *Cost if wrong:* none found; a rebuild would drop what a person filtered whenever any app saves overrides.
8. **A save's outcomes.**
   - `Saved`: the sheet closes and the status bar says `Saved the fields of <resource>.`
   - `NotRebuilt`: stored and applied. The sheet closes and the status bar's error line says that and the daemon's sentence (Review Focus 2).
   - `Changed`: nothing was sent. The sheet stays, says so, and keeps `Save` off.
   - A refusal (`invalid_vocabulary`, `internal`, `plugin_not_found`): the sheet stays with the daemon's sentence and what was typed.
   - No answer or a dropped connection: the sheet stays and says to save again or look. A whole-set replace stores the same twice, unlike a monitor's create.
   - While a save is out, nothing closes the sheet and nothing is sent again.
   - In every outcome that stored a set, the fields come by the event (Decision 3).
9. **The sheet's fields are those of the model when its overrides read answers**, kept for its life. A fields read that arrives while it is open does not move its rows; a save over a set changed meanwhile is caught by the save's compare (Task 3's `changed_meanwhile`). *Cost if wrong:* the sheet shows a resource's fields as they were when it opened.
10. **Where this plan meets A3 (`feat/hosts-through-plugins`, plan `docs/superpowers/plans/2026-12-09-hosts-in-the-app.md`, Tasks 8a to 11a; not on `main`).** Every file and hunk is listed in "Files shared with other branches", below. Neither side changes the other's lines; whichever merges second keeps both sides of each. **The merge also gives A3's hand-written `Debug` of `HostAction` an arm for each of this plan's two variants** (`OpenAgent { agents }` and `OpenIntent { intents }` print their counts only).
11. **Where this plan meets Docker Sandboxes (`feat/docker-sandboxes`, daemon only).** It changes no file this plan changes: not `crates/server/src/plugins/manager/vocabulary.rs`, not `crates/server/tests/plugin_manager.rs`, not `docs/plugins.md` (checked against the branch at planning). Nothing to keep.
12. **Numbers.** No migration. `PROTOCOL` not raised (16 on `main`; A3 holds 17 on its branch). No wire type changes (Task 11 changes which existing answer one rare failure gets, Decision 13). `MATCH_REST` (250 ms) is the links' rest too. The sheet is 560 px wide, and the sheet is at most the window's height less 94 px (`FIELDS_SHEET_CHROME`: what the dialog keeps around it), its body shrinks and scrolls within that, and the state line and the note are each bounded to a share of the window's height (twelve in a hundred, from 48 to 120 px) and scroll, with a `…` mark inside the box when the sentence goes on, so Save and Cancel are inside the dialog down to the 400 px window; its tests that press the lower rows use 1200x1600 windows.
13. **Fix-list 53 is Task 11, the one daemon task (decision 190 (c), kept by decision 249 (a)).** The fix:
    - A `PUT` records each unfinished mark it needs **before** it stores the overrides row.
    - A refused mark then stores nothing, swaps nothing, publishes nothing and answers the store's error: 500 `internal`, where it answered 500 `vocabulary_not_rebuilt` with the row stored. It writes no log line of its own: the route already logs the store's error.
    - A mark written and then a refused row leaves each marked resource's stored schema as the unfinished mark, which no set equals, and the effective manifest not swapped. The next `PUT`, or the start's overlay road, rebuilds under the row that is stored (pinned by S1's test).
    - `vocabulary_not_rebuilt` keeps meaning "saved and applied" on every road; the app reads it so (Task 3's `saved_from`) whatever the daemon's build.
    - No wire type, no `PROTOCOL` raise (the error code is an existing one), no migration. It changes `crates/server` only, and no app task depends on it.

## Files shared with other branches

**A3 (`feat/hosts-through-plugins`, its plan 4a's Tasks 8a to 11a), not on `main`.** Each is a keep-both merge: whichever merges second keeps both sides, as B4 plan 3's `program_commands` was kept beside `monitor_commands`.

- `crates/app/src/shell.rs` (Task 3), six hunks, each beside A3's `host_commands`:
  - `VocabularyCommands` in the `use crate::link::{…}` list (A3 adds `HostCommands` to the same list, and rustfmt rewraps it: the merge keeps both names, sorted as rustfmt sorts them);
  - the `ShellOptions` member `vocabulary_commands`, after `monitor_commands`;
  - its name in `Shell::new`'s destructuring of `ShellOptions`, which has no `..`;
  - the compat clone, `vocabulary_compat`, beside `monitor_compat`;
  - the connection's `set_vocabulary_commands` call;
  - the compat's `set_vocabulary_commands` call.
- `crates/app/src/shell_state/domains.rs`:
  - Task 3, five hunks: `VocabularyCommands` in the `use crate::link::{…}` list (beside A3's `HostCommands`; the merge keeps both names, sorted as rustfmt sorts them), and in `ConnectionState` the field, its `None` in `new`, the getter `vocabulary_commands` (falling back to the link), the setter `set_vocabulary_commands`;
  - Task 1: the dispatcher's arm for `Action::PluginFieldsRead` and `PluginsState::apply_action`'s arm. A3 adds `HostsState`, `HostsEvent`, `ShellServices::hosts` and its own arms. `PluginFieldsRead` asks for no hosts read.
- `crates/app/src/shell_state/facade.rs` (Task 3), five hunks: `VocabularyCommands` in the `use crate::link::{…}` list (beside A3's `HostCommands`; the merge keeps both names, sorted as rustfmt sorts them), the field, its `None`, the compat getter and setter, beside A3's `host_commands` pair.
- `crates/app/src/link.rs`:
  - Task 3: `mod vocabulary;` and `pub use vocabulary::{VocabularyCommands, VocabularySaved};`, beside A3's `mod hosts;` and `pub use hosts::HostCommands;`;
  - Task 4: `forward` and `connect_and_forward`, which A3 does not change.
- `crates/app/src/model.rs` (Task 1): `Action::PluginFieldsRead` and its arm in `ShellModel::apply`, beside A3's `Action::RepoHostsLoaded` and `RepoHostsUnknown`.
- `crates/app/src/record_actions_vm.rs` (Task 5): A3 adds `HostAction::Clone`, a hand-written `Debug` (which gains this plan's two arms at the merge, Decision 10) and a fourth argument to `host_actions`; this plan adds `OpenAgent` and `OpenIntent`, their arms in `host_action_id`, and new items after it.
- `crates/app/src/views/record_pane/actions.rs` (Tasks 5 and 6): both add arms to `offered_start`'s `find_map` and to `actions_row`'s `filter_map`; A3 adds `Command::Clone`; this plan draws the link buttons after the host actions'.
- `crates/app/src/views/record_pane.rs` (Task 6): A3 adds `mod clone;`, a subscription to `services.hosts` and a line of the module doc; this plan adds `mod links;`, the `links` field, the `observe_in` of `services.agents` and of `services.intents`, and a paragraph of the module doc.
- `crates/app/src/lib.rs` (Task 7) and `crates/app/src/views/mod.rs` (Task 8): one `pub mod` line each side, in name order.
- `crates/app/tests/common/mod.rs` (Task 3): `pub mod vocabulary;`, in name order beside A3's `pub mod hosts;` and `pub mod steps;`.
- `crates/app/tests/common/tools.rs` (Task 3): A3 makes `field`, `role`, `resource`, `view` and `tool` public and adds `git_hosts` to each status; this plan adds `record_links` to `FakeTools`; neither touches the other's lines.
- `docs/plugins.md` (Tasks 10 and 11): A3's guides are its plan 4b's; this plan's sections are under "Typed fields, roles and shapes" and in "In the app" and "Not built yet".
- A3's `crates/server/tests/no_provider_names.rs` lists files by name; none of this plan's is listed or needs to be.

**Docker Sandboxes (`feat/docker-sandboxes`):** no file of this plan (Decision 11).

## Texts

Every sentence a person reads that this plan adds, and every new log line. `{resource}` is the resource's label, `{plugin}` the plugin's name (`plugin_name`), `{kind}`, `{key}`, `{field}`, `{value}`, `{label}`, `{type}`, `{role}` and `{category}` the entries' and fields' own words; each through `shown_text` at `MAX_SHOWN_LABEL_CHARS`.

| Where | Text |
| --- | --- |
| Record panel's buttons (Task 6) | `Open agent` · `Open intent` |
| Their menu's entries | an agent's `name`; an intent's `content.title`, or its `slug` when nothing of the title is left |
| A tool view's heading (Task 8) | `Edit fields…` |
| The sheet's title | `Fields of {resource}` |
| Its first line | `Runtime: {name}` (`shown_runtime_line` of the shown runtime's `runtime_shown_name`, else `THIS_COMPUTER`), as Settings' Sign-ins section says it |
| Its second line | `What you change here is kept by this runtime's daemon for {plugin}. Another runtime keeps its own.` |
| While it reads | `Reading the fields…` |
| While the roles and categories are read, the overrides answered | `Reading the roles and categories…` |
| A read that failed | the daemon's sentence or the link's (`command_error_text`); a read past its bound: `DAEMON_SILENT_TEXT` (`The daemon did not answer`) |
| Fields caption | `Fields` |
| A field's row | `{label}` over `{key} · {type}`, then its role: `{role}`; a field that has none: the menu button `Give a role` (entries: each fitting role word, in the daemon's order); none fits: `No role` |
| An added field's row (Task 9) | its role cell as above, and the mark `Added` |
| Values caption | `Values of {label}` (the `status` field's label) |
| A value's row | `{label}` (a value the field does not list: the value itself), then `{category}`, or the menu button `Give a category` (entries: the daemon's categories) |
| The values could not be read | `The values in the stored records could not be read.` |
| Entries caption | `Overrides on this runtime`; none: `None yet.` |
| An entry | `Field {key} of {kind}: {label}, {type}` and, with a role, `, role {role}` · `Role of {key} in {kind}: {role}` · `Value {value} of {field} in {kind}: {category}` and, with a label, `, label {label}` · any other field entry: `Field {key} of {kind}` |
| An entry's button | `Remove` |
| The daemon's sentences | caption `Not applied now` over `not_honoured`; caption `Applied in part` over `notes` |
| Above the buttons | `Save replaces every override this runtime's daemon keeps for {plugin} with the list above.` |
| Buttons | `Cancel` · `Save` |
| Saved | status bar, info: `Saved the fields of {resource}.` |
| Saved, not every value rebuilt | status bar, error: `Saved the fields of {resource}. {sentence}`, `{sentence}` the daemon's with its first letter in upper case |
| Changed meanwhile | `The overrides on this runtime changed since this sheet opened. Close it and open Edit fields… again to see them.` |
| No answer | `The daemon did not answer in time. Save again, or close this and open Edit fields… again to see what it kept.` |
| Not connected | `NOT_CONNECTED_TEXT` (`Not connected to the daemon`) |
| Add a field (Task 9) | caption `Add a field`; boxes `Key`, `Label`, `Type` (`text`, `number`, `bool`, `datetime`, `enum`, `tags`, `link`), `Role` (optional: the daemon's role words); button `Add field` |
| Its problems | `Use lower-case letters, digits and _, starting with a letter: at most 64.` · `Every record has this field already.` · `The resource has a field with this key.` · `At most 128 characters.` · `A field of this type cannot have this role.` · `Another field has this role.` (a missing required box: `form_vm`'s existing sentence; the draft's own check of the same, for a label or a type it was not given: `Label is required.` · `Type is required.`) |
| Log, `debug` (Task 6) | `asking what a record links to` · `a record's links read` (fields `agents`, `intents`: counts) · `the daemon refused a record's links` (`status`, `code`) · `cannot read a record's links` · `the daemon did not answer a record's links in time` · `the record shown changed; its links are dropped` · `the pane no longer shows the record; its links are not asked` · `the connection dropped; a record's links being asked are marked unanswered` · `the connection is back; a record's unanswered links are dropped` · `opening a linked agent` · `opening a linked intent` · `the linked agent is no longer in the model; nothing opened` · `the linked intent is no longer in the model; nothing opened` |
| Log (Task 8) | `debug` `the fields button was pressed after it was no longer offered` · `debug` `a plugin's fields sheet opens` · `warn` `cannot read a plugin's overrides: {logged}` · `warn` `cannot read the daemon's roles and categories: {logged}` · `debug` `cannot read a field's values for the fields sheet: {logged}` · `debug` `a plugin's overrides are sent` (field `entries`: a count) · `debug` `a plugin's overrides were saved` · `warn` `a plugin's overrides were saved but not every value was rebuilt` · `debug` `a plugin's overrides changed since the sheet read them; nothing sent` · `warn` `a plugin's overrides were refused` (`status`, `code`) · `warn` `the daemon did not answer a save of a plugin's overrides in time` |
| A sentence that goes on past its box | the mark `…`, the box's last line (the state line and the note) |
| Log, `debug` (Task 9, the add form) | `a field is added in the fields sheet` · `a field typed into the fields sheet was refused` (field `problems`: a count) |
| Log, `debug` (Task 2, the table) | `the table took its resource's new fields` · `the table's filter lost a field that is no longer filterable` (field `dropped`: a count) |
| Log, `debug` (Task 4, the link) | `cannot read a plugin's status after a plugin event: {logged}` (`{logged}` is `logged_client_error`'s line, or `no answer in {limit:?}`) · `cannot read the plugins after a plugin event: {logged}` |
| Log (Task 11, the daemon) | none of its own: a refused mark is logged by the route as the store's error (`api/error.rs`), as every refusing store is |

## Files

| File | What |
| --- | --- |
| `crates/app/src/model.rs`, `crates/app/src/plugins_model.rs`, `crates/app/src/shell_state/domains.rs` | `Action::PluginFieldsRead`, `PluginsModel::take_fields`, the dispatcher's arm (Task 1); `ConnectionState`'s vocabulary commands (Task 3) |
| `crates/app/src/views/tool_table.rs`, `crates/app/src/views/tool_view.rs` | `ToolTable::take_fields`, `built_for` without fields, `ToolView::follow_state` (Task 2); `Edit fields…` (Task 8) |
| `crates/app/src/link/tools.rs` | `ToolCommands::record_links` (Task 3); `Reread`, `reread_reads`, `reread` (Task 4) |
| `crates/app/src/link/vocabulary.rs` (new), `crates/app/src/link.rs`, `crates/app/src/shell.rs`, `crates/app/src/shell_state/facade.rs` | `VocabularyCommands`, `VocabularySaved`, `changed_meanwhile`, `saved_from`, the injection (Task 3); `forward`'s named plugins (Task 4) |
| `crates/app/src/record_actions_vm.rs` | `HostAction::{OpenAgent, OpenIntent}`, `link_actions`, `LinkBasis`, `link_basis`, the labels and ids (Task 5) |
| `crates/app/src/views/record_pane.rs`, `record_pane/links.rs` (new), `record_pane/actions.rs` | the ask, the buttons, the menus (Task 6) |
| `crates/app/src/fields_vm.rs` (new), `crates/app/src/lib.rs` | the sheet's model (Task 7); adding a field (Task 9) |
| `crates/app/src/views/fields_sheet.rs` (new), `crates/app/src/views/mod.rs` | the sheet (Task 8); its form (Task 9) |
| `docs/plugins.md`, `docs/workspaces.md` | the guide (Task 10; Task 11's sentence) |
| `crates/server/src/plugins/manager/vocabulary.rs` | the mark before the row (Task 11) |
| tests | `crates/app/tests/plugins_model.rs` (Task 1); `tool_table.rs`, `tools_pane.rs` (Task 2); `common/tools.rs`, `common/vocabulary.rs` (new), `common/mod.rs`, `link.rs`, `vocabulary_commands.rs` (new) (Task 3); `link.rs` and `link.rs`' and `link/tools.rs`' unit tests (Task 4); `record_actions_vm.rs` (Task 5); `record_links.rs`, `fields_and_links_log.rs` (new, Task 6); `fields_vm.rs` (new, Tasks 7, 9); `fields_sheet.rs` (new, Tasks 8, 9); `crates/server/tests/plugin_manager.rs` (Task 11) |

---

### Task 1: The model takes a plugin's fields read again

**Files:**
- Modify: `crates/app/src/model.rs` (`Action::PluginFieldsRead` after `Action::ToolsLoaded`, and its arm in `ShellModel::apply`), `crates/app/src/plugins_model.rs` (`take_fields`), `crates/app/src/shell_state/domains.rs` (`PluginsState::apply_action`'s arm; `ShellDispatcher::dispatch_all` routes the action to `services.plugins` with `PluginsLoaded`)
- Test: `crates/app/tests/plugins_model.rs`. Nothing sends the action yet (Task 4 does), and a view's reaction to it is Task 2's: this task holds no view test.

**Interfaces:**
- Consumes: `PluginStatus`, `ResourceStatus::fields`.
- Produces:
  ```rust
  // crates/app/src/model.rs, in `Action`
  /// Plugins' statuses as the link reads them again after `plugin_updated`
  /// events (each plugin the events named; this app's own saves come so too).
  /// Only each resource's `fields` are taken (`PluginsModel::take_fields`).
  PluginFieldsRead(Vec<PluginStatus>),
  // crates/app/src/plugins_model.rs
  impl PluginsModel {
      /// Takes each resource's `fields` from `statuses` in place of those held,
      /// matched by plugin id and resource kind; a plugin or a resource not held
      /// is skipped. Nothing else is taken: not a count, a state, a sync time, a
      /// shape, a tool or an action (a read may have begun before a later event),
      /// and no data revision moves. Returns whether any held field list changed.
      pub(crate) fn take_fields(&mut self, statuses: Vec<PluginStatus>) -> bool;
  }
  ```

- [ ] **Step 1: Record the clippy count of `smithagents-app`** (unique `file:line` warnings of the six lints).
- [ ] **Step 2: Write the failing tests.** In `crates/app/tests/plugins_model.rs` (a `ShellModel` that applied `PluginsLoaded` of `github_status()`):

```rust
#[test]
fn a_fields_read_takes_the_fields_and_nothing_else() {
    let mut m = loaded(); // the file's way to apply PluginsLoaded { github_status(), github_tools() }
    let revision = m.plugins().data_revision("github", "issue");
    let mut read = github_status();
    let issue = read.resources.iter_mut().find(|r| r.kind == "issue").unwrap();
    issue.fields.iter_mut().find(|f| f.key == "author").unwrap().role = Some("assignee".into());
    issue.item_count = 99;
    issue.syncing = true;
    read.state = PluginState::Disabled;
    m.apply(Action::PluginFieldsRead(vec![read.clone()]));
    let held = m.plugins().resource("github", "issue").unwrap();
    assert_eq!(held.fields, read.resources[2].fields);
    assert_eq!((held.item_count, held.syncing), (12, false));
    assert_eq!(m.plugins().plugin("github").unwrap().state, PluginState::Ready);
    assert_eq!(m.plugins().data_revision("github", "issue"), revision);
}

#[test]
fn an_unchanged_fields_read_changes_nothing() {
    let mut m = loaded();
    let before = m.revision();
    m.apply(Action::PluginFieldsRead(vec![github_status()]));
    assert_eq!(m.revision(), before, "nothing the shell draws changed");
    let mut other = github_status();
    other.id = "elsewhere".into();
    m.apply(Action::PluginFieldsRead(vec![other]));
    assert_eq!(m.revision(), before, "a plugin not held is skipped");
}
```

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test plugins_model`: FAIL to compile (`Action::PluginFieldsRead`).
- [ ] **Step 4: Implement** the variant, `take_fields`, the three arms (`ShellModel::apply`, `PluginsState::apply_action`, the dispatcher's plugins list).
- [ ] **Step 5: Run** the two tests and `cargo test -p smithagents-app --test link --test model`: pass. fmt, clippy (count before and after).
- [ ] **Step 6: The full check**, then commit: `feat(app): the model takes a plugin's fields read again, and nothing else`.

---

### Task 2: An open table takes new fields in place

**Files:**
- Modify: `crates/app/src/views/tool_table.rs`:
  - `built_for` compares the plugin and the view only;
  - `new_fields` and `take_fields`;
  - the struct's doc: "a view that changes gets a new table" becomes "a view that changes gets a new table; new fields are taken in place".
- Modify: `crates/app/src/views/tool_view.rs`:
  - `shows` without fields: `prune_views` and its callers stop passing the model to it;
  - `follow_state` takes new fields before it looks at the revisions;
  - the module doc: a tool whose view changed gets a new view, and new fields of its resources are taken in place.
- Test: `crates/app/tests/tool_table.rs` (two tests), `crates/app/tests/tools_pane.rs` (one test, written here for the final behaviour)

**Interfaces:**
- Consumes: Task 1's `Action::PluginFieldsRead`; `ToolTable::{changed, set_filter, filter}`, the private `columns` and `resource_fields`.
- Produces:
  ```rust
  impl ToolTable {
      /// Whether the table was built from `tool`'s plugin and view. Its resources'
      /// fields are not compared: new ones are taken in place ([`Self::take_fields`]).
      pub(crate) fn built_for(&self, tool: &ToolInfo) -> bool;
      /// The fields of the view's resource and of its children's as `plugins` holds
      /// them, when either list differs from the table's; `None` when both are the same.
      pub(crate) fn new_fields(&self, plugins: &PluginsModel) -> Option<(Vec<FieldInfo>, Vec<FieldInfo>)>;
      /// Takes `fields` and `child_fields` in place.
      pub(crate) fn take_fields(&mut self, fields: Vec<FieldInfo>, child_fields: Vec<FieldInfo>, cx: &mut Context<TableState<Self>>);
  }
  impl ToolView {
      /// Whether this view shows `tool` as the model now lists it: the same view
      /// of the same plugin. New fields do not make another view.
      pub(crate) fn shows(&self, tool: &ToolInfo, cx: &App) -> bool;
  }
  ```
  `take_fields`, in this order:
  1. The columns and the children's columns are made again from the view's own (`columns(&view.columns, &fields)`): the same count, so the widths stay.
  2. The table keeps its selection, its marks and its sort.
  3. Each key of the table's filter that names a field filterable under the old fields and not under the new is dropped.
  4. When a key was dropped, the table lists from its first page under what is left (`set_filter`), which clears the selection and the marks as a person's change of the chips does. Otherwise it reads its rows and its expanded rows again (`changed(true, true)`), and the selection stays on its record.
  5. Both lines of the Texts table are logged at `debug`, the second with the count dropped.

  `ToolView::follow_state` calls `new_fields` at each wake, before its connection check, and `take_fields` when it answers. A take that reads counts as that wake's read: `seen` is brought up to date and the revisions read nothing more. The filter bar reads its chips from the table at each render, so a chip goes with its key.

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests.** In `crates/app/tests/tools_pane.rs`. Its `open` keeps no `FakeTools` and leaves the shell unconnected, so the test builds its shell as `opening_a_tool_reads_its_first_page_and_nothing_else` does:
  - `open_shell_options` with `tool_commands: Some(fake.clone())` and a model that applied `Action::ConnectionChanged(Connection::Connected)`, in a 1200x800 window;
  - `github_status()` loaded, and `github:issues` opened by `click(cx, window, tool_button_id("github:issues"))`;
  - a local `dispatch(cx, &state, window, action)` written as the file's `relist` is (`state.dispatch(action, cx)`, then a frame).

  The file's imports gain `page` and `item` from `common::tools`, `std::cell::Cell`, `serde_json::json` and `Connection` (if not imported already).

```rust
#[gpui_kit::test]
fn a_fields_read_keeps_the_view_and_reads_only_when_the_fields_differ(cx: &mut TestAppContext) {
    // `github:issues` open, its first page asked and answered.
    let first = kept_view(cx, &shell, "github:issues").expect("its view");
    fake.answer_items(Ok(page(vec![item("i-7", "Crash on save", json!({}))], None)));
    frame(cx, window);
    assert_eq!(fake.items_params().len(), 1);
    let woken = Rc::new(Cell::new(0usize));
    let _watch = cx.update(|cx| {
        let woken = woken.clone();
        cx.observe(&shell.read(cx).services().plugins, move |_, _| woken.set(woken.get() + 1))
    });
    dispatch(cx, &state, window, Action::PluginFieldsRead(vec![github_status()]));
    assert_eq!(kept_view(cx, &shell, "github:issues"), Some(first));
    assert_eq!(fake.items_params().len(), 1, "fields that do not differ read no page");
    assert_eq!(woken.get(), 0, "and wake no view: the plugins domain is not notified");
    let mut read = github_status();
    let issue = read.resources.iter_mut().find(|r| r.kind == "issue").unwrap();
    issue.fields.iter_mut().find(|f| f.key == "author").unwrap().role = Some("assignee".into());
    dispatch(cx, &state, window, Action::PluginFieldsRead(vec![read]));
    assert_eq!(kept_view(cx, &shell, "github:issues"), Some(first), "the same view");
    assert_eq!(fake.items_params().len(), 2, "its rows read again");
}
```

  In `crates/app/tests/tool_table.rs`, with a local helper `with_issue_filter(status, filter)` that sets the issues view's `filter` in `status.views[0]` and `status.tools[1].view`, as `filter_bar.rs`' `thirty_offered_filters_…` does, and `filter_chip_id` from `smithagents_app::views::filter_bar`:

```rust
#[gpui_kit::test]
fn a_role_given_keeps_the_chips_the_selection_and_the_marks(cx: &mut TestAppContext) {
    let opened = open(cx);
    let status = with_issue_filter(github_with_actions(), json!({"status": ["open"], "author": ["octo"]}));
    load(cx, &opened, vec![status.clone()]);
    let view = open_tool(cx, &opened, "github:issues");
    let page_of = || page(vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0), issue(9, "C", &[], 0)], None);
    opened.tools.answer_items(Ok(page_of()));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-1:1");
    click(cx, opened.window, mark_id(0));
    let mut read = status;
    let res = read.resources.iter_mut().find(|r| r.kind == "issue").unwrap();
    res.fields.iter_mut().find(|f| f.key == "labels").unwrap().role = Some("labels".into());
    dispatch(cx, &opened, Action::PluginFieldsRead(vec![read]));
    assert_eq!(opened.shell.read_with(cx, |s, cx| s.tool_view("github:issues", cx).map(|v| v.entity_id())), Some(view.entity_id()));
    assert_eq!(opened.tools.items_params().last().map(|(_, p)| p.filter.clone()),
        Some(Some(json!({"status": ["open"], "author": ["octo"]}))));
    opened.tools.answer_items(Ok(page_of()));
    frame(cx, opened.window);
    assert!(drawn(cx, opened.window, filter_chip_id("author")));
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(view.read_with(cx, |v, cx| v.table().read(cx).delegate().marked().len()), 1);
}

#[gpui_kit::test]
fn a_chip_on_a_field_no_longer_filterable_goes(cx: &mut TestAppContext) {
    // `issue` holds `risk`, an enum the overrides gave `health` (so filterable). The plugin's
    // `add_labels` takes a selection, so the rows have marks.
    let mut status = with_issue_filter(github_with_actions(), json!({"status": ["open"], "risk": ["high"]}));
    let res = status.resources.iter_mut().find(|r| r.kind == "issue").unwrap();
    let mut risk = res.fields.iter().find(|f| f.key == "status").cloned().unwrap();
    (risk.key, risk.label, risk.role, risk.values) = ("risk".into(), "Risk".into(), Some("health".into()), Vec::new());
    res.fields.push(risk);
    let opened = open(cx);
    load(cx, &opened, vec![status]);
    let view = open_tool(cx, &opened, "github:issues");
    opened.tools.answer_items(Ok(page(vec![issue(7, "A", &[], 0), issue(8, "B", &[], 0)], None)));
    frame(cx, opened.window);
    click(cx, opened.window, "table-cell-1:1");
    click(cx, opened.window, mark_id(0));
    assert!(drawn(cx, opened.window, filter_chip_id("risk")), "a condition in effect has its chip");
    assert_eq!(selected_row(cx, &view), Some(1));
    assert_eq!(view.read_with(cx, |v, cx| v.table().read(cx).delegate().marked().len()), 1);
    dispatch(cx, &opened, Action::PluginFieldsRead(vec![with_issue_filter(github_with_actions(), json!({"status": ["open"], "risk": ["high"]}))]));
    assert!(!drawn(cx, opened.window, filter_chip_id("risk")));
    assert!(drawn(cx, opened.window, filter_chip_id("status")));
    assert_eq!(opened.tools.items_params().last().map(|(_, p)| p.filter.clone()), Some(Some(json!({"status": ["open"]}))));
    assert_eq!(selected_row(cx, &view), None, "the list started over");
    assert!(view.read_with(cx, |v, cx| v.table().read(cx).delegate().marked().is_empty()), "and its marks went with it");
}
```

  (The builder uses `tool_table.rs`' own names for `open`, `load`, `open_tool`, `dispatch`, `issue`, `selected_row` and `drawn`, as the file has them, and adds what it lacks.) `views_of_tools_no_longer_listed_are_dropped_with_their_reads` pins a change of a view's columns, not of fields, and stays as it is.

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test tools_pane --test tool_table`: the view is built again where the same view is wanted.
- [ ] **Step 4: Implement** `built_for`, `new_fields`, `take_fields`, `shows` and `follow_state`; grep the app's tests for a resource's fields changed by a `PluginsLoaded` while a view is open, and run them: a connect that brings new fields now keeps the view too.
- [ ] **Step 5: Run** `cargo test -p smithagents-app --test tools_pane --test tool_table --test filter_bar --test selection_bar --test save_as_monitor --test record_pane`: pass. fmt, clippy.
- [ ] **Step 6: The full check**, then commit: `feat(app): an open table takes its resource's new fields in place, keeping its chips, selection and marks`.

---

### Task 3: The link's calls: a record's links, and `VocabularyCommands`

**Files:**
- Create: `crates/app/src/link/vocabulary.rs` (module doc; `VocabularyCommands`, `VocabularySaved`, `changed_meanwhile`, `saved_from`, `impl VocabularyCommands for DaemonLink`, its unit tests)
- Modify: `crates/app/src/link.rs` (`mod vocabulary;`, `pub use vocabulary::{VocabularyCommands, VocabularySaved};`), `crates/app/src/link/tools.rs` (`ToolCommands::record_links` and its `DaemonLink` body; the trait's doc names it)
- Modify, the injection, each hunk beside A3's `host_commands` ("Files shared with other branches"):
  - `crates/app/src/shell.rs`: `VocabularyCommands` in its `use crate::link::{…}` list, `ShellOptions::vocabulary_commands` and its doc, its name in `Shell::new`'s destructuring, the `vocabulary_compat` clone, the two setter calls;
  - `crates/app/src/shell_state/domains.rs`: `VocabularyCommands` in its `use crate::link::{…}` list, `ConnectionState`'s field, its `None`, `vocabulary_commands()` (the injected ones, else the link's) and `set_vocabulary_commands`;
  - `crates/app/src/shell_state/facade.rs`: `VocabularyCommands` in its `use crate::link::{…}` list and the same pair on the facade.
- Create: `crates/app/tests/common/vocabulary.rs` (`FakeVocabulary`, `VocabularyCall`, `host_vocabulary()`); Modify: `crates/app/tests/common/mod.rs` (`pub mod vocabulary;`), `crates/app/tests/common/tools.rs` (`FakeTools::record_links`, `link_calls`, its queue, `answer_links`, `links_asked`, `links_awaited`; the header doc)
- Test: `crates/app/tests/link.rs` (real daemon), `crates/app/tests/vocabulary_commands.rs` (new: a shell given vocabulary commands uses them, a shell with neither commands nor a link has none, as `monitors_commands.rs` pins `MonitorCommands`), `link/vocabulary.rs`' unit tests

**Interfaces:**
- Consumes: the client's `record_links`, `plugin_vocabulary`, `set_plugin_vocabulary` and `catalog`; `Commander::run`.
- Produces:
  ```rust
  // crates/app/src/link/tools.rs, in `ToolCommands`, after `repo_match`
  /// The open agents and the intents of this daemon the stored record `item`
  /// of `plugin`'s `resource` links to. Reads only.
  fn record_links(&self, plugin: &str, resource: &str, item: &str) -> LocalBoxFuture<'static, Result<RecordLinks, LinkError>>;
  // crates/app/src/link/vocabulary.rs
  /// What a save of a plugin's overrides came to. `Debug` prints what a person typed: never logged.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum VocabularySaved {
      /// Stored and applied: the daemon's answer.
      Saved(PluginVocabulary),
      /// Stored and applied, but not every stored value could be rebuilt
      /// (`vocabulary_not_rebuilt`): the daemon's sentence, as it gave it.
      NotRebuilt(String),
      /// Nothing sent: the daemon's set was neither the one read nor the one to
      /// save (another client saved meanwhile); what it holds now.
      Changed(PluginVocabulary),
  }
  /// What the fields sheet asks of the daemon about a plugin's vocabulary.
  /// [`DaemonLink`] is the production implementation; headless tests inject a
  /// fake through `ShellOptions::vocabulary_commands`. The futures are `'static`
  /// and need not be `Send`, as for [`AgentCommands`](super::AgentCommands).
  /// None tells the model anything: a save's new fields come by the plugin's
  /// `plugin_updated` event, which the daemon publishes before it answers.
  pub trait VocabularyCommands {
      /// This daemon's overrides of `plugin`'s vocabulary, as stored, with what
      /// it does not apply now and what it applies in part. Reads only.
      fn plugin_vocabulary(&self, plugin: &str) -> LocalBoxFuture<'static, Result<PluginVocabulary, LinkError>>;
      /// Replaces `plugin`'s overrides with `overrides` unless the daemon's are
      /// no longer `expected` (the set the caller read) nor already `overrides`
      /// ([`VocabularySaved::Changed`], nothing sent). A whole-set replace: sent
      /// twice, it stores the same.
      fn save_plugin_vocabulary(&self, plugin: &str, expected: VocabularyOverrides, overrides: VocabularyOverrides) -> LocalBoxFuture<'static, Result<VocabularySaved, LinkError>>;
      /// The roles (and the field types each may take), shapes, categories and
      /// tones this daemon knows: the catalog's `vocabulary`. Reads only.
      fn host_vocabulary(&self) -> LocalBoxFuture<'static, Result<Vocabulary, LinkError>>;
  }
  /// Whether a save over `now` (the daemon's set, read just before) would overwrite another
  /// client's: `now` is neither `expected` (what the caller read) nor `overrides` (what it sends).
  pub(super) fn changed_meanwhile(now: &VocabularyOverrides, expected: &VocabularyOverrides, overrides: &VocabularyOverrides) -> bool;
  /// The daemon's answer to the `PUT` as a save's outcome: `Ok` is `Saved`; an `Api` error whose
  /// code is `vocabulary_not_rebuilt` is `NotRebuilt` with its message; any other error stays one.
  /// # Errors
  /// The client's error, but for `vocabulary_not_rebuilt`.
  pub(super) fn saved_from(answer: Result<PluginVocabulary, ClientError>) -> Result<VocabularySaved, ClientError>;
  // crates/app/tests/common/vocabulary.rs
  #[derive(Debug, Clone, PartialEq)]
  pub enum VocabularyCall {
      Vocabulary { plugin: String },
      Save { plugin: String, expected: VocabularyOverrides, overrides: VocabularyOverrides },
      HostVocabulary,
  }
  /// Records each call in `sent` and answers it when the test says so: each kind waits
  /// for its own answer, oldest first, or for ever (as `FakeTools`' calls do).
  #[derive(Default)]
  pub struct FakeVocabulary { /* sent, one waiting queue per kind */ }
  impl FakeVocabulary {
      pub fn answer_vocabulary(&self, result: Result<PluginVocabulary, LinkError>);
      pub fn answer_save(&self, result: Result<VocabularySaved, LinkError>);
      pub fn answer_host_vocabulary(&self, result: Result<Vocabulary, LinkError>);
      /// Every call, in order.
      pub fn sent(&self) -> Vec<VocabularyCall>;
      /// The (plugin, expected, overrides) of each save, in order.
      pub fn saves(&self) -> Vec<(String, VocabularyOverrides, VocabularyOverrides)>;
  }
  /// The vocabulary a daemon of this build serves in its catalog, written by hand in
  /// `Role::ALL`'s order: status (enum), health (enum), reference (text), body (text),
  /// author (text, tags), assignee (text, tags), labels (tags), repository (text, ref),
  /// branch (text), base_branch (text), worktree (text), created_at (datetime),
  /// closed_at (datetime). The shapes and their needs: ticket: status; change: status,
  /// repository, branch; repository: repository; branch: repository, branch; monitor:
  /// health. The categories: todo, doing, done, dropped. The tones: ok, warn, error,
  /// info, neutral.
  pub fn host_vocabulary() -> Vocabulary;
  // crates/app/tests/common/tools.rs, FakeTools gains:
  pub link_calls: RefCell<Vec<(String, String, String)>>, // never in `calls`
  pub fn answer_links(&self, result: Result<RecordLinks, LinkError>);
  /// The (plugin, resource, item) of each links call, in order.
  pub fn links_asked(&self) -> Vec<(String, String, String)>;
  /// How many links calls wait for an answer something still waits for.
  pub fn links_awaited(&self) -> usize;
  ```
  `DaemonLink::save_plugin_vocabulary` runs on the link's runtime (`self.cmd.clone().run(move |c, _| …)`), in this order:
  1. `c.plugin_vocabulary(&plugin)`; its error ends it.
  2. When `changed_meanwhile`: `Changed(answer)`, nothing sent.
  3. `saved_from(c.set_plugin_vocabulary(&plugin, &overrides).await)`.

  It reads no status: the fields come by the event road (Decision 3, Task 4). `host_vocabulary` is `c.catalog()`'s `vocabulary`.

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests.** In `crates/app/tests/link.rs`, beside `the_run_commands_reach_the_daemons_routes`, with a `code` closure of its own written as that test writes its own, and the file's `within` and `connected`. The test daemon's built-in `feedback` plugin declares no resource.

```rust
#[tokio::test]
async fn the_vocabulary_and_link_commands_reach_the_daemons_routes() {
    use smithagents_app::link::{ToolCommands, VocabularyCommands, VocabularySaved};
    use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};

    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    let none = VocabularyOverrides::default();
    assert_eq!(within("read", link.plugin_vocabulary("feedback")).await.unwrap(), PluginVocabulary::default());
    let words = within("vocabulary", link.host_vocabulary()).await.unwrap();
    assert!(words.roles.iter().any(|r| r.name == "status" && r.types == ["enum"]));
    assert_eq!(words.categories, ["todo", "doing", "done", "dropped"]);
    assert_eq!(code(within("links", link.record_links("feedback", "issue", "a/b#c")).await.unwrap_err()), "resource_not_found");
    let team: VocabularyOverrides = serde_json::from_value(serde_json::json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text"}]}]})).unwrap();
    // Read equals expected, so it is sent, and refused whole.
    assert_eq!(code(within("save", link.save_plugin_vocabulary("feedback", none.clone(), team.clone())).await.unwrap_err()), "invalid_vocabulary");
    assert_eq!(within("saved", link.save_plugin_vocabulary("feedback", none.clone(), none.clone())).await.unwrap(),
        VocabularySaved::Saved(PluginVocabulary::default()));
    assert_eq!(code(within("unknown", link.plugin_vocabulary("nope")).await.unwrap_err()), "plugin_not_found");
}

#[tokio::test]
async fn a_save_over_a_set_changed_meanwhile_sends_nothing() {
    use smithagents_app::link::{VocabularyCommands, VocabularySaved};
    use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};

    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    // The daemon holds none; the caller read `team` and sends `other`. Sent, `other` would be
    // refused whole (`feedback` declares no resource), so `Changed` is proof nothing was sent.
    let team: VocabularyOverrides = serde_json::from_value(serde_json::json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text"}]}]})).unwrap();
    let other: VocabularyOverrides = serde_json::from_value(serde_json::json!({"resources": [{"kind": "x", "fields": [{"key": "a", "role": "body"}]}]})).unwrap();
    assert_eq!(within("changed", link.save_plugin_vocabulary("feedback", team, other)).await.unwrap(),
        VocabularySaved::Changed(PluginVocabulary::default()));
}
```

and in `link/vocabulary.rs`' `mod tests`:

```rust
#[test]
fn a_save_is_sent_only_over_the_set_read_or_the_set_wanted() {
    let (none, a, b) = (VocabularyOverrides::default(), set("a"), set("b")); // set(k): one resource of kind k with one role entry
    assert!(!changed_meanwhile(&none, &none, &a), "as read");
    assert!(!changed_meanwhile(&a, &none, &a), "already what is sent: sent again");
    assert!(changed_meanwhile(&b, &none, &a), "another client's");
}

#[test]
fn the_daemon_s_answer_to_a_save_is_its_outcome() {
    let api = |status: u16, code: &str, message: &str| ClientError::Api { status, code: code.into(), message: message.into() };
    assert_eq!(saved_from(Ok(PluginVocabulary::default())).unwrap(), VocabularySaved::Saved(PluginVocabulary::default()));
    assert_eq!(saved_from(Err(api(500, "vocabulary_not_rebuilt", "the overrides are saved, but …"))).unwrap(),
        VocabularySaved::NotRebuilt("the overrides are saved, but …".into()));
    assert!(matches!(saved_from(Err(api(400, "invalid_vocabulary", "resource \"issue\" …"))), Err(ClientError::Api { status: 400, .. })));
    assert!(matches!(saved_from(Err(api(500, "internal", "internal error"))), Err(ClientError::Api { status: 500, .. })));
    assert!(matches!(saved_from(Err(ClientError::Timeout)), Err(ClientError::Timeout)));
}
```

and `crates/app/tests/vocabulary_commands.rs`, in `monitors_commands.rs`' form: `a_shell_given_vocabulary_commands_uses_them` (a connected offline shell with `vocabulary_commands: Some(fake)`; `services.connection.read(cx).vocabulary_commands()` is `Some`; a `plugin_vocabulary("github")` through it is recorded as `VocabularyCall::Vocabulary { plugin: "github".into() }` and answers what the test gave) and `a_shell_with_neither_commands_nor_a_link_has_none` (`vocabulary_commands()` is `None`).

  `vocabulary_commands.rs` also scans the source, in the form of `monitors_watch.rs`' `the_watch_reads_the_monitor_routes_and_never_the_catalog`:

```rust
#[test]
fn the_save_reads_no_status_of_its_own() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let text = std::fs::read_to_string(root.join("link/vocabulary.rs"))
        .unwrap_or_else(|e| panic!("could not read link/vocabulary.rs: {e}"));
    // Code only: a comment may explain the road in the words the code must not use.
    let code: Vec<&str> = text.lines().filter(|line| !line.trim_start().starts_with("//")).collect();
    for word in [".plugin(", ".plugins(", "Action::"] {
        assert!(!code.iter().any(|line| line.contains(word)), "the module reads no status and sends the model nothing: {word}");
    }
    assert!(code.iter().any(|line| line.contains(".set_plugin_vocabulary(")), "the save sends its PUT");
}
```

  The module needs no `Action` at all: every `run` closure ignores its sender (`|c, _|`).

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test link vocabulary`, `--test vocabulary_commands` and `--lib link::vocabulary`: FAIL to compile. Once the module builds, show the scan red once on a temporary `c.plugin(&plugin)` in the save, then remove it.
- [ ] **Step 4: Implement** the module, the method on `ToolCommands`, the injection in its six, five and five hunks, and the two fakes.
- [ ] **Step 5: Run** `cargo test -p smithagents-app --test link --test vocabulary_commands --test monitors_commands`, `--lib link::vocabulary`, and every app test binary that builds `FakeTools` or `ShellOptions` (`cargo test -p smithagents-app --tests`): pass, no test daemon left running. fmt, clippy (count before and after).
- [ ] **Step 6: The full check**, then commit: `feat(app): the link reads a record's links, and a plugin's overrides through commands of their own`.

---

### Task 4: The link reads again each plugin a `plugin_updated` names

**Files:**
- Modify: `crates/app/src/link/tools.rs` (`Reread`, `reread_reads`, `reread`), `crates/app/src/link.rs`:
  - `forward`'s plugins task, its doc and its bounds;
  - `connect_and_forward`'s `reread` closure;
  - in `mod tests`: `recording_reread`, `short`, and the bounds of `forwarded_with_triggers` and `forwarded_with_overviews` (`P: FnMut(bool, Vec<String>) -> PFut`, `PFut: Future<Output = Reread>`);
  - the seven closures that answer an `Option<Action>` (six `|_| async { None }` and one `|_| std::future::pending::<Option<Action>>()`), which become `|_, _| async { Reread::default() }` and `|_, _| std::future::pending::<Reread>()`;
  - the three reread tests and the new ones.
- Test: `crates/app/src/link.rs` (`mod tests`), `crates/app/src/link/tools.rs` (`mod tests`), `crates/app/tests/link.rs`

**Interfaces:**
- Consumes: Task 1's action; `Client::plugin`, `Client::tools`, `Client::plugins`.
- Produces:
  ```rust
  // crates/app/src/link/tools.rs
  /// What a read after `plugin_updated` events came to: the actions to send, in
  /// order, and the plugins whose status did not come (no answer within the limit,
  /// or a transport failure; never the daemon's refusal), to be read by the next one.
  #[derive(Debug, Default)]
  pub(super) struct Reread { pub(super) actions: Vec<Action>, pub(super) unread: Vec<String> }
  /// [`reread`]'s work over any reads, each given up on after `limit` on its own
  /// ([`within`]), so a slow one loses nothing of the others. While `known`: `tools`
  /// and `status(id)` for each of `named`, all at once; the actions are
  /// `Action::ToolsLoaded` when the tools came, then one `Action::PluginFieldsRead`
  /// of the statuses that came. Otherwise `everything` (the plugins and the tools):
  /// `Action::PluginsLoaded`, `named` left unread. A read that fails is logged at
  /// `debug` with `logged_client_error` (or "no answer in") and sends nothing of its
  /// own: what the model holds stays.
  pub(super) async fn reread_reads<TF, EF, S, SF>(limit: Duration, known: bool, named: Vec<String>,
      tools: TF, everything: EF, status: S) -> Reread
  where TF: Future<Output = Result<Vec<ToolInfo>, ClientError>>,
        EF: Future<Output = Result<(Vec<PluginStatus>, Vec<ToolInfo>), ClientError>>,
        S: Fn(String) -> SF, SF: Future<Output = Result<PluginStatus, ClientError>>;
  /// `reread_reads` over `client`, each read bounded by `LIMITS_READ_TIMEOUT`.
  pub(super) async fn reread(client: Client, known: bool, named: Vec<String>) -> Reread;
  // crates/app/src/link.rs
  async fn forward<…>(…, mut reread: P, …) -> Result<(), Exit>
  where P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
        PFut: Future<Output = Reread> + Send + 'static, …
  ```
  `forward` keeps the ids of the plugins the `plugin_updated` events named in an `Arc<Mutex<BTreeSet<String>>>` beside `plugins_dirty`, filled before the task is woken. The plugins task:
  - takes the whole set when it starts a read (`std::mem::take`), so each read names a plugin once and an id named while a read is out goes to the next one;
  - awaits `reread` with no time limit of its own, since each read inside is bounded and a slow status must not drop the tools;
  - sends each action in order, setting the known flag on `PluginsLoaded` as today;
  - puts `unread` back into the set without waking itself, so those plugins are read again at the next limits tick (every 15 s), or with the next event's, whichever is first.

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests.** In `link.rs`' `mod tests`:
  - `recording_reread` records `(known, named)` and answers a `Reread`;
  - `short` gains `Action::PluginFieldsRead(s) => format!("fields {}", …)` with the ids joined by `,`;
  - a helper `plugin_event_of(seq, id)` (as `plugin_event`, with the status's `id` set);
  - a helper `fields_of(named)`: `Action::PluginFieldsRead` of `github()` with its `id` set to each name;
  - `a_plugin_event_is_followed_by_a_fresh_read_of_the_tools` now expects each read to name `["github"]`; the other reread tests keep their assertions with the new types.

  Add:

```rust
#[tokio::test]
async fn each_plugin_an_event_names_is_read_again_with_the_tools() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let reread = recording_reread(&calls, |_, named: &[String]| Reread {
        actions: vec![Action::ToolsLoaded(vec![issues_tool()]), fields_of(named)],
        unread: Vec::new(),
    });
    let events = vec![plugin_event_of(1, "github"), event(2), plugin_event_of(3, "notes"), plugin_event_of(4, "github")];
    let seen: Vec<String> = forwarded_with_triggers(events, true, reread, || async { None }, 6).await.iter().map(short).collect();
    assert!(seen.iter().any(|s| s.starts_with("fields ")), "{seen:?}");
    let calls = calls.lock().unwrap();
    assert!(calls.iter().all(|(known, _)| *known));
    let named: Vec<&String> = calls.iter().flat_map(|(_, n)| n).collect();
    for id in ["github", "notes"] {
        assert!(named.iter().any(|n| *n == id), "{id} is read: {calls:?}");
    }
    assert!(calls.iter().all(|(_, n)| n.windows(2).all(|w| w[0] < w[1])), "each read names a plugin once");
}
```

In `link/tools.rs`' `mod tests` (its `capture`; `short` gains arms for `ToolsLoaded` (`tools <n>`) and `PluginFieldsRead` (`fields <ids>`); `named_status(id)` is a status of this module's own making with that `id`, from a `serde_json` value of the wire's form):

```rust
#[tokio::test]
async fn a_slow_status_read_loses_neither_the_tools_nor_the_others() {
    let (log, _guard) = capture();
    let limit = Duration::from_millis(20);
    let status = |id: String| async move {
        match id.as_str() {
            "github" => Ok(named_status("github")),
            "gone" => Err(ClientError::Api { status: 404, code: "plugin_not_found".into(), message: "x".into() }),
            _ => std::future::pending().await,
        }
    };
    let read = reread_reads(limit, true, vec!["github".into(), "gone".into(), "notes".into()],
        async { Ok(Vec::new()) }, std::future::pending(), status);
    let answer = tokio::time::timeout(Duration::from_secs(10), read).await.expect("each read is bounded");
    let shown: Vec<String> = answer.actions.iter().map(short).collect();
    assert_eq!(shown, ["tools 0", "fields github"]);
    assert_eq!(answer.unread, ["notes"], "the slow one is read next time; the refused one is not");
    assert!(log.take_warnings().is_empty(), "debug lines only");
}
```

In `crates/app/tests/link.rs`, extend `a_plugin_event_is_followed_by_the_tools_the_daemon_lists`: after its `ToolsLoaded`, `until` one comes, an `Action::PluginFieldsRead` holding `feedback`'s status, whose `resources` equal those of `other.plugin("feedback")`. Add:

```rust
#[tokio::test]
async fn another_client_s_vocabulary_change_brings_the_plugin_s_fields_again() {
    let home = TestHome::new();
    let (_link, mut rx) = connected(&home).await;
    let other = client_for(&home);
    other.set_plugin_vocabulary("feedback", &VocabularyOverrides::default()).await.unwrap();
    let read = until(&mut rx, "the fields read again", |a| match a {
        Action::PluginFieldsRead(statuses) => Some(statuses.clone()),
        _ => None,
    }).await;
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].id, "feedback");
}

#[tokio::test]
async fn a_save_of_this_app_brings_its_fields_through_the_plugin_event() {
    use smithagents_app::link::{VocabularyCommands, VocabularySaved};
    // The app's own save reads no status (Task 3): the fields come because the daemon
    // published `plugin_updated` before it answered, on the one road every read takes.
    let home = TestHome::new();
    let (link, mut rx) = connected(&home).await;
    let none = VocabularyOverrides::default();
    assert!(matches!(within("saved", link.save_plugin_vocabulary("feedback", none.clone(), none)).await,
        Ok(VocabularySaved::Saved(_))));
    let read = until(&mut rx, "the fields read after the event", |a| match a {
        Action::PluginFieldsRead(statuses) => Some(statuses.clone()),
        _ => None,
    }).await;
    assert_eq!(read.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["feedback"]);
}
```

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --lib link` and `--test link`: FAIL (the new types; no `PluginFieldsRead` arrives).
- [ ] **Step 4: Implement** `Reread`, `reread_reads` (the tools and the named statuses joined, `futures::future::join_all` for the statuses, each through `within`), `reread`, the named set in `forward`, the closure in `connect_and_forward`.
- [ ] **Step 5: Run** `cargo test -p smithagents-app --lib` and `--test link`: pass, no test daemon left running. Every `plugin_updated` is now followed by a fields read as well as the tools: grep `crates/app/tests/link*.rs`, `several_runtimes.rs`, `runtimes_through_the_worker.rs` and `app_root.rs` for tests that take actions in an exact order after a plugin event (`next(`, `kind_of`, a `Vec` of action kinds), and run them. fmt, clippy.
- [ ] **Step 6: The full check**, then commit: `feat(app): a plugin event reads that plugin's fields again, so another client's overrides show`.

---

### Task 5: What a record's links offer, as a view model

**Files:**
- Modify: `crates/app/src/record_actions_vm.rs` (the module doc's list; `HostAction::OpenAgent`, `HostAction::OpenIntent`; `host_action_id`'s two arms; after it: the labels, `link_actions`, `LinkBasis`, `link_basis`, `open_agent_entry_id`, `open_intent_entry_id`, `agent_entry_text`, `intent_entry_text`), `crates/app/src/views/record_pane/actions.rs` (the two new variants in `offered_start`'s `find_map` and in `actions_row`'s `filter_map`, both `=> None` here; Task 6 draws them)
- Test: `crates/app/tests/record_actions_vm.rs`

**Interfaces:**
- Consumes: `RecordLinks`, `Agent`, `Intent`, `shown_text`, `MAX_SHOWN_LABEL_CHARS`.
- Produces:
  ```rust
  pub enum HostAction {
      CreateIntent,
      StartAgent { repository: String, branch: String },
      /// "Open agent": the linked agents the model holds, in the daemon's order.
      OpenAgent { agents: Vec<AgentId> },
      /// "Open intent": the linked intents the model holds, in the daemon's order.
      OpenIntent { intents: Vec<IntentId> },
  }
  pub const OPEN_AGENT_LABEL: &str = "Open agent";
  pub const OPEN_INTENT_LABEL: &str = "Open intent";
  /// What `links` offers now: `OpenAgent` with each linked agent `agents` holds
  /// (open agents), then `OpenIntent` with each linked intent `intents` holds,
  /// each in the daemon's order and left out when it holds none. Never asks first.
  pub fn link_actions(links: &RecordLinks, agents: &[&Agent], intents: &[&Intent]) -> Vec<HostAction>;
  /// What a record's links depend on in the model: each open agent's id,
  /// repository, branch and folder, and each intent's id, sorted by id. Not an
  /// agent's state, name or messages, so a turn asks nothing again.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct LinkBasis { /* agents: Vec<(AgentId, RepoId, Option<String>, PathBuf)>, intents: Vec<IntentId> */ }
  pub fn link_basis(agents: &[&Agent], intents: &[&Intent]) -> LinkBasis;
  /// A menu entry: `record-open-agent-<id>`, `record-open-intent-<id>`.
  pub fn open_agent_entry_id(id: AgentId) -> ElementId;
  pub fn open_intent_entry_id(id: IntentId) -> ElementId;
  /// The entry's text: the agent's name; the intent's title, or its slug when
  /// nothing of the title is left; each through `shown_text` at `MAX_SHOWN_LABEL_CHARS`.
  pub fn agent_entry_text(agent: &Agent) -> String;
  pub fn intent_entry_text(intent: &Intent) -> String;
  ```
  `host_action_id(&HostAction::OpenAgent { .. })` is `record-open-agent`; `OpenIntent` is `record-open-intent`. `host_actions` is unchanged: it never makes the two.

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests** in `crates/app/tests/record_actions_vm.rs`:

```rust
#[test]
fn links_offer_only_what_the_model_holds_in_the_daemon_s_order() {
    // agent(), intent() as in common::ui and common::intents.
    let (a, b) = (agent("Mercury"), agent("Venus"));
    let i = intent("crash-on-save", IntentState::Draft, Phase::Polishing);
    let gone = AgentId::new();
    let links = RecordLinks { agents: vec![b.id, gone, a.id], intents: vec![i.id, IntentId::new()] };
    assert_eq!(link_actions(&links, &[&a, &b], &[&i]), [
        HostAction::OpenAgent { agents: vec![b.id, a.id] },
        HostAction::OpenIntent { intents: vec![i.id] },
    ]);
    assert!(link_actions(&RecordLinks { agents: vec![gone], intents: vec![] }, &[&a], &[&i]).is_empty());
    assert_eq!(host_action_id(&HostAction::OpenAgent { agents: vec![] }), ElementId::Name("record-open-agent".into()));
    assert_eq!(host_action_id(&HostAction::OpenIntent { intents: vec![] }), ElementId::Name("record-open-intent".into()));
}

#[test]
fn an_agent_s_state_is_not_part_of_the_basis() {
    let mut a = agent("Mercury");
    let i = intent("crash-on-save", IntentState::Draft, Phase::Polishing);
    let before = link_basis(&[&a], &[&i]);
    a.state = AgentState::Working;
    a.name = "Renamed".into();
    assert_eq!(link_basis(&[&a], &[&i]), before);
    a.branch = Some("feat/other".into());
    assert_ne!(link_basis(&[&a], &[&i]), before);
    assert_ne!(link_basis(&[&a], &[]), link_basis(&[&a], &[&i]));
}

#[test]
fn an_entry_says_a_name_or_a_title_on_one_clean_line() {
    // `shown_text`: each hidden character a space, each run of spaces one, trimmed,
    // cut to MAX_SHOWN_LABEL_CHARS with an ellipsis as the last.
    let mut a = agent("Mer\u{202e}cury\nX");
    assert_eq!(agent_entry_text(&a), "Mer cury X");
    a.name = "x".repeat(300);
    assert_eq!(agent_entry_text(&a), format!("{}…", "x".repeat(MAX_SHOWN_LABEL_CHARS - 1)));
    let mut i = intent("crash-on-save", IntentState::Draft, Phase::Polishing);
    assert_eq!(intent_entry_text(&i), "Crash on save");
    i.content.title = "\u{200b} ".into();
    assert_eq!(intent_entry_text(&i), "crash-on-save");
}
```

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test record_actions_vm`: FAIL to compile.
- [ ] **Step 4: Implement** the items, and the two `=> None` arms in `actions.rs` (the buttons come in Task 6).
- [ ] **Step 5: Run** `cargo test -p smithagents-app --test record_actions_vm --test record_pane`: pass. fmt, clippy.
- [ ] **Step 6: The full check**, then commit: `feat(app): what a record's links offer: Open agent and Open intent, from what the model holds`.

---

### Task 6: Open agent and Open intent in a record's detail

**Files:**
- Create: `crates/app/src/views/record_pane/links.rs` (the kept ask and its answer, `keep_links`, `ask_links`, `finish_links`, `drop_asking_links`, `drop_unanswered_links`, the buttons, the menus, the presses)
- Modify: `crates/app/src/views/record_pane.rs`:
  - `mod links;` and the `links` field;
  - `sync_record_view` calls `keep_links`;
  - `on_connection_dropped` and `on_connection_changed` call the two drops;
  - the existing observer of `services.agents` becomes `cx.observe_in(&services.agents, window, …)`, and a new `cx.observe_in(&services.intents, window, …)` is added; both call `keep_links`, which rests through `cx.spawn_in(window, …)`;
  - the module doc gains its paragraph.
- Modify: `crates/app/src/views/record_pane/actions.rs` (`actions_row` draws `link_actions`' buttons after the host actions' ones, and the row exists when either has one). The render only reads, so `architecture_remed.rs`' `shell_and_settings_and_record_render_emit_zero_child_notifies` keeps passing.
- Create: `crates/app/tests/record_links.rs`, `crates/app/tests/fields_and_links_log.rs`

**Interfaces:**
- Consumes: Task 3's `ToolCommands::record_links` and `FakeTools::{answer_links, links_asked, links_awaited}`; Task 5's items; `MATCH_REST`, `answered`, `RecordKey`, `Drawn`, `overlay::dropdown_menu`, `input_form::menu_entry`, `ShellDispatcher::dispatch(…, Action::OpenTab(id), …)`, `ChromeState::open_intent`.
- Produces: the ids `record-open-agent`, `record-open-intent` and the menu entries' ids from Task 5; no public type. The kept ask holds what it was asked for: the `RecordKey`, the record's `ResourceItem`, the resource's `fields`, and the `LinkBasis`. Its answer is one of `Resting { _wait }`, `Asking { _wait }`, `Found(RecordLinks)`, `Nothing` (the daemon refused) and `Unanswered` (no link, a link error, or no answer in the command timeout).
  - `keep_links` drops an ask whose four do not equal those of the record shown, then rests `MATCH_REST` and asks, as `keep_match` does. Nothing is asked while the pane does not show the record.
  - Each answer is drawn at each frame through `link_actions` with the model's agents and intents.
  - One id is a button that opens it. Several are a button with a dropdown caret whose menu lists each (`open_agent_entry_id`, `agent_entry_text`; `open_intent_entry_id`, `intent_entry_text`).
  - A press opens what it was drawn for, unless the model no longer holds it (then nothing, and a `debug` line).
  - While a host action's command waits, the link buttons stay on: they send nothing.

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests** in `crates/app/tests/record_links.rs`, with a header doc in the style of `record_pane.rs`'. The file's own helpers:
  - `Opened { window, state, tools, mercury, crash }`: a shell from `model_with(vec![crash], vec![mercury], vec![])` (`agent("Mercury")`, `intent("crash-on-save", IntentState::Draft, Phase::Polishing)`), with `FakeTools`, the clock fixed and `github_status()` loaded;
  - `pull(n, branch)` and `selected_pull(n, branch)` as `record_pane.rs` writes them;
  - `show(cx, &o, record)`, through `ShellState::select_record` and a frame;
  - `shown(cx, n)`, which opens a shell, shows `selected_pull(n, "feat/x")`, rests, and checks the one ask;
  - `rest(cx, window)`, which advances the executor by `MATCH_REST` and draws a frame;
  - `event(cx, &o, seq, kind)`, which dispatches `Action::Event` (seq from 2: the snapshot is 1);
  - `links(agents, intents)`, which builds a `RecordLinks`;
  - `active_tab(cx, &o)`, through `ShellState::model()`.

```rust
#[gpui_kit::test]
fn a_record_shown_asks_its_links_once_and_draws_both_buttons(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    assert_eq!(o.tools.links_asked(), [("github".into(), "pull_request".into(), "github.com/octo/alpha#8".into())]);
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[o.crash.id])));
    frame(cx, o.window);
    assert_eq!(label_of(cx, o.window, "record-open-agent").as_deref(), Some(OPEN_AGENT_LABEL));
    assert_eq!(label_of(cx, o.window, "record-open-intent").as_deref(), Some(OPEN_INTENT_LABEL));
    click(cx, o.window, "record-open-agent");
    assert_eq!(active_tab(cx, &o), Some(o.mercury.id), "its chat");
    click(cx, o.window, "record-open-intent");
    assert_eq!(label_of(cx, o.window, DETAIL_TITLE_ID).as_deref(), Some("Crash on save"));
    assert_eq!(o.tools.links_asked().len(), 1, "nothing asked again");
}

#[gpui_kit::test]
fn rows_passed_over_ask_nothing(cx: &mut TestAppContext) {
    let o = opened(cx);
    for n in [7, 8, 9] {
        show(cx, &o, selected_pull(n, "feat/x"));
        cx.executor().advance_clock(MATCH_REST / 2);
        frame(cx, o.window);
    }
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().iter().map(|(_, _, item)| item.as_str()).collect::<Vec<_>>(), ["github.com/octo/alpha#9"]);
}

#[gpui_kit::test]
fn an_agent_s_turn_asks_nothing_and_a_new_agent_asks_again(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    let mut working = o.mercury.clone();
    working.state = AgentState::Working;
    event(cx, &o, 2, EventKind::AgentUpdated(working));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 1, "a turn asks nothing");
    event(cx, &o, 3, EventKind::AgentCreated(agent("Venus")));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 2, "a new agent asks again");
    event(cx, &o, 4, EventKind::IntentCreated(intent("slow-start", IntentState::Draft, Phase::Polishing)));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 3, "a new intent asks again");
}

#[gpui_kit::test]
fn a_closed_agent_s_button_goes_at_once(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, "record-open-agent"));
    event(cx, &o, 2, EventKind::AgentClosed { agent_id: o.mercury.id });
    assert!(!drawn(cx, o.window, "record-open-agent"), "before any rest or answer");
}

#[gpui_kit::test]
fn several_links_are_a_menu_in_the_daemon_s_order(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    let venus = agent("Venus");
    event(cx, &o, 2, EventKind::AgentCreated(venus.clone()));
    rest(cx, o.window);
    o.tools.answer_links(Ok(links(&[venus.id, o.mercury.id], &[])));
    o.tools.answer_links(Ok(links(&[venus.id, o.mercury.id], &[])));
    frame(cx, o.window);
    click(cx, o.window, "record-open-agent");
    assert_eq!(label_of(cx, o.window, open_agent_entry_id(venus.id)).as_deref(), Some("Venus"));
    assert_eq!(label_of(cx, o.window, open_agent_entry_id(o.mercury.id)).as_deref(), Some("Mercury"));
    assert!(y_of(cx, o.window, open_agent_entry_id(venus.id)) < y_of(cx, o.window, open_agent_entry_id(o.mercury.id)));
    click(cx, o.window, open_agent_entry_id(o.mercury.id));
    assert_eq!(active_tab(cx, &o), Some(o.mercury.id));
}

#[gpui_kit::test]
fn an_answer_for_another_record_is_never_drawn(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    show(cx, &o, selected_pull(9, "feat/y"));
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[o.crash.id]))); // #8's, late
    frame(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().last().map(|(_, _, item)| item.clone()), Some("github.com/octo/alpha#9".into()));
    o.tools.answer_links(Ok(links(&[], &[])));
    frame(cx, o.window);
    let newer = SelectedRecord { item: newer(pull(9, "feat/z")), ..selected_pull(9, "feat/y") };
    o.state.update(cx, |s, cx| s.refresh_selected("github", "pull_request", &newer.item, cx));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 3, "a newer copy asks again");
}

#[gpui_kit::test]
fn a_failed_ask_draws_nothing_and_is_asked_again_when_the_connection_returns(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    o.tools.answer_links(Err(FakeTools::api_error(404, "record_not_found", "no such record")));
    rest(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    assert_eq!(o.tools.links_asked().len(), 1, "a refusal is not asked again");
    show(cx, &o, selected_pull(9, "feat/y"));
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 2);
    for c in [Connection::Reconnecting, Connection::Connected] {
        o.state.update(cx, |s, cx| s.dispatch(Action::ConnectionChanged(c), cx));
        frame(cx, o.window);
    }
    rest(cx, o.window);
    assert_eq!(o.tools.links_asked().len(), 3, "asked again once");
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[]))); // the second ask's, given up when the link dropped
    frame(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"), "an answer to an ask given up is never used");
    o.tools.answer_links(Ok(links(&[o.mercury.id], &[])));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, "record-open-agent"));
}

#[gpui_kit::test]
fn an_agent_the_model_does_not_hold_is_not_offered(cx: &mut TestAppContext) {
    let o = shown(cx, 8);
    let later = agent("Later");
    o.tools.answer_links(Ok(links(&[later.id], &[])));
    frame(cx, o.window);
    assert!(!drawn(cx, o.window, "record-open-agent"));
    event(cx, &o, 2, EventKind::AgentCreated(later.clone()));
    assert!(drawn(cx, o.window, "record-open-agent"), "shown without waiting for another answer");
}
```

  `opened(cx)` is `shown`'s shell before any record is shown; `y_of` reads an element's top, as `sign_ins_pane.rs` does. In `several_links_are_a_menu_in_the_daemon_s_order`, the agent's arrival asks again after the rest, so two asks wait and both are answered.

and `crates/app/tests/fields_and_links_log.rs` (one test, `the_log_holds_counts_and_codes_and_nothing_a_record_or_a_person_wrote`, its capture and header in `monitors_log.rs`' form, `NEVER = ["SECRET-RECORD", "SECRET-TITLE", "SECRET-REFUSAL", "SECRET-BRANCH"]`): its first flow shows a pull request whose id holds `SECRET-RECORD`, title `SECRET-TITLE` and branch `SECRET-BRANCH`, answers the first ask with an `Api` refusal whose message is `SECRET-REFUSAL`, shows another and answers it with one agent and one intent, and presses `Open agent`. The captured log holds `a record's links read`, `agents=1`, `daemon refused a record's links` with `404`, and none of `NEVER`.

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test record_links --test fields_and_links_log`: FAIL (no ask is made; no button).
- [ ] **Step 4: Implement** `links.rs` and the changes to `record_pane.rs` and `actions.rs`. Every log line is the Texts table's; an error is logged by status and code or a fixed sentence, as `finish_match` does.
- [ ] **Step 5: Run** the two, and `--test record_pane --test record_plugin_actions --test tool_table --test architecture_remed`: pass. fmt, clippy (count before and after: `record_pane.rs` stays under the lint's function size by keeping the links in their module).
- [ ] **Step 6: The full check**, then commit: `feat(app): Open agent and Open intent in a record's detail, asked once the record rests`.

---

### Task 7: The fields sheet's model

**Files:**
- Create: `crates/app/src/fields_vm.rs` (module doc; the Texts table's constants and text functions; `FieldsRequest`, `FieldsDraft`, `EntryId`, `RoleCell`, `CategoryCell`, `FieldRowVm`, `ValueRowVm`, `EntryRowVm`, `status_field`, `field_rows`, `value_rows`, `entry_rows`), Modify: `crates/app/src/lib.rs` (`pub mod fields_vm;`)
- Test: `crates/app/tests/fields_vm.rs`

**Interfaces:**
- Consumes: `VocabularyOverrides`, `ResourceOverrides`, `FieldOverride`, `ValueOverride`, `Vocabulary`, `FieldInfo`, `shown_text`, `shown_runtime_line`.
- Produces:
  ```rust
  /// What the sheet is opened for: a plugin, one of its resources, and their names as shown.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct FieldsRequest { pub plugin: String, pub plugin_name: String, pub resource: String, pub resource_label: String }
  /// The set read when the sheet opened and the set as changed. `Debug` prints
  /// what a person typed: never logged.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct FieldsDraft { /* read, draft */ }
  impl FieldsDraft {
      pub fn new(read: VocabularyOverrides) -> Self;
      pub fn read(&self) -> &VocabularyOverrides;
      pub fn draft(&self) -> &VocabularyOverrides;
      /// The draft with each resource entry that holds no field and no value dropped.
      pub fn to_send(&self) -> VocabularyOverrides;
      /// `to_send()` differs from what was read with its empty resource entries
      /// dropped the same way, so a stored `{"kind": "issue"}` is no change.
      pub fn changed(&self) -> bool;
      /// The field `key` of `kind` takes `role`: an added field's entry takes it as its
      /// `role`; any other field gets a role entry (`key` and `role` only), replacing one it had.
      pub fn give_role(&mut self, kind: &str, key: &str, role: &str);
      /// The value `value` of `field` of `kind` takes `category`: a value entry with no label,
      /// replacing one it had.
      pub fn give_category(&mut self, kind: &str, field: &str, value: &str, category: &str);
      /// Removes `entry`; an added field's removal also removes the value entries of that field.
      pub fn remove(&mut self, entry: &EntryId);
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum EntryId { Field { kind: String, key: String }, Value { kind: String, field: String, value: String } }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum RoleCell { Plugin(String), Given(String), Choose(Vec<String>), NoneFits }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum CategoryCell { Plugin(String), Given(String), Choose(Vec<String>) }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct FieldRowVm { pub key: String, pub label: String, pub ty: String, pub role: RoleCell, pub added: bool }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ValueRowVm { pub value: String, pub label: String, pub category: CategoryCell }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct EntryRowVm { pub id: EntryId, pub text: String }
  /// The field of `fields` whose role is `status`.
  pub fn status_field(fields: &[FieldInfo]) -> Option<&FieldInfo>;
  pub fn field_rows(fields: &[FieldInfo], kind: &str, draft: &FieldsDraft, vocabulary: &Vocabulary) -> Vec<FieldRowVm>;
  pub fn value_rows(field: &FieldInfo, kind: &str, seen: &[String], draft: &FieldsDraft, vocabulary: &Vocabulary) -> Vec<ValueRowVm>;
  pub fn entry_rows(draft: &FieldsDraft) -> Vec<EntryRowVm>;
  ```
  The rows, from `fields` (the resource's as the status gave them: the plugin's own with the read set applied):
  - **The plugin's own fields.** These are `fields` less the keys the read set adds (an entry with a `type`). A key with a role-only entry in the read set has no role of the plugin's own.
  - **A field's role cell.** It is `Plugin` for the plugin's own role, else `Given` for the draft's entry. Otherwise it is `Choose`: each role of `vocabulary.roles`, in its order, whose `types` hold the field's type and that no other field of the resource holds (the plugin's roles, the draft's role entries and the draft's added fields' roles). `NoneFits` when that is empty.
  - **Added fields.** Each field the draft adds follows, in the draft's order, with `added: true` and its cell from its own role.
  - **Values.** First the values `field` lists, then the `seen` values it does not list, in their order, then the draft's value entries of `field` neither holds (labelled by the entry's label, else the value). A value's category cell is `Plugin` when the field lists a category and the read set has no entry for it. Otherwise it is `Given` from the draft's entry, else `Choose(vocabulary.categories)`.
  - **Entries.** One line each, the Texts table's, over every resource of the draft in its order: fields, then values. Every part goes through `shown_text`.

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests** in `crates/app/tests/fields_vm.rs`, over `github_status()`'s `issue` and `common::vocabulary::host_vocabulary()`. The file's own helpers: `issue_fields()` (that resource's fields), `row(&rows, key)`, `strings(&[&str])` and `overrides(json)` (a `VocabularyOverrides` read from JSON, panicking with the error).

```rust
#[test]
fn a_field_with_no_role_offers_the_roles_that_fit_and_are_free() {
    let issue = issue_fields(); // github_status()'s issue resource's fields
    let draft = FieldsDraft::new(VocabularyOverrides::default());
    let rows = field_rows(&issue, "issue", &draft, &host_vocabulary());
    let cell = |key: &str| rows.iter().find(|r| r.key == key).unwrap().role.clone();
    assert_eq!(cell("status"), RoleCell::Plugin("status".into()));
    assert_eq!(cell("author"), RoleCell::Choose(strings(&["author", "assignee", "branch", "base_branch", "worktree"])));
    assert_eq!(cell("labels"), RoleCell::Choose(strings(&["author", "assignee", "labels"])));
    assert_eq!(cell("comments"), RoleCell::NoneFits);
}

#[test]
fn a_role_given_is_shown_as_given_and_taken_from_the_other_fields() {
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    draft.give_role("issue", "author", "assignee");
    let rows = field_rows(&issue_fields(), "issue", &draft, &host_vocabulary());
    assert_eq!(row(&rows, "author").role, RoleCell::Given("assignee".into()));
    assert_eq!(row(&rows, "labels").role, RoleCell::Choose(strings(&["author", "labels"])));
    assert_eq!(draft.to_send(), overrides(json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]})));
    assert!(draft.changed());
}

#[test]
fn a_role_the_read_set_gave_is_not_the_plugin_s_own() {
    // The status says author has `assignee` because the read set gave it.
    let mut fields = issue_fields();
    fields.iter_mut().find(|f| f.key == "author").unwrap().role = Some("assignee".into());
    let read = overrides(json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let mut draft = FieldsDraft::new(read);
    assert_eq!(row(&field_rows(&fields, "issue", &draft, &host_vocabulary()), "author").role, RoleCell::Given("assignee".into()));
    draft.remove(&EntryId::Field { kind: "issue".into(), key: "author".into() });
    assert!(matches!(row(&field_rows(&fields, "issue", &draft, &host_vocabulary()), "author").role, RoleCell::Choose(_)));
    assert_eq!(draft.to_send(), VocabularyOverrides::default(), "an emptied resource entry is dropped");
}

#[test]
fn values_listed_and_seen_offer_a_category_where_none_is_given() {
    let status = status_field(&issue_fields()).unwrap().clone();
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    let seen = strings(&["open", "triaged"]);
    let rows = value_rows(&status, "issue", &seen, &draft, &host_vocabulary());
    assert_eq!(rows.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(), ["open", "completed", "not_planned", "triaged"]);
    assert_eq!(rows[0].category, CategoryCell::Plugin("todo".into()));
    assert_eq!(rows[3].category, CategoryCell::Choose(strings(&["todo", "doing", "done", "dropped"])));
    draft.give_category("issue", "status", "triaged", "doing");
    assert_eq!(value_rows(&status, "issue", &seen, &draft, &host_vocabulary())[3].category, CategoryCell::Given("doing".into()));
}

#[test]
fn every_stored_entry_is_listed_and_removable_whatever_its_resource() {
    // The read set holds an entry for `gone`, a resource the plugin no longer declares.
    let read = overrides(json!({"resources": [
        {"kind": "gone", "fields": [{"key": "team", "label": "Team", "type": "text", "role": "assignee"}]},
        {"kind": "issue", "values": [{"field": "status", "value": "triaged", "category": "doing", "label": "Triaged"}]}]}));
    let mut draft = FieldsDraft::new(read);
    assert_eq!(entry_rows(&draft).iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), [
        "Field team of gone: Team, text, role assignee",
        "Value triaged of status in issue: doing, label Triaged",
    ]);
    draft.remove(&entry_rows(&draft)[0].id);
    assert_eq!(draft.to_send(), overrides(json!({"resources": [{"kind": "issue", "values": [{"field": "status", "value": "triaged", "category": "doing", "label": "Triaged"}]}]})));
}

#[test]
fn an_empty_resource_entry_read_is_no_change() {
    let read = overrides(json!({"resources": [{"kind": "issue"},
        {"kind": "pull_request", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let mut draft = FieldsDraft::new(read);
    assert!(!draft.changed(), "Save is off at open");
    draft.give_role("issue", "labels", "labels");
    assert!(draft.changed());
}

#[test]
fn what_save_sends_keeps_the_entries_it_did_not_touch() {
    let read = overrides(json!({"resources": [{"kind": "pull_request", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let mut draft = FieldsDraft::new(read.clone());
    assert!(!draft.changed());
    draft.give_role("issue", "labels", "labels");
    let sent = draft.to_send();
    assert_eq!(sent.resources[0], read.resources[0]);
    assert_eq!(sent.resources.len(), 2);
}

#[test]
fn an_entry_s_parts_are_one_clean_line() {
    let label = format!("Te\u{202e}am\n{}", "y".repeat(300));
    let read = overrides(json!({"resources": [{"kind": "issue", "fields": [{"key": "team", "label": label, "type": "text"}]}]}));
    let text = entry_rows(&FieldsDraft::new(read))[0].text.clone();
    let shown_label = format!("Te am {}…", "y".repeat(MAX_SHOWN_LABEL_CHARS - 7));
    assert_eq!(text, format!("Field team of issue: {shown_label}, text"));
}

#[test]
fn the_texts_are_the_plan_s() {
    assert_eq!(fields_title("Issues"), "Fields of Issues");
    assert_eq!(fields_context("GitHub"), "What you change here is kept by this runtime's daemon for GitHub. Another runtime keeps its own.");
    assert_eq!(replaces_text("GitHub"), "Save replaces every override this runtime's daemon keeps for GitHub with the list above.");
    assert_eq!(saved_text("Issues"), "Saved the fields of Issues.");
    assert_eq!(not_rebuilt_text("Issues", "the overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them"),
        "Saved the fields of Issues. The overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them");
    assert_eq!(values_caption("Status"), "Values of Status");
    assert_eq!(EDIT_FIELDS_LABEL, "Edit fields…");
}
```

  `fields_title`, `fields_context`, `replaces_text`, `saved_text`, `not_rebuilt_text` and `values_caption` are `pub fn(&str[, &str]) -> String`. The other Texts rows are `pub const`s of this module (`EDIT_FIELDS_LABEL`, `READING_TEXT`, `FIELDS_CAPTION`, `GIVE_ROLE_LABEL`, `NO_ROLE_LABEL`, `GIVE_CATEGORY_LABEL`, `VALUES_UNREAD_TEXT`, `ENTRIES_CAPTION`, `NO_ENTRIES_TEXT`, `REMOVE_LABEL`, `NOT_APPLIED_CAPTION`, `IN_PART_CAPTION`, `SAVE_LABEL`, `CANCEL_LABEL`, `CHANGED_TEXT`, `SAVE_SILENT_TEXT`, `WORDS_READING_TEXT`).

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test fields_vm`: FAIL to compile.
- [ ] **Step 4: Implement** `fields_vm.rs`. Nothing in it logs.
- [ ] **Step 5: Run** the test: pass. fmt, clippy.
- [ ] **Step 6: The full check**, then commit: `feat(app): the fields sheet's model: roles, categories and every stored override`.

---

### Task 8: The fields sheet, opened by `Edit fields…`

**Files:**
- Create: `crates/app/src/views/fields_sheet.rs` (`open`, the ids, the sheet), Modify: `crates/app/src/views/mod.rs` (`pub mod fields_sheet;`), `crates/app/src/views/tool_view.rs` (`TOOL_EDIT_FIELDS_ID`, the button in the heading row and its press; the module doc)
- Test: `crates/app/tests/fields_sheet.rs` (new), `crates/app/tests/fields_and_links_log.rs` (a step)

**Interfaces:**
- Consumes: Task 3's `VocabularyCommands` (through `ConnectionState::vocabulary_commands`) and `FakeVocabulary`, `ToolCommands::plugin_values` and `FakeTools::answer_values`; Task 7's model; `overlay::open_dialog`, `overlay::dropdown_menu`, `menu_entry`, `CommandSlot`, `answered`, `command_error_text`, `DAEMON_SILENT_TEXT`, `shown_runtime_line`, `runtime_shown_name`, `THIS_COMPUTER`, `ChromeState::set_status`, `StatusMessage::{info, error}`, `keys::without_enter`.
- Produces:
  ```rust
  // crates/app/src/views/tool_view.rs
  pub const TOOL_EDIT_FIELDS_ID: &str = "tool-edit-fields";
  // crates/app/src/views/fields_sheet.rs
  /// Opens the sheet for `request`'s resource: it reads the plugin's overrides, the
  /// daemon's vocabulary and, when the resource has a `status` field, that field's
  /// values, called in that order. Each lands on its own, given up on after the
  /// command timeout: the overrides draw the list, the entries and `Save` as soon
  /// as they answer, whatever the catalog does (Decision 2). Until the catalog
  /// answers, `field_rows` and `value_rows` are given an empty `Vocabulary`, so no
  /// role or category is offered, and a `Choose` or `NoneFits` cell is drawn empty.
  pub fn open(services: ShellServices, request: FieldsRequest, window: &mut Window, cx: &mut App);
  pub const FIELDS_SHEET_ID: &str = "fields-sheet";
  pub const FIELDS_SHEET_TITLE_ID: &str = "fields-sheet-title";
  pub const FIELDS_CONTEXT_ID: &str = "fields-sheet-context"; // the two lines, one element
  pub const FIELDS_STATE_ID: &str = "fields-sheet-state";     // reading, the overrides' failure, else the catalog's
  pub const FIELDS_WORDS_ID: &str = "fields-sheet-words";     // reading the roles and categories
  pub const FIELDS_VALUES_NOTE_ID: &str = "fields-sheet-values-note";
  pub const FIELDS_NO_ENTRIES_ID: &str = "fields-sheet-no-entries";
  pub const FIELDS_NOT_APPLIED_ID: &str = "fields-sheet-not-applied";
  pub const FIELDS_IN_PART_ID: &str = "fields-sheet-in-part";
  pub const FIELDS_REPLACES_ID: &str = "fields-sheet-replaces";
  pub const FIELDS_NOTE_ID: &str = "fields-sheet-note";       // a refusal, changed, silence
  pub const FIELDS_SAVE_ID: &str = "fields-sheet-save";
  pub const FIELDS_CANCEL_ID: &str = "fields-sheet-cancel";
  /// What the dialog keeps of the window's height outside the sheet (its margin above, its
  /// border and padding, the one-line title): the sheet is at most the window's height less
  /// this, read at each render; its body is the part that shrinks and scrolls.
  pub const FIELDS_SHEET_CHROME: f32 = 94.;
  pub fn fields_row_id(key: &str) -> ElementId;                    // "fields-row-<key>"
  pub fn fields_role_id(key: &str) -> ElementId;                   // "fields-role-<key>": the role, or its menu's button
  pub fn fields_role_choice_id(key: &str, role: &str) -> ElementId; // "fields-role-<key>-<role>"
  pub fn fields_category_id(index: usize) -> ElementId;            // "fields-category-<index>"
  pub fn fields_category_choice_id(index: usize, category: &str) -> ElementId;
  pub fn fields_entry_id(index: usize) -> ElementId;               // "fields-entry-<index>"
  pub fn fields_entry_remove_id(index: usize) -> ElementId;        // "fields-entry-remove-<index>"
  ```
  The sheet, 560 px wide:
  - **Above.** The title (one line, cut), the context lines and the state line (`READING_TEXT` until the overrides answer), the state line and the note each bounded to a share of the window's height (twelve in a hundred, from 48 to 120 px), scrolling past it, with a `…` mark as the box's last line when the sentence goes on.
  - **Once the overrides answer** (Decision 2), a body that shrinks and scrolls within the sheet's height (the window's height less `FIELDS_SHEET_CHROME`, `window.viewport_size()`, read at each render):
    - the caption `Fields` and a row per `field_rows` entry, each a group named `<label>: <key> · <type>, <role cell's text>`;
    - when the resource has a `status` field, its values caption and a row per `value_rows` entry, or `VALUES_UNREAD_TEXT` when that read failed;
    - the entries caption and `entry_rows` with `Remove`, or `None yet.`;
    - the `Not applied now` and `Applied in part` groups when they hold a sentence.
  - **The catalog's words.** While the catalog is read, a role or category given (by the plugin or the draft) is drawn as text and every other cell is drawn empty: no menu, no `No role`. `FIELDS_WORDS_ID` says `Reading the roles and categories…`. Once the catalog answers, the rows are made with its words and the menus (and Task 9's form) come.
  - **A failure.**
    - When the overrides read fails (an error, or no answer within the command timeout), the body and `Save` go, and `FIELDS_STATE_ID` says its sentence (`command_error_text`).
    - When the catalog read fails or passes that bound, the body stays as it is drawn while the catalog is read: the list with `Remove`, `Save`, and given roles and categories as text. It offers no role, category or form; `FIELDS_WORDS_ID` is gone; `FIELDS_STATE_ID` says the catalog's failure, in `command_error_text`'s words for an error and `DAEMON_SILENT_TEXT` ("The daemon did not answer", the app's sentence for a command not answered in time) for the bound.
    - The values read may fail alone.
  - **Below the body.** The replaces line, the note, `Cancel` and `Save`.
  - **The fields** are the model's when the overrides answer, kept for the sheet's life (Decision 9).
  - **`Save`** is on when the overrides answered, `FieldsDraft::changed()` holds, no save is out and no `Changed` came. A removal needs nothing of the catalog. It sends `save_plugin_vocabulary(plugin, draft.read().clone(), draft.to_send())` through a `CommandSlot` with the command timeout, and its outcome is Decision 8's.
  - **Closing.** As the monitor sheet: Enter saves nothing, an outside click closes nothing, Escape and `Cancel` close it except while a save is out.
  - **`Edit fields…`** is a ghost small button in the heading row, before `Close` in the bottom pane. It is drawn while the shell is connected, has vocabulary commands and holds the view's resource. Its press reads that at once and opens the sheet with the plugin's name (`plugin_name`) and the resource's label; when the condition no longer holds it opens nothing (a `debug` line).

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests** in `crates/app/tests/fields_sheet.rs`. The file's own helpers:
  - a connected offline shell in a 1200x1600 window, tall enough that every row a test presses is in view, with `tool_commands: Some(tools)` (a `FakeTools`, for the values), `vocabulary_commands: Some(vocab)` (a `FakeVocabulary`), `command_timeout: Some(TIMEOUT)` (`TIMEOUT` is 5 s), `github_status()` loaded and `github:issues` open; the shell's handles are `o.window`, `o.state`, `o.tools` and `o.vocab`;
  - the shown runtime named `build box`: a Workspace set through `services.meta`'s `set_workspace`, as `sign_ins_pane.rs`' `show_ssh_runtime` does, its runtime `Runtime::first_of(&id, Place::ThisComputer)` with `name: Some("build box".into())`;
  - `status_text` reads `ShellState::status_message()` (`StatusKind` from `smithagents_app::view_models`);
  - `opened_sheet(cx)` clicks `TOOL_EDIT_FIELDS_ID` and answers the three reads: an empty `PluginVocabulary`, `host_vocabulary()`, and the values `["open", "triaged"]`.

  Without a Workspace the first line reads `Runtime: This computer`.

```rust
#[gpui_kit::test]
fn edit_fields_opens_the_sheet_on_the_view_s_resource_and_names_its_runtime(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    assert_eq!(label_of(cx, o.window, FIELDS_SHEET_TITLE_ID).as_deref(), Some("Fields of Issues"));
    assert_eq!(label_of(cx, o.window, FIELDS_CONTEXT_ID).as_deref(),
        Some("Runtime: build box\nWhat you change here is kept by this runtime's daemon for GitHub. Another runtime keeps its own."));
    assert_eq!(o.vocab.sent()[..2], [VocabularyCall::Vocabulary { plugin: "github".into() }, VocabularyCall::HostVocabulary]);
    assert!(o.tools.calls.borrow().iter().any(|c| matches!(c, ToolCall::Values { field, .. } if field == "status")));
    assert_eq!(label_of(cx, o.window, fields_role_id("status")).as_deref(), Some("status"));
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(true), "nothing changed yet");
}

#[gpui_kit::test]
fn a_role_and_a_category_are_given_and_saved_whole(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, fields_category_id(3)); // "triaged", seen, not listed
    click(cx, o.window, fields_category_choice_id(3, "doing"));
    assert_eq!(label_of(cx, o.window, fields_entry_id(0)).as_deref(), Some("Role of author in issue: assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    let (plugin, expected, sent) = o.vocab.saves().pop().unwrap();
    assert_eq!((plugin.as_str(), expected), ("github", VocabularyOverrides::default()));
    assert_eq!(sent, overrides(json!({"resources": [{"kind": "issue",
        "fields": [{"key": "author", "role": "assignee"}],
        "values": [{"field": "status", "value": "triaged", "category": "doing"}]}]})));
    o.vocab.answer_save(Ok(VocabularySaved::Saved(PluginVocabulary { overrides: sent, ..Default::default() })));
    frame(cx, o.window);
    assert!(!dialog_open(cx, o.window));
    assert_eq!(status_text(cx, &o).as_deref(), Some("Saved the fields of Issues."));
}

#[gpui_kit::test]
fn a_save_the_daemon_could_not_fully_rebuild_closes_and_says_so(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    let sentence = "the overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them";
    o.vocab.answer_save(Ok(VocabularySaved::NotRebuilt(sentence.into())));
    frame(cx, o.window);
    assert!(!dialog_open(cx, o.window));
    let said = o.state.read_with(cx, |s, _| s.status_message());
    assert_eq!(said.as_ref().map(|m| m.text.as_str()), Some(not_rebuilt_text("Issues", sentence).as_str()));
    assert_eq!(said.map(|m| m.kind), Some(StatusKind::Error));
}

#[gpui_kit::test]
fn a_set_changed_meanwhile_is_said_and_save_stays_off(cx: &mut TestAppContext) {
    let o = opened_sheet(cx);
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    o.vocab.answer_save(Ok(VocabularySaved::Changed(PluginVocabulary::default())));
    frame(cx, o.window);
    assert!(dialog_open(cx, o.window));
    assert_eq!(label_of(cx, o.window, FIELDS_NOTE_ID).as_deref(), Some(CHANGED_TEXT));
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(true));
    click(cx, o.window, fields_role_id("labels"));
    click(cx, o.window, fields_role_choice_id("labels", "labels"));
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(true), "a further change does not turn it on");
    assert_eq!(o.vocab.saves().len(), 1);
}

#[gpui_kit::test]
fn a_refusal_and_silence_keep_the_sheet_and_what_was_typed(cx: &mut TestAppContext) {
    let o = opened_sheet(cx); // its command timeout is TIMEOUT (5 s), given in ShellOptions
    click(cx, o.window, fields_role_id("author"));
    click(cx, o.window, fields_role_choice_id("author", "assignee"));
    click(cx, o.window, FIELDS_SAVE_ID);
    // While it is out: Cancel and Escape close nothing, Save sends nothing.
    click(cx, o.window, FIELDS_CANCEL_ID);
    press(cx, o.window, "escape");
    click(cx, o.window, FIELDS_SAVE_ID);
    assert!(dialog_open(cx, o.window));
    assert_eq!(o.vocab.saves().len(), 1);
    let refusal = "resource \"issue\" field \"author\": another field has the role assignee";
    o.vocab.answer_save(Err(FakeTools::api_error(400, "invalid_vocabulary", refusal)));
    frame(cx, o.window);
    assert_eq!(label_of(cx, o.window, FIELDS_NOTE_ID).as_deref(), Some(refusal));
    assert_eq!(label_of(cx, o.window, fields_entry_id(0)).as_deref(), Some("Role of author in issue: assignee"));
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(false));
    click(cx, o.window, FIELDS_SAVE_ID);
    cx.executor().advance_clock(TIMEOUT + Duration::from_secs(1));
    frame(cx, o.window);
    assert_eq!(label_of(cx, o.window, FIELDS_NOTE_ID).as_deref(), Some(SAVE_SILENT_TEXT));
    assert_eq!(disabled(cx, o.window, FIELDS_SAVE_ID), Some(false), "a whole-set replace may be sent again");
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(o.vocab.saves().len(), 3);
    assert!(o.vocab.saves().iter().all(|(_, expected, _)| *expected == VocabularyOverrides::default()), "always over the set read");
}

#[gpui_kit::test]
fn a_stored_entry_of_a_resource_no_tool_shows_is_listed_with_its_sentence_and_removed(cx: &mut TestAppContext) {
    let gone = overrides(json!({"resources": [{"kind": "gone", "fields": [{"key": "a", "role": "body"}]}]}));
    let sentence = "resource \"gone\": the plugin declares no such resource";
    let o = opened_sheet_with(cx, PluginVocabulary { overrides: gone.clone(), not_honoured: vec![sentence.into()], notes: vec![] });
    assert_eq!(label_of(cx, o.window, fields_entry_id(0)).as_deref(), Some("Role of a in gone: body"));
    assert!(label_of(cx, o.window, FIELDS_NOT_APPLIED_ID).unwrap_or_default().contains(sentence));
    click(cx, o.window, fields_entry_remove_id(0));
    assert!(drawn(cx, o.window, FIELDS_NO_ENTRIES_ID));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(o.vocab.saves().pop().map(|(_, expected, sent)| (expected, sent)), Some((gone, VocabularyOverrides::default())));
}

#[gpui_kit::test]
fn a_read_that_fails_draws_no_editor(cx: &mut TestAppContext) {
    let o = sheet_asked(cx); // Edit fields… pressed; nothing answered yet
    assert_eq!(label_of(cx, o.window, FIELDS_STATE_ID).as_deref(), Some(READING_TEXT));
    o.vocab.answer_vocabulary(Err(FakeTools::api_error(404, "plugin_not_found", "no such plugin")));
    o.vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    o.tools.answer_values(Ok(ValuesPage { values: vec![], more: false }));
    frame(cx, o.window);
    assert_eq!(label_of(cx, o.window, FIELDS_STATE_ID).as_deref(), Some("no such plugin"));
    assert!(!drawn(cx, o.window, fields_row_id("author")));
    assert!(!drawn(cx, o.window, FIELDS_SAVE_ID));
    press(cx, o.window, "escape");
    let o = sheet_asked_again(cx, &o); // pressed again on the same shell
    o.vocab.answer_vocabulary(Ok(PluginVocabulary::default()));
    o.vocab.answer_host_vocabulary(Ok(host_vocabulary()));
    o.tools.answer_values(Err(FakeTools::api_error(500, "internal", "internal error")));
    frame(cx, o.window);
    assert!(drawn(cx, o.window, fields_row_id("author")));
    assert_eq!(label_of(cx, o.window, FIELDS_VALUES_NOTE_ID).as_deref(), Some(VALUES_UNREAD_TEXT));
}

#[gpui_kit::test]
fn a_catalog_that_fails_leaves_removals(cx: &mut TestAppContext) {
    let stored = overrides(json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let o = sheet_asked(cx);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary { overrides: stored.clone(), not_honoured: vec![], notes: vec![] }));
    o.vocab.answer_host_vocabulary(Err(FakeTools::api_error(500, "internal", "internal error")));
    o.tools.answer_values(Ok(ValuesPage { values: vec!["open".into(), "triaged".into()], more: false }));
    frame(cx, o.window);
    assert_eq!(label_of(cx, o.window, FIELDS_STATE_ID).as_deref(), Some("internal error"));
    assert!(!drawn(cx, o.window, FIELDS_WORDS_ID));
    assert_eq!(label_of(cx, o.window, fields_role_id("labels")), None, "no role offered");
    assert_eq!(label_of(cx, o.window, fields_category_id(3)), None, "no category offered for `triaged`");
    assert_eq!(label_of(cx, o.window, fields_role_id("author")).as_deref(), Some("assignee"), "a given role is text");
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(o.vocab.saves().pop().map(|(_, expected, sent)| (expected, sent)), Some((stored, VocabularyOverrides::default())));
}

#[gpui_kit::test]
fn a_catalog_that_stalls_past_the_bound_leaves_removals(cx: &mut TestAppContext) {
    let stored = overrides(json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let o = sheet_asked(cx);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary { overrides: stored.clone(), not_honoured: vec![], notes: vec![] }));
    o.tools.answer_values(Ok(ValuesPage { values: vec!["open".into(), "triaged".into()], more: false }));
    cx.executor().advance_clock(TIMEOUT + Duration::from_secs(1)); // the catalog never answers
    frame(cx, o.window);
    assert_eq!(label_of(cx, o.window, FIELDS_STATE_ID).as_deref(), Some(DAEMON_SILENT_TEXT));
    assert!(!drawn(cx, o.window, FIELDS_WORDS_ID));
    assert_eq!(label_of(cx, o.window, fields_role_id("labels")), None, "no role offered");
    assert_eq!(label_of(cx, o.window, fields_category_id(3)), None, "no category offered for `triaged`");
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(o.vocab.saves().len(), 1);
}

#[gpui_kit::test]
fn the_entries_can_be_removed_while_the_roles_are_still_read(cx: &mut TestAppContext) {
    // The catalog stalls (one plugin's command check): the overrides alone let a person remove.
    let stored = overrides(json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let o = sheet_asked(cx);
    o.vocab.answer_vocabulary(Ok(PluginVocabulary { overrides: stored.clone(), not_honoured: vec![], notes: vec![] }));
    o.tools.answer_values(Ok(ValuesPage { values: vec!["open".into(), "triaged".into()], more: false }));
    frame(cx, o.window);
    assert_eq!(label_of(cx, o.window, FIELDS_WORDS_ID).as_deref(), Some(WORDS_READING_TEXT));
    assert_eq!(label_of(cx, o.window, fields_role_id("labels")), None, "no menu, no text without the catalog");
    assert_eq!(label_of(cx, o.window, fields_category_id(3)), None, "no category offered for `triaged`");
    assert_eq!(label_of(cx, o.window, fields_role_id("status")).as_deref(), Some("status"), "a role given is text");
    click(cx, o.window, fields_entry_remove_id(0));
    click(cx, o.window, FIELDS_SAVE_ID);
    assert_eq!(o.vocab.saves().pop().map(|(_, expected, sent)| (expected, sent)), Some((stored, VocabularyOverrides::default())));
}

#[gpui_kit::test]
fn edit_fields_is_drawn_only_while_it_can_open(cx: &mut TestAppContext) {
    let o = shell_with_issues(cx, Connection::Connecting);
    assert!(!drawn(cx, o.window, TOOL_EDIT_FIELDS_ID));
    connect(cx, &o);
    assert!(drawn(cx, o.window, TOOL_EDIT_FIELDS_ID));
    assert!(x_of(cx, o.window, TOOL_EDIT_FIELDS_ID) < x_of(cx, o.window, TOOL_CLOSE_ID), "before Close");
    assert!(!drawn(cx, o.window, TOOL_ACTIONS_ID), "the toolbar row stays away");
    let mut status = github_status();
    status.resources.retain(|r| r.kind != "issue");
    let tools = status.tools.clone();
    o.state.update(cx, |s, cx| s.dispatch(Action::PluginsLoaded { plugins: vec![status], tools }, cx));
    frame(cx, o.window);
    assert!(!drawn(cx, o.window, TOOL_EDIT_FIELDS_ID), "the view's resource is gone");
}
```

  The helpers this block adds to the file: `opened_sheet_with(cx, vocabulary)` (`opened_sheet` with that answer); `sheet_asked(cx)` and `sheet_asked_again(cx, &o)` (the button pressed, nothing answered); `shell_with_issues(cx, connection)` and `connect(cx, &o)`; `x_of`, an element's left edge.

and, in `fields_and_links_log.rs`, a flow:
- open the sheet on a plugin whose read set holds a field labelled `SECRET-LABEL` with the key `secret_key`;
- give a role, then Save, and answer it with a refusal whose message is `SECRET-REFUSAL`;
- Save again and answer `Saved`.

The log holds `a plugin's overrides are sent`, `entries=`, `400`, `invalid_vocabulary`, and none of `NEVER` (which gains `SECRET-LABEL` and `secret_key`).

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test fields_sheet --test fields_and_links_log`: FAIL to compile (`fields_sheet`, `TOOL_EDIT_FIELDS_ID`).
- [ ] **Step 4: Implement** the sheet and the button, split into named helpers under the lint's function size (the body's three parts and the buttons each a function, as `monitor_sheet.rs` does).
- [ ] **Step 5: Run** the two, and `--test tools_pane --test save_as_monitor --test selection_bar --test tool_table`: pass. fmt, clippy.
- [ ] **Step 6: The full check**, then commit: `feat(app): Edit fields… on a tool's view: roles, categories and every override of the plugin on this runtime`.

---

### Task 9: Adding a field

**Files:**
- Modify: `crates/app/src/fields_vm.rs` (`add_field_form`, `FieldsDraft::add_field`, the problems' constants and the form's keys), `crates/app/src/views/fields_sheet.rs` (the `Add a field` group under the fields' rows: an `InputForm` and `Add field`; the added mark in a row's name)
- Test: `crates/app/tests/fields_vm.rs`, `crates/app/tests/fields_sheet.rs`, `crates/app/tests/fields_and_links_log.rs` (a step)

**Interfaces:**
- Consumes: `form_vm::{FormField, FieldKind, Choice, Problem, form_values}`, `InputForm::{with_entries, values, show_problems}`, `form_control_id`.
- Produces:
  ```rust
  // crates/app/src/fields_vm.rs
  pub const ADD_KEY: &str = "key";
  pub const ADD_LABEL: &str = "label";
  pub const ADD_TYPE: &str = "type";
  pub const ADD_ROLE: &str = "role";
  pub const ADD_CAPTION: &str = "Add a field";
  pub const ADD_BUTTON_LABEL: &str = "Add field";
  pub const ADDED_MARK: &str = "Added";
  /// The form: Key and Label (text, required), Type (a choice of the seven types an
  /// override may declare, required), Role (a choice of the daemon's role words, optional).
  pub fn add_field_form(vocabulary: &Vocabulary) -> Vec<FormField>;
  impl FieldsDraft {
      /// Adds the field `values` (the form's) describes to `kind`, after `fields` (the
      /// resource's, as the sheet shows them): or every problem, in the form's order,
      /// and nothing added. The checks: the key's form, not `id`, `title`, `url` or
      /// `updated_at`, not a key of a field shown; a label of at most 128 characters;
      /// a role whose types hold the type, held by no other field shown.
      pub fn add_field(&mut self, kind: &str, fields: &[FieldRowVm], vocabulary: &Vocabulary, values: &serde_json::Value) -> Result<(), Vec<Problem>>;
  }
  pub fn fields_add_id() -> ElementId;            // "fields-sheet-add", the group
  pub const FIELDS_ADD_BUTTON_ID: &str = "fields-sheet-add-field";
  ```
  The form is drawn only once the catalog has answered (Decision 2): this task adds to Task 8's `a_catalog_that_fails_leaves_removals`, `a_catalog_that_stalls_past_the_bound_leaves_removals` and `the_entries_can_be_removed_while_the_roles_are_still_read` the assertion `assert!(!drawn(cx, o.window, fields_add_id()), "no Add a field")`. An added field's row name ends with `, Added`. After `Add field` succeeds, the form is built again empty. The daemon still judges everything it judges (a label's hidden character, the 64 fields, the 8 filterable): its sentence comes at `Save`.

- [ ] **Step 1: Record the clippy count.**
- [ ] **Step 2: Write the failing tests.** In `fields_vm.rs`:

```rust
#[test]
fn a_field_is_added_with_its_role_or_every_problem_is_said() {
    let vocabulary = host_vocabulary();
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    let shown = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    let refused = draft.add_field("issue", &shown, &vocabulary,
        &json!({"key": "Team", "label": "x".repeat(129), "type": "number", "role": "assignee"})).unwrap_err();
    assert_eq!(refused.iter().map(|p| (p.key.as_str(), p.text.as_str())).collect::<Vec<_>>(), [
        ("key", "Use lower-case letters, digits and _, starting with a letter: at most 64."),
        ("label", "At most 128 characters."),
        ("role", "A field of this type cannot have this role."),
    ]);
    for (key, text) in [("title", "Every record has this field already."), ("author", "The resource has a field with this key.")] {
        let p = draft.add_field("issue", &shown, &vocabulary, &json!({"key": key, "label": "L", "type": "text"})).unwrap_err();
        assert_eq!(p[0].text, text);
    }
    let p = draft.add_field("issue", &shown, &vocabulary, &json!({"key": "team", "label": "Team", "type": "text", "role": "body"})).unwrap_err();
    assert_eq!(p[0].text, "Another field has this role.");
    draft.add_field("issue", &shown, &vocabulary, &json!({"key": "team", "label": "Team", "type": "text", "role": "assignee"})).unwrap();
    assert_eq!(draft.to_send(), overrides(json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text", "role": "assignee"}]}]})));
    let rows = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    assert_eq!(rows.last().map(|r| (r.key.as_str(), r.added, r.role.clone())), Some(("team", true, RoleCell::Given("assignee".into()))));
    draft.remove(&EntryId::Field { kind: "issue".into(), key: "team".into() });
    assert!(!draft.changed());
}
```

In `fields_sheet.rs`, `a_field_typed_into_the_form_is_added_listed_and_saved`: type `team`, `Team`, choose `text` and `assignee`, press `Add field`. The row `fields_row_id("team")` is named `Team: team · text, assignee, Added`; the entry reads `Field team of issue: Team, text, role assignee`; Save sends it. A refused add draws its problems under the boxes and adds nothing. In the log test: a field labelled `SECRET-LABEL` with key `secret_key` is typed, refused once (a bad key) and added: none of `NEVER` is logged.

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test fields_vm --test fields_sheet --test fields_and_links_log`: FAIL to compile.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** the three: pass. fmt, clippy.
- [ ] **Step 6: The full check**, then commit: `feat(app): a field the plugin does not declare, added from the fields sheet`.

---

### Task 10: The guide

**Files:**
- Modify: `docs/plugins.md`, `docs/workspaces.md`
- Test: `cargo test -p smithagents-app --test vocabulary`, `cargo test -p smithagents-server --test vocabulary`, `cargo test -p smithagents-plugin-protocol --test manifest --test monitors` (they read the guide's fenced blocks)

**Interfaces:** none.

- [ ] **Step 1: Write** in `docs/plugins.md`:
  - In "Overrides of the vocabulary", **Each daemon keeps its own.**: its last sentence becomes: the app edits them on the runtime shown, from a tool's `Edit fields…` ([in the app](#fields-and-links-in-the-app)), or the API.
  - After "Links to agents and intents", a section `### Fields and links in the app`:
    - **`Edit fields…`** is on each tool's view, while the app is connected to the runtime's daemon. It opens `Fields of <resource>` for the view's resource. Its first line names the runtime, and it says the overrides are kept by that runtime's daemon.
    - **Giving.** It gives a field with no role a role that fits its type and that no other field holds (`Give a role`). It gives each value of the `status` field without a category one (`Give a category`): the values the field lists and those its stored records hold, at most 200; a value no record holds yet cannot be given one in the app. It adds a field (`Add a field`: key, label, type, an optional role).
    - **Listing.** It lists every override this runtime's daemon keeps for the plugin, of every resource, with `Remove`, beside what the daemon does not apply now or applies in part, in the daemon's words. The list and `Remove` come as soon as the overrides are read; the role and category menus come with the daemon's words, which a plugin's command check can delay a few seconds.
    - **`Save` replaces the whole set.** When the sheet finds, at `Save`, that another app saved since it opened, it sends nothing and says so.
    - **After a save,** the table keeps its filter chips whose fields are still filterable, its selection and its marks, and reads its rows again. A chip on a field that is gone, or no longer filterable, goes; the table then lists from its first page, with nothing selected or marked. The record's detail shows the new fields. When the daemon could not rebuild every value, the status bar says so: the set is saved.
    - **Every app connected to the same daemon**, this one included, shows the new fields once the daemon tells it the plugin changed: the app reads the plugin's status again after each such event.
    - **`Open agent` and `Open intent`.** A record's detail asks the daemon what the record links to once it has stayed shown a moment, and asks again when an agent opens or closes or an intent is made, never at an agent's turn. One linked agent or intent is a button; several are a menu, newest first. `Open agent` opens its chat and `Open intent` its view, asking nothing first. Only agents and intents the app holds are offered, so a closed agent's button goes at once. "Start an agent from this branch…" starts the agent on a new branch, so that agent never links to the record.
  - In `## In the app`, the routes the app reads gain `GET /v1/plugins/{id}` (a plugin's status, again after each event that says the plugin changed), `GET` and `PUT /v1/plugins/{id}/vocabulary`, `GET /v1/plugins/{id}/resources/{kind}/links` and `GET /v1/catalog` (its `vocabulary`, when the fields sheet opens).
  - In "Not built yet", the item that begins "In the app: editing a plugin's overrides" becomes: "In the app: giving a field, a role or a category to a resource that no tool shows (its overrides are listed and removable from any of the plugin's tools); an agent's own list of the records that link to it; links between two plugins' records; and writing one set of overrides to every runtime of a Workspace at once."
- [ ] **Step 2: Write** in `docs/workspaces.md`: the bullet **Overrides of a plugin's vocabulary.** ends: "A new runtime has none: give them again with that runtime shown (a tool's `Edit fields…`), or through the API."
- [ ] **Step 3: Check the words**: no sentence says a Workspace runs anywhere or is on a machine; every example added is a fenced `json` block, never `toml` (`crates/plugin-protocol/tests/manifest.rs` expects exactly one `toml` block holding `host = "command"`, and `tests/monitors.rs` reads the `toml` blocks of `## Monitors and alerts`); no home path, personal name or private repository.
- [ ] **Step 4: Run** the four test commands: pass.
- [ ] **Step 5: The full check**, then commit: `docs(plugins): fields and links in the app`.

---

### Task 11: A `PUT` records its marks before it stores the overrides

**Files:**
- Modify: `crates/server/src/plugins/manager/vocabulary.rs` (`PluginManager::set_vocabulary`'s order; `Inner::rebuild_changed` split in two; `set_vocabulary`'s `# Errors`), `docs/plugins.md` (the routes paragraph of "Overrides of the vocabulary")
- Test: `crates/server/tests/plugin_manager.rs`:
  - `a_put_back_after_a_refused_mark_and_a_page_stored_meanwhile_rebuilds` becomes `a_refused_mark_stores_nothing_and_answers_the_store_s_error`;
  - `a_put_whose_mark_cannot_be_written_rebuilds_nothing_and_the_next_put_rebuilds`'s arm becomes `Err(ManagerError::Store(_))`; its other assertions hold (nothing rebuilt; the next `PUT`, the trigger dropped, rebuilds and keeps the cursor);
  - new: fix-list 53's road, and a mark written then a refused row.

**Interfaces:**
- Consumes: `mark_unfinished`, `unfinished_mark`, `stored_schema`, `split_schema`, `Store::{sync_state, set_plugin_vocabulary, rebuild_values, record_schema}`, `Effective`, `Managed::{is_unreadable, swap_effective}`, the tests' `file_store` (its `exec` on the state database and `cache_exec` on the cache's), `env_on`, `REFUSE_THE_MARK`, `start_with_many_risky_issues_changing`, `start_risky_issues`, `found_by_risk`, `items_holding`, `RISK`, `issue_schema_unfinished`, `issue_schema_with_risk`, `daemon_log_lines`, `logs`.
- Produces:
  ```rust
  /// One resource whose stored values a `PUT` rebuilds, as planned before anything is stored.
  struct Planned { kind: String, wanted: String, marked: bool }
  impl Inner {
      /// Under `sync_writes` (the caller holds it and `config_writes`): each resource of
      /// the plugin's own manifest whose stored schema, or the mark kept in memory, is not
      /// what `effective` wants ([`stored_schema`]). Where the stored schema begins with the
      /// plugin's own fingerprint, its unfinished mark is recorded here, before the row.
      /// A plugin whose stored state could not be read plans nothing.
      /// # Errors
      /// The store's error of the first read or mark that fails; the marks recorded
      /// before it stay (each makes the next `PUT` or start rebuild values that are as they were).
      async fn mark_changed(&self, plugin: &Managed, effective: &Effective) -> Result<Vec<Planned>, StoreError>;
      /// Rebuilds each planned resource's values under `effective`, records its schema
      /// where it was marked, then swaps `effective` in. A failure is logged and counted.
      async fn rebuild_planned(&self, plugin: &Managed, planned: Vec<Planned>, effective: Effective) -> Rebuilt;
  }
  ```
  `set_vocabulary` becomes:
  1. The plugin; `check`.
  2. Take `config_writes`; build the `Effective`; take `sync_writes`.
  3. `mark_changed`. Its error returns `ManagerError::Store`, with no log line of its own: the route logs the store's error, as for every refusing store (`log_failed`'s sentence, "cannot rebuild … the next start tries again", would be false here). Nothing is stored, swapped or published, and the earlier set is still the one served.
  4. `store_row`. Its error returns `ManagerError::Store` too.
  5. `rebuild_planned`; release `sync_writes`; publish `plugin_updated`; the `info` line; `VocabularyNotRebuilt` when a rebuild failed.

  The start's road (`apply_declaration` and its own mark) does not change.

- [ ] **Step 1: Record the clippy count of `smithagents-server`.** Read `vocabulary.rs` whole and the four tests of a refused mark in `plugin_manager.rs` before any edit.
- [ ] **Step 2: Write the failing tests:**

```rust
#[tokio::test]
async fn a_refused_mark_stores_nothing_and_answers_the_store_s_error() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let changed = Arc::new(AtomicBool::new(false));
    let m = start_with_many_risky_issues_changing(&env, changed.clone()).await;
    let o1: VocabularyOverrides = serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));
    fs.cache_exec(REFUSE_THE_MARK).await;
    match m.set_vocabulary("typed", VocabularyOverrides::default()).await {
        Err(ManagerError::Store(_)) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(m.vocabulary("typed").unwrap_or_else(|e| panic!("{e}")).overrides, o1, "nothing stored");
    changed.store(true, Ordering::SeqCst);
    env.advance(secs(61)).await;
    m.run_due().await;
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 600, "the page is indexed by the set still stored");
    fs.cache_exec("DROP TRIGGER refuse_mark").await;
    m.set_vocabulary("typed", o1).await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(found_by_risk(&m).await, 600);
}

#[tokio::test]
async fn two_refused_marks_with_a_page_between_then_a_restart_leave_the_values_as_the_stored_set_reads_them() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let changed = Arc::new(AtomicBool::new(false));
    let m = start_with_many_risky_issues_changing(&env, changed.clone()).await;
    let o1: VocabularyOverrides = serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));
    fs.cache_exec(REFUSE_THE_MARK).await;
    for _ in 0..2 {
        assert!(matches!(m.set_vocabulary("typed", VocabularyOverrides::default()).await, Err(ManagerError::Store(_))));
        changed.store(true, Ordering::SeqCst);
        env.advance(secs(61)).await;
        m.run_due().await;
    }
    m.shutdown().await;
    fs.cache_exec("DROP TRIGGER refuse_mark").await;
    let m = start_risky_issues(&env, changed.clone()).await;
    assert_eq!(m.vocabulary("typed").unwrap_or_else(|e| panic!("{e}")).overrides, o1, "the row was never replaced");
    assert_eq!(found_by_risk(&m).await, 600, "every risky issue is found by the set the row holds");
    assert!(!daemon_log_lines().iter().any(|l| l.to_lowercase().contains("sekrit")));
}

#[tokio::test]
async fn a_mark_written_then_a_refused_row_leaves_the_stored_set_and_its_values() {
    logs();
    let fs = file_store().await;
    let env = env_on(fs.store.clone());
    let changed = Arc::new(AtomicBool::new(false));
    let m = start_with_many_risky_issues_changing(&env, changed.clone()).await;
    let o1: VocabularyOverrides = serde_json::from_str(RISK).unwrap_or_else(|e| panic!("cannot read RISK: {e}"));
    assert_eq!(found_by_risk(&m).await, 600);
    // A PUT of `{}` deletes the row: refused, after the mark was written.
    fs.exec("CREATE TRIGGER refuse_row BEFORE DELETE ON plugin_vocabulary BEGIN SELECT RAISE(ABORT, 'refused for a test'); END").await;
    assert!(matches!(m.set_vocabulary("typed", VocabularyOverrides::default()).await, Err(ManagerError::Store(_))));
    assert_eq!(m.vocabulary("typed").unwrap_or_else(|e| panic!("{e}")).overrides, o1);
    let state = env.store.sync_state("typed", "issue").await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(state.schema, Some(issue_schema_unfinished()), "marked, so no set equals it");
    changed.store(true, Ordering::SeqCst);
    env.advance(secs(61)).await;
    m.run_due().await;
    assert_eq!(fs.items_holding("typed", "issue", "risk").await, 600, "pages keep the stored set");
    m.shutdown().await;
    fs.exec("DROP TRIGGER refuse_row").await;
    let m = start_risky_issues(&env, changed.clone()).await;
    let state = env.store.sync_state("typed", "issue").await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(state.schema, Some(issue_schema_with_risk()));
    assert_eq!(found_by_risk(&m).await, 600);
}
```

  `PluginManager::vocabulary` is synchronous (`fn vocabulary(&self, id: &str) -> Result<PluginVocabulary, ManagerError>`); the first test reads it the same way (`m.vocabulary("typed").unwrap_or_else(|e| panic!("{e}"))`, not `.await`).

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-server --test plugin_manager mark`: the refused-mark tests fail on `VocabularyNotRebuilt` where `Store` is wanted, and the refused row's on the schema left as it was.
- [ ] **Step 4: Implement** the order and the two functions, and change `a_put_whose_mark_cannot_be_written_rebuilds_nothing_and_the_next_put_rebuilds`'s arm to `Err(ManagerError::Store(_))`; every other test of a mark keeps passing (`a_put_whose_final_schema_cannot_be_recorded_keeps_the_mark_and_a_put_back_rebuilds`, `a_put_back_after_a_start_whose_mark_was_refused_and_a_page_stored_meanwhile_rebuilds`, `a_start_whose_mark_cannot_be_written_rebuilds_nothing_and_the_next_start_rebuilds`).
- [ ] **Step 5: Write** in `docs/plugins.md`, in the routes paragraph: "a refused write to the store answers `internal` (500), and then nothing was stored"; `vocabulary_not_rebuilt` keeps its sentence.
- [ ] **Step 6: Run** `cargo test -p smithagents-server --test plugin_manager --test plugin_api --test vocabulary`: pass. fmt, clippy.
- [ ] **Step 7: The full check**, then commit: `fix(server): a PUT of overrides records its marks before the row, so a refused mark stores nothing`.

## After the last task

- No wire file, migration or `PROTOCOL` to set again at the merge.
- Whichever of this plan and A3's plan 4a merges second keeps both sides of each hunk of "Files shared with other branches", and gives A3's hand-written `Debug` of `HostAction` the arms `OpenAgent { agents }` and `OpenIntent { intents }` (their counts only).
