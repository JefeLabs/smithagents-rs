# The Container Agent Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-06.** Written against `main` at `0a279a0` and against plan 1 (`docs/superpowers/plans/2026-12-06-the-isolation-record-and-engine.md`) as its Interfaces give it; not built. Built on the branch `feat/agent-isolation`, in the worktree `.worktrees/agent-isolation`, after plan 1's nine tasks; merged into `main` together with plan 1, never apart (ruling (a) of the pre-flight, plan 1's Decision 5). Twelve tasks (1, 2, 3, 4a, 4b, 5 to 11). The pre-flight (`.superpowers/roadmap/drafts/b4p2-preflight.md`) and the coordinator's rulings on it and on this draft (`.superpowers/roadmap/b4p2-rulings-1.md`, `.superpowers/roadmap/b4p2-rulings-2.md`) are applied: see the list below. The second of the three plans of part B4, "agent isolation: folder, worktree or container" (item 2 of the design's "Suggested split into plans"). Plan 3 (the image, the app and the guides) builds on it. The sandbox design builds on both plans and is not planned here: Decision 18 says what room is left for it.

> **Pre-flight applied (2026-12-06).**
> - **B1** Task 11's secrets test asserts the paths this part could log one by one (the fake's folder, `remote.git`, `alpha`, `oauth`, `push`, `secrets.toml`'s path), never the test's whole folder: `main` logs the home at start, unchanged.
> - **B2** `fake.set("state", "ready")`, never `""` (Tasks 6 and 9).
> - **B3** No dead code by moving: Task 2 re-exports every sentence item from `service`; `ContainerEnv` and `container_env` move to Task 3 (their first caller); `is_engine_name`, `colliding_name` and `holds_sign_in` go to Task 3, those the build reports dead under `expect(dead_code)` until Task 6 (Decision 24); `is_container` moves to Task 7.
> - **W1** "Gone" needs a positive answer: `agent_volumes` (`volume ls -q --filter label=smithagents.agent=<id>`, exit 0 without the name) replaces `volume inspect`; any other failure is `container_unavailable` (turn, Deliver) or `undelivered_work` with that sentence (close). New tests in Tasks 7 and 9 (the ready answer kept, then `not_running`); the fake's side is plan 1 Task 4 as amended.
> - **W2** STATUS_SCRIPT never fails on the clone's state (`|| echo -`); `Status` reads `Option`s; `Status::undelivered` and `Status::nothing_to_deliver` (Task 1) say what an unknown means; Task 8 tests a renamed branch and a missing `origin/<default>`.
> - **W3** `sweep_at_start` is `settle` and `sweep_after_read(engine, home, Result<ContainerAgentIds, StoreError>)`, tested with an `Err` (nothing runs, `None`).
> - **Decision 151 of the roadmap** (Decision 23 here): the sweep removes a volume only when its `<id12>` is a closed row's and no open row's; a volume of no row is kept and counted (`kept`). Decision 9, Review Focus 3, the sweep's constraint and Task 4b's tests follow it.
> - **Size**: Task 4 is split into 4a (the guard, one-shot runs, the stop) and 4b (the sweep and its gate), 4b before Task 6; Tasks 10 and 11 are merged into Task 10; the daemon's task is now Task 11.
> - **S1 to S22**: S1 the plain check before `container_from_branch`; S2 `create_from` through `create_agent_with`; S3 `git init --bare`; S4 a 2 s hang, an 8 s bound and `wait_until_gone` factored in Task 1; S5 `one_shot` awaits the removal on a time-out; S6 `FAKE_CLAUDE_SLEEP=30` on every guard test that waits; S7 the fake's own group per named container (plan 1 Task 4), the tests wait for the whole group, `elsewhere` ends by `rm -f`; S8 `PUSH_CREDENTIAL_COULD_NOT` and `ServiceError::PushCredentialUnresolved`; S9 the four real `SecretsOverview` literals and `fx.write`; S10 `DeliverAnswer` is `PartialEq` only; S11 `wait_done` waits for `!turn_in_flight`, the daemon's `wait_idle` for an assistant message; S12 dropped; S13 `timeout(…).is_err()`; S14 one trailing `.` dropped; S15 the status's fourth line (other branches and the stash; `--glob='refs/stas[h]'`, since `--glob=refs/stash` reads as `refs/stash/*`); S16 the stored `folder` rows, `Place` from the isolation decided, `Limits::of`; S17 `{in_place:?}`; S18 `messages(agent.id, 0)`; S19 `launch_agent`'s suffix rule reused (Decision 25); S20 `discard_agent` logs `undelivered_work` at `warn`; S21 `admit` written in by Tasks 7 and 10 when on the branch, else "After the last task"; S22 dropped.
> - **Notes**: beside Decision 17 (decision 150) and Decision 22 (upload-pack's residual); for plan 3's brief, `/work` owned by uid 1000 ("After the last task").
> - **Where a ruling is not applied as written**: S15's `--glob=refs/stash` is `--glob='refs/stas[h]'` (git reads the first as `refs/stash/*`); the B3 trio is in Task 3, not Task 2 (Decision 24); S19 asks the repository's rows, not git (Decision 25); at the close an unknown `HEAD` counts as undelivered even when the branch is at the delivered commit, stricter than W2's words (an unborn `HEAD` can sit beside uncommitted work).
> - **Added beyond the rulings**: `ServiceError::PushCredentialUnresolved` (S8's own log class needs its own variant; code `agent_env_unresolved`), the log line `the container sweep did not run` (a `SweepFailed` at start), and `Limits::of` (S16's bounds, in Task 1).

**Goal:** A repository with source control and an https remote can have agents that work in a container: made by New agent or by an intent's start under a `container` default or choice, each turn a fresh container over the agent's two volumes with the program's sign-in and secrets handed by name only, its stream read as a host turn's is, its container removed when the turn is given up, when the daemon stops and at the next start; the owner delivers the agent's branch by a push the daemon makes, and closing the agent removes its volumes, refusing while work is undelivered unless told to discard it.

**Architecture:** The engine's side grows in plan 1's module `crate::engine` (`crates/server/src/engine/`): `container.rs` (the names, the labels, the three fixed scripts and every argument list, pure functions), `call.rs` (one run of `docker` whose values are handed by name, its output bounded, its process group killed on time-out), and plan 1's `ContainerEngine` gains the in-flight set, the guard that removes a turn's container, one-shot containers, the stop path's removal and the start's sweep with its gate. The harness gains the `TurnPlace` seam: `TurnRequest.place` is `Host` or `Container(ContainerRun)`; `Programs::run_turn` checks a container turn's program by its binding (`ProgramService::binding`, no host file needed), and `ClaudeCodeHarness` builds `docker run … claude <what build_args makes>` with the environment `child_env::container_env` makes (`agent_process_env` on an empty snapshot). The agent service gains `service/containers.rs` (creating, the turn's place, Deliver, the close's ask), with one `ServiceError::Container` variant carrying each of the design's codes. The wire gains `CreateAgentRequest.isolation`, `CloseAgentRequest`, `DeliverAnswer` and the secrets overview's `container_git`; `POST /v1/agents/{id}/deliver` is the one new route. The choice reaches New agent and intents in Task 10, after everything a container agent needs is built, so no task leaves a reachable container agent half made.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, schemars (core's `schema` feature), `sha2` (already a dependency of `crates/server`), tracing; POSIX `sh` scripts run inside the container; plan 1's `fake-docker` and the tree's `fake-claude` as stand-ins; `tools/contractgen` for the generated wire files. No new crate in the Cargo workspace.

**Spec:** `docs/superpowers/specs/2026-12-03-agent-isolation-design.md` (on `feat/agent-isolation`). Read "The design" (the container agent: "The image", "Programs", "The sign-in and the secrets of a container agent", "What a container agent does, end to end", "Delivering", "The brief", "Intents and the queue"), "How it is tested", "Compatibility", "Real runs", "Suggested split into plans" item 2, "Left to the builder" and "Calls made for the owner" before any task. Read plan 1 whole, with its "Decisions made while planning": every name this plan takes from it is named below by its task. Read, of `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md`, "Where the choice is kept", "Compatibility" and what it says of a container agent (no sandbox is ever around one); nothing of it is built here.

## Global Constraints

**Carried from the brief, word for word**

- **No test, check or step runs the real `docker`** (nor `claude`, `agy`, `codex`, `mise`, `gh`, `ssh`, `sbx`, `box`): tests use plan 1's `fake-docker` through `--docker-bin`; the engine guard set by `.cargo/config.toml` is never cleared; no flag is dropped to "prove" one. A real run of `docker` is the owner's or the coordinator's, never a test's.
- **A stand-in is a guarded script, warmed only through the shared `warm`** (rules.md): it starts with `#!` and has its guard line (holding `STAND_IN_WARM_UP` and `exit`) in its first five lines. The tree's `fake-claude` has no guard line today (plan 1's "where `main` differs"): this plan puts it in a container's `bin`, so the task that does (Task 3) adds the guard line and warms it.
- **A secret's value never appears on a command line, in a log line, in a `Debug` or in an event**: `-e NAME` only, the value set in the engine command's environment from the agent's environment (decision 6 of the agent-programs design); a test proves the run line holds no value (the fake refuses `-e NAME=VALUE` but the plan 1 exception, Decision 8 there).
- **A time-out or a stop kills the whole process group, and its test shows a child gone, not only the leader.**
- **The daemon never runs `docker` before a container agent exists or `container` is the default** (as plan 1 rules; `ContainerEngine::ready` for an agent being made is ruling (c)'s exception).
- **The daemon's log** never holds a path, an engine's printed text beyond the design's readings, a program's text, a secret's value or text from `secrets.toml`.
- **A migration file is immutable once committed.** Sentences keep the vocabulary; every sentence a person reads is the design's or one this plan's decisions write. A Workspace never "runs on" a machine; where agents run is a runtime; an agent in a container is never a runtime.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Lints: the six counted lints on new code; the branch's count never rises above `main`'s (2947).

**From rules.md and plan 1, binding every task**

- Words: the product is SmithAgents; the grouping is a Workspace and the word never appears in `crates/server/src` or `crates/core/src`, comments included (`crates/server/tests/vocabulary.rs` reads them); the daemon says "this runtime" and "the daemon". The engine is "the container engine", its program `docker`, and "Docker" only where a person must act on it.
- Hard rules: work only in `.worktrees/agent-isolation` on `feat/agent-isolation`; never push, merge, amend, force, `git reset --hard` or bare `git stash`; install nothing (no Docker, no `brew`, no global `rustup update`); never stop or signal a process you did not start (a desktop app and its own daemon run on this machine).
- Tests: no helper in a `tests/` file, and no code in `tools/test-support/src` outside `#[cfg(test)]`, calls `unwrap` or `expect`: it returns a `Result` or uses `unwrap_or_else(|e| panic!("…: {e}"))`. No test sets or clears its own process's environment (`std::env::set_var`, `env_clear`): a test hands a child its variables (`Command::env`) or hands a function a snapshot. No new source file holds `env_clear(` (`every_cleared_environment_keeps_both_switches` in `crates/smithagentsd/tests/daemon_process.rs` fails for one not in its list): every environment this plan builds goes through `crates/server/src/child_env.rs`. Test repositories are `octo/alpha`-style; remotes in tests are `https://example.invalid/octo/alpha.git`, reached through `fake-docker`'s `remotes` file, never the network.
- Lints: no `unwrap`/`expect` outside tests (a poisoned lock is `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning a `Result` has `# Errors`; no function, tests included, over about 100 lines after `rustfmt` (split a long test into named helpers); no `as` cast that can wrap; no `allow` of the six (the gate forces them to warn). Adding lines to a function already over the limit on `main` (`run()` in `crates/smithagentsd/src/main.rs`, `turn_events` in `crates/server/src/harness/run.rs`) does not raise the count; a new long function does. `unsafe_code` stays forbidden.
- `Debug`: every new type that holds a path, a value, a sentence that names a file, or a name from `secrets.toml` has a hand-written `Debug` that prints none of them (names of variables only where plan A1's `AgentEnv` already prints them).

**Added by this plan**

- **What may run.** The only engine a test or a test's daemon runs is a copy of `crates/server/tests/bin/fake-docker` made by `smithagents_test_support::FakeDocker::new` (plan 1, Task 3) and given by `--docker-bin`, or by `EngineLookup::flagged`, or as `ContainerRun.file`. The only `claude` a container of a test runs is the stand-in `FakeDocker::install_claude` writes into the copy's `docker/bin` (Task 3). Every git a container of a test runs is the machine's `git` on the fake's `PATH`, reaching only a bare repository of the test's own temporary folder through the fake's `remotes` file.
- **Values by name.** Every `docker` command this plan runs (turn, setup, push, status) is given its values on its own process environment and names them with `-e NAME`. The only `-e` with `=` is `-e HOME=/home/agent` (the turn's), which holds no secret. `SMITHAGENTS_GIT_TOKEN`, `SMITHAGENTS_GIT_USER` and `GIT_TERMINAL_PROMPT` (value `0`) are handed by name too. A value is set on a command only through `child_env.rs` (`container_env`, `set_engine_env_with`), the one file that calls `Secret::expose` for a process.
- **What the engine's command is given:** plan 1's engine environment (`ENGINE_ENV_ALLOWLIST` and `PLATFORM_ENV_ALLOWLIST`, each when the daemon has it) plus the named values above. No other variable of the daemon.
- **Containers are named and labelled:** every container and volume this plan makes carries `--label smithagents.home=<h>` and `--label smithagents.agent=<id>` (Decision 6), so the sweep finds every one this daemon's home made.
- **Time limits:** `CALL_TIMEOUT` 10 s (volume create, rm and ls, `ps`, `rm -f`), `REMOVE_TIMEOUT` 10 s (the guard's and the stop path's `rm -f`), `STATUS_TIMEOUT` 20 s (the close's and Deliver's ask), `PUSH_TIMEOUT` 5 min, `CLONE_TIMEOUT` 10 min. A turn has no time limit, as today. A one-shot container whose call times out is removed by name (`rm -f`) at once.
- **The log.** New lines, exactly: `container sweep finished` (`info`, fields `containers`, `volumes` and `kept`, counts), `the container sweep could not read the agents` (`warn`, no field), `the container sweep did not run` (`warn`, no field), `could not remove the volumes of a closed container agent` (`warn`, field `agent_id`), `removed containers left running at stop` (`info`, field `count`), `the agent of a failed start holds work that was not delivered; it stays open` (`warn`, field `agent_id`), and a refusal logged by its code only (`ServiceError::logged`; `PushCredentialUnresolved` by its class, `the push credential could not be put together`). Never a name of a container or volume (they hold an agent id, which the agent's own fields already log, but nothing else), an image name, a remote, a branch, a commit, a sentence, or anything the engine or git printed.
- **The engine is wanted** (plan 1, Task 7's `settle`) when an open agent is a container one or `container` is the default. The start's sweep runs only then (Decision 9), and is no check: it runs `ps` and `volume ls` (and `rm -f`, `volume rm -f` for what it finds) on the lookup's file and keeps no status (plan 1's ruling (c)). It removes every leftover container of this home, and a volume only when its `<id12>` is a closed container agent's row and no open one's; a volume of no row is kept and counted, never removed by the daemon (Decision 23, the roadmap's decision 151); a failed read of the agents removes nothing. `ContainerEngine::ready_with` is called only by the paths of a container agent: its making, its turn, Deliver and its close (Decision 21 on its two times), each passing the image its agent defaults name (`container.image`, else `BUILT_IMAGE`), read once where the caller already reads the defaults. A one-shot call given up before its end kills its process group and removes its container, as one that times out does.

**The wire**

- `PROTOCOL` is **not raised again**: plan 1 raised it once (Task 1) for plans 1 and 2 together. Every task here that changes the wire extends plan 1's history line in `crates/core/src/lib.rs` (`N: agent isolation: …; container_engine in the programs status`) by its own clause: `; container_git in the secrets overview` (Task 5), `; Deliver and its answer` (Task 8), `; the close's body` (Task 9), `; isolation on a new agent` (Task 10). After `main` is merged into the branch the coordinator sets the number once, as plan 1's "After the last task" says.
- A task that changes the wire adds its types to `collect_schemas` in `tools/contractgen/src/lib.rs` in name order (count the array's length again; never before a merge of `main`), runs `cargo run -p contractgen -- generate`, sees `cargo run -p contractgen -- check` exit 0, and commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`). Never edit a generated file by hand; never run `node`.
- Every new wire type derives `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`; a `DateTime<Utc>` uses `schemars(schema_with = "crate::schema_helpers::date_time")`. A new member of an existing type is `#[serde(default)]` (and `skip_serializing_if = "Option::is_none"` on a request's optional member, as `CreateAgentRequest.base` has). No new type is `deny_unknown_fields`.

**Names, limits and texts (from the design)**

- Names: `<id12>` is the first 12 hex digits of the agent's id (`id.0.simple()`); the turn's container `sa-<id12>`; the volumes `sa-<id12>-work` (at `/work`) and `sa-<id12>-home` (at `/home/agent`); the one-shot containers `sa-<id12>-setup`, `sa-<id12>-push` and `sa-<id12>-status`. `<h>` is the first 16 hex digits of the SHA-256 of the daemon's home path (Decision 7 on its form). The labels `smithagents.home=<h>` and `smithagents.agent=<id>` (the id as `AgentId` displays it).
- The turn's run line, exactly:
  ```
  docker run --rm -i --init --name sa-<id12>
    --user 1000:1000 --cap-drop ALL --security-opt no-new-privileges
    --memory <memory_mb>m --cpus <cpus> --pids-limit 512
    --label smithagents.home=<h> --label smithagents.agent=<id>
    --pull never --tmpfs /tmp
    -v sa-<id12>-work:/work -v sa-<id12>-home:/home/agent -w /work
    -e HOME=/home/agent -e NAME1 -e NAME2 …
    <image> claude <the args build_args makes>
  ```
  `<cpus>` as Rust's `Display` of the `f32` prints it (`2`, `0.5`). The `-e` names follow `HOME` in the order `container_env` gives them.
- A one-shot container: `docker run --rm --name <name> --user 1000:1000 --cap-drop ALL --security-opt no-new-privileges --label smithagents.home=<h> --label smithagents.agent=<id> -v sa-<id12>-work:/work -w /work [-e NAME]… <image> sh -c <script> sh <params>…`.
- The credential helper (an argument, holding no secret): `!f() { test "$1" = get || exit 0; echo "username=$SMITHAGENTS_GIT_USER"; echo "password=$SMITHAGENTS_GIT_TOKEN"; }; f`. `[container_git].user` defaults to `x-access-token`. The clone's identity: the repository's `user.name`/`user.email` as the daemon's git reads them, else `SmithAgents agent` / `agent@smithagents.invalid`.
- The codes, each 409 unless said, and their sentences, exactly:
  - `container_unavailable`: the engine state's sentence (plan 1, Task 6: `NOT_INSTALLED`, `NOT_RUNNING`, `GUARDED`, `file_unusable(file)`, `too_old(version)`).
  - `container_image_missing`: `The image NAME is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.` (plan 1, Task 6's `image_missing(name)`).
  - `container_from_branch`: `A container starts from the remote's default branch, not from a branch of this computer.`
  - `container_program_unsupported`: `PROGRAM does not run in a container yet. Choose Claude Code, or a worktree.` with `AgentProgram::name` (Decision 4).
  - `container_sign_in_needs_token`: `Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a container cannot use. Give it a token: add CLAUDE_CODE_OAUTH_TOKEN to [agent_env] in secrets.toml (claude setup-token prints one).`
  - `container_env_collision`: `The variable NAME is one the container engine's command needs here, so an agent in a container cannot be given it. Use another name.`
  - `container_work_missing`: `The work of this agent's container is gone: its volume was removed outside SmithAgents. Close the agent.`
  - `container_clone_failed` (502): `The clone of the repository failed: LINE.` (the last line of git's output, masked, one trailing `.` of it dropped, at most 200 characters).
  - `needs_remote`: `A container delivers its work as a pull request, so the repository needs a remote. This one has none.`
  - `remote_not_https`: `A container pushes over HTTPS with a token. This repository's remote is not an https address; change the remote or use a worktree.`
  - `undelivered_work`: `This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work.`
  - `needs_container`: `Only an agent in a container delivers by a push.`
  - `nothing_to_deliver`: `This agent has no commits to deliver.`
  - `delivery_credential_missing`: `Delivering needs a token for the repository's host. Add [container_git] with a token to secrets.toml, and its host if that is not github.com.`
  - `delivery_failed` (502): `The push to origin failed: LINE.` (as the clone's).
- A container turn's failure, after the runner's `claude exited with <status>`: 125 `The container engine could not start the container.`; 126 and 127 `This version of the image has no claude. Build the image again in Settings, or name another.`; 137 `The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.` (Decision 12 on the joint).
- Deliver's answer (200): `{"agent": {…, "delivery": {…}}, "branch": "agent/mercury-1a2b3c4d", "base": "main", "commit": "<40 hex>", "remote": "https://github.com/octo/alpha", "compare_url": "https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1", "uncommitted": false}`; `compare_url` only for the host `github.com`, else `null`.
- The brief of a container agent: its append `Work only in this folder, /work, a clone of the repository made for you. Satisfy every acceptance criterion in the intent you are given. Commit your work on the current branch. Do not push and do not open a pull request: you have no credential for either, and the owner delivers your branch when you are done. When you are done, say what you changed.` and its "Depends on" line `This folder is a clone of the repository's default branch as it was when you started. The work of these dependencies is here only if it was merged before then.`

**The full check**, as the last step before each task's commit, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It is clean when it prints `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0`, `clippy baseline warnings` is not above the count before the task (2947 on `0a279a0`), and no test daemon of the worktree is left; it is judged by those exits, never by pass counts. Under decision 136 a builder that is a subagent runs, in its place, `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap` and the tests of the crates it touched, commits, and the coordinator runs the full check on the commit. One commit per task, message in the style of `git log` (`feat(server): …`), ending with the session's co-author trailer. A flake is run again, never ignored.

## Decisions made while planning

1. **Claude Code only; agy is refused, as the design says.** The brief asks for "the run line for a turn of each agent program (Claude Code and agy; Codex parked)"; the design runs only Claude Code in a container (its call 10, accepted under decision 132) and refuses agy `container_program_unsupported`, and agy has no adapter on `main` (`harness/programs.rs`'s `has_adapter`, `programs.rs`'s `can_run`: Claude Code only), so there is no host run line of agy to carry into a container. The seam takes agy as one more arm of `Programs::run_turn`'s container match and of `create_container_agent`'s program check (Task 6, check 5) once its adapter and a token sign-in exist. *Cost if wrong:* a later task of one arm, plus agy's image package (plan 3). **For the coordinator to rule.**
2. **The clone is made from the remote, and Deliver pushes to it, as the design says** (from a fresh repository, to the host repository's `origin`: Decision 22 changes how, not where). The brief says "cloned from the host's repository" and "the branch fetched back to the host"; the design clones `origin`'s address inside the container and the daemon pushes the branch to `origin` from a one-shot container (its calls 5 and 6). Fetching back would put the agent's branch in the owner's repository and needs no credential; the design chose the push so the owner opens a pull request. *Cost if wrong:* Deliver's push becomes a `git fetch` from the volume (a host path the container cannot give) — a redesign. **For the coordinator to rule.**
3. **The image** is the settings' `container.image`, else plan 1's `BUILT_IMAGE` (`smithagents-agent:1`), as plan 1's `ReadyEngine.image` names it: the caller passes that name to `ready`/`ready_with`, and the run's image is taken only from `ReadyEngine.image.name`, never from a second reading of the settings. Building it (the Dockerfile and `POST /v1/container-image/build`) is plan 3, per the design's split (its item 3, "The Dockerfile text and `POST /v1/container-image/build`"), though the brief lists "the image (built from the product's Dockerfile …)" in this plan's scope; until plan 3 the owner names an image, or a test lists the name in the fake's `images`. *Cost if wrong:* two tasks moved from plan 3 into this one, past its twelve. **For the coordinator to rule.**
4. **`container_program_unsupported` names the program.** The design's sentence is `agy and Codex do not run in a container yet. Choose Claude Code, or a worktree.` "(with the program's own name from `AgentProgram::name`)"; read as a template: `{name} does not run in a container yet. Choose Claude Code, or a worktree.` (`agy does not run …`, `Codex does not run …`). *Cost if wrong:* one constant.
5. **The binding refuses only by the plugin's state; the adapter is the container check's.** `ProgramService::binding` refuses `Unsupported` when no provider is loaded and `TurnedOff`/`Unsupported` when the plugin's commands are not usable (as `derive` does), and does not ask `can_run`: so an agy container agent is refused `container_program_unsupported`, the sentence that tells the owner what to do, not the host's "not supported" one. *Cost if wrong:* the order of two refusals.
6. **Every container and volume is labelled, the one-shot ones too.** The design's setup line has no `--label`; without one the sweep cannot find a setup, push or status container left by a crash, and its fixed name (`sa-<id12>-push`) would then fail every later Deliver with 125. The one-shot containers carry the turn's two labels, sit in the in-flight set while they run (so the stop path removes them), and are removed by name when their call times out. *Cost if wrong:* none; two arguments.
7. **`<h>` hashes the canonical home path.** `home_label` takes `Paths::home`, canonicalised when that resolves (else as given), as its bytes (`OsStr::as_bytes`): a relative or symlinked `--home` gives the same label from one start to the next, so leftovers are found. *Cost if wrong:* leftovers of a home started through another path are not swept.
8. **The clone is made outside the creation lock.** `create_agent_at` holds the repository's create lock from the name's choice to the row; a clone can take minutes. The container path chooses the name, colour and id under the lock and records them in a new `Inner.making` set (counted as taken by the next choice), lets the lock go, makes the volumes, the clone and the folder, then takes the lock again to save the row and drops its entry. *Cost if wrong:* none outside the agent service.
9. **The start's sweep runs only when the engine is wanted** (plan 1's `settle`: an open container agent, or `container` the default), in the background, and every container path waits for it (`ContainerEngine::after_sweep`). It is the daemon's one run of `docker` at a start, and it is not a check (plan 1's ruling (c) keeps "no check at the daemon's start"): it runs `ps` and `volume ls` on the lookup's file and keeps no status, so the programs status still reads `unknown` until Check or a container path asks. The design says "runs only when at least one agent is a container one"; a closed agent is still a row, and reading it so would run `docker` at every start forever after the first container agent. So a volume whose removal failed at close (logged) waits for the next start that wants the engine; one that a crash left during a creation, of no row, is kept and never removed by the daemon (Decision 23). It removes every container labelled with this home (none of this run exists yet: the gate holds every container path), and the volumes labelled with this home whose `<id12>` is a closed container agent's and no open one's (an open one in any state, `Dead` included); a volume of the scheme whose `<id12>` is no row is kept and counted (Decision 23); names not of the scheme are left alone; when the agents cannot be read it removes nothing (`sweep_after_read`, Task 4b). *Cost if wrong:* a leftover volume kept longer. **For the coordinator to rule.**
10. **`[container_git]` keeps `FileRead::Read(Entries)` as it is.** `token` is an entry of `Entries` (`("container_git", "token")`, a `Pointer` of any form `[agent_env]` takes); `user` is no pointer and is kept beside the entries, on `SecretsFile` (`git_user`), read from the same text by the same parse. Every filter of the secrets service that says "not `AGENT_ENV`" learns the second table (the token is never an unused entry). An edit of another table keeps the `[container_git]` lines as written (toml_edit's document). The overview gains `container_git: Option<AgentVariable>` (`null` with no `token`), its `name` `token`, its state the last resolution's; `check(CheckScope::All)` resolves it beside `[agent_env]`'s variables (the design: "lists it among the secrets it checks"; it gives no wire shape, so this is the smallest). A token pointer that does not resolve refuses the clone and Deliver with 409 `agent_env_unresolved` and its own sentence, `the push credential could not be put together: container_git.token (SENTENCE). See Settings, Secrets.` (`ServiceError::PushCredentialUnresolved`, logged as its class: pre-flight S8); a missing table clones without a credential and refuses Deliver `delivery_credential_missing`. *Cost if wrong:* one member of the overview. **For the coordinator to rule (the overview's shape).**
11. **The close's ask when the engine cannot answer** refuses with the code `undelivered_work` and the engine state's sentence (the design: "the same refusal with `container_unavailable`'s sentence unless the body says discard"), so the app offers its "Close and discard" on that code (plan 3). A work volume the engine positively did not list (`volume ls -q --filter label=smithagents.agent=<id>` exited 0 without it) holds nothing to lose: the close goes on; a listing that failed is no such answer and refuses as the engine does (pre-flight W1: a close during a Docker stop must not delete work). The internal closers (an intent's failed start: `discard_agent`, `close_after_turn`) close without discarding: a container agent whose failed start did work is refused, stays open and is logged at `warn` by its code only (an expected answer, pre-flight S20); one with nothing to lose closes. *Cost if wrong:* an intent's agent left open after a failed start.
12. **How the failure texts join the runner's message**: `claude exited with exit status: 137. The agent's container was stopped: …`, then the stderr tail as today (`; stderr: …`). The word stays `claude`. *Cost if wrong:* one `format!`.
13. **Undelivered work** is: uncommitted changes (`git status --porcelain` not empty); or `HEAD` not the agent's branch (work on another branch or a detached `HEAD`, which the close would otherwise lose); or any commit of another local branch or of the stash that is on none of `origin/<default>`, the agent's branch and the delivered commit (pre-flight S15); or, with a delivery, the branch not at the delivered commit; or, with none, any commit on the branch not on `origin/<default>` (the clone's starting point). Any value the script could not read (a `-`: a renamed or deleted branch, an unborn `HEAD`, a missing `origin/<default>`) counts as undelivered, but `ahead` is not read once the branch is at the delivered commit (pre-flight W2). Deliver's `nothing_to_deliver` is: no agent branch (`tip` unknown), the branch at the delivered commit, or no commit on it beyond `origin/<default>`; an unknown count pushes and lets the remote decide; Deliver ignores the other branches and the stash. Both read the agent's branch, which is what Deliver pushes (the design reads `HEAD`; the brief tells the agent to commit on its branch). One status script answers both (five lines: the branch's commit, `HEAD`'s, the count ahead, the count elsewhere, `uncommitted`/`clean`, each `-` when it cannot be read); the script never fails on the clone's state, so only a run that cannot start, exits non-zero or times out is `container_unavailable`. `Status::undelivered` and `Status::nothing_to_deliver` (Task 1) are the two readings. *Cost if wrong:* one comparison.
14. **New agent with a `base` and no `isolation` is a worktree**, as an intent from a branch of this computer is (the design's exception for intents, its call 14): a request that names a local branch keeps working under a `container` default. An explicit `"isolation": "container"` with a `base` is `container_from_branch`. `"isolation": "folder"` on a repository with source control is 400 `invalid_isolation` with plan 1's sentence; `worktree` or `container` on a plain repository is `needs_source_control`. *Cost if wrong:* one condition.
15. **What fails outside the clone and the push** (a volume create, a volume listing, the status call that cannot start, exits non-zero or times out) refuses `container_unavailable` with plan 1's `NOT_RUNNING` sentence; a service with no engine connected (routers tests build by hand) refuses it with `NOT_INSTALLED`. A clone or push that does not finish in its time is `container_clone_failed` / `delivery_failed` with the line `it did not finish in time`. *Cost if wrong:* a sentence.
16. **A turn also checks the image** (`container_image_missing`), the sign-in and the collision before the message is kept, beside the design's engine and volumes: `ready(image)` (the image the caller's defaults name) answers the image with no extra run, and a turn that would only fail with 125 is better refused before it is stored. *Cost if wrong:* none.
17. **The clone's identity is read in the repository** (`git config --get user.name`/`user.email` run in its folder, so a repository's own identity wins over the global one) and passed as positional parameters of the fixed setup script, never spliced into it; a value that starts with `-` or holds a control character is replaced by the default. Branch names and the remote are positional parameters too, after `--branch`, `-c` and `--`. *Cost if wrong:* commits authored by the default identity. **Noted for the owner beside Decision 22 (the roadmap's decision 150):** a repository's own `user.name`/`user.email` wins over the global one, so an agent's commits carry the identity that repository is set to use.
18. **Room left for the sandbox design.** `TurnPlace` is an enum the sandbox plan extends (`Sandboxed`); the brief's `Place` is an enum it extends; every "is this agent's work on this computer" question here is `Agent.isolation == Isolation::Container` in one private helper per module (`service/containers.rs`'s `is_container`), which the sandbox plan replaces with its `works_on_host()`; the close's `discard_undelivered` and the code `undelivered_work` are the ones the sandbox design reuses. A container agent never takes a sandbox (the sandbox design's `sandbox_not_for_container`). *Cost if wrong:* the sandbox plan renames a helper.
19. **`worktree_path` of a container agent** is `<home>/containers/<id>/` (`Paths::agent_container_dir`), made before the row and again before each turn when missing; it is the `docker` command's working directory and nothing else. No code of the daemon reads an agent's host folder or branch besides the turn's `cwd`, `discard_unsaved` (worktrees only) and the feedback code (whose idea intents always start as worktrees): checked on `0a279a0`.
20. **Masking:** the clone's and the push's last line is masked by a `Masker` built from the credential (`Masker::new` over an `AgentEnv` holding `SMITHAGENTS_GIT_TOKEN`) and cut to 200 characters after masking.
21. **A path a person presses never answers a kept refusal of the engine.** Plan 1's `ready(image)` keeps a refusal for 10 s and a ready answer for 60 s; a person who has just started Docker or built the image and presses New agent again would be refused again from memory. The paths a person presses (New agent, a message, Deliver, close) call `ready_with(image, USABLE_FOR, Duration::ZERO)`, and when the answer's image is not present they ask once more with `ready_with(image, Duration::ZERO, Duration::ZERO)` (a fresh check) before refusing `container_image_missing`. An intent's start (`CreateAgentOptions.intent_id` set, and its first message) keeps `ready(image)`'s `(USABLE_FOR, REFUSES_FOR)` and asks no second time: the queue tries a refused start again at every pass, and with the engine stopped that would be a `docker version` of up to 10 s for each queued intent at each pass; with the kept refusal it is one every 10 s for all of them. *Cost if wrong:* one more `docker version` and `docker image inspect` per refused press.
22. **Deliver runs nothing of the agent's beside the token.** The design's push runs `git push origin` in the agent's own clone with the token in the container's environment; the agent controls that clone's `.git/config` and `.git/hooks` (a `pre-push` hook, a `url.*.insteadOf` or a changed `origin`), so it could send the token wherever it likes — what the design's "the push credential is never given to the agent's container" exists to prevent. So the push container makes a fresh bare repository in a temporary folder (`git init --bare`: a fetch into the branch a non-bare repository's unborn `HEAD` names is refused, pre-flight S3), fetches the agent's branch into it from the volume (`git fetch` of a local path reads the volume's objects and refs; no hook of the volume runs, and the push reads none of its configuration), and pushes from there to the address the daemon gives: the host repository's `origin` as `git::origin_url` reads it at the moment of Deliver (checked again for `needs_remote` and `remote_not_https`), never the clone's. The delivered `remote` is that address. *Cost if wrong:* none; a longer script. **For the coordinator to note: it changes the design's push line.** *The residual (accepted, rulings 2):* the fetch runs `git upload-pack` in the volume's repository, which reads that repository's `pack.*`, `uploadpack.*` and `core.*` configuration; an agent can make it slow or make it fail, never send the token anywhere (upload-pack is given no credential and runs no hook), and `PUSH_TIMEOUT` bounds the time it can cost.
23. **The sweep keeps a volume that has no row (the roadmap's decision 151, beyond the design and Decision 9).** Restoring an older state database, or making one anew in the same home, would make every container agent's volumes "no open agent's", and the next start that wants the engine would delete a person's work without a word. So the sweep removes a volume only when its `<id12>` matches a closed container agent's row and no open one's (a closed agent whose removal at the close failed); a volume of the scheme whose `<id12>` is no row is kept, counted as `kept` in `container sweep finished`, and never removed by the daemon. Containers are removed as planned (they keep nothing). A failed read of either list removes nothing. `Store::container_agent_ids` reads both lists in one query; `sweep_after_read` takes its `Result` (pre-flight W3). *The cost:* volumes a crash left during a creation (nothing of the person's yet) stay until removed by hand; plan 3's guide says how ("After the last task").
24. **Three functions wait in Task 3 under `expect(dead_code)`** (pre-flight B3, rulings 2). `is_engine_name`, `colliding_name` and `holds_sign_in` take `&ContainerEnv`, which moves to Task 3 with its first caller (`container_env`, the turn's run line), so they cannot stay in Task 2; their caller is Task 6's `check_container_env`, and moving them into Task 6 would grow the task the pre-flight called at its limit, which rulings 2 forbid. They go to Task 3 with their unit test, under `#[cfg_attr(not(test), expect(dead_code, reason = "Task 6 calls it"))]` (as `main` did for `set_agent_env`) on exactly the functions the non-test build reports dead: the builder writes them without the attribute, runs `cargo clippy -p smithagents-server`, and puts one on each function named (likely `colliding_name` and `holds_sign_in`; `is_engine_name` only if named too, since rustc may count a function called only by an expected-dead one as used, and an expectation not met is itself a warning `-D warnings` rejects). Task 6 removes them. Everything else of B3 moves as ruled: no other `expect(dead_code)` in this plan. *Cost if wrong:* two or three attributes for three tasks.
25. **A container intent agent's branch reuses `launch_agent`'s suffix rule** (pre-flight S19, rulings 2: the existing rule, not `-<id8>`). A container agent has no host branch, so git's `BranchExists` never fires and a re-run's second agent would be `intent/<slug>` again, its push diverging from the first's and rejected (`delivery_failed`). The rule is the same, asked of the rows instead of git: `intent/<slug>` when no agent row of the repository (open or closed) holds it, else `intent/<slug>-<the intent id's first BRANCH_SUFFIX_HEX hex>` (`container_intent_branch`, Task 10); when both are held, the start fails with the `BranchExists` a host start meets on its second try, as today's third host start does. *Cost if wrong:* a third start of one intent refused, as on the host; the `-<id8>` form would lift that limit.

**Where the code differs from the design** (planned against the code):

- `brief::compose` takes `in_place: bool`; its callers in `crates/server/tests/brief.rs` (about thirty), `crates/server/tests/intents.rs` and `crates/server/tests/queue.rs` pass `true`/`false`: they become `Place::Folder`/`Place::Worktree` (Task 10).
- `launch_agent` (`intents/execution.rs`) creates through `create_agent_with`, not `create_agent_with_program`: the isolation travels in `CreateAgentOptions.isolation`, and the container path lives behind `create_agent_with` (Task 6), so both callers reach it.
- `AgentServiceConfig` is a literal in sixteen files; this plan adds no field to it: the engine is reached through `ProgramService::engine()` (plan 1's `with_engine`) and the credential through `AgentEnvSource::container_git` (a new trait method with a default answer, so every test's source compiles unchanged).
- `api.rs`'s fixture runs `FakeHarness`, which never reaches an engine: the container tests have their own fixture, `crates/server/tests/containers.rs` (Task 6), whose agent service runs the real `Programs` harness over a `ProgramService` with an engine on a copy of `fake-docker`.
- `fake-docker` runs a container's command under `env -i`: no `FAKE_CLAUDE_*` variable of a test reaches `claude` inside. `FakeDocker::install_claude` (Task 3) writes a wrapper that holds them.
- `fake-docker`, as plan 1 Task 4 builds it (amended, pre-flight S7 and W1): a named container's command runs in a process group of its own (`perl -e 'setpgrp(0, 0); exec @ARGV or die' -- COMMAND…`), whose leader is written to `containers/NAME/pid`, and only `rm -f NAME` kills that group (`kill -9 -PGID`: dash's `kill` builtin takes no `--`); when the command ends, the run kills what is left of its group and removes `pid`, as the real engine stops every process of a container whose main process ended (plan 1 Task 4's fix round); killing the `docker` command's own group leaves the program running, as with the real engine, so only the guard, the stop path or the sweep ends it. While `state` is `not_running`, every subcommand exits 1 with "Cannot connect to the Docker daemon. Is the docker daemon running?". The guard's tests pin the recorded `rm -f sa-<id12>` call, the removed `containers/<name>/` and the end of the container's whole group (Tasks 4a and 11).
- `close_agent` has three callers (the route, `discard_agent`, `close_after_turn`); `close_agent(id)` keeps its signature and means "do not discard" (Decision 11).
- **No route stops a turn on `main`**: `AgentState::Stopped` exists on the wire, and nothing in the daemon sets it. The brief's "stopping a turn (the container is stopped and removed; the turn ends as a stopped turn)" is, in the code, the design's "giving a turn up": the turn's stream dropped, the daemon's stop, or `Failed`. Each removes the container (Task 4a: the guard and the stop; Task 11 end to end) and ends the turn as a host turn ends then (`Dead` at the next start for a stop or a crash; the volumes kept; the next message resumes, Task 7). A stop route is not this plan's; when one comes, it drops the stream and the guard does the rest.

**Files shared with other drafted plans:** `crates/core/src/lib.rs` (the history line), `crates/core/src/agent.rs`, `crates/core/src/secrets.rs`, `crates/server/src/child_env.rs` (A2 plan 1), `crates/server/src/programs.rs` (E1 plan 4's `with_holds`), `crates/server/src/secrets/{file,mod}.rs`, `crates/server/src/service/{mod,turn,agents,error}.rs`, `crates/server/src/store/agents.rs` (A2 plan 1), `crates/server/src/api/{mod,repos_agents}.rs`, `crates/server/src/intents/execution.rs`, `crates/smithagentsd/src/main.rs` (`run()`), `tools/contractgen/src/lib.rs` and the three generated wire files. Whichever merges second takes either side of a generated file and generates again. With E1 plan 4 (pre-flight S21) the same lines carry both plans, and both sides apply on each: `main.rs` chains `with_holds(…).await?` and `.with_engine(…)` on the one `ProgramService`; `send_message` asks E1's `admit(program, Use::Message)` on the container path too (after the binding); `launch_agent` asks `admit_start` before the container path too. Tasks 7 and 10 write these when `admit` is on the branch; else "After the last task" names who does.

## Review Focus

1. **A secret's value on the engine's command line, in a log or in an answer.** A recognisable token given as `CLAUDE_CODE_OAUTH_TOKEN`, and a push token, reach the program and git inside only by name: no recorded `docker` argument, daemon log line, HTTP answer, stored message or event holds either, and the fake fails a run with `-e NAME=VALUE` (Task 3: `a_container_turn_hands_its_values_by_name_only`; Task 8: `deliver_hands_the_token_by_name_only`; Task 11: `a_container_agent_s_secrets_are_in_no_argument_log_or_answer`).
2. **A container left running.** A turn given up (its stream dropped), a turn running when the daemon stops, and a one-shot call that times out each leave no container: the guard's `rm -f sa-<id12>` is recorded, `containers/sa-<id12>/` is gone and no process of the container's group is left, and the test fails with the guard removed (Task 4a: `a_dropped_container_turn_removes_its_container`, `a_one_shot_call_that_times_out_is_removed`; Task 11: `stopping_the_daemon_removes_a_running_container`).
3. **The sweep deleting work.** At start the sweep removes leftover containers and the volumes of a closed container agent only: never a volume of an open container agent (a `Dead` one included), never a volume whose `<id12>` is no row (Decision 23: kept and counted), and nothing when the agents cannot be read (Task 4b: `the_sweep_removes_a_closed_agent_s_volumes_and_keeps_every_other`, `the_sweep_removes_nothing_when_the_agents_cannot_be_read`; Task 9: `a_close_while_docker_stops_keeps_the_work`).
4. **Closing away undelivered work.** A container agent with a commit not delivered, or with uncommitted changes, is not closed without `discard_undelivered`; with it, both volumes are removed; an engine that cannot answer (a failed volume listing included: "gone" needs a positive answer) refuses the same way unless told to discard; work on another local branch or in the stash, and a value the status could not read, count as undelivered (Task 9: `closing_refuses_undelivered_work_and_discards_when_told`, `a_close_the_engine_cannot_answer_is_refused_unless_told_to_discard`, `a_close_while_docker_stops_keeps_the_work`).
5. **The wrong place, or `docker` run for nothing.** Under a `container` default: an intent from a local branch or from feedback starts as a worktree; New agent with a `base` and no `isolation` is a worktree; a repository with no remote or an `ssh` remote is refused before any `docker` run; a refusal ahead of the engine's check records no `docker` call (Task 6: `refusals_come_in_the_design_s_order_and_run_nothing_early`; Task 10: `new_agent_under_a_container_default_makes_a_container_agent`, `an_intent_from_a_local_branch_is_a_worktree_under_a_container_default`).
6. **The push token leaving through the agent's clone.** The push runs nothing of the volume's: a `pre-push` hook written there does not run and an `origin` changed there does not move the push, which reaches the host repository's remote (Task 8: `deliver_hands_the_token_by_name_only`; Decision 22).

---

## Tasks

### Task 1: The container's names, labels, scripts and argument lists; one run of `docker` with values by name

**Files:**
- Create: `crates/server/src/engine/container.rs` (constants, `ContainerNames`, `id12_of`, `home_label`, `Labels`, `Limits` and `Limits::of`, `Identity`, the three scripts, every argument list, `Status`, `read_status` and the two readings of a status; unit tests)
- Create: `crates/server/src/engine/call.rs` (`call`, `Called`, `CallFailed`, the time limits)
- Modify: `crates/server/src/engine/mod.rs` (`pub mod call; pub mod container;`)
- Modify: `crates/server/src/child_env.rs` (`set_engine_env_with`, beside plan 1's `set_engine_env_from`; a unit test)
- Test: `crates/server/tests/engine.rs` (plan 1's file: three tests of `call` through the stand-in, and the helper `wait_until_gone`, factored out of plan 1's `a_hung_engine_is_not_running_within_its_time`)

**Interfaces:**
- Consumes: plan 1 Task 6's `child_env::set_engine_env_from(cmd, snapshot)` and `engine::check::OUTPUT_MAX`; plan 1 Task 1's `ContainerSettings`, `MEMORY_MB`, `MIN_CPUS`, `MAX_CPUS`, `DEFAULT_MEMORY_MB`, `DEFAULT_CPUS`; `child_env::GroupKiller` (`of`, `disarm`, `kill`); plan 1 Task 3's `FakeDocker` (`new`, `file`, `dir`, `set`, `calls`) and the fake's `run` and `hang`; `smithagents_core::ids::AgentId` (a `Uuid` inside, displayed hyphenated).
- Produces:
  ```rust
  // crates/server/src/engine/container.rs
  pub const WORK_DIR: &str = "/work";
  pub const HOME_DIR: &str = "/home/agent";
  pub const CONTAINER_USER: &str = "1000:1000";
  pub const PIDS_LIMIT: u32 = 512;
  pub const HOME_LABEL: &str = "smithagents.home";
  pub const AGENT_LABEL: &str = "smithagents.agent";
  pub const TOKEN_VAR: &str = "SMITHAGENTS_GIT_TOKEN";
  pub const USER_VAR: &str = "SMITHAGENTS_GIT_USER";
  pub const NO_PROMPT_VAR: &str = "GIT_TERMINAL_PROMPT"; // its value, "0", is set on the command's environment
  pub const DEFAULT_GIT_USER: &str = "x-access-token";
  pub const DEFAULT_NAME: &str = "SmithAgents agent";
  pub const DEFAULT_EMAIL: &str = "agent@smithagents.invalid";
  pub const CREDENTIAL_HELPER: &str = r#"!f() { test "$1" = get || exit 0; echo "username=$SMITHAGENTS_GIT_USER"; echo "password=$SMITHAGENTS_GIT_TOKEN"; }; f"#;
  pub const SETUP_SCRIPT: &str; // below
  pub const PUSH_SCRIPT: &str;  // below
  pub const STATUS_SCRIPT: &str; // below
  /// `sa-<id12>` and its suffixes.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ContainerNames { pub turn: String, pub work: String, pub home: String, pub setup: String, pub push: String, pub status: String }
  impl ContainerNames { pub fn of(agent: AgentId) -> ContainerNames; }
  /// The 12 hex digits of a name of this scheme (`sa-<12 lowercase hex>` with no suffix, or one of
  /// `-work`, `-home`, `-setup`, `-push`, `-status`); None for any other name.
  pub fn id12_of(name: &str) -> Option<&str>;
  /// The first 16 hex digits of the SHA-256 of `home`'s bytes, canonicalised when that resolves.
  pub fn home_label(home: &Path) -> String;
  /// The two labels of everything one agent's runs make. `Debug` derives: neither holds a path.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Labels { pub home: String, pub agent: AgentId }
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub struct Limits { pub memory_mb: u32, pub cpus: f32 }
  impl Limits {
      /// The stored settings' memory and CPUs, each read through plan 1's bounds (memory in
      /// MEMORY_MB; CPUs finite, MIN_CPUS..=MAX_CPUS, a multiple of 0.5) and replaced by its default
      /// (DEFAULT_MEMORY_MB, DEFAULT_CPUS) when out of them: a stored value is never trusted
      /// (plan 1's `Store::agent_defaults` passes it through unchecked).
      pub fn of(settings: &ContainerSettings) -> Limits;
  }
  /// The clone's committer. `Debug` prints neither text.
  #[derive(Clone, PartialEq, Eq)]
  pub struct Identity { pub name: String, pub email: String }
  impl Identity {
      /// Each value as given when it is not empty, does not start with `-` and holds no control
      /// character; else DEFAULT_NAME / DEFAULT_EMAIL.
      pub fn or_default(name: Option<String>, email: Option<String>) -> Identity;
  }
  pub fn volume_create_args(labels: &Labels, volume: &str) -> Vec<String>;
  /// `volume ls -q --filter label=smithagents.agent=<id>`: the one positive answer of which of an
  /// agent's volumes exist (W1 of the pre-flight: an inspect's non-zero exit is no such answer).
  pub fn volume_ls_agent_args(agent: AgentId) -> Vec<String>;
  pub fn volume_rm_args(volumes: &[&str]) -> Vec<String>;
  pub fn volume_ls_args(home: &str) -> Vec<String>;
  pub fn ps_args(home: &str) -> Vec<String>;
  pub fn rm_args(names: &[&str]) -> Vec<String>;
  pub fn turn_args(labels: &Labels, limits: Limits, image: &str, env_names: &[String], word: &str, program_args: &[String]) -> Vec<String>;
  pub fn one_shot_args(name: &str, labels: &Labels, image: &str, env_names: &[&str], script: &str, params: &[&str]) -> Vec<String>;
  /// SETUP_SCRIPT's parameters: the helper (empty without a credential), the default branch, the
  /// remote, the agent's branch, the identity.
  pub fn setup_params(helper: bool, default: &str, remote: &str, branch: &str, identity: &Identity) -> Vec<String>;
  /// What STATUS_SCRIPT printed; `None` is a `-`, a value the clone's state did not give. `Debug`
  /// derives (commit ids, counts, a flag).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Status { pub tip: Option<String>, pub head: Option<String>, pub ahead: Option<u32>, pub elsewhere: Option<u32>, pub uncommitted: Option<bool> }
  impl Status {
      /// At the close: work that would be lost (Decision 13). Uncommitted changes; `HEAD` not the
      /// branch; commits on another local branch or in the stash (`elsewhere`); with `delivered`,
      /// the branch not at it; without, commits beyond `origin/<default>`. Any unknown counts as
      /// undelivered, but `ahead` is not read once a delivery is the branch's tip.
      pub fn undelivered(&self, delivered: Option<&str>) -> bool;
      /// At Deliver: no branch (`tip` unknown), the branch at `delivered`, or nothing ahead. An
      /// unknown `ahead` is no refusal: the push goes, and the remote decides.
      pub fn nothing_to_deliver(&self, delivered: Option<&str>) -> bool;
  }
  /// Five lines: the branch's commit and `HEAD`'s (40 hex or `-`), two counts (a number or `-`),
  /// `uncommitted`, `clean` or `-`. Anything else is None.
  pub fn read_status(stdout: &str) -> Option<Status>;

  // crates/server/src/engine/call.rs
  pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);
  pub const REMOVE_TIMEOUT: Duration = Duration::from_secs(10);
  pub const STATUS_TIMEOUT: Duration = Duration::from_secs(20);
  pub const PUSH_TIMEOUT: Duration = Duration::from_secs(300);
  pub const CLONE_TIMEOUT: Duration = Duration::from_secs(600);
  pub const LINE_MAX: usize = 200;
  /// One run's answer. `Debug` prints the status and the two texts' lengths only.
  pub struct Called { pub status: Option<i32>, pub stdout: String, pub last_line: Option<String> }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum CallFailed { Start(std::io::ErrorKind), TimedOut }
  /// Runs `file` with `args` in `cwd`, its environment the engine's (from `snapshot`) plus
  /// `values`, standard input closed, in a process group of its own. Keeps at most OUTPUT_MAX
  /// bytes of standard output and the last non-empty line of standard error (read at most 4 KiB
  /// at its end; cut to LINE_MAX characters).
  ///
  /// # Errors
  /// `Start` when it cannot be started; `TimedOut` when `timeout` passed first: its whole
  /// process group is killed. A call dropped before its end (its future given up) kills its
  /// process group too (a guard holding the group's id).
  pub async fn call(file: &Path, cwd: &Path, args: &[String], values: &[(OsString, OsString)], timeout: Duration, snapshot: &[(OsString, OsString)]) -> Result<Called, CallFailed>;

  // crates/server/src/child_env.rs
  /// set_engine_env_from, then each of `values` set on `cmd`: the one way a value reaches docker.
  pub(crate) fn set_engine_env_with(cmd: &mut tokio::process::Command, snapshot: &[(OsString, OsString)], values: &[(OsString, OsString)]);
  ```
  The scripts, exactly (each run as `sh -c <script> sh <params>…`, so every value is a positional parameter, never part of the script):
  ```sh
  # SETUP_SCRIPT: $1 helper (may be empty), $2 default branch, $3 remote, $4 agent branch, $5 name, $6 email
  set -e
  git -c credential.helper="$1" clone --single-branch --branch "$2" -- "$3" .
  git switch -c "$4"
  git config user.name "$5"
  git config user.email "$6"
  # PUSH_SCRIPT: $1 helper, $2 agent branch, $3 the host repository's origin (https)
  set -e
  work=$PWD
  clean=$(mktemp -d)
  trap 'rm -rf "$clean"' EXIT
  cd "$clean"
  git init --bare -q
  git fetch -q --no-tags "$work" "+refs/heads/$2:refs/heads/$2"
  git -c credential.helper= -c credential.helper="$1" push -- "$3" "refs/heads/$2:refs/heads/$2"
  git rev-parse "refs/heads/$2"
  # STATUS_SCRIPT: $1 default branch, $2 agent branch, $3 the delivered commit (may be empty)
  git rev-parse -q --verify "refs/heads/$2^{commit}" || echo -
  git rev-parse -q --verify "HEAD^{commit}" || echo -
  git rev-list --count "refs/remotes/origin/$1..refs/heads/$2" 2>/dev/null || echo -
  git rev-list --count --branches --glob='refs/stas[h]' --not "refs/remotes/origin/$1" "refs/heads/$2" ${3:+"$3"} 2>/dev/null || echo -
  s=$(git status --porcelain 2>/dev/null) || s=-
  if [ "$s" = - ]; then echo -; elif [ -n "$s" ]; then echo uncommitted; else echo clean; fi
  ```
  (An empty `credential.helper` resets git's list of helpers: the clone of a public repository asks none, and `GIT_TERMINAL_PROMPT=0` makes a private one fail at once instead of waiting for a prompt. No script names a folder of the container: each works in its `-w` folder, `$PWD`, so the same text runs in the image and under `fake-docker`, which maps only `-v` and `-w`. The push is made from a fresh bare repository that fetched the branch from the volume, to the address the daemon gives: Decision 22. STATUS_SCRIPT has no `set -e` and never fails on the clone's state: a renamed or deleted branch, an unborn `HEAD`, a missing `origin/<default>` or a delivered commit no longer there each print `-` (pre-flight W2); its fourth line counts the commits of every other local branch and of the stash that are on none of `origin/<default>`, the agent's branch and the delivered commit (S15). The stash is named `--glob='refs/stas[h]'`, not the pre-flight's `--glob=refs/stash`: git appends `/*` to a `--glob` pattern that holds no `?`, `*` or `[`, so `refs/stash` would match `refs/stash/*` and never the stash itself; the bracket matches `refs/stash` alone. Its tip is enough: any stash entry at all makes `refs/stash` exist, and its commit is on no branch. Only a run that cannot start, exits non-zero or times out is no answer.)

- [ ] **Step 1: Write the failing unit tests** in `crates/server/src/engine/container.rs`'s `#[cfg(test)] mod tests`, with `const ID: &str = "1a2b3c4d-5e6f-4a8b-9c0d-112233445566";` and `fn agent() -> AgentId` parsing it:
  ```rust
  #[test]
  fn an_agent_s_names_are_sa_and_twelve_hex() {
      let n = ContainerNames::of(agent());
      assert_eq!((n.turn.as_str(), n.work.as_str(), n.home.as_str()), ("sa-1a2b3c4d5e6f", "sa-1a2b3c4d5e6f-work", "sa-1a2b3c4d5e6f-home"));
      assert_eq!((n.setup.as_str(), n.push.as_str(), n.status.as_str()), ("sa-1a2b3c4d5e6f-setup", "sa-1a2b3c4d5e6f-push", "sa-1a2b3c4d5e6f-status"));
      for name in [&n.turn, &n.work, &n.home, &n.setup, &n.push, &n.status] { assert_eq!(id12_of(name), Some("1a2b3c4d5e6f")); }
      for other in ["sa-1a2b3c4d5e6f-x", "sa-1a2b3c4d5e6", "sa-1A2B3C4D5E6F-work", "other-volume", "sa--work"] { assert_eq!(id12_of(other), None, "{other}"); }
  }

  #[test]
  fn the_home_label_is_sixteen_hex_of_the_canonical_path() {
      let tmp = tempfile::tempdir().unwrap();
      let real = tmp.path().join("home");
      std::fs::create_dir(&real).unwrap();
      std::os::unix::fs::symlink(&real, tmp.path().join("link")).unwrap();
      let canonical = std::fs::canonicalize(&real).unwrap();
      let expected: String = sha2::Sha256::digest(canonical.as_os_str().as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>()[..16].to_owned();
      assert_eq!(home_label(&real), expected);
      assert_eq!(home_label(&tmp.path().join("link")), expected);
      assert_eq!(home_label(&tmp.path().join("missing")).len(), 16);
      assert!(!home_label(&real).contains('/'));
  }

  #[test]
  fn the_turn_s_arguments_are_the_design_s() {
      let labels = Labels { home: "0123456789abcdef".into(), agent: agent() };
      let names = vec!["CLAUDE_CODE_OAUTH_TOKEN".to_owned(), "MISE_NOT_FOUND_AUTO_INSTALL".to_owned()];
      let args = turn_args(&labels, Limits { memory_mb: 4096, cpus: 2.0 }, "smithagents-agent:1", &names, "claude", &["-p".to_owned(), "--verbose".to_owned()]);
      assert_eq!(args, [
          "run", "--rm", "-i", "--init", "--name", "sa-1a2b3c4d5e6f",
          "--user", "1000:1000", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
          "--memory", "4096m", "--cpus", "2", "--pids-limit", "512",
          "--label", "smithagents.home=0123456789abcdef", "--label", &format!("smithagents.agent={ID}"),
          "--pull", "never", "--tmpfs", "/tmp",
          "-v", "sa-1a2b3c4d5e6f-work:/work", "-v", "sa-1a2b3c4d5e6f-home:/home/agent", "-w", "/work",
          "-e", "HOME=/home/agent", "-e", "CLAUDE_CODE_OAUTH_TOKEN", "-e", "MISE_NOT_FOUND_AUTO_INSTALL",
          "smithagents-agent:1", "claude", "-p", "--verbose",
      ]);
      let half = turn_args(&labels, Limits { memory_mb: 512, cpus: 0.5 }, "img", &[], "claude", &[]);
      assert!(half.windows(2).any(|w| w == ["--cpus", "0.5"]) && half.windows(2).any(|w| w == ["--memory", "512m"]));
  }

  #[test]
  fn the_other_argument_lists_are_exact() {
      let labels = Labels { home: "0123456789abcdef".into(), agent: agent() };
      let label_args = ["--label", "smithagents.home=0123456789abcdef", "--label", &format!("smithagents.agent={ID}")];
      assert_eq!(volume_create_args(&labels, "sa-1a2b3c4d5e6f-work"), [&["volume", "create"][..], &label_args, &["sa-1a2b3c4d5e6f-work"]].concat());
      assert_eq!(volume_ls_agent_args(agent()), ["volume", "ls", "-q", "--filter", &format!("label=smithagents.agent={ID}")]);
      assert_eq!(volume_rm_args(&["a", "b"]), ["volume", "rm", "-f", "a", "b"]);
      assert_eq!(volume_ls_args("h"), ["volume", "ls", "-q", "--filter", "label=smithagents.home=h"]);
      assert_eq!(ps_args("h"), ["ps", "-aq", "--filter", "label=smithagents.home=h"]);
      assert_eq!(rm_args(&["a"]), ["rm", "-f", "a"]);
      let one = one_shot_args("sa-1a2b3c4d5e6f-push", &labels, "img", &["GIT_TERMINAL_PROMPT", "SMITHAGENTS_GIT_TOKEN"], PUSH_SCRIPT, &["h", "agent/x", "https://example.invalid/octo/alpha.git"]);
      assert_eq!(one, [&["run", "--rm", "--name", "sa-1a2b3c4d5e6f-push", "--user", "1000:1000", "--cap-drop", "ALL", "--security-opt", "no-new-privileges"][..], &label_args,
          &["-v", "sa-1a2b3c4d5e6f-work:/work", "-w", "/work", "-e", "GIT_TERMINAL_PROMPT", "-e", "SMITHAGENTS_GIT_TOKEN", "img", "sh", "-c", PUSH_SCRIPT, "sh", "h", "agent/x", "https://example.invalid/octo/alpha.git"]].concat());
  }

  #[test]
  fn the_setup_s_parameters_carry_text_as_text() {
      let id = Identity::or_default(Some("$(touch pwned) \"a b\"; x".into()), Some("-x@example.com".into()));
      assert_eq!((id.name.as_str(), id.email.as_str()), ("$(touch pwned) \"a b\"; x", DEFAULT_EMAIL));
      let id2 = Identity::or_default(None, Some("e\u{7}@example.com".into()));
      assert_eq!((id2.name.as_str(), id2.email.as_str()), (DEFAULT_NAME, DEFAULT_EMAIL));
      assert_eq!(setup_params(true, "main", "https://example.invalid/octo/alpha.git", "agent/mercury-1a2b3c4d", &id),
          [CREDENTIAL_HELPER, "main", "https://example.invalid/octo/alpha.git", "agent/mercury-1a2b3c4d", "$(touch pwned) \"a b\"; x", DEFAULT_EMAIL]);
      assert_eq!(setup_params(false, "main", "r", "b", &id)[0], "");
      assert!(!SETUP_SCRIPT.contains("pwned") && !format!("{id:?}").contains("pwned"));
  }

  #[test]
  fn a_status_answer_is_read_and_anything_else_is_not() {
      let head = "0123456789abcdef0123456789abcdef01234567";
      let other = "89abcdef0123456789abcdef0123456789abcdef";
      assert_eq!(read_status(&format!("{head}\n{other}\n2\n0\nclean\n")),
          Some(Status { tip: Some(head.into()), head: Some(other.into()), ahead: Some(2), elsewhere: Some(0), uncommitted: Some(false) }));
      assert_eq!(read_status("-\n-\n-\n-\n-\n"), Some(Status { tip: None, head: None, ahead: None, elsewhere: None, uncommitted: None }));
      assert_eq!(read_status(&format!("{head}\n{head}\n0\n3\nuncommitted\n")).map(|s| (s.elsewhere, s.uncommitted)), Some((Some(3), Some(true))));
      for bad in ["", &format!("x\n{head}\n1\n0\nclean\n"), &format!("{head}\n{head}\nmany\n0\nclean\n"), &format!("{head}\n{head}\n1\n0\nmaybe\n"), &format!("{head}\n{head}\n1\n0\n")] { assert_eq!(read_status(bad), None, "{bad:?}"); }
  }

  #[test]
  fn what_is_undelivered_and_what_has_nothing_to_deliver() {
      let (a, b) = ("0123456789abcdef0123456789abcdef01234567", "89abcdef0123456789abcdef0123456789abcdef");
      let st = |tip: Option<&str>, head: Option<&str>, ahead: Option<u32>, elsewhere: Option<u32>, uncommitted: Option<bool>| Status { tip: tip.map(Into::into), head: head.map(Into::into), ahead, elsewhere, uncommitted };
      let fresh = st(Some(a), Some(a), Some(0), Some(0), Some(false));
      assert!(!fresh.undelivered(None) && fresh.nothing_to_deliver(None));
      assert!(st(Some(a), Some(a), Some(1), Some(0), Some(false)).undelivered(None));            // a commit not delivered
      assert!(!st(Some(a), Some(a), None, Some(0), Some(false)).undelivered(Some(a)));            // delivered; ahead unknown is not read
      assert!(st(Some(a), Some(a), None, Some(0), Some(false)).undelivered(None));                // unknown counts
      assert!(st(Some(a), Some(b), Some(0), Some(0), Some(false)).undelivered(Some(a)));          // HEAD on another branch
      assert!(st(Some(a), Some(a), Some(0), Some(2), Some(false)).undelivered(Some(a)));          // another branch or the stash
      assert!(st(Some(a), Some(a), Some(0), None, Some(false)).undelivered(Some(a)));
      assert!(st(Some(a), Some(a), Some(0), Some(0), None).undelivered(Some(a)));
      assert!(st(None, Some(a), Some(0), Some(0), Some(false)).undelivered(Some(a)));             // the branch is gone
      assert!(st(None, None, None, None, Some(false)).nothing_to_deliver(None));
      assert!(st(Some(a), Some(a), Some(1), Some(0), Some(false)).nothing_to_deliver(Some(a)));
      assert!(!st(Some(a), Some(a), None, Some(0), Some(false)).nothing_to_deliver(None), "an unknown count pushes");
      assert!(!st(Some(b), Some(b), Some(2), Some(0), Some(true)).nothing_to_deliver(Some(a)));
  }

  #[test]
  fn stored_limits_out_of_bounds_take_the_defaults() {
      let of = |memory_mb, cpus| Limits::of(&ContainerSettings { image: None, memory_mb, cpus });
      assert_eq!(of(2048, 1.5), Limits { memory_mb: 2048, cpus: 1.5 });
      assert_eq!(of(100, 2.0).memory_mb, DEFAULT_MEMORY_MB);
      for cpus in [0.0, 0.7, 65.0, f32::NAN, f32::INFINITY] { assert_eq!(of(4096, cpus).cpus, DEFAULT_CPUS, "{cpus}"); }
  }
  ```
  And in `crates/server/src/child_env.rs`'s tests: `the_engine_s_command_gets_its_values_and_nothing_else` — with the module's `snapshot` helper holding `PATH`, `DOCKER_HOST`, `AWS_SECRET_ACCESS_KEY`, `SMITHAGENTS_SECRET_X__Y`, `set_engine_env_with(&mut cmd, &snap, &[("SA_VALUE".into(), "v-1".into())])` gives exactly `PATH`, `DOCKER_HOST` and `SA_VALUE=v-1` (read with the module's `explicit(cmd)` helper).
- [ ] **Step 2: Write the failing tests of `call`** in `crates/server/tests/engine.rs` (each makes `FakeDocker::new(tmp.path())` and `fake.set("images", "img\n")`; `snap()` is `std::env::vars_os().collect::<Vec<_>>()`):
  ```rust
  #[tokio::test]
  async fn a_call_hands_its_values_by_name() {
      let args: Vec<String> = ["run", "--rm", "-e", "SA_CALL_VALUE", "img", "sh", "-c", "printf %s \"$SA_CALL_VALUE\""].map(String::from).to_vec();
      let called = call(fake.file(), tmp.path(), &args, &[("SA_CALL_VALUE".into(), "sa-call-value-7c1e".into())], CALL_TIMEOUT, &snap()).await.unwrap();
      assert_eq!((called.status, called.stdout.as_str()), (Some(0), "sa-call-value-7c1e"));
      let recorded = fake.calls();
      assert!(recorded[0].env.contains(&"SA_CALL_VALUE".to_owned()));
      assert!(recorded.iter().all(|c| c.args.iter().all(|a| !a.contains("sa-call-value-7c1e"))));
  }

  #[tokio::test]
  async fn a_call_keeps_the_last_line_of_its_errors() {
      let args: Vec<String> = ["run", "--rm", "img", "sh", "-c", "echo one >&2; echo two >&2; echo >&2; exit 3"].map(String::from).to_vec();
      let called = call(fake.file(), tmp.path(), &args, &[], CALL_TIMEOUT, &snap()).await.unwrap();
      assert_eq!((called.status, called.last_line.as_deref()), (Some(3), Some("two")));
  }

  #[tokio::test]
  async fn a_hung_call_is_killed_with_its_group() {
      fake.set("hang", "volume");
      let started = std::time::Instant::now();
      let answer = call(fake.file(), tmp.path(), &volume_ls_args("h"), &[], Duration::from_secs(2), &snap()).await;
      assert_eq!(answer.err(), Some(CallFailed::TimedOut));
      assert!(started.elapsed() < Duration::from_secs(8));
      // hang.pid is the fake (the group's leader), hang.child.pid its sleep: both gone.
      for pid_file in ["hang.pid", "hang.child.pid"] { wait_until_gone(&fake.dir().join(pid_file)).await; }
  }
  ```
  (Two seconds, as plan 1's own hang test gives the fake: it records its call before it hangs, and under the full check's load a shorter time can kill it before `hang.pid` is written. `wait_until_gone(pid_file)` is new in this file: plan 1's `a_hung_engine_is_not_running_within_its_time` has its loop inline, and this task factors that loop out unchanged, its kill before it panics included, and has plan 1's test call it. It waits for the file, reads the pid and waits, at most 8 s, for it to be gone or a zombie.)
- [ ] **Step 3: Run them to see them fail** — `cargo test -p smithagents-server --lib engine::container child_env` and `cargo test -p smithagents-server --test engine call`: they do not compile (`container`, `call` and `set_engine_env_with` do not exist).
- [ ] **Step 4: Implement** `container.rs` and `call.rs` with the signatures above. `id12` is `&agent.0.simple().to_string()[..12]`. `home_label` uses `sha2::{Digest, Sha256}` over `std::os::unix::ffi::OsStrExt::as_bytes` of `std::fs::canonicalize(home)` (else `home`). `turn_args` puts the `-e` names in the order given, after `-e HOME=/home/agent`. `call` builds its `Command` (`tokio::process::Command::new(file)`, `args`, `current_dir(cwd)`, `stdin(Stdio::null())`, both outputs piped, `process_group(0)`, `kill_on_drop(true)`), then `set_engine_env_with`; it takes `GroupKiller::of(child.id())`, reads both outputs concurrently within `timeout` (stdout up to `OUTPUT_MAX`, the rest drained and dropped; stderr's last 4 KiB), and on time-out kills the group; once the child is reaped it disarms the killer. `set_engine_env_with` calls `set_engine_env_from` then `cmd.envs(values)` (no new `env_clear(`).
- [ ] **Step 5: Run the tests to see them pass** — the same two commands; then `cargo test -p smithagents-server`.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 7: Commit** — `feat(server): a container's names, labels, scripts and argument lists, and a docker call that hands values by name`.

### Task 2: The container's refusals and the program's binding

**Files:**
- Create: `crates/server/src/service/containers.rs` (`ContainerCode`, `ContainerRefusal`, the sentences; unit tests; later tasks grow this file)
- Modify: `crates/server/src/service/mod.rs` (`mod containers;` and one `pub use containers::{…}` of every public item of the file: `ContainerCode`, `ContainerRefusal`, the nine sentence constants, `NOT_IN_TIME`, `program_unsupported`, `env_collision`, `clone_failed`, `delivery_failed`; the integration tests of Tasks 6 to 9 and plan 3 import them from `smithagents_server::service`, and a re-exported `pub` item of the crate is no dead code)
- Modify: `crates/server/src/service/error.rs` (`ServiceError::Container`, in `logged()` and `status_and_code()`)
- Modify: `crates/server/src/programs.rs` (`ProgramBinding`, `ProgramService::binding`, `ProgramService::engine`)
- Test: `crates/server/tests/programs.rs` (two tests)

**Interfaces:**
- Consumes: `SignInRules` (`crates/core/src/secrets.rs`); `ProgramService`'s `providers`, `plugins.view()` (`commands_usable`, `disabled`) and `rules` as `derive` reads them; plan 1 Task 7's `ProgramService::with_engine` and `ContainerEngine`.
- Produces:
  ```rust
  // crates/server/src/service/containers.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ContainerCode { Unavailable, ImageMissing, FromBranch, ProgramUnsupported, SignInNeedsToken, EnvCollision, WorkMissing, CloneFailed, NeedsRemote, RemoteNotHttps, UndeliveredWork, NeedsContainer, NothingToDeliver, DeliveryCredentialMissing, DeliveryFailed }
  impl ContainerCode {
      pub const ALL: [ContainerCode; 15];
      /// "container_unavailable", … "delivery_failed": the wire codes of the Global Constraints.
      pub fn code(self) -> &'static str;
      /// 502 for CloneFailed and DeliveryFailed, else 409.
      pub fn status(self) -> axum::http::StatusCode;
  }
  /// A refusal and its sentence. `Debug` prints the code only (a sentence may name a variable,
  /// an image or a file).
  #[derive(Clone, PartialEq, Eq)]
  pub struct ContainerRefusal { pub code: ContainerCode, pub sentence: String }
  impl ContainerRefusal { pub fn new(code: ContainerCode, sentence: impl Into<String>) -> ContainerRefusal; }
  pub const FROM_BRANCH: &str; pub const NEEDS_REMOTE: &str; pub const REMOTE_NOT_HTTPS: &str;
  pub const SIGN_IN_NEEDS_TOKEN: &str; pub const WORK_MISSING: &str; pub const UNDELIVERED_WORK: &str;
  pub const NEEDS_CONTAINER: &str; pub const NOTHING_TO_DELIVER: &str; pub const DELIVERY_CREDENTIAL_MISSING: &str;
  pub const NOT_IN_TIME: &str = "it did not finish in time";
  pub fn program_unsupported(program: AgentProgram) -> String;
  pub fn env_collision(name: &str) -> String;
  /// "The clone of the repository failed: LINE." LINE already masked; one trailing `.` of it
  /// dropped (git's lines often end in one), then cut here to LINE_MAX characters.
  pub fn clone_failed(line: &str) -> String;
  /// "The push to origin failed: LINE.", as clone_failed.
  pub fn delivery_failed(line: &str) -> String;

  // crates/server/src/service/error.rs — ServiceError gains:
  #[error("{}", .0.sentence)]
  Container(ContainerRefusal),
  // status_and_code: (r.code.status(), r.code.code()); logged: format!("refused: {}", r.code.code())

  // crates/server/src/programs.rs
  /// What a container needs of a program: no file of this computer. `Debug` derives (no path, no value).
  #[derive(Debug, Clone)]
  pub struct ProgramBinding { pub program: AgentProgram, pub fixed_env: Vec<(String, String)>, pub default_model: Option<String>, pub rules: Arc<SignInRules> }
  impl ProgramService {
      /// Runs and checks nothing.
      ///
      /// # Errors
      /// `Unsupported` when no provider of `program` is loaded; `TurnedOff` when its plugin is
      /// disabled, else `Unsupported` when its commands may not be used (as `runnable` refuses).
      /// Never `Missing` or `TooOld`, and it does not ask whether an adapter exists (Decision 5).
      pub fn binding(&self, program: AgentProgram) -> Result<ProgramBinding, Unusable>;
      /// The container engine `with_engine` attached, if any.
      pub fn engine(&self) -> Option<&ContainerEngine>;
  }
  ```
  The sentences are the Global Constraints' list, exactly; `program_unsupported` is `format!("{} does not run in a container yet. Choose Claude Code, or a worktree.", program.name())`.

- [ ] **Step 1: Write the failing unit tests** in `service/containers.rs`:
  ```rust
  #[test]
  fn each_code_has_its_wire_word_status_and_a_quiet_debug() {
      let words: Vec<&str> = ContainerCode::ALL.iter().map(|c| c.code()).collect();
      assert_eq!(words, ["container_unavailable", "container_image_missing", "container_from_branch", "container_program_unsupported", "container_sign_in_needs_token", "container_env_collision", "container_work_missing", "container_clone_failed", "needs_remote", "remote_not_https", "undelivered_work", "needs_container", "nothing_to_deliver", "delivery_credential_missing", "delivery_failed"]);
      for c in ContainerCode::ALL {
          let bad_gateway = matches!(c, ContainerCode::CloneFailed | ContainerCode::DeliveryFailed);
          assert_eq!(c.status(), if bad_gateway { StatusCode::BAD_GATEWAY } else { StatusCode::CONFLICT });
      }
      let e = ServiceError::Container(ContainerRefusal::new(ContainerCode::EnvCollision, env_collision("SA_SECRET_NAME")));
      assert_eq!(e.status_and_code(), (StatusCode::CONFLICT, "container_env_collision"));
      assert_eq!(e.to_string(), "The variable SA_SECRET_NAME is one the container engine's command needs here, so an agent in a container cannot be given it. Use another name.");
      assert!(!e.logged().contains("SA_SECRET_NAME") && !format!("{e:?}").contains("SA_SECRET_NAME"));
      assert_eq!(program_unsupported(AgentProgram::Agy), "agy does not run in a container yet. Choose Claude Code, or a worktree.");
      assert_eq!(clone_failed(&"x".repeat(300)).len(), "The clone of the repository failed: .".len() + 200);
      assert_eq!(delivery_failed("fatal: Authentication failed"), "The push to origin failed: fatal: Authentication failed.");
      assert_eq!(clone_failed("fatal: Could not read from remote repository."), "The clone of the repository failed: fatal: Could not read from remote repository.");
  }
  ```
  A second test, `the_fixed_sentences_are_the_design_s`, asserts each constant equals its text in the Global Constraints, character for character.
- [ ] **Step 2: Write the failing tests of the binding** in `crates/server/tests/programs.rs`:
  ```rust
  #[tokio::test]
  async fn a_binding_needs_no_file_on_this_computer() {
      let empty = tempfile::tempdir().unwrap();
      let service = ProgramService::new(manager(CommandFinder::new(vec![empty.path().to_owned()])).await);
      assert!(matches!(service.runnable(AgentProgram::ClaudeCode).await, Err(Unusable::Missing { .. })));
      let binding = service.binding(AgentProgram::ClaudeCode).unwrap();
      assert_eq!((binding.program, binding.fixed_env.is_empty()), (AgentProgram::ClaudeCode, true));
      assert!(binding.rules.rule(AgentProgram::ClaudeCode).is_some_and(|r| r.variables.iter().any(|v| v == "CLAUDE_CODE_OAUTH_TOKEN")));
      // agy has a provider and no adapter: its binding is given; the container check refuses it (Task 6).
      assert!(service.binding(AgentProgram::Agy).is_ok());
  }

  #[tokio::test]
  async fn a_binding_is_refused_only_for_a_turned_off_or_unsupported_program() {
      let empty = tempfile::tempdir().unwrap();
      let m = manager(CommandFinder::new(vec![empty.path().to_owned()])).await;
      let service = ProgramService::new(m.clone());
      m.set_enabled("claude-code", false).await.unwrap();
      assert!(matches!(service.binding(AgentProgram::ClaudeCode), Err(Unusable::TurnedOff { .. })));
      let none = ProgramService::new(manager_of(Vec::new(), CommandFinder::new(Vec::new())).await);
      assert!(matches!(none.binding(AgentProgram::ClaudeCode), Err(Unusable::Unsupported { .. })));
      assert!(none.engine().is_none());
  }
  ```
- [ ] **Step 3: Run them to see them fail** — `cargo test -p smithagents-server --lib service::containers` and `cargo test -p smithagents-server --test programs binding`: they do not compile.
- [ ] **Step 4: Implement** the signatures above (the environment of a container is Task 3's, beside its first caller). `binding` is `derive`'s first three refusals (no provider; commands not usable: `TurnedOff` when `view.disabled(id)`, else `Unsupported`) and then the binding from the provider (`fixed_env()`, `default_model()`, `self.rules.clone()`); it never touches the finder or the held answers. `ServiceError::Container` joins `logged()`'s match by its own arm (the exhaustive list stays exhaustive).
- [ ] **Step 5: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 7: Commit** — `feat(server): a container's refusals and a program's binding`.

### Task 3: The `TurnPlace` seam and a container turn's run line

**Files:**
- Modify: `crates/server/src/harness/mod.rs` (`TurnPlace`, `ContainerRun`; `TurnRequest` gains `place`)
- Modify: `crates/server/src/harness/claude.rs` (`ClaudeCodeHarness::for_binding`; `run_turn` runs a `Container` place through the engine; `container_command_from`; unit tests)
- Modify: `crates/server/src/harness/programs.rs` (`Programs::run_turn`: a `Container` place is checked by its binding)
- Modify: `crates/server/src/harness/run.rs` (`turn_events_with`; `turn_events` calls it with no sentence; a unit test)
- Modify: `crates/server/src/engine/container.rs` (`exit_sentence`, `InFlight`)
- Modify: `crates/server/src/child_env.rs` (`ContainerEnv`, `container_env`, its first caller this task's run line; `is_engine_name`, `colliding_name` and `holds_sign_in`, with `#[cfg_attr(not(test), expect(dead_code, reason = "Task 6 calls it"))]` on exactly those of them the non-test build reports dead (Decision 24), removed by Task 6; unit tests)
- Modify: every `TurnRequest { … }` literal, with `place: TurnPlace::Host`: `crates/server/src/harness/{claude,fake,mod}.rs`, `crates/server/src/service/turn.rs` (`drive_turn`), `crates/server/tests/{claude_harness,intents,programs}.rs`
- Modify: `crates/server/tests/bin/fake-claude` (the guard line as its second line; its header says why)
- Modify: `tools/test-support/src/docker.rs` (`FakeDocker::install_claude`, `FakeDocker::docker`)
- Test: `crates/server/tests/programs.rs` (three tests)

**Interfaces:**
- Consumes: Task 1's `turn_args`, `Labels`, `Limits`, `set_engine_env_with`; Task 2's `ProgramBinding`, `ProgramService::binding`; `child_env::agent_process_env(snapshot, given, program, rules, fixed)`; plan 1 Task 6's `ENGINE_ENV_ALLOWLIST` and Task 5's `PLATFORM_ENV_ALLOWLIST`; `SignInRules::rule` and `ProgramSignIn::variables` (`crates/core/src/secrets.rs`); `run::{command, spawn, turn_events}`, `build_args`, `ClaudeLines`, `WORD` (`claude.rs`); `read_model`, `unsupported` (`programs.rs`); `smithagents_test_support::{fake_claude, claude_fixture, shell_script, warm, chmod}`.
- Produces:
  ```rust
  // crates/server/src/harness/mod.rs
  /// Where a turn's program runs. The sandbox plan adds its own variant.
  #[derive(Debug, Clone, Default)]
  pub enum TurnPlace { #[default] Host, Container(ContainerRun) }
  /// A turn in a container. `Debug` prints the agent and the limits only (no path, no image).
  #[derive(Clone)]
  pub struct ContainerRun {
      /// The engine's file: plan 1's `ReadyEngine.file`.
      pub file: PathBuf,
      pub image: String,
      pub labels: Labels,
      pub limits: Limits,
      /// This daemon's containers in flight; the guard (Task 4a) puts the turn's there.
      pub in_flight: InFlight,
  }
  // TurnRequest gains, after `env`:
  pub place: TurnPlace,

  // crates/server/src/engine/container.rs
  /// 125, 126, 127 and 137's sentences (Global Constraints); None for any other status.
  pub fn exit_sentence(code: i32) -> Option<&'static str>;
  /// The containers of this daemon while they run, by name, with the engine file that removes
  /// each. `Debug` prints the count only.
  #[derive(Clone, Default)]
  pub struct InFlight(Arc<Mutex<BTreeMap<String, PathBuf>>>);
  impl InFlight {
      pub fn insert(&self, name: &str, file: &Path);
      pub fn remove(&self, name: &str);
      pub fn names(&self) -> Vec<String>;
      pub fn entries(&self) -> Vec<(String, PathBuf)>;
  }

  // crates/server/src/harness/run.rs
  /// turn_events, whose failure message for exit status N is followed by `. ` and
  /// `explain(N)` when that is Some (Decision 12), before the stderr tail.
  pub(crate) fn turn_events_with(child: Child, prompt: String, parser: impl RunParser, word: &'static str, explain: fn(i32) -> Option<&'static str>) -> BoxStream<'static, HarnessEvent>;

  // crates/server/src/harness/claude.rs
  impl ClaudeCodeHarness {
      /// For a container: its rules and fixed variables; the file is the word `claude`, run by the engine.
      pub fn for_binding(binding: &ProgramBinding) -> ClaudeCodeHarness;
      /// The engine's command for a `Container` turn (`docker` with `turn_args`, in `req.cwd`, its
      /// environment the engine's from `snapshot` plus `container_env`'s values). Private; the unit
      /// test calls it.
      fn container_command_from(&self, req: &TurnRequest, snapshot: impl IntoIterator<Item = (OsString, OsString)>) -> tokio::process::Command;
  }

  // crates/server/src/child_env.rs
  /// What a container's program is given: the names for `-e`, the values for the engine
  /// command's environment. `Debug` prints the names only.
  pub(crate) struct ContainerEnv { names: Vec<String>, values: Vec<(OsString, OsString)> }
  impl ContainerEnv { pub(crate) fn names(&self) -> &[String]; pub(crate) fn values(&self) -> &[(OsString, OsString)]; }
  /// `agent_process_env` on an EMPTY snapshot: the given variables of `program`'s rule and of no
  /// other program's, the binding's fixed variables, the mise pair; never HOME (the run line's).
  pub(crate) fn container_env(given: &AgentEnv, program: AgentProgram, rules: &SignInRules, fixed: &[(String, String)]) -> ContainerEnv;
  /// A name the engine's own command is given: one of ENGINE_ENV_ALLOWLIST or PLATFORM_ENV_ALLOWLIST.
  pub(crate) fn is_engine_name(name: &str) -> bool;
  /// The first of `env`'s names, sorted, that is an engine's name.
  pub(crate) fn colliding_name(env: &ContainerEnv) -> Option<&str>;
  /// Whether `env` holds one of `program`'s sign-in variables (ProgramSignIn::variables; its
  /// folder does not count). A program with no rule needs none: true.
  pub(crate) fn holds_sign_in(env: &ContainerEnv, program: AgentProgram, rules: &SignInRules) -> bool;

  // tools/test-support/src/docker.rs
  impl FakeDocker {
      /// Copies the tree's fake-claude to `<dir>/bin/fake-claude` and warms it, then writes
      /// `<dir>/bin/claude` with `shell_script`: it exports `vars` (each value single-quoted; one
      /// holding `'` panics) and `exec`s the copy, so a `run`'s `claude` (under `env -i`) is the
      /// stand-in driven by those variables. Returns the wrapper's path.
      pub fn install_claude(&self, vars: &[(&str, &OsStr)]) -> PathBuf;
      /// Runs the copy with `args` and the test's environment (to plant leftovers).
      pub fn docker(&self, args: &[&str]) -> std::process::Output;
  }
  ```

- [ ] **Step 1: The guard line.** `crates/server/tests/bin/fake-claude` gains, as its second line, `[ -z "$STAND_IN_WARM_UP" ] || exit 0`, and a header line: `# With STAND_IN_WARM_UP set it exits 0 at once (smithagents_test_support::warm).` Nothing sets that variable for a run: every other use of fake-claude is unchanged.
- [ ] **Step 2: Write the failing unit tests.** In `child_env.rs` (with the module's helpers `given`, `rules`, `three()`):
  ```rust
  #[test]
  fn a_container_gets_its_program_s_variables_and_nothing_of_the_daemon_s() {
      let env = container_env(&given(&[("CLAUDE_CODE_OAUTH_TOKEN", "t-1"), ("GEMINI_API_KEY", "g-1"), ("SA_PLAIN", "p-1")]), AgentProgram::ClaudeCode, &three(), &[("FIXED_ONE".into(), "1".into())]);
      // agent_process_env gives each name once, sorted (a BTreeMap), the mise pair among them.
      assert_eq!(env.names(), ["CLAUDE_CODE_OAUTH_TOKEN", "FIXED_ONE", "MISE_NOT_FOUND_AUTO_INSTALL", "SA_PLAIN"]);
      assert!(env.values().contains(&("CLAUDE_CODE_OAUTH_TOKEN".into(), "t-1".into())));
      assert!(!env.names().iter().any(|n| n == "HOME" || n == "PATH" || n == "GEMINI_API_KEY"));
      assert!(!format!("{env:?}").contains("t-1"));
  }

  #[test]
  fn an_engine_s_name_collides_and_a_sign_in_needs_a_variable() {
      assert!(is_engine_name("DOCKER_HOST") && is_engine_name("TMPDIR") && !is_engine_name("CLAUDE_CODE_OAUTH_TOKEN"));
      let env = container_env(&given(&[("DOCKER_HOST", "x"), ("LANG", "C")]), AgentProgram::ClaudeCode, &three(), &[]);
      assert_eq!(colliding_name(&env), Some("DOCKER_HOST"));
      assert!(!holds_sign_in(&env, AgentProgram::ClaudeCode, &three()));
      let token = container_env(&given(&[("CLAUDE_CODE_OAUTH_TOKEN", "t")]), AgentProgram::ClaudeCode, &three(), &[]);
      assert!(holds_sign_in(&token, AgentProgram::ClaudeCode, &three()) && colliding_name(&token).is_none());
      let folder = container_env(&given(&[("CLAUDE_CONFIG_DIR", "/path/to/folder")]), AgentProgram::ClaudeCode, &three(), &[]);
      assert!(!holds_sign_in(&folder, AgentProgram::ClaudeCode, &three()));
  }
  ```
  (`three()` is the module's rules: Claude Code's `CLAUDE_CODE_OAUTH_TOKEN` and `ANTHROPIC_API_KEY` with the folder `CLAUDE_CONFIG_DIR`, agy's `GEMINI_API_KEY`, Codex's two.) In `claude.rs`'s tests (its helper `turn(resume, model, append)` gains `place: TurnPlace::Host`), with `fn container_run() -> ContainerRun` (file `/path/to/docker`, image `smithagents-agent:1`, labels `{ home: "0123456789abcdef", agent: <a fixed id> }`, limits `4096`/`2.0`, `InFlight::default()`):
  ```rust
  #[test]
  fn a_container_turn_s_command_is_the_engine_s_with_names_only() {
      let harness = ClaudeCodeHarness::for_binding(&ProgramBinding { program: AgentProgram::ClaudeCode, fixed_env: Vec::new(), default_model: None, rules: Arc::new(claude_rules()) });
      let req = TurnRequest { env: given(&[("CLAUDE_CODE_OAUTH_TOKEN", "sa-given-5d2a")]), place: TurnPlace::Container(container_run()), ..turn(None, None, None) };
      let snapshot = [("PATH", "/usr/bin"), ("DOCKER_HOST", "unix:///path/to/docker.sock"), ("DOCKER_PASSWORD", "leak-1"), ("CLAUDE_CODE_OAUTH_TOKEN", "host-token")];
      let cmd = harness.container_command_from(&req, os(&snapshot));
      assert_eq!(cmd.as_std().get_program(), "/path/to/docker");
      let args: Vec<String> = cmd.as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
      let TurnPlace::Container(run) = &req.place else { unreachable!() };
      assert_eq!(args, turn_args(&run.labels, run.limits, &run.image, &["CLAUDE_CODE_OAUTH_TOKEN".into(), "MISE_NOT_FOUND_AUTO_INSTALL".into()], "claude", &build_args(&req)));
      assert!(args.iter().all(|a| !a.contains("sa-given-5d2a") && !a.contains("host-token")));
      assert_eq!(explicit_env(&cmd), [("CLAUDE_CODE_OAUTH_TOKEN", "sa-given-5d2a"), ("DOCKER_HOST", "unix:///path/to/docker.sock"), ("MISE_NOT_FOUND_AUTO_INSTALL", "false"), ("PATH", "/usr/bin")]);
  }
  ```
  (`claude_rules()` builds Claude Code's rule as the module's test `claude_is_given_claude_code_s_sign_in_rule` does; `given` makes an `AgentEnv`; `os` turns the pairs into `OsString`s; `explicit_env` reads the command's explicit variables, sorted, as `claude_is_given_the_agent_s_environment` reads them.) In `run.rs`'s tests: `a_failure_s_sentence_follows_its_exit_status` — `turn_events_with` over `sh -c 'echo gone >&2; exit 137'` and `container::exit_sentence` ends with `Failed { message }` equal to `"sh exited with exit status: 137. The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.; stderr: gone"`, and the same run through `turn_events` ends `"sh exited with exit status: 137; stderr: gone"` as today.
- [ ] **Step 3: Write the failing integration tests** in `crates/server/tests/programs.rs`. A helper `async fn container_turn(fake: &FakeDocker, root: &Path, given: &[(&str, &str)], turned_off: bool) -> Result<Vec<HarnessEvent>, HarnessError>` builds `Programs::new(ProgramService::new(manager(CommandFinder::new(vec![root.join("no-programs")])).await), TaskScope::new())` (no `claude` on this computer), a `TurnRequest` with `program: ClaudeCode`, `prompt: "hello"`, `cwd: root.join("cwd")` (made), the given `AgentEnv`, and `place: TurnPlace::Container(ContainerRun { file: fake.file().into(), image: "smithagents-agent:1".into(), labels, limits: Limits { memory_mb: 4096, cpus: 2.0 }, in_flight: InFlight::default() })` (`labels` with the home label `0123456789abcdef` and a fixed agent id); with `turned_off` it first calls `set_enabled("claude-code", false)` on its manager; it collects the events of the stream `run_turn` gives. The "empty folder" is `root.join("no-programs")`, made empty. Each test (its `tmp`, `fake = FakeDocker::new(tmp.path())`, and the files `args = tmp.path().join("args")` and `values = tmp.path().join("values")`) does `fake.set("images", "smithagents-agent:1\n")` and `fake.install_claude(&[("FAKE_CLAUDE_FIXTURE", claude_fixture().as_os_str()), ("FAKE_CLAUDE_ARGS_FILE", args.as_os_str()), ("FAKE_CLAUDE_ENV_VALUES", OsStr::new("CLAUDE_CODE_OAUTH_TOKEN")), ("FAKE_CLAUDE_ENV_VALUES_FILE", values.as_os_str())])`:
  ```rust
  #[tokio::test]
  async fn a_container_turn_hands_its_values_by_name_only() {
      let events = container_turn(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "sa-oauth-3b9f")], false).await.unwrap();
      assert!(events.iter().any(|e| matches!(e, HarnessEvent::SessionStarted { .. })));
      assert!(!events.iter().any(|e| matches!(e, HarnessEvent::Failed { .. })), "{events:?}");
      // The program got the value by name; no argument the engine got holds it.
      assert_eq!(std::fs::read_to_string(&values).unwrap(), "CLAUDE_CODE_OAUTH_TOKEN=sa-oauth-3b9f\n");
      let run = fake.calls().into_iter().find(|c| c.args.first().map(String::as_str) == Some("run")).unwrap();
      assert!(run.args.iter().all(|a| !a.contains("sa-oauth-3b9f")));
      assert!(run.args.windows(2).any(|w| w == ["-e", "CLAUDE_CODE_OAUTH_TOKEN"]));
      assert!(run.env.contains(&"CLAUDE_CODE_OAUTH_TOKEN".to_owned()));
      assert_eq!(std::fs::read_to_string(&args).unwrap().lines().take(3).collect::<Vec<_>>(), ["-p", "--output-format", "stream-json"]);
  }

  #[tokio::test]
  async fn a_container_turn_s_exit_statuses_have_their_sentences() {
      for (code, sentence) in [("125", "The container engine could not start the container."), ("127", "This version of the image has no claude. Build the image again in Settings, or name another."), ("137", "The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.")] {
          fake.set("exit", code);
          let events = container_turn(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], false).await.unwrap();
          let Some(HarnessEvent::Failed { message }) = events.last() else { panic!("{events:?}") };
          assert!(message.starts_with(&format!("claude exited with exit status: {code}. {sentence}")), "{message}");
      }
  }

  #[tokio::test]
  async fn a_container_turn_of_a_turned_off_program_is_refused_and_runs_nothing() {
      let started = container_turn(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], true).await;
      assert!(matches!(started, Err(HarnessError::ProgramUnavailable { .. })));
      assert!(fake.calls().is_empty());
  }
  ```
- [ ] **Step 4: Run them to see them fail** — `cargo test -p smithagents-server --lib harness child_env` and `cargo test -p smithagents-server --test programs container`: they do not compile.
- [ ] **Step 5: Implement.** `container_env` calls `agent_process_env(&[], given, program, rules, fixed)` and splits the pairs into names (in that order) and values; it is the only new caller of `agent_process_env`. `Programs::run_turn`: when `req.place` is `Container`, take `self.service.binding(req.program)` (refused: `HarnessError::ProgramUnavailable { program, sentence: unusable.for_message() }`), `read_model` with the binding's default model, then `ClaudeCode => ClaudeCodeHarness::for_binding(&binding).run_turn(req)`, any other program `unsupported(…)`; a `Spawn(NotFound)` of a container turn is the engine's file, so `found_nothing` is not called for it. `ClaudeCodeHarness::run_turn`: `Host` as today; `Container(run)`: `container_command_from(&req, std::env::vars_os())` (= `container_env(&req.env, ClaudeCode, &self.rules, &self.fixed_env)`, `turn_args(&run.labels, run.limits, &run.image, env.names(), WORD, &build_args(&req))`, `run::command(&run.file, …, &req.cwd)`, `set_engine_env_with(&mut cmd, &snapshot, env.values())`), `run::spawn(cmd, &req.cwd, WORD)`, then `run::turn_events_with(child, req.prompt, ClaudeLines, WORD, container::exit_sentence)`. `turn_events` becomes `turn_events_with(…, |_| None)`; the one change in its body is where the `exited with` message is made. `install_claude` copies with `fs::copy`, `chmod(…, 0o755)`, `warm`; the wrapper body is `export NAME='value'` lines and `exec '<dir>/bin/fake-claude' "$@"`.
- [ ] **Step 6: Run the tests to see them pass**, then `cargo test -p smithagents-server` and `cargo test -p smithagents-test-support`.
- [ ] **Step 7: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 8: Commit** — `feat(server): a turn's place, and a container turn's run line with the program's values by name`.

### Task 4a: Containers given up: the guard, one-shot runs and the stop path

**Files:**
- Create: `crates/server/src/engine/guard.rs` (`ContainerGuard`, `guarded`)
- Modify: `crates/server/src/engine/mod.rs` (`pub mod guard;`)
- Modify: `crates/server/src/engine/service.rs` (`ContainerEngine` gains its `InFlight` and the methods below)
- Modify: `crates/server/src/harness/claude.rs` (a container turn's stream is `guarded`)
- Modify: `crates/smithagentsd/src/main.rs` (`run()`: the engine is cloned before `with_engine`; `remove_in_flight` after `tasks.shutdown(SHUTDOWN_GRACE)`)
- Test: `crates/server/tests/programs.rs` (three tests), `crates/server/tests/engine.rs` (two tests)

**Interfaces:**
- Consumes: Task 1's `call` (its drop guard kills a given-up call's process group: Task 1 builds it), `CallFailed`, `Called`, `REMOVE_TIMEOUT`, `rm_args`, `wait_until_gone` (`tests/engine.rs`); Task 3's `InFlight`, `ContainerRun`, the container branch of `ClaudeCodeHarness::run_turn`, `FakeDocker::{install_claude, docker}`; plan 1 Task 7's `ContainerEngine::new` and its `Inner`; plan 1 Task 4's fake as amended: a named container's command runs in a process group of its own, which only `rm -f NAME` ends.
- Produces:
  ```rust
  // crates/server/src/engine/guard.rs
  /// Removes one container by name unless disarmed; the name is in the in-flight set from `arm`
  /// to `remove` or `disarm`. Dropped while armed, it spawns `remove` on the current runtime
  /// (with none, the name stays in the set for the stop path). `Debug` prints nothing but the
  /// type's name.
  pub struct ContainerGuard { /* file, name, in_flight */ }
  impl ContainerGuard {
      pub fn arm(in_flight: &InFlight, file: &Path, name: &str) -> ContainerGuard;
      /// `rm -f <name>`, at most REMOVE_TIMEOUT, run in the system's temporary folder; any failure (a
      /// container already gone among them) is ignored; then the name leaves the set.
      pub async fn remove(self);
      /// The name leaves the set; nothing runs.
      pub fn disarm(self);
  }
  /// `events`, passed through. After a `Failed` the container is removed (a spawned task); at the
  /// end with no `Failed`, the guard is disarmed; dropped before its end, the guard's own `Drop`
  /// removes it.
  pub fn guarded(events: BoxStream<'static, HarnessEvent>, guard: ContainerGuard) -> BoxStream<'static, HarnessEvent>;

  // crates/server/src/engine/service.rs
  impl ContainerEngine {
      pub fn in_flight(&self) -> InFlight;
      /// One one-shot container `name`, under a `ContainerGuard`: in the in-flight set while it
      /// runs. When its time runs out, `call` has killed its group and `one_shot` awaits
      /// `guard.remove()` before it answers; when the future is dropped, the guard's `Drop` removes
      /// it; when it ends, the guard is disarmed (`--rm` removed it).
      ///
      /// # Errors
      /// As `call`.
      pub async fn one_shot(&self, file: &Path, cwd: &Path, name: &str, args: &[String], values: &[(OsString, OsString)], timeout: Duration) -> Result<Called, CallFailed>;
      /// `rm -f` of every container in flight (one call for each engine file, REMOVE_TIMEOUT each);
      /// answers how many were named.
      pub async fn remove_in_flight(&self) -> usize;
  }
  ```

- [ ] **Step 1: Write the failing tests of the guard** in `crates/server/tests/programs.rs`, over Task 3's helper split in two (`container_turn_stream(…) -> Result<BoxStream<'static, HarnessEvent>, HarnessError>` and the collecting `container_turn`), its `ContainerRun.in_flight` given by the test; `name = "sa-<the fixed id's 12 hex>"`. Every test here that waits for a running container installs the stand-in with `FAKE_CLAUDE_SLEEP=30` (else it ends, and `--rm` removes its folder, before the wait):
  ```rust
  #[tokio::test]
  async fn a_dropped_container_turn_removes_its_container() {
      // install_claude with FAKE_CLAUDE_SLEEP=30
      let in_flight = InFlight::default();
      let stream = container_turn_stream(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], &in_flight).await.unwrap();
      let group = read_pid(&fake.dir().join(format!("containers/{name}/pid"))).await; // the container's group leader
      assert_eq!(in_flight.names(), [name.clone()]);
      drop(stream); // the runner kills the `docker` command's group; the container's own group lives on, as with the real engine
      wait_until(|| fake.calls().iter().any(|c| c.args == ["rm", "-f", name.as_str()]), Duration::from_secs(15)).await;
      wait_until(|| !fake.dir().join(format!("containers/{name}")).exists(), Duration::from_secs(15)).await;
      wait_until_group_gone(group).await; // the program and every child it started
      wait_until(|| in_flight.names().is_empty(), Duration::from_secs(5)).await;
  }

  #[tokio::test]
  async fn a_container_turn_that_ends_well_is_left_alone_and_one_that_fails_is_removed() {
      let in_flight = InFlight::default();
      let events = collect(container_turn_stream(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], &in_flight).await.unwrap()).await;
      assert!(!events.iter().any(|e| matches!(e, HarnessEvent::Failed { .. })));
      assert!(!fake.calls().iter().any(|c| c.args.first().map(String::as_str) == Some("rm")));
      fake.set("exit", "137");
      collect(container_turn_stream(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], &in_flight).await.unwrap()).await;
      wait_until(|| fake.calls().iter().any(|c| c.args == ["rm", "-f", name.as_str()]), Duration::from_secs(15)).await;
      wait_until(|| in_flight.names().is_empty(), Duration::from_secs(5)).await;
  }

  #[tokio::test]
  async fn the_stop_path_removes_every_container_in_flight() {
      // install_claude with FAKE_CLAUDE_SLEEP=30
      let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), Store::open_in_memory().await.unwrap());
      let stream = container_turn_stream(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], &engine.in_flight()).await.unwrap();
      let group = read_pid(&fake.dir().join(format!("containers/{name}/pid"))).await;
      assert_eq!(engine.remove_in_flight().await, 1);
      assert!(!fake.dir().join(format!("containers/{name}")).exists());
      wait_until_group_gone(group).await;
      drop(stream);
  }
  ```
  (`read_pid` waits for the file and parses it; `wait_until` polls a condition within its bound; `collect` gathers a stream; `wait_until_group_gone(pgid)` polls `rustix::process::test_kill_process_group` (a signal 0 to the group: nothing is sent, and no `kill` process is started; `rustix` with `process` is already the server's dependency) until it fails, within 15 s, so no process of the group is left, zombies reaped by their parents. Each is a helper of the file and panics with what it waited for.)
- [ ] **Step 2: Write the failing tests of one-shot runs** in `crates/server/tests/engine.rs` (`fake.set("images", "smithagents-agent:1\n")`; `let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;`, plan 1 Task 7's helper of this file; `labels` for `sa-0123456789ab`):
  ```rust
  #[tokio::test]
  async fn a_one_shot_call_that_times_out_is_removed() {
      fake.set("hang", "run");
      let args = one_shot_args("sa-0123456789ab-push", &labels, "smithagents-agent:1", &[], PUSH_SCRIPT, &["", "agent/x", "https://example.invalid/octo/alpha.git"]);
      let answer = engine.one_shot(fake.file(), tmp.path(), "sa-0123456789ab-push", &args, &[], Duration::from_secs(2)).await;
      assert_eq!(answer.err(), Some(CallFailed::TimedOut));
      // one_shot awaited its removal before it answered: no wait here.
      assert!(fake.calls().iter().any(|c| c.args == ["rm", "-f", "sa-0123456789ab-push"]));
      assert!(engine.in_flight().names().is_empty());
      for pid_file in ["hang.pid", "hang.child.pid"] { wait_until_gone(&fake.dir().join(pid_file)).await; }
  }

  #[tokio::test]
  async fn a_dropped_one_shot_call_kills_its_group_and_removes_its_container() {
      fake.set("hang", "run");
      let args = one_shot_args("sa-0123456789ab-setup", &labels, "smithagents-agent:1", &[], SETUP_SCRIPT, &["", "main", "r", "b", "n", "e"]);
      let running = tokio::spawn({ let (e, f, t) = (engine.clone(), fake.file().to_owned(), tmp.path().to_owned());
          async move { e.one_shot(&f, &t, "sa-0123456789ab-setup", &args, &[], Duration::from_secs(600)).await } });
      wait_for_file(&fake.dir().join("hang.pid")).await;
      running.abort();
      for pid_file in ["hang.pid", "hang.child.pid"] { wait_until_gone(&fake.dir().join(pid_file)).await; }
      wait_until(|| fake.calls().iter().any(|c| c.args == ["rm", "-f", "sa-0123456789ab-setup"]), Duration::from_secs(15)).await;
      wait_until(|| engine.in_flight().names().is_empty(), Duration::from_secs(5)).await;
  }
  ```
  (`wait_for_file` and `wait_until` are helpers this task adds to `tests/engine.rs` beside Task 1's `wait_until_gone`, each panicking with what it waited for; `labels` is `Labels { home: "0123456789abcdef".into(), agent }` for an agent id whose first 12 hex digits are `0123456789ab`.)
- [ ] **Step 3: Run them to see them fail** — `cargo test -p smithagents-server --test programs container` and `--test engine one_shot`: they do not compile.
- [ ] **Step 4: Implement.** `ClaudeCodeHarness::run_turn`'s container branch arms `ContainerGuard::arm(&run.in_flight, &run.file, &ContainerNames::of(run.labels.agent).turn)` after the spawn and returns `guarded(turn_events_with(…), guard)` (a failed spawn arms nothing). `guarded` is a small `Stream` type holding the inner stream and `Option<ContainerGuard>`; `ContainerGuard`'s own `Drop` spawns `remove` through `tokio::runtime::Handle::try_current()` while it is still armed, so a dropped stream and a dropped `one_shot` remove alike. A container given up mid-creation leaves its volumes, labelled, for a person to remove (Decision 9: the sweep keeps a volume of no row). `main.rs`: `let program_service = ProgramService::new(plugins.clone()).with_engine(engine.clone());` (where E1 plan 4's `with_holds(…).await?` is on the branch, chained before `.with_engine(…)`), and after `tasks.shutdown(SHUTDOWN_GRACE)`: `let removed = engine.remove_in_flight().await; if removed > 0 { tracing::info!(count = removed, "removed containers left running at stop"); }`, before `store.close()`.
- [ ] **Step 5: Run the tests to see them pass**, then `cargo test -p smithagents-server` and `cargo test -p smithagentsd`.
- [ ] **Step 6: Break it on purpose, the safe way.** With `ContainerGuard`'s `Drop` made to do nothing (a local edit, not committed), `a_dropped_container_turn_removes_its_container` and `a_dropped_one_shot_call_kills_its_group_and_removes_its_container` fail on the `rm -f` call, and the dropped turn's container and its group are left running (only `rm -f` ends a named container's group). Undo the edit.
- [ ] **Step 7: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 8: Commit** — `feat(server): a container is removed when its turn or its one-shot run is given up, and at the daemon's stop`.

### Task 4b: The start's sweep and the gate every container path waits behind

**Files:**
- Modify: `crates/server/src/engine/service.rs` (the sweep gate, `sweep`, `Swept`, `SweepFailed`, `sweep_at_start`, `sweep_after_read`)
- Modify: `crates/server/src/store/agents.rs` (`ContainerAgentIds`, `container_agent_ids`; a unit test)
- Modify: `crates/smithagentsd/src/main.rs` (`run()`: the gate and the sweep's task right after `with_engine`, before the router serves)
- Test: `crates/server/tests/engine.rs` (four tests)

**Interfaces:**
- Consumes: Task 1's `call`, `CALL_TIMEOUT`, `ps_args`, `rm_args`, `volume_ls_args`, `volume_rm_args`, `id12_of`, `home_label`; Task 4a's `ContainerEngine` fields; plan 1 Task 7's `ContainerEngine::{settle, status}` and its `Inner`, its `EngineLookup::file` (plan 1 Task 6); plan 1 Task 2's `isolation` column; `StoreError`.
- Produces:
  ```rust
  // crates/server/src/store/agents.rs
  /// The container agents' ids (`isolation = 'container'`): open (`closed_at IS NULL`, any state,
  /// `Dead` included) and closed.
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct ContainerAgentIds { pub open: Vec<AgentId>, pub closed: Vec<AgentId> }
  /// One query on the reader.
  ///
  /// # Errors
  /// The store's.
  pub async fn container_agent_ids(&self) -> Result<ContainerAgentIds, StoreError>;

  // crates/server/src/engine/service.rs
  impl ContainerEngine {
      /// Every container path waits in `after_sweep` until the gate is dropped.
      pub fn begin_sweep(&self) -> SweepGate;
      pub async fn after_sweep(&self);
      /// Removes every container labelled `smithagents.home=<home_label(home)>` (they keep
      /// nothing), and the volumes so labelled whose `id12_of` is a closed agent's and no open
      /// agent's (decision 151). A volume of the scheme whose `<id12>` is no row's is kept and
      /// counted in `kept`, never removed by the daemon; a name not of the scheme is left alone and
      /// not counted. No check runs and no status is kept (plan 1's ruling (c)): the file is the
      /// lookup's, and the engine's status stays as it was (`unknown` at a start).
      ///
      /// # Errors
      /// `Unavailable` when the lookup gives no file (none found, the guard, a flag's file not
      /// usable); `Call` when a listing cannot run, fails or times out (nothing is removed then).
      pub async fn sweep(&self, home: &Path, agents: &ContainerAgentIds) -> Result<Swept, SweepFailed>;
  }
  #[must_use]
  pub struct SweepGate(/* a tokio::sync::watch::Sender<bool> clone; Drop sets it false */);
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct Swept { pub containers: usize, pub volumes: usize, pub kept: usize }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SweepFailed { Unavailable, Call }
  /// The daemon's start, holding `gate` until done: nothing when `engine.settle()` says the engine
  /// is not wanted; else `sweep_after_read(&engine, &home, store.container_agent_ids().await)`.
  pub async fn sweep_at_start(engine: ContainerEngine, store: Store, home: PathBuf, gate: SweepGate) -> Option<Swept>;
  /// The sweep once the agents were read. `Err`: logs `the container sweep could not read the
  /// agents`, runs nothing, None. `Ok`: `sweep`, logged `container sweep finished` (containers,
  /// volumes, kept); a `SweepFailed` is logged `the container sweep did not run` and is None.
  pub async fn sweep_after_read(engine: &ContainerEngine, home: &Path, agents: Result<ContainerAgentIds, StoreError>) -> Option<Swept>;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/engine.rs` (`fake.set("images", "smithagents-agent:1\n")`; `let (store, engine) = engine_over(&fake, Isolation::Container, None).await;` unless the test says otherwise; a home folder `tmp.path().join("home")`, `h = home_label(&home)`; `plant(fake, name, home_label) -> std::process::Child` starts the copy, not waited for, with `run --name <name> --label smithagents.home=<label> smithagents-agent:1 sleep 600` and waits for `containers/<name>/pid`; `volume(fake, name, label)` runs `fake.docker(&["volume", "create", "--label", &format!("smithagents.home={label}"), name])`; `ids(open, closed)` builds a `ContainerAgentIds`):
  ```rust
  #[tokio::test]
  async fn the_sweep_removes_a_closed_agent_s_volumes_and_keeps_every_other() {
      let (a, b, c) = (AgentId::new(), AgentId::new(), AgentId::new()); // a open (its row may be Dead), b closed, c no row at all
      let (na, nb, nc) = (ContainerNames::of(a), ContainerNames::of(b), ContainerNames::of(c));
      for v in [&na.work, &na.home, &nb.work, &nb.home, &nc.work, &nc.home, &"other-volume".to_owned()] { volume(&fake, v, &h); }
      volume(&fake, "sa-ffffffffffff-work", "another-home");
      let mut leftovers = [plant(&fake, &na.turn, &h), plant(&fake, &nb.push, &h)];
      let mut elsewhere = plant(&fake, "sa-eeeeeeeeeeee", "another-home");
      let swept = engine.sweep(&home, &ids(&[a], &[b])).await.unwrap();
      assert_eq!(swept, Swept { containers: 2, volumes: 2, kept: 2 });
      let left: BTreeSet<String> = text(&fake.docker(&["volume", "ls", "-q"]).stdout).lines().map(String::from).collect();
      let kept: BTreeSet<String> = [na.home.clone(), na.work.clone(), nc.home.clone(), nc.work.clone(), "other-volume".into(), "sa-ffffffffffff-work".into()].into();
      assert_eq!(left, kept, "a volume of no row is a person's work the daemon cannot place: kept (decision 151)");
      assert!(!fake.dir().join(format!("containers/{}", na.turn)).exists() && !fake.dir().join(format!("containers/{}", nb.push)).exists());
      assert!(fake.dir().join("containers/sa-eeeeeeeeeeee").exists(), "another home's container is not this daemon's");
      for child in &mut leftovers { child.wait().unwrap(); }
      fake.docker(&["rm", "-f", "sa-eeeeeeeeeeee"]); // ends its group: no sleep is left
      elsewhere.wait().unwrap();
  }

  #[tokio::test]
  async fn the_sweep_removes_nothing_when_the_agents_cannot_be_read() {
      let open = ContainerNames::of(AgentId::new());
      volume(&fake, &open.work, &h);
      let mut leftover = plant(&fake, &open.turn, &h);
      let before = fake.calls().len();
      assert_eq!(sweep_after_read(&engine, &home, Err(StoreError::Conflict("unreadable".into()))).await, None);
      assert_eq!(fake.calls().len(), before, "nothing ran: no ps, no rm, no volume rm");
      assert!(fake.dir().join(format!("volumes/{}", open.work)).is_dir());
      fake.docker(&["rm", "-f", &open.turn]);
      leftover.wait().unwrap();
  }

  #[tokio::test]
  async fn container_paths_wait_for_the_sweep() {
      engine.after_sweep().await; // no sweep begun: at once
      let gate = engine.begin_sweep();
      assert!(tokio::time::timeout(Duration::from_millis(200), engine.after_sweep()).await.is_err(), "it waits while the gate is held");
      drop(gate);
      assert!(tokio::time::timeout(Duration::from_secs(2), engine.after_sweep()).await.is_ok());
  }

  #[tokio::test]
  async fn the_start_s_sweep_runs_only_when_the_engine_is_wanted() {
      // Nothing wants the engine: nothing runs.
      let (store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
      assert_eq!(sweep_at_start(engine.clone(), store, home.clone(), engine.begin_sweep()).await, None);
      assert!(fake.calls().is_empty());
      // A container default: it sweeps, and checks nothing.
      let (store, engine) = engine_over(&fake, Isolation::Container, None).await;
      assert_eq!(sweep_at_start(engine.clone(), store, home.clone(), engine.begin_sweep()).await, Some(Swept { containers: 0, volumes: 0, kept: 0 }));
      assert!(fake.calls().iter().all(|c| c.args[0] == "ps" || c.args[0] == "volume"), "no check at start: {:?}", fake.calls());
      assert_eq!(engine.status().state, EngineState::Unknown, "the sweep keeps no status");
  }
  ```
  And in `store/agents.rs`'s tests: `container_agent_ids_are_read_open_and_closed` (an open container agent, a closed container agent, an open worktree agent and an open `Dead` container agent: `open` holds the first and the last, in any order, `closed` the second).
- [ ] **Step 2: Run them to see them fail** — `cargo test -p smithagents-server --test engine sweep` and `--lib store::agents`: they do not compile.
- [ ] **Step 3: Implement.** `sweep` runs `ps_args` then `rm_args` (when any) and `volume_ls_args` then `volume_rm_args` (when any), each a `call` with `CALL_TIMEOUT` in `home`; it takes the file from the engine's `EngineLookup::file()` (`Found { path, .. }`; anything else is `Unavailable`), never from a check (plan 1's ruling (c)). A volume is removed only when `id12_of(name)` matches a `closed` id's first 12 hex digits and no `open` id's. `sweep_at_start` is `settle()`, then the read, then `sweep_after_read`; it drops `gate` when it returns. `main.rs`: right after `with_engine` (so after `mark_stale_running_agents_dead`: a crash's agents are open `Dead` rows by then), `let gate = engine.begin_sweep(); tasks.spawn(sweep_at_start(engine.clone(), store.clone(), paths.home.clone(), gate));`, before the router serves. Nothing else at start runs `docker`: `sweep_at_start` returns at once when `settle()` is false.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server` and `cargo test -p smithagentsd`.
- [ ] **Step 5: Break it on purpose, the safe way.** With `sweep_after_read` reading an `Err` as two empty lists (a local edit, not committed), `the_sweep_removes_nothing_when_the_agents_cannot_be_read` fails on the calls that ran. Undo the edit.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 7: Commit** — `feat(server): the start's sweep removes leftover containers and a closed agent's volumes, and every container path waits for it`.

### Task 5: `[container_git]` in `secrets.toml`: the push credential

**Files:**
- Modify: `crates/server/src/secrets/file.rs` (`CONTAINER_GIT`, its two keys, two `Reason`s; `document` reads the table; `SecretsFile` keeps `git_user`; unit tests)
- Modify: `crates/server/src/secrets/mod.rs` (`Consumer::ContainerGit`; the token resolved as a variable is, `unused` and the other `AGENT_ENV` filters learn the second table; the overview's `container_git`; `check(CheckScope::All)` resolves it; `impl AgentEnvSource for SecretsService` gains `container_git`)
- Modify: `crates/server/src/secrets/agent_env.rs` (`GitCredential`; `AgentEnvSource::container_git` with a default answer; `PUSH_CREDENTIAL_COULD_NOT` and its sentence, beside `COULD_NOT`)
- Modify: `crates/core/src/secrets.rs` (`SecretsOverview.container_git`; its test's literal)
- Modify: the three other `SecretsOverview { … }` literals of the branch, each gaining `container_git: None`: `crates/server/src/secrets/mod.rs` (`overview`) and the two of `crates/app/tests/common/secrets.rs` (with `crates/core/src/secrets.rs`'s, four in all; the compiler names any other)
- Modify: `crates/server/src/service/error.rs` (`ServiceError::PushCredentialUnresolved`: 409 `agent_env_unresolved`, logged as its class only)
- Modify: `crates/core/src/lib.rs` (the history line gains `; container_git in the secrets overview`)
- Modify (generated): the three wire files
- Test: `crates/server/tests/secrets_api.rs` (two tests)

**Interfaces:**
- Consumes: `AGENT_ENV`, `Entries`, `FileRead`, `document`, `pointer`, `Reason`, `shown`, `write_entry` (`file.rs`); `Inner::{resolve_variable, settle, finish, variables}`, `Variable`, `Source::File`, `variable_status`, `agent_env_entries`, `has_room` (`mod.rs`); `AgentVariable`, `SecretsOverview` (core).
- Produces:
  ```rust
  // crates/server/src/secrets/file.rs
  /// The second table that is no plugin's (a plugin id has no `_`): the push credential.
  pub(crate) const CONTAINER_GIT: &str = "container_git";
  pub(crate) const GIT_TOKEN_KEY: &str = "token";
  pub(crate) const GIT_USER_KEY: &str = "user";
  // Reason gains ContainerGitKey(String) and ContainerGitUser; texts and log classes:
  //   "container_git.KEY: the table holds only token and user" / "a key of container_git is not known"
  //   "container_git.user must be 1 to 128 characters, none of them a control character" / "the container git user is not valid"
  impl SecretsFile {
      /// `[container_git].user` as last read: None when absent, or when the file is missing or unusable.
      pub(crate) fn git_user(&self) -> Option<&str>;
  }

  // crates/server/src/secrets/agent_env.rs
  /// The push credential: a user (no secret) and the token. `Debug` prints neither.
  #[derive(Clone)]
  pub struct GitCredential { pub user: String, pub token: Secret }
  // AgentEnvSource gains:
  /// `[container_git]`'s token resolved now, with its user (DEFAULT_GIT_USER when absent):
  /// None when the file has no `[container_git].token`; Err with the sentence when it does not
  /// resolve. The default answers Ok(None).
  async fn container_git(&self) -> Result<Option<GitCredential>, String> { Ok(None) }
  // Beside COULD_NOT:
  /// How the push credential's sentence begins, and alone what the log says of a refusal for it
  /// (never `COULD_NOT`'s words: they send the owner to `[agent_env]`).
  pub(crate) const PUSH_CREDENTIAL_COULD_NOT: &str = "the push credential could not be put together";
  /// "the push credential could not be put together: container_git.token (SENTENCE). See Settings, Secrets."
  pub(crate) fn push_credential_unresolved(sentence: &str) -> String;

  // crates/server/src/service/error.rs — ServiceError gains:
  /// `[container_git]`'s token does not resolve: nothing is made, nothing pushed. Its sentence
  /// is the resolver's (it can name a command), so it is never logged: its class is
  /// PUSH_CREDENTIAL_COULD_NOT. The code is `agent_env_unresolved`, as a variable's.
  #[error("{0}")]
  PushCredentialUnresolved(String),

  // crates/core/src/secrets.rs — SecretsOverview gains, after agent_env:
  /// `[container_git]`'s token, as `[agent_env]`'s variables are shown (its name `token`); absent
  /// when the file has none, so every overview of a file without the table reads as today.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub container_git: Option<AgentVariable>,
  ```

- [ ] **Step 1: Write the failing unit tests** in `file.rs`'s tests:
  ```rust
  #[test]
  fn the_container_git_table_is_read_with_its_rules() {
      let entries = parse("[container_git]\ntoken = { env = \"SA_PUSH_TOKEN\" }\nuser = \"octo-bot\"\n").unwrap();
      assert_eq!(entries.get(&(CONTAINER_GIT.to_owned(), "token".to_owned())), Some(&Pointer::Env("SA_PUSH_TOKEN".into())));
      assert_eq!(entries.len(), 1, "user is no pointer: it is not an entry");
      assert_eq!(git_user_of("[container_git]\ntoken = { env = \"T\" }\nuser = \"octo-bot\"\n"), Some("octo-bot".into()));
      assert_eq!(git_user_of("[container_git]\ntoken = { env = \"T\" }\n"), None);
      for (text, reason) in [
          ("[container_git]\nother = { env = \"T\" }\n", "container_git.other: the table holds only token and user"),
          ("[container_git]\nuser = \"\"\n", "container_git.user must be 1 to 128 characters, none of them a control character"),
          ("[container_git]\nuser = { env = \"U\" }\n", "container_git.user must be 1 to 128 characters, none of them a control character"),
          ("[container_git]\ntoken = \"pasted-value-9f\"\n", "container_git.token must be { env = ... }, { command = [...] } or { provider = ..., reference = ... }"),
      ] {
          let why = parse(text).unwrap_err();
          assert_eq!(why.text(), reason);
          assert!(!format!("{why:?}").contains("pasted-value-9f") && !why.class().contains("pasted-value-9f"));
      }
  }

  #[test]
  fn an_edit_of_another_table_keeps_container_git_as_written() {
      let tmp = tempfile::tempdir().unwrap();
      let path = private_file(tmp.path(), "# push\n[container_git]\ntoken = { env = \"SA_PUSH_TOKEN\" }\nuser = \"octo-bot\"\n");
      assert!(write_entry(&path, Edit::Set { table: AGENT_ENV, key: "SA_ONE", pointer: &Pointer::Env("SA_ONE_SOURCE".into()) }).unwrap());
      let text = std::fs::read_to_string(&path).unwrap();
      assert!(text.contains("# push\n[container_git]\ntoken = { env = \"SA_PUSH_TOKEN\" }\nuser = \"octo-bot\"\n"), "{text}");
      assert!(parse(&text).is_ok());
  }
  ```
  (`private_file(dir, text)` writes `dir/secrets.toml` with mode 0600 and returns its path; `git_user_of(text)` writes one, then `SecretsFile::new(path)`, `refresh()`, `git_user().map(str::to_owned)`.)
- [ ] **Step 2: Write the failing tests of the service** in `crates/server/tests/secrets_api.rs` (its fixture writes `secrets.toml`; the daemon's variable is given to the service through the snapshot the fixture already passes, as its `[agent_env]` tests give one):
  ```rust
  #[tokio::test]
  async fn the_push_credential_is_resolved_listed_and_never_unused() {
      script(&fx.bin.join("push-token"), "echo sa-push-61c0");
      fx.write("[container_git]\ntoken = { command = [\"push-token\"] }\nuser = \"octo-bot\"\n", 0o600);
      let (status, body) = fx.call(Method::GET, "/v1/secrets", None).await;
      assert_eq!(status, StatusCode::OK);
      assert_eq!(body["container_git"]["name"], "token");
      assert_eq!(body["container_git"]["state"], "unchecked");
      assert_eq!(body["unused"], json!([]));
      let (_, checked) = fx.call(Method::POST, "/v1/secrets/check", Some(json!({}))).await;
      assert_eq!(checked["container_git"]["state"], "ok");
      assert!(!checked.to_string().contains("sa-push-61c0"));
      let credential = fx.state.secrets.container_git().await.unwrap().unwrap();
      assert_eq!((credential.user.as_str(), credential.token.expose()), ("octo-bot", "sa-push-61c0"));
      assert!(!format!("{credential:?}").contains("sa-push-61c0") && !format!("{credential:?}").contains("octo-bot"));
  }

  #[tokio::test]
  async fn no_table_is_no_credential_and_one_that_does_not_resolve_says_why() {
      assert!(fx.state.secrets.container_git().await.unwrap().is_none());
      assert_eq!(fx.call(Method::GET, "/v1/secrets", None).await.1["container_git"], Value::Null);
      script(&fx.bin.join("no-token"), "exit 0");
      fx.write("[container_git]\ntoken = { command = [\"no-token\"] }\n", 0o600);
      let why = fx.state.secrets.container_git().await.unwrap_err();
      assert!(why.starts_with("the push credential could not be put together: container_git.token ("), "{why}");
      assert!(why.ends_with("). See Settings, Secrets."), "{why}");
      script(&fx.bin.join("push-token-2"), "echo sa-push-2");
      fx.write("[container_git]\ntoken = { command = [\"push-token-2\"] }\n", 0o600);
      assert_eq!(fx.state.secrets.container_git().await.unwrap().unwrap().user, "x-access-token");
  }
  ```
  (`fx.write(text, mode)` is the file's helper: it replaces `secrets.toml` as an editor does. A command pointer's program is found in `fx.bin`, where the file's `script` helper writes it; no test here sets a variable of its own process. `expose` is the plugin host's `Secret::expose`. A command's answer is remembered (a failure for 30 seconds), so the last part points at a second script rather than rewriting the first.)
- [ ] **Step 3: Run them to see them fail** — `cargo test -p smithagents-server --lib secrets::file` and `cargo test -p smithagents-server --test secrets_api container_git push_credential`: they do not compile.
- [ ] **Step 4: Implement.** In `document`: `table == CONTAINER_GIT` is known before any plugin id (as `AGENT_ENV` is); its `token` key goes through `pointer` into `Entries`; its `user` key must be a string of 1 to 128 characters with no control character and is not put in `Entries`; any other key is `ContainerGitKey`. `read` keeps the `user` on `SecretsFile.git_user` with the entries (the same parse; `FileRead::Read(Entries)` is unchanged). In `mod.rs`: every filter that keeps `[agent_env]` out of the plugins' entries keeps `[container_git]` out too (`unused`, `agent_env_entries` stays `[agent_env]` only); `Consumer::ContainerGit` (logged as "the push credential", never a key); a private `Inner::resolve_container_git` follows `resolve_variable` with `Variable { name: "token", source: Source::File(pointer), ticket }` and `Consumer::ContainerGit`; the overview reads its last status as it reads a variable's; `check(CheckScope::All)` resolves it beside the variables. `SecretsService::container_git` is the trait's method: the token's answer and `git_user()` or `DEFAULT_GIT_USER` (Task 1's constant); a token that does not resolve is `Err(push_credential_unresolved(sentence))`. `ServiceError::PushCredentialUnresolved` answers `(409, "agent_env_unresolved")` and is logged as `PUSH_CREDENTIAL_COULD_NOT` alone, a new arm of `logged()`'s match (Task 6's `git_env_for` makes it; a `pub` enum's variant is no dead code). On an intent's start it becomes `IntentError::Service` through the existing `From<ServiceError>` (no `IntentError` variant is added, so `intent_error_cases()` and `program_refusal_cases()` are untouched), whose `logged()` is the inner error's: the class only; the start error keeps the sentence for the person, as `AgentEnvUnresolved`'s does. Polish never reaches it (`polish.rs` matches `AgentEnvUnresolved` alone, and a polish makes no container). Add the history clause; `cargo run -p contractgen -- generate`, then `-- check` exits 0 (`SecretsOverview` is in `collect_schemas` already: its length does not change).
- [ ] **Step 5: Run the tests to see them pass**, then `cargo test -p smithagents-server` and `cargo test -p smithagents-core`.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 7: Commit** — `feat(server): [container_git] in secrets.toml, the push credential, resolved and listed`.

### Task 6: Making a container agent: the checks in order, the volumes, the clone, the folder, the row

Nothing reaches this path from a route or an intent yet (Task 10 does that): it is reached through `CreateAgentOptions.isolation`, which every caller still leaves at `Worktree`.

**Files:**
- Modify: `crates/server/src/service/mod.rs` (`CreateAgentOptions.isolation`; `Inner.making`; every `CreateAgentOptions { … }` literal that names every field gains `isolation: Isolation::Worktree`: `intents/execution.rs`, `service/agents.rs`, `service/tests.rs`, `crates/server/tests/queue.rs`)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_with` sends a container agent to `create_container_agent`; `create_agent_from_branch_with` refuses one `container_from_branch` after its plain-repository check; `create_agent_at` counts the names and colours in `making` as taken)
- Modify: `crates/server/src/service/containers.rs` (`create_container_agent`, `ready_engine`, `container_env_for`, `check_container_env`, `git_env_for`)
- Modify: `crates/server/src/child_env.rs` (`git_env`; the `expect(dead_code)` attributes Task 3 put on `is_engine_name`, `colliding_name` or `holds_sign_in` removed: this task calls them)
- Modify: `crates/server/src/paths.rs` (`containers_dir`, `agent_container_dir`; a unit test)
- Modify: `crates/server/src/git/repo.rs` (`commit_identity`; a unit test)
- Create: `crates/server/tests/containers.rs` (the fixture below; four tests)

**Interfaces:**
- Consumes: Tasks 1 to 5 (`ContainerNames`, `Labels`, `Identity`, `home_label`, `volume_create_args`, `volume_rm_args`, `one_shot_args`, `setup_params`, `SETUP_SCRIPT`, `CLONE_TIMEOUT`, `CALL_TIMEOUT`, `LINE_MAX`; Task 3's `ContainerEnv`, `container_env`, `holds_sign_in`, `colliding_name`; `ContainerRefusal`, the sentences; `ProgramService::{binding, engine}`; `ContainerEngine::{after_sweep, one_shot}` (Tasks 4a, 4b); `AgentEnvSource::container_git`, `GitCredential`, `ServiceError::PushCredentialUnresolved`); plan 1 Task 7's `ContainerEngine::ready_with(image, usable_for, refuses_for)` and `ReadyEngine { file, image }`, `USABLE_FOR` and `REFUSES_FOR` (`crate::programs`), Task 6's `NOT_RUNNING`, `NOT_INSTALLED`, `ImageState::Present`, `image_missing`; plan 1 Task 2's `Agent.isolation`, `Agent.delivery`; `git::origin_url`, `agent_branch`, `next_agent_name`, `next_color`, `RepoCoordinator::with_create_lock`, `Store::insert_agent_with_append`, `Masker::new`, `AgentService::agent_env`.
- Produces:
  ```rust
  // crates/server/src/service/mod.rs — CreateAgentOptions gains:
  /// `Worktree` (the default) or `Container`; a plain repository's agent is a folder one whatever this says.
  pub isolation: Isolation,

  // crates/server/src/paths.rs
  pub fn containers_dir(&self) -> PathBuf;                 // <home>/containers
  pub fn agent_container_dir(&self, id: AgentId) -> PathBuf; // <home>/containers/<id>

  // crates/server/src/git/repo.rs
  /// `user.name` and `user.email` as git reads them in `repo_root` (the repository's own, else the
  /// user's); None for one that is not set.
  ///
  /// # Errors
  /// As `origin_url`.
  pub async fn commit_identity(repo_root: &Path) -> Result<(Option<String>, Option<String>), GitError>;

  // crates/server/src/child_env.rs
  /// A one-shot container's git variables: `GIT_TERMINAL_PROMPT=0`, and with a credential
  /// SMITHAGENTS_GIT_TOKEN and SMITHAGENTS_GIT_USER. Names in that order.
  pub(crate) fn git_env(credential: Option<&GitCredential>) -> ContainerEnv;

  // crates/server/src/service/containers.rs
  impl AgentService {
      /// The order of the Global Constraints' checks, then the volumes, the clone, the folder, the row.
      pub(super) async fn create_container_agent(&self, repo_id: RepoId, opts: CreateAgentOptions) -> Result<Agent, ServiceError>;
      /// After the sweep, the engine ready, its image present (Decision 21: `pressed` asks with
      /// `ready_with(image, USABLE_FOR, ZERO)` and once more with `ready_with(image, ZERO, ZERO)`
      /// when the image is not present; an intent's start, `pressed` false, with
      /// `ready(image)`, i.e. `(USABLE_FOR, REFUSES_FOR)` once): else
      /// `container_unavailable` (the state's sentence; NOT_INSTALLED with no engine connected) or
      /// `container_image_missing` (the image's sentence, else `image_missing(name)`).
      /// `image` is the one the caller's agent defaults name (`container.image`, else
      /// `BUILT_IMAGE`), read once where the caller already reads the defaults; the run's image is
      /// taken only from the answer's `ReadyEngine.image.name`.
      pub(super) async fn ready_engine(&self, pressed: bool, image: &str) -> Result<(ContainerEngine, ReadyEngine), ServiceError>;
      /// `program`'s environment for a container: resolved (`agent_env_unresolved`, as
      /// `agent_env` resolves it), then `check_container_env`.
      pub(super) async fn container_env_for(&self, binding: &ProgramBinding) -> Result<AgentEnv, ServiceError>;
      /// An environment already resolved: holding a sign-in (`container_sign_in_needs_token`) and
      /// colliding with no engine name (`container_env_collision`). Runs nothing.
      pub(super) fn check_container_env(binding: &ProgramBinding, env: &AgentEnv) -> Result<(), ServiceError>;
      /// The push credential's variables and the masker of its token: none without `[container_git]`;
      /// `PushCredentialUnresolved` (409 `agent_env_unresolved`, Task 5's sentence) when its token
      /// does not resolve.
      pub(super) async fn git_env_for(&self) -> Result<(ContainerEnv, Option<Masker>), ServiceError>;
  }
  ```

**The checks, in this order, before anything is made** (each a refusal; the first that fails answers):
1. `binding(opts.program)`: refused `program_unavailable` with `for_new_agent()` (as `create_agent_with_program` refuses today); with no program service connected nothing is refused here.
2. The repository is plain: `needs_source_control`.
3. `opts.base` is set (or a commit was given): `container_from_branch`.
4. `git::origin_url(&repo.path)` is `None`: `needs_remote`; its scheme is not `https` (compared without case): `remote_not_https`.
5. `opts.program` is not Claude Code: `container_program_unsupported`.
6. `ready_engine(opts.intent_id.is_none(), &image)` (`image` is the agent defaults' `container.image`, else `BUILT_IMAGE`, read once here with the defaults; it waits for the sweep first; Decision 21): `container_unavailable` or `container_image_missing`.
7. `container_env_for(&binding)`: `agent_env_unresolved`, then `check_container_env`'s `container_sign_in_needs_token`, `container_env_collision`.
8. `git_env_for()`: `agent_env_unresolved` (`PushCredentialUnresolved`) when `[container_git]`'s token does not resolve.
Then: under `with_create_lock`, choose the name and colour (open agents' and `making`'s taken) and the id, and put them in `making` (an entry a drop guard takes out); let the lock go. `docker volume create` the work and the home volume (`CALL_TIMEOUT` each). The setup container (`engine.one_shot` with `CLONE_TIMEOUT`, in `paths.home`): `one_shot_args(names.setup, labels, image, git env names, SETUP_SCRIPT, setup_params(credential given, default branch, remote, branch, Identity::or_default(commit_identity(…))))`, the git env's values. The folder `agent_container_dir(id)` (`ensure_private_dir`). Under the lock again: the row (`Agent { worktree_path: the folder, branch: Some(branch), isolation: Isolation::Container, delivery: None, … }` with `insert_agent_with_append`), then `agent_created`. Any failure after the first volume: `volume_rm_args` of both (best effort), the folder removed, then the error. A setup that exits non-zero is `container_clone_failed` with `clone_failed(masked last line)`; one that times out, with `clone_failed(NOT_IN_TIME)`; a volume call or a setup that cannot start is `container_unavailable` with `NOT_RUNNING`. The branch is `opts.branch` or `agent_branch(&name, id)`.

- [ ] **Step 1: The fixture** of `crates/server/tests/containers.rs` (a helper of a `tests/` file: `unwrap_or_else(|e| panic!(…))`, never `unwrap`):
  ```rust
  /// An agent service whose turns run through the real `Programs` harness, over a program service
  /// with no program found on this computer and an engine on a copy of fake-docker; the agents'
  /// environment and push credential come from `GivenEnv`. A repository `octo/alpha` whose origin
  /// is `https://example.invalid/octo/alpha.git`, reached through the fake's `remotes` as the bare
  /// repository `<tmp>/remote.git`.
  struct Cx { tmp: TempDir, fake: FakeDocker, store: Store, bus: EventBus, paths: Paths, programs: ProgramService, plugins: PluginManager, env: GivenEnv, svc: AgentService, tasks: TaskScope }
  async fn container_fixture() -> Cx;
  /// Switchable answers for `agent_env` and `container_git`; starts with
  /// `CLAUDE_CODE_OAUTH_TOKEN=sa-oauth-4e1d` and no credential.
  #[derive(Clone)] struct GivenEnv { vars: Arc<Mutex<Vec<(String, String)>>>, git: Arc<Mutex<Option<(String, String)>>> }
  impl Cx {
      /// A git repository registered with source control; `origin` per `remote`.
      async fn repo(&self, remote: Remote) -> Repo; // enum Remote { None, Https, Ssh }
      async fn create(&self, repo: &Repo, program: AgentProgram) -> Result<Agent, ServiceError>; // isolation Container
      fn names(&self, agent: &Agent) -> ContainerNames;
      fn volume(&self, name: &str) -> PathBuf; // <fake dir>/volumes/<name>
  }
  ```
  The program service is over a `PluginManager` of `embedded_plugins()` made as `tests/queue.rs`' `program_manager` makes one (so agy's and Codex's providers are loaded and their bindings given, and a binding of agy reaches the container's own program check), with a `CommandFinder` over an empty folder (no program found on this computer). `container_fixture` sets `fake.set("images", "smithagents-agent:1\n")` and `fake.set("remotes", "https://example.invalid/octo/alpha.git <tmp>/remote.git\n")`, makes `remote.git` (`git init --bare -b main`), and `repo()` makes `<tmp>/alpha` with `init_repo`, `git config user.name Test`, `git config user.email test@example.com`, `git remote add origin <url>` (`git@example.invalid:octo/alpha.git` for `Ssh`), and pushes `main` to `remote.git` by its path (`git push <tmp>/remote.git main`). It registers the repository with `AgentService::add_repo` as `api.rs`'s `add_repo` does (`source_control: git`).
- [ ] **Step 2: Write the failing tests** in `crates/server/tests/containers.rs`:
  ```rust
  #[tokio::test]
  async fn a_container_agent_is_made_with_its_volumes_its_clone_and_its_row() {
      let cx = container_fixture().await;
      let repo = cx.repo(Remote::Https).await;
      let mut events = cx.bus.subscribe(None).unwrap().live;
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      let n = cx.names(&agent);
      assert_eq!((agent.isolation, agent.delivery.as_ref()), (Isolation::Container, None));
      assert_eq!(agent.worktree_path, cx.paths.agent_container_dir(agent.id));
      assert!(agent.worktree_path.is_dir() && agent.worktree_path.read_dir().unwrap().next().is_none());
      let branch = agent.branch.clone().unwrap();
      assert!(branch.starts_with("agent/mercury-"), "{branch}");
      // The clone: the remote's default branch, the agent's branch checked out, the repository's identity.
      let work = cx.volume(&n.work);
      assert_eq!(git(&work, &["rev-parse", "--abbrev-ref", "HEAD"]), branch);
      assert_eq!(git(&work, &["config", "user.name"]), "Test");
      assert_eq!(git(&work, &["remote", "get-url", "origin"]), "https://example.invalid/octo/alpha.git");
      assert!(cx.volume(&n.home).is_dir());
      let calls = cx.fake.calls();
      let h = home_label(&cx.paths.home);
      for v in [&n.work, &n.home] { assert!(calls.iter().any(|c| c.args == volume_create_args(&Labels { home: h.clone(), agent: agent.id }, v))); }
      let setup = calls.iter().find(|c| name_of(c) == Some(n.setup.as_str())).unwrap();
      assert!(setup.args.windows(2).any(|w| w == ["-e", "GIT_TERMINAL_PROMPT"]));
      assert!(!setup.args.iter().any(|a| a == "SMITHAGENTS_GIT_TOKEN"), "no credential, none handed");
      assert_eq!(cx.store.get_agent(agent.id).await.unwrap().unwrap().isolation, Isolation::Container);
      assert!(matches!(next_kind(&mut events).await, EventKind::AgentCreated(a) if a.id == agent.id));
      // The engine is wanted now: the programs status shows what `ready` found.
      assert_eq!(cx.programs.status().await.container_engine.state, EngineState::Ready);
  }

  #[tokio::test]
  async fn refusals_come_in_the_design_s_order_and_run_nothing_early() {
      let cx = container_fixture().await;
      let (plain, none, ssh, https) = (cx.plain_repo().await, cx.repo(Remote::None).await, cx.repo(Remote::Ssh).await, cx.repo(Remote::Https).await);
      // Every later condition is broken too: no image, the engine not running, no sign-in, a collision.
      cx.fake.set("state", "not_running");
      cx.fake.set("images", "");
      cx.env.set(&[("DOCKER_HOST", "unix:///path/to/docker.sock")]);
      cx.plugins.set_enabled("claude-code", false).await.unwrap();
      assert_code(cx.create(&plain, AgentProgram::ClaudeCode).await, "program_unavailable");
      cx.plugins.set_enabled("claude-code", true).await.unwrap();
      assert_code(cx.create(&plain, AgentProgram::ClaudeCode).await, "needs_source_control");
      assert_code(cx.create_from(&https, "main").await, "container_from_branch");
      assert_code(cx.create(&none, AgentProgram::ClaudeCode).await, "needs_remote");
      assert_code(cx.create(&ssh, AgentProgram::ClaudeCode).await, "remote_not_https");
      assert_eq!(refusal(cx.create(&https, AgentProgram::Agy).await), ("container_program_unsupported".into(), "agy does not run in a container yet. Choose Claude Code, or a worktree.".into()));
      assert!(cx.fake.calls().is_empty(), "nothing before the engine's check runs docker"); // while not_running every call fails (plan 1 Task 4): none was made
      assert_eq!(refusal(cx.create(&https, AgentProgram::ClaudeCode).await), ("container_unavailable".into(), NOT_RUNNING.into()));
      cx.fake.set("state", "ready"); // never "": the fake exits 99 on a state it does not know
      assert_eq!(refusal(cx.create(&https, AgentProgram::ClaudeCode).await), ("container_image_missing".into(), image_missing("smithagents-agent:1")));
      cx.fake.set("images", "smithagents-agent:1\n");
      assert_code(cx.create(&https, AgentProgram::ClaudeCode).await, "container_sign_in_needs_token");
      cx.env.set(&[("DOCKER_HOST", "unix:///path/to/docker.sock"), ("CLAUDE_CODE_OAUTH_TOKEN", "t")]);
      assert_eq!(refusal(cx.create(&https, AgentProgram::ClaudeCode).await).1, env_collision("DOCKER_HOST"));
      assert!(!cx.fake.calls().iter().any(|c| c.args.first().map(String::as_str) != Some("version") && c.args.first().map(String::as_str) != Some("image")), "only the engine's check ran");
      assert!(cx.store.list_agents(true).await.unwrap().is_empty());
      assert!(!cx.paths.containers_dir().exists() || cx.paths.containers_dir().read_dir().unwrap().next().is_none());
  }

  #[tokio::test]
  async fn a_clone_that_fails_takes_back_what_was_made() {
      let cx = container_fixture().await;
      let repo = cx.repo(Remote::Https).await;
      cx.fake.set("remotes", &format!("https://example.invalid/octo/alpha.git {}\n", cx.tmp.path().join("no-such-remote.git").display()));
      let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
      assert_eq!(code, "container_clone_failed");
      assert!(sentence.starts_with("The clone of the repository failed: ") && sentence.ends_with('.'), "{sentence}");
      assert!(sentence.len() <= "The clone of the repository failed: .".len() + 200);
      assert!(cx.fake.calls().iter().any(|c| c.args.starts_with(&["volume".into(), "rm".into(), "-f".into()])));
      assert!(std::fs::read_dir(cx.fake.dir().join("volumes")).unwrap().next().is_none());
      assert!(cx.store.list_agents(true).await.unwrap().is_empty());
      cx.fake.set("remotes", &format!("https://example.invalid/octo/alpha.git {}\n", cx.tmp.path().join("remote.git").display()));
      assert_eq!(cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap().name, "Mercury", "the name was given back");
  }

  #[tokio::test]
  async fn the_creation_lock_is_not_held_while_a_clone_runs() {
      let cx = container_fixture().await;
      let repo = cx.repo(Remote::Https).await;
      cx.fake.set("hang", "run");
      let cloning = tokio::spawn({ let (svc, id) = (cx.svc.clone(), repo.id); async move { svc.create_agent_with(id, CreateAgentOptions { isolation: Isolation::Container, ..Default::default() }).await } });
      wait_for_file(&cx.fake.dir().join("hang.pid")).await;
      let other = tokio::time::timeout(Duration::from_secs(5), cx.svc.create_agent(repo.id)).await.expect("the lock is free").unwrap();
      assert_eq!(other.name, "Venus", "the name being made counts as taken");
      cloning.abort();
      wait_until_gone(&cx.fake.dir().join("hang.child.pid")).await; // the given-up clone left nothing running
  }
  ```
  (`plain_repo`, `create_from(repo, base)` (`create_agent_with(repo.id, CreateAgentOptions { base: Some(base.into()), isolation: Isolation::Container, ..Default::default() })`: check 3; `create_agent_from_branch_with` is `pub(super)`, and Task 10's route test covers its refusal), `GivenEnv::set` (the variables `agent_env` answers), `GivenEnv::git` (what `container_git` answers), `refusal(result) -> (code, sentence)` from `ServiceError::status_and_code` and `to_string`, `assert_code`, `next_kind`, `wait_for_file`, `wait_until_gone` (as Task 1's, in this file) and `name_of(call) -> Option<&str>` (the argument after `--name` of a recorded `run`: index 5 on a turn's line, 3 on a one-shot's, so never an index) are helpers of the file.) Also: in `paths.rs`'s tests, `a_container_agent_s_folder_is_under_containers` (`<home>/containers/<id>`); in `git/repo.rs`'s tests, `the_commit_identity_is_the_repository_s_first` (a repository with `user.name` set locally answers it; the email unset there answers the user's or None — assert only the name).
- [ ] **Step 3: Run them to see them fail** — `cargo test -p smithagents-server --test containers`: it does not compile.
- [ ] **Step 4: Implement** as "The checks" above says. `create_agent_with`: `if opts.isolation == Isolation::Container { return self.create_container_agent(repo_id, opts).await; }`. `create_agent_from_branch_with` keeps its plain-repository check first (`needs_source_control`, the design's order), then refuses a container option `container_from_branch` before anything else. A plain repository with `Container` reaches the container path and is refused `needs_source_control` there (the route decides the folder case, Task 10). `Inner.making: std::sync::Mutex<Vec<(AgentId, String, AgentColor)>>`, held never across an `.await`. Masking: `Masker::new(&AgentEnv::new(vec![(TOKEN_VAR.into(), credential.token.clone())]))`, then `clone_failed(&masker.mask(line))`.
- [ ] **Step 5: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 7: Commit** — `feat(server): make an agent in a container: the checks in order, its volumes, its clone and its row`.

### Task 7: A container agent's turn: its checks, its place, resume and its failures

**Files:**
- Modify: `crates/server/src/service/turn.rs` (`send_message` and `send_message_with` check a container agent's program by its binding and take its place; `start_turn`, `run_turn` and `drive_turn` carry the place to `TurnRequest.place`)
- Modify: `crates/server/src/service/containers.rs` (`is_container`, `Volumes`, `agent_volumes`, `turn_place`)
- Test: `crates/server/tests/containers.rs` (six tests; a seventh when E1 plan 4's `admit` is on the branch, an eighth when its `RunWatch` is)

**Interfaces:**
- Consumes: Task 6's `ready_engine`, `check_container_env`, the fixture; Task 3's `TurnPlace`, `ContainerRun`; Task 4a's `ContainerEngine::in_flight`; Task 1's `volume_ls_agent_args`, `call`, `CALL_TIMEOUT`, `ContainerNames`, `Labels`, `Limits::of`, `home_label`; `Store::agent_defaults` (`isolation.container`); `ServiceError::ProgramUnavailable`, `Unusable::for_message`; plan 1 Task 6's `NOT_RUNNING`; plan 1 Task 4's fake, whose every subcommand fails while `state` is `not_running`. Where E1 plan 4 is on the branch: `ProgramService::admit`, `Use::Message`, `ServiceError::ProgramHeld`.
- Produces:
  ```rust
  // crates/server/src/service/containers.rs
  /// Whether `agent` works in a container: the one question the sandbox plan replaces (Decision 18).
  pub(super) fn is_container(agent: &Agent) -> bool;
  /// Which of an agent's two volumes the engine listed. `Debug` derives.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub(super) struct Volumes { pub work: bool, pub home: bool }
  /// `volume_ls_agent_args(agent)` in `paths.home`, CALL_TIMEOUT: the one positive answer of
  /// which volumes exist (a volume is gone only when this exits 0 without its name). A run that
  /// cannot start, exits non-zero or times out is `container_unavailable` with NOT_RUNNING.
  pub(super) async fn agent_volumes(file: &Path, cwd: &Path, agent: AgentId) -> Result<Volumes, ServiceError>;
  impl AgentService {
      /// `TurnPlace::Host` for an agent not in a container. For one in a container, before its
      /// message is kept: `env` (resolved by the caller, as today) checked by `check_container_env`,
      /// the engine ready with its image (`ready_engine(pressed, image)`, the image the agent
      /// defaults name, read once with the limits' settings), both volumes listed (`agent_volumes`:
      /// either one not listed is `container_work_missing`; no answer is `container_unavailable`),
      /// and its folder made again when missing; then the place, its limits `Limits::of` the agent
      /// defaults' container settings now (a stored value out of bounds takes the default).
      /// `pressed`: a person's message (true) or an intent's first message (false), as Decision 21 reads it.
      pub(super) async fn turn_place(&self, agent: &Agent, binding: Option<&ProgramBinding>, env: &AgentEnv, pressed: bool) -> Result<TurnPlace, ServiceError>;
  }
  // service/turn.rs: start_turn(id, text, env, reservation) gains `place: TurnPlace`, and so do
  // run_turn and drive_turn; drive_turn puts it in TurnRequest.place.
  ```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/containers.rs` (each: `cx.fake.install_claude(&[FAKE_CLAUDE_FIXTURE = claude_fixture(), FAKE_CLAUDE_ARGS_FILE = <tmp>/args, …])` before the first message; `wait_done(&cx, id)` waits, at most 15 s, until `!cx.svc.turn_in_flight(id)` and then answers the agent's state, as `tests/queue.rs`'s `wait_idle` does: `send_message` takes the turn's reservation before it returns, and the spawned task sets `Working` only later, so waiting for the state to leave `Working` could answer a new agent's `Idle` or the last turn's `Done` at once):
  ```rust
  #[tokio::test]
  async fn a_container_turn_streams_saves_its_session_and_the_next_one_resumes() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      cx.svc.send_message(agent.id, "hello".into()).await.unwrap();
      assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
      let saved = cx.store.get_agent(agent.id).await.unwrap().unwrap();
      let session = saved.harness_session_id.clone().unwrap();
      assert!(cx.store.list_messages(agent.id, 0, 100).await.unwrap().iter().any(|m| m.role == Role::Assistant));
      cx.svc.send_message(agent.id, "again".into()).await.unwrap();
      wait_done(&cx, agent.id).await;
      let args = std::fs::read_to_string(cx.tmp.path().join("args")).unwrap();
      assert!(args.lines().collect::<Vec<_>>().windows(2).any(|w| w == ["--resume", session.as_str()]), "{args}");
      let runs: Vec<_> = cx.fake.calls().into_iter().filter(|c| name_of(c) == Some(cx.names(&agent).turn.as_str())).collect();
      assert_eq!(runs.len(), 2);
      assert!(runs.iter().all(|c| c.args.windows(2).any(|w| w == ["--memory", "4096m"])));
  }

  #[tokio::test]
  async fn a_container_turn_needs_its_volumes_and_its_sign_in_before_its_message_is_kept() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      cx.fake.docker(&["volume", "rm", "-f", &cx.names(&agent).home]);
      assert_eq!(refusal(cx.svc.send_message(agent.id, "hi".into()).await), ("container_work_missing".into(), WORK_MISSING.into()));
      let other = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      cx.env.set(&[]);
      assert_code(cx.svc.send_message(other.id, "hi".into()).await, "container_sign_in_needs_token");
      for id in [agent.id, other.id] { assert!(cx.store.list_messages(id, 0, 100).await.unwrap().is_empty()); }
      assert!(!cx.fake.calls().iter().any(|c| name_of(c) == Some(cx.names(&agent).turn.as_str())));
  }

  #[tokio::test]
  async fn an_engine_that_stops_is_no_missing_work() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      // The creation's ready answer is kept (USABLE_FOR): the turn asks no check, and its volume
      // listing is the first call the stopped engine refuses.
      cx.fake.set("state", "not_running");
      assert_eq!(refusal(cx.svc.send_message(agent.id, "hi".into()).await), ("container_unavailable".into(), NOT_RUNNING.into()));
      assert!(cx.store.list_messages(agent.id, 0, 100).await.unwrap().is_empty());
      assert!(cx.volume(&cx.names(&agent).work).join(".git").is_dir());
  }

  #[tokio::test]
  async fn a_container_that_dies_ends_the_turn_dead_and_keeps_its_volumes() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      cx.fake.set("exit", "137");
      cx.svc.send_message(agent.id, "hello".into()).await.unwrap();
      assert_eq!(wait_done(&cx, agent.id).await, AgentState::Dead);
      let last = cx.store.list_messages(agent.id, 0, 100).await.unwrap().pop().unwrap();
      assert!(last.text.starts_with("Agent process failed: claude exited with exit status: 137. The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept."), "{}", last.text);
      assert!(cx.volume(&cx.names(&agent).work).join(".git").is_dir() && cx.volume(&cx.names(&agent).home).is_dir());
  }

  #[tokio::test]
  async fn two_container_agents_of_one_repository_work_at_once() {
      // install_claude with FAKE_CLAUDE_SLEEP=3 as well
      let (a, b) = (cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap(), cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap());
      cx.svc.send_message(a.id, "one".into()).await.unwrap();
      cx.svc.send_message(b.id, "two".into()).await.unwrap();
      assert_eq!(cx.svc.running_agent_count(), 2);
      assert_eq!((wait_done(&cx, a.id).await, wait_done(&cx, b.id).await), (AgentState::Done, AgentState::Done));
  }

  #[tokio::test]
  async fn a_container_agent_s_turn_runs_with_its_folder_made_again() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      std::fs::remove_dir(&agent.worktree_path).unwrap();
      cx.svc.send_message(agent.id, "hello".into()).await.unwrap();
      assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done);
      assert!(agent.worktree_path.is_dir());
  }
  ```
  (A turn that ended well leaves the state the service's own tests read after one; `Done` above stands for it if the branch leaves another.)
- [ ] **Step 2: Run them to see them fail** — `cargo test -p smithagents-server --test containers turn`: they fail (a container agent's message runs `claude` on this computer, which the fixture does not have, or is refused `program_unavailable`).
- [ ] **Step 3: Implement.** `is_container(agent)` is `agent.isolation == Isolation::Container`. `agent_volumes` reads the listing's lines (`ContainerNames::of(agent)`'s `work` and `home` among them). `send_message`: after `reserve_turn`, a container agent's program is checked with `programs.binding(agent.program)` (refused: `ProgramUnavailable(unusable.for_message())`, logged as today) instead of `runnable`; then `agent_env(agent.program)` as today; then `turn_place(&agent, binding.as_ref(), &env, true)`; its refusal drops the reservation and keeps no message. `send_message_with` (an intent's first message) takes the place the same way with `pressed` false. A container agent never claims a folder (`works_in_place()` is false: it has a branch). `drive_turn` builds `TurnRequest { …, place }`. `turn_place` reads the agent defaults once (the image it passes to `ready_engine`, and the limits) and uses `ContainerRun { file: ready.file, image: ready.image.name, labels: Labels { home: home_label(&paths.home), agent: agent.id }, limits: Limits::of(&defaults.isolation.container), in_flight: engine.in_flight() }`. **When E1 plan 4's `ProgramService::admit` is on the branch** (S21 of the pre-flight): the container path of `send_message` asks `admit(agent.program, Use::Message)` right after its binding, as the host path asks it after `runnable` (a held refusal is `ProgramHeld`, logged by E1's own helper), and a seventh test, `a_held_program_refuses_a_container_agent_s_message`, holds Claude Code as E1's tests do and asserts `program_held`, no message kept and no `run` recorded. When it is not, "After the last task" carries this. **And when E1 plan 4's `RunWatch` is on the branch** (E1's whole-branch review, N6): the run's end of a container turn whose `docker run` exits 125 (the engine could not start the container) or 126 or 127 (the image has no `claude`) is `RunEnd::NotCounted`, never `BeforeBegan`: the engine's or the image's failure is not the program's, and two such turns must not hold Claude Code with "Claude Code's last two runs failed before they began". The turn still fails with this plan's sentence for that status. An eighth test, `a_container_that_cannot_start_never_holds_the_program`: the fake's `run` answers 125 twice (the image taken out of the fake's `images` file after the agent is made: plan 1's fake answers a `run` of an image not listed with exit 125; if Task 7's checks refuse the missing image before the run, the smallest control the fake can be given for a `run`'s exit instead), then `client`/`svc` reads Claude Code with no hold and a third message is accepted.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): a container agent's turn runs in its container, resumes, and is refused before its message when its work or sign-in is missing`.

### Task 8: Deliver: the push from a fresh repository, the delivery record and its answer

**Files:**
- Modify: `crates/core/src/agent.rs` (`DeliverAnswer`; a serde test)
- Modify: `crates/core/src/lib.rs` (the history line gains `; Deliver and its answer`)
- Modify: `tools/contractgen/src/lib.rs` (`collect_schemas`: `DeliverAnswer`, one more)
- Modify (generated): the three wire files
- Modify: `crates/server/src/store/agents.rs` (`set_agent_delivery`; a unit test)
- Modify: `crates/server/src/service/mod.rs` (`Slot::Delivering`), `crates/server/src/service/turn.rs` (`reserve` answers `TurnInProgress` for it; `running_agent_count` still counts `Turn` only)
- Modify: `crates/server/src/service/containers.rs` (`deliver`, `container_status`, `compare_url`; unit tests of `compare_url`)
- Modify: `crates/server/src/api/mod.rs` (the route), `crates/server/src/api/repos_agents.rs` (`deliver_agent`)
- Modify: `crates/client/src/api/agents.rs` (`deliver_agent`)
- Test: `crates/server/tests/containers.rs` (six tests), `crates/server/tests/api.rs` (one test)

**Interfaces:**
- Consumes: Task 1's `PUSH_SCRIPT`, `STATUS_SCRIPT`, `read_status`, `Status`, `one_shot_args`, `CREDENTIAL_HELPER`, `PUSH_TIMEOUT`, `STATUS_TIMEOUT`, `Status::nothing_to_deliver`; Task 2's codes and `delivery_failed`; Task 4a's `ContainerEngine::one_shot`; Task 6's `ready_engine`, `git_env_for`, the fixture; Task 7's `is_container`, `agent_volumes`; plan 1 Task 2's `Delivery { commit, branch, remote, at }` and `Agent.delivery`; `git::origin_url`; `ServiceError::{AgentClosed, TurnInProgress}`; `EventKind::AgentUpdated`; `detached`, `agent_id` (`api/repos_agents.rs`); `fetch_mutation` (the client).
- Produces:
  ```rust
  // crates/core/src/agent.rs
  /// The answer of `POST /v1/agents/{id}/deliver`: the agent with its delivery, and what a pull
  /// request needs. `compare_url` only for a remote on github.com.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] // no Eq: `Agent` is PartialEq only
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct DeliverAnswer {
      pub agent: Agent,
      pub branch: String,
      pub base: String,
      pub commit: String,
      pub remote: String,
      #[serde(default)]
      pub compare_url: Option<String>,
      #[serde(default)]
      pub uncommitted: bool,
  }

  // crates/server/src/store/agents.rs
  /// Sets the agent's `delivery_json`.
  ///
  /// # Errors
  /// The store's.
  pub async fn set_agent_delivery(&self, id: AgentId, delivery: &Delivery) -> Result<(), StoreError>;

  // crates/server/src/service/containers.rs
  impl AgentService {
      /// Pushes a container agent's branch (Decision 22), saves the delivery and publishes
      /// `agent_updated`. Refusals, in order: `turn_in_progress` / `agent_closed` (the reservation),
      /// `agent_not_found`, `needs_container`, `needs_remote` / `remote_not_https` (the host's origin
      /// now), `delivery_credential_missing` / `agent_env_unresolved`, `container_unavailable` /
      /// `container_image_missing`, `container_work_missing`, `nothing_to_deliver`, `delivery_failed`.
      ///
      /// # Errors
      /// As above.
      pub async fn deliver(&self, id: AgentId) -> Result<DeliverAnswer, ServiceError>;
      /// The status one-shot (`sa-<id12>-status`, STATUS_TIMEOUT, no credential; STATUS_SCRIPT's
      /// `$3` the delivered commit, else empty): what the volume's clone holds, each value it could
      /// not read a `None`. `container_unavailable` (NOT_RUNNING) only when the run cannot start,
      /// exits non-zero, times out or prints what `read_status` cannot read.
      pub(super) async fn container_status(&self, agent: &Agent, engine: &ContainerEngine, ready: &ReadyEngine, default_branch: &str) -> Result<Status, ServiceError>;
  }
  /// `https://github.com/<owner>/<repo>/compare/<base>...<branch>?expand=1` for an https remote whose
  /// host is `github.com` (any case, no port) and whose path is two segments (a trailing `.git` or `/`
  /// dropped); the base and the branch percent-encoded but for `A-Za-z0-9-._~/`. Else None.
  pub(crate) fn compare_url(remote: &str, base: &str, branch: &str) -> Option<String>;

  // crates/client/src/api/agents.rs
  /// Pushes a container agent's branch: `POST /v1/agents/{id}/deliver`.
  ///
  /// # Errors
  /// The daemon's refusal, or the transport's.
  pub async fn deliver_agent(&self, id: AgentId) -> Result<DeliverAnswer, ClientError>;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/containers.rs` (the fixture's `GivenEnv::git(Some(("octo-bot", "sa-push-61c0")))` sets the credential; `commit_in(cx, agent, file)` writes a file in the work volume and commits it there with `git -c user.name=t -c user.email=t@example.com commit -qam`, after `git add`; `remote_branch(cx, name)` reads `git rev-parse refs/heads/<name>` in `<tmp>/remote.git`):
  ```rust
  #[tokio::test]
  async fn deliver_pushes_the_branch_and_keeps_the_delivery() {
      cx.env.git(Some(("octo-bot", "sa-push-61c0")));
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      let commit = commit_in(&cx, &agent, "one.txt");
      let mut events = cx.bus.subscribe(None).unwrap().live;
      let answer = cx.svc.deliver(agent.id).await.unwrap();
      let branch = agent.branch.clone().unwrap();
      assert_eq!((answer.branch.as_str(), answer.base.as_str(), answer.commit.as_str(), answer.remote.as_str()),
                 (branch.as_str(), "main", commit.as_str(), "https://example.invalid/octo/alpha.git"));
      assert_eq!((answer.compare_url.as_deref(), answer.uncommitted), (None, false));
      assert_eq!(remote_branch(&cx, &branch), commit);
      let delivery = answer.agent.delivery.clone().unwrap();
      assert_eq!((delivery.commit.as_str(), delivery.branch.as_str()), (commit.as_str(), branch.as_str()));
      assert_eq!(cx.store.get_agent(agent.id).await.unwrap().unwrap().delivery, Some(delivery));
      assert!(matches!(next_kind(&mut events).await, EventKind::AgentUpdated(a) if a.delivery.is_some()));
      assert_eq!(refusal(cx.svc.deliver(agent.id).await), ("nothing_to_deliver".into(), "This agent has no commits to deliver.".into()));
      let again = commit_in(&cx, &agent, "two.txt");
      assert_eq!(cx.svc.deliver(agent.id).await.unwrap().commit, again, "a second delivery replaces the first");
  }

  #[tokio::test]
  async fn deliver_hands_the_token_by_name_only() {
      cx.env.git(Some(("octo-bot", "sa-push-61c0")));
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      commit_in(&cx, &agent, "one.txt");
      cx.svc.deliver(agent.id).await.unwrap();
      let push = cx.fake.calls().into_iter().find(|c| name_of(c) == Some(cx.names(&agent).push.as_str())).unwrap();
      assert!(push.args.windows(2).any(|w| w == ["-e", "SMITHAGENTS_GIT_TOKEN"]) && push.args.windows(2).any(|w| w == ["-e", "SMITHAGENTS_GIT_USER"]));
      assert!(push.env.iter().any(|n| n == "SMITHAGENTS_GIT_TOKEN"));
      let everything = format!("{:?}", cx.fake.calls()) + &std::fs::read_to_string(cx.fake.dir().join("calls.log")).unwrap();
      assert!(!everything.contains("sa-push-61c0") && !everything.contains("octo-bot"));
      // The agent's clone cannot redirect the push: a hook and another origin there change nothing.
      let work = cx.volume(&cx.names(&agent).work);
      std::fs::write(work.join(".git/hooks/pre-push"), format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n: > '{}'\n", cx.tmp.path().join("hook.ran").display())).unwrap();
      std::fs::set_permissions(work.join(".git/hooks/pre-push"), std::fs::Permissions::from_mode(0o755)).unwrap();
      git(&work, &["remote", "set-url", "origin", "https://example.invalid/elsewhere/beta.git"]);
      let commit = commit_in(&cx, &agent, "two.txt");
      assert_eq!(cx.svc.deliver(agent.id).await.unwrap().commit, commit);
      assert_eq!(remote_branch(&cx, agent.branch.as_deref().unwrap()), commit);
      assert!(!cx.tmp.path().join("hook.ran").exists());
  }

  #[tokio::test]
  async fn deliver_refuses_in_the_design_s_order() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      let worktree = cx.svc.create_agent(repo.id).await.unwrap();
      assert_code(cx.svc.deliver(worktree.id).await, "needs_container");
      assert_eq!(refusal(cx.svc.deliver(agent.id).await), ("delivery_credential_missing".into(), "Delivering needs a token for the repository's host. Add [container_git] with a token to secrets.toml, and its host if that is not github.com.".into()));
      cx.env.git(Some(("octo-bot", "sa-push-61c0")));
      assert_code(cx.svc.deliver(agent.id).await, "nothing_to_deliver");
      commit_in(&cx, &agent, "one.txt");
      cx.fake.set("remotes", &format!("https://example.invalid/octo/alpha.git {}\n", cx.tmp.path().join("no-such-remote.git").display()));
      let (code, sentence) = refusal(cx.svc.deliver(agent.id).await);
      assert_eq!(code, "delivery_failed");
      assert!(sentence.starts_with("The push to origin failed: ") && !sentence.contains("sa-push-61c0"), "{sentence}");
      assert_eq!(cx.store.get_agent(agent.id).await.unwrap().unwrap().delivery, None);
      cx.svc.close_agent(worktree.id).await.unwrap();
      assert_code(cx.svc.deliver(worktree.id).await, "agent_closed");
  }

  #[tokio::test]
  async fn deliver_and_a_turn_do_not_run_at_once() {
      // install_claude with FAKE_CLAUDE_SLEEP=3; a credential and a commit
      cx.svc.send_message(agent.id, "hello".into()).await.unwrap();
      assert_code(cx.svc.deliver(agent.id).await, "turn_in_progress");
      wait_done(&cx, agent.id).await;
      cx.fake.set("hang", "run"); // the push hangs: a message meanwhile is refused
      let delivering = tokio::spawn({ let svc = cx.svc.clone(); let id = agent.id; async move { svc.deliver(id).await } });
      wait_for_file(&cx.fake.dir().join("hang.pid")).await;
      assert_code(cx.svc.send_message(agent.id, "now".into()).await, "turn_in_progress");
      assert_eq!(cx.svc.running_agent_count(), 0);
      delivering.abort();
      wait_until_gone(&cx.fake.dir().join("hang.child.pid")).await;
  }

  #[tokio::test]
  async fn deliver_reads_the_host_s_origin_now() {
      cx.env.git(Some(("octo-bot", "sa-push-61c0")));
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      commit_in(&cx, &agent, "one.txt");
      git(&repo.path, &["remote", "set-url", "origin", "git@example.invalid:octo/alpha.git"]);
      assert_code(cx.svc.deliver(agent.id).await, "remote_not_https");
      git(&repo.path, &["remote", "remove", "origin"]);
      assert_code(cx.svc.deliver(agent.id).await, "needs_remote");
  }
  ```
  ```rust
  #[tokio::test]
  async fn deliver_reads_a_clone_in_any_state() {
      cx.env.git(Some(("octo-bot", "sa-push-61c0")));
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      let commit = commit_in(&cx, &agent, "one.txt");
      let work = cx.volume(&cx.names(&agent).work);
      git(&work, &["update-ref", "-d", "refs/remotes/origin/main"]); // the count cannot be read: the push goes
      assert_eq!(cx.svc.deliver(agent.id).await.unwrap().commit, commit);
      git(&work, &["branch", "-m", "renamed"]); // the agent's branch is gone: nothing to push
      assert_eq!(refusal(cx.svc.deliver(agent.id).await), ("nothing_to_deliver".into(), "This agent has no commits to deliver.".into()));
  }
  ```
  (`deliver_and_a_turn_do_not_run_at_once`: the status one-shot runs before the push, so `hang` set to `run` hangs the status call first; the assertion holds either way, since the reservation is held from the start. Write its first lines as the other tests do.) In `containers.rs`'s unit tests, `compare_url_is_github_s_only`: `https://github.com/octo/alpha.git` with `main` and `agent/mercury-1a2b3c4d` gives `https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1`; `https://GitHub.com/octo/alpha/` the same; a branch `agent/a b#c` gives `…...agent/a%20b%23c?expand=1`; `https://github.com:8443/octo/alpha`, `https://example.invalid/octo/alpha`, `https://github.com/octo`, `https://github.com/octo/alpha/tree` and `http://github.com/octo/alpha` give None. In `store/agents.rs`'s tests, `a_delivery_is_saved_and_read`. In `crates/core/src/agent.rs`'s tests, `a_deliver_answer_reads_without_its_optional_members` (`compare_url` and `uncommitted` absent: `None`, `false`). In `crates/server/tests/api.rs`, `deliver_is_a_route_and_refuses_a_worktree_agent`: `POST /v1/agents/{id}/deliver` on its fixture's worktree agent answers 409 `needs_container` with the sentence, and through the client (`fx.serve()`, `Client::new`) `deliver_agent` answers the same code.
- [ ] **Step 2: Run them to see them fail** — `cargo test -p smithagents-server --test containers deliver`, `--test api deliver`: they do not compile.
- [ ] **Step 3: Implement.** `deliver`: `let _reservation = self.reserve(id, Slot::Delivering)?;` then `open_agent`, `is_container` (`needs_container`), the repository and `git::origin_url(&repo.path)` (`needs_remote`, `remote_not_https`), `git_env_for()` (`None` credential: `delivery_credential_missing`), `ready_engine(true, &image)` (`image` from the agent defaults, read once (a new read of `agent_defaults` in this path)), `agent_volumes` (for Deliver the work volume not listed: `container_work_missing`, the push mounting that volume only; a turn still needs both volumes; no answer: `container_unavailable`), `container_status` (`status.nothing_to_deliver(delivered)`: `nothing_to_deliver`; an unknown `ahead` pushes and lets the remote decide), then `engine.one_shot(… names.push, PUSH_TIMEOUT …)` with `one_shot_args(names.push, labels, image, git env names, PUSH_SCRIPT, [CREDENTIAL_HELPER, branch, remote])` and the git env's values; a non-zero exit is `delivery_failed(masked last line)`, a time-out `delivery_failed(NOT_IN_TIME)`, a start failure `container_unavailable`; its last stdout line must be 40 hex (else `delivery_failed` with `it answered nothing`). Then `Delivery { commit, branch, remote, at: Utc::now() }`, `set_agent_delivery`, `get_agent`, publish `AgentUpdated`, and the answer with `base` the repository's default branch, `compare_url(&remote, base, branch)` and `uncommitted: status.uncommitted != Some(false)` (unknown reads as uncommitted). The route `.route("/v1/agents/{id}/deliver", post(deliver_agent))` takes no body and runs the service through `detached` as `close_agent`'s does. History clause; `DeliverAnswer` in `collect_schemas` (the array's length one more than the branch's when this task is built); `cargo run -p contractgen -- generate`, then `-- check` exits 0.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`, `-p smithagents-core`, `-p smithagents-client` and `-p contractgen`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): Deliver pushes a container agent's branch from a fresh repository and keeps the delivery`.

### Task 9: Closing a container agent: the ask, the discard, the volumes removed

**Files:**
- Modify: `crates/core/src/agent.rs` (`CloseAgentRequest`; a serde test)
- Modify: `crates/core/src/lib.rs` (the history line gains `; the close's body`)
- Modify: `tools/contractgen/src/lib.rs` (`collect_schemas`: `CloseAgentRequest`, one more)
- Modify (generated): the three wire files
- Modify: `crates/server/src/service/agents.rs` (`close_agent` becomes `close_agent_with(id, false)`; `close_agent_with`)
- Modify: `crates/server/src/service/containers.rs` (the close's ask, beside Task 1's `Status::undelivered`; `remove_container_work`)
- Modify: `crates/server/src/api/repos_agents.rs` (`close_agent` reads an optional body)
- Modify: `crates/client/src/api/agents.rs` (`close_agent_discarding`)
- Modify: `crates/server/src/intents/execution.rs` (`discard_agent` logs an `undelivered_work` refusal at `warn`, its code only, as an expected answer; any other stays at `error`)
- Test: `crates/server/tests/containers.rs` (five tests), `crates/server/tests/api.rs` (one test)

**Interfaces:**
- Consumes: Task 8's `container_status`, `Status`; Task 7's `is_container`, `agent_volumes`; Task 6's `ready_engine`, `Paths::agent_container_dir`; Task 4b's `ContainerEngine::sweep`, `Store::container_agent_ids`, `Swept` (a test); Task 1's `Status::undelivered`, `volume_rm_args`, `CALL_TIMEOUT`; Task 2's `ContainerRefusal`, `ContainerCode::UndeliveredWork`, `UNDELIVERED_WORK`; `Slot::Closing`, `open_agent`, `Store::close_agent`, `EventKind::AgentClosed`; `ApiBytes`, `json_body` (`api/`).
- Produces:
  ```rust
  // crates/core/src/agent.rs
  /// Body of `POST /v1/agents/{id}/close`; an empty body is `{}`.
  #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct CloseAgentRequest {
      /// Close a container agent whose work was not delivered, removing that work.
      #[serde(default)]
      pub discard_undelivered: bool,
  }

  // crates/server/src/service/agents.rs
  impl AgentService {
      /// `close_agent_with(id, false)`: the internal closers' and the old route's call.
      pub async fn close_agent(&self, id: AgentId) -> Result<(), ServiceError>;
      /// Closes the agent. A container agent's volumes are asked first (Decision 13): work not
      /// delivered refuses `undelivered_work` unless `discard_undelivered`; an engine that cannot
      /// answer refuses with the code `undelivered_work` and the engine's sentence unless
      /// `discard_undelivered`; a work volume the engine positively did not list (`agent_volumes`
      /// exited 0 without it) holds nothing and is no refusal. A listing that failed is no answer. After the
      /// row is closed: both volumes removed (best effort, logged by agent id) and its folder removed.
      ///
      /// # Errors
      /// `agent_not_found`, `agent_closed`, `turn_in_progress` as today; `undelivered_work`; the store's.
      pub async fn close_agent_with(&self, id: AgentId, discard_undelivered: bool) -> Result<(), ServiceError>;
  }

  // crates/client/src/api/agents.rs
  /// Closes an agent, discarding a container agent's work that was not delivered.
  ///
  /// # Errors
  /// The daemon's refusal, or the transport's.
  pub async fn close_agent_discarding(&self, id: AgentId) -> Result<(), ClientError>;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/containers.rs`:
  ```rust
  #[tokio::test]
  async fn closing_refuses_undelivered_work_and_discards_when_told() {
      cx.env.git(Some(("octo-bot", "sa-push-61c0")));
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      let n = cx.names(&agent);
      commit_in(&cx, &agent, "one.txt");
      assert_eq!(refusal(cx.svc.close_agent(agent.id).await), ("undelivered_work".into(), UNDELIVERED_WORK.into()));
      cx.svc.deliver(agent.id).await.unwrap();
      std::fs::write(cx.volume(&n.work).join("one.txt"), "changed").unwrap();
      assert_code(cx.svc.close_agent(agent.id).await, "undelivered_work"); // uncommitted
      git(&cx.volume(&n.work), &["checkout", "--", "one.txt"]);
      git(&cx.volume(&n.work), &["switch", "-c", "elsewhere"]);
      commit_in(&cx, &agent, "two.txt");
      assert_code(cx.svc.close_agent(agent.id).await, "undelivered_work"); // HEAD on another branch
      git(&cx.volume(&n.work), &["switch", agent.branch.as_deref().unwrap()]);
      assert_code(cx.svc.close_agent(agent.id).await, "undelivered_work"); // back on the branch: the other's commit still counts
      git(&cx.volume(&n.work), &["branch", "-D", "elsewhere"]);
      std::fs::write(cx.volume(&n.work).join("one.txt"), "stashed").unwrap();
      git(&cx.volume(&n.work), &["stash"]);
      assert_code(cx.svc.close_agent(agent.id).await, "undelivered_work"); // the stash
      cx.svc.close_agent_with(agent.id, true).await.unwrap();
      assert!(!cx.volume(&n.work).exists() && !cx.volume(&n.home).exists());
      assert!(!agent.worktree_path.exists());
      assert!(cx.store.get_agent(agent.id).await.unwrap().unwrap().closed_at.is_some());
  }

  #[tokio::test]
  async fn a_container_agent_with_nothing_to_lose_closes_at_once() {
      let fresh = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      cx.svc.close_agent(fresh.id).await.unwrap();
      assert!(!cx.volume(&cx.names(&fresh).work).exists());
      let emptied = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      cx.fake.docker(&["volume", "rm", "-f", &cx.names(&emptied).work]);
      cx.svc.close_agent(emptied.id).await.unwrap(); // its work volume is gone: nothing to lose
      assert!(!cx.volume(&cx.names(&emptied).home).exists());
  }

  #[tokio::test]
  async fn a_close_the_engine_cannot_answer_is_refused_unless_told_to_discard() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      let n = cx.names(&agent);
      cx.fake.set("exit", "125"); // no container starts: the status cannot be asked
      assert_eq!(refusal(cx.svc.close_agent(agent.id).await), ("undelivered_work".into(), NOT_RUNNING.into()));
      assert!(cx.store.get_agent(agent.id).await.unwrap().unwrap().closed_at.is_none());
      cx.svc.close_agent_with(agent.id, true).await.unwrap();
      assert!(!cx.volume(&n.work).exists() && !cx.volume(&n.home).exists());
  }

  #[tokio::test]
  async fn a_close_while_docker_stops_keeps_the_work() {
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      let n = cx.names(&agent);
      // The creation's ready answer is kept (USABLE_FOR): the close asks no check, and its volume
      // listing is the first call the stopped engine refuses (plan 1 Task 4: every call fails).
      cx.fake.set("state", "not_running");
      assert_eq!(refusal(cx.svc.close_agent(agent.id).await), ("undelivered_work".into(), NOT_RUNNING.into()));
      assert!(cx.store.get_agent(agent.id).await.unwrap().unwrap().closed_at.is_none());
      assert!(cx.volume(&n.work).join(".git").is_dir() && cx.volume(&n.home).is_dir(), "no answer is no \"gone\"");
      cx.svc.close_agent_with(agent.id, true).await.unwrap(); // told to discard: closed; the removal fails and is logged
      assert!(cx.volume(&n.work).exists(), "the stopped engine removed nothing");
      cx.fake.set("state", "ready"); // never "": the fake exits 99 on a state it does not know
      let ids = cx.store.container_agent_ids().await.unwrap();
      assert_eq!(ids.closed, [agent.id]);
      assert_eq!(cx.engine().sweep(&cx.paths.home, &ids).await.unwrap(), Swept { containers: 0, volumes: 2, kept: 0 }, "a closed agent's volumes are the next sweep's");
      assert!(!cx.volume(&n.work).exists() && !cx.volume(&n.home).exists());
  }

  #[tokio::test]
  async fn closing_while_a_turn_runs_is_refused_as_today() {
      // install_claude with FAKE_CLAUDE_SLEEP=3
      let agent = cx.create(&repo, AgentProgram::ClaudeCode).await.unwrap();
      cx.svc.send_message(agent.id, "hello".into()).await.unwrap();
      assert_code(cx.svc.close_agent_with(agent.id, true).await, "turn_in_progress");
      wait_done(&cx, agent.id).await;
  }
  ```
  (`cx.engine()` is `cx.programs.engine().unwrap()`; `UNDELIVERED_WORK` and `NOT_RUNNING` are imported from the server crate; `cx.store.container_agent_ids()` is Task 4b's, `pub` on the store.) In `crates/server/tests/api.rs`, `the_close_takes_an_optional_body`: on its fixture's worktree agents, `POST …/close` with no body answers 204; with `{"discard_undelivered": true}` 204; with `{"discard_undelivered": "yes"}` 400 with the `json_body` refusal; and through the client, `close_agent_discarding` closes a fourth agent. In `crates/core/src/agent.rs`'s tests: `{}` reads as `CloseAgentRequest::default()`.
- [ ] **Step 2: Run them to see them fail** — `cargo test -p smithagents-server --test containers clos`, `--test api close`: they do not compile.
- [ ] **Step 3: Implement.** `close_agent_with`: `let _reservation = self.reserve(id, Slot::Closing)?;`, `let agent = self.open_agent(id).await?;`, then for `is_container(&agent)` the ask: `ready_engine(true, &image)` (`image` from the agent defaults, read once (a new read of `agent_defaults` in this path)) refused, or `agent_volumes` refused (no answer), or `container_status` refused → unless `discard_undelivered`, `ServiceError::Container(ContainerRefusal { code: UndeliveredWork, sentence: <that refusal's sentence> })`; `agent_volumes` answered and the work volume is not among them → nothing to lose; `status.undelivered(agent.delivery.as_ref().map(|d| d.commit.as_str()))` (Decision 13; any value the script could not read counts) → unless `discard_undelivered`, `UndeliveredWork` with `UNDELIVERED_WORK`. Then `store.close_agent`, publish `AgentClosed`, then `remove_container_work(&agent, ready)`: `volume_rm_args(&[work, home])` with the file of the ask's `ready_engine` answer when it was ready (`CALL_TIMEOUT`); when it was not, or the call fails, nothing more runs and `tracing::warn!(agent_id = %agent.id, "could not remove the volumes of a closed container agent")` owes a sweep (the `container_sweep_owed` count in the settings table, decision 178: the next start sweeps them even with `worktree` the default and the engine not wanted; only a full start sweep, one that left nothing, clears it), and `tokio::fs::remove_dir_all(agent_container_dir)` (an error is ignored: a folder left is empty and harmless). The route: `ApiBytes(body)`; an empty body is `CloseAgentRequest::default()`, else `json_body(&body)?`; then `close_agent_with(id, req.discard_undelivered)` through `detached` as today. `discard_agent` matches `ServiceError::Container(r) if r.code == ContainerCode::UndeliveredWork` and logs `tracing::warn!(agent_id = %id, "the agent of a failed start holds work that was not delivered; it stays open")`, never the sentence. The client's `close_agent` stays as it is (no body); `close_agent_discarding` posts `CloseAgentRequest { discard_undelivered: true }`. History clause; `CloseAgentRequest` in `collect_schemas`; `generate`, then `check` exits 0.
- [ ] **Step 4: Run the tests to see them pass**, then `cargo test -p smithagents-server`, `-p smithagents-core`, `-p smithagents-client` and `-p contractgen`.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 6: Commit** — `feat(server): closing a container agent asks its volumes, refuses undelivered work unless told to discard, and removes them`.

### Task 10: The choice reaches New agent and intents

From this task on, a `container` default (or `"isolation": "container"`) makes a container agent through New agent, and an intent's agent takes the runtime's default isolation, except an intent from a branch of this computer (a base branch, or Feedback's), which is always a worktree agent (the design's call 14); a plain repository's agent is a folder agent as today. Plans 1 and 2 merge together, so `main` never has a `container` default that makes anything else.

**Files:**
- Modify: `crates/core/src/agent.rs` (`CreateAgentRequest.isolation`; a serde test)
- Modify: `crates/core/src/lib.rs` (the history line gains `; isolation on a new agent`)
- Modify (generated): the three wire files
- Modify: `crates/server/src/service/agents.rs` (`create_agent_with_program` takes the isolation and decides it; `new_agent_isolation`)
- Modify: `crates/server/src/service/error.rs` (`ServiceError::InvalidIsolation`, 400 `invalid_isolation`, logged as its sentence)
- Modify: `crates/server/src/service/tests.rs` (its three calls of `create_agent_with_program` pass `None`)
- Modify: `crates/server/src/api/repos_agents.rs` (`create_agent` passes `isolation`)
- Modify: `crates/client/src/api/agents.rs` (its three `CreateAgentRequest` literals gain `isolation: None`)
- Modify: `crates/server/src/brief.rs` (`Place`; `CONTAINER_SYSTEM_APPEND`, `DEPENDENCIES_IN_CONTAINER`; `compose` takes a `Place`)
- Modify: `crates/server/src/intents/execution.rs` (`launch_agent`; `intent_isolation`; `container_intent_branch`)
- Modify: `crates/server/tests/brief.rs`, `crates/server/tests/intents.rs`, `crates/server/tests/queue.rs` (every `compose(…, false)` becomes `compose(…, Place::Worktree)`, every `true` `Place::Folder`, a loop over `[false, true]` a loop over `[Place::Worktree, Place::Folder]`; `tests/brief.rs`'s `"in place: {in_place}"` becomes `"in place: {in_place:?}"`, since `Place` has no `Display`)
- Test: `crates/server/tests/containers.rs` (five tests; a sixth when E1 plan 4's `admit_start` is on the branch), `crates/server/tests/api.rs` (one test), `crates/server/tests/brief.rs` (one test), unit tests of `new_agent_isolation`, `intent_isolation` and `container_intent_branch`

**Interfaces:**
- Consumes: plan 1 Task 1's `Isolation`, `INVALID_ISOLATION`, `AgentDefaults.isolation.default`; Task 6's container path behind `create_agent_with` and its `container_from_branch` refusal in `create_agent_from_branch_with`; Task 7's `send_message_with` for a container agent; Task 2's `ProgramService::binding`; `Unusable::for_start`; `IntentError::{ProgramUnavailable, Service}`, `agent_start_error`, `Intent::feedback_origin`, `Repo::is_plain`; `git::branch_name_for_intent`, `BRANCH_SUFFIX_HEX`, `GitError::BranchExists`; `Store::list_agents`. Where E1 plan 4 is on the branch: `admit_start`.
- Produces:
  ```rust
  // crates/core/src/agent.rs — CreateAgentRequest gains:
  /// `folder`, `worktree` or `container`; absent or `null`: a plain repository's agent works in
  /// its folder, one from a `base` in a worktree, any other the runtime's default isolation.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub isolation: Option<Isolation>,

  // crates/server/src/service/agents.rs
  /// Decision 14's rule: `Err(InvalidIsolation)` for `folder` on a repository with source control,
  /// `Err(NeedsSourceControl)` for `worktree` or `container` on a plain one. A stored `folder`
  /// default (plan 1 passes stored values through unchecked) reads as `worktree` on a repository
  /// with source control.
  pub(super) fn new_agent_isolation(asked: Option<Isolation>, plain: bool, from_branch: bool, default: Isolation) -> Result<Isolation, ServiceError>;
  impl AgentService {
      /// As today, with the isolation decided first (`new_agent_isolation`); a container agent's
      /// program is checked by its binding in `create_container_agent`, not by `runnable` (it needs
      /// no program on this computer).
      ///
      /// # Errors
      /// As today; `invalid_isolation`; the container refusals.
      pub async fn create_agent_with_program(&self, repo_id: RepoId, base: Option<&str>, program: Option<AgentProgram>, isolation: Option<Isolation>) -> Result<Agent, ServiceError>;
  }

  // crates/server/src/brief.rs
  /// Where the intent's agent works; the sandbox plan adds its own (Decision 18).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Place { Folder, Worktree, Container }
  /// The system-prompt append of an agent in a container.
  pub const CONTAINER_SYSTEM_APPEND: &str = "Work only in this folder, /work, a clone of the repository made for you. Satisfy every acceptance criterion in the intent you are given. Commit your work on the current branch. Do not push and do not open a pull request: you have no credential for either, and the owner delivers your branch when you are done. When you are done, say what you changed.";
  /// Follows the "Depends on" section of an intent whose agent works in a container.
  pub const DEPENDENCIES_IN_CONTAINER: &str = "This folder is a clone of the repository's default branch as it was when you started. The work of these dependencies is here only if it was merged before then.";
  pub fn compose(intent: &Intent, deps: &[DepSummary], place: Place) -> Brief;

  // crates/server/src/intents/execution.rs
  /// The isolation of an intent's agent: a plain repository's works in its folder; one from a branch
  /// of this computer (a base branch, or a feedback intent) in a worktree; any other as `default`,
  /// a stored `folder` default reading as `worktree`.
  pub(super) fn intent_isolation(plain: bool, from_local_branch: bool, default: Isolation) -> Isolation;
  /// A container intent agent's branch, by `launch_agent`'s own rule for a taken branch (Decision
  /// 25): `intent/<slug>` when no agent row of the repository (open or closed) holds it, else
  /// `intent/<slug>-<the intent id's first BRANCH_SUFFIX_HEX hex>`; when both are held, the
  /// `GitError::BranchExists` a host start meets on its second try.
  pub(super) fn container_intent_branch(slug: &str, intent: IntentId, held: &[&str]) -> Result<String, GitError>;
  ```

- [ ] **Step 1: Write the failing unit tests.** `new_agent_isolation` in `service/agents.rs`, one row each:

  | asked | plain | from a branch | default | answer |
  |---|---|---|---|---|
  | None | true | false | Container | Folder |
  | None | false | false | Container | Container |
  | None | false | true | Container | Worktree |
  | None | false | false | Worktree | Worktree |
  | None | false | false | Folder (stored by hand) | Worktree |
  | Some(Folder) | true | false | Container | Folder |
  | Some(Folder) | false | false | Worktree | `invalid_isolation` |
  | Some(Worktree) | false | false | Container | Worktree |
  | Some(Worktree) | true | false | Worktree | `needs_source_control` |
  | Some(Container) | true | false | Worktree | `needs_source_control` |
  | Some(Container) | false | false | Worktree | Container |
  | Some(Container) | false | true | Worktree | Container (Task 6 refuses it `container_from_branch`) |

  `intent_isolation`: `(true, false, Container)` Folder; `(false, true, Container)` Worktree; `(false, false, Container)` Container; `(false, false, Worktree)` Worktree; `(false, false, Folder)` Worktree. `container_intent_branch("fix-login", id, &[])` is `intent/fix-login`; with `["intent/fix-login"]` it is `intent/fix-login-<6 hex>`; with both, `Err(BranchExists("intent/fix-login-<6 hex>"))`. In `crates/server/tests/brief.rs`, `a_container_agent_s_brief_says_it_works_on_a_clone_and_does_not_push`: `compose(&fixture(), &deps, Place::Container)` has `system_append == CONTAINER_SYSTEM_APPEND` and a first message ending `"## Depends on\n\n- Auth core (auth-core): Tokens are checked.\n\n{DEPENDENCIES_IN_CONTAINER}"`, and is the worktree brief's first message with `REBASE_ON_DEPENDENCIES` replaced by `DEPENDENCIES_IN_CONTAINER` (as the folder test reads it); the two constants are the design's texts, written out in the test. In `crates/core/src/agent.rs`'s tests: a request without `isolation` reads `None` and writes no `isolation` key.
- [ ] **Step 2: Write the failing tests of New agent** in `crates/server/tests/containers.rs`:
  ```rust
  #[tokio::test]
  async fn new_agent_under_a_container_default_makes_a_container_agent() {
      let cx = container_fixture().await;
      let repo = cx.repo(Remote::Https).await;
      cx.set_default_isolation(Isolation::Container).await;
      // No claude on this computer (the fixture's program service finds none): a container agent needs none.
      let agent = cx.svc.create_agent_with_program(repo.id, None, None, None).await.unwrap();
      assert_eq!(agent.isolation, Isolation::Container);
      assert!(cx.volume(&cx.names(&agent).work).join(".git").is_dir());
      let from_branch = cx.svc.create_agent_with_program(repo.id, Some("main"), None, None).await;
      assert_code(from_branch, "program_unavailable"); // a worktree agent runs claude here: the host check, as today
      assert_code(cx.svc.create_agent_with_program(repo.id, Some("main"), None, Some(Isolation::Container)).await, "container_from_branch");
      let plain = cx.plain_repo().await;
      assert_code(cx.svc.create_agent_with_program(plain.id, None, None, Some(Isolation::Container)).await, "needs_source_control");
      assert_eq!(refusal(cx.svc.create_agent_with_program(repo.id, None, None, Some(Isolation::Folder)).await), ("invalid_isolation".into(), INVALID_ISOLATION.into()));
  }

  #[tokio::test]
  async fn new_agent_under_a_worktree_default_is_a_worktree_agent_and_runs_no_docker() {
      let cx = container_fixture_with_claude().await; // the fixture, with fake-claude found on this computer
      let repo = cx.repo(Remote::Https).await;
      let agent = cx.svc.create_agent_with_program(repo.id, None, None, None).await.unwrap();
      assert_eq!(agent.isolation, Isolation::Worktree);
      assert!(cx.fake.calls().is_empty());
      assert_eq!(cx.svc.create_agent_with_program(repo.id, None, None, Some(Isolation::Container)).await.unwrap().isolation, Isolation::Container);
  }
  ```
  (`set_default_isolation` saves the agent defaults with that isolation as plan 1's `engine_over` does; `container_fixture_with_claude` gives the fixture's program service a `CommandFinder` that finds the tree's `fake-claude` as `tests/queue.rs`' `program_manager` does, after adding the guard line of Task 3.) In `crates/server/tests/api.rs`, `new_agent_takes_an_isolation`: `POST /v1/agents` with `"isolation": "folder"` on its fixture's repository answers 400 `invalid_isolation` with `INVALID_ISOLATION`; `"isolation": "sideways"` 400 (the `json_body` refusal); `"isolation": "worktree"` 200 with `"isolation": "worktree"`.
- [ ] **Step 3: Write the failing tests of an intent's start** in `crates/server/tests/containers.rs` (the fixture gains `intents: IntentService`, built as `tests/intents.rs` builds one over the fixture's agent service; `cx.intent(repo, slug, base_branch)` inserts a `Complete` intent as `tests/queue.rs`' `insert_on` does; each test calls `cx.fake.install_claude` with `FAKE_CLAUDE_FIXTURE` first, as Task 7's do):
  ```rust
  #[tokio::test]
  async fn an_intent_under_a_container_default_starts_a_container_agent() {
      cx.set_default_isolation(Isolation::Container).await;
      let x = cx.intent(&repo, "fix-login", None).await;
      let sent = cx.intents.start(x.id).await.unwrap();
      let agent = cx.store.get_agent(sent.agent_id.unwrap()).await.unwrap().unwrap();
      assert_eq!((agent.isolation, agent.branch.as_deref()), (Isolation::Container, Some("intent/fix-login")));
      assert_eq!(cx.store.agent_system_prompt_append(agent.id).await.unwrap().as_deref(), Some(CONTAINER_SYSTEM_APPEND));
      assert_eq!(wait_done(&cx, agent.id).await, AgentState::Done); // its first turn ran in the container
      assert!(cx.fake.calls().iter().any(|c| name_of(c) == Some(cx.names(&agent).turn.as_str())));
      // A re-run's case: a closed row already holds `intent/<slug>` (an earlier agent of the
      // intent, whose push may be on the remote): the suffix, so this push never meets that one.
      let y = cx.intent(&repo, "fix-auth", None).await;
      let held = cx.svc.create_agent_with(repo.id, CreateAgentOptions { branch: Some("intent/fix-auth".into()), isolation: Isolation::Container, ..Default::default() }).await.unwrap();
      cx.svc.close_agent_with(held.id, true).await.unwrap();
      let second = cx.store.get_agent(cx.intents.start(y.id).await.unwrap().agent_id.unwrap()).await.unwrap().unwrap();
      let hex = y.id.0.simple().to_string();
      assert_eq!(second.branch.as_deref(), Some(format!("intent/fix-auth-{}", &hex[..6]).as_str()));
  }

  #[tokio::test]
  async fn an_intent_from_a_local_branch_is_a_worktree_under_a_container_default() {
      let cx = container_fixture_with_claude().await;
      cx.set_default_isolation(Isolation::Container).await;
      git(&repo.path, &["branch", "feature/base"]);
      let x = cx.intent(&repo, "from-branch", Some("feature/base")).await;
      let agent = cx.store.get_agent(cx.intents.start(x.id).await.unwrap().agent_id.unwrap()).await.unwrap().unwrap();
      assert_eq!(agent.isolation, Isolation::Worktree);
      assert!(!cx.fake.calls().iter().any(|c| c.args.first().map(String::as_str) == Some("run")));
  }

  #[tokio::test]
  async fn a_container_refusal_is_the_intent_s_start_error_and_never_a_worktree() {
      cx.set_default_isolation(Isolation::Container).await;
      let ssh = cx.repo(Remote::Ssh).await;
      let x = cx.intent(&ssh, "no-https", None).await;
      cx.intents.start(x.id).await.unwrap_err();
      let after = cx.intents.get(x.id).await.unwrap();
      assert_eq!(after.state, IntentState::Complete);
      assert_eq!(after.last_start_error.as_deref(), Some(format!("could not start the agent: {}", "A container pushes over HTTPS with a token. This repository's remote is not an https address; change the remote or use a worktree.").as_str()));
      assert!(cx.store.list_agents(true).await.unwrap().is_empty());
  }
  ```
- [ ] **Step 4: Run them to see them fail** — `cargo test -p smithagents-server --lib service::agents intents::execution`, `--test containers new_agent intent`, `--test brief`, `--test api new_agent_takes`: they do not compile.
- [ ] **Step 5: Implement New agent.** `create_agent_with_program`: read the repository (`RepoNotFound`) and the agent defaults once (the program's default and the isolation's); `new_agent_isolation(isolation, repo.is_plain(), base.is_some(), defaults.isolation.default)?`; when it is not `Container`, the program check by `runnable` as today; then `CreateAgentOptions { program, isolation: if container { Isolation::Container } else { Isolation::Worktree }, .. }` (a folder or worktree agent is decided by `create_agent_at` as plan 1 Task 2 made it) and the two calls as today. `ServiceError::InvalidIsolation`: `#[error("{INVALID_ISOLATION}")]`, `status_and_code` 400 `invalid_isolation`. The route passes `isolation` from the request.
- [ ] **Step 6: Implement an intent's start.** `compose`: the "Depends on" arm is `Place::Folder` → `DEPENDENCIES_IN_PLACE`, `Place::Container` → `DEPENDENCIES_IN_CONTAINER`, an idea intent → the section alone, else `REBASE_ON_DEPENDENCIES`; the append is `Folder` → `PLAIN_SYSTEM_APPEND`, `Container` → `CONTAINER_SYSTEM_APPEND`, an idea → `IDEA_SYSTEM_APPEND`, else `SYSTEM_APPEND` (an idea intent is a feedback one, never in a container). `launch_agent`: after the plain-folder refusal, `let isolation = intent_isolation(in_place, intent.base_branch.is_some() || intent.feedback_origin().is_some(), defaults.isolation.default)` (the defaults read once, with the program's), and `place` follows the isolation decided (`Folder`, `Worktree` or `Container`), never the default; the program check is `programs.binding(program)` for a container agent (`IntentError::ProgramUnavailable(unusable.for_start())`) and `runnable` otherwise, as today; `compose(…, place)`; `CreateAgentOptions { isolation, … }` (`Isolation::Container`, else `Isolation::Worktree`, the folder case decided by `create_agent_at`). A container agent's branch is `container_intent_branch(&intent.slug, intent.id, &held)`, `held` the branches of `store.list_agents(true)`'s rows of this repository: no host branch exists for a container agent, so git's `BranchExists` never fires and the rule is asked of the rows instead (Decision 25). A container agent's refusal is the start error through `IntentError::Service`, its sentence unchanged; nothing retries it as a worktree. **When E1 plan 4's `admit_start` is on the branch** (S21 of the pre-flight): the container path calls it right after the binding, as the host path calls it after `runnable`, and a sixth test, `a_held_program_refuses_an_intent_s_container_start`, holds Claude Code as E1's tests do and asserts the start error E1 gives, no agent and no `docker` call; when it is not, "After the last task" carries this. History clause; `generate`, then `check` exits 0 (no new schema: `CreateAgentRequest` gains a member). The update of the three test files is mechanical.
- [ ] **Step 7: Run the tests to see them pass**, then `cargo test -p smithagents-server`, `-p smithagents-core`, `-p smithagents-client` and `-p contractgen`.
- [ ] **Step 8: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean.
- [ ] **Step 9: Commit** — `feat(server): New agent and an intent's start take the isolation chosen, and a container default makes a container agent`.

### Task 11: The daemon's process: no `docker` before it is wanted, secrets by name end to end, the stop and the crash

**Files:**
- Test: `crates/smithagentsd/tests/daemon_process.rs` (four tests and their helper)
- Modify: nothing outside the tests unless a test finds a fault (then the fix is this task's, named in its commit)

**Interfaces:**
- Consumes: plan 1 Task 9's way of starting a daemon over a fake engine (`--docker-bin`, the guard set in the daemon's whole environment) and `want_containers`; Task 3's `FakeDocker::install_claude`; Tasks 4a to 10 through the daemon's routes; plan 1 Task 4's fake, whose `rm -f NAME` ends the named container's whole process group; `Daemon::{spawn_with_env, spawn_in_env, wait_for_lockfile, stop_for_its_whole_log, log_text, pid}`, `HELLO_TURN`, `PATIENCE`; the client's `add_repo`, `create_agent_with`, `send_message`, `get_agent`, `messages`, `deliver_agent`, `close_agent_discarding`.
- Produces: nothing outside the tests.

- [ ] **Step 1: The helpers.** `container_setup(tmp: &Path, claude_env: &[(&str, &str)]) -> ContainerSetup { home, alpha, fake }` makes a `FakeDocker::new(&tmp.join("engine"))` with `images` holding `smithagents-agent:1` and `remotes` mapping `https://example.invalid/octo/alpha.git` to a bare repository `<tmp>/remote.git` (`git init --bare -b main`, `main` pushed to it from `<tmp>/alpha` by path); `fake.install_claude(claude_env)`; `secrets.toml` (mode 0600, in a home of mode 0700) holding `[agent_env] CLAUDE_CODE_OAUTH_TOKEN = { command = ["sh", "-c", "cat '<tmp>/oauth'"] }` and `[container_git] token = { command = ["sh", "-c", "cat '<tmp>/push'"] }`, the values `sa-oauth-4e1d77` and `sa-push-61c0aa` written to those files; `alpha` is `<tmp>/alpha`, a git repository (`user.name`/`user.email` set locally) whose `origin` is the https address. `start_container_daemon(tmp, name, setup) -> (Daemon, Client)` starts a daemon on `setup.home` as plan 1's Task 9 starts one (its whole environment built by the test, the guard in it), with `--docker-bin <fake file>` and `--claude-bin` the tree's fake-claude (the host program is never run for a container turn; the flag keeps the plugin usable), logging to `<tmp>/<name>.log`, and waits for its lockfile. A second call with another name starts a second daemon on the same home.
- [ ] **Step 2: Write the tests.**
  ```rust
  #[tokio::test]
  async fn a_daemon_runs_no_docker_until_a_container_agent_is_wanted() {
      let setup = container_setup(tmp.path(), &[("FAKE_CLAUDE_FIXTURE", HELLO_TURN)]);
      let (mut daemon, client) = start_container_daemon(tmp.path(), "daemon", &setup).await; // the default stays worktree
      let (fake, alpha) = (&setup.fake, &setup.alpha);
      let repo = client.add_repo(&alpha, AddSourceControl::Git).await.unwrap();
      let agent = client.create_agent(repo.id).await.unwrap();
      client.send_message(agent.id, "hello").await.unwrap();
      wait_idle(&client, agent.id).await;
      client.programs().await.unwrap();
      assert!(fake.calls().is_empty(), "{:?}", fake.calls());
      daemon.stop_for_its_whole_log().await;
      assert!(fake.calls().is_empty(), "the stop ran docker: {:?}", fake.calls());
  }

  #[tokio::test]
  async fn a_container_agent_s_secrets_are_in_no_argument_log_or_answer() {
      // container_setup with HELLO_TURN, FAKE_CLAUDE_ENV_VALUES=CLAUDE_CODE_OAUTH_TOKEN and its file <tmp>/given; one daemon.
      want_containers(&client).await;
      let repo = client.add_repo(&alpha, AddSourceControl::Git).await.unwrap();
      let agent = client.create_agent(repo.id).await.unwrap();
      assert_eq!(agent.isolation, Isolation::Container);
      client.send_message(agent.id, "hello").await.unwrap();
      wait_idle(&client, agent.id).await;
      assert!(std::fs::read_to_string(tmp.path().join("given")).unwrap().contains("sa-oauth-4e1d77"), "the sign-in reached claude inside");
      commit_in_volume(&fake, &agent, "one.txt");
      let delivered = client.deliver_agent(agent.id).await.unwrap();
      let messages = client.messages(agent.id, 0).await.unwrap();
      client.close_agent_discarding(agent.id).await.unwrap();
      let log = daemon.stop_for_its_whole_log().await;
      let seen = [log.clone(), std::fs::read_to_string(fake.dir().join("calls.log")).unwrap(), format!("{delivered:?}"), format!("{messages:?}"), serde_json::to_string(&delivered).unwrap()].concat();
      for value in ["sa-oauth-4e1d77", "sa-push-61c0aa"] { assert!(!seen.contains(value), "{value} was seen"); }
      // Every daemon logs its home at start (`main`'s line, unchanged by this plan): the paths this
      // part could log are asserted one by one, never the test's whole folder.
      let paths = [fake.dir().to_path_buf(), tmp.path().join("remote.git"), setup.alpha.clone(), tmp.path().join("oauth"), tmp.path().join("push"), setup.home.join("secrets.toml")];
      for path in &paths { let path = path.to_str().unwrap(); assert!(!log.contains(path), "the log holds {path}"); }
      for text in ["[container_git]", "sa-oauth", "sa-push"] { assert!(!log.contains(text), "the log holds {text}"); }
  }

  #[tokio::test]
  async fn stopping_the_daemon_removes_a_running_container() {
      // container_setup with FAKE_CLAUDE_SLEEP=60 and FAKE_CLAUDE_PID_FILE=<tmp>/claude.pid; one daemon; want_containers.
      let agent = client.create_agent(repo.id).await.unwrap();
      client.send_message(agent.id, "hello").await.unwrap();
      let turn = format!("sa-{}", &agent.id.0.simple().to_string()[..12]);
      let group = read_pid(&fake.dir().join(format!("containers/{turn}/pid"))).await; // the container's group leader (plan 1 Task 4)
      read_pid(&tmp.path().join("claude.pid")).await; // claude runs inside it
      daemon.stop_for_its_whole_log().await;
      assert!(fake.calls().iter().any(|c| c.args == ["rm", "-f", turn.as_str()]));
      assert!(!fake.dir().join(format!("containers/{turn}")).exists());
      wait_until_group_gone(group, PATIENCE).await; // claude and its sleep, every process of the container
  }

  #[tokio::test]
  async fn a_restarted_daemon_sweeps_what_a_crash_left() {
      // container_setup with FAKE_CLAUDE_SLEEP=60 and FAKE_CLAUDE_PID_FILE; one daemon; want_containers.
      let agent = client.create_agent(repo.id).await.unwrap();
      client.send_message(agent.id, "hello").await.unwrap();
      let turn = format!("sa-{}", &agent.id.0.simple().to_string()[..12]);
      let group = read_pid(&fake.dir().join(format!("containers/{turn}/pid"))).await;
      read_pid(&tmp.path().join("claude.pid")).await;
      daemon.kill_and_wait(); // SIGKILL: no stop path runs; the container is left, as with the real engine
      assert!(fake.dir().join(format!("containers/{turn}")).exists());
      let (mut again, client) = start_container_daemon(tmp.path(), "again", &setup).await;
      wait_until(|| fake.calls().iter().any(|c| c.args == ["rm", "-f", turn.as_str()]), PATIENCE).await;
      wait_until_group_gone(group, PATIENCE).await; // no process of the container is left
      assert_eq!(client.get_agent(agent.id).await.unwrap().state, AgentState::Dead);
      for v in [format!("{turn}-work"), format!("{turn}-home")] { assert!(fake.dir().join("volumes").join(&v).is_dir(), "{v} of an open agent was removed"); }
      let log = again.stop_for_its_whole_log().await;
      assert!(log.lines().any(|l| l.contains("container sweep finished") && l.contains("containers=1") && l.contains("volumes=0") && l.contains("kept=0")), "{log}");
  }
  ```
  (`wait_idle` waits, within `PATIENCE`, until `client.messages(id, 0)` lists an assistant message and the agent's state is neither `Working` nor `Quiet`: a new agent's `Idle` before its turn starts must not end the wait; `commit_in_volume` commits a file in `<fake dir>/volumes/<turn>-work` with `git`; `read_pid` waits for the file and parses it; `kill_and_wait` sends `SIGKILL` to the daemon this test started and waits for it; `wait_until_group_gone(pgid, within)` polls `rustix::process::test_kill_process_group` (no `kill` process started) until it fails, so no process of the group is left (a zombie reaped by its parent); `wait_until` is the file's own or `smithagents_test_support`'s. Every helper of this file fails with `unwrap_or_else(|e| panic!(…))`.)
- [ ] **Step 3: Run them** — `cargo test -p smithagentsd --test daemon_process container sweeps no_docker`: they pass on what Tasks 1 to 10 built. A failure is a fault of an earlier task: fix it here, with a test at the level of the fault, and say so in the commit's body.
- [ ] **Step 4: Break it on purpose, the safe way.** With the stop path's `remove_in_flight` call taken out of `run()` and `ContainerGuard`'s `Drop` made to do nothing (local edits, not committed), `stopping_the_daemon_removes_a_running_container` fails on the `rm -f` call. Undo both edits. (Never by removing `--docker-bin` or the guard: Global Constraints.)
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean, and no test daemon or `sleep` of a fake left running (every container these tests start ends by `rm -f` of its group: the stop path, the sweep, or the close).
- [ ] **Step 6: Commit** — `test(smithagentsd): a container agent end to end: no docker before it is wanted, its secrets by name, and its container removed at stop and after a crash`.

## After the last task

- The design's "Real runs" are the owner's or the coordinator's, never a test's (the coordinator's reply lists them): the built image is plan 3's, so until then a real run names an image of the owner's that holds `git` and `claude` (Decision 3).
- Plan 3 (the image, the app and the guides) takes from here: `DeliverAnswer`, `CloseAgentRequest`, `CreateAgentRequest.isolation`, the codes of `ContainerCode` and their sentences (every one re-exported from `smithagents_server::service`), `SecretsOverview.container_git`, the client's `deliver_agent` and `close_agent_discarding`, and `ContainerEngine::after_sweep` for its build route. For plan 3's brief: the image's `/work` must be owned by uid 1000 (a new volume copies the image's folder), or the setup's clone into `.`, the status and the push's fetch all fail; and its guide says how to list and remove by hand the volumes the sweep keeps (`docker volume ls --filter label=smithagents.home=<h>`: a volume of no agent row, which a crash during a creation leaves, is never removed by the daemon: Decision 23). Its `[container_git]` section names `host` too (a host name only, default `github.com`) and why: the token is offered to that one host, since the remote it would follow is read from a repository an agent may share and change (decision 177).
- **E1's hold on the container paths (S21 of the pre-flight; a line of the roadmap's ledger).** If E1 plan 4's `ProgramService::admit` was not on the branch when Tasks 7 and 10 were built, whichever of B4 (plans 1 and 2) and E1 plan 4 merges into `main` second adds it: `admit(program, Use::Message)` on `send_message`'s container path, right after the binding (Task 7's place); `admit_start` before `launch_agent`'s container path (Task 10's place); a test of each (a held program refuses a container agent's message, and an intent's container start, with nothing kept and no `docker` call); and `main.rs` chains `with_holds(…).await?` before `.with_engine(…)` on the one `ProgramService`. When Tasks 7 and 10 wrote them, this step is done. The same holds for Task 7's `NotCounted` reading of a container that cannot start (N6 of E1's whole-branch review): if `RunWatch` was not on the branch when Task 7 was built, the second merge adds it, with its test.
- agy in a container is on the roadmap's fix list (rulings 1, D1): one arm of `Programs::run_turn`'s container match, one of the program check, agy's package in plan 3's image, after E1's agy adapter is on `main`.
- The sandbox plans take: `TurnPlace`, `brief::Place`, `is_container`, `close_agent_with`'s `discard_undelivered` and the code `undelivered_work` (Decision 18).
- Plans 1 and 2 merge into `main` together; `PROTOCOL` is plan 1's number, its history line extended here by Tasks 5, 8, 9 and 10. After `main` is merged into the branch, count `collect_schemas`' length again and generate the wire files again.
