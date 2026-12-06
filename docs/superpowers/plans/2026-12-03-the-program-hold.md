# The Program Hold and the Plans per Program: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A program that keeps refusing (a usage limit, a refused sign-in, runs that fail before they begin) is held on its daemon and nowhere else: its queued intents wait, its messages are refused before they are kept, its polish passes do not start, a running turn finishes, and a person can press Try again; each program's plan readings and plan hold are its own.

**Architecture:** The hold lives with the program status (`crate::programs::ProgramService`), not in the limits: a pure rule set (`crate::program_hold`) decides from what each run's end says, the service keeps and persists the result (`program_holds`, migration `0013`), shows it as the status's new `hold` member, and times its end with one timer. The agent service and the intent service tell it how each run ended and ask it before a message, a polish pass or an intent's start. The plan's readings and usage rows gain their program; the plan hold of C1 becomes one hold per program.

**Tech Stack:** Rust stable, edition 2021; tokio, serde, sqlx (SQLite), axum, reqwest (the client's), chrono, thiserror, tracing. No new crate.

**Spec:** `docs/superpowers/specs/2026-11-29-agent-programs-design.md`: "Limits per program", "When a program keeps refusing: the program hold", "Routes, events and errors", "What is stored" (plan 4's migration), "Every sentence the daemon writes", "How it is tested" (Limits, The program hold), "Compatibility", "Suggested split into plans" item 4, "Risks", "Left to the builder", "Calls made for the owner". Built before it: `docs/superpowers/plans/2026-12-01-the-program-of-an-agent.md` and `docs/superpowers/plans/2026-12-01-the-programs-status.md` (read their Decisions; their names are used here as built). The sign-in design (`docs/superpowers/specs/2026-11-29-sign-in-service-design.md`) says what it needs from this plan; "Decisions made while planning" answers each point.

## Scope

In this plan: the program hold (its readings for Claude Code, the count of runs that fail before they begin, the back-off, probing, Try again, `program_holds`, `signed_out` from a refused hold, the `hold` member of the status, 409 `program_held`, `POST /v1/programs/{program}/try-again`, 400 `unknown_program`); the seam the sign-in service sets and lifts a hold through (`set_hold`, `lift_hold`) and the per-program agent environment seam (`AgentEnvSource::agent_env_for`); the per-program plan readings and plan hold; `run_usage.program`; migration `0013_program_holds.sql`; the wire's generated files (`crates/core/wire-schema.json` and the two files `tools/contractgen` writes with it); the client's `try_again`; `docs/limits.md` and `docs/agent-programs.md`; the four items the review of the first half left (Decisions 19 to 22).

Not in this plan: every screen (plan 6: the hold's lines, Try again's button, "Waiting:" and "Queue held:" texts, the Now block's program names); agy's `/usage` run, its plan readings and its refusal readings (plan 5); Codex (plan 7, parked); the sign-in service's own reasons, sentences and checks (A2): `signed_out` is set here only by a `refused` hold. The app does not read `hold`, `try-again` or a program on a plan window: it compiles and behaves as before (its "Queue held:" and "Waiting:" lines still read a plan hold as one on every intent, Decision 13).

## What changes for a person

1. **A program that keeps refusing stops being tried.** After one run that ended with a usage-limit reading, or a sign-in refusal, or two runs in a row that failed before they began, the queued intents of that program stay Queued (no start error, nothing made), a message or chat to one of its agents is refused 409 `program_held` and not kept, a polish pass under it does not start, and the other programs go on. A turn already running finishes. This works with every limit off: it is not a limit.
2. **It ends by itself or by a person.** A usage limit with a believed reset time ends then; a limit with none, and runs that fail before they begin, end after 15 minutes, 30, 60, 120 and at most 4 hours; a refused sign-in ends when a person presses Try again (`POST /v1/programs/{program}/try-again`). When a timed hold ends the program is **probing**: the queue starts at most one intent of it until that run ends, and messages are let through; that run decides.
3. **It survives a restart**, with its back-off. The count of runs that failed before they began does not.
4. **`GET /v1/programs` gains `hold` on each program**, and a program held for a refused sign-in reads `signed_out` while the hold stands. An older app ignores `hold`.
5. **A queued intent waiting on a timed hold keeps a local daemon from exiting as idle.** One held `refused` may exit, and holds again when it starts.
6. **The plan's readings are per program.** The Limits status lists each reading with its program; a `rejected` Claude Code reading holds a queued Claude Code intent and not another program's; the plan hold's `Hold::Plan` names its program. Only Claude Code reports windows until plan 5.
7. **Usage rows record their program.** A budget still adds up all programs.
8. **A database written by this build is refused by a daemon built before migration `0013`** (the design's "Compatibility"): copy the database first if going back matters.

## Global Constraints

- **A real run of `claude`, `agy` or `codex` spends the owner's money. No test, no task step, no implementer and no reviewer ever runs one, also not with `--version`**, nor a real `mise`, `node`, `npm` or `gh`. Stand-ins only (`crates/server/tests/bin/fake-claude`, `FakeHarness`, scripts a test writes into its own folder). Every test start of a daemon goes through the tree's helpers: `tools/test-support`'s `local_daemon` with `no_agy_or_codex` (which gives `--agy-bin` and `--codex-bin` to files that do not exist), and `crates/smithagentsd/tests/daemon_process.rs`' `Daemon::spawn` and `spawn_with_env`, which pass `--claude-bin <fake-claude>` only: agy and Codex are found nowhere there because the daemon inherits cargo's `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` (`spawn_in_env` is the helper that sets both guard switches itself). A test passes no second `--claude-bin`, and never gives `spawn_with_env` a `None` for a guard variable (a `None` removes an inherited variable). Under cargo `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` and `SMITHAGENTS_NO_MISE_INSTALL=1` are set by `.cargo/config.toml`: **nobody clears them and nobody drops a flag to "prove" a guard**. No `#[ignore]` test that would run a real program. No test runs this computer's `git --version` through the program status (the first half's rule: an in-process check is wrapped in `git::with_git_program(<a stand-in>)`, a daemon test passes `--git-bin <stand-in>`).
- **A hold never loses a person's work and never starts anything by itself.** A held program refuses a new turn with the design's sentence and keeps nothing; a turn that was running finishes as today; a queued intent stays Queued with no start error and nothing made; probing and the back-off are the design's, with their exact times; Try again is the person's. The hold never stops, closes or edits an agent.
- **Limits are each daemon's own.** A program hold, a plan reading and a plan hold belong to the daemon that read them; nothing is summed or shared across runtimes. With every limit off the limits code is not consulted at all (decision 21): the program hold works without a limits monitor connected, and a test holds that.
- **The daemon's log** never holds a secret's value, text from `secrets.toml`, a model's text that is not a known name, a prompt, an agent's environment, or a sentence the program printed. A hold's beginning is logged at `warn` with the program's name and the reason's word and its end at `info`; a refusal for a hold is logged by its class (`the program is held`), never with its sentence's time or the program's words. A new `Debug` shows names and words only.
- **A migration file is immutable once committed.** `crates/server/migrations/0013_program_holds.sql` (decision 127: `0011` and `0012` are main's) is written once, in Task 3, and never edited after that task's commit. A mistake found later is a new migration, with the coordinator's say.
- **Compatibility.** An older app reading the status ignores `hold`; a reading without `program` is Claude Code's; a reason this build does not know reads as `unrecognised` and never fails a read; an older daemon's database opened by this one gains its tables by the migration alone. `smithagents_core::PROTOCOL` is **not** raised by this plan (Decision 1; the pre-flight check of the app's and the client's readers was made against `b426656` and found none that would refuse the new members).
- **The wire's generated files.** `crates/core/build.rs` hashes `crates/core/wire-schema.json` into `WIRE_SCHEMA_HASH` (served by `/v1/health`, `crates/core/src/daemon.rs`), and `tools/contractgen` writes that file, `web/src/generated/wire.ts` and `crates/server/tests/fixtures/wire_golden.json` from the core types and the `.route(` lines of `crates/server/src/api/mod.rs`. A task that changes a core type on the wire or a route (Tasks 1 and 6) runs `cargo run -p contractgen -- generate`, then `cargo run -p contractgen -- check` (exit 0), and commits the three files; `crates/core/tests/wire_schema.rs` and `crates/server/tests/api.rs`' `health_reports_wire_schema_hash` then pass. The three files are never edited by hand: on a merge conflict in them, take either side and generate again. A new core type on the wire derives `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`, and its time fields take `schemars(schema_with = "crate::schema_helpers::date_time")` (`opt_date_time` for an `Option`), as `PlanWindow`'s do.
- **The lints** (the Cargo workspace's clippy lints; the gate fails on every lint except the cleanup's six — `unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity` — which main does not meet yet and which it prints as `clippy baseline warnings N`: this plan's code never raises N, decision 129): the code this plan adds outside tests has no `.unwrap()` or `.expect()` (a lock is taken with `.lock().unwrap_or_else(std::sync::PoisonError::into_inner)`), no `as` cast between integer types (`i64::from`, `u32::try_from` with a corrupt-row error), a `# Errors` section on every public function or trait method returning a `Result`, and no function over about 100 lines: where a step adds to a long function it adds a helper instead (the steps name them). A test function may unwrap; a helper function in a `tests/` file may not (it returns a `Result` and the test unwraps it, or uses `unwrap_or_else(|e| panic!(…))`); no test function over about 100 lines: a scenario is split into helpers that return `Result`. The code blocks below follow this.
- **The build starts from a `main` whose full check is clean** (decision 124's `fix/main-check`, decision 129). Main's own baseline warnings are not this plan's to fix; a task's report gives the gate's `clippy baseline warnings` count before and after the task (main: 2955 at `2fb1406`), and a count above the one before the task is fixed in that task. If the gate's clippy FAILS on code this plan did not add or lengthen, stop and report it as BLOCKED; never fix main's own findings in this plan's commits.
- **Sentences.** Every sentence a person reads is the design's ("Every sentence the daemon writes", the three `held` rows) or one Decision 16 writes. `PROGRAM` is `AgentProgram::name()`. The two vocabulary tests read the daemon's sentences and the guides: the daemon's and core's source never holds the word "workspace" (Cargo's is written "Cargo workspace"), the guides say "runtime".
- **Words.** SmithAgents. A **Workspace** is made in the app and never "runs on" a machine; where agents run is a **runtime**; a daemon is never a runtime. A program's hold is "on this runtime" in a sentence.
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names in anything committed; `/path/to/...` in docs; made-up values look made up.
- Agents that build this never install system software and never run a global `rustup update`. `unsafe_code` is forbidden.
- **Shared files.** Other builds touch `crates/server/src/api/mod.rs`, `crates/server/src/service/{mod,turn,error}.rs`, `crates/server/src/intents/{mod,execution,polish,lifecycle,error}.rs`, `crates/server/src/queue.rs`, `crates/server/src/store/{mod,limits}.rs`, `crates/server/src/lib.rs`, `crates/core/src/{lib,event,program,limits}.rs`, `crates/smithagentsd/src/main.rs`, `crates/client/src/api/programs.rs`, the three generated wire files, `docs/limits.md` and `docs/agent-programs.md`. Every edit here is an addition in place at a place a step names (a function or a route, never a line number); nothing is reordered, renamed or reformatted beyond what a step says. When `main` moves while this plan is built, it is merged into the branch between tasks.
- **Exact names:** `smithagents_core::program::{HoldReason, ProgramHold}`, `ProgramStatus::hold`; `PlanWindow::program`, `Hold::Plan { program, window, resets_at, until }`, `StartGate::programs`; `crate::program_hold::{HoldRecord, HoldState, RunEnd, RunWatch, Change, BACKOFF_FIRST_MINS, BACKOFF_MAX_MINS, FAILS_TO_HOLD, next_backoff, hold_sentence}`; `limits::rules::{plan_holds, believed_reset_at}`; `queue::apply_program_holds`; `ProgramService::{with_holds, set_hold, lift_hold, try_again, record_run, held_programs, admit, expire_due, waiting, set_waiting}`; `programs::{Use, Admit, ProbeClaim, NotAdmitted, HeldPrograms}`; `Store::{save_program_hold, program_holds, delete_program_hold}`; `smithagents_server::harness::{HarnessEvent::Refusal, Refusal}`, `HarnessError::Refused`; `ServiceError::ProgramHeld`, `IntentError::ProgramHeld`, `service::PROGRAM_HELD_CLASS` (`the program is held`); the route `POST /v1/programs/{program}/try-again`; the codes `program_held` (409) and `unknown_program` (400); `Client::try_again`; `AgentEnvSource::agent_env_for`; the table `program_holds` and the columns `run_usage.program`, `plan_windows.program`.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` (exit 75): run the same command again at once. Judge it by `cargo test exit 0` and the three other exits, never by pass counts. A failing test is a real failure until shown otherwise; three unclean runs in a row, stop and report BLOCKED.
- **Where the tests are on `main`.** The real daemon's tests are `crates/smithagentsd/tests/daemon_process.rs` (`cargo test -p smithagentsd --test daemon_process`); the server's are `crates/server/tests/*.rs`, with the log capture `crates/server/tests/common/logs.rs` (`mod common;`, `common::logs::logs()`, `Logs::text`, `lines_with`) and `crates/server/src/test_log.rs` for unit tests; the guides' vocabulary test is `crates/app/tests/vocabulary.rs` (`cargo test -p smithagents-app --test vocabulary`), the daemon's sentences' is `crates/server/tests/vocabulary.rs`. Several test filters go after `--` (`cargo test -p smithagents-server --lib -- a:: b::`).
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the co-author trailer your own session's instructions give. Never push, merge, amend, force, `git reset --hard` or `git stash` in any form.

## Decisions made while planning

1. **`PROTOCOL` is not raised** (it stays at the number the first half set, 9). Everything this plan changes on the wire is additive for a reader that does not know it: `hold` is a new member of a program's status (older clients ignore it; a newer client reading an older daemon reads `None`); `program` on a plan reading and on `Hold::Plan` has a default (Claude Code) both ways, and until plan 5 only Claude Code has readings, so an older app never reads a hold it would show wrongly; `try-again` is a route an older app never calls; `program_held` is a 409 an older app shows like any 409 refusal; the new reason words are read through a catch-all. `signed_out` was put on the wire by the first half for this plan, and no variant is added. If the coordinator rules a raise anyway it is the number on `main` plus one, set again after the rebase, in Task 1. **The pre-flight check (ruling 1), made against `b426656`:** the app reads `LimitsStatus` and `Hold` (neither has `deny_unknown_fields`; `Hold` is internally tagged, and a struct variant ignores a member it does not know), only the client reads `ProgramsStatus`, `HoldReason` has its catch-all, no event kind is added, and `deny_unknown_fields` is on no type this plan changes (only `action.rs` and `secrets.rs` in core, and the server's own store and theme): the number stays 9.
2. **The hold is in the program status, as the design says, in two parts.** `crate::program_hold` is pure (no clock, no store, no tasks: every function takes `now`), so its rules are tested with instants; `ProgramService` owns the state per program, the store, the clock, the timer and the events. The limits' `Hold` is not used for it (the design's reasons: decision 21, messages, never set by the owner).
3. **The reason is a type A2 extends: `HoldReason`, in `smithagents_core::program`**, with this plan's three (`limit`, `refused`, `failing`) and `unrecognised`, a catch-all for any word this build does not know (`#[serde(other)]`), on the wire and in the database. **None of A2's reasons exists in this plan except `refused`, which is shared** (A2's design lists `refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in`, `gone`): `account_on_hold`, `organization`, `signed_out`, `other_sign_in` and `gone` are a seam only until A2's plan adds a variant, its arm in `hold_sentence`, and its answer in `HoldReason::lifted_by_try_again` and `is_sign_in` (both are exhaustive matches with no wildcard, so adding a variant is a compile error until each is decided). The sign-in design's rule "Try again never lifts `signed_out`, `other_sign_in` or `gone`" is built as `lifted_by_try_again() == false` for them; here it is tested for `unrecognised`, which Try again never lifts either (it may be one of them, written by a newer daemon). The sentences of A2's reasons are A2's.
4. **A2's setting and lifting, exact signatures** (on `ProgramService`, each publishing `programs_updated` through the one compare-and-publish the first half built): `pub async fn set_hold(&self, program: AgentProgram, reason: HoldReason, until: Option<DateTime<Utc>>, under: Option<String>) -> Result<(), StoreError>` and `pub async fn lift_hold(&self, program: AgentProgram) -> Result<(), StoreError>`. `set_hold` replaces any hold of the program, writes the row (`under` stored, never put on the wire; `backoff_mins` the first back-off; not probing), and logs the beginning at `warn`; `lift_hold` deletes the row and logs the end at `info`; both are no-ops (no event) when they change nothing. `since` is now. The hold's sentence is taken from the reason (`hold_sentence`), and its `message` on a `signed_out` status is that sentence.
5. **`AgentEnvSource::agent_env(program)` is not built as that signature; Task 11 builds the seam.** The first half built `AgentService::agent_env(program)` (private to the crate), which skips another program's variables through the trait's `agent_env_except(skip)`; the source itself never learns the program. A2 adds an agent's own sign-in folder for its program, so the source must know it: Task 11 adds a provided method `agent_env_for(&self, program: AgentProgram, skip: …) -> Result<AgentEnv, String>` whose default is `agent_env_except(skip)`, and the agent service calls it for a message, an intent's start and a polish pass.
6. **The Claude Code refusal reading is built here**, not left for A2, because the program hold needs it (its `refused` row). It is an event without text, `HarnessEvent::Refusal(Refusal)`, with the category (`AuthenticationFailed`, `AccountOnHold`, `OrganizationNotAllowed`, `Unauthorized`) so A2 can map its reasons without touching the parser. The shape is the design's: an `assistant` line's top-level `error` member of `authentication_failed`, `account_on_hold` or `oauth_org_not_allowed`, and a `result` line's `api_error_status` of 401. No recording of it exists (a real run would spend money and would need a refused account): the tests use a hand-made fixture, `claude_stream_auth_failed.jsonl`, built from the design's words. `billing_error` and `rate_limit` are not refusals. If a real run later shows another spelling, the parser's one function changes and its tests with it. A polish pass's `--output-format json` result is read for `api_error_status` 401 only (`HarnessError::Refused`).
7. **How a run's end is read** (`RunEnd`, in this order): a sign-in refusal reading in the run is `Refused`; else a `rejected` plan reading is `Limit` (its reset time believed by C1's rule); else a run that completed, or that printed assistant text or used a tool before it failed, is `Answered`; else a failed run is `BeforeBegan`; a run the daemon stopped, a polish pass that timed out, a folder that is gone, a program that could not start (that is `missing`) are `NotCounted`. A reading outranks "it printed text": a run that used tools and then hit the usage limit holds the program. **A polish pass has no stream**, so it can show only a 401 (`Refused`), a completion (`Answered`) or nothing: every other failure of a polish pass (`Failed`, `InvalidOutput`, a refused option) is `NotCounted`, because its output cannot show whether the program began. Cost: a program whose turns work and whose polish passes only fail is not held by them; a program whose polish passes fail alone does not stop its turns.
8. **While a program is held and not probing, a run that was already running changes nothing but one thing:** a `Refused` ending converts the hold to `refused` (the person must clear it; a plain back-off would try again into a refused sign-in). A `Limit` or `BeforeBegan` ending during a hold is ignored, and an `Answered` one sets the count to 0 and lifts nothing (only a probe lifts). Cost if wrong: a hold lasts to its own end although a parallel run just answered.
9. **Probing.** When `until` passes the program is probing (the timer; or, after a restart, a held row whose `until` passed while the daemon was down loads probing). While probing, **any run of the program that ends with a counted ending decides**: `Answered` lifts the hold (the next hold starts at 15 minutes again); `Limit`, `Refused` or `BeforeBegan` holds again: with a believed reset until it (back-off unchanged), else for the next back-off (`next_backoff(last) = min(2 * last, 240)` minutes), or for `Refused` until a person clears it; `since` is kept (the program was not well in between). One `BeforeBegan` is enough while probing. A `NotCounted` ending decides nothing; it releases the probe's claim only when it is the probe's own run's (the agent the start made), never another run's (a message's or a polish pass's that ended without the program's fault), and a counted ending of any run decides the probe and releases its claim. The queue starts at most one intent while probing: the start claims the probe (`ProbeClaim`), bound to the agent it makes and kept until that agent's run ends; a start that fails before its first turn drops the claim. A person's message or a polish pass during probing is let through and is a probe too, without a claim.
10. **Try again**: the program's hold stays as a row with `probing: true` (`until` becomes now for a timed hold, stays `None` for `refused`), and the back-off is kept, so a failed probe doubles it. For a program that is not held it answers the same status and changes nothing. Try again does not lift a reason for which `lifted_by_try_again()` is false: it answers the same status.
11. **`signed_out` shows only while the hold stands, not while it probes**, and only where the state would otherwise be `ok` or `unknown_version`: a program that is `missing`, `too_old`, `turned_off` or `unsupported` keeps that state (it cannot run at all, which is worse and more useful to say). While it reads `signed_out`, its `message` is the hold's sentence. This narrows the design's "While the reason is a sign-in's, the program's `state` is `signed_out`"; the coordinator accepted it (rulings 3, S12), and the guide says it (Task 12).
12. **`RateLimitReading` does not gain a `program`**; `PlanWindow` and `Hold::Plan` do (the design's JSON). The recorder knows the program of the run it records for: `LimitsMonitor::record_plan(program, &reading)`, `record_turn(program, …)`, `record_polish(program, …)`. The program is the agent's (a turn) or the pass's (a polish pass).
13. **The plan hold per program is a set of held programs in `StartGate`** (`programs: HashSet<AgentProgram>`, beside `repos`): the server's `limits::rules::split` puts a `Hold::Plan` in `gate.programs` by its program, never in `gate.all`, and an intent whose program (its own, else the daemon's default program) is in the set waits and counts as waiting, as a held repository's intent does. **`Hold::on_every_intent` is not changed** (it stays true for `Plan`): the app reads it for its "Queue held:" line (`crates/app/src/limits_vm.rs`, the runtime's popover) and a queued intent's "Waiting:" line (`hold_for`), and changing it would change those texts before plan 6, against Decision 17. Until plan 6 the app shows a plan hold on every queued intent, as it does today; only Claude Code has readings until plan 5, so it is wrong only for a queued intent of another program while Claude Code's plan is refused. The status lists the `plan` holds first, in the order of `AgentProgram::ALL`, as before. `limits::rules::believed_reset` gains a public form on bare times, `believed_reset_at(resets_at, seen_at)`, which the program hold uses, so the two never disagree about a reset time.
14. **The timer.** One task (spawned by `ProgramService::start` beside its follower and startup check, a third member of `ProgramServiceHandle`, ended by `start`'s cancellation token) sleeps until the earliest `until` of a hold that is not probing and then calls `expire_due`, which turns each hold whose `until` has passed into a probing one, saves it, logs nothing at `warn`, publishes `programs_updated` (which wakes the scheduler) and re-arms. The service reads the time through `WallClock` (the limits' trait) so a test moves it; `expire_due` is public so a test with a standing clock calls it after advancing, and one test with a clock that follows tokio's paused time (`FollowingClock`, Task 5) proves the timer itself.
15. **The idle exit.** The scheduler's pass tells the program service how many queued intents a **timed** hold keeps waiting (`set_waiting`, as it tells the limits monitor); the daemon's idle count adds `ProgramService::waiting()`. A `refused` hold counts nothing (a person must act, and the daemon holds it again when it starts).
16. **One sentence is new:** a hold whose reason this build does not know reads `PROGRAM is held, so its agents wait.` (a daemon whose database a newer daemon wrote). Every other sentence is the design's.
17. **The app is untouched.** It reads neither the status, `hold`, nor `try-again` yet (plan 6). Where a struct literal of `PlanWindow` or `Hold::Plan` appears in the app's tests (`crates/app/tests/{limits_vm,model}.rs`) it gains `program: AgentProgram::ClaudeCode` in Task 1, and the app's own patterns `Hold::Plan { until, .. }` already ignore the rest. No file under `crates/app/src` changes.
18. **A start that meets a hold made after the decision to start** (the scheduler decided, then a run's end held the program) leaves the intent as a folder that turned busy does: Queued (a Complete one is queued as `send` queues it), no start error, nothing made, a `debug` line. A direct `IntentService::start` of an intent of a held program behaves the same.
19. **Left item 1 (a polish pass skips another program's `[agent_env]` names before resolving) is a test in Task 11**; the code is built (`AgentService::agent_env(program)` is the one path the pass takes); the test is the missing proof.
20. **Left item 2 (`GH_TOKEN` and the program's own sign-in variable through that path) is a test in Task 11** for each of the three paths (message, start, polish pass).
21. **Left item 3 (`read_model`'s `SEEN` table is process-global) is fixed in Task 11**: the table belongs to a value, `ModelNotes`, one per `Programs` harness, one per agent service and one per intent service, so one daemon's warning never silences another's in a test process. `read_model` takes it.
22. **Left item 4 (a `PUT` of the agent defaults that omits `programs` can answer with a stored model that is not a name) is fixed in Task 11**: the answer goes through the same clean-up `agent_defaults()` applies (the stored record keeps what it holds, as decision 119 says; only the answer reports it absent).
23. **`fake-claude` gains one control**: a file `fixture` in `FAKE_CLAUDE_CONTROL_DIR` replaces `FAKE_CLAUDE_FIXTURE` for the next run (re-read per run, as `exit` and `sleep` are), so a test can make a program fail and then work without a second stand-in (Task 7).
24. **Nothing here runs agy or Codex.** The hold machine is program-generic (a test records a run of `AgentProgram::Codex` straight into the service), but only Claude Code produces readings until plans 5 and 7; plan 5 maps agy's refusal to the same `Refusal` event and its plan run to `plan_windows` rows of its own program.

## Changed by the refresh against b426656

Twelve tasks before and after; their order and scope are kept. Each item: what, why, its cost if wrong.

1. **The migration is `0013_program_holds.sql`** (was `0011`): the header, Scope, "What changes" item 8, the Global Constraints, Task 3 (its file, `a_database_from_before_0013_…` with `version < 13`, its commit) and Task 12's guide. *Why:* decision 127; `0011` and `0012` are main's. *Cost if wrong:* a number that collides fails every store open; none otherwise.
2. **Decision 13 is changed: `Hold::on_every_intent` stays as it is** (true for `Plan`); the server's `split` routes a `Hold::Plan` into `gate.programs` by its program instead. Task 1 loses its interim `split` arm and its test `a_plan_hold_is_not_on_every_intent` (now `a_plan_hold_stays_on_every_intent_for_the_app`); Task 4 gives `split` whole. *Why:* the app reads `on_every_intent` for its "Queue held:" line (`crates/app/src/limits_vm.rs`, the runtime's popover) and a queued intent's "Waiting:" line (`hold_for`); changing it would change those texts before plan 6, against Decision 17 (this was already so at `7c81503`). *Cost if wrong:* until plan 6 the popover says "Queue held: the plan's limit is reached…" while another program's intents still start; plan 6 changes `on_every_intent` when it changes those texts.
3. **The wire's generated files are made again in Tasks 1 and 6** (`cargo run -p contractgen -- generate`, then `-- check`; `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`), and the new core types derive `schemars::JsonSchema` with `schema_with` on their times; `collect_schemas` needs no entry (nested types come in through `ProgramStatus` and `LimitsStatus`). A Global Constraints line says so. *Why:* main hashes `wire-schema.json` into `WIRE_SCHEMA_HASH` and its tests pin it, and the route list is part of the schema. *Cost if wrong:* Tasks 1 and 6 fail `wire_schema.rs` and `health_reports_wire_schema_hash` until regenerated.
4. **Ruling 1's pre-flight check is done and written into Decision 1 and the Compatibility constraint:** no app or client reader with `deny_unknown_fields` or an exhaustive enum reads a new member, so `PROTOCOL` stays 9. *Why:* ruling 1. *Cost if wrong:* an older app that cannot read a status; the check found none.
5. **Every path follows main's layout:** `crates/server/src/{api,service,intents,store}/…` files, `crates/smithagentsd/src/main.rs`, `crates/client/src/api/programs.rs`, `crates/smithagentsd/tests/daemon_process.rs` (`-p smithagentsd`), `crates/app/tests/vocabulary.rs` (the guides' test); the hold's store functions go in a new `crates/server/src/store/program_holds.rs`. The Shared files constraint lists them. *Why:* the cleanup split those files. *Cost if wrong:* none.
6. **The lints** get a Global Constraints line, and the code blocks follow them: `# Errors` on every new public `Result` function and trait method (the store's three, `with_holds`, `set_hold`, `lift_hold`, `try_again`, `agent_env_for`, `Client::try_again`), no `unwrap`/`expect`/`as`, and named helpers where a step adds to a long function (`refusal_of`, `record_run_end`, `record_pass_end`, `pass_admitted`, `admit_start`; `run_ended` split per state). *Why:* rules.md. *Cost if wrong:* the gate's clippy fails the task until fixed in place.
7. **A new constraint: the build starts from a `main` whose full check is clean**, and a clippy finding in code this plan did not add is reported BLOCKED, never fixed here. *Why:* decision 124 mends main first; mixing main's repairs into this plan's commits hides them. *Cost if wrong:* a task stalls on main's findings (see the reply's note to the coordinator).
8. **Task 5 is fitted to main's `ProgramService`:** the timer is a third member of `ProgramServiceHandle`, ended by `start`'s cancellation token; `with_holds` is called right after `new`, before `start` and any clone; in `smithagentsd`, a clone is kept for the idle closure because `program_service` moves into `AppState`. The draft's `a_daemon_with_no_holds_publishes_nothing_more_at_its_start` does not exist on main and becomes a new test; no test has a whole `ProgramStatus` literal to give `hold: None`. *Why:* main's shapes. *Cost if wrong:* none.
9. **Task 5: a probe's claim carries a number**, so a probe's turn that ends before its start calls `commit` cannot leave the program claimed for ever; new test `a_probe_whose_run_ended_before_its_commit_is_not_left_claimed`. *Why:* on main the agent's turn is spawned inside `send_message_with`, before `launch_agent` returns, so its end can reach `record_run` first. *Cost if wrong:* a probing program answers `ProbeBusy` to every start until the daemon restarts.
10. **Task 8 follows main's turn code:** `run_turn` owns the `RunWatch` (the draft put it in `TurnRecorder`, which `drive_turn` builds and drops), `drive_turn` and `wait_for_exit` take `&mut RunWatch`, and `start_turn`/`run_turn` take the agent's program; `RunWatch::streaming()` is added so a harness error before the stream reads `NotCounted`, and a result without an error counts as begun. *Why:* on main a failure before the stream and a failed stream both end as `TurnEnd::Dead`. *Cost if wrong:* a program that could not start would count as failing and be held.
11. **Task 8 records the end before the agent is released** (before `persist_state` and `release_with`), not in a task spawned after; new test `the_hold_is_recorded_before_the_agent_is_released`. *Why:* the release publishes `agent_updated`, which wakes the scheduler; recorded later, the queue could start one more intent into a program that just became held (the design's five-intent scenario, Task 10). *Cost if wrong:* the release waits for one small store write.
12. **Task 7 also changes `crates/server/src/harness/claude.rs`:** `run_structured` returns `Refused` early as it returns `Failed`, with a test of a 401 and a failed exit. *Why:* on main only `Failed` returns early; a 401 with a non-zero exit would be read again from stderr and lose the refusal. *Cost if wrong:* a refused polish pass would count nothing.
13. **Task 6: the try-again route reads no body**, as `POST /v1/programs/check` reads none on main (the draft said the check reads `{}`); the handler is `try_again_program` in `api/intents.rs`, through `detached` and `From<StoreError>`; the 503 list test gains the route. *Why:* main's check. *Cost if wrong:* none.
14. **Task 4 drops its `service.rs` edit** (Task 3 already gives the turn's plan reading its program) and calls the rules' `holds` where the draft said `evaluate` (main has none); its queue test uses `fx_with_programs()`; `startable`'s gate call leaves out the held programs' intents. *Why:* main's shapes. *Cost if wrong:* none.
15. **Task 9 changes nothing in `api/` but its error test** (`api/tests.rs`, corrected by rulings 3, W2; main's `From` conversions go through `status_and_code`), keeps a set of programs warned for a held refusal (`held_warned`, rulings 3, S8; the refresh had one flag for all), and puts `PROGRAM_HELD_CLASS` in `service/error.rs` with a `pub(crate) use`. *Why:* main's shapes. *Cost if wrong:* none.
16. **Task 10:** the scheduler's `report_waiting` takes both counts; `launch_agent`'s runnable check and the admission move into `admit_start`; `start_reserved`'s `FolderBusy` arm takes `ProgramHeld` too; both `next_startable` calls in `startable` get the filtered list. *Why:* main's scheduler, and `launch_agent`'s length. *Cost if wrong:* none.
17. **Task 11 names main's call sites and tests:** the four `read_model` calls and their three owners; the environment tests go beside `another_program_s_unresolved_variable_does_not_refuse_this_agent`, `a_variable_the_caller_skips_is_never_resolved_and_never_refuses` and `a_pass_under_another_program_names_that_program_in_its_failures`; `agent_env_for` has its default body. *Why:* main's layout. *Cost if wrong:* none.
18. **Test commands:** several filters go after `--`; the daemon's tests run with `-p smithagentsd`, the guides' with `-p smithagents-app --test vocabulary`. *Why:* cargo takes one filter before `--`, and the files moved. *Cost if wrong:* none.
19. **Task 12's restart test** uses `daemon_process.rs`' `spawn_with_env`, `FAKE_CLAUDE` and `Client::new(&info)`; the rate-limit fixture's reset (November 2026) is never believed, so the hold is 15 minutes; "Going back" gains `0013` beside the `0010` it names. *Why:* main's helpers and guide. *Cost if wrong:* none.
20. **Files shared with `feat/several-runtimes`** (the app only): `docs/limits.md` (Tasks 4 and 12; that branch rewrites the "With several runtimes" paragraph and the popover's paragraph). It touches neither `crates/app/tests/limits_vm.rs` nor `model.rs`. *Cost if wrong:* a prose conflict at the rebase, resolved by keeping both.
21. **Files shared with the other drafted plans:** only D5 plan 1 (`2026-12-03-monitors-and-alerts.md`) is unbuilt in `drafts/` (`2026-12-01-several-runtimes-in-a-workspace.md` is built on `feat/several-runtimes`, item 20). Shared: `crates/core/src/event.rs` (tests), `crates/server/src/lib.rs` (a `pub mod` each), `crates/server/src/store/mod.rs` (a `mod` and a migration test each), `crates/server/src/api/mod.rs` (a route each), `crates/smithagentsd/src/main.rs` (`run()` and the idle closure, both), `crates/server/tests/api.rs`, `crates/server/tests/store_scaling.rs`, `crates/server/tests/route_tokens.rs` and `vocabulary.rs` (run by both), and the three generated wire files (D5 also raises `PROTOCOL` to 10): whichever merges second takes either side of a generated file and generates again. This plan's `0013` merges before D5's `0014` (decision 127's order). Not a draft, but in flight: `fix/main-check` (decision 124) edits `docs/agent-programs.md`, which Task 12 edits. *Cost if wrong:* mechanical rebase conflicts.

## Changed by the pre-flight (rulings 3)

`drafts/e1p4-preflight.md`, ruled by `e1p4-rulings-3.md`; one line each.

- **W1** A committed probe claim is freed only by its own agent's ending or by any counted ending: `record_run(program, end, agent: Option<AgentId>)` (a turn `Some(id)`, a polish pass `None`), `ProbeClaim::bind` before the first message (Task 10); Decision 9, Task 5 (signature, slot, tests), Task 8 (every exit records, new test `a_probes_own_uncounted_end_frees_its_claim`), Task 10 (new test `a_message_stopped_during_a_probe_does_not_free_a_second_start`), Review Focus 4.
- **W2** Task 9's Files gain `crates/server/src/api/tests.rs` (the `variant()` arm, `VARIANTS: [&str; 19]`, the case `S::CONFLICT`, `program_held`); refresh item 15 corrected.
- **W3** Global Constraints: a helper in a `tests/` file never unwraps, no test function over about 100 lines, and each task's report gives the baseline count before and after (main: 2955 at `2fb1406`); Task 5's helpers and Task 6's `Setup` (`unwrap_or_else(|e| panic!(…))`) say so.
- **W4** Task 10's late-hold test is `multi_thread` with two workers; the hook, armed once by an `AtomicBool`, sets the hold through `block_in_place` and `Handle::current().block_on(set_hold(…))`.
- **W5** Task 5's timer test opens its store, then pauses and freezes the clock (its own copy of `feedback_plugin.rs`' `freeze`) and moves time only by `advance`; `FollowingClock` is in Task 5's Produces; Task 10's test uses a standing `FixedClock` and `expire_due()`, renamed `the_end_of_a_timed_hold_starts_the_waiting_intent_with_no_call_to_it`; Decision 14 and Review Focus 5 follow.
- **W6** `apply_program_holds(queued, default, held, ready)`: a probing program keeps its oldest ready intent; `startable` passes dependencies and held folders, and the held disks before the gate's call; pure test `a_probe_skips_an_intent_that_waits_for_its_dependency`; the old pure tests pass `|_| true`; Review Focus 4.
- **S1** Task 2: `pub mod program_hold;` goes before `pub mod programs;`.
- **S2** Task 3: the three changed `LimitsMonitor` functions gain `# Errors`.
- **S3** Task 5: `program_status` calls a new helper `with_hold(&mut ProgramStatus, Option<&HoldState>)`.
- **S4** Task 6: the empty segment leaves `an_unknown_program_is_400_unknown_program`; new test `an_empty_program_segment_is_the_routers_404`.
- **S5** Task 7: `PassFailure::logged` gets the arm `Harness(Refused(_))` → the fixed class `the program refused its sign-in` (`logged` has no program in scope), test `a_refused_pass_is_logged_by_class`.
- **S6** Task 9: `PassFailure::Held` is logged as `PROGRAM_HELD_CLASS`, test `a_held_pass_is_logged_by_class`.
- **S7** Task 10: `ProbeBusy` maps to `IntentError::ProgramHeld(PROGRAM_HELD_CLASS.to_owned())`.
- **S8** Task 9: `held_warned: Mutex<HashSet<AgentProgram>>` gives one `warn` per program, cleared when a message of it is admitted; a held refusal is logged by `log_held_refusal`, not `log_refusal`; the integration log test stays on one program (another is refused by `runnable` first), and a unit test in `service/tests.rs` calls `log_held_refusal` for two.
- **S9** Task 11: the test that read the source for `static SEEN` is dropped.
- **S10** Task 11: left item 4's test goes in `crates/server/tests/intents.rs` with the literal `"agent_defaults"`.
- **S11** Global Constraints line 32 rewritten (`spawn`/`spawn_with_env` pass `--claude-bin` only; the guards are inherited); Task 12's test passes no second `--claude-bin` and no `None` for a guard variable.
- **S12** Decision 11's narrowing stands, accepted by rulings 3; Task 12's guide says it.
- **S13** Task 8: `drive_turn` keeps its structure; it is 143 lines on main and already in the baseline; no split.
- **S14** Task 5: every change of a hold goes through one async write lock held across the state change and the store write (`set_hold`/`lift_hold`/`try_again` write before they apply); the `std::sync::Mutex` stays for reads.
- **S15** Task 12 adds row `R1` (a Claude Code run on a refused account, the owner's to allow) to the design's "Real runs needed"; the design joins Task 12's Files.

## Review Focus

1. **A restart.** The hold, its reason, `until`, back-off and probing come back; a hold whose `until` passed while the daemon was down loads probing, not held; a `refused` hold stays until a person clears it; the count of runs that failed before they began starts at 0. (Task 5: `a_hold_comes_back_after_a_restart_with_its_back_off`, `a_hold_whose_end_passed_while_the_daemon_was_down_loads_probing`; Task 12: the real daemon's restart.)
2. **A run that did its work then failed, and a run nobody should count.** Text or a tool before a failure answers (count to 0, no hold); a stop, a timeout, a missing folder and a program that would not start count nothing and never reset the count either; a reading outranks both. (Task 8: `a_run_that_printed_text_and_then_failed_holds_nothing_and_resets_the_count`, `a_run_that_used_a_tool_and_hit_the_limit_holds_the_program`, `runs_that_end_without_the_programs_fault_count_nothing`.)
3. **A hold must not lose or start anything.** A running turn finishes; a refused message is not kept and the agent keeps its state; a queued intent has no start error and nothing is made; the other programs start; New agent still works; a hold with every limit off, with no limits monitor at all. (Tasks 9 and 10: `a_running_turn_finishes_when_its_program_becomes_held`, `a_message_to_an_agent_of_a_held_program_is_refused_and_not_kept`, `a_held_program_keeps_its_queued_intents_queued_and_the_others_start`, `a_hold_needs_no_limits_monitor`.)
4. **Probing lets exactly one intent through, and a failed start does not leave it claimed.** Two scheduler passes at once, a start that fails before its turn, a start that meets a hold made a moment before, another run of the program that ends without counting while the probe runs (it must not free a second start), a probe whose oldest intent waits for its dependency. (Task 10: `after_the_back_off_one_intent_starts_and_the_probe_decides`, `a_failed_start_releases_the_probe`, `a_start_that_meets_a_late_hold_leaves_the_intent_queued_with_no_error`, `a_message_stopped_during_a_probe_does_not_free_a_second_start`, `a_probe_skips_an_intent_that_waits_for_its_dependency`.)
5. **A daemon that exits while an intent waits on a timed hold.** Idle exit must not count a `refused` hold, must count a timed one, and the hold's end must wake the scheduler without anyone touching the intent. (Task 10: `a_timed_hold_keeps_the_daemon_from_exiting_idle_and_a_refused_one_does_not`, `the_end_of_a_timed_hold_starts_the_waiting_intent_with_no_call_to_it`.)

Two further inputs are pinned where they arise: a reading from a newer daemon (an unknown reason word) never fails a read (Task 1, Task 3); and nothing a program printed reaches the log through a hold (Task 5, Task 9).

---

### Task 1: The hold on the wire, and the program on a plan reading

**Files:**
- Modify: `crates/core/src/program.rs` (`HoldReason`, `ProgramHold`, `ProgramStatus::hold`; its test constant `EXAMPLE`)
- Modify: `crates/core/src/limits.rs` (`PlanWindow::program`, `Hold::Plan::program`; its test constants `STATUS_EXAMPLE` and `HOLD_EXAMPLES`). `Hold::on_every_intent` is **not** changed (Decision 13).
- Modify: `crates/core/src/event.rs` (its test's `PlanWindow` literal and its `LIMITS_JSON`)
- Modify, mechanically: every struct literal of `PlanWindow` and every `Hold::Plan { … }` literal that names every field (the compiler lists them; on `b426656`: `crates/server/src/limits/{monitor,rules,tests}.rs` (`monitor.rs`' one in `record_plan` is the code's own), `crates/server/src/store/limits.rs` (`plan_window_from_row` and its tests), `crates/server/src/service/tests.rs`, `crates/server/tests/queue.rs`, `crates/smithagentsd/tests/daemon_process.rs`, `crates/app/tests/{limits_vm,model}.rs`)
- Regenerate (never by hand): `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`
- Test: `crates/core/src/program.rs`, `crates/core/src/limits.rs`; `crates/core/tests/wire_schema.rs` (unchanged; it pins the generated files)

**Interfaces:**
- Consumes: `smithagents_core::agent::AgentProgram` (default Claude Code), `ProgramStatus` as the first half built it.
- Produces:
  ```rust
  // smithagents_core::program
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(rename_all = "snake_case")]
  pub enum HoldReason {
      Limit,
      Refused,
      Failing,
      /// A word this build does not know (a newer daemon's reason).
      #[serde(other)]
      Unrecognised,
  }
  impl HoldReason {
      /// Whether Try again ends a hold of this reason. Exhaustive: no wildcard.
      pub fn lifted_by_try_again(self) -> bool;   // Limit, Refused, Failing: true; Unrecognised: false
      /// Whether the reason is about a sign-in (the status reads `signed_out`).
      pub fn is_sign_in(self) -> bool;            // Refused: true; the rest false
      pub fn word(self) -> &'static str;          // "limit", "refused", "failing", "unrecognised"
  }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct ProgramHold {
      pub reason: HoldReason,
      #[cfg_attr(feature = "schema", schemars(schema_with = "crate::schema_helpers::date_time"))]
      pub since: DateTime<Utc>,
      /// `None`: a person must clear it.
      #[cfg_attr(feature = "schema", schemars(schema_with = "crate::schema_helpers::opt_date_time"))]
      pub until: Option<DateTime<Utc>>,
      pub probing: bool,
  }
  // ProgramStatus gains, last:  #[serde(default)] pub hold: Option<ProgramHold>,
  // smithagents_core::limits
  // PlanWindow gains: #[serde(default)] pub program: AgentProgram,   (first member)
  // Hold::Plan gains: #[serde(default)] program: AgentProgram,        (first member)
  // Hold::on_every_intent: unchanged (a plan hold stays true; the server routes it by program, Task 4)
  ```
- A later task relies on: `HoldReason`'s four members and the two exhaustive methods; `ProgramHold` as the wire form; `Hold::Plan.program`.

- [ ] **Step 1: Write the failing tests** in `crates/core/src/program.rs` and `crates/core/src/limits.rs`:
  - `the_designs_hold_example_reads_and_writes_back_equal`: the design's Codex block (`"hold": {"reason": "failing", "since": "2026-11-29T14:10:00Z", "until": "2026-11-29T14:25:00Z", "probing": false}`) reads into `ProgramStatus`, writes back equal to the JSON value, and `hold: null` is written for a program that is not held.
  - `the_existing_example_now_has_hold_null`: the first half's `EXAMPLE` constant gains `"hold": null` on each program (edit the constant: the wire test compares the value written with it exactly); `a_programs_status_without_hold_reads_as_not_held` removes the member from one program and asserts `hold == None`.
  - `a_reason_this_build_does_not_know_reads_as_unrecognised`: `{"reason":"signed_out","since":"2026-11-29T14:10:00Z","until":null,"probing":false}` reads with `reason == HoldReason::Unrecognised`; `HoldReason::Unrecognised.word() == "unrecognised"`.
  - `a_reasons_words_are_the_designs`: `limit`, `refused`, `failing` serialize to those words and back.
  - `only_this_plans_reasons_are_lifted_by_try_again`: `Limit`, `Refused`, `Failing` true; `Unrecognised` false. `only_a_refusal_is_about_a_sign_in`: `Refused` true, the other three false.
  - In `limits.rs`: `a_reading_without_a_program_is_claude_codes` (`PlanWindow` and `Hold::Plan` JSON without `program` read as `AgentProgram::ClaudeCode`; with `"program": "agy"` read as agy and write back with it); `a_plan_hold_stays_on_every_intent_for_the_app` (`Hold::Plan { program: AgentProgram::Codex, … }.on_every_intent() == true`: Decision 13 pins it, so a change is a decision and not a slip). The test constants `STATUS_EXAMPLE` and `HOLD_EXAMPLES[0]` (each written back and compared exactly) gain `"program": "claude_code"` in their plan entries, as does `event.rs`' `LIMITS_JSON`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-core --lib -- program:: limits::`
Expected: FAIL (the types and members are missing).

- [ ] **Step 3: Implement** the types as given. `Hold::on_every_intent` is not touched, so until Task 4 the server's `split` keeps putting a plan hold in `StartGate::all` exactly as on `main`. Every literal the compiler lists gets `program: AgentProgram::ClaudeCode`; `LimitsMonitor::record_plan` (the `PlanWindow` it builds in `crates/server/src/limits/monitor.rs`) and the store's `plan_window_from_row` (`crates/server/src/store/limits.rs`) fill `AgentProgram::ClaudeCode` (Tasks 3 and 4 give them the real program). No test builds a whole `ProgramStatus` literal on `b426656`; one the compiler finds gains `hold: None`.

- [ ] **Step 4: Regenerate the wire's files.** `tools/contractgen/src/lib.rs` is not changed: its `collect_schemas` lists `ProgramStatus` and `LimitsStatus`, and a type nested in one (as `ProgramState`, `PlanWindow` and `Hold` are) comes in through it. `cargo run -p contractgen -- generate`, then `cargo run -p contractgen -- check` (exit 0). `crates/core/wire-schema.json` gains `HoldReason`, `ProgramHold`, `ProgramStatus.hold` and the `program` of `PlanWindow` and `Hold`'s `plan` variant; `web/src/generated/wire.ts` and `crates/server/tests/fixtures/wire_golden.json` follow (the golden file holds the new hash). `WIRE_SCHEMA_HASH` changes with them; `PROTOCOL` does not (Decision 1).

- [ ] **Step 5: Run the tests**

Run: `cargo test -p smithagents-core && cargo test -p smithagents-server --test api -- health_reports_wire_schema_hash && cargo test --workspace --no-run`
Expected: PASS (`wire_schema.rs`' two tests among them) and everything compiles (the app's tests included).

- [ ] **Step 6: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/core crates/server crates/smithagentsd crates/app web/src/generated
git commit -m "feat(core): a program's hold on the wire, and the program of a plan reading"
```

---

### Task 2: The hold's rules

**Files:**
- Create: `crates/server/src/program_hold.rs` (and `pub mod program_hold;` in `crates/server/src/lib.rs`, before `pub mod programs;`: rustfmt sorts the run of `mod` items, and `program_hold` sorts first)
- Modify: `crates/server/src/limits/rules.rs` (`believed_reset_at`, and the private `believed_reset(&PlanWindow)` calling it)
- Test: `crates/server/src/program_hold.rs` (unit tests, explicit instants), `crates/server/src/limits/rules.rs`

**Interfaces:**
- Consumes: `HoldReason` (Task 1), `PLAN_RESET_MAX`, `AgentProgram`.
- Produces:
  ```rust
  pub const BACKOFF_FIRST_MINS: u32 = 15;
  pub const BACKOFF_MAX_MINS: u32 = 240;
  pub const FAILS_TO_HOLD: u8 = 2;
  /// 15, 30, 60, 120, 240, 240, …: twice the last, at most four hours.
  pub fn next_backoff(last_mins: u32) -> u32;

  /// How a run of a program ended, as the hold reads it (Decision 7).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum RunEnd {
      Answered,
      /// Failed with a `rejected` plan reading; `resets_at` as the program wrote it.
      Limit { resets_at: Option<DateTime<Utc>> },
      Refused,
      BeforeBegan,
      NotCounted,
  }

  /// What the store keeps of one program's hold.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct HoldRecord {
      pub reason: HoldReason,
      pub since: DateTime<Utc>,
      pub until: Option<DateTime<Utc>>,
      pub backoff_mins: u32,
      pub probing: bool,
      pub under: Option<String>,
  }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Change { Nothing, Held, Lifted }

  /// One program's hold and its count of runs that failed before they began.
  #[derive(Debug, Clone, PartialEq, Eq, Default)]
  pub struct HoldState { /* hold: Option<HoldRecord>, fails: u8 */ }
  impl HoldState {
      /// From the stored row: a timed hold whose `until` is not after `now` loads probing.
      pub fn load(record: Option<HoldRecord>, now: DateTime<Utc>) -> HoldState;
      pub fn hold(&self) -> Option<&HoldRecord>;
      pub fn fails(&self) -> u8;
      pub fn run_ended(&mut self, end: RunEnd, now: DateTime<Utc>) -> Change;
      /// Turns a timed hold whose `until` is not after `now` into a probing one.
      pub fn expire(&mut self, now: DateTime<Utc>) -> bool;
      /// Ends the hold at once and the program probes; false (nothing changed) when there is no
      /// hold or its reason is not lifted by Try again.
      pub fn try_again(&mut self, now: DateTime<Utc>) -> bool;
      /// From outside (the sign-in service): replaces any hold; first back-off, not probing.
      pub fn set(&mut self, reason: HoldReason, until: Option<DateTime<Utc>>, under: Option<String>, now: DateTime<Utc>) -> bool;
      pub fn lift(&mut self) -> bool;
      /// The earliest `until` of a hold that is not probing.
      pub fn next_wake(&self) -> Option<DateTime<Utc>>;
  }

  /// The sentence of a hold, `PROGRAM`'s: the one place it is written.
  pub fn hold_sentence(program: AgentProgram, reason: HoldReason) -> String;
  ```
  and in `limits::rules`: `pub fn believed_reset_at(resets_at: Option<DateTime<Utc>>, seen_at: DateTime<Utc>) -> Option<DateTime<Utc>>` (after the reading and at most `PLAN_RESET_MAX` after it).
- A later task relies on: every name above; `run_ended`'s `now` is the run's end and the `seen_at` of a `Limit`.

- [ ] **Step 1: Write the failing tests** in `program_hold.rs` (`now` is `2026-12-03T10:00:00Z`; helper `m(n)` is `TimeDelta::minutes(n)`):
  - `two_runs_in_a_row_that_fail_before_they_began_hold_for_15_minutes`: one `BeforeBegan` → `Change::Nothing`, `fails() == 1`; the second → `Change::Held`, reason `Failing`, `until == now + m(15)`, `backoff_mins == 15`, `probing == false`.
  - `a_run_that_answered_sets_the_count_back_to_0`: `BeforeBegan`, `Answered`, `BeforeBegan` → no hold.
  - `an_ending_that_counts_nothing_leaves_the_count_as_it_is`: `BeforeBegan`, `NotCounted`, `BeforeBegan` → held.
  - `one_refused_reading_holds_until_a_person_clears_it`: `Refused` → `Held`, reason `Refused`, `until == None`, no timer (`next_wake() == None`).
  - `a_limit_reading_with_a_believed_reset_holds_until_it`: `Limit { resets_at: Some(now + 3h) }` → `until == now + 3h`, `backoff_mins == 15`. `a_reset_that_is_not_believed_holds_for_the_back_off`: `Some(now - 1min)`, `Some(now + 9 days)` and `None` each give `until == now + m(15)`.
  - `when_the_hold_ends_the_program_is_probing`: `expire(now + m(14))` is false and `probing == false`; `expire(now + m(15))` is true and `probing == true`; a second `expire` is false.
  - `a_probe_that_answers_lifts_the_hold_and_the_next_one_starts_at_15`: hold, expire, `Answered` → `Change::Lifted`, `hold() == None`; two `BeforeBegan` → `backoff_mins == 15`.
  - `a_failed_probe_holds_again_with_twice_the_back_off`: through five failed probes `until - ended` is 30, 60, 120, 240, 240 minutes; one `BeforeBegan` is enough while probing; `since` is kept.
  - `a_probe_that_fails_with_a_reading_holds_again`: probing + `Refused` → reason `Refused`, `until None`; probing + `Limit { Some(reset) }` → `until == reset`, `backoff_mins` unchanged.
  - `while_held_only_a_refusal_changes_the_hold` (Decision 8): held `Failing`, then `Limit`, `BeforeBegan`, `Answered`, `NotCounted` change nothing (`Change::Nothing`; `Answered` sets `fails` to 0); `Refused` → `Held`, reason `Refused`.
  - `try_again_ends_the_hold_at_once_and_the_program_probes`: a timed hold → `try_again` true, `probing`, `until == Some(now)`; a `Refused` hold → probing, `until == None`; the back-off is kept. `try_again_leaves_a_reason_it_does_not_lift`: after `set(HoldReason::Unrecognised, …)` it is false and the record is unchanged; with no hold it is false.
  - `a_hold_loaded_after_its_end_is_probing`: `load(Some(record with until = now - m(1)), now)` → `probing`; a `Refused` row stays as stored; `fails() == 0`.
  - `set_replaces_the_hold_and_lift_removes_it`: `set(Refused, None, Some("digest".into()), now)` → `under == Some("digest")`; `set` with the same values again is false; `lift` true then false.
  - `the_back_off_is_15_doubling_to_4_hours`: `next_backoff` over `[15, 30, 60, 120, 240, 480]` is `[30, 60, 120, 240, 240, 240]`.
  - `the_hold_sentences_are_the_designs`: exact strings for `AgentProgram::Codex`:
    - `Limit`: `Codex's usage limit is reached, so its agents wait. Settings, Agent defaults, says when Codex is tried again, and has Try again.`
    - `Refused`: `Codex refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults.`
    - `Failing`: `Codex's last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when Codex is tried again, and has Try again.`
    - `Unrecognised`: `Codex is held, so its agents wait.` (Decision 16)
  In `rules.rs`: `a_reset_is_believed_only_after_the_reading_and_within_eight_days` for `believed_reset_at`, and the existing `believed_reset` tests still pass.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --lib -- program_hold::`
Expected: FAIL (module missing).

- [ ] **Step 3: Implement** the module. `run_ended` is the whole rule table of the design: no hold → `Answered` sets `fails` 0; `Limit` holds (`until` the believed reset, else `now + BACKOFF_FIRST`), `Refused` holds until cleared, `BeforeBegan` counts and holds at `FAILS_TO_HOLD`, `NotCounted` nothing; probing → Decision 9; held and not probing → Decision 8. A new hold's `since` is `now`, `backoff_mins` `BACKOFF_FIRST_MINS`, `under` `None`; a re-hold from a probe keeps `since`, `under` and doubles `backoff_mins` unless the new `until` is a believed reset or `Refused`. `fails` is 0 after any hold and after a lift. No clock, no store, no logging in this file. For the lints: `next_backoff` is `last_mins.saturating_mul(2).min(BACKOFF_MAX_MINS)`, a duration is `TimeDelta::minutes(i64::from(mins))` (no `as`), `fails` counts with `saturating_add`, and `run_ended` dispatches to one private function per state (not held, probing, held) so none nears 100 lines.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --lib -- program_hold:: limits::rules`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server/src
git commit -m "feat(server): the rules of a program's hold, with instants"
```

---

### Task 3: Migration 0013 and the store

**Files:**
- Create: `crates/server/migrations/0013_program_holds.sql`
- Create: `crates/server/src/store/program_holds.rs` (the three hold functions, an `impl Store` block with its own unit tests), and `mod program_holds;` in `crates/server/src/store/mod.rs` after `mod plugins;` (the list is alphabetical)
- Modify: `crates/server/src/store/limits.rs` (`RunUsageRow::program`; `insert_run_usage`, `run_usage_rows` and its row reader carry it; `save_plan_window` keys on `(program, window)`; `plan_window_from_row` reads `program`)
- Modify: `crates/server/src/limits/monitor.rs` (`record_turn`, `record_polish`, `record_plan` take the program), `crates/server/src/service/mod.rs` (`TurnRecorder` gains `program`, and its `usage()` and `plan()` pass it), `crates/server/src/service/turn.rs` (`drive_turn` builds the recorder with `program: agent.program`), `crates/server/src/intents/polish.rs` (`record_polish(id, program, usage)`, called at its two places with `pass_program`); every `RunUsageRow { … }` literal the compiler lists (`crates/server/src/limits/tests.rs`, `crates/server/src/service/tests.rs`, `crates/server/src/store/limits.rs`' tests, `crates/server/tests/{queue,store_scaling}.rs`) and every `record_plan(` call in a test (`crates/server/tests/{intents,queue}.rs`)
- Test: `crates/server/src/store/program_holds.rs`, `crates/server/src/store/limits.rs`, and the migration test in `crates/server/src/store/mod.rs`' `tests`

**Interfaces:**
- Consumes: `HoldRecord`, `HoldReason` (Tasks 1 and 2), `PlanWindow::program` (Task 1).
- Produces:
  ```rust
  // RunUsageRow gains:  pub program: AgentProgram,
  impl Store {
      /// Keeps `record` as `program`'s hold, replacing any.
      ///
      /// # Errors
      ///
      /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
      pub async fn save_program_hold(&self, program: AgentProgram, record: &HoldRecord) -> Result<(), StoreError>;
      /// Every stored hold, with its program.
      ///
      /// # Errors
      ///
      /// Returns [`StoreError::Sqlx`], or [`StoreError::Corrupt`] for a row whose program,
      /// time or back-off cannot be read (an unknown reason word is not one: it reads `Unrecognised`).
      pub async fn program_holds(&self) -> Result<Vec<(AgentProgram, HoldRecord)>, StoreError>;
      /// Removes `program`'s hold; no row is no error.
      ///
      /// # Errors
      ///
      /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
      pub async fn delete_program_hold(&self, program: AgentProgram) -> Result<(), StoreError>;
      // save_plan_window(&PlanWindow) now keys on (program, window); plan_windows() unchanged in shape
  }
  impl LimitsMonitor {
      // Each gains a `# Errors` section (main has none on these three; changed code meets the
      // lints): "Returns the store's error when the row cannot be written."
      pub async fn record_turn(&self, program: AgentProgram, agent_id: AgentId, intent_id: Option<IntentId>, usage: &TurnUsage) -> Result<(), StoreError>;
      pub async fn record_polish(&self, program: AgentProgram, intent_id: IntentId, usage: &TurnUsage) -> Result<(), StoreError>;
      pub async fn record_plan(&self, program: AgentProgram, reading: &RateLimitReading) -> Result<(), StoreError>;
  }
  ```
  Writes go through `self.state.writer()`, reads through `self.state.reader()`, as `store/limits.rs` does.
- The migration, written once:
  ```sql
  -- The program of a run's usage: every run recorded before this is Claude Code's.
  ALTER TABLE run_usage ADD COLUMN program TEXT NOT NULL DEFAULT 'claude_code';

  -- A plan window is one program's: the key is (program, window).
  CREATE TABLE plan_windows_by_program (
      program TEXT NOT NULL,
      window TEXT NOT NULL,
      status TEXT NOT NULL,
      utilization REAL,
      resets_at TEXT,
      seen_at TEXT NOT NULL,
      PRIMARY KEY (program, window)
  );
  INSERT INTO plan_windows_by_program (program, window, status, utilization, resets_at, seen_at)
      SELECT 'claude_code', window, status, utilization, resets_at, seen_at
      FROM plan_windows ORDER BY seen_at, rowid;
  DROP TABLE plan_windows;
  ALTER TABLE plan_windows_by_program RENAME TO plan_windows;

  -- A program that keeps refusing. No row: not held.
  CREATE TABLE program_holds (
      program TEXT PRIMARY KEY NOT NULL,
      reason TEXT NOT NULL,
      since TEXT NOT NULL,
      until TEXT,
      backoff_mins INTEGER NOT NULL,
      probing INTEGER NOT NULL DEFAULT 0,
      under TEXT
  );
  ```

- [ ] **Step 1: Write the failing tests** (the migration test in `crates/server/src/store/mod.rs`' `tests`, with the pattern of `agents_and_intents_made_before_0010_are_claude_code_s_and_the_default_program_s` there: open a file database with the migrations below this one's version applied (`.filter(|x| x.version < 13)`), write old-format rows with plain SQL, then open it with the full set; the others in `store/program_holds.rs` and `store/limits.rs`, with the helpers `super::super::tests::{t, usage}` that `store/limits.rs`' tests use):
  - `a_database_from_before_0013_moves_its_plan_readings_to_claude_code_and_keeps_its_usage`: three `plan_windows` rows with the same `seen_at` for two windows and one later, two `run_usage` rows; after opening, `plan_windows()` returns the same three in the same order, each `program == ClaudeCode`; `run_usage_rows()` each `program == ClaudeCode` and unchanged otherwise; `program_holds()` is empty. (The filter held: before the migration `plan_windows` has no `program` column.)
  - `a_plan_window_is_kept_per_program`: the same window name saved for `ClaudeCode` and `Agy` is two rows; saving the first again replaces only it.
  - `a_run_usage_row_records_its_program`: `insert_run_usage` with `program: Agy` reads back `Agy`; `usage_between` still adds up every program's rows.
  - `a_hold_row_round_trips_is_replaced_by_program_and_deleted`: save a `HoldRecord` for `Codex`, read it back equal (including `until: None`, `under: Some(..)`, `probing: true`); save again for `Codex` replaces; a second program is its own row; `delete_program_hold` removes one and a second delete is not an error.
  - `a_stored_reason_this_build_does_not_know_reads_as_unrecognised`: `INSERT INTO program_holds … 'signed_out' …` by plain SQL reads back `HoldReason::Unrecognised`, and a row with a program word this build does not know is `StoreError`'s corrupt-row error (never a panic).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --lib -- store::tests::a_database_from_before_0013 store::program_holds::`
Expected: FAIL.

- [ ] **Step 3: Implement** the migration (exactly the SQL above; `run_usage`'s covering index `run_usage_ended_at_usage` from `0011_scaling_indexes.sql` is untouched by the `ALTER TABLE`, and `plan_windows` has no index to lose), the store functions (times through `ts`/`parse_ts`/`opt_ts`, the program and the reason through `enum_to_str`/`enum_from_str` (an unknown program word is `corrupt`; the reason's catch-all reads an unknown word as `Unrecognised`), `probing` as 0/1, `backoff_mins` written with `i64::from` and read with `u32::try_from`, a failure being `corrupt`), and the program threaded through the three monitor records and their callers. A turn's `TurnRecorder` and a polish pass's `record_polish` pass the program of the run (the agent's `program`; the pass's program from `pass_program`). The program of a usage row goes into the row `record_turn`/`record_polish` build in `monitor.rs`; `record_plan` sets it on the `PlanWindow` it builds.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --lib -- store:: limits:: service:: && cargo test -p smithagents-server --test queue --test intents --test store_scaling`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits. **After this commit `0013_program_holds.sql` is never edited.**

```bash
git add crates/server
git commit -m "feat(server): program holds and per-program plan readings in the store (0013)"
```

---

### Task 4: The plan, per program

**Files:**
- Modify: `crates/server/src/limits/rules.rs` (`plan_hold` becomes `plan_holds`, called by `holds` when `hold_on_plan_limit` is on; `shown_plan` sorts by program then window; `split` puts a `Hold::Plan` in `StartGate::programs` by its program)
- Modify: `crates/server/src/limits/mod.rs` (`StartGate::programs`)
- Modify: `crates/server/src/intents/execution.rs` (`IntentService::startable`: an intent whose program the gate names waits and counts as waiting)
- Modify: `docs/limits.md` ("The plan's windows", "What holds and what never waits", the `plan` row, the JSON examples)
- Test: `crates/server/src/limits/rules.rs`, `crates/server/src/limits/tests.rs`, `crates/server/tests/queue.rs`

(The turn's plan reading already goes to `record_plan` with the agent's program since Task 3: no `service` file changes here.)

**Interfaces:**
- Consumes: `Hold::Plan.program` (Task 1), `record_plan(program, …)` and the keyed windows (Task 3), `believed_reset`.
- Produces:
  ```rust
  /// One `Hold::Plan` per program whose newest reading (of that program's windows) is `rejected`
  /// and not ended, in the order of `AgentProgram::ALL`. Replaces `plan_hold`.
  pub fn plan_holds(plan: &[PlanWindow], now: DateTime<Utc>) -> Vec<Hold>;
  // StartGate gains:  pub programs: HashSet<AgentProgram>,   // programs a plan hold keeps waiting

  // `split`, whole: a plan hold is its program's, whatever `on_every_intent` says for the app.
  pub fn split(holds: &[Hold]) -> StartGate {
      let mut gate = StartGate::default();
      for hold in holds {
          match hold {
              Hold::Plan { program, .. } => {
                  gate.programs.insert(*program);
              }
              Hold::Disk { repo_id: Some(repo_id), .. } => {
                  gate.repos.insert(*repo_id);
              }
              _ if hold.on_every_intent() => gate.all.push(hold.clone()),
              _ => {}
          }
      }
      gate
  }
  ```
- A later task relies on: the gate naming programs; `shown_plan`'s order.

- [ ] **Step 1: Write the failing tests:**
  - In `rules.rs`: `each_program_has_its_own_plan_hold` (a `rejected` Claude Code reading and an `allowed` Codex one: one hold, `program == ClaudeCode`; both `rejected`: two holds in `ALL`'s order; the newest reading of a program decides only for that program); `a_plan_hold_names_a_window_the_status_shows` (the existing property, per program); `a_plan_hold_keeps_its_reset_rule` (believed reset, else `PLAN_RETRY_AFTER`, per program); `the_gate_names_the_held_programs` (`split` of a plan hold gives `gate.programs == {ClaudeCode}`, `gate.all` empty, and a CPU hold still lands in `gate.all`); `shown_plan_is_sorted_by_program_then_window`.
  - In `queue.rs` (the file's `fx_with_programs()`, which connects a program status over a stand-in `claude`, and its monitor patterns: `limits.record_plan(...)` now takes the program, and `refusing_plan()`): `a_rejected_claude_code_reading_holds_a_claude_code_intent_and_not_a_codex_one` (the plan hold On, a Claude Code reading `rejected`; a queued intent with `program: None` under the default Claude Code waits; one with `program: Some(Codex)` is not held by it and is refused by the first half's `program_unavailable` start instead, which proves it was tried: assert its `last_start_error` is the unusable sentence, and the Claude Code one has none and no agent); `the_default_program_decides_for_an_intent_that_names_none` (the daemon's default program set to Codex: a Claude Code reading holds nothing); `the_plan_hold_ends_at_its_reset_and_the_intent_starts` (existing behaviour, per program); `budgets_add_up_every_program` (two usage rows of different programs count toward one day's budget).
  - The existing tests that expect a plan hold in `gate.all` (`rules.rs`' test that asserts `gate.all == expected[..7]`) or a `Hold::Plan` without `program` are rewritten, not deleted, and each still asserts what it asserted.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --lib -- limits::rules && cargo test -p smithagents-server --test queue -- plan`
Expected: FAIL.

- [ ] **Step 3: Implement.** `plan_holds` groups readings by program, takes each program's newest (the later in `plan` of equal `seen_at`) and applies the rule `plan_hold` applied (the private `believed_reset`, `PLAN_RETRY_AFTER`). `rules::holds` calls it only when `hold_on_plan_limit` is on, as before. `split` is the block above. In `IntentService::startable` (`crates/server/src/intents/execution.rs`), the destructuring of `self.agent_defaults()` also takes `program: default_program`; with the gate in hand, the queued list given to the gate's `queue::next_startable` call leaves out every intent whose program (`intent.program.unwrap_or(default_program)`) is in `gate.programs` (a held program's intents take no slot); the `free` list is computed as before, so they count as waiting. With every limit off the early return comes first and nothing here is consulted. `docs/limits.md` says: readings are per program and listed with their program; a hold names its program and holds only that program's queued intents; budgets and the machine's limits add up or hold every program; only Claude Code reports windows until agy's plan run is built; the JSON examples gain `"program"`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --lib -- limits:: && cargo test -p smithagents-server --test queue --test intents && cargo test -p smithagents-app --test vocabulary`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server docs/limits.md
git commit -m "feat(server): the plan's readings and its hold, per program"
```

---

### Task 5: The hold in the program status

**Files:**
- Modify: `crates/server/src/programs.rs` (`ProgramService::{with_holds, set_hold, lift_hold, try_again, record_run, held_programs, admit, expire_due, waiting, set_waiting}`; the timer, a third member of `ProgramServiceHandle` beside `follower` and `startup_check`; the private `program_status(program)` fills `hold` and `signed_out`)
- Modify: `crates/smithagentsd/src/main.rs` (in `run()`: `let program_service = ProgramService::new(plugins.clone()).with_holds(store.clone(), Arc::new(SystemClock)).await?;` in place of the plain `new`, before `start`; a clone kept before it moves into `AppState` (`let held_programs = program_service.clone();`), and the idle closure adds `+ held_programs.waiting()`)
- Create: `crates/server/tests/program_holds.rs`
- Test: `crates/server/tests/program_holds.rs`, `crates/server/tests/programs.rs`

**Interfaces:**
- Consumes: `HoldState`, `HoldRecord`, `RunEnd`, `Change`, `hold_sentence` (Task 2), the store's hold functions (Task 3), `WallClock`/`SystemClock` (`crate::limits`), the first half's `ProgramService` (`Clone`; `start(&self, bus: EventBus, cancel: CancellationToken) -> ProgramServiceHandle`), its private `publish_if_changed`, `current_status`, `program_status`, `derive`.
- Produces:
  ```rust
  impl ProgramService {
      /// Keeps holds in `store` and reads time from `clock`; loads the stored rows (a timed hold
      /// whose end has passed loads probing). Without it holds live in memory only. Called
      /// right after `new`, before `start` and before any clone.
      ///
      /// # Errors
      ///
      /// Returns the store's error when the stored holds cannot be read.
      pub async fn with_holds(self, store: Store, clock: Arc<dyn WallClock>) -> Result<ProgramService, StoreError>;
      /// # Errors
      ///
      /// Returns the store's error when the row cannot be written; the hold is not changed then.
      pub async fn set_hold(&self, program: AgentProgram, reason: HoldReason, until: Option<DateTime<Utc>>, under: Option<String>) -> Result<(), StoreError>;
      /// # Errors
      ///
      /// Returns the store's error when the row cannot be removed; the hold stands then.
      pub async fn lift_hold(&self, program: AgentProgram) -> Result<(), StoreError>;
      /// The status after ending `program`'s hold and starting its probe; the same status when it
      /// is not held or its reason is not lifted by Try again.
      ///
      /// # Errors
      ///
      /// Returns the store's error when the probing row cannot be written; the hold stands then.
      pub async fn try_again(&self, program: AgentProgram) -> Result<ProgramsStatus, StoreError>;
      /// How a run of `program` ended; `end` is read by `HoldState::run_ended` at the clock's now.
      /// `agent` is the run's agent (`None` for a polish pass): a `NotCounted` ending releases a
      /// committed probe claim only when the claim is bound to that agent.
      pub async fn record_run(&self, program: AgentProgram, end: RunEnd, agent: Option<AgentId>);
      pub fn held_programs(&self) -> HeldPrograms;
      pub fn admit(&self, program: AgentProgram, use_: Use) -> Result<Admit, NotAdmitted>;
      /// Turns every hold whose end has passed into a probing one (the timer calls it).
      pub async fn expire_due(&self);
      /// Queued intents a timed hold keeps waiting, as the scheduler last reported.
      pub fn waiting(&self) -> usize;
      pub fn set_waiting(&self, intents: usize);
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Use { Message, Polish, Start }
  #[derive(Debug)]
  pub enum Admit { Free, Probe(ProbeClaim) }
  #[derive(Debug, PartialEq, Eq)]
  pub enum NotAdmitted {
      /// Held (not probing): the hold's sentence.
      Held { reason: HoldReason, sentence: String },
      /// Probing, and a probe's start is in flight already (`Use::Start` only).
      ProbeBusy,
  }
  /// What the queue may start now. `blocked`: held, or probing with a start claimed; `probing`:
  /// probing with none claimed (one intent may start); `timed`: those of `blocked` held until a time.
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct HeldPrograms { pub blocked: HashSet<AgentProgram>, pub probing: HashSet<AgentProgram>, pub timed: HashSet<AgentProgram> }
  /// A probe's claim: dropped, it is released; `bind` ties it to the agent the start made;
  /// `commit` keeps it until that agent's run ends (or any run's counted ending decides the probe).
  #[derive(Debug)]
  pub struct ProbeClaim { /* … */ }
  impl ProbeClaim { pub fn bind(&mut self, agent: AgentId); pub fn commit(self); }

  // In crates/server/tests/program_holds.rs (a test helper, not the crate's): the clock of the
  // timer's test. `now()` is `base` plus the paused tokio clock's time since `start`
  // (`TimeDelta::from_std(..)` answered with `unwrap_or_else(|e| panic!(…))`, never `unwrap`);
  // `local_date` and `start_of` are `calendar`'s.
  struct FollowingClock { base: DateTime<Utc>, start: tokio::time::Instant, calendar: FixedClock }
  impl WallClock for FollowingClock { /* now, local_date, start_of */ }
  ```
  `admit`: not held → `Free`; held (not probing) → `Held` for every `Use`; probing: `Message` and `Polish` → `Free`, `Start` → `Probe(claim)` or `ProbeBusy`. The program's claim slot holds `(number, Option<AgentId>, committed)`. A committed claim is cleared by `record_run` only for its own run (a `NotCounted` ending whose `agent` is the bound one) or for any counted ending of the program (which decides the probe, Decision 9); another run's `NotCounted` ending leaves it. A non-committed `ProbeClaim` clears the slot when it drops. Each claim carries a number of its own (a counter in the service): `bind`, `commit` and the drop act only while the program's slot still holds that number, so a probe's turn that ends (and clears the slot) before its start has called `commit` does not leave the program claimed for ever.
- A later task relies on: every name above but `FollowingClock`. `ProgramStatus::hold` is `Some` exactly while the row exists; `state` is `SignedOut` per Decision 11.

- [ ] **Step 1: Write the failing tests** in `program_holds.rs` (a `FixedClock` from `smithagents_server::limits` (`FixedClock::new(now, offset)`, `set`, `advance`), an in-memory (`Store::open_in_memory`) or file `Store`, the pattern of `crates/server/tests/programs.rs` for a service over scripts a test writes into its own folder, with `git::with_git_program(<a stand-in>)` around any check; every program checked only through `ProgramService::status`, which runs nothing; `mod common;` for the log capture; the file's fixture, store and service builders are helpers, not tests, so they return `Result` or use `unwrap_or_else(|e| panic!(…))`, never `unwrap`):
  - `a_failed_run_with_a_limit_reading_is_held_and_shown_in_the_status`: `record_run(ClaudeCode, Limit { resets_at: Some(now + 3h) }, None)` → the status's Claude Code `hold == Some(ProgramHold { reason: Limit, since: now, until: Some(now + 3h), probing: false })`, the other two programs `hold == None`; one `programs_updated` was published; a second identical `record_run` publishes nothing.
  - `a_refused_hold_reads_signed_out_and_try_again_probes`: `record_run(ClaudeCode, Refused, None)` → state `SignedOut`, `message == Some(hold_sentence(ClaudeCode, Refused))`, `hold.until == None`; `try_again` → state back to `Ok`, `hold.probing == true`, an event published; a second `try_again` returns the same status and publishes nothing; an `Answered` run then lifts it (`hold == None`, row deleted from the store).
  - `a_programs_other_state_wins_over_signed_out` (Decision 11): a refused hold on a program whose command is missing reads `missing`.
  - `a_hold_comes_back_after_a_restart_with_its_back_off`: a file store; two failed probes put the back-off at 30; drop the service and open a new one over the same store: `hold` equal, and the next failed probe is held for 60 minutes; the count of `BeforeBegan` runs is 0 after the restart (one `BeforeBegan` does not hold).
  - `a_hold_whose_end_passed_while_the_daemon_was_down_loads_probing`: write the row with `until` in the past, advance the clock, open: `probing == true`, no event needed; a `Refused` row loads unchanged.
  - `set_hold_and_lift_hold_publish_and_replace`: `set_hold(Codex, Refused, None, Some("d".into()))` → status shows it and the store row has `under == Some("d")`, the wire shows no `under`; `set_hold(Codex, Failing, Some(t), None)` replaces it; `lift_hold` deletes the row; each of the three published once; the same call twice publishes once.
  - `try_again_refuses_to_lift_a_reason_it_does_not_lift`: `set_hold(Codex, HoldReason::Unrecognised, None, None)`, `try_again(Codex)` → the hold is unchanged and `probing == false`.
  - `a_hold_of_one_program_leaves_the_others_alone`: Codex held, `admit(ClaudeCode, Use::Message)` is `Free`; `held_programs().blocked == {Codex}`.
  - `admit_follows_the_holds_rules`: held: `Message`, `Polish`, `Start` each `Err(Held { sentence == hold_sentence(..) })`; after the end (`expire_due`): `Message` and `Polish` `Free`, `Start` `Probe` once and the second `Start` `Err(ProbeBusy)`; dropping the claim releases it; a claim bound to agent A and committed stays through another run's `NotCounted` ending (`record_run(program, NotCounted, None)` and `record_run(program, NotCounted, Some(B))`) and is cleared by its own agent's (`record_run(program, NotCounted, Some(A))`); a counted ending of any run (`Answered` with `None`) clears it too and decides the probe; `held_programs()` shows `probing` while no claim and `blocked` while one is held.
  - `a_probe_whose_run_ended_before_its_commit_is_not_left_claimed`: `Start` → `Probe(claim)`; `claim.bind(A)`; `record_run(program, NotCounted, Some(A))`; then `claim.commit()`: the next `Start` is `Probe` again, not `ProbeBusy`.
  - `expire_due_publishes_once_and_the_timer_does_it_by_itself` (`#[tokio::test]`, not `start_paused`: as `crates/server/tests/feedback_plugin.rs`' `paused_store` does, it opens its store first (`Store::open_in_memory`), then `tokio::time::pause()`, then holds `freeze()`'s value, so tokio never moves the clock by itself while SQLite's thread works; `freeze` and `Frozen` are private to that file, so this file writes its own copy; the clock is `FollowingClock`, and time moves only by `tokio::time::advance`): a 15-minute hold becomes probing after `advance(15 min)` with nobody calling `expire_due`; exactly one `programs_updated`; with no hold the timer sleeps and publishes nothing.
  - `a_hold_needs_no_limits_monitor`: the service of this file never has a monitor; holds, `try_again` and `admit` all work (decision 21).
  - `a_holds_beginning_and_end_are_logged_without_a_programs_words` (the tree's log capture): `set_hold` logs one `warn` naming `Codex` and `refused`; `lift_hold` one `info`; the capture holds none of a made-up marker the test put in `under`.
  - In `programs.rs`, new: `a_service_with_no_holds_publishes_nothing_more_at_its_start` (a service `with_holds` over an empty store, started on a bus the test subscribed first, publishes at its start exactly what a service without holds publishes, and nothing more). No test on `b426656` compares a whole `ProgramStatus` literal; one the compiler finds gains `hold: None`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --test program_holds`
Expected: FAIL (compile errors: the methods are missing).

- [ ] **Step 3: Implement.** The service keeps `HashMap<AgentProgram, HoldState>` behind one `std::sync::Mutex` in an `Arc` (taken with `lock().unwrap_or_else(PoisonError::into_inner)`, never held across an `.await`; it serves the reads: `admit`, `held_programs`, the status). Every change of a hold goes through one `tokio::sync::Mutex<()>`, the write lock, taken before the state change and held across the store write, so two changes of one program (two runs ending, a run's end and the timer) never write their rows in the other order. Under it: `set_hold`, `lift_hold` and `try_again` compute the change on a copy of the program's `HoldState`, write (or delete) the row, and only then put the copy in the map, so a failed write is returned and changes nothing; `record_run` and `expire_due` put the change in the map first (the queue must hold at once) and log a failed write at `warn` (`record_run` never fails a run). The store and clock (`SystemClock` and no store by default, set in `new`, which `with_holds` replaces), the probe claims and `waiting` (an `AtomicUsize`). `record_run` reads the clock once, calls `HoldState::run_ended`, persists on `Held`/`Lifted`, logs the beginning at `warn` (`tracing::warn!(program = program.name(), reason = reason.word(), "a program is held")`) and the end at `info` (`"a program is no longer held"`), and calls `publish_if_changed`. The private `program_status(program)` (93 lines of code on main) calls one new private helper, `with_hold(status: &mut ProgramStatus, hold: Option<&HoldState>)`, which fills `hold` (`ProgramHold` from the record) and applies Decisions 11 and 4 (the sentence as `message`), so `program_status` stays under 100 lines. The timer is a third task spawned by `start` beside `follower` and `startup_check` and kept in `ProgramServiceHandle` (its `shutdown()` awaits it, its `Drop` aborts it, as for the other two); it sleeps to `next_wake` (re-armed when a hold changes, by a `tokio::sync::Notify`), calls `expire_due`, and ends when `start`'s `cancel` token fires. Each new public method gets its own short function; the timer's loop is its own function.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --test program_holds --test programs && cargo test -p smithagentsd --test daemon_process`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server crates/smithagentsd
git commit -m "feat(server): the program hold in the program status, kept in the store"
```

---

### Task 6: Try again over the API and in the client

**Files:**
- Modify: `crates/server/src/api/mod.rs` (the route right after `.route("/v1/programs/check", post(check_programs))`; the handler comes in through the file's `use intents::*;`)
- Modify: `crates/server/src/api/intents.rs` (the handler `try_again_program` after `check_programs`)
- Modify: `crates/client/src/api/programs.rs` (`Client::try_again`, after `check_programs`)
- Regenerate (never by hand): `crates/core/wire-schema.json` (its route list is read from `api/mod.rs`' `.route(` lines), `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`
- Test: `crates/server/tests/api.rs`, `crates/server/tests/route_tokens.rs` (unchanged: it reads the routes from the source), `crates/client/tests/e2e.rs`

**Interfaces:**
- Consumes: `ProgramService::try_again` (Task 5), `AgentProgram::from_adapter`, the first half's `program_status(&AppState) -> Result<ProgramService, ApiError>` (503 `programs_unavailable`), `detached(&s.tasks, …)`, `ApiPath<String>`, `ApiError::new`.
- Produces:
  ```rust
  // POST /v1/programs/{program}/try-again. It reads no body, as `POST /v1/programs/check` reads
  // none (the client sends `{}`, as it does for the check):
  //   200 the ProgramsStatus; 400 unknown_program; 401 without the token; 503 programs_unavailable
  // 400 unknown_program message, exactly: `The program is claude_code, agy or codex.`
  pub(super) async fn try_again_program(
      State(s): State<AppState>,
      ApiPath(word): ApiPath<String>,
  ) -> Result<Json<ProgramsStatus>, ApiError> {
      let program = AgentProgram::from_adapter(&word).ok_or_else(|| {
          ApiError::new(StatusCode::BAD_REQUEST, "unknown_program", "The program is claude_code, agy or codex.")
      })?;
      let programs = program_status(&s)?;
      // `detached` takes any error that converts into `ApiError`; a `StoreError` is the usual 500.
      detached(&s.tasks, async move { programs.try_again(program).await })
          .await
          .map(Json)
  }

  impl Client {
      /// Ends `program`'s hold on the daemon and starts its probe, then answers the status.
      ///
      /// # Errors
      ///
      /// Returns [`ClientError`] when the daemon cannot be reached or refuses: `unknown_program`
      /// for a program it does not know. A hold Try again does not lift is no error: the status
      /// comes back with it unchanged.
      pub async fn try_again(&self, program: AgentProgram) -> Result<ProgramsStatus, ClientError>;
  }
  ```
  (`api/error.rs` has `impl From<StoreError> for ApiError`.) The client method POSTs `json!({})` to `/v1/programs/{adapter}/try-again` through `fetch_mutation`, as `check_programs` does.

- [ ] **Step 1: Write the failing tests:**
  - `api.rs`: `try_again_ends_a_hold_and_answers_the_status` (the file's `Setup { programs: true, .. }`, whose `ProgramService::new(manager)` gains `.with_holds(<the setup's store>, <its FixedClock>).await.unwrap_or_else(|e| panic!("the program holds could not be read: {e}"))`: the setup is a helper, not a test, so never `.unwrap()`; hold Claude Code through `set_hold`; the answer's Claude Code `hold.probing == true`); `try_again_on_a_program_that_is_not_held_answers_the_same_status` (the answer equals `GET /v1/programs`); `try_again_leaves_a_reason_it_does_not_lift` (`Unrecognised`: the answer shows it unchanged and not probing); `an_unknown_program_is_400_unknown_program` for `claude-code` (the plugin's id), `Claude_Code` and `copilot`, each with the exact message and nothing changed; `an_empty_program_segment_is_the_routers_404` (`POST /v1/programs//try-again` with the token: the router gives no empty segment to `{program}`, so it falls to the router's fallback, 404 `not_found`, and nothing changes); `try_again_needs_the_token` (401, no body of the status); `try_again_answers_503_when_no_program_status_is_connected` (beside the file's list of the programs routes that answer 503, which gains `(Method::POST, "/v1/programs/claude_code/try-again", Some(json!({})))`).
  - `e2e.rs` (the file's real daemon with its stand-in flags, as `the_programs_status_is_read_and_checked` starts it: `FakeClaude::daemon_options`, a stand-in git, `no_agy_or_codex`): `try_again_through_the_client` (a daemon whose Claude Code stand-in fails its run with the rate-limit fixture twice is Task 8's; here the daemon's state is made by the client alone: `try_again(ClaudeCode)` on a daemon with no hold returns the status with `hold == None`, and `try_again` of each of the three words answers 200).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --test api -- try_again unknown_program program_segment && cargo test -p smithagents-client --test e2e -- try_again`
Expected: FAIL.

- [ ] **Step 3: Implement** the handler and the client method above. The path segment is parsed with `AgentProgram::from_adapter`; an unknown word never repeats what the client sent. The handler is detached like `check_programs`. The route is `.route("/v1/programs/{program}/try-again", post(try_again_program))`, right after the check's.

- [ ] **Step 4: Regenerate the wire's files.** `cargo run -p contractgen -- generate`, then `cargo run -p contractgen -- check` (exit 0): `wire-schema.json` gains the route, and the hash and the golden file follow it.

- [ ] **Step 5: Run the tests**

Run: `cargo test -p smithagents-server --test api --test route_tokens && cargo test -p smithagents-core --test wire_schema && cargo test -p smithagents-client`
Expected: PASS (`route_tokens` reads the new route from the source and checks its need of the token).

- [ ] **Step 6: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server crates/client crates/core/wire-schema.json web/src/generated
git commit -m "feat(server): Try again for a held program, over the API and in the client"
```

---

### Task 7: What a Claude Code run says about its sign-in

**Files:**
- Modify: `crates/server/src/harness/mod.rs` (`HarnessEvent::Refusal`, `Refusal`, `HarnessError::Refused`)
- Modify: `crates/server/src/harness/claude_parser.rs` (the two readings, in one new private function `refusal_of(&serde_json::Value) -> Option<Refusal>` that the `assistant` and `result` arms of `parse_events` call: `parse_events` is about 85 lines and stays under 100), `crates/server/src/harness/structured.rs` (`parse_cli_result`: an error result with `api_error_status` 401 is `Refused`), `crates/server/src/harness/claude.rs` (`run_structured`'s early return `if let Err(HarnessError::Failed(_)) = &result` also returns `Refused`, else a 401 with a non-zero exit would be read again from stderr and lose the refusal), `crates/server/src/secrets/mask.rs` (`masked_events` passes the event `beside` the text, as `Usage` and `RateLimit`), and every exhaustive `match` the compiler lists: `crates/server/src/service/turn.rs` (`drive_turn`'s `match event` gains `HarnessEvent::Refusal(_) => {}`; Task 8 reads it), `crates/server/src/intents/polish.rs` (`PassFailure::user_message`: `PassFailure::Harness(HarnessError::Refused(_))` reads as a failed pass, `polish pass N failed in PROGRAM; retry`; and `PassFailure::logged` gains, before its `PassFailure::Harness(_) | …` catch-all, the arm `PassFailure::Harness(HarnessError::Refused(_)) => Cow::Borrowed("the program refused its sign-in")`: by class, never the program's words; `logged` takes no program, and `polish_job`'s log line already names the intent and the pass)
- Modify: `crates/server/tests/bin/fake-claude` (the `fixture` control, Decision 23)
- Create: `crates/server/tests/fixtures/claude_stream_auth_failed.jsonl`
- Test: `crates/server/src/harness/claude_parser.rs`, `crates/server/src/harness/structured.rs`, `crates/server/src/secrets/mask.rs`, `crates/server/src/intents/tests.rs`, `crates/server/tests/claude_harness.rs`

(`HarnessEvent` and `HarnessError` are the server's own, not on the wire: nothing here touches the generated wire files.)

**Interfaces:**
- Consumes: the parser's `parse_events`, `parse_cli_result`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Refusal { AuthenticationFailed, AccountOnHold, OrganizationNotAllowed, Unauthorized }
  // HarnessEvent gains:  Refusal(Refusal)   (no text; Debug shows the category)
  // HarnessError gains:  #[error("harness run failed: {0}")] Refused(String)
  ```
  The fixture, hand-made (made-up ids; no recording exists: Decision 6):
  ```
  {"type":"system","subtype":"init","cwd":"/tmp/scratch","session_id":"3a9c5e17-6b2d-4f80-9d41-8e7a0c2b5f16","tools":[],"model":"claude-sonnet-5-5"}
  {"type":"assistant","error":"authentication_failed","message":{"content":[{"type":"text","text":"Invalid API key"}]},"session_id":"3a9c5e17-6b2d-4f80-9d41-8e7a0c2b5f16"}
  {"type":"result","subtype":"success","is_error":true,"api_error_status":401,"result":"Invalid API key","session_id":"3a9c5e17-6b2d-4f80-9d41-8e7a0c2b5f16","total_cost_usd":0,"usage":{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}
  ```

- [ ] **Step 1: Write the failing tests:**
  - Parser: `an_assistant_error_of_a_sign_in_category_is_a_refusal` (each of `authentication_failed`, `account_on_hold`, `oauth_org_not_allowed` yields `[HarnessEvent::Refusal(..)]` with its category and no `ToolUse`); `billing_error_and_rate_limit_are_not_refusals` (and an `error` of any other word, and a non-string `error`, yield nothing); `a_result_with_api_error_status_401_is_a_refusal_before_its_completion` (`[Refusal(Unauthorized), TurnCompleted{is_error: true, ..}]`, with the usage event first when the line has usage: `[Usage, Refusal, TurnCompleted]`); `an_api_error_status_that_is_not_401_is_no_refusal` (429, 500, null, `"401"` as a string); `an_assistant_line_without_error_is_as_before` (the existing tool-use and text tests are untouched); `the_auth_failed_fixture_parses_to_a_refusal_and_a_failed_completion`.
  - `structured.rs`: `an_error_result_with_401_is_refused` (`Err(HarnessError::Refused(msg))` with the result text; the text is the program's own, kept as `Failed` keeps it); `an_error_result_with_another_status_is_failed`.
  - `claude_harness.rs`: `a_polish_pass_refused_with_401_and_a_failed_exit_is_refused` (`fake-claude` with no `FAKE_CLAUDE_STRUCTURED_FILE`, so it prints `FAKE_CLAUDE_FIXTURE`: a file the test writes in its own folder holding one `--output-format json` error result with `"is_error":true,"api_error_status":401`, and `FAKE_CLAUDE_EXIT=1`; the file's `setup` and `sreq` helpers: `run_structured` answers `Err(HarnessError::Refused(_))`).
  - `mask.rs`: `a_refusal_passes_through_masking_unchanged`.
  - `intents/tests.rs`: `a_refused_pass_is_logged_by_class` (`PassFailure::Harness(HarnessError::Refused("made-up-marker".into())).logged()` is `the program refused its sign-in` and holds no `made-up-marker`).
  - `claude_harness.rs`: `the_control_folder_can_change_the_fixture_between_runs` (a run prints the file `FAKE_CLAUDE_FIXTURE` names; a file `fixture` in the control folder naming another makes the next run print that one; removing it returns to the first).
  - `a_refusal_event_has_no_text_to_log`: `format!("{:?}", HarnessEvent::Refusal(Refusal::Unauthorized))` is `Refusal(Unauthorized)`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --lib -- harness:: secrets::mask intents:: && cargo test -p smithagents-server --test claude_harness -- fixture refused`
Expected: FAIL.

- [ ] **Step 3: Implement.** The `assistant` arm of `parse_events` also reads the line's top-level `error` string, through `refusal_of`; a `result` arm reads `api_error_status` as an integer 401 (`as_u64() == Some(401)`), through it too. The refusal comes before the `TurnCompleted` of the same line. `parse_cli_result` answers `Refused` for `is_error` with a 401. Nothing the program printed is logged by these functions. `fake-claude` re-reads `$FAKE_CLAUDE_CONTROL_DIR/fixture` per run like `exit` and `structured` (the file holds the path of the fixture to print), and its header comment lists it beside them. Every compile error from the new variants is answered by the minimal arm (`Refusal` is ignored where nothing reads it yet, Task 8 reads it; `wait_for_exit`'s `Ok(Some(_)) => {}` already covers it).

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --lib && cargo test -p smithagents-server --test claude_harness --test polish --test secrets`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server
git commit -m "feat(server): Claude Code's sign-in refusals as an event without text"
```

---

### Task 8: A run's end reaches the hold

**Files:**
- Modify: `crates/server/src/program_hold.rs` (`RunWatch`, beside Task 2's rules)
- Modify: `crates/server/src/service/turn.rs` (`start_turn` and `run_turn` gain the agent's `program`; `run_turn` owns a `RunWatch` and records the end once; `drive_turn` and `wait_for_exit` gain `watch: &mut RunWatch` and `see` every event they read), `crates/server/src/service/mod.rs` (a helper `record_run_end`)
- Modify: `crates/server/src/intents/polish.rs` (`run_pass1`/`run_pass2`: the result of `run_structured` is recorded before `?`, through a helper `record_pass_end`: `Ok` → `Answered`, `Err` → per Decision 7)
- Test: `crates/server/src/program_hold.rs`, `crates/server/tests/program_holds.rs`

**Interfaces:**
- Consumes: `ProgramService::record_run` (Task 5), `RunEnd`, `HarnessEvent::Refusal`, `HarnessError::Refused` (Task 7), `AgentService::programs()`; `believed_reset_at` is used inside the rules, not here.
- Produces:
  ```rust
  /// What one run's events say, kept as they pass: whether its stream started, a refusal
  /// reading, a `rejected` plan reading, whether the run began (non-blank assistant text, a tool
  /// use, or a result without an error).
  #[derive(Debug, Default)]
  pub struct RunWatch { /* … */ }
  impl RunWatch {
      /// The harness gave the run's stream: the program started.
      pub fn streaming(&mut self);
      pub fn see(&mut self, event: &HarnessEvent);
      /// The run completed without an error result.
      pub fn completed(&self) -> RunEnd;      // Answered
      /// The run failed (error result, `Failed`, stream ended): readings first, then began, else
      /// BeforeBegan; `NotCounted` when its stream never started.
      pub fn failed(&self) -> RunEnd;
  }

  // crates/server/src/service/turn.rs, the changed signatures:
  pub(super) async fn start_turn(&self, id: AgentId, program: AgentProgram, text: String, env: AgentEnv, reservation: Reservation) -> Result<ChatMessage, ServiceError>;
  pub(super) async fn run_turn(self, id: AgentId, program: AgentProgram, message_id: MessageId, prompt: String, env: AgentEnv, reservation: Reservation);
  pub(super) async fn drive_turn(&self, id: AgentId, message_id: MessageId, prompt: String, env: AgentEnv, masker: &Arc<Masker>, watch: &mut RunWatch) -> Result<TurnEnd, ServiceError>;
  pub(super) async fn wait_for_exit(id: AgentId, stream: BoxStream<'static, HarnessEvent>, recorder: &mut TurnRecorder, watch: &mut RunWatch, cancel: &CancellationToken) -> Option<String>;
  ```
  A turn's recording, in `run_turn` after `catch_unwind`: `Ok(Ok(TurnEnd::Done))` is `watch.completed()`; `Ok(Ok(TurnEnd::Dead))` is `watch.failed()` (so a harness error before the stream, `Spawn`, `MissingCwd`, `ProgramUnavailable` and the rest, is `NotCounted`), and `NotCounted` while the daemon is stopping (`self.inner.tasks.token().is_cancelled()`); `Ok(Err(_))` (a store error) and `Err(_)` (a panic) are `NotCounted`. A polish pass: `Ok` is `Answered`; `Err(Refused)` is `Refused`; every other `Err` is `NotCounted` (Decision 7). Both record for the run's own program: a turn with its agent (`record_run(program, end, Some(id))`), a polish pass with none (`record_run(program, end, None)`). Every exit of `run_turn` records an end, `NotCounted` at least, so a probe's own turn always frees its claim (Task 5). With no program status connected nothing is recorded.

- [ ] **Step 1: Write the failing tests** (`program_holds.rs`, an `AgentService` built with `AgentService::new(AgentServiceConfig { … })` as `crates/server/tests/queue.rs` builds one, over `FakeHarness::scripted` and a `ProgramService` with holds (`programs: Some(..)`) and a `FixedClock`, no limits monitor; `FakeHarness::run_turn` never fails before its stream, so the errors before a stream come from a test-local `Harness` (`smithagents_server::harness::Harness`, as `crates/server/src/service/tests.rs`' local harnesses do); each test says what the script's events are):
  - Unit, in `program_hold.rs`: `a_watch_reads_readings_before_whether_the_run_began` (after `streaming()`: text then a `rejected` reading then a failure is `Limit`; a refusal then text is `Refused`; text alone then a failure is `Answered`; a `TurnCompleted { is_error: false }` then a failed exit is `Answered`; nothing then a failure is `BeforeBegan`; a blank text block does not count as beginning; a `rejected` reading's `resets_at` is carried; an `allowed` or `allowed_warning` reading is ignored); `a_watch_whose_stream_never_started_counts_nothing` (`failed()` without `streaming()` is `NotCounted`).
  - `the_hold_is_recorded_before_the_agent_is_released`: a run that holds the program; by the time the agent's `agent_updated` with its end state is published, `ProgramService::status()` already shows the hold (the release wakes the scheduler, which must not start another intent of the program first).
  - `a_failed_run_with_a_rejected_reading_holds_the_program`: events `[RateLimit(rejected, resets_at now+3h), TurnCompleted { is_error: true, .. }]` → Claude Code held `Limit` until the reset; the agent `Dead` as before; the reading is still recorded in `plan_windows` (the limits' record is unchanged when a monitor is connected: a second test connects one and asserts it).
  - `a_refusal_reading_in_a_failed_run_holds_until_a_person_clears_it`: `[Refusal(AuthenticationFailed), TurnCompleted { is_error: true }]` → `Refused`, `until None`.
  - `a_reading_that_arrives_after_the_result_still_counts`: `[TurnCompleted { is_error: true }, Refusal(Unauthorized)]` (the `wait_for_exit` path) → `Refused`.
  - `two_runs_in_a_row_that_fail_before_they_began_hold_the_program`: two scripted turns each `[Failed { message }]` on two agents: held only after the second (`Failing`, 15 minutes).
  - `a_run_that_printed_text_and_then_failed_holds_nothing_and_resets_the_count`: `BeforeBegan`, then `[AssistantText, Failed]`, then `BeforeBegan` → no hold.
  - `a_run_that_used_a_tool_and_hit_the_limit_holds_the_program` (`[ToolUse, RateLimit(rejected), Failed]` → `Limit`).
  - `a_completed_run_is_answered_and_lifts_a_probing_hold`: hold, `expire_due`, a completed turn → `hold == None`.
  - `a_failed_probe_holds_again_with_the_next_back_off` through real turns (`[Failed]` while probing: 30 minutes).
  - `runs_that_end_without_the_programs_fault_count_nothing`: a turn whose harness errors with `Spawn`, `MissingCwd` and `ProgramUnavailable` before its stream; a store failure is not scripted; a polish pass that ends `Timeout`, `Failed`, `InvalidOutput`: none changes the count (two of each between two `BeforeBegan` runs still hold at the second `BeforeBegan`).
  - `a_polish_pass_refused_with_401_holds_the_program` (`script_structured([Err(HarnessError::Refused(..))])` → `Refused`); `a_polish_pass_that_completes_resets_the_count` and `lifts_a_probing_hold`.
  - `a_hold_needs_no_limits_monitor_for_a_turns_end` (the file's service has none; the hold is still made).
  - `nothing_a_program_printed_reaches_the_log_through_the_hold` (the failure's message holds a made-up marker; after a failing run that holds the program the log capture holds the program's name and the reason's word and not the marker).
  - `a_probes_own_uncounted_end_frees_its_claim`: probing; `admit(ClaudeCode, Use::Start)` is `Probe(claim)`, the claim bound to an agent and committed as Task 10's start does; that agent's turn ends without counting (the test-local harness errors with `Spawn` before its stream): the next `admit(ClaudeCode, Use::Start)` is `Probe` again, not `ProbeBusy`; before that, a turn of another agent of the program that ends the same way leaves the claim held (`ProbeBusy`).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --lib -- program_hold:: && cargo test -p smithagents-server --test program_holds -- run probe`
Expected: FAIL.

- [ ] **Step 3: Implement.** `send_message` passes `agent.program` to `start_turn`; `send_message_with` keeps the agent `reserve_turn` returns (`let (agent, reservation) = …`) and passes its program; `start_turn` hands it to `run_turn`. `drive_turn` keeps its structure and gains two lines only: `watch.streaming()` once the harness gave its stream (`Ok(stream)`), and `watch.see(&event)` right before its `match event`. It is 143 lines of code on main, so it is already in the `clippy baseline warnings` count: two lines more do not raise the count, and it is not split here (Tasks 7 and 11 add to it as little). `wait_for_exit` reads `Ok(Some(event))` as `{ watch.see(&event); match event { … as now … } }`. The end is recorded in one place, `run_turn`, which already maps `TurnEnd` to a state: it owns `let mut watch = RunWatch::default();`, passes `&mut watch` into `drive_turn` (inside the `AssertUnwindSafe`), maps the outcome to a `RunEnd` as above (on every exit: a store error and a caught panic come back through `catch_unwind` to this one place, as `NotCounted`), and calls `self.record_run_end(program, end, id).await` **before** `persist_state` and `release_with` (the release publishes `agent_updated`, which wakes the scheduler: a hold recorded after it would let the queue start one more intent into a program that just became held). `record_run_end` (in `service/mod.rs`: `if let Some(programs) = self.programs() { programs.record_run(program, end, Some(id)).await }`) never fails the turn (`record_run` logs a failed write itself). In `intents/polish.rs`, at the two places `run_structured` is called: `let result = self.inner.harness.run_structured(request).await; self.record_pass_end(pass_program, &result).await; let result = result?;`, then `record_polish` as before; `record_pass_end(&self, program, result: &Result<StructuredResult, HarnessError>)` is a private helper beside `record_polish`, through `self.inner.agents.programs()`, and records with no agent (`record_run(program, end, None)`).

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --lib -- service:: && cargo test -p smithagents-server --test program_holds --test intents --test polish --test queue`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server
git commit -m "feat(server): how a turn or a polish pass ends reaches the program hold"
```

---

### Task 9: What a hold refuses

**Files:**
- Modify: `crates/server/src/service/error.rs` (`ServiceError::ProgramHeld(String)`, with its arm in the exhaustive `logged` (the class) and `status_and_code` (409, `program_held`); `PROGRAM_HELD_CLASS` beside `PROGRAM_UNAVAILABLE_CLASS`), `crates/server/src/service/mod.rs` (`pub(crate) use error::PROGRAM_HELD_CLASS` beside the other; `Inner` gains `held_warned: std::sync::Mutex<HashSet<AgentProgram>>`, the programs whose held refusal was logged at `warn`, made empty where the flags are made `false`), `crates/server/src/service/turn.rs` (`send_message` asks `admit(agent.program, Use::Message)` right after the first half's runnable check and before `agent_env`; a held refusal is logged by a helper of its own, `log_held_refusal(id, program, &refused)`, never through `log_refusal`, whose catch-all arm would put it on `refusal_warned`)
- Modify: `crates/server/src/intents/error.rs` (`IntentError::ProgramHeld(String)`, with its arms in `code`, `logged` and `status_and_code`), `crates/server/src/intents/polish.rs` (`PassFailure::Held(String)`, with its `user_message` arm, `polish pass N could not start: <sentence>`, and its `logged` arm before the catch-all, `PassFailure::Held(_) => Cow::Borrowed(PROGRAM_HELD_CLASS)`: by class, never the sentence, which holds the hold's time; a helper `pass_admitted(program) -> Result<(), PassFailure>` called in `run_pass1`/`run_pass2` right after `pass_program()` and before `pass_env`)
- Modify: `crates/server/src/api/tests.rs` only (main's `From<ServiceError>` and `From<IntentError>` for `ApiError` go through `status_and_code`, so the rest of `api/` is unchanged): the exhaustive `variant()` gains `IntentError::ProgramHeld(_) => "ProgramHeld"`, `VARIANTS` becomes `[&str; 19]` with `"ProgramHeld"`, and `every_intent_error_maps_to_a_fixed_status_and_code` gains the case `(IntentError::ProgramHeld(hold_sentence(AgentProgram::ClaudeCode, HoldReason::Failing)), S::CONFLICT, "program_held")` (Task 2's `hold_sentence`).
- Test: `crates/server/tests/program_holds.rs`, `crates/server/tests/api.rs`, `crates/server/src/api/tests.rs`, `crates/server/src/intents/tests.rs`, `crates/server/src/service/tests.rs`

**Interfaces:**
- Consumes: `ProgramService::admit`, `NotAdmitted::Held`, `Use` (Task 5), the first half's `ServiceError::ProgramUnavailable` pattern, `log_refusal` and its two flags (`refusal_warned`, `program_refusal_warned`).
- Produces: `ServiceError::ProgramHeld(String)` and `IntentError::ProgramHeld(String)` (409 `program_held`, the message is the hold's sentence), `service::PROGRAM_HELD_CLASS = "the program is held"` (`pub(crate)`, as `PROGRAM_UNAVAILABLE_CLASS`). A refused message is logged by class at `warn` the first time for its program since a message of that program was last admitted, and at `debug` after: `log_held_refusal` warns when `held_warned.insert(program)` is `true`; `send_message` removes the program from the set once `admit` lets a message of it through. One program's warning never quiets another's.

- [ ] **Step 1: Write the failing tests:**
  - `a_message_to_an_agent_of_a_held_program_is_refused_and_not_kept` (the agent's messages before and after are equal; its state is as it was; the error is 409 `program_held` with `hold_sentence(ClaudeCode, Failing)`; the harness was not asked; the agent's folder is untouched); the same through `POST /v1/agents/{id}/chat` and `POST /v1/agents/{id}/messages` in `api.rs` with the exact JSON `{"error":"program_held","message":"…"}`.
  - `a_running_turn_finishes_when_its_program_becomes_held` (a turn held at a gate, `set_hold` while it runs, release: the agent ends `Done` and its reply is saved; the hold did not stop it).
  - `a_message_is_let_through_while_probing_and_decides_the_probe` (after the end, the message is accepted; a failing turn holds again with the next back-off; a completing one lifts).
  - `a_polish_pass_under_a_held_program_does_not_start`: the intent's polish state is `polish pass 1 could not start: ` + the sentence, the harness's `structured_calls()` is empty, and the pass is retried by `retry_polish` once the hold is lifted.
  - `new_agent_with_a_held_program_is_allowed` (it sends nothing).
  - `a_held_program_does_not_hold_another_programs_agents` (a Claude Code agent is held, a second agent whose program is Codex gets the first half's `program_unavailable` sentence, proving the hold is not what refused it, and the first half's sentences are unchanged).
  - `a_refusal_for_a_hold_is_logged_by_class_only` (log capture: `the program is held`, no sentence text, no time; `warn` the first time, `debug` the second; after the hold is lifted and a message of the program admitted, its next held refusal is `warn` again). One program only: a second program's agent is refused by `runnable` before `admit` is asked (`a_held_program_does_not_hold_another_programs_agents`), so it never reaches `log_held_refusal` here.
  - `service/tests.rs`: `each_programs_held_refusal_warns_on_its_own` (`#[tokio::test(flavor = "current_thread")]`, the file's `Log::capture`, which sees `info` and above: `log_held_refusal` called directly, as `pub(super)` as `log_refusal`, for Claude Code, then Codex, then Claude Code again: two `warn` lines, one per program, each the class only).
  - `intents/tests.rs`: `a_held_pass_is_logged_by_class` (`PassFailure::Held(<a held sentence>).logged()` is `the program is held`, with no word of the sentence).
  - `every_held_sentence_names_this_runtime_and_no_workspace` (reads `hold_sentence` for each reason: contains no "workspace", contains "runtime" where the design's sentence does).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --test program_holds -- refus && cargo test -p smithagents-server --test api -- program_held && cargo test -p smithagents-server --lib -- api:: intents:: held_refusal`
Expected: FAIL.

- [ ] **Step 3: Implement** in the order the design gives: the message is refused before it is kept and before the environment resolves (the reservation drops and releases the agent and its folder); a held program refuses with `Held`'s sentence; `ProbeBusy` cannot arise for `Message` or `Polish` (an arm that maps it to the same refusal keeps the match total, without `unreachable!`). With no program status connected nothing is refused, as built. The admission in `send_message` sits inside the existing `if let Some(programs) = self.programs()` block, after `runnable`, so `send_message` grows by a few lines only: a refusal is `log_held_refusal(id, agent.program, &refused)` then `return Err(refused)`; an admitted message removes `agent.program` from `held_warned` beside the existing `program_refusal_warned.store(false, …)`. The set is taken with `lock().unwrap_or_else(PoisonError::into_inner)` and never held across an `.await`. The exhaustive matches over the two error enums the compiler lists get their arm, and `api/tests.rs` its three changes (Files). `send_message_with` (an intent's start) asks nothing here: the start admitted its program already (Task 10).

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --lib -- api:: intents:: service:: && cargo test -p smithagents-server --test program_holds --test api --test polish --test intents`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server
git commit -m "feat(server): a held program refuses a message and a polish pass, and keeps nothing"
```

---

### Task 10: What a hold holds in the queue

**Files:**
- Modify: `crates/server/src/queue.rs` (`apply_program_holds`; the scheduler's `report_waiting` also tells the program service)
- Modify: `crates/server/src/intents/mod.rs` (`Startable::program_waiting`), `crates/server/src/intents/execution.rs` (`startable` applies the holds before every slot count, with every limit off too; `launch_agent` admits `Use::Start` through a helper `admit_start`, binds the claim to the agent it made and keeps it until the first message is accepted; `start_reserved`'s `FolderBusy` arm also takes `IntentError::ProgramHeld`, Decision 18)
- Test: `crates/server/src/queue.rs` (its unit tests), `crates/server/tests/queue.rs`, `crates/server/tests/program_holds.rs`

**Interfaces:**
- Consumes: `HeldPrograms`, `ProgramService::{held_programs, admit, set_waiting}`, `ProbeClaim::{bind, commit}` (Task 5), `IntentError::ProgramHeld`, `PROGRAM_HELD_CLASS` (Task 9), the agent defaults' `program`, `queue::dependencies_resolved`.
- Produces:
  ```rust
  /// The queued intents the program holds leave free to start, and how many of them a timed hold
  /// keeps waiting. An intent's program is its own, else `default`. A held (`blocked`) program's
  /// intents are removed; of a `probing` program only the oldest intent (by `queued_at`, then id)
  /// that `ready` accepts stays, so the probe never stalls behind an intent that waits for
  /// something else. `ready` is asked only of a probing program's intents.
  pub fn apply_program_holds(
      queued: &[Intent],
      default: AgentProgram,
      held: &HeldPrograms,
      ready: impl Fn(&Intent) -> bool,
  ) -> (Vec<Intent>, usize);
  // Startable gains:  pub program_waiting: usize

  // crates/server/src/intents/execution.rs, private to the impl: the first half's runnable check
  // moved out of `launch_agent`, then the admission. `None`: no program status, or not probing.
  async fn admit_start(&self, program: AgentProgram) -> Result<Option<ProbeClaim>, IntentError>;
  ```
- A later task relies on: nothing beyond these.

- [ ] **Step 1: Write the failing tests:**
  - `queue.rs` (pure, each with `ready` `|_| true` unless it says otherwise): `held_programs_leave_their_intents_out_and_the_others_in` (three intents of two programs, one program `blocked`: only the other's remain; the removed count is returned only for a `timed` program); `a_probing_program_keeps_only_its_oldest_intent`; `an_intent_that_names_no_program_follows_the_default`; `a_probe_skips_an_intent_that_waits_for_its_dependency` (a probing program's oldest intent has an accepted dependency that is not resolved, `ready` being `|i| dependencies_resolved(i, &resolved)`: the next oldest stays, and only it; with no ready intent, none stays).
  - `a_held_program_keeps_its_queued_intents_queued_and_the_others_start`: every limit off, no monitor; `set_hold(Codex, Refused, None, None)`; three queued Codex intents and one Claude Code intent; after a scheduler pass the Claude Code intent is `Sent`, the Codex ones are `Queued` with `last_start_error == None`, and no agent, branch or worktree was made for them; the queue limit counts only the Claude Code start (a held intent takes no slot).
  - `five_queued_intents_two_failing_runs_hold_the_program_and_the_other_three_wait` (the design's scenario, with Claude Code and a queue limit of one, every limit off: run 1 and run 2 fail before they began → held; the other three stay `Queued`, no start error, nothing made; a queued intent of another program starts meanwhile).
  - `after_the_back_off_one_intent_starts_and_the_probe_decides`: `expire_due` after 15 minutes; one pass starts exactly one of the waiting intents (two passes in a row start one); its run fails before it began → held for 30 minutes; after 30 more, a probe whose run completes → no hold, and `after_a_completed_probe_the_back_off_is_15_again` (the next failure pair holds for 15).
  - `a_failed_start_releases_the_probe`: while probing, an intent whose start fails before its first turn (a worktree that cannot be made; the first half's `program_unavailable` for a missing file) leaves the next pass free to start another.
  - `a_start_that_meets_a_late_hold_leaves_the_intent_queued_with_no_error` (`#[tokio::test(flavor = "multi_thread", worker_threads = 2)]`: the start hook `IntentService::set_start_hook` (test-util; `start_reserved` runs it first) is a sync `Fn`, so it sets the hold between the decision and the start with `tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(programs.set_hold(ClaudeCode, HoldReason::Failing, Some(<until>), None)))` (the `set_hold` call as Task 5 gives it), once: an `AtomicBool` arms it and the hook `swap`s it to `false`; on the current-thread runtime that `block_on` would panic. The intent is `Queued`, `last_start_error == None`, nothing made; a `Complete` intent sent that way is `Queued` as `send` queues it).
  - `a_message_stopped_during_a_probe_does_not_free_a_second_start`: after the back-off one pass starts the probe intent, whose turn is still running (`FakeHarness::with_delay`); meanwhile two runs of the same program that are not the probe's end without counting: a message's turn on another agent (`programs.record_run(ClaudeCode, RunEnd::NotCounted, Some(<that agent>))`, as Task 8 records a turn stopped before its stream) and a polish pass scripted `Err(HarnessError::Failed(..))` (Decision 7); a second scheduler pass starts no other intent (`held_programs()` still reads the program `blocked`); once the probe's turn ends, it decides the probe.
  - `send_on_a_complete_intent_of_a_held_program_queues_it` (200 with the intent `Queued`, no start error).
  - `a_timed_hold_keeps_the_daemon_from_exiting_idle_and_a_refused_one_does_not`: `ProgramService::waiting()` is 1 while a queued intent waits on a `Limit`/`Failing` hold, 0 for a `Refused` hold, 0 again after the hold ends and the intent starts.
  - `the_end_of_a_timed_hold_starts_the_waiting_intent_with_no_call_to_it` (no paused clock: the queue's fixture runs git and the scheduler, and the file's waits use real deadlines; the clock is the fixture's standing `FixedClock`, moved past the hold's `until`, then the test calls `expire_due()` itself, the timer's own call being Task 5's proof: `programs_updated` wakes the scheduler and the intent is `Sent` with no call to the intent or the scheduler).
  - `a_hold_needs_no_limits_monitor` for the queue (the whole file's holds with `limits: None` and every limit off: `startable` asks the limits nothing, as decision 21 says, and still honours the hold).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --lib -- queue:: && cargo test -p smithagents-server --test queue -- program probe hold`
Expected: FAIL.

- [ ] **Step 3: Implement.** `startable` reads the default program from the agent defaults it already destructures (`program: default_program`, as Task 4 did), takes `held_programs()` once (an empty `HeldPrograms` without a program status), and applies `apply_program_holds` before **each** `queue::next_startable` call, so a held intent takes no slot with every limit off too. The `ready` it passes is what that call would accept besides the holds: before the call that makes `free`, `|i| dependencies_resolved(i, resolved) && !held.contains(&i.repo_id)` with `held` the held folders; before the gate's call, the same after `held.extend(gate.repos)`, so a repository whose disk is under the floor is excluded there too. `program_waiting` is the first application's count; the early return for "every limit off" carries it as well. In the scheduler (`crates/server/src/queue.rs`), `report_waiting` takes both counts, `report_waiting(waiting, program_waiting)`: `start_ready` calls it with `(0, 0)` when nothing is queued and with `(startable.waiting, startable.program_waiting)` where it reports `startable.waiting` today, and it calls `set_waiting` on `self.agents.programs()` (when connected) beside `self.agents.limits()`. `launch_agent` replaces its runnable block with `let claim = self.admit_start(program).await?;` (so it stays near its 75 lines): `admit_start` runs the first half's `runnable` check as it is, then `admit(program, Use::Start)`: `Err(Held { sentence })` is `IntentError::ProgramHeld(sentence)`, `Err(ProbeBusy)` (which carries no sentence and never reaches a person: `start_reserved`'s arm takes it, Decision 18) is `IntentError::ProgramHeld(PROGRAM_HELD_CLASS.to_owned())`, `Ok(Free)` is `None`, `Ok(Probe(claim))` is `Some(claim)`. The claim is kept in `launch_agent`, bound to the agent it made (`claim.bind(agent.id)`) before `send_message_with`, and `commit()`ted right after `send_message_with` succeeds; any earlier return drops it (Task 5's numbered claims make a turn that ended first harmless, and the binding keeps another run's uncounted end from freeing it). `start_reserved`'s arm `Err(IntentError::Service(ServiceError::FolderBusy))` becomes `Err(IntentError::Service(ServiceError::FolderBusy) | IntentError::ProgramHeld(_))`, with its `debug` line naming the cause by class (Decision 18). The scheduler already wakes on `programs_updated` (`queue.rs`' `next_agent_update`), so the timer's `expire_due` starts a waiting intent with nothing more.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --test queue --test program_holds --test intents --test programs`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server
git commit -m "feat(server): a held program's queued intents wait, and a probe starts one"
```

---

### Task 11: The agent's environment per program, and the four items left

**Files:**
- Modify: `crates/server/src/secrets/agent_env.rs` (`AgentEnvSource::agent_env_for`, a provided method after `agent_env_except`)
- Modify: `crates/server/src/service/mod.rs` (`AgentService::agent_env(program)` calls it)
- Modify: `crates/server/src/harness/programs.rs` (`ModelNotes`; `read_model` takes it; `Programs` owns one for its two calls), `crates/server/src/service/mod.rs` (`Inner` owns one) with `crates/server/src/service/turn.rs` (`drive_turn`'s call passes it), `crates/server/src/intents/mod.rs` (`Inner` owns one) with `crates/server/src/intents/polish.rs` (`pass_program`'s call passes it)
- Modify: `crates/server/src/intents/lifecycle.rs` (`put_agent_defaults`' answer and `agent_defaults()` share one clean-up function)
- Test: `crates/server/src/service/tests.rs` (beside `another_program_s_unresolved_variable_does_not_refuse_this_agent`), `crates/server/tests/secrets.rs` (beside `a_variable_the_caller_skips_is_never_resolved_and_never_refuses`), `crates/server/tests/intents.rs` (beside `a_pass_under_another_program_names_that_program_in_its_failures`), `crates/server/tests/polish.rs`, `crates/server/src/harness/programs.rs`

**Interfaces:**
- Consumes: the first half's `AgentEnvSource::{agent_env, agent_env_except}`, `ProgramSignIn`/`SignInRules::program_of`.
- Produces:
  ```rust
  // on the trait AgentEnvSource (`#[async_trait]`), provided:
  /// [`agent_env_except`](Self::agent_env_except) for an agent of `program`. A source that
  /// keeps something per program (A2: a sign-in folder) overrides it; the default ignores
  /// `program`.
  ///
  /// # Errors
  ///
  /// The sentence that says why the environment could not be put together, as
  /// [`agent_env`](Self::agent_env) gives it.
  async fn agent_env_for(
      &self,
      program: AgentProgram,
      skip: &(dyn for<'a> Fn(&'a str) -> bool + Send + Sync),
  ) -> Result<AgentEnv, String> {
      let _ = program;
      self.agent_env_except(skip).await
  }

  /// Model warnings already given, as hashes of `(what, model)`: at most 64, then emptied.
  #[derive(Debug, Default)]
  pub struct ModelNotes { seen: std::sync::Mutex<HashSet<u64>> }
  pub(crate) fn read_model(model: Option<String>, what: &str, notes: &ModelNotes) -> Option<String>;
  ```
  (`ModelNotes` is held in an `Arc` where its owner is `Clone`; the lock is taken with `lock().unwrap_or_else(PoisonError::into_inner)`.)
  The agent service calls `agent_env_for(agent.program, &skip)` for a message, an intent's start and a polish pass (all three already go through `AgentService::agent_env(program)`); a source that does not override it behaves as before.

- [ ] **Step 1: Write the failing tests:**
  - `agent_env_for_is_asked_with_the_programs_of_a_message_a_start_and_a_polish_pass`: a source that records the `program` it is asked for and overrides `agent_env_for`: a message to a Claude Code agent, an intent's start under Claude Code and a polish pass under the default program each record `ClaudeCode`; and a polish pass under a default program set to Codex records `Codex` (the pass asks its environment before it runs anything, and is then refused by the first half's `program_unavailable`; the test asserts both). A source that overrides nothing behaves exactly as before: the first half's environment tests pass unchanged.
  - Left item 1: `a_polish_pass_never_resolves_another_programs_variables` (a source whose `agent_env_except` records the names it is asked to resolve, over a `secrets.toml` with `CODEX_API_KEY` that cannot resolve; a pass under Claude Code succeeds, `CODEX_API_KEY` is skipped, never resolved, and its command never ran: its stand-in command writes a file the test checks is absent).
  - Left item 2: `gh_token_and_the_programs_own_sign_in_reach_a_turn_through_every_path` (real secrets service over a `secrets.toml` naming `GH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN` and `CODEX_API_KEY` with made-up values behind `env` pointers to variables the test sets; `fake-claude` with `FAKE_CLAUDE_ENV_VALUES_FILE`: a message, an intent's start and a polish pass each give the process `GH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN` with their values and never `CODEX_API_KEY`).
  - Left item 3: `one_daemons_model_warning_does_not_silence_anothers`: two `ModelNotes` (two harnesses) read the same bad model in one process: each logs its own `warn`, then `debug`; a third `read_model` with a fresh `ModelNotes` warns again; `the_table_is_emptied_at_64` keeps its rule. The old process-global `SEEN` is gone; no test reads the source for it (the test's own needle would be in the file it reads): `read_model`'s new `&ModelNotes` parameter is the proof.
  - Left item 4, in `crates/server/tests/intents.rs`: `a_put_that_omits_programs_answers_with_no_bad_model_and_stores_nothing_new`: a stored model `"-p rm"` for Claude Code (written with `store.set_setting("agent_defaults", &defaults)`, the literal the file already writes: `AGENT_DEFAULTS_KEY` is `pub(crate)` and out of an integration test's reach), a `PUT` of the defaults with no `programs` member answers `programs.claude_code.model == None`, and the stored record still holds `"-p rm"` (decision 119: the omitted member keeps what is stored); a `PUT` that does carry `programs` is unchanged.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --lib -- harness::programs service:: && cargo test -p smithagents-server --test intents --test polish --test secrets`
Expected: FAIL.

- [ ] **Step 3: Implement.** The provided method delegates; the service's one `agent_env(program)` path calls it with the same `skip` it builds today. `ModelNotes` is the old `static SEEN` table moved into a value (hashes of `(what, model)`, emptied at 64, the lock never held across an await); the three owners each hold a default one, and the four call sites (`harness/programs.rs` twice, `intents/polish.rs`' `pass_program`, `service/turn.rs`' `drive_turn`) pass their owner's. One private function in `intents/lifecycle.rs` reports a stored model that is not a model name as absent; `agent_defaults()` and `put_agent_defaults`' return value both use it.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add crates/server
git commit -m "feat(server): the agent's environment is asked per program; four items left by the last review"
```

---

### Task 12: The guides, the vocabulary and a restart

**Files:**
- Modify: `docs/agent-programs.md` (a section "When a program keeps refusing"; "Not built yet" loses `signed_out` and the program hold; "What is refused" gains the hold's refusals; "Every sentence" gains the three held rows and the one of Decision 16; "The client" gains `try_again`; "Going back" gains migration `0013` beside the `0010` it names)
- Modify: `docs/limits.md` (only what Task 4 did not: the status example's `holds`, "With several runtimes": a hold is the daemon's)
- Modify: `docs/superpowers/specs/2026-11-29-agent-programs-design.md` (one row in "Real runs needed", rulings 1 ruling 2: id `R1`, a new letter, so it cannot collide with the table's `C` and `A` rows; program Claude Code; run: a turn and a polish pass (pass 1's command line) on an account whose sign-in is refused, prompt "Reply with the single word: hello."; made: "not made: the owner's to allow. To show: the refusal's real shape (the assistant line's `error`, the result's `api_error_status` 401) that the hand-made fixture `claude_stream_auth_failed.jsonl` assumes"; the heading's parenthesis and the paragraph under the table are left as they are; nothing else in the design changes)
- Test: `crates/smithagentsd/tests/daemon_process.rs`, `crates/server/tests/vocabulary.rs`, `crates/app/tests/vocabulary.rs` (the guides' test: it reads every `.md` file in `docs` itself, so the new section needs no entry)

**Interfaces:**
- Consumes: everything above. Produces: documentation, and one real-daemon test.

- [ ] **Step 1: Write the failing tests:**
  - `daemon_process.rs`: `a_programs_hold_and_its_back_off_come_back_after_a_restart_of_a_real_daemon`: a daemon started through the file's `Daemon::spawn_with_env`, which already passes `--claude-bin` with `fake-claude` (the file's `FAKE_CLAUDE`; the test passes no second `--claude-bin`), with `env` holding only `("FAKE_CLAUDE_FIXTURE", Some(<path>))` (never a `None`, which would remove an inherited guard variable and let the daemon find this machine's agy and codex), `FAKE_CLAUDE_FIXTURE` the tree's `crates/server/tests/fixtures/claude_stream_rate_limited.jsonl` (its `resetsAt`, 1795887600, is in November 2026, before any reading the test makes, so C1's rule never believes it and the hold is the 15-minute back-off), an agent made and messaged through `smithagents_client::Client::new(&info)` (`add_repo`, as the file's other tests do); the turn fails, `GET /v1/programs` shows Claude Code `hold.reason == "limit"` and `hold.until - hold.since == 15 minutes`; the daemon is stopped by the test's own handle (never another process) and started again on the same home: the status shows the same hold; a message to the agent is 409 `program_held`; `try_again` through the client makes it `probing`.
  - The vocabulary tests pass over the new sentences and guides (a held sentence names "runtime"; no new line of `crates/server/src` or `crates/core/src` holds "workspace"); the guides' test is extended only if it lists files by name (the new section is in a file it already reads).

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagentsd --test daemon_process -- hold && cargo test -p smithagents-server --test vocabulary && cargo test -p smithagents-app --test vocabulary`
Expected: the restart test FAILS only if a task above left a gap; the vocabulary tests are the guard for the prose written next.

- [ ] **Step 3: Write the guide.** `docs/agent-programs.md` says, in the guide's voice and with the design's words: what the hold is for (a queue that would otherwise start one intent after another into a usage limit or a refused sign-in) and that it is always on and no limit; the readings (a table: `limit`, `refused`, "cannot tell" for Claude Code, and that agy and Codex produce none until their plans) and what is not counted; what is held and what is not (queued intents, messages, polish passes; a running turn, New agent, the other programs, Send, which queues); how long (the table, the back-off 15 minutes doubling to 4 hours, probing, one intent); Try again (`POST /v1/programs/{program}/try-again`, `unknown_program`, "for a refused program, sign it in first"); what a restart keeps; the idle exit; the status's `hold` and `signed_out` (Decision 11's narrowing, said plainly: a sign-in's hold makes the state `signed_out` only while it is not probing and only where the state would otherwise be `ok` or `unknown_version`; a probing hold, and a program that is `missing`, keep their own state); the 409 `program_held`; that the app shows none of it until its own plan; the hand-made fixture's caveat for developers ("the refusal's shape is the design's reading; no real run recorded it"); migration `0013` and that an older daemon refuses the database. The three held sentences and Decision 16's are in "Every sentence" exactly as `hold_sentence` writes them. In the design, the one row `R1` in "Real runs needed" (Files), written in the table's own form; the run is the owner's to allow and is not made here.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagentsd --test daemon_process && cargo test -p smithagents-server --test vocabulary && cargo test -p smithagents-app --test vocabulary && cargo test --workspace --no-run`
Expected: PASS.

- [ ] **Step 5: The full check, then commit**

Run: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judge by `cargo test exit 0` and the three other exits.

```bash
git add docs crates/smithagentsd/tests
git commit -m "docs: the program hold, Try again, and a restart that keeps the hold"
```
