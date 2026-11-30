# Plugin Actions (the Daemon's Side) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A plugin declares actions, and the daemon carries them out: a remote action only after the owner approves exactly what will be sent, a local action (a built-in plugin's command) at once; every run is a stored record with its states, listed and changed through the API and announced as an event. Contract version 2 lets a plugin's code plan an action and read its answers; GitHub gets `comment` and `set_state`.

**Architecture:** The declaration (`[[actions]]`, inputs, a command binding with whole-argument placeholders) is parsed and checked in the contract crate, like every other declaration. Contract 2 adds `plan_action` and `complete_action` to the `Plugin` trait (with default bodies), the dylib envelope and a second WIT world, `plugin-v2`, beside the unchanged contract-1 world. The daemon's plugin manager gains a child module, `manager/actions`, which owns runs end to end: it plans each target, stores the run, waits for approval, plans again and compares, sends the approved requests itself through the HTTP policy, hands the answers to the plugin, and syncs what the outcome names. Runs live in a table of their own; the API adds the run routes and one event. Nothing is added to `AppState`: the routes reach runs through `PluginManager`.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite (bundled), serde; `wasmtime` 51 component bindings (`bindgen!`, its `with` option) and `wit-bindgen` for the guest; `stabby` for the dylib boundary (unchanged). No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`, sections 4.6 ("Actions"), 4.8, 4.9 (contract version 2), 4.10 (routes and events), section 5 (GitHub's `comment` and `set_state`) and plan 3 of section 7. Read 4.6 whole before any task. The guide every task updates is `docs/plugins.md`.

## Scope

This is the FIRST of two plans for the design's plan 3: the daemon's side, complete and usable through the API. In it: the declaration; contract 2 in the contract crate, the plugin host and the daemon; runs, approval, conflicts, batches, the four places per plugin, one run per action and record; the store; the routes, the event and the client's calls; command-fulfilled actions with a fixture command; the 24-hour rule, restarts and idle exit; GitHub's two actions.

The SECOND plan (the app) holds: the "Changes" built-in tool (runs as rows in the bottom pane, by state and plugin); the approval sheet for one run and for a batch (summary, details, each request's method, host, path and body, or the command line; Approve and Cancel; a conflict's new plan); a plugin's actions on a record's detail, the table's selection bar and a tool's toolbar, with the input form (one form renderer for an action's inputs, shared with settings later); notifications from `action_run_updated`. Decision 13 says how the two kinds of action sit on a record.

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
- **An action changes something outside the app only with the owner's approval.** Every run of a remote action waits as `proposed` until approved through the approve route (one run or a batch); on approval the daemon asks for the plan again and sends nothing if it differs. No code path sends a write, or runs a remote action's command, without a recorded approval of exactly that plan. Write methods (`POST`, `PUT`, `PATCH`, `DELETE`) and request bodies are allowed only in the daemon's own send of an approved plan (`CallPurpose::Send`); a plugin's own calls (sync, plan, complete) may only read. A local action's run starts at once: pressing is the decision.
- **The declaration is designed apart from how it is fulfilled.** `[[actions]]` says what an action does (`effect`), what it applies to and what it takes; a command is one binding (`[actions.command]`), plugin code another. No type, error or sentence of the declaration assumes a command.
- **Contract 2 must not break contract 1.** Every plugin that loads today loads and syncs the same; each task names the built behaviour it must leave as it is and the test that holds it. A daemon that loads only contract 1 refuses a contract-2 manifest with its sentence (`plugin.toml is not valid: unsupported contract 2 (supported: 1 to 1)`), which today's daemon already gives.
- **Files another build also edits** (`feat/agent-programs` will most likely merge first): `crates/plugin-protocol/src/manifest.rs` (it adds `[provides.agent]`), `crates/plugin-host/src/commands.rs` (`CommandFinder` overrides, `CommandState::UnknownVersion`), `crates/server/src/plugins/manager.rs` and `manager/status.rs` (`agents.rs`, `PluginStatus::provides`), `crates/core/src/plugin.rs`, `crates/server/src/bin/smithagentsd.rs` (`--agy-bin`, `--codex-bin`), `docs/plugins.md` (a section "Agent providers"). In each: add at the end of what you extend (a struct's fields, an enum's variants, a `match`, an `impl`, a list of checks, a section), and reorder or reformat nothing. Every test of this plan that starts a daemon starts it as the tree's helpers start one (they will pass `--claude-bin`, `--agy-bin` and `--codex-bin`); a new test binary uses the helpers the tree has when its task is built (`feat/remote-runtimes` moves them into `tools/test-support`).

**Tests**
- Tests never run a real `gh`, `claude`, `agy`, `codex`, `mise` or `ssh`, never reach the network beyond loopback (a DNS lookup counts), never capture the screen, open a native dialog or launch the app. Requests go to a loopback server through `HttpPolicy::allow_insecure_loopback`; GitHub's actions are tested against `plugins/github/tests/common` (`Scripted`) and `crates/server/tests/plugin_e2e.rs` (`FakeGitHub`, `AtFake`). Nothing in a test posts a comment or changes an issue anywhere real. Commands are scripts a test writes on a path it passes in (`CommandFinder::new`).
- In a test against the real daemon, a run that reaches its send is stopped before any connection: its request names the `token` secret, which the test gives no value, so the host answers `secret missing: token` before resolving a name.

**The full check**
- From the worktree's root, last before each task's commit, in the foreground with the longest timeout available: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It takes its turn by itself: `GATE BUSY` (exit 75) means run the very same command again at once. Judge it by `cargo test`'s exit 0 and the clippy, fmt and themegen exits, never by pass counts. No test is known to be flaky: a failing test is a real failure until shown otherwise. Three unclean runs in a row: stop and report BLOCKED.
- One commit per task, in the style of `git log` (`feat(protocol): …`, `feat(server): …`), with a body that says what changed and why, ending with the co-author trailer your session gives.

**Numbers**
- Migration: `crates/server/migrations/0009_action_runs.sql`: the next free number on `main` (`0008_intent_origin_kind` is the last at `8b11517`). The coordinator sets it again at the merge; rename the file then.
- `smithagents_core::PROTOCOL` (`crates/core/src/lib.rs`): the number on `main` plus one (7 + 1 = 8 at `8b11517`), which the coordinator sets again after the rebase. Task 4 raises it.
- `CONTRACT_VERSION` 1 → 2 (Task 2); `MIN_CONTRACT_VERSION` stays 1.
- Limits fixed in code (the design's, then this plan's): 32 actions per plugin; an action id `^[a-z][a-z0-9_-]{0,31}$`; 1 to 16 resources in `applies_to`; a selection is 1 to 50 records; 16 inputs per action; a `text` input at most 65,536 bytes; the inputs together at most 256 KiB as compact JSON; 64 command arguments, each 1 to 512 characters; `timeout_secs` 1 to 1800, default 60; `refused_exit` codes 1 to 255, each once; a plan has 1 to 10 requests, a non-blank summary and at most 20 details (each text at most 4 KiB), request bodies at most 1 MiB together, a `source_version` at most 4 KiB; a command's standard output kept up to 256 KiB; at most 4 runs of one plugin `running` at once; a proposal not approved in 24 hours is cancelled; a run's history keeps at most 64 steps (the first and the last 63); a listing gives 1 to 200 runs, default 50.

**Text the daemon shows** (from a plugin, a service, a record or a command)
- Every such text reaches an answer, an event or the store bounded and cleaned by the one rule (`smithagents_plugin_protocol::text`): a plan's summary and each detail as `line(text, 200)`; a target's title `line(title, 200)` (its id is kept exactly as the store holds it, as an item's is, so a client can match it; the app shows it cleaned); an outcome's message and every error through `clean_message` (one line, at most 1 KiB); a request body shown as text only when it is UTF-8 and at most 8 KiB, through `text::keep_lines`, with `hidden_characters: true` when that changed it, else as its size; each command argument shown through `line(arg, 512)`, with `hidden_characters: true` when any argument changed. The log never holds a run's inputs, a body, a record's value, a plan's or an outcome's text, or a secret's value: a run's log line names its id, plugin, action and state only.
- What is stored about a run is bounded as above and never holds a secret's value: a request names its secret by key (`auth`), and the host adds the value only as it sends.

**The daemon's sentences** (exact)

| Code | Status | Message |
|---|---|---|
| `action_not_found` | 404 | `the plugin declares no such action` |
| `invalid_targets` | 400 | one of: `this action applies to one record`, `this action applies to 1 to 50 records`, `this action applies to no record`, `the action does not apply to that resource`, `a record is named twice`, `a record id is empty or longer than 4 KiB` |
| `invalid_inputs` | 400 | `InputError`'s text (Task 1): it names a declared input, never a value or a key the client sent |
| `record_not_found` | 404 | `the plugin has no stored record with that id` (as today) |
| `action_in_progress` | 409 | `a run of this action on one of these records has not ended` |
| `action_run_not_found` | 404 | `no such action run` |
| `action_batch_not_found` | 404 | `no such batch of action runs` |
| `not_approvable` | 409 | `only a proposed run, or a run in conflict that holds a new plan, can be approved` |
| `not_cancellable` | 409 | `only a run that has not started can be cancelled` |
| `plugin_not_found`, `plugin_disabled`, `invalid_settings` | as today | as today |
| `bad_request` | 400 | `unknown run state`, `invalid action run id`, `invalid action batch id` |

A run's `error`, exactly (each ends the run in the state named):
- `the daemon stopped while it ran` (failed; the design's words)
- `the daemon stopped before it ran; nothing was sent` (cancelled)
- `not approved within 24 hours; nothing was sent` (cancelled)
- `the plan changed since it was approved; nothing was sent: approve the new plan or cancel` (conflict, holding the new plan)
- `the record is no longer stored; nothing was sent` (failed)
- `the plugin was turned off before the run started; nothing was sent` (cancelled)
- `request <n> of <m> could not be sent: <the host's reason>` (failed)
- `the service answered <status> to request <n> of <m>` (failed, when the plugin's completion does not refuse or report a conflict)
- `the command's secret <key> did not resolve` (failed)
- `<placeholder> has no value`, `<placeholder> begins with "-", so it could be read as an option`, `<placeholder> holds a NUL or a line break` (failed; the command did not run)
- `the command printed more than 256 KiB` (failed); every other command failure is `CommandRunError`'s own sentence; a missing or too old command is `commands::setup_message`'s.

**Run states** (`RunState`, on the wire in snake case)
```
start, remote:   (plan) ──▶ proposed            a first plan that fails ──▶ failed | refused
start, local:    (plan) ──▶ proposed, approved at once
proposed ──approve──▶ (approved: still proposed, waiting for one of its plugin's four places)
         ──place───▶ running ──▶ done | refused | failed | conflict (final: something was sent)
                     running ──plan again differs──▶ conflict, holding the new plan (approve again, or cancel)
proposed, or conflict holding a new plan ──cancel, or 24 hours──▶ cancelled
daemon start:    running ──▶ failed;  proposed and approved ──▶ cancelled
```

## Review Focus

1. **What is sent is what was approved.** A record a sync changed, new settings, or a remote answer that changed between proposal and approval make the run `conflict` with nothing sent and the new plan shown; approving again sends the new plan once (Task 6 `a_plan_that_changed_since_it_was_proposed_sends_nothing_and_asks_again`; Task 7 `a_changed_record_changes_the_command_line_and_runs_nothing`; Task 10 `an_issue_closed_meanwhile_is_a_conflict_and_nothing_is_sent`).
2. **A run nobody approves, and a daemon that stops.** A proposal is cancelled after 24 hours; at start a `running` run is `failed` (`the daemon stopped while it ran`) and an approved one that never started is `cancelled`; nothing is ever sent twice; the daemon does not exit for idleness while a run is busy (Task 9 `a_proposal_left_24_hours_is_cancelled`, `a_restart_ends_what_was_in_flight_and_sends_nothing_again`, `the_daemon_stays_up_while_a_run_runs`).
3. **A value from a record or an input on a command line.** Each placeholder is one whole argument, never split or joined; a value that begins with `-`, holds a NUL or a line break, or has no value outside a group refuses the run before anything starts; a group with a missing value is left out; a relative directory is the daemon's home (Task 1 `a_value_that_could_be_an_option_or_breaks_a_line_refuses_the_run`; Task 7 `a_value_that_could_be_read_as_an_option_runs_nothing`).
4. **Text from outside, shown back.** A plan's summary, details and body, a command's arguments and output, a service's message and every error reach an answer, an event and the store as one bounded line with no hidden or direction-changing character, a body's hidden characters flagged; no secret value is in an answer, an event, the log or the stored run (Task 6 `text_from_the_plugin_is_shown_bounded_and_clean`, `no_secret_reaches_an_answer_an_event_the_log_or_the_store`; Task 7 `a_commands_message_is_one_clean_line`; Task 10 `the_token_is_in_no_answer_event_or_log_of_a_run`).
5. **Contract 1 unchanged.** Every manifest of today parses to what it did; the contract-1 WIT world is byte for byte the same; a component built for contract 2 still syncs under contract 1; a contract-1 manifest declaring a code-fulfilled action is refused with its sentence; the GitHub plugin, the fixtures and the feedback plugin load and sync as before (Task 1 `a_manifest_without_actions_reads_as_before`; Task 2 `the_contract_1_world_is_unchanged`; Task 3 `a_component_loaded_for_contract_1_carries_out_no_actions`).

## Decisions made while planning

1. **Two plans.** The design's plan 3 does not fit in twelve tasks a reviewer can each take alone; this plan is the daemon's side, and the second is the app's (Scope). Cost if wrong: the "Changes" tool and the approval sheet come one plan later.
2. **`applies_to.resource` is one kind or a list** (`resource = ["issue", "pull_request"]`), so GitHub's one `comment` serves issues and pull requests as section 5 says, under one stable address `github:comment`. A run request names the resource its targets belong to (`resource`; it may be left out when the action applies to one). The design's example (one kind) reads as before. Cost if wrong: one manifest key's form, and GitHub would declare two comment actions.
3. **An approved run that waits for one of its plugin's four places stays `proposed`**, its approval recorded (`approved_by`, `approved_at`), so at most four are `running`, as the design says, and its state list is unchanged. It can still be cancelled. Cost if wrong: a state the app shows as "Approved, waiting".
4. **A conflict found when the plan is asked for again holds the new plan and can be approved again** (the design's "a fresh decision") or cancelled; a conflict the plugin reports after something was sent is final. A run's first plan that fails is recorded `failed` (or `refused`) at once and never proposed, so a batch still answers one run per target.
5. **What a plan's call gets, and what it is compared on.** `plan_action` gets the target record as the store holds it (`ActionRequest::target`, an `Item`), the resource, the checked inputs and the settings with their defaults; on approval the record is read again. Two plans send the same when their requests (method, URL, headers, body, `auth`) and their `source_version` are equal; a summary or detail that changed alone is no conflict.
6. **The answers reach the plugin even after a refusal.** The daemon sends in order and stops at the first transport error or status of 400 or more. After a status it calls `complete_action` with the answers so far (the last being the refusal): `Refused` and `Conflict` keep their meaning, and any other answer makes the run `failed` (`the service answered <status> to request <n> of <m>`). After a transport error it calls nothing and the run fails with the host's reason. An `Auth` answer fails the run and makes the daemon forget the plugin's cached secrets, as a sync's does; the plugin's state is left as it is.
7. **Each planned request is checked against the HTTP policy before it is proposed** (`HostServices::check_request`: host, scheme, port, method, headers, body size, the secret's hosts; nothing resolved, nothing sent), so the owner is never asked to approve what cannot be sent; and a method-override header is refused in every call, since it would make the method shown not the one done. Headers are compared but not shown.
8. **The approval's view of a request** is method, host (with its port when not the scheme's default), path with its query, and the body as text up to 8 KiB (line breaks kept, hidden characters shown as spaces and flagged) or else its size. Inputs are stored as given (they are what is sent) and returned only by `GET /v1/action-runs/{id}`, not in lists or events.
9. **One run at a time per action and record**: a start that names a record with an open run (proposed, approved, running, or in conflict with a new plan) is refused whole, before anything is planned (`action_in_progress`). Cost if wrong: the app filters a selection before it starts.
10. **An action's run is not an agent's turn.** The resource and usage limits never hold it, it does not count toward the limit on agents working at once, and the queue does not wait for it (the design is silent; the brief's rule). A run is carried out by the daemon whose store holds the record, which for several runtimes is the runtime the record came from.
11. **Secrets reach an action as they reach a sync**: a request names a secret by key and the host adds the value as it sends; a command's `env` secrets are resolved by `SecretSource::command_env` before it starts. A secret that does not resolve fails the run naming its key only, never the secrets service's sentence (it can name what `secrets.toml` points at).
12. **The four places are per plugin** and apart from the manager's sync permits; a start plans its targets at most four at a time. A shutdown waits for busy runs within the existing 5-second grace; one cut off then is `failed` at the next start, which for a command means it may have run part way.
13. **On a record's detail the two kinds of action sit apart** (for the second plan): the host actions keep their row as built (`Create an intent from this…`, `Start an agent from this branch…`); the plugin's actions that apply to the record's resource follow in a row of their own, each labelled with the action's label, a remote one ending in `…` because it opens the approval sheet, a local one without, because pressing it is the decision. The selection bar offers `selection` actions; a tool's toolbar offers `resource` actions and the plugin's own.
14. **Retention**: runs are kept; a listing is newest first, at most 200. Each run is bounded (Numbers). Cost if wrong: a later plan adds pruning.
15. **WIT**: the contract-1 world `plugin` stays byte for byte; contract 2 is a second world, `plugin-v2`, in the same package, adding an interface `actions` (its own error variant with `refused` and `conflict`, since adding cases to `plugin-error` would change `sync`'s type for contract-1 components). The host binds the world by the manifest's `contract`; `export_wasm_plugin!` exports `plugin-v2`, and such a component also runs under the contract-1 world (wasmtime looks exports up by name). The dylib entry symbol is unchanged: the envelope gains two calls and two replies.
16. **Default bodies** for `Plugin::plan_action`, `Plugin::complete_action`, `PluginRuntime::plan_action` and `PluginRuntime::complete_action` (`this plugin carries out no actions`), so every plugin and runtime of today compiles and behaves as before.
17. **Idle exit** waits for runs `running` or approved and waiting; an unapproved proposal does not keep the daemon up. At start, an approved run that never started is cancelled, not resumed: an approval is for now, not for whenever the daemon next starts.
18. **An installed plugin whose action has a command binding is refused at discovery** (the design's "refused") with `an installed plugin's action cannot be fulfilled by a command`; today an installed plugin with `[[commands]]` is loaded and held instead, which stays so for plugins without such an action.
19. **A command action's output only gives its message.** The exit code decides the state; with `output = "json"`, a string `message` in the one JSON document is shown, and output that is not one JSON document gives no message.

**Order of building.** 1 to 10, in order.

---

### Task 1: Actions in the manifest

The declaration, its checks and the placeholder rule, in the contract crate. No contract version changes: under contract 1 (this build's only one) an action must have a command binding.

**Leaves as it is:** every manifest that parses today parses to the same `Manifest` with `actions` empty (`crates/plugin-protocol/tests/manifest.rs`, `views.rs`, `fields.rs`, `plugins/github/tests/manifest.rs` unchanged and passing; the new `a_manifest_without_actions_reads_as_before`).

**Files:**
- Create: `crates/plugin-protocol/src/actions.rs`, `crates/plugin-protocol/tests/actions.rs`
- Modify: `crates/plugin-protocol/src/manifest.rs` (field `actions` right after `provides`, `notes` staying last; new `ManifestError` variants at the end of the enum and their `rule()` arms at the end of its match; one call `actions::check_actions(&m)?;` after the `provides.secrets` check in `parse`; the limits test gains the new limited variants), `crates/plugin-protocol/src/lib.rs` (module and re-exports; the "what can change" doc lists the new declaration types), `docs/plugins.md` (a new section `## Actions` after `## Views and filters`: the declaration, its rules and the placeholders; rows in the limits table)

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
      /// Some only for an absolute path: the literal, or the placeholder's value.
      pub fn cwd_for(&self, row: Option<&Item>, inputs: &serde_json::Value) -> Option<String>;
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
  | `BadActionCwd { action }` | `an action's command directory is neither an absolute path nor one placeholder` |
  | `ActionTimeout { action, secs }` | `an action's command timeout is outside 1 to 1800 seconds` |
  | `ActionExitCodes { action }` | `an action's refused exit codes must be 1 to 255, each once` |

- The rules `check_actions` applies, in this order per action: id form and uniqueness; at most 32; the label through `check_text` (`action "<id>" label`); `applies_to`'s resources (1 to 16, declared, each once); inputs (at most 16; key as a field key, `^[a-z][a-z0-9_]{0,63}$`, once; label through `check_text`; type not `ref`; `values` only on an `enum` and an `enum` must list values, each through the field rules; `multiline` only on `text`; `options_from` only on `text` and naming a declared resource); `effect = "local"` without a command is `LocalNeedsCommand`; no command and `m.contract < ACTIONS_CONTRACT` is `ActionNeedsContract`; the binding: its `name` one of `[[commands]]`; at most 64 arguments, each word or group member 1 to 512 characters with no hidden character, no group empty; an argument holding `{` or `}` must be exactly one placeholder: `{row.id}`, `{row.title}`, `{row.url}`, `{row.updated_at}`, `{row.<key>}` of a field every applied resource declares and that is not `tags`, or `{input.<key>}` of an input that is not `tags`; `{row.…}` only in an action of scope `row` or `selection`; `cwd` an absolute path literal or exactly one placeholder; `timeout_secs` 1 to 1800; `refused_exit` codes 1 to 255, each once. `BadInput.why` and `BadActionArgs.why` are fixed sentences of your choosing, one per rule, quoting nothing.
- `check_inputs`: only declared keys (else `Unknown`); a required input present and not null or empty (else `Missing`); `text` a string of at most 65,536 bytes (`TooLong`) holding no `\n`, `\r`, U+0085, U+2028 or U+2029 unless `multiline` (`LineBreak`); `number` finite; `bool`; `datetime` RFC 3339; `enum` one of its listed values (`NotListed`); `tags` at most 50 of at most 128 characters each (`TooLong`); `link` an absolute `http`/`https` URL by `Item.url`'s rule; the whole at most 256 KiB as compact JSON (`TooLarge`). It returns the object of declared keys only. Display: `inputs must be an object`; `an input is not one this action takes`; `input "<key>" is required`; `input "<key>" must be <type name>`; `input "<key>" must be one of its listed values`; `input "<key>" is too long`; `input "<key>" is one line: it may not hold a line break`; `the inputs are larger than 256 KiB`.
- `args_for`: a word without a placeholder as it is; a placeholder becomes exactly one argument, its value never split, joined or read again; a group is left out whole when any of its placeholders has no value; outside a group, no value is `NoValue`. A value: a string as it is (empty is no value); a number as its JSON text (an integral one without `.0`); a bool `true` or `false`; `{row.updated_at}` RFC 3339 in seconds with `Z`; null, absent, an array or an object is no value. A value that begins with `-` is `LeadingDash`; one holding a NUL, `\n`, `\r`, U+0085, U+2028 or U+2029 is `Unsafe`. Display: `<placeholder> has no value`, `<placeholder> begins with "-", so it could be read as an option`, `<placeholder> holds a NUL or a line break`.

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
      // Two manifests no task of this plan gives actions (GitHub's gets them in Task 10).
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
      // text input; an enum input without values; `multiline` on a number; options_from "nope";
      // options_from on a number; the command "nope"; "--area={row.area}"; "{row.nope}";
      // "{row.labels}" (tags); "{input.nope}"; "{row.area}" with scope = "resource"; an empty group;
      // 65 arguments; a 513-character word; a word holding U+200B; cwd = "relative/dir";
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
      assert_eq!(c.cwd_for(Some(&row), &json!({})).as_deref(), Some("/path/to/project"));
      let row = item("e1", json!({"area": "alpha", "task": "", "project_root": "rel/dir"}));
      assert_eq!(c.args_for(Some(&row), &json!({})).unwrap(), ["finish", "--area", "alpha", "--json"]);
      assert_eq!(c.cwd_for(Some(&row), &json!({})), None);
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
- [ ] **Step 5: The guide.** `docs/plugins.md`, new section `## Actions` after `## Views and filters`: the design's declaration example, `effect`, `applies_to` (a kind or a list), the three scopes and an action without `applies_to`, inputs and their checks, the command binding and its placeholders (whole arguments, groups, the three refusals, `cwd`, `timeout_secs`, `refused_exit`, `output`), that a code-fulfilled action needs contract 2, and the refusals; rows for the new limits in `## Limits`.
- [ ] **Step 6: Run the full check.** Expected: clean.
- [ ] **Step 7: Commit** — `feat(protocol): plugins declare actions, with inputs and a command binding`.

---

### Task 2: Contract 2 in the contract crate

**Leaves as it is:** a sync's call, reply and errors on the wire (`crates/plugin-protocol/tests/types.rs` round trips; `src/dylib.rs` tests; `crates/plugin-loader/tests/load.rs`); the contract-1 WIT world, byte for byte (`the_contract_1_world_is_unchanged`); every plugin and runtime of today compiles unchanged except the one `let` in `plugins/fixture-dylib/src/lib.rs` and the one `match` in `run.rs` named below.

**Files:**
- Modify: `crates/plugin-protocol/src/types.rs` (the action types, two `PluginError` variants, the trait's two methods with default bodies), `crates/plugin-protocol/src/envelope.rs` (two calls, two replies), `crates/plugin-protocol/src/dylib.rs` (`PluginHandler` answers all three calls; its tests), `crates/plugin-protocol/src/lib.rs` (`CONTRACT_VERSION = 2`, re-exports, the doc's lists), `crates/plugin-protocol/wit/plugin.wit` (appended: interface `actions`, world `plugin-v2`), `crates/plugin-protocol/src/wasm_guest.rs` (bindings for `plugin-v2`; adapters for the two exports; the macro implements the three), `crates/plugin-protocol/tests/manifest.rs` (contract 2 is supported, 3 is not), `crates/plugin-protocol/tests/actions.rs` (a code-fulfilled action loads under contract 2), `plugins/fixture-dylib/src/lib.rs` (the irrefutable `let PluginCall::Sync { .. } = &call` becomes a `let … else` that hands any other call to the fixture's handler), `crates/server/src/plugins/manager/run.rs` (`effect`'s match: `Refused` and `Conflict` from a sync are failures with back-off, like `Other`), `docs/plugins.md` (`## The contract`)
- Test: `crates/plugin-protocol/tests/types.rs`, `crates/plugin-protocol/src/dylib.rs` (unit), `crates/plugin-protocol/tests/wit.rs` (new)

**Interfaces:**
- Produces:
  ```rust
  // smithagents_plugin_protocol (types.rs)
  pub const MAX_PLAN_REQUESTS: usize = 10;
  pub const MAX_PLAN_DETAILS: usize = 20;
  pub const MAX_PLAN_TEXT_BYTES: usize = 4096;          // the summary, and each detail
  pub const MAX_PLAN_BODY_BYTES: usize = 1024 * 1024;   // every request's body together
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
  // PlanTextTooLong, PlanBodiesTooLarge, SourceVersionTooLong
  // envelope.rs
  PluginCall::PlanAction { call: u64, request: ActionRequest }
  PluginCall::CompleteAction { call: u64, request: ActionRequest, plan: ActionPlan, responses: Vec<HttpResponse> }
  PluginReply::PlanAction(Result<ActionPlan, PluginError>)
  PluginReply::CompleteAction(Result<ActionOutcome, PluginError>)
  pub const CONTRACT_VERSION: u32 = 2;
  ```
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
      // a source_version of 4097 bytes -> SourceVersionTooLong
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
- [ ] **Step 5: The two edits that keep the tree compiling**: `plugins/fixture-dylib/src/lib.rs` and `run.rs`'s `effect`, as Files says.
- [ ] **Step 6: The guide.** `## The contract`: the trait with its two new methods and their defaults, the three action types, `Refused` and `Conflict` (in an action; from a sync they are retried like `Other`), and that contract 2 is needed only for an action fulfilled by code; a plugin built for contract 2 declares `contract = 2`.
- [ ] **Step 7: Run the full check.** Expected: clean.
- [ ] **Step 8: Commit** — `feat(protocol): contract 2: a plugin plans an action and reads its answers`.

---

### Task 3: The host runs contract 2

**Leaves as it is:** every sync on every runtime (`crates/plugin-host/tests/{linked,dylib,wasm}.rs` and `common/conformance.rs` unchanged and passing), the sync's HTTP policy (`crates/plugin-host/tests/http_policy.rs` unchanged and passing), discovery of today's plugins (`crates/server/tests/plugin_discovery.rs`), and a component built for contract 2 loaded by the real daemon under a contract-1 manifest (`crates/client/tests/plugins.rs`, whose `install_plugin` writes `contract = 1`, unchanged and passing).

**Files:**
- Modify: `crates/plugin-host/src/runtime.rs` (two trait methods with default bodies), `crates/plugin-host/src/linked.rs`, `crates/plugin-host/src/dylib.rs` (both calls through the envelope, under the same timeout and stop rule as a sync; one helper for the three calls), `crates/plugin-host/src/wasm.rs` (a second `bindgen!` for `plugin-v2` that reuses the first's `types` and `host` through its `with` option, documented in `wasmtime-51.0.0/src/runtime/component/mod.rs`; `load_with_actions`; a runtime loaded with `load` answers either action call with `CallError::Contract`), `crates/plugin-host/src/services.rs` (`CallPurpose`'s three new variants; `check_request`; `PlannedTarget`), `crates/plugin-host/src/http.rs` (the rules by purpose; a method override refused in every call), `crates/plugin-host/src/lib.rs` (re-exports), `crates/server/src/plugins/discovery.rs` (`load_runtime`: a wasm plugin whose manifest says `contract >= 2` is loaded with `load_with_actions`), `plugins/fixture/src/lib.rs` (the fixture's actions, below), `docs/plugins.md` (`## HTTP policy`, `## Host modes and discovery`)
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
      /// Every check `CallHandle::http` makes for `CallPurpose::Send`, without resolving a secret or sending.
      pub fn check_request(&self, req: &HttpRequest) -> Result<PlannedTarget, HttpError>;
  }
  impl WasmRuntime {
      pub async fn load_with_actions(engine: &WasmEngine, component: &Path, limits: WasmLimits)
          -> Result<WasmRuntime, LoadError>;   // LoadError::Invalid when the component lacks the two exports
  }
  ```
- The HTTP rules by purpose: `Sync`, `Plan` and `Complete` allow `GET` and `HEAD` and no body; `Send` allows every method and a body up to the policy's 1 MiB. `X-HTTP-Method-Override`, `X-HTTP-Method` and `X-Method-Override` are refused in every purpose, also as an `Auth::Header` name. Everything else is as today.
- The fixture plugin's actions (`plugins/fixture/src/lib.rs`), chosen by `req.action`; `url` and `ms` are the fixture's settings, `text` its input; every request names the secret `token`:

  | Action | `plan_action` | `complete_action` |
  |---|---|---|
  | `note` | one `POST` to `url`, body `text`, header `Content-Type: text/plain`; summary `Add a note to <target's title>` (`Add a note` without a target); details `["<n> bytes"]`; no `source_version` | message `noted (<last status>)`, sync `["items"]` |
  | `checked-note` | `GET` `url` first; `source_version` its body as text (lossy, first 64 characters); then as `note` | as `note` |
  | `slow-note` | sleeps `ms` milliseconds, then as `note` | as `note` |
  | `loud` | summary `"Add\u{202e} a note\nnow"`, one detail `"zero\u{200b}width"`, one `POST` to `url` with body `"a\u{200b}b"`, and an outcome message of 10 KiB of `"x\u{1b}[31m"` | that message |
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
  async fn the_daemons_send_may_write_with_a_body_but_never_override_its_method() {
      // CallPurpose::Send: POST with a body reaches the server with the bearer token;
      // X-HTTP-Method-Override: DELETE is denied in Send, Plan and Sync alike, as a header and as an Auth::Header name
  }
  #[test]
  fn check_request_names_host_and_path_and_refuses_what_a_send_would() {
      // https://api.example.com/repos/x?y=1 -> PlannedTarget { host: "api.example.com", path: "/repos/x?y=1" }
      // an undeclared host, http on a public name, port 8443, a Cookie header, a secret not allowed
      // for the host, a body of 1 MiB + 1: each Err(HttpError::Denied { .. }); nothing resolved, nothing sent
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
- [ ] **Step 5: The guide.** `## HTTP policy`: the four kinds of call and what each may send, and the method overrides; `## Host modes and discovery`: a wasm plugin is bound to the world its `contract` names, and a contract-2 component must export the two action functions.
- [ ] **Step 6: Run the full check.** Expected: clean.
- [ ] **Step 7: Commit** — `feat(host): plugins plan actions and read answers in every host mode`.

---

### Task 4: Runs on the wire, and actions in a plugin's status

**Leaves as it is:** a status from an older daemon still reads (`crates/core/src/plugin.rs` `a_status_from_an_older_daemon_still_reads_and_round_trips`), events keep their shapes (`crates/core/src/event.rs` tests), the app's model ignores the new event.

**Files:**
- Create: `crates/core/src/action.rs`
- Modify: `crates/core/src/ids.rs` (`ActionRunId`, `ActionBatchId`, at the end), `crates/core/src/lib.rs` (`pub mod action;`; `PROTOCOL` plus one, its doc gaining `8: plugin actions: their routes, a plugin's actions in its status and the catalog, and the event action_run_updated.`), `crates/core/src/plugin.rs` (`PluginStatus::actions` and `CatalogPlugin::actions` at the end of each, `#[serde(default)]`; `for_event` drops it; `apply_event` keeps the held one), `crates/core/src/event.rs` (`EventKind::ActionRunUpdated(ActionRun)` at the end, `"action_run_updated"`, `TYPES` of 12), `crates/server/src/plugins/manager/status.rs` (`actions` filled, at the end of the literal), `crates/server/src/plugins/manager.rs` (the catalog's `actions`), `crates/app/src/model.rs` (the new event changes nothing yet: one more arm beside `SecretsUpdated`), the struct literals that must name the new field: `crates/core/src/event.rs` (test `plugin_status`), `crates/app/tests/common/tools.rs` (two, `actions: Vec::new()`)
- Test: `crates/core/src/action.rs` (unit), `crates/core/src/plugin.rs`, `crates/core/src/event.rs`, `crates/server/tests/plugin_api.rs`

**Interfaces:**
- Produces (`smithagents_core::action`; every type `Debug, Clone, PartialEq, Serialize, Deserialize`):
  ```rust
  pub struct ActionInfo { pub id: String, pub label: String, pub effect: String,          // "remote" | "local"
      pub applies_to: Option<AppliesToInfo>, pub inputs: Vec<InputInfo> }
  pub struct AppliesToInfo { pub resources: Vec<String>, pub scope: String }          // "row" | "selection" | "resource"
  pub struct InputInfo { pub key: String, pub label: String, #[serde(rename = "type")] pub ty: String,
      pub multiline: bool, pub required: bool, pub values: Vec<EnumValueInfo>, pub options_from: Option<String> }
  #[serde(rename_all = "snake_case")]
  pub enum RunState { Proposed, Running, Done, Refused, Failed, Conflict, Cancelled }
  impl RunState { pub fn name(self) -> &'static str; pub fn parse(s: &str) -> Option<RunState>; pub fn ended(self) -> bool; }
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
  pub struct PlannedRequest { pub method: String, pub host: String, pub path: String, pub body: Option<RequestBody> }
  #[serde(tag = "kind", rename_all = "snake_case")]
  pub enum RequestBody { Text { text: String, hidden_characters: bool }, Bytes { size: u64 } }
  pub struct RunOutcome { pub message: Option<String>, pub url: Option<String> }
  pub struct ActionRun {
      pub id: ActionRunId, pub batch_id: ActionBatchId, pub plugin_id: String,
      pub action: String, pub label: String, pub effect: String,
      pub resource: Option<String>, pub target: Option<RunTarget>,
      pub state: RunState, pub plan: Option<RunPlan>,
      pub proposed_by: Actor, pub proposed_at: DateTime<Utc>,
      pub approved_by: Option<Actor>, pub approved_at: Option<DateTime<Utc>>,
      pub requests_sent: u32, pub outcome: Option<RunOutcome>, pub error: Option<String>,
      pub history: Vec<RunStep>, pub updated_at: DateTime<Utc>,
      /// Only in `GET /v1/action-runs/{id}`.
      #[serde(default, skip_serializing_if = "Option::is_none")] pub inputs: Option<serde_json::Value>,
  }
  pub struct StartRunsRequest { #[serde(default)] pub resource: Option<String>,
      #[serde(default)] pub targets: Vec<String>, #[serde(default = "empty_object")] pub inputs: serde_json::Value }
  pub struct ActionBatch { pub id: ActionBatchId, pub runs: Vec<ActionRun> }
  /// A listing's query; `limit` is clamped to 1 to 200, 50 when absent.
  #[derive(Default)] pub struct RunFilter { pub state: Option<RunState>, pub plugin: Option<String>,
      pub batch: Option<ActionBatchId>, pub limit: Option<u32> }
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
      let run = proposed_run();   // plan Requests with one POST, body Text "hello"
      let v = serde_json::to_value(&run).unwrap();
      assert_eq!(v["state"], "proposed");
      assert_eq!(v["plan"]["kind"], "requests");
      assert_eq!(v["plan"]["requests"][0]["body"], json!({"kind": "text", "text": "hello", "hidden_characters": false}));
      assert!(v.get("inputs").is_none(), "inputs only when a run is read alone");
      assert_eq!(serde_json::from_value::<ActionRun>(v).unwrap(), run);
      // a Command plan, a Bytes body, and inputs Some(..) each read back equal
      assert_eq!(RunState::parse("conflict"), Some(RunState::Conflict));
      assert_eq!(RunState::parse("Conflict"), None);
      assert!(RunState::Done.ended() && !RunState::Proposed.ended() && !RunState::Conflict.ended());
  }

  #[test]
  fn a_start_request_needs_no_more_than_its_targets() {
      let req: StartRunsRequest = serde_json::from_value(json!({"targets": ["a"]})).unwrap();
      assert_eq!((req.resource, req.inputs), (None, json!({})));
  }

  // crates/core/src/plugin.rs: the older-daemon status reads with `actions` empty; for_event drops
  // `actions`; apply_event keeps the held ones (declared_status gains one ActionInfo)

  // crates/core/src/event.rs: TYPES has 12 entries and "action_run_updated" round trips

  // crates/server/tests/plugin_api.rs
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
- Consumes: Task 2's `ActionPlan`, Task 4's `ActionRun`, `RunState`, `RunFilter`, the ids.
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
      /// Replaces the stored run of `run.run.id`; `Conflict` when there is none.
      pub async fn save_action_run(&self, run: &RunRecord) -> Result<(), StoreError>;
      pub async fn action_run(&self, id: ActionRunId) -> Result<Option<RunRecord>, StoreError>;
      /// Newest proposal first, ties by id; `filter.limit` clamped to 1..=200, 50 when absent.
      pub async fn action_runs(&self, filter: &RunFilter) -> Result<Vec<RunRecord>, StoreError>;
      /// Every run `proposed`, `running` or `conflict`, oldest first.
      pub async fn open_action_runs(&self) -> Result<Vec<RunRecord>, StoreError>;
  }
  ```
- The migration, exactly:
  ```sql
  -- Runs of plugin actions. run_json is the whole record (what the API shows,
  -- the inputs and what is sent); the other columns are kept for the queries.
  CREATE TABLE action_runs (
      id          TEXT PRIMARY KEY NOT NULL,
      batch_id    TEXT NOT NULL,
      plugin_id   TEXT NOT NULL,
      action      TEXT NOT NULL,
      resource    TEXT,
      target      TEXT,
      state       TEXT NOT NULL,
      proposed_at TEXT NOT NULL,
      updated_at  TEXT NOT NULL,
      run_json    TEXT NOT NULL
  );
  CREATE INDEX action_runs_state  ON action_runs (state, proposed_at);
  CREATE INDEX action_runs_plugin ON action_runs (plugin_id, proposed_at);
  CREATE INDEX action_runs_batch  ON action_runs (batch_id);
  ```
- A row whose `run_json` cannot be read is left out of `action_runs` and `open_action_runs`, logged once with its id (never its text), and `action_run` reads it as `None`: one broken row never fails a listing or the daemon's start.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/store/action_runs.rs
  #[tokio::test]
  async fn a_run_is_stored_whole_and_read_back() {
      let store = Store::open_in_memory().await.unwrap();
      let run = record("fixture", RunState::Proposed, at(1));   // a Requests plan whose body is 3 bytes
      store.insert_action_runs(&[run.clone()]).await.unwrap();
      assert_eq!(store.action_run(run.run.id).await.unwrap(), Some(run.clone()));
      let mut later = run.clone(); later.run.state = RunState::Done;
      store.save_action_run(&later).await.unwrap();
      assert_eq!(store.action_run(run.run.id).await.unwrap().unwrap().run.state, RunState::Done);
      assert!(matches!(store.save_action_run(&record("x", RunState::Done, at(2))).await, Err(StoreError::Conflict(_))));
  }

  #[tokio::test]
  async fn a_listing_is_newest_first_filtered_and_capped() {
      // 205 runs of two plugins, states mixed, three batches
      assert_eq!(store.action_runs(&RunFilter::default()).await.unwrap().len(), 50);
      assert_eq!(store.action_runs(&RunFilter { limit: Some(1000), ..Default::default() }).await.unwrap().len(), 200);
      // filters by state, plugin and batch, alone and together; the order is proposed_at descending, then id
  }

  #[tokio::test]
  async fn open_runs_are_the_proposed_running_and_conflicted_ones() { /* oldest first */ }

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

### Task 6: Runs of an action fulfilled by code

The manager plans, proposes, waits for approval, plans again, sends, completes and syncs. Command bindings come in Task 7, the routes in Task 8, the 24-hour rule and restarts in Task 9.

**Leaves as it is:** syncs and their scheduling (`crates/server/tests/plugin_manager.rs`, `plugin_api.rs`, `plugin_e2e.rs` unchanged and passing).

**Files:**
- Create: `crates/server/src/plugins/manager/actions.rs` (the state, the public calls, claims and places), `crates/server/src/plugins/manager/actions/plan.rs` (checking a start, planning one target, the shown plan), `crates/server/src/plugins/manager/actions/carry.rs` (carrying out an approved run), `crates/server/tests/plugin_actions.rs`
- Modify: `crates/server/src/plugins/manager.rs` (`mod actions;` after `mod status;`; `Inner` gains `actions: actions::ActionsState` at its end, built in `launch` from the plugin ids and the open runs the store holds; `ManagerError`'s new variants and their `Debug` arms, at the ends; `Inner::request_sync(plugin, kind)` sets a declared resource's `forced` even while it syncs and wakes the scheduler), `crates/server/src/api.rs` (`From<ManagerError>`'s new arms, with the codes of Global Constraints: the routes that reach them come in Task 8), `crates/server/Cargo.toml` (`[[test]] name = "plugin_actions"`, `required-features = ["test-util"]`), `docs/plugins.md` (`## Actions`: "Runs and approval")

**Interfaces:**
- Consumes: Task 1's `ActionDecl::check_inputs`; Task 2's `ActionRequest`, `ActionPlan::{validate, sends_the_same}`; Task 3's `PluginRuntime::{plan_action, complete_action}`, `CallPurpose::{Plan, Complete, Send}`, `HostServices::check_request`; Task 4's types; Task 5's store calls; `clean_message`, `text::{line, keep_lines, hidden}`, `settings::effective`, `Store::get_item`.
- Produces:
  ```rust
  // server::plugins (PluginManager)
  pub async fn start_runs(&self, id: &str, action: &str, req: StartRunsRequest) -> Result<ActionBatch, ManagerError>;
  pub async fn approve_run(&self, run: ActionRunId) -> Result<ActionRun, ManagerError>;
  pub async fn cancel_run(&self, run: ActionRunId) -> Result<ActionRun, ManagerError>;
  pub async fn approve_batch(&self, batch: ActionBatchId) -> Result<ActionBatch, ManagerError>;
  pub async fn cancel_batch(&self, batch: ActionBatchId) -> Result<ActionBatch, ManagerError>;
  pub async fn action_runs(&self, filter: &RunFilter) -> Result<Vec<ActionRun>, ManagerError>;
  /// With its inputs.
  pub async fn action_run(&self, run: ActionRunId) -> Result<ActionRun, ManagerError>;
  /// Runs approved and not ended: waiting for a place or running.
  pub fn busy_runs(&self) -> usize;
  #[cfg(feature = "test-util")] pub async fn settle_runs(&self);   // until busy_runs() is 0
  ManagerError::{UnknownAction, InvalidTargets(&'static str), InvalidInputs(String), ActionInProgress,
                 UnknownRun, UnknownBatch, NotApprovable, NotCancellable}
  // internal, extended by Tasks 7 and 9
  pub(super) struct ActionsState { /* claims: Mutex<HashMap<ClaimKey, ActionRunId>>,
      places: HashMap<String, Arc<Semaphore>> (4 each), busy: watch::Sender<usize>,
      transitions: tokio::sync::Mutex<()> */ }
  pub(super) enum Planned { Plan { send: PlanToSend, shown: RunPlan }, Refused(String), Failed(String) }
  pub(super) async fn plan_target(inner: &Inner, plugin: &Managed, decl: &ActionDecl, resource: Option<&str>,
                                  target: Option<&ResourceItem>, inputs: &Value, settings: &Value) -> Planned;
  pub(super) async fn carry_out(inner: Arc<Inner>, run: ActionRunId);
  ```
- **Starting.** In this order, each refusal before anything is planned or stored: the plugin (`UnknownPlugin`) and the action (`UnknownAction`); the plugin usable as for `sync_now` (loaded, allowed to run, enabled, not stopped, not shutting down: `Disabled`) and its settings valid (`InvalidSettings`); the targets for the scope (Global Constraints' `invalid_targets` sentences: `row` exactly one, `selection` 1 to 50, `resource` scope and an action without `applies_to` none; `resource` one of `applies_to`'s, and may be left out when it names one; no id twice; each 1 to 4096 bytes); the inputs (`check_inputs`, then each `options_from` value must be a stored record of its resource: `InvalidInputs`); each target stored (`UnknownRecord`); each (plugin, action, resource, target) not claimed by an open run (`ActionInProgress`), all claimed at once or none. Then every target is planned, at most four at a time, in order: a plan is validated, and each of its requests must pass `check_request` (else the run is `failed`: `request <n> of <m> could not be sent: <reason>`). `Refused` from the plugin makes the run `refused`; `Auth` makes it `failed` and forgets the plugin's cached secrets; any other error `failed`, its text through `clean_message`. A remote run with a plan is `proposed`; a run that ended releases its claim. All runs of the request share one batch id, are stored in one transaction, then published as `action_run_updated`, one event per run, and answered in target order. A start runs to its end even when its caller goes away (the route runs it detached, Task 8).
- **Approving.** Approvable: `proposed` without an approval, or `conflict` holding a plan with nothing sent; else `NotApprovable`. The plugin must be usable (`Disabled`). The approval is recorded (`approved_by: User`, `approved_at`, a step), saved and published, `busy_runs` counts it, and `carry_out` is spawned; the answer is the run as it then is. A batch approves each of its runs that is approvable, in order, and leaves the others.
- **Carrying out** (`carry_out`): wait for one of the plugin's four places (FIFO); read the run again: cancelled meanwhile, it stops; the plugin no longer usable, it is `cancelled` (`the plugin was turned off before the run started; nothing was sent`); else `running` (saved, published). Read the target again (gone: `failed`, `the record is no longer stored; nothing was sent`) and plan again with the settings now. Not `sends_the_same`: `conflict` holding the new plan, approval cleared, error `the plan changed since it was approved; nothing was sent: approve the new plan or cancel`, claim kept. Same: send the approved requests in order on one `begin_call(CallPurpose::Send)`, saving `requests_sent` after each; stop at the first error or status of 400 or more; then Decision 6. `done` keeps the outcome's message (`clean_message`, `None` when blank) and its URL when it is a web address by `Item.url`'s rule, and asks for a sync of each resource the outcome names that the plugin declares (`request_sync`; others are left). Every ending is saved and published, releases the claim (but for a conflict that holds a plan), the place and `busy_runs`, and is logged with the run's id, plugin, action and state only.
- **Cancelling.** Cancellable: `proposed` (approved or not) or `conflict` holding a plan with nothing sent; else `NotCancellable`. It becomes `cancelled` with no error, its claim released. A batch cancels each of its runs that is cancellable.
- **One change at a time.** Every read-change-save of a run's state holds `transitions` (never across a call into the plugin, a request or a command), so two approvals of one run carry it out once.
- **History** gains a step for each state and for an approval, keeping at most 64 (the first and the last 63); `updated_at` is the last change.
- **The shown plan** (`RunPlan::Requests`): summary `line(summary, 200)`, each detail `line(detail, 200)`, each request's method, `check_request`'s host and path, and its body by Decision 8. The target is shown as `RunTarget { id, title: line(title, 200) }`.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/plugin_actions.rs`. Its fixture: a `Store::open_in_memory`, an `EventBus`, the manager started with `ManagerConfig { http: HttpPolicy { allow_insecure_loopback: true, .. }, commands: CommandFinder::new(vec![<an empty scratch folder>]), .. }`, `StaticSecrets` giving the fixture's `token` the value `s3cr3t-action-value`, and one plugin `fixture` (contract 2, `in-process`, hosts `["fixture.invalid"]`, the secret `token`, settings `url` and `ms`, the resource `items`) over a `LinkedRuntime` of a `Counting` wrapper of `smithagents_plugin_fixture::Fixture` that counts syncs. Its actions, all remote on `items`, input `text` (text, multiline, required): `note` with scope `selection`; `checked-note`, `loud`, `refuse`, `conflict`, `write-in-plan`, `too-many`, `slow-note`, `panic` with scope `row`; and `list-note` with scope `resource`, used only by a refusal and never planned. A loopback server (axum on `127.0.0.1:0`, like the plugin host tests' `TestServer`) records each request's method, path, body and `Authorization`, answers `201 {}` unless the test set a status and body for a method and path, and can hold every `POST` until the test releases it. The settings are `{"url": "<server>/note", "ms": "300"}`; items are synced first (`sync_now`, `run_due`). Captured logging as `plugin_e2e.rs`'s `captured_log`.

  ```rust
  #[tokio::test]
  async fn a_remote_action_is_proposed_with_its_plan_and_sends_nothing_until_approved() {
      let fx = fixture().await;
      let batch = fx.start("checked-note", &["item-1"], json!({"text": "hello"})).await.unwrap();
      let run = &batch.runs[0];
      assert_eq!((run.state, run.batch_id), (RunState::Proposed, batch.id));
      let Some(RunPlan::Requests { summary, requests, .. }) = &run.plan else { panic!("{run:?}") };
      assert_eq!(summary, "Add a note to Item item-1");
      assert_eq!((requests[0].method.as_str(), requests[0].path.as_str()), ("POST", "/note"));
      assert_eq!(requests[0].host, fx.server.host());   // "127.0.0.1:<port>"
      assert_eq!(requests[0].body, Some(RequestBody::Text { text: "hello".into(), hidden_characters: false }));
      assert_eq!(fx.server.methods(), ["GET"], "the plan's read, and no write");
      assert!(matches!(fx.events().last(), Some(EventKind::ActionRunUpdated(r)) if r.id == run.id && r.inputs.is_none()));
  }

  #[tokio::test]
  async fn approving_sends_what_was_proposed_then_completes_and_syncs() {
      let run = fx.start("checked-note", &["item-1"], json!({"text": "hello"})).await.unwrap().runs.remove(0);
      let syncs = fx.syncs();
      fx.manager.approve_run(run.id).await.unwrap();
      fx.manager.settle_runs().await;
      let done = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!(done.state, RunState::Done);
      assert_eq!(done.outcome.unwrap().message.as_deref(), Some("noted (201)"));
      assert_eq!((done.requests_sent, done.approved_by), (1, Some(Actor::User)));
      assert_eq!(steps(&done), [StepKind::Proposed, StepKind::Approved, StepKind::Running, StepKind::Done]);
      assert_eq!(done.inputs, Some(json!({"text": "hello"})));
      assert_eq!(fx.server.posts(), [("/note".into(), b"hello".to_vec(), Some("Bearer s3cr3t-action-value".into()))]);
      fx.manager.run_due().await;
      assert_eq!(fx.syncs(), syncs + 1, "the outcome named items");
  }

  #[tokio::test]
  async fn a_plan_that_changed_since_it_was_proposed_sends_nothing_and_asks_again() {
      fx.server.answer("GET", "/note", 200, "v1");
      let run = fx.start("checked-note", ..).await.unwrap().runs.remove(0);
      fx.server.answer("GET", "/note", 200, "v2");
      fx.manager.approve_run(run.id).await.unwrap();
      fx.manager.settle_runs().await;
      let conflict = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!(conflict.state, RunState::Conflict);
      assert_eq!(conflict.error.as_deref(), Some("the plan changed since it was approved; nothing was sent: approve the new plan or cancel"));
      assert_eq!((conflict.approved_at, conflict.requests_sent), (None, 0));
      assert!(fx.server.posts().is_empty());
      fx.manager.approve_run(run.id).await.unwrap();
      fx.manager.settle_runs().await;
      assert_eq!(fx.manager.action_run(run.id).await.unwrap().state, RunState::Done);
      assert_eq!(fx.server.posts().len(), 1);
      // the same with new settings between proposal and approval (another `url`): a conflict
      // whose new plan names the new address, and nothing sent
  }

  #[tokio::test]
  async fn each_way_a_run_can_end() {
      // refuse: the start answers it `refused`, error "the fixture refuses", never proposed
      // too-many: `failed`, the contract's sentence; panic: `failed`; write-in-plan: `failed`, the
      //   host's refusal; the server saw no POST for any of them
      // conflict: approved -> `conflict`, error "the fixture saw a conflict", requests_sent 1; then
      //   approve_run -> Err(NotApprovable) and cancel_run -> Err(NotCancellable)
      // a POST answered 500: `failed`, error "the service answered 500 to request 1 of 1"
      // the server answering 401 to the POST: the run is `failed` (the fixture's completion answers
      //   Ok, so Decision 6's sentence) and the plugin's status is unchanged
  }

  #[tokio::test]
  async fn a_batch_is_planned_per_record_and_approved_in_one_decision_four_at_a_time() {
      fx.server.hold_posts();
      let ids = ["item-1", "item-2", "item-3", "item-4", "item-5", "item-6"];
      let batch = fx.start("note", &ids, json!({"text": "n"})).await.unwrap();
      assert_eq!(batch.runs.iter().map(|r| r.target.as_ref().unwrap().id.as_str()).collect::<Vec<_>>(), ids);
      let after = fx.manager.approve_batch(batch.id).await.unwrap();
      assert!(after.runs.iter().all(|r| r.approved_at.is_some()));
      // until four requests are held at the server:
      assert_eq!(fx.in_state(RunState::Running).await, 4);
      assert_eq!(fx.in_state(RunState::Proposed).await, 2, "approved, waiting for a place");
      assert_eq!(fx.manager.busy_runs(), 6);
      fx.server.release_posts();
      fx.manager.settle_runs().await;
      assert_eq!(fx.in_state(RunState::Done).await, 6);
      assert_eq!(fx.server.posts().len(), 6);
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
  async fn a_start_is_refused_before_anything_is_planned() {
      // each refusal of Global Constraints' table that a start can give, by its variant and text:
      // UnknownAction; InvalidTargets for 2 targets of a row action, 51 of `note`, a target given to
      // `list-note`, resource "nope", ["item-1", "item-1"], ""; UnknownRecord;
      // InvalidInputs for {} ("input \"text\" is required") and {"text": "x", "other": 1}
      // ("an input is not one this action takes"); Disabled when the plugin is disabled;
      // InvalidSettings when the stored settings no longer validate. No run is stored for any.
  }

  #[tokio::test]
  async fn a_cancelled_run_sends_nothing() {
      // four `slow-note` runs approved hold the places; a fifth approved waits; cancel_run(fifth)
      // -> `cancelled`, error None; settle: the fifth's request never reached the server
  }

  #[tokio::test]
  async fn text_from_the_plugin_is_shown_bounded_and_clean() {
      let run = fx.start("loud", &["item-1"], ..).await.unwrap().runs.remove(0);
      let Some(RunPlan::Requests { summary, details, requests }) = &run.plan else { panic!() };
      assert_eq!((summary.as_str(), details.as_slice()), ("Add a note now", &["zero width".to_string()][..]));
      assert_eq!(requests[0].body, Some(RequestBody::Text { text: "a b".into(), hidden_characters: true }));
      // approved and done: its outcome message is at most 1 KiB, one line, no control character
      // a body of 8 KiB + 1 is RequestBody::Bytes { size: 8193 }
  }

  #[tokio::test]
  async fn no_secret_reaches_an_answer_an_event_the_log_or_the_store() {
      // a checked-note run approved and done, and a run failed by 401:
      for text in [answers, events, captured_log, stored run_json of each run] {
          assert!(!text.contains("s3cr3t-action-value"), "{text}");
      }
      // while the server did receive it in the Authorization header
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_actions 2>&1 | tail -20`. Expected: no method `start_runs`.
- [ ] **Step 3: The state, starting and planning**, as under Interfaces. `launch` builds the places from the plugin ids and the claims from `open_action_runs`.
- [ ] **Step 4: Approving, carrying out, cancelling, batches.**
- [ ] **Step 5: The error mapping in `api.rs`**, by Global Constraints' table.
- [ ] **Step 6: The guide.** `## Actions`, "Runs and approval": the states (the diagram of Global Constraints), what the approval shows, that what is sent is what was approved, batches, the four places, one run per action and record, the outcome and the sync it asks for, and Decision 6.
- [ ] **Step 7: Run the full check.** Expected: clean.
- [ ] **Step 8: Commit** — `feat(server): runs of plugin actions: proposal, approval, conflict and the send`.

---

### Task 7: Actions fulfilled by a command

**Leaves as it is:** every command the daemon runs today (`crates/plugin-host/tests/commands.rs` unchanged and passing: 64 KiB of output, the first line, a non-zero exit as `Failed`); an installed plugin with `[[commands]]` and no such action still loads and is held (`plugin_manager.rs`, `plugin_discovery.rs`).

**Files:**
- Create: `crates/server/src/plugins/manager/actions/command.rs`
- Modify: `crates/plugin-host/src/secrets.rs` (`Stdout` gains a byte limit and a judgement of the exit status, each with a default that is today's behaviour; `run_command` uses them), `crates/plugin-host/src/commands.rs` (`ActionOutput` after `CommandRunError`; `run_action` at the end of `impl CommandFinder`), `crates/plugin-host/src/lib.rs`, `crates/server/src/plugins/manager/actions/plan.rs` and `carry.rs` (the command branch), `crates/server/src/plugins/manager.rs` (`ManagerConfig::home` at the end, `None` by default), `crates/server/src/plugins/discovery.rs` (`check_dir` refuses an installed plugin whose action has a command binding), `docs/plugins.md` (`## Commands`: an action's command)
- Test: `crates/plugin-host/tests/commands.rs`, `crates/server/tests/plugin_actions.rs`, `crates/server/tests/plugin_discovery.rs`

**Interfaces:**
- Consumes: Task 1's `ActionCommand::{args_for, cwd_for}`, `CommandOutput`; Task 6's `Planned`, `plan_target`, `carry_out`; `SecretSource::command_env`; `CommandFinder::check`; `commands::{missing_command, setup_message}`.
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
- **Planning a command binding** (no plugin call): `args_for(target, inputs)` (an `ArgError` makes the run `failed` with its text and nothing runs) and `cwd_for` (an absolute path, else `ManagerConfig::home`, else `/`); the shown plan is `RunPlan::Command` with the command's name as the program, each argument `line(arg, 512)`, the directory, and `hidden_characters`. A **local** action's run is `proposed` and approved in the same moment (`approved_by: User`, `approved_at` its proposal time) and carried out at once (`carry_out`, the same places); a **remote** one is proposed and waits for approval like a code-fulfilled run, its command line being what is approved.
- **Carrying out a command:** as Task 6 to `running`; a remote command action resolves its arguments and directory again from the record read again and compares them with the approved ones (different: `conflict` holding the new command line, as Task 6); then `CommandFinder::check` (missing or too old: `failed`, `setup_message` of it), the `env` secrets (`command_env`; one that does not resolve: `failed`, `the command's secret <key> did not resolve`), then `run_action` with `timeout_secs`. Exit 0 is `done`; a `refused_exit` code is `refused`; any other exit or a signal is `failed` (`CommandRunError::Failed`'s sentence); `TooMuchOutput` is `failed` (`the command printed more than 256 KiB`); any other `CommandRunError` its own sentence. With `output = "json"` and output that is one JSON document holding a string `message`, that message (`clean_message`) is the outcome's message when done, and the error when refused or failed. After `done` the daemon asks for a sync of the run's resource.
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
      assert!(run.approved_at.is_some(), "pressing is the decision");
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
      // option", and the command wrote nothing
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
      // promote on effort-1: proposed, plan Command { program: "work", args: ["promote", "alpha beta"], .. };
      // the record's area becomes "gamma" and is synced; approve: `conflict`, plan args ["promote", "gamma"],
      // the command wrote nothing; approve again: done, args ["promote", "gamma"]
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
- [ ] **Step 5: The guide.** `## Commands`, a paragraph "An action's command": how it is found and run (as every command), the placeholders and their refusals, the directory, the timeout, the exit codes, the output and its message, that a local action runs at once and a remote one waits for approval of its command line, and that an installed plugin cannot have one.
- [ ] **Step 6: Run the full check.** Expected: clean.
- [ ] **Step 7: Commit** — `feat(server): actions fulfilled by a built-in plugin's command`.

---

### Task 8: The routes and the client

**Leaves as it is:** every route of today and its token (`crates/server/tests/route_tokens.rs` reads the new routes from `routes()` and must pass; `api.rs`, `plugin_api.rs` unchanged and passing).

**Files:**
- Modify: `crates/server/src/api.rs` (the routes, at the end of the plugin routes in `routes()`; their handlers), `crates/client/src/api.rs` (the calls, after the plugin calls), `docs/plugins.md` (`## The API`: the rows and the event)
- Create: `crates/client/tests/actions.rs`
- Test: `crates/server/tests/plugin_actions.rs` (through the router), `crates/client/tests/actions.rs`

**Interfaces:**
- Consumes: Task 6's `PluginManager` calls; Task 4's types.
- Produces (routes; every answer JSON):

  | Route | Answer |
  |---|---|
  | `POST /v1/plugins/{id}/actions/{action}/runs` with `StartRunsRequest` | 200 `ActionBatch` (run detached) |
  | `POST /v1/action-runs/{id}/approve`, `.../cancel` | 200 `ActionRun` |
  | `POST /v1/action-batches/{id}/approve`, `.../cancel` | 200 `ActionBatch` |
  | `GET /v1/action-runs?state=&plugin=&batch=&limit=` | 200 `[ActionRun]`, without inputs |
  | `GET /v1/action-runs/{id}` | 200 `ActionRun` with its inputs |

  The query is read by hand: an unknown `state` is `bad_request` `unknown run state`, a `batch` that is not an id `invalid action batch id`; neither repeats what was sent. Events: `action_run_updated`.
  ```rust
  // smithagents_client::Client
  pub async fn start_action_runs(&self, plugin: &str, action: &str, req: &StartRunsRequest) -> Result<ActionBatch, ClientError>;
  pub async fn approve_action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError>;
  pub async fn cancel_action_run(&self, id: ActionRunId) -> Result<ActionRun, ClientError>;
  pub async fn approve_action_batch(&self, id: ActionBatchId) -> Result<ActionBatch, ClientError>;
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
      let id = batch["runs"][0]["id"].as_str().unwrap();
      assert!(batch["runs"][0].get("inputs").is_none());
      assert_eq!(fx.get(&format!("/v1/action-runs/{id}")).await["inputs"], json!({"text": "hi"}));
      assert_eq!(fx.get("/v1/action-runs?state=proposed&plugin=fixture").await.as_array().unwrap().len(), 1);
      // approve, then cancel of the same run: 409 not_cancellable once it ended
      // each code and message of Global Constraints' table, by route; a body that is not JSON: 400 bad_request
      // ?state=Proposed -> 400 "unknown run state"; /v1/action-runs/nope/approve -> 400 "invalid action run id"
      // batch approve and cancel answer {"id", "runs"}
  }

  // crates/client/tests/actions.rs: the daemon started as the tree's helpers start one; in its home,
  // the packed fixture-wasm component under a manifest written by this test (contract 2, hosts
  // ["fixture.invalid"], the secret `token`, settings `url` and `ms`, the resource `items`, the
  // actions `note` and `slow-note`: remote, scope `resource` on items, input `text`); enabled with
  // {"url": "https://fixture.invalid/note"}. `token` is given no value: the plugin then waits for a
  // sign-in to sync, which an action of scope `resource` does not need (it names no record), and the
  // send stops at the missing secret, before any name is resolved.
  #[tokio::test]
  async fn a_wasm_plugins_action_is_proposed_approved_and_stopped_before_any_connection() {
      let batch = client.start_action_runs("fixture-wasm", "note", &StartRunsRequest {
          resource: Some("items".into()), targets: vec![], inputs: json!({"text": "hello"}) }).await.unwrap();
      let run = &batch.runs[0];
      assert_eq!(run.state, RunState::Proposed);
      let Some(RunPlan::Requests { requests, .. }) = &run.plan else { panic!("{run:?}") };
      assert_eq!((requests[0].host.as_str(), requests[0].path.as_str()), ("fixture.invalid", "/note"));
      client.approve_action_run(run.id).await.unwrap();
      let ended = until_ended(&client, run.id).await;
      assert_eq!((ended.state, ended.requests_sent), (RunState::Failed, 0));
      assert_eq!(ended.error.as_deref(), Some("request 1 of 1 could not be sent: secret missing: token"));
      // a second run cancelled: `cancelled`; unknown plugin: Api { 404, "plugin_not_found" };
      // an unknown run id: Api { 404, "action_run_not_found" }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_actions the_run_routes 2>&1 | tail -20`.
- [ ] **Step 3: The routes and the client's calls.**
- [ ] **Step 4: The guide.** `## The API`: one row per route, the query, what a run carries and that only the run read alone carries its inputs; the event `action_run_updated`.
- [ ] **Step 5: Run the full check.** Expected: clean.
- [ ] **Step 6: Commit** — `feat(server): the action run routes, their event, and the client's calls`.

---

### Task 9: Runs and the daemon's life

**Leaves as it is:** start and idle exit of a daemon without runs (`crates/server/tests/daemon_process.rs`, `crates/client/tests/ensure.rs` unchanged and passing).

**Files:**
- Create: `crates/server/src/plugins/manager/actions/life.rs`
- Modify: `crates/server/src/plugins/manager.rs` (`launch` recovers before the scheduler starts and starts the sweep; `shutdown` stops the sweep and waits for busy runs within its grace), `crates/server/src/plugins/manager/actions.rs`, `crates/server/src/bin/smithagentsd.rs` (the idle closure adds `plugins.busy_runs()`; `start_plugins` gives `ManagerConfig::home` the daemon's home), `docs/plugins.md` (`## Actions`: "When the daemon stops")
- Test: `crates/server/tests/plugin_actions.rs`, `crates/client/tests/actions.rs`

**Interfaces:**
- Consumes: Task 5's `open_action_runs`; Task 6's `ActionsState`, `transitions`; `WallClock` (`start_with_clock`).
- Produces:
  ```rust
  // PluginManager
  #[cfg(feature = "test-util")] pub async fn expire_runs_now(&self);   // the sweep, at the manager's clock
  ```
- **At start**, before the scheduler and before any route: every `running` run becomes `failed` (`the daemon stopped while it ran`, its `requests_sent` as stored); every `proposed` run with an approval becomes `cancelled` (`the daemon stopped before it ran; nothing was sent`); each published; then the sweep runs once; then the claims are built from what is still open.
- **The sweep**, at start and once a minute on tokio's clock, judged by the wall clock: a `proposed` run without an approval whose proposal is 24 hours old or older, and a `conflict` holding a plan whose conflict step is 24 hours old or older, becomes `cancelled` (`not approved within 24 hours; nothing was sent`), its claim released.
- **Idle exit** waits while `busy_runs()` is above 0.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/plugin_actions.rs, the manager started with a wall clock the test moves
  #[tokio::test]
  async fn a_proposal_left_24_hours_is_cancelled() {
      let run = fx.start("checked-note", &["item-1"], ..).await.unwrap().runs.remove(0);
      fx.clock.advance(Duration::from_secs(24 * 3600 - 1)); fx.manager.expire_runs_now().await;
      assert_eq!(fx.manager.action_run(run.id).await.unwrap().state, RunState::Proposed);
      fx.clock.advance(Duration::from_secs(1)); fx.manager.expire_runs_now().await;
      let gone = fx.manager.action_run(run.id).await.unwrap();
      assert_eq!((gone.state, gone.error.as_deref()), (RunState::Cancelled, Some("not approved within 24 hours; nothing was sent")));
      assert!(fx.start("checked-note", &["item-1"], ..).await.is_ok(), "its record is free again");
      // an approved run waiting for a place is never expired; a conflict holding a plan is, 24 hours after it
  }

  #[tokio::test]
  async fn a_restart_ends_what_was_in_flight_and_sends_nothing_again() {
      // on one store: a run `running` with requests_sent 1, a run proposed and approved, a run proposed
      // and not approved (records inserted through the store); a manager started on it:
      assert_eq!((running.state, running.error.as_deref(), running.requests_sent),
                 (RunState::Failed, Some("the daemon stopped while it ran"), 1));
      assert_eq!((approved.state, approved.error.as_deref()),
                 (RunState::Cancelled, Some("the daemon stopped before it ran; nothing was sent")));
      assert_eq!(waiting.state, RunState::Proposed);
      assert!(fx.server.posts().is_empty());
      assert_eq!(fx.manager.busy_runs(), 0);
  }

  // crates/client/tests/actions.rs, as Task 8's, the daemon started with `--idle-timeout-secs 3`
  // and the settings {"url": "https://fixture.invalid/note", "ms": "6000"}; an events stream,
  // opened right after the daemon is ready, holds it while the test sets up, and is dropped right
  // after `slow-note`'s run is approved (its plan, asked for again, then sleeps 6 s while `running`).
  #[tokio::test]
  async fn the_daemon_stays_up_while_a_run_runs() {
      client.approve_action_run(slow.id).await.unwrap();
      drop(events);
      tokio::time::sleep(Duration::from_millis(4500)).await;
      assert!(client.health().await.is_ok(), "a running run keeps the daemon up");
      assert_eq!(until_ended(&client, slow.id).await.state, RunState::Failed);
      // then the daemon exits within 10 s: its lockfile is gone
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_actions restart 2>&1 | tail -20`.
- [ ] **Step 3: Recovery, the sweep, shutdown and the daemon's two lines.**
- [ ] **Step 4: The guide.** `## Actions`, "When the daemon stops": the 24 hours, what a restart does to each state, and that the daemon stays up while a run runs but a signal stops it after its grace.
- [ ] **Step 5: Run the full check.** Expected: clean.
- [ ] **Step 6: Commit** — `feat(server): a proposal expires after a day, and a restart ends what was in flight`.

---

### Task 10: GitHub's `comment` and `set_state`

**Leaves as it is:** GitHub's syncs and records (`plugins/github/tests/{issues,pulls,branches,repos,errors,manifest}.rs`; `plugin_e2e.rs` (b) unchanged and passing).

**Files:**
- Create: `plugins/github/src/actions.rs`, `plugins/github/tests/actions.rs`
- Modify: `plugins/github/src/lib.rs` (`mod actions;`; `impl Plugin for GitHub` gains the two methods), `plugins/github/src/http.rs` (one write request builder beside `get`, sharing its headers), `plugins/github/plugin.toml` (`contract = 2`; the two `[[actions]]` after the views), `crates/server/tests/plugin_e2e.rs` (`FakeGitHub`: `Seen` gains `method` and `body`, `serve` reads a body by its `Content-Length`, routes may be keyed by method and target; `AtFake` gains the two methods, rewriting a plan's `https://api.github.com` addresses as `Rewriting` does the plugin's own reads; `assert_token_nowhere` covers run answers), `docs/plugins.md` (`## The GitHub plugin`: its actions; `## Not built yet`)

**Interfaces:**
- Consumes: Task 2's contract; Task 8's routes.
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
  - `set_state`: `GET https://api.github.com/repos/<owner>/<name>/issues/<number>` first; `source_version` its `state` and `state_reason` as `open` or `closed:<reason>`; an entry with `pull_request` is `Refused` (`#<number> is a pull request`), one already in the state asked for `Refused` (`#<number> is already <open | closed as completed | closed as not planned>`); then `PATCH` of the same address with `{"state": "open"}` or `{"state": "closed", "state_reason": "completed" | "not_planned"}`; summary `Reopen #<number> in <owner>/<name>` or `Close #<number> in <owner>/<name> as completed` (`as not planned`).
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
      // start comment on github.com/octo-org/widgets#1 (issue): proposed; the fake saw no POST;
      // approve; done; the fake saw one POST /repos/octo-org/widgets/issues/1/comments with
      // body {"body": "..."} and Authorization "Bearer <token>"; the outcome's url; the issue
      // listing ran again
  }

  #[tokio::test]
  async fn an_issue_closed_meanwhile_is_a_conflict_and_nothing_is_sent() {
      // set_state to completed while GET /repos/octo-org/widgets/issues/1 answers {"state": "open"};
      // then it answers {"state": "closed", "state_reason": "not_planned"}; approve: `conflict`,
      // the fake saw no PATCH
  }

  #[tokio::test]
  async fn the_token_is_in_no_answer_event_or_log_of_a_run() { /* assert_token_nowhere after both */ }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-github --test actions 2>&1 | tail -20`.
- [ ] **Step 3: The plugin's actions, its manifest, and the stand-ins' additions.**
- [ ] **Step 4: The guide.** `## The GitHub plugin`: its two actions, what each sends and what each completion makes of GitHub's answer; `## Not built yet`: the "Actions" bullet goes, and in its place: the app's side of actions (the "Changes" tool, the approval sheet, a record's action buttons and their input form, the next plan), agents proposing actions, a monitor's follow-up, and the provider role.
- [ ] **Step 5: Run the full check.** Expected: clean.
- [ ] **Step 6: Commit** — `feat(github): comment on an issue or pull request, and close or reopen an issue`.

---

## After the last task

- The whole-branch review reads the diff against the design's section 4.6, the Review Focus above and the Hard rules on approval and contract 1.
- Packed plugins must be packed again (`cargo plugins pack`) for a daemon of this branch to see GitHub's actions; a pack of this branch on a daemon built before it is refused with `unsupported contract 2 (supported: 1 to 1)`, and GitHub is then absent until both match.
- Nothing is pushed and no pull request is opened until the owner asks.

## For the coordinator to rule on

1. **The split** (Decision 1): this plan is the daemon's side, ten tasks; the second plan is the app's ("Changes" tool, the approval sheet for a run and a batch, plugin actions on a record's detail, the selection bar and a tool's toolbar, the input form, notifications from the event), placed as Decision 13 says.
2. **`applies_to.resource` as a list** (Decision 2), so GitHub has one `comment` for issues and pull requests.
3. **An approved run waiting for a place stays `proposed`** with its approval recorded (Decision 3), keeping the design's states and its "at most four `running`".
4. **At start, an approved run that never started is cancelled, not resumed** (Decision 17); a run cut off by a signal after the 5-second grace is `failed` at the next start, which for a local command means it may have run part way (Decision 12).
5. **Runs are kept without a limit on their number** (Decision 14), each bounded; a listing shows the newest 200 at most.
6. **Numbers at the merge:** the migration (`0009_action_runs.sql`) and `PROTOCOL` (8 at `8b11517`) are set again; after the merge the owner's plugins must be packed again for GitHub's actions to appear.
