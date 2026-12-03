# The Programs' Status: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-03.** All five tasks are built, each reviewed on its own, and the branch was reviewed whole with the plan before it. What differs from the tasks as written: a guarded program that this build cannot run reports no check time; New agent and an intent's start also wait for the start's check; listing the plugins publishes no `programs_updated` of its own.

**Goal:** A client can read and check each agent program's status (and git's), hears when one changes, and a program that is not usable refuses a message, a New agent or an intent's start before anything is kept or made, each with the design's sentence; an agent can be given a program, and an intent can name one.

**Architecture:** The status the first half derives in-process (`crate::programs::ProgramService`, from `docs/superpowers/plans/2026-12-01-the-program-of-an-agent.md`) goes on the wire as `smithagents_core::program::ProgramsStatus`, read from the held answers (`GET /v1/programs`, which runs nothing) or after a check (`POST /v1/programs/check`). The service publishes `programs_updated` when a state, version or path changes, whoever's check found it, checks each program this build can run at the daemon's start in the background, and is connected to the agent service, which asks it before it keeps a message, makes an agent or starts an intent.

**Tech Stack:** Rust stable, edition 2021; tokio, serde, axum, reqwest (the client's), thiserror, tracing. No new crate.

**Spec:** `docs/superpowers/specs/2026-11-29-agent-programs-design.md`: the second half of "Suggested split into plans", item 3. Read "Where a program must be" (the check's triggers, the states, git, "A program that is not usable", "A program turned off"), "Routes, events and errors", "Every sentence the daemon writes", "How it is tested" ("The daemon"), "Compatibility". Built before it: `docs/superpowers/plans/2026-12-01-the-program-of-an-agent.md` (read its Decisions; its names are used here as built).

## Scope

In this plan: the wire types of a program's status and git's; `GET /v1/programs`; `POST /v1/programs/check`; `installable`; git's check; `programs_updated`; the check at the daemon's start; a turn whose spawn finds no file checks its program again; 409 `program_unavailable` for a message, a chat and New agent; `POST /v1/agents`' `program`; `PUT /v1/intents/{id}/program`; an intent's start under its program, refused before anything is made and tried again on `programs_updated`; `PROTOCOL`; the client's calls; the guide's second part.

Not in this plan: `hold`, `signed_out`, `POST /v1/programs/{program}/try-again`, `unknown_program` and the program hold (plan 4); agy (plan 5); every screen (plan 6); Codex (plan 7).

**Until plan 6 the app has no Settings, Agent defaults, and so no Install and no Check again there.** The sentences that name them stay as the design gives them, word for word: a vocabulary test and plan 6 read them, and the daemon cannot know which app calls it. Until then the controls are the API's: `POST /v1/plugins/{id}/commands/{name}/install` (built) or an install by hand, and `POST /v1/programs/check` (Task 1). The guide's "Not built yet" says so (Task 5).

## What changes for a person

1. A message or chat to an agent whose program is not usable is refused before it is kept: 409 `program_unavailable` with the program's sentence, where after the first half the message was kept and its turn failed. **The agent's state is left alone and nothing is kept**: after the first half that agent was `Dead` with an `Agent process failed: …` message; now it is as it was, with no message. Under the program guard, so is every message of a daemon started with no `--claude-bin`.
2. An intent whose program is not usable makes nothing: its start error is `could not start the agent: <sentence>`, where after the first half it made an agent, a branch and a worktree whose first turn failed. **What happens next depends on where it was.** An intent that is **Queued** (waiting on a dependency, the queue limit, a limit's hold or a folder) stays Queued and starts by itself at a later pass of the scheduler, once the program is usable. **Send on a Complete intent answers 409 `program_unavailable`, writes the start error, and the intent stays Complete**: nothing starts it later, the person presses Send again.
3. **No timer tries a waiting intent again.** A pass of the scheduler runs on an agent's update, a resolve, a limit's sample, a change of the secrets, and `programs_updated`. A program installed by hand publishes that event when a check finds it: a person's Check again, the next message to any agent of that program once the refusal is 10 seconds old, or the plugins being listed (Decision 10).
4. New agent may name a program; with none it is the runtime's default program (`AgentDefaults::program`, Claude Code until a client sets it). A program that is not usable refuses New agent (409), where after the first half the agent was made and each of its turns failed. That is also so for a `--claude-bin` whose file is gone, a `claude` older than 2.1.331, and a `claude` that is only a shell alias or function (found by neither lookup, today and after).
5. **A feedback Submit, or "Create implementation intent", that starts an intent's agent is refused the same way** when that program is not usable: the error travels as the feedback service's intent error, with the same code and sentence.
6. **Under cargo the app can no longer make an agent.** A daemon started by `cargo run` or a test has the program guard on; with no `--claude-bin`, New agent, a message and an intent's start are each refused (409) with the guard's sentence, where after the first half the agent was made and only its turns failed. `SMITHAGENTS_NO_PROGRAM_LOOKUP=0` runs agents (the comment of `.cargo/config.toml` says all three, Task 5).
7. **A `claude` that is a mise shim whose pinned version is not installed is not refused**: its `--version` fails under the check's settings, so it is `unknown_version`, which is usable; the message is accepted and its turn fails as before, installing nothing (the first half's item 6).
8. **A program the lookup finds but its trust rule refuses reads "not installed"** in the refusal (an untrusted folder, a file another user owns), although its file is there: the sentence is the design's, and the guide says what it means for that person (Task 5; the first half's item 9 names the cases).
9. **The sentences name "Settings, Agent defaults"**, which the app does not have until plan 6 (Scope).
10. At its start the daemon checks, in the background, each program it can run (Claude Code). An app's connect reads the plugin list joining that check where it still runs, not starting another of the same plugin; **the list still waits for agy's and Codex's own checks**, as today (Decision 12). **The first message after a start waits for that check where it still runs** (joined, at most its 10 seconds), where after the first half a turn started its own; on a machine whose `claude --version` is slow, the first reply starts that much later.
11. **A daemon started with a flag publishes one `programs_updated` at its start** (its program's line goes from `unchecked` to what the check found), and its log holds `Claude Code did not say its version; SmithAgents runs it anyway.` once when the flag's file prints no version.

## Global Constraints

- **A real run of `claude`, `agy` or `codex` spends the owner's money. No test, no task step, no implementer and no reviewer ever runs one, also not with `--version`**, nor a real `mise`, `node`, `npm` or `gh`. Stand-ins only (`tests/bin/fake-claude`, scripts a test writes into its own folder, paths nothing makes); every finder a test builds is `CommandFinder::new(vec![<the test's folders>])`. **Every test start of a daemon goes through the tree's helpers** (`tools/test-support`'s `local_daemon` and `no_agy_or_codex`, `daemon_process.rs`' `Daemon::spawn` and `spawn_in_env`), which pass the stand-in flags and both guard switches. The check at a test daemon's start runs nothing but a stand-in: under the guard, a program no flag gives is never looked up, and logs no tripwire line (the first half's Decision 8). **Nobody removes a stand-in flag or clears a guard's variable to "prove" a tripwire** (decisions 101 and 105). **No test runs this computer's `git --version` through the program status** (on a Mac without the developer tools that file opens the system's installer dialog, the very reason git is not checked at a start): an in-process test wraps every `check()` in `git::with_git_program(<a stand-in git of the test's own>)`; a test that goes through a daemon passes `--git-bin <stand-in>`; a test that goes through the API's router cannot scope git (the handler runs in a task of its own, and `git::set_program` is for the process and never called by a test) and so **no test calls `POST /v1/programs/check` on a router of `api.rs` that has a program status connected**: there the route is tested only where it runs nothing (503 with none connected, 401 without the token), its 200 is tested through a daemon given `--git-bin <stand-in>`, and git's value is asserted by the in-process test alone.
- **Nothing that runs today stops running**, beyond what "What changes for a person" lists: every test that passes `--claude-bin` runs unchanged (fake-claude without `FAKE_CLAUDE_VERSION` is `unknown_version`, which is usable); an agent service with no program status connected (every in-process test that builds one) refuses nothing, as built; `create_agent` and `create_agent_from_branch` keep their meaning (the default program). Each task names under "Leaves as built" what it must leave and the test that holds it.
- **No migration.** The first half's `0010` holds the columns.
- **`smithagents_core::PROTOCOL`**: the number on `main` plus one, which the coordinator sets again after the merge (Task 1). An older app and a newer daemon, or the reverse, meet the version banner (the design's "Compatibility").
- **The daemon's log** never holds a secret's value, text from `secrets.toml`, a prompt, or an agent's environment. A program's path is shown to the holder of the daemon's token (`GET /v1/programs`), never logged. **A refusal for a program that is not usable is logged by its class only, `the program cannot run here`, never with its sentence** (the sentence of a flag's missing file names that file): `ServiceError::logged`, `IntentError::logged` and every line that logs one of them (a refused message, a start that was refused). The sentence itself goes to the answer, to the intent's stored start error and to the chat (the holder of the token). The new code's comments in `crates/server/src` and `crates/core/src` never hold the word "workspace": the server's vocabulary test fails on any line there that does.
- **Sentences** are the design's, exactly (the first half's table, and these):

  | Case | Text |
  | --- | --- |
  | git missing (`GET`/`POST` only; refuses nothing) | `git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.` |
  | `unknown_version`'s `message` | `PROGRAM did not say its version; SmithAgents runs it anyway.` |
  | an intent's start under a program that is not usable | `could not start the agent: ` then `Unusable::for_start()` |
  | 409 `program_unavailable` on a message or chat | `Unusable::for_message()` |
  | 409 `program_unavailable` on New agent | `Unusable::for_new_agent()` |
  | 409 `program_unavailable` on Send (an immediate start) | `Unusable::for_start()` |
  | 503 `programs_unavailable` on a program route of a router built with no program status (tests only) | `the program status is not connected` (Decision 7) |
  | the daemon's log, for any refusal above | `the program cannot run here` (the class; never the sentence) |

- **Words.** SmithAgents. A **Workspace** is made in the app and never "runs on", "is on" or "moves to" a machine; where agents run is a **runtime**; a daemon is never a runtime. A program's install and state are its daemon's, so "on this runtime".
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names in anything committed; `/path/to/...` in docs; made-up values look made up.
- Agents that build this never install system software and never run a global `rustup update`. `unsafe_code` is forbidden.
- **Shared files.** The plugin-actions plan (on `main` when this is built) edits `crates/server/src/api.rs` (its routes go after the install route), the client's `api.rs` (its calls go after `tool_icon`), `crates/core/src/{lib,event}.rs` (`pub mod action;`, `EventKind::ActionRunUpdated` and `"action_run_updated"` last in `TYPES`), `crates/app/src/model.rs` (its event's arm), `crates/plugin-host/src/{commands,lib}.rs`, `crates/server/src/bin/smithagentsd.rs` (the idle monitor, `start_plugins`' config) and `crates/server/src/plugins/manager.rs`. Every edit here to one of those is an addition in place at the place a step names (a function or a route, never a line number); nothing is reordered, renamed or reformatted. When another build merges into `main` while this plan is built, `main` is merged into the branch between tasks.
- **Exact names:** `smithagents_core::program::{ProgramState, ProgramStatus, GitState, GitStatus, ProgramsStatus}`; `EventKind::ProgramsUpdated {}` (`programs_updated`); `ProgramService::{status, check, start, found_nothing}` and, private to its module, `check_programs` and `publish_if_changed`; consumed from the first half, as built there: `ProgramService::derive`, `Derived`, `programs::unknown_version_sentence`; `AgentService::{set_programs, programs, create_agent_with_program}`; `ServiceError::ProgramUnavailable`; `IntentError::ProgramUnavailable`; `service::PROGRAM_UNAVAILABLE_CLASS` (`the program cannot run here`); `IntentService::set_program`; `PluginManager::forget_commands`; `git::program_file`; `smithagents_plugin_host::version_of_file`; `Client::{programs, check_programs, create_agent_with_program, set_intent_program}`; the routes `GET /v1/programs`, `POST /v1/programs/check`, `PUT /v1/intents/{id}/program`; the codes `program_unavailable` (409) and `programs_unavailable` (503); the wire members `programs`, `git`, `program`, `plugin_id`, `name`, `command`, `state`, `path`, `version`, `minimum`, `installable`, `install_url`, `message`, `checked_at`; the states `turned_off`, `unsupported`, `missing`, `too_old`, `signed_out`, `unknown_version`, `unchecked`, `ok`, and git's `ok`, `missing`, `unchecked`.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` (exit 75): run the same command again at once. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. A failing test is a real failure until shown otherwise; three unclean runs in a row, stop and report BLOCKED.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the co-author trailer your own session's instructions give. Never push, merge, amend, force, `git reset --hard` or `git stash` in any form.

## Decisions made while planning

1. **`GET /v1/programs` runs nothing and never waits**: it reads the held answers (the first half's Decision 5). A program none of whose checks has ended reads `unchecked`, also while the check at the start runs. `POST /v1/programs/check` joins a check of the same plugin that runs, else starts one, for every program at once, and answers after all of them.
2. **git is checked only on `POST /v1/programs/check`**, never at the daemon's start. The design checks it at the start too, but the daemon's built rule (`smithagentsd.rs`: "Nothing does at start: where git is not installed, running it can open the system's dialog offering to install it") is a person's reason, and a check a person asks for may open that dialog where a start may not. git is `unchecked` until then. It is found as the daemon runs it (`git::program()`, the reader that knows `--git-bin` and the tests' hook: a value that holds `/` is that file, made absolute; else the first `git` on `PATH`) and run through the plugin host's check (`version_of_file`: from `/`, the three settings that keep mise from installing, at most 10 s), in the task that called `check` (`join!` with the programs' checks, never `spawn`), so that the tests' task-local git reaches it. git's own runs in `crate::git` are unchanged. Cost if wrong: an app shows git "Not checked yet" until Check again; and git's missing sentence names the same screen the programs' sentences do, which the app does not have until plan 6.
3. **A guarded program reads `missing` with the guard's sentence** in the status too, with `checked_at` null: nothing was checked.
4. **`signed_out` is on the wire now** and nothing sets it before plan 4, so that plan adds no variant (a new variant would need another `PROTOCOL` raise). **`hold` is plan 4's member**, which an older client ignores.
5. **`installable`** is true when the command has a valid `install.mise`, no flag overrides it and the finder looks it up (so false under the guard): the inputs' point 6.
6. **A turn whose spawn finds no file** (`HarnessError::Spawn` with `NotFound` from `Programs`) forgets its plugin's answer and checks again (`ProgramService::found_nothing`), which publishes `programs_updated` when the state changed; the turn fails as built, **at once**: `Programs` spawns `found_nothing` and does not wait for it (a re-check may take 10 seconds). Several turns that fail together make one re-check: `found_nothing` forgets only when the held answer is still the one that named the file (its command's state is `Ready` or `UnknownVersion` at the path that was not there), then asks `checked_commands(id, Duration::ZERO)`, which joins a check that runs. A polish pass whose spawn finds no file does not do this: its failure says `polish pass N could not start PROGRAM; check that it is installed, then retry`, and the answer ages out by itself.
7. **The program routes answer 503 `programs_unavailable` with `the program status is not connected` when the router's agent service has none**, as `GET /v1/limits` answers 503 `limits_unavailable` when no monitor is connected: only a router a test builds by hand has none. The daemon connects one before it serves.
8. **New agent refuses every state that is not usable**, the design's "New agent with it is refused the same way"; `turned_off` with its own sentence. An unknown program word in the body is refused as any body that does not read (400 `bad_request`); `unknown_program` is the try-again route's, plan 4.
9. **An intent's program can be set while it is Draft, Complete or Queued**; once Sent or Resolved, 409 `invalid_state`, as the design says. Setting it publishes the intent and wakes the scheduler. A polish pass is not the intent's: it runs under the runtime's default program (the first half's Decision 13), whatever the intent names; the guide says so.
10. **The event is published when the status changes, without `checked_at`**: a state, a version, a path, `installable` or a message, a program's or git's. **Whoever's check found the change**: the checks are the manager's (`checked_commands`), run by `runnable` (its 10-second refresh: a program installed by hand is found at the next message), by a plugin list, by the start and by `check`, and a status read of a plugin publishes no `plugin_updated`. So the compare-and-publish is one private function, `ProgramService::publish_if_changed()`, which derives the status from the held answers, compares it with the one last published (every `checked_at` set aside) and publishes on a difference, **in the caller's task, before it returns**. It is called at the end of `status()`, of `check()`, of `runnable` when it asked the manager for an answer (the one line this plan adds to the first half's `runnable`), of `found_nothing`, and when a provider's plugin publishes `plugin_updated` (an install, enabling, disabling, settings). Before `start(bus)` it publishes nothing and keeps nothing. The status it compares with at `start` is derived **before** the start's check begins, so a daemon under the guard with no flag, where nothing is checked and nothing changes, publishes nothing.
11. **The check at the start checks only the programs this build can run** (`can_run`: Claude Code here), whose agents and intents it serves; `POST /v1/programs/check` checks all three, as listing the plugins already does. The check of the Codex provider's command is given `CODEX_HOME=/dev/null/codex` by the first half's Task 5 (`manager::commands::check_env`, its Decision 22), under this route as under a plugin list, so asking Codex its version writes nothing; the test with a stand-in that writes the variable is there, not here. Cost if wrong: agy's and Codex's lines read `unchecked` (shown `unsupported` anyway) until a check or a plugin list.
12. **The app's connect still waits for agy's and Codex's checks** (the inputs' points 14 and 15): the plugin list an app reads at its connect joins the start's check of Claude Code, but agy and Codex are not in the start's check, so the list runs their `--version` (at once, at most 10 seconds each) and the app gives it its 3 seconds, as today. The design's "an app's connect no longer waits for the three version checks" is plan 6's, when the app reads `GET /v1/programs` instead. `GET /v1/catalog` checks as before.
13. **An intent's start asks the program status after the plain-folder check (`NeedsSourceControl`) and before the agent's environment resolves**, so every built start error keeps its place. **One race is left open:** a program turned off between that question and the intent's first message leaves an agent made whose first turn fails (the agent `Dead`, the intent `Sent`), because `send_message_with` does not ask again. Cost: one failed first turn; the intent's agent can be messaged again.
14. **A refused Send leaves the intent Complete** (built: `start_reserved` keeps the state on a failure and records the error). Only a Queued intent is tried again by a pass. "It starts by itself" is said of Queued intents alone (item 2 of "What changes for a person").
15. **`send_message` asks the program status once the agent is reserved**, with the agent `reserve_turn` already loaded (`reserve_turn` returns it beside the `Reservation`, a private change; no second read of the store). A refusal can take up to 10 seconds (a stale refusal is checked again first), and the agent stays reserved meanwhile: a second message to it in that time is `TurnInProgress`. The reservation is released when the refusal returns.
16. **`ServiceError::ProgramUnavailable` and `IntentError::ProgramUnavailable` are two variants for one idea**: the intent service's `launch_agent` answers its own; one of the agent service's that reaches the intent service (none does today: `send_message_with` does not ask) is `IntentError::Service(inner)`, with the same status and code.

**Ruled after the pre-flight scans (2026-12-01)** (the coordinator's rulings on the scan of this plan and of the first; they are applied in the text above and in the tasks):
- **The first half is now twelve tasks**; every task of it named here has its new number (its one check is Task 5, `runnable` Task 8, `Programs` Task 10).
- **Three built tests this plan would have broken are owned by a task**: the guard's daemon test (Task 3: the message is refused, no longer kept), `daemon_writes_lockfile_and_serves_health` (Task 2: a flagged daemon publishes one event at its start), and this plan's own first event test (Task 2: git's first check is a change).
- **A refusal is logged by class only** (`the program cannot run here`): its sentence can name a flag's file.
- **No test runs this computer's git through the status**: `program_file` reads `git::program()`, `check` runs git in its own task, in-process tests scope a stand-in, daemon tests pass `--git-bin`, and the router's tests never call the check with a status connected.
- **`programs_updated` follows every check, not the service's own alone** (`publish_if_changed`, Decision 10): a program installed by hand and found by a message must wake a waiting intent.
- **`status` consumes the first half's `derive` and `unknown_version_sentence`**: one derivation, so a status cannot say `ok` for what `runnable` refuses.
- **"Starts by itself" is true of a Queued intent only** (Decisions 13 and 14); the test is rewritten on the file's real fixture.
- **The Codex check's `CODEX_HOME` is the first half's** (Decision 11 lost its "still writes" sentence).
- **The 503 has a code**, `programs_unavailable`; `{}` on the intent's program route is 400 (the member must be present); `create_agent_with_program` carries the program into the agent it makes.
- **"What changes for a person" gained items**: the agent's state after a refusal, Send on a Complete intent, no timer, feedback's starts, the cases New agent now refuses, under cargo, the shim, "not installed" for a refused file, the screen that is not built, the first message after a start, the event at a flagged start.
- **Smaller ones:** the start's check has a function (`check_programs`); the exhaustive matches over the two errors are named; the client's section header matches the file's; the app's arm is a new one; the vocabulary command names its test target; two seams have a decision (12).

**Ruled after the plans were revised (2026-12-01, the coordinator):** a built test that makes an agent or
sends a message through a daemon started with no `--claude-bin` is given a stand-in `--claude-bin` and,
where it counts sequence numbers, a base read after the start's event (the second plan's Task 3; a test that
only reads is left as it is); between the first plan's Tasks 9 and 10 a refused option may read "lacks an
option" for one commit (no release falls between them); the first plan's Task 12 may correct one word of
the design ("ASCII"), a fact; `publish_if_changed` at the end of `status()` is kept (a read that finds a real
change announces it); the second plan's Task 1 stays one task.

## Review Focus

1. **A message to an agent whose program is not usable**: refused with 409 and its sentence, and nothing is kept: no message, no turn, no state change; and its sentence, which can name a flag's file, never reaches the daemon's log (Task 3: `a_message_to_an_agent_whose_program_is_not_usable_is_refused_and_not_kept`, `a_program_that_cannot_run_is_logged_by_class`, and the daemon's `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn`).
2. **A queued intent under a program turned off or missing**: no agent, no branch, no worktree, its start error said once; it starts when the program becomes usable, without a person touching it. A Complete intent that is sent is refused and stays Complete (Task 4: `a_queued_intent_under_a_program_turned_off_makes_nothing_and_starts_when_it_is_turned_on`, `send_under_a_program_turned_off_is_refused_and_the_intent_stays_complete`).
3. **What a test daemon's start runs**: only its flags' stand-ins, once, the start never waits for them, no tripwire line; no test runs this computer's git (Task 2: `the_check_at_the_start_runs_only_the_flags_stand_ins_and_never_delays_readiness`; the Global Constraints' git rule).
4. **`installable` and a flag**: false while a flag gives the file or the guard denies the look-up; the install route's refusals unchanged (Task 1: `installable_is_false_under_a_flag_or_the_guard`).
5. **The event's noise, and its silence**: a check that finds what was found before publishes nothing; a change found by a message's own check, with no Check again, publishes; the app ignores the event (Task 2: `programs_updated_is_published_on_a_change_only`, `a_program_installed_by_hand_is_published_when_a_message_finds_it`).

---

### Task 1: The programs' status, read and checked

**Files:**
- Create: `crates/core/src/program.rs` (and `pub mod program;` in `crates/core/src/lib.rs`, after `pub mod plugin;`)
- Modify: `crates/core/src/lib.rs` (`PROTOCOL` the number on `main` plus one, its doc gaining `N: agent programs: a program's status and its check (GET /v1/programs, POST /v1/programs/check), the event programs_updated, an agent's and an intent's program (program on POST /v1/agents, PUT /v1/intents/{id}/program).`)
- Modify: `crates/server/src/programs.rs` (`status`, `check`, the private `check_programs`, git's check; `installable`)
- Modify: `crates/server/src/git.rs` (`program_file`, beside `set_program`)
- Modify: `crates/plugin-host/src/commands.rs` (`version_of_file`, beside `version_line`) and `crates/plugin-host/src/lib.rs` (`pub use commands::version_of_file;`, a line of its own after the `pub use commands::{…};` block)
- Modify: `crates/server/src/service.rs` (`set_programs`, `programs`)
- Modify: `crates/server/src/api.rs` (the two routes, right after `.route("/v1/limits", get(get_limits))`; their handlers after `get_limits`)
- Modify: `crates/server/src/bin/smithagentsd.rs` (in `run`, the first half's `programs.connect(ProgramService::new(plugins.clone()));` becomes `let program_service = ProgramService::new(plugins.clone());`, `programs.connect(program_service.clone());`, `service.set_programs(program_service.clone());`)
- Modify: `crates/client/src/api.rs` (`programs`, `check_programs`, in a section of their own right after `Client::limits`, under a header in the file's one style: the long dashed line that ends in the section's name, as `// ------------------------------------------------------------ plugins` is, here ending in `agent programs`)
- Test: `crates/core/src/program.rs`, `crates/server/tests/programs.rs`, `crates/server/tests/api.rs` (`Setup` gains `programs: bool`, `Fx` gains `program_plugins`), `crates/client/tests/e2e.rs`

**Interfaces:**
- Consumes: the first half's `ProgramService::{new, runnable}` and its private `derive` and `Derived` (its Task 8: this plan adds to the same module, so both are in reach), `unknown_version_sentence`, `Unusable`, `MissingWhy`, `flag_of`, `can_run`, `PluginManager::{checked_commands, held_commands, finder, agent_providers, view}`, `CommandsChecked`, `AgentProvider::{program, command}`.
- Produces:
  ```rust
  // smithagents_core::program
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum ProgramState { TurnedOff, Unsupported, Missing, TooOld, SignedOut, UnknownVersion, Unchecked, Ok }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct ProgramStatus {
      pub program: AgentProgram,
      /// The agent provider that provides it; `None` with no provider.
      pub plugin_id: Option<String>,
      pub name: String,
      pub command: Option<String>,
      pub state: ProgramState,
      /// On the daemon's machine; shown, never logged.
      pub path: Option<String>,
      pub version: Option<String>,
      pub minimum: Option<String>,
      pub installable: bool,
      pub install_url: Option<String>,
      /// The state's sentence (`ok` and `unchecked`: none).
      pub message: Option<String>,
      pub checked_at: Option<DateTime<Utc>>,
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum GitState { Ok, Missing, Unchecked }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct GitStatus { pub state: GitState, pub path: Option<String>, pub version: Option<String>,
      pub message: Option<String>, pub checked_at: Option<DateTime<Utc>> }
  /// The body of `GET /v1/programs` and `POST /v1/programs/check`.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct ProgramsStatus { pub programs: Vec<ProgramStatus>, pub git: GitStatus }

  // smithagents_server::programs::ProgramService
  /// Every program, in `AgentProgram::ALL`'s order, and git, from the held answers: runs nothing.
  pub async fn status(&self) -> ProgramsStatus;
  /// Checks every program whose plugin may run and that is looked up (each joining a check of
  /// its plugin that runs), and git, at once; then `status`. `check_programs(false, true)`.
  pub async fn check(&self) -> ProgramsStatus;
  /// The one check behind `check` and the start's (Task 2): each program whose plugin may
  /// run and that is looked up, only those `can_run` when `only_runnable`; git too when
  /// `with_git`. All of them in this task (`join!`, never `spawn`), so a caller's task-local
  /// git (the tests' hook) reaches git's check.
  async fn check_programs(&self, only_runnable: bool, with_git: bool);
  // smithagents_server::git
  /// The git program as the daemon runs it, from `git::program()` (which knows `--git-bin`
  /// and the tests' `with_git_program`): a value that holds `/` is that file, made absolute
  /// against the working directory when it is relative (`std::path::absolute`); else the
  /// first `git` in an absolute folder of `PATH` (a relative entry is skipped) that is a
  /// file with an execute bit; `None` when there is none.
  pub fn program_file() -> Option<PathBuf>;
  // smithagents_plugin_host
  /// `<path> --version` as every check runs it: `None` when it failed or printed nothing,
  /// else the first version of its first line, if any.
  pub async fn version_of_file(path: &Path) -> Option<Option<semver::Version>>;
  // smithagents_server::service::AgentService
  pub fn set_programs(&self, programs: ProgramService);
  pub fn programs(&self) -> Option<ProgramService>;
  // smithagents_client::Client
  pub async fn programs(&self) -> Result<ProgramsStatus, ClientError>;
  pub async fn check_programs(&self) -> Result<ProgramsStatus, ClientError>;
  ```
- Each program's status is `self.derive(program, held_commands(plugin_id))` (the first half's one derivation; never a check, and no second copy of its order here), put on the wire: `Derived::Refused(u)` → `u`'s state (`TurnedOff` → `turned_off`, `Unsupported` → `unsupported`, `Missing` → `missing`, `TooOld` → `too_old` with the version found), `message` `u.for_message()`; `Derived::Unchecked` → `unchecked`, no message; `Derived::Run(run)` → `ok` with its path and version, or, when `run.version` is `None`, `unknown_version` with its path and `unknown_version_sentence(program)` as `message`. Beside the state: no provider → no plugin, command or minimum; a program this build cannot run (`unsupported` by `!can_run`) still shows the held answer's path and version when its command's state there is `Ready` or `UnknownVersion`; guarded → `checked_at` null (Decision 3), else `checked_at` is the held answer's. `installable` is Decision 5's.
- git's status is kept in the service (it is `Clone`: behind an `Arc<Mutex<..>>`), `unchecked` until a `check`: `program_file()` `None` → `missing` with the git sentence; else `version_of_file(file)`: `None` (it could not be run, failed or printed nothing) → `missing` with the sentence; `Some(Some(v))` → `ok` with its path and `v`; `Some(None)` (it ran and printed a line with no version in it) → `ok` with its path and `version: null`. `checked_at` from `Utc::now()`.
- The 503: with no program status connected both routes answer `503`, code `programs_unavailable`, message `the program status is not connected`, as `get_limits` answers `limits_unavailable`.
- Leaves as built: `runnable`, `derive` and their sentences (the first half's `programs.rs` tests, unchanged: they are the guard that the status and a run agree); `GET /v1/limits`' 503 for a router with no monitor; the install route (`plugin_api.rs`); `git::program()`, `set_program`, `is_installed` and every run of git in `crate::git`.

- [ ] **Step 1: Write the failing tests.** In `crates/core/src/program.rs`: the design's JSON (its "Routes, events and errors" example, without `hold`) reads into `ProgramsStatus` and writes back equal; every state's word, `turned_off` to `ok`. In `crates/server/tests/programs.rs` (its `manager`, `stand_in` and `runs_of` helpers, the first half's; and one of this task's, used by EVERY test that calls `check()`, here and in Task 2):

  ```rust
  /// `service.check()` with git run by a stand-in of the test's own, never
  /// this computer's: `<dir>/git`, whose `--version` prints `git version 2.47.1`.
  async fn checked(service: &ProgramService, dir: &Path) -> ProgramsStatus {
      let git = stand_in(dir, "git", "git version 2.47.1");
      smithagents_server::git::with_git_program(git, service.check()).await
  }

  #[tokio::test]
  async fn the_status_runs_nothing_and_says_unchecked_until_a_check_ends() {
      let bin = TempDir::new().unwrap();
      stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      // A stand-in codex too: a program this build cannot run is still checked
      // on request, and shown with what was found.
      let codex = stand_in(bin.path(), "codex", "codex-cli 0.151.0");
      let service = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
      let read = service.status().await;
      assert_eq!(read.programs.iter().map(|p| (p.program, p.state)).collect::<Vec<_>>(), [
          (AgentProgram::ClaudeCode, ProgramState::Unchecked),
          (AgentProgram::Agy, ProgramState::Unsupported),
          (AgentProgram::Codex, ProgramState::Unsupported)]);
      assert_eq!(read.git.state, GitState::Unchecked);
      assert!(runs_of(bin.path(), "claude").is_empty(), "a status read runs nothing");
      let checked = checked(&service, bin.path()).await;
      let found = &checked.programs[2];
      assert_eq!((found.state, found.path.as_deref(), found.version.as_deref(), found.message.as_deref()),
                 (ProgramState::Unsupported, codex.to_str(), Some("0.151.0"), Some("This daemon cannot run Codex yet.")));
      assert_eq!((checked.git.state, checked.git.version.as_deref()), (GitState::Ok, Some("2.47.1")));
      assert_eq!(checked.git.path.as_deref(), bin.path().join("git").to_str());
      let claude = &checked.programs[0];
      assert_eq!((claude.state, claude.version.as_deref(), claude.minimum.as_deref()), (ProgramState::Ok, Some("2.1.332"), Some("2.1.331")));
      assert_eq!(claude.path.as_deref(), Some(bin.path().join("claude").to_str().unwrap()));
      assert_eq!((claude.plugin_id.as_deref(), claude.command.as_deref(), claude.message.as_deref()), (Some("claude-code"), Some("claude"), None));
      assert!(claude.installable && claude.checked_at.is_some());
      assert_eq!(service.status().await.programs[0], checked.programs[0], "the held answer");
  }

  #[tokio::test]
  async fn installable_is_false_under_a_flag_or_the_guard() {
      let bin = TempDir::new().unwrap();
      let flagged = CommandFinder::new(vec![bin.path().into()]).with_override("claude",
          CommandOverride { flag: "--claude-bin".into(), to: OverrideTo::Path(bin.path().join("nothing")) });
      let status = checked(&ProgramService::new(manager(flagged).await), bin.path()).await;
      assert_eq!((status.programs[0].state, status.programs[0].installable), (ProgramState::Missing, false));
      let guarded = CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude");
      let status = checked(&ProgramService::new(manager(guarded).await), bin.path()).await;
      assert_eq!((status.programs[0].state, status.programs[0].installable, status.programs[0].checked_at), (ProgramState::Missing, false, None));
      assert!(status.programs[0].message.as_deref().unwrap().starts_with("Claude Code does not run here:"));
  }
  ```

  git, in the same file, `git_is_checked_only_on_request_and_never_this_computer_s` (through `git::with_git_program`, the server's test hook under its `test-util` feature): `status()` before any check → `unchecked`; `with_git_program(<a path in the test's folder that nothing made>, service.check())` → `missing` with the git sentence of the Global Constraints, word for word, no path, no version; then `checked(..)` → `ok` (above); a stand-in whose `--version` prints `git, a build of its own` → `ok` with `version: null`; and `program_file`, under the hook: a value that holds `/` is that path; a relative one (`bin/git`) comes back absolute; `status()` after each shows what the last check found and runs nothing (`runs_of(dir, "git")` unchanged).

  In `api.rs`: `Setup` gains `programs: bool`; when it is set the fixture builds a manager of its own over `embedded_plugins()` with `CommandFinder::new(vec![<an empty folder under fx.tmp>])`, connects `ProgramService::new(manager.clone())` with `service.set_programs`, and keeps the manager as `Fx::program_plugins: Option<PluginManager>` and the folder as `Fx::program_bin: PathBuf` (the fixture's `state.plugins` is another manager, started with no plugins, and knows no `claude-code`). The three built `Setup` literals use `..Setup::default()` and do not change. Tests: `GET /v1/programs` → 200 with three programs in `AgentProgram::ALL`'s order (Claude Code `unchecked`, the others `unsupported`) and git `unchecked`; on a router with none connected, `GET /v1/programs` and `POST /v1/programs/check` → 503 with `assert_error(&body, "programs_unavailable")` and the message `the program status is not connected`. **No test here calls `POST /v1/programs/check` with a status connected** (the Global Constraints' git rule); the token is held for both routes by `route_tokens.rs`, which reads `routes()` from the source and needs no edit.

  In `crates/client/tests/e2e.rs`, against a daemon started as the file starts its others (`FakeClaude::daemon_options(&["--git-bin", <stand-in git>], &[])`, then `ensure`; the stand-in is a script in the test's scratch folder whose `--version` prints `git version 2.47.1`): `client.programs()` names `claude_code` first; `client.check_programs()` answers it `unknown_version` (fake-claude prints no version) with `installable: false` (its flag) and the message `Claude Code did not say its version; SmithAgents runs it anyway.`, and git `ok` with version `2.47.1` at the stand-in's path.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core program`, `cargo test -p smithagents-server --test programs --test api`, `cargo test -p smithagents-client --test e2e programs`. Expected: compile errors.

- [ ] **Step 3: Implement** the types, `status` over the first half's `derive` (no second derivation), `check_programs` and `check`, git's check (its status kept in the service, `checked_at` from `Utc::now()`), `version_of_file` (`version_line` and `first_version`), `program_file` over `git::program()`, the setter and getter, the two handlers (`detached`, as `list_plugins` is: a caller that goes away does not cancel the check), the client's calls (`GET`, `POST` with `{}`), `PROTOCOL`.

- [ ] **Step 4: Run** the tests of Step 2, then `cargo test -p smithagents-app --test link --test workspace_vm --test app_root` (the version banner's tests read `PROTOCOL`). Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): each agent program's status and git's, read and checked, on the wire`.

---

### Task 2: `programs_updated`, and the check at the daemon's start

**Files:**
- Modify: `crates/core/src/event.rs` (`EventKind::ProgramsUpdated {}` as the last variant, `"programs_updated"` as the last entry of `TYPES`, its length one more: after `action_run_updated` on a `main` with the plugin-actions plan; its arm in `type_name`; the round-trip test)
- Modify: `crates/server/src/programs.rs` (`start`, `found_nothing`, the private `publish_if_changed`; its calls at the end of Task 1's `status` and `check`, and one line in the first half's `runnable`, after it asked the manager for an answer)
- Modify: `crates/server/src/plugins/manager.rs` (`forget_commands`, after the first half's `finder`)
- Modify: `crates/server/src/harness/programs.rs` (a turn's `Spawn` error with `NotFound` spawns `found_nothing` and returns the error at once)
- Modify: `crates/server/src/queue.rs` (`next_agent_update` wakes on `EventKind::ProgramsUpdated {}` too)
- Modify: `crates/server/src/bin/smithagentsd.rs` (one line after `service.set_programs(…)`: `program_service.start(bus.clone());`)
- Modify: `crates/app/src/model.rs` (a new arm for `EventKind::ProgramsUpdated {}` that answers `false`, after `ActionRunUpdated`'s on a `main` with the plugin-actions plan, with its own comment: `Nothing in the app shows the programs yet`)
- Modify: `crates/server/tests/daemon_process.rs`' built `daemon_writes_lockfile_and_serves_health`: its daemon is given `--claude-bin` (`Daemon::spawn`), so the start's check now publishes one event, and its `assert_eq!(health["latest_seq"], 0)` would race that check. Before it reads the health, the test polls `client.programs()` (a `smithagents_client::Client::new(&info)`) until Claude Code's state is not `unchecked`, within `PATIENCE`, and then asserts `health["latest_seq"] == 1`; nothing else in it changes
- Test: `crates/server/tests/programs.rs`, `crates/server/tests/daemon_process.rs`, `crates/core/src/event.rs`

**Interfaces:**
- Consumes: Task 1's `status`, `check`, `check_programs`; the first half's `Programs` (its Task 10), `ProgramService::{runnable, derive}` (its Task 8), `PluginManager::checked_commands` (its Task 5).
- Produces:
  ```rust
  // smithagents_core::event::EventKind
  /// Some program's status or git's changed: a client reads `GET /v1/programs`.
  ProgramsUpdated {}
  // smithagents_server::programs::ProgramService
  /// The daemon's start: from now on publishes `programs_updated` on `bus` when the status
  /// changes (Decision 10), follows its providers' `plugin_updated`, and checks once, in the
  /// background, each program this build can run (Decision 11). Never waits.
  pub fn start(&self, bus: EventBus);
  /// A run found no file at `file`, which `program`'s answer named: when the held answer
  /// still names that file, it is forgotten; then its commands are checked again (joining a
  /// check that runs), and a change is published.
  pub async fn found_nothing(&self, program: AgentProgram, file: &Path);
  /// Derives the status from the held answers and publishes `programs_updated` when it
  /// differs from the one last published, every `checked_at` set aside; in the caller's
  /// task, before it returns. Nothing before `start`.
  fn publish_if_changed(&self);
  // smithagents_server::plugins::PluginManager
  /// Forgets the held answer of plugin `id`'s commands, as an install does.
  pub fn forget_commands(&self, id: &str) -> Result<(), ManagerError>;
  ```
- `start`, in this order: keeps the bus; derives the status and keeps it as the one last published (**the baseline, before any check**: a daemon under the guard with no flag checks nothing, changes nothing and publishes nothing, which is what keeps every built `latest_seq == 0` of a flagless daemon true); spawns a task that follows `plugin_updated` of its providers' ids and calls `publish_if_changed`; spawns a task that runs `check_programs(true, false)` (the programs this build can run; not git) and then `publish_if_changed`.
- `publish_if_changed` is called at the end of `status()`, of `check()`, of `found_nothing`, of `runnable` whenever it called `checked_commands` (Decision 10), and by the follower. It derives through the same inner function `status` uses, never through `status` itself.
- Leaves as built: the queue's other wakes (`queue.rs`' tests); the app's model for every other event (`crates/app/tests/model.rs`); a test daemon's log has no tripwire line (the drop checks of `daemon_process.rs`' `Daemon` and test-support's `TestHome`); a daemon started with no flag under the guard publishes nothing at its start (`crates/client/tests/ensure.rs`' `latest_seq` assertions over `SpawnOptions::default()`). **What a flagged daemon now does at its start, and no built test may read as an error:** it publishes one `programs_updated` (Claude Code: `unchecked` to what the check found), and, when the flag's file prints no version (fake-claude without `FAKE_CLAUDE_VERSION`), logs `Claude Code did not say its version; SmithAgents runs it anyway.` once at `warn`.

- [ ] **Step 1: Write the failing tests.** In `crates/server/tests/programs.rs`:

  ```rust
  #[tokio::test]
  async fn programs_updated_is_published_on_a_change_only() {
      let bin = TempDir::new().unwrap();
      stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      let bus = EventBus::new(64);
      let m = manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await;   // `manager`, given the bus
      let service = ProgramService::new(m.clone());
      let mut events = bus.subscribe(None).unwrap().live;
      service.start(bus.clone());
      next_programs_updated(&mut events).await;          // the start's check: unchecked to ok
      // The first check a person asks for checks git too, which the start did
      // not: git's line goes from unchecked to ok, and that is a change.
      checked(&service, bin.path()).await;               // Task 1's helper: a stand-in git
      next_programs_updated(&mut events).await;
      assert_eq!(service.status().await.git.state, GitState::Ok);
      // The same answers again: nothing.
      checked(&service, bin.path()).await;
      service.status().await;
      assert!(no_programs_updated(&mut events), "the same answer again");
      m.set_enabled("claude-code", false).await.unwrap();
      next_programs_updated(&mut events).await;          // ok to turned_off
      assert_eq!(service.status().await.programs[0].state, ProgramState::TurnedOff);
  }

  #[tokio::test]
  async fn a_program_installed_by_hand_is_published_when_a_message_finds_it() {
      let bin = TempDir::new().unwrap();
      let bus = EventBus::new(64);
      let service = ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await);
      let mut events = bus.subscribe(None).unwrap().live;
      service.start(bus.clone());
      // Nothing to find: the start's check ends in `missing`, a change from unchecked.
      next_programs_updated(&mut events).await;
      assert!(service.runnable(AgentProgram::ClaudeCode).await.is_err());
      assert!(no_programs_updated(&mut events), "still missing");
      stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      tokio::time::pause();
      tokio::time::advance(REFUSES_FOR + Duration::from_secs(1)).await;
      tokio::time::resume();
      // No `check`, no plugin event: the run's own refresh finds it.
      assert!(service.runnable(AgentProgram::ClaudeCode).await.is_ok());
      next_programs_updated(&mut events).await;
      assert_eq!(service.status().await.programs[0].state, ProgramState::Ok);
  }
  ```

  (`next_programs_updated`: the next `ProgramsUpdated` within 60 s, other events skipped; `no_programs_updated`: none waiting now, after a `yield_now`: `publish_if_changed` publishes in the caller's task before `check`, `status` and `runnable` return, so nothing can still be on its way and the assertion bites; `manager_on`: `manager` with the given bus, the same bus the service is started on.) A turn's spawn that finds no file, `a_turn_that_finds_no_file_fails_at_once_and_the_program_is_checked_again`: a `Programs` connected to a started service whose held answer names `<bin>/claude` (one `runnable`), the file then removed with `std::fs::remove_file`; `Programs::run_turn` fails with `HarnessError::Spawn` without waiting for a check, and `programs_updated` follows with the state `missing`; two such turns at once publish once: after both have failed and `service.status()` reads `missing`, exactly one `programs_updated` has come (`next_programs_updated`, then `no_programs_updated`). In `daemon_process.rs`:

  ```rust
  #[tokio::test]
  async fn the_check_at_the_start_runs_only_the_flags_stand_ins_and_never_delays_readiness() {
      let tmp = tempfile::tempdir().unwrap();
      // A --claude-bin that records its --version and waits for `go` before it answers.
      let claude = held_version_stand_in(tmp.path());   // writes <tmp>/version.runs, waits for <tmp>/go
      let home = tmp.path().join("home");
      let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home, &["--claude-bin", claude.to_str().unwrap()], None);
      let info = daemon.wait_for_lockfile(&home).await;   // ready while the check waits
      wait_for_line(&tmp.path().join("version.runs")).await;
      std::fs::write(tmp.path().join("go"), "").unwrap();
      let client = smithagents_client::Client::new(&info);
      assert_eq!(poll_until_checked(&client).await.programs[0].state, ProgramState::Ok);
      // Once: the start's check, and no second one beside it.
      let ran = std::fs::read_to_string(tmp.path().join("version.runs")).unwrap();
      assert_eq!(ran.lines().count(), 1, "{ran:?}");
      // agy and Codex: no flag here, the guard on: nothing looked up, no tripwire line
      // (the drop of `daemon` checks the log).
      let status = client.programs().await.unwrap();
      assert!(status.programs[1..].iter().all(|p| p.state == ProgramState::Unsupported && p.path.is_none()));
      // git is not checked at a start.
      assert_eq!(status.git.state, GitState::Unchecked);
  }
  ```

  (`held_version_stand_in(dir)`: a script whose `--version` appends a line to `<dir>/version.runs`, waits for `<dir>/go`, then prints `2.1.332 (Claude Code)`; the second `--claude-bin` wins over the one `Daemon::spawn` gives. `wait_for_line(file)`: until the file has a line, within `PATIENCE`. `poll_until_checked(client)`: `client.programs()` until Claude Code's state is not `unchecked`, within `PATIENCE`.)

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test programs --test daemon_process the_check_at_the_start`, `cargo test -p smithagents-core event`. Expected: compile errors.

- [ ] **Step 3: Implement** `start` in its order (the bus kept; the baseline derived; the follower; the task that runs `check_programs(true, false)`), `publish_if_changed` (the comparison: `ProgramsStatus` with every `checked_at` set to `None`) and its five callers, `found_nothing` (spawned by `Programs`, which returns the turn's error at once), `forget_commands`, the queue's wake, the app's new arm, the daemon's line, and the built health test's edit.

- [ ] **Step 4: Run** `cargo test -p smithagents-server`, `cargo test -p smithagents-core`, `cargo test -p smithagents-app --test model`, `cargo test -p smithagents-client --test ensure`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): programs_updated on a change, and every program checked at the start without delaying it`.

---

### Task 3: A message and New agent, refused before anything is kept

**Files:**
- Modify: `crates/server/src/service.rs` (`ServiceError::ProgramUnavailable(String)`: 409 `program_unavailable`, its arms in `logged` (by name: the class `PROGRAM_UNAVAILABLE_CLASS`, a `Cow::Borrowed`, as `AgentEnvUnresolved` gives `AGENT_ENV_CLASS`) and in `status_and_code`; `reserve_turn` returns the agent it loaded beside the `Reservation`; `send_message` asks the program status once the agent is reserved and before its environment resolves; `create_agent_with_program`; `create_agent_at` takes the options it is to make the agent with)
- Modify: `crates/server/src/intents.rs` (nothing but what the compiler asks: `IntentError::logged` and `status_and_code` already pass a wrapped `ServiceError` through `inner.logged()` and its own status and code)
- Modify: `crates/server/src/api.rs` (`CreateAgentBody` gains `#[serde(default)] program: Option<AgentProgram>`; `create_agent` passes it)
- Modify: `crates/client/src/api.rs` (`create_agent_with_program`, in the agent programs section)
- Modify: `crates/server/tests/daemon_process.rs`' built `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn` (below: under the guard nothing is made or kept any more, so it can no longer make its agent)
- Modify: the built tests that make an agent, or send a message, through a daemon started with **no** `--claude-bin` (such a daemon is under the guard, and New agent is now 409 there). Seen: `crates/client/tests/ensure.rs`' `restarted_daemon_rejects_a_seq_from_before_the_restart` and `events_stream_yields_agent_created`, which start theirs with `SpawnOptions::default()` and count sequence numbers. Each is given `SpawnOptions { args: vec!["--claude-bin".into(), fake_claude().into()], ..Default::default() }` (as the file's `client_covers_the_api` builds its own), and, because a flagged daemon publishes one `programs_updated` at its start (Task 2), reads its numbers after that event: it polls `client.programs()` until Claude Code is not `unchecked`, takes `client.health().latest_seq` as its base (1), and every sequence number it asserts is counted from that base (`before.latest_seq == base + 2`; after the restart, polled again, `after.latest_seq == 1` and the next event's `seq == 2`; the replay is `events(Some(base))`). The implementer finds any other such test by `SpawnOptions::default()` and by a red test, and gives it the same two edits; `tools/test-support`'s `local_daemon` and `daemon_process.rs`' `Daemon::spawn` already pass the flag
- Test: `crates/server/tests/api.rs`, `crates/server/src/service.rs` (unit), `crates/server/tests/daemon_process.rs`, `crates/client/tests/e2e.rs`, `crates/client/tests/ensure.rs`

**Interfaces:**
- Consumes: Task 1's `AgentService::programs`, `Setup.programs`, `Fx::{program_plugins, program_bin}`; the first half's `ProgramService::runnable`, `Unusable::{for_message, for_new_agent}` (the second is the first's sentence for every state but `turned_off`: its Task 8), `CreateAgentOptions::program`, `AgentDefaults::program`.
- Produces:
  ```rust
  // smithagents_server::service
  ServiceError::ProgramUnavailable(String)   // #[error("{0}")]; (409, "program_unavailable")
  /// What the log says of a refusal for a program that is not usable: never its sentence.
  pub(crate) const PROGRAM_UNAVAILABLE_CLASS: &str = "the program cannot run here";
  impl AgentService {
      /// `program`, or the runtime's default program; refused (`ProgramUnavailable`, the
      /// New agent sentence) when it is not usable; then the agent is made as `create_agent`
      /// (no `base`) or `create_agent_from_branch` (`base`) makes one, **with that program**:
      /// `CreateAgentOptions { program, ..Default::default() }`, never the default options.
      pub async fn create_agent_with_program(&self, repo_id: RepoId, base: Option<&str>,
          program: Option<AgentProgram>) -> Result<Agent, ServiceError>;
  }
  // smithagents_client::Client
  pub async fn create_agent_with_program(&self, repo_id: RepoId, program: AgentProgram) -> Result<Agent, ClientError>;
  ```
- With no program status connected nothing is refused (as built). The route's body: `{"repo_id", "base"?, "program"?}`.
- `create_agent` and `create_agent_from_branch` both build `CreateAgentOptions::default()` today, so calling them from the new function would make a Claude Code agent whatever was asked. The new function goes through `create_agent_with` (no `base`) and through `create_agent_at`, which now takes the options (`base`), and the two built functions pass the default options as they do.
- **The refusal's order in `send_message`:** `reserve_turn` (the agent claimed, and loaded: it now answers `(Agent, Reservation)`), then the program status for `agent.program`, then the environment. A refusal returns before `start_turn`'s append: no row, no event, no `AgentUpdated`, and the dropped `Reservation` releases the agent and its folder. `runnable` can take up to 10 seconds here (a stale refusal is checked again first), and a second message to that agent meanwhile is `TurnInProgress` (Decision 15). A refused message is logged as `log_refusal` logs one, by its class.
- Leaves as built: `create_agent`, `create_agent_from_branch`, `send_message_with` (an intent's first message, which Task 4 guards before), every refusal of `send_message` (`TurnInProgress`, `FolderBusy`, `AgentEnvUnresolved`) and their order before this one where they come first; `the_service_logs_an_unresolved_environment_by_class`.

- [ ] **Step 1: Write the failing tests** in `api.rs` (the fixture with `programs` connected, over an empty folder: Claude Code `missing`). The file's `create_agent(&repo)` helper goes through `POST /v1/agents`, which this task refuses here, so these tests make their agents through the service, which asks nothing (`fx.state.service.create_agent(repo.id)`, as built), and their repository with the file's `add_repo()`:

  ```rust
  #[tokio::test]
  async fn a_message_to_an_agent_whose_program_is_not_usable_is_refused_and_not_kept() {
      let fx = fixture_with(FakeHarness::scripted(vec![]), 64, Setup { programs: true, ..Setup::default() }).await;
      let repo = fx.add_repo().await;
      let agent = fx.state.service.create_agent(repo.id).await.unwrap();
      let (_, before) = fx.call(Method::GET, &format!("/v1/agents/{}", agent.id), None).await;
      for path in [format!("/v1/agents/{}/messages", agent.id), format!("/v1/agents/{}/chat", agent.id)] {
          let (status, body) = fx.call(Method::POST, &path, Some(json!({"text": "hello"}))).await;
          assert_eq!(status, StatusCode::CONFLICT, "{path}");
          assert_eq!(body["error"], "program_unavailable");
          assert_eq!(body["message"], "Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.");
      }
      let (_, kept) = fx.call(Method::GET, &format!("/v1/agents/{}/messages", agent.id), None).await;
      assert_eq!(kept, json!([]));
      assert!(fx.harness.requests().is_empty());
      // The agent is as it was: not Dead, not Working.
      let (_, after) = fx.call(Method::GET, &format!("/v1/agents/{}", agent.id), None).await;
      assert_eq!(after, before);
  }

  #[tokio::test]
  async fn new_agent_takes_the_program_named_or_the_default_and_refuses_one_not_usable() {
      let fx = fixture_with(FakeHarness::scripted(vec![]), 64, Setup { programs: true, ..Setup::default() }).await;
      let repo = fx.add_repo().await;
      let plugins = fx.program_plugins.clone().unwrap();   // the program status's manager, not `fx.state.plugins`
      let new_agent = |body: serde_json::Value| fx.call(Method::POST, "/v1/agents", Some(body));
      // Missing (the empty folder): New agent says what a message says.
      let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
      assert_eq!((status, body["error"].clone()), (StatusCode::CONFLICT, json!("program_unavailable")));
      assert_eq!(body["message"], "Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.");
      let (status, body) = new_agent(json!({"repo_id": repo.id, "program": "codex"})).await;
      assert_eq!((status, body["error"].clone()), (StatusCode::CONFLICT, json!("program_unavailable")));
      assert_eq!(body["message"], "This daemon cannot run Codex yet.");
      plugins.set_enabled("claude-code", false).await.unwrap();
      let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
      assert_eq!(status, StatusCode::CONFLICT);
      assert_eq!(body["message"], "Claude Code is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.");
      let (status, body) = new_agent(json!({"repo_id": repo.id, "program": "copilot"})).await;
      assert_eq!((status, body["error"].clone()), (StatusCode::BAD_REQUEST, json!("bad_request")));
      assert!(fx.state.service.list_agents(true).await.unwrap().is_empty(), "nothing was made");
      // Usable: a stand-in claude in the status's folder, then the plugin on
      // again (enabling forgets the held answer, so the next question checks).
      write_stand_in_claude(&fx.program_bin);   // `--version` prints `2.1.332 (Claude Code)`; a script of this file
      plugins.set_enabled("claude-code", true).await.unwrap();
      let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
      assert_eq!((status, body["program"].clone()), (StatusCode::CREATED, json!("claude_code")));
      let (status, body) = new_agent(json!({"repo_id": repo.id, "program": "claude_code"})).await;
      assert_eq!((status, body["program"].clone()), (StatusCode::CREATED, json!("claude_code")));
      // The runtime's default program, when the body names none.
      let (status, _) = fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(json!({"queue_limit": null, "program": "codex"}))).await;
      assert_eq!(status, StatusCode::OK);
      let (status, body) = new_agent(json!({"repo_id": repo.id})).await;
      assert_eq!((status, body["message"].clone()), (StatusCode::CONFLICT, json!("This daemon cannot run Codex yet.")));
  }
  ```

  (`StatusCode::CREATED`: whatever the built route answers for a made agent; `list_agents`: the service's built list, by its own name.) In `service.rs`' unit tests, beside `the_service_logs_an_unresolved_environment_by_class`:

  ```rust
  #[test]
  fn a_program_that_cannot_run_is_logged_by_class() {
      // The sentence of a flag's file that is gone names that file.
      let refused = ServiceError::ProgramUnavailable(
          "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, which the \
           daemon was given with --claude-bin. Install it there, then Check again in Settings, Agent defaults.".into());
      assert_eq!(refused.logged(), "the program cannot run here");
      assert_eq!(refused.status_and_code(), (StatusCode::CONFLICT, "program_unavailable"));
      assert_eq!(IntentError::from(refused).logged(), "the program cannot run here");
  }
  ```

  and one through the service's test hook for the program an agent is made with: an agent service with a program status connected over a stand-in `claude`, `create_agent_with_program(repo.id, None, Some(AgentProgram::ClaudeCode))` and `create_agent_with_program(repo.id, Some("main"), Some(AgentProgram::ClaudeCode))` each answer an agent whose `program` is the one asked, and the stored row says the same (`store.get_agent`). (Only Claude Code is usable in this build, so the test cannot ask for another program and see it made; what it holds is that the program travels through `CreateAgentOptions` and not through its default, which the review reads in the function.)

  In `daemon_process.rs`, `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn` no longer gets as far as a turn: under the guard with no `--claude-bin` nothing is made. Its start, its stand-in named `claude` on `PATH` and its marker stay. In place of `create_agent(..).unwrap()`, `send_message(..).unwrap()` and the wait for the turn's end, it asserts: `client.create_agent(plain.id)` fails with `ClientError::Api { status: 409, code, message }`, `code == "program_unavailable"` and `message` equal to `Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run Claude Code.` (no `Agent process failed: ` before it); `client.list_agents(true)` is empty; `client.check_programs()` is not called (this daemon has no `--git-bin`); the marker is absent; the log holds `GUARD_NOTICE` once and does not hold the sentence (`does not run here`). "A turn and a pass under the guard fail with the sentence" stays held in-process by the first half's `under_the_guard_a_turn_and_a_pass_run_nothing_and_say_why` (its Task 10), and a refused message by the `api.rs` test above. The test keeps its name.

  In `e2e.rs`, `client.create_agent_with_program(repo.id, AgentProgram::ClaudeCode)` against a daemon started with `FakeClaude::daemon_options` answers an agent of that program. In `ensure.rs`, the two tests named under Files, edited as said there.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test api --lib service`, `cargo test -p smithagents-client --test e2e`. Expected: the message is kept (202), New agent ignores `program`.

- [ ] **Step 3: Implement** the variant with its two arms, `reserve_turn`'s answer, the question in `send_message`, `create_agent_with_program` over the options, the route's member, the client's call, and the built tests' edits.

- [ ] **Step 4: Run** `cargo test -p smithagents-server`, `cargo test -p smithagents-client`, `cargo test -p smithagents-app`. Expected: PASS (a red test that makes an agent on a daemon with no `--claude-bin` is one of those Files names: give it the flag, never loosen the refusal).

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): a message or New agent under a program that is not usable is refused before anything is kept`.

---

### Task 4: An intent's program, and its start refused before anything is made

**Files:**
- Modify: `crates/server/src/intents.rs` (`IntentError::ProgramUnavailable(String)`: 409 `program_unavailable`, with its arms in `code`, in `logged` (by name: `PROGRAM_UNAVAILABLE_CLASS`, never its text) and in `status_and_code`; `launch_agent` reads the intent's program, else the default, asks the program status **after the plain-folder check (`NeedsSourceControl`) and before the agent's environment resolves** (so before the base branch and any git), and makes the agent with it; `set_program`)
- Modify: `crates/server/src/api.rs` (`PUT /v1/intents/{id}/program`, right after `.route("/v1/intents/{id}/resolve", post(resolve_intent))`; its handler after `resolve_intent`; in its test module, which lists every `IntentError` on purpose: `variant()`, `VARIANTS` one longer (17 with the first half's `InvalidModel`) and a row of `every_intent_error_maps_to_a_fixed_status_and_code`)
- Modify: `crates/client/src/api.rs` (`set_intent_program`, in the agent programs section)
- Test: `crates/server/tests/queue.rs`, `crates/server/tests/intents.rs`, `crates/server/tests/api.rs`, `crates/client/tests/intents.rs`

**Interfaces:**
- Consumes: Task 2's wake on `programs_updated`; Task 1's `AgentService::programs`; the first half's `Unusable::for_start`, `Intent::program`, `CreateAgentOptions::program`.
- Produces:
  ```rust
  // smithagents_server::intents
  IntentError::ProgramUnavailable(String)   // #[error("{0}")]; (409, "program_unavailable")
  impl IntentService {
      /// Sets the intent's program (`None`: the default one), while it is Draft, Complete or
      /// Queued; else `InvalidState`. Publishes it and wakes the scheduler.
      pub async fn set_program(&self, id: IntentId, program: Option<AgentProgram>) -> Result<Intent, IntentError>;
  }
  // smithagents_client::Client
  pub async fn set_intent_program(&self, id: IntentId, program: Option<AgentProgram>) -> Result<Intent, ClientError>;
  ```
- The route's body is `{"program": "codex"}` or `{"program": null}`; `program` is required: a body without the member is 400 `bad_request`. Serde's derive reads a missing `Option` member as `None`, which would clear the intent's program, so the body's struct is `struct SetProgramBody { #[serde(deserialize_with = "Option::deserialize")] program: Option<AgentProgram> }` (the member must be there, `null` or a word).
- A start refused is recorded as built (`start_reserved`: `could not start the agent: ` and the sentence in `last_start_error`, said once while it repeats; the intent keeps its state) and logged by its class (`could not start the intent's agent: the program cannot run here`). **A Queued intent is tried again at each pass of the scheduler**, which `programs_updated` wakes (Task 2). **A Complete intent that is sent is not**: Send answers the 409, the intent stays Complete with its start error, and nothing starts it later (Decision 14).
- The race left open (Decision 13): a program turned off after `launch_agent` asked and before the first message leaves an agent whose first turn fails.
- Leaves as built: every other start error and its order (`queue.rs`, `intents.rs`: the repository, `NeedsSourceControl`, then this, then the environment, then the base branch); an intent with no program starts under the default program, Claude Code unless set; an intent cannot start twice (`concurrent_starts_make_one_agent`).

- [ ] **Step 1: Write the failing tests** in `queue.rs`. Its fixture `Fx` has no program status and no plugin manager; a helper beside `fx_with` builds one that does, on the fixture's own bus:

  ```rust
  /// `fx()` with a program status connected: a manager over the embedded
  /// plugins whose finder looks only in a folder of the fixture's own, which
  /// holds a stand-in `claude` (`--version` prints `2.1.332 (Claude Code)`),
  /// publishing on `fx.bus`, the bus the scheduler follows.
  async fn fx_with_programs() -> (Fx, PluginManager) {
      let fx = fx().await;
      let bin = fx.tmp.path().join("program-bin");
      std::fs::create_dir(&bin).unwrap();
      stand_in_claude(&bin);
      let plugins = program_manager(&fx, CommandFinder::new(vec![bin]))   // on fx.bus, over embedded_plugins()
          .await;
      let service = ProgramService::new(plugins.clone());
      fx.agents.set_programs(service.clone());
      service.start(fx.bus.clone());
      (fx, plugins)
  }

  #[tokio::test]
  async fn a_queued_intent_under_a_program_turned_off_makes_nothing_and_starts_when_it_is_turned_on() {
      let (f, plugins) = fx_with_programs().await;
      // Queued as the file's other tests queue one: it waits on a dependency,
      // so its Send asks no program yet.
      let base = f.intent("base", &[]).await;
      let x = f.intent("dependent", &[base.id]).await;
      assert_eq!(f.svc.send(x.id).await.unwrap().state, IntentState::Queued);
      plugins.set_enabled("claude-code", false).await.unwrap();
      // The dependency resolves: the next pass reaches the intent, and is refused.
      f.mark_resolved(base.id).await;
      f.sched().run_pass().await;
      let stored = f.get(x.id).await;
      assert_eq!(stored.last_start_error.as_deref(), Some("could not start the agent: Claude Code is turned off on this runtime (its plugin, claude-code, is disabled). The intent starts once the plugin is turned on."));
      assert_eq!(stored.state, IntentState::Queued);
      assert!(f.all_agents().await.is_empty(), "no agent");
      assert!(f.worktree_dirs().is_empty(), "no worktree");
      // The error is said once while it repeats: another pass publishes nothing of the intent.
      let seq = f.bus.latest_seq();
      f.sched().run_pass().await;
      assert!(f.updates_since(seq, x.id).is_empty());
      // Turned on: `programs_updated` wakes the scheduler; nobody touches the intent.
      plugins.set_enabled("claude-code", true).await.unwrap();
      let sent = f.wait_sent(x.id).await;
      let agent = f.agent(sent.agent_id.unwrap()).await;
      assert_eq!((agent.intent_id, agent.program), (Some(x.id), AgentProgram::ClaudeCode));
  }

  #[tokio::test]
  async fn send_under_a_program_turned_off_is_refused_and_the_intent_stays_complete() {
      let (fx, plugins) = fx_with_programs().await;
      plugins.set_enabled("claude-code", false).await.unwrap();
      let intent = fx.intent("ready", &[]).await;          // Complete, no dependency
      let err = fx.svc.send(intent.id).await.unwrap_err();
      assert_eq!(err.status_and_code(), (StatusCode::CONFLICT, "program_unavailable"));
      assert_eq!(err.to_string(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled). The intent starts once the plugin is turned on.");
      assert_eq!(err.logged(), "the program cannot run here");
      let stored = fx.get(intent.id).await;
      assert_eq!(stored.state, IntentState::Complete);
      assert!(stored.last_start_error.as_deref().unwrap().starts_with("could not start the agent: Claude Code is turned off"));
      assert!(fx.all_agents().await.is_empty() && fx.worktree_dirs().is_empty());
      // Turning it on starts nothing: a Complete intent is no pass's to start.
      plugins.set_enabled("claude-code", true).await.unwrap();
      fx.sched().run_pass().await;
      assert_eq!(fx.state(intent.id).await, IntentState::Complete);
      assert!(fx.all_agents().await.is_empty());
  }
  ```

  (`fx`, `Fx::{intent, get, state, agent, all_agents, mark_resolved, wait_sent, worktree_dirs, updates_since, sched}`, `SchedulerHandle::run_pass`, and the fields `svc`, `agents`, `bus` and `tmp` are the file's own, as built. New beside them, and nothing else: `fx_with_programs`; `stand_in_claude(dir)`, a script; `program_manager(&fx, finder)`, a `PluginManager` over `embedded_plugins()` that publishes on `fx.bus`, built as `crates/server/tests/programs.rs`' `manager_on` builds one. The file's harness is `GateHarness`, no process: no program runs.) In `intents.rs` (a fixture with a program status connected over a stand-in `claude`, built as `queue.rs`' `fx_with_programs` is): an intent that names `agy` is refused on Send with `This daemon cannot run agy yet.` and makes nothing; one that names `claude_code` while the default is `codex` starts a Claude Code agent (`agent.program == ClaudeCode`); one with none starts under the default; **the order**: an intent on a plain folder that needs source control is refused `NeedsSourceControl` although its program is turned off (the plain-folder check comes first), and an intent whose program is turned off is refused for its program although its environment would not resolve (the program comes before the environment). In `api.rs` (the fixture with `programs`): `PUT /v1/intents/{id}/program` with `{"program": "codex"}` answers the intent with `"program": "codex"`; with `{"program": null}`, `null`; with `{}`, 400 `bad_request`, and the intent's program is what it was; with `{"program": "copilot"}`, 400; on a Sent intent, 409 `invalid_state`; Send of an intent whose program is not usable, 409 `program_unavailable` with `for_start`'s sentence. In `crates/client/tests/intents.rs`: `set_intent_program(id, Some(AgentProgram::Codex))` then `None`, against a daemon started as that file starts its others (`SpawnOptions` and `ensure`, with its stand-in flags).

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test queue --test intents --test api`, `cargo test -p smithagents-client --test intents`. Expected: an agent is made; the route is 404.

- [ ] **Step 3: Implement** the variant with its three arms and the test module's rows, `launch_agent`'s question at its place and the agent made with the program, `set_program`, the route with its body's struct, and the client's call.

- [ ] **Step 4: Run** `cargo test -p smithagents-server`, `cargo test -p smithagents-client`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): an intent may name its program, and its start makes nothing while that program is not usable`.

---

### Task 5: The guide's second part

**Files:**
- Modify: `docs/agent-programs.md` (the first half's guide: its "Not built yet" loses what this plan built; new sections below)
- Modify: `.cargo/config.toml` (its comment only: a daemon given no `--claude-bin` refuses New agent, a message and an intent's start, each with a sentence that names the variable; so the app run with `cargo run` makes no agent until `SMITHAGENTS_NO_PROGRAM_LOOKUP=0`)

**Interfaces:**
- Consumes: Tasks 1 to 4 as built.
- Leaves as built: the first half's sections; the vocabulary tests.

- [ ] **Step 1: Write** in `docs/agent-programs.md`: **The status of each program** (the routes and their answers, the design's JSON without `hold`, each state and when it is set, `unchecked` until a check ends, `installable`, the 60 s and 10 s, the check at the start in the background and only of the programs this build can run; that the app's connect still waits for agy's and Codex's checks through the plugin list until it reads this status instead; that the first message after a start waits for the start's check where it still runs, at most 10 seconds; the 503 `programs_unavailable`); **git** (checked when a person asks, why not at the start, its sentence, that it refuses nothing, `ok` with no version when its line holds none); **The event** (`programs_updated`, when: any check that finds a change, whoever asked, a plugin turned on or off or installed; one at the start of a daemon given a flag); **What is refused** (a message or chat, New agent, an intent's start, Send: each with its code and sentence; nothing kept or made, and the agent's state left as it was; **a Queued intent waits and starts on its own at a later pass, with no timer: a pass runs on an agent's update, a resolve, a limit's sample, a change of the secrets and `programs_updated`; Send on a Complete intent answers 409 and the intent stays Complete, to be sent again**; a feedback Submit or "Create implementation intent" that starts an intent is refused the same way; New agent is refused also for a flag's file that is gone, a `claude` older than 2.1.331 and one that is only a shell alias or function; a program whose file is there but which the lookup's trust rule refuses reads "not installed", and "Where a program is found" says which files those are; a mise shim whose pinned version is not installed is not refused, its turn fails and installs nothing; a program turned off between an intent's start and its first message leaves one failed first turn; the daemon's log says `the program cannot run here`, never the sentence); **An intent's program** (the route, until Sent; a body without `program` is refused; a polish pass runs under the runtime's default program, not the intent's); **Under cargo** (the first half's section gains: New agent, a message and an intent's start are each refused, so the app run with `cargo run` makes no agent until `SMITHAGENTS_NO_PROGRAM_LOOKUP=0`); **The client** (its four calls). The table of sentences gains this plan's. **Not built yet** keeps, in the first half's words, that Settings, Agent defaults is not in the app: until it is, a person installs by hand or with `POST /v1/plugins/{id}/commands/{name}/install`, and "Check again" is `POST /v1/programs/check`; git's sentence names the same screen. Paths `/path/to/…`.

- [ ] **Step 2: Run** `cargo test -p smithagents-server --test vocabulary` and `cargo test -p smithagents-app --test vocabulary` (the app's test target by its name: `cargo test -p smithagents-app vocabulary` filters test functions, none of which holds that word, and runs nothing; the app's test reads `docs/*.md`, this guide among them). Expected: PASS, with tests run.

- [ ] **Step 3: Run the full check.** Expected: clean.

- [ ] **Step 4: Commit** — `docs: agent programs, the second part: the status, the event, and what a program that is not usable refuses`.
