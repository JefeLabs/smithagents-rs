# Isolation Providers and the Record Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-07.** Written against `main` at `f0ba6dc` (`PROTOCOL` 14, state migrations up to `0018`); not built. Built on the branch `feat/agent-sandboxes`, in the worktree `.worktrees/agent-sandboxes`. Twelve tasks. "Sandboxes plan 1" of the four plans of the sandbox design (item 1 of its "Suggested split into plans"): the provider contract and the record, with no tool. It is not B4's plan 3 ("the image, the app and the guides"), which is a separate plan. Plans 2 (Strands Box) and 3 (Docker Sandboxes) build on it, each in its own worktree, and plan 4 (the app and the guides) after them. This plan merges into `main` whole, never task by task: between Task 2 and Task 8 a stored sandbox default is read by nothing, and between Task 9 and Task 11 a sandboxed agent's turns would run on the host (Decision 3).

**Goal:** The daemon knows what a sandbox is without any tool: isolation providers are a plugin category it honours or refuses; the agent defaults keep a default sandbox, Strands Box's settings and the secrets' routes, validated; an agent carries the sandbox it was made with, for life; the programs status says each tool's state, read without running anything; a sandboxed agent is made, refused, run, closed and briefed through one seam (`SandboxAdapter`) that a test adapter fills; and each sandboxed turn keeps a masked, capped record that two routes read and that is pruned after 90 days.

**Architecture:** The plugin contract gains a declaration, `[provides.isolation]` with its binding `[provides.isolation.command]` (`crates/plugin-protocol`), honoured by the daemon beside the agent providers (`crates/server/src/plugins/isolation.rs`). The wire types are core's, in a new module `crates/core/src/sandbox.rs` (the settings, the agent's sandbox, the tools' states, the record's rows), joined to `IsolationSettings`, `Agent`, `CreateAgentRequest` and `ProgramsStatus` by one member each. The daemon's side is a new module `crates/server/src/sandbox/`: the adapter seam and its types (`mod.rs`), a test adapter (`fake.rs`, under `test-util`), the machine reading (`machine.rs`), the route table (`routes.rs`), the lookup and the service that holds each tool's answer (`lookup.rs`, `service.rs`), the settings' rules (`settings.rs`) and the record's keeping and pruning (`record.rs`). The agent service chooses `TurnPlace::Sandboxed` for a sandboxed agent, refuses in the design's order, calls the adapter at creation, before and after each turn and at close, and writes the record before the turn's end is published. One state migration, `0019`.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, serde_json, schemars (core's `schema` feature), async-trait, tracing; `tools/contractgen` for the generated wire files. No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md`. Read, before any task: "The shape: a sandbox beside the isolation", "Where the choice is kept", "Isolation providers: a category of plugin", "Finding each tool, and its states", "Programs", "Secrets and the sign-in of a sandboxed agent", "The record of a turn", "When a sandbox cannot run", "The brief", "Intents and the queue", "Security notes", "How it is tested", "Compatibility", "Suggested split into plans" item 1, "Left to the builder" and "Calls made for the owner". It extends the B4 design (`docs/superpowers/specs/2026-12-03-agent-isolation-design.md`), whose plans 1 and 2 are on `main`. Every rule below comes from the design unless "Decisions made while planning" says otherwise. Decisions 142, 146 and 191 in `.superpowers/roadmap/decisions.md` bind it.

## Global Constraints

**Carried from the brief, word for word**

- The daemon's log never holds a token, a path, a secret's value, an image, a volume or container name, a variable's value, what a person typed, or a turn record's text; the record is masked as the design says.
- A sandbox is never a runtime, and an agent in a sandbox is never a runtime; a Workspace (never "Space") groups runtimes and never runs on a machine. The guides name no decision, plan, task or branch.
- SmithAgents never installs, updates or configures `sbx` or `box`, and never changes their global settings.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Builders never load the machine on purpose (no `yes`, CPU burners, parallel loops, stress runs).
- **No tool is run.** A test adapter (`sandbox::fake::FakeSandbox`, Task 5) stands in for every tool. No test runs a real `box`, `sbx`, `docker`, `ssh`, `gh`, `mise`, `claude`, `agy`, `codex` or `node`, not even `--version`. The guard `SMITHAGENTS_NO_SANDBOX_LOOKUP` is set for every test as the other guards are (`.cargo/config.toml` and the test helpers that set `SMITHAGENTS_NO_ENGINE_LOOKUP`: Task 7 names them). A test never clears a guard or removes a stand-in flag.

**Carried from `rules.md` and decisions**

- Never push, merge, run `gh`, or install anything (no `brew`, no global `rustup update`); never stop a process the builder did not start.
- A stand-in is a guarded `#!` script with its guard line (holding `STAND_IN_WARM_UP` and `exit`) in its first five lines, written by `smithagents_test_support::shell_script` and warmed only through `smithagents_test_support::warm`. The tree's `fake-claude` is run as a program file the way the existing tests run it (never warmed, never given `STAND_IN_WARM_UP`).
- A migration file is immutable once committed: `crates/server/migrations/0019_sandboxes.sql` is written once, whole, in Task 3, and never edited after.
- Words: `crates/server/tests/vocabulary.rs` fails on "Workspace" in any case anywhere in `crates/server/src` and `crates/core/src` (comments too). The daemon says "this runtime", "the daemon", "sandbox", "Strands Box", "Docker Sandboxes". The program is "SmithAgents" in sentences.
- `unsafe` stays forbidden.
- Lints. The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) on all new code, tests included; the branch never raises `main`'s count (2936 at `f0ba6dc`). So: no `unwrap`/`expect` outside `#[test]` functions and `#[cfg(test)]` modules (a helper in a `tests/` file returns a `Result` or uses `unwrap_or_else(|e| panic!("…: {e}"))`; a poisoned lock is taken with `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning a `Result` has a `# Errors` section; no function over about 100 lines after `rustfmt` (split a test into named helpers before it grows past it); no `as` cast that can wrap (`i64::try_from`, `u64::try_from`).
- Every item lands in the task whose code or tests first use it: clippy denies `dead_code` on every target, so a crate-visible item, a test helper or a fixture's method that its own task never calls fails that task's check (Task 10's keeping and `Sx`'s `reopen` and `set_env` are Task 11's for this reason). A closure counts as a function for `cognitive_complexity`: count the crate's warnings before the first edit and after the last, and report both.
- **Every test plugin manager's finder** is `CommandFinder::new(vec![<the test's own folder>])`, or `..ManagerConfig::default()` once Task 7 (the guard's task) has landed, whose `default_finder` is guarded; **never `CommandFinder::default()`**, which has no guard of its own. The manager checks a plugin's commands when the status of a plugin without resources is read, so an unguarded finder could find and run a real `box` or `sbx`. A folder a test manager's finder reads never holds a canary or stand-in `box` or `sbx` (those live in a folder of their own, given to the sandbox service by its flag). A finder that is never given to a manager (the guard's test, the lookup's tests, the sandbox service's `dirs`) may read a folder that holds canaries; each such test ends asserting `ran` is absent.
- No test sets a variable of its own process (`std::env::set_var`) or clears its own environment; a test hands a child its variables (`Command::env`) or hands a function a snapshot. No new file holds `env_clear(`: a sandbox tool's environment is set in `crates/server/src/child_env.rs`, which the test `every_cleared_environment_keeps_both_switches` already lists (Task 5 changes its note).

**The wire**

- `PROTOCOL` (`crates/core/src/lib.rs`) is raised **once**, in Task 2, to **the number on `main` plus one (15 today), which the coordinator sets again at the merge**; its history line, begun in Task 2 and extended (never raised again) by Tasks 3, 4, 8 and 10, reads at the end: `15: agent sandboxes: the agent defaults' sandbox (its default, Strands Box's settings, the secrets' routes); an agent's sandbox; sandboxes in the programs status; sandbox on a new agent; an agent's sandbox records (GET /v1/agents/{id}/sandbox-records and …/{record}).` Whichever of this plan and another merges second renumbers (decision 191).
- A task that changes the wire (Tasks 2, 3, 4, 8, 10) adds each new type's name to the `wire_types!` list in `tools/contractgen/src/lib.rs`, in name order, one name a line, each name once (decision 162); runs `nice -n 10 cargo run -q -p contractgen -- generate`; sees `nice -n 10 cargo run -q -p contractgen -- check` exit 0; and commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) with the task. `WIRE_SCHEMA_HASH` follows from `crates/core/build.rs`. Never edit a generated file by hand; never run `node`.
- Every new wire type derives `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`; a `DateTime<Utc>` member uses `#[cfg_attr(feature = "schema", schemars(schema_with = "crate::schema_helpers::date_time"))]` as `Agent`'s do. A new member of an existing type is `#[serde(default)]`, so a record from before it reads. No new type is `deny_unknown_fields`.

**Names, limits and texts (from the design, exactly)**

- Kinds on the wire, and the adapters' words: `strands_box`, `docker_sandboxes`. Labels: `Strands Box`, `Docker Sandboxes`. `SandboxChoice` on `POST /v1/agents`: `strands_box`, `docker_sandboxes`, `none`; absent or `null` is the runtime's default, which a container agent does not take.
- `"sandbox": {"default": null, "strands_box": {"policy": "scoped", "tools": ["git"]}, "routes": []}` inside the defaults' `isolation`. `policy`: `open`, `scoped` (default), `locked`. `tools`: 1 to 16 names matching `^[a-z][a-z0-9-]{0,31}$`. A route: `{"variable", "kind": "inject" | "plain", "hosts": [...], "header": "bearer" | "token" | "basic_auth" | {"name": "…"}}`; an inject route has 1 to 8 hosts and a header; a plain route has no host (and no header: Decision 7).
- 400 `invalid_sandbox_settings`: `The sandbox settings are not valid: RULE.`, RULE one of these seven (Decision 7; `crates/server/src/sandbox/settings.rs`, Task 2):
  - `TOOLS_RULE`: `Strands Box's tools are 1 to 16 names, each a lower-case letter followed by at most 31 lower-case letters, digits or hyphens`
  - `VARIABLE_RULE`: `a route's variable is a name of at most 128 letters, digits and underscores that does not begin with a digit`
  - `TWICE_RULE`: `each variable has at most one route`
  - `SIGN_IN_RULE`: `a program's sign-in variable reaches a sandbox its own way, never by a route`
  - `INJECT_RULE`: `an inject route names 1 to 8 hosts, each a plain host name such as api.example.com, and a header`
  - `HEADER_RULE`: `a header's name is 1 to 64 letters, digits and hyphens`
  - `PLAIN_RULE`: `a plain route names no host and no header`
- The agent's `sandbox`: `{"provider": "strands_box", "policy": "scoped"}` or `null`; `policy` is `null` for Docker Sandboxes. Fixed for the agent's life.
- The states: `ready`, `unknown`, `not_installed`, `file_unusable`, `too_old`, `unsupported_machine`, `not_signed_in`, `needs_policy`, `guarded`. Their sentences (`ready` and `unknown` have none):
  - `not_installed`: `Strands Box is not installed. SmithAgents does not install it: in a terminal, run brew install --cask strands-agents/tap/box (on Linux, see its install page), then press Check.` / `Docker Sandboxes is not installed. SmithAgents does not install it: in a terminal, run brew trust docker/tap, then brew install docker/tap/sbx (on Ubuntu, see its install page), then press Check.`
  - `file_unusable`: `The Strands Box program --box-bin gives (FILE) is not a file that can be run. Start the daemon with another --box-bin.` / `The Docker Sandboxes program --sbx-bin gives (FILE) is not a file that can be run. Start the daemon with another --sbx-bin.`
  - `too_old`: `Strands Box 0.3.1 is older than SmithAgents needs (0.3.3 or later). Upgrade it in a terminal, then press Check.` (LABEL, VERSION and MINIMUM filled in.)
  - `unsupported_machine`: `Strands Box runs on Apple silicon Macs with macOS 15 or later, and on Linux. This runtime is MACHINE.` / `Docker Sandboxes runs on Apple silicon Macs with macOS 14 or later, and on Ubuntu 24.04 or later with KVM turned on and this user in the kvm group. This runtime is MACHINE.`
  - `not_signed_in`: `Docker Sandboxes needs you signed in to Docker. In a terminal, run sbx login, then press Check.`
  - `needs_policy`: `Docker Sandboxes needs a network preset before it runs without a terminal. SmithAgents does not set it, because it applies to all your sandboxes: in a terminal, run sbx policy init balanced (or allow-all, or deny-all), then press Check.`
  - `guarded`: `Sandboxes do not run here: this daemon was started with SMITHAGENTS_NO_SANDBOX_LOOKUP=1 and no --box-bin or --sbx-bin (the repository sets that variable for everything cargo runs).`
- MACHINE is said plainly: `macOS 14.6 on Apple silicon`, `an Intel Mac`, `Debian 12`.
- A check's answer is used while younger than 60 s (`USABLE_FOR`) and refuses only while younger than 10 s (`REFUSES_FOR`), as a program's is.
- Error codes: `sandbox_unavailable`, `sandbox_not_for_container` (400, never queued), `sandbox_program_unsupported`, `sandbox_program_unusable`, `sandbox_sign_in_needs_variable`, `sandbox_folder_refused`, `sandbox_setup_failed` (502), `invalid_sandbox_settings` (400, an `IntentError`); all others 409. Sentences:
  - `sandbox_not_for_container`: `A container already keeps the agent apart; a sandbox guards a folder or a worktree.`
  - `sandbox_program_unsupported`: `PROVIDER does not run PROGRAM here yet. Choose Claude Code, or no sandbox.` (PROGRAM is `AgentProgram::name()`.)
  - `sandbox_sign_in_needs_variable`: `Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a sandbox cannot use. In Settings, Sign-ins, assign Claude Code a token from claude setup-token (Strands Box only), or choose the machine's own sign-in there and add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`
  - Turned off (`sandbox_unavailable`): `Strands Box is turned off in Plugins.` (LABEL filled in.)
- Held back: `Not given to this sandboxed agent: NAME, NAME. Give each a route in Settings to pass it.`
- The installed refusal: `plugin.toml is not valid here: an installed plugin cannot provide sandboxes until approving a third party's commands is built`.
- Sentences this plan writes (Decision 11): not provided (`sandbox_unavailable`): `Strands Box is not available on this runtime.`; a provider that does not guard the agent's isolation (`sandbox_unavailable`): `Strands Box does not guard a worktree agent here. Choose no sandbox.` (WORD `folder` or `worktree`); an unreadable record (its summary's `sentence`): `The record Strands Box kept of this turn could not be read.`; the daemon's start line under the guard (`SANDBOX_GUARD_NOTICE`, logged once at `info`): `SMITHAGENTS_NO_SANDBOX_LOOKUP is 1: box and sbx are found only where a flag gives them, and with no flag sandboxes do not run`. LABEL is filled in each.
- The order of the checks, at creation and at every turn (Decision 8): **provided** (an honoured plugin with its adapter) → **enabled** → **ready** → the provider **guards** the agent's isolation → it **wraps** the agent's program → the program's **sign-in is a variable** → `prepare` (creation) or `before_turn` (a turn). The first that fails is the answer; nothing after it runs.
- The record: at most 5,000 entries, every denied one first, then the rest in the tool's order; the summary's counts cover all; the tool's JSON is read up to 16 MiB in 20 seconds; retention 90 days after the turn ends, pruned at the daemon's start and once a day, kept after the agent is closed; the log line is the agent id, the provider, the state and the counts.
- The brief's texts (Task 12 quotes them).

**The checks each task runs** (decision 136; the full check is the coordinator's):

- Every cargo command under `nice -n 10`, in the foreground, from the worktree's root.
- The tests of the files the task touches, by name (each task's steps say which: `--lib <module path>` or `--test <file>`).
- `nice -n 10 cargo fmt --all --check`.
- `nice -n 10 cargo clippy -p <each touched crate> --all-targets --features <the crate's test-util, where it has one> -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`, with no new warning of the six on the lines the task wrote. Below, "CLIPPY(crates)" means this command.
- Where the wire changes: `nice -n 10 cargo run -q -p contractgen -- check` exits 0.
- Then the commit (one per task, in the style of `git log`, ending with the line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`). After it, the coordinator runs the full check, `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, judged by `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0` and the baseline count, never by pass counts.

## Decisions made while planning

1. **The migration is `0019_sandboxes.sql`** (decision 191; 0016 is B2's, 0017 unused, 0018 D6's), with the design's four statements exactly, written whole in Task 3 (the agent's column and the record's table both), so the file is never edited after the task that adds it. Its migration test finds the migrations before it by version (`< 19`). *Cost if wrong:* a rename before any build opens the real home; never after.
2. **`PROTOCOL` is raised once, in Task 2**, the first task that changes the wire; Tasks 3, 4, 8 and 10 extend its history line. *Cost if wrong:* none; the coordinator sets the number at the merge.
3. **The plan merges whole.** Two gaps live only on the branch. Task 2 lets a `PUT` store a default sandbox and Task 8 is the first to read it, so between them New agent makes an unsandboxed agent under a sandbox default (from Task 8 on it refuses instead). Task 9 makes sandboxed agents (only with the test adapter: the daemon registers none, Decision 4) and Task 11 is the first to send their turns into the sandbox, so between them such an agent's turn takes `TurnPlace::Host` (Task 9's tests run its turns through `FakeHarness`, which runs nothing). The branch is merged only after Task 12, so `main` never holds either (B4 plans 1 and 2 merged together for the same reason). *Cost if wrong:* none outside the branch.
4. **Plan 1's own daemon provides no sandbox.** It embeds no isolation manifest (Strands Box's is plan 2's, Docker Sandboxes' plan 3's) and registers no adapter (`SandboxAdapters::default()` is empty in `crates/smithagentsd/src/main.rs`). So `sandboxes` in the programs status is `[]`, a `PUT` still accepts a default (the design: "accepted when set, whatever the tool's state"), and with that default New agent refuses a folder or worktree agent 409 `sandbox_unavailable` with `Strands Box is not available on this runtime.` (Decision 11) and an intent gets that start error, retried by the queue; neither ever makes an unsandboxed agent (Task 8: `a_default_sandbox_this_runtime_does_not_provide_refuses_and_makes_nothing`; Task 9: `an_intent_under_an_unprovided_default_gets_a_start_error_and_no_agent`). Two costs, accepted for plan 1: (a) the person who stored the default meets the refusal in the app's New agent too, not only through the API, and the app cannot clear it, because B4's app saves `isolation` without `sandbox`, which keeps the stored one; only a `PUT` with `"sandbox": {"default": null}` clears it (plan 4's Settings must be able to: "For later plans"); (b) a queued intent resolves its environment again on every queue pass before it is refused, as B4's container start errors do. *Cost if wrong:* none until plan 2; plan 2 adds the first manifest and adapter.
5. **An isolation provider is honoured only when the daemon has its adapter.** "An adapter this daemon does not have" is a word that is not a kind (`SandboxKind::from_adapter`) or a kind with no adapter registered in `SandboxAdapters`; the manager is given the registry's words and each adapter's `wraps` (`ManagerConfig::isolation_adapters`), so `plugins::isolation::honour` takes them as a parameter and reads `wraps` as the intersection the design asks for. The trait gains `fn wraps(&self) -> Vec<AgentProgram>` for that. *Cost if wrong:* none; a later adapter registers itself in one place.
6. **The seam differs from the design's sketch in four places**, all because of the code: the trait is `pub` (not `pub(crate)`) and `#[async_trait]`, since the integration tests in `crates/server/tests/` and the daemon crate name it and the crate's other async traits use `async_trait`; `turn_command` takes `Vec<String>`, which `claude::build_args` returns and `run::command` takes (the design says `Vec<OsString>`); the trait gains `wraps()` (Decision 5); `check` returns a `ToolAnswer` (state, version, warnings) from which the service makes the wire's `SandboxStatus`, so an adapter never writes a sentence, a path or a provider. `SandboxStop` holds only the grace (the stop after it, for Docker Sandboxes, is part of its `after_turn`). `StderrLine` has the design's three outcomes. *Cost if wrong:* a member added to an internal type.
7. **The RULE sentences of `invalid_sandbox_settings`**, which the design lists as conditions, not words. One sentence per rule, never naming what was typed (a 400 is not logged, but the rule's text is a constant): tools: `Strands Box's tools are 1 to 16 names, each a lower-case letter followed by at most 31 lower-case letters, digits or hyphens`; a route's variable: `a route's variable is a name of at most 128 letters, digits and underscores that does not begin with a digit`; twice: `each variable has at most one route`; a sign-in: `a program's sign-in variable reaches a sandbox its own way, never by a route`; inject: `an inject route names 1 to 8 hosts, each a plain host name such as api.example.com, and a header`; a header's name: `a header's name is 1 to 64 letters, digits and hyphens`; plain: `a plain route names no host and no header`. Two choices the design leaves open: a `plain` route with a `header` is refused like one with hosts (the header could only mislead), and an empty `tools` list is refused (the design's "1 to 16"). A route's variable need not be in `[agent_env]` when saved (a route may be made before its secret). *Cost if wrong:* a constant each.
8. **The order of the checks at creation and at a turn**: the design says "ready, then honoured and enabled". Planned: **provided** (a plugin honoured for the kind, with its adapter: else `sandbox_unavailable`, Decision 11's sentence), **enabled** (else `sandbox_unavailable`, `LABEL is turned off in Plugins.`), then **ready** (the held answer or a check: else `sandbox_unavailable` with the state's sentence), then guards, wraps, the sign-in, then `prepare` (creation) or `before_turn` (a turn). A tool that is not provided has no state to read, and a turned-off plugin's tool must not run for a check. The same order at creation (after the program's own check and an intent's hold) and at a turn (after `usable_for_message`, `admit` and `agent_env`); each check returns at its first failure, and creation's run before the lock. Two more statements: **with no program service, or a program service with no sandbox service, connected, the checks answer `not_provided(kind)`; a check is never skipped** (`api.rs`' `default_fx` has neither, and its test expects `not_provided`); and **at creation `ready` may run the tool's check before `guards` and `wraps`**, which read only the manifest, so a tool is checked even for a program it does not wrap. *Cost if wrong:* a person whose tool is both turned off and missing reads "turned off" first.
9. **`prepare` runs under the agent-creation lock**, in `create_agent_at`, after the folder or worktree is made and before the row is inserted; a refusal from it takes the worktree back (`discard_unsaved`, as a failed insert does) and is answered as the adapter gave it (`sandbox_folder_refused`, `sandbox_setup_failed`, ...). The design fixes "outside the daemon's agent-creation lock, as B4's clone is" (its Strands Box section) and leaves only the *how* to the builder; plan 1 departs from it only because its one adapter, the test adapter, is instant. **For later plans:** plans 2 and 3 move `prepare` out of the lock when their tool's timing is known (R-S2), as the design requires ("For later plans" says how). *Cost if wrong:* a slow tool would hold every repository's agent creation; plans 2 and 3 own that move.
10. **A sandboxed turn is counted as a host turn** for the program's hold (`RunWatch`, `note_turn`): the design is silent, and which exit statuses are the tool's (as 125–127 are the engine's) is plans 2 and 3's to read from their tools. *Cost if wrong:* a tool's own failure could hold the program until plan 2 or 3 says otherwise; no Strands Box or Docker Sandboxes turn runs before then.
11. **Three sentences the design does not write.** (a) A tool this runtime does not provide (no honoured plugin, or no adapter in this build): `LABEL is not available on this runtime.` (`sandbox_unavailable`); plans 2 and 3 make it unreachable for their tool. (b) A provider whose `guards` lacks the agent's isolation (only a manifest that drops a word can do it): `LABEL does not guard a WORD agent here. Choose no sandbox.` (`sandbox_unavailable`; WORD `folder` or `worktree`). (c) A record that could not be read: `The record LABEL kept of this turn could not be read.` (in the record's summary, state `unreadable`). And the guard's start line, which names no flag that plan 1 has not got: `SMITHAGENTS_NO_SANDBOX_LOOKUP is 1: box and sbx are found only where a flag gives them, and with no flag sandboxes do not run`. *Cost if wrong:* a constant each.
12. **A sandboxed folder agent's append**: the design says the sandbox sentence ("… Commit your work on the current branch. Do not push and do not open a pull request …") is added to every sandboxed agent's. A folder agent is, in the code, "a folder with no source control", whose append (`PLAIN_SYSTEM_APPEND`) forbids commits. So a sandboxed folder agent's append is `PLAIN_SYSTEM_APPEND` followed by the sandbox sentence's first two sentences only (`SANDBOX_REFUSALS`); a sandboxed idea agent's (`IDEA_SYSTEM_APPEND` already says to commit and not to push) likewise. *Cost if wrong:* one constant chosen in one match arm.
13. **`Agent::works_on_host()` lands in plan 1** (the design puts it in plan 3): it is read from the record alone (false for a `container` agent and for a Docker Sandboxes `worktree` agent, true for every other, every folder agent included), and D6's `record_links::works_on_host` becomes a call to it in Task 3, so that helper answers right for every sandboxed agent from the first. In the same task the two store rules that mean "uses this machine's sign-in folder" (`Store::open_agents_of`, `forget_in`) leave a sandboxed agent out (the table below). The rules of B4 that plan 3 moves onto it stay plan 3's (the answer to the brief's first question, below). *Cost if wrong:* none.
14. **Held-back names are kept in each record's summary** (`summary.held_back`) and nowhere else in this plan; "the agent's status" that lists them is the app's (plan 4), read from the agent's latest record. No member is added to `Agent` for them. *Cost if wrong:* plan 4 adds a member.
15. **Where a header a tool cannot place is refused.** The design says "at the route's save and at a turn"; a route is saved for both tools at once, so the save checks only the route's own shape (Decision 7) and the route table holds back, at a turn, what the agent's tool cannot place: for Docker Sandboxes, every inject route until R-S10 (call 26), which covers `basic_auth`. *Cost if wrong:* a person learns at the first turn, from the held-back sentence, not at the save.
16. **The programs status lists one `sandboxes` entry per honoured isolation provider**, enabled or not, in kind order; a turned-off one reads `unknown` and is never checked. A tool is **wanted** (so Check runs it) when the stored default sandbox is its kind or an open agent's `sandbox.provider` is (`Store::has_open_sandboxed_agent`); reading the status runs nothing (the held answer, else `unknown`), and Check runs only the wanted ones; `ready` (creation, and a turn) runs whether wanted or not, as B4's `ContainerEngine::ready` does. *Cost if wrong:* a check more or less.
17. **The program check of a sandboxed agent stays the host's in plan 1** (`ProgramService::runnable`, at creation, at a message and in `Programs::run_turn`), which is right for Strands Box ("runs the computer's claude"); Docker Sandboxes' "binding only" is plan 3's change at the three places (below). `Programs::run_turn` sends a sandboxed turn down its host path (`runnable`), and `ClaudeCodeHarness`'s `Sandboxed` branch gives the adapter the file the program status found, in `SandboxRun::program_file`. *Cost if wrong:* none before plan 3.
18. **The program's own folder variable is never listed as held back.** The design's table puts "any other" variable in held back, and the held-back sentence says "Give each a route in Settings to pass it", but a route on `CLAUDE_CONFIG_DIR` (A2's sign-in folder) is refused at the save (`SIGN_IN_RULE`, Decision 7) and a sandbox cannot use a folder. So the route table leaves it out, as the design leaves out another program's sign-in, and every held-back name is one a route could pass; when the folder is the program's only sign-in, `sandbox_sign_in_needs_variable` speaks of it. *Cost if wrong:* one arm of `route_table`; the folder's name is listed again.

### The answer to the brief's first question: who answers "is the work on this computer" for a sandboxed agent

| Site | What it asks today | Its answer for a sandboxed agent | Owner |
|---|---|---|---|
| `service::containers::turn_place` | `!is_container` → `TurnPlace::Host` | **Wrong without this plan**: a sandboxed row would run on the host. Task 11 decides `Sandboxed` first, from the record's `sandbox`, before `is_container`, and every refusal of it starts nothing; no path from a sandboxed agent reaches `Host` | plan 1 (Task 11) |
| `record_links::works_on_host` | `isolation != Container` | `Agent::works_on_host()` from Task 3: right for both tools | plan 1 (Task 3) |
| `service::turn::usable_for_message`, the `runnable` check in `create_agent_with_program`, and `Programs::run_turn`'s host path, which a sandboxed turn takes | the computer's `claude` for every non-container agent | right for Strands Box; Docker Sandboxes needs the binding only | plan 3 (Decision 17) |
| `service::agents::close_agent_with` (`ask_before_close`, the container's removal) | `is_container` | right for a container-only question; the sandbox's `remove` joins it in Task 11; Docker Sandboxes' `undelivered_work` reads `works_on_host()` | plan 1 adds `remove`; plan 3 the ask |
| `service::containers::deliver` | `needs_container` unless a container | right for every sandboxed agent (the design: no Deliver) | nobody |
| `engine::service` (wanted), `Store::has_open_container_agent`, `container_agent_ids`, the sweep | `isolation = 'container'` | right: a sandboxed agent is never a container | nobody |
| `intents::execution::launch_agent` (`admit_start`, the container branch, `env`) | `Isolation::Container` | right; the sandbox's choice joins it in Task 8; Docker Sandboxes' branch made here (call 27) is plan 3's | plan 1 (Tasks 8, 9); plan 3 |
| `RunWatch::in_container`, the `note_turn` skip | `TurnPlace::Container` | a host turn (Decision 10) | plans 2 and 3 |
| `Store::open_agents_of` (read by `AgentService::quiet_program`) | `isolation <> 'container'`, meaning "uses this machine's sign-in folder" | **Wrong without this plan from plan 2 on**: a sandboxed agent's sign-in is a variable the tool carries, so a change of the machine's sign-in folder must not quiet it. Task 3 adds `AND sandbox_json IS NULL`, with a store test | plan 1 (Task 3) |
| `forget_in` (behind `Store::set_setting_forgetting_sessions`) | `isolation <> 'container'`, the same meaning | **Wrong without this plan from plan 2 on**: Strands Box keeps the session in the profile, so a change of the machine's sign-in folder must not forget it. Task 3 adds `AND sandbox_json IS NULL`, with a store test | plan 1 (Task 3) |

Plans 2 and 3 can be built side by side, so neither may own the two store rules: plan 1 does them. Between plan 1 and plan 3 no helper answers wrongly because **no Docker Sandboxes agent can exist**: a sandbox is chosen only when its kind is provided (Decision 5: an honoured plugin with a registered adapter), and creation refuses otherwise before anything is made (Task 9's `a_sandbox_with_no_adapter_is_refused_before_anything_is_made`). A Strands Box agent (plan 2) works on this computer, runs the computer's `claude` and is not a container, so, with the two store rules of Task 3 and once Task 11 stops `turn_place` from answering `Host`, every helper's answer in this table is right for it. The rows marked "plans 2 and 3" (the hold) stay theirs: a Strands Box turn counts as a host turn until plan 2 says which failures are the tool's (Decision 10).

### The owner's calls this plan builds in

1. A guard beside the isolation (`Agent.sandbox`, never a fourth isolation; none around a container). *Cost:* the field moves into `isolation`; the adapter seam stays.
2. A Docker Sandboxes worktree agent is `worktree`, told apart by `works_on_host()` (Task 3's predicate). *Cost:* the predicate and its test change.
8. Nothing is pushed, and no fetch, said in the brief (Task 12's sentences). *Cost:* two brief constants.
9. Every variable is a sign-in, an inject route, a plain route or held back, held-back names always kept (Tasks 4, 10, 11). *Cost:* the route table's one function.
11. A sandboxed agent's sign-in must be a variable, never A2's own folder or the machine's login (`sandbox_sign_in_needs_variable`, Tasks 9, 11). *Cost:* one check.
12. SmithAgents never runs a tool's global setup: the `not_signed_in` and `needs_policy` sentences say what to run (Task 4). *Cost:* two sentences.
13. Records kept 90 days, at most 5,000 entries, denied first, masked, never logged (Tasks 10 and 11: the store, the retention and the constants in 10, the keeping in 11); Docker Sandboxes' differences are plan 3's. *Cost:* two constants.
14. Claude Code only: `wraps` read with the adapter's, and `sandbox_program_unsupported` (Tasks 6, 9). *Cost:* none now.
15. An agent keeps its sandbox for life: no route or setting changes `sandbox_json` after the insert (Tasks 3, 9). *Cost:* none now.
16. The polish pass is never sandboxed (Task 9's test). *Cost:* none now.
22. Four plans; this is the first. *Cost:* none.
23. A Docker Sandboxes worktree agent's brief names the repository's path "(in its sandbox)" (Task 12's `SandboxCopy`). *Cost:* one constant.
24. A default sandbox only for folder and worktree agents; a named one for a container agent is 400, never queued (Task 8). *Cost:* one match.
26. A Docker Sandboxes inject route is held back until R-S10 (Task 4). *Cost:* one arm, which plan 3 changes after R-S10.
28. Every folder agent works on this computer (`works_on_host()` true for every folder agent, Task 3). *Cost:* the predicate changes.

The others (3–7, 10, 17–21, 25, 27, 29) are plans 2, 3 and 4's; none changes a line here.

### Where `main` differs from the design (planned against `main`)

- A folder agent is "a folder with no source control" (`PLAIN_SYSTEM_APPEND`, `INVALID_ISOLATION`): Decision 12.
- `run::command` takes `Vec<String>`; the design's `Vec<OsString>`: Decision 6.
- `holds_sign_in` takes a `ContainerEnv`; the sandbox's sign-in check reads the route table's `sign_in` list instead (Task 4).
- `GroupKiller::stop` waits `STOP_GRACE` (2 s, `child_env.rs`) with no parameter: Task 5 adds `GroupKiller::stop_after(grace)` and `stop` calls it with `STOP_GRACE`.
- The plugin manager's finder looks `box` and `sbx` up like any command; Task 7 adds `guard_sandbox_lookup` beside `guard_program_lookup`, so a later embedded isolation manifest never has the manager look a real tool up under cargo.
- The contractgen type list is the `wire_types!` macro (decision 162), not a counted array.
- `IntentError::logged()` and `ServiceError::logged()` are exhaustive matches; `crates/server/src/api/tests.rs` holds `VARIANTS: [&str; 21]` of the intent errors (22 after Task 2).
- `IsolationSettings` literals that name every member (`crates/core/src/intent.rs`' test `the_isolation_settings_are_the_designs_json`, `crates/server/tests/intents.rs`, `crates/server/tests/engine.rs`) gain `sandbox` (Task 2); the others end in `..IsolationSettings::default()`.
- The design's "the guarded sentence names `--box-bin` or `--sbx-bin`": those flags are plans 2 and 3's. Plan 1 keeps the sentence (core text) and builds the guard on the lookups (Task 7).
- The design's "a refused turn keeps the message as every refused turn does": on `main` no refused turn stores its message (`send_message` refuses before `start_turn` appends it). Plan 1 stores nothing for a refused sandboxed turn either (Task 11).
- `main` has no stop of one agent's turn: a turn ends completed, failed, panicked, or `Dead` at the daemon's shutdown (`AgentService::shutdown`). Those are the four ends Task 11 tests.
- `brief.rs` has no test module; its tests are `crates/server/tests/brief.rs`, and `DEPENDENCIES_IN_PLACE` is private (Task 12 makes it `pub`).

### Files shared with other branches (name each in the task that touches it)

- **Merge order.** Fix-list 28 (`fix/contract-3`) merges into `main` first. This branch takes `main` once, when fix-list 28 has merged: before Task 1 if it has by then, else between tasks, with no builder or full check in this worktree. Its merge is mechanical (`fix/contract-3` does not touch `crates/plugin-protocol/src/manifest.rs`; the two files below are shared).
- `crates/plugin-protocol/src/manifest.rs`: Task 1 adds members to `Provides`, variants to `ManifestError` (with `rule()` arms), one call in `Manifest::parse` and an arm of `collect_unknown_fields`.
- `crates/server/src/plugins/discovery.rs` (Task 6) and `crates/server/tests/plugin_e2e.rs` (Tasks 3 and 7): fix-list 28 edits both (`load_backend`'s doc; its own tests); this plan's hunks are elsewhere, so both merges are mechanical.
- `docs/sign-ins.md` (A2 plan 3, `feat/sign-ins-in-the-app`, whose guides task edits it): Task 3 rewrites the first sentence of "Going back" and the parenthesis of the paragraph after it, nothing else.
- `crates/app/tests/common/ui.rs`, `crates/app/tests/model.rs`, `crates/app/tests/view_models.rs` (A2 plan 3, `feat/sign-ins-in-the-app`): Task 3 adds `sandbox: None` to their `Agent` literals and nothing else, as `f1ed313d` did for `isolation` and `delivery`.
- `crates/core/src/lib.rs` (`PROTOCOL`), `tools/contractgen/src/lib.rs` (`wire_types!`, `build_golden_agents`) and the three generated files: every wire branch; regenerate after the merge.
- `crates/server/src/record_links.rs` (D6, on `main`): one line in Task 3.
- `crates/smithagentsd/src/main.rs`, `.cargo/config.toml`, `tools/test-support/src/remote.rs`: B2 (`feat/runtime-providers`, a design only) may touch the daemon's start; Tasks 7 and 10 add lines beside the engine guard's and the existing start tasks, one each. `crates/smithagentsd/src/remote_ops.rs` (`WRAPPER_FLAGS`) is not touched: plan 1 adds no flag.
- `crates/smithagentsd/tests/daemon_process.rs` (B2 may touch it too; nothing conflicts today): three tasks edit it, each a few lines. Task 3 adds `sandbox: None` to its `Agent` literal; Task 5 changes `child_env.rs`' note in `every_cleared_environment_keeps_both_switches`; Task 7 sets the sandbox guard beside the engine's in its cleared environments and adds its guard test. (Task 10 touches only `main.rs` of the daemon's files.)

## Review Focus

1. **A sandboxed agent never runs on the host.** A sandboxed agent whose tool is not provided, turned off, not ready, or whose `before_turn` refuses, gets its message refused and nothing started; `turn_place` never answers `Host` for it, and no message is stored for the refused turn (Task 11: `a_sandboxed_agent_whose_tool_is_gone_is_refused_and_nothing_runs_on_the_host`, `a_refused_before_turn_stores_nothing_and_starts_nothing`).
2. **The after-steps run however the turn ended, and the record is there when the end is.** `after_turn` runs for a turn that completed, failed, panicked, or ended `Dead` at the daemon's shutdown, and the record's row is in the store before `AgentUpdated` with the turn's end state is published (Task 11: `after_turn_runs_for_every_end_and_the_record_is_written_first`).
3. **An older app's save.** A `PUT /v1/settings/agent-defaults` whose `isolation` has no `sandbox` keeps the stored one; with it, replaces it whole; a refused one changes nothing (Task 2: `a_save_without_the_sandbox_keeps_it_and_one_with_it_replaces_it_whole`, `the_sandbox_refusals_change_nothing`).
4. **A real database from before the migration.** Its agents read `sandbox: null`, its defaults read the sandbox defaults, and nothing else changes (Task 3: `a_database_from_before_0019_reads_its_agents_unsandboxed_and_loses_nothing`).
5. **No value or home path in a record or the log.** A record whose entries hold a resolved secret's value and paths under the home folder is stored masked (`[NAME]`) and with `~/…`; the log line of a kept record holds the agent id, provider, state and counts only (Task 11: `a_kept_record_is_masked_and_says_home_as_a_tilde`, `the_record_s_log_line_holds_counts_only`, `no_value_reaches_a_record_the_log_or_an_answer`; Task 10: `a_stored_record_s_debug_holds_no_text`).
6. **No test can find or run a real `box` or `sbx` through a plugin manager.** Every test manager's finder is `CommandFinder::new(vec![<the test's own folder>])`, or `..ManagerConfig::default()` once Task 7 has landed, never `CommandFinder::default()`; a folder a manager's finder reads holds no canary or stand-in tool (Global Constraints; Tasks 6, 7, 9: `a_built_in_isolation_provider_says_isolation_and_is_listed` asserts `needs_setup` over an empty folder, and every `Sx` and `sandboxes.rs` test ends asserting its canary's `ran` is absent).

## For later plans

Read by the planners of plans 2, 3 and 4; plan 1 builds none of it. The first two bullets answer the bullet "Decisions 9 and 10's follow-ups" below.

- **`prepare` out of the creation lock (Decision 9).** Plans 2 and 3 must move it out, as the design requires ("outside the daemon's agent-creation lock, as B4's clone is"). B4's container path is the model to reuse: choose the name and color under the lock and hold them with the `making` reservation (`choose_container_agent`; `Inner::taken` counts agents being made), make the worktree and run `prepare` outside it, then insert. Plan 3 also adds the per-repository lock the design names. A slow `prepare` held inside the lock today would hold every repository's agent creation.
- **The program's hold for a sandboxed turn (Decision 10).** Plans 2 and 3 must teach `RunWatch` which failures are the tool's (exit statuses, and the `StderrLine::ToolError` lines), as `in_container` does for the engine's 125 to 127. Otherwise a tool failure counts as the program failing and can hold Claude Code for every host agent too. They must also decide `note_turn` for a sandboxed turn. Its sign-in is a variable carried by the tool, never the machine's folder or login, which is why a container turn's readings are skipped today. A reading should hold the host's agents only where they sign in with the same variable.
- **A stored default the app cannot clear (Decision 4).** Plan 4's Settings must be able to clear the default sandbox (a `PUT` with `"sandbox": {"default": null}`); B4's app saves `isolation` without `sandbox`, which keeps the stored one.
- The sandbox sign-in check reads all 19 of Claude Code's rule variables, so `ANTHROPIC_BASE_URL` alone passes it; narrow it to the variables that sign in.
- The design's daemon-level canary for `box` and `sbx` belongs with the `--box-bin` and `--sbx-bin` flags.
- `after_turn` may begin while the tool's process group is still in its stop grace; `SANDBOX_STOP_GRACE` (10 s) is longer than `SHUTDOWN_GRACE` (5 s).
- Decisions 9 and 10's follow-ups, as answered above.
- An idea intent under Docker Sandboxes (`SandboxCopy`) has no append rule yet.

---

## Tasks

### Task 1: The isolation declaration in the manifest

**Files:**
- Modify: `crates/plugin-protocol/src/manifest.rs` (fix-list 28 does not touch it; this branch takes `main` after fix-list 28 merges) — `Provides` gains `isolation`; new `IsolationRole`, `IsolationCommand`; `ManifestError` gains five variants with their `rule()` arms; `Manifest::parse` calls `check_isolation_role` after `check_agent_role`; `collect_unknown_fields`' `provides` arm, whose keys are `["secrets", "agent"]`, gains `"isolation"` with its keys (`guards`, `wraps`, `worktree_work`, `records`, `secrets`, `command`, and under `command`: `adapter`, `command`, `fixed_env`), as the `agent` arm lists its own; a `provides_isolation_mut_for_test` beside `provides_agent_mut_for_test`
- Modify: `crates/plugin-protocol/src/lib.rs` (re-export the two types beside `AgentRole`, `AgentCommand`)
- Create: `crates/plugin-protocol/tests/isolation.rs` (a new file, so the shared `tests/manifest.rs` is not touched)

**Interfaces:**
- Consumes: `Provides`, `CommandDecl`, `ManifestError`, the private helpers `is_usable_variable` and `is_plain_value`, `MAX_FIXED_ENV` (8), `MAX_FIXED_ENV_VALUE_CHARS` (256).
- Produces:
  ```rust
  // in Provides, after `agent`:
  /// `[provides.isolation]`: the plugin provides a sandbox.
  #[serde(default)]
  pub isolation: Option<IsolationRole>,

  /// `[provides.isolation]`: what is provided, in words the daemon reads
  /// (each word it does not know is dropped by the daemon, not here).
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[non_exhaustive]
  pub struct IsolationRole {
      pub guards: Vec<String>,          // 1 to 8 plain words, each once
      pub wraps: Vec<String>,           // 1 to 8 plain words, each once
      #[serde(default)]
      pub worktree_work: Option<String>, // a plain word, given exactly when `guards` holds "worktree"
      pub records: Vec<String>,         // 1 to 8 plain words, each once
      #[serde(default)]
      pub secrets: Option<String>,      // a plain word
      #[serde(default)]
      pub command: Option<IsolationCommand>,
  }

  /// `[provides.isolation.command]`: the binding, by one of the manifest's
  /// commands, run by the daemon's compiled-in adapter `adapter`.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[non_exhaustive]
  pub struct IsolationCommand {
      pub adapter: String,
      pub command: String,
      #[serde(default)]
      pub fixed_env: BTreeMap<String, String>,
  }

  pub const MAX_ISOLATION_WORDS: usize = 8;
  /// `^[a-z][a-z0-9_]{0,31}$`.
  pub fn is_plain_word(word: &str) -> bool;

  // ManifestError, after the agent's variants:
  IsolationNeedsCommand,   // "an isolation provider fulfilled by code needs a newer contract"
  IsolationWords,          // "[provides.isolation] guards, wraps and records are each 1 to 8 words of lower-case letters, digits and underscores, each named once, and worktree_work and secrets are one such word"
  IsolationWorktreeWork,   // "[provides.isolation] worktree_work must be given exactly when guards names worktree"
  IsolationUnknownCommand, // "[provides.isolation.command] names a command the manifest does not declare, or one with env"
  IsolationFixedEnv,       // "[provides.isolation.command] fixed_env holds a name or a value that is not allowed"
  ```
  `fn check_isolation_role(role: &IsolationRole, commands: &[CommandDecl]) -> Result<(), ManifestError>` (private), in that order: the binding, the words, `worktree_work`, the command, `fixed_env` (at most `MAX_FIXED_ENV`, each name `is_usable_variable`, each value `is_plain_value(value, MAX_FIXED_ENV_VALUE_CHARS)`: the agent binding's rule without the sign-in names).

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/isolation.rs`, over a helper `fn manifest(extra: &str) -> String` that writes the design's Strands Box manifest (`id = "strands-box"`, `contract = 1`, `host = "in-process"`, one `[[commands]]` `box` with `min_version = "0.3.3"` and `install_url`) followed by `extra`:

  ```rust
  const STRANDS_BOX: &str = r#"
  [provides.isolation]
  guards = ["folder", "worktree"]
  wraps = ["claude_code"]
  worktree_work = "in_place"
  records = ["commands", "command_files", "network_requests", "mcp_calls"]
  secrets = "injected"

  [provides.isolation.command]
  adapter = "strands_box"
  command = "box"
  fixed_env = { BOX_TELEMETRY = "0", DO_NOT_TRACK = "1" }
  "#;

  #[test]
  fn the_designs_strands_box_manifest_reads() {
      let m = Manifest::parse(&manifest(STRANDS_BOX)).unwrap();
      let role = m.provides().isolation.as_ref().unwrap();
      assert_eq!(role.guards, ["folder", "worktree"]);
      assert_eq!(role.wraps, ["claude_code"]);
      assert_eq!(role.worktree_work.as_deref(), Some("in_place"));
      assert_eq!(role.records, ["commands", "command_files", "network_requests", "mcp_calls"]);
      assert_eq!(role.secrets.as_deref(), Some("injected"));
      let binding = role.command.as_ref().unwrap();
      assert_eq!((binding.adapter.as_str(), binding.command.as_str()), ("strands_box", "box"));
      assert_eq!(binding.fixed_env["BOX_TELEMETRY"], "0");
  }

  #[test]
  fn the_designs_strands_box_manifest_has_no_unknown_field() {
      // Without the `isolation` arm in `collect_unknown_fields`, every key would be an UnknownField note that the
      // daemon chains into `not_honoured`.
      let m = Manifest::parse(&manifest(STRANDS_BOX)).unwrap();
      assert!(m.notes().is_empty(), "{:?}", m.notes());
      assert!(Manifest::parse_strict(&manifest(STRANDS_BOX)).is_ok());
      // An optional key misspelt (`secrets` has `#[serde(default)]`; a required one would fail `parse` itself and
      // never reach the unknown-field arm): `parse` reads it with one note, and `parse_strict` refuses it.
      let typo = STRANDS_BOX.replace("secrets =", "secret =");
      let read = Manifest::parse(&manifest(&typo)).unwrap();
      assert_eq!(read.notes().len(), 1, "{:?}", read.notes());
      assert!(Manifest::parse_strict(&manifest(&typo)).is_err(), "a misspelt key is still found");
  }

  #[test]
  fn an_unknown_word_loads_for_the_daemon_to_drop() {
      let text = STRANDS_BOX.replace(r#"wraps = ["claude_code"]"#, r#"wraps = ["claude_code", "kiro"]"#);
      assert!(Manifest::parse(&manifest(&text)).is_ok());
  }

  #[test]
  fn each_isolation_rule_refuses_with_its_sentence() {
      let refused = |text: String| Manifest::parse(&manifest(&text)).unwrap_err();
      let no_binding = STRANDS_BOX.split("[provides.isolation.command]").next().unwrap().to_owned();
      assert_eq!(refused(no_binding).rule(), "an isolation provider fulfilled by code needs a newer contract");
      for (from, to) in [
          (r#"guards = ["folder", "worktree"]"#, r#"guards = []"#),
          (r#"guards = ["folder", "worktree"]"#, r#"guards = ["folder", "folder", "worktree"]"#),
          (r#"wraps = ["claude_code"]"#, r#"wraps = ["Claude Code"]"#),
          (r#"wraps = ["claude_code"]"#, r#"wraps = ["a","b","c","d","e","f","g","h","i"]"#),
          (r#"secrets = "injected""#, r#"secrets = "in jected""#),
      ] {
          assert!(matches!(refused(STRANDS_BOX.replace(from, to)), ManifestError::IsolationWords), "{to}");
      }
      let no_work = STRANDS_BOX.replace("worktree_work = \"in_place\"\n", "");
      assert!(matches!(refused(no_work), ManifestError::IsolationWorktreeWork));
      let folder_only = STRANDS_BOX.replace(r#"guards = ["folder", "worktree"]"#, r#"guards = ["folder"]"#);
      assert!(matches!(refused(folder_only), ManifestError::IsolationWorktreeWork));
      let other = STRANDS_BOX.replace(r#"command = "box""#, r#"command = "sbx""#);
      assert!(matches!(refused(other), ManifestError::IsolationUnknownCommand));
      let bad_env = STRANDS_BOX.replace(r#"DO_NOT_TRACK = "1""#, r#""1BAD" = "1""#);
      assert!(matches!(refused(bad_env), ManifestError::IsolationFixedEnv));
  }

  #[test]
  fn a_binding_on_a_command_with_env_is_refused() { /* a `[[commands]]` `box` with `env = ["BOX_TOKEN"]`: IsolationUnknownCommand */ }

  #[test]
  fn a_manifest_without_isolation_has_none() {
      // The embedded agent providers' manifests, read from crates/server/src/plugins/embedded/, parse with `isolation: None`.
  }
  ```
  The `rule()` sentences of the four other variants are asserted equal to the strings in Interfaces.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-protocol --features test-util --test isolation`: FAIL (no `isolation` member).

- [ ] **Step 3: Implement** the types, `is_plain_word`, `check_isolation_role`, the variants and their `rule()` arms, the parse call, the `isolation` arm of `collect_unknown_fields`, the re-exports and `provides_isolation_mut_for_test(&mut self) -> &mut Option<IsolationRole>` (`#[cfg(feature = "test-util")] #[doc(hidden)]`).

- [ ] **Step 4: Run them and see them pass** — the same command, then `nice -n 10 cargo test -p smithagents-plugin-protocol --features test-util --test manifest` (unchanged, still passing), `cargo fmt --all --check`, CLIPPY(`smithagents-plugin-protocol`).

- [ ] **Step 5: Commit** — `feat(plugin-protocol): [provides.isolation], a plugin that provides a sandbox`.

### Task 2: The sandbox in the agent defaults

**Files:**
- Create: `crates/core/src/sandbox.rs` (this task: `SandboxKind`, `BoxPolicy`, `BoxSettings`, `SandboxSettings`, `SecretRoute`, `RouteKind`, `RouteHeader`, and their tests)
- Modify: `crates/core/src/lib.rs` (`pub mod sandbox;`; `PROTOCOL` and its history line)
- Modify: `crates/core/src/intent.rs` (`IsolationSettings` gains `sandbox`; the test `the_isolation_settings_are_the_designs_json` gains the member in its exact JSON and its literal)
- Create: `crates/server/src/sandbox/mod.rs` (only `pub mod settings;` in this task) and `crates/server/src/sandbox/settings.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod sandbox;`)
- Modify: `crates/server/src/intents/mod.rs` (`IsolationRequest` gains `sandbox`; `into_settings` takes the stored settings; `From<IsolationSettings>`)
- Modify: `crates/server/src/intents/lifecycle.rs` (`IntentService::put_agent_defaults`)
- Modify: `crates/server/src/intents/error.rs` (`IntentError::InvalidSandboxSettings` in `code()`, `logged()`, `status_and_code()`)
- Modify: `crates/server/src/api/tests.rs` (`variant()`, `VARIANTS: [&str; 22]`, the status case)
- Modify: `crates/server/tests/intents.rs`, `crates/server/tests/engine.rs` (their `IsolationSettings` literals end in `..IsolationSettings::default()`), `crates/server/tests/api.rs` (B4's whole-`isolation` assertions and `isolation_default()` gain the sandbox's default)
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`: `BoxPolicy`, `BoxSettings`, `RouteHeader`, `RouteKind`, `SandboxKind`, `SandboxSettings`, `SecretRoute`)
- Modify (generated): the three wire files
- Test: `crates/server/tests/api.rs`

**Interfaces:**
- Consumes: `IsolationSettings`, `IsolationRequest`, the private deserializer `present` (`intents/mod.rs`), `SignInRules::program_of`, `CLAUDE_CODE_SIGN_IN`, `assigns_sign_in`, `CommandDecl::is_valid_env_name` (`smithagents_plugin_protocol`; `secrets::pointer::is_variable_name` wraps it but its module is private), `AgentService::programs()`, `ProgramService::rules()`.
- Produces:
  ```rust
  // crates/core/src/sandbox.rs (every type: Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema under `schema`)
  #[derive(Copy, Eq, Hash, PartialOrd, Ord)] #[serde(rename_all = "snake_case")]
  pub enum SandboxKind { StrandsBox, DockerSandboxes }
  impl SandboxKind {
      pub const ALL: [SandboxKind; 2];
      pub fn word(self) -> &'static str;   // "strands_box", "docker_sandboxes": the adapter's word too
      pub fn label(self) -> &'static str;  // "Strands Box", "Docker Sandboxes"
      pub fn from_adapter(word: &str) -> Option<SandboxKind>;
  }
  #[derive(Copy, Eq, Default)] #[serde(rename_all = "snake_case")]
  pub enum BoxPolicy { Open, #[default] Scoped, Locked }
  pub struct BoxSettings {
      #[serde(default)] pub policy: BoxPolicy,
      #[serde(default = "default_tools")] pub tools: Vec<String>,   // ["git"]
  }   // Default: Scoped, ["git"]
  #[derive(Default)]
  pub struct SandboxSettings {
      #[serde(default)] pub default: Option<SandboxKind>,
      #[serde(default)] pub strands_box: BoxSettings,
      #[serde(default)] pub routes: Vec<SecretRoute>,
  }
  #[derive(Copy, Eq)] #[serde(rename_all = "snake_case")]
  pub enum RouteKind { Inject, Plain }
  pub struct SecretRoute {
      pub variable: String,
      pub kind: RouteKind,
      #[serde(default)] pub hosts: Vec<String>,
      #[serde(default)] pub header: Option<RouteHeader>,
  }
  #[derive(Eq)] #[serde(rename_all = "snake_case")]
  pub enum RouteHeader { Bearer, Token, BasicAuth, Name(String) }   // "bearer" | "token" | "basic_auth" | {"name": "X-Api-Key"}
  pub const MAX_BOX_TOOLS: usize = 16;
  pub const MAX_ROUTE_HOSTS: usize = 8;
  pub const INVALID_SANDBOX_SETTINGS: &str = "The sandbox settings are not valid";   // the sentence is `{INVALID_SANDBOX_SETTINGS}: {rule}.`

  // crates/core/src/intent.rs, IsolationSettings gains after `container`:
  #[serde(default)] pub sandbox: SandboxSettings,

  // crates/server/src/sandbox/settings.rs
  /// The first rule `settings` breaks, as Decision 7's sentence; `is_sign_in`
  /// says whether a name is a program's sign-in or folder variable.
  pub fn refusal(settings: &SandboxSettings, is_sign_in: impl Fn(&str) -> bool) -> Option<&'static str>;
  /// 1 to 253 bytes of dot-separated labels, each 1 to 63 ASCII letters,
  /// digits and hyphens, not beginning or ending with a hyphen: no scheme,
  /// port, path, `*` or space.
  pub fn is_plain_host(text: &str) -> bool;
  /// 1 to 64 ASCII letters, digits and hyphens.
  pub fn is_header_name(text: &str) -> bool;
  pub const TOOLS_RULE: &str; pub const VARIABLE_RULE: &str; pub const TWICE_RULE: &str;
  pub const SIGN_IN_RULE: &str; pub const INJECT_RULE: &str; pub const HEADER_RULE: &str; pub const PLAIN_RULE: &str;
  // (the seven texts of Decision 7, exactly)

  // crates/server/src/intents/mod.rs
  pub struct IsolationRequest {   // as on main, plus:
      /// Absent keeps what is stored (decision 119's rule one level down); never null.
      #[serde(default, deserialize_with = "present")]
      pub sandbox: Option<SandboxSettings>,
  }
  impl IsolationRequest { pub fn into_settings(self, stored: &IsolationSettings) -> IsolationSettings; }

  // crates/server/src/intents/error.rs
  #[error("{INVALID_SANDBOX_SETTINGS}: {0}.")]
  InvalidSandboxSettings(&'static str),   // 400 invalid_sandbox_settings; logged as its code
  ```
  The `PUT`'s rules, in `put_agent_defaults`, after the isolation's own: `refusal(sandbox, is_sign_in)` where `is_sign_in` is `|name| rules.program_of(name).is_some()` over `AgentService::programs()`'s `rules()`, or `assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name)` with no programs service. The all-present arm reads nothing stored only when `isolation.sandbox` is present too; otherwise the stored record is read and `isolation.into_settings(&stored.isolation)` keeps its `sandbox`.

- [ ] **Step 1: Write the failing tests.**

  In `crates/core/src/sandbox.rs`' tests:
  ```rust
  #[test]
  fn the_sandbox_settings_are_the_designs_json() {
      assert_eq!(
          serde_json::to_value(SandboxSettings::default()).unwrap(),
          json!({"default": null, "strands_box": {"policy": "scoped", "tools": ["git"]}, "routes": []})
      );
      assert_eq!(serde_json::from_value::<SandboxSettings>(json!({})).unwrap(), SandboxSettings::default());
      let routes = json!([
          {"variable": "GH_TOKEN", "kind": "inject", "hosts": ["api.github.com"], "header": "token"},
          {"variable": "LOG_LEVEL", "kind": "plain"},
          {"variable": "X_KEY", "kind": "inject", "hosts": ["api.example.com"], "header": {"name": "X-Api-Key"}}]);
      let read: Vec<SecretRoute> = serde_json::from_value(routes).unwrap();
      assert_eq!(read[0].header, Some(RouteHeader::Token));
      assert_eq!(read[1].hosts, Vec::<String>::new());
      assert_eq!(read[2].header, Some(RouteHeader::Name("X-Api-Key".into())));
      // A member a later build adds is read past.
      let later: SandboxSettings = serde_json::from_value(json!({"default": "strands_box", "kind": "box"})).unwrap();
      assert_eq!(later.default, Some(SandboxKind::StrandsBox));
  }

  #[test]
  fn the_kinds_have_their_words_and_labels() {
      assert_eq!(SandboxKind::ALL.map(SandboxKind::word), ["strands_box", "docker_sandboxes"]);
      assert_eq!(SandboxKind::ALL.map(SandboxKind::label), ["Strands Box", "Docker Sandboxes"]);
      for kind in SandboxKind::ALL {
          assert_eq!(serde_json::to_value(kind).unwrap(), kind.word());
          assert_eq!(SandboxKind::from_adapter(kind.word()), Some(kind));
      }
      assert_eq!(SandboxKind::from_adapter("box"), None);
  }
  ```
  In `crates/core/src/intent.rs`' test `the_isolation_settings_are_the_designs_json`, the exact JSON becomes `{"default": "worktree", "container": {…as on main…}, "sandbox": {"default": null, "strands_box": {"policy": "scoped", "tools": ["git"]}, "routes": []}}`; its literal adds `sandbox: SandboxSettings::default()`; its "later member" line stays and still reads.

  In `crates/server/src/sandbox/settings.rs`' tests:
  ```rust
  fn route(variable: &str, kind: RouteKind, hosts: &[&str], header: Option<RouteHeader>) -> SecretRoute { /* … */ }
  fn with_routes(routes: Vec<SecretRoute>) -> SandboxSettings { SandboxSettings { routes, ..SandboxSettings::default() } }
  fn sign_in(name: &str) -> bool { name == "ANTHROPIC_API_KEY" || name == "CLAUDE_CONFIG_DIR" }

  #[test]
  fn each_sandbox_rule_and_its_sentence() {
      assert_eq!(refusal(&SandboxSettings::default(), sign_in), None);
      let tools = |tools: Vec<&str>| SandboxSettings {
          strands_box: BoxSettings { tools: tools.into_iter().map(String::from).collect(), ..BoxSettings::default() },
          ..SandboxSettings::default()
      };
      assert_eq!(refusal(&tools(vec!["git", "cargo", "a-b-1"]), sign_in), None);
      for bad in [vec![], vec!["Git"], vec!["1git"], vec!["git_x"], vec![&"a".repeat(33)[..]]] {
          assert_eq!(refusal(&tools(bad.clone()), sign_in), Some(TOOLS_RULE), "{bad:?}");
      }
      assert_eq!(refusal(&tools(vec!["git"; 17]), sign_in), Some(TOOLS_RULE));
      let token = Some(RouteHeader::Token);
      assert_eq!(refusal(&with_routes(vec![route("1X", RouteKind::Plain, &[], None)]), sign_in), Some(VARIABLE_RULE));
      // The sentence says the limit `is_valid_env_name` enforces: 128 bytes pass, 129 are refused with it.
      assert_eq!(refusal(&with_routes(vec![route(&"V".repeat(128), RouteKind::Plain, &[], None)]), sign_in), None);
      assert_eq!(refusal(&with_routes(vec![route(&"V".repeat(129), RouteKind::Plain, &[], None)]), sign_in), Some(VARIABLE_RULE));
      assert_eq!(refusal(&with_routes(vec![route("A", RouteKind::Plain, &[], None), route("A", RouteKind::Plain, &[], None)]), sign_in), Some(TWICE_RULE));
      assert_eq!(refusal(&with_routes(vec![route("ANTHROPIC_API_KEY", RouteKind::Plain, &[], None)]), sign_in), Some(SIGN_IN_RULE));
      assert_eq!(refusal(&with_routes(vec![route("CLAUDE_CONFIG_DIR", RouteKind::Plain, &[], None)]), sign_in), Some(SIGN_IN_RULE));
      for (hosts, header) in [(vec![], token.clone()), (vec!["api.github.com"], None),
                              (vec!["https://api.github.com"], token.clone()), (vec!["api.github.com:443"], token.clone()),
                              (vec!["*.github.com"], token.clone()), (vec!["h"; 9], token.clone())] {
          assert_eq!(refusal(&with_routes(vec![route("GH", RouteKind::Inject, &hosts, header)]), sign_in), Some(INJECT_RULE));
      }
      assert_eq!(refusal(&with_routes(vec![route("GH", RouteKind::Inject, &["api.github.com"], Some(RouteHeader::Name("X Key".into())))]), sign_in), Some(HEADER_RULE));
      assert_eq!(refusal(&with_routes(vec![route("L", RouteKind::Plain, &["api.github.com"], None)]), sign_in), Some(PLAIN_RULE));
      assert_eq!(refusal(&with_routes(vec![route("L", RouteKind::Plain, &[], token)]), sign_in), Some(PLAIN_RULE));
      // The default is accepted whatever the tool's state.
      let set = SandboxSettings { default: Some(SandboxKind::DockerSandboxes), ..SandboxSettings::default() };
      assert_eq!(refusal(&set, sign_in), None);
  }

  #[test]
  fn the_rule_sentences_are_the_plan_s() {
      // Each of the seven constants equals, exactly, its text in Global Constraints' "Names, limits and texts";
      // none holds a `.` at its end (the 400's own sentence adds it) and none names a value.
      assert_eq!(TOOLS_RULE, "Strands Box's tools are 1 to 16 names, each a lower-case letter followed by at most 31 lower-case letters, digits or hyphens");
      assert_eq!(VARIABLE_RULE, "a route's variable is a name of at most 128 letters, digits and underscores that does not begin with a digit");
      // … TWICE_RULE, SIGN_IN_RULE, INJECT_RULE, HEADER_RULE, PLAIN_RULE likewise.
  }
  ```

  In `crates/server/tests/api.rs`:
  ```rust
  #[tokio::test]
  async fn a_save_without_the_sandbox_keeps_it_and_one_with_it_replaces_it_whole() {
      // GET's isolation.sandbox is the default JSON above.
      // PUT {"queue_limit": null, "isolation": {"default": "worktree", "sandbox": SET}} where SET is
      //   {"default": "strands_box", "strands_box": {"policy": "locked", "tools": ["git", "cargo"]},
      //    "routes": [{"variable": "GH_TOKEN", "kind": "inject", "hosts": ["api.github.com"], "header": "token"}]}
      //   → 200 and answer["isolation"]["sandbox"] == SET (every member written back).
      // PUT {"queue_limit": 2, "isolation": {"default": "container"}} (no sandbox) → 200, sandbox still SET,
      //   and isolation.default "container".
      // PUT {"queue_limit": 2} (no isolation) → 200, sandbox still SET.
      // PUT {"queue_limit": 2, "isolation": {"sandbox": {"routes": []}}} → 200, sandbox the default but routes [].
  }

  #[tokio::test]
  async fn the_sandbox_refusals_change_nothing() {
      // With SET stored, each of: a tool "Git"; 17 tools; a route on ANTHROPIC_API_KEY; an inject route with no
      // header; a plain route with a host; "sandbox": null; "sandbox": {"default": "box"} →
      // 400 with error "invalid_sandbox_settings" (or "bad_request" for null and an unknown kind, as the body's
      // own reading answers), message == format!("The sandbox settings are not valid: {rule}.") for the rule
      // cases, and GET still answers SET.
  }
  ```
  The two B4 tests that compare a whole `isolation` (`a_save_without_the_isolation_keeps_it_and_one_with_it_replaces_it_whole`, through `isolation_default()`) gain `"sandbox": <the default JSON>` in their expected values; their "later member" case (`"sandbox": {"kind": "box"}`) now reads as the default sandbox and is kept as such.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-core --lib sandbox`, `nice -n 10 cargo test -p smithagents-server --lib sandbox::settings`, `nice -n 10 cargo test -p smithagents-server --test api sandbox`: FAIL (types missing).

- [ ] **Step 3: Implement** the core types, `IsolationSettings.sandbox`, `refusal`, `is_plain_host`, `is_header_name`, the request's member and `into_settings(self, stored)`, the `PUT`'s rules and its read of what is stored, the `IntentError` variant (in `logged()`'s fixed-code group, beside `InvalidIsolationSettings`), the `api/tests.rs` lists, `PROTOCOL` (the number on `main` plus one, 15 today, which the coordinator sets again at the merge; the history line's first clause, `15: agent sandboxes: the agent defaults' sandbox (its default, Strands Box's settings, the secrets' routes)`), the `wire_types!` names, then `nice -n 10 cargo run -q -p contractgen -- generate`.

- [ ] **Step 4: Run them and see them pass** — the three commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --test intents`, `--test engine`, `--test api`, `nice -n 10 cargo test -p smithagents-core --test wire_schema`, `nice -n 10 cargo run -q -p contractgen -- check`, `cargo fmt --all --check`, CLIPPY(`smithagents-core`, `smithagents-server`, `contractgen`).

- [ ] **Step 5: Commit** — `feat: the sandbox in the agent defaults, its settings and routes, validated`.

### Task 3: The agent's sandbox and migration 0019

**Files:**
- Create: `crates/server/migrations/0019_sandboxes.sql` (the design's four statements exactly: the `ALTER TABLE agents ADD COLUMN sandbox_json TEXT;`, the `sandbox_records` table, its two indexes)
- Modify: `crates/core/src/sandbox.rs` (`AgentSandbox`)
- Modify: `crates/core/src/agent.rs` (`Agent` gains `sandbox`; `Agent::works_on_host`; the tests' literals)
- Modify: `crates/core/src/event.rs` (its `Agent` literals)
- Modify: `crates/core/src/lib.rs` (the history line gains `; an agent's sandbox`)
- Modify: `crates/server/src/store/agents.rs` (`agent_from_row` reads `sandbox_json`; the insert binds it; `Store::has_open_sandboxed_agent`; the two "uses this machine's sign-in folder" rules leave a sandboxed agent out, each by `AND sandbox_json IS NULL` beside its `isolation <> 'container'`: `Store::open_agents_of` (read by `AgentService::quiet_program`) and `forget_in` (behind `Store::set_setting_forgetting_sessions`), with their docs saying why: a sandboxed agent's sign-in is a variable the tool carries and its session is the tool's, so a change of this machine's sign-in folder never concerns it)
- Modify: `crates/server/src/store/mod.rs` (the migration test beside `a_database_from_before_0018_gains_plugin_vocabulary_and_loses_nothing`, built the same way; its `Agent` literal; `STATE_MIGRATIONS` is `sqlx::migrate!` and needs no edit)
- Modify: `crates/server/src/record_links.rs` (D6: `works_on_host` calls `Agent::works_on_host`; one line and its comment)
- Modify: every other `Agent { … }` literal, adding `sandbox: None` and nothing else: `crates/server/src/api/tests.rs`, `crates/server/src/service/agents.rs`, `crates/server/src/service/containers.rs`, `crates/server/tests/engine.rs`, `crates/server/tests/plugin_api.rs`, `crates/server/tests/plugin_e2e.rs` (shared with fix-list 28, `fix/contract-3`: a different hunk, mechanical), `crates/server/tests/record_links.rs`, `crates/server/tests/sign_ins.rs`, `crates/server/tests/store_scaling.rs`, `crates/smithagentsd/tests/daemon_process.rs`, and the app's (shared with A2 plan 3: literals only) `crates/app/tests/common/ui.rs`, `crates/app/tests/model.rs`, `crates/app/tests/view_models.rs`. Before Step 3, `grep -rn "Agent {" crates tools --include=*.rs` and add the member wherever all members are named.
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`: `AgentSandbox`; `build_golden_agents`: every agent `sandbox: None` but the `idle` one, `Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: Some(BoxPolicy::Scoped) })`; the hand-written TypeScript in `WIRE_TS_TEMPLATE`, as B4 added `isolation?` and `delivery?`: a new `export interface AgentSandbox {\n  provider: "strands_box" | "docker_sandboxes";\n  policy?: "open" | "scoped" | "locked" | null;\n}` before `export interface Agent`, and `  sandbox?: AgentSandbox | null;` after `delivery?`; the test `the_wire_ts_names_every_isolation_and_the_agent_s_two_members`, whose name counts members, is renamed `the_wire_ts_names_every_isolation_and_the_agent_s_later_members` and asserts `"  delivery?: Delivery | null;\n  sandbox?: AgentSandbox | null;\n}"` and the `AgentSandbox` interface)
- Modify: `docs/sign-ins.md` (shared with `feat/sign-ins-in-the-app`, whose guides task edits it: one sentence and one parenthesis, in one section). Its "Going back" first sentence names the one migration a build added and goes stale at each new one; it becomes, naming no migration: `A daemon from before this build does not open a database this one has opened: each build that adds a migration is one-way, as after the migrations before it. **Copy the database first** if going back matters.` The next paragraph's parenthesis, `(one only builds without this migration have used)`, pointed at the migration the old sentence named; it becomes `(one that only builds before this one have used)`. The rest of that paragraph, its two bullets and the rest of the section are unchanged. Read `docs/agent-programs.md`' "Going back" too: its two paragraphs say what `0010` and `0013` added and stay true after `0019`, so it is not edited unless a sentence there says a build adds only one migration. The guides name no decision, plan, task or branch.
- Modify: `crates/core/tests/wire_schema.rs` (`golden_wire_fixtures_deserialize_into_core_types` asserts every golden agent has the `sandbox` member and exactly one is sandboxed)
- Modify (generated): the three wire files

**Interfaces:**
- Consumes: `SandboxKind`, `BoxPolicy` (Task 2), `Isolation`.
- Produces:
  ```rust
  // crates/core/src/sandbox.rs
  /// The sandbox an agent was made with; fixed for its life.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct AgentSandbox {
      pub provider: SandboxKind,
      /// The Strands Box policy its profile was made with; `None` for Docker Sandboxes.
      #[serde(default)] pub policy: Option<BoxPolicy>,
  }

  // crates/core/src/agent.rs, Agent gains after `delivery`:
  /// The sandbox it runs in; `None`: none. Never changes.
  #[serde(default)]
  pub sandbox: Option<AgentSandbox>,
  impl Agent {
      /// Whether its work is in a folder of this computer: false for a
      /// `container` agent and for a Docker Sandboxes `worktree` agent, true
      /// for every other, every folder agent included.
      pub fn works_on_host(&self) -> bool;
  }

  // crates/server/src/store/agents.rs
  /// Whether an open agent (`closed_at IS NULL`) is sandboxed by `kind`:
  /// `json_extract(sandbox_json, '$.provider') = kind.word()`. One query on the reader.
  /// # Errors  StoreError::Sqlx on failure.
  pub async fn has_open_sandboxed_agent(&self, kind: SandboxKind) -> Result<bool, StoreError>;
  ```
  `sandbox_json` holds `AgentSandbox` as on the wire, or SQL `NULL` for none; a reader ignores members it does not know (plan 3 adds a store-only one). Nothing updates `sandbox_json` after the insert (call 15).

- [ ] **Step 1: Write the failing tests.**

  In `crates/core/src/agent.rs`' tests:
  ```rust
  #[test]
  fn works_on_host_for_every_isolation_and_sandbox() {
      let ds = Some(AgentSandbox { provider: SandboxKind::DockerSandboxes, policy: None });
      let sb = Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: Some(BoxPolicy::Scoped) });
      for (isolation, sandbox, on_host) in [
          (Isolation::Folder, None, true), (Isolation::Worktree, None, true), (Isolation::Container, None, false),
          (Isolation::Folder, sb, true), (Isolation::Worktree, sb, true),
          (Isolation::Folder, ds, true), (Isolation::Worktree, ds, false),
      ] {
          let agent = Agent { isolation, sandbox, ..agent_fixture() };
          assert_eq!(agent.works_on_host(), on_host, "{isolation:?} {sandbox:?}");
      }
  }

  #[test]
  fn an_agent_s_sandbox_is_the_designs_json_and_null_by_default() {
      let agent = Agent { sandbox: Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: Some(BoxPolicy::Scoped) }), ..agent_fixture() };
      assert_eq!(serde_json::to_value(&agent).unwrap()["sandbox"], json!({"provider": "strands_box", "policy": "scoped"}));
      let ds = AgentSandbox { provider: SandboxKind::DockerSandboxes, policy: None };
      assert_eq!(serde_json::to_value(ds).unwrap(), json!({"provider": "docker_sandboxes", "policy": null}));
      let mut older = serde_json::to_value(agent_fixture()).unwrap();
      older.as_object_mut().unwrap().remove("sandbox");
      assert_eq!(serde_json::from_value::<Agent>(older).unwrap().sandbox, None);
  }
  ```
  (`agent_fixture()` is the module's existing agent helper, or one this task adds there returning a worktree agent with every member set.)

  In `crates/server/src/store/mod.rs`' tests, beside `a_database_from_before_0018_gains_plugin_vocabulary_and_loses_nothing`:
  ```rust
  #[tokio::test]
  async fn a_database_from_before_0019_reads_its_agents_unsandboxed_and_loses_nothing() {
      // Migrate a file database with the migrations of version < 19 only; insert a repo, a folder agent and a
      // worktree agent, and an agent_defaults row holding B4's isolation (no sandbox); run all migrations.
      // Then: both agents read sandbox == None and every other member as inserted; the defaults read
      // isolation.sandbox == SandboxSettings::default(); `sandbox_records` exists and is empty;
      // has_open_sandboxed_agent(each kind) is false.
  }

  #[tokio::test]
  async fn an_agent_s_sandbox_is_kept_and_read_back() {
      // insert_agent an agent with Some(AgentSandbox{StrandsBox, Some(Locked)}) and one with DockerSandboxes;
      // get_agent and list_agents read both back equal; has_open_sandboxed_agent(StrandsBox) is true;
      // after close_agent of that one it is false; the DockerSandboxes one keeps DockerSandboxes true.
  }

  #[tokio::test]
  async fn a_sandboxed_agent_is_never_quieted_for_the_machine_s_sign_in_folder() {
      // Open Claude Code agents: a worktree one, a Strands Box worktree one, a Docker Sandboxes worktree one and a
      // container one. open_agents_of(ClaudeCode) is the first only.
  }

  #[tokio::test]
  async fn a_sandboxed_agent_keeps_its_session_when_the_sign_in_folder_changes() {
      // The same four, each with a harness_session_id. set_setting_forgetting_sessions(key, value, &all four ids):
      // only the first's session is forgotten; the sandboxed two and the container one keep theirs.
  }
  ```
  In `crates/server/src/record_links.rs`' tests: a Docker Sandboxes worktree agent whose `worktree_path` is the record's worktree is not linked by worktree, and a Strands Box one is (`a_sandboxed_agent_links_by_worktree_only_when_its_work_is_here`).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-core --lib agent`, `nice -n 10 cargo test -p smithagents-server --lib store::tests`, `--lib record_links`: FAIL.

- [ ] **Step 3: Implement** the migration (its sqlx description `sandboxes`), `AgentSandbox`, `Agent.sandbox`, `works_on_host`, the store's read and write of `sandbox_json` (serde_json of `AgentSandbox`; a value that does not read is `StoreError::Corrupt` as `delivery_json`'s is), `has_open_sandboxed_agent`, the two rules' `AND sandbox_json IS NULL`, the D6 line, every literal, the golden agents, the TypeScript interface and its test, the history line, `generate`, and the guide's sentence.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p contractgen --lib`, `nice -n 10 cargo test -p smithagents-server --lib service::tests::quiet_window` (B4's `forgetting_the_sessions_clears_open_agents_of_the_program_only_and_frees_the_window` sits in `mod quiet_window`, so `service::tests::forgetting` would match nothing and pass with 0 tests; unchanged and passing, with the count read above 0), `--test sign_ins_api`, `nice -n 10 cargo test -p smithagents-core --test wire_schema`, `nice -n 10 cargo test -p smithagents-server --test record_links --test engine --test plugin_api --test sign_ins --test store_scaling`, `nice -n 10 cargo test -p smithagents-app --test model --test view_models` (compile and pass), `nice -n 10 cargo run -q -p contractgen -- check`, `cargo fmt --all --check`, CLIPPY(`smithagents-core`, `smithagents-server`, `smithagents-app`, `smithagentsd`, `contractgen`). (`daemon_process.rs` and `plugin_e2e.rs` start daemons: compile them with `nice -n 10 cargo test -p smithagentsd --test daemon_process --no-run` and `nice -n 10 cargo test -p smithagents-server --test plugin_e2e --no-run`; the coordinator's gate runs them.)

- [ ] **Step 5: Commit** — `feat: an agent's sandbox, kept from its making, and migration 0019`.

### Task 4: The tools' states in the programs status, the machine, and the route table

**Files:**
- Modify: `crates/core/src/sandbox.rs` (`SandboxState`, `SandboxStatus`, the sentence functions, `held_back_sentence`)
- Modify: `crates/core/src/program.rs` (`ProgramsStatus` gains `sandboxes`; its test `EXAMPLE` and `the_designs_json_reads_and_writes_back_equal`; a status from before it reads `[]`)
- Modify: `crates/core/src/lib.rs` (the history line gains `; sandboxes in the programs status`)
- Create: `crates/server/src/sandbox/machine.rs`, `crates/server/src/sandbox/routes.rs`
- Modify: `crates/server/src/sandbox/mod.rs` (`pub mod machine; pub mod routes;`)
- Modify: `crates/server/src/programs.rs` (`current_status`' literal: `sandboxes: Vec::new()` until Task 7)
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`: `SandboxState`, `SandboxStatus`)
- Modify (generated): the three wire files

**Interfaces:**
- Consumes: `SandboxKind`, `SecretRoute`, `RouteKind`, `RouteHeader` (Task 2), `SignInRules::{rule, program_of}`, `AgentProgram`.
- Produces:
  ```rust
  // crates/core/src/sandbox.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)] #[serde(rename_all = "snake_case")]
  pub enum SandboxState { Ready, #[default] Unknown, NotInstalled, FileUnusable, TooOld, UnsupportedMachine, NotSignedIn, NeedsPolicy, Guarded }
  impl SandboxState { pub const ALL: [SandboxState; 9]; pub fn word(self) -> &'static str; }
  /// One tool's state. `Debug` prints `path` and `sentence` as `Some(..)`/`None`.
  #[derive(Clone, PartialEq, Serialize, Deserialize)]
  pub struct SandboxStatus {
      pub provider: SandboxKind,
      #[serde(default)] pub state: SandboxState,
      #[serde(default)] pub version: Option<String>,
      #[serde(default)] pub path: Option<String>,
      #[serde(default)] pub sentence: Option<String>,
      #[serde(default)] pub warnings: Vec<String>,
  }
  pub fn not_installed(kind: SandboxKind) -> &'static str;
  pub fn file_unusable(kind: SandboxKind, file: &str) -> String;     // --box-bin / --sbx-bin
  pub fn too_old(kind: SandboxKind, version: &str, minimum: &str) -> String;
  pub fn unsupported_machine(kind: SandboxKind, machine: &str) -> String;
  pub const NOT_SIGNED_IN: &str; pub const NEEDS_POLICY: &str; pub const GUARDED: &str;
  // ProgramsStatus gains after container_engine:
  #[serde(default)] pub sandboxes: Vec<SandboxStatus>,

  // crates/server/src/sandbox/machine.rs (reads files, runs nothing)
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Machine {
      Mac { apple_silicon: bool, version: Option<(u32, u32)> },
      Linux { name: Option<String>, id: Option<String>, version: Option<(u32, u32)>, kvm: bool },
      Other,
  }
  impl Machine {
      /// This runtime: the build's target, `/System/Library/CoreServices/SystemVersion.plist`'s
      /// `ProductVersion` on macOS, `/etc/os-release`'s `NAME`, `ID` and `VERSION_ID` on Linux,
      /// and whether `/dev/kvm` opens for reading and writing.
      pub fn here() -> Machine;
      /// The same from given inputs, for tests.
      pub fn read(os: &str, arch: &str, mac_plist: Option<&str>, os_release: Option<&str>, kvm: bool) -> Machine;
      /// MACHINE: "macOS 14.6 on Apple silicon", "an Intel Mac", "Debian 12", "Ubuntu 24.04 without KVM", "Linux".
      pub fn said(&self, kind: SandboxKind) -> String;
      /// Whether `kind` runs here: Strands Box on Apple silicon with macOS 15 or later, or any Linux; Docker
      /// Sandboxes on Apple silicon with macOS 14 or later, or Ubuntu 24.04 or later with KVM. A macOS version
      /// that could not be read is not refused (the tool's own check says).
      pub fn runs(&self, kind: SandboxKind) -> bool;
  }
  ```
  The Linux name said is `NAME`'s first word (`Debian GNU/Linux` → `Debian`) and `VERSION_ID`; " without KVM" is added only for Docker Sandboxes on Ubuntu 24.04 or later without KVM.

  The route table (one function and one sentence, consuming only Task 2's types):
  ```rust
  // crates/server/src/sandbox/routes.rs — names only, never a value
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct RouteTable {
      /// The program's own sign-in variables the environment holds: the tool's model route.
      pub sign_in: Vec<String>,
      pub inject: Vec<InjectRoute>,
      pub plain: Vec<String>,
      /// Not given; always shown (call 9). Sorted by name.
      pub held_back: Vec<String>,
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct InjectRoute { pub variable: String, pub hosts: Vec<String>, pub header: RouteHeader }
  /// How each of `names` (an agent's resolved environment, `AgentEnv::names`) reaches an agent of
  /// `program` sandboxed by `kind`.
  pub fn route_table<'a>(kind: SandboxKind, program: AgentProgram, names: impl IntoIterator<Item = &'a str>,
                         rules: &SignInRules, routes: &[SecretRoute]) -> RouteTable;

  // crates/core/src/sandbox.rs
  /// `Not given to this sandboxed agent: NAME, NAME. Give each a route in Settings to pass it.`; `None` for no name.
  pub fn held_back_sentence(names: &[String]) -> Option<String>;
  ```
  The table, for each name in order: one of `program`'s `rule.variables` → `sign_in`; a sign-in variable or folder of another program (`rules.program_of(name)` is another) → left out, not listed (it never reached this program); `program`'s own folder variable (`CLAUDE_CONFIG_DIR`) → left out, not listed (Decision 18); a name with an `inject` route → `inject` for Strands Box, `held_back` for Docker Sandboxes (call 26, until R-S10; Decision 15); a name with a `plain` route → `plain`; any other → `held_back`. A route whose variable is not in `names` is passed over.

- [ ] **Step 1: Write the failing tests.**

  In `crates/core/src/sandbox.rs`' tests:
  ```rust
  #[test]
  fn each_state_s_word_and_sentence() {
      assert_eq!(SandboxState::ALL.map(SandboxState::word),
          ["ready", "unknown", "not_installed", "file_unusable", "too_old", "unsupported_machine",
           "not_signed_in", "needs_policy", "guarded"]);
      assert_eq!(not_installed(SandboxKind::StrandsBox), "Strands Box is not installed. SmithAgents does not install it: in a terminal, run brew install --cask strands-agents/tap/box (on Linux, see its install page), then press Check.");
      assert_eq!(not_installed(SandboxKind::DockerSandboxes), "Docker Sandboxes is not installed. SmithAgents does not install it: in a terminal, run brew trust docker/tap, then brew install docker/tap/sbx (on Ubuntu, see its install page), then press Check.");
      assert_eq!(file_unusable(SandboxKind::StrandsBox, "/path/to/box"), "The Strands Box program --box-bin gives (/path/to/box) is not a file that can be run. Start the daemon with another --box-bin.");
      assert_eq!(file_unusable(SandboxKind::DockerSandboxes, "/path/to/sbx"), "The Docker Sandboxes program --sbx-bin gives (/path/to/sbx) is not a file that can be run. Start the daemon with another --sbx-bin.");
      assert_eq!(too_old(SandboxKind::StrandsBox, "0.3.1", "0.3.3"), "Strands Box 0.3.1 is older than SmithAgents needs (0.3.3 or later). Upgrade it in a terminal, then press Check.");
      assert_eq!(unsupported_machine(SandboxKind::StrandsBox, "an Intel Mac"), "Strands Box runs on Apple silicon Macs with macOS 15 or later, and on Linux. This runtime is an Intel Mac.");
      assert_eq!(unsupported_machine(SandboxKind::DockerSandboxes, "Debian 12"), "Docker Sandboxes runs on Apple silicon Macs with macOS 14 or later, and on Ubuntu 24.04 or later with KVM turned on and this user in the kvm group. This runtime is Debian 12.");
      assert_eq!(NOT_SIGNED_IN, "Docker Sandboxes needs you signed in to Docker. In a terminal, run sbx login, then press Check.");
      assert_eq!(NEEDS_POLICY, "Docker Sandboxes needs a network preset before it runs without a terminal. SmithAgents does not set it, because it applies to all your sandboxes: in a terminal, run sbx policy init balanced (or allow-all, or deny-all), then press Check.");
      assert_eq!(GUARDED, "Sandboxes do not run here: this daemon was started with SMITHAGENTS_NO_SANDBOX_LOOKUP=1 and no --box-bin or --sbx-bin (the repository sets that variable for everything cargo runs).");
  }

  #[test]
  fn a_status_s_debug_holds_no_path_or_sentence() {
      let status = SandboxStatus { provider: SandboxKind::StrandsBox, state: SandboxState::FileUnusable,
          version: None, path: Some("/path/to/box".into()), sentence: Some(file_unusable(SandboxKind::StrandsBox, "/path/to/box")), warnings: vec![] };
      let text = format!("{status:?}");
      assert!(!text.contains("/path/to"), "{text}");
  }
  ```
  In `crates/core/src/program.rs`: `EXAMPLE` gains the design's two-entry `sandboxes` array (paths `/path/to/box`, `/path/to/sbx`, the `needs_policy` one with its sentence), read and written back equal; `a_status_from_a_daemon_before_the_sandboxes_reads_none` reads a status without the member as `sandboxes == []`.

  In `crates/server/src/sandbox/machine.rs`' tests:
  ```rust
  const PLIST_14_6: &str = "<dict>\n\t<key>ProductName</key>\n\t<string>macOS</string>\n\t<key>ProductVersion</key>\n\t<string>14.6</string>\n</dict>";
  const PLIST_15_1: &str = /* the same with 15.1 */;
  const UBUNTU_24_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n";
  const UBUNTU_22_04: &str = "NAME=\"Ubuntu\"\nVERSION_ID=\"22.04\"\nID=ubuntu\n";
  const DEBIAN_12: &str = "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"12\"\nID=debian\n";

  #[test]
  fn the_machine_as_its_inputs_say() {
      use SandboxKind::{DockerSandboxes as Ds, StrandsBox as Sb};
      let mac = |arch, plist| Machine::read("macos", arch, plist, None, false);
      let linux = |release, kvm| Machine::read("linux", "x86_64", None, Some(release), kvm);
      let m = mac("aarch64", Some(PLIST_14_6));
      assert_eq!(m.said(Sb), "macOS 14.6 on Apple silicon");
      assert!(!m.runs(Sb) && m.runs(Ds));
      assert!(mac("aarch64", Some(PLIST_15_1)).runs(Sb));
      let intel = mac("x86_64", Some(PLIST_15_1));
      assert_eq!(intel.said(Sb), "an Intel Mac");
      assert!(!intel.runs(Sb) && !intel.runs(Ds));
      assert!(mac("aarch64", None).runs(Sb), "an unread version is not refused");
      assert!(linux(UBUNTU_24_04, true).runs(Ds) && linux(UBUNTU_24_04, true).runs(Sb));
      assert!(!linux(UBUNTU_24_04, false).runs(Ds));
      assert_eq!(linux(UBUNTU_24_04, false).said(Ds), "Ubuntu 24.04 without KVM");
      assert!(!linux(UBUNTU_22_04, true).runs(Ds));
      assert_eq!(linux(DEBIAN_12, true).said(Ds), "Debian 12");
      assert!(!linux(DEBIAN_12, true).runs(Ds) && linux(DEBIAN_12, false).runs(Sb));
      assert_eq!(linux("", false).said(Sb), "Linux");
      assert_eq!(Machine::read("windows", "x86_64", None, None, false), Machine::Other);
  }
  ```

  In `crates/server/src/sandbox/routes.rs`' tests:
  ```rust
  fn rules() -> SignInRules { /* Claude Code's CLAUDE_CODE_SIGN_IN and a Codex rule with OPENAI_API_KEY */ }
  fn routes() -> Vec<SecretRoute> {
      vec![
          SecretRoute { variable: "GH_TOKEN".into(), kind: RouteKind::Inject, hosts: vec!["api.github.com".into()], header: Some(RouteHeader::Token) },
          SecretRoute { variable: "LOG_LEVEL".into(), kind: RouteKind::Plain, hosts: vec![], header: None },
          SecretRoute { variable: "ABSENT".into(), kind: RouteKind::Plain, hosts: vec![], header: None },
      ]
  }
  const NAMES: [&str; 6] = ["ANTHROPIC_API_KEY", "CLAUDE_CONFIG_DIR", "GH_TOKEN", "LOG_LEVEL", "NPM_TOKEN", "OPENAI_API_KEY"];

  #[test]
  fn the_four_outcomes_for_strands_box() {
      let t = route_table(SandboxKind::StrandsBox, AgentProgram::ClaudeCode, NAMES, &rules(), &routes());
      assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
      assert_eq!(t.inject, [InjectRoute { variable: "GH_TOKEN".into(), hosts: vec!["api.github.com".into()], header: RouteHeader::Token }]);
      assert_eq!(t.plain, ["LOG_LEVEL"]);
      assert_eq!(t.held_back, ["NPM_TOKEN"]);   // OPENAI_API_KEY is Codex's, CLAUDE_CONFIG_DIR the folder: not listed
  }

  #[test]
  fn docker_sandboxes_holds_inject_routes_back_until_r_s10() {
      let t = route_table(SandboxKind::DockerSandboxes, AgentProgram::ClaudeCode, NAMES, &rules(), &routes());
      assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
      assert!(t.inject.is_empty());
      assert_eq!(t.plain, ["LOG_LEVEL"]);
      assert_eq!(t.held_back, ["GH_TOKEN", "NPM_TOKEN"]);
  }

  #[test]
  fn no_sign_in_variable_leaves_sign_in_empty() {
      let t = route_table(SandboxKind::StrandsBox, AgentProgram::ClaudeCode, ["CLAUDE_CONFIG_DIR"], &rules(), &[]);
      assert!(t.sign_in.is_empty());
      assert!(t.held_back.is_empty(), "the folder is never listed: no route could pass it");
  }
  ```
  And in `crates/core/src/sandbox.rs`' tests:
  ```rust
  #[test]
  fn the_held_back_sentence() {
      assert_eq!(held_back_sentence(&[]), None);
      assert_eq!(held_back_sentence(&["LOG_LEVEL".into(), "NPM_TOKEN".into()]).unwrap(),
          "Not given to this sandboxed agent: LOG_LEVEL, NPM_TOKEN. Give each a route in Settings to pass it.");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-core --lib sandbox`, `--lib program`, `nice -n 10 cargo test -p smithagents-server --lib sandbox::machine`, `--lib sandbox::routes`: FAIL.

- [ ] **Step 3: Implement** the types, the sentences (exact, from Global Constraints), `ProgramsStatus.sandboxes`, `Machine` (`here()` reads the two files and opens `/dev/kvm` with `OpenOptions::new().read(true).write(true)`; it runs no program; `std::env::consts::{OS, ARCH}`), the literal in `ProgramService::current_status`, `RouteTable`, `InjectRoute`, `route_table`, `held_back_sentence`, the history line, the `wire_types!` names, `generate`.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --test programs`, `nice -n 10 cargo test -p smithagents-core --test wire_schema`, `nice -n 10 cargo run -q -p contractgen -- check`, `cargo fmt --all --check`, CLIPPY(`smithagents-core`, `smithagents-server`, `contractgen`).

- [ ] **Step 5: Commit** — `feat: each sandbox tool's state, the machine, and each secret's route`.

### Task 5: The sandbox adapter seam

**Files:**
- Modify: `crates/server/src/sandbox/mod.rs` (the trait and its types; `SandboxAdapters`; `SandboxCode`, `SandboxRefusal`; `pub mod fake;` under `#[cfg(any(test, feature = "test-util"))]`)
- Create: `crates/server/src/sandbox/fake.rs` (`FakeSandbox`)
- Modify: `crates/server/src/harness/mod.rs` (`TurnPlace::Sandboxed(SandboxRun)`; its doc)
- Modify: `crates/server/src/harness/claude.rs` (`ClaudeCodeHarness::run_turn`'s `Sandboxed` branch; a private `sandboxed_command`)
- Modify: `crates/server/src/harness/run.rs` (`RunShape`, `turn_events_shaped`; `turn_events_with` calls it; `spawn_stderr_tail` takes the sorter; `give_up` takes the grace)
- Modify: `crates/server/src/child_env.rs` (`GroupKiller::stop_after`; `set_sandbox_env`)
- Modify: `crates/smithagentsd/tests/daemon_process.rs` (`every_cleared_environment_keeps_both_switches`: `child_env.rs`'s note becomes `"an agent's process, the container engine's or a sandbox tool's, no daemon"`)
- Create: `crates/server/tests/sandbox_seam.rs`

**Interfaces:**
- Consumes: `RouteTable` (Task 4), `AgentSandbox` (Task 3), `SandboxKind`, `SandboxState` (Tasks 2, 4), `AgentEnv`, `build_args`, `run::command`, `run::spawn`, `ClaudeLines`, `GroupKiller`, `STOP_GRACE`, `smithagents_test_support::{shell_script, fake_claude, claude_fixture}`.
- Produces:
  ```rust
  // crates/server/src/sandbox/mod.rs
  /// How long a stop waits between TERM and KILL for a sandbox tool by default (box's, R-B4).
  pub const SANDBOX_STOP_GRACE: Duration = Duration::from_secs(10);

  /// The daemon's code for one tool. `Send + Sync`; one per kind, shared by every agent.
  #[async_trait]
  pub trait SandboxAdapter: Send + Sync {
      /// The programs it can run (`wraps` is read as the manifest's words that these hold).
      fn wraps(&self) -> Vec<AgentProgram>;
      /// Reads the tool's state at `file`: version, sign-in, preset. The machine and the file were read before.
      async fn check(&self, file: &Path) -> ToolAnswer;
      /// When the agent is made, after its folder or worktree: its profile, or its sandbox. Its folder rule first.
      async fn prepare(&self, agent: &SandboxedAgent) -> Result<(), SandboxRefusal>;
      /// Before a turn: what must hold or be running first.
      async fn before_turn(&self, run: &SandboxRun) -> Result<(), SandboxRefusal>;
      /// The turn's process around the program's own arguments.
      fn turn_command(&self, run: &SandboxRun, program_args: Vec<String>) -> Spawn;
      /// A stderr line: the program's, the tool's to drop, or the tool's error.
      fn stderr_line(&self, line: &str) -> StderrLine;
      /// How long a stop waits between TERM and KILL.
      fn stop(&self) -> SandboxStop;
      /// After the turn, however it ended: the record, the work's way back, clearing up.
      async fn after_turn(&self, run: &SandboxRun, turn: &SandboxTurnEnd) -> AfterTurn;
      /// When the agent is closed; `discard`: its undelivered work may go.
      async fn remove(&self, agent: &SandboxedAgent, discard: bool) -> Result<(), SandboxRefusal>;
  }

  #[derive(Debug, Clone, PartialEq, Eq, Default)]
  pub struct ToolAnswer { pub state: SandboxState, pub version: Option<String>, pub warnings: Vec<String> }

  /// An agent being made or closed. `Debug`: `id` and `kind` only.
  #[derive(Clone)]
  pub struct SandboxedAgent {
      pub id: AgentId, pub kind: SandboxKind, pub sandbox: AgentSandbox, pub isolation: Isolation,
      pub program: AgentProgram,
      /// The agent's folder or host worktree (`Agent::worktree_path`).
      pub folder: PathBuf,
      /// The repository's folder (`Repo::path`).
      pub repository: PathBuf,
      pub branch: Option<String>,
      /// The tool's file, from its check.
      pub tool: PathBuf,
      /// The binding's `fixed_env`.
      pub fixed_env: Vec<(String, String)>,
  }

  /// A sandboxed turn. `Debug`: `agent` and `kind` only (no path, no name, no value).
  #[derive(Clone)]
  pub struct SandboxRun {
      pub agent: SandboxedAgent,
      pub adapter: Arc<dyn SandboxAdapter>,
      pub routes: RouteTable,
      /// The resolved environment; only `turn_command` reads a value, for the names `routes` lets through.
      pub env: AgentEnv,
      /// The program's file on this computer, set by the harness (Decision 17).
      pub program_file: Option<PathBuf>,
  }

  /// A process to start. `Debug`: the file's name, the argument count and the environment's names.
  pub struct Spawn { pub file: PathBuf, pub args: Vec<String>, pub env: Vec<(OsString, OsString)>, pub cwd: PathBuf }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum StderrLine { Program, Dropped, ToolError }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct SandboxStop { pub grace: Duration }
  /// How the turn ended, for `after_turn`. Named apart from `service::TurnEnd`, which `service/turn.rs` also uses.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct SandboxTurnEnd { pub done: bool }

  /// `Debug` hand-written: its record's (the tool's record is unmasked and may quote a value or a home path).
  #[derive(Clone, PartialEq)]
  pub struct AfterTurn { pub record: ToolRecord }
  /// `Debug` hand-written: `Read` with its entry count, or `Unreadable`; never an entry, a count's word or the note.
  #[derive(Clone, PartialEq)]
  pub enum ToolRecord {
      Read {
          /// In the tool's order.
          entries: Vec<RecordEntry>,
          /// Counts of the whole read, by group (`"result"`, `"action"`, `"hosts"`), each word's count.
          counts: BTreeMap<String, BTreeMap<String, u64>>,
          /// Docker Sandboxes' running totals after the turn.
          totals: Option<serde_json::Value>,
          /// A note the summary carries (Docker Sandboxes' reset).
          note: Option<String>,
      },
      Unreadable,
  }
  /// `Debug` hand-written: `denied` and its field count only.
  #[derive(Clone, PartialEq)]
  pub struct RecordEntry { pub denied: bool, pub fields: serde_json::Map<String, serde_json::Value> }

  /// The adapters this build has; empty in plan 1's daemon.
  #[derive(Clone, Default)]
  pub struct SandboxAdapters(/* BTreeMap<SandboxKind, Arc<dyn SandboxAdapter>> */);
  impl SandboxAdapters {
      pub fn with(self, kind: SandboxKind, adapter: Arc<dyn SandboxAdapter>) -> SandboxAdapters;
      pub fn get(&self, kind: SandboxKind) -> Option<Arc<dyn SandboxAdapter>>;
      pub fn words(&self) -> Vec<AdapterWords>;
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct AdapterWords { pub kind: SandboxKind, pub wraps: Vec<AgentProgram> }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SandboxCode { Unavailable, NotForContainer, ProgramUnsupported, ProgramUnusable, SignInNeedsVariable, FolderRefused, SetupFailed }
  impl SandboxCode {
      pub const ALL: [SandboxCode; 7];
      pub fn code(self) -> &'static str;        // "sandbox_unavailable", … "sandbox_setup_failed"
      pub fn status(self) -> StatusCode;        // NotForContainer 400, SetupFailed 502, the rest 409
  }
  /// A refusal and its sentence. `Debug` prints the code only.
  #[derive(Clone, PartialEq, Eq)]
  pub struct SandboxRefusal { pub code: SandboxCode, pub sentence: String }

  // crates/server/src/harness/mod.rs
  pub enum TurnPlace { #[default] Host, Container(ContainerRun), Sandboxed(SandboxRun) }

  // crates/server/src/harness/run.rs
  pub(crate) struct RunShape {
      pub(crate) explain: fn(i32) -> Option<&'static str>,
      pub(crate) stop_grace: Duration,
      /// Sorts each stderr line: `Dropped` is not kept in the tail. `None`: every line is kept.
      pub(crate) stderr: Option<Arc<dyn SandboxAdapter>>,
  }
  pub(crate) fn turn_events_shaped(child: Child, prompt: String, parser: impl RunParser, word: &'static str, shape: RunShape) -> BoxStream<'static, HarnessEvent>;

  // crates/server/src/child_env.rs
  impl GroupKiller { pub(crate) async fn stop_after(&self, grace: Duration); }   // `stop` = `stop_after(STOP_GRACE)`
  /// Clears `cmd`'s environment and gives it exactly `env`: a sandbox tool's process inherits nothing of the daemon's.
  pub(crate) fn set_sandbox_env(cmd: &mut Command, env: &[(OsString, OsString)]);

  // crates/server/src/sandbox/fake.rs (test-util)
  pub struct FakeSandbox { /* shared state behind Arc<Mutex<…>> */ }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum FakeCall { Check, Prepare(AgentId), BeforeTurn(AgentId), TurnCommand { agent: AgentId, args: Vec<String> }, AfterTurn { agent: AgentId, done: bool }, Remove { agent: AgentId, discard: bool } }
  impl FakeSandbox {
      /// Wraps Claude Code; answers `ready` (version "1.0.0"); prepares, starts and removes without refusing;
      /// a record of no entries; grace 1 s; drops stderr lines that begin "fake-sandbox: ", and keeps as the
      /// tool's error those that begin "fake-sandbox error: ".
      pub fn new() -> FakeSandbox;
      pub fn answering(&self, answer: ToolAnswer);
      pub fn refusing_prepare(&self, refusal: SandboxRefusal);
      pub fn refusing_before_turn(&self, refusal: SandboxRefusal);
      pub fn refusing_remove(&self, refusal: SandboxRefusal);
      pub fn recording(&self, record: ToolRecord);
      pub fn wrapping(&self, wraps: Vec<AgentProgram>);
      /// Extra variables its `turn_command` gives (a test's `FAKE_CLAUDE_*`).
      pub fn giving(&self, env: Vec<(String, String)>);
      /// The grace its `stop` gives.
      pub fn with_grace(&self, grace: Duration);
      pub fn calls(&self) -> Vec<FakeCall>;
  }
  ```
  `FakeSandbox::turn_command` returns `Spawn { file: run.agent.tool, args: program_args, env, cwd: run.agent.folder }` where `env` is `PATH` (`/usr/bin:/bin`), each name of `routes.sign_in` and `routes.plain` with its value from `run.env`, `run.agent.fixed_env`, then its `giving` pairs; never a held-back or inject name's value. The `Sandboxed` branch of `ClaudeCodeHarness::run_turn`: `program_file = Some(self.bin)` on its copy of the run, `adapter.turn_command(&run, build_args(&req))`, `run::command(&spawn.file, spawn.args, &spawn.cwd)`, `set_sandbox_env`, `run::spawn`, then `turn_events_shaped(…, RunShape { explain: |_| None, stop_grace: adapter.stop().grace, stderr: Some(adapter) })`. `Programs::run_turn` sends a `Sandboxed` turn down the host path (`runnable`, the model, `ClaudeCodeHarness::from_run`), which is Decision 17's program check.

- [ ] **Step 1: Write the failing tests.**

  In `crates/server/src/sandbox/mod.rs`' tests:
  ```rust
  #[test]
  fn the_codes_and_their_statuses() {
      assert_eq!(SandboxCode::ALL.map(SandboxCode::code), ["sandbox_unavailable", "sandbox_not_for_container",
          "sandbox_program_unsupported", "sandbox_program_unusable", "sandbox_sign_in_needs_variable",
          "sandbox_folder_refused", "sandbox_setup_failed"]);
      for code in SandboxCode::ALL {
          let want = match code { SandboxCode::NotForContainer => 400, SandboxCode::SetupFailed => 502, _ => 409 };
          assert_eq!(code.status().as_u16(), want, "{code:?}");
      }
      let refusal = SandboxRefusal { code: SandboxCode::FolderRefused, sentence: "/path/to/home is refused".into() };
      assert!(!format!("{refusal:?}").contains("/path/to"));
  }

  #[test]
  fn a_run_s_debug_holds_no_path_name_or_value() {
      // A SandboxRun over FakeSandbox whose folder is /path/to/alpha, tool /path/to/box, env GH_TOKEN=5ecret-77,
      // routes.plain ["GH_TOKEN"]: its Debug, and TurnPlace::Sandboxed's, hold the agent id and "StrandsBox" and
      // none of "/path/to", "GH_TOKEN", "5ecret-77". Spawn's Debug holds no value and no path but the file's name.
  }

  #[test]
  fn a_record_s_debug_holds_no_text() {
      // A ToolRecord::Read of two entries whose fields quote "5ecret-77" and "/path/to/home/.ssh", one denied, with
      // counts {"hosts": {"api.github.com": 2}} and note "reset": the Debug of the record, of AfterTurn holding it
      // and of each RecordEntry holds the entry count (2), `denied` and the field count, and none of "5ecret-77",
      // "/path/to", "api.github.com", "reset". ToolRecord::Unreadable's Debug is "Unreadable".
  }

  #[test]
  fn the_adapters_give_their_words() {
      let fake = Arc::new(fake::FakeSandbox::new());
      let adapters = SandboxAdapters::default().with(SandboxKind::StrandsBox, fake);
      assert_eq!(adapters.words(), [AdapterWords { kind: SandboxKind::StrandsBox, wraps: vec![AgentProgram::ClaudeCode] }]);
      assert!(adapters.get(SandboxKind::DockerSandboxes).is_none());
      assert!(SandboxAdapters::default().words().is_empty());
  }
  ```
  In `crates/server/src/child_env.rs`' tests: `a_sandbox_tool_gets_exactly_its_given_environment` — a `Command` given `set_sandbox_env(&[("PATH", "/usr/bin"), ("ONLY", "1")])` reads back (`Command::get_envs` and `get_env_clear`… through tokio's `as_std()`) exactly those two and a cleared environment.

  In `crates/server/tests/sandbox_seam.rs` (`#![cfg(unix)]`), each test over `ClaudeCodeHarness::new(fake_claude())` (the program's file, which the run carries as `program_file`) and a `TurnRequest` with `place: TurnPlace::Sandboxed(run)` whose tool is a stand-in written by `shell_script` in the test's temporary folder:
  ```sh
  # the stand-in's body (after the guard line shell_script writes)
  printf '%s\n' "$@" > "$SEAM_ARGS"
  { [ -n "${HOME+x}" ] && echo HOME; [ -n "${ONLY_THIS+x}" ] && echo ONLY_THIS; [ -n "${NPM_TOKEN+x}" ] && echo NPM_TOKEN; } > "$SEAM_ENV"
  echo "fake-sandbox: running a box" >&2
  echo "fake-sandbox error: the tool broke" >&2
  exec "$SEAM_CLAUDE" "$@"
  ```
  with `FakeSandbox::giving` `SEAM_ARGS`, `SEAM_ENV`, `SEAM_CLAUDE` (= `fake_claude()`), `FAKE_CLAUDE_FIXTURE` (= `claude_fixture()`), and `ONLY_THIS=1`; `routes.plain = ["ONLY_THIS"]`, `routes.held_back = ["NPM_TOKEN"]`, `env` holding `ONLY_THIS` and `NPM_TOKEN`:
  ```rust
  #[tokio::test]
  async fn a_sandboxed_turn_runs_what_the_adapter_builds_with_only_its_environment() {
      // The stream's events are the fixture's (a SessionStarted, text, TurnCompleted).
      // SEAM_ARGS equals the args of fake.calls()' TurnCommand, line for line, and holds "-p", "--output-format" and
      // "stream-json" (`build_args` is private to harness/claude.rs, so the test never calls it).
      // SEAM_ENV holds "ONLY_THIS" only: no HOME (the daemon's, which this test process has), no NPM_TOKEN.
  }

  #[tokio::test]
  async fn the_tool_s_stderr_is_sorted() {
      // FAKE_CLAUDE_EXIT=3 through `giving`: the Failed event's message holds "fake-sandbox error: the tool broke"
      // and not "fake-sandbox: running a box".
  }

  #[tokio::test]
  async fn a_dropped_sandboxed_turn_waits_the_adapter_s_grace_before_kill() {
      // On the paused tokio clock (`GroupKiller` waits on it), as crates/server/tests/claude_harness.rs'
      // `a_turn_given_up_on_kills_claude_if_it_does_not_stop` does, with its helpers' pattern (`pid_from`,
      // `pid_alive`, `let_others_run`): fake.with_grace(30 s) against STOP_GRACE's 2 s; `giving` FAKE_CLAUDE_FIXTURE
      // (the file's other tests' fixture, for the first event), FAKE_CLAUDE_SLEEP = "600" (copied as that file's
      // OUTLASTS_PATIENCE: without it fake-claude prints the fixture and exits, the group is disarmed and no TERM is
      // ever sent), FAKE_CLAUDE_PID_FILE (the spawned child's pid: the stand-in `exec`s), FAKE_CLAUDE_TERM_FILE and
      // FAKE_CLAUDE_IGNORE_TERM; drop the stream after its first event; wait for the TERM
      // file; tokio::time::pause(); advance 10 s: the process is alive (the adapter's grace, not STOP_GRACE);
      // advance past 30 s: it is killed (polled with `let_others_run`, as that test polls). No wall-clock sleep.
      // That pattern has a known, unexplained flake (small-fixes list item 23): a failure here is first compared with it.
  }
  ```
  The existing tests of `harness/run.rs` and `harness/claude.rs` stay as they are and pass (the host and container paths keep `STOP_GRACE` and keep every stderr line).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox`, `--lib child_env`, `nice -n 10 cargo test -p smithagents-server --test sandbox_seam`: FAIL.

- [ ] **Step 3: Implement** the trait and types (hand-written `Debug` for `SandboxedAgent`, `SandboxRun`, `Spawn`, `SandboxRefusal`, `SandboxAdapters`, `AfterTurn`, `ToolRecord`, `RecordEntry`), `FakeSandbox`, `TurnPlace::Sandboxed`, `RunShape` and `turn_events_shaped`, the `ClaudeCodeHarness` branch, `stop_after`, `set_sandbox_env`, the `daemon_process.rs` note. A `match` on `TurnPlace` elsewhere (`service/turn.rs`' `matches!`) is unchanged: `Sandboxed` is not `Container`.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib harness`, `nice -n 10 cargo test -p smithagentsd --test daemon_process --no-run`, `cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagentsd`).

- [ ] **Step 5: Commit** — `feat(server): the sandbox adapter seam, a sandboxed turn place, and a test adapter`.

### Task 6: Isolation providers, honoured or refused

**Files:**
- Create: `crates/server/src/plugins/isolation.rs`
- Modify: `crates/server/src/plugins/mod.rs` (`mod isolation;` and its re-exports)
- Modify: `crates/server/src/plugins/manager.rs` (`ManagerConfig.isolation_adapters`; `PluginManager::start`'s filter refuses an installed isolation provider; `isolation::honour` beside `agents::honour`; `Inner` keeps the providers; `PluginManager::isolation_providers`)
- Modify: `crates/server/src/plugins/manager/status.rs` (`provides` gains `"isolation"`)
- Modify: `crates/server/src/plugins/discovery.rs` (shared with fix-list 28, `fix/contract-3`, which edits `load_backend`'s doc only: a different hunk, mechanical) (an installed plugin that declares `[provides.isolation]` is refused with `INSTALLED_ISOLATION_PROVIDER`)
- Create: `crates/server/tests/isolation_providers.rs`
- Create: `crates/server/tests/common/sandbox.rs`; Modify: `crates/server/tests/common/mod.rs` (`pub mod sandbox;` beside `pub mod logs;`; the module's `#![allow(dead_code)]` covers a test binary that uses only part of it)

**The test manifest, shared.** Task 1's `STRANDS_BOX` lives in `crates/plugin-protocol/tests/isolation.rs`, an integration test of another crate, which nothing here can import. So the server's integration tests (`isolation_providers.rs`, and Task 7's `sandboxes.rs`, Tasks 9 and 11's `sandboxed_agents.rs`) read it from `crates/server/tests/common/sandbox.rs`, which this task creates with:
```rust
/// The whole test manifest of a Strands Box provider: `id = "strands-box"`, `contract = 1`, `host = "in-process"`,
/// one `[[commands]]` `box` (`min_version = "0.3.3"`, `install_url`), then Task 1's `[provides.isolation]` text,
/// word for word (a copy of `crates/plugin-protocol/tests/isolation.rs`' `manifest(STRANDS_BOX)`).
pub const STRANDS_BOX_MANIFEST: &str = r#"…"#;
/// Strands Box's adapter words, `{ StrandsBox, [ClaudeCode] }`.
pub fn box_words() -> AdapterWords;
```
The library's test module of `plugins/isolation.rs` cannot reach `tests/common` either: it keeps a private copy of Task 1's `[provides.isolation]` text, `const STRANDS_BOX: &str`, with a comment naming it a copy of Task 1's `STRANDS_BOX` in `crates/plugin-protocol/tests/isolation.rs`.

Every manager this task's tests start has the finder `CommandFinder::new(vec![<the test's own empty folder>])`, never `CommandFinder::default()` nor `ManagerConfig::default()`'s (the sandbox guard lands in Task 7; until then `default_finder` would look `box` up on this computer, and reading a plugin's status can run its found command's version check).

**Interfaces:**
- Consumes: `IsolationRole`, `IsolationCommand` (Task 1), `AdapterWords` (Task 5), `SandboxKind::from_adapter`, `AgentProgram::from_adapter`, `Isolation`, `LoadedPlugin`, `Origin`, `NO_MISE_INSTALL_ON_RUN`.
- Produces:
  ```rust
  // crates/server/src/plugins/isolation.rs
  pub(crate) const INSTALLED_ISOLATION_PROVIDER: &str = "plugin.toml is not valid here: an installed plugin cannot provide sandboxes until approving a third party's commands is built";
  #[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum WorktreeWork { InPlace, OwnCopy }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum RecordKind { Commands, CommandFiles, NetworkRequests, NetworkHosts, McpCalls }
  /// An isolation provider the daemon honours.
  #[derive(Debug, Clone)]
  pub struct IsolationProvider {
      pub plugin_id: String,
      pub kind: SandboxKind,
      /// `folder` and `worktree` only: the words it knows.
      pub guards: Vec<Isolation>,
      /// The manifest's words that the adapter's `wraps` holds too.
      pub wraps: Vec<AgentProgram>,
      pub worktree_work: Option<WorktreeWork>,
      pub records: Vec<RecordKind>,
      /// `secrets = "injected"`.
      pub injects_secrets: bool,
      command: CommandDecl,
      fixed_env: BTreeMap<String, String>,
  }
  impl IsolationProvider {
      pub fn command(&self) -> &CommandDecl;
      pub fn fixed_env(&self) -> Vec<(String, String)>;
  }
  /// Walks `plugins` in load order, whatever each one's enabled state; `adapters` are the daemon's.
  /// Returns the honoured providers and, per plugin, its `not_honoured` sentences.
  pub(crate) fn honour(plugins: &[LoadedPlugin], adapters: &[AdapterWords]) -> (Vec<IsolationProvider>, Vec<Vec<String>>);

  // ManagerConfig gains (default empty):
  /// The sandbox adapters this build has, by kind with what each wraps.
  pub isolation_adapters: Vec<AdapterWords>,
  // PluginManager:
  /// The isolation providers the daemon honours, in load order, whatever each one's enabled state.
  pub fn isolation_providers(&self) -> Vec<IsolationProvider>;
  ```
  The `not_honoured` sentences (the adapter and the words quoted as the file has them; the manager cleans every note):
  - `[provides.isolation.command] names the adapter {adapter:?}, which this daemon does not have, so it is unsupported here and provides no sandbox`
  - `[provides.isolation.command] names the adapter {adapter:?}, which another plugin provides, so this one provides no sandbox` (the first in load order keeps it: the embedded one)
  - `[provides.isolation.command] fixed_env names {name}, which the daemon sets itself or an agent program signs in with, so this one provides no sandbox` (a `SMITHAGENTS_` name, `NO_MISE_INSTALL_ON_RUN`'s, or any agent provider's sign-in name, as the agent binding's rule)
  - one per word dropped: `[provides.isolation] {key} names {word:?}, which this daemon does not know, so it is left out` (`key` is `guards`, `wraps`, `records`, `worktree_work` or `secrets`; `container` in `guards` is such a word; a `wraps` program the adapter does not run is left out with `[provides.isolation] wraps names {word:?}, which this daemon's {adapter} adapter does not run, so it is left out`)
  - `[provides.isolation] has no guards or wraps this daemon can use, so this one provides no sandbox`

- [ ] **Step 1: Write the failing tests.**

  In `isolation.rs`' tests, over a helper `plugin(id, isolation_toml) -> LoadedPlugin` (built-in, `Refusing`-free: a `LoadedPlugin` whose backend is never called, as `agents.rs`' tests build one), the module's private copy `STRANDS_BOX` (above) and a helper `box_words() -> AdapterWords` = `{ StrandsBox, [ClaudeCode] }`:
  ```rust
  #[test]
  fn a_provider_is_honoured_with_the_words_it_knows() {
      let (honoured, notes) = honour(&[plugin("strands-box", STRANDS_BOX)], &[box_words()]);
      let p = &honoured[0];
      assert_eq!((p.kind, p.guards.clone(), p.wraps.clone()), (SandboxKind::StrandsBox, vec![Isolation::Folder, Isolation::Worktree], vec![AgentProgram::ClaudeCode]));
      assert_eq!(p.worktree_work, Some(WorktreeWork::InPlace));
      assert_eq!(p.records, [RecordKind::Commands, RecordKind::CommandFiles, RecordKind::NetworkRequests, RecordKind::McpCalls]);
      assert!(p.injects_secrets);
      assert_eq!(p.fixed_env(), [("BOX_TELEMETRY".into(), "0".into()), ("DO_NOT_TRACK".into(), "1".into())]);
      assert_eq!(notes, [Vec::<String>::new()]);
  }

  #[test]
  fn each_not_honoured_sentence() {
      // adapter "kiro_box": not a kind → the first sentence; adapter "docker_sandboxes" with only BOX's words
      //   registered → the first sentence too (no adapter registered);
      // two plugins both "strands_box" → the second gets "another plugin provides";
      // fixed_env ANTHROPIC_API_KEY in the TOML (with Claude Code's embedded manifest first in the list) → the fixed_env
      //   sentence; fixed_env SMITHAGENTS_HOME, which Task 1's parse refuses (`is_usable_variable`), set instead through
      //   `provides_isolation_mut_for_test` on a parsed manifest, as `agents.rs`' `fixing()` does → the fixed_env sentence;
      // guards ["folder", "container", "worktree"] → honoured with [Folder, Worktree] and the "left out" sentence naming "container";
      // wraps ["claude_code", "agy"] with BOX wrapping ClaudeCode only → honoured with [ClaudeCode] and the adapter's "does not run" sentence;
      // wraps ["kiro"] only → the "left out" sentence, then "has no guards or wraps this daemon can use".
      // Each asserted equal to the exact strings of Interfaces.
  }
  ```
  In `crates/server/tests/isolation_providers.rs` (a manager started as `agent_providers.rs` starts one, over `common::sandbox::STRANDS_BOX_MANIFEST` written as a built-in plugin, with `ManagerConfig { isolation_adapters: vec![common::sandbox::box_words()], commands: CommandFinder::new(vec![<the test's empty folder>]), ..ManagerConfig::default() }`; the `commands` member is always given in this task):
  ```rust
  #[tokio::test]
  async fn a_built_in_isolation_provider_says_isolation_and_is_listed() {
      // isolation_providers() holds the one; its status's `provides` is ["isolation"]; its state is `needs_setup`
      // (the finder's folder holds no `box`, so nothing is found and nothing runs).
  }
  #[tokio::test]
  async fn an_installed_isolation_provider_is_refused() {
      // Origin::Installed with [provides.isolation]: not in isolation_providers(), not listed (as the manager's
      // agent-provider filter drops one); and discovery's check of its plugin.toml answers INSTALLED_ISOLATION_PROVIDER.
  }
  #[tokio::test]
  async fn a_manager_with_no_adapter_honours_no_isolation_provider() {
      // `isolation_adapters` empty (the default) and the finder over the test's empty folder: the plugin loads,
      // isolation_providers() is empty, its notes hold the "this daemon does not have" sentence.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib plugins::isolation`, `nice -n 10 cargo test -p smithagents-server --test isolation_providers`: FAIL.

- [ ] **Step 3: Implement** `isolation.rs`, the manager's member, filter and accessor, the category word, discovery's refusal.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --test agent_providers`, `--test plugin_api`, `--lib plugins`, `cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit** — `feat(server): isolation providers, a plugin category the daemon honours or refuses`.

### Task 7: The guard, the lookup and the sandbox service

**Files:**
- Create: `crates/server/src/sandbox/lookup.rs`, `crates/server/src/sandbox/service.rs`
- Modify: `crates/server/src/sandbox/mod.rs` (`pub mod lookup; pub mod service;`, re-export `SandboxService`, `NO_SANDBOX_LOOKUP`)
- Modify: `crates/server/src/plugins/isolation.rs` (`SANDBOX_COMMANDS`, `guard_sandbox_lookup`), `crates/server/src/plugins/agents.rs` (`default_finder` applies it), `crates/server/src/plugins/mod.rs` (re-export)
- Modify: `crates/server/src/programs.rs` (`ProgramService::with_sandboxes`, `sandboxes()`; `current_status` and `check` fill `sandboxes`)
- Modify: `crates/smithagentsd/src/main.rs` (`run()`: the guard's notice; `program_finder` gains a third parameter, `fn program_finder(opts: &Options, no_lookup: Option<&OsStr>, no_sandbox_lookup: Option<&OsStr>) -> CommandFinder`, the sandbox guard's value, and ends `guard_sandbox_lookup(guard_command_plugin_lookup(guard_program_lookup(finder, no_lookup), no_lookup), no_sandbox_lookup)`; `run()` passes `std::env::var_os(NO_SANDBOX_LOOKUP)`, read once beside the engine guard's, and every existing call in the file's tests passes `None`; `SandboxService` built over `SandboxAdapters::default()`, `ManagerConfig::isolation_adapters`, `with_sandboxes`; `SANDBOX_GUARD_NOTICE`, `sandbox_guard_notice` and their test beside the engine's)
- Modify: `.cargo/config.toml` (`SMITHAGENTS_NO_SANDBOX_LOOKUP = "1"`, and its comment beside the engine guard's)
- Modify (each sets the guard beside `SMITHAGENTS_NO_ENGINE_LOOKUP`, one line each): `crates/smithagentsd/tests/daemon_process.rs` (`spawn_in_env` and the two other cleared environments; the comment above `every_cleared_environment_keeps_both_switches` names four switches; a new `every_test_has_sandbox_lookup_taken_away` beside `every_test_has_installing_mise_taken_away`), `tools/test-support/src/remote.rs` (`wrapper_text`'s exports, its doc, and its test's assertion), `crates/server/tests/plugin_e2e.rs` (its daemon's `env`; shared with fix-list 28, `fix/contract-3`: a different hunk, mechanical), `crates/server/tests/common/copied_daemon.rs` (its `env` list), `crates/server/src/child_env.rs` (the snapshot of `the_engine_gets_the_allowed_names_only` gains `("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1")`, which the engine is not given)
- Test: `crates/server/tests/sandboxes.rs` (created)
- Modify: `crates/server/tests/common/sandbox.rs` (Task 6's) gains the canary helper, for the integration tests (`sandboxes.rs` here, `sandboxed_agents.rs` in Tasks 9 and 11), which cannot call a helper of the library's test modules:
  ```rust
  /// A canary `name` in `dir`: a script written by `smithagents_test_support::shell_script` whose body writes a
  /// file `ran` beside it. A test ends asserting `ran` is absent.
  pub fn canary(dir: &Path, name: &str) -> PathBuf;
  ```
  `sandbox/lookup.rs`' and `plugins/isolation.rs`' test modules keep private copies of it (three lines each), each with a comment naming it a copy of `tests/common/sandbox.rs`' `canary`.

**Interfaces:**
- Consumes: `IsolationProvider`, `PluginManager::{isolation_providers, view}` (`PluginsView::disabled`), `SandboxAdapters`, `SandboxAdapter::check`, `ToolAnswer`, `Machine` (Task 4), the sentence functions (Task 4), `Store::{agent_defaults, has_open_sandboxed_agent}`, `CommandFinder::{new, quiet, with_override, overridden, never_looked_up, find}`, `CommandOverride`, `USABLE_FOR`, `REFUSES_FOR`.
- Produces:
  ```rust
  // crates/server/src/sandbox/lookup.rs
  /// Exactly `1` guards (unset, empty, `0` and anything else do not). Under it only a flag counts.
  pub const NO_SANDBOX_LOOKUP: &str = "SMITHAGENTS_NO_SANDBOX_LOOKUP";
  /// The daemon's `PATH`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`; no mise shims folder.
  pub fn sandbox_dirs(path: Option<&OsStr>, home: Option<&Path>) -> Vec<PathBuf>;
  /// Which file is a tool's: runs nothing. `Debug` prints no path.
  #[derive(Clone)]
  pub struct SandboxLookup { /* finder: CommandFinder (quiet), command: String, guarded: bool */ }
  impl SandboxLookup {
      pub fn new(command: &str, dirs: Vec<PathBuf>, flag: Option<CommandOverride>, guarded: bool) -> SandboxLookup;
      pub fn file(&self) -> SandboxFile;   // EngineLookup::file's rules, for `command`
  }
  /// `Debug` prints no path.
  #[derive(Clone, PartialEq, Eq)]
  pub enum SandboxFile { Found { path: PathBuf, flagged: bool }, FlagUnusable(PathBuf), NotFound, Guarded }

  // crates/server/src/plugins/isolation.rs
  /// The commands the isolation providers' bindings name: Strands Box's and Docker Sandboxes'.
  pub const SANDBOX_COMMANDS: [&str; 2] = ["box", "sbx"];
  /// `finder` with each of SANDBOX_COMMANDS that no override names never looked up, when `value`
  /// (NO_SANDBOX_LOOKUP's) is exactly `1`; else `finder` as it is.
  pub fn guard_sandbox_lookup(finder: CommandFinder, value: Option<&OsStr>) -> CommandFinder;

  // crates/server/src/sandbox/service.rs
  pub struct SandboxConfig {
      pub adapters: SandboxAdapters,
      pub dirs: Vec<PathBuf>,
      /// A flag's file or name per kind (`--box-bin`, `--sbx-bin`: plans 2 and 3); none in plan 1.
      pub flags: BTreeMap<SandboxKind, CommandOverride>,
      pub guarded: bool,
      pub machine: Machine,
      /// The home folder a record's paths are written `~` under (Task 11's `keep`): the daemon's `HOME` at its
      /// start; a test gives `/path/to/home`, never the real one.
      pub home: Option<PathBuf>,
  }
  /// Each tool's held answer, and the adapters. Cheap to clone. `Debug` prints no path.
  #[derive(Clone)]
  pub struct SandboxService { /* Arc<Inner>: config, plugins, store, held: Mutex<BTreeMap<SandboxKind, Held>> */ }
  /// A tool that answered ready, as `ready` gives it.
  #[derive(Clone)]
  pub struct ReadySandbox { pub provider: IsolationProvider, pub adapter: Arc<dyn SandboxAdapter>, pub file: PathBuf }
  impl SandboxService {
      pub fn new(config: SandboxConfig, plugins: PluginManager, store: Store) -> SandboxService;
      /// One entry per honoured provider, in kind order: the held answer, else `unknown`. Runs nothing.
      pub fn status(&self) -> Vec<SandboxStatus>;
      /// Checks each wanted and enabled provider (Decision 16); the others as `status` gives them.
      pub async fn check(&self) -> Vec<SandboxStatus>;
      /// The provider of `kind`, honoured, with its adapter: else the refusal (`not available`, Decision 11 a).
      pub fn provided(&self, kind: SandboxKind) -> Result<(IsolationProvider, Arc<dyn SandboxAdapter>), SandboxRefusal>;
      /// `kind` ready, from an answer younger than USABLE_FOR, else from a check now; a not-ready answer younger
      /// than REFUSES_FOR refuses without a check. Turned off: `LABEL is turned off in Plugins.` Not ready:
      /// `sandbox_unavailable` with the state's sentence. Runs whether wanted or not.
      pub async fn ready(&self, kind: SandboxKind) -> Result<ReadySandbox, SandboxRefusal>;
      pub fn adapters(&self) -> &SandboxAdapters;
      /// `SandboxConfig::home`.
      pub fn home(&self) -> Option<&Path>;
  }
  pub fn not_provided(kind: SandboxKind) -> String;   // "LABEL is not available on this runtime."
  pub fn turned_off(kind: SandboxKind) -> String;     // "LABEL is turned off in Plugins."
  pub fn does_not_guard(kind: SandboxKind, isolation: Isolation) -> String;   // "LABEL does not guard a WORD agent here. Choose no sandbox."

  // crates/server/src/programs.rs
  impl ProgramService {
      pub fn with_sandboxes(self, sandboxes: SandboxService) -> ProgramService;
      pub fn sandboxes(&self) -> Option<&SandboxService>;
  }
  ```
  One tool's check, in order, running nothing until its last step: the provider turned off → `unknown`, no check; the lookup's `FlagUnusable(file)` → `file_unusable` (the file's sentence, `path` none); `Guarded` → `guarded` (`GUARDED`); `NotFound` → `not_installed`; the machine does not run the kind → `unsupported_machine` with `Machine::said`; else `adapter.check(&file)`: `too_old` is given its sentence from the answer's version and the provider's `command().min_version`; `not_signed_in` and `needs_policy` theirs; `ready` none; `path` is the file found. An adapter answering a state that the lookup and the machine decide (`not_installed`, `file_unusable`, `unsupported_machine`, `guarded`) or `unknown` is held as `unknown`, with a `debug` line (no adapter of plans 2 and 3 answers one). The answer is held with its time, taken on **`tokio::time::Instant`**, as the plugin manager's command checks hold theirs (`USABLE_FOR` and `REFUSES_FOR` age on it); not on `std::time::Instant`, which B4's `ContainerEngine` uses and which `tokio::time::advance`, as this task's and Task 11's tests use it, does not move. A check logs one line, `sandbox tool checked`, with the fields `provider` and `state` (words) only, at `info` when the state differs from the last and `debug` otherwise. `SANDBOX_GUARD_NOTICE` is Decision 11's line, logged once at `info` at the daemon's start when the variable is exactly `1`.

- [ ] **Step 1: Write the failing tests.**

  In `crates/server/src/sandbox/lookup.rs`' tests (each test writes, in its own temporary folder, a canary `box` by `shell_script` whose body writes `ran` beside it; the lookup never runs anything, and each test ends asserting `ran` is absent):
  ```rust
  #[test]
  fn under_the_guard_the_lookup_finds_nothing_and_runs_nothing() {
      let dir = tempfile::tempdir().unwrap();
      let canary = canary(dir.path(), "box");
      assert_eq!(SandboxLookup::new("box", vec![dir.path().into()], None, true).file(), SandboxFile::Guarded);
      assert!(!dir.path().join("ran").exists());
      let _ = canary;
  }
  #[test]
  fn unguarded_the_lookup_finds_the_file_and_runs_nothing() {
      // guarded false: Found { path: <dir>/box, flagged: false }; `ran` absent.
  }
  #[test]
  fn a_flag_s_file_counts_under_the_guard() {
      // flag OverrideTo::Path(<dir>/box), guarded true: Found { flagged: true }; a flag to a folder or a
      // non-executable file: FlagUnusable; a flag naming a command under the guard: Guarded. `ran` absent.
  }
  #[test]
  fn the_folders_are_path_homebrew_local_and_the_home_s_local_bin() {
      assert_eq!(sandbox_dirs(Some(OsStr::new("/a:/b")), Some(Path::new("/path/to/home"))),
          [PathBuf::from("/a"), "/b".into(), "/opt/homebrew/bin".into(), "/usr/local/bin".into(), "/path/to/home/.local/bin".into()]);
  }
  ```
  In `crates/server/src/plugins/isolation.rs`' tests: `under_the_guard_the_manager_s_finder_never_looks_box_or_sbx_up` — a `CommandFinder::new(vec![dir])` over a folder holding canary `box` and `sbx`, guarded with `Some("1")`: `find("box")` and `find("sbx")` are `None`; with `None`, `Some("0")` and `Some("")` they are found; with an override for `box` under the guard, `box` is found. `ran` absent throughout.

  In `crates/smithagentsd/src/main.rs`' tests, beside the engine's: `SANDBOX_GUARD_NOTICE` equals Global Constraints' text exactly; `sandbox_guard_notice(Some("1")) == Some(SANDBOX_GUARD_NOTICE)`, `None` for `None`, `"0"`, `""`, `"true"`; the notice starts with `NO_SANDBOX_LOOKUP` and holds no `/`. And `the_sandbox_guard_is_on_only_when_its_variable_is_1`, written in `the_guard_is_on_only_when_its_variable_is_1_and_never_for_a_flag_s_command`'s way (through `CommandFinder::looks_up`, so nothing is found or run and no folder or canary is needed): `program_finder(&opts(&[]), None, Some(OsStr::new("1")))` has `!looks_up("box")` and `!looks_up("sbx")`, and still `looks_up("claude")` and `looks_up("gh")`; for `None`, `Some("0")` and `Some("")` as the third argument, both are looked up; and the program guard alone (`program_finder(&opts(&[]), Some(OsStr::new("1")), None)`) still looks `box` and `sbx` up, as the two guards are separate.

  In `crates/smithagentsd/tests/daemon_process.rs`:
  ```rust
  #[test]
  fn every_test_has_sandbox_lookup_taken_away() {
      assert_eq!(std::env::var_os("SMITHAGENTS_NO_SANDBOX_LOOKUP").as_deref(), Some(OsStr::new("1")),
          "`.cargo/config.toml`'s [env] sets SMITHAGENTS_NO_SANDBOX_LOOKUP to 1 for every test, so no daemon a test starts looks a sandbox tool up");
  }
  ```

  In `crates/server/tests/sandboxes.rs` (a store in memory, a manager over one test manifest, `common::sandbox::STRANDS_BOX_MANIFEST`, whose finder is `CommandFinder::new(vec![<an empty folder of the test's own>])` (never the folder holding the canary `box`, which a plugin status read could run), `FakeSandbox` registered for `StrandsBox`, `SandboxConfig { adapters: <that registry>, dirs: vec![<the test's bin folder>], flags: <StrandsBox → OverrideTo::Path(<bin>/box), a stand-in `box` written by `common::sandbox::canary(<bin>, "box")`, whose run would write `ran`>, guarded: true, machine: Machine::read("linux", "x86_64", None, Some(UBUNTU_24_04), true), home: Some("/path/to/home".into()) }`; each test ends asserting `ran` is absent):
  ```rust
  #[tokio::test]
  async fn nothing_wanted_checks_nothing() {
      // No default, no agent: status() is [{provider: strands_box, state: unknown, …}]; check() too; fake.calls() is
      // empty; `ran` absent.
  }
  #[tokio::test]
  async fn a_wanted_tool_is_checked_on_check_and_held() {
      // Store a default of strands_box: check() → state ready, version "1.0.0", path the flag's file; fake.calls()
      // == [Check]; status() then gives the same without a call.
  }
  #[tokio::test]
  async fn ready_uses_a_young_answer_and_refuses_on_a_very_young_one() {
      // fake answering ToolAnswer { state: TooOld, version: Some("0.3.1") }, the manifest's min_version 0.3.3: ready() →
      // Err sandbox_unavailable with the too_old sentence "Strands Box 0.3.1 is older than SmithAgents needs (0.3.3
      // or later). Upgrade it in a terminal, then press Check."; a second ready() at once refuses without a new
      // Check call (REFUSES_FOR); fake answering ready: a ready() after REFUSES_FOR (tokio::time::pause and
      // advance 10 s) checks again and is Ok; one more within USABLE_FOR makes no call.
  }
  #[tokio::test]
  async fn the_states_decided_before_the_tool_runs() {
      // guarded with no flag → guarded (GUARDED); unguarded over an empty folder → not_installed; a flag to a
      // folder → file_unusable naming it; Machine Debian 12 for docker_sandboxes is out of reach here (no
      // adapter), so the machine case uses strands_box on "an Intel Mac" → unsupported_machine. fake.calls()
      // empty in every case.
  }
  #[tokio::test]
  async fn a_turned_off_or_unprovided_tool_is_refused_with_its_sentence() {
      // The plugin disabled: ready() → "Strands Box is turned off in Plugins.", no Check call; provided(DockerSandboxes)
      // → "Docker Sandboxes is not available on this runtime."
  }
  #[tokio::test]
  async fn the_programs_status_carries_the_sandboxes() {
      // ProgramService::new(plugins).with_sandboxes(service): status().sandboxes and check().sandboxes are the
      // service's; a ProgramService without one gives [].
  }
  ```
  Test helpers here return `Result` or use `unwrap_or_else(|e| panic!(…))`.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::lookup`, `--lib plugins::isolation`, `nice -n 10 cargo test -p smithagents-server --test sandboxes`, `nice -n 10 cargo test -p smithagentsd --bin smithagentsd sandbox_guard`: FAIL.

- [ ] **Step 3: Implement** the lookup, the finder's guard, the service, `with_sandboxes`, the daemon's wiring (no flag; `SandboxConfig { adapters: SandboxAdapters::default(), dirs: sandbox_dirs(PATH, HOME), flags: BTreeMap::new(), guarded, machine: Machine::here(), home: user_home(std::env::var_os("HOME")) }`, `user_home` being `main.rs`' existing helper), `.cargo/config.toml`, and each helper's one line.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagentsd --bin smithagentsd` (all of it: every existing `program_finder` call now passes a third argument), `nice -n 10 cargo test -p smithagentsd --test daemon_process every_test_has`, `nice -n 10 cargo test -p smithagents-test-support --lib remote`, `nice -n 10 cargo test -p smithagents-server --lib child_env`, `--test programs`, `nice -n 10 cargo test -p smithagents-server --test plugin_e2e --no-run`, `cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagentsd`, `smithagents-test-support`).

- [ ] **Step 5: Commit** — `feat: the sandbox lookup's guard, and each tool's state held by a sandbox service`.

### Task 8: A new agent's sandbox: the choice

**Files:**
- Modify: `crates/core/src/sandbox.rs` (`SandboxChoice`)
- Modify: `crates/core/src/agent.rs` (`CreateAgentRequest` gains `sandbox`)
- Modify: `crates/core/src/lib.rs` (the history line gains `; sandbox on a new agent`)
- Create: `crates/server/src/service/sandboxes.rs` (`NOT_FOR_CONTAINER`, `new_agent_sandbox`; Task 9 adds the checks)
- Modify: `crates/server/src/service/mod.rs` (`mod sandboxes;`; `CreateAgentOptions.sandbox`; re-export `SandboxCode`, `SandboxRefusal`; and, since `mod sandboxes;` is private as the module's others are, `pub use sandboxes::NOT_FOR_CONTAINER;`, which `sandboxed_agents.rs` (Task 9) asserts)
- Modify: `crates/server/src/service/error.rs` (`ServiceError::Sandbox(SandboxRefusal)` in `Display`, `logged()` and `status_and_code()`, its two exhaustive matches)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_with_sandbox`; `create_agent_with_program` calls it with `None`; `create_agent_at` refuses every `Some` sandbox with `not_provided(kind)` before the create lock, until Task 9; `create_container_agent` refuses a `Some` sandbox with `sandbox_not_for_container`; the row's `sandbox` is `None`)
- Modify: `crates/server/src/api/repos_agents.rs` (`create_agent`'s destructuring of the request, which names every member, reads `sandbox`; it calls `create_agent_with_sandbox`)
- Modify: `crates/client/src/api/agents.rs` (its three `CreateAgentRequest` literals: `sandbox: None`)
- Modify: `crates/server/src/intents/execution.rs` (`intent_sandbox`; `launch_agent` reads the stored default and `NewIntentAgent` carries the sandbox; `create_intent_agent`'s `options` closure, a literal naming every member, sets `sandbox`)
- Modify: the other `CreateAgentOptions { … }` literals that name every member, adding `sandbox: None` and nothing else: three in `crates/server/src/service/tests.rs` (`grep -n "CreateAgentOptions {"` there; take each that does not end in `..CreateAgentOptions::default()`) and one in `crates/server/tests/queue.rs`. Every other literal on `main` ends in `..` (those in `containers.rs`, `program_holds.rs` and the rest of `service/tests.rs`).
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`: `SandboxChoice`), and the generated files
- Test: `crates/server/tests/api.rs`

**Interfaces:**
- Consumes: `SandboxRefusal`, `SandboxCode` (Task 5), `not_provided` (Task 7), `new_agent_isolation`, `intent_isolation`, `Store::agent_defaults`.
- Produces:
  ```rust
  // crates/core/src/sandbox.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "snake_case")]
  pub enum SandboxChoice { StrandsBox, DockerSandboxes, None }
  // CreateAgentRequest gains:
  /// `strands_box`, `docker_sandboxes` or `none`; absent or `null`: the runtime's default sandbox, which a container agent does not take.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sandbox: Option<SandboxChoice>,

  // crates/server/src/service/sandboxes.rs
  pub const NOT_FOR_CONTAINER: &str = "A container already keeps the agent apart; a sandbox guards a folder or a worktree.";
  /// The sandbox of a new agent: a named one for a container agent is `sandbox_not_for_container`;
  /// `none` is none; absent is `default` for a folder or worktree agent and none for a container agent.
  pub(crate) fn new_agent_sandbox(asked: Option<SandboxChoice>, isolation: Isolation, default: Option<SandboxKind>) -> Result<Option<SandboxKind>, ServiceError>;

  // crates/server/src/service/mod.rs, CreateAgentOptions gains:
  /// The sandbox the agent is made in; `None`: none. Decided by the caller (`new_agent_sandbox`, `intent_sandbox`).
  pub sandbox: Option<SandboxKind>,

  // crates/server/src/service/error.rs
  #[error("{}", .0.sentence)] Sandbox(SandboxRefusal),   // logged "refused: <code>"; status_and_code (code.status(), code.code())

  // crates/server/src/service/agents.rs
  /// As `create_agent_with_program`, with the sandbox asked for (`None`: the default).
  /// # Errors  As `create_agent_with_program`; the sandbox refusals (`sandbox_*`).
  pub async fn create_agent_with_sandbox(&self, repo_id: RepoId, base: Option<&str>, program: Option<AgentProgram>,
                                         isolation: Option<Isolation>, sandbox: Option<SandboxChoice>) -> Result<Agent, ServiceError>;

  // crates/server/src/intents/execution.rs
  /// An intent agent's sandbox: `default` for a folder or worktree agent, none for a container agent (call 24).
  pub(super) fn intent_sandbox(isolation: Isolation, default: Option<SandboxKind>) -> Option<SandboxKind>;
  ```
  **Every caller decides; one place refuses.** Who decides `opts.sandbox`, for each caller of creation outside tests on `main`:
  - `api::repos_agents::create_agent` → `create_agent_with_sandbox`: `new_agent_isolation`, then `new_agent_sandbox` from the request and the stored default (its 400 before any other check, the program's included), then the existing `runnable` check, then `create_agent_with` or `create_agent_from_branch_with` with the options' `sandbox`.
  - `create_agent_with_program` (kept, for its tests) calls `create_agent_with_sandbox(…, None)`: the default.
  - `intents::execution::create_intent_agent` (its four `create_agent_with` calls through `options(…)`) → `intent_sandbox(isolation, stored default)`, decided in `launch_agent` and carried by `NewIntentAgent`.
  - `create_agent` and `create_agent_from_branch` have no caller outside tests on `main`: `CreateAgentOptions::default()`, no sandbox. A later caller passes the options' `sandbox`.

  `create_agent_at`, which every folder and worktree agent goes through (`create_agent_with` and `create_agent_from_branch_with` both end in it), answers an `opts.sandbox` that is `Some(kind)`, **before** it takes the create lock, with `ServiceError::Sandbox(SandboxRefusal { code: SandboxCode::Unavailable, sentence: not_provided(kind) })`: until Task 9 nothing sandboxed can be made, and nothing unsandboxed is ever made under a sandbox default. `create_container_agent` refuses an `opts.sandbox` that is `Some` with `sandbox_not_for_container` (unreachable through the two deciders; it keeps a container agent from ever carrying one). The polish pass makes no agent and is not touched: it runs on the host (call 16).

- [ ] **Step 1: Write the failing tests.**

  In `crates/server/src/service/sandboxes.rs`' tests:
  ```rust
  #[test]
  fn a_new_agent_s_sandbox() {
      use {Isolation::*, SandboxChoice as C, SandboxKind::*};
      assert_eq!(new_agent_sandbox(None, Worktree, Some(StrandsBox)).unwrap(), Some(StrandsBox));
      assert_eq!(new_agent_sandbox(None, Folder, Some(DockerSandboxes)).unwrap(), Some(DockerSandboxes));
      assert_eq!(new_agent_sandbox(None, Container, Some(StrandsBox)).unwrap(), None);
      assert_eq!(new_agent_sandbox(Some(C::None), Worktree, Some(StrandsBox)).unwrap(), None);
      assert_eq!(new_agent_sandbox(Some(C::DockerSandboxes), Worktree, None).unwrap(), Some(DockerSandboxes));
      let refused = new_agent_sandbox(Some(C::StrandsBox), Container, None).unwrap_err();
      assert_eq!(refused.status_and_code(), (StatusCode::BAD_REQUEST, "sandbox_not_for_container"));
      assert_eq!(refused.to_string(), NOT_FOR_CONTAINER);
      assert_eq!(new_agent_sandbox(Some(C::None), Container, None).unwrap(), None);
  }
  ```
  In `crates/server/src/intents/execution.rs`' tests: `intent_sandbox(Worktree, Some(StrandsBox)) == Some(StrandsBox)`, `(Folder, Some(DockerSandboxes)) == Some(DockerSandboxes)`, `(Container, Some(StrandsBox)) == None`, `(Worktree, None) == None`.

  In `crates/server/tests/api.rs` (`default_fx` has no program service and no sandbox service, as plan 1's daemon has no adapter; this test passes unchanged after Task 9, whose checks answer `not_provided` when none is connected):
  ```rust
  #[tokio::test]
  async fn a_default_sandbox_this_runtime_does_not_provide_refuses_and_makes_nothing() {
      // PUT a default sandbox strands_box → 200; POST /v1/agents {"repo_id": …} → 409 {"error": "sandbox_unavailable",
      // "message": "Strands Box is not available on this runtime."}; GET /v1/agents lists none and the repository's
      // worktrees folder holds nothing; POST with "sandbox": "none" → 200 and the agent's "sandbox" is null;
      // POST {"isolation": "container", "sandbox": "strands_box"} → 400 sandbox_not_for_container;
      // POST {"sandbox": "box"} → 400 (the body's own reading).
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib service::sandboxes`, `--lib intents::execution`, `--test api sandbox`: FAIL.

- [ ] **Step 3: Implement** `SandboxChoice`, the request's member, `new_agent_sandbox`, the options' member and its literals, `ServiceError::Sandbox`, `create_agent_with_sandbox`, `create_agent_at`'s refusal and `create_container_agent`'s, the route, the client's literals, `intent_sandbox` and the intent's path, the history line, `wire_types!`, `generate`.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --test containers --test intents --test queue --test program_holds`, `--lib service`, `nice -n 10 cargo test -p smithagents-client --lib`, `nice -n 10 cargo test -p smithagents-core --test wire_schema`, `nice -n 10 cargo run -q -p contractgen -- check`, `cargo fmt --all --check`, CLIPPY(`smithagents-core`, `smithagents-server`, `smithagents-client`, `contractgen`).

- [ ] **Step 5: Commit** — `feat(server): a new agent's sandbox, from the request or the default, refused until it can be checked`.

### Task 9: A new agent's sandbox: the checks and `prepare`

**Files:**
- Modify: `crates/server/src/service/sandboxes.rs` (`SIGN_IN_NEEDS_VARIABLE`, `program_unsupported`, `NewSandbox`, `check_new_sandbox`)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_at`: Task 8's refusal becomes the checks, still before the create lock; `prepare` before the insert; the row's `sandbox`)
- Modify: `crates/server/src/intents/execution.rs` (`launch_agent` gives a sandboxed agent the environment it resolved, as `opts.env`, as it does a container agent)
- Create: `crates/server/tests/sandboxed_agents.rs` (`Sx`, `SxSetup`, and this task's tests)
- Modify: `crates/server/src/service/mod.rs` (Task 8's `pub use sandboxes::NOT_FOR_CONTAINER;` gains `SIGN_IN_NEEDS_VARIABLE` and `program_unsupported`, which `sandboxed_agents.rs` asserts)

**Interfaces:**
- Consumes: `SandboxService::{provided, ready}`, `ReadySandbox`, `IsolationProvider` (Tasks 6, 7), `route_table` (Task 4), `SandboxedAgent`, `SandboxRefusal`, `SandboxCode`, `FakeSandbox` (Task 5), `not_provided`, `turned_off`, `does_not_guard` (Task 7), Task 8's `CreateAgentOptions.sandbox`, `ServiceError::Sandbox` and `create_agent_with_sandbox`, `AgentService::{agent_env, programs}`, `ProgramService::{rules, sandboxes}`, `discard_unsaved`.
- Produces:
  ```rust
  // crates/server/src/service/sandboxes.rs
  pub const SIGN_IN_NEEDS_VARIABLE: &str = "Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a sandbox cannot use. In Settings, Sign-ins, assign Claude Code a token from claude setup-token (Strands Box only), or choose the machine's own sign-in there and add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.";
  /// "PROVIDER does not run PROGRAM here yet. Choose Claude Code, or no sandbox."
  pub fn program_unsupported(kind: SandboxKind, program: AgentProgram) -> String;
  /// What creation made of the checks: the tool and the agent's record.
  pub(crate) struct NewSandbox { pub ready: ReadySandbox, pub sandbox: AgentSandbox }
  impl AgentService {
      /// The creation checks, in Decision 8's order, before anything is made: provided, enabled and ready,
      /// guards `isolation`, wraps `program`, and the sign-in is a variable (`env`, else `agent_env(program)`).
      /// The agent's `policy` is the stored defaults' Strands Box policy, read here, for a Strands Box agent only.
      /// With no program service, or a program service with no sandbox service, connected: `not_provided(kind)`;
      /// a check is never skipped.
      pub(super) async fn check_new_sandbox(&self, kind: SandboxKind, isolation: Isolation, program: AgentProgram,
                                            env: Option<&AgentEnv>) -> Result<NewSandbox, ServiceError>;
  }
  ```
  **One place checks.** The checks run in one place, `create_agent_at`, where Task 8 refused (every caller and how it decides is Task 8's list): when `opts.sandbox` is `Some`, it reads the repository and runs `check_new_sandbox` (`Folder` for a plain repository, else `Worktree`; `opts.env` as the environment) **before** it takes the create lock, so nothing is made on a refusal; inside the lock, after the folder or worktree is made and before the insert, it calls `adapter.prepare(&SandboxedAgent { … tool: ready.file, fixed_env: provider.fixed_env() })`; a refusal takes the worktree back with `discard_unsaved` and is `ServiceError::Sandbox` as the adapter gave it (Decision 9). The row's `sandbox` is `NewSandbox::sandbox`: `{provider: strands_box, policy: Some(stored policy)}` or `{provider: docker_sandboxes, policy: None}`. The polish pass makes no agent and is not touched: it runs on the host (call 16).

- [ ] **Step 1: Write the failing tests.**

  In `crates/server/src/service/sandboxes.rs`' tests:
  ```rust
  #[test]
  fn the_program_unsupported_sentence() {
      assert_eq!(program_unsupported(SandboxKind::StrandsBox, AgentProgram::Agy), "Strands Box does not run agy here yet. Choose Claude Code, or no sandbox.");
  }
  ```

  In `crates/server/tests/sandboxed_agents.rs` — a fixture `Sx` that takes the harness and what a case changes in what it builds (the manager reads the adapters' words once, when it is built, so a case's manifest, wraps and adapter are given before, never changed after; the agent environment is a switchable source, given first by `setup.env` and replaced by Task 11's `Sx::set_env`):
  ```rust
  /// What a case changes; `SxSetup::default()` is the standard fixture.
  struct SxSetup {
      /// The test manifest; default `common::sandbox::STRANDS_BOX_MANIFEST`.
      manifest: String,
      /// What the `FakeSandbox` wraps, set before the manager reads `SandboxAdapters::words()`
      /// (`ManagerConfig::isolation_adapters` is a snapshot, so a later `fake.wrapping(..)` changes nothing);
      /// default `[ClaudeCode]`.
      wraps: Vec<AgentProgram>,
      /// Whether a `FakeSandbox` is registered for `StrandsBox`; default true (false is plan 1's daemon).
      adapter: bool,
      /// The agent environment's first answer; default `ANTHROPIC_API_KEY=sa-key-0001aaaa` and `NPM_TOKEN=5ecret-npm-77`.
      env: Vec<(String, String)>,
  }
  /// Written by hand: its defaults are not the types' own.
  impl Default for SxSetup { fn default() -> Self; }
  impl Sx {
      /// `Sx::with(harness, SxSetup::default()).await`.
      async fn new(harness: Arc<dyn Harness>) -> Sx;
      async fn with(harness: Arc<dyn Harness>, setup: SxSetup) -> Sx;
      // `reopen` and `set_env` are Task 11's, added with their first callers: a method this task's test binary never
      // calls fails clippy (`dead_code`, denied on every target), as W-a's items would have.
  }
  /// The agent environment: an `AgentEnvSource` of the file's own whose answer sits behind a `Mutex`, as
  /// `service/tests.rs`' `SwitchedEnv` (its first answer `setup.env`; Task 11's `Sx::set_env` replaces it).
  struct SxEnv { vars: Mutex<Vec<(String, String)>> }
  ```
  Task 11 gives it a harness of its own that panics; this task gives `FakeHarness::scripted`. Helpers return `Result` or use `unwrap_or_else(|e| panic!(…))`. `Sx::with` builds: a store in memory; a git repository whose `origin` is `https://example.invalid/octo/alpha.git` (set as configuration, never fetched, so a container request reaches the engine's own refusal rather than `needs_remote`) and a plain folder, both in the test's temporary folder; a plugin manager over Claude Code's embedded manifest and `setup.manifest`, its finder `CommandFinder::new(vec![<the test's bin folder>])` over that folder only, which holds a `claude` stand-in answering `2.1.332 (Claude Code)` (as `crates/server/tests/programs.rs`' `stand_in` writes one); the sandbox service's flag for Strands Box to a canary `box` written by `common::sandbox::canary` (Task 7) in a folder of its own, not the manager's finder's, that is never run, since `FakeSandbox` answers the check (each test ends asserting the canary's `ran` file is absent); `ManagerConfig::isolation_adapters` of a registry holding one `FakeSandbox` for `StrandsBox` wrapping `setup.wraps` (an empty registry when `setup.adapter` is false); a `SandboxService` over it (flag for `box`, machine Ubuntu 24.04 with KVM, `home` `/path/to/home`); `ProgramService::new(plugins).with_sandboxes(..)` checked once; an `AgentService` over the given harness and that program service, its agent environment a switchable source whose first answer is `setup.env`; an `IntentService` over it. Tests:
  ```rust
  #[tokio::test]
  async fn a_strands_box_agent_is_checked_prepared_and_kept_with_its_sandbox() {
      // Store a default sandbox strands_box with policy locked. create_agent_with_sandbox(repo, None, None, None, None):
      // Ok; agent.sandbox == Some(AgentSandbox { provider: StrandsBox, policy: Some(Locked) }); isolation worktree;
      // fake.calls() == [Check, Prepare(agent.id)]; get_agent reads the same sandbox.
      // On the plain folder: isolation folder, same sandbox, Prepare called with folder == the folder.
  }
  #[tokio::test]
  async fn the_creation_refusals_in_their_order_make_nothing() {
      // Each case on a fresh Sx (a held TooOld answer would refuse the next case within REFUSES_FOR, and cases 5 to 7
      // need their own manifest, wraps or environment: `Sx::with(harness, SxSetup { .. })`; the others `Sx::new`),
      // through a helper `refused_case(…)` so the test stays under
      // 100 lines. Each asserts the code and the sentence, that no agent row exists after, no worktree folder and no
      // agent branch is left, and which FakeCall came:
      //  1. Some(StrandsBox) with isolation Some(Container) → 400 sandbox_not_for_container, NOT_FOR_CONTAINER, no call.
      //  2. Some(DockerSandboxes) → 409 sandbox_unavailable, "Docker Sandboxes is not available on this runtime.", no call.
      //  3. the plugin disabled → "Strands Box is turned off in Plugins.", no call.
      //  4. fake answering ToolAnswer { state: TooOld, version: Some("0.3.1") } → sandbox_unavailable,
      //     too_old(StrandsBox, "0.3.1", "0.3.3"), [Check].
      //  5. fake ready, `SxSetup { manifest: <guards ["folder"] only, worktree_work dropped>, .. }`, on the git
      //     repository → sandbox_unavailable, "Strands Box does not guard a worktree agent here. Choose no sandbox.".
      //  6. `SxSetup { wraps: vec![], .. }` (the fake wraps no program): the provider keeps no wraps and is not
      //     honoured → case 2's sentence for Strands Box; then `SxSetup { manifest: <wraps ["codex"]>, wraps:
      //     vec![ClaudeCode, Codex], .. }` (so the provider wraps Codex only), asking Claude Code (which runs here) →
      //     sandbox_program_unsupported, "Strands Box does not run Claude Code here yet. Choose Claude Code, or no
      //     sandbox." (the path is what is pinned; the two real manifests wrap Claude Code).
      //  7. `SxSetup { env: <CLAUDE_CONFIG_DIR only, no ANTHROPIC_API_KEY>, .. }` → sandbox_sign_in_needs_variable,
      //     SIGN_IN_NEEDS_VARIABLE.
      //  8. fake refusing_prepare(FolderRefused, "refused here") → 409 sandbox_folder_refused, "refused here",
      //     [Check, Prepare(id)], and the worktree and branch made for it are gone.
      //  9. fake refusing_prepare(SetupFailed, …) → 502 sandbox_setup_failed.
  }
  #[tokio::test]
  async fn a_sandbox_with_no_adapter_is_refused_before_anything_is_made() {
      // `Sx::with(harness, SxSetup { adapter: false, .. })`: the strands-box manifest and ManagerConfig::isolation_adapters
      // empty (plan 1's daemon):
      // Some(StrandsBox) → sandbox_unavailable "Strands Box is not available on this runtime."; no row, no worktree.
  }
  #[tokio::test]
  async fn a_container_default_and_a_sandbox_default_make_a_container_agent_without_one() {
      // Stored: isolation default container, sandbox default strands_box; no engine connected. A POST-like
      // create_agent_with_sandbox(repo, None, None, None, None) on the git repository (its https origin) reaches the
      // container's own refusal: `container_unavailable` with the engine's NOT_INSTALLED sentence, not a sandbox_*
      // code; fake.calls() is empty; no row.
  }
  #[tokio::test]
  async fn an_intent_s_agent_takes_the_default_sandbox() {
      // Stored default strands_box; send an intent (as crates/server/tests/intents.rs sends one) → its agent has
      // sandbox Some(StrandsBox …); fake.calls() starts [Check, Prepare(id)].
  }
  #[tokio::test]
  async fn an_intent_under_an_unprovided_default_gets_a_start_error_and_no_agent() {
      // Stored default docker_sandboxes: the intent stays queued with last_start_error
      // "could not start the agent: Docker Sandboxes is not available on this runtime."; no agent row exists.
  }
  #[tokio::test]
  async fn the_polish_pass_is_never_sandboxed() {
      // Stored default strands_box: a polish pass runs (FakeHarness::script_structured) and fake.calls() is empty.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib service::sandboxes`, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents`: FAIL (Task 8 refuses every sandbox).

- [ ] **Step 3: Implement** `SIGN_IN_NEEDS_VARIABLE`, `program_unsupported`, `NewSandbox`, `check_new_sandbox`, `create_agent_at`'s checks (in place of Task 8's refusal), `prepare` and the row's `sandbox`, and the intent's environment. The order is Decision 8's after the program's own check (a program that cannot run refuses as today, before the sandbox is asked); `sandbox_program_unsupported` is reached for a program the provider's `wraps` lacks but that this runtime runs.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `--test api sandbox` (Task 8's test, unchanged), `--test containers --test intents --test queue --test program_holds`, `--lib service`, `cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit** — `feat(server): a sandboxed agent checked and prepared in the design's order, and an intent's`.

### Task 10: The record of a sandboxed turn: stored, read and pruned

**Files:**
- Modify: `crates/core/src/sandbox.rs` (`RecordState`, `RecordSummary`, `SandboxRecordRow`, `SandboxRecord`, `record_unreadable`)
- Modify: `crates/core/src/lib.rs` (the history line's last clause: `; an agent's sandbox records (GET /v1/agents/{id}/sandbox-records and …/{record})`)
- Create: `crates/server/src/sandbox/record.rs` (the four constants, `prune`, `spawn_pruning`; Task 11 adds the keeping, `KeptRecord`, `keep` and `log_kept`, with their first caller: `pub(crate)` items with no caller would fail this task's CLIPPY as `dead_code`, and `keep` cannot be `pub` while `Masker` is `pub(crate)`)
- Modify: `crates/server/src/sandbox/mod.rs` (`pub mod record;`, so `main.rs` reaches `prune` and `spawn_pruning`)
- Create: `crates/server/src/store/sandbox_records.rs`; Modify: `crates/server/src/store/mod.rs` (`mod sandbox_records;` and, as the module's others are private and re-exported, `pub use sandbox_records::NewSandboxRecord;`, which `api.rs`' test inserts records with)
- Create: `crates/server/src/api/sandbox_records.rs`; Modify: `crates/server/src/api/mod.rs` (two routes beside `/v1/agents/{id}/messages`)
- Modify: `crates/server/src/api/monitors.rs` (its private `query_pairs` and `once` become `pub(super)`, nothing else; `whole_number` is already `pub(super)` in `crates/server/src/api/actions.rs` and returns a `u32`, which reads `limit`; `before`, a record id, is read by a helper of `api/sandbox_records.rs`, `record_id(&str) -> Result<i64, ApiError>`, a whole number from 1 up)
- Modify: `crates/smithagentsd/src/main.rs` (`sandbox::record::spawn_pruning` at start, on the daemon's task scope)
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`: `RecordState`, `RecordSummary`, `SandboxRecord`, `SandboxRecordRow`), and the generated files
- Test: `crates/server/tests/api.rs`

**Interfaces:**
- Consumes: `SandboxKind` (Task 2), `store::ts`, `TaskScope`, `query_pairs` and `once` (`api/monitors.rs`, as `alert_params` uses them), `whole_number` (`api/actions.rs`), `repos_agents::agent_id`.
- Produces:
  ```rust
  // crates/core/src/sandbox.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "snake_case")]
  pub enum RecordState { Read, Unreadable }
  /// `Debug` hand-written: the number of kinds counted, the number held back, and `truncated`; never a host, a
  /// variable's name, the note or the sentence.
  #[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
  pub struct RecordSummary {
      #[serde(default)] pub counts: BTreeMap<String, BTreeMap<String, u64>>,
      #[serde(default)] pub held_back: Vec<String>,
      #[serde(default)] pub truncated: bool,
      #[serde(default)] pub note: Option<String>,
      /// The unreadable record's sentence.
      #[serde(default)] pub sentence: Option<String>,
  }
  /// `Debug` hand-written: id, provider and state (its summary names hosts and variables).
  #[derive(Clone, PartialEq, Serialize, Deserialize)]
  pub struct SandboxRecordRow { pub id: i64, pub message_id: MessageId, pub provider: SandboxKind,
      pub started_at: DateTime<Utc>, pub ended_at: DateTime<Utc>, pub state: RecordState, pub summary: RecordSummary }
  /// `Debug` hand-written: its id, state and entry count; never an entry (masked text is still a record's text).
  #[derive(Clone, PartialEq, Serialize, Deserialize)]
  pub struct SandboxRecord { /* the row's members, then */ pub entries: Vec<serde_json::Value> }
  /// "The record LABEL kept of this turn could not be read." (Decision 11 c)
  pub fn record_unreadable(kind: SandboxKind) -> String;

  // crates/server/src/sandbox/record.rs
  pub const MAX_RECORD_ENTRIES: usize = 5_000;
  pub const RECORD_MAX_BYTES: usize = 16 * 1024 * 1024;   // for the adapters' readers (plans 2, 3)
  pub const RECORD_READ_FOR: Duration = Duration::from_secs(20);
  pub const RECORD_RETENTION: TimeDelta = TimeDelta::days(90);
  /// Deletes the records whose turn ended more than RECORD_RETENTION before `now`.
  /// # Errors  StoreError on failure.
  pub async fn prune(store: &Store, now: DateTime<Utc>) -> Result<u64, StoreError>;
  /// `prune` at once, then every 24 hours, until `tasks` is cancelled; a failure is logged (no path) and tried again next time.
  pub fn spawn_pruning(store: Store, tasks: &TaskScope);

  // crates/server/src/store/sandbox_records.rs
  pub struct NewSandboxRecord<'a> { pub agent_id: AgentId, pub message_id: MessageId, pub provider: SandboxKind,
      pub started_at: DateTime<Utc>, pub ended_at: DateTime<Utc>, pub state: RecordState, pub summary: &'a RecordSummary,
      pub entries: &'a [Value], pub totals: Option<&'a Value> }
  impl Store {
      /// # Errors  StoreError on failure.
      pub async fn insert_sandbox_record(&self, record: &NewSandboxRecord<'_>) -> Result<i64, StoreError>;
      /// Newest first; ids below `before` when given; at most `limit`. # Errors  StoreError.
      pub async fn sandbox_records(&self, agent: AgentId, before: Option<i64>, limit: u32) -> Result<Vec<SandboxRecordRow>, StoreError>;
      /// # Errors  StoreError.
      pub async fn sandbox_record(&self, agent: AgentId, id: i64) -> Result<Option<SandboxRecord>, StoreError>;
      /// # Errors  StoreError.
      pub async fn prune_sandbox_records_before(&self, cutoff: DateTime<Utc>) -> Result<u64, StoreError>;
  }
  ```
  The routes: `GET /v1/agents/{id}/sandbox-records?before=<id>&limit=<n>` → `Json<Vec<SandboxRecordRow>>`, `before` a record id (a whole number), `limit` 1 to 100, 100 by default (clamped), each key at most once, other keys passed over; an agent that does not exist is the 404 `GET /v1/agents/{id}` answers. `GET /v1/agents/{id}/sandbox-records/{record}` → `Json<SandboxRecord>`; a record of another agent, or none, is 404 `not_found`. Times are written with `store::ts`.

- [ ] **Step 1: Write the failing tests.**

  In `crates/server/src/sandbox/record.rs`' tests (Task 11 adds the keeping's three):
  ```rust
  #[tokio::test]
  async fn records_older_than_90_days_are_pruned_and_closed_agents_keep_theirs() {
      // A store with an agent (closed) and three records ended now − 91 days, now − 89 days and now:
      // prune(store, now) == 1; the two others remain and read back.
  }
  ```

  In `crates/server/tests/api.rs`:
  ```rust
  #[tokio::test]
  async fn an_agent_s_sandbox_records_are_listed_newest_first_and_read_whole() {
      // Insert, through the store, three records for one agent and one for another. GET …/sandbox-records →
      // three rows, newest first, each with id, message_id, provider, started_at, ended_at, state, summary and no
      // "entries"; ?limit=2 → the two newest; ?before=<the second's id> → the oldest; ?limit=0 → one; ?limit=500 →
      // three; GET …/sandbox-records/{id} → that row with its entries; the other agent's record id under this agent
      // → 404 not_found; an unknown agent → the agent's 404.
  }
  ```
  In `crates/core/src/sandbox.rs`' tests: `a_stored_record_s_debug_holds_no_text` — a `SandboxRecord` whose entries quote `[GH_TOKEN]`, `~/.ssh` and `api.github.com`, and whose summary names `NPM_TOKEN` held back, the host `api.github.com` and the note `reset`: its `Debug`, its row's and its summary's hold the id, the state, (the record's) the entry count and (the summary's) its numbers, and none of those texts. And `the_unreadable_record_s_sentence`: `record_unreadable(SandboxKind::DockerSandboxes) == "The record Docker Sandboxes kept of this turn could not be read."`.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::record`, `--test api sandbox_records`, `nice -n 10 cargo test -p smithagents-core --lib sandbox`: FAIL.

- [ ] **Step 3: Implement** the core types and `record_unreadable`, the four constants, `prune`, `spawn_pruning`, `pub mod record;`, the store's four functions (the summary, entries and totals as JSON text) and `NewSandboxRecord`'s re-export, the two routes and their handlers, the daemon's `spawn_pruning`, the history line, `wire_types!`, `generate`. Nothing of the keeping (`KeptRecord`, `keep`, `log_kept`): Task 11 writes it with its caller.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib store`, `nice -n 10 cargo test -p smithagents-core --test wire_schema`, `nice -n 10 cargo test -p smithagentsd --bin smithagentsd`, `nice -n 10 cargo run -q -p contractgen -- check`, `cargo fmt --all --check`, CLIPPY(`smithagents-core`, `smithagents-server`, `smithagentsd`, `contractgen`).

- [ ] **Step 5: Commit** — `feat: a sandboxed turn's record: its store, its two routes, and 90 days' retention`.

### Task 11: A sandboxed turn, and closing a sandboxed agent

**Files:**
- Modify: `crates/server/src/service/sandboxes.rs` (`sandbox_place`, `after_sandboxed_turn`, `remove_sandbox`)
- Modify: `crates/server/src/service/containers.rs` (`turn_place`: a sandboxed agent's place is decided first)
- Modify: `crates/server/src/service/turn.rs` (`run_turn`: the after-steps and the record before the release)
- Modify: `crates/server/src/service/agents.rs` (`close_agent_with`: `remove_sandbox` after the row is closed)
- Modify: `crates/server/src/sandbox/service.rs` (`SandboxService::tool_file`)
- Modify: `crates/server/src/sandbox/record.rs` (Task 10's; the keeping: `KeptRecord`, `keep`, `log_kept`, with their three unit tests; `pub(crate)`, their first caller being this task's `after_sandboxed_turn`, so nothing is made `pub` for them)
- Test: `crates/server/tests/sandboxed_agents.rs`

**Interfaces:**
- Consumes: Tasks 4, 5, 7, 8, 9 and 10's types and functions, among them `ToolRecord`, `RecordEntry` (Task 5), `RecordState`, `RecordSummary`, `record_unreadable`, `MAX_RECORD_ENTRIES` (Task 10); `AgentDefaults.isolation.sandbox.routes`; `Masker::{new, mask, mask_json}`; `Store::insert_sandbox_record`, `NewSandboxRecord`; `AssertUnwindSafe`, `FutureExt::catch_unwind`.
- Produces:
  ```rust
  // crates/server/src/sandbox/record.rs
  pub(crate) struct KeptRecord { pub state: RecordState, pub summary: RecordSummary, pub entries: Vec<Value>, pub totals: Option<Value> }
  /// `record` as kept: every denied entry first, then the rest in the tool's order, at most
  /// MAX_RECORD_ENTRIES (`truncated` when more); every string and key of every entry masked by `masker`, and each
  /// occurrence of `home` that stands alone written `~` (not preceded by a character that can continue a path name, and followed by `/`, the string's end, a character that cannot continue one, or a `.` that no such character follows: so `cd '/H' `, `HOME=/H git` and `PATH=/H:/usr/bin` are written with `~`, while `/mnt/H/x` and `/Hother` are left as they are); `held_back` in the summary;
  /// an unreadable record is `Unreadable` with `record_unreadable(kind)` and no entries.
  pub(crate) fn keep(kind: SandboxKind, record: ToolRecord, masker: &Masker, home: Option<&Path>, held_back: Vec<String>) -> KeptRecord;
  /// Logs `sandbox record kept` at info with agent_id, provider, state, entries (the count kept) and denied (the
  /// count of denied entries) — nothing else.
  pub(crate) fn log_kept(agent: AgentId, kind: SandboxKind, kept: &KeptRecord);

  // crates/server/src/service/sandboxes.rs
  impl AgentService {
      /// A sandboxed agent's turn place, in Decision 8's order: provided, enabled and ready, guards its isolation,
      /// wraps its program, its sign-in a variable (the route table's `sign_in` not empty), then `before_turn`.
      /// Every refusal is `ServiceError::Sandbox`; none answers `TurnPlace::Host`. With no program service, or one
      /// with no sandbox service, connected: `not_provided(kind)`; a check is never skipped.
      pub(super) async fn sandbox_place(&self, agent: &Agent, sandbox: AgentSandbox, env: &AgentEnv) -> Result<TurnPlace, ServiceError>;
      /// After a sandboxed turn however it ended: `after_turn` (a panic of it is an unreadable record), `keep`
      /// (with `masker` and `SandboxService::home()`), `insert_sandbox_record`, `log_kept`. A store error is logged
      /// by agent id and the turn ends as it did.
      pub(super) async fn after_sandboxed_turn(&self, message_id: MessageId, run: SandboxRun, started_at: DateTime<Utc>, done: bool, masker: &Masker);
      /// At close: the adapter's `remove`; a tool not provided, turned off or refusing is logged
      /// (`sandbox not removed; left to the sweep`, agent_id and provider) and the close stands.
      pub(super) async fn remove_sandbox(&self, agent: &Agent, discard: bool);
  }
  impl SandboxService {
      /// The tool's file as the lookup finds it now; runs nothing.
      pub fn tool_file(&self, kind: SandboxKind) -> Option<PathBuf>;
  }
  ```
  `turn_place` begins `if let Some(sandbox) = agent.sandbox { return self.sandbox_place(agent, sandbox, env).await; }`. `run_turn` keeps a clone of the `SandboxRun` and the turn's start time before `place` moves into `drive_turn`, and once the outcome is known (completed, failed, panicked, or ended `Dead` by the daemon's shutdown: `done` is `matches!(end, TurnEnd::Done)`, `service::TurnEnd` here, given to the adapter as `SandboxTurnEnd { done }`) calls `after_sandboxed_turn` **before** `record_run_end` and before `persist_state` publishes `AgentUpdated`; the agent's slot is held until it returns (the design: "its slot is held until the after-steps end"). `close_agent_with` calls `remove_sandbox(&agent, discard_undelivered)` after `Store::close_agent`. **A refused turn stores nothing**: the design's "a refused turn keeps the message as every refused turn does" is read as `main` does it, where `send_message` refuses before `start_turn` appends the message, so no message is stored for a refused sandboxed turn (a stored message with no turn would show as sent, with no reply ever).

- [ ] **Step 1: Write the failing tests.**

  In `crates/server/src/sandbox/record.rs`' tests (the keeping's three, written with the keeping in this task; a `Masker::new(&AgentEnv::new(vec![("GH_TOKEN".into(), Secret::new("5ecret-gh-0042"))]))`, `home = /path/to/home`):
  ```rust
  fn entry(denied: bool, n: u64, resource: &str) -> RecordEntry { /* fields {"time": n, "result": deny|permit, "resource": resource} */ }

  #[test]
  fn a_kept_record_is_masked_and_says_home_as_a_tilde() {
      let record = ToolRecord::Read { entries: vec![
          entry(false, 1, "curl -H 'Authorization: token 5ecret-gh-0042' https://api.github.com"),
          entry(false, 2, "/path/to/home/.ssh/id_ed25519"),
          entry(false, 3, "/path/to/homework/notes")],
          counts: BTreeMap::from([("result".into(), BTreeMap::from([("permit".into(), 3)]))]), totals: None, note: None };
      let kept = keep(SandboxKind::StrandsBox, record, &masker(), Some(Path::new("/path/to/home")), vec!["NPM_TOKEN".into()]);
      let text = serde_json::to_string(&kept.entries).unwrap();
      assert!(!text.contains("5ecret-gh-0042") && text.contains("[GH_TOKEN]"), "{text}");
      assert!(text.contains("~/.ssh/id_ed25519") && !text.contains("/path/to/home/"), "{text}");
      assert!(text.contains("/path/to/homework/notes"), "a longer name is not the home: {text}");
      assert_eq!(kept.summary.held_back, ["NPM_TOKEN"]);
      assert_eq!(kept.state, RecordState::Read);
  }

  #[test]
  fn denied_first_then_the_tool_s_order_and_at_most_5000() {
      let entries: Vec<RecordEntry> = (0..6_000).map(|n| entry(n % 1000 == 999, n, "x")).collect();
      let kept = keep(SandboxKind::StrandsBox, ToolRecord::Read { entries, counts: BTreeMap::new(), totals: None, note: None },
                      &masker(), None, vec![]);
      assert_eq!(kept.entries.len(), MAX_RECORD_ENTRIES);
      assert!(kept.summary.truncated);
      let times: Vec<u64> = kept.entries.iter().map(|e| e["time"].as_u64().unwrap()).collect();
      assert_eq!(&times[..6], &[999, 1999, 2999, 3999, 4999, 5999]);
      assert_eq!(&times[6..9], &[0, 1, 2]);
  }

  #[test]
  fn an_unreadable_record_says_so() {
      let kept = keep(SandboxKind::DockerSandboxes, ToolRecord::Unreadable, &masker(), None, vec![]);
      assert_eq!(kept.state, RecordState::Unreadable);
      assert_eq!(kept.summary.sentence.as_deref(), Some("The record Docker Sandboxes kept of this turn could not be read."));
      assert!(kept.entries.is_empty());
  }
  ```

  In `crates/server/tests/sandboxed_agents.rs` (Task 9's `Sx` and `SxSetup`, built with the harness each test needs). This task adds `Sx`'s two methods whose first callers are here:
  ```rust
  impl Sx {
      /// A fresh `AgentService` (its own manager, sandbox service and program service, built from `setup`) over
      /// this `Sx`'s store, repository and folders: "the tool removed" is `reopen(SxSetup { adapter: false, .. })`.
      async fn reopen(&self, setup: SxSetup) -> Sx;
      /// Replaces the agent environment's answer in `SxEnv` (the `AgentService` asks its `AgentEnvSource` on every
      /// call, so the next creation or turn reads it).
      fn set_env(&self, vars: Vec<(String, String)>);
  }
  ```
  The tests:
  ```rust
  #[tokio::test]
  async fn a_sandboxed_turn_runs_in_its_sandbox_and_keeps_a_record() {
      // A Strands Box agent; fake.recording(a record of two entries, one denied); stored routes: LOG_LEVEL plain.
      // send_message → the FakeHarness request's place is TurnPlace::Sandboxed with routes.sign_in
      // ["ANTHROPIC_API_KEY"], held_back ["NPM_TOKEN"]; after the turn, fake.calls() ends
      // [BeforeTurn(id), AfterTurn { agent: id, done: true }]; store.sandbox_records(id, None, 100) holds one row,
      // message_id the turn's message, provider strands_box, state read, summary.held_back ["NPM_TOKEN"].
  }
  #[tokio::test]
  async fn after_turn_runs_for_every_end_and_the_record_is_written_first() {
      // The four ends `main` has (it has no stop of one agent's turn; a closed stream is a second "failed"), through
      // helpers so the test stays under 100 lines:
      //  1. completed (FakeHarness scripted to complete);
      //  2. a `Failed` event (FakeHarness scripted to fail);
      //  3. the daemon's shutdown, on an Sx of its own: a FakeHarness turn held open (`with_delay(30 s)`), then
      //     `AgentService::shutdown(grace)` while it runs, as crates/server/src/service/tests.rs' shutdown test does;
      //     the turn ends `Dead`;
      //  4. a panic, on an Sx of its own: a `Harness` of this test file's own whose `run_turn` stream panics, as
      //     crates/server/src/service/tests.rs' `PanickingHarness` does.
      // For each: fake.calls() holds AfterTurn { agent, done } with done true only for the first; and, subscribed to
      // the bus before the message, at the AgentUpdated that carries the turn's end state,
      // store.sandbox_records(id, None, 100) already holds that turn's row.
  }
  #[tokio::test]
  async fn a_sandboxed_agent_whose_tool_is_gone_is_refused_and_nothing_runs_on_the_host() {
      // Make a Strands Box agent; then: (a) the plugin turned off; (b) fake answering TooOld (0.3.1) once the held
      // ready answer is older than USABLE_FOR (tokio::time::pause, advance USABLE_FOR + 1 s, resume, as
      // programs.rs' `a_program_installed_after_a_refusal_runs_once_ten_seconds_have_passed` ages an answer);
      // (c) the tool removed: `sx.reopen(SxSetup { adapter: false, .. })`, a fresh AgentService over a manager with no
      // adapter, over the first Sx's store and repository, sending to the agent made before. Each send_message →
      // ServiceError::Sandbox with the sentence of Decision 8's step; FakeHarness.requests() gains nothing; the
      // agent's state is unchanged and its stored messages are as they were before the send (none is stored).
  }
  #[tokio::test]
  async fn a_refused_before_turn_stores_nothing_and_starts_nothing() {
      // fake.refusing_before_turn(SetupFailed, "the profile is gone") → 502 sandbox_setup_failed, that sentence;
      // no harness request; no record row; the agent's stored messages are unchanged.
  }
  #[tokio::test]
  async fn a_turn_without_a_sign_in_variable_is_refused() {
      // After creation, sx.set_env(<CLAUDE_CONFIG_DIR only, no ANTHROPIC_API_KEY>), then send_message →
      // sandbox_sign_in_needs_variable; no BeforeTurn call on the same FakeSandbox.
  }
  #[tokio::test]
  async fn closing_a_sandboxed_agent_removes_its_sandbox_and_a_refusal_does_not_stop_the_close() {
      // close_agent(id) → Ok; fake.calls() holds Remove { agent: id, discard: false }; close_agent_with(id, true) of
      // another → Remove { discard: true }; fake.refusing_remove(…) → the close is Ok, the agent closed, and the log
      // holds "sandbox not removed; left to the sweep" with the agent id and no path (read with
      // `logs().lines_with(&["sandbox not removed", &id.to_string()])`).
  }
  #[tokio::test]
  async fn no_value_reaches_a_record_the_log_or_an_answer() {
      // The environment: ANTHROPIC_API_KEY=sa-key-0001aaaa (sign-in), GH_TOKEN=5ecret-gh-0042 (inject route),
      // LOG_LEVEL=debug-level-x9 (plain route), NPM_TOKEN=5ecret-npm-77 (held back). fake.recording entries that quote
      // each value and the home folder. After a turn: the stored record, every answer of the routes of Task 10
      // read through the router, every stored message, and the daemon's captured log hold none of the four values
      // and no home path; the record holds "[GH_TOKEN]" where the value was.
  }
  #[tokio::test]
  async fn the_record_s_log_line_holds_counts_only() {
      // Through `common::logs` (crates/server/tests/common/logs.rs, as crates/server/tests/programs.rs reads the log):
      // after a turn whose record has three entries, none denied, quoting GH_TOKEN's value, "/path/to/home/.ssh" and
      // "api.github.com", `logs().lines_with(&["sandbox record kept", &id.to_string()])` (the test binary's one global
      // capture holds other tests' lines too, so only this agent's are read) is one line, holding "strands_box",
      // "read", entries 3 and denied 0, and none of "~/", "[GH_TOKEN]", "api.github.com", "NPM_TOKEN", "/path/to".
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::record` (the keeping's three: FAIL, `keep` does not exist), `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents`: FAIL (the turn runs on the host).

- [ ] **Step 3: Implement** `KeptRecord`, `keep` and `log_kept` (masking reads every string, keys included, as `Masker::mask_json` does; `~` is applied after masking), `sandbox_place` (the routes are the stored defaults' `isolation.sandbox.routes`, read once per turn; `SandboxRun { agent: SandboxedAgent { tool: ready.file, … }, adapter, routes, env, program_file: None }`), the `turn_place` line, `run_turn`'s after-steps, `remove_sandbox` (`SandboxedAgent.tool` from `tool_file`; none: logged and left), `tool_file`. `run_turn` stays under about 100 lines: the after-steps are one call.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib service`, `--test containers`, `--test program_holds`, `--test sign_ins`, `cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit** — `feat(server): a sandboxed turn runs only in its sandbox, keeps its record, and closing removes it`.

### Task 12: The brief of a sandboxed agent

**Files:**
- Modify: `crates/server/src/brief.rs` (`Place` gains three variants and loses `Copy`; four constants; `compose`'s two matches; the private `DEPENDENCIES_IN_PLACE` becomes `pub`, for the tests)
- Modify: `crates/server/src/intents/execution.rs` (`launch_agent` maps the isolation and the sandbox to a `Place`)
- Test: `crates/server/tests/brief.rs` (`brief.rs` has no test module of its own; its tests are here, beside `first_message_golden`), `crates/server/tests/sandboxed_agents.rs`

**Interfaces:**
- Consumes: `intent_sandbox` (Task 8), `SandboxKind`, `Repo::path`.
- Produces:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Place {
      Folder, Worktree, Container,
      /// A folder with no source control, in a sandbox.
      SandboxedFolder,
      /// A worktree of this computer, in a sandbox (Strands Box).
      SandboxedWorktree,
      /// The sandbox's own copy of the repository, at `repository` in the sandbox (Docker Sandboxes, call 23).
      SandboxCopy { repository: String },
  }
  /// The sandbox sentence's first two sentences.
  pub const SANDBOX_REFUSALS: &str = "You run in a sandbox: some commands and hosts are refused. When one is, say so and go on another way; do not retry it.";
  /// The sandbox sentence, whole.
  pub const SANDBOX_SENTENCE: &str = "You run in a sandbox: some commands and hosts are refused. When one is, say so and go on another way; do not retry it. Commit your work on the current branch. Do not push and do not open a pull request: the owner does that from their computer.";
  /// Follows "Depends on" for a sandboxed worktree or copy.
  pub const DEPENDENCIES_IN_SANDBOX: &str = "Do not fetch or pull: this sandbox has no credential for the remote. Your branch started from the repository as it was on the owner's computer when you were made, so the work of these dependencies is here only if it was there then. If it is not, say so.";
  /// The first sentences of a Docker Sandboxes worktree agent's append, REPOSITORY filled in.
  pub fn sandbox_copy_opening(repository: &str) -> String;   // "Work only in this folder, REPOSITORY (in its sandbox), a copy of the repository made for you. Your branch is copied back to the owner's computer after each turn."
  ```
  The appends: `SandboxedFolder` → `PLAIN_SYSTEM_APPEND` + " " + `SANDBOX_REFUSALS` (Decision 12); `SandboxedWorktree` → `"Work only in this worktree. Satisfy every acceptance criterion in the intent you are given. "` + `SANDBOX_SENTENCE` (the worktree's sentence without "open the pull request" and its `git remote` advice); `SandboxCopy` → `sandbox_copy_opening(repository)` + `" Satisfy every acceptance criterion in the intent you are given. "` + `SANDBOX_SENTENCE`; an idea intent's sandboxed worktree → `IDEA_SYSTEM_APPEND` + " " + `SANDBOX_REFUSALS`. "Depends on": `SandboxedFolder` → `DEPENDENCIES_IN_PLACE`; `SandboxedWorktree` and `SandboxCopy` → `DEPENDENCIES_IN_SANDBOX`; an idea intent's sandboxed worktree → no line (as an idea's worktree today). `launch_agent`: `(Folder, Some(_))` → `SandboxedFolder`; `(Worktree, Some(StrandsBox))` → `SandboxedWorktree`; `(Worktree, Some(DockerSandboxes))` → `SandboxCopy { repository: repo.path }` (shown with `Path::display`); otherwise as today.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/brief.rs`, beside `first_message_golden`, over its `fixture()` and a helper `deps()` this task adds returning `first_message_golden`'s one `DepSummary` (`auth-core`), and its `idea_intent(folder, package)` with `idea(false, false, false)`:
  ```rust
  #[test]
  fn a_sandboxed_worktree_agent_is_told_to_commit_and_not_to_push_or_fetch() {
      let b = compose(&fixture(), &deps(), Place::SandboxedWorktree);
      assert_eq!(b.system_append, format!("Work only in this worktree. Satisfy every acceptance criterion in the intent you are given. {SANDBOX_SENTENCE}"));
      assert!(!b.system_append.contains("open the pull request when"));
      assert!(b.first_message.contains(DEPENDENCIES_IN_SANDBOX) && !b.first_message.contains("fetch it and rebase"));
  }
  #[test]
  fn a_sandboxed_folder_agent_keeps_its_folder_s_words_and_is_never_told_to_commit() {
      let b = compose(&fixture(), &deps(), Place::SandboxedFolder);
      assert_eq!(b.system_append, format!("{PLAIN_SYSTEM_APPEND} {SANDBOX_REFUSALS}"));
      assert!(!b.system_append.contains("Commit your work"));
      assert!(b.first_message.contains(DEPENDENCIES_IN_PLACE));
  }
  #[test]
  fn a_docker_sandboxes_worktree_agent_is_told_where_its_copy_is() {
      let b = compose(&fixture(), &deps(), Place::SandboxCopy { repository: "/path/to/alpha".into() });
      assert!(b.system_append.starts_with("Work only in this folder, /path/to/alpha (in its sandbox), a copy of the repository made for you. Your branch is copied back to the owner's computer after each turn."));
      assert!(b.system_append.ends_with(SANDBOX_SENTENCE));
      assert!(b.first_message.contains(DEPENDENCIES_IN_SANDBOX));
  }
  #[test]
  fn a_sandboxed_idea_agent_keeps_the_idea_s_words() {
      let b = compose(&idea_intent("ideas/alpha", idea(false, false, false)), &deps(), Place::SandboxedWorktree);
      assert_eq!(b.system_append, format!("{IDEA_SYSTEM_APPEND} {SANDBOX_REFUSALS}"));
  }
  #[test]
  fn the_sandbox_sentences_are_the_designs() {
      assert_eq!(SANDBOX_SENTENCE, "You run in a sandbox: some commands and hosts are refused. When one is, say so and go on another way; do not retry it. Commit your work on the current branch. Do not push and do not open a pull request: the owner does that from their computer.");
      assert!(SANDBOX_SENTENCE.starts_with(SANDBOX_REFUSALS));
      assert_eq!(DEPENDENCIES_IN_SANDBOX, "Do not fetch or pull: this sandbox has no credential for the remote. Your branch started from the repository as it was on the owner's computer when you were made, so the work of these dependencies is here only if it was there then. If it is not, say so.");
  }
  ```
  In `crates/server/tests/sandboxed_agents.rs`: `an_intent_s_sandboxed_agent_gets_the_sandbox_s_brief` — under a `strands_box` default, the intent's agent row's system-prompt append (as `create_agent_with_saves_branch_intent_and_append` reads one) ends with `SANDBOX_SENTENCE`.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test brief`, `--test sandboxed_agents brief`: FAIL.

- [ ] **Step 3: Implement** the variants, the constants and `sandbox_copy_opening`, `DEPENDENCIES_IN_PLACE`'s `pub`, `compose`'s two matches, `launch_agent`'s mapping. `Place` is no longer `Copy`: `compose` takes it by value as today; its one caller builds it once.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `--test intents`, `nice -n 10 cargo test -p smithagents-server --test vocabulary`, `cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit** — `feat(server): a sandboxed agent's brief: refused commands, commit, never push or fetch`.

---

## Self-review

- **Coverage of the design's item 1.** `[provides.isolation]` and its rules (Task 1); the category word, the honouring, the installed refusal (Task 6); the guard, the machine reading and `sandboxes` (Tasks 4, 7); `SandboxSettings` with its routes and refusals (Task 2); the agent's `sandbox`, the migration, the protocol number, contractgen and the golden agents (Tasks 2, 3); the seam and `TurnPlace::Sandboxed` (Task 5); the route table and held-back names (Task 4); the record's store, retention and two routes (Task 10), its cap and mask (Task 11, with its caller); the creation and turn refusals, the 400, the default not taken by a container agent, intents' start errors (Tasks 8, 9, 11); the brief (Task 12). A test adapter stands in for every tool (Task 5).
- **Left to plans 2, 3 and 4, by the design's split:** the two embedded manifests, `--box-bin`/`--sbx-bin` and `WRAPPER_FLAGS`, `BOX_ENV_ALLOWLIST`/`SBX_ENV_ALLOWLIST`, each tool's check, profile or sandbox, stderr sorter, stop and record reader, the sweeps, Docker Sandboxes' `works_on_host()` rules (close's ask, the folder claim, the per-repository lock, the branch made here), the warnings, the record's sentences built from `records`, and every app view.
- **Types across tasks.** `SandboxKind`, `AgentSandbox`, `SandboxChoice`, `SandboxState`, `SandboxStatus`, `RecordState`, `RecordSummary` (core); `RouteTable` (Task 4) in `SandboxRun` (Task 5); `AdapterWords` (Task 5) in `ManagerConfig` (Task 6); `IsolationProvider` (Task 6) in `ReadySandbox` (Task 7); `SandboxRefusal`/`SandboxCode` (Task 5) in `ServiceError::Sandbox` (Task 8); `ToolRecord` (Task 5) read by `keep`, written in Task 11 with its caller `after_sandboxed_turn`, into Task 10's store.
- **Proportion.** Interfaces and assertions only; no function body beyond the exact texts the design fixes.
