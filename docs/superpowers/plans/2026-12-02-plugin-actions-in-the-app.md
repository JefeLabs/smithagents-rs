# Plugin Actions in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-03.** All twelve tasks are built, each reviewed on its own, and the branch was reviewed whole in two parts (what may be approved; what may be started and what is said): no Critical finding. The fix wave logs a fixed kind for every start and listing error (never an address or an error's text), gives each failed run its own notice, refuses a whole number past `i64`, makes the sheet say why Approve is off, and drops at a connect a run held as awaiting that neither listing names. What differs from the tasks as written: a notification may show a record's title in the window (the log never holds it); a press acts only on the record and action drawn; Enter on a toolbar or record button presses it (it opens a question or a form, or starts a run the daemon plans).

**Goal:** The app offers a plugin's actions where their records are (a record's detail, a table's selection, a tool's toolbar), asks for their inputs in one form, shows each plan the daemon proposes in an approval sheet that approves exactly what it showed, lists every run in a built-in tool, "Changes", and says how each run ended.

**Architecture:** Nothing of the daemon, the wire or the database changes: the app uses the seven run routes through the client's calls as they are. The model gains the runs of the shown runtime's daemon (`ActionRunsModel`, GPUI-free), fed by two listings at each connect, by `action_run_updated` and by each command's answer. Five GPUI-free view models hold every rule and every sentence (what a run says, what a sheet shows and may approve, what a form sends, which actions apply where); the views draw them: the Changes view in the bottom pane, the approval sheet and the action's form as dialogs, a row of plugin actions in the Record panel, and a selection bar and a toolbar in a tool's view. One non-visual entity (`ActionRunsWatch`) reads the runs at connect and turns the model's news into notifications; one (`ActionStarter`) carries a press to a started run, asking first for a local action.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (pinned `=0.11.0`; headless `#[gpui_kit::test]`); serde_json; chrono; tracing; `futures` channels as the app's other views use them. No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`: sections 4.6 ("Actions", read it whole before any task), 4.10, 4.11, plan 3 of section 7, and section 9. What the daemon answers, word for word, is the guide's `## Actions` and `## The API` in `docs/plugins.md`. The first plan of the two, built and merged: `docs/superpowers/plans/2026-11-30-plugin-actions.md` (its status note, its Scope's last paragraph, its Decision 13).

**Where it starts.** `main` at `5b3dd8e` or later ("plugin actions, the daemon's side" merged). No migration and no `smithagents_core::PROTOCOL` change: a task that finds it needs one stops and reports BLOCKED.

## Scope

In this plan: the runs in the model; the run commands of the link; the "Changes" tool; the approval sheet for one run and for a batch, a conflict's new plan included; the form renderer for an action's inputs (written to be used for plugin settings later, and used only for actions here); a plugin's actions on a record's detail, on a table's selection (with the marks a selection needs) and in a tool's toolbar; notifications from `action_run_updated`; the guide.

Buttons wrap onto more lines where the design (4.11) has a menu for the actions that do not fit: a departure, listed under the guide's "Not built yet".

Not in this plan: the command line of a local action shown before it runs (the daemon gives an action's binding to no client; the line is in Changes once the run exists); a menu for the actions that do not fit a row; a filter or a sort in Changes; a run's inputs shown back (only `GET /v1/action-runs/{id}` gives them, and the plan shown holds what is sent); a "try again" of any kind; a notification of the operating system; plugin settings screens; agents or monitors proposing runs; pruning runs.

## Global Constraints

**Words and the repository**
- The product is SmithAgents; its older name is never used. A **Workspace** is the grouping made in this app, never a "Space"; it never "runs on", "is on" or "moves to" a machine. Where agents and a daemon run is a **runtime**; a daemon is never called a runtime and is named through its runtime ("the daemon on build box"). A plugin's command-line program is a **command**; a **tool** is an entry on the icon rail. An **action** is what a plugin declares; a **run** is one carrying-out of it; a **host action** is the product's own (`Create an intent from this…`, `Start an agent from this branch…`) and is left exactly as built.
- **A run belongs to one daemon: the shown runtime's.** The model that holds the runs is the shell's, and a shell shows one runtime. Nothing here lists, counts or approves runs of two daemons together, and Changes says whose runs it lists.
- Two vocabulary tests read `crates/app/src` and `docs/*.md` (`crates/app/tests/vocabulary.rs` and the daemon's): every comment, doc, sentence and guide line a task writes passes them. Test files are not read by them; write them to the same rule.
- **Every sentence a person reads is one of three:** the daemon's, shown as it gave it (through `crate::tools_vm::shown_text`, which cuts nothing the daemon kept: a run's error and an outcome's message at `MAX_SHOWN_MESSAGE_CHARS`, 1,024; a title, a summary, a detail and a header's value at `smithagents_core::action::MAX_LINE_CHARS`, 200); a plugin's own label; or a constant or function of this plan's view models, quoted in the task that owns it. An implementer composes none. A refusal's sentence is `crate::view_models::command_error_text` of the error through `shown_text` at 1,024: the daemon's message when it sent one.
- The repository is public: no personal name, email, token, home-directory path or private repository name in code, tests, fixtures, comments, docs or commit messages. Made-up values that look made up: `octo-org/widgets`, `#7`, `api.example.invalid`, `s3cr3t-action-value`, `/path/to/project`.
- `unsafe` stays forbidden. Plain English in comments and docs, in the voice of the code around them. No colour is written anywhere: tokens through `crate::theme_adapter::token_paint` and `region_paint`.

**Hard rules**
- Work only in the worktree and on the branch the coordinator names. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or `git stash` in any form. Never install system software or run a global `rustup update`. Never stop or signal a process you did not start; never read or write the real `~/.smithagents` or the app's real home; never launch the app. This computer has the real `claude`, `agy`, `codex`, `mise`, `node`, `gh` and `ssh`: never run one, also not with `--version`.
- **Nothing is sent or run without the owner's approval of exactly what was shown.** The sheet draws a copy of each run taken when it opened (`Shown`, Task 4) and never swaps it by itself. Approve sends each run's `plan_digest` from that copy, and only while the model's run still holds that very digest and awaits a decision. When the model's plan differs (a conflict, an event, another client), Approve is not offered until the person presses `Show the new plan`, which takes a new copy. No other code path calls `approve_action_run` or `approve_action_batch`.
- **Approve is never the default, and Enter never activates it.** When the sheet opens the focus is on `Close`. Enter and Escape, with the focus on `Close`, on nothing or anywhere else in the sheet, close it and approve nothing. The kit's `Button` is clicked by Enter and by Space when it has the focus: Approve, the sheet's cancel button, a form's submit button (`Review plan…`, `Run`) and a question's confirm button for a local action each stop an Enter keystroke before it reaches the button (`on_key_down`), so with the focus on one of them Enter does nothing, and only a click, or Space once the person moved the focus there, goes ahead. `Show the new plan` is drawn at the top of the sheet, never where Approve is. The footer's three buttons never move: each is always drawn, and disabled when it is not offered.
- **An approval is offered only for a plan the app drew whole and as it is sent** (`PlanVm::whole` and `PlanVm::as_sent`, Task 4). A plan with more members or longer texts than the app's bounds says so and has no Approve. A plan the daemon flags `hidden_characters` (what is shown of a header, a body, an argument or the folder is not what is sent) says so and has no Approve in the app (decision 118): it can be cancelled here, or approved through the API. A body cut at 8 KiB keeps Approve: its whole size is said.
- **Nothing offers to repeat a run.** No control is named "Try again", "Retry" or "Run again" for a run or a start. A run that ended any way but `done` after something was handed over (`requests_sent` above 0, or a command that started) says so and says to look first (`handed_over_text`, Task 3). A start or an approval that got no answer says where to look before doing it again.
- **A local action asks first** (decision 116, which overrules design 4.6 and the first plan's Decision 13). The daemon approves a local run in the moment it is proposed, so the app asks before it calls the start route, once: an action with no inputs through a question (`views/question.rs`: `Cancel` focused, Enter and Escape are `Cancel`), an action with inputs through its form, whose button reads `Run`. Both say the action, the plugin, each record and the inputs given, and end with `local_runs_text` (Task 8). The command line is not known before the start (no route gives a binding's line); it is in Changes once the run exists. A remote action's press starts only a plan: the daemon proposes, and nothing is sent before the sheet's Approve.
- **The app never shows a credential.** A plan names one by the header the daemon fills and the key of each secret; the sheet shows those two and nothing else of it.
- **The app's log** (every `tracing` line of `crates/app`) never holds a record's title or id, an input's key's value or anything typed, a plan's summary, detail, path, header, body or argument, an outcome's message or a run's error, a plugin's label or name, a runtime's or a Workspace's name, a destination or a folder. A line about a run may hold its run id, batch id, plugin id, action id, state and a count. A refusal is logged by its status and code only (as `views/record_pane/actions.rs` does). Held by `crates/app/tests/actions_log.rs` (Task 5 makes it; Tasks 6, 8, 9, 10 and 11 each add their steps to its one test).
- **Files other builds edit at the same time** (`feat/remote-runtimes`, then the plan "several runtimes in a Workspace"): this plan edits **none** of `crates/app/src/app_root.rs`, `app_root/`, `shell_state.rs`, `view_models.rs`, `app_state.rs`, `link.rs`, `workspaces.rs`, `workspace_vm.rs`, `views/banner.rs`, `views/workspaces/`. It reads them (`ShellState::tool_commands`, `command_timeout`, `runtime_name`, `model`, `dispatch`, `set_status`, `now`, `shared_native_theme`). Where it adds to a file another build also edits, it adds in place and reorders or reformats nothing, and theirs is kept: `crates/app/src/lib.rs` (one `pub mod` line each, in alphabetical place), `crates/app/src/model.rs` (new `Action` variants after the last one; new arms after the last arm of a `match`; one field and one accessor), `crates/app/tests/common/mod.rs` (one `pub mod` line), `crates/app/tests/link.rs` (one test, at the end), `docs/plugins.md` (each edit in place, nothing reflowed).
- **`crates/app/src/shell.rs`** is built on by the plan after this one too (the Runtime selector under the Workspace card), which merges with this plan. This plan adds to exactly these of its functions, and to nothing else in the file: `Shell::new` (three fields, one subscription, one `observe_in`), `select_tool`, `bottom_pane_shown`, `shown_tools`, `show_bottom_tool`, `close_bottom_pane`, `render` (the bottom pane's view, and `rail(..)`'s arguments); and it adds two methods, `select_changes` and `changes_shown`.

**Tests**
- Pure view-model tests, and headless app tests (`#[gpui_kit::test]`, `gpui_kit::test::{TestWindowExt, TestQueryExt, TestEventExt}`) with an offline shell whose tool commands are `common::tools::FakeTools` and whose clock is fixed, as `crates/app/tests/record_pane.rs` opens one (`open_shell_options`, `ShellOptions::tool_commands`, `ShellOptions::clock`, `ShellOptions::command_timeout`). A wait is `cx.run_until_parked()` or `cx.executor().advance_clock(..)`, never a sleep.
- The one test that starts a daemon (Task 2) uses `crates/app/tests/link.rs`'s own `connected(&home)` unchanged: `TestHome`, `daemon_bin()`, `--claude-bin` at `fake_claude()` and `no_agy_or_codex(home.path())`. A test that needs arguments of its own appends them, never replaces them.
- No test runs a real `gh`, `claude`, `agy`, `codex`, `mise`, `node` or `ssh`, reaches the network beyond loopback, reads the real `~/.smithagents`, captures the screen, lists windows, opens a native dialog or launches the app. No notification is delivered to the operating system: `Notification` keeps its default delivery, and `.system()` and `.in_app_and_system()` are never called.
- A kit name is imported one by one in a test file (a glob import would shadow `#[test]`).
- **A test whose body is given here as comments is a test the implementer writes in full**, each comment an assertion or a step. A task that leaves one as a comment is not done, and a reviewer rejects it.

**The kit.** `gpui-kit` is pinned; before using a part of it a task has not used in this tree (a `Dialog` through `WindowExt::open_dialog`, `Checkbox`), the implementer reads that part's source in the Cargo registry folder (`gpui-component-0.11.0/src/window_ext.rs`, `dialog/dialog.rs`, `checkbox.rs`) and follows what `crates/app/src/views/question.rs` already does with an alert dialog: persistent entities are made before the dialog opens, the first focus is set only on the builder's first run, and `on_ok` (what Enter runs) never goes ahead.

**The full check**
- From the worktree's root, last before each task's commit, in the foreground with the longest timeout available: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It takes its turn by itself: `GATE BUSY` (exit 75) means run the very same command again at once. Judge it by `cargo test`'s exit 0 and the clippy, fmt and themegen exits, never by pass counts. No test is known to be flaky: a failing test is real until shown otherwise. Three unclean runs in a row: stop and report BLOCKED.
- One commit per task, in the style of `git log` (`feat(app): …`, `docs: …`), with a body that says what changed and why, ending with the co-author trailer your session gives.

**The daemon's answers this plan reads** (exact; `docs/plugins.md` has the rest)

| What | Value |
|---|---|
| A run awaits a decision | `ActionRun::approvable()`: `awaits_decision` and state `proposed` or `conflict` |
| A run is open | `ActionRun::is_open()`: `proposed`, `running`, or a `conflict` that awaits a decision |
| A run can be cancelled | `ActionRun::cancellable()`: open and not `running` |
| A listing | newest proposal first; `limit` 1 to 200; `approved=false` the runs that await a decision; `before=<run id>` the runs after it; a short page is not the end, an empty one is |
| Approve one | `approve_action_run(id, plan_digest)`: 409 `plan_changed` (`the plan is not the one shown: read the run again and approve what it shows`), 409 `not_approvable`, `plugin_disabled` |
| Approve a batch | `approve_action_batch(id, runs)`: exactly the runs named, all or none; the first refusal is the answer |
| Start | `start_action_runs(plugin, action, StartRunsRequest { resource, targets, inputs })`: one run per target in the order named; refused whole with `invalid_targets`, `invalid_inputs`, `record_not_found`, `action_in_progress` (`a run of this action on one of these records has not ended`), `plugin_disabled`, `invalid_settings`; a start is not idempotent |
| A selection | 1 to 50 records |
| A body shown | its first 8 KiB as `RequestBody::text`, its whole size as `size`; cut exactly when `size` is over 8,192 |
| `hidden_characters` | showing changed a header's value or the body's text (a request), or an argument or the folder (a command) |

## Review Focus

1. **A plan that changes while its sheet is open.** An event or another client gives the run a new plan and digest while the person reads the old one: the sheet keeps drawing what it showed, says the plan changed, offers no Approve, and after `Show the new plan` approves with the new digest only (Task 4 `approvals_name_the_digest_that_was_shown_and_nothing_once_a_plan_changed`; Task 5 `a_plan_that_changes_while_the_sheet_is_open_is_not_approved_until_it_is_shown`).
2. **Keys and second presses.** Enter and Escape never approve, also with the focus on Approve itself (Tab, then Enter: nothing is sent; Space: sent once); the same holds for a form's `Run` and a question's confirm; a second press while an approval waits sends nothing more; an approval that got no answer says to look before approving again and sends nothing by itself (Task 5 `enter_and_escape_never_approve`, `enter_on_a_focused_approve_or_cancel_does_nothing_and_space_goes_ahead`, `an_approval_that_waits_is_sent_once`, `an_approval_with_no_answer_says_where_to_look`; Task 9 `enter_on_the_focused_submit_button_starts_nothing`).
3. **What cannot be shown as it is sent.** A body past 8 KiB, hidden characters, and a plan larger than the app draws are each said in words; the last two have no Approve, the first keeps it (Task 4 `a_plan_is_drawn_whole_or_says_it_is_not`, `a_cut_body_keeps_its_approval_and_hidden_characters_lose_it`; Task 5 `a_cut_body_is_said_and_approvable_and_hidden_characters_or_a_plan_not_whole_are_not`).
4. **A run that may have done something.** A run that failed, was refused, met a conflict or was cut off after a request was handed over or a command started says so and says to look first, and nothing offers to repeat it; a start with no answer says to look in Changes; a local action never runs from one press (Task 3 `a_run_that_handed_something_over_says_to_look_first`; Task 8 `a_local_action_asks_first_and_cancel_starts_nothing`, `a_start_with_no_answer_says_where_to_look`; Task 9 `a_start_with_no_answer_disables_the_forms_button`).
5. **What a person typed.** A refused start keeps the form open with the daemon's sentence and every value typed; an action already open on the record opens that run's sheet and no form; a click outside the form does not close it; nothing typed, and no plugin's label, reaches the log (Task 9 `a_refused_start_keeps_the_form_and_what_was_typed`, `an_open_run_of_the_action_opens_its_sheet_and_no_form`, `a_click_outside_the_form_keeps_it`; `crates/app/tests/actions_log.rs`).

## Decisions made while planning

Each: what, why, what it costs if wrong.

1. **The run commands join `ToolCommands`** (`crates/app/src/link/tools.rs`), not a trait of their own. Why: a trait of its own needs a field, a getter and a setter in `shell_state.rs` and a member of `ShellOptions`, in a file two other builds edit; `ToolCommands` is already "what a tool's view and a record's detail send". Cost: one trait with thirteen calls; splitting it later is mechanical.
2. **The runs are read at connect by a view-layer entity** (`ActionRunsWatch`, made by the shell), not inside `link.rs`'s connect: two listings through `ToolCommands` once the model says `Connected` (`approved=false`, and the newest 200), then `Action::ActionRunsLoaded`. Why: `link.rs` stays untouched; the reads cannot fail a connect. Cost: the runs arrive a moment after `Connected`; Changes says `Loading…` until then.
3. **The model keeps what it was told and merges by `updated_at`** (a copy replaces the one held only when its `updated_at` is later); a failed read at connect drops everything (`ActionRunsUnknown`). No cap: a session adds a run only when a person starts one or asks for an older page. Cost: memory grows with a very long session.
4. **Changes is a list, not the generic table**: rows newest first, one button per row that opens the sheet, `Show older` reading the next page of 50 with `before=`. No filter, no sort. Why: the generic table reads a plugin's resource; a run is not one yet (design 4.12 says it may become one). Cost: Changes is redone when the product's own records join the catalog.
5. **Changes opens in the bottom pane without being saved as its tool.** `app-state.json`'s `bottom_tool` takes only a `<plugin>:<tool>` id and its file is another build's; the shell keeps "the bottom pane shows Changes" in memory, and the saved plugin tool comes back at the next launch. The layout file still saves that the bottom pane is open, so an app quit with Changes shown opens its saved plugin tool in the pane at the next launch (none saved: the pane is not drawn). Cost: Changes is not reopened by itself.
6. **One sheet for one run and for a batch, and it is also a run's detail.** A run that awaits no decision opens the same sheet with no Approve: its plan as shown, its history, how it ended. Why: the design's "record of a run is also the audit entry" needs a place, and a second view would draw the same plan.
7. **Closing the sheet leaves the run awaiting** (24 hours, the daemon's rule); `Cancel run` is a button of its own. Why: Escape must neither approve nor cancel. Cost: a proposal left behind holds its record; pressing the action again on that record opens the waiting run's sheet (Decision 9).
8. **A remote action's press starts planning at once** (after its form, when it has inputs): a proposal changes nothing, and the sheet is the decision. **A local action asks first** (Global Constraints; decision 116). A local action's start opens no sheet: a notification says it started, its ending is a notification, and its command line is in Changes.
9. **Before a form opens, the app looks for an open run of that action on that record** in the model: with one record and such a run, its sheet opens; with several records and any such run, a notification says so and nothing starts. Why: the daemon refuses such a start whole (`action_in_progress`), after the person typed. A run the model does not hold is still refused by the daemon, and the form then stays open with its sentence.
10. **A record's detail offers the plugin's actions of scope `row` and of scope `selection`** that apply to its resource (a selection of one), in a row of their own under the host actions' row; the selection bar offers scope `selection`; a tool's toolbar offers scope `resource` for the view's resource, then the plugin's own (no `applies_to`), each of the two groups in the manifest's order. Buttons wrap onto more lines; no overflow menu (a departure from design 4.11). Every action's label ends in `…`: each opens something first (a sheet, a form or a question).
11. **Actions are offered only while their plugin is `ready`**, and only with an effect and a scope this app knows (`remote`, `local`; `row`, `selection`, `resource`). An input of a type this app does not know is said in the form, which then cannot be submitted. Why: no silent fallback (the design's anti-goal).
12. **Marks for a selection**: a checkbox in the first cell of each record row (not of child rows), only while the view's resource has an action of scope `selection`; Space on the selected row toggles it; at most 50; cleared when the table starts over (a sort, a filter, a retry), and a mark whose record the table no longer holds is dropped. Why: an action must never apply to a record the person cannot see.
13. **Notifications** are the window's own (never the operating system's): one when a run the app knew as open ends, and one when a run's plan changed after its approval. A cancel the person pressed (no error) notifies nothing. Of one batch at most five `done` notices are shown, then one count; a notice that says to look first stays until it is closed. A newly proposed run notifies nothing: the app's own opens its sheet, and any other shows as the mark on the rail's Changes button.
14. **The views put a command's answer into the model themselves** (`Action::ActionRunsUpserted`), and `DaemonLink`'s seven calls only pass through. Why: the sheet draws from the model the moment a start answers, in a headless test as in the app.
15. **The form sends "no value" by leaving the key out**: an empty text box of any kind, no choice, no tag. A checkbox always sends `true` or `false`. The daemon is the judge of every other rule, and its `invalid_inputs` sentence is shown in the form as given.

16. **A plan with hidden characters cannot be approved in the app** (decision 118): what the sheet shows of it is not what is sent, so the sheet says so and offers the cancel button only. A body cut at 8 KiB can be approved: its size is said, and the digest binds every byte. Cost: a plan whose header holds a stray control character is approved through the API or not at all.

**Ruled after the pre-flight scan (2026-12-02)**
- F1, decision 116: a local action asks first, before the start route is called (a question, or its form's `Run`); the text names the action, the plugin, the records and the inputs and ends with `local_runs_text`; the command line is shown after the start, in Changes.
- F2: no status-bar line for a start; `<label> started` is a notification; the log test presses a local action labelled `Zebra-label-41`.
- W1, W5: Enter never activates Approve, the cancel button, a form's submit or a question's confirm; Space and a click do; tests Tab to each.
- W2: `select_tool` takes a tool as shown only while Changes is not; the test asserts the tool's table is drawn.
- W3: seven more element ids in the sheet; the tests that read them are written out.
- W4, decision 118: Decision 16.
- S1: at most five `done` notices of one batch, then one `and <n> more, in Changes`. S2: `SENTENCE_BREAK`. S3: the footer's buttons never move. S4: an answer that comes after the sheet closed is a notification. S5: a line of its own for "not connected". S6: a read that fails after no answer says so and leaves no Approve. S6b: a click outside the form does not close it.
- S7: the former Task 8 is Tasks 8 and 9 (twelve tasks). S8: the toolbar's order. S9: `REMOTE_FORM_NOTE` says "changed". S10: the guide's two wrapped sentences, and "the open Workspace's runtime". S11: each view observes its starter. S12: Decision 5. S13: a form's and a question's text names the records. S14: the batch's cancel label. S15: Global Constraints, Tests. S16: a notice that says to look first stays. S17: a marker type for each family of notices.
- Decision 3's merge: an equal `updated_at` keeps the copy held.
- `shell.rs`: the functions this plan adds to are named in Global Constraints.

## File map

| File | Holds |
|---|---|
| `crates/app/src/action_runs.rs` (new) | `ActionRunsModel`: the runs held, merged, in the daemon's order; its news |
| `crates/app/src/action_runs_vm.rs` (new) | what a run says: status, row, notice, the handed-over sentence; Changes' texts |
| `crates/app/src/sheet_vm.rs` (new) | `SheetRuns`, `Shown`, `PlanVm`; what may be approved; the sheet's texts |
| `crates/app/src/form_vm.rs` (new) | `FormField`, `Entry`, `form_values`; the form's texts |
| `crates/app/src/actions_vm.rs` (new) | which actions apply where; `Offer`; labels; a local action's question; the start's texts |
| `crates/app/src/views/action_runs_watch.rs` (new) | `ActionRunsWatch`: the reads at connect, older pages, notifications |
| `crates/app/src/views/changes.rs` (new) | `ChangesView`, the rail's Changes button |
| `crates/app/src/views/run_sheet.rs` (new) | the approval sheet |
| `crates/app/src/views/input_form.rs` (new) | `InputForm`, the one form renderer |
| `crates/app/src/views/action_start.rs` (new) | `ActionStarter`, the action's form dialog |
| `crates/app/src/views/record_pane/plugin_actions.rs` (new) | the Record panel's row of plugin actions |
| `crates/app/src/model.rs`, `link/tools.rs`, `shell.rs`, `views/rail.rs`, `views/bottom_pane.rs`, `views/tool_view.rs`, `views/tool_table.rs`, `views/record_pane.rs`, `views/question.rs`, `views/mod.rs`, `lib.rs` | additions named in each task |
| `crates/app/tests/common/action_runs.rs` (new), `tests/common/tools.rs` | builders of runs; `FakeTools`' run calls |

**Order of building.** 1 to 12, in order.

---

### Task 1: The runs in the model

**Files:**
- Create: `crates/app/src/action_runs.rs`, `crates/app/tests/action_runs.rs`, `crates/app/tests/common/action_runs.rs`
- Modify: `crates/app/src/model.rs` (four `Action` variants after `SecretsUnknown`; their arms after the last arm of `apply`; the arm `EventKind::ActionRunUpdated`; a field `action_runs` and its accessor; the doc of `revision` names the runs), `crates/app/src/lib.rs` (`pub mod action_runs;`), `crates/app/tests/common/mod.rs` (`pub mod action_runs;`)

**Interfaces:**
- Consumes: `smithagents_core::action::{ActionRun, RunState}`, `smithagents_core::ids::{ActionRunId, ActionBatchId}`, `smithagents_core::event::EventKind::ActionRunUpdated`.
- Produces:
  ```rust
  // crate::action_runs
  pub const MAX_NEWS: usize = 64;
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum NewsKind { Ended, PlanChanged }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct RunNews { pub serial: u64, pub run: ActionRunId, pub kind: NewsKind }

  #[derive(Debug, Default)]
  pub struct ActionRunsModel { /* private */ }
  impl ActionRunsModel {
      pub fn known(&self) -> bool;                       // a load was applied, and no forget since
      pub fn runs(&self) -> &[ActionRun];                // newest proposal first: (proposed_at, id as text) descending
      pub fn run(&self, id: ActionRunId) -> Option<&ActionRun>;
      pub fn batch(&self, id: ActionBatchId) -> Vec<&ActionRun>;   // in the order held
      pub fn awaiting(&self) -> usize;                   // how many are approvable()
      pub fn open_run(&self, plugin: &str, action: &str, resource: Option<&str>, target: Option<&str>) -> Option<&ActionRun>;
      pub fn older_before(&self) -> Option<ActionRunId>; // the last run of the newest listing or of the last older page
      pub fn complete(&self) -> bool;                    // an older page, or the newest listing, came back empty
      pub fn news(&self) -> &[RunNews];                  // the last MAX_NEWS, serials rising from 1
      pub(crate) fn load(&mut self, newest: Vec<ActionRun>, awaiting: Vec<ActionRun>) -> bool;
      pub(crate) fn load_older(&mut self, page: Vec<ActionRun>) -> bool;
      pub(crate) fn upsert(&mut self, runs: Vec<ActionRun>) -> bool;
      pub(crate) fn forget(&mut self) -> bool;
  }

  // crate::model
  Action::ActionRunsLoaded { newest: Vec<ActionRun>, awaiting: Vec<ActionRun> }
  Action::ActionRunsOlderLoaded(Vec<ActionRun>)
  Action::ActionRunsUpserted(Vec<ActionRun>)
  Action::ActionRunsUnknown
  impl ShellModel { pub fn action_runs(&self) -> &ActionRunsModel; }
  ```
- The rules (each returns whether anything held changed, and `ShellModel::apply` raises `revision` then):
  - **Merge.** Every way in (`load`, `load_older`, `upsert`, the event) takes a run in when none is held, or when its `updated_at` is later than the held copy's; otherwise the copy held stays. A run is stored with `inputs: None` whatever it carried: what a person typed is not kept.
  - **News.** When a merge replaces a held run that was `is_open()` with a copy that is not, it adds `NewsKind::Ended`; when it replaces a held run with a copy whose state is `conflict` and which `approvable()`, and the held one was not that (another state, or another `plan_digest`), it adds `NewsKind::PlanChanged`. A run not held before makes no news. Past `MAX_NEWS` the oldest is dropped.
  - **`load`** merges both lists, sets `known`, sets `older_before` to the last run of `newest` and `complete` to `newest.is_empty()`. **`load_older`** merges the page and moves `older_before` to its last run; an empty page sets `complete`. **`forget`** drops the runs and `known`, keeps the news and the serial.
  - **`open_run`**: the first held run that `is_open()` with that `plugin_id`, `action`, `resource` and target id (`None` matches a run with none).
- `crates/app/tests/common/action_runs.rs`, for every later task's tests:
  ```rust
  pub const RUN_TIME: &str = "2026-12-02T09:00:00Z";
  pub fn run_id(n: u32) -> ActionRunId;      // "00000000-0000-4000-8000-" + n as 12 digits
  pub fn batch_id(n: u32) -> ActionBatchId;  // "00000000-0000-4000-9000-" + n as 12 digits
  pub fn digest(tag: &str) -> String;        // 64 lower-case hex characters, different for different tags
  /// One `POST api.example.invalid/repos/octo-org/widgets/issues/7/comments`, header
  /// `Content-Type: application/json`, credential `Authorization` from `token`, body `body`.
  pub fn request(body: &str) -> PlannedRequest;
  /// Run `n`, batch `n`: GitHub's remote `comment` (label `Comment`) on the `issue` record `record`
  /// (title `Issue <record>`), proposed and awaiting a decision at RUN_TIME, plan `{summary:
  /// "Comment on <record>", details: ["1 request"], requests: [request("{\"body\":\"hello\"}")]}`,
  /// `plan_digest: Some(digest("first"))`, `requests_sent: 0`, history `[Proposed]`.
  pub fn proposed(n: u32, record: &str) -> ActionRun;
  pub fn at(run: ActionRun, minutes: i64) -> ActionRun;      // proposed_at and updated_at moved by `minutes`
  pub fn in_batch(run: ActionRun, batch: u32) -> ActionRun;
  // Each of these moves `updated_at` one second on and adds its history step:
  pub fn approved(run: ActionRun) -> ActionRun;              // awaits_decision false, approved_by/approved_at set
  pub fn running(run: ActionRun) -> ActionRun;
  pub fn done(run: ActionRun, message: Option<&str>) -> ActionRun;   // requests_sent = its requests
  pub fn failed(run: ActionRun, error: &str, requests_sent: u32) -> ActionRun;
  pub fn refused(run: ActionRun, error: &str) -> ActionRun;
  pub fn cancelled(run: ActionRun, error: Option<&str>) -> ActionRun;
  /// A conflict that awaits a decision: body `{"body":"changed"}`, `plan_digest: Some(digest("second"))`,
  /// approval cleared, error `the plan changed since it was approved; nothing was sent: approve the new plan or cancel`.
  pub fn conflict_awaiting(run: ActionRun) -> ActionRun;
  pub fn conflict_final(run: ActionRun, error: &str) -> ActionRun;   // awaits_decision false, requests_sent 1
  /// Run `n`: a local action `finish` (label `Finish`) of plugin `work` on the `effort` record `record`,
  /// approved at once, plan `Command { program: "work", args: ["finish", "--area", "docs", "--json"],
  /// cwd: "/path/to/project", hidden_characters: false }`.
  pub fn local_command(n: u32, record: &str) -> ActionRun;
  pub fn event(seq: u64, run: ActionRun) -> Action;          // Action::Event(action_run_updated), its `at` the run's `updated_at`
  ```

- [ ] **Step 1: Write the helpers and the failing tests** (`crates/app/tests/action_runs.rs`, pure, through `ShellModel::apply`):

  ```rust
  fn ids(model: &ShellModel) -> Vec<ActionRunId> {
      model.action_runs().runs().iter().map(|run| run.id).collect()
  }

  #[test]
  fn the_runs_are_kept_newest_first_and_the_later_copy_wins() {
      let mut model = ShellModel::new();
      assert!(!model.action_runs().known());
      model.apply(Action::ActionRunsLoaded {
          newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
          awaiting: vec![at(proposed(9, "i-9"), -600), at(proposed(1, "i-1"), 1)],
      });
      assert!(model.action_runs().known());
      assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(9)]);
      assert_eq!(model.action_runs().awaiting(), 3);
      // The same copy again changes nothing the shell draws.
      let revision = model.revision();
      model.apply(Action::ActionRunsUpserted(vec![at(proposed(1, "i-1"), 1)]));
      assert_eq!(model.revision(), revision);
      // A later copy replaces the one held; an earlier one after it does not.
      model.apply(event(1, approved(at(proposed(1, "i-1"), 1))));
      assert!(!model.action_runs().run(run_id(1)).unwrap().awaits_decision);
      assert_eq!(model.action_runs().awaiting(), 2);
      model.apply(Action::ActionRunsUpserted(vec![at(proposed(1, "i-1"), 1)]));
      assert!(!model.action_runs().run(run_id(1)).unwrap().awaits_decision);
  }

  #[test]
  fn what_was_typed_is_not_kept() {
      let mut read = proposed(1, "i-1");
      read.inputs = Some(serde_json::json!({"body": "s3cr3t-action-value"}));
      let mut model = ShellModel::new();
      model.apply(Action::ActionRunsUpserted(vec![read]));
      assert_eq!(model.action_runs().run(run_id(1)).unwrap().inputs, None);
  }

  #[test]
  fn older_pages_follow_the_newest_listing_not_an_old_run_that_awaits() {
      // after the load of the first test:
      assert_eq!(model.action_runs().older_before(), Some(run_id(1)));
      assert!(!model.action_runs().complete());
      model.apply(Action::ActionRunsOlderLoaded(vec![at(proposed(3, "i-3"), -5)]));
      assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(3), run_id(9)]);
      assert_eq!(model.action_runs().older_before(), Some(run_id(3)));
      model.apply(Action::ActionRunsOlderLoaded(Vec::new()));
      assert!(model.action_runs().complete());
      // a load whose newest listing is empty is complete at once
  }

  #[test]
  fn news_is_told_of_a_held_open_run_that_ends_or_whose_plan_changed() {
      let mut model = ShellModel::new();
      let one = running(approved(proposed(1, "i-1")));
      let two = approved(proposed(2, "i-2"));
      model.apply(Action::ActionRunsLoaded { newest: vec![two.clone(), one.clone()], awaiting: Vec::new() });
      assert!(model.action_runs().news().is_empty());
      model.apply(event(1, failed(one, "the service answered 500 to request 1 of 1", 1)));
      model.apply(event(2, conflict_awaiting(two)));
      // A run first heard of when it had already ended makes no news.
      model.apply(event(3, refused(proposed(3, "i-3"), "the issue is locked")));
      assert_eq!(
          model.action_runs().news(),
          [
              RunNews { serial: 1, run: run_id(1), kind: NewsKind::Ended },
              RunNews { serial: 2, run: run_id(2), kind: NewsKind::PlanChanged },
          ]
      );
      // 70 more endings: the last MAX_NEWS are kept, the serial goes on
      // assert_eq!(news.len(), MAX_NEWS); assert_eq!(news.last().unwrap().serial, 72);
  }

  #[test]
  fn an_open_run_is_found_by_its_action_and_record_and_unknown_drops_everything() {
      // loaded: proposed(1, "i-1") and local_command(2, "e-1")
      let runs = model.action_runs();
      assert_eq!(runs.open_run("github", "comment", Some("issue"), Some("i-1")).map(|r| r.id), Some(run_id(1)));
      assert!(runs.open_run("github", "set_state", Some("issue"), Some("i-1")).is_none());
      assert!(runs.open_run("github", "comment", Some("pull_request"), Some("i-1")).is_none());
      assert_eq!(runs.batch(batch_id(1)).len(), 1);
      // once run 1 is done it is found no more
      model.apply(Action::ActionRunsUnknown);
      assert!(!model.action_runs().known() && model.action_runs().runs().is_empty());
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test action_runs`
  Expected: it does not compile (`action_runs` is not a module of the crate).

- [ ] **Step 3: Write `ActionRunsModel` and wire it into `ShellModel`** by the rules of Interfaces. In `model.rs`: the comment `// Nothing in the app shows a run of an action yet.` and its `false` become `self.action_runs.upsert(vec![run])`; `ShellModel`'s `Default` holds an empty model. The module's doc says whose runs these are: the daemon's the shell is connected to, which is the shown runtime's.

- [ ] **Step 4: Run the tests, then the app's other tests of the model**

  Run: `cargo test -p smithagents-app --test action_runs --test model`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/action_runs.rs crates/app/src/model.rs crates/app/src/lib.rs crates/app/tests/action_runs.rs crates/app/tests/common/action_runs.rs crates/app/tests/common/mod.rs
  git commit -m "feat(app): the runs of plugin actions in the shell's model"
  ```

### Task 2: The run commands of the link

**Files:**
- Modify: `crates/app/src/link/tools.rs` (seven calls in `ToolCommands`, after `create_agent_from_branch`; their `impl` for `DaemonLink`; the module's and the trait's doc), `crates/app/tests/common/tools.rs` (`FakeTools`), `crates/app/tests/link.rs` (one test, at the end)

**Interfaces:**
- Consumes: the client's `start_action_runs`, `approve_action_run`, `cancel_action_run`, `approve_action_batch`, `cancel_action_batch`, `action_runs`, `action_run` (`crates/client/src/api.rs`), unchanged.
- Produces:
  ```rust
  // crate::link::ToolCommands, each `LocalBoxFuture<'static, Result<_, LinkError>>`
  fn start_action_runs(&self, plugin: &str, action: &str, request: StartRunsRequest) -> ...<ActionBatch>;
  fn approve_action_run(&self, id: ActionRunId, plan_digest: &str) -> ...<ActionRun>;
  fn cancel_action_run(&self, id: ActionRunId) -> ...<ActionRun>;
  fn approve_action_batch(&self, id: ActionBatchId, runs: Vec<RunApproval>) -> ...<ActionBatch>;
  fn cancel_action_batch(&self, id: ActionBatchId) -> ...<ActionBatch>;
  fn action_runs(&self, filter: RunFilter) -> ...<Vec<ActionRun>>;
  fn action_run(&self, id: ActionRunId) -> ...<ActionRun>;

  // tests/common/tools.rs
  #[derive(Debug, Clone, PartialEq)]
  pub enum RunCall {
      Start { plugin: String, action: String, request: StartRunsRequest },
      Approve { id: ActionRunId, plan_digest: String },
      Cancel(ActionRunId),
      ApproveBatch { id: ActionBatchId, runs: Vec<RunApproval> },
      CancelBatch(ActionBatchId),
      List(RunFilter),
      Read(ActionRunId),
  }
  impl FakeTools {
      pub run_calls: RefCell<Vec<RunCall>>,            // a field: never mixed into `calls`
      pub fn answer_start(&self, result: Result<ActionBatch, LinkError>);   // the oldest Start waiting
      pub fn answer_run(&self, result: Result<ActionRun, LinkError>);       // the oldest Approve, Cancel or Read
      pub fn answer_batch(&self, result: Result<ActionBatch, LinkError>);   // the oldest ApproveBatch or CancelBatch
      pub fn answer_runs(&self, result: Result<Vec<ActionRun>, LinkError>); // the oldest List
      pub fn runs_awaited(&self) -> usize;             // List calls something still waits for
      pub fn sent(&self) -> Vec<RunCall>;              // every call but List and Read, in order
  }
  ```
- `DaemonLink`'s seven calls pass through (`self.cmd.clone().run(..)`, as `plugin_items` does) and tell the model nothing: the caller dispatches `Action::ActionRunsUpserted` with the answer, and the daemon's `action_run_updated` carries every change (Decision 14). The trait's doc says so, and says a start is not idempotent.
- The run calls are recorded in `run_calls`, never in `calls`: the existing tests that compare `calls` whole stay as they are.

- [ ] **Step 1: Write the failing test** at the end of `crates/app/tests/link.rs`, with that file's own helpers:

  ```rust
  #[tokio::test]
  async fn the_run_commands_reach_the_daemons_routes() {
      let home = TestHome::new();
      let (link, _rx) = connected(&home).await;
      let code = |error: LinkError| match error {
          LinkError::Client(ClientError::Api { code, .. }) => code,
          other => panic!("expected the daemon's refusal, got {other:?}"),
      };
      let runs = within("the runs", link.action_runs(RunFilter::default())).await.unwrap();
      assert!(runs.is_empty());
      let (run, batch) = (ActionRunId::new(), ActionBatchId::new());
      let zeros = "0".repeat(64);
      assert_eq!(code(within("a run", link.action_run(run)).await.unwrap_err()), "action_run_not_found");
      assert_eq!(code(within("approve", link.approve_action_run(run, &zeros)).await.unwrap_err()), "action_run_not_found");
      assert_eq!(code(within("cancel", link.cancel_action_run(run)).await.unwrap_err()), "action_run_not_found");
      let named = vec![RunApproval { id: run, plan_digest: zeros.clone() }];
      assert_eq!(code(within("approve a batch", link.approve_action_batch(batch, named)).await.unwrap_err()), "action_batch_not_found");
      assert_eq!(code(within("cancel a batch", link.cancel_action_batch(batch)).await.unwrap_err()), "action_batch_not_found");
      // The test daemon's built-in Feedback plugin declares no such action.
      let start = StartRunsRequest { resource: None, targets: Vec::new(), inputs: serde_json::json!({}) };
      assert_eq!(code(within("start", link.start_action_runs("feedback", "no-such-action", start)).await.unwrap_err()), "action_not_found");
  }
  ```

- [ ] **Step 2: Run it to see it fail**

  Run: `cargo test -p smithagents-app --test link the_run_commands_reach_the_daemons_routes`
  Expected: it does not compile (no method `action_runs`).

- [ ] **Step 3: Add the seven calls to `ToolCommands`, implement them for `DaemonLink`, and for `FakeTools`** (each call recorded in `run_calls` and waiting on a queue of its kind, through the file's `waiting`).

- [ ] **Step 4: Run the test and every test binary that uses `FakeTools`**

  Run: `cargo test -p smithagents-app --test link --test record_pane --test tool_table --test tools_pane --test filter_bar --test tool_icons --test secrets_pane --test secrets_log`
  Expected: PASS, none of the existing tests changed.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/link/tools.rs crates/app/tests/common/tools.rs crates/app/tests/link.rs
  git commit -m "feat(app): the link starts, approves, cancels and lists runs of plugin actions"
  ```

### Task 3: What a run says

**Files:**
- Create: `crates/app/src/action_runs_vm.rs`, `crates/app/tests/action_runs_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod action_runs_vm;`)

**Interfaces:**
- Consumes: Task 1's `ActionRunsModel`, `RunNews`, `NewsKind`; `crate::tools_vm::{shown_text, plugin_name, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS}`; `crate::intent_vm::age_text`; `smithagents_core::action::MAX_LINE_CHARS`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum RunStatus { AwaitingApproval, ApprovedWaiting, Running, Done, Refused, Failed, PlanChanged, Conflict, Cancelled }
  impl RunStatus {
      pub fn of(run: &ActionRun) -> RunStatus;
      pub fn text(self) -> &'static str;
      pub fn token(self) -> &'static str;
  }
  pub fn action_label(run: &ActionRun) -> String;      // the label, else the action's id, one line of at most 128
  pub fn record_text(run: &ActionRun) -> String;       // the target's title, else its id, at most 200; RESOURCE_TEXT / PLUGIN_TEXT with no record
  pub fn says(run: &ActionRun) -> Option<String>;      // the error, else the outcome's message, as given, at most 1,024
  pub fn handed_over_text(run: &ActionRun) -> Option<String>;
  pub const SENTENCE_BREAK: &str = ". ";
  /// says(), then handed_over_text(): joined by SENTENCE_BREAK when the first ends in no full stop,
  /// by one space when it does. The one place the two are joined.
  pub fn said(run: &ActionRun) -> Option<String>;

  #[derive(Debug, Clone, PartialEq)]
  pub struct RunRowVm {
      pub id: ActionRunId,
      pub status: RunStatus,
      pub action: String,
      pub record: String,
      pub plugin: String,        // plugin_name(..)
      pub age: String,           // age_text(proposed_at, now)
      pub says: String,          // said(): says(), then handed_over_text(); empty with neither
      pub open_label: &'static str,   // REVIEW_LABEL while approvable(), else DETAILS_LABEL
      pub review_all: Option<(ActionBatchId, usize)>, // while approvable() and its batch holds 2 or more approvable runs
  }
  impl RunRowVm { pub fn accessible_label(&self) -> String; }   // "<status>: <action> on <record>, <plugin>, <age>"
  pub fn run_rows(model: &ShellModel, now: DateTime<Utc>) -> Vec<RunRowVm>;

  #[derive(Debug, Clone, PartialEq)]
  pub struct RunNotice { pub title: String, pub text: String, pub error: bool }
  pub fn run_notice(run: &ActionRun, kind: NewsKind) -> Option<RunNotice>;   // of a run as it is
  pub fn notice(news: &RunNews, runs: &ActionRunsModel) -> Option<RunNotice>; // run_notice of the run held; None when it is not

  pub fn changes_button_label(awaiting: usize) -> String;
  pub fn changes_of_text(runtime: &str) -> String;
  ```
- The texts (exact):

  | Name | Text |
  |---|---|
  | `RunStatus::text` | `Awaiting your approval`, `Approved, waiting`, `Running`, `Done`, `Refused`, `Failed`, `Plan changed: awaiting your approval`, `Conflict`, `Cancelled` |
  | `RunStatus::token` | `status-warn` (awaiting, plan changed), `status-info` (approved, running), `status-ok` (done), `status-error` (refused, failed, conflict), `muted-foreground` (cancelled) |
  | `CHANGES_LABEL` | `Changes` |
  | `changes_button_label(0)` / `(n)` | `Changes` / `Changes (<n> awaiting your approval)` |
  | `changes_of_text(runtime)` | `Runs of plugin actions, carried out by the daemon on <runtime>.` (`runtime` is `ShellState::runtime_name()`, already a name in a sentence) |
  | `REVIEW_LABEL`, `DETAILS_LABEL` | `Review…`, `Details…` |
  | `review_all_label(n)` | `Review all <n>…` |
  | `SHOW_OLDER_LABEL` | `Show older` |
  | `NO_RUNS_TEXT` | `No runs yet.` |
  | `RUNS_UNREAD_TEXT` (before the reason) | `The runs could not be read: ` |
  | `RESOURCE_TEXT`, `PLUGIN_TEXT` | `the whole list`, `the plugin` |
  | `handed_over_text`, requests | `<k> of <m> requests were handed to the service. Look at the service before you start this action again.` (`1 of 1 request was handed to the service. …` for one of one) |
  | `handed_over_text`, a command | `The command was started. Look at what it did before you start this action again.` |
  | `notice` titles | `<label> is done`, `<label> failed`, `<label> was refused`, `<label> met a conflict`, `<label> was cancelled`, `<label>: the plan changed` |
- The rules:
  - `RunStatus::of`: `proposed` awaiting → `AwaitingApproval`, `proposed` not awaiting → `ApprovedWaiting`; `conflict` awaiting → `PlanChanged`, else `Conflict`; the others by name.
  - `handed_over_text` is `Some` only for a run that is not open and not `done`: for a `Requests` plan when `requests_sent` is above 0 (`<m>` is the plan's requests); for a `Command` plan when its history holds a `Running` step. `None` for a run with no plan.
  - `run_notice`: `None` for `Ended` of a run that is still open, and of a `cancelled` run with no error; the title by the run's state (`PlanChanged`: the last title); the text is `<record_text>: <said>`; with nothing said, `<record_text>` alone; `error` is false only for `done`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/action_runs_vm.rs`, pure):

  ```rust
  #[test]
  fn awaiting_your_approval_is_told_apart_from_approved_and_waiting() {
      let waits = proposed(1, "i-1");
      assert_eq!(RunStatus::of(&waits).text(), "Awaiting your approval");
      assert_eq!(RunStatus::of(&approved(waits.clone())).text(), "Approved, waiting");
      assert_eq!(RunStatus::of(&conflict_awaiting(approved(waits.clone()))).text(), "Plan changed: awaiting your approval");
      assert_eq!(RunStatus::of(&conflict_final(running(approved(waits)), "the issue changed")), RunStatus::Conflict);
  }

  #[test]
  fn every_ending_says_the_daemons_sentence_as_it_gave_it() {
      for sentence in [
          "request 1 of 1 got no answer (timeout); it may have reached the service",
          "the daemon stopped while it ran; up to 1 of 1 requests had been handed to the service",
          "not approved within 24 hours; nothing was sent",
          "the plan changed since it was approved; nothing was sent: approve the new plan or cancel",
      ] {
          assert_eq!(says(&failed(proposed(1, "i-1"), sentence, 0)).as_deref(), Some(sentence));
      }
      assert_eq!(says(&done(proposed(1, "i-1"), Some("Commented on #7"))).as_deref(), Some("Commented on #7"));
      assert_eq!(says(&proposed(1, "i-1")), None);
  }

  #[test]
  fn a_run_that_handed_something_over_says_to_look_first() {
      let sent = failed(running(approved(proposed(1, "i-1"))), "the service answered 500 to request 1 of 1", 1);
      assert_eq!(
          handed_over_text(&sent).as_deref(),
          Some("1 of 1 request was handed to the service. Look at the service before you start this action again.")
      );
      let nothing = failed(running(approved(proposed(1, "i-1"))), "request 1 of 1 could not be sent: secret missing: token", 0);
      assert_eq!(handed_over_text(&nothing), None);
      assert_eq!(handed_over_text(&done(running(approved(proposed(1, "i-1"))), None)), None);
      let command = failed(running(local_command(2, "e-1")), "the command exited with status 1", 0);
      assert_eq!(
          handed_over_text(&command).as_deref(),
          Some("The command was started. Look at what it did before you start this action again.")
      );
      assert_eq!(
          said(&sent).as_deref(),
          Some("the service answered 500 to request 1 of 1. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
      );
      // a sentence that ends in a full stop is joined by one space; the same line is in its row and in its notice
  }

  #[test]
  fn a_row_reads_its_run_and_offers_review_only_while_it_awaits() {
      // model: github (common::tools::github_status) loaded; runs 1 and 2 of batch 7 awaiting at
      // RUN_TIME, run 3 done and proposed an hour before them; `now` is three hours after RUN_TIME
      let rows = run_rows(&model, now);
      assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [run_id(2), run_id(1), run_id(3)]);
      assert_eq!(rows[0].open_label, "Review…");
      assert_eq!(rows[0].review_all, Some((batch_id(7), 2)));
      assert_eq!(rows[2].open_label, "Details…");
      assert_eq!(rows[2].review_all, None);
      assert_eq!(rows[0].accessible_label(), "Awaiting your approval: Comment on Issue i-2, GitHub, 3h");
  }

  #[test]
  fn a_label_or_a_title_with_hidden_characters_cannot_reorder_a_row() {
      let mut run = proposed(1, "i-1");
      run.label = "Comment\u{202e}evorppA".into();
      run.target.as_mut().unwrap().title = "line one\nline two".into();
      assert_eq!(action_label(&run), "Comment evorppA");
      assert_eq!(record_text(&run), "line one line two");
  }

  #[test]
  fn a_notice_is_made_for_an_ending_and_a_changed_plan_and_not_for_a_cancel_the_person_pressed() {
      // through ShellModel::apply, as Task 1's news test builds them
      assert_eq!(
          notice(&ended, runs),
          Some(RunNotice {
              title: "Comment failed".into(),
              text: "Issue i-1: the service answered 500 to request 1 of 1. 1 of 1 request was handed to the service. Look at the service before you start this action again.".into(),
              error: true,
          })
      );
      assert_eq!(notice(&changed, runs).unwrap().title, "Comment: the plan changed");
      assert_eq!(notice(&cancelled_by_the_person, runs), None);
      assert_eq!(notice(&expired, runs).unwrap().title, "Comment was cancelled");
  }

  #[test]
  fn the_changes_button_counts_what_awaits_and_changes_names_the_runtimes_daemon() {
      assert_eq!(changes_button_label(0), "Changes");
      assert_eq!(changes_button_label(3), "Changes (3 awaiting your approval)");
      assert_eq!(changes_of_text("build box"), "Runs of plugin actions, carried out by the daemon on build box.");
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test action_runs_vm`
  Expected: it does not compile.

- [ ] **Step 3: Write `action_runs_vm.rs`** by the tables and rules above. Every text of a run goes through `shown_text`; no sentence of the daemon's is rewritten, capitalised or cut below its bound.

- [ ] **Step 4: Run the tests**

  Run: `cargo test -p smithagents-app --test action_runs_vm --test vocabulary`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/action_runs_vm.rs crates/app/src/lib.rs crates/app/tests/action_runs_vm.rs
  git commit -m "feat(app): what a run of a plugin action says"
  ```

### Task 4: What a sheet shows and may approve

**Files:**
- Create: `crates/app/src/sheet_vm.rs`, `crates/app/tests/sheet_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod sheet_vm;`)

**Interfaces:**
- Consumes: Task 1's `ActionRunsModel`; Task 3's `action_label`, `record_text`; `smithagents_core::action::{RunPlan, PlannedRequest, RunApproval, MAX_LINE_CHARS, MAX_SHOWN_BODY_BYTES, MAX_COMMAND_ARGS, MAX_SHOWN_ARG_CHARS, MAX_SHOWN_CWD_CHARS, MAX_CREDENTIAL_HEADER_BYTES}`; `smithagents_core::text::keep_lines`; `crate::intent_vm::created_text`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SheetRuns { One(ActionRunId), Batch(ActionBatchId) }

  /// What a sheet drew for the person: copies of its runs, taken when it opened
  /// or when the person asked for the new plan. Nothing else replaces them.
  #[derive(Debug, Clone, PartialEq)]
  pub struct Shown { /* private: which, runs */ }
  impl Shown {
      pub fn take(which: SheetRuns, model: &ActionRunsModel) -> Shown;   // One: that run; Batch: model.batch(id)
      pub fn runs(&self) -> &[ActionRun];
      pub fn changed(&self, model: &ActionRunsModel) -> bool;
      pub fn approvals(&self, model: &ActionRunsModel) -> Vec<RunApproval>;
      pub fn cancellable(&self, model: &ActionRunsModel) -> Vec<ActionRunId>;
      pub fn decision(&self, model: &ActionRunsModel) -> Option<Decision>;
  }
  #[derive(Debug, Clone, PartialEq)]
  pub enum Decision {
      ApproveOne { id: ActionRunId, plan_digest: String },
      ApproveBatch { id: ActionBatchId, runs: Vec<RunApproval> },
  }

  #[derive(Debug, Clone, PartialEq)]
  pub struct PlanVm { pub summary: Option<String>, pub details: Vec<String>, pub requests: Vec<RequestVm>, pub command: Option<CommandVm>, pub whole: bool }
  impl PlanVm { pub fn as_sent(&self) -> bool; }   // no request and no command of it is `hidden`
  #[derive(Debug, Clone, PartialEq)]
  pub struct RequestVm { pub heading: String, pub line: String, pub headers: Vec<String>, pub credential: Option<String>, pub body: Option<BodyVm>, pub hidden: bool }
  #[derive(Debug, Clone, PartialEq)]
  pub struct BodyVm { pub heading: String, pub text: String, pub cut: Option<String> }
  #[derive(Debug, Clone, PartialEq)]
  pub struct CommandVm { pub program: String, pub args: Vec<String>, pub cwd: String, pub hidden: bool }
  pub fn plan_vm(plan: &RunPlan) -> PlanVm;

  pub fn sheet_title(shown: &Shown) -> String;
  pub fn note_text(shown: &Shown, model: &ActionRunsModel) -> Option<&'static str>;
  pub fn digest_text(run: &ActionRun) -> Option<String>;
  pub fn history_lines(run: &ActionRun, offset: FixedOffset) -> Vec<String>;
  pub fn outcome_link(run: &ActionRun) -> Option<String>;
  pub fn approve_label(runs: usize) -> String;
  pub fn cancel_label(which: SheetRuns, runs: usize) -> String;
  pub fn on_text(runtime: &str) -> String;
  ```
- **The one rule of approving** (`Shown::approvals`): empty when `changed(model)`, and empty when any copy that the model still holds as `approvable()` has a plan that is not `whole` or not `as_sent()` (decision 118). Otherwise one `RunApproval` for each copy whose run the model still holds as `approvable()` with the copy's very `plan_digest`, that digest being 64 lower-case hex characters: the id, and **the copy's digest**. `changed` is true when some copy has a `plan_digest` and the model holds that run with another one, or with none. A run the model no longer holds is neither changed nor approved. `decision` is `None` for no approvals; `ApproveOne` for `SheetRuns::One`; `ApproveBatch` for `SheetRuns::Batch`, naming every approval in the order shown. `cancellable` is the copies' runs the model holds as `cancellable()`.
- **The app's bounds of a plan** (`whole` is false past any of them, or when cleaning a text would change it: `shown_text(t, max) != t`, and for a body `keep_lines(text) != text`): 10 requests; 20 details; 64 headers a request; a summary, a detail and a header's value 200 characters; a header's name and a credential's header 256; 16 secrets a credential, each key 128; a method 16; a host 300; a path 4,096; a body's text 8,192 characters; 64 arguments, each 512; a program 128; a folder 1,024. What is past a bound is not drawn.
- The texts (exact):

  | Name | Text |
  |---|---|
  | `sheet_title` | one run: `<label>: <record text>`; more: `<label>: <n> runs` |
  | `on_text(runtime)` | `Carried out by the daemon on <runtime>.` |
  | `NOTHING_SENT_TEXT` | `Nothing has been sent. Approve sends the requests below exactly as planned, each with the credential it names.` |
  | `NOTHING_RUN_TEXT` | `Nothing has been run. Approve runs the command below exactly as shown.` |
  | `NOT_WHOLE_TEXT` | `This plan is larger than the app can show, so it cannot be approved here.` |
  | `NOT_AS_SENT_TEXT` | `Part of this plan cannot be shown as it is sent, so it cannot be approved here. Cancel it, or approve it through the API after reading it there.` |
  | `PLAN_CHANGED_TEXT` | `This plan changed while it was open. Nothing was approved. Read the new plan before you decide.` |
  | `SHOW_NEW_LABEL` | `Show the new plan` |
  | `GONE_TEXT` | `These runs are not known any more. Open Changes to read them again.` |
  | `RequestVm::heading` | `Request <n> of <m>` |
  | `RequestVm::line` | `<METHOD> <host><path>` |
  | a header | `<Name>: <value>` |
  | `RequestVm::credential` | `<header> is filled by the daemon from the secret <key>`; `… from the secrets <key>, <key>`; with no key `<header> is filled by the daemon` |
  | `BodyVm::heading` | `Body, <size> bytes` (`Body, 1 byte`) |
  | `BodyVm::cut` (when `size` is over 8,192) | `Only the first 8 KiB are shown. Approving sends all <size> bytes.` |
  | `HIDDEN_REQUEST_TEXT` | `Part of this request cannot be shown as it is sent: a hidden character, trimmed or cut text, or bytes that are not text. What is sent is what the plugin planned.` |
  | `HIDDEN_COMMAND_TEXT` | `An argument or the folder holds text that cannot be shown as it is passed to the command.` |
  | `COMMAND_LABEL`, `FOLDER_LABEL`, `SUMMARY_LABEL`, `DETAILS_LABEL`, `HISTORY_LABEL` | `Command`, `Folder`, `Summary`, `Details`, `History` |
  | `digest_text` | `Plan digest <digest>` |
  | `history_lines` | `<Kind> · <created_text(at, offset)>`, kinds `Proposed`, `Approved`, `Running`, `Done`, `Refused`, `Failed`, `Conflict`, `Cancelled` |
  | `approve_label(0)`, `(1)` / `(n)` | `Approve` / `Approve <n> runs` |
  | `cancel_label(which, n)` | for `SheetRuns::One`: `Cancel run`; for a batch: `Cancel the runs not started (<n>)`, `<n>` the copies' runs the model holds as `cancellable()` (the daemon cancels every run of the batch that has not started, also one the sheet does not hold) |
  | `CLOSE_LABEL` | `Close` |
  | `APPROVAL_SILENT_TEXT` | `The daemon did not answer in time. The approval may still have reached it: look at the status here or in Changes before you approve anything again.` |
  | `CANCEL_SILENT_TEXT` | `The daemon did not answer in time. Look at the status here or in Changes.` |
- `note_text`: `NOT_WHOLE_TEXT` when a copy the model holds as `approvable()` is not whole; else `NOT_AS_SENT_TEXT` when one is not `as_sent()`; else `NOTHING_SENT_TEXT` while some copy is held `approvable()` with a `Requests` plan; else `NOTHING_RUN_TEXT` for a `Command` plan; else `None`.
- `outcome_link`: the outcome's `url` when `crate::table_vm::web_address(url)` answers exactly that text; anything else is no link.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/sheet_vm.rs`, pure; `model_of(runs)` applies one `ActionRunsUpserted`):

  ```rust
  #[test]
  fn approvals_name_the_digest_that_was_shown_and_nothing_once_a_plan_changed() {
      let mut model = model_of(vec![proposed(1, "i-1")]);
      let shown = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
      assert_eq!(
          shown.decision(model.action_runs()),
          Some(Decision::ApproveOne { id: run_id(1), plan_digest: digest("first") })
      );
      // Approved elsewhere, then a conflict with a new plan: the copy still shows the first.
      model.apply(event(1, conflict_awaiting(approved(proposed(1, "i-1")))));
      assert!(shown.changed(model.action_runs()));
      assert_eq!(shown.approvals(model.action_runs()), Vec::new());
      assert_eq!(shown.decision(model.action_runs()), None);
      // Shown again, it approves the new plan and no other.
      let again = Shown::take(SheetRuns::One(run_id(1)), model.action_runs());
      assert_eq!(
          again.decision(model.action_runs()),
          Some(Decision::ApproveOne { id: run_id(1), plan_digest: digest("second") })
      );
  }

  #[test]
  fn a_run_that_no_longer_awaits_is_left_out_and_is_no_change() {
      // batch 7: runs 1 and 2 awaiting, run 3 failed at its first plan (no plan, no digest)
      let shown = Shown::take(SheetRuns::Batch(batch_id(7)), model.action_runs());
      assert_eq!(shown.runs().len(), 3);
      model.apply(event(1, cancelled(in_batch(proposed(2, "i-2"), 7), None)));
      assert!(!shown.changed(model.action_runs()));
      assert_eq!(
          shown.decision(model.action_runs()),
          Some(Decision::ApproveBatch {
              id: batch_id(7),
              runs: vec![RunApproval { id: run_id(1), plan_digest: digest("first") }],
          })
      );
      assert_eq!(shown.cancellable(model.action_runs()), [run_id(1)]);
      // One run of a batch with a new plan: nothing of the batch is approved.
      model.apply(event(2, conflict_awaiting(approved(in_batch(proposed(1, "i-1"), 7)))));
      assert_eq!(shown.decision(model.action_runs()), None);
  }

  #[test]
  fn a_digest_that_is_not_a_digest_approves_nothing() {
      let mut run = proposed(1, "i-1");
      run.plan_digest = Some("not-a-digest".into());
      // Shown::take(..).approvals(..) is empty
  }

  #[test]
  fn a_plan_reads_each_request_its_credential_by_key_and_its_body() {
      let plan = proposed(1, "i-1").plan.unwrap();
      let vm = plan_vm(&plan);
      assert!(vm.whole);
      assert_eq!(vm.summary.as_deref(), Some("Comment on i-1"));
      let request = &vm.requests[0];
      assert_eq!(request.heading, "Request 1 of 1");
      assert_eq!(request.line, "POST api.example.invalid/repos/octo-org/widgets/issues/7/comments");
      assert_eq!(request.headers, ["Content-Type: application/json"]);
      assert_eq!(
          request.credential.as_deref(),
          Some("Authorization is filled by the daemon from the secret token")
      );
      let body = request.body.as_ref().unwrap();
      assert_eq!((body.heading.as_str(), body.text.as_str(), &body.cut), ("Body, 16 bytes", "{\"body\":\"hello\"}", &None));
  }

  #[test]
  fn a_cut_body_keeps_its_approval_and_hidden_characters_lose_it() {
      // run 1: a body whose `text` is 8,192 characters and whose `size` is 20,000
      let vm = plan_vm(cut.plan.as_ref().unwrap());
      assert_eq!(
          vm.requests[0].body.as_ref().unwrap().cut.as_deref(),
          Some("Only the first 8 KiB are shown. Approving sends all 20000 bytes.")
      );
      assert!(vm.whole && vm.as_sent());
      assert!(Shown::take(SheetRuns::One(run_id(1)), runs).decision(runs).is_some());
      // run 2: the same plan with `hidden_characters: true` on its request
      let vm = plan_vm(hidden.plan.as_ref().unwrap());
      assert!(vm.requests[0].hidden && vm.whole && !vm.as_sent());
      let shown = Shown::take(SheetRuns::One(run_id(2)), runs);
      assert_eq!(shown.decision(runs), None);
      assert_eq!(note_text(&shown, runs), Some(NOT_AS_SENT_TEXT));
      assert_eq!(shown.cancellable(runs), [run_id(2)]);
      // a command plan with `hidden_characters: true` is the same; in a batch, one such run
      // leaves the whole batch with no approval
  }

  #[test]
  fn a_plan_is_drawn_whole_or_says_it_is_not() {
      // one over each bound in turn: 11 requests; 21 details; 65 headers; a summary of 201
      // characters; a body text of 8,193 characters; a header value holding U+202E; a body text
      // holding U+202E; 65 arguments; an argument of 513 characters; a secret key of 129
      for plan in over_a_bound() {
          assert!(!plan_vm(&plan).whole);
      }
      // and such a run approves nothing, with its own sentence
      assert_eq!(shown.decision(model.action_runs()), None);
      assert_eq!(note_text(&shown, model.action_runs()), Some(NOT_WHOLE_TEXT));
  }

  #[test]
  fn a_command_is_read_one_argument_at_a_time() {
      let vm = plan_vm(&local_command(2, "e-1").plan.unwrap());
      let command = vm.command.unwrap();
      assert_eq!(command.program, "work");
      assert_eq!(command.args, ["finish", "--area", "docs", "--json"]);
      assert_eq!(command.cwd, "/path/to/project");
  }

  #[test]
  fn the_sheets_own_words() {
      assert_eq!(approve_label(1), "Approve");
      assert_eq!(approve_label(0), "Approve");
      assert_eq!(approve_label(3), "Approve 3 runs");
      assert_eq!(cancel_label(SheetRuns::One(run_id(1)), 1), "Cancel run");
      assert_eq!(cancel_label(SheetRuns::Batch(batch_id(7)), 2), "Cancel the runs not started (2)");
      assert_eq!(on_text("this computer"), "Carried out by the daemon on this computer.");
      // sheet_title: "Comment: Issue i-1" for one run, "Comment: 3 runs" for the batch
      // note_text: NOTHING_SENT_TEXT while a requests run awaits, None once none does
      // outcome_link: Some for "https://example.invalid/octo-org/widgets/issues/7#c1",
      // None for "javascript:alert(1)" and for an address with a user name
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test sheet_vm`
  Expected: it does not compile.

- [ ] **Step 3: Write `sheet_vm.rs`** by the rule, the bounds and the table above. `Shown` has no way to change its copies but `take`.

- [ ] **Step 4: Run the tests**

  Run: `cargo test -p smithagents-app --test sheet_vm --test vocabulary`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/sheet_vm.rs crates/app/src/lib.rs crates/app/tests/sheet_vm.rs
  git commit -m "feat(app): what an approval sheet shows, and the one rule of what it may approve"
  ```

### Task 5: The approval sheet

**Files:**
- Create: `crates/app/src/views/run_sheet.rs`, `crates/app/tests/run_sheet.rs`, `crates/app/tests/actions_log.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod run_sheet;`)

**Interfaces:**
- Consumes: Task 2's commands; Task 3's `RunStatus`, `says`, `handed_over_text`; Task 4's whole module; `crate::views::answered`; `crate::view_models::{command_error_text, NOT_CONNECTED_TEXT}`; `ShellState::{tool_commands, command_timeout, runtime_name, now, dispatch}`.
- Produces:
  ```rust
  // crate::views::run_sheet
  /// Opens the sheet of `which` over the window, drawing copies of its runs as the model holds them now.
  pub fn open(state: Entity<ShellState>, which: SheetRuns, window: &mut Window, cx: &mut App);

  pub const RUN_SHEET_ID: &str = "run-sheet";
  pub const RUN_SHEET_TITLE_ID: &str = "run-sheet-title";
  pub const RUN_SHEET_ON_ID: &str = "run-sheet-on";              // on_text
  pub const RUN_SHEET_NOTE_ID: &str = "run-sheet-note";          // note_text
  pub const RUN_SHEET_CHANGED_ID: &str = "run-sheet-changed";    // PLAN_CHANGED_TEXT
  pub const RUN_SHEET_SHOW_NEW_ID: &str = "run-sheet-show-new";
  pub const RUN_SHEET_SAID_ID: &str = "run-sheet-said";          // a refusal, no answer
  pub const RUN_SHEET_UNSURE_ID: &str = "run-sheet-unsure";      // UNSURE_TEXT
  pub const RUN_SHEET_OFFLINE_ID: &str = "run-sheet-offline";    // NOT_CONNECTED_TEXT, a line of its own
  pub const RUN_SHEET_NOTICE_ID: &str = "run-sheet-notice";      // the text of a notification after the sheet closed
  pub const RUN_SHEET_APPROVE_ID: &str = "run-sheet-approve";
  pub const RUN_SHEET_CANCEL_RUN_ID: &str = "run-sheet-cancel-run";
  pub const RUN_SHEET_CLOSE_ID: &str = "run-sheet-close";
  pub fn sheet_run_id(run: ActionRunId) -> ElementId;            // "run-sheet-run-<id>": a group named "<record text>: <status text>"
  pub fn sheet_says_id(run: ActionRunId) -> ElementId;           // said() (Task 3)
  pub fn sheet_digest_id(run: ActionRunId) -> ElementId;
  pub fn sheet_request_id(run: ActionRunId, n: usize) -> ElementId;   // a group named by RequestVm::line
  pub fn sheet_body_id(run: ActionRunId, n: usize) -> ElementId;      // the body's text, in the mono font
  pub fn sheet_command_id(run: ActionRunId) -> ElementId;             // named "<program> <arg> <arg> …"
  // Each a labelled element whose text is its line or its constant; `n` counts requests from 1, `i` headers from 0:
  pub fn sheet_summary_id(run: ActionRunId) -> ElementId;
  pub fn sheet_header_id(run: ActionRunId, n: usize, i: usize) -> ElementId;
  pub fn sheet_credential_id(run: ActionRunId, n: usize) -> ElementId;
  pub fn sheet_cut_id(run: ActionRunId, n: usize) -> ElementId;       // BodyVm::cut
  pub fn sheet_hidden_id(run: ActionRunId, n: usize) -> ElementId;    // HIDDEN_REQUEST_TEXT; n = 0 for a command's HIDDEN_COMMAND_TEXT
  pub fn sheet_history_id(run: ActionRunId) -> ElementId;             // the history's lines, joined by a line break
  pub fn sheet_link_id(run: ActionRunId) -> ElementId;                // the outcome's link, named by its address
  ```
- How it is drawn: a `Dialog` (`WindowExt::open_dialog`) about 720 px wide whose child is one entity, `RunSheet`, made before the dialog opens. From the top: the title; `on_text`; the changed line with `Show the new plan` (only while `Shown::changed`); `note_text`; what was said last (`RUN_SHEET_SAID_ID`); then, in one column that scrolls, each copy in order: its record and status (the status read from the **model's** run, so it follows the run; everything else from the **copy**), what it says, its plan (`plan_vm`: summary, details, each request with its headers, credential, body and flags, or the command with each argument drawn apart and its folder), its digest, its history, its outcome's link. The footer, always these three in this order, none ever moving: `Close`, the cancel button (`cancel_label`; enabled while `cancellable` is not empty), Approve (`approve_label` of the approvals' count; enabled while `decision` is `Some`, the sheet is not unsure, and the model is connected). A button that is not offered is drawn disabled.
- The rules:
  - **Focus and keys.** `Close` has the focus on the builder's first run only. `on_ok` (Enter) closes and does nothing else; Escape and a click outside close. Approve and the cancel button act only on a click, or Space with the focus on them: each stops an Enter keystroke in an `on_key_down` of its own, so Enter on a focused Approve neither approves nor closes.
  - **Approve.** At the press it computes `shown.decision(model)` again; `None` does nothing. It sends exactly that decision (`approve_action_run` or `approve_action_batch`), waits at most `command_timeout`, raced against the connection dropping. While it waits both buttons are disabled and a second press sends nothing.
  - **The answer.** A run or a batch: `Action::ActionRunsUpserted` with it. A refusal: the daemon's sentence in `RUN_SHEET_SAID_ID`, then the runs are read again (`action_run(id)`, or `action_runs(RunFilter { batch, limit: Some(200), .. })`) and upserted; a read that is refused says the daemon's sentence, and one that gets no answer says `DAEMON_SILENT_TEXT`; after either the sheet also says `UNSURE_TEXT`, in `RUN_SHEET_UNSURE_ID`, and stays unsure. No answer: `APPROVAL_SILENT_TEXT` (`CANCEL_SILENT_TEXT` for a cancel), the same read, and the sheet is **unsure**: no Approve until a copy of each of its runs newer than the one it held arrives (the read's answer or an event).
  - **`Show the new plan`** replaces the copies (`Shown::take`), clears what was said and scrolls to the top. It is the only thing that does.
  - **Cancel** sends `cancel_action_run` for `SheetRuns::One`, `cancel_action_batch` for a batch; its answer and failures as Approve's.
  - While the model is not connected, `RUN_SHEET_OFFLINE_ID` says `NOT_CONNECTED_TEXT`, Approve and the cancel button are disabled, and a wait in flight is given up with the silent sentence, which stays in `RUN_SHEET_SAID_ID`.
  - **A sheet closed while it waits** keeps its wait (the `RunSheet` entity is held by the wait's task until it ends): the answer is put into the model as above, and a refusal or no answer is a notification in the window (the error kind, titled `sheet_title`, its text a `Label` with `RUN_SHEET_NOTICE_ID`, keyed by a marker type of the sheet's own), so the sentence is never lost.
  - `UNSURE_TEXT` (a constant of `sheet_vm`, quoted here): `The run could not be read again, so nothing can be approved here. Open it from Changes once it is listed.`
  - With no copy at all (the model held none), the sheet says `GONE_TEXT` and has only `Close`.
  - The outcome's link opens `outcome_link`'s address through `cx.open_url`, on a click or a keyboard click, as the Record panel's links do.
  - Log lines: the run or batch id, the decision's kind, a count, a refusal's status and code. Nothing else.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/run_sheet.rs`; an offline, connected shell with `FakeTools`, as `record_pane.rs`'s `open_with`; `sheet(cx, &opened, which)` calls `run_sheet::open` in the window and draws a frame; `load_runs` dispatches `ActionRunsLoaded`; `text(cx, id)` is `record_pane.rs`'s `label_of`; `enabled(cx, window, id)` is whether the element `id` is drawn and not disabled; `opened_urls(cx)` is what the headless platform was asked to open, as `record_pane.rs` reads it):

  ```rust
  #[gpui_kit::test]
  fn the_sheet_shows_the_plan_its_digest_and_the_credential_by_key_only(cx: &mut TestAppContext) {
      // model: proposed(1, "i-1"); sheet(One(run_id(1)))
      assert_eq!(text(cx, RUN_SHEET_TITLE_ID).as_deref(), Some("Comment: Issue i-1"));
      assert_eq!(text(cx, RUN_SHEET_ON_ID).as_deref(), Some("Carried out by the daemon on this computer."));
      assert_eq!(text(cx, RUN_SHEET_NOTE_ID).as_deref(), Some(NOTHING_SENT_TEXT));
      assert_eq!(text(cx, sheet_run_id(run_id(1))).as_deref(), Some("Issue i-1: Awaiting your approval"));
      assert_eq!(
          text(cx, sheet_request_id(run_id(1), 1)).as_deref(),
          Some("POST api.example.invalid/repos/octo-org/widgets/issues/7/comments")
      );
      assert_eq!(text(cx, sheet_body_id(run_id(1), 1)).as_deref(), Some("{\"body\":\"hello\"}"));
      assert_eq!(text(cx, sheet_digest_id(run_id(1))), Some(format!("Plan digest {}", digest("first"))));
      assert_eq!(text(cx, sheet_summary_id(run_id(1))).as_deref(), Some("Comment on i-1"));
      assert_eq!(text(cx, sheet_header_id(run_id(1), 1, 0)).as_deref(), Some("Content-Type: application/json"));
      assert_eq!(
          text(cx, sheet_credential_id(run_id(1), 1)).as_deref(),
          Some("Authorization is filled by the daemon from the secret token")
      );
      // Close holds the focus (asserted as record_pane.rs asserts the question's Cancel)
      assert_eq!(text(cx, RUN_SHEET_APPROVE_ID).as_deref(), Some("Approve"));
      assert!(enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      assert!(opened.tools.sent().is_empty());
  }

  #[gpui_kit::test]
  fn enter_and_escape_never_approve(cx: &mut TestAppContext) {
      for key in ["enter", "escape"] {
          sheet(cx, &opened, SheetRuns::One(run_id(1)));
          press(cx, opened.window, key);
          assert!(!drawn(cx, opened.window, RUN_SHEET_ID), "{key} closes the sheet");
          assert!(opened.tools.sent().is_empty(), "{key} approves and cancels nothing");
      }
      // The run still awaits a decision.
      assert_eq!(awaiting(cx, &opened), 1);
  }

  #[gpui_kit::test]
  fn enter_on_a_focused_approve_or_cancel_does_nothing_and_space_goes_ahead(cx: &mut TestAppContext) {
      sheet(cx, &opened, SheetRuns::One(run_id(1)));
      // Tab from Close to the cancel button, then to Approve.
      press(cx, opened.window, "tab");
      press(cx, opened.window, "enter");
      assert!(opened.tools.sent().is_empty() && drawn(cx, opened.window, RUN_SHEET_ID));
      press(cx, opened.window, "tab");
      press(cx, opened.window, "enter");
      assert!(opened.tools.sent().is_empty(), "Enter on the focused Approve sends nothing");
      assert!(drawn(cx, opened.window, RUN_SHEET_ID), "and does not close the sheet");
      press(cx, opened.window, "space");
      assert_eq!(
          opened.tools.sent(),
          [RunCall::Approve { id: run_id(1), plan_digest: digest("first") }]
      );
  }

  #[gpui_kit::test]
  fn an_approval_that_waits_is_sent_once(cx: &mut TestAppContext) {
      sheet(cx, &opened, SheetRuns::One(run_id(1)));
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      assert_eq!(
          opened.tools.sent(),
          [RunCall::Approve { id: run_id(1), plan_digest: digest("first") }]
      );
      opened.tools.answer_run(Ok(approved(proposed(1, "i-1"))));
      frame(cx, opened.window);
      assert_eq!(text(cx, sheet_run_id(run_id(1))).as_deref(), Some("Issue i-1: Approved, waiting"));
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      // The sheet follows the run to its ending.
      dispatch(cx, &opened, event(1, done(running(approved(proposed(1, "i-1"))), Some("Commented on #7"))));
      assert_eq!(text(cx, sheet_run_id(run_id(1))).as_deref(), Some("Issue i-1: Done"));
      assert_eq!(text(cx, sheet_says_id(run_id(1))).as_deref(), Some("Commented on #7"));
  }

  #[gpui_kit::test]
  fn a_plan_that_changes_while_the_sheet_is_open_is_not_approved_until_it_is_shown(cx: &mut TestAppContext) {
      sheet(cx, &opened, SheetRuns::One(run_id(1)));
      dispatch(cx, &opened, event(1, conflict_awaiting(approved(proposed(1, "i-1")))));
      // The copy is still drawn; the change is said; nothing can approve.
      assert_eq!(text(cx, sheet_body_id(run_id(1), 1)).as_deref(), Some("{\"body\":\"hello\"}"));
      assert_eq!(text(cx, RUN_SHEET_CHANGED_ID).as_deref(), Some(PLAN_CHANGED_TEXT));
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      assert!(opened.tools.sent().is_empty());
      // Shown again, by the person's own press, it is the new plan that is approved.
      click(cx, opened.window, RUN_SHEET_SHOW_NEW_ID);
      assert!(!drawn(cx, opened.window, RUN_SHEET_CHANGED_ID));
      assert_eq!(text(cx, sheet_body_id(run_id(1), 1)).as_deref(), Some("{\"body\":\"changed\"}"));
      assert_eq!(
          text(cx, sheet_says_id(run_id(1))).as_deref(),
          Some("the plan changed since it was approved; nothing was sent: approve the new plan or cancel")
      );
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      assert_eq!(
          opened.tools.sent(),
          [RunCall::Approve { id: run_id(1), plan_digest: digest("second") }]
      );
  }

  #[gpui_kit::test]
  fn a_newer_copy_of_the_same_plan_is_no_change(cx: &mut TestAppContext) {
      // the sheet open on proposed(1, "i-1"); an event carries the run again, a second later,
      // with the same plan and digest (its `updated_at` alone moved)
      assert!(!drawn(cx, opened.window, RUN_SHEET_CHANGED_ID));
      assert!(enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
  }

  #[gpui_kit::test]
  fn a_refused_approval_shows_the_daemons_sentence_and_reads_the_run_again(cx: &mut TestAppContext) {
      let refusal = "the plan is not the one shown: read the run again and approve what it shows";
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      opened.tools.answer_run(Err(FakeTools::api_error(409, "plan_changed", refusal)));
      frame(cx, opened.window);
      assert_eq!(text(cx, RUN_SHEET_SAID_ID).as_deref(), Some(refusal));
      assert_eq!(opened.tools.run_calls.borrow().last(), Some(&RunCall::Read(run_id(1))));
      opened.tools.answer_run(Ok(conflict_awaiting(approved(proposed(1, "i-1")))));
      frame(cx, opened.window);
      assert_eq!(text(cx, RUN_SHEET_CHANGED_ID).as_deref(), Some(PLAN_CHANGED_TEXT));
      assert_eq!(opened.tools.sent().len(), 1);
  }

  #[gpui_kit::test]
  fn an_approval_with_no_answer_says_where_to_look(cx: &mut TestAppContext) {
      // command_timeout: 5 s
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      cx.executor().advance_clock(Duration::from_secs(5));
      frame(cx, opened.window);
      assert_eq!(text(cx, RUN_SHEET_SAID_ID).as_deref(), Some(APPROVAL_SILENT_TEXT));
      // Nothing is sent again by itself, and Approve is not offered until the run is read.
      assert_eq!(opened.tools.sent().len(), 1);
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      assert_eq!(opened.tools.run_calls.borrow().last(), Some(&RunCall::Read(run_id(1))));
      // The read says it was approved after all: the sheet shows that, with no Approve.
      opened.tools.answer_run(Ok(approved(proposed(1, "i-1"))));
      frame(cx, opened.window);
      assert_eq!(text(cx, sheet_run_id(run_id(1))).as_deref(), Some("Issue i-1: Approved, waiting"));
  }

  #[gpui_kit::test]
  fn a_read_that_fails_after_no_answer_leaves_no_approve(cx: &mut TestAppContext) {
      // as above, but the read gets no answer either (5 s more)
      assert_eq!(text(cx, RUN_SHEET_SAID_ID).as_deref(), Some("The daemon did not answer"));
      assert_eq!(
          text(cx, RUN_SHEET_UNSURE_ID).as_deref(),
          Some("The run could not be read again, so nothing can be approved here. Open it from Changes once it is listed.")
      );
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      assert_eq!(opened.tools.sent().len(), 1);
  }

  #[gpui_kit::test]
  fn an_answer_that_comes_after_the_sheet_closed_is_a_notification(cx: &mut TestAppContext) {
      let refusal = "the plan is not the one shown: read the run again and approve what it shows";
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      press(cx, opened.window, "escape");
      opened.tools.answer_run(Err(FakeTools::api_error(409, "plan_changed", refusal)));
      frame(cx, opened.window);
      assert_eq!(text(cx, RUN_SHEET_NOTICE_ID).as_deref(), Some(refusal));
      // closed while it waits and never answered: the notification says APPROVAL_SILENT_TEXT
  }

  #[gpui_kit::test]
  fn a_batch_is_one_decision_that_names_each_run_shown(cx: &mut TestAppContext) {
      // batch 7: runs 1 and 2 awaiting, run 3 failed at its first plan with
      // "request 1 of 1 could not be sent: secret missing: token"
      sheet(cx, &opened, SheetRuns::Batch(batch_id(7)));
      assert_eq!(text(cx, RUN_SHEET_TITLE_ID).as_deref(), Some("Comment: 3 runs"));
      assert_eq!(text(cx, RUN_SHEET_APPROVE_ID).as_deref(), Some("Approve 2 runs"));
      assert_eq!(text(cx, RUN_SHEET_CANCEL_RUN_ID).as_deref(), Some("Cancel the runs not started (2)"));
      assert_eq!(
          text(cx, sheet_says_id(run_id(3))).as_deref(),
          Some("request 1 of 1 could not be sent: secret missing: token")
      );
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      assert_eq!(
          opened.tools.sent(),
          [RunCall::ApproveBatch {
              id: batch_id(7),
              // in the order the sheet lists them
              runs: vec![
                  RunApproval { id: run_id(2), plan_digest: digest("first") },
                  RunApproval { id: run_id(1), plan_digest: digest("first") },
              ],
          }]
      );
      // A refusal approves none: its sentence is said and the batch is listed again.
      opened.tools.answer_batch(Err(FakeTools::api_error(409, "not_approvable",
          "only a run that awaits a decision can be approved: a proposed run not yet approved, or a run in conflict that holds a new plan")));
      frame(cx, opened.window);
      assert!(matches!(
          opened.tools.run_calls.borrow().last(),
          Some(RunCall::List(filter)) if filter.batch == Some(batch_id(7))
      ));
  }

  #[gpui_kit::test]
  fn a_cut_body_is_said_and_approvable_and_hidden_characters_or_a_plan_not_whole_are_not(cx: &mut TestAppContext) {
      // run 1: a body of size 20,000; run 2: the first plan with `hidden_characters: true`; run 3: 11 requests
      sheet(cx, &opened, SheetRuns::One(run_id(1)));
      assert_eq!(
          text(cx, sheet_cut_id(run_id(1), 1)).as_deref(),
          Some("Only the first 8 KiB are shown. Approving sends all 20000 bytes.")
      );
      assert!(enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      press(cx, opened.window, "escape");
      sheet(cx, &opened, SheetRuns::One(run_id(2)));
      assert_eq!(text(cx, sheet_hidden_id(run_id(2), 1)).as_deref(), Some(HIDDEN_REQUEST_TEXT));
      assert_eq!(text(cx, RUN_SHEET_NOTE_ID).as_deref(), Some(NOT_AS_SENT_TEXT));
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      assert!(enabled(cx, opened.window, RUN_SHEET_CANCEL_RUN_ID));
      click(cx, opened.window, RUN_SHEET_APPROVE_ID);
      assert!(opened.tools.sent().is_empty());
      press(cx, opened.window, "escape");
      sheet(cx, &opened, SheetRuns::One(run_id(3)));
      assert_eq!(text(cx, RUN_SHEET_NOTE_ID).as_deref(), Some(NOT_WHOLE_TEXT));
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      assert!(enabled(cx, opened.window, RUN_SHEET_CANCEL_RUN_ID));
  }

  #[gpui_kit::test]
  fn a_run_that_ended_is_its_record_with_no_approve(cx: &mut TestAppContext) {
      // failed(running(approved(proposed(1, "i-1"))), "the service answered 500 to request 1 of 1", 1)
      assert_eq!(
          text(cx, sheet_says_id(run_id(1))).as_deref(),
          Some("the service answered 500 to request 1 of 1. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
      );
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
      assert!(!enabled(cx, opened.window, RUN_SHEET_CANCEL_RUN_ID));
      // The clock's offset is UTC; each builder moved the time one second on.
      assert_eq!(
          text(cx, sheet_history_id(run_id(1))).as_deref(),
          Some("Proposed · Dec 2, 2026, 9:00 AM\nApproved · Dec 2, 2026, 9:00 AM\nRunning · Dec 2, 2026, 9:00 AM\nFailed · Dec 2, 2026, 9:00 AM")
      );
  }

  #[gpui_kit::test]
  fn a_command_is_shown_one_argument_at_a_time_and_an_outcomes_link_opens_only_itself(cx: &mut TestAppContext) {
      // run 2: done(running(local_command(2, "e-1")), Some("Finished docs"))
      sheet(cx, &opened, SheetRuns::One(run_id(2)));
      assert_eq!(text(cx, sheet_command_id(run_id(2))).as_deref(), Some("work finish --area docs --json"));
      press(cx, opened.window, "escape");
      // run 3: done, its outcome's url "https://example.invalid/octo-org/widgets/issues/7#c1"
      sheet(cx, &opened, SheetRuns::One(run_id(3)));
      click(cx, opened.window, sheet_link_id(run_id(3)));
      assert_eq!(opened_urls(cx), ["https://example.invalid/octo-org/widgets/issues/7#c1"]);
      // run 4: done, its outcome's url "javascript:alert(1)": no element sheet_link_id(run_id(4)) is drawn
  }

  #[gpui_kit::test]
  fn cancel_run_cancels_and_a_dropped_connection_offers_nothing(cx: &mut TestAppContext) {
      click(cx, opened.window, RUN_SHEET_CANCEL_RUN_ID);
      assert_eq!(opened.tools.sent(), [RunCall::Cancel(run_id(1))]);
      opened.tools.answer_run(Ok(cancelled(proposed(1, "i-1"), None)));
      frame(cx, opened.window);
      assert_eq!(text(cx, sheet_run_id(run_id(1))).as_deref(), Some("Issue i-1: Cancelled"));
      // another sheet, on run 2: the connection drops
      dispatch(cx, &opened, Action::ConnectionChanged(Connection::Reconnecting));
      assert_eq!(text(cx, RUN_SHEET_OFFLINE_ID).as_deref(), Some(NOT_CONNECTED_TEXT));
      // a wait in flight when it drops: RUN_SHEET_SAID_ID keeps APPROVAL_SILENT_TEXT beside it
      assert!(!enabled(cx, opened.window, RUN_SHEET_APPROVE_ID));
  }
  ```

  And `crates/app/tests/actions_log.rs`, a test binary of its own with one test, made as `crates/app/tests/secrets_log.rs` is (the process's global subscriber at TRACE, captured; no failure message prints the log):

  ```rust
  /// Values no log line may hold. Every fixture of this file is built from them.
  const NEVER: [&str; 10] = [
      "Zebra-label-41", "Zebra title 42", "zebra-record-43", "zebra-summary-44", "/zebra-path-45",
      "zebra-header-46", "zebra-key-47", "zebra-body-48", "zebra-error-49", "zebra-runtime-50",
  ];

  #[gpui_kit::test]
  fn the_log_holds_nothing_of_a_run_but_its_ids_and_state(cx: &mut TestAppContext) {
      // a shell whose ShellOptions::runtime_name is "zebra-runtime-50"; a run built from NEVER
      // (label, target title and id, summary, path, header value, secret key, body, error)
      // open its sheet; Enter; open it again; Approve; a refusal whose message is "zebra-error-49";
      // the read's answer; Show the new plan; Tab to Approve and Enter; Approve with no answer until
      // the timeout; the sheet closed while a cancel waits, then refused; the connection drops
      let log = captured();
      for value in NEVER {
          assert!(!log.contains(value), "the log holds a value it must not");
      }
      // and it does say that something happened: a line names the run's id
      assert!(log.contains(&run_id(1).to_string()));
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test run_sheet --test actions_log`
  Expected: it does not compile (`views::run_sheet` is not a module).

- [ ] **Step 3: Write `views/run_sheet.rs`** by Interfaces and the rules. The wait is the Record panel's (`views/record_pane/actions.rs`, `wait_for`): `answered(command, timer)` raced against a `oneshot` the sheet fires when the connection drops.

- [ ] **Step 4: Run the tests**

  Run: `cargo test -p smithagents-app --test run_sheet --test actions_log --test vocabulary`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/views/run_sheet.rs crates/app/src/views/mod.rs crates/app/tests/run_sheet.rs crates/app/tests/actions_log.rs
  git commit -m "feat(app): the approval sheet approves the plan it showed, and no other"
  ```

### Task 6: The Changes tool

**Files:**
- Create: `crates/app/src/views/action_runs_watch.rs`, `crates/app/src/views/changes.rs`, `crates/app/tests/changes_pane.rs`
- Modify: `crates/app/src/views/mod.rs` (two `pub mod` lines), `crates/app/src/views/rail.rs` (`rail` gains the Changes button), `crates/app/src/views/bottom_pane.rs` (`bottom_pane` takes an `AnyView`), `crates/app/src/shell.rs` (below), `crates/app/tests/actions_log.rs` (its steps)

**Interfaces:**
- Consumes: Tasks 1 to 5; `crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL}`; `crate::view_models::{command_error_text, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT}`; `crate::views::tool_view::ToolViewEvent`; `crate::views::tool_table::note_line`; `gpui_kit::assets::IconName::ListChecks`.
- Produces:
  ```rust
  // crate::views::action_runs_watch
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum RunsRead { Idle, Reading, Failed(String) }
  pub struct ActionRunsWatch { /* private */ }
  impl ActionRunsWatch {
      pub(crate) fn new(state: Entity<ShellState>, cx: &mut Context<Self>) -> Self;  // reads at once when the model is connected
      pub(crate) fn first(&self) -> &RunsRead;          // the two listings at connect
      pub(crate) fn older(&self) -> &RunsRead;          // the older page asked for
      pub(crate) fn read_again(&mut self, cx: &mut Context<Self>);
      pub(crate) fn read_older(&mut self, cx: &mut Context<Self>);
  }

  // crate::views::changes
  pub struct ChangesView { /* private */ }
  impl ChangesView {
      pub(crate) fn new(state: Entity<ShellState>, watch: Entity<ActionRunsWatch>, cx: &mut Context<Self>) -> Self;
  }
  impl EventEmitter<ToolViewEvent> for ChangesView {}
  impl Focusable for ChangesView { .. }
  pub const CHANGES_VIEW_ID: &str = "changes-view";
  pub const CHANGES_TITLE_ID: &str = "changes-title";
  pub const CHANGES_OF_ID: &str = "changes-of";
  pub const CHANGES_NOTE_ID: &str = "changes-note";
  pub const CHANGES_TRY_AGAIN_ID: &str = "changes-try-again";
  pub const CHANGES_OLDER_ID: &str = "changes-older";
  pub const CHANGES_CLOSE_ID: &str = "changes-close";
  pub fn changes_row_id(run: ActionRunId) -> ElementId;        // named RunRowVm::accessible_label
  pub fn changes_open_id(run: ActionRunId) -> ElementId;       // `Review…` or `Details…`
  pub fn changes_review_all_id(run: ActionRunId) -> ElementId; // `Review all <n>…`

  // crate::views::rail
  pub const RAIL_CHANGES_ID: &str = "rail-changes";
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct ChangesButton { pub selected: bool, pub awaiting: usize }
  pub fn rail(active, on_select, feedback, changes: ChangesButton, on_changes: impl Fn(&mut Window, &mut App) + 'static, tools, on_tool, native, cx) -> impl IntoElement;

  // crate::shell::Shell
  pub fn select_changes(&mut self, window: &mut Window, cx: &mut App);
  pub fn changes_shown(&self) -> bool;       // the bottom pane is open on Changes
  ```
- **The watch.** When the model's connection becomes `Connected` (and at `new` when it already is), it sends two listings at once through `tool_commands()`, `RunFilter { approved: Some(false), limit: Some(200), ..Default::default() }` then `RunFilter { limit: Some(200), ..Default::default() }`, each at most `command_timeout`. Both answered: `Action::ActionRunsLoaded { newest, awaiting }`. Either failed or silent: `Action::ActionRunsUnknown` and `RunsRead::Failed` with `command_error_text` of the error through `shown_text` at 1,024, or `DAEMON_SILENT_TEXT`. When the connection drops, the reads in flight are dropped, the older read among them, and both reads are `Idle` (so `Show older` is offered again after the next connect); what the model holds stays. `read_older` takes `model.action_runs().epoch()` at the moment it SENDS (ruled while Task 2 was built: an older page is applied by the model only when its epoch is still the current one, and `load` and `forget` each raise the epoch), sends `RunFilter { before: older_before(), limit: Some(50), .. }` and dispatches `Action::ActionRunsOlderLoaded { epoch, page }` with that epoch; its "being read" state is cleared when the answer comes back even when the model dropped the page; it does nothing while one is being read, when `complete()`, or with no `older_before`. With no commands (an offline shell) nothing is asked. It logs counts and a refusal's status and code only.
- **Changes.** A heading row (`Changes`, and `Close`, which emits `ToolViewEvent::Close`), then `changes_of_text(runtime_name)`, then the rows of `run_rows` in one column that scrolls: each a group with its status in its token's colour, its action, record, plugin, age and what it says on one line each cut with an ellipsis, then its buttons. Under the rows, `Show older` unless `complete()`. In the rows' place, one note: `NOT_CONNECTED_TEXT` with no commands; `LOADING_TEXT` while the first read runs and the model is not `known()`; `RUNS_UNREAD_TEXT` and the reason, with a `Try again` button that calls `read_again`, after it failed; `NO_RUNS_TEXT` when known and empty. The open button calls `run_sheet::open(state, SheetRuns::One(id), ..)`; `Review all <n>…` opens `SheetRuns::Batch`.
- **The rail.** The Changes button is drawn after the built-in entries and before the tools' divider: `IconName::ListChecks`, the tooltip and accessible name `changes_button_label(awaiting)`, selected while `ChangesButton::selected`, and the dot the tools' buttons carry, in `status-warn`, while `awaiting` is above 0.
- **The shell** (`shell.rs`; every other line of it stays):
  - new fields `runs_watch: Entity<ActionRunsWatch>`, `changes: Entity<ChangesView>`, `changes_shown: bool` (the bottom pane shows Changes in place of its tool; never saved), made in `Shell::new` beside `bottom_pane`; a subscription to `changes`' `ToolViewEvent::Close` that calls `close_bottom_pane`.
  - `select_changes`: when the bottom pane is open on Changes, `close_bottom_pane`; else it remembers the focus as `show_bottom_tool` does, sets `changes_shown`, opens the pane, focuses the Changes view.
  - `select_tool` takes a bottom tool as shown only while `!changes_shown` (with Changes over it, the tool's button shows the tool; it does not close the pane). `show_bottom_tool` clears `changes_shown`. `bottom_pane_shown` is also true while `bottom.open && changes_shown`. `shown_tools` leaves the bottom tool out while `changes_shown`. `close_bottom_pane` counts the Changes view's focus as the pane's.
  - `render`: the bottom pane draws the Changes view while `changes_shown`, else the tool's view as today; `rail(..)` is given `ChangesButton { selected: self.changes_shown && self.bottom.open, awaiting: model.action_runs().awaiting() }` and a callback to `select_changes`.
  - `ShellState::bottom_tool` and `app-state.json` are not written for Changes, and the layout's saved `open` is left as the shell saves it today (Decision 5).
  - These seven functions and the two new methods are the whole of this plan's edits to `shell.rs` but for Task 11's one observer in `Shell::new`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/changes_pane.rs`; the shell of `record_pane.rs`'s `open_with`, clock fixed at `2026-12-02T12:00:00Z`):

  ```rust
  #[gpui_kit::test]
  fn the_runs_are_read_once_connected_and_changes_lists_them(cx: &mut TestAppContext) {
      let opened = open_with(cx, ShellOptions::default());
      assert_eq!(
          *opened.tools.run_calls.borrow(),
          [
              RunCall::List(RunFilter { approved: Some(false), limit: Some(200), ..Default::default() }),
              RunCall::List(RunFilter { limit: Some(200), ..Default::default() }),
          ]
      );
      click(cx, opened.window, RAIL_CHANGES_ID);
      assert!(opened.shell.read_with(cx, |shell, _| shell.changes_shown()));
      assert_eq!(text(cx, CHANGES_OF_ID).as_deref(), Some("Runs of plugin actions, carried out by the daemon on this computer."));
      assert_eq!(text(cx, CHANGES_NOTE_ID).as_deref(), Some("Loading…"));
      opened.tools.answer_runs(Ok(vec![proposed(1, "i-1")]));
      opened.tools.answer_runs(Ok(vec![at(done(running(approved(proposed(2, "i-2"))), None), 5), proposed(1, "i-1")]));
      frame(cx, opened.window);
      assert_eq!(
          text(cx, changes_row_id(run_id(1))).as_deref(),
          Some("Awaiting your approval: Comment on Issue i-1, github, 3h")
      );
      assert_eq!(text(cx, changes_open_id(run_id(1))).as_deref(), Some("Review…"));
      assert_eq!(text(cx, changes_open_id(run_id(2))).as_deref(), Some("Details…"));
      // No command was sent by listing.
      assert!(opened.tools.sent().is_empty());
  }

  #[gpui_kit::test]
  fn the_rail_button_counts_what_awaits(cx: &mut TestAppContext) {
      // loaded: runs 1 and 2 awaiting
      assert_eq!(text(cx, RAIL_CHANGES_ID).as_deref(), Some("Changes (2 awaiting your approval)"));
      dispatch(cx, &opened, event(1, approved(proposed(1, "i-1"))));
      assert_eq!(text(cx, RAIL_CHANGES_ID).as_deref(), Some("Changes (1 awaiting your approval)"));
      dispatch(cx, &opened, event(2, cancelled(proposed(2, "i-2"), None)));
      assert_eq!(text(cx, RAIL_CHANGES_ID).as_deref(), Some("Changes"));
  }

  #[gpui_kit::test]
  fn a_failed_read_says_why_and_try_again_reads_again(cx: &mut TestAppContext) {
      opened.tools.answer_runs(Err(FakeTools::api_error(500, "internal", "the store failed")));
      opened.tools.answer_runs(Ok(Vec::new()));
      click(cx, opened.window, RAIL_CHANGES_ID);
      assert_eq!(text(cx, CHANGES_NOTE_ID).as_deref(), Some("The runs could not be read: the store failed"));
      click(cx, opened.window, CHANGES_TRY_AGAIN_ID);
      assert_eq!(opened.tools.run_calls.borrow().len(), 4);
      // both answered empty: "No runs yet."
  }

  #[gpui_kit::test]
  fn show_older_reads_the_page_after_the_last_listed_until_one_is_empty(cx: &mut TestAppContext) {
      // (ruled while Task 2 was built) a sibling test: the connection drops and comes back while an older read is in flight:
      // its answer is not applied (the model's epoch moved with the new listings, or the watch dropped the read), and Show older works again after.
      // newest: runs 2 and 1; awaiting: run 9, proposed ten hours before
      click(cx, opened.window, CHANGES_OLDER_ID);
      assert_eq!(
          opened.tools.run_calls.borrow().last(),
          Some(&RunCall::List(RunFilter { before: Some(run_id(1)), limit: Some(50), ..Default::default() }))
      );
      opened.tools.answer_runs(Ok(Vec::new()));
      frame(cx, opened.window);
      assert!(!drawn(cx, opened.window, CHANGES_OLDER_ID));
  }

  #[gpui_kit::test]
  fn a_row_opens_its_runs_sheet_and_review_all_its_batch(cx: &mut TestAppContext) {
      // runs 1 and 2 of batch 7 await
      click(cx, opened.window, changes_open_id(run_id(1)));
      assert_eq!(text(cx, RUN_SHEET_TITLE_ID).as_deref(), Some("Comment: Issue i-1"));
      press(cx, opened.window, "escape");
      click(cx, opened.window, changes_review_all_id(run_id(1)));
      assert_eq!(text(cx, RUN_SHEET_TITLE_ID).as_deref(), Some("Comment: 2 runs"));
  }

  #[gpui_kit::test]
  fn changes_takes_the_bottom_pane_and_gives_the_tool_back(cx: &mut TestAppContext) {
      // GitHub loaded; its tool github:issues open in the bottom pane
      click(cx, opened.window, RAIL_CHANGES_ID);
      assert!(drawn(cx, opened.window, CHANGES_VIEW_ID));
      assert!(opened.shell.read_with(cx, |shell, cx| shell.shown_tools(cx).is_empty()));
      click(cx, opened.window, tool_button_id("github:issues"));
      assert!(!drawn(cx, opened.window, CHANGES_VIEW_ID));
      // The tool is shown again: its table is drawn and the pane is open.
      assert!(drawn(cx, opened.window, TOOL_TABLE_ID));
      assert!(opened.shell.read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
      assert_eq!(opened.shell.read_with(cx, |shell, cx| shell.shown_tools(cx)), ["github:issues"]);
      click(cx, opened.window, RAIL_CHANGES_ID);
      click(cx, opened.window, CHANGES_CLOSE_ID);
      assert!(!opened.shell.read_with(cx, |shell, cx| shell.bottom_pane_shown(cx)));
      // Nothing was saved for Changes: the bottom pane's tool is still the plugin's.
      assert_eq!(opened.state.read_with(cx, |state, _| state.bottom_tool().map(str::to_owned)).as_deref(), Some("github:issues"));
  }

  #[gpui_kit::test]
  fn a_reconnect_reads_the_runs_again_and_an_offline_shell_asks_nothing(cx: &mut TestAppContext) {
      dispatch(cx, &opened, Action::ConnectionChanged(Connection::Reconnecting));
      assert_eq!(opened.tools.runs_awaited(), 0);
      dispatch(cx, &opened, Action::ConnectionChanged(Connection::Connected));
      assert_eq!(opened.tools.run_calls.borrow().len(), 4);
      // a shell with no tool commands and no link: Changes says "Not connected to the daemon"
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test changes_pane`
  Expected: it does not compile.

- [ ] **Step 3: Write the watch, the view, the rail's button and the shell's additions.** Add to `actions_log.rs`'s test: Changes opened on runs built from `NEVER`, a failed read whose message is `zebra-error-49`, `Show older`, a row's button.

- [ ] **Step 4: Run the tests, and the tests of what was touched**

  Run: `cargo test -p smithagents-app --test changes_pane --test actions_log --test rail --test shell_ui --test tools_pane --test record_pane --test vocabulary`
  Expected: PASS; no existing test of the rail, the bottom pane or the shell changed but for `rail`'s new arguments.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/views/action_runs_watch.rs crates/app/src/views/changes.rs crates/app/src/views/mod.rs crates/app/src/views/rail.rs crates/app/src/views/bottom_pane.rs crates/app/src/shell.rs crates/app/tests/changes_pane.rs crates/app/tests/actions_log.rs
  git commit -m "feat(app): Changes lists the runs of the shown runtime's daemon"
  ```

### Task 7: The form renderer

**Files:**
- Create: `crates/app/src/form_vm.rs`, `crates/app/src/views/input_form.rs`, `crates/app/tests/form_vm.rs`, `crates/app/tests/input_form.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod form_vm;`), `crates/app/src/views/mod.rs` (`pub mod input_form;`)

**Interfaces:**
- Consumes: `smithagents_core::action::InputInfo`; `ToolCommands::plugin_items`; `smithagents_client::PluginItemsParams`; `crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS}`; `crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL}`; the single-line and growing inputs as `views/settings/secrets.rs` and `views/intents/create.rs` make them, a menu button as `views/settings/agent_defaults.rs` makes one, the kit's `Checkbox`.
- Produces:
  ```rust
  // crate::form_vm: nothing here knows an action; plugin settings will use it too
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Choice { pub value: String, pub label: String }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum FieldKind {
      Text, Multiline, Number, Bool, Datetime, Choice(Vec<Choice>), Tags, Link,
      /// One of the records of `resource` of `plugin`: its id is sent, its title shown.
      Record { plugin: String, resource: String },
      /// A type this app does not know, by its name.
      Unknown(String),
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct FormField { pub key: String, pub label: String, pub kind: FieldKind, pub required: bool }
  /// What a field holds on screen.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Entry { Text(String), Bool(bool), Choice(Option<String>) }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Problem { pub key: String, pub text: String }

  pub fn action_fields(plugin: &str, inputs: &[InputInfo]) -> Vec<FormField>;
  pub fn empty_entry(kind: &FieldKind) -> Entry;       // Text(""), Bool(false) or Choice(None)
  pub fn form_values(fields: &[FormField], entries: &[Entry]) -> Result<serde_json::Value, Vec<Problem>>;
  pub fn record_choices(page: &ItemsPage) -> Vec<Choice>;   // id, and the title as shown (else the id)
  pub const RECORD_CHOICES_LIMIT: u32 = 200;

  // crate::views::input_form
  pub struct InputForm { /* private */ }
  impl InputForm {
      pub fn new(state: Entity<ShellState>, fields: Vec<FormField>, window: &mut Window, cx: &mut Context<Self>) -> Self;
      pub fn values(&self, cx: &App) -> Result<serde_json::Value, Vec<Problem>>;
      pub fn show_problems(&mut self, problems: Vec<Problem>, cx: &mut Context<Self>);
      pub fn can_submit(&self) -> bool;                  // no field is Unknown
      pub fn focus_first(&self, window: &mut Window, cx: &mut App);
  }
  pub fn form_control_id(key: &str) -> ElementId;        // "form-control-<key>": the input, checkbox or menu button, named by the field's label
  pub fn form_choice_id(key: &str, index: usize) -> ElementId;
  pub fn form_problem_id(key: &str) -> ElementId;
  pub fn form_note_id(key: &str) -> ElementId;           // a record field's loading, failure or "only the first" line
  pub fn form_retry_id(key: &str) -> ElementId;
  ```
- `action_fields`: by `InputInfo::ty`: `text` → `Text`, or `Multiline` when `multiline`, or `Record` when `options_from` is set; `number`, `bool`, `datetime`, `tags`, `link` by name; `enum` → `Choice` of its `values` (value, and label through `shown_text` at 128); anything else → `Unknown(ty)`. Labels through `shown_text` at 128, the key when nothing is left.
- `form_values` (Decision 15), key by key in the fields' order:

  | Kind | Entry | Sent |
  |---|---|---|
  | `Text`, `Multiline`, `Datetime`, `Link` | `Text(t)` | `t` exactly as typed; left out when `t` is empty |
  | `Number` | `Text(t)` | left out when `t.trim()` is empty; an integer when it parses as `i64`, else a finite `f64`; else the problem `<label> must be a number.` |
  | `Bool` | `Bool(b)` | `b`, always |
  | `Choice`, `Record` | `Choice(v)` | the value; left out for `None` |
  | `Tags` | `Text(t)` | the parts between commas, each trimmed, the empty ones dropped; left out when none is left |
  | `Unknown` | any | the problem `This version of the app cannot ask for <label>.` |

  A required field that is left out is the problem `<label> is required.` Every problem is returned, in the fields' order; with any, nothing is sent.
- `InputForm`: one control a field, its label above it and its problem under it (`destructive`); a `Multiline` grows with its text; a `Bool` is a checkbox named by its label; a `Choice` is a menu button showing the chosen label (`Choose…` with none; an optional one lists `None` first); a `Record` is such a button whose choices are the first page of its resource (`PluginItemsParams { limit: Some(200), sort: Some("title".into()), ..Default::default() }`, read once when the form is made, at most `command_timeout`): `Loading…` while it reads; `The choices could not be read: <reason>` and `Try again` when it fails; `Only the first 200 are listed.` when the page has a `next`. The form logs nothing of a key's value, a label or a choice.

- [ ] **Step 1: Write the failing tests.** `crates/app/tests/form_vm.rs` (pure):

  ```rust
  /// body (text, multiline, required, "Comment"), title (text), count (number, "Count"), draft (bool),
  /// due (datetime), state (enum open/closed, required), labels (tags), link (link),
  /// area (text, options_from "area"), colour (type "colour", "Colour")
  fn inputs() -> Vec<InputInfo>;

  #[test]
  fn each_input_gets_its_kind() {
      let kinds: Vec<FieldKind> = action_fields("work", &inputs()).into_iter().map(|f| f.kind).collect();
      assert_eq!(kinds[0], FieldKind::Multiline);
      assert_eq!(kinds[8], FieldKind::Record { plugin: "work".into(), resource: "area".into() });
      assert_eq!(kinds[9], FieldKind::Unknown("colour".into()));
      // and Text, Number, Bool, Datetime, Choice([open "Open", closed "Closed"]), Tags, Link between
  }

  #[test]
  fn what_is_sent_is_what_was_typed_and_an_empty_box_is_left_out() {
      let fields = &action_fields("work", &inputs())[..9];
      let entries = [
          Entry::Text(" two\nlines ".into()), Entry::Text(String::new()), Entry::Text(" 7 ".into()),
          Entry::Bool(false), Entry::Text("2026-12-24T10:00:00Z".into()), Entry::Choice(Some("closed".into())),
          Entry::Text("bug, , docs ".into()), Entry::Text(String::new()), Entry::Choice(Some("area-1".into())),
      ];
      assert_eq!(
          form_values(fields, &entries).unwrap(),
          serde_json::json!({
              "body": " two\nlines ", "count": 7, "draft": false, "due": "2026-12-24T10:00:00Z",
              "state": "closed", "labels": ["bug", "docs"], "area": "area-1",
          })
      );
      // "1.5" is sent as 1.5
  }

  #[test]
  fn a_required_field_left_empty_and_a_number_that_is_none_are_problems() {
      // body "", count "seven", state None
      assert_eq!(
          form_values(fields, &entries).unwrap_err(),
          [
              Problem { key: "body".into(), text: "Comment is required.".into() },
              Problem { key: "count".into(), text: "Count must be a number.".into() },
              Problem { key: "state".into(), text: "State is required.".into() },
          ]
      );
      // "NaN" and "inf" are no numbers either
  }

  #[test]
  fn a_field_of_a_type_the_app_does_not_know_is_never_sent() {
      // the tenth field alone: Err([Problem { key: "colour", text: "This version of the app cannot ask for Colour." }])
  }
  ```

  `crates/app/tests/input_form.rs` (headless; the test makes an `InputForm` and shows it in a dialog of its own, `window.open_dialog(cx, move |dialog, _, _| dialog.child(form.clone()))`; it types as `secrets_pane.rs` types into `SECRET_FIELD_INPUT_ID`):

  ```rust
  #[gpui_kit::test]
  fn a_form_draws_a_control_for_each_field_and_reads_back_what_was_typed(cx: &mut TestAppContext) {
      // typed: body "hello", count "7"; draft clicked; state's menu opened and "Closed" chosen
      assert_eq!(values(cx, &form).unwrap(), json!({"body": "hello", "count": 7, "draft": true, "state": "closed"}));
      // each control is named by its field's label
  }

  #[gpui_kit::test]
  fn a_record_field_lists_its_resources_records_by_title_and_sends_the_id(cx: &mut TestAppContext) {
      assert_eq!(
          opened.tools.calls.borrow().last(),
          Some(&ToolCall::Items {
              plugin: "work".into(),
              resource: "area".into(),
              params: PluginItemsParams { limit: Some(200), sort: Some("title".into()), ..Default::default() },
          })
      );
      assert_eq!(text(cx, form_note_id("area")).as_deref(), Some("Loading…"));
      opened.tools.answer_items(Ok(page(vec![item("area-1", "Docs", json!({})), item("area-2", "Site", json!({}))], Some("next"))));
      assert_eq!(text(cx, form_note_id("area")).as_deref(), Some("Only the first 200 are listed."));
      // the menu lists "Docs" and "Site"; choosing "Site" sends {"area": "area-2"}
      // a failed read: "The choices could not be read: the store failed", and Try again reads once more
  }

  #[gpui_kit::test]
  fn problems_are_drawn_under_their_fields_and_an_unknown_type_cannot_be_submitted(cx: &mut TestAppContext) {
      // show_problems(values().unwrap_err()): form_problem_id("body") reads "Comment is required."
      // a form with the colour field: can_submit() is false, and its line reads
      // "This version of the app cannot ask for Colour."
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test form_vm --test input_form`
  Expected: it does not compile.

- [ ] **Step 3: Write `form_vm.rs`, then `views/input_form.rs`.** Every input entity is made in `InputForm::new`, never in a render.

- [ ] **Step 4: Run the tests**

  Run: `cargo test -p smithagents-app --test form_vm --test input_form --test vocabulary`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/form_vm.rs crates/app/src/views/input_form.rs crates/app/src/lib.rs crates/app/src/views/mod.rs crates/app/tests/form_vm.rs crates/app/tests/input_form.rs
  git commit -m "feat(app): one form renderer for what a person gives an action"
  ```

### Task 8: A plugin's actions on a record's detail

This task offers the actions that take no input. Task 9 adds the form and offers the rest.

**Files:**
- Create: `crates/app/src/actions_vm.rs`, `crates/app/src/views/action_start.rs`, `crates/app/src/views/record_pane/plugin_actions.rs`, `crates/app/tests/actions_vm.rs`, `crates/app/tests/record_plugin_actions.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod actions_vm;`), `crates/app/src/views/mod.rs` (`pub mod action_start;`), `crates/app/src/views/question.rs` (`Question::confirm_ignores_enter`, and `false` at each of its callers: `views/record_pane/actions.rs`, `views/intents/actions.rs`, `views/settings/secrets.rs`), `crates/app/src/views/record_pane.rs` (`mod plugin_actions;`, a field `starter` and its observer, one `.children(..)` after the host actions' row, the module doc's **What it offers**), `crates/app/tests/common/tools.rs` (two builders), `crates/app/tests/actions_log.rs` (its steps)

**Interfaces:**
- Consumes: Tasks 1 to 5; `smithagents_core::action::{ActionInfo, StartRunsRequest}`; `smithagents_core::plugin::{PluginStatus, PluginState}`; `crate::view_models::{command_error_text, NOT_CONNECTED_TEXT}`; `crate::views::question::{ask, Question}`; `RecordPanel`'s `RecordKey` (the row compares the selected record itself: `actions.rs`'s `shows` is private to that module and stays so).
- Produces:
  ```rust
  // crate::actions_vm
  pub const MAX_SELECTION: usize = 50;
  pub const MAX_NAMED_RECORDS: usize = 5;
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct OfferTarget { pub id: String, pub title: String }
  /// A press as its button was drawn: the action, and what it applies to.
  #[derive(Debug, Clone, PartialEq)]
  pub struct Offer { pub plugin_id: String, pub action: ActionInfo, pub resource: Option<String>, pub targets: Vec<OfferTarget> }
  pub fn record_actions<'p>(plugin: &'p PluginStatus, resource: &str) -> Vec<&'p ActionInfo>;     // scope row or selection
  pub fn selection_actions<'p>(plugin: &'p PluginStatus, resource: &str) -> Vec<&'p ActionInfo>;  // scope selection
  pub fn toolbar_actions<'p>(plugin: &'p PluginStatus, resource: &str) -> Vec<&'p ActionInfo>;    // scope resource, then the plugin's own
  pub fn is_remote(action: &ActionInfo) -> bool;
  pub fn button_label(action: &ActionInfo) -> String;
  pub fn start_request(offer: &Offer, inputs: serde_json::Value) -> StartRunsRequest;
  pub fn open_runs<'m>(offer: &Offer, runs: &'m ActionRunsModel) -> Vec<&'m ActionRun>;            // ActionRunsModel::open_run of each target (of none, for no target)
  pub fn records_text(offer: &Offer) -> Option<String>;
  pub fn local_runs_text(runtime: &str) -> String;
  pub fn local_question(offer: &Offer, plugin_name: &str, runtime: &str) -> String;
  pub fn local_question_title(label: &str) -> String;
  pub fn start_failed_title(label: &str) -> String;
  pub fn in_progress_text(open: usize) -> String;
  pub fn started_text(label: &str) -> String;

  // crate::views::action_start
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum StarterEvent { Started }        // a start was answered with its runs
  pub struct ActionStarter { /* private */ }
  impl ActionStarter {
      pub(crate) fn new(state: Entity<ShellState>, cx: &mut Context<Self>) -> Self;
      pub(crate) fn busy(&self) -> bool;   // a start waits for its answer
      pub(crate) fn begin(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>);
  }
  impl EventEmitter<StarterEvent> for ActionStarter {}
  pub const ACTION_NOTICE_ID: &str = "action-notice";      // a notification's text, a Label
  pub const LOCAL_QUESTION_TITLE_ID: &str = "action-question-title";
  pub const LOCAL_QUESTION_TEXT_ID: &str = "action-question-text";
  pub const LOCAL_QUESTION_CANCEL_ID: &str = "action-question-cancel";
  pub const LOCAL_QUESTION_RUN_ID: &str = "action-question-run";

  // crate::views::record_pane
  pub const RECORD_PLUGIN_ACTIONS_ID: &str = "record-plugin-actions";
  pub fn record_action_id(action: &str) -> ElementId;      // "record-action-<action id>"

  // tests/common/tools.rs
  /// `github_status()` with five actions, in this order: `check` (`Check sign-in`, remote, no applies_to);
  /// `comment` (`Comment`, remote, row, issue and pull_request, input `body`: text, multiline, required,
  /// `Comment`); `close` (`Close issue`, remote, row, issue); `add_labels` (`Add labels`, remote, selection,
  /// issue, input `labels`: tags, required, `Labels`); `refresh` (`Refresh`, local, resource, issue).
  pub fn github_with_actions() -> PluginStatus;
  /// A built-in plugin `work` (`Work`), ready: resource `effort` (`Efforts`), one bottom tool
  /// `work:efforts`, and three local actions on `effort`: `finish` (`Finish`, row, no input), `reap`
  /// (`Reap`, row, input `force`: bool, `Force`) and `retire` (`Retire`, selection, no input).
  pub fn work_status() -> PluginStatus;
  ```
- The rules of `actions_vm`:
  - Nothing is offered unless the plugin's `state` is `PluginState::Ready`, the action's `effect` is `remote` or `local`, and its scope is one this app knows (Decision 11). `record_actions` and `selection_actions` keep the manifest's order. `toolbar_actions` is the actions of scope `resource` that apply to the resource, in the manifest's order, then the plugin's own, in the manifest's order.
  - `button_label`: the label through `shown_text` at 128 (the action's id when nothing is left), then `…`: every action opens something first.
  - `start_request`: `resource` as the offer's, `targets` the targets' ids in order, `inputs` as given.
  - `records_text`: `None` for no target; one: its title; up to five: the titles joined by `, `; more: the first five, then ` and <n> more`. Each title through `shown_text` at 200, the id when nothing is left.
- The texts (exact):

  | Name | Text |
  |---|---|
  | `local_question_title(label)` | `Run <label>?` |
  | `local_runs_text(runtime)` | `The daemon on <runtime> runs the plugin's command there; the command line it ran is shown in Changes.` |
  | `local_question`, with records | `<label> of <plugin>, on <records_text>. ` then `local_runs_text` |
  | `local_question`, with none | `<label> of <plugin>. ` then `local_runs_text` |
  | `RUN_LABEL` (the question's confirm, and Task 9's submit for a local action) | `Run` |
  | `start_failed_title(label)` | `Could not start <label>` |
  | `START_SILENT_TEXT` | `The daemon did not answer in time. The runs may still have been started, and a local one may have run: look in Changes before you start this again.` |
  | `in_progress_text(n)` | `A run of this action on <n> of these records has not ended. Open Changes to approve or cancel it first.` |
  | `started_text(label)` | `<label> started` |
- The rules of `ActionStarter::begin`, in order:
  1. Nothing while `busy()`. With no commands or no connection: a notification, `start_failed_title` over `NOT_CONNECTED_TEXT`.
  2. **An open run first** (Decision 9): `open_runs(&offer, model)`. One target (or none) and one such run: `run_sheet::open(state, SheetRuns::One(run.id), ..)` and nothing else. More targets and any such run: a notification, `start_failed_title` over `in_progress_text(count)`, and nothing else.
  3. **A local action asks first** (decision 116): `question::ask` with `local_question_title`, `local_question(offer, plugin_name, runtime_name)` and the confirm `RUN_LABEL`, under the four `LOCAL_QUESTION_*` ids. `Cancel` has the focus, Enter and Escape are `Cancel`, and only the confirm button goes on to the start, for the offer the question named. **A remote action with no inputs starts at once**: its start only plans.
  4. **The start**: `start_action_runs(plugin, action id, start_request(..))`, at most `command_timeout`, raced against the connection dropping; one at a time.
  5. **Its runs**: `Action::ActionRunsUpserted(batch.runs)`; `StarterEvent::Started` is emitted. A remote action: `run_sheet::open` on `SheetRuns::One` for one run, `SheetRuns::Batch(batch.id)` for more (also when every run failed its first plan: the sheet says why). A local action: no sheet; a notification of the success kind says `started_text(label)`, and each run of the answer that is neither open nor `done` is a notification of its own (`run_notice`, Task 3). **Nothing of a start goes to the status bar**: `ShellState::set_status` logs its message, and a plugin's label must not be logged.
  6. **A refusal**: a notification, `start_failed_title` over the daemon's sentence.
  7. **No answer**: a notification, `start_failed_title` over `START_SILENT_TEXT`.
  - Every notification here is the window's, its text a `Label` with `ACTION_NOTICE_ID`, keyed by one marker type of this file (`ActionNotice`), so one replaces the last of its family and never a run's notice (Task 11 has its own type).
  - **Enter on the question's confirm.** `question::ask`'s confirm is a kit `Button`, which Enter clicks when it has the focus. This task adds one member to `views/question.rs`'s `Question`, `confirm_ignores_enter: bool`: when true, the confirm button gets an `on_key_down` that stops an Enter keystroke. The starter's question sets it; the questions that exist pass `false` and behave as before.
  - Log lines: the plugin id, the action id, how many targets, a refusal's status and code.
- **The Record panel.** Under the host actions' row (left as it is), a row `RECORD_PLUGIN_ACTIONS_ID` of those of `record_actions(plugin, record.resource)` that have no inputs (Task 9 lifts that), each a button `record_action_id(id)` labelled `button_label`, disabled while the panel's starter is `busy()`. The panel observes its starter (`cx.observe`), so the buttons follow it. A press calls `begin` with the offer drawn: the selected record as it was drawn (its id, its title), its resource and plugin, whatever is selected by then. Each button has a focus handle of its own, focused at the press so a dialog gives the focus back to it, as the host actions' buttons do.

- [ ] **Step 1: Write the failing tests.** `crates/app/tests/actions_vm.rs` (pure):

  ```rust
  fn ids(actions: Vec<&ActionInfo>) -> Vec<&str> { actions.into_iter().map(|a| a.id.as_str()).collect() }

  #[test]
  fn each_place_offers_its_actions() {
      let github = github_with_actions();
      assert_eq!(ids(record_actions(&github, "issue")), ["comment", "close", "add_labels"]);
      assert_eq!(ids(record_actions(&github, "pull_request")), ["comment"]);
      assert!(record_actions(&github, "branch").is_empty());
      assert_eq!(ids(selection_actions(&github, "issue")), ["add_labels"]);
      // `check`, the plugin's own, is first in the manifest and last in the toolbar.
      assert_eq!(ids(toolbar_actions(&github, "issue")), ["refresh", "check"]);
      assert_eq!(ids(toolbar_actions(&github, "repository")), ["check"]);
  }

  #[test]
  fn nothing_is_offered_by_a_plugin_that_is_not_ready_or_for_what_the_app_does_not_know() {
      let waiting = with_state(github_with_actions(), needs_auth());
      assert!(record_actions(&waiting, "issue").is_empty() && toolbar_actions(&waiting, "issue").is_empty());
      // an action whose effect is "teleport", and one whose scope is "galaxy", are in no list
  }

  #[test]
  fn every_label_ends_in_an_ellipsis() {
      // "Comment…", "Close issue…", "Refresh…", "Finish…", "Reap…"; a label of only hidden
      // characters reads as the action's id and "…"
  }

  #[test]
  fn a_start_names_the_resource_and_the_records_in_order() {
      assert_eq!(
          start_request(&offer, json!({"labels": ["bug"]})),
          StartRunsRequest { resource: Some("issue".into()), targets: vec!["i-1".into(), "i-2".into()], inputs: json!({"labels": ["bug"]}) }
      );
      assert_eq!(in_progress_text(2), "A run of this action on 2 of these records has not ended. Open Changes to approve or cancel it first.");
  }

  #[test]
  fn a_local_actions_question_names_the_action_the_plugin_and_each_record() {
      // offer: work's `finish` on the effort "Docs site"
      assert_eq!(local_question_title("Finish"), "Run Finish?");
      assert_eq!(
          local_question(&one, "Work", "this computer"),
          "Finish of Work, on Docs site. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes."
      );
      // seven efforts "E1" to "E7", on another machine:
      assert_eq!(
          local_question(&seven, "Work", "build box"),
          "Retire of Work, on E1, E2, E3, E4, E5 and 2 more. The daemon on build box runs the plugin's command there; the command line it ran is shown in Changes."
      );
      // no record (github's `refresh`): "Refresh of GitHub. The daemon on this computer runs …"
      // a title with a line break or U+202E is one clean line in the question
  }
  ```

  `crates/app/tests/record_plugin_actions.rs` (headless; `record_pane.rs`'s shell and its way of selecting a row; `issue()` is a record of `issue` with id `octo-org/widgets#7` and title `Widget is broken`; `notice(cx)` is `text(cx, ACTION_NOTICE_ID)`):

  ```rust
  #[gpui_kit::test]
  fn a_records_detail_offers_its_plugins_actions_under_the_host_actions(cx: &mut TestAppContext) {
      assert_eq!(text(cx, record_action_id("close")).as_deref(), Some("Close issue…"));
      // the host actions' row is as it was
      assert!(drawn(cx, opened.window, host_action_id(&HostAction::CreateIntent)));
      // a branch's detail has no such row; a plugin that is not ready offers none
  }

  #[gpui_kit::test]
  fn a_remote_action_starts_a_plan_and_opens_its_sheet(cx: &mut TestAppContext) {
      click(cx, opened.window, record_action_id("close"));
      assert_eq!(
          opened.tools.sent(),
          [RunCall::Start {
              plugin: "github".into(),
              action: "close".into(),
              request: StartRunsRequest { resource: Some("issue".into()), targets: vec!["octo-org/widgets#7".into()], inputs: json!({}) },
          }]
      );
      opened.tools.answer_start(Ok(ActionBatch { id: batch_id(1), runs: vec![proposed(1, "octo-org/widgets#7")] }));
      frame(cx, opened.window);
      assert!(drawn(cx, opened.window, RUN_SHEET_ID));
      // Starting approved nothing.
      assert_eq!(opened.tools.sent().len(), 1);
  }

  #[gpui_kit::test]
  fn an_open_run_of_the_action_opens_its_sheet_and_starts_nothing(cx: &mut TestAppContext) {
      // the model holds a proposed run of `close` on octo-org/widgets#7
      click(cx, opened.window, record_action_id("close"));
      assert!(drawn(cx, opened.window, RUN_SHEET_ID));
      assert!(opened.tools.sent().is_empty());
  }

  #[gpui_kit::test]
  fn a_local_action_asks_first_and_cancel_starts_nothing(cx: &mut TestAppContext) {
      // work_status() loaded, the effort "Docs site" selected
      assert_eq!(text(cx, record_action_id("finish")).as_deref(), Some("Finish…"));
      click(cx, opened.window, record_action_id("finish"));
      assert_eq!(text(cx, LOCAL_QUESTION_TITLE_ID).as_deref(), Some("Run Finish?"));
      assert_eq!(
          text(cx, LOCAL_QUESTION_TEXT_ID).as_deref(),
          Some("Finish of Work, on Docs site. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
      );
      assert!(opened.tools.sent().is_empty(), "the press alone starts nothing");
      // Enter is Cancel; so is Escape; so is the Cancel button.
      for close in ["enter", "escape"] {
          press(cx, opened.window, close);
          assert!(opened.tools.sent().is_empty());
          click(cx, opened.window, record_action_id("finish"));
      }
      // Tab to Run, Enter: nothing; Space: one start.
      press(cx, opened.window, "tab");
      press(cx, opened.window, "enter");
      assert!(opened.tools.sent().is_empty());
      press(cx, opened.window, "space");
      assert_eq!(opened.tools.sent().len(), 1);
      opened.tools.answer_start(Ok(ActionBatch { id: batch_id(2), runs: vec![local_command(2, "e-1")] }));
      frame(cx, opened.window);
      assert!(!drawn(cx, opened.window, RUN_SHEET_ID));
      assert_eq!(notice(cx).as_deref(), Some("Finish started"));
      assert_eq!(status_text(cx, &opened), None, "nothing of a start is in the status bar");
      // an answer whose run already failed is a notification of its own: "Finish failed" over its sentence
  }

  #[gpui_kit::test]
  fn a_refused_start_says_the_daemons_sentence(cx: &mut TestAppContext) {
      // `close` pressed; the daemon answers 409 plugin_disabled with its message
      assert_eq!(notice(cx).as_deref(), Some(MESSAGE));
      assert!(!drawn(cx, opened.window, RUN_SHEET_ID));
  }

  #[gpui_kit::test]
  fn a_start_with_no_answer_says_where_to_look(cx: &mut TestAppContext) {
      // command_timeout 5 s; `close` pressed; 5 s pass
      assert_eq!(notice(cx).as_deref(), Some(START_SILENT_TEXT));
      assert_eq!(opened.tools.sent().len(), 1, "nothing is sent again by itself");
      // the same when the connection drops while it waits
  }

  #[gpui_kit::test]
  fn one_start_at_a_time_and_for_the_record_its_button_was_drawn_for(cx: &mut TestAppContext) {
      // while a start waits every plugin action's button is disabled, and enabled again at its answer
      // a press, then another row selected before the answer: the start named the first record
      // a local action's question open, another row selected, Run: the start names the record the question named
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test actions_vm --test record_plugin_actions`
  Expected: it does not compile.

- [ ] **Step 3: Write `actions_vm.rs`, `views/action_start.rs`, `Question::confirm_ignores_enter` and the Record panel's row.** Add to `actions_log.rs`'s test: a plugin whose local action is labelled `Zebra-label-41`, on a record built from `NEVER`: its button pressed, its question cancelled, pressed again and run, its answer; then a remote action refused with `zebra-error-49`, and one with no answer.

- [ ] **Step 4: Run the tests**

  Run: `cargo test -p smithagents-app --test actions_vm --test record_plugin_actions --test record_pane --test intent_actions --test secrets_pane --test actions_log --test vocabulary`
  Expected: PASS; the tests of the three questions that exist unchanged.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/actions_vm.rs crates/app/src/views/action_start.rs crates/app/src/views/question.rs crates/app/src/views/record_pane/actions.rs crates/app/src/views/intents/actions.rs crates/app/src/views/settings/secrets.rs crates/app/src/views/record_pane.rs crates/app/src/views/record_pane/plugin_actions.rs crates/app/src/lib.rs crates/app/src/views/mod.rs crates/app/tests/actions_vm.rs crates/app/tests/record_plugin_actions.rs crates/app/tests/common/tools.rs crates/app/tests/actions_log.rs
  git commit -m "feat(app): a record's detail offers its plugin's actions, and a local one asks first"
  ```

### Task 9: An action's form

**Files:**
- Create: `crates/app/tests/action_form.rs`
- Modify: `crates/app/src/views/action_start.rs` (the form dialog; rule 3 of `begin`), `crates/app/src/actions_vm.rs` (the form's texts), `crates/app/src/views/record_pane/plugin_actions.rs` (the row offers the actions with inputs too), `crates/app/tests/actions_log.rs` (its steps)

**Interfaces:**
- Consumes: Task 7's `action_fields`, `InputForm`, `Problem`; Task 8's `ActionStarter`, `Offer`, `records_text`, `local_runs_text`, `RUN_LABEL`.
- Produces:
  ```rust
  // crate::views::action_start
  pub const ACTION_FORM_ID: &str = "action-form";
  pub const ACTION_FORM_TITLE_ID: &str = "action-form-title";
  pub const ACTION_FORM_SUBTITLE_ID: &str = "action-form-subtitle";
  pub const ACTION_FORM_NOTE_ID: &str = "action-form-note";
  pub const ACTION_FORM_SAID_ID: &str = "action-form-said";
  pub const ACTION_FORM_CANCEL_ID: &str = "action-form-cancel";
  pub const ACTION_FORM_SUBMIT_ID: &str = "action-form-submit";

  // crate::actions_vm
  pub fn form_subtitle(offer: &Offer, plugin_name: &str) -> String;
  pub const REMOTE_FORM_NOTE: &str = "Nothing is changed yet: the next step shows the plan for you to approve.";
  pub const REVIEW_PLAN_LABEL: &str = "Review plan…";
  pub const FORM_CANCEL_LABEL: &str = "Cancel";
  ```
- The texts: `form_subtitle` is `<plugin> · <records_text>`, or `<plugin>` with no record (so a selection's form names its records: the first five and how many more). The note is `REMOTE_FORM_NOTE` for a remote action and `local_runs_text(runtime)` for a local one. The submit button reads `REVIEW_PLAN_LABEL` for a remote action and `RUN_LABEL` for a local one.
- **Rule 3 of `begin` becomes:** an action with inputs, remote or local, opens the form (a local one asks through it: no question besides); an action with no inputs goes on as Task 8 has it. The form is a `Dialog` holding the title (the label), `form_subtitle`, the note, an `InputForm` of `action_fields` (made by the starter before the dialog opens, and kept by it until the dialog closes), what was said last (`ACTION_FORM_SAID_ID`), `Cancel` and the submit button.
  - The first field has the focus on the builder's first run. Enter in a field starts nothing (`on_ok` answers `false`); the submit button stops an Enter keystroke (`on_key_down`), so only a click on it, or Space with the focus on it, submits. Escape and `Cancel` close the form; a click outside it does not (`overlay_closable(false)`): what was typed is not lost to a stray click.
  - Submit: `InputForm::values`; problems are shown under their fields and nothing is sent; else the start (rule 4), the button disabled while it waits, and disabled for good when `!InputForm::can_submit()`.
  - Its runs (rule 5): the form closes first.
  - A refusal (rule 6), with the form open: the daemon's sentence in `ACTION_FORM_SAID_ID`; the form stays open with every value, and can be submitted again.
  - No answer (rule 7), with the form open: `START_SILENT_TEXT` in `ACTION_FORM_SAID_ID`, and the submit button is disabled from then on (`Cancel` closes the form).
  - Nothing typed is logged, nor a field's label.
- The Record panel's row offers every action of `record_actions`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/action_form.rs`; Task 8's shell and helpers; it types as `secrets_pane.rs` types into an input):

  ```rust
  #[gpui_kit::test]
  fn an_action_with_inputs_asks_first_and_enter_in_a_field_starts_nothing(cx: &mut TestAppContext) {
      assert_eq!(text(cx, record_action_id("comment")).as_deref(), Some("Comment…"));
      click(cx, opened.window, record_action_id("comment"));
      assert_eq!(text(cx, ACTION_FORM_TITLE_ID).as_deref(), Some("Comment"));
      assert_eq!(text(cx, ACTION_FORM_SUBTITLE_ID).as_deref(), Some("GitHub · Widget is broken"));
      assert_eq!(text(cx, ACTION_FORM_NOTE_ID).as_deref(), Some("Nothing is changed yet: the next step shows the plan for you to approve."));
      assert_eq!(text(cx, ACTION_FORM_SUBMIT_ID).as_deref(), Some("Review plan…"));
      press(cx, opened.window, "enter");
      assert!(opened.tools.sent().is_empty() && drawn(cx, opened.window, ACTION_FORM_ID));
      // submitted empty: form_problem_id("body") reads "Comment is required.", nothing sent
      // "Looks fixed" typed and submitted:
      assert_eq!(
          opened.tools.sent(),
          [RunCall::Start {
              plugin: "github".into(),
              action: "comment".into(),
              request: StartRunsRequest { resource: Some("issue".into()), targets: vec!["octo-org/widgets#7".into()], inputs: json!({"body": "Looks fixed"}) },
          }]
      );
      opened.tools.answer_start(Ok(ActionBatch { id: batch_id(1), runs: vec![proposed(1, "octo-org/widgets#7")] }));
      frame(cx, opened.window);
      assert!(!drawn(cx, opened.window, ACTION_FORM_ID) && drawn(cx, opened.window, RUN_SHEET_ID));
  }

  #[gpui_kit::test]
  fn enter_on_the_focused_submit_button_starts_nothing(cx: &mut TestAppContext) {
      // the form open, "Looks fixed" typed, the focus moved to the submit button (Tab from the field)
      press(cx, opened.window, "enter");
      assert!(opened.tools.sent().is_empty() && drawn(cx, opened.window, ACTION_FORM_ID));
      press(cx, opened.window, "space");
      assert_eq!(opened.tools.sent().len(), 1);
  }

  #[gpui_kit::test]
  fn a_local_action_with_inputs_asks_through_its_form_whose_button_reads_run(cx: &mut TestAppContext) {
      // work's `reap` on the effort "Docs site"
      click(cx, opened.window, record_action_id("reap"));
      assert!(!drawn(cx, opened.window, LOCAL_QUESTION_TITLE_ID), "its form is the question");
      assert_eq!(text(cx, ACTION_FORM_SUBTITLE_ID).as_deref(), Some("Work · Docs site"));
      assert_eq!(
          text(cx, ACTION_FORM_NOTE_ID).as_deref(),
          Some("The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
      );
      assert_eq!(text(cx, ACTION_FORM_SUBMIT_ID).as_deref(), Some("Run"));
      press(cx, opened.window, "enter");
      assert!(opened.tools.sent().is_empty());
      click(cx, opened.window, ACTION_FORM_SUBMIT_ID);
      // one Start whose inputs are {"force": false}; its answer: no sheet, the notice "Reap started"
  }

  #[gpui_kit::test]
  fn a_refused_start_keeps_the_form_and_what_was_typed(cx: &mut TestAppContext) {
      let refusal = "input \"body\" is required";
      // "   " typed and submitted
      opened.tools.answer_start(Err(FakeTools::api_error(400, "invalid_inputs", refusal)));
      frame(cx, opened.window);
      assert_eq!(text(cx, ACTION_FORM_SAID_ID).as_deref(), Some(refusal));
      assert_eq!(values_of_the_open_form(cx), json!({"body": "   "}));
      assert!(!drawn(cx, opened.window, RUN_SHEET_ID));
      // typed over and submitted again: a second Start
  }

  #[gpui_kit::test]
  fn an_open_run_of_the_action_opens_its_sheet_and_no_form(cx: &mut TestAppContext) {
      // the model holds a proposed run of `comment` on octo-org/widgets#7
      click(cx, opened.window, record_action_id("comment"));
      assert!(drawn(cx, opened.window, RUN_SHEET_ID) && !drawn(cx, opened.window, ACTION_FORM_ID));
      assert!(opened.tools.sent().is_empty());
  }

  #[gpui_kit::test]
  fn a_start_with_no_answer_disables_the_forms_button(cx: &mut TestAppContext) {
      // command_timeout 5 s; the form submitted; 5 s pass
      assert_eq!(text(cx, ACTION_FORM_SAID_ID).as_deref(), Some(START_SILENT_TEXT));
      assert!(!enabled(cx, opened.window, ACTION_FORM_SUBMIT_ID));
      click(cx, opened.window, ACTION_FORM_SUBMIT_ID);
      assert_eq!(opened.tools.sent().len(), 1);
  }

  #[gpui_kit::test]
  fn a_click_outside_the_form_keeps_it(cx: &mut TestAppContext) {
      // "Looks fixed" typed; a click on the window's corner, outside the dialog
      assert!(drawn(cx, opened.window, ACTION_FORM_ID));
      assert_eq!(values_of_the_open_form(cx), json!({"body": "Looks fixed"}));
      press(cx, opened.window, "escape");
      assert!(!drawn(cx, opened.window, ACTION_FORM_ID));
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test action_form`
  Expected: FAIL (no element `record-action-comment`: Task 8's row leaves out the actions with inputs).

- [ ] **Step 3: Write the form dialog and lift the row's limit.** Add to `actions_log.rs`'s test: a form on a record built from `NEVER`, `zebra-typed-51` typed and submitted, a refusal, a start with no answer; `zebra-typed-51` joins `NEVER`.

- [ ] **Step 4: Run the tests**

  Run: `cargo test -p smithagents-app --test action_form --test record_plugin_actions --test input_form --test actions_log --test vocabulary`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/views/action_start.rs crates/app/src/actions_vm.rs crates/app/src/views/record_pane/plugin_actions.rs crates/app/tests/action_form.rs crates/app/tests/actions_log.rs
  git commit -m "feat(app): an action's form asks for its inputs and keeps what was typed"
  ```

### Task 10: A table's selection and a tool's toolbar

**Files:**
- Create: `crates/app/tests/selection_bar.rs`
- Modify: `crates/app/src/views/tool_table.rs` (the marks), `crates/app/src/views/tool_view.rs` (the selection bar, the toolbar, Space, a `starter` and its observer), `crates/app/src/actions_vm.rs` (two texts), `crates/app/tests/actions_log.rs` (its steps)

**Interfaces:**
- Consumes: Tasks 8 and 9's `actions_vm` and `ActionStarter`.
- Produces:
  ```rust
  // crate::views::tool_table
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub(crate) enum MarkOutcome { Marked, Unmarked, Full, NotARecord }
  impl ToolTable {
      pub(crate) fn set_marks_offered(&mut self, offered: bool, cx: &mut Context<TableState<Self>>);  // turning them off clears them
      pub(crate) fn toggle_mark(&mut self, row: usize, cx: &mut Context<TableState<Self>>) -> MarkOutcome;  // `row` is a drawn row
      pub(crate) fn marked(&self) -> Vec<OfferTarget>;    // in the table's order: id, and title
      pub(crate) fn clear_marks(&mut self, cx: &mut Context<TableState<Self>>);
  }
  pub fn mark_id(record: usize) -> ElementId;             // the checkbox of the record at that index, as `disclosure_id` counts

  // crate::views::tool_view
  pub const TOOL_ACTIONS_ID: &str = "tool-actions";       // the toolbar's row
  pub fn tool_action_id(action: &str) -> ElementId;       // "tool-action-<action id>"
  pub const TOOL_SELECTION_ID: &str = "tool-selection";   // the selection bar
  pub const TOOL_SELECTION_COUNT_ID: &str = "tool-selection-count";
  pub const TOOL_SELECTION_CLEAR_ID: &str = "tool-selection-clear";
  pub fn selection_action_id(action: &str) -> ElementId;  // "selection-action-<action id>"

  // crate::actions_vm
  pub fn selection_count_text(marked: usize) -> String;   // "<n> selected"; at 50: "50 selected, the most one action takes"
  pub const SELECTION_FULL_TEXT: &str = "An action takes at most 50 records. Clear some to select another.";
  pub const CLEAR_LABEL: &str = "Clear";
  ```
- **Marks** (Decision 12). While they are offered, the first cell of each record row (never of a child row or a children note) starts with a `Checkbox` `mark_id(record)`, before the disclosure: no tab stop, named `Select <title>`, its click stopping there so it neither selects the row nor shows the detail. `toggle_mark` answers `Full` and marks nothing at `MAX_SELECTION`. The marks are record ids: they are cleared when the table's model starts over (a sort, a filter, a retry from no rows), and after every other change of the model a mark whose record it no longer holds is dropped. `built_for` and the reads are untouched.
- **The tool's view.** It makes an `ActionStarter` of its own and observes it (`cx.observe`), and at each look at the model (`follow_state`, and when it is made) sets `set_marks_offered(!selection_actions(plugin, view.resource).is_empty())`.
  - **Toolbar.** Under the heading row, while `toolbar_actions(plugin, view.resource)` is not empty: a row `TOOL_ACTIONS_ID` of buttons `tool_action_id(id)` labelled `button_label`, wrapping. A press begins `Offer { resource: Some(view.resource), targets: [] }` for an action of scope `resource`, and `Offer { resource: None, targets: [] }` for the plugin's own.
  - **Selection bar.** Between the filter chips and the table, while a record is marked: `selection_count_text`, a button `selection_action_id(id)` for each of `selection_actions`, and `Clear`. A press begins `Offer { resource: Some(view.resource), targets: marked() }`, the marks as they are at the press.
  - Every press goes through `ActionStarter::begin`, so a local action asks first here as on a record: its question, or its form, names the records (`records_text`).
  - **Space.** The kit's table binds no Space. An `on_key_down` on the table's frame (the element that takes Right and Left) takes a `space` keystroke with no modifier while the kit's table has a selected row: it toggles that row's mark and stops there; `Full` is said as a notification (`SELECTION_FULL_TEXT`, with `ACTION_NOTICE_ID`), as a click on a fifty-first checkbox is.
  - On `StarterEvent::Started` the marks are cleared. Every button of both rows is disabled while the starter is `busy()`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/selection_bar.rs`; `tool_table.rs`'s shell; GitHub with its actions, its `github:issues` tool open on three issues `i-1`, `i-2`, `i-3`, titled `One`, `Two`, `Three`):

  ```rust
  #[gpui_kit::test]
  fn marks_are_offered_only_where_an_action_takes_a_selection(cx: &mut TestAppContext) {
      assert!(drawn(cx, opened.window, mark_id(0)));
      // the pull requests' tool, whose resource has no action of scope selection, draws none
      // a child row of the repositories' tool draws none
  }

  #[gpui_kit::test]
  fn marked_records_start_one_run_each_in_the_tables_order(cx: &mut TestAppContext) {
      click(cx, opened.window, mark_id(2));
      click(cx, opened.window, mark_id(0));
      assert_eq!(text(cx, TOOL_SELECTION_COUNT_ID).as_deref(), Some("2 selected"));
      // A mark is no selection of the row: the right pane shows no record.
      assert_ne!(right_view(cx, &opened), RightView::Record);
      click(cx, opened.window, selection_action_id("add_labels"));
      assert_eq!(text(cx, ACTION_FORM_SUBTITLE_ID).as_deref(), Some("GitHub · One, Three"));
      // "bug" typed and submitted:
      assert_eq!(
          opened.tools.sent(),
          [RunCall::Start {
              plugin: "github".into(),
              action: "add_labels".into(),
              request: StartRunsRequest { resource: Some("issue".into()), targets: vec!["i-1".into(), "i-3".into()], inputs: json!({"labels": ["bug"]}) },
          }]
      );
      opened.tools.answer_start(Ok(ActionBatch { id: batch_id(7), runs: vec![/* two proposed runs of batch 7 */] }));
      frame(cx, opened.window);
      assert_eq!(text(cx, RUN_SHEET_TITLE_ID).as_deref(), Some("Add labels: 2 runs"));
      press(cx, opened.window, "escape");
      assert!(!drawn(cx, opened.window, TOOL_SELECTION_ID), "the marks are cleared once the runs exist");
  }

  #[gpui_kit::test]
  fn space_marks_the_selected_row_and_clear_unmarks_all(cx: &mut TestAppContext) {
      // Down, Space, Down, Space: "2 selected"; Space again: "1 selected"; Clear: no bar
  }

  #[gpui_kit::test]
  fn the_fifty_first_mark_is_refused_and_said(cx: &mut TestAppContext) {
      // a page of 51 issues, 50 marked
      assert_eq!(text(cx, TOOL_SELECTION_COUNT_ID).as_deref(), Some("50 selected, the most one action takes"));
      click(cx, opened.window, mark_id(50));
      assert_eq!(text(cx, ACTION_NOTICE_ID).as_deref(), Some(SELECTION_FULL_TEXT));
      assert_eq!(marked(cx, &view).len(), 50);
  }

  #[gpui_kit::test]
  fn a_filter_or_a_sort_clears_the_marks_and_a_record_that_left_is_unmarked(cx: &mut TestAppContext) {
      // two marked; the table's filter set (ToolTable::set_filter): no bar, nothing marked
      // two marked; the resource synced and the page read again without i-3: "1 selected"
  }

  #[gpui_kit::test]
  fn a_selection_with_an_open_run_starts_nothing_and_says_so(cx: &mut TestAppContext) {
      // the model holds an open run of add_labels on i-1; i-1 and i-2 marked; the action pressed
      assert_eq!(
          text(cx, ACTION_NOTICE_ID).as_deref(),
          Some("A run of this action on 1 of these records has not ended. Open Changes to approve or cancel it first.")
      );
      assert!(opened.tools.sent().is_empty() && !drawn(cx, opened.window, ACTION_FORM_ID));
  }

  #[gpui_kit::test]
  fn a_local_action_on_a_selection_asks_first_and_names_the_records(cx: &mut TestAppContext) {
      // work_status(); its tool open on seven efforts "E1" to "E7", all marked; `retire` pressed
      assert_eq!(
          text(cx, LOCAL_QUESTION_TEXT_ID).as_deref(),
          Some("Retire of Work, on E1, E2, E3, E4, E5 and 2 more. The daemon on this computer runs the plugin's command there; the command line it ran is shown in Changes.")
      );
      assert!(opened.tools.sent().is_empty());
      click(cx, opened.window, LOCAL_QUESTION_CANCEL_ID);
      assert!(opened.tools.sent().is_empty());
      assert_eq!(text(cx, TOOL_SELECTION_COUNT_ID).as_deref(), Some("7 selected"), "a cancelled question keeps the marks");
      // pressed again and Run clicked: one Start naming the seven ids in the table's order
  }

  #[gpui_kit::test]
  fn the_toolbar_offers_the_resources_actions_then_the_plugins_own(cx: &mut TestAppContext) {
      assert_eq!(text(cx, tool_action_id("refresh")).as_deref(), Some("Refresh…"));
      assert_eq!(text(cx, tool_action_id("check")).as_deref(), Some("Check sign-in…"));
      // `refresh` is drawn before `check`, though the manifest lists `check` first
      click(cx, opened.window, tool_action_id("check"));
      // Start { action: "check", request: { resource: None, targets: [], inputs: {} } }
      // `refresh`, a local action: its question reads "Refresh of GitHub. The daemon on this computer
      // runs the plugin's command there; the command line it ran is shown in Changes."; nothing is
      // sent until Run, then Start { resource: Some("issue"), targets: [] }
      // the repositories' tool offers only "Check sign-in…"; a plugin that is not ready offers no row
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test selection_bar`
  Expected: it does not compile.

- [ ] **Step 3: Write the marks, then the view's two rows and the key.** Add to `actions_log.rs`'s test: two records marked, a selection action's form submitted, the fifty-first mark, a toolbar action, a local selection action's question.

- [ ] **Step 4: Run the tests, and those of the table and the tool's view**

  Run: `cargo test -p smithagents-app --test selection_bar --test tool_table --test tools_pane --test filter_bar --test record_pane --test actions_log --test vocabulary`
  Expected: PASS; none of the existing tests changed.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/views/tool_table.rs crates/app/src/views/tool_view.rs crates/app/src/actions_vm.rs crates/app/tests/selection_bar.rs crates/app/tests/actions_log.rs
  git commit -m "feat(app): a table's selection and a tool's toolbar offer their actions"
  ```

### Task 11: Notifications from `action_run_updated`

**Files:**
- Create: `crates/app/tests/run_notices.rs`
- Modify: `crates/app/src/views/action_runs_watch.rs` (`tell_news`), `crates/app/src/action_runs_vm.rs` (two texts), `crates/app/src/shell.rs` (one observer, in `Shell::new`'s list), `crates/app/tests/actions_log.rs` (its steps)

**Interfaces:**
- Consumes: Task 1's `news`; Task 3's `notice`, `handed_over_text`; Task 6's watch; the kit's `Notification` (`push_notification`, `id1`, `autohide`), as `views/record_pane/actions.rs`'s `notify` builds one.
- Produces:
  ```rust
  impl ActionRunsWatch {
      /// Pushes the notifications of the model's news it has not told yet.
      pub(crate) fn tell_news(&mut self, window: &mut Window, cx: &mut Context<Self>);
  }
  // crate::views::action_runs_watch
  pub fn run_notice_id(run: ActionRunId) -> ElementId;      // "run-notice-<id>": the notification's text, a Label
  pub fn more_done_id(batch: ActionBatchId) -> ElementId;   // "run-notice-more-<id>"
  // crate::action_runs_vm
  pub const MAX_DONE_NOTICES: usize = 5;                    // of one batch
  pub fn more_done_text(more: usize) -> String;             // "and <n> more, in Changes"
  pub fn more_done_title(label: &str) -> String;            // "<label> is done"
  ```
- The rules (Decision 13): the watch keeps the serial of the last news it told, 0 at first. `tell_news` takes each `RunNews` with a later serial, in order, moves its serial on, and for each whose `notice(news, runs)` is `Some` pushes a notification in the window: its title, its text as a `Label` with `run_notice_id(run)`, of the error kind when `RunNotice::error`, else the success kind.
  - **Keys.** A run's notice is keyed by the run (`Notification::id1::<RunNoticeKey>(run id)`, `RunNoticeKey` a marker type of this file), so a run's later notice replaces its earlier one and no notice of a start (`ActionNotice`, Task 8) or of a sheet replaces it.
  - **A batch that ends well** (S1): the watch counts, by batch, the `done` notices it has pushed. The first `MAX_DONE_NOTICES` of a batch are pushed as above; from the sixth on, none is pushed for the run, and one notification keyed by the batch (`id1::<MoreDoneKey>(batch id)`) is pushed or replaced: `more_done_title(label)` over `more_done_text(n)`, `n` the `done` runs of that batch past the fifth, its text a `Label` with `more_done_id(batch)`. A run that did not end `done` always has its own notice.
  - **A notice that says to look first stays**: when the run's `handed_over_text` is `Some`, the notification is `autohide(false)`; every other hides by itself.
  - Default delivery only. The shell calls `tell_news` from an `observe_in` of its state. Nothing is logged but the run's id and the news' kind.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/run_notices.rs`; the shell of `changes_pane.rs`, its two listings answered; `notifications(cx, &opened)` counts the window's notifications):

  ```rust
  #[gpui_kit::test]
  fn a_run_that_ends_is_told_with_the_daemons_sentence(cx: &mut TestAppContext) {
      // read at connect: run 1, approved and running
      assert!(!drawn(cx, opened.window, run_notice_id(run_id(1))), "what was read at connect is told to nobody");
      dispatch(cx, &opened, event(1, failed(running(approved(proposed(1, "i-1"))), "request 1 of 1 got no answer (timeout); it may have reached the service", 1)));
      assert_eq!(
          text(cx, run_notice_id(run_id(1))).as_deref(),
          Some("Issue i-1: request 1 of 1 got no answer (timeout); it may have reached the service. 1 of 1 request was handed to the service. Look at the service before you start this action again.")
      );
      // The same event again (a replay) tells nothing new: one notification in the window.
      assert_eq!(notifications(cx, &opened), 1);
      // It says to look first, so it does not hide by itself: still drawn after a minute.
      cx.executor().advance_clock(Duration::from_secs(60));
      frame(cx, opened.window);
      assert!(drawn(cx, opened.window, run_notice_id(run_id(1))));
  }

  #[gpui_kit::test]
  fn a_plan_that_changed_after_its_approval_is_told_and_counted_on_the_rail(cx: &mut TestAppContext) {
      // read at connect: run 2, approved and waiting
      dispatch(cx, &opened, event(1, conflict_awaiting(approved(proposed(2, "i-2")))));
      assert_eq!(
          text(cx, run_notice_id(run_id(2))).as_deref(),
          Some("Issue i-2: the plan changed since it was approved; nothing was sent: approve the new plan or cancel")
      );
      assert_eq!(text(cx, RAIL_CHANGES_ID).as_deref(), Some("Changes (1 awaiting your approval)"));
  }

  #[gpui_kit::test]
  fn a_cancel_the_person_pressed_and_a_new_proposal_tell_nothing(cx: &mut TestAppContext) {
      dispatch(cx, &opened, event(1, proposed(3, "i-3")));
      dispatch(cx, &opened, event(2, cancelled(proposed(3, "i-3"), None)));
      assert_eq!(notifications(cx, &opened), 0);
      // a proposal the daemon cancelled after 24 hours is told: "Comment was cancelled"
  }

  #[gpui_kit::test]
  fn a_batch_that_ends_well_is_five_notices_and_one_count(cx: &mut TestAppContext) {
      // read at connect: runs 1 to 8 of batch 7, running; run 8 then fails, runs 1 to 7 end done
      assert_eq!(notifications(cx, &opened), 7, "five done, one count, one failure");
      assert_eq!(text(cx, more_done_id(batch_id(7))).as_deref(), Some("and 2 more, in Changes"));
      assert!(drawn(cx, opened.window, run_notice_id(run_id(8))), "a failure always has its own");
      assert!(!drawn(cx, opened.window, run_notice_id(run_id(7))));
  }

  #[gpui_kit::test]
  fn a_reconnect_tells_of_a_run_that_ended_while_the_link_was_down(cx: &mut TestAppContext) {
      // run 1 held as running; Reconnecting, then Connected; the listings answer it as done with "Commented on #7"
      assert_eq!(text(cx, run_notice_id(run_id(1))).as_deref(), Some("Issue i-1: Commented on #7"));
  }

  #[gpui_kit::test]
  fn a_runs_notice_and_a_starts_notice_do_not_replace_each_other(cx: &mut TestAppContext) {
      // a remote start refused (ACTION_NOTICE_ID drawn), then a held run fails: both are drawn
  }
  ```

- [ ] **Step 2: Run them to see them fail**

  Run: `cargo test -p smithagents-app --test run_notices`
  Expected: it does not compile (`run_notice_id`).

- [ ] **Step 3: Write `tell_news` and the shell's observer.** Add to `actions_log.rs`'s test: a held run built from `NEVER` that fails with `zebra-error-49`, and one whose plan changes.

- [ ] **Step 4: Run the tests**

  Run: `cargo test -p smithagents-app --test run_notices --test changes_pane --test actions_log --test vocabulary`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add crates/app/src/views/action_runs_watch.rs crates/app/src/action_runs_vm.rs crates/app/src/shell.rs crates/app/tests/run_notices.rs crates/app/tests/actions_log.rs
  git commit -m "feat(app): a run that ends, or whose plan changed, is told in the window"
  ```

### Task 12: The guide

**Files:**
- Modify: `docs/plugins.md` (each edit in place; nothing else reflowed)

**Interfaces:**
- Consumes: every sentence and rule of Tasks 3 to 11, as the code has them at this task's start.
- Produces: the guide says what the app does with actions, in the present tense, every sentence a person reads quoted exactly as its constant or function has it.

- [ ] **Step 1: `## Actions`.** Both sentences below are wrapped over two lines in the file: find each by its first words and replace it whole, across the line break, wrapping the new text as its paragraph is wrapped. In the `applies_to` bullet, `for the toolbar of its tools once the app offers actions` becomes `for the toolbar of its tools`. The section's last sentence, `It does not yet offer a run in the app ([not built yet](#not-built-yet)).`, becomes `The app offers them where their records are, and approves a run only by the plan it showed ([in the app](#in-the-app)).` Where the section says a local action's run is proposed and approved in the same moment "since pressing it is the decision", add after that sentence: `The app asks before it starts one ([in the app](#in-the-app)); the API does not.`

- [ ] **Step 2: `## In the app`.** Its first paragraph's list of routes gains the run routes; a sentence after it says that the runs listed are those of the daemon on the open Workspace's runtime, and that nothing of them is kept when the shell is rebuilt. After the host actions' parts, in this order, each a bold lead as the section writes its others:
  - **A plugin's actions.** Where each scope is offered, and the toolbar's order (Decision 10); offered only while the plugin is ready (Decision 11); every label ends in `…`; a remote action's press starts a plan and changes nothing; **a local action asks first**: the question's title and text (`local_question_title`, `local_question`, with `records_text`'s rule of five), that `Cancel` has the focus and Enter and Escape are `Cancel`, that an action with inputs asks through its form, whose button reads `Run`, and that the command line is not shown before the run (the daemon gives a binding's line to no client) and is in Changes after it; an open run of the action on the record opens its sheet (Decision 9), and `in_progress_text`; `started_text`; `START_SILENT_TEXT`.
  - **The form.** The table of Task 7's `form_values`; Enter starts nothing, in a field or on the button; a click outside does not close it; a refusal is said in the form, which keeps what was typed; the three sentences of a record field's choices.
  - **Marks.** Decision 12, with `selection_count_text` and `SELECTION_FULL_TEXT`.
  - **The approval sheet.** What it shows of a request and of a command (Task 4's table); that a credential is shown by its header and its secrets' keys only; `NOTHING_SENT_TEXT`; the cut body's sentence, and that such a plan can be approved; `HIDDEN_REQUEST_TEXT` and `NOT_AS_SENT_TEXT`, and that such a plan cannot be approved in the app (it can be cancelled there, or approved through the API); `NOT_WHOLE_TEXT` with the app's bounds; that it draws the plan as it was when it opened, says `PLAN_CHANGED_TEXT` when the run's plan is another, and approves only after `Show the new plan`, by the digest of what it shows; `Close` has the focus; Enter and Escape close and approve nothing, and Enter does nothing on Approve or the cancel button; the three buttons never move; closing leaves the run awaiting (24 hours); the cancel button and what a batch's cancels; a refusal is the daemon's sentence and the run is read again; `APPROVAL_SILENT_TEXT` and `UNSURE_TEXT`; an answer after the sheet closed is a notification; a batch is one decision naming each run shown, all or none.
  - **Changes.** The rail's button and its count; `changes_of_text`; that proposals waiting on a runtime that is not the one shown are neither listed nor counted there, and expire after their 24 hours; the nine status texts, with "awaiting your approval" apart from "approved, waiting"; what a row says, and `handed_over_text`'s two sentences with when each is said; that nothing in the app starts a run again; `Show older`; the two listings read at each connect; that Changes is not saved as the bottom pane's tool, and what the next launch opens (Decision 5).
  - **Notifications.** Decision 13, with the six titles; five `done` notices a batch and `more_done_text`; a notice that says to look first stays until closed.
  - **The app's log.** The Global Constraints' rule, as one sentence.

- [ ] **Step 3: `## Not built yet`.** The item `The app's side of actions: …` goes. One item takes its place: `In the app, for actions: a local action's command line shown before it runs (the app asks first, naming the action and its records; the line is in Changes afterwards), a filter or a sort in Changes, a run's inputs shown back, a notification of the operating system, a menu for the actions that do not fit a row, approving a plan with hidden characters, and starting a run again from Changes.`

- [ ] **Step 4: Check the words**

  Run: `cargo test -p smithagents-app --test vocabulary && cargo test -p smithagents-server --test vocabulary`
  Expected: PASS. Then read each quoted sentence against its constant once more: a sentence that differs is the guide's to fix, not the code's.

- [ ] **Step 5: The full check, then commit**

  ```bash
  bash ../../.superpowers/roadmap/gate.sh "$PWD"
  git add docs/plugins.md
  git commit -m "docs: the guide says what the app does with a plugin's actions"
  ```

## After the last task

- A whole-branch review reads the branch against the Global Constraints' hard rules first: every call of `approve_action_run` and `approve_action_batch` in `crates/app/src` (there is one place, the sheet's Approve); every call of `start_action_runs` (one place, the starter, reached for a local action only through its question's or its form's `Run`); every `tracing` line of the new files and every `set_status` (none for an action); `.system()` and `.in_app_and_system()` (none); and every sentence of the tables against its constant.
- What later plans take from this one: `form_vm` and `InputForm` for plugin settings; the marks for prompt-based operations on a selection; `ActionRunsModel`'s news for alerts' notifications; Changes as the pattern of the "Alerts" tool, until the product's own records join the catalog (Decision 4); and, once the daemon answers a binding's command line without starting a run, that line in a local action's question (decision 116).
- With several runtimes in a Workspace (the plan after "add a runtime on another machine"), the shell is rebuilt at each runtime shown: the runs, Changes, an open sheet and the marks go with it, and the next shell reads its own daemon's runs. A proposal waiting on a runtime that is not shown is neither listed nor counted until that runtime is shown, and expires after its 24 hours. Nothing of this plan needs changing for it; that plan merges with this plan's `shell.rs` (the functions named in Global Constraints).
