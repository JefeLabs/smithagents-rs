# Plugin Actions (the Daemon's Side) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-01.** All eleven tasks are built, with the fixes of the whole-branch review. What differs from this document is in the rulings recorded in its SDD ledger (`.superpowers/sdd/2026-11-30-plugin-actions/progress.md` in the worktree) and in that review's one wave: an action's own reads (a plan's and a completion's) are masked as the daemon's send is, and a sync's are not, since a contract-1 plugin's read stays byte for byte; a `cwd` a record gives must be an absolute path, or the run is refused (the daemon's home is the directory only for a binding with no `cwd`: the coordinator's decision 113, which overrules the design's 4.6 and this plan's "a relative directory is the home", for the owner to verify); the runs' table serves a listing by record and by state, and a listing can name a `resource`; a run in flight with no task behind it is ended by the sweep, with no restart; and every ending after which something may have been done says what was handed over (a restart, a redirect, an answer too large to read), so several sentences differ from the ones below. The guide, `docs/plugins.md`, has each sentence as the code has it.

**Goal:** A plugin declares actions, and the daemon carries them out: a remote action only after the owner approves exactly the plan shown (its requests, their headers, the credential each names and every byte of each body), a local action (a built-in plugin's command) at once; every run is a stored record with its states, listed and changed through the API and announced as an event. Contract version 2 lets a plugin's code plan an action and read its answers; GitHub gets `comment` and `set_state`.

**Architecture:** The declaration (`[[actions]]`, inputs, a command binding with whole-argument placeholders) is parsed and checked in the contract crate, like every other declaration. Contract 2 adds `plan_action` and `complete_action` to the `Plugin` trait (with default bodies), the dylib envelope and a second WIT world, `plugin-v2`, beside the unchanged contract-1 world. The daemon's plugin manager gains a child module, `manager/actions`, which owns runs end to end: it plans each target, shows the plan with a digest, stores the run, waits for an approval that names that digest, plans again and compares, sends the approved requests itself through the HTTP policy, hands the answers to the plugin, and syncs. Runs live in a table of their own; the API adds the run routes and one event. Nothing is added to `AppState`: the routes reach runs through `PluginManager`.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite (bundled), serde, `sha2` (already a dependency of the daemon) for a plan's digest; `wasmtime` 51 component bindings (`bindgen!`, its `with` option) and `wit-bindgen` for the guest; `stabby` for the dylib boundary (unchanged). No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`, sections 4.6 ("Actions"), 4.8, 4.9 (contract version 2), 4.10 (routes and events), section 5 (GitHub's `comment` and `set_state`) and plan 3 of section 7. Read 4.6 whole before any task. The guide every task updates is `docs/plugins.md`. The plan's pre-flight scan, whose rulings are applied here, is `.superpowers/sdd/2026-11-30-plugin-actions/preflight.md` in the worktree (its part 5 is the safety of an action).

## Scope

This is the FIRST of two plans for the design's plan 3: the daemon's side, complete and usable through the API. In it: the declaration; contract 2 in the contract crate, the plugin host and the daemon; runs, approval bound to the plan shown, conflicts, batches, the four places per plugin, one run per action and record; the store; the routes, the event and the client's calls; command-fulfilled actions with a fixture command; the 24-hour rule, restarts and idle exit; GitHub's two actions.

The SECOND plan (the app), written after this one is built, holds: the "Changes" built-in tool (runs as rows in the bottom pane, by state, plugin, action and record, "awaiting your approval" apart from "approved, waiting", paged with `before=`); the approval sheet for one run and for a batch (summary, details, each request's method, host, path, headers, the credential it names and its body's first 8 KiB with its whole size, or the command line; Approve, which sends back each run's `plan_digest`, and Cancel; a conflict's new plan); a plugin's actions on a record's detail, the table's selection bar and a tool's toolbar, with the input form (one form renderer for an action's inputs, shared with settings later; an `options_from` input takes a record's id and shows its title); notifications from `action_run_updated`. Decision 13 says how the two kinds of action sit on a record.

Not in either plan: agents proposing actions, a monitor's follow-up, the provider role (the design keeps them possible through the run's proposer and builds none); command-bound resources and `host = "command"` (design plan 4).

## Global Constraints

**Words and the repository**
- The product is SmithAgents. A plugin's command-line program is a **command**; a **tool** is an entry on the app's icon rail. An **action** is a named operation a plugin declares; a **run** is one carrying-out of it; a **host action** is the product's own (`Create an intent from this…`, `Start an agent from this branch…`) and is not touched here.
- No sentence, comment or name written into `crates/server` or `crates/core` uses the word "Workspace": a daemon knows nothing of one (a vocabulary test will read those sources). A daemon is never called a runtime.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments, docs or commit messages. Test repositories are `octo-org/widgets`-style placeholders; paths in docs are `/path/to/...`; made-up secrets look made up (`s3cr3t-action-value`).
- The owner's tools workbrokr, pritty and storybrokr may be named as examples; nothing of their feature sets moves into the daemon.
- `unsafe` stays forbidden. Plain English in comments and docs, in the voice of the code around them. No new crate dependency.

**Hard rules**
- Work only in the worktree and on the branch the coordinator names (written in `.worktrees/plugin-tools-app` on `feat/plugin-actions`). Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or `git stash` in any form. Never install system software or run a global `rustup update`. Never stop or signal a process you did not start; never read or write the real `~/.smithagents` or the app's real home; never launch the app.
- **An action changes something outside the app only with the owner's approval.** Every run of a remote action waits as `proposed` until approved through an approve route (one run or a batch); on approval the daemon asks for the plan again and sends nothing if it differs. No code path sends a write, or runs a remote action's command, without a recorded approval of exactly that plan. Write methods (`POST`, `PUT`, `PATCH`, `DELETE`) and request bodies are allowed only in the daemon's own send of an approved plan (`HostServices::begin_send`, whose `SendHandle` no plugin call accepts); a plugin's own calls (sync, plan, complete) may only read. A local action's run starts at once: pressing is the decision.
- **Every approval names what was shown, per run.** The daemon gives each shown plan a digest (`ActionRun::plan_digest`: SHA-256, in lower-case hex, over the plan as shown and the plan as it will be sent, so two plans that differ in anything shown, in a header, in the credential named or anywhere in a body, shown or not, differ in it); a run's answer and its event carry it. `POST /v1/action-runs/{id}/approve` takes `{"plan_digest": "<hex>"}`; `POST /v1/action-batches/{id}/approve` takes `{"runs": [{"id": "<run id>", "plan_digest": "<hex>"}, …]}`. A digest that is missing or is not the run's current one answers 409 `plan_changed` and approves nothing for that run. A batch call approves ONLY the runs it names with their digests, and when any named run is refused it approves none of them (Rulings, "Applied differently"); a run of the batch in conflict is approved only by a call naming the digest of its NEW plan. Held by Task 7's `two_approvals_at_once_send_once`, `an_approval_repeated_after_a_lost_answer_sends_nothing_more` and `a_batch_approved_again_after_a_conflict_sends_no_new_plan`.
- **Whether a run awaits a decision is one explicit member, and "open" is computed in one place.** `ActionRun::awaits_decision` is true for a `proposed` run without an approval and for a `conflict` that holds a new plan with nothing sent, false otherwise. `ActionRun::is_open()` (proposed, running, or a conflict that awaits a decision) is the only definition of an open run: the store's listing of open runs, the claims at start, the sweep, and what may be approved (`awaits_decision`) or cancelled (open and not `running`) all read it.
- **The declaration is designed apart from how it is fulfilled.** `[[actions]]` says what an action does (`effect`), what it applies to and what it takes; a command is one binding (`[actions.command]`), plugin code another. No type, error or sentence of the declaration assumes a command.
- **Contract 2 must not break contract 1.** Every plugin that loads today loads and syncs the same; each task names the built behaviour it must leave as it is and the test that holds it. A daemon that loads only contract 1 refuses a contract-2 manifest with its sentence (`plugin.toml is not valid: unsupported contract 2 (supported: 1 to 1)`), which today's daemon already gives.
- **Files another build also edits** (`feat/agent-programs` will most likely merge first): `crates/plugin-protocol/src/manifest.rs` (it adds `[provides.agent]`), `crates/plugin-protocol/src/lib.rs`, `crates/plugin-host/src/commands.rs` (`CommandFinder` overrides, `check_with`, `CommandState::UnknownVersion`), `crates/server/src/plugins/manager.rs` and `manager/status.rs` (`agents.rs`, `PluginStatus::provides`), `crates/server/src/plugins/discovery.rs` (an installed-agent refusal in `check_dir`), `crates/core/src/plugin.rs`, `crates/core/src/event.rs`, `crates/server/src/bin/smithagentsd.rs` (`--agy-bin`, `--codex-bin`, `start_plugins`), `docs/plugins.md` (a section "Agent providers"). In each: add at the end of what you extend (a struct's fields, an enum's variants, a `match`, an `impl`, a list of checks, a section), after what that build added, and reorder or reformat nothing. Every test of this plan that starts a daemon starts it as the tree's helpers start one (they will pass `--claude-bin`, `--agy-bin` and `--codex-bin`): a test that needs arguments of its own APPENDS them to the helper's, never replaces them. A new test binary uses the helpers the tree has when its task is built (`feat/remote-runtimes` moves them into `tools/test-support`).

**Tests**
- Tests never run a real `gh`, `claude`, `agy`, `codex`, `mise` or `ssh`, never reach the network beyond loopback (a DNS lookup counts), never find or run a program of the machine, never capture the screen, open a native dialog or launch the app. Requests go to a loopback server through `HttpPolicy::allow_insecure_loopback`; GitHub's actions are tested against `plugins/github/tests/common` (`Scripted`) and `crates/server/tests/plugin_e2e.rs` (`FakeGitHub`, `AtFake`), and a test asserts a plan's shown host is the fake's before it approves. Nothing in a test posts a comment or changes an issue anywhere real; no action is added to `plugin_e2e.rs`'s `#[ignore]` real-API test. Commands are scripts a test writes on a path it passes in (`CommandFinder::new`); a manager whose status a test reads has a `CommandFinder` of an empty folder unless the test needs a command.
- In a test against the real daemon, a run that reaches its send is stopped before any connection: its request names the `token` secret, which has no value (the daemon is spawned with `SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN` set empty, which counts as unset), so the host answers `secret missing: token` before resolving a name.

**The full check**
- From the worktree's root, last before each task's commit, in the foreground with the longest timeout available: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It takes its turn by itself: `GATE BUSY` (exit 75) means run the very same command again at once. Judge it by `cargo test`'s exit 0 and the clippy, fmt and themegen exits, never by pass counts. No test is known to be flaky: a failing test is a real failure until shown otherwise. Three unclean runs in a row: stop and report BLOCKED.
- One commit per task, in the style of `git log` (`feat(protocol): …`, `feat(server): …`), with a body that says what changed and why, ending with the co-author trailer your session gives.

**Numbers**
- Migration: `crates/server/migrations/0009_action_runs.sql`: the next free number on `main` (`0008_intent_origin_kind` is the last at `8b11517`). The coordinator sets it again at the merge; rename the file then.
- `smithagents_core::PROTOCOL` (`crates/core/src/lib.rs`): the number on `main` plus one (7 + 1 = 8 at `8b11517`), which the coordinator sets again after the rebase. Task 4 raises it.
- `CONTRACT_VERSION` 1 → 2 (Task 2); `MIN_CONTRACT_VERSION` stays 1.
- Limits fixed in code (the design's, then this plan's): 32 actions per plugin; an action id `^[a-z][a-z0-9_-]{0,31}$`; 1 to 16 resources in `applies_to`; a selection is 1 to 50 records; 16 inputs per action, an `enum` input listing at most 64 values; a `text` input at most 65,536 bytes; the inputs together at most 256 KiB as compact JSON; 64 command arguments in all (each word and each member of a group counted, each 1 to 512 characters); `timeout_secs` 1 to 1800, default 60; `refused_exit` codes 1 to 255, each once; a plan has 1 to 10 requests, each URL at most 4 KiB, a non-blank summary and at most 20 details (each text at most 4 KiB), request bodies at most 1 MiB together, a `source_version` at most 4 KiB; an outcome's URL at most 4 KiB, and of its `sync` at most as many entries as the plugin declares resources are read; a command's standard output kept up to 256 KiB; at most 4 runs of one plugin `running` at once; a run awaiting a decision is cancelled 24 hours after the wait began; a run's history keeps at most 64 steps (the first and the last 63); a listing gives 1 to 200 runs, default 50, paged with `before=`.

**Text the daemon shows** (from a plugin, a service, a record or a command)
- Every such text reaches an answer, an event or the store bounded and cleaned by the one rule (`smithagents_plugin_protocol::text`): a plan's summary and each detail as `line(text, 200)`; a request's header values as `line(value, 200)` (names as sent: the HTTP rules keep them plain tokens); its path as the URL holds it (ASCII, at most 4 KiB); its body as its first 8 KiB (cut on a character boundary, bytes that are not UTF-8 read lossily) through `text::keep_lines`, with its whole size beside it, never the size alone; the request's `hidden_characters` true when showing changed a header value (a hidden character as a space, or a cut) or the body's text (a hidden character, or bytes that are not UTF-8); a target's title `line(title, 200)` (its id is kept exactly as the store holds it, as an item's is, so a client can match it; the app shows it cleaned); an outcome's message and every error through `clean_message` (one line, at most 1 KiB); each command argument as `line(arg, 512)` and the directory as `line(cwd, 1024)`, with the command line's `hidden_characters` true when any changed.
- The daemon's own log lines never hold a run's inputs, a body, a header value, a record's value, a plan's or an outcome's text, or a secret's value: a run's log line names its id, plugin, action and state only. What a plugin writes through its own `HostApi::log` during an action call is the plugin's, cleaned and bounded as every plugin log line is today (2 KiB a line, 100 lines a call); the guide says so.
- What is stored about a run is bounded as above and never holds a secret's value: a request names its secret by key (`auth`), the shown request names only that key, and the host adds the value only as it sends. When a run ends, its send plan's request bodies are dropped; what was shown is kept.

**The daemon's sentences** (exact)

| Code | Status | Message |
|---|---|---|
| `action_not_found` | 404 | `the plugin declares no such action` |
| `invalid_targets` | 400 | one of: `this action applies to one record`, `this action applies to 1 to 50 records`, `this action applies to no record`, `the action does not apply to that resource`, `name the resource the records belong to`, `this action applies to no resource`, `a record is named twice`, `a record id is empty or longer than 4 KiB` |
| `invalid_inputs` | 400 | `InputError`'s text (Task 1), or `input "<key>" names no stored record of its resource`: it names a declared input, never a value or a key the client sent |
| `record_not_found` | 404 | `the plugin has no stored record with that id` (as today) |
| `action_in_progress` | 409 | `a run of this action on one of these records has not ended` |
| `action_run_not_found` | 404 | `no such action run` |
| `action_batch_not_found` | 404 | `no such batch of action runs` |
| `not_approvable` | 409 | `only a run that awaits a decision can be approved: a proposed run not yet approved, or a run in conflict that holds a new plan` |
| `plan_changed` | 409 | `the plan is not the one shown: read the run again and approve what it shows` |
| `not_cancellable` | 409 | `only a run that has not started can be cancelled` |
| `plugin_not_found`, `plugin_disabled`, `invalid_settings` | as today | as today |
| `bad_request` | 400 | `unknown run state`, `approved must be true or false`, `invalid action run id`, `invalid action batch id`, `name each run to approve with its plan's digest`, `a run named is not of this batch`, `a value of the query is longer than 4 KiB` |

A run's `error`, exactly (each ends the run in the state named):
- `the daemon stopped while it ran` (failed; the design's words; `requests_sent` as stored, an upper bound)
- `the daemon stopped before it ran; nothing was sent` (cancelled: a remote run approved and not started), `the daemon stopped before it ran; nothing was run` (cancelled: a command run approved and not started)
- `not approved within 24 hours; nothing was sent` (cancelled)
- `the plan changed since it was approved; nothing was sent: approve the new plan or cancel` (conflict, awaiting a decision on the new plan)
- `the record is no longer stored; nothing was sent` (failed)
- `the plugin was turned off before the run started; nothing was sent` (cancelled)
- `request <n> of <m> could not be sent: <the host's reason>` (failed: the host refused it before anything left, `Denied` or `SecretMissing`; also a plan, first or second, whose request `check_request` refuses)
- `request <n> of <m> got no answer (<reason>); it may have reached the service` (failed: `Timeout`, `TooLarge` or `Transport` after it was handed over)
- `the service answered request <n> of <m> with a redirect (<status>), which is not followed; <k> before it had been handed to the service` (failed: a 3xx)
- `the service answered <status> to request <n> of <m>` (failed: a 4xx or 5xx, when the plugin's completion does not refuse or report a conflict)
- the plugin's own message through `clean_message` (refused: `Refused`; conflict, final: `Conflict` after something was sent; failed: any other plugin error, a contract break, a crash or a timeout, also of the second plan)
- `the command's secret <key> did not resolve` (failed)
- `<placeholder> has no value`, `<placeholder> begins with "-", so it could be read as an option`, `<placeholder> holds a NUL or a line break` (failed; the command did not run)
- `the command printed more than 256 KiB` (failed); every other command failure is `CommandRunError`'s own sentence; a command whose check is anything but `Ready` is `commands::setup_message` of `missing_command`'s.

**Run states** (`RunState`, on the wire in snake case) and `awaits_decision`
```
start, remote:   (plan) ──▶ proposed, awaits a decision     a first plan that fails ──▶ failed | refused
start, local:    (plan) ──▶ proposed, approved at once (does not await a decision)
proposed (awaits) ──approve, naming its plan_digest──▶ proposed, approved, waiting for one of its plugin's four places
         ──place───▶ running ──▶ done | refused | failed | conflict (final: something was sent)
                     running ──plan again differs──▶ conflict, awaiting a decision on the new plan (approve with the NEW digest, or cancel)
                     running ──plan again refused or fails──▶ refused | failed (nothing sent)
open and not running ──cancel──▶ cancelled;   awaiting a decision 24 hours ──▶ cancelled
daemon start:    running ──▶ failed;  proposed and approved ──▶ cancelled
open = proposed, running, or conflict that awaits a decision   (ActionRun::is_open, the one definition)
```

## Review Focus

1. **What is sent is what was approved, and what was shown.** An approval names the plan's digest, so a second client, an approval repeated after a lost answer or a batch approved again never sends a plan nobody saw; a record a sync changed, new settings, or a remote answer that changed between proposal and approval make the run a conflict with nothing sent and the new plan shown with a new digest (Task 7 `two_approvals_at_once_send_once`, `an_approval_repeated_after_a_lost_answer_sends_nothing_more`, `a_batch_approved_again_after_a_conflict_sends_no_new_plan`, `a_plan_that_changed_since_it_was_proposed_sends_nothing_and_asks_again`; Task 8 `a_changed_record_changes_the_command_line_and_runs_nothing`; Task 11 `an_issue_closed_meanwhile_is_a_conflict_and_nothing_is_sent`).
2. **A run whose fate a person must not misread.** A request that got no answer says it may have reached the service; a run ended by a conflict the plugin reported is not open, also after a restart; a proposal is cancelled after 24 hours; at start a `running` run is `failed` and an approved one that never started is `cancelled`; nothing is ever sent twice; the daemon does not exit for idleness while a run is running (Task 7 `a_request_that_got_no_answer_may_have_reached_the_service`; Task 6 `a_finished_conflict_holds_no_record_after_a_restart`; Task 10 `a_run_awaiting_a_decision_for_24_hours_is_cancelled`, `a_restart_ends_what_was_in_flight_and_sends_nothing_again`, `the_daemon_stays_up_while_a_run_runs`).
3. **A value from a record or an input on a command line.** Each placeholder is one whole argument, never split or joined; a value that begins with `-`, holds a NUL or a line break, or has no value outside a group refuses the run before anything starts; a group with a missing value is left out; a directory holding a NUL or a line break refuses the run, a relative one is the daemon's home (Task 1 `a_value_that_could_be_an_option_or_breaks_a_line_refuses_the_run`; Task 8 `a_value_that_could_be_read_as_an_option_runs_nothing`).
4. **Text from outside, shown back.** A plan's summary, details, headers and body, a command's arguments, directory and output, a service's message and every error reach an answer, an event and the store as one bounded line (a body as its first 8 KiB with its size) with no hidden or direction-changing character and the change flagged; no secret value is in an answer, an event, the log or the stored run (Task 6 `the_plan_is_shown_bounded_and_clean_with_its_headers_and_credential`; Task 7 `no_secret_reaches_an_answer_an_event_the_log_or_the_store`; Task 8 `a_commands_message_is_one_clean_line`; Task 11 `the_token_is_in_no_answer_event_or_log_of_a_run`).
5. **Contract 1 unchanged.** Every manifest of today parses to what it did; the contract-1 WIT world is byte for byte the same; a component built for contract 2 still syncs under contract 1; a contract-1 manifest declaring a code-fulfilled action is refused with its sentence; the GitHub plugin, the fixtures and the feedback plugin load and sync as before (Task 1 `a_manifest_without_actions_reads_as_before`; Task 2 `the_contract_1_world_is_unchanged`; Task 3 `a_component_loaded_for_contract_1_carries_out_no_actions`).

## Decisions made while planning

1. **Two plans.** The design's plan 3 does not fit in twelve tasks a reviewer can each take alone; this plan is the daemon's side, and the second is the app's (Scope). Cost if wrong: the "Changes" tool and the approval sheet come one plan later.
2. **`applies_to.resource` is one kind or a list** (`resource = ["issue", "pull_request"]`), so GitHub's one `comment` serves issues and pull requests as section 5 says, under one stable address `github:comment`. A run request names the resource its targets belong to (`resource`; it may be left out when the action applies to one). The design's example (one kind) reads as before. Cost if wrong: one manifest key's form, and GitHub would declare two comment actions.
3. **An approved run that waits for one of its plugin's four places stays `proposed`**, its approval recorded (`approved_by`, `approved_at`, and `awaits_decision` false), so at most four are `running`, as the design says, and its state list is unchanged. It can still be cancelled. A local run is answered the same way, `proposed` with `approved_at`, until a place frees. Cost if wrong: a state the app shows as "Approved, waiting".
4. **A conflict found when the plan is asked for again holds the new plan and awaits a decision** (the design's "a fresh decision": approve with the new plan's digest, or cancel); a conflict the plugin reports after something was sent is final and not open. A run's first plan that fails is recorded `failed` (or `refused`) at once and never proposed, so a batch still answers one run per target.
5. **What a plan's call gets, and what it is compared on.** `plan_action` gets the target record as the store holds it (`ActionRequest::target`, an `Item`), the resource, the checked inputs and the settings with their defaults; on approval the record is read again. Two plans send the same when their requests (method, URL, headers, body, `auth`) and their `source_version` are equal; a summary or detail that changed alone is no conflict. Secret values and plugin code are not compared: a sign-in changed between approval and send posts as the other account.
6. **The answers reach the plugin even after a refusal.** The daemon sends in order and stops at the first answer that is not 2xx (Decision 22) or the first error. After a 4xx or 5xx it calls `complete_action` with the answers so far (the last being the refusal): `Refused` and `Conflict` keep their meaning, and any other answer makes the run `failed` (`the service answered <status> to request <n> of <m>`). After a 3xx, or an error, it calls nothing (the sentences of Global Constraints). An `Auth` answer, of any call, fails the run and makes the daemon forget the plugin's cached secrets, as a sync's does; the plugin's state is left as it is. After any run that handed a request to the service, whatever its ending, a sync of the run's resource is asked for (and after `done`, of each resource the outcome names that the plugin declares).
7. **Each planned request is checked against the HTTP policy before it is shown** (`HostServices::check_request`: host, scheme, port, method, headers, body size, the secret's hosts; nothing resolved, nothing sent), the second plan's too, so the owner is never asked to approve what cannot be sent. A method-override header is refused in every call, since it would make the method shown not the one done; `X-Original-URL` and `X-Rewrite-URL`, which change the resource a request reaches behind the path shown, are refused in the daemon's send (and so by `check_request`). Headers and the credential's key are shown (Decision 20).
8. **The approval's view of a request** is its method, host (with its port when not the scheme's default), path with its query, headers, the key of the credential it names, and its body as its first 8 KiB (line breaks kept, hidden characters shown as spaces and flagged) with its whole size (Decision 23). Inputs are stored as given (they are what is sent) and returned only by `GET /v1/action-runs/{id}`, not in lists or events.
9. **One run at a time per action and record**: a start that names a record with an open run (`is_open`) is refused whole, before anything is planned (`action_in_progress`). Cost if wrong: the app filters a selection before it starts.
10. **An action's run is not an agent's turn.** The resource and usage limits never hold it, it does not count toward the limit on agents working at once, and the queue does not wait for it (the design is silent; the brief's rule). A run is carried out by the daemon whose store holds the record: with several runtimes, the daemon of the runtime the record came from.
11. **Secrets reach an action as they reach a sync**: a request names a secret by key and the host adds the value as it sends; a command's `env` secrets are resolved by `SecretSource::command_env` before it starts. A secret that does not resolve fails the run naming its key only, never the secrets service's sentence (it can name what `secrets.toml` points at).
12. **The four places are per plugin** and apart from the manager's sync permits; a start plans its targets at most four at a time. A shutdown waits for `running` runs within the existing 5-second grace (approved runs still waiting are cancelled at the next start anyway); one cut off then is `failed` at the next start, which for a command means it may have run part way: the guide says so. An action call that times out (dylib, in-process) or crashes (dylib) leaves the plugin `failed` until the daemon restarts, as a sync's would.
13. **On a record's detail the two kinds of action sit apart** (for the second plan): the host actions keep their row as built (`Create an intent from this…`, `Start an agent from this branch…`); the plugin's actions that apply to the record's resource follow in a row of their own, each labelled with the action's label, a remote one ending in `…` because it opens the approval sheet, a local one without, because pressing it is the decision. The selection bar offers `selection` actions; a tool's toolbar offers `resource` actions and the plugin's own.
14. **Retention**: runs are kept, each bounded, their send bodies dropped when they end; a listing is newest first, at most 200, paged with `before=<run id>`. Cost if wrong: a later plan adds pruning.
15. **WIT**: the contract-1 world `plugin` stays byte for byte; contract 2 is a second world, `plugin-v2`, in the same package, adding an interface `actions` (its own error variant with `refused` and `conflict`, since adding cases to `plugin-error` would change `sync`'s type for contract-1 components). The host binds the world by the manifest's `contract`; `export_wasm_plugin!` exports `plugin-v2`, and such a component also runs under the contract-1 world (wasmtime looks exports up by name, and a types-only interface needs no linker definition; checked in wasmtime 51 by the scan). The dylib entry symbol is unchanged: the envelope gains two calls and two replies.
16. **Default bodies** for `Plugin::plan_action`, `Plugin::complete_action`, `PluginRuntime::plan_action` and `PluginRuntime::complete_action` (`this plugin carries out no actions`), so every plugin and runtime of today compiles and behaves as before.
17. **Idle exit** waits for runs `running` or approved and waiting; an unapproved proposal does not keep the daemon up. At start, an approved run that never started is cancelled, not resumed: an approval is for now, not for whenever the daemon next starts.
18. **An installed plugin whose action has a command binding is refused at discovery** (the design's "refused") with `an installed plugin's action cannot be fulfilled by a command`; today an installed plugin with `[[commands]]` is loaded and held instead, which stays so for plugins without such an action (a plugin list that bypasses discovery is still held: `unapproved_commands` refuses every start).
19. **A command action's output only gives its message.** The exit code decides the state; with `output = "json"`, a string `message` in the one JSON document is shown, and output that is not one JSON document gives no message.

From the pre-flight rulings:

20. **A plan's digest binds an approval to what was shown** (W2, Hard rules): the daemon computes it when it makes the shown plan, SHA-256 over the shown plan's JSON followed by the send plan's JSON (every header and every body byte, or the exact command line), and keeps it on the run until the plan changes. Headers and the credential's key are carried on `PlannedRequest` for the second plan's sheet to show under its details (W5).
21. **`awaits_decision` is an explicit member, and `is_open()` the one definition of an open run** (W1, Hard rules). It is stored as a column (and `open` beside it, written from `is_open()` at every save), so a restart never reads a finished conflict as open.
22. **A run stops at the first answer that is not 2xx** (S11; it departs from the design's "400 or more"): a 3xx is not followed and means the request was not done where it was sent.
23. **A body over 8 KiB is shown as its first 8 KiB and its whole size**, never its size alone (S12; it departs from the design's "otherwise its size"); the digest covers the whole body.
24. **`requests_sent` counts the requests handed to the service, answered or not** (W3): it is saved as `n` before request `n` is handed to the HTTP client, and set back to `n - 1` when the host refuses it before anything left (`Denied`, `SecretMissing`); after a restart it is an upper bound.

**Order of building.** 1 to 11, in order.

---

### Task 1: Actions in the manifest

The declaration, its checks and the placeholder rule, in the contract crate. No contract version changes: under contract 1 (this build's only one) an action must have a command binding.

**Leaves as it is:** every manifest that parses today parses to the same `Manifest` with `actions` empty (`crates/plugin-protocol/tests/manifest.rs`, `views.rs`, `fields.rs`, `plugins/github/tests/manifest.rs` unchanged and passing; the new `a_manifest_without_actions_reads_as_before`).

**Files:**
- Create: `crates/plugin-protocol/src/actions.rs`, `crates/plugin-protocol/tests/actions.rs`
- Modify: `crates/plugin-protocol/src/manifest.rs` (field `actions` right after `provides`, `notes` staying last; new `ManifestError` variants at the end of the enum and their `rule()` arms at the end of its match; one call `actions::check_actions(&m)?;` after the last check `parse` makes before `Ok(m)`; the limits test gains the new limited variants), `crates/plugin-protocol/src/lib.rs` (module and re-exports; the "what can change" doc lists the new declaration types), `docs/plugins.md` (a new section `## Actions` after `## Views and filters`: the declaration, its rules and the placeholders; rows in the limits table)

**Interfaces:**
- Produces:
  ```rust
  // smithagents_plugin_protocol (actions.rs), each struct #[non_exhaustive], deny_unknown_fields
  pub const MAX_ACTIONS: usize = 32;
  pub const MAX_SELECTION: usize = 50;          // records of one `selection` run request
  pub const ACTIONS_CONTRACT: u32 = 2;          // the contract code-fulfilled actions need
  pub struct ActionDecl { pub id: String, pub label: String, pub effect: Effect,
      pub applies_to: Option<AppliesTo>, pub inputs: Vec<InputDecl>, pub command: Option<ActionCommand> }
  pub enum Effect { Remote, Local }             // #[non_exhaustive]; name(): "remote" | "local"
  pub struct AppliesTo { pub resources: Vec<String>,   // TOML `resource`: a kind or a list of kinds
                         pub scope: Scope }
  pub enum Scope { Row, Selection, Resource }   // #[non_exhaustive]; name()
  pub struct InputDecl { pub key: String, pub label: String, pub ty: FieldType /* `type` */,
      pub multiline: bool, pub required: bool, pub values: Vec<EnumValue>,
      pub options_from: Option<OptionsFrom> }
  pub struct OptionsFrom { pub resource: String }
  pub struct ActionCommand { pub name: String, pub args: Vec<CommandArg>, pub cwd: Option<String>,
      pub timeout_secs: u32 /* default 60 */, pub refused_exit: Vec<i32>, pub output: CommandOutput }
  #[serde(untagged)] pub enum CommandArg { Word(String), Group(Vec<String>) }
  pub enum CommandOutput { #[default] None, Json }
  /// Names a declared input or nothing; never a value or a key the caller sent.
  pub enum InputError { NotAnObject, Unknown, Missing(String),
      WrongType { key: String, expected: FieldType }, NotListed(String), TooLong(String),
      LineBreak(String), TooLarge }
  /// The placeholder as the manifest writes it (`{row.area}`), never its value.
  pub enum ArgError { NoValue(String), LeadingDash(String), Unsafe(String) }
  impl ActionDecl {
      pub fn fulfilled_by_code(&self) -> bool;            // no command binding
      pub fn check_inputs(&self, inputs: &serde_json::Value) -> Result<serde_json::Value, InputError>;
  }
  impl ActionCommand {
      pub fn args_for(&self, row: Option<&Item>, inputs: &serde_json::Value) -> Result<Vec<String>, ArgError>;
      /// Ok(Some) only for an absolute path (the literal, or the placeholder's value); Ok(None) for
      /// none, no value or a relative path; Err(Unsafe) for a value holding a NUL or a line break.
      pub fn cwd_for(&self, row: Option<&Item>, inputs: &serde_json::Value) -> Result<Option<String>, ArgError>;
  }
  impl Manifest { pub fn action(&self, id: &str) -> Option<&ActionDecl>; }
  pub struct Manifest { /* … */ pub provides: Provides, pub actions: Vec<ActionDecl>, pub notes: Vec<ManifestNote> }
  ```
- New `ManifestError` variants (`Display` may name the action, input and command as the existing variants name keys; each `rule()` is fixed and quotes nothing):

  | Variant | `rule()` |
  |---|---|
  | `BadActionId(String)` | `an action id is not valid` |
  | `DuplicateAction(String)` | `an action id is declared twice` |
  | `TooManyActions` | `the plugin declares more than 32 actions` |
  | `ActionResources { action }` | `an action's applies_to names no resource, one twice, more than 16, or one the plugin does not declare` |
  | `TooManyInputs { action }` | `an action takes more than 16 inputs` |
  | `BadInput { action, input, why: &'static str }` | `an action's input is not valid` |
  | `LocalNeedsCommand { action }` | `a local action must be fulfilled by a command` |
  | `ActionNeedsContract { action }` | `an action fulfilled by the plugin's code needs contract 2` |
  | `ActionUnknownCommand { action }` | `an action names a command the plugin does not declare` |
  | `BadActionArgs { action, why: &'static str }` | `an action's command arguments are not valid` |
  | `BadActionCwd { action }` | `an action's command directory is neither one placeholder the action can fill nor a plain absolute path of at most 1024 characters` |
  | `ActionTimeout { action, secs }` | `an action's command timeout is outside 1 to 1800 seconds` |
  | `ActionExitCodes { action }` | `an action's refused exit codes must be 1 to 255, each once` |

- The rules `check_actions` applies, in this order per action: id form and uniqueness; at most 32; the label through `check_text` (`action "<id>" label`); `applies_to`'s resources (1 to 16, declared, each once); inputs (at most 16; key as a field key, `^[a-z][a-z0-9_]{0,63}$`, once; label through `check_text`; type not `ref`; `values` only on an `enum`, an `enum` must list values, at most 64, each value and label through `check_text` at 128 characters as a field's are, each value once, and neither `tone` nor `category` on an input's value: each a `BadInput` (`manifest.rs`'s `check_enum_values` is private and answers for a resource's field, so this check is written here); `multiline` only on `text`; `options_from` only on `text` and naming a declared resource); `effect = "local"` without a command is `LocalNeedsCommand`; no command and `m.contract < ACTIONS_CONTRACT` is `ActionNeedsContract`; the binding: its `name` one of `[[commands]]`; at most 64 arguments in all, each word and each member of a group counted, each word and each group member 1 to 512 characters with no hidden character, no group empty; an argument holding `{` or `}` must be exactly one placeholder: `{row.id}`, `{row.title}`, `{row.url}`, `{row.updated_at}`, `{row.<key>}` of a field every applied resource declares and that is not `tags`, or `{input.<key>}` of an input that is neither `tags` nor `multiline` (a multiline value would refuse the run at every line break); `{row.…}` only in an action of scope `row` or `selection`; `cwd` an absolute path literal or exactly one placeholder (the same placeholders); `timeout_secs` 1 to 1800; `refused_exit` codes 1 to 255, each once. `BadInput.why` and `BadActionArgs.why` are fixed sentences of your choosing, one per rule, quoting nothing; discovery shows only `rule()`.
- `check_inputs`: only declared keys (else `Unknown`); a required input present and not null or empty (else `Missing`); `text` a string of at most 65,536 bytes (`TooLong`) holding no `\n`, `\r`, U+0085, U+2028 or U+2029 unless `multiline` (`LineBreak`); `number` finite; `bool`; `datetime` RFC 3339; `enum` one of its listed values (`NotListed`); `tags` at most 50 of at most 128 characters each (`TooLong`); `link` an absolute `http`/`https` URL by `Item.url`'s rule; the whole at most 256 KiB as compact JSON (`TooLarge`). It returns the object of declared keys only. Display: `inputs must be an object`; `an input is not one this action takes`; `input "<key>" is required`; `input "<key>" must be <type name>`; `input "<key>" must be one of its listed values`; `input "<key>" is too long`; `input "<key>" is one line: it may not hold a line break`; `the inputs are larger than 256 KiB`.
- `args_for`: a word without a placeholder as it is; a placeholder becomes exactly one argument, its value never split, joined or read again; a group is left out whole when any of its placeholders has no value; outside a group, no value is `NoValue`. A value: a string as it is (empty is no value); a number as its JSON text (an integral one without `.0`); a bool `true` or `false`; `{row.updated_at}` RFC 3339 in seconds with `Z`; null, absent, an array or an object is no value. A value that begins with `-` is `LeadingDash`; one holding a NUL, `\n`, `\r`, U+0085, U+2028 or U+2029 is `Unsafe`; `cwd_for` applies `Unsafe` to the directory's value too. Display: `<placeholder> has no value`, `<placeholder> begins with "-", so it could be read as an option`, `<placeholder> holds a NUL or a line break`.

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/actions.rs`. Its manifest text `WORK` is a built-in-looking plugin with `contract = 1`, `[[commands]] name = "work"`, and a resource `effort` with text fields `area`, `task`, `project_root` and a tags field `labels`; `FINISH` is the design's example exactly (section 4.6, `[actions.command]` with `args = ["finish", "--area", "{row.area}", ["--task", "{row.task}"], "--json"]`, `cwd = "{row.project_root}"`, `timeout_secs = 600`, `refused_exit = [2]`, `output = "json"`), as a local action on `effort`, scope `row`.

  ```rust
  #[test]
  fn an_action_is_read_with_its_command_binding() {
      let m = parse(&format!("{WORK}{FINISH}")).unwrap();
      let a = m.action("finish").unwrap();
      assert_eq!((a.effect, a.fulfilled_by_code()), (Effect::Local, false));
      let to = a.applies_to.as_ref().unwrap();
      assert_eq!((to.resources.as_slice(), to.scope), (&["effort".to_string()][..], Scope::Row));
      let c = a.command.as_ref().unwrap();
      assert_eq!(c.args[3], CommandArg::Group(vec!["--task".into(), "{row.task}".into()]));
      assert_eq!((c.timeout_secs, c.refused_exit.as_slice(), c.output), (600, &[2][..], CommandOutput::Json));
      // without those keys: timeout_secs 60, refused_exit empty, output None, cwd None
  }

  #[test]
  fn a_manifest_without_actions_reads_as_before() {
      // Two manifests no task of this plan gives actions (GitHub's gets them in Task 11).
      for text in [include_str!("fixtures/typed.toml"),
                   include_str!("../../server/src/plugins/embedded/feedback.toml")] {
          assert!(Manifest::parse(text).unwrap().actions.is_empty());
      }
  }

  #[test]
  fn one_action_may_apply_to_several_resources() {
      // applies_to = { resource = ["issue", "pull_request"], scope = "row" } on a manifest declaring both
      assert_eq!(to.resources, ["issue", "pull_request"]);
  }

  #[test]
  fn under_contract_1_an_action_needs_a_command_and_a_local_one_always_does() {
      // a remote action without [actions.command], contract = 1:
      assert_eq!(err, ManifestError::ActionNeedsContract { action: "comment".into() });
      assert_eq!(err.rule(), "an action fulfilled by the plugin's code needs contract 2");
      // a local action without one:
      assert_eq!(err, ManifestError::LocalNeedsCommand { action: "finish".into() });
  }

  #[test]
  fn each_rule_an_action_breaks_refuses_the_manifest() {
      // One row per rule above, each FINISH with one change, and the variant it gives:
      // id "Finish"; a second "finish"; 33 actions; resource "nope"; resource = ["effort", "effort"];
      // resource = []; an input key "Body"; an input twice; 17 inputs; a `ref` input; `values` on a
      // text input; an enum input without values; an enum input with 65 values, a value twice, a
      // value with `tone = "ok"`, one with `category = "done"`; `multiline` on a number;
      // options_from "nope"; options_from on a number; the command "nope"; "--area={row.area}";
      // "{row.nope}"; "{row.labels}" (tags); "{input.nope}"; "{input.note}" of a multiline input;
      // "{row.area}" with scope = "resource"; an empty group; 64 words and one group (65 arguments);
      // a 513-character word; a group member holding U+200B; cwd = "relative/dir";
      // cwd = "{row.area}/x"; timeout_secs 0 and 1801; refused_exit [0], [2, 2], [256].
      for (text, expected) in cases() {
          assert_eq!(parse(&text).unwrap_err(), expected, "{text}");
      }
  }

  #[test]
  fn arguments_are_whole_values_and_a_group_without_one_is_left_out() {
      let c = finish();
      let row = item("e1", json!({"area": "alpha beta", "task": "t-1", "project_root": "/path/to/project"}));
      assert_eq!(c.args_for(Some(&row), &json!({})).unwrap(),
                 ["finish", "--area", "alpha beta", "--task", "t-1", "--json"]);
      assert_eq!(c.cwd_for(Some(&row), &json!({})).unwrap().as_deref(), Some("/path/to/project"));
      let row = item("e1", json!({"area": "alpha", "task": "", "project_root": "rel/dir"}));
      assert_eq!(c.args_for(Some(&row), &json!({})).unwrap(), ["finish", "--area", "alpha", "--json"]);
      assert_eq!(c.cwd_for(Some(&row), &json!({})).unwrap(), None);
      // {row.id} is the item's id; a number 7 -> "7", 1.5 -> "1.5"; true -> "true";
      // {input.note} takes the input's value
  }

  #[test]
  fn a_value_that_could_be_an_option_or_breaks_a_line_refuses_the_run() {
      let c = finish();
      for (area, expected) in [
          ("-rf", ArgError::LeadingDash("{row.area}".into())),
          ("a\nb", ArgError::Unsafe("{row.area}".into())),
          ("a\0b", ArgError::Unsafe("{row.area}".into())),
          ("a\u{2028}b", ArgError::Unsafe("{row.area}".into())),
      ] {
          let err = c.args_for(Some(&item("e1", json!({"area": area}))), &json!({})).unwrap_err();
          assert_eq!(err, expected);
          assert!(!err.to_string().contains(area), "{err}");
      }
      assert_eq!(c.args_for(Some(&item("e1", json!({}))), &json!({})).unwrap_err(),
                 ArgError::NoValue("{row.area}".into()));
      let row = item("e1", json!({"area": "a", "project_root": "/path/to\nx"}));
      assert_eq!(c.cwd_for(Some(&row), &json!({})).unwrap_err(), ArgError::Unsafe("{row.project_root}".into()));
  }

  #[test]
  fn inputs_are_checked_against_their_declarations() {
      // an action with body (text, multiline, required), title (text), count (number),
      // state (enum open/closed), when (datetime), labels (tags), page (link):
      assert_eq!(a.check_inputs(&json!({"body": "x\ny", "extra": 1})).unwrap_err(), InputError::Unknown);
      assert_eq!(a.check_inputs(&json!({"body": "x\ny"})).unwrap(), json!({"body": "x\ny"}));
      assert_eq!(a.check_inputs(&json!({})).unwrap_err(), InputError::Missing("body".into()));
      assert_eq!(a.check_inputs(&json!({"body": "x", "title": "a\nb"})).unwrap_err(), InputError::LineBreak("title".into()));
      assert_eq!(a.check_inputs(&json!({"body": "x", "state": "gone"})).unwrap_err(), InputError::NotListed("state".into()));
      assert_eq!(a.check_inputs(&json!({"body": "x".repeat(65_537)})).unwrap_err(), InputError::TooLong("body".into()));
      // count "7" -> WrongType{count, Number}; when "yesterday" -> WrongType; labels of 51 -> TooLong;
      // page "javascript:x" -> WrongType{page, Link}; json!([]) -> NotAnObject;
      // InputError::Unknown's text names no key: it is "an input is not one this action takes"
  }
  ```

  In `manifest.rs`'s own tests, `the_rule_sentences_state_the_limits_in_force` gains `TooManyActions` (32), `TooManyInputs` (16) and `ActionTimeout` (1800).

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-protocol --test actions 2>&1 | tail -20`. Expected: unresolved imports (`ActionDecl`, `Effect`, …).
- [ ] **Step 3: Write `actions.rs`** as under Interfaces: the types, `check_actions(m: &Manifest) -> Result<(), ManifestError>`, `check_inputs`, `args_for`, `cwd_for`. `AppliesTo`'s `resource` reads a string or an array of strings (a small `Deserialize` of its own).
- [ ] **Step 4: Wire it into `manifest.rs` and `lib.rs`** at the places Files names, and nothing else there.
- [ ] **Step 5: The guide.** `docs/plugins.md`, new section `## Actions` after `## Views and filters`: the design's declaration example, `effect`, `applies_to` (a kind or a list), the three scopes and an action without `applies_to`, inputs and their checks, the command binding and its placeholders (whole arguments, groups, the three refusals, a multiline input never a placeholder, `cwd`, `timeout_secs`, `refused_exit`, `output`), that a code-fulfilled action needs contract 2, and the refusals; one sentence that a daemon built before actions refuses any manifest with `[[actions]]`, a contract-1 one included, as `plugin.toml is not valid TOML for a plugin manifest (line <n>)` (an unknown key), not by its contract; rows for the new limits in `## Limits`.
- [ ] **Step 6: Run the full check.** Expected: clean.
- [ ] **Step 7: Commit** — `feat(protocol): plugins declare actions, with inputs and a command binding`.

---

### Task 2: Contract 2 in the contract crate

**Leaves as it is:** a sync's call, reply and errors on the wire (`crates/plugin-protocol/tests/types.rs` round trips; `src/dylib.rs` tests; `crates/plugin-loader/tests/load.rs`); the contract-1 WIT world, byte for byte (`the_contract_1_world_is_unchanged`); every plugin and runtime of today compiles unchanged except three exhaustive matches named in Files: the irrefutable `let` in `plugins/fixture-dylib/src/lib.rs`, the `match` in `run.rs`'s `effect`, and the reply `match` in `crates/plugin-host/src/dylib.rs` (one arm, so the host builds; Task 3 gives the host its action calls).

**Files:**
- Modify: `crates/plugin-protocol/src/types.rs` (the action types, two `PluginError` variants, the trait's two methods with default bodies, `ActionOutcome::web_url`), `crates/plugin-protocol/src/envelope.rs` (two calls, two replies), `crates/plugin-protocol/src/dylib.rs` (`PluginHandler` answers all three calls; its tests), `crates/plugin-protocol/src/lib.rs` (`CONTRACT_VERSION = 2`, re-exports, the doc's lists), `crates/plugin-protocol/wit/plugin.wit` (appended: interface `actions`, world `plugin-v2`), `crates/plugin-protocol/src/wasm_guest.rs` (bindings for `plugin-v2`; adapters for the two exports; the macro implements the three), `crates/plugin-protocol/tests/manifest.rs` (contract 2 is supported, 3 is not), `crates/plugin-protocol/tests/actions.rs` (a code-fulfilled action loads under contract 2), `plugins/fixture-dylib/src/lib.rs` (the irrefutable `let PluginCall::Sync { .. } = &call` becomes a `let … else` that hands any other call to the fixture's handler), `crates/server/src/plugins/manager/run.rs` (`effect`'s match: `Refused` and `Conflict` from a sync are failures with back-off, like `Other`), `crates/plugin-host/src/dylib.rs` (its `sync`'s reply match gains `PluginReply::PlanAction(_) | PluginReply::CompleteAction(_) => Err(CallError::Contract { message: "the plugin answered a sync with another call's reply".into() })`), `docs/plugins.md` (`## The contract`)
- Test: `crates/plugin-protocol/tests/types.rs`, `crates/plugin-protocol/src/dylib.rs` (unit), `crates/plugin-protocol/tests/wit.rs` (new)

**Interfaces:**
- Produces:
  ```rust
  // smithagents_plugin_protocol (types.rs)
  pub const MAX_PLAN_REQUESTS: usize = 10;
  pub const MAX_PLAN_DETAILS: usize = 20;
  pub const MAX_PLAN_TEXT_BYTES: usize = 4096;          // the summary, and each detail
  pub const MAX_PLAN_BODY_BYTES: usize = 1024 * 1024;   // every request's body together
  pub const MAX_PLAN_URL_BYTES: usize = 4096;           // each request's URL
  pub const MAX_SOURCE_VERSION_BYTES: usize = 4096;
  pub struct ActionRequest { pub action: String, pub resource: Option<String>, pub target: Option<Item>,
                             pub inputs: Value, pub settings: Value }
  pub struct ActionPlan { pub summary: String, pub details: Vec<String>, pub requests: Vec<HttpRequest>,
                          pub source_version: Option<String> }
  pub struct ActionOutcome { pub message: String, pub url: Option<String>, pub sync: Vec<String> }
  impl ActionPlan {
      pub fn validate(&self) -> Result<(), ContractError>;
      /// The same requests (method, URL, headers, body, auth) and source_version.
      pub fn sends_the_same(&self, other: &ActionPlan) -> bool;
  }
  impl ActionOutcome {
      /// `url` when it is an absolute http or https address by `Item.url`'s rule and at most 4 KiB.
      pub fn web_url(&self) -> Option<&str>;
  }
  pub enum PluginError { /* as before, then */ Refused { message: String }, Conflict { message: String } }
  pub const NO_ACTIONS: &str = "this plugin carries out no actions";
  pub trait Plugin: Send + Sync {
      fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError>;
      /// Default: Err(PluginError::Other { message: NO_ACTIONS })
      fn plan_action(&self, host: &dyn HostApi, req: ActionRequest) -> Result<ActionPlan, PluginError>;
      /// Default: as plan_action's
      fn complete_action(&self, host: &dyn HostApi, req: ActionRequest, plan: ActionPlan,
                         responses: Vec<HttpResponse>) -> Result<ActionOutcome, PluginError>;
  }
  // ContractError gains, at its end: NoPlanSummary, PlanRequests(usize), TooManyPlanDetails(usize),
  // PlanTextTooLong, PlanBodiesTooLarge, PlanUrlTooLong, SourceVersionTooLong
  // envelope.rs
  PluginCall::PlanAction { call: u64, request: ActionRequest }
  PluginCall::CompleteAction { call: u64, request: ActionRequest, plan: ActionPlan, responses: Vec<HttpResponse> }
  PluginReply::PlanAction(Result<ActionPlan, PluginError>)
  PluginReply::CompleteAction(Result<ActionOutcome, PluginError>)
  pub const CONTRACT_VERSION: u32 = 2;
  ```
  `is_web_url` stays private to the crate.
- The text appended to `wit/plugin.wit`, exactly (the first 30 lines are not touched):
  ```wit
  interface actions {
    use types.{item, http-request, http-response};
    record action-request { action: string, %resource: option<string>, target: option<item>, inputs: string, settings: string }
    record action-plan { summary: string, details: list<string>, requests: list<http-request>, source-version: option<string> }
    record action-outcome { message: string, url: option<string>, sync: list<string> }
    variant action-error { auth(string), rate-limited(tuple<u32, string>), settings(string), http(string), other(string), refused(string), conflict(string) }
  }

  world plugin-v2 {
    import host;
    use types.{sync-request, sync-page, plugin-error, http-response};
    use actions.{action-request, action-plan, action-outcome, action-error};
    export sync: func(req: sync-request) -> result<sync-page, plugin-error>;
    export plan-action: func(req: action-request) -> result<action-plan, action-error>;
    export complete-action: func(req: action-request, plan: action-plan, responses: list<http-response>) -> result<action-outcome, action-error>;
  }
  ```
- The guest: `wasm_guest::bindings` generates `world: "plugin-v2"`; `export_wasm_plugin!($plugin)` implements `sync`, `plan_action` and `complete_action` through adapters `pub fn plan_action<P: Plugin + Default>(WitActionRequest) -> Result<WitActionPlan, WitActionError>` and `pub fn complete_action<P: Plugin + Default>(WitActionRequest, WitActionPlan, Vec<WitHttpResponse>) -> Result<WitActionOutcome, WitActionError>` (`#[doc(hidden)]`, beside `sync`). In `sync`'s error mapping, `Refused` and `Conflict` become `other` with their message. JSON travels as strings and times as RFC 3339, as for a sync.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/plugin-protocol/tests/wit.rs
  /// The contract-1 part of plugin.wit, as contract-1 plugins were built against it (8b11517).
  const CONTRACT_1: &str = "package smithagents:plugin@1.0.0;\n\ninterface types {\n …"; // the file's first 30 lines, verbatim
  #[test]
  fn the_contract_1_world_is_unchanged() {
      assert!(include_str!("../wit/plugin.wit").starts_with(CONTRACT_1));
  }

  // crates/plugin-protocol/tests/types.rs
  #[test]
  fn the_action_calls_and_replies_round_trip() {
      round_trip(PluginCall::PlanAction { call: 3, request: request() });
      round_trip(PluginCall::CompleteAction { call: 4, request: request(), plan: plan(1), responses: vec![response(201)] });
      round_trip(PluginReply::PlanAction(Err(PluginError::Refused { message: "no".into() })));
      round_trip(PluginReply::CompleteAction(Err(PluginError::Conflict { message: "moved".into() })));
      assert_eq!(serde_json::to_value(PluginError::Refused { message: "no".into() }).unwrap(),
                 json!({"type": "refused", "message": "no"}));
  }

  #[test]
  fn a_plan_is_checked_against_the_contracts_limits() {
      assert!(plan(1).validate().is_ok() && plan(10).validate().is_ok());
      assert_eq!(plan(0).validate().unwrap_err(), ContractError::PlanRequests(0));
      assert_eq!(plan(11).validate().unwrap_err(), ContractError::PlanRequests(11));
      // summary " \u{200b} " -> NoPlanSummary; 21 details -> TooManyPlanDetails(21);
      // a detail of 4097 bytes -> PlanTextTooLong; two bodies of 512 KiB + 1 -> PlanBodiesTooLarge;
      // a URL of 4097 bytes -> PlanUrlTooLong; a source_version of 4097 bytes -> SourceVersionTooLong
  }

  #[test]
  fn two_plans_send_the_same_only_with_the_same_requests_and_source_version() {
      let a = plan(1);
      let mut b = a.clone(); b.summary = "other words".into(); b.details.clear();
      assert!(a.sends_the_same(&b));
      for change in [header, body, method, url, auth, source_version] { /* each one change */
          assert!(!a.sends_the_same(&changed), "{change}");
      }
  }

  #[test]
  fn an_outcomes_url_is_given_only_as_a_bounded_web_address() {
      assert_eq!(outcome(Some("https://github.com/o/r/issues/7")).web_url(), Some("https://github.com/o/r/issues/7"));
      for bad in ["javascript:alert(1)", "/relative", "https://a.example/ b", &format!("https://a.example/{}", "x".repeat(4096))] {
          assert_eq!(outcome(Some(bad)).web_url(), None, "{bad}");
      }
  }

  // crates/plugin-protocol/tests/manifest.rs: the contract test becomes
  assert!(Manifest::parse(&SAMPLE.replace("contract = 1", "contract = 2")).is_ok());
  assert_eq!(err(&SAMPLE.replace("contract = 1", "contract = 3")), ManifestError::UnsupportedContract(3));

  // crates/plugin-protocol/tests/actions.rs
  #[test]
  fn a_code_fulfilled_action_loads_under_contract_2() {
      // the remote action without a command, contract = 2: parses; contract = 1: ActionNeedsContract
  }
  ```

  In `src/dylib.rs`'s tests, `Probe` gains `plan_action` (a plan of one GET whose summary is the request's action id) and `complete_action` (message `"<n> answers"`), and:

  ```rust
  #[test]
  fn a_plan_and_a_completion_are_answered_by_the_plugin() {
      match ask(&plugin, &plan_call(5, "comment")) {
          PluginReply::PlanAction(Ok(plan)) => assert_eq!(plan.summary, "comment"),
          other => panic!("expected a plan, got {other:?}"),
      }
      // CompleteAction with two responses -> PluginReply::CompleteAction(Ok(outcome)), message "2 answers"
  }

  #[test]
  fn a_plugin_without_actions_says_it_carries_out_none() {
      // a plugin implementing only sync: PlanAction -> Err(PluginError::Other { message: NO_ACTIONS })
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-protocol 2>&1 | tail -20`. Expected: unresolved `ActionPlan`, `PluginCall::PlanAction`.
- [ ] **Step 3: The types, the trait and the envelope** as under Interfaces. `PluginHandler::handle` answers each call with the matching method, under the call's number.
- [ ] **Step 4: The WIT world and the guest.** Append the text above; generate the guest's bindings for `plugin-v2`; the adapters and the macro. The guest builds only for `wasm32-wasip2`: the packed fixtures the plugin host's tests build (`pack_fixtures_once`) compile it, and from now on carry `contract = 2` in their generated manifests (`CONTRACT_VERSION`); the host still loads them with the contract-1 world until Task 3, which proves that such a component syncs under contract 1 (`crates/plugin-host/tests/wasm.rs`, unchanged, must pass).
- [ ] **Step 5: The three edits that keep the tree compiling**: `plugins/fixture-dylib/src/lib.rs`, `run.rs`'s `effect` and the plugin host's `dylib.rs`, as Files says.
- [ ] **Step 6: The guide.** `## The contract`: the trait with its two new methods and their defaults, the three action types, `Refused` and `Conflict` (in an action; from a sync they are retried like `Other`), and that contract 2 is needed only for an action fulfilled by code; a plugin built for contract 2 declares `contract = 2`.
- [ ] **Step 7: Run the full check.** Expected: clean.
- [ ] **Step 8: Commit** — `feat(protocol): contract 2: a plugin plans an action and reads its answers`.

---

### Task 3: The host runs contract 2

**Leaves as it is:** every sync on every runtime (`crates/plugin-host/tests/{linked,dylib,wasm}.rs` and `common/conformance.rs` unchanged and passing), the sync's HTTP policy (`crates/plugin-host/tests/http_policy.rs` unchanged and passing), discovery of today's plugins (`crates/server/tests/plugin_discovery.rs`), and a component built for contract 2 loaded by the real daemon under a contract-1 manifest (`crates/client/tests/plugins.rs`, whose helper `install_plugin` in `crates/client/tests/common/mod.rs` writes `contract = 1`, unchanged and passing).

**Files:**
- Modify: `crates/plugin-host/src/runtime.rs` (two trait methods with default bodies), `crates/plugin-host/src/linked.rs`, `crates/plugin-host/src/dylib.rs` (both calls through the envelope, under the same timeout and stop rule as a sync; one helper for the three calls), `crates/plugin-host/src/wasm.rs` (a second `bindgen!` for `plugin-v2` that reuses the first's `types` and `host` through its `with` option, documented in `wasmtime-51.0.0/src/runtime/component/mod.rs`; `load_with_actions`; a runtime loaded with `load` answers either action call with `CallError::Contract`), `crates/plugin-host/src/services.rs` (`CallPurpose`'s three new variants; the body rule by purpose, which today refuses a body only for `Sync`; `check_request`; `PlannedTarget`), `crates/plugin-host/src/http.rs` (the rules by purpose; a method override refused in every call; the two path overrides refused in the send), `crates/plugin-host/src/lib.rs` (re-exports), `crates/server/src/plugins/discovery.rs` (`load_runtime`: a wasm plugin whose manifest says `contract >= 2` is loaded with `load_with_actions`), `plugins/fixture/src/lib.rs` (the fixture's actions, below), `docs/plugins.md` (`## HTTP policy`, `## Host modes and discovery`)
- Test: `crates/plugin-host/tests/common/conformance.rs` (`pub async fn actions(..)`), `crates/plugin-host/tests/{linked,dylib,wasm}.rs` (each calls it), `crates/plugin-host/tests/http_policy.rs`, `crates/server/tests/plugin_discovery.rs`

**Interfaces:**
- Consumes: Task 2's types and `NO_ACTIONS`.
- Produces:
  ```rust
  // smithagents_plugin_host
  #[async_trait] pub trait PluginRuntime: Send + Sync {
      fn mode(&self) -> HostMode;
      async fn sync(&self, call: CallHandle, req: SyncRequest) -> Result<SyncPage, CallError>;
      /// Default: Err(CallError::Contract { message: NO_ACTIONS }). The plan is validated.
      async fn plan_action(&self, call: CallHandle, req: ActionRequest) -> Result<ActionPlan, CallError>;
      async fn complete_action(&self, call: CallHandle, req: ActionRequest, plan: ActionPlan,
                               responses: Vec<HttpResponse>) -> Result<ActionOutcome, CallError>;
  }
  pub enum CallPurpose { Sync, Plan, Complete, Send }
  pub struct PlannedTarget { pub host: String, pub path: String }   // host with :port when not 443/80; path with ?query
  impl HostServices {
      /// Every check `SendHandle::http` makes but the budget and the public-address check at resolution, without resolving a secret or sending.
      pub fn check_request(&self, req: &HttpRequest) -> Result<PlannedTarget, HttpError>;
  }
  impl WasmRuntime {
      pub async fn load_with_actions(engine: &WasmEngine, component: &Path, limits: WasmLimits)
          -> Result<WasmRuntime, LoadError>;   // LoadError::Invalid when the component lacks the two exports
  }
  ```
- The HTTP rules by purpose: `Sync`, `Plan` and `Complete` allow `GET` and `HEAD` and no body; `Send` allows every method and a body up to the policy's 1 MiB. `X-HTTP-Method-Override`, `X-HTTP-Method` and `X-Method-Override` are refused in every purpose; `X-Original-URL` and `X-Rewrite-URL` are refused in `Send` (and so by `check_request`); each also as an `Auth::Header` name, with the sentence today's refusals have (`a plugin may not set the <name> header`, `auth may not set the <name> header`). A sync's rules are otherwise as today.
- The fixture plugin's actions (`plugins/fixture/src/lib.rs`), chosen by `req.action`; `url`, `ms` and `refuse` are the fixture's settings (all optional text), `text` its input; every request names the secret `token`. When the `refuse` setting is `yes`, every `plan_action` answers `Err(Refused { "the fixture refuses" })` before anything else:

  | Action | `plan_action` | `complete_action` |
  |---|---|---|
  | `note` | one `POST` to `url`, body `text`, headers `Content-Type: text/plain` and `X-Fixture: note`; summary `Add a note to <target's title>` (`Add a note` without a target); details `["<n> bytes"]`; no `source_version` | message `noted (<last status>)`, sync `["items"]` |
  | `checked-note` | `GET` `url` first; `source_version` its body as text (lossy, first 64 characters); then as `note` | as `note` |
  | `two-notes` | two `POST`s, to `url` and to `url` followed by `/second`, each as `note`'s | as `note` |
  | `slow-note` | sleeps `ms` milliseconds, then as `note` | as `note` |
  | `loud` | summary `"Add\u{202e} a note\nnow"`, one detail `"zero\u{200b}width"`, one `POST` to `url` with the header `X-Fixture: "a\tb"` (a tab: the one hidden character an HTTP header's value may hold; it is shown as `a b` and the request is marked as having hidden characters) and the body `"a\u{200b}b"` followed by 9 KiB of `"x"`, and an outcome message of 10 KiB of `"x\u{1b}[31m"` | that message |
  | `refuse` | `Err(Refused { "the fixture refuses" })` | — |
  | `conflict` | as `note` | `Err(Conflict { "the fixture saw a conflict" })` |
  | `write-in-plan` | asks the host for a `POST` to `url`, then answers `Err(Other)` with the host's refusal | — |
  | `too-many` | a plan of eleven `GET` requests of `url` (planned, none made) | — |
  | `panic` | panics | — |

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/plugin-host/tests/common/conformance.rs, run by linked.rs, dylib.rs and wasm.rs
  // (wasm.rs loads the packed fixture with `load_with_actions`)
  pub async fn actions(runtime: &dyn PluginRuntime, server: &TestServer) {
      let settings = json!({"url": server.url("/ok")});
      let plan = runtime.plan_action(plan_call(), request("note", Some(item("item-1")), &settings)).await.unwrap();
      assert_eq!((plan.summary.as_str(), plan.requests.len()), ("Add a note to Item item-1", 1));
      assert_eq!(plan.requests[0].method, HttpMethod::Post);
      assert_eq!(server.requests(), 0, "a plan sends nothing it plans");
      let checked = runtime.plan_action(plan_call(), request("checked-note", None, &settings)).await.unwrap();
      assert_eq!(checked.source_version.as_deref(), Some("hello"));
      assert_eq!(server.methods(), ["GET"]);
      assert!(matches!(runtime.plan_action(plan_call(), request("refuse", None, &settings)).await,
                       Err(CallError::Plugin(PluginError::Refused { .. }))));
      let refusing = json!({"url": server.url("/ok"), "refuse": "yes"});
      assert!(matches!(runtime.plan_action(plan_call(), request("note", None, &refusing)).await,
                       Err(CallError::Plugin(PluginError::Refused { .. }))));
      match runtime.plan_action(plan_call(), request("write-in-plan", None, &settings)).await {
          Err(CallError::Plugin(PluginError::Other { message })) =>
              assert!(message.contains("POST is not allowed"), "{message}"),
          other => panic!("{other:?}"),
      }
      assert_eq!(server.methods(), ["GET"], "the POST never left the host");
      assert!(matches!(runtime.plan_action(plan_call(), request("too-many", None, &settings)).await,
                       Err(CallError::Contract { .. })));
      let outcome = runtime.complete_action(complete_call(), request("note", None, &settings), plan.clone(),
                                            vec![response(201)]).await.unwrap();
      assert_eq!((outcome.message.as_str(), outcome.sync.as_slice()), ("noted (201)", &["items".to_string()][..]));
      assert!(matches!(runtime.complete_action(complete_call(), request("conflict", None, &settings), plan,
                       vec![response(201)]).await, Err(CallError::Plugin(PluginError::Conflict { .. }))));
  }

  // crates/plugin-host/tests/wasm.rs
  #[tokio::test(flavor = "multi_thread")]
  async fn a_component_loaded_for_contract_1_carries_out_no_actions() {
      let runtime = load(&engine, WasmLimits::default()).await;   // `WasmRuntime::load`, as today
      assert!(matches!(runtime.plan_action(..).await, Err(CallError::Contract { .. })));
      // and it still syncs `items` as the conformance suite checks
  }

  // crates/plugin-host/tests/http_policy.rs
  #[tokio::test]
  async fn a_plan_or_a_completion_may_only_read() {
      // CallPurpose::Plan and ::Complete: GET passes; POST, PUT, PATCH, DELETE and a body are denied;
      // the server saw only the GET
  }
  #[tokio::test]
  async fn the_daemons_send_may_write_with_a_body_but_never_override_its_method_or_path() {
      // begin_send(): POST with a body reaches the server with the bearer token;
      // X-HTTP-Method-Override: DELETE is denied in Send, Plan and Sync alike, as a header and as an Auth::Header name;
      // X-Original-URL and X-Rewrite-URL are denied in Send, as a header and as an Auth::Header name
  }
  #[test]
  fn check_request_names_host_and_path_and_refuses_what_a_send_would() {
      // https://api.example.com/repos/x?y=1 -> PlannedTarget { host: "api.example.com", path: "/repos/x?y=1" }
      // an undeclared host, http on a public name, port 8443, a Cookie header, X-Rewrite-URL, a secret
      // not allowed for the host, a body of 1 MiB + 1: each Err(HttpError::Denied { .. });
      // nothing resolved, nothing sent
  }

  // crates/server/tests/plugin_discovery.rs
  #[tokio::test]
  async fn a_contract_2_wasm_plugin_loads_with_its_actions() {
      // the packed fixture-wasm installed with its manifest at contract = 2: load_runtime, then
      // plan_action("refuse") -> Err(CallError::Plugin(PluginError::Refused { .. }))
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test linked 2>&1 | tail -20`. Expected: no method `plan_action` on the runtime.
- [ ] **Step 3: The runtimes, the purposes and `check_request`**, as under Interfaces. A dylib or in-process plan that times out stops its runtime as a sync's timeout does.
- [ ] **Step 4: The fixture's actions and discovery's choice of world.**
- [ ] **Step 5: The guide.** `## HTTP policy`: the four kinds of call and what each may send, the method overrides and the two path overrides; `## Host modes and discovery`: a wasm plugin is bound to the world its `contract` names, and a contract-2 component must export the two action functions.
- [ ] **Step 6: Run the full check.** Expected: clean.
- [ ] **Step 7: Commit** — `feat(host): plugins plan actions and read answers in every host mode`.

---

### Task 4: Runs on the wire, and actions in a plugin's status

**Leaves as it is:** a status from an older daemon still reads (`crates/core/src/plugin.rs` `a_status_from_an_older_daemon_still_reads_and_round_trips`), events keep their shapes (`crates/core/src/event.rs` tests, their pinned JSON gaining only what is named below), the app's model ignores the new event.

**Files:**
- Create: `crates/core/src/action.rs`
- Modify: `crates/core/src/ids.rs` (`ActionRunId`, `ActionBatchId`, at the end), `crates/core/src/lib.rs` (`pub mod action;`; `PROTOCOL` plus one, its doc gaining `8: plugin actions: their routes, a plugin's actions in its status and the catalog, and the event action_run_updated.`), `crates/core/src/plugin.rs` (`PluginStatus::actions` and `CatalogPlugin::actions` at the end of each, `#[serde(default)]`; `for_event` drops it; `apply_event` keeps the held one), `crates/core/src/event.rs` (`EventKind::ActionRunUpdated(ActionRun)` at the end, `"action_run_updated"`, `TYPES` of 12; in its tests, the pinned `PLUGIN_JSON` gains `"actions":[]` and `every_kind()` gains an `ActionRunUpdated` with its pinned JSON, so `every_kind_has_its_pinned_json_and_round_trips` covers it), `crates/server/src/plugins/manager/status.rs` (`actions` filled, at the end of the literal), `crates/server/src/plugins/manager.rs` (the catalog's `actions`), `crates/app/src/model.rs` (the new event changes nothing yet: one more arm beside `SecretsUpdated`), the struct literals that must name the new field: `crates/core/src/event.rs` (test `plugin_status`), `crates/app/tests/common/tools.rs` (two, `actions: Vec::new()`)
- Test: `crates/core/src/action.rs` (unit), `crates/core/src/plugin.rs`, `crates/core/src/event.rs`, `crates/server/tests/plugin_api.rs`

**Interfaces:**
- Produces (`smithagents_core::action`; every type `Debug, Clone, PartialEq, Serialize, Deserialize`):
  ```rust
  pub struct ActionInfo { pub id: String, pub label: String, pub effect: String,          // "remote" | "local"
      pub applies_to: Option<AppliesToInfo>, pub inputs: Vec<InputInfo> }
  pub struct AppliesToInfo { pub resources: Vec<String>, pub scope: String }          // "row" | "selection" | "resource"
  /// An `options_from` input takes the id of a stored record of that resource; a client shows the record's title.
  pub struct InputInfo { pub key: String, pub label: String, #[serde(rename = "type")] pub ty: String,
      pub multiline: bool, pub required: bool, pub values: Vec<EnumValueInfo>, pub options_from: Option<String> }
  #[serde(rename_all = "snake_case")]
  pub enum RunState { Proposed, Running, Done, Refused, Failed, Conflict, Cancelled }
  impl RunState { pub fn name(self) -> &'static str; pub fn parse(s: &str) -> Option<RunState>; }
  #[serde(rename_all = "snake_case")] pub enum Actor { User }
  #[serde(rename_all = "snake_case")]
  pub enum StepKind { Proposed, Approved, Running, Done, Refused, Failed, Conflict, Cancelled }
  pub struct RunStep { pub kind: StepKind, pub at: DateTime<Utc> }
  pub struct RunTarget { pub id: String, pub title: String }
  #[serde(tag = "kind", rename_all = "snake_case")]
  pub enum RunPlan {
      Requests { summary: String, details: Vec<String>, requests: Vec<PlannedRequest> },
      Command { program: String, args: Vec<String>, cwd: String, hidden_characters: bool },
  }
  pub struct PlannedRequest {
      pub method: String, pub host: String, pub path: String,
      /// In the plan's order: the name as sent, the value as `line(value, 200)`.
      pub headers: Vec<(String, String)>,
      pub credential: Option<Credential>,
      pub body: Option<RequestBody>,
      /// Showing changed a header value or the body's text (a hidden character, a cut, bytes not UTF-8).
      pub hidden_characters: bool,
  }
  /// The credential a request names: the header the host fills and the key of each secret, never a value.
  pub struct Credential { pub header: String, pub secrets: Vec<String> }
  /// The body's first 8 KiB, line breaks kept, and its whole size in bytes.
  pub struct RequestBody { pub text: String, pub size: u64 }
  pub struct RunOutcome { pub message: Option<String>, pub url: Option<String> }
  pub struct ActionRun {
      pub id: ActionRunId, pub batch_id: ActionBatchId, pub plugin_id: String,
      pub action: String, pub label: String, pub effect: String,
      pub resource: Option<String>, pub target: Option<RunTarget>,
      pub state: RunState,
      /// Proposed and not yet approved, or a conflict holding a new plan with nothing sent.
      pub awaits_decision: bool,
      pub plan: Option<RunPlan>,
      /// SHA-256, lower-case hex, of the plan shown and the plan to send (Decision 20); an approval names it.
      pub plan_digest: Option<String>,
      pub proposed_by: Actor, pub proposed_at: DateTime<Utc>,
      pub approved_by: Option<Actor>, pub approved_at: Option<DateTime<Utc>>,
      /// Requests handed to the service, answered or not.
      pub requests_sent: u32,
      pub outcome: Option<RunOutcome>, pub error: Option<String>,
      pub history: Vec<RunStep>, pub updated_at: DateTime<Utc>,
      /// Only in `GET /v1/action-runs/{id}`.
      #[serde(default, skip_serializing_if = "Option::is_none")] pub inputs: Option<serde_json::Value>,
  }
  impl ActionRun {
      /// The one definition: proposed, running, or a conflict that awaits a decision.
      pub fn is_open(&self) -> bool;
      /// Open and not running.
      pub fn cancellable(&self) -> bool;
  }
  pub struct StartRunsRequest { #[serde(default)] pub resource: Option<String>,
      #[serde(default)] pub targets: Vec<String>, #[serde(default = "empty_object")] pub inputs: serde_json::Value }
  pub struct ActionBatch { pub id: ActionBatchId, pub runs: Vec<ActionRun> }
  /// The body of `POST /v1/action-runs/{id}/approve`; a missing digest is `plan_changed`.
  pub struct ApproveRun { #[serde(default)] pub plan_digest: Option<String> }
  /// The body of `POST /v1/action-batches/{id}/approve`.
  pub struct ApproveBatch { pub runs: Vec<RunApproval> }
  pub struct RunApproval { pub id: ActionRunId, pub plan_digest: String }
  /// A listing's query; `limit` is clamped to 1 to 200, 50 when absent. `approved: Some(false)` is
  /// the runs that await a decision; `Some(true)` those with an approval recorded. `before` is a
  /// run's id: the runs listed after it (proposed earlier, or at the same time with a smaller id).
  #[derive(Default)] pub struct RunFilter { pub state: Option<RunState>, pub plugin: Option<String>,
      pub action: Option<String>, pub target: Option<String>, pub batch: Option<ActionBatchId>,
      pub approved: Option<bool>, pub before: Option<ActionRunId>, pub limit: Option<u32> }
  // core::plugin
  pub struct PluginStatus { /* … */ #[serde(default)] pub actions: Vec<ActionInfo> }
  pub struct CatalogPlugin { /* … */ #[serde(default)] pub actions: Vec<ActionInfo> }
  // core::event
  EventKind::ActionRunUpdated(ActionRun)      // "action_run_updated", without inputs
  ```
- A status's and the catalog's `actions` are in manifest order; an `enum` input's values as a field's are shown (`EnumValueInfo`).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/core/src/action.rs
  #[test]
  fn a_run_on_the_wire() {
      let run = proposed_run();   // plan Requests with one POST, a header, credential Bearer `token`, body "hello"
      let v = serde_json::to_value(&run).unwrap();
      assert_eq!((v["state"].as_str(), v["awaits_decision"].as_bool()), (Some("proposed"), Some(true)));
      assert_eq!(v["plan"]["kind"], "requests");
      assert_eq!(v["plan"]["requests"][0]["body"], json!({"text": "hello", "size": 5}));
      assert_eq!(v["plan"]["requests"][0]["credential"], json!({"header": "Authorization", "secrets": ["token"]}));
      assert_eq!(v["plan_digest"].as_str().unwrap().len(), 64);
      assert!(v.get("inputs").is_none(), "inputs only when a run is read alone");
      assert_eq!(serde_json::from_value::<ActionRun>(v).unwrap(), run);
      // a Command plan and inputs Some(..) each read back equal
      assert_eq!(RunState::parse("conflict"), Some(RunState::Conflict));
      assert_eq!(RunState::parse("Conflict"), None);
  }

  #[test]
  fn open_is_proposed_running_or_a_conflict_that_awaits_a_decision() {
      for (state, awaits, open, cancellable) in [
          (RunState::Proposed, true, true, true), (RunState::Proposed, false, true, true),
          (RunState::Running, false, true, false), (RunState::Conflict, true, true, true),
          (RunState::Conflict, false, false, false), (RunState::Done, false, false, false),
          (RunState::Cancelled, false, false, false),
      ] {
          let run = run_in(state, awaits);
          assert_eq!((run.is_open(), run.cancellable()), (open, cancellable), "{state:?} {awaits}");
      }
  }

  #[test]
  fn a_start_request_needs_no_more_than_its_targets() {
      let req: StartRunsRequest = serde_json::from_value(json!({"targets": ["a"]})).unwrap();
      assert_eq!((req.resource, req.inputs), (None, json!({})));
      let approve: ApproveRun = serde_json::from_value(json!({})).unwrap();
      assert_eq!(approve.plan_digest, None);
  }

  // crates/core/src/plugin.rs: the older-daemon status reads with `actions` empty; for_event drops
  // `actions`; apply_event keeps the held ones (declared_status gains one ActionInfo)

  // crates/core/src/event.rs: TYPES has 12 entries; every_kind() holds an ActionRunUpdated whose
  // pinned JSON round trips; PLUGIN_JSON holds "actions":[]

  // crates/server/tests/plugin_api.rs: its manager for this test has CommandFinder::new(vec![<an empty
  // scratch folder>]); the built-in plugin's command is named `no-such-command-k7` and has no min_version
  #[tokio::test]
  async fn a_plugins_actions_are_in_its_status_and_the_catalog() {
      // a plugin of the fixture with `note` (remote, row on items, input text multiline required) and
      // a built-in one with a local command action; GET /v1/plugins/{id} and /v1/catalog:
      assert_eq!(status["actions"][0], json!({"id": "note", "label": "Note", "effect": "remote",
          "applies_to": {"resources": ["items"], "scope": "row"},
          "inputs": [{"key": "text", "label": "Text", "type": "text", "multiline": true, "required": true,
                      "values": [], "options_from": null}]}));
      // a plugin_updated event carries no actions
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core action 2>&1 | tail -20`.
- [ ] **Step 3: The types, the event, the status and the catalog**, as under Interfaces and Files; `PROTOCOL` from `main`'s number to that number plus one.
- [ ] **Step 4: Run the full check.** Expected: clean.
- [ ] **Step 5: Commit** — `feat(core): action runs on the wire, and a plugin's actions in its status`.

---

### Task 5: The store keeps runs

**Leaves as it is:** every table and row of today (`crates/server/tests/plugin_store.rs`, `feedback_store.rs` unchanged and passing).

**Files:**
- Create: `crates/server/migrations/0009_action_runs.sql`, `crates/server/src/store/action_runs.rs`
- Modify: `crates/server/src/store.rs` (`mod action_runs;` and its re-exports, nothing else)
- Test: `crates/server/src/store/action_runs.rs` (unit), `crates/server/tests/feedback_store.rs` (a database from 0008)

**Interfaces:**
- Consumes: Task 2's `ActionPlan`, Task 4's `ActionRun` (`is_open`), `RunState`, `RunFilter`, the ids.
- Produces:
  ```rust
  // server::store
  /// A run as the store keeps it: what the API shows (its `inputs` None), the inputs, and what is sent.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct RunRecord { pub run: ActionRun, pub inputs: serde_json::Value, pub plan: Option<PlanToSend> }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[serde(tag = "kind", rename_all = "snake_case")]
  pub enum PlanToSend { Requests { plan: ActionPlan },
                        Command { program: String, args: Vec<String>, cwd: PathBuf } }
  impl Store {
      /// All of them, or none: one transaction.
      pub async fn insert_action_runs(&self, runs: &[RunRecord]) -> Result<(), StoreError>;
      /// Replaces the stored run of `run.run.id`; `Conflict` when there is none. A run that is no
      /// longer open is written with its send plan's request bodies dropped (`body: None`).
      pub async fn save_action_run(&self, run: &RunRecord) -> Result<(), StoreError>;
      pub async fn action_run(&self, id: ActionRunId) -> Result<Option<RunRecord>, StoreError>;
      /// Newest proposal first, ties by id descending; `filter.limit` clamped to 1..=200, 50 when absent.
      /// `filter.before` names a run: `Ok(None)` when no run has that id.
      pub async fn action_runs(&self, filter: &RunFilter) -> Result<Option<Vec<RunRecord>>, StoreError>;
      /// Every open run (`ActionRun::is_open`, through the `open` column), oldest first.
      pub async fn open_action_runs(&self) -> Result<Vec<RunRecord>, StoreError>;
  }
  ```
- The migration, exactly:
  ```sql
  -- Runs of plugin actions. run_json is the whole record (what the API shows,
  -- the inputs and what is sent); the other columns are kept for the queries,
  -- each written from the record at every save (`open` from ActionRun::is_open).
  CREATE TABLE action_runs (
      id              TEXT PRIMARY KEY NOT NULL,
      batch_id        TEXT NOT NULL,
      plugin_id       TEXT NOT NULL,
      action          TEXT NOT NULL,
      resource        TEXT,
      target          TEXT,
      state           TEXT NOT NULL,
      awaits_decision INTEGER NOT NULL,
      open            INTEGER NOT NULL,
      approved_at     TEXT,
      proposed_at     TEXT NOT NULL,
      updated_at      TEXT NOT NULL,
      run_json        TEXT NOT NULL
  );
  CREATE INDEX action_runs_order  ON action_runs (proposed_at, id);
  CREATE INDEX action_runs_open   ON action_runs (open, proposed_at);
  CREATE INDEX action_runs_plugin ON action_runs (plugin_id, proposed_at);
  CREATE INDEX action_runs_target ON action_runs (plugin_id, action, target);
  CREATE INDEX action_runs_batch  ON action_runs (batch_id);
  ```
- Filters: `state`, `plugin`, `action`, `target` (exact), `batch`; `approved = false` is `awaits_decision = 1`, `approved = true` is `approved_at IS NOT NULL`; `before` is `(proposed_at, id) < (that run's)`. A row whose `run_json` cannot be read is left out of `action_runs` and `open_action_runs`, logged once with its id (never its text), and `action_run` reads it as `None`: one broken row never fails a listing or the daemon's start.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/store/action_runs.rs
  #[tokio::test]
  async fn a_run_is_stored_whole_and_read_back() {
      let store = Store::open_in_memory().await.unwrap();
      let run = record("fixture", RunState::Proposed, at(1));   // a Requests plan whose body is 3 bytes
      store.insert_action_runs(&[run.clone()]).await.unwrap();
      assert_eq!(store.action_run(run.run.id).await.unwrap(), Some(run.clone()));
      let mut later = run.clone(); later.run.state = RunState::Done; later.run.awaits_decision = false;
      store.save_action_run(&later).await.unwrap();
      let read = store.action_run(run.run.id).await.unwrap().unwrap();
      assert_eq!(read.run.state, RunState::Done);
      assert_eq!(read.run.plan, later.run.plan, "what was shown is kept");
      assert!(send_bodies(&read).iter().all(Option::is_none), "an ended run's send bodies are dropped");
      assert!(matches!(store.save_action_run(&record("x", RunState::Done, at(2))).await, Err(StoreError::Conflict(_))));
  }

  #[tokio::test]
  async fn a_listing_is_newest_first_filtered_paged_and_capped() {
      // 205 runs of two plugins and two actions, states mixed, some approved, three batches, three targets
      assert_eq!(list(&store, RunFilter::default()).await.len(), 50);
      assert_eq!(list(&store, RunFilter { limit: Some(1000), ..Default::default() }).await.len(), 200);
      // filters by state, plugin, action, target, batch and approved (false: awaits a decision;
      // true: approved_at set), alone and together; the order is proposed_at, then id, descending;
      // before = the 50th run gives the 51st onwards; before = an unknown id gives None
  }

  #[tokio::test]
  async fn open_runs_are_those_is_open_says() {
      // proposed (approved or not), running and a conflict awaiting a decision are listed, oldest
      // first; a conflict that does not await one (reported after a send), done, failed and
      // cancelled are not
  }

  #[tokio::test]
  async fn a_row_that_cannot_be_read_is_left_out() {
      // a row inserted by hand with run_json "{": action_runs and open_action_runs skip it; action_run is None
  }

  // crates/server/tests/feedback_store.rs, in the style of a_database_from_0007_keeps_its_feedback_origins
  #[tokio::test]
  async fn a_database_from_0008_gains_an_empty_table_of_runs() { /* its intents read as before */ }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib action_runs 2>&1 | tail -20`.
- [ ] **Step 3: The migration and the store's functions**, as under Interfaces. Times as `ts` writes them.
- [ ] **Step 4: Run the full check.** Expected: clean.
- [ ] **Step 5: Commit** — `feat(server): the store keeps the runs of plugin actions`.

---

### Task 6: Starting runs: plans, proposals, their digest, and cancelling

The manager checks a start, plans each target, shows the plan with its digest, stores and announces the runs, and cancels a run that has not started. Approving and carrying out come in Task 7, command bindings in Task 8, the routes in Task 9, the 24-hour rule and restarts in Task 10.

**Leaves as it is:** syncs and their scheduling (`crates/server/tests/plugin_manager.rs`, `plugin_api.rs`, `plugin_e2e.rs` unchanged and passing).

**Files:**
- Create: `crates/server/src/plugins/manager/actions.rs` (the state, the public calls, claims and places), `crates/server/src/plugins/manager/actions/plan.rs` (checking a start, planning one target, the shown plan and its digest, `item_of`), `crates/server/tests/plugin_actions.rs`
- Modify: `crates/server/src/plugins/manager.rs` (`mod actions;` after `mod status;`; `Inner` gains `actions: actions::ActionsState` at its end, built in `launch` from the plugin ids and the open runs the store holds; `ManagerError`'s new variants and their `Debug` arms, at the ends), `crates/server/src/api.rs` (both exhaustive matches on `ManagerError` gain the new variants: `From<ManagerError>`'s arms with the codes of Global Constraints, and `sync_plugin_resource`'s `e @ (…) => Err(e.into())` list; the routes that reach them come in Task 9), `crates/server/Cargo.toml` (`[[test]] name = "plugin_actions"`, `required-features = ["test-util"]`), `docs/plugins.md` (`## Actions`: "Runs and approval", its first half)

**Interfaces:**
- Consumes: Task 1's `ActionDecl::check_inputs`; Task 2's `ActionRequest`, `ActionPlan::validate`; Task 3's `PluginRuntime::plan_action`, `CallPurpose::Plan`, `HostServices::check_request`; Task 4's types; Task 5's store calls; `clean_message`, `text::{line, keep_lines, hidden}`, `settings::effective`, `Store::get_item`, `sha2`.
- Produces:
  ```rust
  // server::plugins (PluginManager)
  pub async fn start_runs(&self, id: &str, action: &str, req: StartRunsRequest) -> Result<ActionBatch, ManagerError>;
  pub async fn cancel_run(&self, run: ActionRunId) -> Result<ActionRun, ManagerError>;
  pub async fn cancel_batch(&self, batch: ActionBatchId) -> Result<ActionBatch, ManagerError>;
  /// `UnknownRun` when `filter.before` names no run.
  pub async fn action_runs(&self, filter: &RunFilter) -> Result<Vec<ActionRun>, ManagerError>;
  /// With its inputs.
  pub async fn action_run(&self, run: ActionRunId) -> Result<ActionRun, ManagerError>;
  ManagerError::{UnknownAction, InvalidTargets(&'static str), InvalidInputs(String), ActionInProgress,
                 UnknownRun, UnknownBatch, NotCancellable}
  // internal, extended by Tasks 7, 8 and 10
  pub(super) struct ActionsState { /* claims: Mutex<HashMap<ClaimKey, ActionRunId>>,
      places: HashMap<String, Arc<Semaphore>> (4 each), busy: watch::Sender<usize>,
      transitions: tokio::sync::Mutex<()> */ }
  pub(super) enum Planned { Plan { send: PlanToSend, shown: RunPlan, digest: String }, Refused(String), Failed(String) }
  pub(super) async fn plan_target(inner: &Inner, plugin: &Managed, decl: &ActionDecl, resource: Option<&str>,
                                  target: Option<&ResourceItem>, inputs: &Value, settings: &Value) -> Planned;
  pub(super) fn item_of(stored: &ResourceItem) -> Item;
  pub(super) fn digest(shown: &RunPlan, send: &PlanToSend) -> String;
  ```
- **Starting.** In this order, each refusal before anything is planned or stored: the plugin (`UnknownPlugin`) and the action (`UnknownAction`); the plugin usable as for `sync_now` (loaded, allowed to run, enabled, not stopped, not shutting down: `Disabled`) and its settings valid (`InvalidSettings`); the targets and resource for the scope (Global Constraints' `invalid_targets` sentences: `row` exactly one, `selection` 1 to 50, `resource` scope and an action without `applies_to` none; `resource` one of `applies_to`'s, left out only when it names one (else `name the resource the records belong to`), and given to an action without `applies_to` is `this action applies to no resource`; no id twice; each 1 to 4096 bytes); the inputs (`check_inputs`, then each `options_from` value must be a stored record of its resource, else `input "<key>" names no stored record of its resource`: `InvalidInputs`); each target stored (`UnknownRecord`); each (plugin, action, resource, target) not claimed by an open run (`ActionInProgress`), all claimed at once or none. Then every target is planned, at most four at a time, in order (`item_of` turns the stored record into the contract's `Item`): a plan is validated, and each of its requests must pass `check_request` (else the run is `failed`: `request <n> of <m> could not be sent: <reason>`). `Refused` from the plugin makes the run `refused`; `Auth` makes it `failed` and forgets the plugin's cached secrets; a `Timeout` (dylib, in-process) or a `Crashed` (dylib) makes it `failed` and puts the plugin in the same `Failed` problem a sync's would, by the rule `run.rs`'s `effect` uses (one function both read); any other error `failed`, its text through `clean_message`. A remote run with a plan is `proposed`, `awaits_decision` true, with its shown plan and digest. A run that ended releases its claim. All runs of the request share one batch id, are stored in one transaction, then published as `action_run_updated`, one event per run, and answered in target order. A start runs to its end even when its caller goes away (the route runs it detached, Task 9).
- **The shown plan** (`RunPlan::Requests`): summary `line(summary, 200)`, each detail `line(detail, 200)`; for each request its method, `check_request`'s host and path, its headers (`line(value, 200)` each), its `credential` (`Bearer` and `Basic` fill `Authorization`, `Header` its named header; `secrets` the key or the two keys), its body by Global Constraints (first 8 KiB through `keep_lines`, whole size), and `hidden_characters`. The target is shown as `RunTarget { id, title: line(title, 200) }`.
- **The digest**: SHA-256 over the shown plan's JSON followed by the send plan's JSON, in lower-case hex; computed once, when a shown plan is made, and kept on the run with it.
- **Cancelling.** Cancellable: `ActionRun::cancellable()` (open and not running); else `NotCancellable`. It becomes `cancelled` with no error and `awaits_decision` false, its claim released. A batch cancels each of its runs that is cancellable and leaves the others; cancelling sends nothing, so it names no digest. Whatever cancels an approved run that waits for a place, only `carry_out` (Task 7) releases the place and lowers the busy count.
- **One change at a time.** Every read-change-save of a run's state holds `transitions` (never across a call into the plugin, a request or a command).
- **History** gains a step for each state and for an approval, keeping at most 64 (the first and the last 63); `updated_at` is the last change.
- **At start** (`launch`): the claims are built from `open_action_runs`.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/plugin_actions.rs`. Its fixture: a `Store::open_in_memory`, an `EventBus`, the manager started with a wall clock the test moves (`start_with_clock`) and `ManagerConfig { http: HttpPolicy { allow_insecure_loopback: true, .. }, commands: CommandFinder::new(vec![<an empty scratch folder>]), .. }`, `StaticSecrets` giving the fixture's `token` the value `s3cr3t-action-value`, and one plugin `fixture` (contract 2, `in-process`, hosts `["fixture.invalid"]`, the secret `token`, settings `url`, `ms` and `refuse`, the resource `items`) over a `LinkedRuntime` of a `Counting` wrapper of `smithagents_plugin_fixture::Fixture` that counts syncs. Its actions, all remote on `items`, input `text` (text, multiline, required): `note` with scope `selection`; `checked-note`, `two-notes`, `loud`, `refuse`, `conflict`, `write-in-plan`, `too-many`, `slow-note`, `panic` with scope `row`; and `list-note` with scope `resource`, used only by a refusal and never planned. A loopback server (axum on `127.0.0.1:0`, like the plugin host tests' `TestServer`) records each request's method, path, body, headers and `Authorization`, answers `201 {}` unless the test set a status and body for a method and path, and can hold every `POST` until the test releases it. The settings are `{"url": "<server>/note", "ms": "300"}`; items are synced first (`sync_now`, `run_due`). Captured logging as `plugin_e2e.rs`'s `captured_log`.

  ```rust
  #[tokio::test]
  async fn a_remote_action_is_proposed_with_its_plan_and_digest_and_sends_nothing() {
      let fx = fixture().await;
      let batch = fx.start("checked-note", &["item-1"], json!({"text": "hello"})).await.unwrap();
      let run = &batch.runs[0];
      assert_eq!((run.state, run.awaits_decision, run.batch_id), (RunState::Proposed, true, batch.id));
      let Some(RunPlan::Requests { summary, requests, .. }) = &run.plan else { panic!("{run:?}") };
      assert_eq!(summary, "Add a note to Item item-1");
      let r = &requests[0];
      assert_eq!((r.method.as_str(), r.path.as_str(), r.host.as_str()), ("POST", "/note", fx.server.host().as_str()));
      assert!(r.headers.contains(&("X-Fixture".into(), "note".into())));
      assert_eq!(r.credential, Some(Credential { header: "Authorization".into(), secrets: vec!["token".into()] }));
      assert_eq!(r.body, Some(RequestBody { text: "hello".into(), size: 5 }));
      assert_eq!(run.plan_digest.as_ref().unwrap().len(), 64);
      assert_eq!(fx.server.methods(), ["GET"], "the plan's read, and no write");
      assert!(matches!(fx.events().last(), Some(EventKind::ActionRunUpdated(r)) if r.id == run.id && r.inputs.is_none()));
  }

  #[tokio::test]
  async fn two_plans_that_differ_in_anything_shown_or_sent_differ_in_their_digest() {
      // the same action on item-1 and item-2: different digests; `note` with text "a" and "b":
      // different; the same plan twice (cancel, start again): the same digest; a body of 9 KiB and
      // one that differs only in its last byte: the same shown text, different digests
  }

  #[tokio::test]
  async fn the_plan_is_shown_bounded_and_clean_with_its_headers_and_credential() {
      let run = fx.start("loud", &["item-1"], ..).await.unwrap().runs.remove(0);
      let Some(RunPlan::Requests { summary, details, requests }) = &run.plan else { panic!() };
      assert_eq!((summary.as_str(), details.as_slice()), ("Add a note now", &["zero width".to_string()][..]));
      let r = &requests[0];
      assert!(r.headers.contains(&("X-Fixture".into(), "a b".into())));
      let body = r.body.as_ref().unwrap();
      // the body's first 8 KiB (a, U+200B, b, then x), cleaned; its whole size in bytes
      assert_eq!(body.text, format!("a b{}", "x".repeat(8 * 1024 - 5)));
      assert_eq!(body.size, 1 + 3 + 1 + 9 * 1024);
      assert!(r.hidden_characters);
  }

  #[tokio::test]
  async fn a_first_plan_that_fails_is_recorded_not_proposed() {
      // refuse: `refused`, error "the fixture refuses", awaits_decision false; too-many: `failed`,
      // the contract's sentence; panic: `failed`; write-in-plan: `failed`, the host's refusal; the
      // server saw no POST for any; each record is free again (a new start is not action_in_progress)
  }

  #[tokio::test]
  async fn a_plan_that_times_out_stops_a_native_plugin_as_a_sync_would() {
      // a second plugin over a LinkedRuntime whose call timeout is 200 ms; `slow-note` with ms 1000:
      // the run is `failed`, and the plugin's state is `failed` with "…; it will not run again until
      // the daemon restarts", as a sync's timeout leaves it
  }

  #[tokio::test]
  async fn one_run_at_a_time_per_action_and_record() {
      let first = fx.start("checked-note", &["item-1"], ..).await.unwrap().runs.remove(0);
      let gets = fx.server.methods().len();
      assert!(matches!(fx.start("checked-note", &["item-1"], ..).await, Err(ManagerError::ActionInProgress)));
      assert_eq!(fx.server.methods().len(), gets, "nothing was planned");
      // a selection naming item-1 among others: refused whole, nothing stored
      fx.manager.cancel_run(first.id).await.unwrap();
      assert!(fx.start("checked-note", &["item-1"], ..).await.is_ok());
      // after a restart on the same store, the open proposal still holds item-1
  }

  #[tokio::test]
  async fn a_finished_conflict_holds_no_record_after_a_restart() {
      // on one store, a run of checked-note on item-1 inserted through the store: state conflict,
      // awaits_decision false (the plugin reported it after a send); a manager started on it:
      assert!(fx.start("checked-note", &["item-1"], ..).await.is_ok());
      // and a conflict that awaits a decision (awaits_decision true) does hold item-2 after a restart
  }

  #[tokio::test]
  async fn a_start_is_refused_before_anything_is_planned() {
      // each refusal of Global Constraints' table that a start can give, by its variant and text:
      // UnknownAction; InvalidTargets for 2 targets of a row action, 51 of `note`, a target given to
      // `list-note`, resource "nope", ["item-1", "item-1"], ""; UnknownRecord;
      // InvalidInputs for {} ("input \"text\" is required") and {"text": "x", "other": 1}
      // ("an input is not one this action takes"); Disabled when the plugin is disabled;
      // InvalidSettings when the stored settings no longer validate. No run is stored for any.
  }

  #[tokio::test]
  async fn cancelling_ends_only_a_run_that_has_not_started() {
      // a proposal: cancel_run -> `cancelled`, error None, awaits_decision false, record free again;
      // cancel_run again -> Err(NotCancellable); cancel_batch of a batch with one cancelled run and
      // one proposed: the proposed one is cancelled, the other left as it is
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_actions 2>&1 | tail -20`. Expected: no method `start_runs`.
- [ ] **Step 3: The state, starting, planning, the shown plan and its digest**, as under Interfaces. `launch` builds the places from the plugin ids and the claims from `open_action_runs`.
- [ ] **Step 4: Cancelling, and the listing calls.**
- [ ] **Step 5: The error mapping in `api.rs`**, by Global Constraints' table, in both matches.
- [ ] **Step 6: The guide.** `## Actions`, "Runs and approval", its first half: the states (the diagram of Global Constraints), what a proposal shows (headers, the credential's key, the body's first 8 KiB and its size), the digest and why an approval names it, one run per action and record, and cancelling.
- [ ] **Step 7: Run the full check.** Expected: clean.
- [ ] **Step 8: Commit** — `feat(server): plugin action runs are planned and proposed with the digest of what they show`.

---

### Task 7: Approving and carrying out a run

Approval names the digest; the daemon plans again, compares, sends, completes and syncs.

**Leaves as it is:** syncs (`crates/server/tests/plugin_manager.rs`, `plugin_e2e.rs` unchanged and passing) and every test of Task 6.

**Files:**
- Create: `crates/server/src/plugins/manager/actions/carry.rs` (carrying out an approved run)
- Modify: `crates/server/src/plugins/manager/actions.rs` (approving; the busy count), `crates/server/src/plugins/manager.rs` (`ManagerError`'s three new variants and their `Debug` arms, at the end; `Inner::request_sync(plugin, kind)` sets a declared resource's `forced` even while it syncs and wakes the scheduler), `crates/server/src/api.rs` (the three new variants in both matches), `crates/server/tests/plugin_actions.rs`, `docs/plugins.md` (`## Actions`: "Runs and approval", its second half)

**Interfaces:**
- Consumes: Task 6's `ActionsState`, `plan_target`, `digest`, `item_of`, claims and `transitions`; Task 2's `ActionPlan::sends_the_same`, `ActionOutcome::web_url`; Task 3's `CallPurpose::Complete`, `HostServices::begin_send` and `SendHandle::http`.
- Produces:
  ```rust
  // server::plugins (PluginManager)
  pub async fn approve_run(&self, run: ActionRunId, plan_digest: Option<&str>) -> Result<ActionRun, ManagerError>;
  pub async fn approve_batch(&self, batch: ActionBatchId, runs: &[RunApproval]) -> Result<ActionBatch, ManagerError>;
  /// Runs approved and not ended: waiting for a place or running.
  pub fn busy_runs(&self) -> usize;
  #[cfg(feature = "test-util")] pub async fn settle_runs(&self);   // until busy_runs() is 0
  ManagerError::{NotApprovable, PlanChanged, BadApprovals(&'static str)}   // 409, 409, 400 bad_request
  // internal, extended by Task 8
  pub(super) async fn carry_out(inner: Arc<Inner>, run: ActionRunId);
  ```
- **Approving one run.** In this order: the run (`UnknownRun`); it may be approved (`ActionRun::approvable()`, the one place that rule is written: it awaits a decision and is `proposed` or in `conflict`; else `NotApprovable`); the digest given equals its `plan_digest` (missing or different: `PlanChanged`, nothing approved); the plugin usable (`Disabled`). The approval is recorded (`approved_by: User`, `approved_at`, `awaits_decision` false, a step), saved and published, the busy count raised, and `carry_out` spawned; the answer is the run as it then is. All of it under `transitions`, so of two approvals of one run one wins and the other is `NotApprovable`.
- **Approving a batch.** The approvals list must not be empty (`BadApprovals("name each run to approve with its plan's digest")`) and each run named must be of the batch (`BadApprovals("a run named is not of this batch")`). Every run named is checked as one run is; when any is refused, the call answers that refusal (the first, in the order named) and approves none; else it approves exactly the runs named, in that order. A run of the batch not named is never approved, a conflict included. The answer is the batch's runs after.
- **Carrying out** (`carry_out`): wait for one of the plugin's four places (FIFO); read the run again: cancelled meanwhile, it stops; the plugin no longer usable, it is `cancelled` (`the plugin was turned off before the run started; nothing was sent`); else `running` (saved, published). Read the target again (gone: `failed`, `the record is no longer stored; nothing was sent`) and plan again with the settings now:
  - the second plan answers `Refused`: `refused`, the plugin's message; `Auth`: `failed`, the plugin's cached secrets forgotten; a timeout or crash: `failed`, and the plugin stopped by Task 6's rule; settings that no longer validate, a contract break or any other error: `failed`, the text through `clean_message`; a request of the new plan that `check_request` refuses: `failed`, `request <n> of <m> could not be sent: <reason>`. Each with `requests_sent` 0 and the claim released.
  - not `sends_the_same`: `conflict`, `awaits_decision` true, holding the new plan, its shown plan and its new digest; approval cleared; error `the plan changed since it was approved; nothing was sent: approve the new plan or cancel`; claim kept.
  - the same: send the approved requests in order on one `services.begin_send()`, each through `SendHandle::http` (the only handle that may write or carry a body; no runtime call accepts it). Before handing request `n` to the client, `requests_sent` is saved as `n`; when the host refuses it before anything left (`Denied`, `SecretMissing`) it is saved back as `n - 1` and the run is `failed` (`request <n> of <m> could not be sent: <reason>`); `Timeout`, `TooLarge` or `Transport` make it `failed` (`request <n> of <m> got no answer (<reason>); it may have reached the service`); a 3xx makes it `failed` (`the service answered request <n> of <m> with a redirect (<status>), which is not followed; <n - 1> before it had been handed to the service`); a 4xx or 5xx stops the sending and goes to the completion with the answers so far; all 2xx go to the completion with all of them. The completion (`begin_call(CallPurpose::Complete)`) is Decision 6: `Ok` after all 2xx is `done`, keeping the outcome's message (`clean_message`, `None` when blank) and `web_url()`; `Ok` after a 4xx or 5xx is `failed` (`the service answered <status> to request <n> of <m>`); `Refused` is `refused`; `Conflict` is `conflict` with `awaits_decision` false (final: something was sent); `Auth` is `failed` and forgets the cached secrets; anything else `failed`.
  - After any ending with `requests_sent` above 0, a sync of the run's resource is asked for (`request_sync`); after `done`, also of each resource the outcome's `sync` names that the plugin declares (at most as many entries as it declares resources are read; others are left).
  - Every ending is saved and published, releases the claim (but for a conflict that awaits a decision), and is logged with the run's id, plugin, action and state only. Whatever ended the run (a cancel while it waited included), `carry_out` alone gives back the place and lowers the busy count, once.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/plugin_actions.rs` (Task 6's fixture; `fx.approve(&run)` approves with the run's `plan_digest`):

  ```rust
  #[tokio::test]
  async fn approving_sends_what_was_proposed_then_completes_and_syncs() {
      let run = fx.start("checked-note", &["item-1"], json!({"text": "hello"})).await.unwrap().runs.remove(0);
      let syncs = fx.syncs();
      fx.approve(&run).await.unwrap();
      fx.manager.settle_runs().await;
      let done = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!(done.state, RunState::Done);
      assert_eq!(done.outcome.unwrap().message.as_deref(), Some("noted (201)"));
      assert_eq!((done.requests_sent, done.approved_by, done.awaits_decision), (1, Some(Actor::User), false));
      assert_eq!(steps(&done), [StepKind::Proposed, StepKind::Approved, StepKind::Running, StepKind::Done]);
      assert_eq!(done.inputs, Some(json!({"text": "hello"})));
      assert_eq!(fx.server.posts(), [("/note".into(), b"hello".to_vec(), Some("Bearer s3cr3t-action-value".into()))]);
      fx.manager.run_due().await;
      assert_eq!(fx.syncs(), syncs + 1, "items was asked for");
  }

  #[tokio::test]
  async fn an_approval_must_name_the_plan_shown() {
      let run = fx.start("checked-note", &["item-1"], ..).await.unwrap().runs.remove(0);
      assert!(matches!(fx.manager.approve_run(run.id, None).await, Err(ManagerError::PlanChanged)));
      assert!(matches!(fx.manager.approve_run(run.id, Some(&"0".repeat(64))).await, Err(ManagerError::PlanChanged)));
      assert_eq!(fx.manager.action_run(run.id).await.unwrap().approved_at, None, "nothing approved");
  }

  #[tokio::test]
  async fn two_approvals_at_once_send_once() {
      let run = fx.start("checked-note", &["item-1"], ..).await.unwrap().runs.remove(0);
      let (a, b) = tokio::join!(fx.approve(&run), fx.approve(&run));
      assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(), 1);
      assert!(matches!(a.err().or(b.err()), Some(ManagerError::NotApprovable | ManagerError::PlanChanged)));
      fx.manager.settle_runs().await;
      assert_eq!(fx.server.posts().len(), 1);
  }

  #[tokio::test]
  async fn an_approval_repeated_after_a_lost_answer_sends_nothing_more() {
      // approved and done: the same approval again -> NotApprovable, one POST in all
      // a run approved that became a conflict: the same approval (the old digest) again -> PlanChanged,
      // no POST; the new plan is sent only by an approval naming the new digest
  }

  #[tokio::test]
  async fn a_batch_approved_again_after_a_conflict_sends_no_new_plan() {
      let batch = fx.start("note", &["item-1", "item-2"], json!({"text": "n"})).await.unwrap();
      fx.set_settings(json!({"url": format!("{}/moved", fx.server.base()), "ms": "300"})).await;
      fx.manager.approve_batch(batch.id, &approvals(&batch.runs)).await.unwrap();
      fx.manager.settle_runs().await;
      assert!(fx.runs_of(batch.id).await.iter().all(|r| r.state == RunState::Conflict && r.awaits_decision));
      assert!(matches!(fx.manager.approve_batch(batch.id, &approvals(&batch.runs)).await, Err(ManagerError::PlanChanged)));
      assert!(fx.server.posts().is_empty());
      // a batch call naming only item-1's run with its NEW digest sends item-1's new plan alone;
      // item-2's conflict stays as it is
  }

  #[tokio::test]
  async fn a_plan_that_changed_since_it_was_proposed_sends_nothing_and_asks_again() {
      fx.server.answer("GET", "/note", 200, "v1");
      let run = fx.start("checked-note", ..).await.unwrap().runs.remove(0);
      fx.server.answer("GET", "/note", 200, "v2");
      fx.approve(&run).await.unwrap();
      fx.manager.settle_runs().await;
      let conflict = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!((conflict.state, conflict.awaits_decision), (RunState::Conflict, true));
      assert_eq!(conflict.error.as_deref(), Some("the plan changed since it was approved; nothing was sent: approve the new plan or cancel"));
      assert_eq!((conflict.approved_at, conflict.requests_sent), (None, 0));
      assert_ne!(conflict.plan_digest, run.plan_digest);
      assert!(fx.server.posts().is_empty());
      fx.approve(&conflict).await.unwrap();
      fx.manager.settle_runs().await;
      assert_eq!(fx.manager.action_run(run.id).await.unwrap().state, RunState::Done);
      assert_eq!(fx.server.posts().len(), 1);
      // the same with new settings between proposal and approval (another `url`): a conflict
      // whose new plan names the new address, and nothing sent
  }

  #[tokio::test]
  async fn a_second_plan_that_is_refused_ends_the_run_and_sends_nothing() {
      let run = fx.start("checked-note", &["item-1"], ..).await.unwrap().runs.remove(0);
      fx.set_settings(json!({"url": .., "ms": "300", "refuse": "yes"})).await;
      fx.approve(&run).await.unwrap();
      fx.manager.settle_runs().await;
      let ended = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!((ended.state, ended.error.as_deref(), ended.requests_sent), (RunState::Refused, Some("the fixture refuses"), 0));
      assert!(fx.server.posts().is_empty());
      assert!(!matches!(fx.start("checked-note", &["item-1"], ..).await, Err(ManagerError::ActionInProgress)), "released");
  }

  #[tokio::test]
  async fn each_way_a_carried_out_run_can_end() {
      // conflict: approved -> `conflict`, error "the fixture saw a conflict", requests_sent 1,
      //   awaits_decision false; then approve -> Err(NotApprovable) and cancel_run -> Err(NotCancellable)
      // a POST answered 500: `failed`, "the service answered 500 to request 1 of 1"
      // the server answering 401 to the POST: `failed` (the fixture's completion answers Ok, so
      //   Decision 6's sentence), the plugin's status unchanged
      // two-notes with the first POST answered 302: `failed`, "the service answered request 1 of 2
      //   with a redirect (302), which is not followed; 0 before it had been handed to the service",
      //   the server saw one POST; a sync of items was asked for
  }

  #[tokio::test]
  async fn a_request_that_got_no_answer_may_have_reached_the_service() {
      // ManagerConfig.http.timeout 500 ms; the server holds the POST: `failed`,
      // "request 1 of 1 got no answer (timeout); it may have reached the service", requests_sent 1,
      // a sync of items asked for; then the server releases it
  }

  #[tokio::test]
  async fn a_batch_is_approved_by_naming_each_run_and_runs_four_at_a_time() {
      fx.server.hold_posts();
      let ids = ["item-1", "item-2", "item-3", "item-4", "item-5", "item-6"];
      let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
      assert_eq!(batch.runs.iter().map(|r| r.target.as_ref().unwrap().id.as_str()).collect::<Vec<_>>(), ids);
      let after = fx.manager.approve_batch(batch.id, &approvals(&batch.runs)).await.unwrap();
      assert!(after.runs.iter().all(|r| r.approved_at.is_some()));
      // until four requests are held at the server:
      assert_eq!(fx.in_state(RunState::Running).await, 4);
      assert_eq!(fx.in_state(RunState::Proposed).await, 2, "approved, waiting for a place");
      assert_eq!(fx.manager.busy_runs(), 6);
      fx.server.release_posts();
      fx.manager.settle_runs().await;
      assert_eq!(fx.in_state(RunState::Done).await, 6);
      assert_eq!(fx.server.posts().len(), 6);
      // a batch call naming a run of another batch -> BadApprovals("a run named is not of this batch");
      // naming none -> BadApprovals("name each run to approve with its plan's digest")
  }

  #[tokio::test]
  async fn a_cancelled_run_sends_nothing() {
      // the server holds POSTs; five `note` runs approved: four running, the fifth waiting;
      // cancel_run(fifth) -> `cancelled`; then release_posts; settle: four POSTs, never the fifth's;
      // busy_runs() is 0
  }

  #[tokio::test]
  async fn no_secret_reaches_an_answer_an_event_the_log_or_the_store() {
      // a checked-note run approved and done, and a run failed by 401:
      for text in [answers, events, captured_log, stored run_json of each run] {
          assert!(!text.contains("s3cr3t-action-value"), "{text}");
      }
      // while the server did receive it in the Authorization header
  }

  #[tokio::test]
  async fn an_outcome_is_kept_bounded_and_clean() {
      // `loud` approved and done: its message is at most 1 KiB, one line, no control character
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_actions approving 2>&1 | tail -20`. Expected: no method `approve_run`.
- [ ] **Step 3: Approving one run and a batch.**
- [ ] **Step 4: Carrying out**, as under Interfaces.
- [ ] **Step 5: The error mapping in `api.rs`** for the three new variants.
- [ ] **Step 6: The guide.** `## Actions`, "Runs and approval", its second half: approving by naming the digest (one run, a batch), what is sent is what was approved, the four places, the second plan and what ends a run then, the send (stops at the first answer that is not 2xx; what "could not be sent" and "got no answer" each mean; `requests_sent` counts what was handed over), the outcome and the syncs asked for, and that a plugin's own log lines during an action are the plugin's, cleaned and bounded as every plugin log line.
- [ ] **Step 7: Run the full check.** Expected: clean.
- [ ] **Step 8: Commit** — `feat(server): approving a plugin action's run, and carrying it out`.

---

### Task 8: Actions fulfilled by a command

**Leaves as it is:** every command the daemon runs today (`crates/plugin-host/tests/commands.rs` unchanged and passing: 64 KiB of output, the first line, a non-zero exit as `Failed`); an installed plugin with `[[commands]]` and no such action still loads and is held (`plugin_manager.rs`, `plugin_discovery.rs`).

**Files:**
- Create: `crates/server/src/plugins/manager/actions/command.rs`
- Modify: `crates/plugin-host/src/secrets.rs` (`Stdout` gains a byte limit and a judgement of the exit status, each with a default that is today's behaviour; `run_command` uses them), `crates/plugin-host/src/commands.rs` (`ActionOutput` after `CommandRunError`; `run_action` at the end of `impl CommandFinder`), `crates/plugin-host/src/lib.rs`, `crates/server/src/plugins/manager/actions/plan.rs` and `carry.rs` (the command branch), `crates/server/src/plugins/manager.rs` (`ManagerConfig::home` at the end, `None` by default), `crates/server/src/plugins/discovery.rs` (`check_dir` refuses an installed plugin whose action has a command binding), `docs/plugins.md` (`## Commands`: an action's command)
- Test: `crates/plugin-host/tests/commands.rs`, `crates/server/tests/plugin_actions.rs`, `crates/server/tests/plugin_discovery.rs`

**Interfaces:**
- Consumes: Task 1's `ActionCommand::{args_for, cwd_for}`, `CommandOutput`; Task 6's `Planned`, `plan_target`, `digest`; Task 7's `carry_out`; `SecretSource::command_env`; the manager's command check as it is when this task is built (today `CommandFinder::check`; after `feat/agent-programs`, `check_with` with its fixed environment); `commands::{missing_command, setup_message}`.
- Produces:
  ```rust
  // smithagents_plugin_host
  /// What an action's command left: its exit code (None: ended by a signal) and at most 256 KiB of
  /// its standard output. A non-zero exit is not an error here.
  pub struct ActionOutput { pub status: Option<i32>, pub stdout: Vec<u8> }
  impl CommandFinder {
      /// As run_with_secrets runs a command, but its output is kept up to 256 KiB (more is
      /// TooMuchOutput and the group is killed) and every exit is an answer.
      pub async fn run_action(&self, name: &str, run: CommandRun<'_>, secrets: &[(String, Secret)])
          -> Result<ActionOutput, CommandRunError>;
  }
  // server::plugins
  pub struct ManagerConfig { /* … */ pub home: Option<PathBuf> }   // the daemon's home; None: `/`
  ```
- **Planning a command binding** (no plugin call): `args_for(target, inputs)` and `cwd_for` (an `ArgError` from either makes the run `failed` with its text and nothing runs; `Ok(None)` is `ManagerConfig::home`, else `/`); the shown plan is `RunPlan::Command` with the command's name as the program, each argument `line(arg, 512)`, the directory `line(cwd, 1024)`, and `hidden_characters`; its digest as Task 6's. A **local** action's run is `proposed` and approved in the same moment (`approved_by: User`, `approved_at` its proposal time, `awaits_decision` false) and carried out at once (`carry_out`, the same places): until a place frees it is answered `proposed` with `approved_at`. A **remote** one is proposed and awaits a decision like a code-fulfilled run, its command line being what is approved, by its digest.
- **Carrying out a command:** as Task 7 to `running`; a remote command action resolves its arguments and directory again from the record read again and compares them with the approved ones (different: `conflict` awaiting a decision on the new command line, with its new digest, as Task 7); then the command's check (every state but `Ready`: `failed`, `setup_message` of `missing_command`), the `env` secrets (`command_env`; one that does not resolve: `failed`, `the command's secret <key> did not resolve`), then `run_action` with `timeout_secs`. Exit 0 is `done`; a `refused_exit` code is `refused`; any other exit or a signal is `failed` (`CommandRunError::Failed`'s sentence); `TooMuchOutput` is `failed` (`the command printed more than 256 KiB`); any other `CommandRunError` its own sentence. With `output = "json"` and output that is one JSON document holding a string `message`, that message (`clean_message`) is the outcome's message when done, and the error when refused or failed. After `done` the daemon asks for a sync of the run's resource.
- Discovery's refusal, exactly: `an installed plugin's action cannot be fulfilled by a command`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/plugin-host/tests/commands.rs
  #[tokio::test]
  async fn run_action_keeps_the_output_and_the_exit_status() {
      // a script printing {"code":"busy","message":"the area is busy"} and exiting 2:
      let out = finder.run_action("work", run_in(&args, dir.path(), &[]), &[]).await.unwrap();
      assert_eq!((out.status, out.stdout.as_slice()), (Some(2), &br#"{"code":"busy","message":"the area is busy"}"#[..]));
      // 256 KiB exactly is kept; 256 KiB + 1 is Err(TooMuchOutput); a signal is status None;
      // each argument arrives whole; no SMITHAGENTS_* variable; the secrets given arrive as variables
  }

  // crates/server/tests/plugin_actions.rs: a built-in plugin `work` at contract = 1 (a command
  // binding needs no contract 2) with [[commands]] name = "work", over a LinkedRuntime of a test
  // plugin whose `effort` records the test sets and syncs; actions
  // `finish` (Task 1's FINISH: local, row) and `promote` (remote, row, args ["promote", "{row.area}"]);
  // the fixture command `work`, a script in a scratch folder the CommandFinder searches, writes its
  // arguments one per line and its working directory beside itself, then by its third argument:
  // "refuse" prints {"code":"busy","message":"the area is busy"} and exits 2; "fail" exits 1;
  // "loud" prints {"message":"\u001b[31mdone\u001b[0m\nline two"}; else prints
  // {"message":"finished <area>"} and exits 0. ManagerConfig::home is a scratch folder.
  #[tokio::test]
  async fn a_local_action_runs_at_once_with_each_value_one_whole_argument() {
      // effort-1: area "alpha beta", task "t-1", project_root <a scratch folder>
      let run = fx.start_on("work", "finish", &["effort-1"], json!({})).await.unwrap().runs.remove(0);
      assert!(run.approved_at.is_some() && !run.awaits_decision, "pressing is the decision");
      fx.manager.settle_runs().await;
      let done = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!(done.state, RunState::Done);
      assert_eq!(done.outcome.unwrap().message.as_deref(), Some("finished alpha beta"));
      assert_eq!(fx.command_args(), ["finish", "--area", "alpha beta", "--task", "t-1", "--json"]);
      assert_eq!(fx.command_cwd(), canonical(project_root));
      // a sync of `effort` was asked for
  }

  #[tokio::test]
  async fn a_group_without_a_value_is_left_out_and_a_relative_directory_is_the_home() { /* effort-5 */ }

  #[tokio::test]
  async fn a_value_that_could_be_read_as_an_option_runs_nothing() {
      // effort-2: area "-rf": `failed`, error "{row.area} begins with \"-\", so it could be read as an
      // option", and the command wrote nothing; effort-6: project_root "/path/to\nx": `failed`,
      // "{row.project_root} holds a NUL or a line break", nothing written
  }

  #[tokio::test]
  async fn the_exit_code_decides_the_state() {
      // "refuse": `refused`, error "the area is busy"; "fail": `failed`, "the command failed (exit status 1)"
  }

  #[tokio::test]
  async fn a_commands_message_is_one_clean_line() {
      // "loud": done, message one line, no control character, at most 1 KiB
  }

  #[tokio::test]
  async fn a_changed_record_changes_the_command_line_and_runs_nothing() {
      // promote on effort-1: proposed, awaits a decision, plan Command { program: "work",
      // args: ["promote", "alpha beta"], .. }; the record's area becomes "gamma" and is synced;
      // approve: `conflict` awaiting a decision, plan args ["promote", "gamma"], a new digest, the
      // command wrote nothing; approve with the new digest: done, args ["promote", "gamma"]
  }

  #[tokio::test]
  async fn a_missing_command_fails_the_run_and_names_it() { /* the finder without the script */ }

  // crates/server/tests/plugin_discovery.rs
  #[test]
  fn an_installed_plugin_whose_action_runs_a_command_is_refused() {
      // plain_plugin with [[commands]], a resource and a local action bound to the command:
      assert_eq!(reason_for(tmp.path(), &dir), "an installed plugin's action cannot be fulfilled by a command");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test commands run_action 2>&1 | tail -20`.
- [ ] **Step 3: `run_action`** through the `Stdout` extension: today's modes keep 64 KiB and refuse a non-zero exit.
- [ ] **Step 4: Planning and carrying out a command; the refusal at discovery.**
- [ ] **Step 5: The guide.** `## Commands`, a paragraph "An action's command": how it is found and run (as every command), the placeholders and their refusals, the directory, the timeout, the exit codes, the output and its message, that a local action runs at once (answered `proposed` with `approved_at` until one of the four places frees) and a remote one waits for approval of its command line, and that an installed plugin cannot have one.
- [ ] **Step 6: Run the full check.** Expected: clean.
- [ ] **Step 7: Commit** — `feat(server): actions fulfilled by a built-in plugin's command`.

---

### Task 9: The routes and the client

**Leaves as it is:** every route of today and its token (`crates/server/tests/route_tokens.rs` reads the new routes from `routes()` and must pass; `api.rs`, `plugin_api.rs` unchanged and passing).

**Files:**
- Modify: `crates/server/src/api.rs` (the routes, at the end of the plugin routes in `routes()`; their handlers), `crates/client/src/api.rs` (the calls, after the plugin calls), `docs/plugins.md` (`## The API`: the rows and the event)
- Create: `crates/client/tests/actions.rs`
- Test: `crates/server/tests/plugin_actions.rs` (through the router, with an `AppState` built as `plugin_api.rs` builds one), `crates/client/tests/actions.rs`

**Interfaces:**
- Consumes: Tasks 6 and 7's `PluginManager` calls; Task 4's types.
- Produces (routes; every answer JSON):

  | Route | Answer |
  |---|---|
  | `POST /v1/plugins/{id}/actions/{action}/runs` with `StartRunsRequest` | 200 `ActionBatch` (run detached); a remote run `proposed` with `awaits_decision`, a local one `proposed` with `approved_at` until a place frees |
  | `POST /v1/action-runs/{id}/approve` with `ApproveRun` | 200 `ActionRun` |
  | `POST /v1/action-runs/{id}/cancel` | 200 `ActionRun` |
  | `POST /v1/action-batches/{id}/approve` with `ApproveBatch` | 200 `ActionBatch` |
  | `POST /v1/action-batches/{id}/cancel` | 200 `ActionBatch` |
  | `GET /v1/action-runs?state=&plugin=&action=&target=&batch=&approved=&before=&limit=` | 200 `[ActionRun]`, without inputs |
  | `GET /v1/action-runs/{id}` | 200 `ActionRun` with its inputs |

  The query is read by hand, and no refusal repeats what was sent: an unknown `state` is `bad_request` `unknown run state`; `approved` other than `true` or `false` is `approved must be true or false`; a `batch` that is not an id `invalid action batch id`; a `before` that is not an id `invalid action run id`, one that names no run 404 `action_run_not_found`; a value over 4 KiB `a value of the query is longer than 4 KiB`. An approve body that is not JSON is `bad_request` as other routes answer one; a single approve without `plan_digest` is `plan_changed`. Events: `action_run_updated`.
  ```rust
  // smithagents_client::Client
  pub async fn start_action_runs(&self, plugin: &str, action: &str, req: &StartRunsRequest) -> Result<ActionBatch, ClientError>;
  pub async fn approve_action_run(&self, id: ActionRunId, plan_digest: &str) -> Result<ActionRun, ClientError>;
  pub async fn cancel_action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError>;
  pub async fn approve_action_batch(&self, id: ActionBatchId, runs: &[RunApproval]) -> Result<ActionBatch, ClientError>;
  pub async fn cancel_action_batch(&self, id: ActionBatchId) -> Result<ActionBatch, ClientError>;
  pub async fn action_runs(&self, filter: &RunFilter) -> Result<Vec<ActionRun>, ClientError>;
  pub async fn action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError>;
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/plugin_actions.rs, through `router` with the daemon token, as plugin_api.rs does
  #[tokio::test]
  async fn the_run_routes_answer_with_runs_and_their_refusals() {
      let (status, batch) = fx.call(POST, "/v1/plugins/fixture/actions/checked-note/runs",
          json!({"resource": "items", "targets": ["item-1"], "inputs": {"text": "hi"}})).await;
      assert_eq!(status, 200);
      let run = &batch["runs"][0];
      let id = run["id"].as_str().unwrap();
      assert!(run.get("inputs").is_none());
      assert_eq!(fx.get(&format!("/v1/action-runs/{id}")).await["inputs"], json!({"text": "hi"}));
      assert_eq!(fx.get("/v1/action-runs?approved=false&plugin=fixture&action=checked-note&target=item-1").await
                 .as_array().unwrap().len(), 1);
      let (status, body) = fx.call(POST, &format!("/v1/action-runs/{id}/approve"), json!({})).await;
      assert_eq!((status, body["error"].as_str()), (409, Some("plan_changed")));
      let (status, _) = fx.call(POST, &format!("/v1/action-runs/{id}/approve"),
                                json!({"plan_digest": run["plan_digest"]})).await;
      assert_eq!(status, 200);
      // then cancel of the same run, once it ended: 409 not_cancellable
      // each code and message of Global Constraints' table, by route; a body that is not JSON: 400 bad_request
      // ?state=Proposed -> 400 "unknown run state"; ?approved=yes -> 400 "approved must be true or false";
      // /v1/action-runs/nope/approve -> 400 "invalid action run id"; ?before=<unknown id> -> 404 action_run_not_found;
      // before = the 2nd of 3 runs lists the 3rd; batch approve with {"runs": [{"id", "plan_digest"}]}
      // and batch cancel answer {"id", "runs"}
  }

  // crates/client/tests/actions.rs: the daemon started as the tree's helpers start one, with
  // SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN set empty in its environment; in its home, the packed
  // fixture-wasm component under a manifest written by this test (contract 2, hosts
  // ["fixture.invalid"], the secret `token`, settings `url` and `ms`, the resource `items`, the
  // actions `note` and `slow-note`: remote, scope `resource` on items, input `text`); enabled with
  // {"url": "https://fixture.invalid/note"}. `token` has no value: the plugin then waits for a
  // sign-in to sync, which an action of scope `resource` does not need (it names no record), and the
  // send stops at the missing secret, before any name is resolved.
  #[tokio::test]
  async fn a_wasm_plugins_action_is_proposed_approved_and_stopped_before_any_connection() {
      let batch = client.start_action_runs("fixture-wasm", "note", &StartRunsRequest {
          resource: Some("items".into()), targets: vec![], inputs: json!({"text": "hello"}) }).await.unwrap();
      let run = &batch.runs[0];
      assert_eq!((run.state, run.awaits_decision), (RunState::Proposed, true));
      let Some(RunPlan::Requests { requests, .. }) = &run.plan else { panic!("{run:?}") };
      assert_eq!((requests[0].host.as_str(), requests[0].path.as_str()), ("fixture.invalid", "/note"));
      client.approve_action_run(run.id, run.plan_digest.as_deref().unwrap()).await.unwrap();
      let ended = until_ended(&client, run.id).await;
      assert_eq!((ended.state, ended.requests_sent), (RunState::Failed, 0));
      assert_eq!(ended.error.as_deref(), Some("request 1 of 1 could not be sent: secret missing: token"));
      // a second run cancelled: `cancelled`; unknown plugin: Api { 404, "plugin_not_found" };
      // an unknown run id: Api { 404, "action_run_not_found" }; approving with another digest:
      // Api { 409, "plan_changed" }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_actions the_run_routes 2>&1 | tail -20`.
- [ ] **Step 3: The routes and the client's calls.**
- [ ] **Step 4: The guide.** `## The API`: one row per route, the query and its paging with `before=`, the approve bodies and `plan_changed`, what a run carries (`awaits_decision`, `plan_digest`, a request's headers and credential key, a body's first 8 KiB and size) and that only the run read alone carries its inputs; that a local run answers `proposed` with `approved_at` until a place frees; the event `action_run_updated`.
- [ ] **Step 5: Run the full check.** Expected: clean.
- [ ] **Step 6: Commit** — `feat(server): the action run routes, their event, and the client's calls`.

---

### Task 10: Runs and the daemon's life

**Leaves as it is:** start and idle exit of a daemon without runs (`crates/server/tests/daemon_process.rs`, `crates/client/tests/ensure.rs` unchanged and passing).

**Files:**
- Create: `crates/server/src/plugins/manager/actions/life.rs`
- Modify: `crates/server/src/plugins/manager.rs` (`launch` recovers before the claims are built and before the scheduler starts, and starts the sweep; `shutdown` stops the sweep and waits for `running` runs within its grace), `crates/server/src/plugins/manager/actions.rs`, `crates/server/src/bin/smithagentsd.rs` (the idle closure adds `plugins.busy_runs()`; `start_plugins` gives `ManagerConfig::home` the daemon's home), `docs/plugins.md` (`## Actions`: "When the daemon stops")
- Test: `crates/server/tests/plugin_actions.rs`, `crates/client/tests/actions.rs`

**Interfaces:**
- Consumes: Task 5's `open_action_runs`; Tasks 6 and 7's `ActionsState`, `transitions`, `ActionRun::is_open`; `WallClock` (`start_with_clock`).
- Produces:
  ```rust
  // PluginManager
  #[cfg(feature = "test-util")] pub async fn expire_runs_now(&self);   // the sweep, at the manager's clock
  ```
- **At start**, before the claims are built, the scheduler starts or any route answers: every `running` run becomes `failed` (`the daemon stopped while it ran`, its `requests_sent` as stored, an upper bound); every `proposed` run with an approval becomes `cancelled` (`the daemon stopped before it ran; nothing was sent`, or for a command run `the daemon stopped before it ran; nothing was run`); each published; then the sweep runs once; then the claims are built from `open_action_runs`.
- **The sweep**, at start and once a minute on tokio's clock, judged by the wall clock, reads the open runs and keeps those with `awaits_decision`: one whose wait began 24 hours ago or more (its proposal, or for a conflict the step that made it one) becomes `cancelled` (`not approved within 24 hours; nothing was sent`), `awaits_decision` false, its claim released.
- **Idle exit** waits while `busy_runs()` is above 0. **Shutdown** waits, within the existing 5-second grace, for the runs `running` only.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/plugin_actions.rs, the manager's wall clock moved by the test
  #[tokio::test]
  async fn a_run_awaiting_a_decision_for_24_hours_is_cancelled() {
      let run = fx.start("checked-note", &["item-1"], ..).await.unwrap().runs.remove(0);
      fx.clock.advance(Duration::from_secs(24 * 3600 - 1)); fx.manager.expire_runs_now().await;
      assert_eq!(fx.manager.action_run(run.id).await.unwrap().state, RunState::Proposed);
      fx.clock.advance(Duration::from_secs(1)); fx.manager.expire_runs_now().await;
      let gone = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!((gone.state, gone.error.as_deref()), (RunState::Cancelled, Some("not approved within 24 hours; nothing was sent")));
      assert!(fx.start("checked-note", &["item-1"], ..).await.is_ok(), "its record is free again");
      // an approved run waiting for a place is never expired; a conflict awaiting a decision is, 24
      // hours after it became one; a conflict that does not await one is left as it is
  }

  #[tokio::test]
  async fn a_restart_ends_what_was_in_flight_and_sends_nothing_again() {
      // on one store: a run `running` with requests_sent 1, a remote run proposed and approved, a
      // command run proposed and approved, a run proposed and not approved (records inserted
      // through the store); a manager started on it:
      assert_eq!((running.state, running.error.as_deref(), running.requests_sent),
                 (RunState::Failed, Some("the daemon stopped while it ran"), 1));
      assert_eq!((approved.state, approved.error.as_deref()),
                 (RunState::Cancelled, Some("the daemon stopped before it ran; nothing was sent")));
      assert_eq!(command.error.as_deref(), Some("the daemon stopped before it ran; nothing was run"));
      assert_eq!((waiting.state, waiting.awaits_decision), (RunState::Proposed, true));
      assert!(fx.server.posts().is_empty());
      assert_eq!(fx.manager.busy_runs(), 0);
  }

  // crates/client/tests/actions.rs, as Task 9's, the daemon started with `--idle-timeout-secs 3`
  // APPENDED to the helper's arguments, and the settings {"url": "https://fixture.invalid/note",
  // "ms": "6000"}; an events stream, opened right after the daemon is ready, holds it while the
  // test sets up, and is dropped right after `slow-note`'s run is approved (its plan, asked for
  // again, then sleeps 6 s while `running`).
  #[tokio::test]
  async fn the_daemon_stays_up_while_a_run_runs() {
      client.approve_action_run(slow.id, slow.plan_digest.as_deref().unwrap()).await.unwrap();
      drop(events);
      tokio::time::sleep(Duration::from_millis(4500)).await;
      assert!(client.health().await.is_ok(), "a running run keeps the daemon up");
      assert_eq!(until_ended(&client, slow.id).await.state, RunState::Failed);
      // then the daemon exits within 10 s: its lockfile is gone
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_actions restart 2>&1 | tail -20`.
- [ ] **Step 3: Recovery, the sweep, shutdown and the daemon's two lines.**
- [ ] **Step 4: The guide.** `## Actions`, "When the daemon stops": the 24 hours, what a restart does to each state (and that `requests_sent` is then an upper bound), that the daemon stays up while a run runs but a signal stops it after its grace, and that a command cut off then may have run part way.
- [ ] **Step 5: Run the full check.** Expected: clean.
- [ ] **Step 6: Commit** — `feat(server): a run awaiting a decision expires after a day, and a restart ends what was in flight`.

---

### Task 11: GitHub's `comment` and `set_state`

**Leaves as it is:** GitHub's syncs and records (`plugins/github/tests/{issues,pulls,branches,repos,errors,manifest}.rs`; `plugin_e2e.rs` (b) unchanged and passing; its `#[ignore]` real-API test (c) gains no action).

**Files:**
- Create: `plugins/github/src/actions.rs`, `plugins/github/tests/actions.rs`
- Modify: `plugins/github/src/lib.rs` (`mod actions;`; `impl Plugin for GitHub` gains the two methods), `plugins/github/src/http.rs` (one write request builder beside `get`, sharing its headers), `plugins/github/plugin.toml` (`contract = 2`; the two `[[actions]]` after the views), `crates/server/tests/plugin_e2e.rs` (`FakeGitHub`: `Seen` gains `method` and `body`, `serve` reads a body by its `Content-Length`, routes may be keyed by method and target; `AtFake` gains the two methods, rewriting a plan's `https://api.github.com` addresses as `Rewriting` does the plugin's own reads; `assert_token_nowhere` covers run answers), `docs/plugins.md` (`## The GitHub plugin`: its actions; `## Not built yet`)

**Interfaces:**
- Consumes: Task 2's contract; Task 9's routes.
- Produces, in `plugin.toml`:
  ```toml
  [[actions]]
  id = "comment"
  label = "Comment"
  effect = "remote"
  applies_to = { resource = ["issue", "pull_request"], scope = "row" }
  inputs = [
    { key = "body", label = "Comment", type = "text", multiline = true, required = true },
  ]

  [[actions]]
  id = "set_state"
  label = "Close or reopen"
  effect = "remote"
  applies_to = { resource = "issue", scope = "row" }
  inputs = [
    { key = "state", label = "State", type = "enum", required = true, values = [
      { value = "open", label = "Open" },
      { value = "completed", label = "Closed as completed" },
      { value = "not_planned", label = "Closed as not planned" },
    ] },
  ]
  ```
- What each plans, the target's `owner/name` (its `repository` value without the `github.com/` prefix, checked as the plugin checks a configured repository) and `number` (a whole number) read from the record's fields (a record without them is `Refused`, `this record names no repository or number`); every request with the plugin's three headers, `Content-Type: application/json` on a write, and `auth` Bearer `token`:
  - `comment`: `POST https://api.github.com/repos/<owner>/<name>/issues/<number>/comments`, body `{"body": <input>}`; summary `Comment on #<number> in <owner>/<name>`; details `["Posted as the account of the GitHub sign-in."]`; no `source_version`, no read.
  - `set_state`: `GET https://api.github.com/repos/<owner>/<name>/issues/<number>` first; `source_version` from its `state` and `state_reason`: `open` when the state is open (also with the reason `reopened`), `closed:<reason>` when it is closed with a string reason, `closed` when it is closed with none; an entry with `pull_request` is `Refused` (`#<number> is a pull request`), one already in the state asked for (`open`; `closed:completed` for completed; `closed:not_planned` for not planned) `Refused` (`#<number> is already <open | closed as completed | closed as not planned>`); then `PATCH` of the same address with `{"state": "open"}` or `{"state": "closed", "state_reason": "completed" | "not_planned"}`; summary `Reopen #<number> in <owner>/<name>` or `Close #<number> in <owner>/<name> as completed` (`as not planned`).
- What each completion makes of GitHub's answer: 201 or 200 is an outcome (`Commented on #<n>` with the comment's `html_url`; `Reopened #<n>` or `Closed #<n> as …` with the issue's), sync `["issue"]` or `["pull_request"]` by the record's resource; 401 `Auth` (`GitHub rejected the token`); 403, 404, 410 and 422 `Refused` with GitHub's `message` (at most 200 characters) after `GitHub refused: `; 409 and 412 `Conflict`; anything else `Http` (`GitHub returned status <n>`). A `message` is read only from a JSON object's string member.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // plugins/github/tests/actions.rs, against `Scripted`
  #[test]
  fn a_comment_is_one_post_of_its_body() {
      let plan = GitHub.plan_action(&Scripted::new(), comment_on("issue", 7, "Looks right.\nShip it.")).unwrap();
      assert_eq!(plan.summary, "Comment on #7 in octo-org/widgets");
      assert_eq!(plan.requests.len(), 1);
      let r = &plan.requests[0];
      assert_eq!((r.method, r.url.as_str()), (HttpMethod::Post, "https://api.github.com/repos/octo-org/widgets/issues/7/comments"));
      assert_eq!(serde_json::from_slice::<Value>(r.body.as_deref().unwrap()).unwrap(), json!({"body": "Looks right.\nShip it."}));
      assert_eq!(r.auth, Some(Auth::Bearer { secret: "token".into() }));
      // the same for a pull_request record; plan.validate() passes; the host saw no request
  }

  #[test]
  fn closing_reads_the_issue_first_and_names_its_state() {
      // GET .../issues/7 answers {"state": "open"}: plan source_version "open", one PATCH with
      // {"state": "closed", "state_reason": "not_planned"}, summary "Close #7 in octo-org/widgets as not planned"
      // {"state": "open", "state_reason": "reopened"} -> source_version "open";
      // {"state": "closed", "state_reason": null} -> "closed"; {"state": "closed", "state_reason": "duplicate"} -> "closed:duplicate"
      // already closed as not planned: Refused("#7 is already closed as not planned")
      // an entry with "pull_request": Refused("#7 is a pull request")
  }

  #[test]
  fn githubs_answer_becomes_the_outcome_or_the_reason() {
      // 201 {"html_url": "https://github.com/octo-org/widgets/issues/7#issuecomment-1"}:
      //   message "Commented on #7", url that address, sync ["issue"]
      // 401 Auth; 403 {"message": "Resource not accessible"} Refused("GitHub refused: Resource not accessible");
      // 410, 422 Refused; 409, 412 Conflict; 502 Http("GitHub returned status 502");
      // an html_url that is not a web address gives no url
  }

  // crates/server/tests/plugin_e2e.rs, through the routes, the fake serving the fixtures
  #[tokio::test]
  async fn a_comment_is_proposed_approved_and_posted_once() {
      // start comment on github.com/octo-org/widgets#1 (issue): proposed; its shown host is the
      // fake's "127.0.0.1:<port>", asserted before anything is approved; the fake saw no POST;
      // approve with the run's plan_digest; done; the fake saw one POST
      // /repos/octo-org/widgets/issues/1/comments with body {"body": "..."} and Authorization
      // "Bearer <token>"; the outcome's url; the issue listing ran again
  }

  #[tokio::test]
  async fn an_issue_closed_meanwhile_is_a_conflict_and_nothing_is_sent() {
      // set_state to completed while GET /repos/octo-org/widgets/issues/1 answers {"state": "open"};
      // then it answers {"state": "closed", "state_reason": "not_planned"}; approve: `conflict`
      // awaiting a decision, the fake saw no PATCH
  }

  #[tokio::test]
  async fn an_issue_closed_meanwhile_as_asked_is_refused_and_nothing_is_sent() {
      // set_state to completed while the issue is open; then it answers {"state": "closed",
      // "state_reason": "completed"}; approve: `refused`, "#1 is already closed as completed",
      // the fake saw no PATCH
  }

  #[tokio::test]
  async fn the_token_is_in_no_answer_event_or_log_of_a_run() { /* assert_token_nowhere after the runs above */ }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-github --test actions 2>&1 | tail -20`.
- [ ] **Step 3: The plugin's actions, its manifest, and the stand-ins' additions.**
- [ ] **Step 4: The guide.** `## The GitHub plugin`: its two actions, what each sends and what each completion makes of GitHub's answer, and that a comment posts as the account of the sign-in in use when it is sent; `## Not built yet`: the "Actions" bullet goes, and in its place: the app's side of actions (the "Changes" tool, the approval sheet, a record's action buttons and their input form, the next plan), agents proposing actions, a monitor's follow-up, and the provider role.
- [ ] **Step 5: Run the full check.** Expected: clean.
- [ ] **Step 6: Commit** — `feat(github): comment on an issue or pull request, and close or reopen an issue`.

---

## After the last task

- The whole-branch review reads the diff against the design's section 4.6, the Review Focus above, the Hard rules on approval, the digest and open runs, and the scan's part 5.
- Packed plugins must be packed again (`cargo plugins pack`) for a daemon of this branch to see GitHub's actions; a pack of this branch on a daemon built before it is refused with `unsupported contract 2 (supported: 1 to 1)`, and GitHub is then absent until both match.
- Nothing is pushed and no pull request is opened until the owner asks.

## Rulings

1. The split into two plans: accepted; the second plan (the app) is written after this one is built.
2. `applies_to.resource` as one kind or a list: accepted.
3. An approved run waiting for a place stays `proposed` with `approved_at`: accepted, with `awaits_decision` (W1) and the `approved=false` filter (S13).
4. At a restart a running run becomes failed and an approved one not yet started becomes cancelled: accepted, with W3's sentences and S24's for a command run.
5. Runs are kept without a count limit, a listing answers at most 200: accepted, with send bodies dropped when a run ends (S14) and a `before=` cursor (S13).
6. The migration number and `PROTOCOL` are set again by the coordinator at the merge, and the plugins are repacked then.

## Applied differently from the rulings

- **A batch approval is all or nothing.** W2 says a missing or stale digest "answers 409 `plan_changed` and approves nothing for that run". One HTTP answer cannot be 409 for one run and 200 for another, so a batch call that names any run it cannot approve (stale digest, or no longer awaiting a decision) answers that refusal and approves none of the runs it names; the client reads the batch again and approves what it then shows. It never approves a run it does not name, as ruled.
- **Task 6 is split in two** (Task 6 plans, proposes and cancels; Task 7 approves and carries out): with W1, W2, W3, W4, S8, S11, S12, S14 and S18 it was too large for one reviewer. The plan has 11 tasks.
- **`approved=true` is accepted beside `approved=false`** (the runs with an approval recorded), so the filter is a plain boolean.
- **`requests_sent` is set back by one when the host refuses a request before anything left it** (`Denied`, `SecretMissing`), so it counts only requests handed to the service, as W3's own wording asks, and Task 9's end-to-end run reads 0.
- **The path-override headers are refused in the daemon's send (and so by `check_request`) but not during a sync**, so every sync of today stays as it is.
