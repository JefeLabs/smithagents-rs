# The Sign-in Service Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-05.** Written against `main` at `b426656` (the cleanup of 2026-12-04/05); not built. The first of the three plans of part A2 (item 1 of the design's "Suggested split into plans"). It builds after E1 plan 4 (the program hold) and D5 plan 1 (monitors and alerts) are merged (decision 128), or beside them in its own worktree if a slot is free, and is rebased on `main` before its last task; it does not wait for the folder-rule branch. It uses nothing either of them adds, and shares files with both (named under "Files shared with the other drafted plans"). Rulings: `.superpowers/roadmap/a2p1-rulings-1.md`.

**Goal:** Each daemon lists the sign-ins its work depends on (one row per agent program in use, per secrets provider, per plugin that signs in), checks them without ever signing in or out, on request, after a change and on an interval, and tells its clients through `GET /v1/sign-ins` and the event `sign_ins_updated`.

**Architecture:** The wire types are core's (`crates/core/src/sign_ins.rs`), complete for all three plans, with `EventKind::SignInsUpdated {}`. A plugin says how it signs in in a `[sign_in]` table of its manifest (`crates/plugin-protocol/src/manifest.rs`). The daemon's side is a new module `crate::sign_ins` in `crates/server/src/sign_ins/`: `record` (the interval, in the `settings` table under `sign_ins`), `rows` (each row derived from A1's secrets overview, the plugins' states and the programs in use; runs nothing), `claude` (Claude Code's check, `claude auth status --json`, run with the agents' own environment through `child_env::set_agent_env`), `declared` (a plugin's or provider's declared check, through `PluginManager::run_command_status`), `schedule` (the timing rules as plain functions) and the service itself in `mod.rs`, which reads the daemon through a small trait (`SignInSources`, implemented by `sources::DaemonSources`; tests give a fake), runs one check per row at a time and four rows at once, and publishes `sign_ins_updated` when the overview changed. The daemon builds the service after the programs service, starts it with a cancellation token and stops it by its handle, as `ProgramService::start` is; `AppState` carries it as `sign_ins: Option<SignInService>` for the three routes. The client gets three calls; the guide `docs/sign-ins.md` gets its first part.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, schemars (core's `schema` feature), thiserror, async-trait, futures; `tools/contractgen` for the generated wire files. No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-29-sign-in-service-design.md`. Read "Words", "One service", "What a sign-in is", "The manifest: `[sign_in]`", "Checks", "Routes and events", "What is stored", "Every sentence the daemon writes", "How it is tested" and "Compatibility" before any task; every rule below comes from them unless "Decisions made while planning" says otherwise. Context: `.superpowers/roadmap/cc-signin-facts.md` (what `claude auth status` is documented to print), `docs/agent-programs.md` (E1 as built), `docs/plugins.md` ("The agent's environment", the secrets overview).

## Changed by the pre-flight (rulings 2)

From `drafts/a2p1-preflight.md` (read against `main` `2fb1406`), every ruling accepted (`a2p1-rulings-2.md`):

- **B1** Task 9 names the seven existing tests its start events touch: six get an edit (`ensure.rs` ×3, `relay.rs`, `daemon_process.rs` ×2, through `seq_after_the_start_sign_in_check` and `K = 2`; the `secrets.toml` test's daemon gets `--claude-bin` at a missing file), and `under_the_guard_…_for_a_turn` is named as safe under Task 7's log rule. Every check, the loop's too, publishes its `checking` (Tasks 7, 8).
- **B2** Task 11 splits: the real daemon keeps Claude Code's markers; the vault and the GitHub-like plugin move in process onto Task 7's fixture, with a router, the captured log and the store's files.
- **W1** Task 1 writes `main`'s number at build plus one; Task 12's new Step 1 sets `PROTOCOL`, `collect_schemas`' length and the generated files after the rebase.
- **W2** `Client::sign_ins` (its file and `pub mod` line) moves into Task 9; Task 10 adds the other two calls.
- **W3** The `#[allow]` remedy is gone (the gate's `--force-warn` overrides it): a `tests/` helper returns a `Result`, fails with `unwrap_or_else(|e| panic!(…))`, or lives in a `#[cfg(test)]` module (Global Constraints, Lints).
- **W4** The check's timeout is a parameter of `run_auth_status_from`; the hang test gives 300 ms and peeks with `waitid`; Task 7's single-flight test holds on a file (`FAKE_CLAUDE_AUTH_HOLD_FILE`); its event test runs on paused time.
- **W5** Task 5's snapshot is a fixed list, with a case where the daemon's own `CODEX_API_KEY` is kept; Task 10 pins the daemon's path with a `SMITHAGENTS_SECRET_…` variable.
- **W6** Task 11 reads all four database files, while the daemon runs and after it stopped.
- **W7** Every task the service spawns is on one `TaskTracker`; each check races `cancel`; `shutdown` cancels, closes and waits; Task 8 gains `shutdown_waits_for_a_check_in_flight_and_drops_it`.
- **W8** Task 9's guarded daemon is built as `under_the_guard_…_for_a_turn` builds its own: the guard asserted and set, a marker `claude` first on a short `PATH`.
- **S1** The end of every check records the row's times and wakes the loop (Task 8).
- **S2** The new-row test reads the event before calling `overview()` (Task 8).
- **S3** The log word `checked` for an end with nothing wrong; a changed end at `info` (`checked`) or `warn` (failures), an unchanged one at `debug`.
- **S4** A `TurnedOff` row's sentence is `for_message`'s without "Turn the plugin on, then send again."; Task 5's `a_turned_off_program_s_row_says_so_without_asking_for_a_message` pins it.
- **S5** `PUT /v1/sign-ins/settings` runs `set_interval` `detached` (Task 9).
- **S6** Plan 2's daemon sentences that say "Workspace" are listed (five), not counted as three ("After the last task").
- **S7** Task 9 keeps "Workspace" out of `crates/smithagentsd/src/main.rs`; Task 12's vocabulary line is reworded.
- **S8** Task 7's fixture finds programs only in the test's own `bin` (fake-gh copied there), never on `PATH`.
- **S9** Task 4's builders take `SignInDecl` from `Manifest::parse(TEXT).sign_in()` (the type is `#[non_exhaustive]`).
- **S10** `StatusRun`'s `Debug` is written by hand and prints the answer as its length; Task 5's `a_status_run_never_prints_the_answer` pins it.

## Global Constraints

**Carried from the brief, word for word**

- **A real run of `claude`, `agy` or `codex` spends the owner's money: no test, check or step runs one**, not even `claude auth status` (it is a run of the real program). Tests use the tree's `fake-claude` (and a fake for each program the plan checks) through the flags (`--claude-bin`, `--agy-bin`, `--codex-bin`); under cargo `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` and `SMITHAGENTS_NO_MISE_INSTALL=1` are set by `.cargo/config.toml`: never clear them, never drop a flag to "prove" the guard.
- **A sign-in check reads a state and never changes one**: it never signs in, signs out, refreshes a token or writes a program's files; the daemon persists no credential (a sign-in is a pointer: an environment variable's name, a command, a provider reference).
- **Each runtime's daemon has its own sign-ins**, one per program (the owner: "each deamon can have one sign-in of claude, agy and codex"); nothing is shared or summed across runtimes.
- **The daemon's log** never holds a secret's value, text from `secrets.toml`, an account's email or name, or text a program printed beyond what the design's readings keep; a new `Debug` follows that.
- **A migration file is immutable once committed.**
- Sentences keep the vocabulary (two vocabulary tests read the daemon's sentences and the guides); every sentence a person reads is the design's, or one the plan's decisions write.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names; made-up values that look made up (`dev@build.example`).
- Agents that build this never install system software and never run a global `rustup update`.

**Added by this plan**

- Never run a real `claude`, `agy`, `codex`, `mise`, `gh`, `work` or `ssh`, not even `--version`. The only program this plan checks is Claude Code, so its fake is `crates/server/tests/bin/fake-claude` (Task 5's `auth` branch); the plugin checks use `fake-vault` and `fake-gh` through a finder's override or the test's `PATH`. A daemon a test starts is given `--claude-bin` and `test_support::no_agy_or_codex(dir)`, or no `--claude-bin` and the guard (then no `claude` runs: Task 9).
- The `sign_in` and `sign_out` commands of a row are shown, never run by this plan. Only a built-in plugin's command lines are shown or run; an installed plugin's `[sign_in.command]` is checked when its manifest is read, never run and never shown (its `help` only).
- Each daemon also has its own interval.
- The log never holds an account's organization or subscription either. A check's output goes to no log, no event and no answer, except the account fields in `GET /v1/sign-ins` and the readings `authMethod` (one of six spellings) and `loginExpiresAt` (a time). The log says of a check only its row id and one word: `checked` for an end with nothing wrong, else one of `unreadable`, `exit status N`, `did not answer`, `not found` or `not run` (never a sentence of the row, which can name a variable). An end that differs from the row's last is logged at `info` for `checked` and at `warn` for a failure word; an unchanged end at `debug` (the daemon's log is kept at `INFO`). A `Debug` of a type holding the account prints `account: Some(..)`.
- Tests use made-up accounts only: `owner@example.com`, `Example Org`, the subscription `max`, and the leak marker `LEAK-5ecret`; made-up paths look made up (`/path/to/home`).
- This plan adds no migration: the record is the `settings` table's key `sign_ins` (Decision 1), so `0017_sign_ins.sql` (decision 127) is not used here and stays reserved for A2's later plans. Never edit or renumber `0001` to `0016`.
- **Words.** `crates/server/tests/vocabulary.rs` fails on the word "Workspace", in any case, anywhere in `crates/server/src` and `crates/core/src` (comments too; design ruling D49: a daemon speaks of itself, "daemon" or "runtime"); `crates/app/tests/vocabulary.rs` fails on its eighteen phrases in `docs/*.md` (among them "Workspace's daemon", "Workspace runs", "local Workspace", "remote Workspace"). Design sentences are quoted exactly. The grouping is a Workspace, never a "Space"; where a daemon runs is a runtime; the product is SmithAgents.
- `unsafe` stays forbidden. No new crate dependency.
- **Lints.** No `unwrap`/`expect` outside tests (a poisoned lock is taken with `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning `Result` has a `# Errors` section; no function over about 100 lines (split it); no `as` cast that can wrap. The gate counts the six baseline lints (`unwrap_used`, `expect_used`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`, `cast_possible_wrap`) as warnings (decision 129): the plan's own code may not raise the gate's `clippy baseline warnings` count (2955 on `main`), and any other clippy finding fails the check. The gate passes the six lints with `--force-warn`, which no `allow` attribute overrides, and `clippy.toml`'s allow-in-tests (configuration, not an attribute) covers `#[test]` functions and `#[cfg(test)]` modules only. So a shared helper in a `tests/` file (a fixture, `Fx::new`, `Fx::start`, `Daemon::start`, `until`, a wrapper writer, `call`, `events`) returns a `Result`, or fails with `unwrap_or_else(|e| panic!("…: {e}"))` as `crates/server/tests/vocabulary.rs` does; a helper in a `#[cfg(test)]` module (`store_and_raw_pool`, Task 4's builders) may unwrap.
- **Programs' environments (Area 3).** A process of an agent program, a turn or not, gets its environment from `child_env::set_agent_env` (the daemon's environment minus `SMITHAGENTS_SECRET_*`, minus that program's sign-in variables when the given environment assigns one, then the given variables, the binding's `fixed_env`, `MISE_NOT_FOUND_AUTO_INSTALL=false`). A plugin's command gets the plugin host's allowlist (`set_command_env`: `BASE_ENV_ALLOWLIST`, `PLATFORM_ENV_ALLOWLIST`, the command's extra list such as `GH_ENV_ALLOWLIST`, its `env` secrets). Decision 6 says which each check gets.
- **The folder rule.** A program found in a folder its group or others can write is refused by the lookup (`dir_mode_ok`). A test's stand-in lives in a folder of the test's own temporary directory (mode 0700), never in a group-writable one.
- **Idle exit.** Checks never keep the daemon from its idle exit: every task the service spawns (its loop, its follower, each `request_check`, each row's check) is spawned on its own `tokio_util::task::TaskTracker` and races a cancellation token, never through `TaskScope::spawn` (the idle monitor counts `tasks.active_count()`), and the idle closure in `crates/smithagentsd/src/main.rs` is not changed.

**The wire**

- `PROTOCOL` (`crates/core/src/lib.rs`) is raised in Task 1 to **the number on `main` when Task 1 is built, plus one**, with its history line; after the rebase before the last task, **Task 12's Step 1** sets it to `main`'s number then plus one (E1 plan 4 keeps 9, D5 plan 1 takes 10, so most likely 11), fixes `collect_schemas`' length and generates the three wire files again. `main` is about to gain more `collect_schemas` entries (`fix/contract-coverage`): count after the rebase, never before. Its history comment gains: `N: sign-ins: GET /v1/sign-ins, POST /v1/sign-ins/check, PUT /v1/sign-ins/settings and the event sign_ins_updated.`
- A task that changes the wire (Task 1: types, event, `PROTOCOL`; Task 9: routes) runs `cargo run -p contractgen -- generate`, which rewrites the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`), commits them with the task, and sees `cargo run -p contractgen -- check` exit 0. `WIRE_SCHEMA_HASH` follows from `wire-schema.json` by `crates/core/build.rs` (pinned by `crates/core/tests/wire_schema.rs` and `crates/server/tests/api.rs`' `health_reports_wire_schema_hash`). Never edit a generated file by hand; never run `node`. On a rebase conflict in one, take either side and generate again.
- Every new type on the wire derives `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`; a `DateTime<Utc>` field uses `schemars(schema_with = "crate::schema_helpers::date_time")` (`opt_date_time` for an `Option`), an `Option<NaiveDate>` the new `opt_date`.

**Names, limits and texts (from the design)**

- Row ids: `agents:claude_code`, `agents:agy`, `agents:codex`, `provider:<plugin id>`, `plugin:<plugin id>`. Kinds: `agents`, `provider`, `plugin`, `app` (never from a daemon). States: `signed_in`, `signed_out`, `refused`, `other_sign_in`, `unknown`, `unchecked`; the worst first: `refused`, `signed_out`, `other_sign_in`, `unknown`, `unchecked`, `signed_in`. `checking` is a flag beside the state.
- Row order: agents rows in program order (Claude Code, agy, Codex), then providers by name, then plugins by name.
- Interval: default 15 minutes; choices 5, 15, 30, 60, 240, 1440, or `null` ("Only when asked").
- A check: 10 seconds at most; at most 64 KiB of Claude Code's answer read. One check per row at a time (a second request joins the first); at most four rows at once; an interval or change check waits for 60 seconds after the row's last check; a change check runs 2 seconds after the last change and at most once every 30 seconds; a row whose check ended `unknown` waits twice its last wait, from the interval up to 4 hours (or the interval if longer); a person's check, a change, the start, or an end in another state resets it.
- The account: `email` at most 254 characters, `organization` at most 128, `subscriptionType` at most 64, each a string with no control character; one that breaks its bound is dropped.
- Routes: `GET /v1/sign-ins` → 200, the overview; `POST /v1/sign-ins/check` with `{}` or `{"id": "<id>"}` → 202, no body; `PUT /v1/sign-ins/settings` with `{"interval_mins": 15}` or `{"interval_mins": null}` → 204. Every body is `deny_unknown_fields`; no refusal repeats what the client sent.
- Errors, exactly: 400 `bad_request` `the body must be {} or {"id": "<sign-in id>"}` (check) and `the body must be {"interval_mins": <minutes or null>}` (settings, Decision 17); 404 `sign_in_not_found` `no sign-in by that id`; 400 `invalid_interval` `The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.`; 500 `io_error` `The sign-in settings could not be saved.`; 503 `sign_ins_unavailable` `the sign-in service is not connected` (Decision 16).
- Event: `{"type": "sign_ins_updated", "data": {}}`, published only when the overview a client would read changed (a state, `checking`, a sentence, a time, the settings).

**The full check**, as the last step before each task's commit, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It is clean when it prints `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0`, `clippy baseline warnings` is not above the count before the task, and no test daemon of the worktree is left; it is judged by those exits, never by pass counts. One commit per task, message in the style of `git log` (`feat(server): …`), ending with the session's co-author trailer. Known flaky test binaries: see the roadmap's gate notes; a flake is run again, never ignored.

## Decisions made while planning

1. **No migration.** The record is the `settings` table's JSON under the key `sign_ins` (`Store::get_setting`/`set_setting`), as the design's "What is stored" says ("no migration of this part's own"); `0017` is not used by this plan and stays reserved for A2's later plans if one needs it (plan 2's hold is E1's `program_holds`). *Cost if wrong:* none.
2. **The record keeps what it does not know.** `SignInsRecord { version, interval_mins, other }`, `other` a `#[serde(flatten)]` map, so plan 2's `agents` member survives a write by a plan-1 build (a rollback). A missing `interval_mins` is 15, `null` is "Only when asked", a number that is not a choice reads as 15; an unreadable record reads as the default and logs one warning naming the key only. Version 2 is written; the version-1 reading is plan 2's (nothing ever wrote version 1). *Cost if wrong:* a member dropped on a rollback.
3. **The wire types are whole in plan 1.** `agents.label`, `assigned_on`, `folder`, `last_turn` and `hold` are on the wire now, with the design's spellings, in core's own enums (`TurnFound`, `SignInHoldReason`; not E1's `HoldReason`), and plan 1 always sends `machine` and nulls for them. Plan 2 fills them without changing these types; it raises `PROTOCOL` again for its own routes (the sign-out and the assignment), not for the rows. *Cost if wrong:* a member renamed in plan 2.
4. **agy and Codex rows run nothing in plan 1.** On `main`, `programs::can_run` is true for Claude Code alone, and E1 plans 5 (agy's `/usage`, `fake-agy`) and 7 (Codex, `fake-codex`, parked) are not built. So a program in use that the daemon cannot run has a row `unknown` with E1's sentence (`This daemon cannot run agy yet.` / `This daemon cannot run Codex yet.`, from `Unusable::Unsupported`) and no check; one that `can_run` but whose check this plan does not build is `unchecked` with no message. Codex's `codex login status` check and agy's `/usage` check are built by the A2 plan that follows E1's plans 7 and 5 (plan 2, or a plan after it if those are not built by then). *Cost if wrong:* a later plan adds two checks; nothing here changes.
5. **Programs in use** are the default program (`Store::agent_defaults().program`), the programs of open agents (`agents.closed_at IS NULL`) and those of unresolved intents (`intents.state <> 'resolved'`, a `NULL` program being the default's), read by one new query, `Store::programs_in_use`; a spelling this build does not know is skipped. So every daemon has `agents:claude_code` from its first start.
6. **Which environment each check gets** (the Area 3 question; **ruled 2026-12-05, `a2p1-rulings-1.md` item 1: accepted**). Claude Code's check is a process of an agent program, so it gets exactly what a turn of Claude Code gets: `child_env::set_agent_env` (or, in Task 5's tests, its copy form `set_agent_env_from`) over the agents' environment for Claude Code, from the same secrets source the agent service asks (Decision 7), with the binding's `fixed_env`; this removes the `#[expect(dead_code)]` on `set_agent_env`. It is the same binary a turn runs, so it sees nothing a turn would not; `SMITHAGENTS_SECRET_*` and another program's sign-in variables never reach it (Task 5's `auth_status_runs_with_the_agents_environment_and_reads_only_its_answer` stays). An allowlist for the check was considered and not taken: an environment narrower than a turn's could say signed in while a turn fails, or signed out while it runs. A plugin's or provider's declared `check` goes through `PluginManager::run_command_status` either way, so it gets the plugin host's allowlist and its command's `env` secrets: fake-vault's `status` needs only `FAKE_VAULT_CONFIG`, which its `env` gives; GitHub declares no check (its `gh auth token` runs through A1's resolution with `GH_ENV_ALLOWLIST`). *Cost if wrong:* one function's environment in Task 5.
7. **A failed environment is told apart by its parts.** `SecretsService` answers the agents' environment through `agent_env_except`, whose `Err` is one sentence; the check must tell a sign-in variable that does not resolve (`signed_out`, naming it) from another (`unknown`, Claude Code not asked). Task 3 adds `SecretsService::agent_env_parts`, the same resolution with the failure as `EnvFailure::{File, Variables}`; `agent_env_except` maps it to today's sentences unchanged. An unusable `secrets.toml` counts as "another variable". *Cost if wrong:* none outside this module.
8. **The daemon may not name a Workspace (D49), and one design sentence does.** `Not assigned: the agents use the PROGRAM sign-in of the machine the daemon runs on, which every Workspace there without a sign-in of its own shares.` would fail `the_daemon_and_the_core_never_name_a_workspace`. Following D49's own rewording rule ("a daemon speaks of itself": "every Workspace" became "every daemon"), the daemon writes `Not assigned: the agents use the PROGRAM sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.` **Ruled 2026-12-05 (`a2p1-rulings-1.md` item 2): accepted.** The daemon's sentences never say "Workspace"; they name what the daemon knows (this machine, its user account, this daemon). Where a person needs the word Workspace, the app adds it in its own text (plan 3); a daemon's sentence never claims a Workspace runs anywhere. Every daemon sentence of plan 2 that says "Workspace" follows the same rule; they are listed under "After the last task".
9. **fake-claude answers `auth` before it records anything.** The design's need asks for the `auth` branch after the environment-names write; this plan puts it right after `--version`, before every record of a run, because the daemon now checks at its start and after changes, and a check must not overwrite the files existing tests read after a turn (`FAKE_CLAUDE_ENV_NAMES_FILE`, `FAKE_CLAUDE_ARGS_FILE`, …). The check's own environment names go to `FAKE_CLAUDE_AUTH_ENV_NAMES_FILE`. *Cost if wrong:* none; a test helper.
10. **Claude Code's readings.** `loginExpiresAt` is read when it is an RFC 3339 string or an integer of milliseconds since the epoch (the format is not documented); anything else is no `ends_at`. `ends_by` is `login` when `ends_at` was read; `token_year` needs `assigned_on`, so it is plan 2's. An `authMethod` outside the six spellings is `null`: with an expected method that is `unknown`, `Claude Code's sign-in status could not be read.`; with "any" it is `signed_in`.
11. **Messages of plugin and provider rows.** A plugin row's message is the A1 sentence of each of its sign-in secrets that is not `ok` and has one: one such secret, its sentence; several, `KEY: SENTENCE; KEY: SENTENCE` in the manifest's order; none, `null`. `refused` (`needs_auth` with an empty `missing`) is `NAME refused the sign-in: MESSAGE`. A provider row without a check takes the sentence of the first pointer (in the overview's order) whose state is the row's. A row with a declared check is the worse of what its secrets say and what its check said, with the worse one's message (its secrets' on a tie) and the newer `checked_at`.
12. **Endings the design does not name.** Claude Code that `runnable` refuses: `Missing` with `MissingWhy::NotFound` or `FlagFile` is the design's `Claude Code was not found on the machine the daemon runs on.`; `Missing` with `MissingWhy::Guarded` (a test daemon without `--claude-bin`), `TooOld` and `Unsupported` are E1's `Unusable::for_message` sentence, which says why better; `TurnedOff` is `for_message`'s sentence without its last clause (`Turn the plugin on, then send again.` is about a message and never appears in a sign-in row): `Claude Code is turned off on this runtime (its plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is turned on again.`, pinned by a Task 5 test; each `unknown`. `claude auth status` ended by a signal is `Claude Code's sign-in status could not be read.` A declared check that was not started, lost its output or ended by a signal is `unknown` with no message (the log says which).
13. **A change check is deferred, not dropped.** A change within 60 seconds of a row's last check makes its check wait for the 60-second mark rather than skipping it, so a fix shows within a minute and a check's own `secrets_updated` (its resolution recorded a state) cannot start a loop: at most one more check a minute after the first, which finds the same states and publishes nothing. A newly appearing agents row (a first agent of another program) is checked as after a change.
14. **The start check resets the back-off**: it counts as a first wait of one interval, so an agents row that keeps ending `unknown` is checked at the start, then 15, 30, 60, … minutes apart.
15. **The service reads the daemon through a trait**, `SignInSources` (`rows`, `check`, `load`, `save`), implemented by `sources::DaemonSources` over the store, the secrets service, the plugin manager, the programs service and the daemon's home; the timing tests give a fake and run on paused tokio time with no store and no process, as D5's monitors read `Sources`.
16. **An `AppState` member**, `sign_ins: Option<SignInService>`, set by the daemon; a router without it (tests only) answers 503 `sign_ins_unavailable`, `the sign-in service is not connected` (the shape of `programs_unavailable`). `AgentServiceConfig` is not touched: no turn uses the service in plan 1. *Cost:* each of the twelve `AppState { … }` literals gains `sign_ins: None` or the service.
17. **The settings body's refusal** is the fixed sentence `the body must be {"interval_mins": <minutes or null>}`, in the shape of the check's: the shared `json_body` quotes the parser, which can repeat what the client sent. The member is required (`{}` is refused, not read as "only when asked"); an integer that is not a choice is `invalid_interval`.
18. **Reading the plugins runs nothing.** `PluginManager::sign_in_plugins` reads each plugin's manifest and its raw state (`status::raw_state`), not `settle_state`, which may run a command's `--version`: `GET /v1/sign-ins` and a re-derivation never start a process.
19. **"A sign-in with no secrets needs a check" applies to the resolved list**: `secrets = []`, or a default that finds no secret with hosts, without a `check`, is `SignInNothingToCheck`.
20. **Claude Code's `sign_in` and `sign_out` in plan 1.** With no sign-in variable in effect: `{"how": "run", "label": "Claude Code", "run": ["claude", "auth", "login"], "env": {}, "help": null}` and `{"label": "Claude Code", "run": ["claude", "auth", "logout"], "env": {}, "by_daemon": false}`; with one: `{"how": "token", "variable": "CLAUDE_CODE_OAUTH_TOKEN"}` and no `sign_out` (a token is not signed out). Codex: `codex login` / `codex logout`, label `Codex`. agy: `{"how": "run", "label": "agy", "run": ["agy"], "env": {}, "help": null}` and `{"label": "agy", "run": null, "env": {}, "by_daemon": false, "help": "Run agy, then type /logout."}`. Each label is the program's `[[commands]]` label, each command its name.
21. **Re-deriving is coalesced.** The events that change rows (`secrets_updated`, `plugin_updated`, `programs_updated`, `agent_created`, `agent_updated`, `agent_closed`, `intent_created`, `intent_updated`, or a lagged receiver) mark the rows stale and wake the service's loop, which re-derives once per wake.

### What this part needs from plans not built yet, settled

| Plan, task | Wanted | Settled |
| --- | --- | --- |
| A1 plan 2, Task 3 | `run_command_status` | **Built**: `PluginManager::run_command_status(&self, id: &str, command: &str, run: CommandRun<'_>) -> Result<(), ManagerError>`, a non-zero exit `ManagerError::Command(CommandRunError::Failed { status })`, a timeout `…Timeout`, an unresolved `env` secret `ManagerError::CommandSecret { key, sentence }`. Task 6 runs a declared check through it. |
| A1 plan 2, Task 1 | the `from_command`-with-`env` rule stays about `from_command` | **Built**: `Manifest::parse` refuses `CommandWithEnvAsSource` for a secret's `from_command` only. Task 2's `check_sign_in` lets `[sign_in.command]` name a command with `env` (fake-vault's), pinned by a test. |
| A1 plan 3, Task 2 | `AgentEnv::with` | **Built**: `AgentEnv::with(self, name: impl Into<String>, value: Secret) -> AgentEnv`. Plan 2 adds the own folder with it; plan 1 does not need it. |
| A1 plan 3, Task 6 | the agent service asks only its `AgentEnvSource` | **Built**: `AgentService::agent_env(program)` asks `AgentServiceConfig::agent_env` (`agent_env_except`, another program's variables skipped). **Built differently for the check**: Task 3's `SecretsService::agent_env_parts` is the same resolution with its failure in parts (Decision 7); in the daemon that source is the same `SecretsService`. Plan 2 makes the sign-in service the source of both. |
| A1 plan 3, Task 5 | `masked_events` passes other events through | **Built**: `secrets::mask::masked_events` gives back every event it does not mask, in place. For plan 2's readings. |
| A1 plan 3, Task 4 | `set_agent_env` for a process that is not a turn; fake-claude's names first | **Built differently**: `child_env::set_agent_env(cmd, given, program, rules, fixed)` takes the program and the rules (E1's form), marked `expect(dead_code)` until Task 5 uses it. fake-claude writes the names right after `--version`; Task 5 puts the `auth` branch before that write (Decision 9). |
| A1 plan 4, Task 4 | `PointerFields` | **Built differently**: no state type; `crates/app/src/secrets_vm.rs` has `PointsTo`, `points_to_choices`, `chosen` and `pointer_of` as free functions. Plan 3 builds the Assign form's part from them. |
| B1 plan 3, Task 4 | `install_sign_in_note(destination)` | **Built**, in `crates/app/src/install_vm.rs` (not `workspace_vm`). Plan 3 replaces its first sentence. |
| E1 plan 1 | `set_hold`/`lift_hold`; `agent_env(program)` | **Missing → E1 plan 4** (`drafts/2026-12-03-the-program-hold.md`): `ProgramService::set_hold(program, reason: HoldReason, until, under) -> Result<(), StoreError>`, `lift_hold(program)`, `HoldReason` with `#[serde(other)] Unrecognised` for A2's reasons, and `AgentEnvSource::agent_env_for(program, skip)`. Plan 2 uses them; plan 1 uses none (its `hold` is always `null`). |
| B1 plan 2, Task 8 | `remove_ssh_text` stays one function | **Built**: `crates/app/src/workspace_vm.rs` `remove_ssh_text(ssh: &SshRuntime) -> String`. Plan 3 adds its sentence. |

### Files shared with the other drafted plans

- With **E1 plan 4** (the program hold) and **D5 plan 1** (monitors): `crates/core/src/event.rs` (a kind each, its `TYPES` and `every_kind()`), `crates/core/src/lib.rs` (`PROTOCOL` and its history: D5 raises it too), `crates/server/src/lib.rs` (a `pub mod`), `crates/server/src/store/mod.rs` (a test each), `crates/server/src/api/mod.rs` (routes; D5 and this plan an `AppState` member each), `crates/smithagentsd/src/main.rs` (`run()`: a service each and its shutdown), `crates/server/tests/{api,compression,feedback_api,feedback_github,feedback_idea,plugin_actions,plugin_api,plugin_e2e,route_tokens,secrets_api,store_scaling}.rs` (each `AppState { … }` literal: D5's `monitors: None`, this plan's `sign_ins: None`), `crates/server/tests/vocabulary.rs` (run by all), the three generated wire files and `tools/contractgen/src/lib.rs` (`collect_schemas`: D5 adds five entries, this plan three; the array's length is in its type), `crates/app/src/model.rs` and `crates/app/src/shell_state/domains.rs` (the exhaustive matches over `EventKind`).
- With **E1 plan 4** only: `crates/server/src/service/mod.rs` is **not** touched by this plan; `crates/server/src/secrets/agent_env.rs` and `secrets/mod.rs` are (Task 3), and E1 plan 4 adds `agent_env_for` to the trait in `agent_env.rs`: a mechanical conflict at most. `crates/server/tests/bin/fake-claude` (E1 plan 4 adds a stream fixture, not a branch).
- With **D5 plan 1** only: `crates/plugin-protocol/src/manifest.rs` (a field, an accessor, `ManifestError` variants and `rule()`, `collect_unknown_fields`, each), `crates/plugin-protocol/src/lib.rs` (re-exports), `crates/plugin-protocol/tests/manifest.rs`, `plugins/github/plugin.toml` and `plugins/github/tests/manifest.rs`, `crates/server/src/plugins/manager.rs` (a `mod` line here), `crates/client/src/api/mod.rs` (a `pub mod` each), `docs/plugins.md`.
- Whichever merges second takes both sides and generates the wire files again.

## Review Focus

1. **A check that signs in, signs out or leaks.** Nothing but `auth status --json` reaches fake-claude; fake-vault's `calls.log` never holds `login` or `logout`; fake-gh's never `auth login` or `auth logout`; `LEAK-5ecret` (in the answer and on standard error) is in no answer, event, database or WAL file (read while the daemon runs and after it stopped), log line or `Debug`, and the vault's `LEAK-vault-*` in none of the in-process service's. Pinned by Task 11's `a_check_never_signs_in_and_nothing_it_printed_leaves_the_daemon` (a real daemon) and `a_plugin_s_check_never_signs_in_and_nothing_it_printed_leaves_the_service` (in process), Task 5's `a_status_run_never_prints_the_answer`, and Task 5's and Task 6's unit tests.
2. **The check sees what a turn sees, no more and no less.** An `[agent_env]` sign-in variable reaches `auth status`, a `SMITHAGENTS_SECRET_*` variable and another program's sign-in variable do not, and the expected `authMethod` follows what is in effect; a sign-in variable that does not resolve is `signed_out` naming it, another variable `unknown` with Claude Code not asked. Pinned by Task 5's `auth_status_runs_with_the_agents_environment_and_reads_only_its_answer`, `another_program_s_variable_in_the_daemon_s_own_environment_is_kept_as_for_a_turn` and `an_environment_that_fails_names_the_sign_in_or_asks_nothing`, and on the daemon's own path by Task 10's `the_daemon_s_own_check_never_passes_a_smithagents_secret_variable`.
3. **The account.** Bounded fields, a 300-character email or one holding a line break dropped, the values only in `GET /v1/sign-ins`, never in an event, the log, the database or a `Debug`. Pinned by Task 1's `the_account_never_shows_in_debug`, Task 5's `the_status_keeps_three_fields_and_a_bounded_account` and Task 11.
4. **Checks that pile up or hammer a service.** Two Check now at once run `auth status` once; seven rows run four at a time; a row checked under 60 seconds ago waits; the back-off goes 15, 30, 60, 120, 240, 240 minutes, then 15 after a person's check. Pinned by Task 7's `two_check_nows_run_one_check` and `seven_rows_run_four_at_a_time`, and Task 8's `an_unknown_row_backs_off_to_four_hours_and_a_person_resets_it` and `shutdown_waits_for_a_check_in_flight_and_drops_it`.
5. **Every daemon and test that exists keeps working** (the six tests Task 9 edits get exactly the edit it gives, for the start's two `sign_ins_updated`; no other test changes). Every daemon now checks Claude Code at its start: the `auth` branch records nothing of a turn's, a daemon under the guard with no `--claude-bin` runs no `claude` at all, the checks never keep the daemon from its idle exit, and a plugin with a hosts secret but no `[sign_in]` gets its row with no manifest change. Pinned by Task 5's `the_auth_branch_leaves_a_turn_s_records_alone`, Task 9's `a_guarded_daemon_without_a_claude_flag_checks_nothing_and_still_exits_idle` and Task 4's `a_plugin_without_a_sign_in_table_has_a_row_of_its_secrets`.

---

### Task 1: The wire

The types every plan of A2 sends, the event, `PROTOCOL` and the generated files. Nothing produces them yet.

**Files:**
- Create: `crates/core/src/sign_ins.rs`
- Modify: `crates/core/src/lib.rs` (`pub mod sign_ins;`, `PROTOCOL` and its history), `crates/core/src/event.rs` (`EventKind::SignInsUpdated {}`, `TYPES` from 13 to 14, `type_name`, `every_kind()` in its tests), `crates/core/src/schema_helpers.rs` (`opt_date`), `tools/contractgen/src/lib.rs` (`collect_schemas`: three entries), `crates/app/src/model.rs` and `crates/app/src/shell_state/domains.rs` (the exhaustive matches: `SignInsUpdated {}` beside `SecretsUpdated {}`, doing nothing; plan 3 gives it a meaning)
- Regenerated: `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`
- Test: `crates/core/src/sign_ins.rs`, `crates/core/src/event.rs`

**Interfaces:**
- Consumes: `smithagents_core::agent::AgentProgram`, `crate::schema_helpers::{date_time, opt_date_time}`.
- Produces:
  ```rust
  // smithagents_core::sign_ins
  pub const INTERVAL_CHOICES: [u32; 6] = [5, 15, 30, 60, 240, 1440];
  pub const DEFAULT_INTERVAL_MINS: u32 = 15;

  pub struct SignInsOverview { pub interval_mins: Option<u32>, pub sign_ins: Vec<SignIn> }
  pub struct SignIn {
      pub id: String, pub kind: SignInKind, pub program: Option<AgentProgram>,
      pub plugin_id: Option<String>, pub name: String, pub state: SignInState,
      pub checking: bool, pub message: Option<String>,
      pub checked_at: Option<DateTime<Utc>>,          // opt_date_time
      pub sign_in: Option<HowToSignIn>, pub sign_out: Option<HowToSignOut>,
      pub agents: Option<AgentsSignIn>,
  }
  #[serde(rename_all = "snake_case")] pub enum SignInKind { Agents, Provider, Plugin, App }
  #[serde(rename_all = "snake_case")]
  pub enum SignInState { SignedIn, SignedOut, Refused, OtherSignIn, Unknown, Unchecked }
  impl SignInState {
      pub fn worse(self, other: SignInState) -> SignInState;   // by the design's order
      pub fn counts_as_signed_out(self) -> bool;               // refused, signed_out, other_sign_in
  }
  #[serde(tag = "how", rename_all = "snake_case")]
  pub enum HowToSignIn {
      Run { label: String, run: Vec<String>, env: BTreeMap<String, String>, help: Option<String> },
      Token { variable: String },
      Secrets { help: Option<String> },
  }
  pub struct HowToSignOut {
      pub label: String, pub run: Option<Vec<String>>, pub env: BTreeMap<String, String>,
      pub by_daemon: bool,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub help: Option<String>,
  }
  pub struct AgentsSignIn {
      pub choice: SignInChoice, pub variables: Vec<String>, pub folder: Option<String>,
      pub label: Option<String>,
      pub assigned_on: Option<NaiveDate>,             // opt_date
      pub auth_method: Option<String>, pub account: Option<Account>,
      pub ends_at: Option<DateTime<Utc>>,             // opt_date_time
      pub ends_by: Option<EndsBy>, pub last_turn: Option<LastTurn>, pub hold: Option<SignInHold>,
  }
  #[serde(rename_all = "snake_case")] pub enum SignInChoice { Machine, OwnFolder, Secrets }
  pub struct Account { pub email: Option<String>, pub organization: Option<String>, pub subscription: Option<String> }
  impl fmt::Debug for Account { /* writes `..` and nothing else */ }
  #[serde(rename_all = "snake_case")] pub enum EndsBy { TokenYear, Login }
  pub struct LastTurn { pub at: DateTime<Utc>, pub found: TurnFound }
  #[serde(rename_all = "snake_case")] pub enum TurnFound { Assigned, Ran, Other, Refused, NotSignIn, Nothing }
  pub struct SignInHold { pub reason: SignInHoldReason, pub since: DateTime<Utc> }
  #[serde(rename_all = "snake_case")]
  pub enum SignInHoldReason { Refused, AccountOnHold, Organization, SignedOut, OtherSignIn, Gone, Limit, Failing }
  #[serde(deny_unknown_fields)] pub struct SignInCheckRequest { #[serde(default)] pub id: Option<String> }
  #[serde(deny_unknown_fields)] pub struct SignInSettingsRequest { pub interval_mins: Option<u32> }

  // smithagents_core::event
  EventKind::SignInsUpdated {}          // "sign_ins_updated"
  // crate::schema_helpers (schema feature)
  pub(crate) fn opt_date(_gen: &mut SchemaGenerator) -> Schema;   // ["string","null"], format "date"
  ```
  Every type derives `Debug` (but `Account`), `Clone`, `PartialEq`, `Serialize`, `Deserialize` and the schema; the enums also `Copy` and `Eq`. A member with `#[serde(default)]` only where shown: every row member is always sent (`null` when empty).

- [ ] **Step 1: Write the failing tests** (`crates/core/src/sign_ins.rs`, `mod tests`; `time(s)` parses RFC 3339 as `event.rs`' tests do)

  ```rust
  #[test]
  fn a_provider_row_is_the_design_s_json() {
      let row = SignIn {
          id: "provider:fake-vault".into(), kind: SignInKind::Provider, program: None,
          plugin_id: Some("fake-vault".into()), name: "Fake Vault".into(),
          state: SignInState::SignedOut, checking: false,
          message: Some("Fake Vault is not signed in".into()),
          checked_at: Some(time("2026-11-29T10:30:00Z")),
          sign_in: Some(HowToSignIn::Run { label: "Fake Vault CLI".into(),
              run: vec!["fake-vault".into(), "login".into()], env: BTreeMap::new(), help: None }),
          sign_out: Some(HowToSignOut { label: "Fake Vault CLI".into(),
              run: Some(vec!["fake-vault".into(), "logout".into()]), env: BTreeMap::new(),
              by_daemon: false, help: None }),
          agents: None,
      };
      let json = json!({
          "id": "provider:fake-vault", "kind": "provider", "program": null,
          "plugin_id": "fake-vault", "name": "Fake Vault", "state": "signed_out",
          "checking": false, "message": "Fake Vault is not signed in",
          "checked_at": "2026-11-29T10:30:00Z",
          "sign_in": {"how": "run", "label": "Fake Vault CLI", "run": ["fake-vault", "login"], "env": {}, "help": null},
          "sign_out": {"label": "Fake Vault CLI", "run": ["fake-vault", "logout"], "env": {}, "by_daemon": false},
          "agents": null
      });
      assert_eq!(serde_json::to_value(&row).unwrap(), json);
      assert_eq!(serde_json::from_value::<SignIn>(json).unwrap(), row);
  }

  #[test]
  fn an_agents_row_names_every_member() {
      // the agents row of plan 1: machine, nothing assigned, Claude Code's readings
      let json = serde_json::to_value(&claude_code_row()).unwrap();
      assert_eq!(json["agents"], json!({
          "choice": "machine", "variables": [], "folder": null, "label": null,
          "assigned_on": null, "auth_method": "claude.ai",
          "account": {"email": "owner@example.com", "organization": "Example Org", "subscription": "max"},
          "ends_at": "2026-12-20T17:04:11Z", "ends_by": "login",
          "last_turn": null, "hold": null
      }));
      assert_eq!(json["sign_in"], json!({"how": "run", "label": "Claude Code",
          "run": ["claude", "auth", "login"], "env": {}, "help": null}));
      assert_eq!(serde_json::to_value(HowToSignIn::Token { variable: "CLAUDE_CODE_OAUTH_TOKEN".into() }).unwrap(),
                 json!({"how": "token", "variable": "CLAUDE_CODE_OAUTH_TOKEN"}));
      assert_eq!(serde_json::to_value(HowToSignIn::Secrets { help: Some("Run: gh auth login".into()) }).unwrap(),
                 json!({"how": "secrets", "help": "Run: gh auth login"}));
      // plan 2's members read back: an own folder, a label, a date, a turn and a hold
      let later: AgentsSignIn = serde_json::from_value(json!({
          "choice": "own_folder", "variables": [], "folder": "/path/to/home/claude-config",
          "label": "Max (personal)", "assigned_on": "2026-11-29", "auth_method": null, "account": null,
          "ends_at": null, "ends_by": null,
          "last_turn": {"at": "2026-11-29T10:42:07Z", "found": "refused"},
          "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z"}})).unwrap();
      assert_eq!(later.hold.unwrap().reason, SignInHoldReason::Refused);
      assert_eq!(later.last_turn.unwrap().found, TurnFound::Refused);
      assert_eq!(later.assigned_on, NaiveDate::from_ymd_opt(2026, 11, 29));
  }

  #[test]
  fn the_account_never_shows_in_debug() {
      let row = claude_code_row();
      let overview = SignInsOverview { interval_mins: Some(15), sign_ins: vec![row.clone()] };
      let text = format!("{row:?} {overview:?} {:?}", row.agents);
      assert!(text.contains("account: Some(..)"), "{text}");
      for value in ["owner@example.com", "Example Org", "\"max\""] {
          assert!(!text.contains(value), "{value} is in {text}");
      }
  }

  #[test]
  fn the_worst_state_comes_first() {
      use SignInState::*;
      let order = [Refused, SignedOut, OtherSignIn, Unknown, Unchecked, SignedIn];
      for (i, worse) in order.iter().enumerate() {
          for better in &order[i..] {
              assert_eq!(worse.worse(*better), *worse);
              assert_eq!(better.worse(*worse), *worse);
          }
      }
      assert_eq!(order.map(SignInState::counts_as_signed_out),
                 [true, true, true, false, false, false]);
  }

  #[test]
  fn the_request_bodies_refuse_what_they_do_not_know() {
      assert_eq!(serde_json::from_value::<SignInCheckRequest>(json!({})).unwrap().id, None);
      assert!(serde_json::from_value::<SignInCheckRequest>(json!({"id": "agents:codex", "x": 1})).is_err());
      assert_eq!(serde_json::from_value::<SignInSettingsRequest>(json!({"interval_mins": null})).unwrap().interval_mins, None);
      assert!(serde_json::from_value::<SignInSettingsRequest>(json!({"interval_mins": 15, "y": 0})).is_err());
      assert_eq!((INTERVAL_CHOICES, DEFAULT_INTERVAL_MINS), ([5, 15, 30, 60, 240, 1440], 15));
  }
  ```
  And in `event.rs`' `every_kind()`: `(EventKind::SignInsUpdated {}, r#"{"type":"sign_ins_updated","data":{}}"#.to_owned())`; its existing tests then check `TYPES` and `type_name`.

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-core sign_ins 2>&1 | head -30`. Expected: `could not find sign_ins`.
- [ ] **Step 3: Write the types** as under Interfaces, with a doc comment on each saying what the design says of it (in the daemon's words: no "Workspace" in `crates/core/src`). `SignInState::worse` ranks by a private `fn rank(self) -> u8` in the design's order. `Account`'s `Debug` writes `..`, so `Option<Account>` prints `Some(..)`.
- [ ] **Step 4: The event, the app's matches, `PROTOCOL`.** Add the kind (doc: `The sign-ins overview changed: a state, a check starting or ending, a sentence, a time or the settings. It carries nothing; a client reads GET /v1/sign-ins.`), `TYPES` (14), `type_name`; in `crates/app/src/model.rs` add `| EventKind::SignInsUpdated {}` to the arm that answers `false` with `SecretsUpdated {}`, and in `crates/app/src/shell_state/domains.rs` to the arm with `SecretsUpdated {}` and `ProgramsUpdated {}` that does nothing. Set `PROTOCOL` to the number on `main` when this task is built, plus one (read `crates/core/src/lib.rs` on the worktree's base), with its history line; Task 12's Step 1 sets it again after the rebase.
- [ ] **Step 5: Make the wire files again.** Add `("SignInCheckRequest", …)`, `("SignInSettingsRequest", …)` and `("SignInsOverview", …)` to `collect_schemas` in name order (the array's length in its type goes up by three over what the worktree's base holds when this task is built, 54 on `b426656`; Task 12's Step 1 counts again after the rebase), then `cargo run -p contractgen -- generate` and `cargo run -p contractgen -- check` (exit 0), and `cargo test -p smithagents-core --test wire_schema`.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 7: Commit** the code and the three generated files — `feat(core): sign-ins on the wire`, naming the new `PROTOCOL` in the body.

---

### Task 2: `[sign_in]` in the manifest

A plugin says how a person signs in: a declaration (`label`, `secrets`, `help`) and a binding (`[sign_in.command]`). GitHub's manifest and the test vault's gain theirs. The contract version is not raised.

**Files:**
- Modify: `crates/plugin-protocol/src/manifest.rs` (`SignInDecl`, `SignInCommand`; `Manifest` gains a private `sign_in: Option<SignInDecl>` and `Manifest::sign_in()`, beside `provides`; `RawManifest` gains `#[serde(default)] sign_in`; `Manifest::parse` moves it over and calls `check_sign_in(&m)?` after `actions::check_actions`; seven `ManifestError` variants and their `rule()`; `collect_unknown_fields` gains `"sign_in"` in `TOP_KEYS` and an arm calling a new `inspect_sign_in`), `crates/plugin-protocol/src/lib.rs` (re-export `SignInDecl`, `SignInCommand`; the crate doc's list of declarations), `plugins/github/plugin.toml`, `crates/server/tests/common/vault.rs` (`VAULT_MANIFEST`)
- Test: `crates/plugin-protocol/tests/manifest.rs`, `plugins/github/tests/manifest.rs`

**Interfaces:**
- Consumes: `check_text`, `MAX_LABEL_CHARS`, `CommandDecl`, `SecretDecl` (after parse a secret's `hosts` is empty only for a secret a command's `env` names).
- Produces:
  ```rust
  /// `[sign_in]`: whether and how a person signs the plugin in. A
  /// declaration the host reads; the contract version is not raised.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[non_exhaustive]
  pub struct SignInDecl {
      #[serde(default)] pub label: Option<String>,        // 1 to 64 characters; the plugin's name when absent
      #[serde(default)] pub secrets: Option<Vec<String>>, // declared keys; absent: every secret with hosts
      #[serde(default)] pub help: Option<String>,         // at most 300 characters
      #[serde(default)] pub command: Option<SignInCommand>,
  }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[non_exhaustive]
  pub struct SignInCommand {
      pub command: String,                                // one of [[commands]]
      pub sign_in: Vec<String>,                           // shown; never run by the daemon
      #[serde(default)] pub sign_out: Option<Vec<String>>,
      #[serde(default)] pub check: Option<Vec<String>>,   // run by the daemon to check
      #[serde(default)] pub signed_out_exit: Vec<i32>,
  }
  impl SignInDecl {
      /// The keys the sign-in is made of: `secrets`, or every secret of `declared` with hosts.
      pub fn secret_keys(&self, declared: &[SecretDecl]) -> Vec<String>;
  }
  impl Manifest { pub fn sign_in(&self) -> Option<&SignInDecl>; }
  // ManifestError (unit variants; each Display is its rule, quoting nothing):
  SignInUnknownSecret      // "a sign-in names a secret the plugin does not declare"
  SignInRepeatedSecret     // "a sign-in names a secret twice"
  SignInNothingToCheck     // "a sign-in with no secrets needs a check command"
  SignInUnknownCommand     // "a sign-in's command is not one the plugin declares"
  SignInBadArgument        // "a sign-in's command has an argument that is empty, too long or holds a control character, or more than 16"
  SignInExitWithoutCheck   // "a sign-in's signed_out_exit needs a check command"
  SignInBadExit            // "a sign-in's exit codes must be 1 to 255"
  ```
  `check_sign_in`, in this order, stopping at the first: `label` through `check_text(label, 64, || "sign_in label".into())`; `help` through `check_text(help, 300, || "sign_in help".into())`; each of `secrets` declared (`SignInUnknownSecret`) and named once (`SignInRepeatedSecret`); `command` one of `[[commands]]` (`SignInUnknownCommand`; a command with `env` is allowed); `sign_in`, `sign_out` and `check` each at most 16 arguments of 1 to 128 characters with no `char::is_control` (`SignInBadArgument`); `signed_out_exit` not empty without `check` (`SignInExitWithoutCheck`); each code `1..=255` (`SignInBadExit`); the resolved keys (`secret_keys`) empty without a `check` (`SignInNothingToCheck`, Decision 19). A function of its own, under 100 lines.

- [ ] **Step 1: Write the failing tests** (`crates/plugin-protocol/tests/manifest.rs`; `vault(table)` is a contract-1 manifest with the fake vault's `[[commands]]` (`name = "fake-vault"`, `label = "Fake Vault CLI"`, `env = { FAKE_VAULT_CONFIG = "config" }`), its `[[secrets]]` `config` and a second secret `token` with `hosts = ["vault.example"]` and top-level `hosts = ["vault.example"]`, then `table`)

  ```rust
  const FAKE_VAULT_SIGN_IN: &str = "[sign_in]\nlabel = \"Fake Vault\"\nsecrets = []\n\
      help = \"Sign in with the Fake Vault CLI where the daemon runs.\"\n\n\
      [sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\nsign_out = [\"logout\"]\n\
      check = [\"status\"]\nsigned_out_exit = [4]\n";

  #[test]
  fn the_fake_vault_s_sign_in_reads_as_written() {
      let m = Manifest::parse_strict(&vault(FAKE_VAULT_SIGN_IN)).unwrap();
      let s = m.sign_in().unwrap();
      assert_eq!(s.label.as_deref(), Some("Fake Vault"));
      assert_eq!(s.secrets.as_deref(), Some(&[][..]));
      assert_eq!(s.help.as_deref(), Some("Sign in with the Fake Vault CLI where the daemon runs."));
      let c = s.command.as_ref().unwrap();
      assert_eq!((c.command.as_str(), c.sign_in.as_slice()), ("fake-vault", &["login".to_owned()][..]));
      assert_eq!(c.check.as_deref(), Some(&["status".to_owned()][..]));
      assert_eq!(c.signed_out_exit, [4]);
      assert!(s.secret_keys(m.secrets()).is_empty());
  }

  #[test]
  fn without_secrets_a_sign_in_is_every_secret_with_hosts() {
      let m = Manifest::parse(&vault("[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\n")).unwrap();
      assert_eq!(m.sign_in().unwrap().secret_keys(m.secrets()), ["token"]);   // not `config`: no hosts
      assert_eq!(Manifest::parse(&vault("")).unwrap().sign_in(), None);
  }

  #[test]
  fn each_sign_in_rule_refuses_with_its_own_error() {
      let cases: [(&str, ManifestError, &str); 9] = [
          ("[sign_in]\nsecrets = [\"nope\"]\n", ManifestError::SignInUnknownSecret,
           "a sign-in names a secret the plugin does not declare"),
          ("[sign_in]\nsecrets = [\"token\", \"token\"]\n", ManifestError::SignInRepeatedSecret,
           "a sign-in names a secret twice"),
          ("[sign_in]\nsecrets = []\n", ManifestError::SignInNothingToCheck,
           "a sign-in with no secrets needs a check command"),
          ("[sign_in.command]\ncommand = \"gh\"\nsign_in = [\"auth\"]\n", ManifestError::SignInUnknownCommand,
           "a sign-in's command is not one the plugin declares"),
          ("[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"\"]\n", ManifestError::SignInBadArgument,
           "a sign-in's command has an argument that is empty, too long or holds a control character, or more than 16"),
          ("[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"log\\nin\"]\n", ManifestError::SignInBadArgument, ""),
          (&format!("[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [{}]\n", ["\"a\""; 17].join(", ")),
           ManifestError::SignInBadArgument, ""),
          ("[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\nsigned_out_exit = [4]\n",
           ManifestError::SignInExitWithoutCheck, "a sign-in's signed_out_exit needs a check command"),
          ("[sign_in.command]\ncommand = \"fake-vault\"\nsign_in = [\"login\"]\ncheck = [\"status\"]\nsigned_out_exit = [256]\n",
           ManifestError::SignInBadExit, "a sign-in's exit codes must be 1 to 255"),
      ];
      for (table, error, rule) in cases {
          let refused = Manifest::parse(&vault(table)).unwrap_err();
          assert_eq!(refused, error, "{table}");
          if !rule.is_empty() {
              assert_eq!((refused.rule(), refused.to_string().as_str()), (rule, rule));
          }
      }
  }

  #[test]
  fn the_label_and_the_help_are_bounded() {
      let long = |field: &str, n: usize| vault(&format!("[sign_in]\n{field} = \"{}\"\n", "x".repeat(n)));
      assert_eq!(Manifest::parse(&long("label", 65)).unwrap_err(),
                 ManifestError::BadText { field: "sign_in label".into(), max: 64 });
      assert_eq!(Manifest::parse(&long("help", 301)).unwrap_err(),
                 ManifestError::BadText { field: "sign_in help".into(), max: 300 });
      assert!(Manifest::parse(&long("label", 64)).is_ok() && Manifest::parse(&long("help", 300)).is_ok());
  }

  #[test]
  fn a_binding_this_build_does_not_know_is_a_note_and_refused_strictly() {
      let text = vault("[sign_in.code]\nfunction = \"check\"\n");
      assert!(Manifest::parse(&text).unwrap().notes().iter()
          .any(|n| *n == ManifestNote::UnknownField { path: "sign_in.code".into() }));
      assert_eq!(Manifest::parse_strict(&text).unwrap_err(),
                 ManifestError::UnknownField { path: "sign_in.code".into() });
  }
  ```
  The fake vault's own `[sign_in.command]` names a command with `env` (`fake-vault`): `the_fake_vault_s_sign_in_reads_as_written` pins that it is allowed. In `plugins/github/tests/manifest.rs`:

  ```rust
  #[test]
  fn the_sign_in_shows_gh_s_login_and_logout_and_checks_through_the_token() {
      let m = manifest();
      let s = m.sign_in().expect("GitHub declares [sign_in.command]");
      assert_eq!((s.label.as_deref(), s.secrets.as_deref(), s.help.as_deref()), (None, None, None));
      let c = s.command.as_ref().unwrap();
      assert_eq!(c.command, "gh");
      assert_eq!(c.sign_in, ["auth", "login"]);
      assert_eq!(c.sign_out.as_deref(), Some(&["auth".to_owned(), "logout".to_owned()][..]));
      assert_eq!((c.check.as_deref(), c.signed_out_exit.as_slice()), (None, &[][..]));
      assert_eq!(s.secret_keys(m.secrets()), ["token"]);
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-protocol --test manifest sign_in 2>&1 | tail -20`. Expected: `no method named sign_in`.
- [ ] **Step 3: Write the declaration, the check and the inspection** as under Interfaces. `inspect_sign_in(val, path, out)` inspects `["label", "secrets", "help", "command"]` and, under `command`, `["command", "sign_in", "sign_out", "check", "signed_out_exit"]`, as the `provides` arm does. Each new `ManifestError` variant gets its `#[error(...)]` and `rule()` sentence, the same text (as the `Agent*` variants do).
- [ ] **Step 4: The two manifests.** Append to `plugins/github/plugin.toml`, after `[[secrets]]`, with a comment line `# Shown to the owner; never run by the daemon. The secret's gh auth token is the check.`:
  ```toml
  [sign_in.command]
  command = "gh"
  sign_in = ["auth", "login"]
  sign_out = ["auth", "logout"]
  ```
  and append `FAKE_VAULT_SIGN_IN`'s table, exactly as in the design's example, to `VAULT_MANIFEST` in `crates/server/tests/common/vault.rs`, and say so in its doc comment. The existing secrets tests run on unchanged.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 6: Commit** — `feat(plugin-protocol): a plugin's [sign_in], and GitHub's`.

---

### Task 3: What the service reads

Four readers, each tested on its own: the record, the programs in use, each plugin's sign-in facts, and the agents' environment with its failure in parts.

**Files:**
- Create: `crates/server/src/sign_ins/mod.rs` (`pub mod record;` and the module doc only, for now), `crates/server/src/sign_ins/record.rs`, `crates/server/src/plugins/manager/sign_in.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod sign_ins;`), `crates/server/src/store/agents.rs` (`programs_in_use`), `crates/server/src/store/mod.rs` (one test in its `mod tests`), `crates/server/src/plugins/manager.rs` (`mod sign_in;`, `pub use sign_in::PluginSignIn;`), `crates/server/src/plugins/mod.rs` (re-export `PluginSignIn`), `crates/server/src/plugins/manager/status.rs` (`raw_state` becomes `pub(super)`), `crates/server/src/secrets/agent_env.rs` (`EnvFailure`), `crates/server/src/secrets/mod.rs` (`Inner::agent_env` answers `Result<AgentEnv, EnvFailure>`; `agent_env_parts`; the trait methods map the failure to today's sentences)
- Test: `crates/server/src/sign_ins/record.rs`, `crates/server/src/store/mod.rs`, `crates/server/tests/plugin_sign_in.rs` (new), `crates/server/tests/secrets.rs`

**Interfaces:**
- Consumes: `Store::{get_setting, set_setting, agent_defaults}`, `AgentProgram`, `Manifest::sign_in` (Task 2), `status::raw_state`, `secrets::agent_env::{unresolved, file_unusable}`.
- Produces:
  ```rust
  // crate::sign_ins::record
  pub const SIGN_INS_KEY: &str = "sign_ins";
  pub const RECORD_VERSION: u32 = 2;
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct SignInsRecord {
      #[serde(default = "record_version")] pub version: u32,
      #[serde(default = "default_interval")] pub interval_mins: Option<u32>,
      #[serde(flatten)] pub other: serde_json::Map<String, serde_json::Value>,
  }
  impl Default for SignInsRecord { /* version 2, Some(15), no other member */ }
  impl SignInsRecord {
      /// `interval_mins` when it is one of INTERVAL_CHOICES or None; else the default.
      pub fn interval_mins(&self) -> Option<u32>;
      pub fn interval(&self) -> Option<Duration>;
  }
  /// The record, or the default when there is none or it cannot be read (logged at warn, by key).
  pub async fn load(store: &Store) -> SignInsRecord;
  /// # Errors
  /// The store's, when the record cannot be written.
  pub async fn save(store: &Store, record: &SignInsRecord) -> Result<(), StoreError>;

  // crate::store (agents.rs)
  /// # Errors …
  pub async fn programs_in_use(&self) -> Result<BTreeSet<AgentProgram>, StoreError>;

  // crate::plugins
  #[derive(Debug, Clone)]
  pub struct PluginSignIn {
      pub plugin_id: String, pub name: String, pub builtin: bool, pub enabled: bool,
      pub provider: bool,                          // declares [provides.secrets]
      pub state: PluginState,                      // raw: no command is checked for it
      pub decl: Option<SignInDecl>,
      pub keys: Vec<String>,                       // SignInDecl::secret_keys, or every secret with hosts
      pub helps: BTreeMap<String, String>,         // key → its help, for the secrets that have one
      pub labels: BTreeMap<String, String>,        // [[commands]] name → label
  }
  impl PluginManager { pub async fn sign_in_plugins(&self) -> Vec<PluginSignIn>; }  // load order; runs nothing

  // crate::secrets
  #[derive(Debug, Clone, PartialEq)]
  pub enum EnvFailure {
      /// secrets.toml cannot be used: its sentence.
      File(String),
      /// Each variable that did not resolve, with its sentence, sorted by name.
      Variables(Vec<(String, String)>),
  }
  impl EnvFailure { pub fn sentence(&self) -> String; }   // today's file_unusable / unresolved text
  impl SecretsService {
      /// The agents' environment as `agent_env_except` resolves it, its failure in parts.
      /// # Errors
      /// [`EnvFailure`] when the file cannot be used or a variable does not resolve.
      pub async fn agent_env_parts(&self, skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync))
          -> Result<AgentEnv, EnvFailure>;
  }
  ```
  `programs_in_use` is the default program, then `SELECT DISTINCT program FROM agents WHERE closed_at IS NULL` and `SELECT DISTINCT program FROM intents WHERE state <> 'resolved' AND program IS NOT NULL` (spelled as `enum_to_str` writes them), each read with `enum_from_str`, a spelling this build does not know skipped.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/sign_ins/record.rs
  #[test]
  fn a_missing_interval_is_fifteen_null_is_only_when_asked_and_another_number_the_default() {
      let read = |v: Value| serde_json::from_value::<SignInsRecord>(v).unwrap().interval_mins();
      assert_eq!(read(json!({"version": 2})), Some(15));
      assert_eq!(read(json!({"version": 2, "interval_mins": null})), None);
      assert_eq!(read(json!({"interval_mins": 7})), Some(15));
      assert_eq!(read(json!({"interval_mins": 1440})), Some(1440));
  }

  #[test]
  fn what_a_later_build_keeps_in_the_record_survives_a_write() {
      let stored = json!({"version": 2, "interval_mins": 30, "agents": {"claude_code":
          {"choice": "own_folder", "label": "Max (personal)", "assigned_on": "2026-11-29"}}});
      let mut record: SignInsRecord = serde_json::from_value(stored.clone()).unwrap();
      record.interval_mins = Some(60);
      let written = serde_json::to_value(&record).unwrap();
      assert_eq!((written["agents"].clone(), written["interval_mins"].clone()), (stored["agents"].clone(), json!(60)));
  }

  #[tokio::test]
  async fn the_record_lives_in_the_settings_table() {
      let store = Store::open_in_memory().await.unwrap();
      assert_eq!(load(&store).await, SignInsRecord::default());
      save(&store, &SignInsRecord { interval_mins: None, ..SignInsRecord::default() }).await.unwrap();
      assert_eq!(load(&store).await.interval_mins(), None);
      store.set_setting(SIGN_INS_KEY, &json!("not a record")).await.unwrap();
      assert_eq!(load(&store).await, SignInsRecord::default());   // and one warning naming the key
  }

  // crates/server/src/store/mod.rs, mod tests (its `repo`, `agent`, `intent` builders)
  #[tokio::test]
  async fn the_programs_in_use_are_the_default_and_those_of_open_agents_and_unresolved_intents() {
      // a store on a file in a temporary directory, as this module's migration tests open one,
      // and `raw`, a `SqlitePool::connect_with` on the same file as theirs
      let (store, raw, _dir) = store_and_raw_pool().await;
      assert_eq!(store.programs_in_use().await.unwrap(), BTreeSet::from([AgentProgram::ClaudeCode]));
      let r = repo("/path/to/repo");
      store.insert_repo(&r).await.unwrap();
      let codex = Agent { program: AgentProgram::Codex, ..agent(r.id, "codex-open") };
      let agy = Agent { program: AgentProgram::Agy, ..agent(r.id, "agy-closed") };
      store.insert_agent(&codex).await.unwrap();
      store.insert_agent(&agy).await.unwrap();
      store.close_agent(agy.id, Utc::now()).await.unwrap();
      let done = Intent { state: IntentState::Resolved, program: Some(AgentProgram::Agy), ..intent(r.id, "done") };
      store.insert_intent(&done, &version(&done, 1)).await.unwrap();
      assert_eq!(store.programs_in_use().await.unwrap(),
                 BTreeSet::from([AgentProgram::ClaudeCode, AgentProgram::Codex]));
      let queued = Intent { state: IntentState::Queued, program: Some(AgentProgram::Agy), ..intent(r.id, "queued") };
      store.insert_intent(&queued, &version(&queued, 1)).await.unwrap();
      assert_eq!(store.programs_in_use().await.unwrap(),
                 BTreeSet::from([AgentProgram::ClaudeCode, AgentProgram::Agy, AgentProgram::Codex]));
      sqlx::query("UPDATE agents SET program = 'future_program' WHERE id = ?")
          .bind(codex.id.to_string()).execute(&raw).await.unwrap();
      assert_eq!(store.programs_in_use().await.unwrap(),
                 BTreeSet::from([AgentProgram::ClaudeCode, AgentProgram::Agy]), "an unknown spelling is skipped");
  }

  // crates/server/tests/plugin_sign_in.rs (new): a manager over the vault (`common::vault::vault_plugin`),
  // a GitHub-like built-in plugin (`gh` command labelled "GitHub CLI", a `token` secret with
  // `from_command = gh auth token` and the table of Task 2), a plain plugin with one hosts secret
  // and no [sign_in], the same as an installed plugin, and one disabled
  #[tokio::test]
  async fn each_plugin_s_sign_in_facts_are_read_and_nothing_runs() {
      let facts = fx.manager.sign_in_plugins().await;
      let vault = by_id(&facts, "fake-vault");
      assert!(vault.provider && vault.builtin && vault.enabled && vault.keys.is_empty());
      assert_eq!(vault.labels["fake-vault"], "Fake Vault CLI");
      let gh = by_id(&facts, "github-like");
      assert_eq!((gh.keys.clone(), gh.helps["token"].as_str()), (vec!["token".to_owned()], "Run: gh auth login"));
      assert!(!by_id(&facts, "installed-plain").builtin);
      assert!(!by_id(&facts, "off-plain").enabled);
      assert!(fx.vault.calls().is_empty(), "reading the facts ran {:?}", fx.vault.calls());
  }

  // crates/server/tests/secrets.rs, beside `the_agent_environment_is_every_variable_resolved_or_why_not`
  #[tokio::test]
  async fn the_agent_environment_s_failure_comes_in_parts_and_its_sentence_is_unchanged() {
      // [agent_env]: CLAUDE_CODE_OAUTH_TOKEN and NPM_TOKEN point at unset variables, GOOD at a set one
      let parts = fx.svc.agent_env_parts(&|_| false).await.unwrap_err();
      let EnvFailure::Variables(failed) = &parts else { panic!("{parts:?}") };
      assert_eq!(failed.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["CLAUDE_CODE_OAUTH_TOKEN", "NPM_TOKEN"]);
      assert_eq!(fx.svc.agent_env_except(&|_| false).await.unwrap_err(), parts.sentence());
      // the sentence is the one this file's other tests already pin
      // a file that cannot be used: EnvFailure::File, its sentence `file_unusable`'s
  }
  ```
- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-server sign_ins programs_in_use 2>&1 | head -30`, `cargo test -p smithagents-server --test plugin_sign_in --test secrets 2>&1 | head -30`.
- [ ] **Step 3: Write the record, the query, the facts and the parts** as under Interfaces. `Inner::agent_env` keeps its body and returns `EnvFailure`; `impl AgentEnvSource for SecretsService` maps `Err(failure)` to `failure.sentence()`, so every existing caller and test reads the same text. `load` logs `sign-in settings cannot be read; the defaults are used` with `key = SIGN_INS_KEY` and nothing of the stored text.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit** — `feat(server): what the sign-in service reads: its record, the programs in use, the plugins' sign-ins`.

---

### Task 4: The rows

Every row the overview shows, derived from what Task 3 reads: pure functions, no process, no store.

**Files:**
- Create: `crates/server/src/sign_ins/rows.rs`
- Modify: `crates/server/src/sign_ins/mod.rs` (`pub mod rows;`; `RowPlan`, `RowCheck`, `DeclaredCheck`)
- Test: `crates/server/src/sign_ins/rows.rs`

**Interfaces:**
- Consumes: `SecretsOverview` (`plugins[].secrets[]`, `providers[]`, `agent_env[]`), `SecretState`, `SecretOrigin::Provider`, `PluginSignIn`, `PluginState::NeedsAuth`, `SignInRules`, `AgentProvider::{program, command}`, `programs::{can_run, Unusable}`, `plugins::clean_message`.
- Produces:
  ```rust
  // crate::sign_ins
  #[derive(Debug, Clone, PartialEq)]
  pub struct RowPlan { pub row: SignIn, pub check: RowCheck }
  #[derive(Debug, Clone, PartialEq)]
  pub enum RowCheck {
      /// Nothing runs: agy, Codex, an installed plugin, a plugin with nothing to run.
      None,
      /// `claude auth status --json`.
      ClaudeCode,
      /// A1's check of these plugins' secrets, then the declared check, if any.
      Plugin { secrets_of: Vec<String>, declared: Option<DeclaredCheck> },
  }
  #[derive(Debug, Clone, PartialEq)]
  pub struct DeclaredCheck {
      pub plugin_id: String, pub name: String, pub command: String, pub label: String,
      pub args: Vec<String>, pub signed_out_exit: Vec<i32>,
  }

  // crate::sign_ins::rows
  pub fn sign_in_state(state: SecretState) -> SignInState;   // the design's mapping
  pub fn plugin_row(plugin: &PluginSignIn, overview: &SecretsOverview) -> Option<RowPlan>;
  pub fn provider_row(plugin: &PluginSignIn, overview: &SecretsOverview) -> Option<RowPlan>;
  pub struct AgentsFacts<'a> {
      pub program: AgentProgram, pub label: &'a str, pub command: &'a str,
      pub variables: Vec<String>,                 // its sign-in variables [agent_env] names, sorted
  }
  pub fn agents_row(facts: &AgentsFacts<'_>) -> RowPlan;      // `unchecked` until a check, or E1's sentence
  pub fn ordered(rows: Vec<RowPlan>) -> Vec<RowPlan>;         // agents by program, providers by name, plugins by name
  pub fn not_assigned(program: AgentProgram) -> String;       // Decision 8's sentence
  ```
  The rules, each from the design or a decision: a row only for an enabled plugin; `provider_row` for a plugin with `provider`, `plugin_row` for one without that declares `[sign_in]` or has a key; `name` is `[sign_in].label` or the plugin's name; a plugin row's state is the worst of its keys' mapped states (`ok` → `signed_in`; `signed_out`, `not_set`, `empty` → `signed_out`; `unavailable`, `failed` → `unknown`; `unchecked` → `unchecked`), `refused` when its state is `needs_auth` with an empty `missing` (message `NAME refused the sign-in: MESSAGE`, the message through `clean_message`), `unchecked` when it has no key; its message as Decision 11 says; `checked_at` the newest of its keys'; a provider row with `usable: false` is `unknown` with A1's sentence; with no check, the worst of the secrets and agent variables whose origin is `Provider { provider: <its id> }`, or `unchecked` with `Nothing points at NAME yet.` when none; `sign_in`/`sign_out` as Decision 20 and the design's "Signing in" say: `run` with `[command] + sign_in` and the command's label for a built-in plugin with `[sign_in.command]`, else `{"how": "secrets", "help": <[sign_in].help, else the first key's help>}` and no `sign_out`; the check: `RowCheck::Plugin { secrets_of, declared }` where `declared` is `Some` only for a built-in plugin with a `check`, `secrets_of` the plugin itself (a plugin row), nothing (a provider with a check), or the plugins whose keys point at it (a provider without); an agents row's `agents` is `{choice: machine, variables, everything else null}`, and its check `ClaudeCode` for Claude Code, else `None` with `unknown` and `Unusable::Unsupported { program }.for_message()` when `!can_run(program)`, else `unchecked`.

- [ ] **Step 1: Write the failing tests** (`rows.rs`, `mod tests`; `overview(...)`, `secret(key, state, message)` and `facts(...)` build the inputs by hand, except each `PluginSignIn`'s `decl`: `SignInDecl` and `SignInCommand` are `#[non_exhaustive]` in `smithagents-plugin-protocol`, so no literal of them compiles here, and every builder (`facts`, `github_like()`, `vault_facts()`, `installed`, `disabled`, `with_state`) takes `decl` from `Manifest::parse(TEXT).unwrap().sign_in().cloned()` of a small manifest text written in the test module: `GITHUB_LIKE` (the `gh` command, the `token` secret and Task 2's GitHub table) and `VAULT_LIKE` (Task 2's `FAKE_VAULT_SIGN_IN` over the vault's command and `[provides.secrets]`))

  ```rust
  #[test]
  fn a_plugin_without_a_sign_in_table_has_a_row_of_its_secrets() {
      let plain = facts("jira", "Jira", None, &["token"], &[("token", "Point the token in Secrets.")]);
      let o = overview(&[("jira", &[secret("token", SecretState::NotSet, Some("nothing is set"))])]);
      let plan = plugin_row(&plain, &o).unwrap();
      assert_eq!((plan.row.id.as_str(), plan.row.kind, plan.row.state), ("plugin:jira", SignInKind::Plugin, SignInState::SignedOut));
      assert_eq!(plan.row.message.as_deref(), Some("nothing is set"));
      assert_eq!(plan.row.sign_in, Some(HowToSignIn::Secrets { help: Some("Point the token in Secrets.".into()) }));
      assert_eq!((plan.row.sign_out.clone(), plan.check), (None, RowCheck::Plugin { secrets_of: vec!["jira".into()], declared: None }));
  }

  #[test]
  fn github_s_row_shows_its_commands_and_checks_through_its_secret() {
      let plan = plugin_row(&github_like(), &overview(&[("github", &[secret("token", SecretState::Ok, None)])])).unwrap();
      assert_eq!((plan.row.state, plan.row.message.clone()), (SignInState::SignedIn, None));
      assert_eq!(plan.row.sign_in, Some(HowToSignIn::Run { label: "GitHub CLI".into(),
          run: vec!["gh".into(), "auth".into(), "login".into()], env: BTreeMap::new(), help: None }));
      assert_eq!(plan.row.sign_out.unwrap().run, Some(vec!["gh".into(), "auth".into(), "logout".into()]));
  }

  #[test]
  fn the_worst_secret_decides_and_a_refusal_is_worst_of_all() {
      let two = facts("jira", "Jira", None, &["a", "b"], &[]);
      let row = |a: SecretState, b: SecretState| plugin_row(&two, &overview(&[("jira", &[
          secret("a", a, (a != SecretState::Ok).then_some("a is wrong")),
          secret("b", b, (b != SecretState::Ok).then_some("b is wrong"))])])).unwrap().row;
      let one = row(SecretState::Ok, SecretState::Unavailable);
      assert_eq!((one.state, one.message.as_deref()), (SignInState::Unknown, Some("b is wrong")));
      let both = row(SecretState::SignedOut, SecretState::Unavailable);
      assert_eq!((both.state, both.message.as_deref()), (SignInState::SignedOut, Some("a: a is wrong; b: b is wrong")));
      let refused = with_state(two.clone(), PluginState::NeedsAuth { missing: vec![], message: "bad\ncredentials".into() });
      let r = plugin_row(&refused, &overview(&[("jira", &[secret("a", SecretState::Ok, None), secret("b", SecretState::Ok, None)])])).unwrap().row;
      assert_eq!((r.state, r.message.as_deref()), (SignInState::Refused, Some("Jira refused the sign-in: bad credentials")));
      let missing = with_state(two, PluginState::NeedsAuth { missing: vec!["b".into()], message: "b is not set".into() });
      let m = plugin_row(&missing, &overview(&[("jira", &[secret("a", SecretState::Ok, None), secret("b", SecretState::NotSet, Some("b is not set"))])])).unwrap().row;
      assert_eq!((m.state, m.message.as_deref()), (SignInState::SignedOut, Some("b is not set")), "a missing key: the secrets decide");
  }

  #[test]
  fn an_installed_plugin_shows_its_help_only_and_runs_nothing() {
      let plan = plugin_row(&installed(github_like()), &o).unwrap();
      assert_eq!(plan.row.sign_in, Some(HowToSignIn::Secrets { help: Some("Run: gh auth login".into()) }));
      assert_eq!(plan.row.sign_out, None);
      assert!(matches!(plan.check, RowCheck::Plugin { declared: None, .. }));
  }

  #[test]
  fn a_provider_row_comes_from_its_check_or_what_points_at_it() {
      let vault = vault_facts();   // [sign_in] of Task 2: secrets = [], check = ["status"]
      let plan = provider_row(&vault, &overview_with_provider(true, None)).unwrap();
      assert_eq!((plan.row.id.as_str(), plan.row.name.as_str(), plan.row.state), ("provider:fake-vault", "Fake Vault", SignInState::Unchecked));
      assert_eq!(plan.check, RowCheck::Plugin { secrets_of: vec![], declared: Some(DeclaredCheck {
          plugin_id: "fake-vault".into(), name: "Fake Vault".into(), command: "fake-vault".into(),
          label: "Fake Vault CLI".into(), args: vec!["status".into()], signed_out_exit: vec![4] }) });
      // unusable: unknown with A1's sentence
      let off = provider_row(&vault, &overview_with_provider(false, Some("Fake Vault needs Fake Vault CLI (fake-vault): not installed"))).unwrap();
      assert_eq!((off.row.state, off.row.message.as_deref()), (SignInState::Unknown, Some("Fake Vault needs Fake Vault CLI (fake-vault): not installed")));
      // no [sign_in], nothing points at it: unchecked, "Nothing points at Fake Vault yet."
      // no [sign_in], a secret points at it that is signed_out: signed_out with that secret's sentence
  }

  #[test]
  fn a_disabled_plugin_has_no_row() { assert_eq!(plugin_row(&disabled(github_like()), &o), None); }

  #[test]
  fn each_program_in_use_has_an_agents_row() {
      let claude = agents_row(&AgentsFacts { program: AgentProgram::ClaudeCode, label: "Claude Code", command: "claude", variables: vec![] });
      assert_eq!((claude.row.id.as_str(), claude.row.state, claude.check.clone()), ("agents:claude_code", SignInState::Unchecked, RowCheck::ClaudeCode));
      assert_eq!(claude.row.agents.unwrap().choice, SignInChoice::Machine);
      let token = agents_row(&AgentsFacts { variables: vec!["CLAUDE_CODE_OAUTH_TOKEN".into()], ..claude_facts() });
      assert_eq!((token.row.sign_in, token.row.sign_out), (Some(HowToSignIn::Token { variable: "CLAUDE_CODE_OAUTH_TOKEN".into() }), None));
      let codex = agents_row(&AgentsFacts { program: AgentProgram::Codex, label: "Codex", command: "codex", variables: vec![] });
      assert_eq!((codex.row.state, codex.row.message.as_deref(), codex.check), (SignInState::Unknown, Some("This daemon cannot run Codex yet."), RowCheck::None));
      let agy = agents_row(&AgentsFacts { program: AgentProgram::Agy, label: "agy", command: "agy", variables: vec![] });
      assert_eq!(agy.row.sign_out.unwrap().help.as_deref(), Some("Run agy, then type /logout."));
      assert_eq!(not_assigned(AgentProgram::ClaudeCode),
          "Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.");
  }

  #[test]
  fn the_rows_come_in_the_design_s_order() {
      let ids: Vec<String> = ordered(vec![plugin("zeta"), agents(Codex), provider("Vault B"), agents(ClaudeCode), plugin("alpha"), provider("Vault A"), agents(Agy)])
          .into_iter().map(|p| p.row.id).collect();
      assert_eq!(ids, ["agents:claude_code", "agents:agy", "agents:codex", "provider:vault-a", "provider:vault-b", "plugin:alpha", "plugin:zeta"]);
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server sign_ins::rows 2>&1 | tail -20`.
- [ ] **Step 3: Write `rows.rs`** as under Interfaces: one function per row kind, each under 100 lines, the message rules in their own helpers. Sentences are formatted in one place each (`refused_sentence(name, message)`, `nothing_points_at(name)`).
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit** — `feat(server): the sign-in rows, from the secrets overview, the plugins and the programs in use`.

---

### Task 5: Claude Code's check

`claude auth status --json`, run as the agents run, its answer read for three fields and the account, and every ending's state and sentence.

**Files:**
- Create: `crates/server/src/sign_ins/claude.rs`
- Modify: `crates/server/src/sign_ins/mod.rs` (`pub mod claude;`; `Checked`, `Readings`), `crates/server/src/child_env.rs` (drop the `#[cfg_attr(not(test), expect(dead_code, …))]` on `set_agent_env`), `crates/server/tests/bin/fake-claude` (the `auth` branch)
- Test: `crates/server/src/sign_ins/claude.rs`, `crates/server/tests/sign_in_claude.rs` (new)

**Interfaces:**
- Consumes: `harness::run::command` (stdio overridden below), `child_env::{set_agent_env, GroupKiller}`, `AgentEnv::names`, `SignInRules::rule`, `ProgramSignIn::assigns`, `programs::{ProgramRun, Unusable}`, `EnvFailure` (Task 3), `Account` (Task 1).
- Produces:
  ```rust
  // crate::sign_ins
  #[derive(Debug, Clone, PartialEq)]
  pub struct Checked { pub state: SignInState, pub message: Option<String>, pub at: DateTime<Utc>, pub readings: Option<Readings> }
  #[derive(Debug, Clone, PartialEq, Default)]
  pub struct Readings { pub auth_method: Option<String>, pub account: Option<Account>, pub ends_at: Option<DateTime<Utc>>, pub ends_by: Option<EndsBy> }

  // crate::sign_ins::claude
  pub const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
  pub const MAX_STATUS_BYTES: usize = 64 * 1024;
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum AuthMethod { Nothing, ClaudeAi, OauthToken, ApiKey, ApiKeyHelper, ThirdParty }
  impl AuthMethod {
      pub fn parse(spelling: &str) -> Option<AuthMethod>;  // none, claude.ai, oauth_token, api_key, api_key_helper, third_party
      pub fn spelling(self) -> &'static str;
      pub fn words(self) -> &'static str;                  // the design's METHOD
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Expected { Any, Method(AuthMethod) }
  pub fn expected_method<'a>(in_effect: impl IntoIterator<Item = &'a str>) -> Expected;
  #[derive(Debug, Clone, PartialEq, Default)]
  pub struct StatusReading { pub auth_method: Option<AuthMethod>, pub ends_at: Option<DateTime<Utc>>, pub account: Option<Account> }
  pub fn parse_status(out: &[u8]) -> Option<StatusReading>;         // None: not one JSON object
  pub enum StatusRun { Exited { code: i32, out: Vec<u8> }, NoStatus, TooMuch, NotFound, TimedOut, NotStarted }
  /// Written by hand: `out` (Claude Code's answer, which can hold the account or a token)
  /// prints as its length only: `Exited { code: 0, out: 42 bytes }`.
  impl fmt::Debug for StatusRun { … }
  /// The check over the daemon's own environment (`set_agent_env`), within `CHECK_TIMEOUT`.
  pub async fn run_auth_status(file: &Path, given: &AgentEnv, rules: &SignInRules,
                               fixed: &[(String, String)], home: &Path) -> StatusRun;
  /// The check over `snapshot` as the daemon's environment (`child_env::set_agent_env_from`),
  /// within `timeout`: tests give a fixed snapshot and a short timeout.
  pub async fn run_auth_status_from(file: &Path, snapshot: Vec<(OsString, OsString)>, given: &AgentEnv,
                                    rules: &SignInRules, fixed: &[(String, String)], home: &Path,
                                    timeout: Duration) -> StatusRun;
  pub fn in_effect(given: &AgentEnv, rules: &SignInRules) -> Vec<String>;   // Claude Code's names given, sorted
  pub fn outcome(in_effect: &[String], run: StatusRun, at: DateTime<Utc>) -> Checked;
  pub fn env_outcome(rules: &SignInRules, failure: &EnvFailure, at: DateTime<Utc>) -> Checked;
  pub fn unusable_outcome(unusable: &Unusable, at: DateTime<Utc>) -> Checked;
  ```
  `expected_method`, in this order: nothing in effect → `Any`; a provider switch (`CLAUDE_CODE_USE_BEDROCK`, `…_VERTEX`, `…_FOUNDRY`, `…_MANTLE`, `…_ANTHROPIC_AWS`, `…_ANTHROPIC_GOOGLE_CLOUD`) → `ThirdParty`; `ANTHROPIC_AUTH_TOKEN` → `Any`; `ANTHROPIC_API_KEY` → `ApiKey`; `CLAUDE_CODE_OAUTH_TOKEN` → `OauthToken`; `CLAUDE_CONFIG_DIR` alone → `ClaudeAi`; anything else → `Any`.
  `run_auth_status_from` runs `file` with `["auth", "status", "--json"]` in `home`: `run::command(file, args, home)` (`harness::run` is `pub(crate)`), then `set_agent_env_from(&mut cmd, snapshot, given, AgentProgram::ClaudeCode, rules, fixed)`; `run_auth_status` builds the same command with `set_agent_env(&mut cmd, given, AgentProgram::ClaudeCode, rules, fixed)` (its first caller outside tests, so its `expect(dead_code)` goes), and both hand it to one private `run_status(cmd, timeout)` (`run_auth_status` passes `CHECK_TIMEOUT`), which sets `.stdin(Stdio::null()).stderr(Stdio::null())`; spawned, a `GroupKiller::of(child.id())` guard is held (disarmed only once the leader was reaped), and stdout is read to its end or `MAX_STATUS_BYTES + 1` bytes and the exit waited for, the whole under `timeout`. A spawn whose error is `NotFound` is `NotFound`; any other spawn error `NotStarted`; more than 64 KiB `TooMuch`; no exit code (a signal) `NoStatus`. The `Command` is dropped before the function returns and never formatted.
  `outcome`, with PROGRAM `Claude Code`: `Exited { 1 }` → `signed_out`, `PROGRAM is not signed in on the machine the daemon runs on.` with nothing in effect, else `Claude Code does not sign in with the variables assigned in Secrets.`; `Exited { 0 }` with a reading → per `expected_method`: `Any` → `signed_in` with `not_assigned` when nothing is in effect, else no message; a match → `signed_in`, no message; another method → `other_sign_in`, `Claude Code, run as the agents, signs in with METHOD, not with the sign-in assigned to them.`; no method read → `unknown`, `Claude Code's sign-in status could not be read.`; `Exited { 0 }` without a reading, `TooMuch`, `NoStatus` → that same `unknown`; `Exited { n }` → `unknown`, `Claude Code's sign-in status failed (exit status n).`; `NotFound` → `unknown`, `Claude Code was not found on the machine the daemon runs on.`; `TimedOut` → `unknown`, `Claude Code did not answer within 10 s.`; `NotStarted` → `unknown`, `Claude Code's sign-in status could not be read.` Readings (`auth_method` as spelled, the account, `ends_at`, `ends_by: login` when `ends_at` is read) come with every `Exited { 0 }` that parsed.
  `env_outcome`: the failed variables that Claude Code's rule assigns → `signed_out`, `The assigned sign-in cannot be read: NAME (SENTENCE).`, several `NAME (SENTENCE); NAME (SENTENCE)`; otherwise (others only, or the file) → `unknown`, `The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.`
  `unusable_outcome` (Decision 12): `Missing` with `MissingWhy::NotFound` or `MissingWhy::FlagFile` → `unknown`, `Claude Code was not found on the machine the daemon runs on.`; `TurnedOff { plugin_id, .. }` → `unknown`, `Claude Code is turned off on this runtime (its plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is turned on again.` (`for_message`'s sentence without `Turn the plugin on, then send again.`); `Missing` with `MissingWhy::Guarded`, `TooOld` and `Unsupported` → `unknown`, `unusable.for_message()`.

- [ ] **Step 1: The fake's branch.** In `crates/server/tests/bin/fake-claude`, right after the `--version` branch and before the environment is recorded, with its variables documented in the header:
  ```sh
  # `auth` (the daemon's sign-in check) is answered next, before anything of a
  # run is recorded, so a check never touches what a test reads after a turn.
  #   FAKE_CLAUDE_AUTH_LOG             each `auth` run appends "$*", one line
  #   FAKE_CLAUDE_AUTH_ENV_NAMES_FILE  overwritten with its environment's NAMES, sorted
  #   FAKE_CLAUDE_AUTH_STATUS_FILE     printed on stdout (nothing when unset)
  #   FAKE_CLAUDE_AUTH_STATUS_EXIT     its exit code (default 0)
  #   FAKE_CLAUDE_AUTH_SLEEP           seconds to sleep first
  #   FAKE_CLAUDE_AUTH_HOLD_FILE       waits while this file exists (a test removes it)
  # It always writes LEAK-5ecret-stderr on stderr, which the daemon never reads.
  if [ "$1" = "auth" ]; then
    if [ -n "$FAKE_CLAUDE_AUTH_LOG" ]; then printf '%s\n' "$*" >> "$FAKE_CLAUDE_AUTH_LOG"; fi
    if [ -n "$FAKE_CLAUDE_AUTH_ENV_NAMES_FILE" ]; then
      awk 'BEGIN { for (name in ENVIRON) print name }' | LC_ALL=C sort > "$FAKE_CLAUDE_AUTH_ENV_NAMES_FILE"
    fi
    echo LEAK-5ecret-stderr >&2
    if [ -n "$FAKE_CLAUDE_AUTH_SLEEP" ]; then sleep "$FAKE_CLAUDE_AUTH_SLEEP"; fi
    if [ -n "$FAKE_CLAUDE_AUTH_HOLD_FILE" ]; then
      while [ -e "$FAKE_CLAUDE_AUTH_HOLD_FILE" ]; do sleep 0.05; done
    fi
    if [ -n "$FAKE_CLAUDE_AUTH_STATUS_FILE" ]; then cat "$FAKE_CLAUDE_AUTH_STATUS_FILE"; fi
    exit "${FAKE_CLAUDE_AUTH_STATUS_EXIT:-0}"
  fi
  ```
- [ ] **Step 2: Write the failing tests**

  ```rust
  // crates/server/src/sign_ins/claude.rs, mod tests
  #[test]
  fn what_is_in_effect_decides_the_expected_method() {
      use AuthMethod::*;
      assert_eq!(expected_method([]), Expected::Any);
      assert_eq!(expected_method(["CLAUDE_CONFIG_DIR"]), Expected::Method(ClaudeAi));
      assert_eq!(expected_method(["CLAUDE_CODE_OAUTH_TOKEN"]), Expected::Method(OauthToken));
      assert_eq!(expected_method(["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"]), Expected::Method(ApiKey));
      assert_eq!(expected_method(["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]), Expected::Any);
      assert_eq!(expected_method(["ANTHROPIC_API_KEY", "CLAUDE_CODE_USE_BEDROCK"]), Expected::Method(ThirdParty));
      assert_eq!(expected_method(["ANTHROPIC_BASE_URL"]), Expected::Any);
      assert_eq!(expected_method(["ANTHROPIC_BASE_URL", "CLAUDE_CONFIG_DIR"]), Expected::Any);
  }

  #[test]
  fn the_status_keeps_three_fields_and_a_bounded_account() {
      let read = parse_status(br#"{"loggedIn": true, "authMethod": "claude.ai",
          "loginExpiresAt": "2026-12-20T17:04:11Z", "configDirectory": "/path/to/elsewhere",
          "email": "owner@example.com", "organization": "Example Org", "subscriptionType": "max",
          "token": "LEAK-5ecret"}"#).unwrap();
      assert_eq!(read.auth_method, Some(AuthMethod::ClaudeAi));
      assert_eq!(read.ends_at, Some(time("2026-12-20T17:04:11Z")));
      assert_eq!(read.account, Some(Account { email: Some("owner@example.com".into()),
          organization: Some("Example Org".into()), subscription: Some("max".into()) }));
      let shown = format!("{read:?}");
      assert!(!shown.contains("LEAK-5ecret") && !shown.contains("owner@example.com"), "{shown}");
      let long = format!(r#"{{"authMethod": "oauth_token", "email": "{}@example.com"}}"#, "a".repeat(290));
      assert_eq!(parse_status(long.as_bytes()).unwrap().account, None);
      assert_eq!(parse_status(br#"{"email": "owner@example.com\nx"}"#).unwrap().account, None);
      assert_eq!(parse_status(br#"{"authMethod": "magic", "loginExpiresAt": "soon"}"#).unwrap(), StatusReading::default());
      assert_eq!(parse_status(br#"{"loginExpiresAt": 1797786251000}"#).unwrap().ends_at,
                 DateTime::from_timestamp_millis(1_797_786_251_000));
      assert_eq!((parse_status(b"not json"), parse_status(b"[1]")), (None, None));
  }

  #[test]
  fn each_ending_has_the_design_s_state_and_sentence() {
      use SignInState::*;
      let status = |json: &str| StatusRun::Exited { code: 0, out: json.as_bytes().to_vec() };
      let token = vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned()];
      let cases: Vec<(Vec<String>, StatusRun, SignInState, Option<&str>)> = vec![
          (vec![], status(r#"{"authMethod": "claude.ai"}"#), SignedIn,
           Some("Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.")),
          (vec![], StatusRun::Exited { code: 1, out: vec![] }, SignedOut, Some("Claude Code is not signed in on the machine the daemon runs on.")),
          (token.clone(), StatusRun::Exited { code: 1, out: vec![] }, SignedOut, Some("Claude Code does not sign in with the variables assigned in Secrets.")),
          (token.clone(), status(r#"{"authMethod": "api_key"}"#), OtherSignIn,
           Some("Claude Code, run as the agents, signs in with an API key (ANTHROPIC_API_KEY), not with the sign-in assigned to them.")),
          (token.clone(), status(r#"{"authMethod": "oauth_token"}"#), SignedIn, None),
          (token.clone(), status(r#"{"authMethod": "magic"}"#), Unknown, Some("Claude Code's sign-in status could not be read.")),
          (vec![], status("not json"), Unknown, Some("Claude Code's sign-in status could not be read.")),
          (vec![], StatusRun::TooMuch, Unknown, Some("Claude Code's sign-in status could not be read.")),
          (vec![], StatusRun::Exited { code: 3, out: vec![] }, Unknown, Some("Claude Code's sign-in status failed (exit status 3).")),
          (vec![], StatusRun::NotFound, Unknown, Some("Claude Code was not found on the machine the daemon runs on.")),
          (vec![], StatusRun::TimedOut, Unknown, Some("Claude Code did not answer within 10 s.")),
      ];
      for (effect, run, state, message) in cases {
          let checked = outcome(&effect, run, at());
          assert_eq!((checked.state, checked.message.as_deref()), (state, message));
      }
      // the method words: each of the six spellings gives the design's METHOD
      assert_eq!(["none", "claude.ai", "oauth_token", "api_key", "api_key_helper", "third_party"]
          .map(|s| AuthMethod::parse(s).unwrap().words()),
          ["nothing", "a Claude login", "a token (CLAUDE_CODE_OAUTH_TOKEN)", "an API key (ANTHROPIC_API_KEY)",
           "an API key from apiKeyHelper", "a cloud provider"]);
  }

  #[test]
  fn an_environment_that_fails_names_the_sign_in_or_asks_nothing() {
      let rules = claude_rules();
      let both = EnvFailure::Variables(vec![("CLAUDE_CODE_OAUTH_TOKEN".into(), "the variable CC_TOKEN_X is not set".into()),
                                            ("NPM_TOKEN".into(), "the variable NPM_X is not set".into())]);
      let c = env_outcome(&rules, &both, at());
      assert_eq!((c.state, c.message.as_deref()), (SignInState::SignedOut,
          Some("The assigned sign-in cannot be read: CLAUDE_CODE_OAUTH_TOKEN (the variable CC_TOKEN_X is not set).")));
      let other = EnvFailure::Variables(vec![("NPM_TOKEN".into(), "the variable NPM_X is not set".into())]);
      let unknown = "The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.";
      assert_eq!(env_outcome(&rules, &other, at()).message.as_deref(), Some(unknown));
      assert_eq!(env_outcome(&rules, &EnvFailure::File("secrets.toml cannot be used: x".into()), at()).state, SignInState::Unknown);
  }

  #[test]
  fn a_turned_off_program_s_row_says_so_without_asking_for_a_message() {
      let off = Unusable::TurnedOff { program: AgentProgram::ClaudeCode, plugin_id: "claude-code".into() };
      let c = unusable_outcome(&off, at());
      assert_eq!((c.state, c.message.as_deref()), (SignInState::Unknown, Some(
          "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again.")));
      assert!(!c.message.unwrap().contains("send again"));
  }

  #[test]
  fn a_status_run_never_prints_the_answer() {
      let run = StatusRun::Exited { code: 0, out: br#"{"email":"owner@example.com","token":"LEAK-5ecret"}"#.to_vec() };
      let shown = format!("{run:?}");
      assert_eq!(shown, "Exited { code: 0, out: 51 bytes }");
      assert_eq!(format!("{:?}", StatusRun::TimedOut), "TimedOut");
  }

  // crates/server/tests/sign_in_claude.rs (new). `Fx::new(extra)`: a 0700 `bin` and `records`
  // folder in a temporary directory; `bin/claude` a wrapper that writes `pwd -P` to
  // records/auth-cwd and `$$` to records/auth-pid, exports FAKE_CLAUDE_VERSION="2.1.332 (Claude Code)",
  // FAKE_CLAUDE_AUTH_LOG=records/auth.log, FAKE_CLAUDE_AUTH_ENV_NAMES_FILE=records/auth-env-names,
  // FAKE_CLAUDE_AUTH_STATUS_FILE=records/status.json, FAKE_CLAUDE_ARGS_FILE=records/args,
  // FAKE_CLAUDE_ENV_NAMES_FILE=records/env-names, FAKE_CLAUDE_PID_FILE=records/pid and each of
  // `extra`, then `exec`s fake-claude (the `wrapped_claude_with` of `tests/programs.rs`, written
  // again here); `fx.status(json)` writes records/status.json; `fx.home` a 0700 folder;
  // `fx.rules`: `SignInRules::new(vec![ProgramSignIn::from_rule(AgentProgram::ClaudeCode,
  // &CLAUDE_CODE_SIGN_IN), ProgramSignIn::from_rule(AgentProgram::Codex, &codex_rule())]).unwrap()`
  // with `codex_rule()` a `SignInRule` naming CODEX_API_KEY; `fx.check(given)` is
  // `run_auth_status_from(&fx.claude, fx.snapshot(), given, &fx.rules, &[], &fx.home, CHECK_TIMEOUT)`,
  // where `fx.snapshot()` is a fixed list, never the test's own environment (which may hold
  // anything, a CODEX_API_KEY among it): PATH=/usr/bin:/bin, HOME=<fx.home> and
  // SMITHAGENTS_SECRET_FIXTURE__TOKEN=made-up-5ecret. Each helper returns a `Result` or fails with
  // `unwrap_or_else(|e| panic!("…: {e}"))` (Global Constraints, Lints).
  #[tokio::test]
  async fn auth_status_runs_with_the_agents_environment_and_reads_only_its_answer() {
      let fx = Fx::new(&[]);
      fx.status(r#"{"authMethod":"oauth_token","email":"owner@example.com","token":"LEAK-5ecret"}"#);
      let given = AgentEnv::new(vec![("CLAUDE_CODE_OAUTH_TOKEN".into(), Secret::new("made-up-5ecret")),
                                     ("CODEX_API_KEY".into(), Secret::new("made-up-codex"))]);
      let run = fx.check(&given).await;
      let StatusRun::Exited { code: 0, out } = run else { panic!("{run:?}") };
      assert_eq!(parse_status(&out).unwrap().auth_method, Some(AuthMethod::OauthToken));
      assert_eq!(fx.read("auth.log"), "auth status --json\n");
      let names = fx.read("auth-env-names");
      assert!(names.lines().any(|n| n == "CLAUDE_CODE_OAUTH_TOKEN"), "{names}");
      assert!(names.lines().any(|n| n == "MISE_NOT_FOUND_AUTO_INSTALL"), "{names}");
      assert!(!names.lines().any(|n| n == "SMITHAGENTS_SECRET_FIXTURE__TOKEN"), "{names}");
      assert!(!names.lines().any(|n| n == "CODEX_API_KEY"), "another program's given variable: {names}");
      assert_eq!(fx.read("auth-cwd").trim_end(), fx.home.canonicalize().unwrap().to_str().unwrap());
      assert_eq!(in_effect(&given, &fx.rules), ["CLAUDE_CODE_OAUTH_TOKEN"]);
  }

  #[tokio::test]
  async fn another_program_s_variable_in_the_daemon_s_own_environment_is_kept_as_for_a_turn() {
      // Decision 6: the check sees what a turn sees; `agent_process_env` drops another program's
      // GIVEN sign-in variables, not the daemon's own
      let fx = Fx::new(&[]);
      fx.status(r#"{"authMethod":"claude.ai"}"#);
      let mut snapshot = fx.snapshot();
      snapshot.push(("CODEX_API_KEY".into(), "made-up-codex".into()));
      let run = run_auth_status_from(&fx.claude, snapshot, &AgentEnv::default(), &fx.rules, &[], &fx.home, CHECK_TIMEOUT).await;
      assert!(matches!(run, StatusRun::Exited { code: 0, .. }), "{run:?}");
      assert!(fx.read("auth-env-names").lines().any(|n| n == "CODEX_API_KEY"));
  }

  #[tokio::test]
  async fn the_auth_branch_leaves_a_turn_s_records_alone() {
      let fx = Fx::new(&[]);
      fx.status(r#"{"authMethod":"claude.ai"}"#);
      assert!(matches!(fx.check(&AgentEnv::default()).await, StatusRun::Exited { code: 0, .. }));
      for file in ["args", "env-names", "pid"] {
          assert!(!fx.records.join(file).exists(), "{file} was written by a check");
      }
  }

  #[tokio::test]
  async fn a_check_that_hangs_is_stopped_at_its_timeout() {
      // wall-clock time (a process runs), so a short timeout: 300 ms, not CHECK_TIMEOUT
      let fx = Fx::new(&[("FAKE_CLAUDE_AUTH_SLEEP", "30")]);
      let started = std::time::Instant::now();
      let run = run_auth_status_from(&fx.claude, fx.snapshot(), &AgentEnv::default(), &fx.rules, &[],
                                     &fx.home, Duration::from_millis(300)).await;
      assert!(matches!(run, StatusRun::TimedOut), "{run:?}");
      assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
      // `pid_alive`: `crates/server/tests/claude_harness.rs`' peek (rustix `waitid` with
      // EXITED | NOHANG | NOWAIT), written again here, so an ended child not yet reaped counts as gone
      let pid = fx.read("auth-pid");
      let deadline = std::time::Instant::now() + Duration::from_secs(2);
      while pid_alive(pid.trim()) {
          assert!(std::time::Instant::now() < deadline, "the check's process {pid} outlived its timeout");
          tokio::time::sleep(Duration::from_millis(20)).await;
      }
  }

  #[tokio::test]
  async fn exit_one_too_much_and_a_missing_program_have_their_endings() {
      let fx = Fx::new(&[("FAKE_CLAUDE_AUTH_STATUS_EXIT", "1")]);
      assert!(matches!(fx.check(&AgentEnv::default()).await, StatusRun::Exited { code: 1, .. }));
      let fx = Fx::new(&[]);
      fx.status(&format!(r#"{{"authMethod":"claude.ai","pad":"{}"}}"#, "x".repeat(70_000)));
      assert!(matches!(fx.check(&AgentEnv::default()).await, StatusRun::TooMuch));
      let nothing = fx.home.join("no-claude-here");
      let run = run_auth_status_from(&nothing, fx.snapshot(), &AgentEnv::default(), &fx.rules, &[], &fx.home, CHECK_TIMEOUT).await;
      assert!(matches!(run, StatusRun::NotFound), "{run:?}");
  }
  ```
- [ ] **Step 3: Run them and see them fail** — `cargo test -p smithagents-server sign_ins::claude 2>&1 | tail -20`; `cargo test -p smithagents-server --test sign_in_claude 2>&1 | tail -20`.
- [ ] **Step 4: Write `claude.rs`** as under Interfaces; `parse_status` reads a `serde_json::Value` object and takes only the six members (no type of its own deserialized from the text, so nothing else of it is kept); `Readings` and `StatusReading` print the account as `Some(..)` through `Account`'s `Debug`. Remove `set_agent_env`'s `expect(dead_code)` and say in its doc that the sign-in check is its first caller that is not a turn.
- [ ] **Step 5: Run every test that uses fake-claude** — `cargo test -p smithagents-server --test claude_harness --test programs`, `cargo test -p smithagentsd`: the branch changes nothing they read.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 7: Commit** — `feat(server): Claude Code's sign-in check, run as the agents run`.

---

### Task 6: A plugin's and a provider's check

What a plugin or provider row runs: A1's check of the secrets it is made of, then its declared `check`, read by its exit status alone.

**Files:**
- Create: `crates/server/src/sign_ins/declared.rs`
- Modify: `crates/server/src/sign_ins/mod.rs` (`pub mod declared;`)
- Test: `crates/server/src/sign_ins/declared.rs`, `crates/server/tests/sign_in_plugins.rs` (new)

**Interfaces:**
- Consumes: `PluginManager::run_command_status`, `CommandRun { args, cwd, env: &[], timeout: CHECK_TIMEOUT }`, `ManagerError::{Command, CommandSecret}`, `CommandRunError::{Failed, Timeout, NotFound, …}`, `SecretsService::check(CheckScope::Plugin(id))`, `DeclaredCheck` (Task 4).
- Produces:
  ```rust
  // crate::sign_ins::declared
  /// What one run of a declared check ended with: its state and sentence (`name` is the row's).
  pub fn declared_outcome(check: &DeclaredCheck, ended: Result<(), ManagerError>, at: DateTime<Utc>) -> Checked;
  /// Runs `check` in `home` through the manager: its `env` secrets set, nothing it prints read.
  pub async fn run_declared(plugins: &PluginManager, check: &DeclaredCheck, home: &Path) -> Result<(), ManagerError>;
  /// A1's check of each plugin of `secrets_of`, one after the other; a failure is logged by kind and skipped.
  pub async fn check_secrets(secrets: &SecretsService, secrets_of: &[String]);
  ```
  `declared_outcome`, NAME the row's name: `Ok` → `signed_in`, no message; `Failed { status: Some(n) }` with `n` in `signed_out_exit` → `signed_out`, `NAME is not signed in`; `Failed { status: Some(n) }` otherwise → `unknown`, `NAME's check failed (exit status n)`; `Timeout` → `unknown`, `NAME's check did not answer within 10 s`; `NotFound` → `unknown`, `NAME needs LABEL (COMMAND): not installed`; `CommandSecret { sentence, .. }` → `unknown`, `NAME is not set up: SENTENCE`; anything else (`Failed { status: None }`, `NotStarted`, `OutputLost`, `TooMuchOutput`, `Disabled`, `NotAllowed`) → `unknown`, no message (Decision 12). No `readings`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // declared.rs, mod tests
  #[test]
  fn each_ending_of_a_declared_check_has_its_sentence() {
      let vault = DeclaredCheck { plugin_id: "fake-vault".into(), name: "Fake Vault".into(), command: "fake-vault".into(),
                                  label: "Fake Vault CLI".into(), args: vec!["status".into()], signed_out_exit: vec![4] };
      let failed = |status| Err(ManagerError::Command(CommandRunError::Failed { status }));
      let cases = [
          (Ok(()), SignInState::SignedIn, None),
          (failed(Some(4)), SignInState::SignedOut, Some("Fake Vault is not signed in")),
          (failed(Some(1)), SignInState::Unknown, Some("Fake Vault's check failed (exit status 1)")),
          (Err(ManagerError::Command(CommandRunError::Timeout)), SignInState::Unknown, Some("Fake Vault's check did not answer within 10 s")),
          (Err(ManagerError::Command(CommandRunError::NotFound)), SignInState::Unknown, Some("Fake Vault needs Fake Vault CLI (fake-vault): not installed")),
          (Err(ManagerError::CommandSecret { key: "config".into(), sentence: "the variable X is not set".into() }),
           SignInState::Unknown, Some("Fake Vault is not set up: the variable X is not set")),
          (failed(None), SignInState::Unknown, None),
      ];
      for (ended, state, message) in cases {
          let c = declared_outcome(&vault, ended, at());
          assert_eq!((c.state, c.message.as_deref()), (state, message));
      }
  }

  // crates/server/tests/sign_in_plugins.rs (new). `Fx::start(origin)`: the vault (`common::vault`,
  // with its [sign_in] of Task 2) loaded with `origin` (`Origin::Builtin` unless a test says),
  // and a GitHub-like built-in plugin whose `gh` is a copy of `crates/server/tests/bin/fake-gh`
  // in the test's own 0700 folder (found by `CommandFinder::with_override`), started with secrets
  // as `tests/secret_providers.rs`' `Fx` is (written again here). `fx.gh_calls()` reads fake-gh's
  // calls.log; `vault_check()` is Task 4's `DeclaredCheck` of the vault.
  #[tokio::test]
  async fn the_vault_s_check_reads_its_exit_and_never_signs_in_or_out() {
      fx.vault.set("signed-out", "");
      assert!(matches!(run_declared(&fx.manager, &vault_check(), fx.home()).await,
                       Err(ManagerError::Command(CommandRunError::Failed { status: Some(4) }))));
      fx.vault.clear("signed-out");
      run_declared(&fx.manager, &vault_check(), fx.home()).await.unwrap();
      assert_eq!(fx.vault.calls(), ["status", "status"]);
      assert!(fx.vault.env_log().contains("FAKE_VAULT_CONFIG="), "its env secret reaches it");
      assert!(!fx.vault.calls().iter().any(|c| c.contains("login") || c.contains("logout")));
  }

  #[tokio::test]
  async fn a_plugin_s_check_is_a1_s_and_never_runs_gh_s_login() {
      check_secrets(&fx.secrets, &["github-like".into()]).await;
      let calls = fx.gh_calls();
      assert!(calls.iter().any(|c| c == "auth token"), "{calls:?}");
      assert!(!calls.iter().any(|c| c.starts_with("auth login") || c.starts_with("auth logout")), "{calls:?}");
  }

  #[tokio::test]
  async fn an_installed_plugin_s_check_never_runs() {
      let fx = Fx::start(Origin::Installed).await;     // its commands not approved
      let ended = run_declared(&fx.manager, &vault_check(), fx.home()).await;
      assert!(matches!(ended, Err(ManagerError::NotAllowed | ManagerError::Disabled)), "{ended:?}");
      assert!(fx.vault.calls().is_empty(), "{:?}", fx.vault.calls());
      let c = declared_outcome(&vault_check(), ended, Utc::now());
      assert_eq!((c.state, c.message), (SignInState::Unknown, None));
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server sign_ins::declared --test sign_in_plugins 2>&1 | tail -20`.
- [ ] **Step 3: Write `declared.rs`** as under Interfaces. `check_secrets` logs a `SecretsError` by its variant only.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit** — `feat(server): a plugin's and a provider's sign-in check`.

---

### Task 7: The service

The overview, a check of one row or all, one at a time per row and four rows at once, the `checking` flag, the interval setting and the event. No timing yet: nothing runs unless asked.

**Files:**
- Create: `crates/server/src/sign_ins/sources.rs`
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInSources`, `SignInService`, `SignInError`, the merge of a row and its last check)
- Test: `crates/server/src/sign_ins/mod.rs` (`mod tests`, a fake `SignInSources`), `crates/server/tests/sign_ins.rs` (new; `DaemonSources` with fake-claude and the vault)

**Interfaces:**
- Consumes: everything of Tasks 3 to 6; `EventBus`, `WeakEventBus`, `ProgramService::{runnable, rules}`, `PluginManager::{sign_in_plugins, agent_providers}`, `SecretsService::{overview, agent_env_parts}`, `Store::programs_in_use`.
- Produces:
  ```rust
  // crate::sign_ins
  #[async_trait]
  pub trait SignInSources: Send + Sync + 'static {
      /// Every row now, `rows::ordered`; runs nothing.
      async fn rows(&self) -> Vec<RowPlan>;
      /// Runs `row`'s check. `None` when it has nothing of its own to remember
      /// (a plugin row with A1's check alone: the next `rows` shows it). Never signs in or out.
      async fn check(&self, row: &RowPlan) -> Option<Checked>;
      async fn load(&self) -> SignInsRecord;
      /// # Errors
      /// The store's, when the record cannot be written.
      async fn save(&self, record: &SignInsRecord) -> Result<(), StoreError>;
  }

  #[derive(Debug, thiserror::Error)]
  pub enum SignInError {
      #[error("no sign-in by that id")] NotFound,
      #[error("The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.")] InvalidInterval,
      #[error("The sign-in settings could not be saved.")] Save(#[source] StoreError),
  }

  #[derive(Clone)]
  pub struct SignInService { /* Arc<Inner> */ }
  impl SignInService {
      pub fn new(sources: Arc<dyn SignInSources>, bus: &EventBus, cancel: CancellationToken) -> SignInService;
      /// Derives the rows again, merges each with its last check, publishes when changed.
      pub async fn overview(&self) -> SignInsOverview;
      /// Runs the checks of `id`, or of every row with one, and returns when they ended;
      /// a row already being checked is joined, not checked again.
      /// # Errors
      /// [`SignInError::NotFound`] for an id the overview does not hold.
      pub async fn check_now(&self, id: Option<&str>) -> Result<(), SignInError>;
      /// Marks the rows `checking`, publishes, and returns; the checks run in a task of their own.
      /// # Errors
      /// [`SignInError::NotFound`], before anything is marked.
      pub async fn request_check(&self, id: Option<&str>) -> Result<(), SignInError>;
      /// # Errors
      /// [`SignInError::InvalidInterval`] for a number that is not a choice; [`SignInError::Save`].
      pub async fn set_interval(&self, interval_mins: Option<u32>) -> Result<(), SignInError>;
  }

  // crate::sign_ins::sources
  pub struct DaemonSources { /* store, secrets, plugins, programs, home */ }
  impl DaemonSources {
      pub fn new(store: Store, secrets: SecretsService, plugins: PluginManager, programs: ProgramService, home: PathBuf) -> DaemonSources;
  }
  ```
  `DaemonSources::rows`: `programs_in_use` (an error logged, Claude Code alone then), the agents rows from `agent_providers()` (label and command name of each program's command) and the sign-in variables `overview().agent_env` names for that program (`rules.program_of`), then `provider_row`/`plugin_row` of each of `sign_in_plugins()`, `ordered`. `DaemonSources::check`: `ClaudeCode` → `runnable(ClaudeCode)` (`Err` → `unusable_outcome`), then `agent_env_parts` with the same skip as `AgentService::agent_env` (another program's variables, `rules.program_of(name).is_some_and(|p| p != ClaudeCode)`; `Err` → `env_outcome`), then `run_auth_status(&run.file, &env, &run.rules, &run.fixed_env, &home)` and `outcome(&in_effect(&env, &rules), …)`; `Plugin` → `check_secrets(secrets_of)`, then the declared check's `declared_outcome`, or `None`; `None` → `None`. Each check's end is logged with its row id and one of the Global Constraints' log words (`checked` for an end with nothing wrong; `unreadable`, `exit status N`, `did not answer`, `not found`, `not run`; an environment that failed, or a program `runnable` refused, is `not run`): an end that differs from that row's last at `info` for `checked` and at `warn` for a failure word, an unchanged end at `debug`; never a row's sentence, which can name a variable (`a_message_is_refused_by_a_real_daemon_while_its_sign_in_does_not_resolve` in `crates/smithagentsd/tests/daemon_process.rs` already fails on `CLAUDE_CODE_OAUTH_TOKEN` in the log).
  The merge (a private `fn merged(plan, last: Option<&Checked>, checking: bool) -> SignIn`): an agents row takes the last check's state, message, `checked_at` and readings (`agents.auth_method`, `account`, `ends_at`, `ends_by`); a plugin or provider row is the worse of the two as Decision 11 says. `overview` is `{interval_mins: record.interval_mins(), sign_ins}`. Publishing compares the whole overview with the one last published (times included) and sends `SignInsUpdated {}` when it differs; the first overview after `new` sets the baseline without sending.
  One check per row: a map of row id to a `futures::future::Shared` future of that row's check, removed when it ends (`check_now` takes the futures of all its rows, joined or new, under the map's lock before awaiting any); four rows at once: a `tokio::sync::Semaphore` of four permits taken inside each row's future, so a joiner holds none. Every check, whoever starts it (a person through `check_now` or `request_check`, or Task 8's loop), marks its rows `checking` and publishes before it runs, so a first check that ends in a new state publishes two events. The service holds one `tokio_util::task::TaskTracker` (`tokio-util` is already a dependency of the server crate): `request_check` spawns `check_now` on it, and each row's check races the service's `cancel` (`tokio::select!` with `cancel.cancelled()` first; a cancelled check records nothing). Task 8's handle closes and waits for the tracker. The last check of a row that is no longer derived is dropped.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/sign_ins/mod.rs, mod tests. `Fake` implements SignInSources: its rows are
  // set by the test, its check counts calls per id, waits on a gate the test opens, tracks the
  // most checks running at once, and answers what the test set; load/save keep a record in memory.
  #[tokio::test]
  async fn two_check_nows_run_one_check() {
      let (fake, svc, _bus) = service(vec![claude_row()]);
      let (a, b) = tokio::join!(svc.check_now(Some("agents:claude_code")), async {
          fake.until_running(1).await; svc.check_now(Some("agents:claude_code")).await });
      // the gate opens once both were asked
      assert!(a.is_ok() && b.is_ok());
      assert_eq!(fake.calls("agents:claude_code"), 1);
  }

  #[tokio::test]
  async fn seven_rows_run_four_at_a_time() {
      let (fake, svc, _bus) = service((0..7).map(|i| plugin_row_with_check(&format!("p{i}"))).collect());
      svc.check_now(None).await.unwrap();
      assert_eq!((fake.most_at_once(), fake.total_calls()), (4, 7));
  }

  #[tokio::test(start_paused = true)]   // the fake has no store and no process: `no_event_within` costs no real time
  async fn a_row_reads_checking_until_its_result_and_each_change_is_announced() {
      let (fake, svc, bus) = service(vec![claude_row()]);
      let mut events = bus.subscribe(None).unwrap().live;
      svc.overview().await;                                    // the baseline: nothing sent
      svc.request_check(None).await.unwrap();
      assert!(svc.overview().await.sign_ins[0].checking);
      assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
      fake.open_gate_with(Checked { state: SignInState::SignedIn, message: None, at: at(), readings: Some(readings()) });
      until(|| async { !svc.overview().await.sign_ins[0].checking }).await;
      let row = &svc.overview().await.sign_ins[0];
      assert_eq!((row.state, row.agents.as_ref().unwrap().account.clone()), (SignInState::SignedIn, readings().account));
      assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
      svc.overview().await;
      assert!(no_event_within(&mut events, Duration::from_millis(200)).await, "nothing changed, nothing sent");
  }

  #[tokio::test]
  async fn a_plugin_row_is_the_worse_of_its_secrets_and_its_check() {
      let (t1, t2, t3) = (time("2026-12-05T10:00:00Z"), time("2026-12-05T10:01:00Z"), time("2026-12-05T10:02:00Z"));
      // `derived(id, state, message, at)`: a plugin row with a declared check, as `rows()` gives it
      let (fake, svc, _bus) = service(vec![derived("plugin:p", SignInState::SignedIn, None, Some(t1))]);
      fake.answer_with("plugin:p", Checked { state: SignInState::Unknown,
          message: Some("P's check failed (exit status 1)".into()), at: t2, readings: None });
      svc.check_now(Some("plugin:p")).await.unwrap();
      let row = svc.overview().await.sign_ins[0].clone();
      assert_eq!((row.state, row.message.as_deref(), row.checked_at),
                 (SignInState::Unknown, Some("P's check failed (exit status 1)"), Some(t2)));
      fake.set_rows(vec![derived("plugin:p", SignInState::SignedOut, Some("token: nothing is set"), Some(t3))]);
      let row = svc.overview().await.sign_ins[0].clone();
      assert_eq!((row.state, row.message.as_deref(), row.checked_at),
                 (SignInState::SignedOut, Some("token: nothing is set"), Some(t3)));
      fake.set_rows(vec![derived("plugin:p", SignInState::Unknown, Some("its secret could not be read"), Some(t1))]);
      let tie = svc.overview().await.sign_ins[0].clone();
      assert_eq!((tie.state, tie.message.as_deref(), tie.checked_at),
                 (SignInState::Unknown, Some("its secret could not be read"), Some(t2)), "a tie: the secrets' message, the newer time");
  }

  #[tokio::test]
  async fn an_unknown_id_is_not_found_and_the_interval_is_one_of_the_choices() {
      let (fake, svc, _bus) = service(vec![claude_row()]);
      assert!(matches!(svc.check_now(Some("plugin:nope")).await, Err(SignInError::NotFound)));
      assert!(matches!(svc.request_check(Some("plugin:nope")).await, Err(SignInError::NotFound)));
      assert!(matches!(svc.set_interval(Some(7)).await, Err(SignInError::InvalidInterval)));
      svc.set_interval(None).await.unwrap();
      assert_eq!((svc.overview().await.interval_mins, fake.saved().interval_mins), (None, None));
      fake.fail_saves();
      assert_eq!(svc.set_interval(Some(60)).await.unwrap_err().to_string(), "The sign-in settings could not be saved.");
      assert_eq!(svc.overview().await.interval_mins, None, "a failed save changes nothing");
  }

  // crates/server/tests/sign_ins.rs (new). `Fx::start()`: a store on a file in a temporary
  // folder (`Store::open`, so Task 11 can read its database files), the embedded plugins, the
  // vault and a GitHub-like plugin, SecretsService and ProgramService as `tests/programs.rs` and
  // `tests/secret_providers.rs` build them. Every finder of the fixture searches only the test's
  // own 0700 `bin` (`FakeVault::finder`, as `tests/secret_providers.rs` builds it), never `PATH`:
  // fake-gh is copied there as `gh` (so `plugin:github-like`'s A1 check runs `gh auth token` on the
  // fake), and the claude override points at a fake-claude wrapper there (status file
  // `{"authMethod":"claude.ai","email":"owner@example.com"}`, FAKE_CLAUDE_AUTH_LOG,
  // FAKE_CLAUDE_AUTH_HOLD_FILE when a test asks). Then `DaemonSources::new(..)` and
  // `SignInService::new(..)`. Its helpers fail with `unwrap_or_else(|e| panic!("…: {e}"))`.
  #[tokio::test]
  async fn the_overview_of_a_daemon_lists_claude_code_the_vault_and_github() {
      let o = fx.svc.overview().await;
      assert_eq!(o.interval_mins, Some(15));
      let ids: Vec<&str> = o.sign_ins.iter().map(|r| r.id.as_str()).collect();
      assert_eq!(ids, ["agents:claude_code", "provider:fake-vault", "plugin:github-like"]);
      assert_eq!(o.sign_ins[0].state, SignInState::Unchecked);
      assert!(fx.auth_log().is_empty(), "a GET runs nothing");
      fx.svc.check_now(Some("agents:claude_code")).await.unwrap();
      let claude = &fx.svc.overview().await.sign_ins[0];
      assert_eq!((claude.state, claude.message.as_deref()), (SignInState::SignedIn,
          Some("Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.")));
      assert_eq!(claude.agents.as_ref().unwrap().account.as_ref().unwrap().email.as_deref(), Some("owner@example.com"));
      assert_eq!(fx.auth_log(), ["auth status --json"]);
  }

  #[tokio::test]
  async fn two_check_nows_of_a_daemon_run_auth_status_once() {
      let fx = Fx::start_holding().await;     // FAKE_CLAUDE_AUTH_HOLD_FILE=<tmp>/hold, the file made
      let first = tokio::spawn({ let svc = fx.svc.clone(); async move { svc.check_now(Some("agents:claude_code")).await } });
      fx.until_auth_log_lines(1).await;       // the check is running and held
      let second = tokio::spawn({ let svc = fx.svc.clone(); async move { svc.check_now(None).await } });
      // `check_now` takes every row's future (joined or new) under its lock before any runs, so the
      // vault's `status` running means the second has joined Claude Code's held check
      fx.until_vault_calls(1).await;
      fs::remove_file(fx.hold_file()).unwrap_or_else(|e| panic!("hold: {e}"));
      assert!(first.await.unwrap().is_ok() && second.await.unwrap().is_ok());
      assert_eq!(fx.auth_log(), ["auth status --json"]);
  }

  #[tokio::test]
  async fn an_agent_of_codex_adds_a_row_that_says_the_daemon_cannot_run_it() {
      // an open agent with program Codex inserted in the store
      let codex = fx.svc.overview().await.sign_ins.into_iter().find(|r| r.id == "agents:codex").unwrap();
      assert_eq!((codex.state, codex.message.as_deref()), (SignInState::Unknown, Some("This daemon cannot run Codex yet.")));
      fx.svc.check_now(Some("agents:codex")).await.unwrap();      // nothing runs
      assert!(fx.auth_log().is_empty());
  }

  #[tokio::test]
  async fn the_vault_s_row_is_signed_out_by_its_check() {
      fx.vault.set("signed-out", "");
      fx.svc.check_now(Some("provider:fake-vault")).await.unwrap();
      let row = fx.row("provider:fake-vault").await;
      assert_eq!((row.state, row.message.as_deref()), (SignInState::SignedOut, Some("Fake Vault is not signed in")));
      assert_eq!(fx.vault.calls(), ["status"]);
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server sign_ins:: --test sign_ins 2>&1 | tail -20`.
- [ ] **Step 3: Write the service and `DaemonSources`** as under Interfaces. Locks are `std::sync::Mutex` taken with `unwrap_or_else(PoisonError::into_inner)` and never held across an `await`. A check's result is stored before the row's `checking` is cleared, in one step, then the overview is published.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit** — `feat(server): the sign-in service: its overview, single-flight checks and its event`.

---

### Task 8: When checks run

The service's own loop: the start, the interval, after a change, the 60-second rule and the back-off, on paused tokio time.

**Files:**
- Create: `crates/server/src/sign_ins/schedule.rs`
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInService::start`, `SignInServiceHandle`, the follower of the bus, the loop)
- Test: `crates/server/src/sign_ins/schedule.rs`, `crates/server/src/sign_ins/mod.rs` (`mod tests`, the fake of Task 7)

**Interfaces:**
- Consumes: `tokio::time::{Instant, sleep_until}`, `tokio::sync::Notify`, `EventBus::subscribe`, `RecvError::{Lagged, Closed}`.
- Produces:
  ```rust
  // crate::sign_ins::schedule
  pub const RECENT: Duration = Duration::from_secs(60);
  pub const CHANGE_QUIET: Duration = Duration::from_secs(2);
  pub const CHANGE_GAP: Duration = Duration::from_secs(30);
  pub const MAX_BACK_OFF: Duration = Duration::from_secs(4 * 60 * 60);
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Trigger { Start, Interval, Change, Request }
  #[derive(Debug, Clone, Default, PartialEq)]
  pub struct RowTimes { pub last_end: Option<Instant>, pub wait: Option<Duration>,
                        pub changed_at: Option<Instant>, pub last_change_check: Option<Instant> }
  /// The wait before the next interval check, after a check by `trigger` that ended `ended`.
  pub fn next_wait(interval: Duration, previous: Option<Duration>, ended: SignInState, trigger: Trigger) -> Duration;
  /// When the row's next interval check is due; `None` with no interval.
  pub fn interval_due(times: &RowTimes, interval: Option<Duration>, started: Instant) -> Option<Instant>;
  /// When the row's change check is due; `None` with no change waiting.
  pub fn change_due(times: &RowTimes) -> Option<Instant>;

  // crate::sign_ins
  impl SignInService { pub fn start(&self, bus: &EventBus) -> SignInServiceHandle; }
  pub struct SignInServiceHandle { /* the service's cancel token and its TaskTracker */ }
  /// Cancels, closes the service's `TaskTracker` and waits for every task on it: the loop, the
  /// follower, each `request_check` and each row's check in flight (which, cancelled, ends at once
  /// and records nothing), so nothing of the service runs once it returns.
  impl SignInServiceHandle { pub async fn shutdown(self); }
  ```
  `next_wait`: a `Request`, `Change` or `Start` trigger, or an end other than `unknown`, gives `interval`; else `min(previous.unwrap_or(interval) * 2, max(MAX_BACK_OFF, interval))`. `interval_due`: `last_end.unwrap_or(started) + wait.unwrap_or(interval)`, and never before `last_end + RECENT`. `change_due`: `max(changed_at + CHANGE_QUIET, last_change_check + CHANGE_GAP, last_end + RECENT)` (Decision 13).
  `start` first takes the overview's baseline (derived, not sent), then checks every agents row with a check at once (`Trigger::Start`; it marks the rows `checking` and publishes, as every check does, Task 7), spawns the follower (Decision 21: the events mark the rows stale; `secrets_updated` also sets `changed_at = now` on every agents row with a check; a new agents row with a check gets `changed_at = now`; `sign_ins_updated` is ignored) and the loop: `select!` over `cancel.cancelled()` (first, `return`), the wake `Notify`, and `sleep_until` the earliest due among the rows; then it re-derives when stale and starts each due row's check through the same single-flight path as `check_now`, by its trigger. A person's check (`check_now`, `request_check`) is `Trigger::Request`. The end of every check, whoever started it, records the row's times (`last_end`, `wait` by `next_wait`, `last_change_check` for a change) and wakes the loop, so a person's check moves the row's next interval check at once; `set_interval` wakes it too. The loop and the follower are spawned on the service's `TaskTracker` (Task 7); nothing goes through `TaskScope`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // schedule.rs, mod tests
  #[test]
  fn the_back_off_doubles_to_four_hours_and_anything_else_resets_it() {
      let m = |n: u64| Duration::from_secs(n * 60);
      let mut wait = None; let mut seen = vec![];
      for _ in 0..6 {
          let w = next_wait(m(15), wait, SignInState::Unknown, Trigger::Interval);
          seen.push(w.as_secs() / 60); wait = Some(w);
      }
      // the first wait after a check that ended unknown doubles the interval
      assert_eq!(seen, [30, 60, 120, 240, 240, 240]);
      assert_eq!(next_wait(m(15), Some(m(240)), SignInState::Unknown, Trigger::Request), m(15));
      assert_eq!(next_wait(m(15), Some(m(240)), SignInState::SignedOut, Trigger::Interval), m(15));
      assert_eq!(next_wait(m(1440), Some(m(1440)), SignInState::Unknown, Trigger::Interval), m(1440));
  }

  #[test]
  fn a_change_waits_two_seconds_thirty_between_and_sixty_after_a_check() {
      let t = Instant::now();
      let times = RowTimes { changed_at: Some(t), last_change_check: Some(t - Duration::from_secs(10)), last_end: Some(t - Duration::from_secs(5)), wait: None };
      assert_eq!(change_due(&times), Some(t + Duration::from_secs(55)));
      let quiet = RowTimes { changed_at: Some(t), ..RowTimes::default() };
      assert_eq!(change_due(&quiet), Some(t + Duration::from_secs(2)));
      assert_eq!(change_due(&RowTimes::default()), None);
  }

  // mod.rs, mod tests: #[tokio::test(start_paused = true)] (the fake needs no store), the fake
  // answering at once and recording `Instant::now()` of each call
  #[tokio::test(start_paused = true)]
  async fn an_unknown_row_backs_off_to_four_hours_and_a_person_resets_it() {
      let (fake, svc, bus) = service(vec![plugin_row_with_check("p")]);
      fake.answer("plugin:p", SignInState::Unknown);
      let handle = svc.start(&bus);
      let t0 = Instant::now();
      tokio::time::sleep(Duration::from_secs((15 + 30 + 60 + 120 + 240 + 240) * 60 + 1)).await;
      assert_eq!(fake.minutes_between_calls("plugin:p", t0), [15, 30, 60, 120, 240, 240]);
      svc.check_now(Some("plugin:p")).await.unwrap();
      let asked = Instant::now();
      tokio::time::sleep(Duration::from_secs(16 * 60)).await;
      assert_eq!(fake.minutes_since(asked, "plugin:p"), [0, 15]);   // the person's, then one interval later
      handle.shutdown().await;
  }

  #[tokio::test(start_paused = true)]
  async fn the_start_checks_the_agents_at_once_and_the_rest_one_interval_later() {
      // `fake.offsets(id, t0)`: the seconds after t0 of each call of that row's check
      let (fake, svc, bus) = service(vec![claude_row(), plugin_row_with_check("p")]);
      let t0 = Instant::now();
      let handle = svc.start(&bus);
      tokio::time::sleep(Duration::from_secs(1)).await;
      assert_eq!((fake.offsets("agents:claude_code", t0), fake.offsets("plugin:p", t0)), (vec![0], vec![]));
      tokio::time::sleep_until(t0 + Duration::from_secs(15 * 60 + 1)).await;
      assert_eq!((fake.offsets("agents:claude_code", t0), fake.offsets("plugin:p", t0)), (vec![0, 900], vec![900]));
      handle.shutdown().await;
  }

  #[tokio::test(start_paused = true)]
  async fn a_change_checks_the_agents_once_after_two_quiet_seconds() {
      let (fake, svc, bus) = service(vec![claude_row()]);
      let t0 = Instant::now();
      let handle = svc.start(&bus);
      for at_ms in [70_000, 70_500, 71_000] {
          tokio::time::sleep_until(t0 + Duration::from_millis(at_ms)).await;
          bus.publish(EventKind::SecretsUpdated {});
      }
      tokio::time::sleep_until(t0 + Duration::from_secs(74)).await;
      assert_eq!(fake.offsets("agents:claude_code", t0), [0, 73], "one check, two seconds after the last change");
      tokio::time::sleep_until(t0 + Duration::from_secs(80)).await;
      bus.publish(EventKind::SecretsUpdated {});
      tokio::time::sleep_until(t0 + Duration::from_secs(132)).await;
      assert_eq!(fake.offsets("agents:claude_code", t0), [0, 73], "within 60 seconds of a check it waits");
      tokio::time::sleep_until(t0 + Duration::from_secs(134)).await;
      assert_eq!(fake.offsets("agents:claude_code", t0), [0, 73, 133], "deferred to the 60-second mark, not dropped");
      handle.shutdown().await;
  }

  #[tokio::test(start_paused = true)]
  async fn only_when_asked_runs_no_interval_check() {
      let (fake, svc, bus) = service(vec![claude_row(), plugin_row_with_check("p")]);
      let t0 = Instant::now();
      let handle = svc.start(&bus);
      svc.set_interval(None).await.unwrap();
      tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
      assert_eq!((fake.offsets("agents:claude_code", t0), fake.offsets("plugin:p", t0)), (vec![0], vec![]));
      svc.check_now(Some("plugin:p")).await.unwrap();
      assert_eq!(fake.offsets("plugin:p", t0), [24 * 60 * 60], "a person's check still runs");
      handle.shutdown().await;
  }

  #[tokio::test(start_paused = true)]
  async fn a_new_program_s_row_appears_on_its_event_and_shutdown_stops_everything() {
      let (fake, svc, bus) = service(vec![claude_row()]);
      let mut events = bus.subscribe(None).unwrap().live;
      let t0 = Instant::now();
      let handle = svc.start(&bus);
      tokio::time::sleep(Duration::from_secs(1)).await;
      while events.try_recv().is_ok() {}
      fake.set_rows(vec![claude_row(), codex_row()]);      // codex_row: RowCheck::None, unknown
      bus.publish(EventKind::ProgramsUpdated {});
      tokio::time::sleep(Duration::from_secs(1)).await;
      // the event first: `overview()` itself re-derives and publishes, so it is read only after
      assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| e.kind == EventKind::SignInsUpdated {}),
              "the follower re-derived and announced the new row");
      let ids: Vec<String> = svc.overview().await.sign_ins.into_iter().map(|r| r.id).collect();
      assert_eq!(ids, ["agents:claude_code", "agents:codex"]);
      handle.shutdown().await;
      let before = fake.offsets("agents:claude_code", t0);
      bus.publish(EventKind::SecretsUpdated {});
      tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
      assert_eq!(fake.offsets("agents:claude_code", t0), before, "nothing runs after shutdown");
  }

  #[tokio::test(start_paused = true)]
  async fn shutdown_waits_for_a_check_in_flight_and_drops_it() {
      // `fake.hold(id)`: that row's check waits at the fake's gate; `fake.dropped(id)`: its check's
      // future was dropped before it answered (a guard in the fake's future sets it on drop)
      let (fake, svc, bus) = service(vec![claude_row(), plugin_row_with_check("p")]);
      fake.hold("plugin:p");
      let handle = svc.start(&bus);
      svc.request_check(Some("plugin:p")).await.unwrap();
      fake.until_started("plugin:p").await;
      tokio::time::timeout(Duration::from_secs(5), handle.shutdown()).await
          .unwrap_or_else(|_| panic!("shutdown did not return with a check held"));
      assert!(fake.dropped("plugin:p"), "the held check was not dropped");
      assert_eq!(fake.answers("plugin:p"), 0, "a cancelled check records nothing");
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server sign_ins:: 2>&1 | tail -20`.
- [ ] **Step 3: Write `schedule.rs` and the loop** as under Interfaces. The loop's body and the follower are functions of their own, each under 100 lines.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit** — `feat(server): sign-in checks at the start, on the interval and after a change, with back-off`.

---

### Task 9: The routes and the daemon

`GET /v1/sign-ins`, `POST /v1/sign-ins/check`, `PUT /v1/sign-ins/settings`; the `AppState` member; the daemon builds, starts and stops the service.

**Files:**
- Create: `crates/server/src/api/sign_ins.rs` (`use super::*;`, as `api/secrets.rs`), `crates/client/src/api/sign_ins.rs` (`Client::sign_ins` only, as `api/programs.rs`; Task 10 adds the other two calls beside it)
- Modify: `crates/client/src/api/mod.rs` (`pub mod sign_ins;` beside `pub mod secrets;`), `crates/server/src/api/mod.rs` (`mod sign_ins;`, `use sign_ins::*;`, `AppState` gains `pub sign_ins: Option<SignInService>` after `programs`, three `.route(` lines beside `/v1/secrets…`), `crates/smithagentsd/src/main.rs` (`start_sign_ins`, the member, the shutdown; the word "Workspace" stays out of it, which `crates/server/tests/vocabulary.rs` does not read), and each `AppState { … }` literal, which gains `sign_ins: None` and nothing else: `crates/server/tests/{api,compression,feedback_api,feedback_github,feedback_idea,plugin_actions,plugin_api,plugin_e2e,route_tokens,secrets_api,store_scaling}.rs` (`git grep -n "AppState {" -- crates/server crates/smithagentsd` lists them)
- Regenerated: the three wire files (the routes)
- Test: `crates/server/tests/sign_ins_api.rs` (new; its `AppState` as `tests/route_tokens.rs`' `state(tmp)` builds it, with `sign_ins: Some(..)` over a fake `SignInSources`), `crates/server/tests/api.rs` (the 503), `crates/smithagentsd/tests/daemon_process.rs` (the guarded daemon; two existing tests and `poll_until_sign_ins_checked`), `crates/client/tests/common/mod.rs` (`seq_after_the_start_sign_in_check`, `K`), `crates/client/tests/ensure.rs` and `crates/client/tests/relay.rs` (the edits below). Every helper in a `tests/` file returns a `Result` or fails with `unwrap_or_else(|e| panic!(…))` (Global Constraints, Lints).
- Existing tests this task changes, and the edit each gets (every daemon now publishes `sign_ins_updated` at its start: its start check marks `agents:claude_code` `checking` and publishes, then ends in a new state and publishes again, so **K = 2** events; and it resolves `[agent_env]` for Claude Code when `runnable` lets it run):
  - A new helper `seq_after_the_start_sign_in_check(client: &Client, at_least: u64) -> u64` in `crates/client/tests/common/mod.rs` (so `relay.rs` reaches it too), used beside `base_after_the_start_check` in `crates/client/tests/ensure.rs`: it waits until `client.sign_ins()` shows `agents:claude_code` neither `unchecked` nor `checking` and `client.health()`'s `latest_seq` is at least `at_least`, and answers that seq; `const K: u64 = 2` beside it, with a comment saying what the two events are. It fails with `unwrap_or_else(|e| panic!(…))`.
  - `crates/client/tests/ensure.rs` `ensure_starts_daemon_when_none_running` (a guarded daemon): `health.latest_seq` is read after `seq_after_the_start_sign_in_check(&client, K)` and is `K`, not `0`.
  - `ensure.rs` `restarted_daemon_rejects_a_seq_from_before_the_restart`: `base` (and the base after the restart) comes from `seq_after_the_start_sign_in_check(&client, 1 + K)` after `base_after_the_start_check`; `assert_eq!(base, 1 + K, "the start's programs_updated and its sign-in check's two")`; `base + 2` is unchanged.
  - `ensure.rs` `events_stream_yields_agent_created`: its `base` comes from the same helper (`1 + K`), so no late `sign_ins_updated` comes before `agent_created`, live or replayed.
  - `crates/smithagentsd/tests/daemon_process.rs` `daemon_writes_lockfile_and_serves_health`: after `poll_until_checked`, a new helper beside it, `poll_until_sign_ins_checked(&client)` (the same wait through `client.sign_ins()`), then `latest_seq` is `1 + K` (3), not 1.
  - `daemon_process.rs` `a_secrets_toml_that_cannot_be_used_is_not_read_at_start_and_the_overview_says_why` keeps its point: its daemon is started by hand as `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn` starts one (not `Daemon::spawn_with_env`, which always adds fake-claude), with `--claude-bin <tmp>/no-claude` (a missing file) and the same short `PATH`: `runnable` refuses (`MissingWhy::FlagFile`), so the start check asks for no environment and `secrets.toml` is still not read at start; every assertion is unchanged.
  - `crates/client/tests/relay.rs` `the_relay_keeps_its_port_and_follows_its_upstream`: before it reads `health.latest_seq` through the relay, it calls `seq_after_the_start_sign_in_check(&client, 1 + K)` on the direct client, so no late `sign_ins_updated` arrives on the events stream it expects to be revoked.
- Existing tests this task can disturb but does not change, each run in Step 5:
  - `crates/smithagentsd/tests/daemon_process.rs` `the_check_at_the_start_runs_only_the_flags_stand_ins_and_never_delays_readiness`: its `held-claude` answers `auth` with nothing and exit 0 (the row reads `unknown`), and `version.runs` counts `--version` only; the sign-in check's `runnable` joins the start's held check through `PluginManager::checked_commands`, so the count stays 1.
  - The same file's `the_program_flags_give_the_agent_providers_their_files`: its `claude-stand-in` prints `2.1.330`, below the minimum, so `runnable` refuses `TooOld` and `auth status` never runs; the row reads `unknown` with E1's sentence; it asserts nothing of sign-ins.
  - The same file's `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn`: safe only under Task 7's log rule. Its daemon's row now carries the `Guarded` sentence (`… does not run here …`), and the test asserts the log never holds "does not run here" and holds exactly one line with `SMITHAGENTS_NO_PROGRAM_LOOKUP`; the check's log line is the row id and `not run`, never the sentence.
  - The same file's `a_message_is_refused_by_a_real_daemon_while_its_sign_in_does_not_resolve`: the start check resolves the same failing `[agent_env]`; the row's sentence names `CLAUDE_CODE_OAUTH_TOKEN`, so the check's log line is the row id and `not run` alone (Task 7), or that test's `!log.contains("CLAUDE_CODE_OAUTH_TOKEN")` fails.
  - Every other `Daemon::spawn` there, and `crates/app/tests/{link,intent_link,feedback_link}.rs` and `crates/client/tests/{connect,plugins}.rs` (fake-claude with no `FAKE_CLAUDE_AUTH_STATUS_FILE`): the start check reads `unknown` and logs one warning; none counts warnings or `fake-claude` runs. `crates/app/tests/link.rs` reads the very next action after a plugin update (`ToolsLoaded`): the start's sign-ins events come long before it; look at it in Step 5.
  - `crates/client/tests/secrets.rs` (no `--claude-bin`, the guard on): `runnable` refuses with `MissingWhy::Guarded`, so the recorder `claude` in its `bin` never runs (`holds_no_value`'s `runs` check); its `[agent_env]` pointers are `env` pointers, which run nothing.

**Interfaces:**
- Consumes: `SignInService` (Tasks 7 and 8), `ApiBytes`, `json_object`, `ApiError::{new, bad_request}`, `SignInCheckRequest`, `SignInSettingsRequest`.
- Produces:
  ```rust
  // crate::api (sign_ins.rs)
  // names of their own: `api/secrets.rs` has a CHECK_BODY, and both modules are `use …::*`d in api/mod.rs
  pub(super) const SIGN_IN_CHECK_BODY: &str = r#"the body must be {} or {"id": "<sign-in id>"}"#;
  pub(super) const SIGN_IN_SETTINGS_BODY: &str = r#"the body must be {"interval_mins": <minutes or null>}"#;
  pub(super) fn sign_in_service(s: &AppState) -> Result<SignInService, ApiError>;  // 503 sign_ins_unavailable
  pub(super) async fn get_sign_ins(State(s): State<AppState>) -> Result<Json<SignInsOverview>, ApiError>;
  pub(super) async fn check_sign_ins(State(s): State<AppState>, ApiBytes(body): ApiBytes) -> Result<StatusCode, ApiError>;   // 202
  pub(super) async fn put_sign_in_settings(State(s): State<AppState>, ApiBytes(body): ApiBytes) -> Result<StatusCode, ApiError>; // 204
  impl From<SignInError> for ApiError { /* NotFound → 404 sign_in_not_found; InvalidInterval → 400 invalid_interval; Save → 500 io_error, logged by kind */ }

  // smithagents_client (crates/client/src/api/sign_ins.rs)
  impl Client {
      /// The sign-ins of the daemon's runtime, as it holds them: it runs nothing for this.
      /// # Errors
      /// The client's, as for every read.
      pub async fn sign_ins(&self) -> Result<SignInsOverview, ClientError>;
  }

  // crates/smithagentsd/src/main.rs
  fn start_sign_ins(store: &Store, secrets: &SecretsService, plugins: &PluginManager, programs: &ProgramService,
                    paths: &Paths, bus: &EventBus, tasks: &TaskScope) -> (SignInService, SignInServiceHandle);
  ```
  The check body: `json_object` (an object only), a `null` `id` refused as `secrets.rs`' check refuses a `null` `plugin_id`, then `SignInCheckRequest`; any refusal `bad_request(SIGN_IN_CHECK_BODY)`. The settings body: an object holding `interval_mins` (else `SIGN_IN_SETTINGS_BODY`), then `SignInSettingsRequest` (else `SIGN_IN_SETTINGS_BODY`), then `set_interval` run `detached(&s.tasks, …)` as every write of `api/secrets.rs` is, so a client that gives up mid-request cannot cancel a save half way (`invalid_interval` for a number that is not a choice). In `run()`, right after `let program_handle = program_service.start(…)`: `let (sign_ins, sign_in_handle) = start_sign_ins(…)` (`SignInService::new(Arc::new(DaemonSources::new(store.clone(), secrets.clone(), plugins.clone(), program_service.clone(), paths.home.clone())), bus, tasks.child_token())`, then `start(bus)`); the `AppState` literal gains `sign_ins: Some(sign_ins.clone())`; after `serve` returns, `sign_in_handle.shutdown().await` beside `program_handle.shutdown().await`, before `plugins.shutdown()` and `store.close()`. The idle closure is not changed. `run()` keeps its `too_many_lines` standing: if it is counted now, three more lines keep one warning; if not, it stays under.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/sign_ins_api.rs
  #[tokio::test]
  async fn the_overview_is_answered_and_runs_nothing() {
      let (status, body) = fx.call(Method::GET, "/v1/sign-ins", None).await;
      assert_eq!(status, 200);
      assert_eq!(body["interval_mins"], 15);
      assert_eq!(body["sign_ins"][0]["id"], "agents:claude_code");
      assert_eq!(fx.fake.total_calls(), 0);
  }

  #[tokio::test]
  async fn a_check_is_accepted_with_no_body_and_its_rows_read_checking() {
      let (status, body) = fx.call(Method::POST, "/v1/sign-ins/check", Some(json!({"id": "agents:claude_code"}))).await;
      assert_eq!((status, body), (202, Value::Null));
      assert_eq!(fx.call(Method::GET, "/v1/sign-ins", None).await.1["sign_ins"][0]["checking"], true);
      assert_eq!(fx.call(Method::POST, "/v1/sign-ins/check", Some(json!({}))).await.0, 202);
  }

  #[tokio::test]
  async fn each_refusal_has_its_code_and_repeats_nothing_sent() {
      let check_body = r#"the body must be {} or {"id": "<sign-in id>"}"#;
      for bad in [json!([]), json!({"id": null}), json!({"id": "x", "LEAK-5ecret": 1}), json!("LEAK-5ecret")] {
          assert_eq!(fx.call(Method::POST, "/v1/sign-ins/check", Some(bad)).await, (400, error("bad_request", check_body)));
      }
      assert_eq!(fx.call(Method::POST, "/v1/sign-ins/check", Some(json!({"id": "plugin:LEAK-5ecret"}))).await,
                 (404, error("sign_in_not_found", "no sign-in by that id")));
      let settings_body = r#"the body must be {"interval_mins": <minutes or null>}"#;
      for bad in [json!({}), json!({"interval_mins": "15"}), json!({"interval_mins": -5}), json!({"interval_mins": 15, "LEAK-5ecret": 0})] {
          assert_eq!(fx.call(Method::PUT, "/v1/sign-ins/settings", Some(bad)).await, (400, error("bad_request", settings_body)));
      }
      assert_eq!(fx.call(Method::PUT, "/v1/sign-ins/settings", Some(json!({"interval_mins": 7}))).await,
                 (400, error("invalid_interval", "The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.")));
      fx.fake.fail_saves();
      assert_eq!(fx.call(Method::PUT, "/v1/sign-ins/settings", Some(json!({"interval_mins": 60}))).await,
                 (500, error("io_error", "The sign-in settings could not be saved.")));
  }

  #[tokio::test]
  async fn the_interval_is_set_and_announced() {
      let mut events = fx.events();
      assert_eq!(fx.call(Method::PUT, "/v1/sign-ins/settings", Some(json!({"interval_mins": null}))).await, (204, Value::Null));
      assert_eq!(fx.call(Method::GET, "/v1/sign-ins", None).await.1["interval_mins"], Value::Null);
      assert_eq!(next_kind(&mut events).await, EventKind::SignInsUpdated {});
  }

  // crates/server/tests/api.rs
  #[tokio::test]
  async fn the_sign_in_routes_answer_503_without_the_service() {
      for (method, path, body) in [(Method::GET, "/v1/sign-ins", None), (Method::POST, "/v1/sign-ins/check", Some(json!({}))),
                                   (Method::PUT, "/v1/sign-ins/settings", Some(json!({"interval_mins": 15})))] {
          let (status, body) = fx.call(method, path, body).await;
          assert_eq!((status, body["error"].as_str()), (503, Some("sign_ins_unavailable")));
          assert_eq!(body["message"], "the sign-in service is not connected");
      }
  }

  // crates/smithagentsd/tests/daemon_process.rs
  #[tokio::test]
  async fn a_guarded_daemon_without_a_claude_flag_checks_nothing_and_still_exits_idle() {
      use smithagents_server::plugins::NO_PROGRAM_LOOKUP;
      use std::os::unix::fs::PermissionsExt;
      // built as `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn` builds its
      // daemon: the guard asserted and set on the child, and a marker `claude` first on a short PATH,
      // so even a broken guard runs a stand-in and never this machine's claude
      assert_eq!(std::env::var_os(NO_PROGRAM_LOOKUP).as_deref(), Some(OsStr::new("1")),
                 "{NO_PROGRAM_LOOKUP} is 1 in every program cargo runs here (.cargo/config.toml): run the tests through cargo");
      let tmp = tempfile::tempdir().unwrap();
      let home = tmp.path().join("home");
      let bin = tmp.path().join("bin");
      std::fs::create_dir(&bin).unwrap();
      let marker = tmp.path().join("claude.ran");
      let marker_text = marker.to_str().unwrap();
      assert!(!marker_text.contains('\''), "a path with a quote: {marker_text}");
      let claude = bin.join("claude");
      std::fs::write(&claude, format!("#!/bin/sh\n: > '{marker_text}'\n")).unwrap();
      std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
      let path = std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
      let log = tmp.path().join("daemon.log");
      let out = File::create(&log).unwrap();
      // not `Daemon::spawn`, which always gives --claude-bin; its Drop still checks the tripwire
      let mut daemon = Daemon {
          child: Command::new(DAEMON).arg("--home").arg(&home)
              .args(smithagents_test_support::no_agy_or_codex(tmp.path()))
              .args(["--idle-timeout-secs", "3"])
              .env_remove("SMITHAGENTS_HOME")
              .env(NO_PROGRAM_LOOKUP, "1")
              .env("PATH", &path)
              .stdin(Stdio::null()).stdout(out.try_clone().unwrap()).stderr(out)
              .spawn().unwrap(),
          log: log.clone(),
      };
      let info = daemon.wait_for_lockfile(&home).await;
      let client = smithagents_client::Client::new(&info);
      let deadline = Instant::now() + PATIENCE;
      let claude = loop {
          let row = client.sign_ins().await.unwrap().sign_ins.into_iter().find(|r| r.id == "agents:claude_code").unwrap();
          if row.state != SignInState::Unchecked { break row; }
          assert!(Instant::now() < deadline, "never checked; log:\n{}", daemon.log_text());
          tokio::time::sleep(POLL).await;
      };
      assert_eq!(claude.state, SignInState::Unknown);
      assert!(claude.message.as_deref().unwrap().starts_with(
          "Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin"),
          "{:?}", claude.message);
      let status = daemon.wait_exit(PATIENCE).await
          .unwrap_or_else(|| panic!("the daemon kept running; log:\n{}", daemon.log_text()));
      assert_eq!(status.code(), Some(0), "log:\n{}", daemon.log_text());
      assert!(!daemon.log_text().contains("auth status"), "{}", daemon.log_text());
      assert!(!marker.exists(), "a claude ran under the guard");
      // the Drop of `daemon` runs `no_program_looked_up(&log)`
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test sign_ins_api --test api 2>&1 | tail -20`.
- [ ] **Step 3: Write the handlers, the routes, the member, `Client::sign_ins` and the daemon's wiring** as under Interfaces; add `sign_ins: None` to each listed test literal; make the edits to the six existing tests listed under Files (and add the two helpers), and no other.
- [ ] **Step 4: Make the wire files again** — `cargo run -p contractgen -- generate`, then `-- check` (exit 0) and `cargo test -p smithagents-core --test wire_schema`; `PROTOCOL` is not raised again here (Task 1 did; Task 12 sets it after the rebase). `crates/server/tests/route_tokens.rs` reads the three new routes from `routes()` by itself.
- [ ] **Step 5: Run the tests named under Files** — `cargo test -p smithagentsd 2>&1 | tail -20`, `cargo test -p smithagents-client 2>&1 | tail -20`, `cargo test -p smithagents-app --test link --test intent_link --test feedback_link 2>&1 | tail -20`: the edited tests pass as edited and every other one passes unchanged; a failure outside the list is fixed in this plan's code, never by changing that test.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 7: Commit** with the three generated files — `feat(server): the sign-in routes, and the daemon runs the sign-in service`.

---

### Task 10: The client's calls

**Files:**
- Modify: `crates/client/src/api/sign_ins.rs` (made by Task 9 with `Client::sign_ins`; the two calls below join it)
- Test: `crates/client/tests/sign_ins.rs` (new; a real daemon as `tests/secrets.rs`' `Daemon` starts one, given `--claude-bin` at a fake-claude wrapper in the test's own 0700 folder and `no_agy_or_codex`; `Daemon::start(env)` adds `env` to the daemon's environment, and the wrapper exports `FAKE_CLAUDE_AUTH_STATUS_FILE`, `FAKE_CLAUDE_AUTH_LOG` and `FAKE_CLAUDE_AUTH_ENV_NAMES_FILE` in the test's folder; its helpers return a `Result` or fail with `unwrap_or_else(|e| panic!(…))`)

**Interfaces:**
- Consumes: `Client::{fetch_read, send_mutation, url}`, `Client::sign_ins` (Task 9), `SignInsOverview`.
- Produces:
  ```rust
  impl Client {
      /// Asks the daemon to check one sign-in (`Some(id)`) or all; it answers before the checks end,
      /// and `sign_ins_updated` follows each change.
      /// # Errors
      /// `ClientError` with the daemon's 404 `sign_in_not_found`, or the client's own.
      pub async fn check_sign_ins(&self, id: Option<&str>) -> Result<(), ClientError>;
      /// Sets how often the daemon checks: one of 5, 15, 30, 60, 240, 1440 minutes, or `None` for only when asked.
      /// # Errors
      /// `ClientError` with the daemon's 400 `invalid_interval` or 500 `io_error`, or the client's own.
      pub async fn set_sign_in_interval(&self, interval_mins: Option<u32>) -> Result<(), ClientError>;
  }
  ```
  `check_sign_ins` posts `{}` or `{"id": id}`; `set_sign_in_interval` puts `{"interval_mins": n}` (a `null` for `None`).

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn the_client_reads_checks_and_sets_the_interval() {
      let d = Daemon::start(&[]).await;     // status file {"authMethod":"claude.ai"}, FAKE_CLAUDE_AUTH_LOG in the test's folder
      let o = d.client.sign_ins().await.unwrap();
      assert_eq!((o.interval_mins, o.sign_ins[0].id.as_str()), (Some(15), "agents:claude_code"));
      d.client.check_sign_ins(Some("agents:claude_code")).await.unwrap();
      let row = d.until("Claude Code is checked", |o| o.sign_ins[0].state == SignInState::SignedIn).await;
      assert_eq!(row.sign_ins[0].agents.as_ref().unwrap().auth_method.as_deref(), Some("claude.ai"));
      // `assert_api` as `crates/client/tests/secrets.rs` writes it (a match on `ClientError::Api`)
      assert_api(&d.client.check_sign_ins(Some("plugin:nope")).await.unwrap_err(),
                 404, "sign_in_not_found", "no sign-in by that id");
      d.client.set_sign_in_interval(None).await.unwrap();
      assert_eq!(d.client.sign_ins().await.unwrap().interval_mins, None);
      assert_api(&d.client.set_sign_in_interval(Some(7)).await.unwrap_err(), 400, "invalid_interval",
                 "The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.");
  }

  #[tokio::test]
  async fn the_interval_outlives_a_restart() {
      let mut d = Daemon::start(&[]).await;
      d.client.set_sign_in_interval(Some(60)).await.unwrap();
      // `restart`: stops the daemon as `holds_no_value` does, then `ensure_ready` on the same home and options
      d.restart().await;
      assert_eq!(d.client.sign_ins().await.unwrap().interval_mins, Some(60));
  }

  #[tokio::test]
  async fn the_daemon_s_own_check_never_passes_a_smithagents_secret_variable() {
      // the daemon's path (`run_auth_status`, over its own environment), not Task 5's copy form
      let d = Daemon::start(&[("SMITHAGENTS_SECRET_FIXTURE_WASM__TOKEN", "made-up-5ecret")]).await;
      d.client.check_sign_ins(Some("agents:claude_code")).await.unwrap();
      d.until("Claude Code is checked", |o| o.sign_ins[0].state == SignInState::SignedIn).await;
      let names = d.auth_env_names();     // FAKE_CLAUDE_AUTH_ENV_NAMES_FILE, one name a line
      assert!(names.iter().any(|n| n == "HOME"), "{names:?}");
      assert!(!names.iter().any(|n| n.starts_with("SMITHAGENTS_SECRET_")), "{names:?}");
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test sign_ins 2>&1 | tail -20`.
- [ ] **Step 3: Write the two calls** as under Interfaces.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit** — `feat(client): the sign-ins calls`.

---

### Task 11: The leak and never-signs-in proof

Every stand-in answering with a marker, and nothing of it anywhere it must not be. In two halves: a real daemon for Claude Code (a real daemon cannot load the fake vault: `VAULT_MANIFEST` is `host = "in-process"`, which discovery refuses in either plugin root, and GitHub is not embedded, while an installed wasm plugin starts disabled), and the vault and a GitHub-like plugin in process, on Task 7's fixture.

**Files:**
- Modify: `crates/client/tests/sign_ins.rs` (the real daemon: Claude Code's markers), `crates/server/tests/sign_ins.rs` (in process: the vault's markers and fake-gh's calls)
- Test: the same

**Interfaces:**
- Consumes: Task 10's `Daemon` fixture; `Client::events(Some(0))`; the daemon's log (`TestHome::log()`); its four database files, `smithagents.db`, `smithagents.db-wal`, `smithagents-cache.db` and `smithagents-cache.db-wal` in its home (read as `database_files` in `crates/smithagentsd/tests/daemon_process.rs` reads one database's two: a file that is not there is skipped), once while the daemon runs and once after it stopped. Task 7's `Fx` of `crates/server/tests/sign_ins.rs` (a store on a file, the vault, the GitHub-like plugin over fake-gh), with a router over an `AppState` holding `sign_ins: Some(fx.svc.clone())` built as `tests/route_tokens.rs`' `state(tmp)` builds one, the log captured by `tests/common/logs.rs`' `logs()`, and the store's two files.

- [ ] **Step 1: Write the test**

  ```rust
  #[tokio::test]
  // crates/client/tests/sign_ins.rs: the real daemon, Claude Code's markers
  #[tokio::test]
  async fn a_check_never_signs_in_and_nothing_it_printed_leaves_the_daemon() {
      // fake-claude's status file:
      // {"authMethod":"claude.ai","email":"owner@example.com","organization":"Example Org",
      //  "subscriptionType":"max","token":"LEAK-5ecret","configDirectory":"/path/to/LEAK-5ecret-dir"}
      // and it writes LEAK-5ecret-stderr on stderr
      let mut d = Daemon::start(&[]).await;
      d.client.check_sign_ins(None).await.unwrap();
      d.until("every row was checked", |o| o.sign_ins.iter().all(|r| !r.checking && r.checked_at.is_some())).await;

      // the account is in the GET answer, and only there
      let get = d.raw(Method::GET, "/v1/sign-ins", "").await.1.to_string();
      assert!(get.contains("owner@example.com") && get.contains("Example Org"));
      let events = serde_json::to_string(&d.events().await).unwrap();
      // `d.database_files()`: the four files of the home, each that exists
      let running = d.database_files();
      let log = d.stop_and_log();
      let stopped = d.database_files();
      let databases: Vec<(String, String)> = running.into_iter().chain(stopped)
          .map(|(path, bytes)| (path, String::from_utf8_lossy(&bytes).into_owned())).collect();
      assert!(databases.iter().any(|(path, _)| path.ends_with("smithagents.db")), "{:?}",
              databases.iter().map(|(p, _)| p).collect::<Vec<_>>());
      for marker in ["LEAK-5ecret", "/path/to/LEAK-5ecret-dir"] {
          assert!(!get.contains(marker), "{marker} is in the answer");
          assert!(!events.contains(marker), "{marker} is in an event");
          assert!(!log.contains(marker), "{marker} is in the log:\n{log}");
          for (path, text) in &databases {
              assert!(!text.contains(marker), "{marker} is in {path}");
          }
      }
      for account in ["owner@example.com", "Example Org"] {
          assert!(!events.contains(account) && !log.contains(account), "{account} left the GET answer");
          for (path, text) in &databases {
              assert!(!text.contains(account), "{account} is in {path}");
          }
      }
      // the log says what happened, in its words only: the first end of the row, at info
      assert!(log.lines().any(|l| l.contains("agents:claude_code") && l.contains("checked")), "{log}");

      // nothing but a status was ever asked
      assert!(d.auth_log().iter().all(|line| line == "auth status --json"), "{:?}", d.auth_log());
  }

  // crates/server/tests/sign_ins.rs: in process, the vault and the GitHub-like plugin
  #[tokio::test]
  async fn a_plugin_s_check_never_signs_in_and_nothing_it_printed_leaves_the_service() {
      // fake-vault's `fail` control file: it prints LEAK-vault-stdout and LEAK-vault-stderr and
      // exits 1 on the first check; then `signed-out` (exit 4) on the second
      let fx = Fx::start().await;
      let app = fx.router();
      let mut events = fx.bus.subscribe(None).unwrap_or_else(|e| panic!("subscribe: {e}")).live;
      fx.vault.set("fail", "");
      assert_eq!(call(&app, Method::POST, "/v1/sign-ins/check", json!({})).await.0, 202);
      fx.until_checked("provider:fake-vault").await;
      fx.vault.clear("fail");
      fx.vault.set("signed-out", "");
      assert_eq!(call(&app, Method::POST, "/v1/sign-ins/check", json!({"id": "provider:fake-vault"})).await.0, 202);
      fx.until_state("provider:fake-vault", SignInState::SignedOut).await;

      let get = call(&app, Method::GET, "/v1/sign-ins", Value::Null).await.1.to_string();
      let sent = serde_json::to_string(&std::iter::from_fn(|| events.try_recv().ok()).collect::<Vec<_>>()).unwrap();
      let log = logs().text();
      let databases = fx.database_files();     // the store's file and its -wal, each that exists
      for marker in ["LEAK-vault-stdout", "LEAK-vault-stderr"] {
          assert!(!get.contains(marker), "{marker} is in the answer");
          assert!(!sent.contains(marker), "{marker} is in an event");
          assert!(!log.contains(marker), "{marker} is in the log:\n{log}");
          for (path, bytes) in &databases {
              assert!(!String::from_utf8_lossy(bytes).contains(marker), "{marker} is in {path}");
          }
      }
      assert!(log.lines().any(|l| l.contains("provider:fake-vault") && l.contains("exit status 1")), "{log}");
      assert!(log.lines().any(|l| l.contains("provider:fake-vault") && l.contains("exit status 4")), "{log}");
      assert!(!fx.vault.calls().iter().any(|c| c.contains("login") || c.contains("logout")), "{:?}", fx.vault.calls());
      let gh = fx.gh_calls();
      assert!(gh.iter().any(|c| c == "auth token"), "the GitHub-like row was checked: {gh:?}");
      assert!(!gh.iter().any(|c| c.starts_with("auth login") || c.starts_with("auth logout")), "{gh:?}");
  }

  #[tokio::test]
  async fn an_email_too_long_or_on_two_lines_is_not_shown() {
      let d = Daemon::start(&[]).await;
      let long = format!("{}@example.com", "a".repeat(290));
      for email in [long.as_str(), "owner@example.com\nx"] {
          // `status(json)` rewrites FAKE_CLAUDE_AUTH_STATUS_FILE; `serde_json` escapes the line break
          d.status(&json!({"authMethod": "claude.ai", "email": email}).to_string());
          let before = d.client.sign_ins().await.unwrap().sign_ins[0].checked_at;
          d.client.check_sign_ins(Some("agents:claude_code")).await.unwrap();
          let o = d.until("checked again", |o| o.sign_ins[0].checked_at != before && !o.sign_ins[0].checking).await;
          let agents = o.sign_ins[0].agents.clone().unwrap();
          assert_eq!((agents.auth_method.as_deref(), agents.account), (Some("claude.ai"), None), "{email:?}");
      }
  }
  ```
- [ ] **Step 2: Run them** — `cargo test -p smithagents-client --test sign_ins 2>&1 | tail -20` and `cargo test -p smithagents-server --test sign_ins 2>&1 | tail -20`. They pass on Tasks 1 to 10; a failure here is a leak to fix in the task that owns the code, never by loosening the test.
- [ ] **Step 3: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 4: Commit** — `test: a sign-in check never signs in, and nothing it printed leaves the daemon`.

---

### Task 12: The guide

The wire's number after the rebase, then the first part of `docs/sign-ins.md`, and `[sign_in]` in the manifest reference. This is the task after the rebase on `main` (Status line).

**Files:**
- Create: `docs/sign-ins.md`
- Modify: `crates/core/src/lib.rs` (`PROTOCOL` and its history line), `tools/contractgen/src/lib.rs` (`collect_schemas`' length), the three generated wire files; `docs/plugins.md` (`[sign_in]` beside `[provides.secrets]` in the manifest reference: its keys, limits and seven refusals with their `rule()` sentences; one line linking `sign-ins.md`), `docs/agent-programs.md` (its "Each program's sign-in" gains one sentence linking `sign-ins.md`; "Not built yet" names the Codex and agy checks). Both docs changed on `main` after `b426656`: edit `main`'s text as the rebase leaves it.
- Test: `crates/app/tests/vocabulary.rs`, `crates/server/tests/vocabulary.rs` (run, not changed)

- [ ] **Step 1: The wire after the rebase.** Set `PROTOCOL` to `main`'s number now plus one (E1 plan 4 keeps 9, D5 plan 1 takes 10, so most likely 11) and make this plan's history line carry that number; set `collect_schemas`' length in its type to the entries it now holds (count after the rebase, never before: `main` gains entries from `fix/contract-coverage` too); `cargo run -p contractgen -- generate`, then `cargo run -p contractgen -- check` (exit 0) and `cargo test -p smithagents-core --test wire_schema`. These files, with the three generated ones, go into this task's one commit (Step 5).
- [ ] **Step 2: Write the guide.** In the voice of `docs/agent-programs.md` (a contents line, then sections), from the design, saying only what is built after Task 11:
  - **What a sign-in is**: one per thing (the agents of each program in use, each secrets provider, each plugin that signs in), the kinds and ids, the six states and which count as signed out, `checking`.
  - **The rows**: where each comes from (A1's secrets overview, the plugins' states, the programs in use), their order, a plugin without `[sign_in]` (its secrets with hosts), an installed plugin (its help only), a disabled one (no row).
  - **Claude Code's check**: `claude auth status --json` with the agents' own environment, in the daemon's home, 10 s, what is read (`authMethod`, `loginExpiresAt`, the account) and what is never kept; the expected method table; every sentence of the agents row this plan writes, quoted.
  - **A plugin's or provider's check**: A1's check, then the declared `check` by its exit status; their sentences.
  - **agy and Codex**: their rows say `This daemon cannot run agy yet.` / `This daemon cannot run Codex yet.` until their adapters and checks are built.
  - **When checks run**: on request, after a change, on the interval (the choices), at the start, single flight, four at once, the 60-second rule, the back-off; checks never keep the daemon from its idle exit.
  - **Signing in**: SmithAgents never signs in or out; the owner runs the command the row shows, where the daemon runs, then checks again. The table of the design's "Signing in" for `machine` and plugins only.
  - **What is kept and what never is**: the record (`settings`, key `sign_ins`), the memory, never a credential; the log's words.
  - **Routes, the event and the client**: the three routes, their bodies, every error code and sentence, `sign_ins_updated`, the three calls.
  - **Under cargo**: the stand-ins (`fake-claude`'s `FAKE_CLAUDE_AUTH_*`), never a real program.
  - **Not built yet**: the assignment (own folder, a token in Secrets), the hold, the sign-out route, the Codex and agy checks, and the app's screens (plans 2 and 3).
  Never write "each Workspace's daemon"; write "the daemon of a runtime" or "each runtime's daemon"; none of `crates/app/tests/vocabulary.rs`' phrases.
- [ ] **Step 3: Run the vocabulary tests** — `cargo test -p smithagents-app --test vocabulary` and `cargo test -p smithagents-server --test vocabulary`.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit** — `docs: the sign-ins guide, [sign_in] in the plugins guide, and the wire on the rebased main`, naming the final `PROTOCOL` in the body.

## After the last task

- `GET /v1/sign-ins` of a daemon started with a fake-claude wrapper lists `agents:claude_code` (checked at its start), the vault and GitHub where they are enabled; `POST /v1/sign-ins/check` answers 202 and the rows follow by `sign_ins_updated`; `PUT /v1/sign-ins/settings` keeps the interval across a restart.
- Plan 2 builds the assignment and the hold on this service: the agents' `choice`, `label`, `assigned_on`, `folder`, `last_turn` and `hold` members are on the wire already (Decision 3), the record keeps its `agents` member (Decision 2), and the service becomes the agent service's `AgentEnvSource`.
- **For plan 2's "needs" (so its planner does not ask again):** Decision 8 is ruled for all of A2 (`a2p1-rulings-1.md` item 2). Every daemon sentence of plan 2 that says "Workspace" is written with what the daemon knows (this machine, its user account, this daemon), never "Workspace"; where a person needs the word, the app adds it in its own text (plan 3). In the design, at least: `own_folder_not_offered` (`agy keeps its login for the whole user, so a Workspace cannot have an agy sign-in folder of its own. …`), `not_own_folder` (`Only this Workspace's own sign-in folder can be signed out from here.`), the `io_error` folder sentence (`This Workspace's sign-in folder could not be made.`), the `own_folder` row line (`Assigned: this Workspace's own PROGRAM folder`) and the own folder's check (`This Workspace's own sign-in folder has no Claude Code login yet.`); plan 2's planner searches the design for any other. Decision 6 is ruled too (item 1): any check of an agent program gets a turn's environment through `set_agent_env`, never an allowlist.
- `PROTOCOL`, `collect_schemas`' length and the generated wire files are set on the rebased `main` by Task 12's Step 1.
