# The Sign-in Assignment and the Hold Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-06.** Written against `main` at `fcc40ae` (A2 plan 1 merged, decision 158); not built. The second of the three plans of part A2 (item 2 of the design's "Suggested split into plans"). It builds on plan 1's service (`crates/server/src/sign_ins/`) and on E1's program hold as merged (`docs/superpowers/plans/2026-12-03-the-program-hold.md`, decisions 144, 149, 155, 156).
>
> - **Branch and merge (decision 161).** Plan 2 is built on its own branch, `feat/sign-in-assignment`, cut from a `main` that already has the small fix `fix/start-admits-again` (E1's M1: `launch_agent` asks `admit(program, Use::Message)` again immediately before `create_agent_with`; the coordinator builds it, so no task here touches it). Plan 3 (the app) is written after this plan and built on the same branch; **plans 2 and 3 merge into `main` together**, as B4's plans 1 and 2 do, because the hold's sentences name the app's Sign-ins section and nothing a person uses can assign a sign-in without it. The branch takes `main` between the two. **Real runs R3, R4 and R6 are made (decision 164; `recordings/claude/R3-FINDINGS.md`, `R4-R6-FINDINGS.md`), so the merge hold is lifted:** `claude auth logout` with a configuration folder of its own ends only that folder's login, never the machine's. What the runs changed is in Decision 13, Decision 14, Task 5 and the table "Real runs this plan needs".
> - **Carried to plan 3.** The proofs on real daemons and the guides are the appendix "Carried to plan 3" (old Tasks 11 and 12): plan 3 builds them first on the same branch, so the proofs run before the joint merge and the guide is written once for the routes and the app's section. The ledger carries them.
> - **A2 plan 4** (not here): agy's and Codex's checks (`codex login status`, agy's `/usage`), their turn readings, `-c cli_auth_credentials_store=file` on their runs, agy's key-refused sentence variant and its Try again lift, Codex's `logout`, and the `auth` branches of `fake-agy` and `fake-codex`. It follows E1 plans 5 (agy) and 7 (Codex), because no `fake-agy` or `fake-codex` exists and `programs::can_run` is Claude Code alone.
> - Beside B4 (`feat/agent-isolation`, plans 1 and 2): see "Where this plan meets B4 plan 2". Whichever branch merges second carries the merge notes, with a test each; B4 is expected first.
> - **Corrections after building.** `Store::forget_harness_sessions`, named three times in Task 11, no longer exists: Task A's carried commit (`2040cef`) removed it, and the sessions are forgotten by `Store::set_setting_forgetting_sessions`, in one transaction with the record (since the B4 merge, never a container agent's).

**Goal:** A daemon's owner can give each agent program's agents a sign-in of their own: this daemon's own folder for the program (Claude Code's `claude-config`, Codex's `codex-home`) or the sign-in variables in Secrets, kept with a label and a date; each turn, intent start and polish pass of that program runs under it or is refused, never under another; and a sign-in that is signed out, refused, not the assigned one or gone holds that program, and only that program, through E1's program hold until it is fixed, so the queue never burns through its intents.

**Architecture:** The sign-in service (plan 1) becomes the agent service's `AgentEnvSource` for every program: it asks the secrets service, adds the program's own folder when that is the choice, and refuses an assignment that has gone. The agent service tells it how each turn went through a defaulted method on the same trait (`note_turn`), from one `RunWatch` that also feeds E1's `record_run`. The service keeps no hold of its own: it sets and lifts E1's hold of the program (`ProgramService::set_hold_if`, `lift_hold_if`) with reasons of its own, added to E1's `HoldReason`, and an `under` that names where the hold came from (a check or a turn) and what was assigned (a digest). A program's row takes its state from the worse of its last check and its hold. The routes `PUT /v1/sign-ins/agents/{program}` and `POST /v1/sign-ins/agents/{program}/sign-out` orchestrate the sign-in service and, through a small trait, the agent service (forgetting CLI sessions while no turn and no start runs). The record keeps the choice, label and date under the `sign_ins` key of the `settings` table; nothing of this plan is a credential.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, schemars (core's `schema` feature), sha2 (already a dependency of `smithagents-server`), thiserror, async-trait; `tools/contractgen` for the generated wire files. No new dependency, no migration.

**Spec:** `docs/superpowers/specs/2026-11-29-sign-in-service-design.md`. Read "The agents' sign-in: the assignment", "Several subscriptions, step by step", "Checks", "When a program's sign-in fails: the hold", "Signing out", "Routes and events", "What is stored", "Every sentence the daemon writes", "How it is tested", "Compatibility", "Risks" and "Left to the builder" before any task; every rule below comes from them unless "Decisions made while planning" says otherwise. Plan 1 is `docs/superpowers/plans/2026-12-05-the-sign-in-service.md` (its Decisions and "After the last task"); the guides it wrote are `docs/sign-ins.md` and `docs/workspaces.md`; E1's hold is `docs/agent-programs.md`, "When a program keeps refusing". Recorded runs: `.superpowers/roadmap/recordings/claude/R1` and `R2-FINDINGS.md` (decisions 141 and 147).

## Global Constraints

**Carried from the brief, word for word**

- **A real run of `claude`, `agy` or `codex` spends the owner's money: no test, check or step runs one**, not even `claude auth status` or a `--version`. Tests use the tree's stand-ins through the flags (`--claude-bin`, `--agy-bin`, `--codex-bin`, and the others the daemon's fixtures pass); under cargo `SMITHAGENTS_NO_PROGRAM_LOOKUP=1`, `SMITHAGENTS_NO_MISE_INSTALL=1` and (once B4 merges) `SMITHAGENTS_NO_ENGINE_LOOKUP=1` are set: never clear them, never drop a flag to "prove" the guard. A stand-in starts with `#!` and has its guard line in its first five lines; it is warmed only through `smithagents_test_support::warm` or written by `shell_script`.
- **A sign-in is a pointer, never a credential:** the daemon persists no token or password; assigning a sign-in names a variable, a command, a folder or a provider reference. The one exception the design names (an own folder that a program writes its login into) is the program's file, never read by the daemon beyond what the design's readings keep.
- **A sign-in check never signs in or out on its own;** only the routes a person calls do, and only what the design says. A `signed_in` row means a sign-in is SET, never that it works (decision 147); a refusal is read at a turn.
- **Each runtime's daemon has its own sign-ins**, one per program; nothing is shared or summed across runtimes; a sandbox or a container is never a runtime.
- **The daemon's log** never holds a secret's value, text from `secrets.toml`, an account's email or name, a folder or a path; a new `Debug` follows that. Beyond the brief: never a label, an organization, a subscription, an `under` digest or text a program printed.
- **A migration file is immutable once committed or run.** This plan adds none (Decision 1); `0017` is not used here.
- Sentences keep the vocabulary (two vocabulary tests read the daemon's sentences and the guides).
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names; made-up values that look made up (`dev@build.example`, `owner@example.com`, `Example Org`, the leak marker `LEAK-5ecret`, paths `/path/to/home`).
- Agents that build this never install system software and never run a global `rustup update`.

**From `rules.md` and plan 1 (they bind every task)**

- Never run a real `claude`, `agy`, `codex`, `mise`, `gh`, `work`, `docker` or `ssh`. A daemon a test starts is given `--claude-bin` (a stand-in) and `test_support::no_agy_or_codex(dir)` (it points `--agy-bin` and `--codex-bin` at files that do not exist), or no `--claude-bin` and the guard (then no `claude` runs). The program this plan runs is Claude Code only, so its fake is `crates/server/tests/bin/fake-claude`; Codex and agy have the daemon flags but no adapter or stand-in on `main`, so nothing of this plan runs them. A tripwire is never proved by removing a flag. The existing fixtures write a guarded `bin/claude` wrapper with `shell_script` that runs the tree's file (`tests/sign_ins.rs`, `tests/sign_in_claude.rs`), or pass the tree's file as `--claude-bin` (`daemon_process.rs`): new tests inherit them. "The daemon's own variables" of a test go in as a snapshot (`run_auth_status_from`'s parameter) or as a child's `.env(..)`, never through `std::env::set_var`.
- **Words.** `crates/server/tests/vocabulary.rs` fails on the word "Workspace", in any case, anywhere in `crates/server/src` and `crates/core/src` (comments too: a daemon speaks of itself, "daemon" or "runtime"). `crates/app/tests/vocabulary.rs` fails on its eighteen phrases in `docs/*.md`. The design's daemon sentences that say "Workspace" are written as plan 1's Decision 8 rules (listed in Decision 5); every other sentence is quoted exactly.
- **Lints.** No `unwrap`/`expect` outside tests (a poisoned lock is taken with `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning `Result` has a `# Errors` section; no function over about 100 lines; no `as` cast that can wrap. The gate keeps `unwrap_used`, `expect_used`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity` and `cast_possible_wrap` as counted warnings (`clippy baseline warnings`, 2942 on `main` at `fcc40ae`): this plan never raises the count, and any other clippy finding fails the check. A shared helper in a `tests/` file returns a `Result` or fails with `unwrap_or_else(|e| panic!("…: {e}"))`; a helper in a `#[cfg(test)]` module may unwrap.
- **Programs' environments.** A process of an agent program, a turn or not, gets its environment from `child_env::set_agent_env` (the daemon's environment minus `SMITHAGENTS_SECRET_*`, minus that program's sign-in variables when the given environment names one of them **or its folder variable** (`ProgramSignIn::assigns`), then the given variables, the binding's `fixed_env`, `MISE_NOT_FOUND_AUTO_INSTALL=false`). `claude auth logout` (Task 12) is a process of Claude Code: it gets exactly the environment `claude auth status` gets, and never runs without the folder variable in it.
- **The folder rule.** A program found in a folder its group or others can write is refused by the lookup. A test's stand-in lives in a folder of the test's own temporary directory (mode 0700).
- **Idle exit.** The service's checks and sign-outs never keep the daemon from its idle exit: every task the service spawns stays on its own `TaskTracker`, never on `TaskScope`; `crates/smithagentsd/src/main.rs`'s idle closure is not changed. (A sign-out is awaited inside its request, which the daemon counts as work while it lasts.)
- **The hold is E1's.** This plan keeps no hold of its own. It calls `ProgramService::set_hold_if`, `lift_hold_if` and (for E1's legacy rows at upgrade) `set_hold`, never `try_again`, never `record_run`.
- **One lock per kind.** An assignment and a sign-out take plan 1's `Inner.settings` mutex (the one `set_interval` takes), so none races an interval change; reading, deciding and writing a hold take the hold lock Task 9 adds, and a hold is written only through `set_hold_if` / `lift_hold_if` (under E1's write lock). No other mutex is introduced.
- **Stand-ins** (`tests/bin/fake-claude`) keep their guard line in the first five lines. `main`'s file has none (line 2 is a comment): Task 12 adds B4's exact line 2, `[ -z "$STAND_IN_WARM_UP" ] || exit 0`, with the header line B4's Task 3 Step 1 gives it, if it is absent, so the merge is identical. Every new variable of the script is documented in its header.
- **The wire.** `PROTOCOL` (`crates/core/src/lib.rs`) is raised once, in Task 1, to **the number on `main` when Task 1 is built, plus one** (11 at `fcc40ae`, so 12), with its history line; the coordinator sets it again at the take-main (B4 merges first). Task 1 runs `cargo run -p contractgen -- generate`, commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) and sees `cargo run -p contractgen -- check` exit 0; a task that adds a wire type adds one line to `wire_types!` in `tools/contractgen/src/lib.rs`, in name order, and nothing is counted. No other task changes a wire type (the routes' bodies and answers are Task 1's types and 204s). Never edit a generated file by hand; never run `node`.
- **The full check**, as the last step before each task's commit, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It is clean when it prints `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0`, `clippy baseline warnings` is not above the count before the task, and no test daemon of the worktree is left; it is judged by those exits, never by pass counts. (Since decision 136 the builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates it touched, commits, and ends its turn; the coordinator runs the gate on that commit in the background while the reviewer reads. The step is written as plan-common gives it.) One commit per task, message in the style of `git log` (`feat(server): …`), ending with the session's co-author trailer.

**Names, limits and texts (from the design)**

- Choices: `machine` (default), `own_folder`, `secrets`. Folders: `<home>/claude-config/` (variable `CLAUDE_CONFIG_DIR`) and `<home>/codex-home/` (`CODEX_HOME`), mode 0700, made by the daemon when the choice is made, never read, written, copied or removed inside. agy has none.
- A label: 1 to 60 characters after trimming, one line, no control character, none of `sk-ant-`, `sk-proj-`, `sk-svcacct-`, no word starting `AIza`; never logged, never in an error. `assigned_on`: `YYYY-MM-DD`, not after today on the daemon's clock. A token's end: `assigned_on` plus 365 days, `ends_by: token_year`; a login's: `loginExpiresAt` (or a turn's `credential_expires_at`), `ends_by: login`.
- Routes (all behind the token; errors `{"error", "message"}`; no refusal repeats what the client sent): `PUT /v1/sign-ins/agents/{program}` body `{"choice", "label", "assigned_on"}` (every member present, `deny_unknown_fields`) → 204, with that program's row checked again at once as a person's check; `POST /v1/sign-ins/agents/{program}/sign-out` body `{}` → 204 once `claude auth logout` ended, then the row is checked again the same way. `{program}` is `claude_code`, `agy` or `codex` (400 `unknown_program`, E1's code).
- Errors (exact words are Decision 5's and Task 11's): 400 `bad_request`; 400 `invalid_label` (two sentences); 400 `invalid_date`; 409 `sign_in_assigned_in_file`; 409 `own_folder_not_offered`; 409 `not_own_folder`; 409 `turn_in_progress` (existing); 409 `program_held` (E1's, also for a `gone` assignment: Decision 7); 409 `program_unavailable` (E1's, for a sign-out of a program the daemon cannot run); 502 `command_failed` (existing); 500 `io_error` (existing); 503 `sign_ins_unavailable` (plan 1).
- The hold: reasons `refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in`, `gone` (this plan's) beside E1's `limit` and `failing`; sentences in Task 1; the lift table in Task 10.
- Event: `sign_ins_updated` (plan 1) is published when the overview a client would read changes, a hold's change included; `programs_updated` is E1's.

## Decisions made while planning

1. **No migration; `0017` stays unused.** The choice, label and date are in the `settings` table's JSON under `sign_ins` (design, "What is stored"); the hold is E1's `program_holds` row, whose `reason` is a text column (the new words round-trip with no schema change) and whose `under` is text. *Cost if wrong:* none.
2. **One list of hold reasons, one spelling (decision 161).** E1's `smithagents_core::program::HoldReason` gains this plan's five reasons; plan 1's `SignInHoldReason` (the sign-in wire) already spells all of them and gains `Unrecognised` so a row's `hold` is never `null` while the program is held for a reason this build does not know. `From` both ways lives in core, and a test pins that each pair has the same wire word. A reason this build does not know is never written by the sign-in service, and `HoldState::set` refuses `Unrecognised` (carried: E1 m6, N5 (a)). The three existing tests that use `signed_out` as "a word this build does not know" now use a made-up word (`next_reason`). *Cost if wrong:* a renamed word.
3. **A check holds only a runtime where something is assigned (rulings, decision 159).** The design's "What holds" says a `signed_out` check holds; the carried list, the ledger and plan 1's rulings say "for assigned sign-ins". A check sets a hold (`signed_out`, `other_sign_in`) only when the choice is `own_folder` or `secrets`, or the choice is `machine` and a sign-in variable of the program is in effect in `[agent_env]`. An unassigned `machine` row (nothing in effect: the user's own login) still reads `signed_out` and says so, and sets no hold; E1 holds it at the first refused turn (`api_error: no_credential` is read as a refusal: `claude_parser::refusal_of`, `RunWatch::failed`, decision 141). Why: a false `signed_out` (a locked Keychain, `auth status` failing, a way Claude Code signs in that the check cannot see) would hold a working runtime with a reason Try again never lifts. **Cost: one refused turn per start in flight** (with a queue limit of N, up to N intents pass `admit_start` before the first refusal ends). Existing tests that make a check answer `signed_out` before a turn run on `machine` with nothing in effect, so they hold nothing and keep passing. **A check-made hold does not outlive the assignment (W6):** when nothing is assigned any more (the choice went back to `machine`, or the variable is gone), Task 10 lifts it whatever the check found. *Cost if wrong:* an unassigned, signed-out runtime spends one intent per start in flight.
4. **The hold remembers where it came from (ruling 5, amended by decision 161).** `under` is `<origin>:<digest>`: `check:` or `turn:`, then the SHA-256 (hex) of the choice and, per assigned sign-in variable sorted by name, its name and origin as A1's overview shows them. An origin is a pointer: an environment variable's name, a file's place, a command's program **and its number of arguments, never their text** (`SecretOrigin::Command { program, args: usize }` holds only the count), a provider reference. So editing a command pointer's arguments (same count) leaves a turn's hold until "Check now". "The assignment changes" means the digest part differs; **a hold whose `under` is `None` (E1's own, set with no service connected) never counts as a changed digest**, so an interval check never lifts it (Task 10 pins it). One pair of functions builds and parses `under` (Task 4), never a string compared elsewhere. `HoldRecord`'s `Debug` is written by hand and prints `under: Some(..)` (carried: E1 M8). No new secrets-service method. *Cost if wrong:* one needless "Check now" after editing a command pointer's arguments.
5. **Hold and row sentences, and those that said "Workspace".** `hold_sentence(program, reason, owned)` takes whether the hold is this plan's (`under` is `Some`): E1's `refused` sentence stays for a hold E1 set alone (it points at Settings, Agent defaults, where Try again is today); this plan's `refused` is the design's. The five other new reasons use the design's sentences exactly (Task 1 quotes them). Every design sentence that says "Workspace" is written for the daemon as plan 1's Decision 8 rules (listed with each task): `This daemon's own PROGRAM folder has no login yet.`; `Claude Code, run as the agents, uses another configuration folder than this daemon's own.`; `agy keeps its login for the whole user, so a daemon cannot have an agy sign-in folder of its own. Give it a Gemini API key (GEMINI_API_KEY) instead.`; `Only this daemon's own sign-in folder can be signed out from here.`; `This daemon's sign-in folder could not be made.`. The app writes the word Workspace in its own text (plan 3); `Assigned: this Workspace's own PROGRAM folder` is the app's line, not the daemon's. **The hold sentences name a Sign-ins screen plan 3 builds; plans 2 and 3 merge together** (ruling 2, decision 161). *Cost if wrong:* a sentence reworded in one function.
6. **One watch, two reactions, in a fixed order.** `RunWatch` (E1) keeps the category of a refusal (not a bool) and the other readings; the turn's end derives E1's `RunEnd` and this plan's `TurnSignal` from the same watch, before the agent's reservation is released and before the scheduler can wake: first `programs.record_run` (E1), then `note_turn` (this plan), so the more specific reason (`account_on_hold`, `organization`, `other_sign_in`, with `under`) is the last word. `note_turn` only stores and sets the hold (no `rows()`, no publish); the service's loop publishes after the reservation is released (it is poked). To keep E1's reaction from downgrading a hold this plan set, `ended_while_held(Refused)` follows one rule (decision 161, on `main`'s code `program_hold.rs` 245-261): it changes every hold except this plan's own reasons (`account_on_hold`, `organization`, `signed_out`, `other_sign_in`, `gone`) and an untimed `refused`, so `limit`, `failing`, `unrecognised` and a timed `refused`, exactly `main`'s rule minus this plan's reasons (Task 2 pins it, the `unrecognised` case included). **An untimed `unrecognised` hold** (a newer daemon's word) is ended, as on `main`, by its own time (it probes, and a probe's answer lifts it), by a known reason set over it (this plan's `set_hold_if` does, `gone` included), or by the newer daemon that wrote it; with no run and nothing set over it, it stays until that newer daemon runs again. This plan never lifts one. A polish pass has no stream: its signal is `refused` (a structured `Refused`) or completed, with no key source. *Cost if wrong:* a reason shown as `refused` where `account_on_hold` was meant.
7. **`gone` has no window, and is a hold, not an environment error (decision 161).** The hold arrives after `secrets_updated` (two seconds, at most every 30), so a message sent in between would run under the machine's sign-in, the design's anti-goal. `AgentEnvSource` gains a defaulted `agent_env_checked(program, skip) -> Result<AgentEnv, EnvRefusal>` (`EnvRefusal::{Unresolved(String), Held(String)}`; the default wraps `agent_env_for`'s `Err` as `Unresolved`, so no existing source changes). The sign-in service overrides it: with the choice `secrets` and none of the program's sign-in variables in `[agent_env]` it sets the `gone` hold (through `set_hold_if`, **keeping E1's `limit` or `failing`**, ruling 6) and answers `Held(the gone sentence)`. `AgentService` calls `agent_env_checked` everywhere it called `agent_env_for`; `Held` becomes `ServiceError::ProgramHeld` (409 `program_held`, the design's code for a hold, never `agent_env_unresolved`), and `launch_agent` maps it to `IntentError::ProgramHeld` by its kind, never by asking `admit` again (which answers `Free` while a program probes), so the intent stays Queued. M1's second look is not here: it is `fix/start-admits-again`. *Cost if wrong:* one start past a hold.
8. **A row's state is the worse of its check and its hold.** `agents.hold` is read from E1's hold of the program and the row's state becomes at least the hold's (`refused`, `account_on_hold`, `organization` read `refused`; `signed_out` and `gone` read `signed_out`; `other_sign_in` reads `other_sign_in`; `limit`, `failing`, an unrecognised word change nothing). So an interval check that finds `signed_in` while a turn's refusal stands leaves the row `refused` (decision 158 (c)). **The row's sentence is the design's for its state** when a check or a turn of this run made it; **when the row is made from the hold alone** (after a restart, `last_turn` being memory only), it is the hold's design sentence (`hold_sentence(program, reason, true)`; for a turn's `other_sign_in` that is `NAME runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now.`, the one design text that fits without SOURCE). *Cost if wrong:* a sentence.
9. **The assign route is one step with the sessions (decision 161).** Changing to or from `own_folder` forgets the CLI session id of every open host agent of that program and is refused while a turn of that program is in flight or a start of it is under way (409 `turn_in_progress`). The sign-in service must not hold the agent service (design), so the route passes a small trait (`AgentSessions`, Task 11). The agent service answers it with `quiet_program(program)`: it closes the program's **start gate** (every intent start and polish pass holds the gate's shared side from before it resolves its environment until it has ended, so none resolves under the old record and runs under the new, and no save-failure `discard_agent` meets a quiet reservation; `quiet` refuses while one is in flight, and a start meeting a closed gate waits), then reserves every open host agent of the program with a new `Slot::SignInChange` (a message to it answers `TurnInProgress`; it does not count as a turn in `running_agent_count` or `turn_in_flight`), refusing at once, taking none, if one is taken. Release happens only after the record is saved and the sessions forgotten. A change of label or date alone forgets nothing and refuses nothing. **Known gap, a save's length:** an agent made by `POST /v1/agents` after `quiet` listed the open agents and messaged before the save runs one turn under the old record, and fails once on its next resume. *Cost if wrong:* a turn under the old sign-in or a session kept that cannot resume (the next message of that agent fails once).
10. **The `run` lines' `env` is the daemon's own folder only.** `sign_in.env` and `sign_out.env` carry `{"CLAUDE_CONFIG_DIR": "<home>/claude-config"}` (Codex: `CODEX_HOME`, and `-c cli_auth_credentials_store=file` in `run`) for `own_folder` only, from the path the daemon made. A folder variable behind an `[agent_env]` pointer is a resolved value and never goes on the wire: with `secrets` the lines carry no `env` (carried: plan 1's I1 follow-up).
11. **Which credential names are signed in how.** `HowToSignIn` follows the one list the check reads (plan 1, decision 158 (a)): a provider switch → `secrets`; else `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN` (first named) → `token`; else, new here, any of `ANTHROPIC_PROFILE`, `ANTHROPIC_FEDERATION_RULE_ID`, `ANTHROPIC_IDENTITY_TOKEN_FILE`, `CLAUDE_CODE_OAUTH_REFRESH_TOKEN` (credentials Claude Code resolves with its own flow, ranked above its stored login) → `secrets` with no `help` and no sign-out, and the expected `authMethod` is `any`; `AWS_BEARER_TOKEN_BEDROCK`, `ANTHROPIC_AWS_API_KEY` and the two Foundry names do nothing without a provider switch and read as none of the above; else `run`. With `own_folder` the expected method is `claude.ai` whatever else is in effect, so a token added by hand reads `other_sign_in` (design). *Cost if wrong:* a row's `how`.
12. **Where agy's and Codex's parts go (ruling 3, decision 161).**

    | Piece | Placed |
    | --- | --- |
    | The record, the label and date, the assignment route (`machine`, `own_folder`, `secrets`), the own folder `codex-home` made 0700, `own_folder_not_offered` for agy | **This plan** (Tasks 4, 11): they run nothing |
    | `agent_env_checked` adding `CODEX_HOME`, and `gone`, for either program | **This plan** (Task 7): the same code as Claude Code's, tested with the rules of the embedded `codex.toml` and a stand-in source |
    | Codex's and agy's rows: choice, variables, folder, `run` lines with `env` and `-c cli_auth_credentials_store=file`, hold and the worse-of rule | **This plan** (Task 6): data only; their row still says `This daemon cannot run Codex yet.` while `can_run` is false, whatever its hold says (every reason; the hold stays on the row) |
    | `gone` on their rows | **This plan**: reconciled on `secrets_updated` and after a `PUT` for every agents row, though their rows are never checked (Task 10) |
    | `PUT` for a program the daemon cannot run | accepted (it only keeps the record and makes the folder) |
    | The sign-out of Codex or agy | **refused with E1's 409 `program_unavailable`** until A2 plan 4; `by_daemon` is `false` for Codex's `sign_out` until then |
    | `codex login status` and agy's `/usage` checks, their refusal readings, `ran`, their sentences, agy's variant of the `refused` sentence, `logout` with `-c …=file`, the `auth` branches of the stand-ins | **A2 plan 4**, after E1 plans 5 and 7 |
    | Real runs C1 to C6 (Codex), agy's signed-out `/usage` | parked / A2 plan 4 |

    *Cost if wrong:* A2 plan 4 adds two checks and two readings; nothing here changes.
13. **Real runs: both readings hold, by switches (decisions 161 and 164).** **Real runs R3, R4 and R6 are made** (`recordings/claude/R3-FINDINGS.md`, `R4-R6-FINDINGS.md`). R6: under the daemon's own folder a subscription login reports `apiKeySource: none`, so another source there means another credential was used: an `Other` reading of a turn's `apiKeySource` under `own_folder` holds `other_sign_in` (one field of the service's options, `hold_on_other_key_under_own_folder`, default **`true`**, Task 9). R3: Claude Code prints `configDirectory` exactly as given, so a `configDirectory` that RESOLVES (canonical paths on both sides, so a link or a slash compares equal) to a folder other than the own folder means another folder was used and reads `other_sign_in` and holds (one field of the same options, `hold_on_other_folder`, default `true`, Task 5; false reads `unknown` and holds nothing); a path that does not resolve is a failed read, not another folder, and reads `unknown` either way; an answer with no `configDirectory` is not compared. `auth status` writes a `backups` folder into the own folder: Claude Code's to write; the daemon never reads or removes it. R4 is made too, so the merge hold is lifted (status note). Each switch is a field of `SignInOptions` (in `sign_ins/mod.rs`, created in Task 5; the service gets it through `with_options`, the default when that is not called; it reaches `check_claude` through `check`'s argument; Task 9 reads the R6 switch from the service's copy; `Default` holds on both: both switches true), not a constant and not a `#[cfg(test)]` override, which an integration test cannot see: so a test runs both sides. *Cost if wrong:* a working runtime held for a reading that was not another sign-in (a switch is flipped).
14. **Carried items, placed.** Filling `agents.hold` from E1's hold and setting and lifting it: Tasks 6, 9, 10 (first, as ruled: Task 6 reads the hold before anything sets one). M5 (a plugin row checked by A1 alone backs off and logs): Task 10. M6 (re-check agents rows on `programs_updated` and an agent provider's `plugin_updated`, no loop): Task 10. The organization's real spelling: R3 part 2 settled it, Claude Code prints the organization as `orgName` (and the account as `email`), so Task 5 reads `orgName` alone (`organization`, the SDK's and the design's spelling, is never printed and is not read). The `run` line's `env`: Decision 10, Task 6. Profile, federation and the other names: Decision 11, Task 5. N5 (a) two enums: Decision 2, Task 1. N5 (b) `set` compares `probing`: Task 2. N5 (c) `DaemonSources` is built after `with_holds`: it already is (`main.rs`); Task 7's test pins that the service sets a hold in the store. E1 M1: **leaves this plan** (`fix/start-admits-again`); Decision 7 keeps the `agent_env` case. E1 M8: Decision 4, Task 2. E1 m6: Task 2. E1's parked items: Task 2 (the `under` pin, the unbelieved limit). The upgrade (`machine` for every program, a version 1 record read as Claude Code's, which nothing ever wrote): Task 4.

### Where this plan meets B4 plan 2 (`feat/agent-isolation`, read as `docs/superpowers/plans/2026-12-06-the-container-agent.md`)

| Place | What this plan does | What the merge must keep (a merge note, a test each, in whichever branch merges second) |
| --- | --- | --- |
| `AgentEnvSource` | The sign-in service implements it (`agent_env`, `agent_env_except`, `agent_env_for`, `agent_env_checked`) and adds a defaulted `note_turn`. | (a) B4 adds a defaulted `container_git` (default `Ok(None)`) to the same trait. **The sign-in service must delegate `container_git` to the secrets service**, or the push credential silently vanishes the day the source is swapped. Test: `container_git_reaches_the_container_through_the_sign_in_service`. B4's `container_env_for` resolves `agent_env` through the same seam: it calls `agent_env_checked` too. |
| The own folder | `agent_env_checked(claude_code)` with `own_folder` answers `CLAUDE_CONFIG_DIR=<home>/claude-config`, a path on the daemon's machine. | (b) B4's `container_env` passes every given variable of the rule to `-e`, the folder included: **it must drop the program's folder variable** (a host path). A container agent under `own_folder` is then refused `container_sign_in_needs_token`: intended. Test: a container turn's `-e` list holds no `CLAUDE_CONFIG_DIR`. |
| The hold | The hold is per program and per daemon. | (d) B4's container message and start paths **call E1's `admit`** (B4's S21, open in the ledger). Test: a held program refuses a container message (`program_held`) and a container start waits. |
| Sessions | `quiet_program` (Task 11) reserves and forgets the sessions of every open host agent of the program. | (c) A container agent's session lives in its own `home` volume: `quiet_program` **skips container agents** (`Agent.isolation`, B4's column): the one query `Store::open_agents_of(program)` filters on it. Test: a container agent keeps its session id. |
| `RunWatch`, `drive_turn`, `TurnRequest` | Task 8 adds readings to `RunWatch` and one arm to `drive_turn`'s event match; the `note_turn` call is in `run_turn`. | B4 adds `place` to `TurnRequest` and a container branch to `drive_turn`'s caller; the arm and the call stay. A container turn's stream carries the same readings, so `note_turn` reads it the same. |
| `child_env.rs`, `secrets/agent_env.rs`, `fake-claude` | Task 12 adds `run_auth_command` beside `run_status` (this plan's module) and the `auth logout` controls; `agent_env.rs` gains `agent_env_checked` and `note_turn` (defaulted); `fake-claude` gains B4's exact guard line (if absent). | B4 adds `ContainerEnv` to `child_env.rs`, `container_git` to `agent_env.rs` and the guard line to `fake-claude`: mechanical; the guard stays within the first five lines. |

## Review Focus

1. **A turn that runs under another sign-in than the one assigned.** A `secrets` choice whose pointer was removed: the next message is refused with the `gone` sentence in the window before any check (409 `program_held`), then by the hold; `own_folder` whose folder is made before the choice is kept; an `own_folder` assignment with a token written by hand reads `other_sign_in`; a start in flight when the folder changes never runs under the old record. Pinned by Task 7's `a_removed_pointer_refuses_the_next_message_with_the_gone_sentence_before_any_check` and `an_own_folder_agent_gets_its_folder_and_never_the_daemons_own_variables`, Task 5's `a_token_beside_an_own_folder_reads_other_sign_in`, and Task 11's `a_folder_change_is_refused_while_a_start_is_in_flight_and_the_next_start_runs_under_the_folder`. The two-daemon proof is plan 3's first task (appendix).
2. **A working runtime held, or a hold lifted wrongly.** An unassigned `machine` row that reads `signed_out` holds nothing; a check-made hold ends with the assignment; an interval check never lifts a turn's refusal or E1's own; Try again never lifts `signed_out`, `other_sign_in` or `gone`; `auth status` saying `signed_in` never lifts a hold E1 set for a `limit`. Pinned by Task 10's `the_rule_table_in_every_cell` and `an_interval_check_never_lifts_a_turns_refusal_or_e1s_own_but_a_persons_check_does`, and Task 2's `try_again_lifts_what_the_design_says_it_lifts`.
3. **A race or a loop in the hold.** Two reactions to one refused turn in a fixed order, no downgrade, no re-hold of a probing program, no `programs_updated` loop from this plan's own `set_hold_if` and `lift_hold_if`. Pinned by Task 2's `a_refused_run_under_another_sign_in_hold_changes_nothing` and `setting_the_same_hold_during_a_probe_leaves_it_probing`, Task 9's `a_refusal_sets_the_more_specific_reason_last` and Task 10's `a_hold_this_service_sets_does_not_start_a_loop_of_rechecks`.
4. **A leak.** The folder, the label, the digest and the account are in no log line, event, error or `Debug`; the `run` lines' `env` carries only the daemon's own folder; the account values are in `GET /v1/sign-ins` and nowhere else. Pinned by Task 1's `an_agents_row_prints_no_label_or_folder`, Task 4's `a_label_is_never_printed`, Task 6's `an_own_folder_row_shows_the_daemons_folder_in_its_lines_and_a_pointer_to_one_never`, and plan 3's `nothing_a_check_a_turn_or_a_sign_out_printed_leaves_the_daemon` (appendix).
5. **Changing the folder under a running agent.** Refused while a turn runs or a start is under way, and forgets nothing; forgets every open host agent's session when it goes through; one step with the save. Pinned by Task 11's `changing_to_own_folder_is_refused_while_a_turn_runs_and_forgets_nothing`, `changing_to_own_folder_forgets_every_open_agents_session_and_keeps_its_chat` and `a_failed_save_forgets_nothing`.

---

### Task 1: The wire: the hold's reasons, the assignment request, and the sentences

The words every later task uses, on the wire once, with `PROTOCOL`. The design's five new hold sentences are written here, in the two-argument form, so every exhaustive match compiles; Task 2 adds `owned`.

**Files:**
- Modify: `crates/core/src/program.rs` (`HoldReason`: five variants, `lifted_by_try_again`, `is_sign_in`, `word`; its test that uses `signed_out` as an unknown word becomes `next_reason`)
- Modify: `crates/core/src/sign_ins.rs` (`SignInHoldReason::Unrecognised`; `SignInAgentsRequest`; the two `From` impls; `AgentsSignIn`'s `Debug` by hand; docs of `hold`, `last_turn` and `SignedIn` corrected where plan 2 makes them untrue)
- Modify: `crates/core/src/lib.rs` (`PROTOCOL` and its history line)
- Modify: `crates/server/src/program_hold.rs` (`hold_sentence`'s match: five arms, the design's sentences)
- Modify: `crates/server/src/store/program_holds.rs` and `crates/server/tests/program_holds.rs` (their `signed_out`-as-unknown tests, `write_newer_hold` and its assertion, use `next_reason`)
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`: one line, `SignInAgentsRequest`, in name order; nothing is counted)
- Modify: `crates/core/src/schema_helpers.rs` (`opt_string`: `{"type": ["string", "null"]}`, beside `opt_u32`, which `SignInSettingsRequest` uses)
- Regenerated: `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`
- Test: `crates/core/src/program.rs`, `crates/core/src/sign_ins.rs`, `crates/server/src/program_hold.rs`

**Interfaces:**
- Consumes: `smithagents_core::agent::AgentProgram`, `sign_ins::SignInChoice`, `schema_helpers`.
- Produces:
  ```rust
  // smithagents_core::program
  #[serde(rename_all = "snake_case")]
  pub enum HoldReason {
      Limit, Refused, Failing,
      AccountOnHold, Organization, SignedOut, OtherSignIn, Gone,
      #[serde(other)] Unrecognised,
  }
  impl HoldReason {
      pub fn lifted_by_try_again(self) -> bool; // Limit, Refused, Failing, AccountOnHold, Organization: true
      pub fn is_sign_in(self) -> bool;          // Refused, AccountOnHold, Organization, SignedOut, OtherSignIn, Gone: true
      pub fn word(self) -> &'static str;        // the wire word
  }
  // smithagents_core::sign_ins
  pub enum SignInHoldReason { Refused, AccountOnHold, Organization, SignedOut, OtherSignIn, Gone, Limit, Failing, #[serde(other)] Unrecognised }
  impl From<SignInHoldReason> for HoldReason { … }   // total, both ways
  impl From<HoldReason> for SignInHoldReason { … }
  /// The body of PUT /v1/sign-ins/agents/{program}. Every member is present; label and
  /// assigned_on are null for "none" and "keep".
  #[derive(Deserialize, Serialize, JsonSchema)]
  #[serde(deny_unknown_fields)]
  pub struct SignInAgentsRequest {
      pub choice: SignInChoice,
      #[serde(deserialize_with = "Option::deserialize")]
      #[schemars(required, schema_with = "crate::schema_helpers::opt_string")] pub label: Option<String>,
      #[serde(deserialize_with = "Option::deserialize")]
      #[schemars(required, schema_with = "crate::schema_helpers::opt_string")] pub assigned_on: Option<String>, // text: a bad date is `invalid_date`, not `bad_request`
  }
  ```
  (`SignInSettingsRequest` is the model for the two `schemars` attributes; without them the schema marks both members optional. `assigned_on` uses `opt_string`, not `opt_date`: it is text on the wire, so that a bad date is `invalid_date`, not `bad_request`.) Both hold enums keep `Copy`, `Eq`, the schema derive; `SignInAgentsRequest` and `AgentsSignIn` write `Debug` by hand: `label` and `folder` print `..`.

  **The five sentences** (`NAME` is `program.name()`; the design's, exactly; `hold_sentence(program, reason)` returns them; `refused` keeps E1's today):
  | Reason | Sentence |
  | --- | --- |
  | `account_on_hold` | `the agents' Claude Code account is on hold, so its agents wait. When it is restored, Check now in Sign-ins.` |
  | `organization` | `the agents' Claude Code sign-in is not allowed by its organization, so its agents wait. Assign another in Sign-ins.` |
  | `signed_out` | `NAME is signed out, so its agents wait. Sign in (Sign-ins shows how), then Check now.` |
  | `other_sign_in` | `NAME runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now.` |
  | `gone` | `the sign-in assigned to NAME is gone from Secrets, so its agents wait. Assign one again in Sign-ins, or choose the machine's own sign-in there.` |

- [ ] **Step 1: Write the failing tests** (`crates/core/src/program.rs`, `mod tests`; `crates/core/src/sign_ins.rs`, `mod tests`; `crates/server/src/program_hold.rs`, `mod tests`)

  ```rust
  #[test]
  fn each_reason_has_one_wire_word_in_both_enums() {
      use crate::sign_ins::SignInHoldReason as S;
      for (program, sign_in, word) in [
          (HoldReason::Limit, S::Limit, "limit"), (HoldReason::Refused, S::Refused, "refused"),
          (HoldReason::Failing, S::Failing, "failing"),
          (HoldReason::AccountOnHold, S::AccountOnHold, "account_on_hold"),
          (HoldReason::Organization, S::Organization, "organization"),
          (HoldReason::SignedOut, S::SignedOut, "signed_out"),
          (HoldReason::OtherSignIn, S::OtherSignIn, "other_sign_in"),
          (HoldReason::Gone, S::Gone, "gone"), (HoldReason::Unrecognised, S::Unrecognised, "unrecognised"),
      ] {
          assert_eq!(serde_json::to_value(program).unwrap(), serde_json::json!(word));
          assert_eq!(serde_json::to_value(sign_in).unwrap(), serde_json::json!(word));
          assert_eq!(program.word(), word);
          assert_eq!(HoldReason::from(sign_in), program);
          assert_eq!(S::from(program), sign_in);
      }
      // A word a newer build writes reads as `Unrecognised` in both.
      assert_eq!(serde_json::from_str::<HoldReason>("\"next_reason\"").unwrap(), HoldReason::Unrecognised);
      assert_eq!(serde_json::from_str::<S>("\"next_reason\"").unwrap(), S::Unrecognised);
  }

  #[test]
  fn try_again_lifts_what_the_design_says_it_lifts_and_a_sign_in_reason_says_so() {
      use HoldReason::*;
      assert_eq!([Limit, Refused, Failing, AccountOnHold, Organization].map(HoldReason::lifted_by_try_again), [true; 5]);
      assert_eq!([SignedOut, OtherSignIn, Gone, Unrecognised].map(HoldReason::lifted_by_try_again), [false; 4]);
      assert_eq!([Limit, Failing, Unrecognised].map(HoldReason::is_sign_in), [false; 3]);
      assert_eq!([Refused, AccountOnHold, Organization, SignedOut, OtherSignIn, Gone].map(HoldReason::is_sign_in), [true; 6]);
  }

  #[test]
  fn the_assign_body_names_every_member_and_refuses_the_rest() {
      let ok: SignInAgentsRequest = serde_json::from_value(json!({"choice": "own_folder", "label": "Max (personal)", "assigned_on": null})).unwrap();
      assert_eq!((ok.choice, ok.label.as_deref(), ok.assigned_on), (SignInChoice::OwnFolder, Some("Max (personal)"), None));
      for bad in [json!({"choice": "own_folder", "label": null}), json!({"label": null, "assigned_on": null}),
                  json!({"choice": "own_folder", "label": null, "assigned_on": null, "extra": 1}),
                  json!({"choice": "folder", "label": null, "assigned_on": null})] {
          assert!(serde_json::from_value::<SignInAgentsRequest>(bad).is_err());
      }
      assert!(!format!("{ok:?}").contains("Max (personal)"));
  }

  #[test]
  fn an_agents_row_prints_no_label_or_folder() {
      let row = AgentsSignIn { label: Some("Max (personal)".into()), folder: Some("/path/to/home/claude-config".into()), ..a_default_agents_row() };
      let shown = format!("{row:?}");
      assert!(!shown.contains("Max") && !shown.contains("/path/to"), "{shown}");
  }

  // program_hold.rs, mod tests
  #[test]
  fn the_new_reasons_have_the_designs_sentences_and_refused_keeps_e1s() {
      let p = AgentProgram::ClaudeCode;
      assert_eq!(hold_sentence(p, HoldReason::Gone),
          "the sign-in assigned to Claude Code is gone from Secrets, so its agents wait. Assign one again in Sign-ins, or choose the machine's own sign-in there.");
      assert_eq!(hold_sentence(p, HoldReason::SignedOut),
          "Claude Code is signed out, so its agents wait. Sign in (Sign-ins shows how), then Check now.");
      assert_eq!(hold_sentence(p, HoldReason::AccountOnHold),
          "the agents' Claude Code account is on hold, so its agents wait. When it is restored, Check now in Sign-ins.");
      assert_eq!(hold_sentence(p, HoldReason::Organization),
          "the agents' Claude Code sign-in is not allowed by its organization, so its agents wait. Assign another in Sign-ins.");
      assert_eq!(hold_sentence(p, HoldReason::OtherSignIn),
          "Claude Code runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now.");
      assert!(hold_sentence(p, HoldReason::Refused).contains("press Try again in Settings, Agent defaults"));
  }
  ```
- [ ] **Step 2: Run them to see them fail** (`cargo test -p smithagents-core`): they do not compile.
- [ ] **Step 3: Implement** the types, impls and sentences above. `PROTOCOL`: `N: sign-in assignment: PUT /v1/sign-ins/agents/{program}, POST /v1/sign-ins/agents/{program}/sign-out, and a program hold's reasons account_on_hold, organization, signed_out, other_sign_in and gone.` where `N` is `main`'s number plus one. Read the docs of `SignedIn`, `hold`, `last_turn` and the other states in `crates/core/src/sign_ins.rs` and correct any that says plan 2 does not set them. Run `cargo run -p contractgen -- generate`, then `-- check` (exit 0).
- [ ] **Step 4: Run the tests to see them pass** (`cargo test -p smithagents-core -p contractgen`, then, as separate runs because `cargo test` takes one test-name filter, `cargo test -p smithagents-server --lib program_hold`, `cargo test -p smithagents-server --lib store` and `cargo test -p smithagents-server --test program_holds`, then `--test api health_reports_wire_schema_hash`). If a crate that matches `HoldReason` or `SignInHoldReason` exhaustively fails to compile (`cargo build --workspace --all-targets` lists them), give each a real arm: a reason is never silently grouped.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(core): the hold's sign-in reasons and the assignment request`.

---

### Task 2: E1's hold, ready for a second setter: `owned`, `Debug`, `set`, `ended_while_held`

The sentences' `owned` form, the two corrections the reviews asked for, and E1's parked items pinned. No new method on `ProgramService` (Task 3).

**Files:**
- Modify: `crates/server/src/program_hold.rs` (`hold_sentence(program, reason, owned)`; `HoldRecord`'s `Debug` by hand and `owned()`; `HoldState::set` and `ended_while_held`)
- Modify: `crates/server/src/programs.rs` (`admit` and the status read `owned`; `set_hold` given `Unrecognised` is a no-op: no write, no publish)
- Modify: `crates/server/src/service/error.rs` (`refusal_sentence`'s `ProbeBusy` arm passes `false`)
- Modify every caller of the two-argument `hold_sentence`, each passing `false` (E1's own sentence): `crates/server/src/api/tests.rs`, `crates/server/src/intents/tests.rs`, `crates/server/src/service/tests.rs`, `crates/server/tests/api.rs`, `crates/server/tests/program_holds.rs` (including `contains("this runtime")`, which holds only for E1's own sentence), `program_hold.rs`'s tests
- Modify the three existing tests of `set(Unrecognised)` (`program_hold.rs`, `tests/program_holds.rs`, `tests/api.rs`): each now stores a newer word through the store (as `write_newer_hold` does) and asserts that Try again leaves it
- Test: `crates/server/src/program_hold.rs`, `crates/server/tests/program_holds.rs`

**Interfaces:**
- Consumes: Task 1's `HoldReason` and sentences; `HoldState`, `HoldRecord`, `ProgramService::{set_hold, admit}`.
- Produces:
  ```rust
  pub fn hold_sentence(program: AgentProgram, reason: HoldReason, owned: bool) -> String;
  // owned false (E1's own hold, `under` None): `refused` is E1's sentence; owned true: refused is
  // `NAME refused the agents' sign-in, so its agents wait. Sign it in again, then Check now in Sign-ins.`
  // The other reasons ignore `owned`.
  impl HoldRecord { pub fn owned(&self) -> bool; }          // under.is_some()
  impl fmt::Debug for HoldRecord { … }                      // under prints as `Some(..)` or `None`
  // HoldState::set(reason, until, under, now) -> bool:
  //   Unrecognised: false, nothing changes.
  //   The same reason, until and under as the hold already has: false, even while it probes
  //   (a probe is a person's Try again; a re-set must not turn it back into a plain hold).
  // HoldState::ended_while_held(Refused): `main`'s rule minus this plan's reasons: changes every hold except
  //   AccountOnHold, Organization, SignedOut, OtherSignIn, Gone and an untimed Refused; so Limit, Failing,
  //   Unrecognised and a timed Refused still become `refused`.
  ```

- [ ] **Step 1: Write the failing tests** (`program_hold.rs`, `mod tests`; the builder writes the helpers `held_limit(now)`, `a_record()` and `a_record_with(reason)`, which do not exist, and builds a `HoldState` from a record as `main`'s tests do)

  ```rust
  #[test]
  fn an_owned_refused_has_the_designs_sentence_and_e1s_stays_for_a_hold_with_no_under() {
      let p = AgentProgram::ClaudeCode;
      assert_eq!(hold_sentence(p, HoldReason::Refused, true),
          "Claude Code refused the agents' sign-in, so its agents wait. Sign it in again, then Check now in Sign-ins.");
      assert!(hold_sentence(p, HoldReason::Refused, false).contains("press Try again in Settings, Agent defaults"));
      assert_eq!(hold_sentence(p, HoldReason::Gone, true), hold_sentence(p, HoldReason::Gone, false));
  }

  #[test]
  fn setting_the_same_hold_during_a_probe_leaves_it_probing() {
      let mut state = HoldState::default();
      assert!(state.set(HoldReason::Refused, None, Some("turn:abc".into()), now()));
      assert!(state.try_again(now()));                     // a person's Try again: probing
      assert!(!state.set(HoldReason::Refused, None, Some("turn:abc".into()), now()));
      assert!(state.hold().unwrap().probing);
      assert!(state.set(HoldReason::Refused, None, Some("turn:def".into()), now())); // another under: a new hold
      assert!(!state.hold().unwrap().probing);
  }

  #[test]
  fn a_hold_of_a_word_this_build_does_not_know_is_never_set() {
      let mut state = HoldState::default();
      assert!(!state.set(HoldReason::Unrecognised, None, None, now()));
      assert!(state.hold().is_none());
  }

  #[test]
  fn a_refused_run_under_another_sign_in_hold_changes_nothing() {
      for reason in [HoldReason::Gone, HoldReason::SignedOut, HoldReason::OtherSignIn, HoldReason::AccountOnHold, HoldReason::Organization] {
          let mut state = HoldState::default();
          state.set(reason, None, Some("check:abc".into()), now());
          assert_eq!(state.run_ended(RunEnd::Refused, now()), Change::Nothing);
          assert_eq!(state.hold().unwrap().reason, reason);
      }
      let mut limit = held_limit(now());                   // E1's own: still becomes `refused`
      assert_eq!(limit.run_ended(RunEnd::Refused, now()), Change::Held);
      assert_eq!(limit.hold().unwrap().reason, HoldReason::Refused);
      // A newer daemon's word (built from a stored record, as `main`'s tests do: `set` refuses it) is E1's too.
      let mut newer = HoldState::load(Some(a_record_with(HoldReason::Unrecognised)), now())     // untimed: a record whose `until` has passed would load probing;
      assert_eq!(newer.run_ended(RunEnd::Refused, now()), Change::Held);
      assert_eq!(newer.hold().unwrap().reason, HoldReason::Refused);
  }

  #[test]
  fn a_hold_prints_its_under_as_some_and_never_its_text() {
      let record = HoldRecord { under: Some("check:5ecret-digest".into()), ..a_record() };
      let shown = format!("{record:?}");
      assert!(shown.contains("under: Some(..)") && !shown.contains("5ecret-digest"), "{shown}");
  }

  // E1's two parked items. The first passes on `main` already (`..old`): it is a pin of E1's behaviour,
  // not a fix. The second pins E1's Decision 9: a rate-limit answer means the sign-in was accepted.
  #[test]
  fn under_survives_a_probe_re_hold() {
      let mut state = HoldState::default();
      state.set(HoldReason::Refused, None, Some("turn:abc".into()), now());
      state.try_again(now());
      state.run_ended(RunEnd::Refused, now());                 // the probe fails: held again
      assert_eq!(state.hold().unwrap().under.as_deref(), Some("turn:abc"));
  }
  #[test]
  fn an_unbelieved_limit_while_probing_holds_limit_again_and_keeps_under() {
      let mut state = HoldState::default();
      state.set(HoldReason::Refused, None, Some("turn:abc".into()), now());
      state.try_again(now());
      state.run_ended(RunEnd::Limit { resets_at: None }, now());
      let hold = state.hold().unwrap();
      assert_eq!((hold.reason, hold.probing, hold.backoff_mins), (HoldReason::Limit, false, 30));
      assert_eq!(hold.until, Some(now() + chrono::Duration::minutes(30)));
      assert_eq!(hold.under.as_deref(), Some("turn:abc"));
  }
  ```
  `crates/server/tests/program_holds.rs`: `try_again_lifts_what_the_design_says_it_lifts` (a service with stored holds: `account_on_hold` and `organization` are lifted; `signed_out`, `other_sign_in`, `gone` and a stored `next_reason` are not: `try_again` returns the status with the hold still there and publishes nothing).
- [ ] **Step 2: Run them to see them fail** (`cargo test -p smithagents-server --lib program_hold` and `--test program_holds`); the two pins pass at once, which the report says.
- [ ] **Step 3: Implement.** `hold_sentence`'s callers pass `hold.owned()` (`ProgramService::admit`, the status's message); every other caller passes `false`.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): the program hold is safe for a second setter`.

---

### Task 3: A compare-and-set and a compare-and-lift on E1's hold

**Files:**
- Modify: `crates/server/src/programs.rs` (`hold_record`, `lift_hold_if`, `set_hold_if`)
- Test: `crates/server/tests/program_holds.rs`

**Interfaces:**
- Consumes: Task 2's `HoldState`, `HoldRecord::owned`; `ProgramService::{set_hold, lift_hold}`.
- Produces:
  ```rust
  impl ProgramService {
      /// The program's hold as the store keeps it, `under` included.
      pub fn hold_record(&self, program: AgentProgram) -> Option<HoldRecord>;
      /// Under the write lock (`matches` runs under it and must not call the `ProgramService`): lifts `program`'s hold when `matches` says the record in place is the one the
      /// caller read. false when there is none or it does not match. Publishes `programs_updated` once when
      /// it lifts. A committed probe claim stays (decision 144).
      /// # Errors
      /// The store's, when the row cannot be removed; the hold stands then.
      pub async fn lift_hold_if(&self, program: AgentProgram, matches: impl FnOnce(&HoldRecord) -> bool) -> Result<bool, StoreError>;
      /// Under the same lock: sets the hold (as `set_hold` does, with `HoldState::set`'s rules) only when
      /// `matches` says yes to the record in place (`None` when there is no hold). false when it does not
      /// match or nothing changed. Publishes `programs_updated` once when it sets. `matches` runs under
      /// `holds.write`, which is not re-entrant: it must not call the `ProgramService`.
      /// # Errors
      /// The store's; nothing is set then.
      pub async fn set_hold_if(&self, program: AgentProgram, matches: impl FnOnce(Option<&HoldRecord>) -> bool,
          reason: HoldReason, until: Option<DateTime<Utc>>, under: Option<String>) -> Result<bool, StoreError>;
  }
  ```
  (`set_hold` returns `Result<(), StoreError>` and has no production caller on `main`; the two `_if` methods are what this plan's callers use, so a read-then-write gap never replaces an E1 `limit` set in between.)

- [ ] **Step 1: Write the failing tests** (`tests/program_holds.rs`; the names `Fx`, `fx.programs`, `fx.events()`, `fx.later()`, `fx.store_hold_row` and `fx.count_programs_updated` in the snippets are descriptive: the file has `fixture`, `memory_fixture`, the field `service`, `updates()` and `stored_row`, which the builder uses, adding `later()` and the counting helper)

  ```rust
  #[tokio::test]
  async fn lift_hold_if_lifts_only_the_hold_that_matches() {
      let fx = Fx::start().await;
      fx.programs.set_hold(AgentProgram::ClaudeCode, HoldReason::SignedOut, None, Some("check:d0".into())).await.unwrap();
      let mut events = fx.events();
      assert!(!fx.programs.lift_hold_if(AgentProgram::ClaudeCode, |r| r.reason == HoldReason::Refused).await.unwrap());
      assert!(events.try_recv().is_err(), "nothing published");
      assert!(fx.programs.lift_hold_if(AgentProgram::ClaudeCode, |r| r.reason == HoldReason::SignedOut).await.unwrap());
      assert!(fx.store_hold_row(AgentProgram::ClaudeCode).await.is_none());
      assert_eq!(fx.count_programs_updated(&mut events), 1);
      assert!(!fx.programs.lift_hold_if(AgentProgram::ClaudeCode, |_| true).await.unwrap(), "no hold: false");
  }

  #[tokio::test]
  async fn set_hold_if_does_not_replace_a_hold_that_changed_since_it_was_read() {
      let fx = Fx::start().await;
      fx.programs.set_hold(AgentProgram::ClaudeCode, HoldReason::Limit, Some(fx.later()), None).await.unwrap();
      let set = fx.programs.set_hold_if(AgentProgram::ClaudeCode,
          |held| held.is_none_or(|r| !matches!(r.reason, HoldReason::Limit | HoldReason::Failing)),
          HoldReason::Gone, None, Some("check:d0".into())).await.unwrap();
      assert!(!set);
      assert_eq!(fx.programs.hold_record(AgentProgram::ClaudeCode).unwrap().reason, HoldReason::Limit);
      assert!(fx.programs.set_hold_if(AgentProgram::Codex, |held| held.is_none(), HoldReason::Gone, None, Some("check:d0".into())).await.unwrap());
      assert_eq!(fx.programs.hold_record(AgentProgram::Codex).unwrap().under.as_deref(), Some("check:d0"));
  }

  #[tokio::test]
  async fn the_same_hold_set_twice_publishes_once_and_a_committed_probe_claim_survives_a_lift() {
      // set_hold_if with an identical hold: false the second time, programs_updated once in all;
      // after a person's Try again committed a probe claim, lift_hold_if lifts the hold and the claim stays (decision 144).
  }
  ```
- [ ] **Step 2: Run them to see them fail** (`cargo test -p smithagents-server --test program_holds`).
- [ ] **Step 3: Implement** under the write lock `set_hold` and `lift_hold` already take (extract their bodies into a private function each `_if` method shares).
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): the program hold can be set and lifted only when it is what was read`.

---

### Task 4: The record, the label rules, the digest and the folders

The data every later task keeps or reads. Nothing here runs a program.

**Files:**
- Modify: `crates/server/src/sign_ins/record.rs` (`agents` member, version 1 read as Claude Code's; `Debug` of `SignInsRecord` by hand: `agents` prints its count)
- Create: `crates/server/src/sign_ins/assignment.rs` (`Assignment`, `validate_label`, `validate_date`, the digest, `Origin`)
- Create: `crates/server/src/sign_ins/folders.rs`
- Modify: `crates/server/src/sign_ins/mod.rs` (`pub mod assignment; pub mod folders;`)
- Modify: `crates/server/src/sign_ins/sources.rs` (`DaemonSources::load` calls `upgrade` on what it reads: the legacy hold is given to `ProgramService::set_hold(ClaudeCode, reason, None, None)` first, then the record is saved as version 2; a failure of either is logged by kind and the next start tries again)
- Test: the three files' `mod tests`, `crates/server/tests/sign_ins.rs`

**Interfaces:**
- Consumes: `smithagents_core::sign_ins::SignInChoice`, `AgentProgram`, `SignInRules`/`ProgramSignIn` (`folder`), `SecretOrigin`, sha2.
- Produces:
  ```rust
  // record.rs
  pub struct SignInsRecord {            // plan 1's, plus:
      /// One entry per program word; an entry this build cannot read (or a program it does not
      /// know) is kept as it was and never written over unless that program is assigned.
      #[serde(default)] pub agents: BTreeMap<String, serde_json::Value>,
      …
  }
  impl SignInsRecord {
      pub fn assignment(&self, program: AgentProgram) -> Assignment;               // default: machine
      pub fn set_assignment(&mut self, program: AgentProgram, assignment: &Assignment);
  }
  /// What a version 1 record held: Claude Code's assignment (its `agents` member read flat) and
  /// its hold (`{"reason", "since"}`), if any.
  pub struct Upgraded { pub record: SignInsRecord, pub legacy_hold: Option<(HoldReason, DateTime<Utc>)> }   // Debug by hand: no record text
  pub fn upgrade(record: SignInsRecord) -> Upgraded;   // version 2 and later: unchanged, no hold
  // assignment.rs
  #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct Assignment {
      pub choice: SignInChoice,
      #[serde(default)] pub label: Option<String>,
      #[serde(default)] pub assigned_on: Option<NaiveDate>,
  }
  impl fmt::Debug for Assignment { … }                  // choice and `assigned_on` only: the label prints `..`
  pub enum LabelError { Shape, LooksLikeToken }         // Display: the design's two sentences
  pub fn validate_label(raw: &str) -> Result<Option<String>, LabelError>;   // trims; "" is Shape
  pub fn validate_date(raw: &str, today: NaiveDate) -> Result<NaiveDate, DateError>;
  /// `<origin>:<digest>`. The digest: SHA-256, hex, of the choice's word and each `(name, origin)`
  /// of the program's sign-in variables sorted by name: pointers, never a value. A command's origin
  /// is its program and its number of arguments, never their text.
  pub enum Origin { Check, Turn }
  pub fn digest(choice: SignInChoice, variables: &[(String, SecretOrigin)]) -> String;
  pub fn under(origin: Origin, digest: &str) -> String;
  pub fn parse_under(under: Option<&str>) -> (Origin, Option<&str>);   // None: (Turn, None); unreadable: (Turn, None)
  // folders.rs
  pub fn own_folder(home: &Path, program: AgentProgram) -> Option<PathBuf>;    // claude-config, codex-home; agy None
  /// Makes `path` (and parents) and sets mode 0700 where the system has modes; reads, writes,
  /// copies and removes nothing inside it. Idempotent. A path that exists and is not a folder,
  /// or is a link, is an error.
  pub fn make_own_folder(path: &Path) -> std::io::Result<()>;
  ```
  The label error sentences: `A label is 1 to 60 characters on one line.` and `That looks like a token. A label is a name for the subscription, such as "Max (personal)".`; `DateError`: `The date is YYYY-MM-DD and not after today.`. (A version 1 record was never written by any build; its path is the design's and is kept only so the design's upgrade holds: Decision 14.)

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[test]
  fn a_label_is_one_to_sixty_characters_on_one_line_and_never_a_token() {
      assert_eq!(validate_label("  Max (personal) "), Ok(Some("Max (personal)".into())));
      for bad in ["", "   ", &"a".repeat(61), "two\nlines", "tab\there"] {
          assert_eq!(validate_label(bad), Err(LabelError::Shape), "{bad:?}");
      }
      for bad in ["sk-ant-oat01-abc", "my sk-proj-key", "x sk-svcacct-1", "key AIzaSyA1b2"] {
          assert_eq!(validate_label(bad), Err(LabelError::LooksLikeToken), "{bad:?}");
      }
      assert_eq!(validate_label("Studio AIza1"), Err(LabelError::LooksLikeToken));
      assert_eq!(validate_label("MAIza"), Ok(Some("MAIza".into())));
  }

  #[test]
  fn a_label_is_never_printed() {
      let a = Assignment { choice: SignInChoice::OwnFolder, label: Some("Max (personal)".into()), assigned_on: None };
      assert!(!format!("{a:?}").contains("Max") && format!("{a:?}").contains("OwnFolder"));
      let record: SignInsRecord = serde_json::from_value(json!({"version": 2, "agents": {"claude_code": {"choice": "own_folder", "label": "Max (personal)"}}})).unwrap();
      assert!(!format!("{record:?}").contains("Max"));
      for e in [LabelError::Shape, LabelError::LooksLikeToken] { assert!(!e.to_string().contains("sk-ant")); }
  }

  #[test]
  fn a_date_is_a_day_not_after_today() {
      let today = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
      assert_eq!(validate_date("2026-12-06", today).unwrap(), today);
      for bad in ["2026-12-07", "2026-13-01", "6 Dec", "", "2026-12-06T10:00:00Z"] { assert!(validate_date(bad, today).is_err(), "{bad}"); }
  }

  #[test]
  fn the_digest_follows_the_assignment_and_never_holds_a_value() {
      let origin = |n: &str| SecretOrigin::Env { name: n.into() };
      let token = |o| [("CLAUDE_CODE_OAUTH_TOKEN".to_string(), o)];
      let a = digest(SignInChoice::Secrets, &token(origin("TOKEN_ONE")));
      assert_eq!(a, digest(SignInChoice::Secrets, &token(origin("TOKEN_ONE"))));
      assert_ne!(a, digest(SignInChoice::Secrets, &token(origin("TOKEN_TWO"))));
      assert_ne!(a, digest(SignInChoice::Machine, &token(origin("TOKEN_ONE"))));
      assert_eq!(a.len(), 64);
      assert_eq!(parse_under(Some(&under(Origin::Check, &a))), (Origin::Check, Some(a.as_str())));
      assert_eq!(parse_under(None), (Origin::Turn, None));
      assert_eq!(parse_under(Some("garbled")), (Origin::Turn, None));
      // A command pointer counts by its program and its number of arguments, never their text.
      let cmd = |program: &str, args| SecretOrigin::Command { program: program.into(), args };
      assert_eq!(digest(SignInChoice::Secrets, &token(cmd("vault-read", 2))), digest(SignInChoice::Secrets, &token(cmd("vault-read", 2))));
      assert_ne!(digest(SignInChoice::Secrets, &token(cmd("vault-read", 2))), digest(SignInChoice::Secrets, &token(cmd("vault-read", 3))));
      assert_ne!(digest(SignInChoice::Secrets, &token(cmd("vault-read", 2))), digest(SignInChoice::Secrets, &token(cmd("other-tool", 2))));
  }

  #[test]
  fn a_record_keeps_what_it_cannot_read_and_a_version_1_record_is_claude_codes() {
      let record: SignInsRecord = serde_json::from_value(json!({"version": 2, "interval_mins": 30,
          "agents": {"claude_code": {"choice": "own_folder", "label": "Max (personal)", "assigned_on": "2026-11-29"},
                     "codex": {"choice": "teleport"}, "future": {"x": 1}}})).unwrap();
      assert_eq!(record.assignment(AgentProgram::ClaudeCode).choice, SignInChoice::OwnFolder);
      assert_eq!(record.assignment(AgentProgram::Codex).choice, SignInChoice::Machine);   // unreadable: the default
      let mut again = record.clone();
      again.set_assignment(AgentProgram::Agy, &Assignment { choice: SignInChoice::Secrets, label: None, assigned_on: None });
      let written = serde_json::to_value(&again).unwrap();
      assert_eq!(written["agents"]["codex"], json!({"choice": "teleport"}));   // kept as read
      assert_eq!(written["agents"]["future"], json!({"x": 1}));
      let v1: SignInsRecord = serde_json::from_value(json!({"version": 1, "interval_mins": 15,
          "agents": {"choice": "secrets", "label": "API (work)", "assigned_on": "2026-11-29"},
          "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z"}})).unwrap();
      let up = upgrade(v1);
      assert_eq!(up.record.version, 2);
      assert_eq!(up.record.assignment(AgentProgram::ClaudeCode).choice, SignInChoice::Secrets);
      assert_eq!(up.legacy_hold.map(|(r, _)| r), Some(HoldReason::Refused));
      assert!(up.record.other.get("hold").is_none());
      assert!(!format!("{:?}", upgrade(serde_json::from_value(json!({"version": 1, "agents": {"choice": "secrets", "label": "API (work)"}})).unwrap())).contains("API (work)"));
  }

  #[cfg(unix)]
  #[test]
  fn an_own_folder_is_made_private_and_nothing_inside_it_is_touched() {
      use std::os::unix::fs::PermissionsExt;
      let tmp = tempfile::tempdir().unwrap();
      let path = own_folder(tmp.path(), AgentProgram::Codex).unwrap();
      assert!(path.ends_with("codex-home") && own_folder(tmp.path(), AgentProgram::Agy).is_none());
      make_own_folder(&path).unwrap();
      std::fs::write(path.join("auth.json"), b"stand-in").unwrap();
      std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
      make_own_folder(&path).unwrap();
      assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o700);
      assert_eq!(std::fs::read(path.join("auth.json")).unwrap(), b"stand-in");
      let file = tmp.path().join("claude-config");
      std::fs::write(&file, b"x").unwrap();
      assert!(make_own_folder(&file).is_err());
      let link = tmp.path().join("linked");
      std::os::unix::fs::symlink(&path, &link).unwrap();
      assert!(make_own_folder(&link).is_err());
  }
  ```
  `crates/server/tests/sign_ins.rs`: `a_version_1_record_is_upgraded_at_load_and_its_hold_is_in_the_store` (the settings row is written before the service starts: a version 1 record with a `refused` hold. After the start `settings` holds version 2 with the assignment under `agents.claude_code`, `program_holds` has the `refused` row with `under` `None`, and a second start changes nothing; a store whose `set_hold` fails leaves the record at version 1, so the next start tries again).
- [ ] **Step 2: Run them to see them fail** (`cargo test -p smithagents-server --lib sign_ins`).
- [ ] **Step 3: Implement.** A word starting `AIza` is a whitespace-separated word that starts with it. `agents` entries are read with `serde_json::from_value::<Assignment>`; one that does not parse is the default and stays in the map. `upgrade` runs on a record whose `version` is 1: its `agents` object (flat) becomes `agents.claude_code` and its `hold` becomes `legacy_hold` when its reason word is one `HoldReason` knows (else dropped); the record is version 2 and holds neither. The folder's mode is set each call (`0o700`), never read through a link; no `std::fs::read*` or `read_dir` of the folder anywhere in this module.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): the sign-in record keeps each program's assignment`.

---

### Task 5: Claude Code's check expects what is assigned

`claude.rs` and its callers. Rows are Task 6.

**Files:**
- Modify: `crates/server/src/sign_ins/claude.rs` (`expected_method(in_effect, own_folder)`, `StatusReading.config_directory`, `outcome`, the credential classes, sentences, `ends_by`)
- Modify the callers of the changed signatures, each edited **only for the new arguments; every assertion unchanged**: `crates/server/src/sign_ins/claude.rs` (its tests, about 548-575 and 708-961), `crates/server/tests/sign_in_claude.rs` (imports `outcome`; calls it at about 349 and 363), and `sources.rs`'s call in `check_claude` (about 148); every call passes the new last argument
- Modify: `crates/server/src/sign_ins/sources.rs` (creates `with_own_folder`, the one function that adds the program's own folder variable to an environment: `make_own_folder`, then `AgentEnv::with`; Tasks 7 and 12 reuse it. `check_claude` builds `auth status`'s environment with it when the choice is `own_folder`, passes the daemon's own folder, canonical, to `outcome`, and learns the choice from the record: `SignInSources::check` takes the record as `rows` does and the service's options, its signature changed **once, here**: `check(&self, row, record: &SignInsRecord, options: &SignInOptions)`)
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInOptions` (created here, with `Default`: `hold_on_other_folder` true, `hold_on_other_key_under_own_folder` true: both hold, R3 and R6 made), `SignInService::with_options(options)` (a builder method; the default when it is not called, so `main.rs` and the existing constructor calls do not change), `SignInSources::check(&self, row, record: &SignInsRecord, options: &SignInOptions)` and its callers; the `Fake` source) and `crates/server/tests/sign_ins_api.rs` (its `FakeSources`), each edited only for the new argument
- Test: `claude.rs`, `crates/server/tests/sign_in_claude.rs`, `crates/server/tests/sign_ins.rs`

**Interfaces:**
- Consumes: Task 4's `Assignment`, `own_folder`, `make_own_folder`; plan 1's `StatusRun`, `Checked`.
- Produces:
  ```rust
  pub fn expected_method<'a>(in_effect: impl IntoIterator<Item = &'a str>, own_folder: bool) -> Expected;
  // own_folder: Method(ClaudeAi) whatever else is in effect; else plan 1's list, plus Decision 11's names -> Any.
  pub fn outcome(in_effect: &[String], own_folder: Option<&Path>, run: StatusRun, at: DateTime<Utc>, assigned_on: Option<NaiveDate>, hold_on_other_folder: bool) -> Checked;
  // `own_folder` is the daemon's folder, canonical. `StatusReading.config_directory` is a path read from the
  // answer; its `Debug` is written by hand and prints `Some(..)`; it is compared and dropped, never kept.
  // `outcome`'s last argument is `hold_on_other_folder: bool` (`SignInOptions`, default **true**, the holding side: R3 showed Claude Code prints `configDirectory` exactly as given, so a mismatch of canonical paths means another folder was used; Decision 13).
  pub struct SignInOptions { pub hold_on_other_folder: bool, pub hold_on_other_key_under_own_folder: bool }   // Default: both true, the holding side (R3 and R6 made: under the own folder a subscription login reports `apiKeySource: none`, so another source there means another credential was used)
  ```
  The comparison canonicalises the printed path (a metadata read; nothing inside the folder is touched). Both sides are canonicalised, so a link or a trailing slash compares equal (R3). **A path that resolves to a folder other than the own folder reads `other_sign_in`** with `Claude Code, run as the agents, uses another configuration folder than this daemon's own.` (the default); a path that does not resolve is a failed read, not another folder, and reads `unknown`; an answer with no `configDirectory` is not compared; with `hold_on_other_folder` false a folder that resolves elsewhere reads `unknown` (no hold) too, with the row sentence `This daemon could not match the configuration folder Claude Code reported with its own, so it cannot say which login it read.` The own folder is Claude Code's to write (`auth status` adds a `backups` folder there, R3): the daemon never reads inside it and never removes it. **A stand-in that answers `auth status` under `own_folder` prints the daemon's own folder as `configDirectory`, or none**: the three recorded fixtures (`claude_auth_status_api_key.json`, `_none.json`, `_oauth_token.json`) print `/path/to/config`, which reads `other_sign_in` under `own_folder` with the default switch, so they serve `machine` rows only. The sentences this task writes (design, daemon words): own folder, exit 1: `This daemon's own PROGRAM folder has no login yet.`; a held reason of a turn: Task 6; `gone`: `The sign-in assigned to PROGRAM is gone from Secrets. Assign one again, or choose the machine's own sign-in.`

- [ ] **Step 1: Write the failing tests** (`outcome` takes its new last argument, `hold_on_other_folder`, explicitly: every call below passes `true`, the `SignInOptions` default, unless it passes `false`)

  ```rust
  #[test]
  fn a_token_beside_an_own_folder_reads_other_sign_in() {
      let in_effect = names(&["CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR"]);
      let run = StatusRun::Exited { code: 0, out: br#"{"loggedIn": true, "authMethod": "oauth_token"}"#.to_vec() };
      let checked = outcome(&in_effect, Some(Path::new("/path/to/home/claude-config")), run, at(), None, true);
      assert_eq!(checked.state, SignInState::OtherSignIn);
      assert_eq!(checked.message.as_deref(), Some("Claude Code, run as the agents, signs in with a token (CLAUDE_CODE_OAUTH_TOKEN), not with the sign-in assigned to them."));
  }

  #[test]
  fn another_folder_than_the_daemons_own_holds_by_default_is_unknown_with_the_switch_off_and_the_path_is_never_kept() {
      let tmp = tempfile::tempdir().unwrap();
      let own = tmp.path().join("claude-config");
      std::fs::create_dir(&own).unwrap();
      let other = tmp.path().join("elsewhere");
      std::fs::create_dir(&other).unwrap();
      let own = std::fs::canonicalize(&own).unwrap();
      let run = |dir: &Path| StatusRun::Exited { code: 0, out: format!(r#"{{"loggedIn": true, "authMethod": "claude.ai", "configDirectory": "{}"}}"#, dir.display()).into_bytes() };
      let n = names(&["CLAUDE_CONFIG_DIR"]);
      assert_eq!(outcome(&n, Some(&own), run(&own), at(), None, true).state, SignInState::SignedIn);
      // A trailing slash (R3's case) and a link to the folder are the same folder.
      assert_eq!(outcome(&n, Some(&own), run(&own.join("")), at(), None, true).state, SignInState::SignedIn);
      let held = outcome(&n, Some(&own), run(&other), at(), None, true);      // the default: another folder holds
      assert_eq!((held.state, held.message.as_deref()), (SignInState::OtherSignIn,
          Some("Claude Code, run as the agents, uses another configuration folder than this daemon's own.")));
      assert!(!format!("{held:?}").contains(other.to_str().unwrap()));
      let mismatch = outcome(&n, Some(&own), run(&other), at(), None, false); // the switch off: unknown, no hold
      assert_eq!(mismatch.state, SignInState::Unknown);
      assert_eq!(mismatch.message.as_deref(), Some("This daemon could not match the configuration folder Claude Code reported with its own, so it cannot say which login it read."));
      assert!(!format!("{mismatch:?}").contains(other.to_str().unwrap()));
      // A link to the folder is the same folder.
      #[cfg(unix)] {
          let link = tmp.path().join("link-to-own");
          std::os::unix::fs::symlink(&own, &link).unwrap();
          assert_eq!(outcome(&n, Some(&own), run(&link), at(), None, true).state, SignInState::SignedIn);
      }
      // A path that does not exist does not resolve: a failed read, not another folder, so unknown on either side of the switch.
      assert_eq!(outcome(&n, Some(&own), run(&tmp.path().join("gone")), at(), None, true).state, SignInState::Unknown);
      assert_eq!(outcome(&n, Some(&own), run(&tmp.path().join("gone")), at(), None, false).state, SignInState::Unknown);
      // An answer with no configDirectory (an older Claude Code) is not compared.
      assert_eq!(outcome(&n, Some(&own), StatusRun::Exited { code: 0, out: br#"{"loggedIn": true, "authMethod": "claude.ai"}"#.to_vec() }, at(), None, true).state, SignInState::SignedIn);
  }

  #[test]
  fn an_own_folder_with_no_login_says_so_and_a_token_ends_in_a_year() {
      let none = outcome(&names(&["CLAUDE_CONFIG_DIR"]), Some(Path::new("/path/to/home/claude-config")),
          StatusRun::Exited { code: 1, out: br#"{"loggedIn": false, "authMethod": "none"}"#.to_vec() }, at(), None, true);
      assert_eq!((none.state, none.message.as_deref()), (SignInState::SignedOut, Some("This daemon's own Claude Code folder has no login yet.")));
      let token = outcome(&names(&["CLAUDE_CODE_OAUTH_TOKEN"]), None,
          StatusRun::Exited { code: 0, out: br#"{"loggedIn": true, "authMethod": "oauth_token"}"#.to_vec() }, at(), NaiveDate::from_ymd_opt(2026, 1, 10), true);
      let readings = token.readings.unwrap();
      assert_eq!((readings.ends_by, readings.ends_at.map(|t| t.date_naive())), (Some(EndsBy::TokenYear), NaiveDate::from_ymd_opt(2027, 1, 10)));
  }

  #[test]
  fn the_credential_names_beyond_the_three_tokens_expect_any_method() {
      for set in [["ANTHROPIC_PROFILE"], ["ANTHROPIC_FEDERATION_RULE_ID"], ["ANTHROPIC_IDENTITY_TOKEN_FILE"], ["CLAUDE_CODE_OAUTH_REFRESH_TOKEN"]] {
          assert_eq!(expected_method(set.iter().copied(), false), Expected::Any);
      }
      // Without a provider switch these do nothing: they read as none of the named credentials.
      assert_eq!(credential(&["AWS_BEARER_TOKEN_BEDROCK"]), Credential::None);
  }
  ```
  `crates/server/tests/sign_ins.rs`: `a_check_under_own_folder_runs_auth_status_with_the_folder` (the settings row is written before the service starts: `own_folder`; one check; the stand-in's `FAKE_CLAUDE_AUTH_ENV_NAMES_FILE` names `CLAUDE_CONFIG_DIR` and not the daemon's own `ANTHROPIC_API_KEY`, and `FAKE_CLAUDE_AUTH_FOLDER_LOG`'s value is not needed here: the names file suffices). With `machine` the names file has no `CLAUDE_CONFIG_DIR`.
  `tests/sign_ins.rs` is Task 6's otherwise; this task's other integration case: `a_gone_assignment_runs_no_check` is Task 6 (it needs the row). Existing tests of `sign_in_claude.rs`: edited for the arguments only.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `check_claude` canonicalises `own_folder(home, program)` once per check (a metadata read), and passes it to `outcome`. A reading with `configDirectory` is parsed to a path in `StatusReading` only for the comparison.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): Claude Code's check expects the assigned sign-in`.

---

### Task 6: Rows that know the assignment and the hold

An agents row says what is assigned, what its hold is, and what the last turn showed. The hold is read first, before anything sets one (the carried "first step"). `SignInSources::rows`' signature is fixed here once.

**Files:**
- Modify: `crates/server/src/sign_ins/rows.rs` (`AgentsFacts`, `agents_row`, `agents_how`, the credential classes; `HoldView` with `Debug` by hand)
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInSources::rows(&self, record: &SignInsRecord)`; `Checked.readings`; `merged()`: the worse of check and hold; `ends_by`; the `Fake` source)
- Modify: `crates/server/src/sign_ins/sources.rs` (`agents_rows` reads the record and the hold; nothing runs for `gone`)
- Modify: `crates/server/tests/sign_ins_api.rs` (its `FakeSources`: the new `rows` signature and `AgentsFacts` fields; assertions unchanged), and the `AgentsFacts` literals in `sign_ins/mod.rs`'s tests
- Test: `rows.rs`, `mod.rs` (`mod tests`), `crates/server/tests/sign_ins.rs`

**Interfaces:**
- Consumes: Task 3's `hold_record`; Task 4's `Assignment`, `own_folder`, `parse_under`; Task 5's `outcome`.
- Produces:
  ```rust
  pub struct AgentsFacts<'a> {          // plan 1's, plus:
      pub assignment: Assignment,
      /// The daemon's own folder for the program, when the choice is `own_folder`.
      pub folder: Option<PathBuf>,
      pub hold: Option<HoldView>,       // reason, since, owned, origin
      pub gone: bool,                   // choice secrets and none of the program's variables in `[agent_env]`
  }
  pub struct HoldView { pub reason: HoldReason, pub since: DateTime<Utc>, pub owned: bool, pub origin: Origin, pub digest: Option<String> }  // Debug by hand: the digest prints `..`
  fn hold_state(reason: HoldReason) -> Option<SignInState>;   // Refused|AccountOnHold|Organization -> Refused; SignedOut|Gone -> SignedOut; OtherSignIn -> OtherSignIn; others None
  ```
  The sentences: a row made from the hold alone says `hold_sentence(program, reason, owned)` (Decision 8); a row a check or turn of this run made says the design's row sentence of its state (Task 5's; Task 9's for turns); a held `refused` row after a check that found `signed_in` says `PROGRAM refused the agents' sign-in.`; `account_on_hold`: `Claude Code refused the agents' sign-in: the account is on hold.`; `organization`: `Claude Code refused the agents' sign-in: its organization does not allow it.`

- [ ] **Step 1: Write the failing tests**

  ```rust
  // rows.rs
  #[test]
  fn an_own_folder_row_shows_the_daemons_folder_in_its_lines_and_a_pointer_to_one_never() {
      let own = agents_row(&facts(AgentProgram::ClaudeCode, SignInChoice::OwnFolder, Some("/path/to/home/claude-config")));
      let Some(HowToSignIn::Run { env, run, .. }) = own.row.sign_in else { panic!() };
      assert_eq!((run, env.get("CLAUDE_CONFIG_DIR").map(String::as_str)), (vec!["claude".into(), "auth".into(), "login".into()], Some("/path/to/home/claude-config")));
      let out = own.row.sign_out.unwrap();
      assert!(out.by_daemon && out.env.get("CLAUDE_CONFIG_DIR").is_some());
      assert_eq!(own.row.agents.unwrap().folder.as_deref(), Some("/path/to/home/claude-config"));
      let behind = agents_row(&facts_with_variables(AgentProgram::ClaudeCode, SignInChoice::Secrets, &["CLAUDE_CONFIG_DIR"]));
      let Some(HowToSignIn::Run { env, .. }) = behind.row.sign_in else { panic!() };
      assert!(env.is_empty(), "a folder behind a pointer is a resolved value: never on the wire");
      assert!(behind.row.agents.unwrap().folder.is_none());
      let codex = agents_row(&facts(AgentProgram::Codex, SignInChoice::OwnFolder, Some("/path/to/home/codex-home")));
      let Some(HowToSignIn::Run { run, env, .. }) = codex.row.sign_in else { panic!() };
      assert_eq!(run, ["codex", "login", "-c", "cli_auth_credentials_store=file"]);
      assert_eq!(env.get("CODEX_HOME").map(String::as_str), Some("/path/to/home/codex-home"));
      assert!(!codex.row.sign_out.unwrap().by_daemon, "no sign-out of Codex runs until its adapter exists");
  }

  #[test]
  fn the_credential_names_beyond_the_three_tokens_are_signed_in_in_secrets() {
      for set in [["ANTHROPIC_PROFILE"], ["ANTHROPIC_FEDERATION_RULE_ID"], ["ANTHROPIC_IDENTITY_TOKEN_FILE"], ["CLAUDE_CODE_OAUTH_REFRESH_TOKEN"]] {
          assert_eq!(agents_how(&facts_with(&set)).0, HowToSignIn::Secrets { help: None });
          assert!(agents_how(&facts_with(&set)).1.is_none());
      }
      assert!(matches!(agents_how(&facts_with(&["ANTHROPIC_PROFILE", "CLAUDE_CODE_OAUTH_TOKEN"])).0, HowToSignIn::Token { variable } if variable == "CLAUDE_CODE_OAUTH_TOKEN"));
      assert!(matches!(agents_how(&facts_with(&["AWS_BEARER_TOKEN_BEDROCK"])).0, HowToSignIn::Run { .. }));
  }

  // mod.rs
  #[test]
  fn a_row_is_the_worse_of_its_check_and_its_hold_and_says_the_holds_design_sentence_when_made_from_it() {
      use SignInState::*;
      for (reason, state) in [(HoldReason::Refused, Refused), (HoldReason::AccountOnHold, Refused), (HoldReason::Organization, Refused),
                              (HoldReason::SignedOut, SignedOut), (HoldReason::Gone, SignedOut), (HoldReason::OtherSignIn, OtherSignIn)] {
          let merged = merged(&plan_with_hold(reason), Some(&signed_in_check()), false);
          assert_eq!(merged.state, state, "{reason:?}");
          assert_eq!(merged.agents.unwrap().hold.unwrap().reason, SignInHoldReason::from(reason));
      }
      for reason in [HoldReason::Limit, HoldReason::Failing, HoldReason::Unrecognised] {
          assert_eq!(merged(&plan_with_hold(reason), Some(&signed_in_check()), false).state, SignedIn);
      }
      assert_eq!(merged(&plan_with_hold(HoldReason::Refused), Some(&signed_in_check()), false).message.as_deref(), Some("Claude Code refused the agents' sign-in."));
      // Made from the hold alone (no check yet: a restart): the hold's design sentence.
      assert_eq!(merged(&plan_with_hold(HoldReason::OtherSignIn), None, false).message.as_deref(),
          Some("Claude Code runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now."));
      assert!(!format!("{:?}", plan_with_hold(HoldReason::Refused)).contains("digest"));
  }
  ```
  `crates/server/tests/sign_ins.rs` (the settings row is written before the service starts): `a_gone_assignment_runs_no_check_and_reads_signed_out_with_the_gone_sentence` (choice `secrets`, no variable: `FAKE_CLAUDE_AUTH_LOG` stays empty, the row's message is the gone sentence); `an_unassigned_machine_row_the_check_finds_signed_out_has_no_hold` (`FAKE_CLAUDE_AUTH_STATUS_EXIT=1`: state `signed_out`, `agents.hold` is `null`: Decision 3's pin, and `GET /v1/programs` shows no hold); and the existing tests of `sign_in_claude.rs` and `sign_ins_api.rs` keep passing, edited only for the new arguments and fields. The decision-147 sentence list: grep every sentence of `rows.rs` and `claude.rs` for a claim that a sign-in was verified (`works`, `valid`, `verified`, `accepted`); each hit is reworded or listed in the task's report for a ruling.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `agents_rows` reads the record the service passes, reads `hold_record(program)`, computes `gone` and the folder, and builds `AgentsFacts`. `merged()` fills `agents.folder`, `hold`, `label`, `assigned_on`, `last_turn` (still `null` until Task 9). The hold's state wins ties. `check_claude` returns early with `Checked` `signed_out` and the gone sentence, running nothing, for `gone`.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): an agents row knows what is assigned and what holds it`.

---

### Task 7: The sign-in service is the agents' environment source

Every turn, start and polish pass now passes through the sign-in service. The own folder is added here; an assignment that has gone is refused here, as a hold, before any check.

**Files:**
- Modify: `crates/server/src/secrets/agent_env.rs` (`EnvRefusal`, the defaulted `AgentEnvSource::agent_env_checked`; the alias `pub type SkipFn = dyn for<'a> Fn(&'a str) -> bool + Send + Sync;`, which `main` spells out inline in `agent_env_except`; documents that a source may add variables)
- Modify: `crates/server/src/service/mod.rs`, `crates/server/src/service/turn.rs` (`AgentService::agent_env(program)` calls `agent_env_checked`; `Held` becomes `ServiceError::ProgramHeld`), `crates/server/src/intents/execution.rs` (`Held` becomes `IntentError::ProgramHeld` by its kind: the intent stays Queued) and `intents/polish.rs` (`pass_env` maps `ServiceError::ProgramHeld(s)` to `PassFailure::Held(s)`, as `pass_admitted` does, not to `PassFailure::Service`)
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInSources::agent_env`; `impl AgentEnvSource for SignInService`); its `Fake` and `crates/server/tests/sign_ins_api.rs`'s `FakeSources` get the new method
- Modify: `crates/server/src/sign_ins/sources.rs` (`DaemonSources::agent_env`: secrets, the folder through Task 5's `with_own_folder`, `gone`; `container_git` delegation noted for B4)
- Modify: `crates/smithagentsd/src/main.rs` (`agent_env: Some(Arc::new(sign_ins.clone()))`; `start_sign_ins` keeps being built after `with_holds`)
- Test: `crates/server/src/sign_ins/sources.rs`, `crates/server/src/child_env.rs`, `crates/server/tests/sign_ins.rs`, `crates/server/tests/queue.rs`, `crates/smithagentsd/tests/daemon_process.rs`

**Interfaces:**
- Consumes: Task 3's `set_hold_if`; Task 4's `own_folder`, `make_own_folder`, `digest`, `under`; `SecretsService::{agent_env_for via AgentEnvSource, overview}`; `AgentEnv::with`.
- Produces:
  ```rust
  // secrets/agent_env.rs, on AgentEnvSource
  pub enum EnvRefusal { Unresolved(String), Held(String) }
  /// What a start, a message or a polish pass asks. The default wraps `agent_env_for`'s `Err` as `Unresolved`.
  async fn agent_env_checked(&self, program: AgentProgram, skip: &SkipFn) -> Result<AgentEnv, EnvRefusal> { … }
  // sign_ins/mod.rs
  impl AgentEnvSource for SignInService { agent_env, agent_env_except, agent_env_for, agent_env_checked, container_git (delegated when B4's method exists) }
  // SignInSources
  async fn agent_env(&self, record: &SignInsRecord, program: AgentProgram, skip: &SkipFn) -> Result<AgentEnv, EnvRefusal>;
  ```
  `agent_env_checked(program, skip)`: the secrets service's answer for `program`; with the choice `own_folder` and a folder for the program, the folder's variable (the rule's `folder`: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`) is added through `with_own_folder` (created in Task 5), the folder having been made (`make_own_folder`, idempotent; an error is `Unresolved("This daemon's sign-in folder could not be made.")`); with the choice `secrets` and none of the program's variables named in `[agent_env]`, it calls `set_hold_if(program, |held| held.is_none_or(|r| !matches!(r.reason, Limit | Failing)), Gone, None, Some(check:<digest>))` (a store error is logged by kind and never fails the call) and answers `Held(hold_sentence(program, Gone, true))`. `agent_env` and `agent_env_except` (no program) answer the secrets service's, no folder, no `gone`. The `SkipFn` is E1's `agent_env_except` skip type. The service takes the record from `inner.record()` and never waits on its loop.

- [ ] **Step 1: Write the failing tests** (the settings row is written before the service starts: the record is cached once loaded)

  ```rust
  // tests/sign_ins.rs (in process: the service over the real store, secrets and programs, a stand-in `claude`)
  #[tokio::test]
  async fn an_own_folder_agent_gets_its_folder_and_never_the_daemons_own_variables() {
      let fx = Fx::start_assigned(AgentProgram::ClaudeCode, SignInChoice::OwnFolder).await;
      let snapshot = [("ANTHROPIC_API_KEY", "daemon-5ecret"), ("CLAUDE_CODE_OAUTH_TOKEN", "daemon-tok")];
      let env = fx.source().agent_env_checked(AgentProgram::ClaudeCode, &|_| false).await.unwrap();
      assert_eq!(env.get("CLAUDE_CONFIG_DIR").map(Secret::expose), Some(fx.home().join("claude-config").to_str().unwrap()));
      let seen = fx.run_stand_in_with(&env, &snapshot).await;                    // FAKE_CLAUDE_ENV_NAMES_FILE
      assert!(seen.contains("CLAUDE_CONFIG_DIR") && !seen.contains("ANTHROPIC_API_KEY") && !seen.contains("CLAUDE_CODE_OAUTH_TOKEN"));
      assert_mode_0700(&fx.home().join("claude-config"));
      let codex = Fx::start_assigned(AgentProgram::Codex, SignInChoice::OwnFolder).await       // rule of the embedded codex.toml
          .source().agent_env_checked(AgentProgram::Codex, &|_| false).await.unwrap();
      assert!(codex.get("CODEX_HOME").is_some() && codex.get("CLAUDE_CONFIG_DIR").is_none());
  }

  #[tokio::test]
  async fn a_removed_pointer_refuses_the_next_message_with_the_gone_sentence_before_any_check() {
      let fx = Fx::start_assigned(AgentProgram::ClaudeCode, SignInChoice::Secrets).await;
      let refused = fx.source().agent_env_checked(AgentProgram::ClaudeCode, &|_| false).await.unwrap_err();
      let gone = "the sign-in assigned to Claude Code is gone from Secrets, so its agents wait. Assign one again in Sign-ins, or choose the machine's own sign-in there.";
      assert_eq!(refused, EnvRefusal::Held(gone.into()));
      let held = fx.programs.hold_record(AgentProgram::ClaudeCode).unwrap();
      assert_eq!((held.reason, held.owned()), (HoldReason::Gone, true));
      assert_eq!(fx.auth_log(), "", "no `claude` ran for it");
      // A message through the agent service answers 409 `program_held`, never `agent_env_unresolved`.
      let answer = fx.send_message("hello").await;
      assert_eq!((answer.status(), answer.code()), (409, "program_held"));
      assert_eq!(answer.message(), gone);
      fx.set_agent_env("CLAUDE_CODE_OAUTH_TOKEN", "TOKEN_SOURCE").await;           // a pointer comes back
      assert!(fx.source().agent_env_checked(AgentProgram::ClaudeCode, &|_| false).await.is_ok());
  }

  #[tokio::test]
  async fn the_gone_guard_leaves_a_limit_hold_alone_and_still_refuses() {
      let fx = Fx::start_assigned(AgentProgram::ClaudeCode, SignInChoice::Secrets).await;
      fx.programs.set_hold(AgentProgram::ClaudeCode, HoldReason::Limit, Some(fx.later()), None).await.unwrap();
      let refused = fx.source().agent_env_checked(AgentProgram::ClaudeCode, &|_| false).await.unwrap_err();
      assert!(matches!(refused, EnvRefusal::Held(_)));
      assert_eq!(fx.programs.hold_record(AgentProgram::ClaudeCode).unwrap().reason, HoldReason::Limit);
  }

  #[tokio::test]
  async fn the_source_delegates_what_it_does_not_know_to_the_secrets_service() {
      let fx = Fx::start_assigned(AgentProgram::ClaudeCode, SignInChoice::OwnFolder).await;
      fx.set_agent_env("MY_OWN_VARIABLE", "plain").await;
      for env in [fx.source().agent_env().await.unwrap(), fx.source().agent_env_except(&|name| name == "NOPE").await.unwrap()] {
          assert_eq!(env.get("MY_OWN_VARIABLE").map(Secret::expose), Some("plain"));
          assert!(env.get("CLAUDE_CONFIG_DIR").is_none(), "no program asked: no folder, no gone");
      }
      assert!(fx.programs.hold_record(AgentProgram::ClaudeCode).is_none());
  }

  // tests/queue.rs
  #[tokio::test]
  async fn a_gone_assignment_makes_the_first_queued_intent_wait_not_fail() {
      // choice `secrets`, no variable, one Queued intent: its start returns `ProgramHeld`. Uses `tests/queue.rs`'s existing
      // `assert_waiting(&intent)` (Queued, no start error, no agent made) and checks that `held_programs().blocked` contains the program
      // (`programs.waiting()` counts only a timed hold's queued intents, so it is not the witness: `gone` is untimed).
      // The same with E1's `limit` hold, probing: `assert_waiting(&intent)`, the hold is still `limit` and probing, and the program is in
      // `held_programs().probing`, not `blocked` (the start's claim is dropped uncommitted) — the kind decides, not `admit`.
  }
  ```
  `crates/server/tests/polish.rs` (or the file `main` keeps the pass tests in): `a_polish_pass_under_a_gone_assignment_fails_held_with_the_gone_sentence`.
  `crates/server/src/child_env.rs`: `an_environment_that_names_only_the_folder_still_strips_the_programs_inherited_variables` (given `{CLAUDE_CONFIG_DIR}` alone, the snapshot's `ANTHROPIC_API_KEY` and `CLAUDE_CODE_OAUTH_TOKEN` are absent and `CLAUDE_CONFIG_DIR` is present). `daemon_process.rs`: `the_real_daemon_asks_the_sign_in_service_for_each_turns_environment` (a real daemon with a stand-in, the record written before the start: `FAKE_CLAUDE_ENV_NAMES_FILE` shows `CLAUDE_CONFIG_DIR` after a message) and `the_service_sets_a_hold_in_the_store_the_daemon_keeps` (N5 (c): `gone`'s row is in `program_holds` after a restart).
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `main.rs`: the agent service's `agent_env` is the sign-in service; the secrets service stays in `AppState` for its own routes. When B4's `container_git` exists on the trait (it does not on `main`), delegate it; until then the trait has nothing to delegate and a comment names the method B4 adds. The container paths B4 adds call `agent_env_checked` too (merge note (a)).
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server -p smithagentsd`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): the sign-in service is the agents' environment source`.

---

### Task 8: What a turn tells the service

The readings a turn carries (Claude Code's `apiKeySource`, the presence of `api_error_status`, `credential_expires_at`, the refusal's category), kept by one watch and handed on at the turn's end through a defaulted `note_turn`. Nothing here holds anything.

**Files:**
- Modify: `crates/server/src/secrets/agent_env.rs` (the defaulted `AgentEnvSource::note_turn`)
- Modify: `crates/server/src/harness/mod.rs` (`HarnessEvent::SignIn(SignInReading)`, `SignInReading`, `KeySource`)
- Modify: `crates/server/src/harness/claude_parser.rs` (`system/init`'s `apiKeySource`; a `result` line's `api_error_status` key present, `credential_expires_at`)
- Modify: `crates/server/src/program_hold.rs` (`RunWatch`: `refusal: Option<Refusal>`, the readings; `signal()`)
- Create: `crates/server/src/sign_ins/turn.rs` (`TurnSignal`, `TurnEnded`, `TurnRefusal`; pure)
- Modify: `crates/server/src/service/turn.rs` (`drive_turn`'s match arm; `run_turn`: `note_turn` after `record_run_end`), `crates/server/src/service/mod.rs` (`AgentService::note_turn`), `crates/server/src/intents/polish.rs` (`record_pass_end`: the pass's signal)
- Modify: `crates/server/src/secrets/mask.rs` (`masked_events`' match: the new event passes through)
- Create: `crates/server/tests/fixtures/claude_stream_api_key_helper.jsonl` (the `hello` stream with only its `apiKeySource` changed), `claude_stream_account_on_hold.jsonl` and `claude_stream_org_not_allowed.jsonl` (each `claude_stream_auth_failed.jsonl`, which carries the error line, with its assistant line's `error` changed)
- Test: `claude_parser.rs`, `program_hold.rs`, `turn.rs`, `mask.rs`, `crates/server/tests/claude_harness.rs`, `crates/server/tests/program_holds.rs`

**Interfaces:**
- Consumes: E1's `RunWatch`, `Refusal`; `AgentService`'s environment source.
- Produces:
  ```rust
  // secrets/agent_env.rs, on AgentEnvSource
  /// How a turn or a polish pass of `program` went, for a source that wants to know. The default ignores it.
  /// Never fails a turn; stores, sets holds and returns; never publishes (the service's loop does, after the release).
  async fn note_turn(&self, program: AgentProgram, signal: TurnSignal) { let _ = (program, signal); }
  // harness/mod.rs: text-free, so nothing to log or mask
  pub enum SignInReading { KeySource(KeySource), ResultCarriesStatus, CredentialExpiresAt(DateTime<Utc>) }
  pub enum KeySource { AnthropicApiKey, ApiKeyHelper, LoginManagedKey, None }   // `ANTHROPIC_API_KEY`, `apiKeyHelper`, `/login managed key`, `none`; any other spelling is no event
  // sign_ins/turn.rs
  pub enum TurnRefusal { Refused, AccountOnHold, Organization }                  // the strongest category a turn showed: AccountOnHold and Organization beat the others
  pub enum TurnEnded { Completed, Failed { status_key: bool } }
  pub struct TurnSignal { pub key_source: Option<KeySource>, pub refusal: Option<TurnRefusal>, pub ended: TurnEnded, pub credential_expires_at: Option<DateTime<Utc>> }
  // RunWatch
  pub fn signal(&self) -> Option<TurnSignal>;     // None when the stream never started (nothing to say)
  ```
  The only exhaustive `match`es over `HarnessEvent` that need an arm are `drive_turn` (`HarnessEvent::SignIn(_) => {}`, read by the watch above) and `masked_events` (`beside(event)` unchanged); `cargo build --workspace --all-targets` lists any other. The refusal categories map: `AuthenticationFailed`, `Unauthorized`, `NotSignedIn` -> `TurnRefusal::Refused`; `AccountOnHold`; `OrganizationNotAllowed` -> `Organization`. `RunWatch::failed()` still answers `Refused` for any refusal category.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // claude_parser.rs
  #[test]
  fn the_init_lines_api_key_source_is_read_and_another_spelling_is_ignored() {
      for (spelling, want) in [("ANTHROPIC_API_KEY", KeySource::AnthropicApiKey), ("apiKeyHelper", KeySource::ApiKeyHelper),
                               ("/login managed key", KeySource::LoginManagedKey), ("none", KeySource::None)] {
          let line = format!(r#"{{"type":"system","subtype":"init","session_id":"s1","apiKeySource":"{spelling}"}}"#);
          assert!(parse_events(&line).unwrap().contains(&HarnessEvent::SignIn(SignInReading::KeySource(want))), "{spelling}");
      }
      let other = r#"{"type":"system","subtype":"init","session_id":"s1","apiKeySource":"vault"}"#;
      assert!(!parse_events(other).unwrap().iter().any(|e| matches!(e, HarnessEvent::SignIn(_))));
  }

  #[test]
  fn a_result_carrying_api_error_status_is_a_reading_even_when_it_is_null() {
      let null = r#"{"type":"result","is_error":true,"session_id":"s1","api_error_status":null,"result":"boom"}"#;
      assert!(parse_events(null).unwrap().contains(&HarnessEvent::SignIn(SignInReading::ResultCarriesStatus)));
      let absent = r#"{"type":"result","is_error":true,"session_id":"s1","result":"boom"}"#;
      assert!(!parse_events(absent).unwrap().iter().any(|e| matches!(e, HarnessEvent::SignIn(SignInReading::ResultCarriesStatus))));
      let ends = r#"{"type":"result","is_error":false,"session_id":"s1","credential_expires_at":"2026-12-20T17:04:11Z"}"#;
      assert!(parse_events(ends).unwrap().iter().any(|e| matches!(e, HarnessEvent::SignIn(SignInReading::CredentialExpiresAt(_)))));
  }

  // program_hold.rs
  #[test]
  fn one_watch_gives_e1_its_run_end_and_the_service_its_signal() {
      let mut watch = RunWatch::default();
      watch.streaming();
      watch.see(&HarnessEvent::SignIn(SignInReading::KeySource(KeySource::ApiKeyHelper)));
      watch.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
      watch.see(&HarnessEvent::Refusal(Refusal::AccountOnHold));      // the more specific category wins, once
      watch.see(&HarnessEvent::SignIn(SignInReading::ResultCarriesStatus));
      assert_eq!(watch.failed(), RunEnd::Refused);
      let signal = watch.signal().unwrap();
      assert_eq!((signal.refusal, signal.key_source, signal.ended), (Some(TurnRefusal::AccountOnHold), Some(KeySource::ApiKeyHelper), TurnEnded::Failed { status_key: true }));
      assert!(RunWatch::default().signal().is_none());
  }

  // mask.rs
  #[test]
  fn a_sign_in_reading_passes_through_masking_unchanged() {
      let event = HarnessEvent::SignIn(SignInReading::KeySource(KeySource::None));
      assert_eq!(masked_events(vec![event.clone()], &masker_with("none")), vec![event]);
  }
  ```
  `crates/server/tests/claude_harness.rs`: `the_helper_fixture_differs_from_the_recorded_hello_stream_only_in_its_key_source` (the three new fixtures are compared line for line with their sources outside the changed fields). `crates/server/tests/program_holds.rs`, with a recording source behind the agent service:
  ```rust
  #[tokio::test]
  async fn a_turn_tells_its_source_once_after_the_hold_has_read_it() {
      // a turn from claude_stream_auth_failed.jsonl: when `note_turn` is called the program's hold is already `refused` (E1's record_run ran first),
      // the signal is Some with `refusal == Some(TurnRefusal::Refused)`, and a second message sent from inside `note_turn` is refused `turn_in_progress`
      // (the reservation is still held); exactly one call per turn.
  }
  #[tokio::test]
  async fn a_polish_pass_that_was_refused_tells_it_refused_and_one_that_completed_says_no_key_source() {
      // Err(HarnessError::Refused(_)) -> refusal Some(Refused), ended Failed { status_key: false }; Ok(_) -> refusal None, key_source None, ended Completed.
  }
  #[tokio::test]
  async fn a_panicking_turn_tells_it_nothing() { /* the source's note_turn is never called when run_turn's task panics */ }
  ```
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `run_turn` computes `watch.signal()` before the reservation is released and passes it, after `record_run_end`, to `AgentService::note_turn(program, signal)`, which asks the source (a no-op without one). A store error or a panic passes nothing. The polish pass: `Ok(_)` is `Completed`, `Err(HarnessError::Refused(_))` is `Refused` with `Failed { status_key: false }`, anything else passes nothing.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): a turn's sign-in readings reach the agents' source`.

---

### Task 9: The service reads each turn

`note_turn` makes `last_turn`, the row's state and, for a refusal or another source, the hold: the design's table, one function.

**Files:**
- Create: `crates/server/src/sign_ins/found.rs` (pure: `found_of(signal, expected, program) -> Found`)
- Modify: `crates/server/src/sign_ins/mod.rs` (`Inner.holds`: the hold lock, a `tokio::sync::Mutex<()>` taken by `note_turn` and Task 10's reconcile; `State.turns`; `SignInService::note_turn`; `merged()`'s `last_turn` and `ends_at`; a poke of the loop so the publish happens after the reservation is released)
- Modify: `crates/server/src/sign_ins/sources.rs` and `crates/server/src/sign_ins/mod.rs`: the new **required** `SignInSources` methods `expected_source(record, program) -> ExpectedSource` (from the choice and the names `[agent_env]` holds), `hold(program) -> Option<HoldRecord>` and `set_hold_if(program, read: Option<HoldRecord>, reason, under) -> Result<bool, StoreError>` (the record read is compared by equality inside `DaemonSources`, which holds `ProgramService`); no silent defaults on a trait the daemon implements
- Modify: `Fake` (`sign_ins/mod.rs`) and `FakeSources` (`crates/server/tests/sign_ins_api.rs`): the three methods, each recording what it was asked
- Test: `found.rs`, `crates/server/tests/sign_ins.rs`, `crates/server/tests/program_holds.rs`

**Interfaces:**
- Consumes: Task 3's `set_hold_if`; Task 4's `under`, `digest`; Task 8's `TurnSignal`.
- Produces:
  ```rust
  pub enum Found { Refused(TurnRefusal), Other(KeySource), Assigned, Ran, NotSignIn, Nothing }
  /// The design's table. `expected` is the `apiKeySource` the assignment expects (`Any` or one).
  pub fn found_of(signal: &TurnSignal, expected: ExpectedSource, program: AgentProgram) -> Found;
  /// Claude Code: refusal first; then an apiKeySource other than expected; completed with the
  /// source present and as expected: Assigned; completed without it: Nothing. agy and Codex:
  /// completed: Ran; failed with no refusal: Nothing. Failed with the status key and no
  /// refusal: NotSignIn.
  // `SignInOptions::hold_on_other_key_under_own_folder` (default true: Decision 13, R6 made) is read by `note_turn`.
  ```
  `Found::Refused` sets the hold with the category's reason (`refused`, `account_on_hold`, `organization`), `until` `None`, `under` `turn:<digest>`, through `set_hold_if` (matching a hold that is not E1's `limit` or `failing`); `Other` sets `other_sign_in` the same way under `own_folder` too (R6: a subscription login there reports `none`), **except** when `SignInOptions::hold_on_other_key_under_own_folder` is switched off (default true; then it records `last_turn` and holds nothing); the row's `last_turn` is `{at, found}` (`TurnFound`) and its `message` carries the design's sentence for the turn (`The agents' last turn used SOURCE, not the sign-in assigned to them.` with SOURCE `an API key (ANTHROPIC_API_KEY)`, `an API key from apiKeyHelper` or `an API key saved by a Console login`); `Assigned` makes the row `signed_in` with `checked_at` the turn's end and `ends_at` from `credential_expires_at` when it parses; `Ran` the same without a source; `NotSignIn` and `Nothing` change nothing but `last_turn` (the app writes their lines from the `found` word: plan 3). After a refusal reading the expected source is not asked at all. `note_turn` never calls `rows()` or publishes: it stores, sets the hold, and pokes the loop.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // found.rs
  #[test]
  fn the_designs_table_one_cell_at_a_time() {
      use Found::*;
      let signal = |key, refusal, ended| TurnSignal { key_source: key, refusal, ended, credential_expires_at: None };
      let cc = AgentProgram::ClaudeCode;
      let none = ExpectedSource::Is(KeySource::None);
      assert_eq!(found_of(&signal(Some(KeySource::None), None, TurnEnded::Completed), none, cc), Assigned);
      assert_eq!(found_of(&signal(Some(KeySource::ApiKeyHelper), None, TurnEnded::Completed), none, cc), Other(KeySource::ApiKeyHelper));
      assert_eq!(found_of(&signal(None, None, TurnEnded::Completed), none, cc), Nothing);          // a version that prints no apiKeySource
      assert_eq!(found_of(&signal(Some(KeySource::AnthropicApiKey), None, TurnEnded::Completed), ExpectedSource::Any, cc), Assigned);
      assert_eq!(found_of(&signal(Some(KeySource::ApiKeyHelper), Some(TurnRefusal::Refused), TurnEnded::Failed { status_key: true }), none, cc), Refused(TurnRefusal::Refused));
      assert_eq!(found_of(&signal(None, None, TurnEnded::Failed { status_key: true }), none, cc), NotSignIn);
      assert_eq!(found_of(&signal(None, None, TurnEnded::Failed { status_key: false }), none, cc), Nothing);
      assert_eq!(found_of(&signal(None, None, TurnEnded::Completed), ExpectedSource::Any, AgentProgram::Codex), Ran);
      assert_eq!(found_of(&signal(None, None, TurnEnded::Failed { status_key: false }), ExpectedSource::Any, AgentProgram::Agy), Nothing);
  }
  ```
  `tests/sign_ins.rs` (the in-process fixture, a recording `ProgramService` over the real store):
  - `a_refusal_sets_the_more_specific_reason_last`: a stream from `claude_stream_account_on_hold.jsonl` through a real turn: E1's `record_run` made it `refused`, then `note_turn` made it `account_on_hold`, `owned`, `under` starting `turn:`; the 409 for the next message is the `account_on_hold` sentence and `program_held`; a second refused turn does not downgrade it.
  - `the_recorded_stream_makes_the_row_signed_in_and_a_stream_without_its_source_does_not` (the `claude_stream_hello.jsonl` as it is: `assigned`, `checked_at` the turn's end; the same with its `apiKeySource` line removed: `nothing`, the row's state unchanged; `claude_stream_rate_limited.jsonl`: `nothing`, no hold from this plan).
  - `a_key_source_that_is_not_the_assigned_one_holds_as_other_sign_in_under_either_choice`: choice `secrets` with `CLAUDE_CODE_OAUTH_TOKEN`, `claude_stream_api_key_helper.jsonl`: hold `other_sign_in`, the row `other_sign_in` with the sentence naming `an API key from apiKeyHelper`; the same stream under `own_folder` (the default options): the same hold and sentence.
  - `with_the_switch_off_an_other_key_under_an_own_folder_holds_nothing` (`SignInOptions { hold_on_other_key_under_own_folder: false, .. }`, the same `claude_stream_api_key_helper.jsonl` under `own_folder`: `last_turn.found == "other"`, no hold, the row's state unchanged).
  - `a_failed_turn_of_a_stream_with_a_status_key_changes_nothing_and_says_so` (`last_turn.found == "not_sign_in"`).
  - `a_turn_of_an_unassigned_machine_that_the_program_refuses_holds_through_e1_and_this_plan_agrees` (the unassigned `machine` refusal: hold `refused`, owned).
  - `note_turn_neither_reads_rows_nor_publishes_inside_the_reservation` (an event subscriber sees `sign_ins_updated` only after the turn's reservation is released: a message sent from a `programs_updated` handler is accepted).
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `expected_source` follows plan 1's table for `authMethod` (own folder, or only the folder: `none`; `CLAUDE_CODE_OAUTH_TOKEN`: `none`; `ANTHROPIC_API_KEY` (no auth token, no switch): `ANTHROPIC_API_KEY`; a provider switch: `none`; nothing in effect, or other names: `Any`), from `secrets.overview().await.agent_env` names (runs nothing). Nothing it logs holds a source's text beyond its name in `tracing` fields `program` and `reason` (`warn` for a new hold, `debug` for a repeat).
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): each turn tells the service which sign-in it used`.

---

### Task 10: What a check holds and what lifts it

The rule table of the design, one pure function with every cell tested, then wired after each check. M5 and M6 land here.

**Built as two commits, each reviewed by its own reviewer; the plan stays at twelve tasks.** **10a:** `hold_rules.rs`, the reconcile after each check, `gone` on `secrets_updated` for every agents row, `lift_hold_if` and the fakes, the table test and the hold's integration tests. **10b:** M5 (`check_plugin` returns `Checked`, back-off and log) and M6 (re-checks on `programs_updated` and `plugin_updated`, the no-loop test).

**Files:**
- Create: `crates/server/src/sign_ins/hold_rules.rs` (pure)
- Modify: `crates/server/src/sign_ins/mod.rs` (`run_row` reconciles after a check with its trigger, and every agents row after its check; `heard`: `programs_updated` and an agent provider's `plugin_updated` re-check the agents rows as a change; `secrets_updated` reconciles `gone` for **every** agents row, whether or not it is ever checked; Task 11b's `assign` calls the same reconcile)
- Modify: `crates/server/src/sign_ins/sources.rs` (`reconcile`, `check_plugin` returns a `Checked` for A1-only rows), and `sign_ins/mod.rs`: the new **required** `SignInSources::lift_hold_if(program, read: HoldRecord) -> Result<bool, StoreError>`; `Fake` (`sign_ins/mod.rs`) and `FakeSources` (`tests/sign_ins_api.rs`) get it, recording what they were asked
- `crates/server/src/sign_ins/schedule.rs` is **not changed**: `Trigger::Change` and `Trigger::Request` exist (`schedule.rs:28-38`) and cover every case here.
- Test: `hold_rules.rs`, `mod.rs`, `crates/server/tests/sign_ins.rs`, `crates/server/tests/sign_in_plugins.rs`

**Interfaces:**
- Consumes: Tasks 3, 4, 6, 9; `Trigger` (`Start`, `Interval`, `Change`, `Request`).
- Produces:
  ```rust
  pub struct HoldFacts<'a> {
      pub current: Option<&'a HoldView>,       // E1's hold of the program as read now
      pub found: Found3,                        // SignedIn, SignedOut, OtherSignIn, Unknown (what the check said)
      pub by_person: bool,                      // the check's trigger is `Request`
      pub assigned: bool,                       // Decision 3
      pub gone_now: bool,
      pub digest_now: &'a str,
  }
  pub enum HoldMove { Keep, Set(HoldReason), Lift }
  pub fn decide(facts: &HoldFacts<'_>) -> HoldMove;
  ```
  **The rules, in order** (the reconcile writes through `set_hold_if` / `lift_hold_if` with the record it read, under the hold lock):
  1. `gone_now`: a hold that is E1's `limit` or `failing`, or already `gone` → Keep (the guard of Task 7 still refuses every start with the gone sentence); else Set `gone` (it replaces `signed_out`, `other_sign_in`, `refused`: nothing can run until the assignment is back).
  2. A `gone` hold with `gone_now` false → **Lift, whatever the check found** (a pointer came back, or the machine was chosen).
  3. No hold: found `signed_out` or `other_sign_in` and `assigned` → Set that reason; anything else → Keep.
  4. A hold of `limit` or `failing` → Keep, always (never lifted or replaced by this plan). An **unrecognised** hold (a newer daemon's word) is not this plan's to lift: it is treated as no hold for setting (rule 3 applies: `signed_out` or `other_sign_in` found while assigned → Set, which replaces it as a known reading replaces a newer word on `main`), and otherwise Keep, never Lift. What ends one is its own time (it probes), a known reason set over it, or the newer daemon that wrote it (Decision 6).
  5. A hold whose origin is `check` and `assigned` false → **Lift whatever the check found** (a check-made hold does not outlive the assignment, Decision 3).
  6. `digest_changed` (the hold has a digest, and it differs from `digest_now`; **a hold with no digest, E1's own, never counts as changed**): decide again as if there were no hold, with: found `signed_in`, or `signed_out` and not assigned → Lift; `signed_out`/`other_sign_in` and assigned → Set (new `under`); `unknown` → Keep.
  7. Otherwise (same assignment): found `signed_out` and assigned → Keep if the hold is `signed_out`, else Set `signed_out`; found `other_sign_in` and assigned → Keep if the hold is `other_sign_in`, else Set `other_sign_in`; found `signed_in` → Lift if the hold is check-origin, or `by_person`; else Keep (an interval check never lifts a turn's refusal or E1's own); found `unknown`, or `signed_out`/`other_sign_in` and not assigned → Keep.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // hold_rules.rs: the table, every cell
  #[test]
  fn the_rule_table_in_every_cell() {
      use HoldMove::*;
      let held = |reason, origin| Some(view(reason, origin, Some("d0")));
      let e1 = |reason| Some(view(reason, Origin::Turn, None));              // E1's own: no digest
      let case = |current: Option<HoldView>, found, by_person, assigned, digest: &str| decide(&HoldFacts { current: current.as_ref(), found, by_person, assigned, gone_now: false, digest_now: digest });
      // 3: no hold
      assert_eq!(case(None, Found3::SignedOut, false, true, "d0"), Set(HoldReason::SignedOut));
      assert_eq!(case(None, Found3::SignedOut, false, false, "d0"), Keep);                       // Decision 3
      assert_eq!(case(None, Found3::OtherSignIn, false, true, "d0"), Set(HoldReason::OtherSignIn));
      assert_eq!(case(None, Found3::OtherSignIn, false, false, "d0"), Keep);
      assert_eq!(case(None, Found3::SignedIn, true, true, "d0"), Keep);
      assert_eq!(case(None, Found3::Unknown, true, true, "d0"), Keep);
      // 4: E1's own limit and failing stay, whatever is found and whoever asks
      for reason in [HoldReason::Limit, HoldReason::Failing] {
          for found in [Found3::SignedIn, Found3::SignedOut, Found3::OtherSignIn, Found3::Unknown] {
              assert_eq!(case(held(reason, Origin::Check), found, true, true, "d1"), Keep, "{reason:?} {found:?}");
          }
      }
      // 4: an unrecognised hold is replaced by a known reading and never lifted
      assert_eq!(case(held(HoldReason::Unrecognised, Origin::Turn), Found3::SignedOut, false, true, "d0"), Set(HoldReason::SignedOut));
      assert_eq!(case(held(HoldReason::Unrecognised, Origin::Turn), Found3::OtherSignIn, false, true, "d0"), Set(HoldReason::OtherSignIn));
      for found in [Found3::SignedIn, Found3::Unknown] {
          assert_eq!(case(held(HoldReason::Unrecognised, Origin::Turn), found, true, true, "d1"), Keep, "{found:?}");
      }
      assert_eq!(case(held(HoldReason::Unrecognised, Origin::Turn), Found3::SignedOut, false, false, "d0"), Keep);
      // 5: a check-made hold ends with the assignment, whatever the check found
      for found in [Found3::SignedIn, Found3::SignedOut, Found3::OtherSignIn, Found3::Unknown] {
          assert_eq!(case(held(HoldReason::SignedOut, Origin::Check), found, false, false, "d0"), Lift, "{found:?}");
          assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Check), found, false, false, "d0"), Lift, "{found:?}");
      }
      // 7: same assignment, found signed_out / other_sign_in
      assert_eq!(case(held(HoldReason::SignedOut, Origin::Check), Found3::SignedOut, false, true, "d0"), Keep);
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Check), Found3::SignedOut, false, true, "d0"), Set(HoldReason::SignedOut));
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Turn), Found3::SignedOut, false, true, "d0"), Set(HoldReason::SignedOut));
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::SignedOut, false, true, "d0"), Set(HoldReason::SignedOut));
      assert_eq!(case(e1(HoldReason::Refused), Found3::SignedOut, false, true, "d0"), Set(HoldReason::SignedOut));
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Check), Found3::OtherSignIn, false, true, "d0"), Keep);
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::OtherSignIn, false, true, "d0"), Set(HoldReason::OtherSignIn));
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::OtherSignIn, false, false, "d0"), Keep);   // a turn's refusal is not a check's hold
      // 7: found signed_in
      assert_eq!(case(held(HoldReason::SignedOut, Origin::Check), Found3::SignedIn, false, true, "d0"), Lift);
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Check), Found3::SignedIn, false, true, "d0"), Lift);
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Turn), Found3::SignedIn, false, true, "d0"), Keep);        // an interval check never lifts a turn's
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Turn), Found3::SignedIn, true, true, "d0"), Lift);
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::SignedIn, false, true, "d0"), Keep);
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::SignedIn, true, true, "d0"), Lift);
      assert_eq!(case(held(HoldReason::AccountOnHold, Origin::Turn), Found3::SignedIn, false, true, "d0"), Keep);
      assert_eq!(case(held(HoldReason::Organization, Origin::Turn), Found3::SignedIn, true, true, "d0"), Lift);
      assert_eq!(case(e1(HoldReason::Refused), Found3::SignedIn, false, true, "d9"), Keep);                           // None never counts as a changed digest
      assert_eq!(case(e1(HoldReason::Refused), Found3::SignedIn, true, true, "d9"), Lift);
      // 7: unknown keeps
      assert_eq!(case(held(HoldReason::SignedOut, Origin::Check), Found3::Unknown, true, true, "d0"), Keep);
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::Unknown, true, true, "d0"), Keep);
      // 6: the assignment changed (the digest differs): decided again as if there were no hold
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::SignedIn, false, true, "d1"), Lift);
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::SignedOut, false, true, "d1"), Set(HoldReason::SignedOut));
      assert_eq!(case(held(HoldReason::SignedOut, Origin::Check), Found3::SignedOut, false, true, "d1"), Set(HoldReason::SignedOut));   // same reason, new under
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Turn), Found3::OtherSignIn, false, true, "d1"), Set(HoldReason::OtherSignIn));
      assert_eq!(case(held(HoldReason::Refused, Origin::Turn), Found3::SignedOut, false, false, "d1"), Lift);
      assert_eq!(case(held(HoldReason::OtherSignIn, Origin::Turn), Found3::Unknown, true, true, "d1"), Keep);
      // 1 and 2: `gone`, decided before the table
      let gone = |current: Option<HoldView>, gone_now, found| decide(&HoldFacts { current: current.as_ref(), found, by_person: false, assigned: true, gone_now, digest_now: "d0" });
      assert_eq!(gone(None, true, Found3::Unknown), Set(HoldReason::Gone));
      assert_eq!(gone(held(HoldReason::SignedOut, Origin::Check), true, Found3::SignedIn), Set(HoldReason::Gone));
      assert_eq!(gone(held(HoldReason::Refused, Origin::Turn), true, Found3::SignedIn), Set(HoldReason::Gone));
      assert_eq!(gone(held(HoldReason::Unrecognised, Origin::Turn), true, Found3::SignedIn), Set(HoldReason::Gone));   // a known reading replaces a newer word
      assert_eq!(gone(held(HoldReason::Limit, Origin::Check), true, Found3::SignedIn), Keep);
      assert_eq!(gone(held(HoldReason::Failing, Origin::Check), true, Found3::SignedIn), Keep);
      assert_eq!(gone(held(HoldReason::Gone, Origin::Check), true, Found3::SignedIn), Keep);
      for found in [Found3::SignedIn, Found3::SignedOut, Found3::OtherSignIn, Found3::Unknown] {
          assert_eq!(gone(held(HoldReason::Gone, Origin::Check), false, found), Lift);   // a pointer returned or `machine` chosen
      }
  }
  ```
  `tests/sign_ins.rs` (the settings row written before the service starts, `Trigger::Request` for a person's check):
  - `an_interval_check_never_lifts_a_turns_refusal_or_e1s_own_but_a_persons_check_does`: the hold stays across an interval check that finds `signed_in` (a paused-time test: the interval fires, the hold's row is unchanged, no `programs_updated`); `POST /check` lifts it and publishes `programs_updated` and `sign_ins_updated`; a new `under` digest (the pointer changed) lifts on the next change check; an E1-own `refused` (no `under`) stays across ten interval checks.
  - `a_signed_out_own_folder_holds_and_the_login_lifts_it` (`own_folder`, `FAKE_CLAUDE_AUTH_STATUS_EXIT=1`: hold `signed_out`; flipping the stand-in's answer and any check lifts it, the answer printing the daemon's folder as `configDirectory` or none (Task 5); `try_again` never does).
  - `a_signed_out_unassigned_machine_holds_nothing_and_a_check_hold_ends_with_the_assignment` (Decision 3 and W6: assigned `secrets` with a token, `signed_out` holds; then the settings row is rewritten to `machine` and the service restarted over it, nothing in effect and the stand-in still signed out: the start's reconcile lifts the hold, and no start was let through before it did; the while-it-runs version is Task 11b's).
  - `other_sign_in_from_a_check_holds_and_lifts_when_the_expected_method_returns` (`authMethod` `api_key_helper`, then `claude.ai`).
  - `the_hold_survives_a_restart_and_the_start_check_does_not_lift_a_turns_refusal`.
  - `a_hold_this_service_sets_does_not_start_a_loop_of_rechecks` (M6): on paused time, a `signed_out` hold set by a check publishes `programs_updated`, which re-checks the agents row once as a change; that check finds the same, `set_hold_if` reports no change, nothing is published, and no further check follows over ten minutes; the count of `auth status` runs is two. A person's check that lifts the hold likewise re-checks once and stops. The programs' own check (`POST /v1/programs/check`) that publishes `programs_updated` re-checks the row once.
  - `a_gone_assignment_is_set_at_the_start_and_lifted_when_a_pointer_returns_or_the_machine_is_chosen_even_on_a_signed_out_machine` (via a rewritten settings row and a restart, since `assign` is Task 11's and the record is cached once loaded; the while-it-runs version is Task 11b's; the stand-in's status exits 1 when the machine is chosen: the hold still lifts, and nothing else is set because nothing is assigned; and for **Codex and agy rows, which are never checked**, `secrets_updated` lifts `gone` when the pointer is set).
  `tests/sign_in_plugins.rs`: `a_plugin_row_checked_by_the_secrets_service_alone_backs_off_and_is_logged` (M5: a row whose A1 check ends `unknown` waits twice its last wait, and `checked`/failure words appear in the captured log; the row's sentence follows the fresh overview).
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** Every agents row is reconciled after its check (a `gone` row included: `check_claude` returns the `gone` outcome and the reconcile runs on it). The service takes the hold lock, reads `hold_record`, calls `decide`, then `set_hold_if(program, |held| held == read, reason, None, Some(under(Check, digest)))` or `lift_hold_if(program, |r| r == &read)` (E1's `limit`/`failing` are never matched by a set or a lift of this plan); a store error is logged by kind (`a program's hold could not be kept`, no program text) and the check's result is still stored. `heard`: `ProgramsUpdated` and a `PluginUpdated` of a plugin that is an agent provider mark the agents rows changed (`changed()` as `SecretsUpdated` does) as well as stale; the follower never reacts to its own `SignInsUpdated`. `check_plugin` for a row with no declared check re-derives the row from `secrets.overview()` after A1's check and returns its `Checked` (state from `rows::plugin_reading`, `at` now) so `record_end` and `log_end` see it.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — two commits, each after its own full check: 10a `feat(server): a check holds or lifts a program as the design says`; 10b `feat(server): plugin rows back off and agents rows re-check without looping`.

---

### Task 11: The assignment route and the sessions

**Built as two commits, each reviewed by its own reviewer; the plan stays at twelve tasks.** **11a:** the agent service's concurrency: `Slot::SignInChange` and every `match` on `Slot`, the gates in `execution.rs` and `polish.rs` and the `test-util` hook, `quiet_program`, `open_agents_of`, `forget_harness_sessions`, and the tests in `service/tests.rs`, among them `quiet_program_refuses_while_a_start_is_held_at_the_hook_and_succeeds_once_it_is_released` (a start held at the async hook: `quiet_program` refuses and reserves nothing; after the release it succeeds; `quiet_program` is testable before the trait exists). **11b:** the route, `assign`, the traits and their adapter, the errors, the client, the asked-count re-check, and the `sign_ins_api.rs` tests, among them the route's start-in-flight proof.

`PUT /v1/sign-ins/agents/{program}`: validate, refuse, keep, make the folder, forget the sessions, check again. The client's call. The quiet window closes the starts too.

**Files:**
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInService::assign`, `AgentSessions`, `QuietAgents`, `SignInError` variants)
- Modify: `crates/server/src/api/sign_ins.rs` (route; the `From<SignInError> for ApiError` match, about lines 73-92), `crates/server/src/api/mod.rs` (the route; the handler holds `s.sign_ins` and `s.service`, the agent service's field in `AppState`)
- Modify: `crates/server/src/service/mod.rs` (`Slot::SignInChange`; the program start gates), `crates/server/src/service/turn.rs` (every `match` on `Slot`: about lines 153, 162 and 176-177 — `SignInChange` answers `TurnInProgress` to a message and never counts as a turn in `running_agent_count` or `turn_in_flight`), `crates/server/src/service/agents.rs` (the close at about line 246: a close in the quiet window answers `TurnInProgress`; `AgentService::quiet_program`, `AgentService::start_gate`), `crates/server/src/store/agents.rs` (`open_agents_of`, `forget_harness_sessions`)
- Modify: `crates/server/src/intents/execution.rs` (also a hook under `test-util`, its own type, `AfterEnvHook`, **async** (it returns a future that `launch_agent` awaits, so a test holds a start without blocking a thread; `StartHook`, a sync `Fn(IntentId)`, is untouched), set by `IntentService::set_after_env_hook` and awaited in `launch_agent` between `agent_env` and the agent's making: it holds the start there, and `admit_again`, now on `main`, runs after it; the existing `run_start_hook` runs before `launch_agent` and cannot do this), `crates/server/src/intents/polish.rs` (each takes `start_gate(program)`'s shared side before it resolves its environment and holds it, as a local `tokio::sync::OwnedRwLockReadGuard` so every early return and a panic release it, until the start has **ended**: an intent start's guard is returned by `launch_agent` with the agent's id and dropped by `start_reserved` after the intent's save and any `discard_agent` (`execution.rs`, not when `send_message_with` returns); a polish pass's is held from before `pass_env` until `run_structured` returns)
- Modify: `crates/client/src/api/sign_ins.rs` (`assign_agents`)
- Test: `crates/server/tests/sign_ins_api.rs`, `crates/server/src/service/tests.rs`, `crates/client/tests/`

**Interfaces:**
- Consumes: Task 1's `SignInAgentsRequest`; Task 4's rules; Task 7's folder; Task 10's reconcile; `AgentService::reserve` machinery.
- Produces:
  ```rust
  /// What the route lends the sign-in service: the agent service's side of a change of folder.
  #[async_trait] pub trait AgentSessions: Send + Sync {
      /// Closes the program's start gate, then reserves every open host agent of `program` with `Slot::SignInChange`;
      /// `Err` (nothing taken) when a start of it is in flight or a turn of one of its agents is.
      async fn quiet(&self, program: AgentProgram) -> Result<Box<dyn QuietAgents>, AgentsBusy>;
  }
  #[async_trait] pub trait QuietAgents: Send { async fn forget_sessions(self: Box<Self>); }   // drops the reservations and the gate after
  impl SignInService {
      /// # Errors  (each a `SignInError`)
      pub async fn assign(&self, program: AgentProgram, request: &SignInAgentsRequest, sessions: &dyn AgentSessions) -> Result<(), SignInError>;
  }
  pub enum SignInError { …plan 1's, InvalidLabel(LabelError), InvalidDate, AssignedInFile{program, name}, OwnFolderNotOffered, TurnInProgress{program}, FolderNotMade(io), Save(StoreError) }
  // client
  pub async fn assign_agents(&self, program: AgentProgram, choice: SignInChoice, label: Option<&str>, assigned_on: Option<&str>) -> Result<(), ClientError>;
  ```
  The start gate is one `tokio::sync::RwLock<()>` per program: a start (an intent's start, a polish pass) holds its shared side from before `agent_env_checked` until it has ended (an owned read guard held as a local: Files above); `quiet` takes the exclusive side with `try_write` (a start in flight refuses it); a start meeting the exclusive side waits (the window is a save and an UPDATE). A direct message to an open agent is covered by `Slot::SignInChange`: `send_message` reserves before it resolves the environment.
  The errors' words (design, daemon wording): 400 `invalid_label`: `A label is 1 to 60 characters on one line.` or `That looks like a token. A label is a name for the subscription, such as "Max (personal)".`; 400 `invalid_date`: `The date is YYYY-MM-DD and not after today.`; 409 `sign_in_assigned_in_file`: `PROGRAM's sign-in is assigned in secrets.toml (NAME). Remove it in Settings, Secrets first.`; 409 `own_folder_not_offered`: `agy keeps its login for the whole user, so a daemon cannot have an agy sign-in folder of its own. Give it a Gemini API key (GEMINI_API_KEY) instead.`; 409 `turn_in_progress`: `A turn of a PROGRAM agent is running. Change PROGRAM's sign-in folder when none is running.`; 500 `io_error`: `This daemon's sign-in folder could not be made.` / `The sign-in settings could not be saved.`; 400 `bad_request`: `the body must be {"choice": "machine", "own_folder" or "secrets", "label": <text or null>, "assigned_on": <YYYY-MM-DD or null>}`; 400 `unknown_program` (E1's).

  **A check already under way** answers the request of `begin` (plan 1: "the check of the row that is under way, or a new one"), so each row keeps a **count of what was asked of it** (`asked`, in `sign_ins/mod.rs`), raised by `assign` and by `sign_out`; a check records the count when it begins, and one that ends with an older count than its row's is run once more as a person's (so `by_person` stays true). A sign-out changes no record (the choice stays `own_folder`), which is why the count, not the record, decides. **Order inside `assign`** (it takes plan 1's `Inner.settings` mutex, so it races no interval change or sign-out): validate body (label, date) → refuse `own_folder` for agy → refuse `own_folder` while `[agent_env]` names one of the program's sign-in variables (names only, from the overview) → if the choice changes to or from `own_folder`, `sessions.quiet(program)` (409 `turn_in_progress`, nothing changed) → make the folder (`own_folder` only) → set `assigned_on` to today when the choice changed and none was given → save the record → forget sessions, drop the reservations and the gate → reconcile `gone` (Task 10) → **start the row's check at once as a person's** (`Trigger::Request`, as `POST /check` does, not `Trigger::Change`, which waits up to `RECENT` = 60 s), so the table's `by_person` is true and the row never shows the old state for a minute. A failure at any step before the save changes nothing: the reservations drop, the folder made stays (it holds nothing). `machine` is accepted with or without variables named; `secrets` with none named is accepted and holds `gone`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // tests/sign_ins_api.rs (router + real service over a stand-in; the agent service is the fixture's, over a blocking fake harness)
  #[tokio::test]
  async fn changing_to_own_folder_is_refused_while_a_turn_runs_and_forgets_nothing() {
      let fx = Fx::with_turn_in_flight().await;                      // an open Claude Code agent with a session id and a turn held by the fake harness
      let before = fx.record_bytes().await;
      let refused = fx.put_agents("claude_code", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await;
      assert_eq!((refused.status(), refused.code()), (409, "turn_in_progress"));
      assert_eq!(refused.message(), "A turn of a Claude Code agent is running. Change Claude Code's sign-in folder when none is running.");
      assert_eq!(fx.agent_session().await.as_deref(), Some("s1"));
      assert_eq!(fx.record_bytes().await, before);
      assert!(!fx.home().join("claude-config").exists() || fx.folder_is_empty().await);
  }

  #[tokio::test]
  async fn changing_to_own_folder_forgets_every_open_agents_session_and_keeps_its_chat() {
      let fx = Fx::with_agents(&[("a1", AgentProgram::ClaudeCode), ("a2", AgentProgram::ClaudeCode), ("c1", AgentProgram::Codex)], /* one closed Claude Code agent */ true).await;
      let answer = fx.put_agents("claude_code", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await;
      assert_eq!(answer.status(), 204);
      assert_eq!([fx.session("a1").await, fx.session("a2").await], [None, None]);
      assert_eq!(fx.session("c1").await.as_deref(), Some("s1"));         // another program: untouched
      assert_eq!(fx.session_of_closed().await.as_deref(), Some("s1"));    // a closed agent: untouched
      assert_eq!(fx.message_count("a1").await, fx.messages_before("a1"));  // the chat stays
      assert_eq!(fx.next_resume_session_id("a1").await, None);             // a later message starts a new session
      assert_mode_0700(&fx.home().join("claude-config"));
      assert!(fx.folder_is_empty().await);
  }

  #[tokio::test]
  async fn a_label_or_date_change_alone_forgets_nothing_and_refuses_nothing_while_a_turn_runs() {
      let fx = Fx::with_turn_in_flight_assigned(SignInChoice::OwnFolder).await;
      let answer = fx.put_agents("claude_code", json!({"choice": "own_folder", "label": "Second seat", "assigned_on": "2026-12-01"})).await;
      assert_eq!(answer.status(), 204);
      assert_eq!(fx.agent_session().await.as_deref(), Some("s1"));
      assert_eq!(fx.row("agents:claude_code").await.agents.unwrap().label.as_deref(), Some("Second seat"));
  }

  #[tokio::test]
  async fn a_failed_save_forgets_nothing() {
      let fx = Fx::with_failing_settings_write().await;
      let answer = fx.put_agents("claude_code", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await;
      assert_eq!((answer.status(), answer.code()), (500, "io_error"));
      assert_eq!(fx.agent_session().await.as_deref(), Some("s1"));
      assert_eq!(fx.send_message("again").await.status(), 202);            // the reservations were released
  }

  #[tokio::test]
  async fn a_folder_change_is_refused_while_a_start_is_in_flight_and_the_next_start_runs_under_the_folder() {
      let fx = Fx::with_a_start_held_after_its_environment().await;       // blocked by the async `AfterEnvHook` below, between `agent_env` and the agent's making
      let early = fx.put_agents("claude_code", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await;
      assert_eq!((early.status(), early.code()), (409, "turn_in_progress"));   // refused while the start is in flight
      fx.release_the_start().await;
      fx.wait_for_first_turn().await;
      fx.put_agents("claude_code", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await.assert_status(204);
      fx.start_another_intent().await;
      assert_eq!(fx.env_names_of_last_turn().await.get("CLAUDE_CONFIG_DIR").map(String::as_str), Some(fx.home().join("claude-config").to_str().unwrap()));
  }

  #[tokio::test]
  async fn own_folder_is_refused_for_agy_and_while_the_file_names_a_sign_in_variable_and_the_answers_repeat_nothing() {
      let fx = Fx::start().await;
      let agy = fx.put_agents("agy", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await;
      assert_eq!((agy.status(), agy.code()), (409, "own_folder_not_offered"));
      fx.set_agent_env("CLAUDE_CODE_OAUTH_TOKEN", "TOKEN_SOURCE").await;
      let named = fx.put_agents("claude_code", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await;
      assert_eq!((named.status(), named.code()), (409, "sign_in_assigned_in_file"));
      assert_eq!(named.message(), "Claude Code's sign-in is assigned in secrets.toml (CLAUDE_CODE_OAUTH_TOKEN). Remove it in Settings, Secrets first.");
      for (label, date, code) in [("a".repeat(61), None, "invalid_label"), ("two\nlines".into(), None, "invalid_label"), ("sk-ant-oat01-LEAK-5ecret".into(), None, "invalid_label"),
                                  ("AIzaLEAK-5ecret x".into(), None, "invalid_label"), ("Fine".into(), Some("2999-01-01"), "invalid_date")] {
          let bad = fx.put_agents("claude_code", json!({"choice": "machine", "label": label, "assigned_on": date})).await;
          assert_eq!((bad.status(), bad.code()), (400, code));
          assert!(!bad.body_text().contains("LEAK-5ecret") && !bad.body_text().contains(&label) && !bad.body_text().contains("2999"));
      }
  }

  #[tokio::test]
  async fn secrets_with_no_variable_is_accepted_and_is_the_hold_gone_until_a_pointer_is_set_or_machine_is_chosen() {
      let fx = Fx::start().await;
      fx.put_agents("claude_code", json!({"choice": "secrets", "label": null, "assigned_on": null})).await.assert_status(204);
      assert_eq!(fx.programs.hold_record(AgentProgram::ClaudeCode).unwrap().reason, HoldReason::Gone);
      assert_eq!(fx.send_message("hi").await.code(), "program_held");
      fx.put_agents("claude_code", json!({"choice": "machine", "label": null, "assigned_on": null})).await.assert_status(204);
      assert!(fx.programs.hold_record(AgentProgram::ClaudeCode).is_none());
  }

  #[tokio::test]
  async fn a_put_during_a_running_check_still_shows_the_new_assignment() {
      let fx = Fx::with_a_check_in_flight().await;                          // `FAKE_CLAUDE_AUTH_SLEEP`: a check begun under the old record
      fx.put_agents("claude_code", json!({"choice": "own_folder", "label": null, "assigned_on": null})).await.assert_status(204);
      fx.finish_the_running_check().await;
      assert_eq!(fx.auth_runs().await, 2, "the finished check was run again under the new record");
      assert_eq!(fx.row("agents:claude_code").await.agents.unwrap().choice, SignInChoice::OwnFolder);
  }

  #[tokio::test]
  async fn changing_the_choice_while_it_runs_reconciles_the_hold() {
      // Task 10's two restart cases, while the service runs and through the route: `secrets` with no variable holds `gone`; PUT `machine`
      // lifts it on a signed-out machine and sets nothing; with a token in `[agent_env]` and the stand-in signed out, `secrets` holds `signed_out`,
      // then PUT `machine` with the variable removed lifts it (a check-made hold ends with the assignment).
  }

  #[tokio::test]
  async fn the_assignment_is_kept_across_a_restart_and_the_date_is_today_when_the_choice_changed_and_the_row_is_checked_at_once() {
      // PUT own_folder with no date: the stored date is today; restart the service over the same store: the row says the same;
      // the first GET after the 204 already shows the check's state (no 60 s wait): the stand-in's auth log has one `auth status --json`.
  }
  ```
  `service/tests.rs`: `quiet_program_reserves_only_open_host_agents_of_that_program` (a message to a reserved agent is refused `turn_in_progress`, a close answers `turn_in_progress`, `running_agent_count` stays 0; the reservations release when the guard drops, also on a panic); `quiet_program_refuses_without_taking_any_when_one_is_busy`; `a_start_waits_at_a_closed_gate_and_proceeds_after`. `crates/client`: `assign_agents_sends_the_body_the_design_names` and `the_clients_error_carries_the_daemons_code`.
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** The route runs `assign` through `detached` as the settings route does and builds the adapter (`struct AgentServiceSessions(AgentService)`). `quiet_program` reads the open agents with `Store::open_agents_of(program)` (a host agent is any agent until B4's `isolation` exists: the query takes the filter when it does, merge note (c)), reserves each with `Slot::SignInChange`, and releases every reservation it took when one is taken. `forget_harness_sessions(ids)` is one `UPDATE agents SET harness_session_id = NULL WHERE id IN (…)`; no message is touched. A refusal never repeats the label, the date or a variable's value (the variable's NAME is the design's own sentence).
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server -p smithagents-client`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — two commits, each after its own full check: 11a `feat(server): quiet a program's agents and starts for a change of folder`; 11b `feat(server): assigning a sign-in to a program's agents`.

---

### Task 12: The sign-out route

The one sign-out the daemon runs: Claude Code's own folder. Everything else stays a command the app shows. What `logout` ends is **confirmed by real run R4** (`recordings/claude/R4-R6-FINDINGS.md`): with a configuration folder of its own it ends only that folder's login, exit 0, and the folder then reads `loggedIn: false`, `authMethod: none`, exit 1; the machine's own login is untouched.

**Files:**
- Modify: `crates/server/src/sign_ins/claude.rs` (`run_auth_command`: `run_status` generalised to arguments; `auth status` and `auth logout` share it; `run_auth_status` keeps its signature)
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInService::sign_out`), `crates/server/src/sign_ins/sources.rs` (`SignInSources::sign_out`; the `Fake` source and `tests/sign_ins_api.rs`'s `FakeSources` get it)
- Modify: `crates/server/src/api/sign_ins.rs`, `crates/server/src/api/mod.rs` (route)
- Modify: `crates/client/src/api/sign_ins.rs` (`sign_agents_out`)
- Modify: `crates/server/tests/bin/fake-claude`: B4's guard line (line 2, `[ -z "$STAND_IN_WARM_UP" ] || exit 0`, with its header line as B4's Task 3 Step 1 gives it) if absent; then `FAKE_CLAUDE_AUTH_LOGOUT_EXIT` (exit code of `auth logout`, default 0), `FAKE_CLAUDE_AUTH_FOLDER_LOG` (one line per `auth` run: the value of `CLAUDE_CONFIG_DIR` or `-`), and: a successful `auth logout` writes `{"loggedIn":false,"authMethod":"none"}` into `FAKE_CLAUDE_AUTH_STATUS_FILE` when it is set (so a later `auth status` answers signed out). The header documents each.
- Test: `claude.rs`, `crates/server/tests/sign_ins_api.rs`

**Interfaces:**
- Consumes: Task 7's environment (`agent_env_checked` with the folder); Task 10's reconcile; Task 5's `outcome`.
- Produces:
  ```rust
  pub async fn run_auth_command(file: &Path, args: &[&str], given: &AgentEnv, rules: &SignInRules, fixed: &[(String, String)], home: &Path, timeout: Duration) -> StatusRun;
  impl SignInService { /// # Errors  NotOwnFolder, ProgramUnavailable(sentence), CommandFailed{program, status}, TimedOut{program}, FolderNotMade(io), Save…
      pub async fn sign_out(&self, program: AgentProgram) -> Result<(), SignInError>; }
  ```
  `sign_out(claude_code)` takes plan 1's `Inner.settings` mutex (one at a time with `assign`). It is refused 409 `not_own_folder` (`Only this daemon's own sign-in folder can be signed out from here.`) unless the choice is `own_folder`; for a program the daemon cannot run (Codex, agy) refused with E1's 409 `program_unavailable` and `Unusable::for_message`. Otherwise it **builds the environment and checks that it names the rule's folder variable with exactly the own folder's path; if not it refuses (500 `io_error`, `This daemon's sign-in folder could not be made.`, or the environment's own sentence) and runs nothing**, so the machine's own login can never be the one that is signed out. Then `claude auth logout` runs with that environment, in the daemon's home, standard input closed, output and standard error dropped unread, a process group of its own, at most 10 seconds; exit 0 is 204; another exit is 502 `command_failed` `Claude Code could not sign out (exit status N).`; the timeout `Claude Code did not sign out within 10 s.`; a missing program `Claude Code was not found on the machine the daemon runs on.` (the check's sentence, with `command_failed`). Then the row is checked again as a person's check (`Trigger::Request`, raising the row's asked-count of Task 11b, so a check already under way is run once more): `auth status` exits 1, the row is `signed_out` and Task 10 holds the program (`signed_out`, assigned). A second sign-out of an already signed-out folder is the program's own exit status, whatever it is (**R4**).

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn signing_out_an_own_folder_runs_logout_with_that_folder_and_holds_the_program() {
      let fx = Fx::own_folder_signed_in().await;                       // fake-claude: status answers signed in (printing the daemon's folder as `configDirectory`, or none: Task 5) until a logout flips FAKE_CLAUDE_AUTH_STATUS_FILE
      fx.sign_out("claude_code").await.assert_status(204);
      let log = fx.auth_log();
      assert_eq!(log.lines().filter(|l| *l == "auth logout").count(), 1);
      let tail: Vec<_> = log.lines().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect();
      assert_eq!(tail, ["auth logout", "auth status --json"]);         // the tail: a start or change check may precede it
      let own = fx.home().join("claude-config");
      assert!(fx.auth_folders().iter().all(|f| f == own.to_str().unwrap()), "every auth run had the own folder");
      let row = fx.row("agents:claude_code").await;
      assert_eq!(row.state, SignInState::SignedOut);
      assert_eq!(row.agents.unwrap().hold.unwrap().reason, SignInHoldReason::SignedOut);
      let message = fx.send_message("hi").await;
      assert_eq!((message.status(), message.code()), (409, "program_held"));
  }

  #[tokio::test]
  async fn only_an_own_folder_is_signed_out_from_here() {
      for choice in ["machine", "secrets"] {
          let fx = Fx::start_assigned_by_name("claude_code", choice).await;
          let refused = fx.sign_out("claude_code").await;
          assert_eq!((refused.status(), refused.code()), (409, "not_own_folder"));
          assert_eq!(refused.message(), "Only this daemon's own sign-in folder can be signed out from here.");
          assert!(!fx.auth_log().contains("auth logout"));
      }
      let fx = Fx::start_assigned_by_name("codex", "own_folder").await;
      let codex = fx.sign_out("codex").await;
      assert_eq!((codex.status(), codex.code()), (409, "program_unavailable"));
      assert!(!fx.row("agents:codex").await.sign_out.unwrap().by_daemon);
  }

  #[tokio::test]
  async fn a_logout_never_runs_without_the_own_folder_in_its_environment() {
      let fx = Fx::own_folder_signed_in().await;
      fx.replace_the_folder_with_a_file().await;                       // `make_own_folder` fails: the path is a file
      let refused = fx.sign_out("claude_code").await;
      assert_eq!((refused.status(), refused.code()), (500, "io_error"));
      assert!(!fx.auth_log().contains("auth logout"), "nothing ran");
  }

  #[tokio::test]
  async fn a_logout_that_fails_or_hangs_answers_a_fixed_sentence_and_never_what_it_printed() {
      let fx = Fx::own_folder_signed_in_with(&[("FAKE_CLAUDE_AUTH_LOGOUT_EXIT", "3"), ("FAKE_CLAUDE_AUTH_PRINTS", "LEAK-5ecret")]).await;
      let failed = fx.sign_out("claude_code").await;
      assert_eq!((failed.status(), failed.code()), (502, "command_failed"));
      assert_eq!(failed.message(), "Claude Code could not sign out (exit status 3).");
      let slow = Fx::own_folder_signed_in_with_timeout(Duration::from_millis(300), &[("FAKE_CLAUDE_AUTH_SLEEP", "5")]).await.sign_out("claude_code").await;
      assert_eq!((slow.status(), slow.code()), (502, "command_failed"));
      assert_eq!(slow.message(), "Claude Code did not sign out within 10 s.");
      for text in [failed.body_text(), slow.body_text(), fx.events_text(), fx.log_text()] { assert!(!text.contains("LEAK-5ecret")); }
  }

  #[tokio::test]
  async fn a_sign_out_while_a_check_is_held_ends_signed_out_with_the_hold_set_and_two_status_runs() {
      let fx = Fx::own_folder_signed_in().await;
      fx.hold_the_next_status_run().await;                              // FAKE_CLAUDE_AUTH_HOLD_FILE: a check begun before the logout is held
      fx.start_a_check().await;
      fx.sign_out("claude_code").await.assert_status(204);
      fx.release_the_held_status_run().await;
      fx.wait_for_checks_to_end().await;
      let row = fx.row("agents:claude_code").await;
      assert_eq!(row.state, SignInState::SignedOut);
      assert_eq!(row.agents.unwrap().hold.unwrap().reason, SignInHoldReason::SignedOut);
      assert_eq!(fx.auth_log().lines().filter(|l| *l == "auth status --json").count(), 2, "the held check, then the one the asked-count ran");
  }

  #[tokio::test]
  async fn the_daemon_never_signs_in_whatever_route_is_driven() {
      let fx = Fx::own_folder_signed_in().await;
      fx.drive_every_route().await;                                    // GET, check all, PUT x3 choices, sign-out
      let log = fx.auth_log();
      for line in log.lines() { assert!(matches!(line, "auth status --json" | "auth logout"), "{line}"); }
      assert!(!fx.vault_calls().contains("login") && !fx.gh_calls().contains("auth login"));
  }
  ```
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.** `run_auth_command` is the one body of `run_status` with its arguments and timeout given; `run_auth_status` calls it. The route is `detached`.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server -p smithagents-client`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): signing out a program's own folder`.

---

## Real runs this plan needs

The coordinator makes them (decision 141: an own configuration folder, `env -i`, never a test, a check or a builder), findings under `.superpowers/roadmap/recordings/claude/`. **R3, R4 and R6 are made (2026-12-06, decision 164)**, with the owner's word for the sign-in in a scratch folder; their findings are in the table, and what they changed is in Decision 13. Plan 1's run R2 showed `claude auth status --json` in an empty own folder reads `loggedIn: false` (it does not read the machine's login) and prints `configDirectory`.

| Run | Program, command | What it shows | Code a disagreement would change |
| --- | --- | --- | --- |
| R3 | **Made, both parts (2026-12-06; `recordings/claude/R3-FINDINGS.md` for the path part, `recordings/claude/R4-R6-FINDINGS.md` for the fields).** Part 1: `claude auth status --json` in empty own folders given through a link, with a trailing slash, and as a symbolic link; no sign-in, nothing spent. Part 2: the fields of a signed-in answer, in a scratch folder the owner signed in | Part 1: Claude Code prints `configDirectory` exactly as given (never canonicalised; a slash and a link's path kept), and `auth status` writes a `backups` folder into the config folder. Part 2: the account is `email`, the organization `orgName` (not `organization`), plus `subscriptionType` and `loginExpiresAt` (ISO 8601 with milliseconds and `Z`) | **Task 5** (the folder switch holds by default; the canonical comparison on both sides is kept; the organization is read from `orgName`), Task 6 (the account in the row) |
| R4 | **Made (2026-12-06; `recordings/claude/R4-R6-FINDINGS.md`).** `claude auth logout` with that `CLAUDE_CONFIG_DIR`, then `auth status` there and in the owner's own login | exit 0 and one line on standard output; the folder then reads `loggedIn: false`, `authMethod: none`, exit 1; the owner's own login was untouched, so it ends only this folder's login | **Task 12** (the sign-out route; the merge hold is lifted) |
| R5 | `claude -p --resume <invented id>` in an empty own folder (an error before any model request, nothing spent); optionally one short real turn in folder A, then `--resume` of its id in folder B | whether a session of one folder cannot be resumed under another, and what the failure looks like | **Task 11** (whether forgetting sessions is needed at all) |
| R6 | **Made (2026-12-06; `recordings/claude/R4-R6-FINDINGS.md`).** one short real `claude -p` turn in the logged-in own folder, permissions bypassed (spends a few cents) | exit 0, `is_error: false`; the `system/init` `apiKeySource` of a claude.ai login under the folder is `none`, so any other source there means another credential was used | **Tasks 8 and 9** (the readings; `SignInOptions::hold_on_other_key_under_own_folder` now defaults to `true`) |
| (parked) | Codex C1 to C6; agy's signed-out `/usage` | the Codex check, its refusal line, agy's signed-out output | A2 plan 4 |

## After the last task

- `PROTOCOL` is set again on the rebased `main` by the coordinator (Task 1 wrote `main`'s number at build plus one).
- A person can `PUT` an assignment and `POST` a sign-out with the client; the app's screens are plan 3's. The app's own sentences (`Assigned: …`, `The last turn, <time>, …`) are plan 3's, from `agents.choice`, `variables`, `last_turn.found` and `hold.reason`. Plan 3 must not offer Try again for `signed_out`, `other_sign_in` or `gone` (E1's route answers the status unchanged).
- A2 plan 4 adds Codex's and agy's checks, readings and sentences on the seams this plan leaves: `RowCheck`, `found_of`'s `Ran`, `hold_sentence`'s agy variant, `TurnRefusal`, the sign-out of `codex logout`.
- Merge record of plans 2 and 3: **a rollback to `main` costs** (the guide's "Going back" says both): `main`'s agent environment source is the secrets service, so an `own_folder` program's agents run on the machine's own login (another subscription) without a word, and every stored session made in the folder fails once on resume; a hold with a new reason reads `unrecognised` and nothing on `main` lifts it (the way out is the newer daemon or deleting the row).
- The seconds between `fix/start-admits-again`'s look and a start's first turn (the worktree's making) stay a known gap (decision 155's, narrowed by decision 161), said in the guide.

---

## Carried to plan 3

Old Tasks 11 and 12 of this plan, kept whole with the pre-flight's rulings applied (S19, S25, S30's split by file into two commits, W8, W14, S24). Plan 3's brief takes them; they are built first on the same branch, before the app's tasks, so the proofs run before the joint merge.

### Task A: The proofs on real daemons (two commits)

What the design's "Worth a test" list needs that only a real process shows. **Commit 1: `crates/smithagentsd/tests/daemon_process.rs`. Commit 2: `crates/server/tests/sign_ins.rs`** (the in-process ones). Each commit runs the full check. A stand-in is given as the daemon's `--claude-bin` through the guarded `shell_script` wrapper the plan-1 tests build; each daemon is given `test_support::no_agy_or_codex(dir)`; the two-daemon test sets made-up values (`k-1`, `t-1`) in each child's environment, never the test's own.

- [ ] **Step 1: Write the tests**

  ```rust
  // daemon_process.rs, each a real `smithagentsd` over its own home and a stand-in claude (guard asserted and set)
  #[test]
  fn two_daemons_two_homes_each_check_and_turn_ran_with_its_own_folder_and_neither_inherited_a_key() {
      let (a, b) = (Daemon::start_with_env(&[("ANTHROPIC_API_KEY", "k-1"), ("CLAUDE_CODE_OAUTH_TOKEN", "t-1")]), Daemon::start_with_env(&[("ANTHROPIC_API_KEY", "k-1"), ("CLAUDE_CODE_OAUTH_TOKEN", "t-1")]));
      for d in [&a, &b] { d.client().assign_agents(AgentProgram::ClaudeCode, SignInChoice::OwnFolder, Some("Max (personal)"), None).unwrap(); d.send_a_message(); d.check_all(); }
      assert_eq!(a.auth_folders_seen().into_iter().collect::<HashSet<_>>(), HashSet::from([a.home().join("claude-config")]));
      assert_eq!(b.turn_folders_seen(), [b.home().join("claude-config")]);
      assert_ne!(a.home(), b.home());
      for d in [&a, &b] { assert!(!d.env_names_seen().contains("ANTHROPIC_API_KEY") && !d.env_names_seen().contains("CLAUDE_CODE_OAUTH_TOKEN")); }
  }

  #[test]
  fn five_queued_intents_one_refused_turn_the_other_four_wait_and_check_now_starts_the_next() {
      // queue limit 1, a stand-in whose first turn is `claude_stream_auth_failed.jsonl`:
      let d = Daemon::start_with_queue_limit(1);
      let ids = d.queue_five_intents();
      d.wait_until_first_turn_ended();
      for id in &ids[1..] {
          let intent = d.intent(id);
          assert_eq!((intent.state, intent.last_start_error), (IntentState::Queued, None));
      }
      assert_eq!(d.agents_made(), 1);                                      // nothing was made for the four: no agent row, no worktree, no branch
      assert_eq!(d.worktrees().len(), 1);
      assert_eq!(d.intents_queued_without_a_start_error(), 4);             // not `waiting`: that counts a timed hold's intents only
      let direct = d.send_to_first_agent("again");
      assert_eq!((direct.status(), direct.code()), (409, "program_held"));
      assert_eq!(d.program_hold_reason(AgentProgram::ClaudeCode), Some(HoldReason::Refused));
      d.flip_stand_in_to_the_good_stream();
      d.client().check_sign_ins().unwrap();                                // a person's check lifts it
      assert!(d.program_hold_reason(AgentProgram::ClaudeCode).is_none());
      d.wait_until(|d| d.intent(&ids[1]).state != IntentState::Queued);    // `programs_updated` woke the scheduler; no other step
  }

  #[test]
  fn the_hold_survives_a_restart_of_the_real_daemon_and_a_changed_assignment_with_its_check_lifts_it() {
      let mut d = Daemon::start_assigned(SignInChoice::Secrets, &[("CLAUDE_CODE_OAUTH_TOKEN", "TOKEN_SOURCE")]);
      d.refuse_a_turn();                                                   // hold `refused`, `under` `turn:`
      d.restart();
      assert_eq!(d.program_hold_reason(AgentProgram::ClaudeCode), Some(HoldReason::Refused));
      assert_eq!(d.sign_in_row("agents:claude_code").state, SignInState::Refused);
      d.client().assign_agents(AgentProgram::ClaudeCode, SignInChoice::OwnFolder, None, None).unwrap();   // the digest changes, a person's check follows
      assert!(d.program_hold_reason(AgentProgram::ClaudeCode).is_none());
  }

  #[test]
  fn a_home_from_before_this_plan_is_machine_for_every_program_and_its_agents_get_what_they_got() {
      // a home with a CLAUDE_CODE_OAUTH_TOKEN in [agent_env] and a plan-1 `sign_ins` record (version 2, no `agents`):
      let mut d = Daemon::start_plan_one_home(&[("CLAUDE_CODE_OAUTH_TOKEN", "TOKEN_SOURCE")]);
      for p in ["claude_code", "agy", "codex"] { assert_eq!(d.sign_in_row(&format!("agents:{p}")).agents.unwrap().choice, SignInChoice::Machine); }
      d.send_a_message();
      assert_eq!(d.last_turn_env_names(), d.expected_names_of(&["CLAUDE_CODE_OAUTH_TOKEN"]));   // exactly [agent_env]'s plus the fixed ones
      d.remove_agent_env("CLAUDE_CODE_OAUTH_TOKEN");
      assert!(d.program_hold_reason(AgentProgram::ClaudeCode).is_none());                        // `machine`: the machine's sign-in again, no hold
      d.set_agent_env("CLAUDE_CODE_OAUTH_TOKEN", "TOKEN_SOURCE");
      d.client().assign_agents(AgentProgram::ClaudeCode, SignInChoice::Secrets, None, None).unwrap();   // "Keep it"
      d.remove_agent_env("CLAUDE_CODE_OAUTH_TOKEN");
      let refused = d.send_to_first_agent("hi");
      assert_eq!((refused.status(), refused.code()), (409, "program_held"));                    // the gone sentence
  }

  #[test]
  fn nothing_a_check_a_turn_or_a_sign_out_printed_leaves_the_daemon() {
      // plan 1's leak test, extended: `auth status` answers the marker JSON (token LEAK-5ecret, email, organization, subscription),
      // writes the marker to stderr, `auth logout` prints it on both streams.
      let d = Daemon::start_assigned_with_marker_stand_in(SignInChoice::OwnFolder, "Max (personal)");
      d.check_all(); d.send_a_message(); d.client().sign_agents_out(AgentProgram::ClaudeCode).ok();
      let leaked = d.everything_outside_the_overview();                    // answers, events, the database and its WAL (running and after), the log
      for needle in ["LEAK-5ecret", "Max (personal)", d.home().join("claude-config").to_str().unwrap(), "dev@build.example", "Example Org"] {
          assert!(!leaked.contains(needle), "{needle}");
      }
      assert!(d.overview_text().contains("dev@build.example"));            // the account values are in GET /v1/sign-ins and nowhere else
      let under = d.stored_under(AgentProgram::ClaudeCode);                // read back from the store
      assert!(regex::Regex::new(r"^(check|turn):[0-9a-f]{64}$").unwrap().is_match(&under));
      assert!(!leaked.contains(&under[under.find(':').unwrap() + 1..]));
  }
  ```
  `crates/server/tests/sign_ins.rs` (second commit):
  ```rust
  #[tokio::test]
  async fn a_turn_refused_while_the_choice_is_secrets_with_no_variable_never_runs() {
      let fx = Fx::start_assigned(AgentProgram::ClaudeCode, SignInChoice::Secrets).await;       // the token flow half done
      let refused = fx.send_message("hi").await;
      assert_eq!((refused.status(), refused.code()), (409, "program_held"));
      assert!(!fx.stand_in_args_file_exists(), "the stand-in never ran");
  }
  #[tokio::test]
  async fn the_organization_is_read_as_the_sdk_spells_it_and_a_misspelling_shows_none() {
      let spelled = fx_with_status(r#"{"loggedIn": true, "authMethod": "claude.ai", "orgName": "Example Org", "subscriptionType": "max"}"#).await;
      assert_eq!(spelled.row("agents:claude_code").await.agents.unwrap().account.unwrap().organization.as_deref(), Some("Example Org"));
      let misspelled = fx_with_status(r#"{"loggedIn": true, "authMethod": "claude.ai", "organization": "Example Org"}"#).await;
      assert!(misspelled.row("agents:claude_code").await.agents.unwrap().account.and_then(|a| a.organization).is_none());   // R3 part 2: Claude Code never prints `organization`
  }
  #[tokio::test]
  async fn a_removed_pointer_through_the_secrets_route_is_refused_with_the_gone_sentence() {
      let fx = Fx::start_assigned_with(AgentProgram::ClaudeCode, SignInChoice::Secrets, &[("CLAUDE_CODE_OAUTH_TOKEN", "TOKEN_SOURCE")]).await;
      fx.delete_agent_env_through_the_route("CLAUDE_CODE_OAUTH_TOKEN").await;                    // A1's route, not a file edit
      let refused = fx.send_message("hi").await;
      assert_eq!((refused.status(), refused.code()), (409, "program_held"));
      assert!(refused.message().starts_with("the sign-in assigned to Claude Code is gone from Secrets"));
  }
  ```
  (The interval-check-in-between assertion that an earlier draft put in the five-intent test needs five minutes of real time: it is Task 10's paused-time test.)
- [ ] **Step 2: Run them** (`cargo test -p smithagentsd --test daemon_process sign_in` and `cargo test -p smithagents-server --test sign_ins`); they are written after Tasks 1 to 12, so they are expected to pass: a failure is a finding against those tasks. A production change in this task is reported as such.
- [ ] **Step 3: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, once per commit; clean. Never prove the tripwire by removing a flag: break something that cannot reach a real program (a marker script given as the `claude`).
- [ ] **Step 4: Commit** — `test(smithagentsd): the sign-in assignment and the hold on real daemons`, then `test(server): the sign-in assignment and the hold in process`.

### Task B: The guides and the words

**Files:**
- Modify: `docs/sign-ins.md` (the "Not built yet" section shrinks; new parts below)
- Modify: `docs/workspaces.md` ("A sign-in per runtime": the assignment, reworded to each runtime's daemon)
- Modify: `docs/agent-programs.md` ("When a program keeps refusing": the new reasons, who sets and lifts them, Try again's rule, the `under` note)
- Modify: `docs/plugins.md` (the agent's environment: the sign-in service is the source; `agent_env_checked`, `note_turn`; `container_git` delegation noted for B4)
- Test: `crates/app/tests/vocabulary.rs` and `crates/server/tests/vocabulary.rs` (run; no edit expected). There is no `crates/server/tests/docs.rs`: the guide is read against the code by hand (Step 3).

- [ ] **Step 1: Write the guide.** `docs/sign-ins.md` gains, each part a heading in its Contents line: **The assignment** (the three choices per program; the recommended one; what a folder stops the agents from reading, the design's list; the label, the date, when it ends; "the account" as plan 1 says), **Several subscriptions, step by step** (the design's steps for one computer and an SSH runtime, with the app's screens named as plan 3 builds them), **When a program's sign-in fails** (the hold, who sets and lifts it, the table of Task 10, "an interval check never lifts a turn's refusal", Try again's rule, Decision 3's one deliberate difference and its cost (one refused turn per start in flight), the known gap after `fix/start-admits-again`, the sentences), **Signing out** (the one the daemon runs; the rest it shows), **The folder is in the daemon's home** (copies and backups: leave out `claude-config/`, `codex-home/`, `agy-home/` and `logs/agy/`; to delete a runtime's data, sign its agents out first; agents can read their own folder, and another runtime's of the same user), **The routes** (the two new, with their errors), **What is kept** (the record's `agents`, the hold row's `under`: `<origin>:<digest>`, never a value; a command's arguments do not count in the digest), **Going back** (both costs: an older daemon honours no assignment, so an `own_folder` program's agents run on the machine's own login, another subscription, and every stored session made in the folder fails once; and a hold with a reason it does not know reads `unrecognised` and Try again never lifts it: an untimed one with no run and nothing set over it stays until that newer daemon runs again; what ends one is its own time (it probes, and a probe's answer lifts it), a known reason set over it, the newer daemon, or deleting the row). Correct plan 1's lines: the `hold` and `last_turn` are filled; a refusal reads `refused` in the row; the `run` line carries the folder. The "not built yet" lines become: Codex's and agy's checks and readings (A2 plan 4), real runs R3 to R6. `docs/workspaces.md`'s "A sign-in per runtime": the assignment replaces the hand-written `[agent_env]` as the way, `[agent_env]` still works and shows "not kept"; every sentence says each runtime's daemon.
- [ ] **Step 2: Run the two vocabulary tests** (`cargo test -p smithagents-server --test vocabulary`, `cargo test -p smithagents-app --test vocabulary`).
- [ ] **Step 3: Read the guide against the code** once, as a stranger: every sentence in the guide's "Every sentence" table is a string the tests above assert; every route, code and word is spelled as the code spells it.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 5: Commit** — `docs: the sign-in assignment and the hold`.
