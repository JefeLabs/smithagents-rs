# The Isolation Record and the Container Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-06.** Written against `main` at `0a279a0`; not built. Committed and built on the branch `feat/agent-isolation` (after `main` is merged into it), in the worktree `.worktrees/agent-isolation`; it is merged into `main` only together with plan 2, never on its own (Decision 5). Nine tasks. The first of the three plans of part B4, "agent isolation: folder, worktree or container" (item 1 of the design's "Suggested split into plans"). Plan 2 (the container agent in the daemon) and plan 3 (the image, the app and the guides) build on it. The sandbox design (`docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md`, decision 146) builds on it too and is not planned here; Decision 6 says what room is left for it.

**Goal:** Every agent says how it is isolated (`folder`, `worktree`, later `container`) and what was last delivered; the agent defaults keep the isolation a new agent gets and the container settings, validated; and the daemon can tell, on request and without ever running `docker` when nothing needs it, whether a usable container engine and image are on its runtime, in `container_engine` of the programs status.

**Architecture:** The wire types are core's: `Isolation` and `Delivery` in `crates/core/src/agent.rs`, `IsolationSettings` and `ContainerSettings` in `crates/core/src/intent.rs` (beside `AgentDefaults`, which gains `isolation`), `ContainerEngineStatus` and its states in `crates/core/src/program.rs` (beside `ProgramsStatus`, which gains `container_engine`). The state database gains two columns (`0015_isolation.sql`); the store reads and writes them and answers `has_open_container_agent`. `PUT /v1/settings/agent-defaults` takes an optional `isolation` as decision 119 took `program`. The daemon's side of the engine is a new module `crate::engine` (`crates/server/src/engine/`): `lookup` (which file is `docker`: the flag, else a `CommandFinder` over the engine's folders, under the guard the flag only; runs nothing), `check` (runs `docker version` and `docker image inspect` with `ENGINE_ENV_ALLOWLIST` only, reads the answer, gives the state and its sentence) and the service `ContainerEngine` (keeps the answer, runs only when a container agent exists or `container` is the default). `ProgramService` carries it (`with_engine`), so `GET /v1/programs`, `POST /v1/programs/check` and `programs_updated` carry it with no new route or event. The daemon gains `--docker-bin` and the guard `SMITHAGENTS_NO_ENGINE_LOOKUP`, set to `1` for everything cargo runs. Tests drive a guarded stand-in, `crates/server/tests/bin/fake-docker`, through `smithagents_test_support::FakeDocker`.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, schemars (core's `schema` feature), tracing; POSIX `sh` for the stand-in; `tools/contractgen` for the generated wire files. No new crate in the Cargo workspace: `serde_json` (already a workspace dependency) becomes a dependency of `tools/test-support` (Task 3).

**Spec:** `docs/superpowers/specs/2026-12-03-agent-isolation-design.md` (on `feat/agent-isolation`, this plan's own branch). Read "The design" (the three strategies, "Where the choice is kept", "The agent record", "The container engine", "The image"), "How it is tested", "Compatibility", "After the cleanup of 2026-12-05", "Suggested split into plans" item 1, "Left to the builder" and "Calls made for the owner" before any task. Every rule below comes from them unless "Decisions made while planning" says otherwise. Read also, of `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md`, "Where the choice is kept" and "Compatibility" (for what this plan must not close off; nothing of it is built here).

## Global Constraints

**Carried from the brief, word for word**

- **No test, check or step runs the real `docker`** (nor `claude`, `agy`, `codex`, `mise`, `gh`, `ssh`): tests use a `fake-docker` stand-in through `--docker-bin`; under cargo the lookup's guard variable is set by `.cargo/config.toml` (the task that adds the guard adds it there); never clear a guard, never drop a flag to "prove" one.
- **A stand-in is a guarded script, warmed only through the shared `warm`** (rules.md, from `main` `67186ff`): `fake-docker` starts with `#!` and has its guard line (holding `STAND_IN_WARM_UP` and `exit`) in its first five lines; a test that warms it calls `smithagents_test_support::warm`.
- **The daemon never runs `docker` before a container agent exists or `container` is the default isolation** (as the design says): a daemon with neither never runs it, not at start, not to check.
  *The coordinator's ruling (c) on this rule:* `ContainerEngine::ready` (Task 7) runs `docker` whether or not the engine is wanted, and that is not a breach: plan 2 calls it only while it makes the first container agent of a daemon's run (that agent is being made, not yet stored), which is the design's own trigger, "before the first container of a daemon's run". Nothing in this plan's daemon calls `ready`; only Task 7's test `ready_uses_an_answer_while_it_is_young_and_checks_again_after` does, over the stand-in. Every other path (the daemon's start, a read of the status, Check) keeps this rule as written.
- **The daemon's log** never holds a path, an engine's printed text beyond the design's readings, a secret's value or text from `secrets.toml`; a new `Debug` follows that.
- **A migration file is immutable once committed.**
- Sentences keep the vocabulary (the vocabulary tests read the daemon's sentences); every sentence a person reads is the design's, or one the plan's decisions write. A Workspace never "runs on" a machine; where agents run is a runtime.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Agents that build this never install system software (no Docker install) and never run a global `rustup update`.
- Lints: the six counted lints (`unwrap_used`, `expect_used`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`, `cast_possible_wrap`) on new code; the branch's count never rises above `main`'s (2947 at `0a279a0`).

**Added by this plan**

- **What may run.** The only engine a test or a daemon of a test ever runs is a copy of `crates/server/tests/bin/fake-docker` made by `smithagents_test_support::FakeDocker::new` (a folder of the test's own temporary directory) and given by `--docker-bin` or by `EngineLookup` with the copy's folder as its only folder. A `docker` canary a test writes (Task 9) is never run: its run would leave a file, and the test fails if the file appears. Never run a real `claude`, `agy`, `codex`, `mise`, `gh`, `work` or `ssh`, not even `--version`; a daemon a test starts gets `--claude-bin` at the tree's fake-claude, as `Daemon::spawn` gives it.
- **The guard.** `SMITHAGENTS_NO_ENGINE_LOOKUP`: exactly `1` guards (unset, `0`, empty and anything else do not). Under it only `--docker-bin` counts: the lookup finds nothing and the engine's state is `guarded` (Task 8). Every place that clears an environment and starts a daemon sets it beside the two switches it already sets (Task 8 names them).
- **Never at start, never for nothing.** The engine is wanted when an open agent (`closed_at IS NULL`) has `isolation = 'container'` or the stored default is `container`. Not wanted: `GET /v1/programs` and `POST /v1/programs/check` run nothing for it and show `unknown`. Wanted: a read still runs nothing (it shows the answer held, else `unknown`); `POST /v1/programs/check` runs it. Nothing runs it at the daemon's start in this plan (Decision 9). The one exception is `ContainerEngine::ready`, plan 2's call for the first container agent as it is made, which runs whether wanted or not (ruling (c), under the rule above; Decision 9).
- **The engine's environment** is exactly the names of `ENGINE_ENV_ALLOWLIST` and the plugin host's `PLATFORM_ENV_ALLOWLIST`, each when the daemon has it (Task 6). The engine's standard error is never read; at most 4 KiB of its standard output is; it gets no standard input; it runs in a process group of its own, killed when its time (10 s) is up.
- **The log.** A check logs one line, at `info` when its state word differs from the last check's and at `debug` otherwise: `container engine checked` with the field `state` (the word, as on the wire). Never the version, a path, an image name, a sentence or anything the engine printed. The guard's line at start names no path. `EngineLookup`, `EngineFile`, `EngineAnswer`, `ReadyEngine` and `ContainerEngine` have a hand-written `Debug` that prints no path; so does `ContainerEngineStatus`, which prints `path` and `sentence` as `Some(..)`/`None` (the `file_unusable` sentence names the file), and `EngineAnswer` prints its status through it.
- **Words.** `crates/server/tests/vocabulary.rs` fails on the word "Workspace", in any case, anywhere in `crates/server/src` and `crates/core/src` (comments too). The daemon speaks of "this runtime" and "the daemon". Design sentences are quoted exactly; the product is SmithAgents; the engine is "the container engine" and its program `docker`.
- **Tests.** No helper in a `tests/` file, and no code in `tools/test-support/src` outside `#[cfg(test)]`, calls `unwrap` or `expect`: it returns a `Result`, or uses `unwrap_or_else(|e| panic!("…: {e}"))` (the gate's `--force-warn` overrides any `allow`, and `clippy.toml`'s allow-in-tests covers only `#[test]` functions and `#[cfg(test)]` modules). No test clears its own process's environment or sets a variable of it (`std::env::set_var`): a test hands a child its variables (`Command::env`, `env_remove`) or hands a function a snapshot. No new source file holds `env_clear(` (the test `every_cleared_environment_keeps_both_switches` fails for one that is not in its list); the engine's environment is built in `crates/server/src/child_env.rs`, which is in that list.
- **Lints.** No `unwrap` or `expect` outside tests (a poisoned lock is taken with `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` that returns a `Result` has a `# Errors` section in its doc; no function, tests included, is over about 100 lines after `rustfmt` (the tests most at risk are `the_engine_s_answers_and_their_states`, `a_database_from_before_0015_reads_its_agents_as_folder_and_worktree` and Task 9's `a_daemon_given_docker_bin_checks_the_engine_with_its_own_variables_only`: split them into named helpers or two tests when they grow past it); no `as` cast that can wrap. No `allow` or `expect` attribute of these lints: the gate passes them with `--force-warn`, which overrides any attribute. Adding lines to a function already over the limit on `main` (the daemon's `run()`) does not raise the count; a new one does.
- **Unsafe** stays forbidden.

**The wire**

- `PROTOCOL` (`crates/core/src/lib.rs`, 9 on `main`) is raised **once**, in Task 1, to **the number on `main` when Task 1 is built, plus one, which the coordinator sets again after each merge of `main` into the branch**; Tasks 2 and 7 extend the same history line and never raise it again. The history line: `N: agent isolation: the agent defaults' isolation` (Task 1), then `; an agent's isolation and delivery` (Task 2), then `; container_engine in the programs status` (Task 7). Plans 1 and 2 merge into `main` together (ruling (a)), so `PROTOCOL` rises once for both: plan 2 extends this line and does not raise the number again.
- A task that changes the wire (Tasks 1, 2 and 7) adds its types to `collect_schemas` in `tools/contractgen/src/lib.rs` in name order (the array's length is in its type, 69 on `0a279a0`: count again after any merge of `main`, never before), runs `cargo run -p contractgen -- generate`, sees `cargo run -p contractgen -- check` exit 0, and commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) with the task. `WIRE_SCHEMA_HASH` follows from `crates/core/build.rs`. Never edit a generated file by hand; never run `node`. On a merge conflict in one, take either side and generate again.
- Every new wire type derives `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`; a `DateTime<Utc>` field uses `schemars(schema_with = "crate::schema_helpers::date_time")`. A new member of an existing type is `#[serde(default)]`, so a record from before it reads. No new type is `deny_unknown_fields`.

**Names, limits and texts (from the design)**

- `Isolation`: `folder`, `worktree` (the default), `container`. `Delivery`: `{"commit", "branch", "remote", "at"}`; an agent's `delivery` is `null` until plan 2 delivers.
- `IsolationSettings { default: Isolation (worktree), container: ContainerSettings }`; `ContainerSettings { image: null, memory_mb: 4096 (512 to 65536), cpus: 2.0 (0.5 to 64, in steps of 0.5) }`. An image is refused when it is longer than 255 bytes, starts with `-`, or holds a character outside `A-Z a-z 0-9 . _ / : @ -` (and when it is empty: Decision 4).
- 400 `invalid_isolation_settings`: `The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag.` (Decision 4 on the backticks.)
- 400 `invalid_isolation`: `A folder is for a repository without source control.`
- The migration: `crates/server/migrations/0015_isolation.sql`, exactly the design's three statements.
- The flag `--docker-bin <path>`; `WRAPPER_FLAGS` in `crates/smithagentsd/src/remote_ops.rs` becomes six long.
- The lookup's folders, in order: the daemon's `PATH`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.docker/bin`; no mise shims folder.
- The checks: `docker version --format '{{.Server.Version}}'` (the arguments `version`, `--format`, `{{.Server.Version}}`), then, when ready, `docker image inspect --format '{{.Id}}' NAME` (`image`, `inspect`, `--format`, `{{.Id}}`, NAME). The floor is 20.10. Each runs at most 10 seconds.
- The image SmithAgents builds is `smithagents-agent:1` (`<n>` is 1 until plan 3's Dockerfile raises it).
- `ENGINE_ENV_ALLOWLIST`: `PATH`, `HOME`, `USER`, `TMPDIR`, `LANG`, `XDG_CONFIG_HOME`, `XDG_RUNTIME_DIR`, `DOCKER_HOST`, `DOCKER_CONTEXT`, `DOCKER_CONFIG`, `DOCKER_CERT_PATH`, `DOCKER_TLS_VERIFY`, `DOCKER_API_VERSION`; plus `PLATFORM_ENV_ALLOWLIST` (on a Mac `SSH_AUTH_SOCK`, `__CF_USER_TEXT_ENCODING`, `SECURITYSESSIONID`).
- States and their sentences, exactly (`unknown` and `ready` have none):
  - `not_installed`: `Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check.`
  - `file_unusable`: `The Docker program --docker-bin gives (FILE) is not a file that can be run. Start the daemon with another --docker-bin.`
  - `not_running`: `Docker is installed but not running. Start it, then press Check.`
  - `too_old`: `Docker VERSION is older than SmithAgents needs (20.10 or later).` (the design's example prints `19.3.0`: Decision 11)
  - `guarded`: `Containers do not run here: this daemon was started with SMITHAGENTS_NO_ENGINE_LOOKUP=1 and no --docker-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_ENGINE_LOOKUP=0 to use containers.`
- The image's states: `present`, `missing`, `building`, `failed`; `missing`'s sentence: `The image NAME is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.`
- `container_engine` on the wire: `{"state": "ready", "version": "27.3.1", "sentence": null, "path": "/path/to/docker", "image": {"name": "smithagents-agent:1", "state": "present", "sentence": null}}`; not wanted: `{"state": "unknown", "version": null, "sentence": null, "path": null, "image": null}`.
- The guard's log line at start (Decision 13): `SMITHAGENTS_NO_ENGINE_LOOKUP is 1: docker is found only where --docker-bin gives it, and with no --docker-bin containers do not run`.

**The full check**, as the last step before each task's commit, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It is clean when it prints `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0`, `clippy baseline warnings` is not above the count before the task (2947 on `0a279a0`), and no test daemon of the worktree is left; it is judged by those exits, never by pass counts. Under decision 136 a builder that is a subagent runs, in its place, `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap` and the tests of the crates it touched, commits, and the coordinator runs the full check on the commit. One commit per task, message in the style of `git log` (`feat(server): …`), ending with the session's co-author trailer. Known flaky test binaries: see the roadmap's gate notes; a flake is run again, never ignored.

## Decisions made while planning

1. **The migration is `0015_isolation.sql`** (the brief's name; the design says `0015_agent_isolation.sql`). Its sqlx description is `isolation`; Task 2's test finds the migrations before it by version (`< 15`), not by name. *Why:* the brief fixes the file. *Cost if wrong:* a rename before the first build that runs it; after, never (rules: immutable once run).
2. **`PROTOCOL` is raised once, in Task 1**, the first task that changes the wire; Tasks 2 and 7 change the wire again inside the same plan and extend the same history line, and plan 2 extends it too (the two plans merge together). `container_engine` is `#[serde(default)]` and would not need a raise on its own. *Cost if wrong:* none; the coordinator sets the number after each merge of `main` into the branch.
3. **The order of the work differs from the design's list**: the agent defaults' `isolation` comes first (Task 1) and the agent's fields second (Task 2), so the `PUT`'s three-way "absent keeps" rule is built whole in one task and no task leaves the `PUT` accepting what it should refuse. *Cost if wrong:* none.
4. **Two refusals the design leaves open.** (a) `default: "folder"` in a `PUT` is refused 400 `invalid_isolation` with the design's sentence `A folder is for a repository without source control.`: the setting is "isolation of a new agent on a repository with source control", which is never `folder`. (b) An empty image (`"image": ""`) is refused `invalid_isolation_settings`; `null` is the built image. And the design's refusal sentence holds `` `name:tag` `` in backticks, which a sentence a person reads in the app does not show: the daemon writes `name:tag` without them. *Cost if wrong:* a sentence or a code changed in one constant. *Ruled (b): accepted; a folder agent is chosen by its repository, never by this default (decision 130's folder rule).*
5. **`container` is accepted as the default now, and changes nothing until plan 2** (the design: "accepted when set, whatever the engine says"). Until plan 2 is built, New agent and an intent's start make `folder` and `worktree` agents as today whatever the default says, and the default's only effect is that the engine is wanted (Task 7). No app can set it until plan 3; an older app's save keeps it (Decision 6). *Ruled (a): accepted as planned* (Task 9's proof of the wanted rule needs a container default to set; refusing it would add a sentence plan 2 removes). To close the gap it leaves (New agent under a `container` default makes a `folder` or `worktree` agent until plan 2 exists), **this plan is not merged into `main` on its own: it merges together with plan 2**, both built on `feat/agent-isolation`, so `main` never holds a default that a new agent ignores. *Cost if wrong:* a later merge with more to bring in.
6. **Room left for the sandbox design.** (a) Every new member of a stored or sent type is `#[serde(default)]` and no new type is `deny_unknown_fields`, so a later `sandbox` member of `IsolationSettings` and of `Agent` reads from records made by this plan, and a record with it reads in a build of this plan (the member is dropped on its next save: a rollback loses it, as any typed record of `main` does). (b) The `PUT` does not take `IsolationSettings` itself: it takes a request type, `IsolationRequest { default, container }`, turned into the stored settings by one function, `IsolationRequest::into_settings`. The sandbox plan adds `#[serde(default, deserialize_with = "present")] sandbox: Option<…>` to the request and makes that function a merge with the stored record (an absent `sandbox` keeps what is stored: decision 119's rule one level down) without touching the stored type; it changes the function and the match's all-present arm in `put_agent_defaults` (Task 1, Step 4), which today reads nothing stored. (c) `Isolation` gets no variant for a sandbox (the sandbox design keeps the choice in its own member), and `has_open_container_agent` reads the column `isolation` only. (d) `create_agent_at` decides the isolation in one expression, where plan 2 puts its choice. *Cost if wrong:* the sandbox plan reshapes one request type.
7. **`fake-docker` is driven by files, not variables.** The design names `FAKE_DOCKER_LOG`, `FAKE_DOCKER_STATE`, `FAKE_DOCKER_BUILD`, `FAKE_DOCKER_ROOT`, `FAKE_DOCKER_REMOTES` and `FAKE_DOCKER_EXIT`; but the daemon gives the engine's command only `ENGINE_ENV_ALLOWLIST` (the design's own rule), so none of them would reach a fake the daemon runs. The fake reads a control folder beside it instead, `<the script's folder>/../docker`, as fake-gh's `FakeCommands` layout does: `calls.log`, `state`, `version`, `images`, `build`, `exit`, `hang`, `remotes`, `volumes/`, `containers/` (Task 3 lists them). *Cost if wrong:* none outside tests. *Ruled (e): accepted; the engine's allowlist dropping every `FAKE_DOCKER_*` variable is itself a proof that the allowlist holds.*
8. **`-e NAME=VALUE` is refused by the fake, but one.** The design's `docker run` line hands `-e HOME=/home/agent`, which "fails loudly when an `-e` carries `=`" would refuse. The fake allows `=` only for `HOME` whose value is the target of one of the run's `-v` mounts (no secret can be a mount target) and fails with exit 97 for any other. *Cost if wrong:* plan 2 adjusts a test helper.
9. **When the check runs in this plan: on Check only.** The design: "when a person presses Check, and before the first container of a daemon's run". Plan 1 builds the first (through `ProgramService::check`) and `ContainerEngine::ready` for plan 2's second, which nothing calls yet: plan 2 calls it before the first container agent of a daemon's run is made (that agent is being made, not yet stored), and it runs whether the engine is wanted or not. A daemon that wants the engine does not check it at start either; reading the status shows the answer held, else `unknown`. *Cost if wrong:* a later plan adds a start check; nothing here changes. *Ruled (c): accepted* (fewer runs of `docker`; when `ready` runs, a container agent is being made, so the rule "never before a container agent exists or `container` is the default" holds; the Global Constraints carry the note).
10. **The order of the states.** Not wanted: `unknown`, whatever the guard or the flag (a daemon of a test with no container default shows `unknown`, not `guarded`; the design's "tests of the daemon that start one without `--docker-bin` find `guarded`" is met by a test that sets the default to `container` and presses Check: Task 9). Wanted and checked: a flag whose file is not a regular executable file is `file_unusable`; else, no flag and the guard on, `guarded`; else no file found, `not_installed`; else the version is run: a file that cannot be started is `file_unusable` for a flag's and `not_installed` for a lookup's, and either answer has no `path` and no `EngineAnswer.file`, as `FlagUnusable` and `NotFound` have none (the `file_unusable` sentence names the file); no answer in 10 s, an exit status that is not 0, or an answer that is not a version is `not_running`; a version under 20.10 is `too_old`; else `ready`, and only then is the image inspected. A flag that names a command (no `/`, as `--claude-bin` allows) is looked up under that name and is `not_installed` when not found (decision 132: `file_unusable` only for a flag's file). *Ruled (c), with Decision 9: no check at the daemon's start, even when the engine is wanted.*
11. **Docker's version text** is read by a function of its own (`engine::check::read_version`), not the plugin host's semantic-version reader: the first line, trimmed; the leading run of digits and dots; at least a major and a minor number, a missing patch read as 0, each a `u32`; whatever follows (`+dfsg1`, `-rc.1`, a fourth number) is ignored; leading zeros are numbers (`19.03.12` is 19.3.12). The version shown and put in the `too_old` sentence is that reading printed `MAJOR.MINOR.PATCH` (`19.3.12`), never the text the engine printed; the design's `Docker 19.3.0 …` is that form. *Cost if wrong:* one function.
12. **The image is checked now**, so the status's shape is whole for plans 2 and 3: `image` is `null` unless the state is `ready`; then `present` (exit 0) or `missing` (another exit status), with the image named in the settings or `smithagents-agent:1`. An inspect that times out or cannot start makes the whole answer `not_running` with no image. `building` and `failed` are on the wire for plan 3 and never set here. *Cost if wrong:* none; plan 3 sets the two others.
13. **The guard's log line**, which the design does not write, is `SMITHAGENTS_NO_ENGINE_LOOKUP is 1: docker is found only where --docker-bin gives it, and with no --docker-bin containers do not run`, logged once at `info` at the daemon's start, beside the program guard's.
14. **The engine's lookup logs no folder.** `CommandFinder::look_up` warns about a group-writable folder with the folder's path (`warn_if_group_writable_dir`); the brief forbids a path in the daemon's log, so the plugin host gains `CommandFinder::quiet()` (Task 5), a finder that skips that warning, and the engine's lookup uses it. The programs' lookup is unchanged. *Cost if wrong:* none.
15. **Where the engine lives** ("left to the builder: beside `ProgramService`"): `crates/server/src/engine/` with `lookup.rs`, `check.rs` and `service.rs`; `ProgramService::with_engine` attaches it, so `ProgramService::new`'s callers (the daemon, `crates/server/tests/api.rs`, `crates/server/tests/programs.rs`, and the program-hold draft's `with_holds`) do not change. A `ProgramService` without an engine shows `unknown`.
16. **An answer that is a run of no engine is still `not_running`**: exit 0 with a text that is not a version gets no state of its own (the design has none). *Cost if wrong:* a state added on the wire. *Ruled (d): accepted.*
17. **The golden agents**: the fourth (`done`) is a `container` agent with a `delivery`; the seven others are `worktree`; none changes its branch. `web/src/contract.test.ts` reads only state and program and is not changed (never run here).

**Where `main` differs from the design** (planned against `main`):

- `PLATFORM_ENV_ALLOWLIST` is private, one per platform, in `crates/plugin-host/src/secrets.rs`: Task 5 makes the three `pub` and re-exports the name from `crates/plugin-host/src/lib.rs`.
- `CommandFinder::default()` puts mise's shims folder in its list; the engine uses `CommandFinder::new` over its own folders (`engine::lookup::engine_dirs`), as the design asks.
- `warm` refuses a file outside the system's temporary folder and the Cargo workspace's `target`, so a test never warms or gives the tree's `fake-docker` itself: `FakeDocker::new` copies it (as fake-gh's `FakeCommands::new` does).
- The tree's `fake-claude` has no guard line, so `warm` refuses it: `fake-docker`'s `run` does not need it in this plan (a run's command is any program on `PATH`; plan 2 puts fake-claude in the run's `bin`).
- `every_cleared_environment_keeps_both_switches` (in `crates/smithagentsd/tests/daemon_process.rs`) fails for a new file holding `env_clear(`: the engine's environment is set in `crates/server/src/child_env.rs`, already listed; its note changes.
- `IntentError::logged()` is an exhaustive list: the two new variants join `InvalidModel`'s group.
- `Store::agent_defaults` rebuilds the record member by member, so it must name `isolation`.
- The app saves the agent defaults with `AgentDefaults { …, ..stored }` (`crates/app/src/views/settings/{agent_defaults,limits}.rs`) and the client sends the whole record: both carry the isolation they read; nothing in the app changes.

**Files shared with the other drafted plans:** `crates/core/src/lib.rs` (`PROTOCOL` and its history), `crates/core/src/program.rs` (E1 plan 4 adds `hold` to `ProgramStatus` and edits its test `EXAMPLE`), `crates/server/src/programs.rs` (E1 plan 4: `with_holds` beside this plan's `with_engine`), `crates/server/src/lib.rs` (a `pub mod` each), `crates/server/src/store/mod.rs` (a migration test each), `crates/server/src/store/agents.rs` (A2 plan 1 edits its imports and adds `programs_in_use` beside `agent_from_row`), `crates/server/src/child_env.rs` (A2 plan 1 edits it too), `crates/server/src/intents/mod.rs` (E1 plan 4 edits its imports; Task 1 adds `IsolationRequest` there), `crates/server/tests/api.rs`, `crates/smithagentsd/src/main.rs` (`run()`, `USAGE`), `crates/smithagentsd/tests/daemon_process.rs`, `tools/contractgen/src/lib.rs` (`collect_schemas`' length), and the three generated wire files. Whichever merges second takes either side of a generated file and generates again; `collect_schemas`' length and `PROTOCOL` are counted after `main` is merged into the branch.

## Review Focus

1. **A value reaching the engine.** An ambient `DOCKER_PASSWORD`, `AWS_SECRET_ACCESS_KEY` or `SMITHAGENTS_SECRET_…` of the daemon never reaches the engine's command; only the allowed names do (Task 6: `the_engine_gets_the_allowed_names_only` in `child_env.rs` and `the_engine_sees_only_its_allowed_names` through the fake; Task 9 through a real daemon).
2. **`docker` run when nothing wants it.** A daemon with no container agent and a default that is not `container` runs no engine at its start, on a read of the status, or on Check (Task 7: `nothing_wanted_runs_nothing`, `the_program_routes_run_no_engine_without_a_container_default`; Task 9: `a_daemon_with_no_container_agent_never_runs_the_engine`). `ContainerEngine::ready` is plan 2's, for a container agent being made (ruling (c)).
3. **An older app's save.** A `PUT` without `isolation` keeps the stored isolation; with it, replaces it whole; `null`, `folder` and a bad container setting are refused and change nothing (Task 1: `a_save_without_the_isolation_keeps_it_and_one_with_it_replaces_it_whole`, `the_isolation_refusals_change_nothing`).
4. **A real database from before the migration.** An agent with no branch reads `folder`, one with a branch `worktree`, both with no delivery, and the defaults stay `worktree` (Task 2: `a_database_from_before_0015_reads_its_agents_as_folder_and_worktree`).
5. **Docker's version texts and a hung engine.** `19.03.12` is `too_old` and says `19.3.12`; `20.10.24+dfsg1` and `28.0.0-rc.1` are ready; an empty answer, `v27.3.1`, `27` and a failed run are `not_running`; an engine that never answers is `not_running` within its time and its process group is killed, its leader and the leader's child both (Task 6: `docker_s_version_texts`, `the_engine_s_answers_and_their_states`, `a_hung_engine_is_not_running_within_its_time`, which fails with the group kill removed).
6. **A path in a `Debug`.** `ContainerEngineStatus`' `Debug` prints `path` and `sentence` as `Some(..)`/`None` (the `file_unusable` sentence names the file), and `EngineAnswer`'s prints its status through it (Task 6: `the_engine_status_is_the_designs_json_and_unknown_by_default`, `the_states_that_run_nothing`).

---

## Tasks

### Task 1: The isolation in the agent defaults

**Files:**
- Modify: `crates/core/src/agent.rs` (`Isolation`, `INVALID_ISOLATION`; tests)
- Modify: `crates/core/src/intent.rs` (`IsolationSettings`, `ContainerSettings`, their constants, `is_valid_image_name`, `INVALID_ISOLATION_SETTINGS`; `AgentDefaults` gains `isolation`; the test that holds the exact serialized `AgentDefaults` string gains the member)
- Modify: `crates/core/src/lib.rs` (`PROTOCOL` and its history comment)
- Modify: `crates/server/src/store/settings.rs` (`Store::agent_defaults` names `isolation`)
- Modify: `crates/server/src/intents/mod.rs` (`IsolationRequest`; `AgentDefaultsRequest` gains `isolation`; `From<AgentDefaults> for AgentDefaultsRequest`)
- Modify: `crates/server/src/intents/lifecycle.rs` (`IntentService::put_agent_defaults`)
- Modify: `crates/server/src/intents/error.rs` (`IntentError::{InvalidIsolation, InvalidIsolationSettings}` in `code()`, `logged()` and `status_and_code()`)
- Modify: `crates/server/src/api/tests.rs` (its exhaustive `variant()` gains the two variants, `VARIANTS` becomes `[&str; 20]`, and `every_intent_error_maps_to_a_fixed_status_and_code` gains their two cases: without them the crate's lib tests do not compile)
- Modify: `tools/contractgen/src/lib.rs` (`collect_schemas`: `ContainerSettings`, `Isolation`, `IsolationSettings`)
- Modify (generated): `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`
- Test: `crates/server/tests/api.rs`, `crates/server/tests/intents.rs`

**Interfaces:**
- Consumes: `AgentDefaults`, `AgentDefaultsRequest`, the private deserializer `present` (`crates/server/src/intents/mod.rs`), `Store::agent_defaults`, `IntentError`, `INVALID_MODEL` (as the model for a sentence constant in core).
- Produces:
  ```rust
  // crates/core/src/agent.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(rename_all = "snake_case")]
  pub enum Isolation { Folder, #[default] Worktree, Container }
  impl Isolation {
      pub const ALL: [Isolation; 3] = [Isolation::Folder, Isolation::Worktree, Isolation::Container];
      pub fn word(self) -> &'static str; // "folder", "worktree", "container"
  }
  pub const INVALID_ISOLATION: &str = "A folder is for a repository without source control.";

  // crates/core/src/intent.rs
  pub const DEFAULT_MEMORY_MB: u32 = 4096;
  pub const MEMORY_MB: std::ops::RangeInclusive<u32> = 512..=65536;
  pub const DEFAULT_CPUS: f32 = 2.0;
  pub const MIN_CPUS: f32 = 0.5;
  pub const MAX_CPUS: f32 = 64.0;
  pub const MAX_IMAGE_BYTES: usize = 255;
  pub const INVALID_ISOLATION_SETTINGS: &str = "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag.";
  /// Not empty, at most MAX_IMAGE_BYTES, not starting with `-`, only `A-Z a-z 0-9 . _ / : @ -`.
  pub fn is_valid_image_name(name: &str) -> bool;

  #[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct IsolationSettings {
      /// The isolation of a new agent on a repository with source control.
      #[serde(default)] pub default: Isolation,
      #[serde(default)] pub container: ContainerSettings,
  }
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct ContainerSettings {
      /// The image a container runs; `None`: the one SmithAgents builds.
      #[serde(default)] pub image: Option<String>,
      #[serde(default = "default_memory_mb")] pub memory_mb: u32,
      #[serde(default = "default_cpus")] pub cpus: f32,
  }
  impl Default for ContainerSettings { /* image None, DEFAULT_MEMORY_MB, DEFAULT_CPUS */ }
  impl ContainerSettings {
      /// Memory in MEMORY_MB; CPUs finite, MIN_CPUS..=MAX_CPUS and a multiple of 0.5; an image, when named, a valid name.
      pub fn is_valid(&self) -> bool;
  }
  // AgentDefaults gains, after `programs`:
  #[serde(default)] pub isolation: IsolationSettings,

  // crates/server/src/intents/mod.rs
  /// The `isolation` of a `PUT` body: replaces the stored settings whole.
  #[derive(Debug, Clone, Default, PartialEq, Deserialize)]
  pub struct IsolationRequest {
      #[serde(default)] pub default: Isolation,
      #[serde(default)] pub container: ContainerSettings,
  }
  impl IsolationRequest { pub fn into_settings(self) -> IsolationSettings; }
  impl From<IsolationSettings> for IsolationRequest;
  // AgentDefaultsRequest gains, after `programs`:
  #[serde(default, deserialize_with = "present")] pub isolation: Option<IsolationRequest>,

  // crates/server/src/intents/error.rs
  #[error("{INVALID_ISOLATION}")] InvalidIsolation,                  // 400 invalid_isolation
  #[error("{INVALID_ISOLATION_SETTINGS}")] InvalidIsolationSettings,  // 400 invalid_isolation_settings
  ```

- [ ] **Step 1: Write the failing tests.**

  In `crates/core/src/agent.rs`' tests:
  ```rust
  #[test]
  fn isolation_has_three_words_and_worktree_is_the_default() {
      assert_eq!(Isolation::default(), Isolation::Worktree);
      assert_eq!(Isolation::ALL.map(Isolation::word), ["folder", "worktree", "container"]);
      for isolation in Isolation::ALL {
          assert_eq!(serde_json::to_value(isolation).unwrap(), isolation.word());
          assert_eq!(serde_json::from_value::<Isolation>(isolation.word().into()).unwrap(), isolation);
      }
      assert!(serde_json::from_value::<Isolation>("sandbox".into()).is_err());
      assert_eq!(INVALID_ISOLATION, "A folder is for a repository without source control.");
  }
  ```
  In `crates/core/src/intent.rs`' tests (`use serde_json::json;` if the module has not got it):
  ```rust
  #[test]
  fn the_isolation_settings_are_the_designs_json() {
      let settings = IsolationSettings::default();
      assert_eq!(
          serde_json::to_value(&settings).unwrap(),
          json!({"default": "worktree", "container": {"image": null, "memory_mb": 4096, "cpus": 2.0}})
      );
      assert_eq!(serde_json::from_value::<IsolationSettings>(json!({})).unwrap(), settings);
      assert_eq!(
          serde_json::from_value::<IsolationSettings>(json!({"container": {"image": "example/agent:2"}})).unwrap(),
          IsolationSettings {
              default: Isolation::Worktree,
              container: ContainerSettings { image: Some("example/agent:2".into()), ..ContainerSettings::default() },
          }
      );
      // A member a later build adds (the sandbox design's) is read past.
      let later: IsolationSettings =
          serde_json::from_value(json!({"default": "container", "sandbox": {"kind": "box"}})).unwrap();
      assert_eq!(later.default, Isolation::Container);
  }

  #[test]
  fn agent_defaults_stored_before_the_isolation_read_its_defaults() {
      let d: AgentDefaults = serde_json::from_str(r#"{"queue_limit":3}"#).unwrap();
      assert_eq!(d.isolation, IsolationSettings::default());
  }

  #[test]
  fn container_settings_keep_the_designs_bounds() {
      let with = |memory_mb, cpus| ContainerSettings { image: None, memory_mb, cpus };
      for (memory_mb, cpus) in [(512, 0.5), (65536, 64.0), (4096, 2.0), (4096, 1.5), (8192, 4.5)] {
          assert!(with(memory_mb, cpus).is_valid(), "{memory_mb} {cpus}");
      }
      for (memory_mb, cpus) in [(511, 2.0), (65537, 2.0), (0, 2.0), (4096, 0.0), (4096, 0.25),
                                (4096, 64.5), (4096, 1.2), (4096, -1.0), (4096, f32::NAN), (4096, f32::INFINITY)] {
          assert!(!with(memory_mb, cpus).is_valid(), "{memory_mb} {cpus}");
      }
  }

  #[test]
  fn an_image_is_a_name_like_name_tag() {
      for good in ["smithagents-agent:1", "example/agent:2", "registry.example:5000/team/agent@sha256:0123abcd", "a_b.c-d"] {
          assert!(is_valid_image_name(good), "{good}");
      }
      assert!(is_valid_image_name(&"a".repeat(255)));
      assert!(!is_valid_image_name(&"a".repeat(256)));
      for bad in ["", "-rm", "agent tag", "agent;rm", "agent$x", "agent\n", "agént"] {
          assert!(!is_valid_image_name(bad), "{bad:?}");
      }
      let image = |name: &str| ContainerSettings { image: Some(name.into()), ..ContainerSettings::default() };
      assert!(!image("-x").is_valid());
      assert!(!image("").is_valid());
      assert!(image("example/agent:2").is_valid());
      assert_eq!(
          INVALID_ISOLATION_SETTINGS,
          "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag."
      );
  }
  ```
  The existing test in `intent.rs` that compares a serialized `AgentDefaults` with an exact string (it ends `"codex":{"model":null,"effort":null}}}`) gains, before its last `}`: `,"isolation":{"default":"worktree","container":{"image":null,"memory_mb":4096,"cpus":2.0}}`.

  In `crates/server/tests/api.rs`, a helper beside `programs_own()`:
  ```rust
  /// The isolation settings a daemon starts with.
  fn isolation_default() -> Value {
      json!({ "default": "worktree", "container": { "image": null, "memory_mb": 4096, "cpus": 2.0 } })
  }
  ```
  Every `json!` of a whole agent-defaults body gains `"isolation": isolation_default(),` after its `"programs"` member: `agent_defaults_round_trip` (three), `a_save_without_the_programs_keeps_them_and_one_with_them_replaces_them_whole` (both its `kept` and its `replaced`, whose `"programs"` are explicit objects the grep below does not find), and the others `git grep -n '"programs": programs_own(),' crates/server/tests/api.rs` lists. Step 6 runs the whole `api` test binary, so a body missed here fails there. Then the new tests:
  ```rust
  #[tokio::test]
  async fn a_save_without_the_isolation_keeps_it_and_one_with_it_replaces_it_whole() {
      let fx = default_fx().await;
      let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
      let get = || fx.call(Method::GET, "/v1/settings/agent-defaults", None);
      assert_eq!(get().await.1["isolation"], isolation_default());
      let set = json!({ "default": "container",
                        "container": { "image": "example/agent:2", "memory_mb": 8192, "cpus": 4.5 } });
      let (status, answer) = put(json!({ "queue_limit": null, "isolation": set })).await;
      assert_eq!(status, StatusCode::OK, "{answer}");
      assert_eq!(answer["isolation"], set);

      // An app from before the isolation saves without it: it stays.
      let (status, answer) = put(json!({ "queue_limit": 2, "limits": limits_off(),
                                         "program": "claude_code", "programs": programs_own() })).await;
      assert_eq!(status, StatusCode::OK, "{answer}");
      assert_eq!(answer["isolation"], set);
      assert_eq!(get().await.1["isolation"], set);

      // Given, it replaces the whole: what it leaves out is the default.
      let (status, answer) = put(json!({ "queue_limit": 2, "isolation": { "container": { "cpus": 1.0 } } })).await;
      assert_eq!(status, StatusCode::OK, "{answer}");
      assert_eq!(answer["isolation"],
                 json!({ "default": "worktree", "container": { "image": null, "memory_mb": 4096, "cpus": 1.0 } }));
      assert_eq!(get().await.1, answer);

      // A member a later build adds is read past and not kept.
      let (status, answer) = put(json!({ "queue_limit": 2,
                                         "isolation": { "default": "container", "sandbox": { "kind": "box" } } })).await;
      assert_eq!(status, StatusCode::OK, "{answer}");
      assert_eq!(answer["isolation"],
                 json!({ "default": "container", "container": { "image": null, "memory_mb": 4096, "cpus": 2.0 } }));
  }

  #[tokio::test]
  async fn the_isolation_refusals_change_nothing() {
      let fx = default_fx().await;
      let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
      let (status, before) = put(json!({ "queue_limit": null,
                                         "isolation": { "default": "container" } })).await;
      assert_eq!(status, StatusCode::OK, "{before}");

      let (status, body) = put(json!({ "queue_limit": 5, "isolation": null })).await;
      assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
      for default in ["sandbox", "Container"] {
          let (status, body) = put(json!({ "queue_limit": 5, "isolation": { "default": default } })).await;
          assert_eq!(status, StatusCode::BAD_REQUEST, "{default}: {body}");
      }
      let (status, body) = put(json!({ "queue_limit": 5, "isolation": { "default": "folder" } })).await;
      assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
      assert_error(&body, "invalid_isolation");
      assert_eq!(body["message"], "A folder is for a repository without source control.");
      for container in [json!({"memory_mb": 511}), json!({"memory_mb": 65537}), json!({"cpus": 0.25}),
                        json!({"cpus": 64.5}), json!({"cpus": 1.2}), json!({"image": ""}), json!({"image": "-x"}),
                        json!({"image": "agent tag"}), json!({"image": "a".repeat(256)})] {
          let (status, body) = put(json!({ "queue_limit": 5,
                                           "isolation": { "default": "container", "container": container } })).await;
          assert_eq!(status, StatusCode::BAD_REQUEST, "{container}: {body}");
          assert_error(&body, "invalid_isolation_settings");
          assert_eq!(body["message"], "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag.");
      }
      // Nothing was stored: not the isolation, not the queue limit beside it.
      assert_eq!(fx.call(Method::GET, "/v1/settings/agent-defaults", None).await.1, before);
  }
  ```
  In `crates/server/tests/intents.rs`, beside `a_stored_model_that_is_not_a_model_name_reads_as_absent_and_a_whole_save_writes_it_away` (its imports gain `Isolation` in the `smithagents_core::agent::{…}` line and `ContainerSettings, IsolationSettings` in the `smithagents_core::intent::{…}` one):
  ```rust
  #[tokio::test]
  async fn a_whole_save_keeps_the_isolation_it_read() {
      let f = real_fx().await;
      let isolation = IsolationSettings {
          default: Isolation::Container,
          container: ContainerSettings { image: Some("example/agent:2".into()), ..ContainerSettings::default() },
      };
      f.svc.set_agent_defaults(AgentDefaults { isolation: isolation.clone(), ..AgentDefaults::default() })
          .await.unwrap();
      let read = f.svc.agent_defaults().await.unwrap();
      assert_eq!(read.isolation, isolation);
      let saved = f.svc
          .put_agent_defaults(smithagents_server::intents::AgentDefaultsRequest::from(AgentDefaults {
              queue_limit: Some(4),
              ..read
          }))
          .await
          .unwrap();
      assert_eq!(saved.isolation, isolation);
  }
  ```
- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-core isolation 2>&1 | head -30`. Expected: `cannot find type Isolation`.
- [ ] **Step 3: Write the core types** as under Interfaces, each with a doc comment in the daemon's words (no "Workspace" in `crates/core/src`). `is_valid_image_name` checks the length in bytes first, then the first byte, then every byte against the allowed set (so a non-ASCII byte is refused). `ContainerSettings::is_valid`: `MEMORY_MB.contains(&self.memory_mb)`, `self.cpus.is_finite() && (MIN_CPUS..=MAX_CPUS).contains(&self.cpus) && (self.cpus * 2.0).fract() == 0.0`, and `self.image.as_deref().is_none_or(is_valid_image_name)`. `AgentDefaults` gains `isolation`; every `AgentDefaults { … }` literal without `..` that the compiler names gains `isolation` (`Store::agent_defaults` in `crates/server/src/store/settings.rs` passes `stored.isolation` through).
- [ ] **Step 4: The `PUT`.** `IsolationRequest::into_settings` builds `IsolationSettings { default, container }` (Decision 6: the sandbox plan makes it a merge). `From<AgentDefaults> for AgentDefaultsRequest` sets `isolation: Some(defaults.isolation.into())`. Its doc says the isolation is optional as the program is: absent keeps what is stored, present replaces it whole, never `null`. In `put_agent_defaults`, after the check of the models and before the lock is taken:
  ```rust
  if let Some(isolation) = &request.isolation {
      if isolation.default == Isolation::Folder {
          return Err(IntentError::InvalidIsolation);
      }
      if !isolation.container.is_valid() {
          return Err(IntentError::InvalidIsolationSettings);
      }
  }
  ```
  and under the lock the stored record is read, as today, only when a member is absent:
  ```rust
  let (program, programs, isolation) = match (request.program, request.programs, request.isolation) {
      (Some(program), Some(programs), Some(isolation)) => (program, programs, isolation.into_settings()),
      (program, programs, isolation) => {
          let stored = svc.inner.store.agent_defaults().await?;
          (
              program.unwrap_or(stored.program),
              programs.unwrap_or(stored.programs),
              isolation.map_or(stored.isolation, IsolationRequest::into_settings),
          )
      }
  };
  ```
  `IntentError`: the two variants with their codes, both in `logged()`'s group of refusals with `InvalidModel`, and `S::BAD_REQUEST` in `status_and_code()` beside `InvalidModel`. In `crates/server/src/api/tests.rs`: `variant()` gains `IntentError::InvalidIsolation => "InvalidIsolation"` and `IntentError::InvalidIsolationSettings => "InvalidIsolationSettings"`; `VARIANTS: [&str; 18]` becomes `[&str; 20]` with the two names; `every_intent_error_maps_to_a_fixed_status_and_code` gains `(IntentError::InvalidIsolation, S::BAD_REQUEST, "invalid_isolation")` and `(IntentError::InvalidIsolationSettings, S::BAD_REQUEST, "invalid_isolation_settings")`.
- [ ] **Step 5: `PROTOCOL` and the wire files.** Set `PROTOCOL` to the number on `main` when this task is built plus one (read `crates/core/src/lib.rs` on the worktree's base: 9 on `0a279a0`, so 10), with the history line `N: agent isolation: the agent defaults' isolation`. Add `("ContainerSettings", schema_entry::<ContainerSettings>())`, `("Isolation", schema_entry::<Isolation>())` and `("IsolationSettings", schema_entry::<IsolationSettings>())` to `collect_schemas` in name order (the array's length goes up by three over the base's, 69 on `0a279a0`), then `cargo run -p contractgen -- generate`, `cargo run -p contractgen -- check` (exit 0), and `cargo test -p smithagents-core --test wire_schema`.
- [ ] **Step 6: Run the tests** — `cargo test -p smithagents-core`, `cargo test -p smithagents-server --lib api` (the error's status and code), `cargo test -p smithagents-server --test api` (whole: every agent-defaults body), `cargo test -p smithagents-server --test intents whole_save`: all pass.
- [ ] **Step 7: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 8: Commit** the code and the three generated files — `feat(core): the isolation in the agent defaults`, naming the new `PROTOCOL` in the body.

---

### Task 2: The agent's isolation and delivery

**Files:**
- Create: `crates/server/migrations/0015_isolation.sql`
- Modify: `crates/core/src/agent.rs` (`Delivery`; `Agent` gains `isolation` and `delivery`; tests and their `Agent` literals)
- Modify: `crates/core/src/event.rs` (its test's `AGENT_JSON` and `Agent` literal)
- Modify: `crates/core/src/lib.rs` (the history line)
- Modify: `crates/server/src/store/agents.rs` (`agent_from_row`, `Store::insert_agent_with_append`, new `Store::has_open_container_agent`)
- Modify: `crates/server/src/store/mod.rs` (the tests' `agent()` helper; two tests)
- Modify: `crates/server/src/service/agents.rs` (`AgentService::create_agent_at`)
- Modify: `tools/contractgen/src/lib.rs` (`collect_schemas`: `Delivery`; `build_wire_ts` and `WIRE_TS_TEMPLATE`: `ISOLATIONS`, `Isolation`, `isIsolation`, `Delivery`, and `Agent`'s two members; `build_golden_agents`; the `Agent` literal; a test)
- Modify (generated): the three wire files
- Modify: every other `smithagents_core::agent::Agent { … }` literal the compiler names. On `main` the files that hold one are: `crates/app/tests/{agents_pane,common/ui,intent_vm,model,record_actions_vm,record_pane,shell_ui,view_models}.rs`, `crates/client/tests/{e2e,feedback}.rs`, `crates/core/src/{agent,event}.rs`, `crates/server/src/{api/tests,service/agents,store/agents,store/mod}.rs`, `crates/server/tests/store_scaling.rs`, `crates/smithagentsd/tests/daemon_process.rs` and `tools/contractgen/src/lib.rs` (a literal ending in `..` needs nothing; `crates/app/src` holds none: its `StartAgent` and `AwaitedAgent` only match a grep). Each gains `isolation: Isolation::Folder` where its `branch` is `None`, else `isolation: Isolation::Worktree`, and `delivery: None`; a helper that takes the branch as a parameter writes the rule as an expression (core's `agent(branch: Option<&str>)`: `isolation: if branch.is_some() { Isolation::Worktree } else { Isolation::Folder },`)
- Test: `crates/core/tests/wire_schema.rs`, `crates/server/tests/api.rs`

**Interfaces:**
- Consumes: Task 1's `Isolation`; `branch_column`, `enum_to_str`, `enum_from_str`, `corrupt` (`crates/server/src/store/`); `fixed_time` and `ALL_AGENT_STATES` (`tools/contractgen/src/lib.rs`).
- Produces:
  ```rust
  // crates/core/src/agent.rs
  /// The answer of an agent's last delivery (plan 2's Deliver).
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct Delivery {
      pub commit: String,
      pub branch: String,
      /// No user information.
      pub remote: String,
      #[cfg_attr(feature = "schema", schemars(schema_with = "crate::schema_helpers::date_time"))]
      pub at: DateTime<Utc>,
  }
  // Agent gains, after `program`:
  /// How the agent is kept apart, for its whole life; a record without it is a worktree agent's.
  #[serde(default)] pub isolation: Isolation,
  /// Its last delivery; `null` until it delivers, and for every agent that is not a container one.
  #[serde(default)] pub delivery: Option<Delivery>,

  // crates/server/src/store/agents.rs
  impl Store {
      /// Whether an open agent (`closed_at IS NULL`) is a container agent.
      ///
      /// # Errors
      ///
      /// Returns [`StoreError::Sqlx`] on read failure.
      pub async fn has_open_container_agent(&self) -> Result<bool, StoreError>;
  }
  ```

- [ ] **Step 1: Write the failing tests.**

  In `crates/core/src/agent.rs`' tests (the helper `agent(branch)` gains `isolation: if branch.is_some() { Isolation::Worktree } else { Isolation::Folder }, delivery: None,`, and `agent_serde_round_trip`'s literal the two members by the rule under Files):
  ```rust
  #[test]
  fn an_agent_from_before_isolation_reads_worktree_and_no_delivery() {
      let sent = serde_json::to_value(agent(Some("agent/earth"))).unwrap();
      assert_eq!((sent["isolation"].clone(), sent["delivery"].clone()), (json!("worktree"), json!(null)));
      let mut old = sent.clone();
      let members = old.as_object_mut().unwrap();
      members.remove("isolation");
      members.remove("delivery");
      let back: Agent = serde_json::from_value(old).unwrap();
      assert_eq!((back.isolation, back.delivery), (Isolation::Worktree, None));
  }

  #[test]
  fn a_delivery_is_the_designs_json() {
      let delivery = Delivery {
          commit: "0123456789abcdef0123456789abcdef01234567".into(),
          branch: "agent/mercury-1a2b3c4d".into(),
          remote: "https://github.com/octo/alpha".into(),
          at: "2026-12-03T10:00:00Z".parse().unwrap(),
      };
      let wire = json!({"commit": "0123456789abcdef0123456789abcdef01234567", "branch": "agent/mercury-1a2b3c4d",
                        "remote": "https://github.com/octo/alpha", "at": "2026-12-03T10:00:00Z"});
      assert_eq!(serde_json::to_value(&delivery).unwrap(), wire);
      assert_eq!(serde_json::from_value::<Delivery>(wire).unwrap(), delivery);
  }
  ```
  In `crates/core/src/event.rs`' tests, `AGENT_JSON` gains `,"isolation":"worktree","delivery":null` before its closing `}`.

  In `crates/server/src/store/mod.rs`' tests (as `a_database_from_before_0007_gains_empty_usage_and_keeps_its_defaults` runs the migrations before one):
  ```rust
  #[tokio::test]
  async fn a_database_from_before_0015_reads_its_agents_as_folder_and_worktree() {
      let dir = tempfile::tempdir().unwrap();
      let db = dir.path().join("old.db");
      let (repo, plain, git) = (RepoId::new(), AgentId::new(), AgentId::new());
      {
          let opts = SqliteConnectOptions::new().filename(&db).create_if_missing(true).foreign_keys(true);
          let pool = SqlitePool::connect_with(opts).await.unwrap();
          let mut m = sqlx::migrate!("./migrations");
          m.migrations = m.migrations.iter().filter(|x| x.version < 15).cloned().collect::<Vec<_>>().into();
          m.run(&pool).await.unwrap();
          sqlx::query("INSERT INTO repos (id, path, created_at) VALUES (?, '/repos/old', '2026-12-01T00:00:00Z')")
              .bind(repo.to_string()).execute(&pool).await.unwrap();
          for (id, name, branch) in [(plain, "Mercury", ""), (git, "Venus", "agent/venus-1")] {
              sqlx::query(
                  "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, state, created_at) \
                   VALUES (?, ?, '{\"l\":0.5,\"c\":0.25,\"h\":180.0}', ?, '/repos/old', ?, 'idle', '2026-12-01T00:00:00Z')",
              )
              .bind(id.to_string()).bind(name).bind(repo.to_string()).bind(branch)
              .execute(&pool).await.unwrap();
          }
          sqlx::query("INSERT INTO settings (key, value_json) VALUES ('agent_defaults', '{\"queue_limit\":3}')")
              .execute(&pool).await.unwrap();
          pool.close().await;
      }
      let store = Store::open(&db).await.unwrap();
      let p = store.get_agent(plain).await.unwrap().unwrap();
      assert_eq!((p.branch, p.isolation, p.delivery), (None, Isolation::Folder, None));
      let g = store.get_agent(git).await.unwrap().unwrap();
      assert_eq!((g.branch.as_deref(), g.isolation, g.delivery), (Some("agent/venus-1"), Isolation::Worktree, None));
      assert_eq!(store.agent_defaults().await.unwrap().isolation, IsolationSettings::default());
      assert!(!store.has_open_container_agent().await.unwrap());
  }

  #[tokio::test]
  async fn an_agent_s_isolation_and_delivery_are_kept_and_open_container_agents_counted() {
      let store = Store::open_in_memory().await.unwrap();
      let r = repo("/repos/c");
      store.insert_repo(&r).await.unwrap();
      let worktree = agent(r.id, "venus");
      store.insert_agent(&worktree).await.unwrap();
      assert!(!store.has_open_container_agent().await.unwrap(), "a worktree agent is not one");
      let container = Agent {
          isolation: Isolation::Container,
          delivery: Some(Delivery {
              commit: "0123456789abcdef0123456789abcdef01234567".into(),
              branch: "agent/mars".into(),
              remote: "https://example.test/octo/alpha".into(),
              at: t("2026-12-03T10:00:00Z"),
          }),
          ..agent(r.id, "mars")
      };
      store.insert_agent(&container).await.unwrap();
      assert_eq!(store.get_agent(container.id).await.unwrap(), Some(container.clone()));
      assert!(store.has_open_container_agent().await.unwrap());
      store.close_agent(container.id, t("2026-12-03T11:00:00Z")).await.unwrap();
      assert!(!store.has_open_container_agent().await.unwrap(), "a closed one is not counted");
  }
  ```
  (`t` is the module's time helper, as the 0007 test uses it; `agent(repo_id, name)` gains `isolation: Isolation::Worktree, delivery: None`.)

  In `crates/server/tests/api.rs`:
  ```rust
  #[tokio::test]
  async fn a_new_agent_says_its_isolation_and_no_delivery() {
      let fx = default_fx().await;
      let git = fx.add_repo().await;
      let plain_dir = fx.tmp.path().join("plain");
      std::fs::create_dir(&plain_dir).unwrap();
      let (status, plain) = fx.call(Method::POST, "/v1/repos", Some(json!({ "path": plain_dir }))).await;
      assert_eq!(status, StatusCode::OK, "{plain}");
      for (repo_id, isolation) in [(json!(git.id), "worktree"), (plain["id"].clone(), "folder")] {
          let (status, agent) = fx.call(Method::POST, "/v1/agents", Some(json!({ "repo_id": repo_id }))).await;
          assert_eq!(status, StatusCode::OK, "{agent}");
          assert_eq!((agent["isolation"].clone(), agent["delivery"].clone()), (json!(isolation), Value::Null), "{agent}");
          let listed = fx.agents().await;
          let row = listed.as_array().unwrap().iter().find(|a| a["id"] == agent["id"]).cloned().unwrap();
          assert_eq!(row["isolation"], isolation, "{row}");
      }
  }
  ```
  In `crates/core/tests/wire_schema.rs`' `golden_wire_fixtures_deserialize_into_core_types`, after the length (its import line becomes `use smithagents_core::agent::{Agent, ChatMessage, Isolation};`):
  ```rust
  let containers: Vec<&Agent> = agents.iter().filter(|a| a.isolation == Isolation::Container).collect();
  assert_eq!(containers.len(), 1);
  assert!(agents.iter().filter(|a| a.isolation != Isolation::Container).all(|a| a.isolation == Isolation::Worktree));
  let delivery = containers[0].delivery.as_ref().unwrap();
  assert!(delivery.commit.len() == 40 && delivery.commit.bytes().all(|b| b.is_ascii_hexdigit()));
  assert!(agents.iter().filter(|a| a.isolation != Isolation::Container).all(|a| a.delivery.is_none()));
  for agent in doc["agents"].as_array().unwrap() {
      assert!(agent.get("isolation").is_some() && agent.get("delivery").is_some(), "{agent}");
  }
  ```
  In `tools/contractgen/src/lib.rs`' tests:
  ```rust
  #[test]
  fn the_wire_ts_names_every_isolation_and_the_agent_s_two_members() {
      let ts = build_wire_ts("hash");
      assert!(ts.contains("export const ISOLATIONS = [\n  \"folder\",\n  \"worktree\",\n  \"container\",\n] as const;"), "{ts}");
      assert!(ts.contains("export function isIsolation(value: unknown): value is Isolation {"), "{ts}");
      assert!(ts.contains("  isolation?: Isolation;\n  delivery?: Delivery | null;\n}"), "{ts}");
      assert!(!ts.contains("__ISOLATIONS__"));
  }
  ```
- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-core delivery 2>&1 | head -30`. Expected: `cannot find type Delivery`.
- [ ] **Step 3: The migration**, `crates/server/migrations/0015_isolation.sql`, exactly:
  ```sql
  -- An agent's isolation, for its whole life: an agent made before this one
  -- that works in place (no branch) is a folder agent, every other one a
  -- worktree agent. Its last delivery, as JSON; NULL until it delivers.
  ALTER TABLE agents ADD COLUMN isolation TEXT NOT NULL DEFAULT 'worktree';
  UPDATE agents SET isolation = 'folder' WHERE branch = '';
  ALTER TABLE agents ADD COLUMN delivery_json TEXT;
  ```
- [ ] **Step 4: The record.** `Delivery` and the two members of `Agent` as under Interfaces; every `Agent` literal by the rule under Files. `agent_from_row` reads `isolation: enum_from_str(r.try_get("isolation")?)?` and `delivery` from `delivery_json` (`Option<String>`, each text through `serde_json::from_str(..).map_err(corrupt)`). `insert_agent_with_append` names the two columns after `program` (15 placeholders) and binds `enum_to_str(&agent.isolation)?` and `agent.delivery.as_ref().map(serde_json::to_string).transpose().map_err(corrupt)?`. `has_open_container_agent` is `SELECT EXISTS(SELECT 1 FROM agents WHERE isolation = 'container' AND closed_at IS NULL)` on the reader, as `has_open_agent_in_repo` is. In `create_agent_at`, before the `Agent { … }` literal and in one expression (Decision 6): `let isolation = if branch.is_some() { Isolation::Worktree } else { Isolation::Folder };`, and the literal gains `isolation, delivery: None`.
- [ ] **Step 5: The wire files.** `WIRE_TS_TEMPLATE` gains, after the `isAgentProgram` function, the block below; `build_wire_ts` replaces `__ISOLATIONS__` with `format_ts_union` of `Isolation::ALL`'s words; `export interface Agent` gains `isolation?: Isolation;` and `delivery?: Delivery | null;` after `program?: AgentProgram;`, with `export interface Delivery { commit: string; branch: string; remote: string; at: string; }` (one member a line) before it.
  ```ts
  export const ISOLATIONS = [
  __ISOLATIONS__
  ] as const;

  export type Isolation = (typeof ISOLATIONS)[number];

  const ISOLATION_SET: ReadonlySet<string> = new Set(ISOLATIONS);

  export function isIsolation(value: unknown): value is Isolation {
    return typeof value === "string" && ISOLATION_SET.has(value);
  }
  ```
  `build_golden_agents`: the agent at index 3 (`AgentState::Done`) is `isolation: Isolation::Container` with `delivery: Some(Delivery { commit: "0123456789abcdef0123456789abcdef01234567", branch: "feature/wire-contract", remote: "https://example.test/octo/alpha", at: fixed_time(120)? })`; every other is `Isolation::Worktree` with `delivery: None` (Decision 17). Add `("Delivery", schema_entry::<Delivery>())` to `collect_schemas` (one more), extend the history line in `crates/core/src/lib.rs` with `; an agent's isolation and delivery`, then `cargo run -p contractgen -- generate` and `-- check` (exit 0).
- [ ] **Step 6: Run the tests** — `cargo test -p smithagents-core`, `cargo test -p contractgen`, `cargo test -p smithagents-server --lib store`, `cargo test -p smithagents-server --test api new_agent`, and `cargo build --workspace --all-targets` (every literal): all pass.
- [ ] **Step 7: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 8: Commit** the code, the migration and the three generated files — `feat(server): an agent's isolation and delivery, and migration 0015`.

---

### Task 3: `fake-docker`: the frame, the record, `version` and `image inspect`

**Files:**
- Create: `crates/server/tests/bin/fake-docker` (mode 0755, committed executable)
- Create: `tools/test-support/src/docker.rs` (`FakeDocker`, `FakeDockerCall`)
- Modify: `tools/test-support/src/lib.rs` (`mod docker;` and `pub use docker::{FakeDocker, FakeDockerCall};`; its header, which says the server's tests use `daemon_bin`, `warm`, `no_program_looked_up` and `no_mise_installed` alone, names `FakeDocker` beside them and says `crates/smithagentsd/tests` uses it too, from Task 9), `tools/test-support/Cargo.toml` (`serde_json.workspace = true` under `[dependencies]`)
- Create: `crates/server/tests/fake_docker.rs`

**Interfaces:**
- Consumes: `smithagents_test_support::{warm, chmod}` and the crate's private `workspace_root()` (as `fake_claude()` uses it).
- Produces:
  ```rust
  // tools/test-support/src/docker.rs
  /// A copy of `crates/server/tests/bin/fake-docker` at `<root>/bin/docker`, warmed, with its
  /// control folder `<root>/docker` (and `<root>/docker/bin`, first on the `PATH` of what a
  /// `run` runs). Nothing installed on the machine is found or run through it.
  pub struct FakeDocker { file: PathBuf, dir: PathBuf }
  /// One recorded call: its arguments and the NAMES of the variables it was given.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct FakeDockerCall { pub args: Vec<String>, pub env: Vec<String> }
  impl FakeDocker {
      /// The tree's script.
      pub fn source() -> PathBuf;
      /// `root` must be under the system's temporary folder (a test's `tempdir()`): `warm` refuses others.
      pub fn new(root: &Path) -> FakeDocker;
      /// What `--docker-bin` is given.
      pub fn file(&self) -> &Path;
      pub fn dir(&self) -> &Path;
      /// Writes `text` to `<dir>/<name>` (an empty text is as no file, for `exit` and `hang`).
      pub fn set(&self, name: &str, text: &str);
      /// `calls.log`, one call a line, in order; empty when nothing ran.
      pub fn calls(&self) -> Vec<FakeDockerCall>;
  }
  ```

The script, `crates/server/tests/bin/fake-docker`, whole in this task except the subcommands Task 4 adds:
```sh
#!/bin/sh
[ -z "$STAND_IN_WARM_UP" ] || exit 0
# Test double for the container engine's command line (`docker`). It never
# reaches an engine, a registry or the network.
#
# Its control folder is `<this script's folder>/../docker` (the layout
# `smithagents_test_support::FakeDocker` makes): the daemon gives the engine's
# command only ENGINE_ENV_ALLOWLIST, so no variable of a test reaches it.
# Files there:
#   calls.log  each call, one JSON line: {"args":[...],"env":[names, sorted]}
#              (the names of its variables, never their values)
#   state      `version`: ready (also when absent), not_running, too_old
#   version    `version` in the ready state prints this file, else 27.3.1
#   images     the images that are present, one name a line
#   hang       holds a subcommand (`version`, `image`, `run`, ...): that call
#              starts `sleep 600` in the background, writes the sleep's
#              process id to hang.child.pid, then its own to hang.pid (last,
#              whole, through a temporary name: when hang.pid is there, both
#              are), and waits; only a kill of its process group ends both
#   exit, build, remotes, volumes/, containers/, bin/: see `run` and `build`
# An argument with a control character fails (97) before anything is
# recorded. With STAND_IN_WARM_UP set it exits 0 at once and writes nothing
# (smithagents_test_support::warm, once per copy, untimed).
dir=$(cd "$(dirname "$0")/../docker" 2>/dev/null && pwd -P) || {
  echo "fake-docker: no control folder beside it" >&2; exit 98
}

for a in "$@"; do
  case $a in *[[:cntrl:]]*) echo "fake-docker: an argument holds a control character" >&2; exit 97 ;; esac
done

json_string() {
  printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"
}
line='{"args":['; sep=
for a in "$@"; do line="$line$sep$(json_string "$a")"; sep=,; done
line="$line],\"env\":["; sep=
for n in $(awk 'BEGIN { for (n in ENVIRON) if (n ~ /^[A-Za-z_][A-Za-z0-9_]*$/) print n }' | LC_ALL=C sort); do
  line="$line$sep\"$n\""; sep=,
done
printf '%s]}\n' "$line" >> "$dir/calls.log"

holds() { [ -s "$dir/$1" ] && [ "$(cat "$dir/$1")" = "$2" ]; }
if holds hang "$1"; then
  sleep 600 &
  printf '%s\n' "$!" > "$dir/hang.child.pid"
  printf '%s\n' "$$" > "$dir/hang.pid.tmp" && mv "$dir/hang.pid.tmp" "$dir/hang.pid"
  wait
  exit 0
fi

case $1 in
  version)
    case $(cat "$dir/state" 2>/dev/null || echo ready) in
      ready) if [ -f "$dir/version" ]; then cat "$dir/version"; else echo 27.3.1; fi ;;
      too_old) echo 19.03.12 ;;
      not_running) echo "Cannot connect to the Docker daemon. Is the docker daemon running?" >&2; exit 1 ;;
      *) echo "fake-docker: unknown state" >&2; exit 99 ;;
    esac ;;
  image)
    [ "$2" = inspect ] || { echo "fake-docker: unknown image command" >&2; exit 125; }
    for name in "$@"; do :; done
    if [ -f "$dir/images" ] && grep -Fxq -- "$name" "$dir/images"; then
      echo "sha256:0000000000000000000000000000000000000000000000000000000000000000"
    else
      echo "Error: No such image: $name" >&2; exit 1
    fi ;;
  *) echo "fake-docker: unknown command" >&2; exit 125 ;;
esac
```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/fake_docker.rs` (no `mod common;` needed; every helper here returns a value or panics through `unwrap_or_else`):
  ```rust
  //! The stand-in engine on its own: what it records and answers. A daemon's
  //! use of it is in `tests/engine.rs` and the daemon's process tests.
  use std::path::Path;
  use std::process::{Command, Output, Stdio};
  use smithagents_test_support::FakeDocker;

  fn docker(fake: &FakeDocker, args: &[&str]) -> Output {
      Command::new(fake.file()).args(args).stdin(Stdio::null()).output()
          .unwrap_or_else(|e| panic!("fake-docker did not run: {e}"))
  }

  fn text(bytes: &[u8]) -> String { String::from_utf8_lossy(bytes).into_owned() }

  #[test]
  fn the_fake_is_a_guarded_stand_in_and_its_warm_up_records_nothing() {
      let source = std::fs::read_to_string(FakeDocker::source()).unwrap();
      let head: Vec<&str> = source.lines().take(5).collect();
      assert!(head[0].starts_with("#!"));
      assert!(head.iter().any(|l| l.contains("STAND_IN_WARM_UP") && l.contains("exit")));
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      assert!(fake.calls().is_empty(), "warming it ran nothing");
      assert_eq!(fake.file(), tmp.path().join("bin/docker"));
  }

  #[test]
  fn each_call_is_one_json_line_of_its_arguments_and_variable_names() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let out = Command::new(fake.file())
          .args(["version", "--format", "{{.Server.Version}}", "a \"quoted\" \\ word"])
          .env("SA_FAKE_DOCKER_MARK", "LEAK-mark-5ecret")
          .output().unwrap();
      assert!(out.status.success(), "{}", text(&out.stderr));
      let calls = fake.calls();
      assert_eq!(calls.len(), 1);
      assert_eq!(calls[0].args, ["version", "--format", "{{.Server.Version}}", "a \"quoted\" \\ word"]);
      assert!(calls[0].env.iter().any(|n| n == "SA_FAKE_DOCKER_MARK"));
      let mut sorted = calls[0].env.clone();
      sorted.sort();
      assert_eq!(calls[0].env, sorted);
      let log = std::fs::read_to_string(fake.dir().join("calls.log")).unwrap();
      assert!(!log.contains("LEAK-mark-5ecret"), "a value was recorded");
  }

  #[test]
  fn version_answers_by_its_state() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let version = |fake: &FakeDocker| docker(fake, &["version", "--format", "{{.Server.Version}}"]);
      let out = version(&fake);
      assert_eq!((out.status.code(), text(&out.stdout)), (Some(0), "27.3.1\n".to_owned()));
      fake.set("version", "20.10.24+dfsg1\n");
      assert_eq!(text(&version(&fake).stdout), "20.10.24+dfsg1\n");
      fake.set("state", "too_old");
      assert_eq!(text(&version(&fake).stdout), "19.03.12\n");
      fake.set("state", "not_running");
      let out = version(&fake);
      assert_eq!((out.status.code(), text(&out.stdout)), (Some(1), String::new()));
  }

  #[test]
  fn image_inspect_finds_only_the_images_listed() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let inspect = |fake: &FakeDocker| docker(fake, &["image", "inspect", "--format", "{{.Id}}", "smithagents-agent:1"]);
      assert_eq!(inspect(&fake).status.code(), Some(1));
      fake.set("images", "example/agent:2\nsmithagents-agent:1\n");
      let out = inspect(&fake);
      assert_eq!(out.status.code(), Some(0));
      assert!(text(&out.stdout).starts_with("sha256:"));
      fake.set("images", "smithagents-agent:10\n");
      assert_eq!(inspect(&fake).status.code(), Some(1), "a whole line, not a prefix");
  }

  #[test]
  fn an_argument_with_a_control_character_fails_loudly_and_is_not_recorded() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      for bad in ["a\nb", "a\tb", "a\u{1b}b"] {
          let out = docker(&fake, &["version", bad]);
          assert_eq!(out.status.code(), Some(97), "{bad:?}");
          assert!(text(&out.stderr).contains("control character"));
      }
      assert!(fake.calls().is_empty());
  }

  #[test]
  fn a_hang_records_its_shell_and_its_sleeping_child_and_waits() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("hang", "version");
      let mut child = Command::new(fake.file()).arg("version").stdout(Stdio::null()).spawn().unwrap();
      let pid_file = fake.dir().join("hang.pid");
      let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
      while !pid_file.is_file() {
          assert!(std::time::Instant::now() < deadline, "no hang.pid");
          std::thread::sleep(std::time::Duration::from_millis(20));
      }
      let pid: u32 = std::fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
      // hang.pid is written last: hang.child.pid is there, whole.
      let sleep = std::fs::read_to_string(fake.dir().join("hang.child.pid")).unwrap().trim().to_owned();
      let parent = Command::new("ps").args(["-o", "ppid=", "-p", &sleep]).output().unwrap();
      let parent = text(&parent.stdout).trim().to_owned();
      let waiting = child.try_wait().unwrap().is_none();
      // The leader first, then its sleep, which a kill of the leader alone leaves running;
      // both are killed before any assert, so no `sleep 600` is left behind.
      child.kill().unwrap();
      child.wait().unwrap();
      let sleep_killed = Command::new("kill").args(["-9", &sleep]).status().unwrap();
      assert!(waiting, "the hang's shell had ended instead of waiting on its sleep");
      assert_eq!(pid, child.id(), "hang.pid is the fake's own shell");
      assert_eq!(parent, pid.to_string(), "hang.child.pid is the shell's child");
      assert!(sleep_killed.success(), "the sleep ended with its leader: the hang no longer needs a group kill");
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test fake_docker 2>&1 | head -30`. Expected: `unresolved import smithagents_test_support::FakeDocker`.
- [ ] **Step 3: Write the script** above (`chmod 0755` before `git add`, so the index holds it executable), **and `FakeDocker`**: `new` makes `<root>/bin`, `<root>/docker` and `<root>/docker/bin` with `create_dir_all` (a test may pass a `root` that does not exist yet, such as `<tmp>/engine`), copies `source()` to `<root>/bin/docker`, `chmod(.., 0o755)`, then `warm(&file)`; `set` writes with `std::fs::write`; `calls` reads `calls.log` (a missing file is no call) and parses each line with `serde_json::from_str::<serde_json::Value>`, taking `args` and `env` as string arrays. Every failure panics through `unwrap_or_else(|e| panic!("…: {e}"))`: no `unwrap` or `expect` (this is not test code to clippy). Its doc says what the control folder holds, pointing at the script's header. The crate's header in `lib.rs` names `FakeDocker` among what the server's tests use, and says the daemon's process tests use it too.
- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test fake_docker` and `cargo test -p smithagents-test-support`: all pass.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 6: Commit** — `test: fake-docker, the stand-in container engine, and its record`.

---

### Task 4: `fake-docker`: volumes, `ps`, `rm`, `build` and `run`

**Files:**
- Modify: `crates/server/tests/bin/fake-docker` (the subcommands below, in the `case` before its `*)` arm; the header's list of files gains `exit`, `build`, `remotes`, `volumes/`, `containers/` and `bin/` as described here)
- Test: `crates/server/tests/fake_docker.rs`

**Interfaces:**
- Consumes: Task 3's script and `FakeDocker`; `smithagents_test_support::git`.
- Produces: what the stand-in answers (plan 2's tests use it; nothing in the daemon calls these in this plan):
  - **While `state` holds `not_running`, every subcommand fails as the real engine does** (amended 2026-12-06 from plan
    2's pre-flight, W1): the frame (Task 3's) checks `state` before its `case`: `not_running` prints `Cannot connect to
    the Docker daemon. Is the docker daemon running?` on stderr and exits 1 for `version`, `image inspect`, `volume …`,
    `ps`, `rm`, `build` and `run` alike, after the call is recorded. (Task 3's `version` already answers so; this makes
    the others follow. Nothing in Tasks 3 to 9 assumes another subcommand answers while `not_running`: checked at Task
    3's review.)
  - **A named container's command runs in a process group of its own** (amended 2026-12-06 from plan 2's pre-flight,
    S7): `run --name NAME` starts its command in the background in a NEW process group through
    `perl -e 'setpgrp(0, 0); exec @ARGV or die' -- COMMAND…` (perl is on every machine these tests run on; `set -m` in a
    subshell gives no new group under dash; never `set -m` for the whole script, which would take Task 3's hang
    `sleep 600 &` out of the fake's own group), writes that group's leader to `containers/NAME/pid`, and waits for it;
    `rm -f NAME` kills the whole group (`kill -9 -PGID`: dash's `kill` builtin takes no `--`), so the program and every
    child it started end, as with the real engine. When the command ends, the run kills what is left of its group and
    removes `pid` (the folder stays, as a stopped container's), so nothing it left keeps running and a later `rm -f`
    never signals a group id the system has since reused (Task 4's fix round). Killing the `docker` command's own process group does NOT end a named container's command (as with the
    real engine, where only `rm -f` or the end of the command does). The `rm -f` item below reads accordingly.
  - `volume create [--label K=V]... NAME`: makes `volumes/NAME/`, writes the labels to `volumes/NAME.labels` (one a line), prints NAME.
  - `volume inspect NAME...`: each name a line, exit 0, when every volume exists; else `Error: No such volume: NAME` on stderr, exit 1.
  - `volume rm [-f] NAME...`: removes each folder and its labels; a missing one is an error (exit 1) without `-f`, nothing with it.
  - `volume ls -q [--filter label=K=V]`: the volumes' names, sorted, those whose labels hold `K=V` when filtered.
  - `ps -aq [--filter label=K=V]`: the names of the containers in `containers/` (the fake's ids are its names), filtered likewise.
  - `rm -f NAME...`: for each container in `containers/NAME/`: kills its process group (`kill -9 -PGID`, the group whose leader `containers/NAME/pid` holds, when that file is there) and removes the folder; a missing one prints `Error: No such container: NAME` on stderr, exit 1.
  - `build -t NAME [--label K=V]... -`: reads the Dockerfile on stdin to `build.dockerfile`; when the file `build` holds a number other than 0, prints `fake-docker: the build failed` and exits with it; else appends NAME to `images`, prints `naming to NAME done`, exits 0.
  - `run`: the options `--rm`, `-i`, `--init` (no value) and `--name`, `--user`, `--cap-drop`, `--security-opt`, `--memory`, `--cpus`, `--pids-limit`, `--label`, `--pull`, `--tmpfs`, `--network`, `-v`, `-w`, `-e` (a value each); any other option, or one missing its value, is exit 125 (`fake-docker: unknown flag`); then the image, then the command (at least a word, else 125). In order: the file `exit`, when it holds a number, is the exit status at once (nothing runs); an image not in `images` is exit 125 (`Unable to find image 'NAME' locally`: the fake pulls nothing); `--name` of a container in `containers/` is exit 125; `-v V:P` (V a name, no `/`; a host folder is exit 125) maps P to `volumes/V/`, made when missing; `-w P` must be a mapped P (else 125) and is the command's working folder (else `root/`, made); `-e NAME` must name a variable the fake has (else exit 97, `fake-docker: -e NAME was handed but is not in its environment`), and is given to the command with its value; NAME is checked against `^[A-Za-z_][A-Za-z0-9_]*$` (else exit 97) before any `eval` reads it; `-e NAME=VALUE` is exit 97 (`fake-docker: -e NAME=VALUE puts a value on the command line`) unless NAME is `HOME` and VALUE a mapped P, which gives the command `HOME` as that volume's folder (Decision 8). The command runs with `env -i` and only: the `-e` variables, `PATH=<dir>/bin:<the fake's PATH>`, `HOME` when given, `GIT_CONFIG_NOSYSTEM=1`, and for each line `URL LOCAL` of `remotes`, `GIT_CONFIG_KEY_<i>=url.file://LOCAL.insteadOf` and `GIT_CONFIG_VALUE_<i>=URL` with `GIT_CONFIG_COUNT` (a clone and a push of URL reach the bare repository LOCAL through the file system). With `--name N` the command runs in the background with its standard input kept (`env -i … "$@" 0<&0 &`), the labels written to `containers/N/labels` BEFORE its process id is written to `containers/N/pid` (a test lists by label as soon as `pid` is there), and `pid` written whole (to `containers/N/pid.tmp`, then `mv`, so `rm -f` never reads an empty file); when it ends, a removed `containers/N/` (an `rm -f`) is exit 137, else its own status, and `--rm` removes `containers/N/`. Without `--name` the command is `exec`ed.

**Tests added by the amendment of 2026-12-06** (in `crates/server/tests/fake_docker.rs`, written failing first with
the others of Step 1):
- `every_subcommand_fails_while_not_running`: with `state` `not_running`, `version`, `image inspect`, `volume ls -q`,
  `volume inspect`, `ps -aq`, `rm -f` and `run` each exit 1 with that sentence on stderr.
- `rm_ends_a_named_container_s_children`: a named container whose command starts `sleep 600 &`, writes `$!` to a file in
  its working folder and waits; killing the `docker run` command's own group first leaves both the container's leader
  and its child alive; after `rm -f NAME` both are gone (polled with a bounded deadline, zombies counted as gone). Its
  failure path kills what it started (a drop guard), so no `sleep 600` is left behind; the same drop guard is added to
  Task 3's hang test (Task 3's review).
- Task 3's hang test still passes unchanged otherwise (its child is in the fake's own group).

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/fake_docker.rs`:
  ```rust
  fn with_image(root: &Path) -> FakeDocker {
      let fake = FakeDocker::new(root);
      fake.set("images", "smithagents-agent:1\n");
      fake
  }

  #[test]
  fn volumes_are_folders_made_listed_and_removed() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      assert!(docker(&fake, &["volume", "create", "--label", "smithagents.home=h1", "sa-1-work"]).status.success());
      assert!(docker(&fake, &["volume", "create", "sa-2-work"]).status.success());
      assert!(fake.dir().join("volumes/sa-1-work").is_dir());
      assert!(docker(&fake, &["volume", "inspect", "sa-1-work"]).status.success());
      assert_eq!(docker(&fake, &["volume", "inspect", "sa-9-work"]).status.code(), Some(1));
      assert_eq!(text(&docker(&fake, &["volume", "ls", "-q", "--filter", "label=smithagents.home=h1"]).stdout), "sa-1-work\n");
      assert_eq!(text(&docker(&fake, &["volume", "ls", "-q"]).stdout), "sa-1-work\nsa-2-work\n");
      assert_eq!(docker(&fake, &["volume", "rm", "sa-9-work"]).status.code(), Some(1));
      assert!(docker(&fake, &["volume", "rm", "-f", "sa-1-work", "sa-9-work"]).status.success());
      assert!(!fake.dir().join("volumes/sa-1-work").exists());
  }

  #[test]
  fn run_runs_its_command_in_the_work_volume_with_only_the_handed_variables() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = with_image(tmp.path());
      let out = Command::new(fake.file())
          .args(["run", "--rm", "-i", "--pull", "never", "-v", "w:/work", "-v", "h:/home/agent", "-w", "/work",
                 "-e", "HOME=/home/agent", "-e", "SA_HANDED", "smithagents-agent:1",
                 "sh", "-c", "pwd -P; printf '%s|%s|%s\\n' \"$SA_HANDED\" \"${SA_NOT_HANDED-unset}\" \"$HOME\""])
          .env("SA_HANDED", "handed value")
          .env("SA_NOT_HANDED", "not handed")
          .stdin(Stdio::null())
          .output().unwrap();
      assert!(out.status.success(), "{}", text(&out.stderr));
      let volumes = std::fs::canonicalize(fake.dir()).unwrap().join("volumes");
      assert_eq!(text(&out.stdout), format!("{}\nhanded value|unset|{}\n",
                 volumes.join("w").display(), volumes.join("h").display()));
  }

  #[test]
  fn run_refuses_a_value_on_the_command_line_a_name_it_was_not_given_and_what_it_does_not_know() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = with_image(tmp.path());
      let run = |extra: &[&str]| {
          let mut args = vec!["run", "--rm", "-i", "--pull", "never", "-v", "w:/work", "-w", "/work"];
          args.extend_from_slice(extra);
          let out = Command::new(fake.file()).args(&args).env_remove("SA_UNSET").stdin(Stdio::null()).output().unwrap();
          out.status.code()
      };
      assert_eq!(run(&["-e", "TOKEN=LEAK-5ecret", "smithagents-agent:1", "true"]), Some(97));
      assert_eq!(run(&["-e", "HOME=/somewhere", "smithagents-agent:1", "true"]), Some(97), "not a mount");
      assert_eq!(run(&["-e", "SA_UNSET", "smithagents-agent:1", "true"]), Some(97));
      assert_eq!(run(&["--privileged", "smithagents-agent:1", "true"]), Some(125));
      assert_eq!(run(&["example/missing:1", "true"]), Some(125), "the fake pulls nothing");
      assert_eq!(run(&["-v", "/tmp:/x", "smithagents-agent:1", "true"]), Some(125), "named volumes only");
      assert_eq!(run(&["smithagents-agent:1"]), Some(125), "no command");
      assert_eq!(run(&["smithagents-agent:1", "true"]), Some(0));
  }

  #[test]
  fn run_exits_as_the_exit_file_says_and_runs_nothing() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = with_image(tmp.path());
      let mark = tmp.path().join("ran");
      for code in [125, 126, 127, 137] {
          fake.set("exit", &code.to_string());
          let out = docker(&fake, &["run", "--rm", "-i", "smithagents-agent:1", "touch", mark.to_str().unwrap()]);
          assert_eq!(out.status.code(), Some(code));
      }
      assert!(!mark.exists());
      fake.set("exit", "");
      assert!(docker(&fake, &["run", "--rm", "-i", "smithagents-agent:1", "true"]).status.success());
  }

  #[test]
  fn run_clones_and_pushes_the_mapped_remote_through_the_file_system() {
      use smithagents_test_support::git;
      let tmp = tempfile::tempdir().unwrap();
      let fake = with_image(tmp.path());
      let bare = tmp.path().join("alpha.git");
      let seed = tmp.path().join("seed");
      std::fs::create_dir_all(&seed).unwrap();
      git(tmp.path(), &["init", "--bare", "-b", "main", bare.to_str().unwrap()]);
      git(&seed, &["init", "-b", "main"]);
      git(&seed, &["commit", "--allow-empty", "-m", "init"]);
      git(&seed, &["push", bare.to_str().unwrap(), "main"]);
      fake.set("remotes", &format!("https://example.test/octo/alpha.git {}\n", bare.display()));
      let base = ["run", "--rm", "-i", "--pull", "never", "-v", "sa-1-work:/work", "-v", "sa-1-home:/home/agent",
                  "-w", "/work", "-e", "HOME=/home/agent", "smithagents-agent:1"];
      let clone = [&base[..], &["git", "clone", "--single-branch", "--branch", "main",
                                "https://example.test/octo/alpha.git", "."]].concat();
      let out = docker(&fake, &clone);
      assert!(out.status.success(), "{}", text(&out.stderr));
      let push = [&base[..], &["sh", "-c", "git switch -c agent/x && echo hi > f && git add f && \
          git -c user.name=Test -c user.email=test@example.com commit -m x && git push origin agent/x"]].concat();
      let out = docker(&fake, &push);
      assert!(out.status.success(), "{}", text(&out.stderr));
      assert!(fake.dir().join("volumes/sa-1-work/f").is_file());
      git(&bare, &["rev-parse", "--verify", "agent/x"]);
  }

  #[test]
  fn rm_f_stops_a_running_container_and_its_run_ends_137() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = with_image(tmp.path());
      // `sleep 30` itself, not under `sh -c`: a `kill -9` of a shell can leave its sleep behind.
      let mut run = Command::new(fake.file())
          .args(["run", "--rm", "-i", "--name", "sa-1", "--label", "smithagents.home=h1",
                 "smithagents-agent:1", "sleep", "30"])
          .stdin(Stdio::null()).spawn().unwrap();
      let pid = fake.dir().join("containers/sa-1/pid");
      let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
      while !pid.is_file() {
          assert!(std::time::Instant::now() < deadline, "the container never started");
          std::thread::sleep(std::time::Duration::from_millis(20));
      }
      assert_eq!(text(&docker(&fake, &["ps", "-aq", "--filter", "label=smithagents.home=h1"]).stdout), "sa-1\n");
      assert_eq!(text(&docker(&fake, &["ps", "-aq", "--filter", "label=smithagents.home=h2"]).stdout), "");
      assert!(docker(&fake, &["rm", "-f", "sa-1"]).status.success());
      let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
      let status = loop {
          if let Some(status) = run.try_wait().unwrap() { break status; }
          assert!(std::time::Instant::now() < deadline, "the run did not end");
          std::thread::sleep(std::time::Duration::from_millis(20));
      };
      assert_eq!(status.code(), Some(137));
      assert_eq!(text(&docker(&fake, &["ps", "-aq"]).stdout), "");
      assert_eq!(docker(&fake, &["rm", "-f", "sa-1"]).status.code(), Some(1));
  }

  #[test]
  fn build_reads_the_dockerfile_and_adds_the_image_unless_told_to_fail() {
      use std::io::Write;
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let build = |fake: &FakeDocker| {
          let mut child = Command::new(fake.file())
              .args(["build", "-t", "smithagents-agent:1", "--label", "smithagents.image=1", "-"])
              .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
          child.stdin.take().unwrap().write_all(b"FROM example\n").unwrap();
          child.wait_with_output().unwrap()
      };
      fake.set("build", "1");
      assert_eq!(build(&fake).status.code(), Some(1));
      assert!(!std::fs::read_to_string(fake.dir().join("images")).unwrap_or_default().contains("smithagents-agent:1"));
      fake.set("build", "0");
      assert!(build(&fake).status.success());
      assert_eq!(std::fs::read_to_string(fake.dir().join("build.dockerfile")).unwrap(), "FROM example\n");
      assert!(docker(&fake, &["image", "inspect", "--format", "{{.Id}}", "smithagents-agent:1"]).status.success());
  }
  ```
- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test fake_docker 2>&1 | tail -20`. Expected: the new tests fail (`unknown command`, exit 125).
- [ ] **Step 3: Write the subcommands** as under Interfaces, in POSIX `sh` (it runs under macOS's `/bin/sh` and Debian's `dash`): no arrays, no `[[`, no `local`; the inner command's variables are put in front of the command's words with `set -- "NAME=$value" "$@"` and run as `env -i "$@"`. The header documents every control file.
- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test fake_docker`: all pass.
- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 6: Commit** — `test: fake-docker answers volumes, ps, rm, build and run`.

---

### Task 5: The plugin host: the platform's names made public, and a quiet finder

**Files:**
- Modify: `crates/plugin-host/src/secrets.rs` (the three `PLATFORM_ENV_ALLOWLIST`, one per platform, become `pub`; their values do not change)
- Modify: `crates/plugin-host/src/lib.rs` (`pub use secrets::PLATFORM_ENV_ALLOWLIST;` beside `pub use secrets::NO_AUTO_INSTALL;`)
- Modify: `crates/plugin-host/src/commands.rs` (`CommandFinder` gains `quiet: bool` and `pub fn quiet(self) -> CommandFinder`; `look_up` warns only when not quiet)
- Test: `crates/plugin-host/tests/commands.rs`, `crates/plugin-host/tests/secrets.rs`

**Interfaces:**
- Consumes: `CommandFinder::new` (the type's one struct literal), `CommandFinder::look_up` and `warn_if_group_writable_dir` (`crates/plugin-host/src/commands.rs`); the helpers of `crates/plugin-host/tests/commands.rs` (`logs`, `Logs(.0)`, `script`, `set_mode`, `group_writable_is_kept`).
- Produces (Task 6 uses both: the engine's environment keeps the names of `PLATFORM_ENV_ALLOWLIST` beside its own list, and the engine's lookup is a quiet finder, Decision 14):
  ```rust
  // crates/plugin-host/src/secrets.rs, re-exported from the crate's root
  /// Platform desktop, keyring, and SSH agent IPC variables forwarded when present.
  pub const PLATFORM_ENV_ALLOWLIST: &[&str]; // each platform's, made pub
  // crates/plugin-host/src/commands.rs
  impl CommandFinder {
      /// This finder, never warning of a folder it skips (the warning names the folder).
      pub fn quiet(self) -> CommandFinder;
  }
  ```

This task leaves the full check clean by itself: everything it adds is `pub` in a library crate and exported from its root, so nothing is unused until Task 6 (clippy's `-D warnings` refuses dead code). The engine's environment in `crates/server/src/child_env.rs` is not here but in Task 6: `child_env` is a private module of the server and its items are `pub(crate)`, so `ENGINE_ENV_ALLOWLIST`, `engine_process_env` and `set_engine_env_from` would be dead code until the check calls them.

- [ ] **Step 1: Write the failing tests.**

  In `crates/plugin-host/tests/commands.rs`, beside the test that checks the `chmod g-w` diagnostic (its `logs`, `script`, `set_mode` and `group_writable_is_kept`):
  ```rust
  #[test]
  fn a_quiet_finder_says_nothing_of_a_folder_it_skips() {
      let logs = logs();
      let root = tempfile::tempdir().unwrap();
      let dir = root.path().join("shared_775_quiet");
      fs::create_dir_all(&dir).unwrap();
      script(&dir, "quiet_engine_tool", "exit 0");
      set_mode(&dir, 0o775);
      if group_writable_is_kept(&dir) {
          return;
      }
      assert_eq!(CommandFinder::new(vec![dir.clone()]).quiet().find("quiet_engine_tool"), None);
      let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
      assert!(!text.contains("quiet_engine_tool"), "{text}");
      assert_eq!(CommandFinder::new(vec![dir]).find("quiet_engine_tool"), None);
      let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
      assert!(text.contains("quiet_engine_tool"), "a finder that is not quiet still warns: {text}");
  }
  ```
  In `crates/plugin-host/tests/secrets.rs`:
  ```rust
  #[test]
  fn the_platform_s_names_are_public_and_name_no_secret() {
      let names = smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST;
      if cfg!(unix) {
          assert!(names.contains(&"SSH_AUTH_SOCK"), "{names:?}");
      }
      for name in names {
          assert!(!name.starts_with("SMITHAGENTS_"), "{name}");
          assert!(!["TOKEN", "SECRET", "PASSWORD"].iter().any(|word| name.contains(word)), "{name}");
      }
  }
  ```
- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-plugin-host --test secrets platform 2>&1 | head -30` and `cargo test -p smithagents-plugin-host --test commands quiet 2>&1 | head -30`. Expected: `cannot find value PLATFORM_ENV_ALLOWLIST in crate smithagents_plugin_host`, and `no method named quiet`.
- [ ] **Step 3: The names.** `pub` on the three `PLATFORM_ENV_ALLOWLIST` (macOS, other unix systems, the rest), their values and doc unchanged, and the re-export from `crates/plugin-host/src/lib.rs`.
- [ ] **Step 4: The quiet finder.** `CommandFinder` gains `quiet: bool`, `false` in `new` (its one struct literal; `default()` goes through it); `quiet(self)` returns the finder with it `true`; `look_up` calls `warn_if_group_writable_dir` only when `!self.quiet`. The programs' finders do not change.
- [ ] **Step 5: Run them** — `cargo test -p smithagents-plugin-host`: all pass.
- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 7: Commit** — `feat(plugin-host): the platform's variable names made public, and a quiet command finder`.

---

### Task 6: Which file is `docker`, and the check

**Files:**
- Create: `crates/server/src/engine/mod.rs` (the module's doc; `pub mod lookup; pub mod check;`)
- Create: `crates/server/src/engine/lookup.rs` (`DOCKER`, `DOCKER_BIN_FLAG`, `engine_dirs`, `EngineLookup`, `EngineFile`; the unit test of `engine_dirs`)
- Create: `crates/server/src/engine/check.rs` (constants and sentences, `EngineVersion`, `read_version`, `EngineAnswer`, `check_engine`, the private runner; the unit test of `read_version`)
- Modify: `crates/server/src/lib.rs` (`pub mod engine;`)
- Modify: `crates/server/src/child_env.rs` (`ENGINE_ENV_ALLOWLIST`, `engine_process_env`, `set_engine_env_from`; the module's doc names the engine; tests)
- Modify: `crates/core/src/program.rs` (`EngineState`, `ImageState`, `ImageStatus`, `ContainerEngineStatus`; tests) — not yet in `ProgramsStatus` (Task 7), so the wire does not change here
- Modify: `crates/smithagentsd/tests/daemon_process.rs` (in `every_cleared_environment_keeps_both_switches`' `KEPT`, the note of `crates/server/src/child_env.rs` becomes `"an agent's process or the container engine's, no daemon"`)
- Test: `crates/server/tests/engine.rs` (new; it declares `mod common;`, whose log capture Task 7 uses)

**Interfaces:**
- Consumes: Task 5's `CommandFinder::quiet` and `PLATFORM_ENV_ALLOWLIST`; `CommandFinder::{new, with_override, never_looked_up, overridden, find}`, `CommandOverride`, `OverrideTo` (`smithagents_plugin_host`); `child_env::GroupKiller` (`of`, `stop`, `disarm`); `FakeDocker` and its `hang` control file (Task 3: the hang's shell is the group's leader and its `sleep 600` a child in the same group).
- Produces:
  ```rust
  // crates/core/src/program.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(rename_all = "snake_case")]
  pub enum EngineState { #[default] Unknown, Ready, NotInstalled, FileUnusable, NotRunning, TooOld, Guarded }
  impl EngineState { pub fn word(self) -> &'static str; }
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(rename_all = "snake_case")]
  pub enum ImageState { Present, Missing, Building, Failed }
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct ImageStatus { pub name: String, pub state: ImageState, pub sentence: Option<String> }
  /// The container engine as the daemon last found it. `Debug` prints `path` and `sentence` as
  /// `Some(..)` or `None` (the `file_unusable` sentence names the file); `state`, `version` and
  /// `image` as they are.
  #[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(default)]
  pub struct ContainerEngineStatus {
      pub state: EngineState,
      pub version: Option<String>,
      pub sentence: Option<String>,
      /// The file used (the flag's or the lookup's), when one was run.
      pub path: Option<String>,
      /// Only when `state` is `ready`.
      pub image: Option<ImageStatus>,
  }

  // crates/server/src/engine/lookup.rs
  pub const DOCKER: &str = "docker";
  pub const DOCKER_BIN_FLAG: &str = "--docker-bin";
  /// `path`'s folders, `/opt/homebrew/bin`, `/usr/local/bin`, then `<home>/.local/bin` and
  /// `<home>/.docker/bin` when `home` is given. No mise shims folder.
  pub fn engine_dirs(path: Option<&OsStr>, home: Option<&Path>) -> Vec<PathBuf>;
  /// Which file is the engine's: runs nothing. `Debug` prints no path.
  #[derive(Clone)]
  pub struct EngineLookup { finder: CommandFinder, guarded: bool }
  impl EngineLookup {
      /// A quiet `CommandFinder::new(dirs)`, `flag` as `docker`'s override, and, when `guarded`,
      /// `docker` never looked up.
      pub fn new(dirs: Vec<PathBuf>, flag: Option<CommandOverride>, guarded: bool) -> EngineLookup;
      /// `--docker-bin <file>` alone, under the guard: what a test gives.
      pub fn flagged(file: &Path) -> EngineLookup;
      pub fn flag(&self) -> Option<&CommandOverride>;
      pub fn is_guarded(&self) -> bool;
      pub fn file(&self) -> EngineFile;
  }
  /// `Debug` prints no path.
  #[derive(Clone, PartialEq, Eq)]
  pub enum EngineFile { Found { path: PathBuf, flagged: bool }, FlagUnusable(PathBuf), NotFound, Guarded }

  // crates/server/src/engine/check.rs
  pub const ENGINE_FLOOR: (u32, u32) = (20, 10);
  pub const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
  pub const OUTPUT_MAX: u64 = 4096;
  pub const BUILT_IMAGE: &str = "smithagents-agent:1";
  pub const NOT_INSTALLED: &str = "Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check.";
  pub const NOT_RUNNING: &str = "Docker is installed but not running. Start it, then press Check.";
  pub const GUARDED: &str = "Containers do not run here: this daemon was started with SMITHAGENTS_NO_ENGINE_LOOKUP=1 and no --docker-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_ENGINE_LOOKUP=0 to use containers.";
  pub fn file_unusable(file: &Path) -> String; // "The Docker program --docker-bin gives (FILE) is not a file that can be run. Start the daemon with another --docker-bin."
  pub fn too_old(version: EngineVersion) -> String; // "Docker VERSION is older than SmithAgents needs (20.10 or later)."
  pub fn image_missing(name: &str) -> String; // "The image NAME is not on this runtime. Build one in Settings, or name an image that holds git and the agent program."
  #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
  pub struct EngineVersion { pub major: u32, pub minor: u32, pub patch: u32 }
  impl std::fmt::Display for EngineVersion; // "MAJOR.MINOR.PATCH"
  impl EngineVersion { pub fn is_new_enough(self) -> bool; } // (major, minor) >= ENGINE_FLOOR
  /// Decision 11's rule.
  pub fn read_version(printed: &[u8]) -> Option<EngineVersion>;
  /// What a check found, and the file it ran. `Debug` prints no path: `status` through
  /// `ContainerEngineStatus`' own `Debug`, `file` as `Some(..)` or `None`.
  #[derive(Clone, PartialEq, Eq)]
  pub struct EngineAnswer { pub status: ContainerEngineStatus, pub file: Option<PathBuf> }
  /// Decision 10's order; `image` is the name inspected when the engine is ready; each run at most
  /// `timeout`, with `snapshot` (the daemon's environment as read once) filtered by the engine's list.
  pub async fn check_engine(lookup: &EngineLookup, image: &str, timeout: Duration,
                            snapshot: Vec<(OsString, OsString)>) -> EngineAnswer;

  // crates/server/src/child_env.rs
  pub(crate) const ENGINE_ENV_ALLOWLIST: [&str; 13] = ["PATH", "HOME", "USER", "TMPDIR", "LANG",
      "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR", "DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG",
      "DOCKER_CERT_PATH", "DOCKER_TLS_VERIFY", "DOCKER_API_VERSION"];
  /// The variables of `snapshot` whose names are in ENGINE_ENV_ALLOWLIST or PLATFORM_ENV_ALLOWLIST.
  pub(crate) fn engine_process_env(snapshot: impl IntoIterator<Item = (OsString, OsString)>)
      -> BTreeMap<OsString, OsString>;
  /// `env_clear`, then each of `engine_process_env(snapshot)`.
  pub(crate) fn set_engine_env_from(cmd: &mut Command,
      snapshot: impl IntoIterator<Item = (OsString, OsString)>) -> &mut Command;
  ```
  (The three `child_env` items are here, not in Task 5, because `child_env` is a private module: the check is their first caller, so they are never dead code.)

- [ ] **Step 1: Write the failing tests.**

  In `crates/server/src/engine/check.rs`' tests:
  ```rust
  #[test]
  fn docker_s_version_texts() {
      let v = |major, minor, patch| Some(EngineVersion { major, minor, patch });
      for (printed, read) in [
          ("27.3.1\n", v(27, 3, 1)), ("27.3.1", v(27, 3, 1)), ("  27.3.1  \n", v(27, 3, 1)),
          ("19.03.12\n", v(19, 3, 12)), ("20.10.24+dfsg1\n", v(20, 10, 24)), ("28.0.0-rc.1\n", v(28, 0, 0)),
          ("20.10\n", v(20, 10, 0)), ("1.2.3.4\n", v(1, 2, 3)), ("27.3.1\n26.1.0\n", v(27, 3, 1)),
          ("", None), ("\n", None), ("v27.3.1\n", None), ("27\n", None), ("27.\n", None), ("27.x.1\n", None),
          ("Cannot connect\n", None), ("99999999999.1.1\n", None), ("\n27.3.1\n", None),
      ] {
          assert_eq!(read_version(printed.as_bytes()), read, "{printed:?}");
      }
      assert_eq!(read_version(&[0xff, b'2', b'7']), None);
      assert_eq!(EngineVersion { major: 19, minor: 3, patch: 12 }.to_string(), "19.3.12");
      assert!(EngineVersion { major: 20, minor: 10, patch: 0 }.is_new_enough());
      assert!(EngineVersion { major: 21, minor: 0, patch: 0 }.is_new_enough());
      assert!(!EngineVersion { major: 20, minor: 9, patch: 99 }.is_new_enough());
      assert!(!EngineVersion { major: 19, minor: 3, patch: 12 }.is_new_enough());
      assert_eq!(too_old(EngineVersion { major: 19, minor: 3, patch: 0 }),
                 "Docker 19.3.0 is older than SmithAgents needs (20.10 or later).");
      assert_eq!(file_unusable(Path::new("/path/to/docker")),
                 "The Docker program --docker-bin gives (/path/to/docker) is not a file that can be run. Start the daemon with another --docker-bin.");
      assert_eq!(image_missing("smithagents-agent:1"),
                 "The image smithagents-agent:1 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.");
  }
  ```
  In `crates/server/src/engine/lookup.rs`' tests:
  ```rust
  #[test]
  fn the_engine_s_folders_are_path_then_the_usual_places() {
      assert_eq!(
          engine_dirs(Some(OsStr::new("/usr/bin:/bin")), Some(Path::new("/path/to/home"))),
          ["/usr/bin", "/bin", "/opt/homebrew/bin", "/usr/local/bin", "/path/to/home/.local/bin", "/path/to/home/.docker/bin"]
              .map(PathBuf::from)
      );
      assert_eq!(engine_dirs(None, None), ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
      assert!(!engine_dirs(Some(OsStr::new("/usr/bin")), None).iter().any(|d| d.ends_with("shims")));
  }
  ```
  In `crates/server/src/child_env.rs`' tests (its `snapshot` and `explicit` helpers):
  ```rust
  #[test]
  fn the_engine_gets_the_allowed_names_only() {
      let built = engine_process_env(snapshot(&[
          ("PATH", "/usr/bin"), ("HOME", "/path/to/home"), ("LANG", "C.UTF-8"),
          ("DOCKER_HOST", "unix:///path/to/docker.sock"), ("DOCKER_CONTEXT", "example"),
          ("DOCKER_PASSWORD", "LEAK-1"), ("AWS_SECRET_ACCESS_KEY", "LEAK-2"),
          ("SMITHAGENTS_SECRET_VAULT__TOKEN", "LEAK-3"), ("SMITHAGENTS_NO_ENGINE_LOOKUP", "1"),
          ("SMITHAGENTS_HOME", "/path/to/home/.smithagents"), ("CONTAINER_HOST", "x"),
          ("XDG_DATA_HOME", "/x"), ("LC_ALL", "C"), ("GH_TOKEN", "LEAK-4"),
      ]));
      let names: Vec<&str> = built.keys().map(|k| k.to_str().unwrap()).collect();
      assert_eq!(names, ["DOCKER_CONTEXT", "DOCKER_HOST", "HOME", "LANG", "PATH"]);
      assert_eq!(built[OsStr::new("DOCKER_HOST")], OsStr::new("unix:///path/to/docker.sock"));
      let platform = engine_process_env(
          smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST.iter().map(|n| (OsString::from(n), OsString::from("v"))));
      assert_eq!(platform.len(), smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST.len());
      assert!(ENGINE_ENV_ALLOWLIST.iter().chain(smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST)
          .all(|n| !n.starts_with("SMITHAGENTS_")));
      assert!(engine_process_env(Vec::new()).is_empty());
  }

  #[test]
  fn the_engine_s_command_is_given_exactly_what_is_built() {
      let mut cmd = Command::new("docker");
      cmd.env("SMITHAGENTS_SECRET_X__Y", "LEAK-5");
      set_engine_env_from(&mut cmd, snapshot(&[("PATH", "/usr/bin"), ("DOCKER_PASSWORD", "LEAK-6")]));
      let given = explicit(&cmd);
      assert_eq!(given.len(), 1, "{given:?}");
      assert_eq!(given.get(OsStr::new("PATH")), Some(&Some(OsStr::new("/usr/bin"))));
      assert!(cmd.as_std().get_envs().all(|(_, v)| v.is_none_or(|v| !v.to_string_lossy().contains("LEAK"))));
  }
  ```
  (`env_clear` also drops what was set on the command before, so the one variable given is the only one.)

  In `crates/core/src/program.rs`' tests:
  ```rust
  #[test]
  fn the_engine_status_is_the_designs_json_and_unknown_by_default() {
      let ready = r#"{"state": "ready", "version": "27.3.1", "sentence": null, "path": "/path/to/docker",
                      "image": {"name": "smithagents-agent:1", "state": "present", "sentence": null}}"#;
      let status: ContainerEngineStatus = serde_json::from_str(ready).unwrap();
      assert_eq!((status.state, status.image.as_ref().unwrap().state), (EngineState::Ready, ImageState::Present));
      assert_eq!(serde_json::to_value(&status).unwrap(), serde_json::from_str::<serde_json::Value>(ready).unwrap());
      assert_eq!(serde_json::to_value(ContainerEngineStatus::default()).unwrap(),
                 serde_json::json!({"state": "unknown", "version": null, "sentence": null, "path": null, "image": null}));
      assert_eq!(serde_json::from_str::<ContainerEngineStatus>("{}").unwrap(), ContainerEngineStatus::default());
      assert!(!format!("{status:?}").contains("/path/to/docker"), "Debug prints no path");
      // The `file_unusable` sentence names the file: its Debug prints neither.
      let unusable = ContainerEngineStatus {
          state: EngineState::FileUnusable,
          sentence: Some("The Docker program --docker-bin gives (/path/to/docker) is not a file that can be run. Start the daemon with another --docker-bin.".into()),
          ..ContainerEngineStatus::default()
      };
      let shown = format!("{unusable:?}");
      assert!(!shown.contains("/path/to/docker") && shown.contains("FileUnusable"), "{shown}");
      let words = [(EngineState::Unknown, "unknown"), (EngineState::Ready, "ready"),
                   (EngineState::NotInstalled, "not_installed"), (EngineState::FileUnusable, "file_unusable"),
                   (EngineState::NotRunning, "not_running"), (EngineState::TooOld, "too_old"),
                   (EngineState::Guarded, "guarded")];
      for (state, word) in words {
          assert_eq!((serde_json::to_value(state).unwrap(), state.word()), (serde_json::json!(word), word));
      }
      for (state, word) in [(ImageState::Present, "present"), (ImageState::Missing, "missing"),
                            (ImageState::Building, "building"), (ImageState::Failed, "failed")] {
          assert_eq!(serde_json::to_value(state).unwrap(), word);
      }
  }
  ```
  In `crates/server/tests/engine.rs` (new):
  ```rust
  //! The container engine through the stand-in: which file is the engine's, what a check
  //! runs and finds, and (Task 7) when the daemon checks it.
  mod common;

  use std::ffi::OsString;
  use std::path::Path;
  use std::time::{Duration, Instant};
  use smithagents_core::program::{ContainerEngineStatus, EngineState, ImageState, ImageStatus};
  use smithagents_plugin_host::{CommandOverride, OverrideTo};
  use smithagents_server::engine::check::{check_engine, image_missing, BUILT_IMAGE, GUARDED, NOT_INSTALLED, NOT_RUNNING};
  use smithagents_server::engine::lookup::{EngineFile, EngineLookup};
  use smithagents_test_support::FakeDocker;

  /// What a shell adds to the variables it was given.
  const SHELL_S_OWN: [&str; 4] = ["OLDPWD", "PWD", "SHLVL", "_"];

  /// The test process's `PATH` and nothing else: the fake's own tools need it.
  fn path_only() -> Vec<(OsString, OsString)> {
      std::env::var_os("PATH").map(|p| vec![("PATH".into(), p)]).unwrap_or_default()
  }

  fn flag(file: &Path) -> Option<CommandOverride> {
      Some(CommandOverride { flag: "--docker-bin".into(), to: OverrideTo::Path(file.to_path_buf()) })
  }

  async fn check(fake: &FakeDocker) -> ContainerEngineStatus {
      check_engine(&EngineLookup::flagged(fake.file()), BUILT_IMAGE, Duration::from_secs(10), path_only()).await.status
  }

  #[test]
  fn the_file_is_the_flag_s_else_the_folders_and_under_the_guard_the_flag_s_only() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let bin = tmp.path().join("bin");
      let found = |path: &Path, flagged| EngineFile::Found { path: path.to_path_buf(), flagged };
      assert!(EngineLookup::new(vec![bin.clone()], None, false).file() == found(fake.file(), false));
      assert!(EngineLookup::new(vec![bin.clone()], None, true).file() == EngineFile::Guarded);
      assert!(EngineLookup::new(Vec::new(), None, false).file() == EngineFile::NotFound);
      assert!(EngineLookup::new(vec![bin.clone()], flag(fake.file()), true).file() == found(fake.file(), true));
      let missing = tmp.path().join("no-docker");
      assert!(EngineLookup::new(vec![bin.clone()], flag(&missing), false).file() == EngineFile::FlagUnusable(missing.clone()));
      let plain = tmp.path().join("plain-docker");
      std::fs::copy(fake.file(), &plain).unwrap();
      smithagents_test_support::chmod(&plain, 0o644);
      assert!(EngineLookup::new(Vec::new(), flag(&plain), true).file() == EngineFile::FlagUnusable(plain.clone()));
      let named = Some(CommandOverride { flag: "--docker-bin".into(), to: OverrideTo::Name("docker-dev".into()) });
      assert!(EngineLookup::new(vec![bin], named, true).file() == EngineFile::NotFound);
      assert!(EngineLookup::flagged(fake.file()).is_guarded());
      assert!(!format!("{:?}", EngineLookup::flagged(fake.file())).contains(&tmp.path().display().to_string()));
      assert!(!format!("{:?}", EngineFile::FlagUnusable(missing)).contains("no-docker"));
      assert!(fake.calls().is_empty(), "a lookup runs nothing");
  }

  #[tokio::test]
  async fn the_engine_s_answers_and_their_states() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let path = Some(fake.file().display().to_string());
      let ready = |version: &str, image: ImageStatus| ContainerEngineStatus {
          state: EngineState::Ready, version: Some(version.into()), sentence: None, path: path.clone(), image: Some(image),
      };
      let missing = ImageStatus { name: BUILT_IMAGE.into(), state: ImageState::Missing, sentence: Some(image_missing(BUILT_IMAGE)) };
      assert_eq!(check(&fake).await, ready("27.3.1", missing.clone()));
      let calls = fake.calls();
      assert_eq!(calls.iter().map(|c| c.args.clone()).collect::<Vec<_>>(), [
          vec!["version", "--format", "{{.Server.Version}}"],
          vec!["image", "inspect", "--format", "{{.Id}}", "smithagents-agent:1"],
      ]);
      fake.set("images", "smithagents-agent:1\n");
      let present = ImageStatus { name: BUILT_IMAGE.into(), state: ImageState::Present, sentence: None };
      assert_eq!(check(&fake).await, ready("27.3.1", present.clone()));
      for (printed, shown) in [("20.10.24+dfsg1\n", "20.10.24"), ("28.0.0-rc.1\n", "28.0.0"), ("20.10\n", "20.10.0")] {
          fake.set("version", printed);
          assert_eq!(check(&fake).await, ready(shown, present.clone()), "{printed:?}");
      }
      let not_running = ContainerEngineStatus {
          state: EngineState::NotRunning, version: None, sentence: Some(NOT_RUNNING.into()), path: path.clone(), image: None,
      };
      for printed in ["", "\n", "v27.3.1\n", "27\n", "Cannot connect\n"] {
          fake.set("version", printed);
          assert_eq!(check(&fake).await, not_running, "{printed:?}");
      }
      std::fs::remove_file(fake.dir().join("version")).unwrap();
      fake.set("state", "not_running");
      let before = fake.calls().len();
      assert_eq!(check(&fake).await, not_running);
      assert_eq!(fake.calls().len(), before + 1, "no image inspect when not ready");
      fake.set("state", "too_old");
      assert_eq!(check(&fake).await, ContainerEngineStatus {
          state: EngineState::TooOld, version: Some("19.3.12".into()),
          sentence: Some("Docker 19.3.12 is older than SmithAgents needs (20.10 or later).".into()),
          path, image: None,
      });
  }

  #[tokio::test]
  async fn the_states_that_run_nothing() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let at = |lookup: EngineLookup| async move {
          check_engine(&lookup, BUILT_IMAGE, Duration::from_secs(10), path_only()).await
      };
      let guarded = at(EngineLookup::new(vec![tmp.path().join("bin")], None, true)).await;
      assert_eq!((guarded.status.state, guarded.status.sentence.as_deref(), guarded.file),
                 (EngineState::Guarded, Some(GUARDED), None));
      let none = at(EngineLookup::new(Vec::new(), None, false)).await;
      assert_eq!((none.status.state, none.status.sentence.as_deref()), (EngineState::NotInstalled, Some(NOT_INSTALLED)));
      let missing = tmp.path().join("no-docker");
      let unusable = at(EngineLookup::flagged(&missing)).await;
      assert_eq!(unusable.status, ContainerEngineStatus {
          state: EngineState::FileUnusable,
          sentence: Some(format!("The Docker program --docker-bin gives ({}) is not a file that can be run. Start the daemon with another --docker-bin.", missing.display())),
          ..ContainerEngineStatus::default()
      });
      assert_eq!(unusable.file, None);
      // Its sentence names the file; neither its Debug nor the status's prints it.
      assert!(!format!("{unusable:?}").contains("no-docker"), "EngineAnswer's Debug printed the file");
      assert!(!format!("{:?}", unusable.status).contains("no-docker"), "the status's Debug printed the file");
      assert!(fake.calls().is_empty());
  }

  #[tokio::test]
  async fn a_file_that_cannot_start_is_not_installed_from_the_folders_and_unusable_from_the_flag() {
      let tmp = tempfile::tempdir().unwrap();
      let bin = tmp.path().join("bin");
      std::fs::create_dir(&bin).unwrap();
      let docker = bin.join("docker");
      // Never runs: its interpreter is not there, so the start itself fails.
      std::fs::write(&docker, "#!/nonexistent/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n").unwrap();
      smithagents_test_support::chmod(&docker, 0o755);
      let from_folders = check_engine(&EngineLookup::new(vec![bin], None, false), BUILT_IMAGE, Duration::from_secs(10), path_only()).await;
      assert_eq!((from_folders.status.state, from_folders.status.sentence.as_deref()), (EngineState::NotInstalled, Some(NOT_INSTALLED)));
      let from_flag = check_engine(&EngineLookup::flagged(&docker), BUILT_IMAGE, Duration::from_secs(10), path_only()).await;
      assert_eq!(from_flag.status.state, EngineState::FileUnusable);
      // Neither ran: no `path` and no `file`, as for a flag whose file is not there (Decision 10).
      for answer in [&from_folders, &from_flag] {
          assert_eq!((answer.status.path.as_deref(), answer.file.as_deref()), (None, None));
      }
  }

  #[tokio::test]
  async fn the_engine_sees_only_its_allowed_names() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let mut snapshot = path_only();
      for (name, value) in [("HOME", "/path/to/home"), ("DOCKER_HOST", "unix:///path/to/docker.sock"),
                            ("DOCKER_PASSWORD", "LEAK-docker-5ecret"), ("AWS_SECRET_ACCESS_KEY", "LEAK-aws-5ecret"),
                            ("SMITHAGENTS_SECRET_VAULT__TOKEN", "LEAK-vault-5ecret"),
                            ("SMITHAGENTS_NO_ENGINE_LOOKUP", "1"), ("SSH_AUTH_SOCK", "/path/to/agent.sock")] {
          snapshot.push((name.into(), value.into()));
      }
      let answer = check_engine(&EngineLookup::flagged(fake.file()), BUILT_IMAGE, Duration::from_secs(10), snapshot).await;
      assert_eq!(answer.status.state, EngineState::Ready);
      for call in fake.calls() {
          let names: Vec<&str> = call.env.iter().map(String::as_str).filter(|n| !SHELL_S_OWN.contains(n)).collect();
          assert_eq!(names, ["DOCKER_HOST", "HOME", "PATH", "SSH_AUTH_SOCK"], "{:?}", call.args);
      }
      let log = std::fs::read_to_string(fake.dir().join("calls.log")).unwrap();
      assert!(!log.contains("LEAK-"), "{log}");
  }

  #[tokio::test]
  async fn a_hung_engine_is_not_running_within_its_time() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("hang", "version");
      let started = Instant::now();
      // 2 s: the fake records its call before it hangs, which takes a while under the gate's load.
      let answer = check_engine(&EngineLookup::flagged(fake.file()), BUILT_IMAGE, Duration::from_secs(2), path_only()).await;
      assert_eq!(answer.status.state, EngineState::NotRunning);
      // 2 s, then the group's stop (at most STOP_GRACE before its kill): well under 8 s.
      assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
      // hang.pid is written last, whole: when it is there, hang.child.pid is too.
      let leader = std::fs::read_to_string(fake.dir().join("hang.pid"))
          .unwrap_or_else(|e| panic!("the fake never reached its hang within the check's 2 s: {e}"));
      let child = std::fs::read_to_string(fake.dir().join("hang.child.pid")).unwrap();
      // Both were killed: the leader (the fake's shell) and its `sleep 600`, which only a kill of
      // the whole process group reaches. Each is gone, or a zombie not reaped yet.
      for pid in [leader.trim(), child.trim()] {
          let deadline = Instant::now() + Duration::from_secs(5);
          loop {
              let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
              let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
              if stat.is_empty() || stat.starts_with('Z') { break; }
              if Instant::now() >= deadline {
                  // Leave no `sleep 600` behind, then fail.
                  let _ = std::process::Command::new("kill").args(["-9", pid]).status();
                  panic!("process {pid} of the hung engine is still running: {stat}");
              }
              tokio::time::sleep(Duration::from_millis(50)).await;
          }
      }
  }
  ```
  (`path_only`, `flag` and `check` are helpers: no `unwrap`. `SSH_AUTH_SOCK` is in `PLATFORM_ENV_ALLOWLIST` on macOS and other unix systems alike.)
- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-server --test engine 2>&1 | head -30`. Expected: `could not find engine in smithagents_server`.
- [ ] **Step 3: The core types**, as under Interfaces; `ContainerEngineStatus`'s `Debug` is written by hand: `state`, `version` and `image` as they are, `path` and `sentence` each as `Some(..)` or `None` (the `file_unusable` sentence holds the flag's file, and a new `Debug` never prints a path).
- [ ] **Step 4: The engine's environment** in `child_env.rs` as under Interfaces (the only `env_clear` of this plan; the file is in the cleared-environments list, whose note this task updates): `engine_process_env` keeps a name that is in `ENGINE_ENV_ALLOWLIST` or in Task 5's `smithagents_plugin_host::PLATFORM_ENV_ALLOWLIST` (the constant itself stays the thirteen names).
- [ ] **Step 5: The lookup.** `engine_dirs` appends to the split `path` (`std::env::split_paths`) the four places; `EngineLookup::new` is `CommandFinder::new(dirs).quiet()`, then `with_override(DOCKER, flag)` when given, then `never_looked_up(DOCKER)` when `guarded`. `file()` follows Decision 10 using `overridden(DOCKER)` and `find(DOCKER)`: an `OverrideTo::Path` that `find` refuses is `FlagUnusable(path)`; an `OverrideTo::Name` not found is `NotFound`; no override and `guarded` is `Guarded` (without a look at any folder).
- [ ] **Step 6: The check.** `read_version` as Decision 11 (`std::str::from_utf8` of the first line, else `None`). `check_engine`: `lookup.file()`; `Guarded`, `NotFound` and `FlagUnusable` answer at once with their sentence and no `path`; a found file is run with `["version", "--format", "{{.Server.Version}}"]`, then, when ready, with `["image", "inspect", "--format", "{{.Id}}", image]`. The private runner, beside it (split so no function is over about 100 lines):
  ```rust
  /// What a run of the engine gave: whether it exited 0, and at most OUTPUT_MAX bytes of its standard output.
  struct Ran { success: bool, stdout: Vec<u8> }
  enum RunFailed { Start, TimedOut }
  async fn run_engine(file: &Path, args: &[&str], timeout: Duration, snapshot: &[(OsString, OsString)])
      -> Result<Ran, RunFailed>;
  ```
  It builds a `tokio::process::Command` of `file` with `args`, `set_engine_env_from(&mut cmd, snapshot.iter().cloned())`, standard input null, standard output piped, standard error null (never read), `kill_on_drop(true)`, and `process_group(0)` (`#[cfg(unix)]`); a spawn that fails is `RunFailed::Start` (its error is not kept: it can name the file). A `GroupKiller::of(child.id())` is declared after the child; standard output is read with `AsyncReadExt::take(OUTPUT_MAX)` into the kept bytes and the rest then drained into `tokio::io::sink()` (read to its end and dropped, so an engine that prints more than 4 KiB never blocks on a full pipe and reads `not_running` after its time), joined with `child.wait()` under `tokio::time::timeout(timeout, …)`; on the time's end `group.stop().await` and `RunFailed::TimedOut`; on an exit `group.disarm()`. The mapping to states is Decision 10's, every sentence from the constants above. `EngineAnswer.file` is the file run (also for `not_running` and `too_old`), `status.path` its `display()` text; a file that could not start (`RunFailed::Start`: `file_unusable` for a flag's, `not_installed` for a lookup's) has neither, as `FlagUnusable` and `NotFound` have neither (its sentence names the file). `EngineAnswer`'s `Debug` is written by hand: `status` through `ContainerEngineStatus`' `Debug`, `file` as `Some(..)` or `None`.
- [ ] **Step 7: Show the group kill is needed.** Remove `process_group(0)` and the `GroupKiller` lines (a local edit, never committed: `kill_on_drop` then kills the fake's shell alone) and run `cargo test -p smithagents-server --test engine a_hung_engine`: it must fail on the hang's `sleep 600` (the test kills that process before it fails). Undo the edit; the test passes again. The builder's report shows both runs.
- [ ] **Step 8: Run them** — `cargo test -p smithagents-core program`, `cargo test -p smithagents-server --lib engine`, `cargo test -p smithagents-server --lib child_env`, `cargo test -p smithagents-server --test engine`, `cargo test -p smithagents-server --test vocabulary`, and `cargo test -p smithagentsd --test daemon_process every_cleared_environment`: all pass.
- [ ] **Step 9: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 10: Commit** — `feat(server): find the container engine and check it, with its own variables only`.

---

### Task 7: The engine's service and `container_engine` in the programs status

**Files:**
- Create: `crates/server/src/engine/service.rs` (`ContainerEngine`, `ReadyEngine`)
- Modify: `crates/server/src/engine/mod.rs` (`mod service; pub use service::{ContainerEngine, ReadyEngine};`)
- Modify: `crates/core/src/program.rs` (`ProgramsStatus` gains `container_engine`; its test `EXAMPLE` gains the design's member; a test)
- Modify: `crates/core/src/lib.rs` (the history line gains `; container_engine in the programs status`)
- Modify: `crates/server/src/programs.rs` (`ProgramService` gains `engine: Option<ContainerEngine>`, `with_engine`; `current_status`, `status` and `check` carry the engine)
- Modify: `tools/contractgen/src/lib.rs` (`collect_schemas`: `ContainerEngineStatus`, `EngineState`, `ImageState`, `ImageStatus`)
- Modify (generated): the three wire files
- Test: `crates/server/tests/engine.rs`, `crates/server/tests/api.rs` (`Setup` gains `docker`; `Fx` gains `docker: Option<FakeDocker>`; the programs test gains a line; two tests)

**Interfaces:**
- Consumes: Task 6's `EngineLookup`, `check_engine`, `EngineAnswer`, `BUILT_IMAGE`, `CHECK_TIMEOUT`, `ContainerEngineStatus`; Task 2's `Store::has_open_container_agent`; `Store::agent_defaults`; `USABLE_FOR`, `REFUSES_FOR` (`crate::programs`).
- Produces:
  ```rust
  // crates/core/src/program.rs — ProgramsStatus gains, after `git`:
  #[serde(default)] pub container_engine: ContainerEngineStatus,

  // crates/server/src/engine/service.rs
  /// The container engine of this daemon: the answer of its last check, kept, and whether
  /// anything wants it (an open container agent, or `container` the default isolation).
  /// Runs `docker` only from `check` and `ready`, and `check` only when it is wanted.
  /// `Debug` prints no path.
  #[derive(Clone)]
  pub struct ContainerEngine { inner: Arc<Inner> }
  /// The engine, ready: what plan 2 runs. `Debug` prints no path.
  #[derive(Clone, PartialEq, Eq)]
  pub struct ReadyEngine { pub file: PathBuf, pub version: String, pub image: ImageStatus }
  impl ContainerEngine {
      /// Each run at most CHECK_TIMEOUT.
      pub fn new(lookup: EngineLookup, store: Store) -> ContainerEngine;
      /// Each run at most `timeout` (tests).
      pub fn with_timeout(lookup: EngineLookup, store: Store, timeout: Duration) -> ContainerEngine;
      /// Reads from the store whether the engine is wanted and keeps it for `status`; runs nothing.
      pub async fn settle(&self) -> bool;
      /// From what is kept, runs and reads nothing: `unknown` unless wanted, then the answer held, else `unknown`.
      pub fn status(&self) -> ContainerEngineStatus;
      /// When wanted: runs the check (one at a time), keeps and returns its answer.
      /// When not: runs nothing and returns `unknown`.
      pub async fn check(&self) -> ContainerEngineStatus;
      /// `ready_with(USABLE_FOR, REFUSES_FOR)`.
      ///
      /// # Errors
      ///
      /// The status that is not `ready`, with its sentence.
      pub async fn ready(&self) -> Result<ReadyEngine, ContainerEngineStatus>;
      /// For the first container agent of a daemon's run, as plan 2 makes it (ruling (c): runs
      /// `docker` wanted or not, and is not a breach of the "never before" rule): a ready answer younger than `usable_for`
      /// is used, a refusal younger than `refuses_for` is answered, else it checks again.
      ///
      /// # Errors
      ///
      /// The status that is not `ready` (held or found by the check), with its sentence.
      pub async fn ready_with(&self, usable_for: Duration, refuses_for: Duration)
          -> Result<ReadyEngine, ContainerEngineStatus>;
  }

  // crates/server/src/programs.rs
  impl ProgramService {
      /// This service, its status carrying `engine`'s and its check checking it (Decision 15).
      pub fn with_engine(self, engine: ContainerEngine) -> ProgramService;
  }
  ```

- [ ] **Step 1: Write the failing tests.**

  In `crates/core/src/program.rs`' tests, `EXAMPLE` gains, after its `"git"` member, `"container_engine": {"state": "ready", "version": "27.3.1", "sentence": null, "path": "/path/to/docker", "image": {"name": "smithagents-agent:1", "state": "present", "sentence": null}}` (so `the_designs_json_reads_and_writes_back_equal` covers it), and:
  ```rust
  #[test]
  fn a_status_from_a_daemon_before_the_engine_reads_it_unknown() {
      let mut old: serde_json::Value = serde_json::from_str(EXAMPLE).unwrap();
      old.as_object_mut().unwrap().remove("container_engine");
      let status: ProgramsStatus = serde_json::from_value(old).unwrap();
      assert_eq!(status.container_engine, ContainerEngineStatus::default());
  }
  ```
  In `crates/server/tests/engine.rs`:
  ```rust
  use smithagents_core::agent::{Agent, Isolation};
  use smithagents_core::intent::{AgentDefaults, IsolationSettings, ContainerSettings};
  use smithagents_server::engine::ContainerEngine;
  use smithagents_server::store::Store;

  /// A store and an engine over the stand-in; the store's defaults as `default` says.
  async fn engine_over(fake: &FakeDocker, default: Isolation, image: Option<&str>) -> (Store, ContainerEngine) {
      let store = Store::open_in_memory().await.unwrap_or_else(|e| panic!("store: {e}"));
      let defaults = AgentDefaults {
          isolation: IsolationSettings {
              default,
              container: ContainerSettings { image: image.map(Into::into), ..ContainerSettings::default() },
          },
          ..AgentDefaults::default()
      };
      store.set_setting("agent_defaults", &defaults).await.unwrap_or_else(|e| panic!("defaults: {e}"));
      let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), store.clone());
      (store, engine)
  }

  #[tokio::test]
  async fn nothing_wanted_runs_nothing() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let (_store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
      assert!(!engine.settle().await);
      assert_eq!(engine.status(), ContainerEngineStatus::default());
      assert_eq!(engine.check().await, ContainerEngineStatus::default());
      assert_eq!(engine.status(), ContainerEngineStatus::default());
      assert!(fake.calls().is_empty(), "nothing wanted: nothing ran");
  }

  #[tokio::test]
  async fn a_container_default_wants_the_engine_and_only_a_check_runs_it() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
      assert!(engine.settle().await);
      assert_eq!(engine.status(), ContainerEngineStatus::default(), "nothing held: unknown");
      assert!(fake.calls().is_empty(), "a read runs nothing");
      let checked = engine.check().await;
      assert_eq!((checked.state, checked.version.as_deref()), (EngineState::Ready, Some("27.3.1")));
      assert_eq!(engine.status(), checked);
      assert_eq!(fake.calls().len(), 2);
  }

  #[tokio::test]
  async fn an_open_container_agent_wants_the_engine_and_a_closed_one_does_not() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let (store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
      let repo = Repo {
          id: RepoId::new(),
          path: "/repos/engine".into(),
          source_control: Some(SourceControl::Git { default_branch: "main".into() }),
          created_at: chrono::Utc::now(),
      };
      store.insert_repo(&repo).await.unwrap();
      let agent = Agent {
          id: AgentId::new(),
          name: "Mars".into(),
          color: palette()[0],
          repo_id: repo.id,
          worktree_path: "/path/to/home/containers/mars".into(),
          branch: Some("agent/mars".into()),
          harness_session_id: None,
          state: AgentState::Idle,
          created_at: chrono::Utc::now(),
          closed_at: None,
          intent_id: None,
          program: AgentProgram::ClaudeCode,
          isolation: Isolation::Container,
          delivery: None,
      };
      store.insert_agent(&agent).await.unwrap();
      assert!(engine.settle().await);
      store.close_agent(agent.id, chrono::Utc::now()).await.unwrap();
      assert!(!engine.settle().await);
      assert!(fake.calls().is_empty());
  }

  #[tokio::test]
  async fn the_image_the_settings_name_is_the_one_inspected() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let (_store, engine) = engine_over(&fake, Isolation::Container, Some("example/agent:2")).await;
      let checked = engine.check().await;
      assert_eq!(checked.image, Some(ImageStatus {
          name: "example/agent:2".into(), state: ImageState::Missing,
          sentence: Some("The image example/agent:2 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.".into()),
      }));
      assert_eq!(fake.calls()[1].args.last().map(String::as_str), Some("example/agent:2"));
  }

  #[tokio::test]
  async fn ready_uses_an_answer_while_it_is_young_and_checks_again_after() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("images", "smithagents-agent:1\n");
      // `ready` does not ask whether the engine is wanted: plan 2 calls it as it makes the first
      // container agent (ruling (c) in the Global Constraints). Nothing in the daemon calls it here.
      let (_store, engine) = engine_over(&fake, Isolation::Worktree, None).await;
      let ready = engine.ready().await.unwrap();
      assert_eq!((ready.file.as_path(), ready.version.as_str(), ready.image.state),
                 (fake.file(), "27.3.1", ImageState::Present));
      assert!(!format!("{ready:?}").contains(&tmp.path().display().to_string()), "Debug prints no path");
      let ran = fake.calls().len();
      engine.ready_with(Duration::from_secs(60), Duration::from_secs(10)).await.unwrap();
      assert_eq!(fake.calls().len(), ran, "a young answer is used");
      engine.ready_with(Duration::ZERO, Duration::from_secs(10)).await.unwrap();
      assert_eq!(fake.calls().len(), ran + 2, "an old one is checked again");
      fake.set("state", "not_running");
      let refused = engine.ready_with(Duration::ZERO, Duration::from_secs(10)).await.unwrap_err();
      assert_eq!(refused.state, EngineState::NotRunning);
      let ran = fake.calls().len();
      assert_eq!(engine.ready_with(Duration::ZERO, Duration::from_secs(10)).await.unwrap_err(), refused);
      assert_eq!(fake.calls().len(), ran, "a young refusal is answered");
      fake.set("state", "ready");
      engine.ready_with(Duration::ZERO, Duration::ZERO).await.unwrap();
      assert_eq!(fake.calls().len(), ran + 2, "an old refusal is checked again");
  }

  #[tokio::test]
  async fn a_check_logs_its_state_word_and_nothing_the_engine_said() {
      let logs = common::logs::logs();
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("version", "27.3.1-check-log-marker\n");
      let (_store, engine) = engine_over(&fake, Isolation::Container, Some("example/log-marker:1")).await;
      assert_eq!(engine.check().await.state, EngineState::Ready);
      let text = logs.text();
      assert!(text.lines().any(|l| l.contains("container engine checked") && l.contains("state=ready")), "{text}");
      assert!(!text.contains("check-log-marker"), "what the engine printed was logged");
      assert!(!text.contains("example/log-marker"), "the image's name was logged");
      assert!(!text.contains(&tmp.path().display().to_string()), "a path was logged");
  }
  ```
  (Its imports: `smithagents_core::agent::{AgentProgram, AgentState, Repo, SourceControl}`, `smithagents_core::ids::{AgentId, RepoId}`, `smithagents_core::palette::palette`. `engine_over` is a helper: it panics through `unwrap_or_else`, never `unwrap`.)

  In `crates/server/tests/api.rs`: `Setup` gains `/// A container engine is connected to the program status, over a fake-docker of the test's own (implies programs). docker: bool,`; when it is set, `fixture_with` makes `FakeDocker::new(&tmp.path().join("engine"))` and builds the program service as `ProgramService::new(manager.clone()).with_engine(ContainerEngine::new(EngineLookup::flagged(fake.file()), store.clone()))`, and `Fx` keeps the fake (`docker: Option<FakeDocker>`). `the_programs_are_read_without_a_check_and_in_order` gains `assert_eq!(body["container_engine"]["state"], "unknown");`. Then:
  ```rust
  #[tokio::test]
  async fn the_program_routes_run_no_engine_without_a_container_default() {
      let setup = Setup { programs: true, docker: true, ..Setup::default() };
      let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
      let unknown = json!({"state": "unknown", "version": null, "sentence": null, "path": null, "image": null});
      let (status, body) = fx.call(Method::GET, "/v1/programs", None).await;
      assert_eq!((status, body["container_engine"].clone()), (StatusCode::OK, unknown.clone()), "{body}");
      let (status, body) = fx.call(Method::POST, "/v1/programs/check", Some(json!({}))).await;
      assert_eq!((status, body["container_engine"].clone()), (StatusCode::OK, unknown), "{body}");
      assert!(fx.docker.as_ref().unwrap().calls().is_empty(), "nothing wants the engine: it never ran");
  }

  #[tokio::test]
  async fn with_a_container_default_a_check_reads_the_engine_and_the_image() {
      let setup = Setup { programs: true, docker: true, ..Setup::default() };
      let fx = fixture_with(FakeHarness::scripted(vec![]), 1024, setup).await;
      let fake = fx.docker.as_ref().unwrap();
      let (status, body) = fx.call(Method::PUT, "/v1/settings/agent-defaults",
                                   Some(json!({ "queue_limit": null, "isolation": { "default": "container" } }))).await;
      assert_eq!(status, StatusCode::OK, "{body}");
      let (_, body) = fx.call(Method::GET, "/v1/programs", None).await;
      assert_eq!(body["container_engine"]["state"], "unknown", "a read runs nothing");
      assert!(fake.calls().is_empty());
      let (status, body) = fx.call(Method::POST, "/v1/programs/check", Some(json!({}))).await;
      assert_eq!(status, StatusCode::OK, "{body}");
      assert_eq!(body["container_engine"], json!({
          "state": "ready", "version": "27.3.1", "sentence": null,
          "path": fake.file().display().to_string(),
          "image": { "name": "smithagents-agent:1", "state": "missing",
                     "sentence": "The image smithagents-agent:1 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program." },
      }));
      assert_eq!(fx.call(Method::GET, "/v1/programs", None).await.1["container_engine"], body["container_engine"]);
      assert_eq!(fake.calls().len(), 2);
  }
  ```
- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-server --test engine 2>&1 | head -30`. Expected: `cannot find ContainerEngine in engine`.
- [ ] **Step 3: The service.** `Inner { lookup: EngineLookup, store: Store, timeout: Duration, wanted: AtomicBool, held: std::sync::Mutex<Option<(Instant, EngineAnswer)>>, last_state: std::sync::Mutex<Option<EngineState>>, checking: tokio::sync::Mutex<()> }` (each `std::sync::Mutex` taken with `.lock().unwrap_or_else(PoisonError::into_inner)` and never held across an `.await`). A private `async fn need(&self) -> Option<String>` reads `store.agent_defaults()` and `store.has_open_container_agent()`: wanted when the default is `Isolation::Container` or the answer is `true`; then `Some(image)` (the settings' image, else `BUILT_IMAGE`); it stores the flag; a store error is not wanted, logged once at `warn` as `the container engine's need could not be read from the store` (the error itself is not logged). `settle` is `need().await.is_some()`. `check`: `need`, else `ContainerEngineStatus::default()`; then under `checking`, `check_engine(&lookup, &image, timeout, std::env::vars_os().collect())`, held with `Instant::now()`, logged as the Global Constraints say (`tracing::info!(state = %answer.status.state.word(), "container engine checked")` when the word differs from `last_state`, `debug!` otherwise). `ready_with` reads the image name from the store (the default's member, else `BUILT_IMAGE`) whether or not the engine is wanted, then follows its doc; a ready answer becomes `ReadyEngine { file, version, image }` (a ready answer always has all three; one that has not is answered as the refusal it holds). `Debug` of both types is written by hand.
- [ ] **Step 4: The programs status.** `ProgramsStatus` gains `container_engine`. `ProgramService::new` sets `engine: None`; `with_engine` sets it; `current_status` fills `container_engine` with `engine.status()` or the default; `status()` calls `engine.settle().await` before deriving (still runs nothing); `check()` runs the engine's `check()` beside `check_programs(false, true)` (`futures::future::join`), then derives and publishes as today. `start()` and `without_times` do not change (the engine's status has no time; at the start it is `unknown`, so nothing more is published).
- [ ] **Step 5: The wire files.** Add `("ContainerEngineStatus", …)`, `("EngineState", …)`, `("ImageState", …)` and `("ImageStatus", …)` to `collect_schemas` in name order (four more), extend the history line, `cargo run -p contractgen -- generate` and `-- check` (exit 0), `cargo test -p smithagents-core --test wire_schema`.
- [ ] **Step 6: Run them** — `cargo test -p smithagents-core program`, `cargo test -p smithagents-server --test engine`, `cargo test -p smithagents-server --test api program`, `cargo test -p smithagents-server --test programs`: all pass.
- [ ] **Step 7: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 8: Commit** the code and the three generated files — `feat(server): the container engine in the programs status, checked only when wanted`.

---

### Task 8: The daemon's `--docker-bin` and the engine's guard

**Files:**
- Modify: `crates/server/src/engine/mod.rs` (`pub const NO_ENGINE_LOOKUP: &str = "SMITHAGENTS_NO_ENGINE_LOOKUP";`, with a doc as `NO_PROGRAM_LOOKUP`'s in `crates/server/src/plugins/agents.rs`)
- Modify: `crates/smithagentsd/src/main.rs` (`USAGE`; `Options` gains `docker_bin`; `parse_args`; new `engine_lookup`, `ENGINE_GUARD_NOTICE`, `engine_guard_notice`; `run()` builds the engine and gives it to the program service; unit tests, including the two that build `Options { … }` with every field, `defaults_without_flags` and `all_flags`)
- Modify: `crates/smithagentsd/src/remote_ops.rs` (`WRAPPER_FLAGS` gains `"--docker-bin"`: six; its test `wrapper_flags_before_subcommand_are_skipped` gains a case)
- Modify: `.cargo/config.toml` (the variable and its paragraph)
- Modify: `crates/smithagentsd/tests/daemon_process.rs` (`Daemon::spawn_in_env` sets the third switch; its comment says three)
- Modify: `crates/server/tests/common/copied_daemon.rs` (its `SpawnOptions`' `env` gains `("SMITHAGENTS_NO_ENGINE_LOOKUP".into(), "1".into())`)
- Modify: `tools/test-support/src/remote.rs` (`wrapper_text` exports the third switch before `exec`; its doc and its test `the_wrapper_exports_the_program_guard_and_still_passes_the_three_flags` say so)

**Interfaces:**
- Consumes: `EngineLookup::new`, `engine_dirs`, `DOCKER`, `DOCKER_BIN_FLAG` (Task 6), `ContainerEngine::new`, `ProgramService::with_engine` (Task 7), `CommandOverride::from_flag`, `flag_value`, `program_finder` (to show the flag does not reach it).
- Produces:
  ```rust
  // crates/server/src/engine/mod.rs
  /// The environment variable that, when exactly `1`, keeps the daemon from finding the container
  /// engine anywhere but where `--docker-bin` gives it.
  pub const NO_ENGINE_LOOKUP: &str = "SMITHAGENTS_NO_ENGINE_LOOKUP";

  // crates/smithagentsd/src/main.rs
  // Options gains: `--docker-bin`: what the command `docker` is, as `--claude-bin` is for `claude`.
  // Defaults to the command's own name, which overrides nothing.
  docker_bin: PathBuf,
  /// The engine's lookup: `--docker-bin` (an override), else the engine's folders from the daemon's
  /// `PATH` and `HOME`; when `no_lookup`, the value of NO_ENGINE_LOOKUP, is exactly `1`, the flag only.
  fn engine_lookup(opts: &Options, no_lookup: Option<&OsStr>) -> EngineLookup;
  /// What a daemon under the engine guard logs once, at `info`, when it starts; no path.
  const ENGINE_GUARD_NOTICE: &str = "SMITHAGENTS_NO_ENGINE_LOOKUP is 1: docker is found only where \
                                     --docker-bin gives it, and with no --docker-bin containers do not run";
  fn engine_guard_notice(no_lookup: Option<&OsStr>) -> Option<&'static str>;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/smithagentsd/src/main.rs`' tests (its `parse` helper and the `opts` closure the flag tests use):
  ```rust
  #[test]
  fn docker_bin_is_read_and_overrides_docker_only() {
      use smithagents_plugin_host::OverrideTo;
      let opts = |args: &[&str]| match parse(args) {
          Ok(Invocation::Run(o)) => o,
          other => panic!("{other:?}"),
      };
      assert_eq!(opts(&[]).docker_bin, PathBuf::from("docker"));
      assert_eq!(engine_lookup(&opts(&[]), None).flag(), None, "the default overrides nothing");
      let path = engine_lookup(&opts(&["--docker-bin", "/path/to/docker"]), None);
      assert_eq!(path.flag().map(|o| (o.flag.as_str(), &o.to)),
                 Some(("--docker-bin", &OverrideTo::Path("/path/to/docker".into()))));
      let name = engine_lookup(&opts(&["--docker-bin", "docker-dev"]), None);
      assert_eq!(name.flag().map(|o| &o.to), Some(&OverrideTo::Name("docker-dev".into())));
      assert_eq!(program_finder(&opts(&["--docker-bin", "/path/to/docker"]), None).overridden("docker"), None,
                 "the programs' finder does not know it");
      assert_eq!(parse(&["--docker-bin", ""]), Err("--docker-bin needs a value".to_owned()));
      assert!(USAGE.contains("[--git-bin <path>] [--docker-bin <path>]"));
  }

  #[test]
  fn the_engine_guard_is_on_only_when_its_variable_is_1_and_the_flag_still_counts() {
      use smithagents_server::engine::lookup::EngineFile;
      let opts = |args: &[&str]| match parse(args) {
          Ok(Invocation::Run(o)) => o,
          other => panic!("{other:?}"),
      };
      for value in [None, Some("0"), Some(""), Some("true"), Some("1 ")] {
          assert!(!engine_lookup(&opts(&[]), value.map(OsStr::new)).is_guarded(), "{value:?}");
      }
      let on = engine_lookup(&opts(&[]), Some(OsStr::new("1")));
      assert!(on.is_guarded());
      assert!(on.file() == EngineFile::Guarded, "no flag: nothing is looked up");
      let flagged = engine_lookup(&opts(&["--docker-bin", "/path/to/missing/docker"]), Some(OsStr::new("1")));
      assert!(flagged.file() == EngineFile::FlagUnusable("/path/to/missing/docker".into()), "the flag counts");
  }

  #[test]
  fn a_daemon_under_the_engine_guard_says_so_once_at_its_start_and_names_no_path() {
      use smithagents_server::engine::NO_ENGINE_LOOKUP;
      assert_eq!(engine_guard_notice(Some(OsStr::new("1"))), Some(ENGINE_GUARD_NOTICE));
      for off in [None, Some("0"), Some("")] {
          assert_eq!(engine_guard_notice(off.map(OsStr::new)), None, "{off:?}");
      }
      assert_eq!(ENGINE_GUARD_NOTICE,
                 "SMITHAGENTS_NO_ENGINE_LOOKUP is 1: docker is found only where --docker-bin gives it, \
                  and with no --docker-bin containers do not run");
      assert!(ENGINE_GUARD_NOTICE.starts_with(NO_ENGINE_LOOKUP));
      assert!(!ENGINE_GUARD_NOTICE.contains('/'), "no path");
  }
  ```
  `bad_arguments_are_rejected` gains `(&["--docker-bin"][..], "--docker-bin needs a value")`. The two tests that build `Options { … }` with every field and no `..` follow: `defaults_without_flags`' literal gains `docker_bin: PathBuf::from("docker"),`; `all_flags` gains `"--docker-bin", "/opt/docker/bin/docker"` in its arguments and `docker_bin: PathBuf::from("/opt/docker/bin/docker"),` in its literal. In `crates/smithagentsd/src/remote_ops.rs`, `wrapper_flags_before_subcommand_are_skipped` gains a case: `["--docker-bin", "/path/to/docker", "status", "--home", "/tmp/nonexistent-home-12345"]` dispatches (`is_some()`). In `tools/test-support/src/remote.rs`' wrapper test:
  ```rust
  assert!(text.contains("\nSMITHAGENTS_NO_ENGINE_LOOKUP=1\nexport SMITHAGENTS_NO_ENGINE_LOOKUP\n"), "{text}");
  assert!(text.find("export SMITHAGENTS_NO_ENGINE_LOOKUP").unwrap() < exec, "{text}");
  ```
- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagentsd --bin smithagentsd docker 2>&1 | head -30`. Expected: `no field docker_bin`.
- [ ] **Step 3: The flag.** `USAGE`'s first line keeps its runs and becomes `… [--codex-bin <path>] [--work-bin <path>] [--git-bin <path>] [--docker-bin <path>] \` (the existing tests' contiguous runs still hold); `Options` defaults `docker_bin` to `"docker"`; `parse_args` gains `"--docker-bin" => opts.docker_bin = flag_value(&mut args, flag)?.into(),` beside `--git-bin`. `engine_lookup` is `EngineLookup::new(engine_dirs(PATH, HOME), CommandOverride::from_flag(DOCKER_BIN_FLAG, &opts.docker_bin, DOCKER), no_lookup == Some(OsStr::new("1")))`, reading `PATH` and `HOME` with `std::env::var_os` (an empty value is none). `WRAPPER_FLAGS` gains `"--docker-bin"`.
- [ ] **Step 4: The daemon.** In `run()`, right after the program guard's notice is logged:
  ```rust
  let no_engine_lookup = std::env::var_os(NO_ENGINE_LOOKUP);
  if let Some(line) = engine_guard_notice(no_engine_lookup.as_deref()) {
      tracing::info!("{line}");
  }
  ```
  and `let program_service = ProgramService::new(plugins.clone());` becomes
  ```rust
  let engine = ContainerEngine::new(engine_lookup(&opts, no_engine_lookup.as_deref()), store.clone());
  let program_service = ProgramService::new(plugins.clone()).with_engine(engine);
  ```
  (`run()` is already over 100 lines on `main` and counts once in the baseline; these lines are added, it is not split.) Nothing else runs the engine: `ProgramService::start` is unchanged (Decision 9).
- [ ] **Step 5: The switch everywhere cargo's `[env]` does not reach.** `.cargo/config.toml` gains, after the paragraph on `SMITHAGENTS_NO_MISE_INSTALL`:
  ```toml
  # SMITHAGENTS_NO_ENGINE_LOOKUP, set here too, keeps every program cargo runs
  # from finding this computer's container engine: such a daemon finds
  # `docker` only where `--docker-bin` gives it, so a test's daemon never runs
  # the real engine, and one that wants containers (a container agent, or
  # `container` the default isolation) and has no `--docker-bin` says
  # `guarded` and makes none.
  ```
  its last lines' example becomes `SMITHAGENTS_NO_MISE_INSTALL=0 SMITHAGENTS_NO_PROGRAM_LOOKUP=0 SMITHAGENTS_NO_ENGINE_LOOKUP=0 cargo run ...`, and `[env]` gains `SMITHAGENTS_NO_ENGINE_LOOKUP = "1"`. `Daemon::spawn_in_env` gains `.env("SMITHAGENTS_NO_ENGINE_LOOKUP", "1")` after the two others (its comment: "the three switches"; "its finder would look up this computer's mise, agent programs and container engine"); `copied_daemon.rs` and `wrapper_text` gain the same (the wrapper: `SMITHAGENTS_NO_ENGINE_LOOKUP=1\nexport SMITHAGENTS_NO_ENGINE_LOOKUP\n` after the mise switch's lines).
- [ ] **Step 6: Run them** — `cargo test -p smithagentsd --bin smithagentsd`, `cargo test -p smithagents-test-support`, `cargo test -p smithagentsd --test daemon_process every_cleared_environment`, `cargo test -p smithagents-server --test vocabulary`: all pass.
- [ ] **Step 7: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 8: Commit** — `feat(daemon): --docker-bin and the engine's guard, set for everything cargo runs`.

---

### Task 9: The daemon's proofs: the guard's canary, nothing at start, the engine's variables

**Files:**
- Test: `crates/smithagentsd/tests/daemon_process.rs` (three tests beside `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn`)

**Interfaces:**
- Consumes: `Daemon::spawn`, `Daemon::spawn_with_env`, `Daemon::wait_for_lockfile`, `Daemon::log_text`, `poll_until_checked`, `PATIENCE`; `smithagents_client::Client::{programs, check_programs, agent_defaults, set_agent_defaults}`; `FakeDocker`; `smithagents_server::engine::{NO_ENGINE_LOOKUP, check::GUARDED}`.
- Produces: nothing new outside the tests.

- [ ] **Step 1: Write the tests.**
  ```rust
  /// What a shell adds to the variables it was given.
  const SHELL_S_OWN: [&str; 4] = ["OLDPWD", "PWD", "SHLVL", "_"];

  /// The agent defaults with `container` the default isolation, through the client as the app saves them.
  async fn want_containers(client: &smithagents_client::Client) {
      let mut defaults = client.agent_defaults().await.unwrap_or_else(|e| panic!("defaults: {e}"));
      defaults.isolation.default = smithagents_core::agent::Isolation::Container;
      client.set_agent_defaults(defaults).await.unwrap_or_else(|e| panic!("save: {e}"));
  }

  #[tokio::test]
  async fn under_the_engine_guard_a_daemon_runs_no_docker_from_its_path() {
      use smithagents_core::program::EngineState;
      use smithagents_server::engine::{check::GUARDED, NO_ENGINE_LOOKUP};
      use std::os::unix::fs::PermissionsExt;
      assert_eq!(std::env::var_os(NO_ENGINE_LOOKUP).as_deref(), Some(OsStr::new("1")),
                 "{NO_ENGINE_LOOKUP} is 1 in every program cargo runs here (.cargo/config.toml): run the tests through cargo");
      let tmp = tempfile::tempdir().unwrap();
      let home = tmp.path().join("home");
      let bin = tmp.path().join("bin");
      std::fs::create_dir(&bin).unwrap();
      let marker = tmp.path().join("docker.ran");
      let marker_text = marker.to_str().unwrap();
      assert!(!marker_text.contains('\''), "a path with a quote: {marker_text}");
      // A canary, never run: first on the daemon's PATH, so a broken guard would run it (and
      // not the computer's own engine), and the test would see its mark.
      let docker = bin.join("docker");
      std::fs::write(&docker, format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n: > '{marker_text}'\n")).unwrap();
      std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
      let path = std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
      let mut daemon = Daemon::spawn_with_env(tmp.path(), "engine-guard", &home, &[], None,
                                              &[("PATH", Some(path.as_os_str()))]);
      let info = daemon.wait_for_lockfile(&home).await;
      let client = smithagents_client::Client::new(&info);
      assert_eq!(client.check_programs().await.unwrap().container_engine.state, EngineState::Unknown,
                 "nothing wants the engine yet");
      want_containers(&client).await;
      assert_eq!(client.programs().await.unwrap().container_engine.state, EngineState::Unknown, "a read runs nothing");
      let checked = client.check_programs().await.unwrap().container_engine;
      assert_eq!((checked.state, checked.sentence.as_deref(), checked.path, checked.version),
                 (EngineState::Guarded, Some(GUARDED), None, None));
      assert!(!marker.exists(), "the guard let the daemon run a docker from its PATH");
      let log = daemon.log_text();
      let notices: Vec<&str> = log.lines().filter(|l| l.contains("SMITHAGENTS_NO_ENGINE_LOOKUP is 1")).collect();
      assert_eq!(notices.len(), 1, "{log}");
      assert!(!notices[0].contains(tmp.path().to_str().unwrap()), "{}", notices[0]);
  }

  #[tokio::test]
  async fn a_daemon_with_no_container_agent_never_runs_the_engine() {
      use smithagents_core::program::EngineState;
      let tmp = tempfile::tempdir().unwrap();
      let home = tmp.path().join("home");
      let fake = smithagents_test_support::FakeDocker::new(&tmp.path().join("engine"));
      let file = fake.file().to_str().unwrap().to_owned();
      let mut daemon = Daemon::spawn(tmp.path(), "no-engine", &home, &["--docker-bin", &file], None);
      let info = daemon.wait_for_lockfile(&home).await;
      let client = smithagents_client::Client::new(&info);
      poll_until_checked(&client).await;
      assert_eq!(client.programs().await.unwrap().container_engine.state, EngineState::Unknown);
      assert_eq!(client.check_programs().await.unwrap().container_engine.state, EngineState::Unknown);
      assert!(fake.calls().is_empty(), "not at start, not on a read, not on Check");
  }

  #[tokio::test]
  async fn a_daemon_given_docker_bin_checks_the_engine_with_its_own_variables_only() {
      use smithagents_core::program::{EngineState, ImageState};
      let tmp = tempfile::tempdir().unwrap();
      let home = tmp.path().join("home");
      let fake = smithagents_test_support::FakeDocker::new(&tmp.path().join("engine"));
      let file = fake.file().to_str().unwrap().to_owned();
      let mut daemon = Daemon::spawn_with_env(tmp.path(), "engine", &home, &["--docker-bin", &file], None, &[
          ("DOCKER_PASSWORD", Some(OsStr::new("LEAK-docker-5ecret"))),
          ("AWS_SECRET_ACCESS_KEY", Some(OsStr::new("LEAK-aws-5ecret"))),
          ("DOCKER_HOST", Some(OsStr::new("unix:///path/to/docker.sock"))),
      ]);
      let info = daemon.wait_for_lockfile(&home).await;
      let client = smithagents_client::Client::new(&info);
      want_containers(&client).await;
      let engine = client.check_programs().await.unwrap().container_engine;
      assert_eq!((engine.state, engine.version.as_deref(), engine.path.as_deref()),
                 (EngineState::Ready, Some("27.3.1"), Some(file.as_str())));
      assert_eq!(engine.image.map(|i| (i.name, i.state)), Some(("smithagents-agent:1".to_owned(), ImageState::Missing)));
      let calls = fake.calls();
      assert_eq!(calls.len(), 2);
      for call in &calls {
          assert!(call.env.iter().any(|n| n == "DOCKER_HOST"), "{:?}", call.env);
          let stray: Vec<&String> = call.env.iter()
              .filter(|n| !SHELL_S_OWN.contains(&n.as_str()))
              .filter(|n| !["PATH", "HOME", "USER", "TMPDIR", "LANG", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR",
                            "DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG", "DOCKER_CERT_PATH",
                            "DOCKER_TLS_VERIFY", "DOCKER_API_VERSION", "SSH_AUTH_SOCK",
                            "__CF_USER_TEXT_ENCODING", "SECURITYSESSIONID", "DBUS_SESSION_BUS_ADDRESS",
                            "GNOME_KEYRING_CONTROL", "DISPLAY", "WAYLAND_DISPLAY"].contains(&n.as_str()))
              .collect();
          assert!(stray.is_empty(), "names the engine must not get: {stray:?}");
      }
      let recorded = std::fs::read_to_string(fake.dir().join("calls.log")).unwrap();
      assert!(!recorded.contains("LEAK-"), "{recorded}");
      let log = daemon.log_text();
      assert!(log.lines().any(|l| l.contains("container engine checked") && l.contains("state=ready")), "{log}");
      for kept_out in ["LEAK-", file.as_str(), "27.3.1", "smithagents-agent"] {
          assert!(!log.contains(kept_out), "the daemon's log holds {kept_out}: {log}");
      }
  }
  ```
  (`want_containers` is a helper: `unwrap_or_else`, never `unwrap`. The names in `stray`'s list are `ENGINE_ENV_ALLOWLIST` and every platform's `PLATFORM_ENV_ALLOWLIST`, which the test cannot import from a private module.)
- [ ] **Step 2: Run them** — `cargo test -p smithagentsd --test daemon_process engine`. They pass on Task 8's code; if one fails, the fault is in Tasks 6 to 8's code, never in the guard's setting: fix the code, never clear the variable or drop `--docker-bin` to see what happens (a daemon without the flag and without the guard would run the computer's own engine).
- [ ] **Step 3: Break it on purpose, the safe way.** With the fake's control file `state` set to `not_running` in the third test's copy (a local edit, not committed), the test fails on `EngineState::Ready`: the daemon reads the fake, not anything else. Undo the edit.
- [ ] **Step 4: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; clean as the Global Constraints say.
- [ ] **Step 5: Commit** — `test(daemon): the engine's guard, no engine at start, and the engine's own variables`.

---

## After the last task

- Merge `main` into `feat/agent-isolation` (the coordinator; a merge, never a rebase onto it); then set `PROTOCOL` to `main`'s number plus one, count `collect_schemas`' length again, `cargo run -p contractgen -- generate` and `-- check`, and run the full check once more. `PROTOCOL` rises once for plans 1 and 2 together: plan 2 extends this plan's history line and does not raise the number again.
- This plan is not merged into `main` on its own: it merges together with plan 2 (ruling (a), Decision 5), so `main` never holds a `container` default that New agent ignores.
- The migration `0015_isolation.sql` is run by no build that opens the real home before the merge (feature-branch builds never open it).
- What plan 2 takes from here: `ContainerEngine::ready` (and its kept answers), `EngineAnswer.file`, `ReadyEngine`, `Store::has_open_container_agent`, `Isolation::Container` on a row, `Delivery`, `fake-docker`'s `run`, `volume`, `ps`, `rm` and control files, and `create_agent_at`'s one expression for the isolation. What plan 3 takes: `ImageState::{Building, Failed}`, `build` in the fake, and `container_engine` for the app's read.
