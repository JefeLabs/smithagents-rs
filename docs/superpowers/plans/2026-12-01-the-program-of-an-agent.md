# The Program of an Agent: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-03.** All twelve tasks are built, each reviewed on its own, and the branch (with "the programs' status") was reviewed whole in two parts: no Critical finding. The fix wave made an agent's environment resolve only the names its own program may be given (another program's unresolvable variable no longer refuses it, and its secret command never runs), and corrected the guide. What differs from the tasks as written: an older app's PUT of the agent defaults keeps each program's settings (decision 119, in place of this plan's Decision 10); the trust rule is decision 117's narrow one; a stored model that is not a model name warns once and reads as absent.

**Goal:** The agent program becomes something an agent has (`AgentProgram`), Claude Code's harness moves behind one seam (`Programs`) with no change of its command line, its parser or its events, and every run of a program runs the file that program's status found, with that program's own sign-in rule, its binding's fixed variables, the runtime's model and effort, and nothing that makes mise install.

**Architecture:** The core crate gains the program, the effort, the agent defaults per program and the sign-in rules as data; a migration gives agents and intents their program. The plugin manager checks a plugin's commands once at a time and keeps one answer that every reader joins. A new module `crate::programs` derives a program's state from its agent provider's plugin and that one answer, and answers the one question every run asks, "which file, or why not" (`ProgramService::runnable`). The process code of `claude.rs` moves into a shared runner (`harness/run.rs`); `Programs`, the daemon's harness, asks `runnable` for each run and hands the request to the adapter of its program, of which this plan builds Claude Code's alone (agy and Codex are `unsupported`).

**Tech Stack:** Rust stable, edition 2021; tokio, serde, sqlx (SQLite), axum, thiserror, tracing; `semver` (already a Cargo workspace dependency in `Cargo.lock`, newly named by the server crate). No new crate.

**Spec:** `docs/superpowers/specs/2026-11-29-agent-programs-design.md`. This plan is the first half of its "Suggested split into plans", item 3; the second half is `docs/superpowers/plans/2026-12-01-the-programs-status.md`. Read: "The program of an agent", "The seam", "Where a program must be", "Sign-in per program", "The agent's environment per program", "Every sentence the daemon writes", "How it is tested", "Compatibility" and "Calls made for the owner". Context: `docs/superpowers/plans/2026-11-30-agent-providers.md` (its status note, Global Constraints and Decisions) and `docs/superpowers/plans/2026-11-30-mise-when-missing.md` (its status note and both rulings blocks), both built.

## Scope

In this plan: `AgentProgram`, `Effort`, `ProgramDefaults`, `ProgramSettings`, `AgentDefaults`' `program` and `programs`, `Agent.program`, `Intent.program` (stored, on the wire, set by nothing yet); migration `0010`; `invalid_model`; one check of a plugin's commands at a time and one store for its answer; the tripwire only for a real look-up; the shared runner; the sign-in rules read from the agent providers' manifests, each program's sign-in variables kept to its own agents, the binding's `fixed_env` and `MISE_NOT_FOUND_AUTO_INSTALL=false` on every agent process; the program's state (`turned_off`, `unsupported`, `missing`, `too_old`, `unknown_version`, `ok`) derived from its plugin's, and `ProgramService::runnable`, the one function that names the file a run runs; `Programs` with Claude Code's adapter behind it; model and effort through to Claude Code; the polish passes under the default program, their sentences and the prompt's opening; the places Claude Code's installers put `claude`, each found and run; the guide's first part; the Codex provider's version check given `CODEX_HOME=/dev/null/codex`.

Not in this plan (the second half, `…-the-programs-status.md`): `GET /v1/programs`, `POST /v1/programs/check`, `programs_updated`, `installable`, git's line, the check at the daemon's start, a message or New agent refused before anything is kept (409 `program_unavailable`), `POST /v1/agents`' `program`, `PUT /v1/intents/{id}/program`, an intent's start refused before anything is made, `PROTOCOL`, the client's calls. Later plans of the design: the program hold and `signed_out` (plan 4), agy (plan 5), the app (plan 6), Codex (plan 7).

After this plan, `main` runs every agent turn and polish pass through the seam; a program that is not usable fails the turn (`Agent process failed: <sentence>`, the agent `Dead`, as a program that could not be started does today) or the pass (`polish pass N could not start: <sentence>`), with the design's sentences. What a person sees change is listed under "What changes for a person".

**Until plan 6 the app has no Install and no Check again in Settings, Agent defaults.** The sentences that point there stay as the design gives them (plan 6 builds those places). Until then the controls are the API's: `POST /v1/plugins/{id}/commands/{name}/install` (built), and `POST /v1/programs/check` from the second half; after this plan alone, a program installed by hand is found at the next message once its refusal is 10 seconds old (Decision 5). The guide's "Not built yet" says so (Task 12).

## What changes for a person

1. **A `claude` older than its manifest's `min_version` (2.1.331) no longer runs.** A turn fails with `Agent process failed: Claude Code 2.1.330 is older than 2.1.331, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.` (the version found and the one needed), and a polish pass with `polish pass N could not start: ` and the same sentence (Task 8; the guide says so, Task 12).
2. **How `claude` is found changes**, as the design's "Compatibility" says: with no `--claude-bin`, the first `claude` the plugin host's lookup keeps in `PATH`, mise's shims, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`, where today it is the first `claude` on `PATH`, whatever it is. Every place Claude Code's own installers put it is found (Task 2). A relative `--claude-bin` runs the file made absolute against the daemon's working directory at its start, where today it is resolved from each agent's folder; a bare-name flag (`--claude-bin claude-dev`) is looked up by the plugin host's lookup and its trust rule, where today it is looked up on `PATH` alone (Decision 6).
3. **Turning the `claude-code` plugin off stops Claude Code's turns**: `Agent process failed: Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` Today disabling it changes nothing for turns.
4. **A daemon under the program guard** (`SMITHAGENTS_NO_PROGRAM_LOOKUP=1`, every program cargo runs) with no `--claude-bin` fails a turn with the program's own sentence (Decision 3), where today it fails with `Agents do not run here: …`.
5. **The polish passes' failures name the program**: `polish pass N could not start Claude Code; check that it is installed, then retry` and `polish pass N failed in Claude Code; retry`, where today they say `the claude CLI`. The polish prompt's opening no longer names Claude Code's tools.
6. **An agent's process is given `MISE_NOT_FOUND_AUTO_INSTALL=false`**: a `claude` that is a mise shim whose pinned version is not installed fails, where today it begins an install nobody asked for (the coordinator's decision 109).
7. **A variable of `[agent_env]` that is another program's sign-in or folder variable no longer reaches Claude Code's agents**: `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN`, `CODEX_HOME`, `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL` and `AGY_ADC_AUTH` (the names the three built-in manifests declare). A person whose `[agent_env]` gives agents `OPENAI_API_KEY` for a tool the agent runs loses it at this merge, with no sentence anywhere; the design asks for it ("The agent's environment per program"). The same variable inherited from the daemon's own environment still reaches every agent (Task 7; the guide's "Each program's sign-in" names the eight).
8. **A `claude` that is not found fails with another text**: `Agent process failed: Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.`, where today it is `Agent process failed: failed to spawn harness process: No such file or directory (os error 2)`. That is also what a `claude` that is only a shell alias or function gets (found today by nothing, and by nothing after). The Install and the Check again it names are not in the app until plan 6 (Scope).
9. **The trust rule passes over what `PATH` alone ran** (the design's "Compatibility"): a relative `PATH` entry is dropped (it works today); a folder other users can write, or one its group can write that neither root nor the daemon's user owns, is skipped; a `claude` another user owns, or one other users can write, is refused, and **a later `claude` in the lookup's order runs instead**, a different file, with no sentence, or the program is missing. A `claude` only in a login shell's `PATH` (nvm, fnm, volta, asdf, a private npm prefix, `~/.bun/bin`) is found by a daemon the app starts from the Dock only where mise's shims, `/opt/homebrew/bin`, `/usr/local/bin` or `~/.local/bin` hold it, as today.
10. **The version is read from `/`, so a mise shim answers with its global version.** A repository that pins an older `claude` than the global one can be refused as too old although it would run there, and one whose global pin is too old is refused although the repository's own pin would run. Accepted as a cost: "too old" is what the check found (Task 8; the guide's "Where a program is found" says it in one sentence). No warning mode.
11. **A turn's start may run `claude --version` first**: whenever the last answer is more than 60 seconds old (10 seconds after a refusal), the turn waits for one check, at most 10 seconds (the agent reads `Working` meanwhile); a `--version` that hangs costs each such start its 10 seconds. The design checks "before it refuses"; this plan checks before it runs too, so that the file run is the file found (Decision 5).
12. **A `claude` removed while its answer is at most 60 seconds old** fails the turn as today (`Agent process failed: failed to spawn harness process: No such file or directory (os error 2)`), and its state reads `ok` until the answer ages out. Not a regression; the second half's `found_nothing` checks again at once.
13. **A polish pass refused for its program writes the program's name and the class to the daemon's log, never the sentence** (`polish pass failed: Claude Code cannot run here`): the sentence can name a flag's file, and reaches the intent only (Task 10).
14. **`PUT /v1/settings/agent-defaults` refuses a model that is not a model name** (400 `invalid_model`) and stores `program` and `programs`. A stored `program` this build cannot run (`"codex"`, `"agy"`) is accepted: every polish pass of that runtime then fails with `polish pass N could not start: This daemon cannot run Codex yet.` while new agents are still Claude Code's, until that program's plan. No app sets it before plan 6 (Decisions 10 and 13).
15. **A daemon from before this plan cannot open a database this one has opened**: the migration `0010` is one it does not have, and it refuses the file, as after every migration. Copy the database first if going back matters (the guide says so).

## Global Constraints

**Ruled while the plan was built (they win over any sentence below that differs):**
- **A model reaches a program's command line only if `is_model_name` says it is one** (ruled after Task 4's review): a model stored before Task 4 checked it can be any text, so wherever a turn or a polish pass reads a model (the request's, or the agent defaults' `programs`), one that is not a model name is treated as NO model and logged by its kind only (never its value); the harness that builds `--model` also refuses to pass one that is not (defence in depth). The task that first reads the defaults' model for a run owns the read guard; the task that touches the harness's `--model` owns the second, each with a test.
- **The read and the write of a PUT of the agent defaults are one step** (ruled after Task 4's review): an async lock around the read of what is stored and the write, so two saves at once never lose one's settings (decision 119).
- **The guide (Task 12) says**: an older app's save keeps each program's settings (decision 119); `"programs": null` is refused, leave the member out to keep it; a database edited by hand with an unknown program word stops every list of agents.


- **A real run of `claude`, `agy` or `codex` spends the owner's money. No test, no task step, no implementer and no reviewer ever runs one, also not with `--version`**, nor a real `mise`, `node`, `npm` or `gh` (this computer has all of them installed and signed in). Stand-ins only: `crates/server/tests/bin/fake-claude` (with `--version` alone it prints `FAKE_CLAUDE_VERSION`, or exits 1 when that is unset, and records nothing), shell scripts a test writes into its own temporary folder, and a path in the test's own folder that nothing makes. Every finder a test builds is `CommandFinder::new(vec![<the test's folders>])`, never `CommandFinder::default()`. **Every test start of a daemon goes through the tree's helpers** (`tools/test-support`'s `local_daemon` and `no_agy_or_codex`, `daemon_process.rs`'s `Daemon::spawn` and `spawn_in_env`), which pass the stand-in flags and both guard switches; no implementer starts a daemon by hand. **Nobody removes a stand-in flag or clears a guard's variable to "prove" a tripwire**: a tripwire is proved by breaking something that cannot reach a real program (the coordinator's decisions 101 and 105), as `crates/client/tests/plugins.rs` plants a log line.
- **Nothing that runs today stops running, except a `claude` older than its `min_version`** (item 1 above, the design's "too old"). Every existing test that passes `--claude-bin` runs unchanged. Claude Code's command lines, its parser and its events are byte for byte what they are: Task 1 pins them before Task 6 moves anything, and no later task changes those pins. Each task names under "Leaves as built" the behaviour it must leave and the test that holds it.
- **The migration** adds and never rewrites: `0010_agent_programs.sql`, the next free number after the plugin-actions plan's `0009` (the coordinator sets it again at the merge if the order differs). An older database opens; a row made before it reads as Claude Code (agents) and as no program (intents). **A migration file is never edited after its task's commit**: a later change is another file. No test and no feature-branch build opens the owner's real home.
- **The daemon's log** never holds a secret's value, text from `secrets.toml`, a prompt, or an agent's environment. What it says of a program is its name, its state and the path the check found (the path only where the built log already names one; no new line here names a path). **A program that is not usable is logged by its program's name and its class only, never with its sentence** (the sentence of a flag's missing file names that file): `PassFailure::logged` and every other place that logs an error holding `HarnessError::ProgramUnavailable` (Task 10). The unknown-version warning names the program and its plugin, never a path.
- **Sentences** a person reads are quoted from the design's "Every sentence the daemon writes", exactly (table below); the three this plan adds or changes are under "Decisions made while planning" (the guard's, Decision 3; `invalid_model`'s "ASCII", Decision 11; the by-hand sentence with no `install_url`, Decision 16). `PROGRAM` is `AgentProgram::name()` (equal to its plugin's `name`), `COMMAND` the name looked up, `FLAG` the flag as typed (`--claude-bin`), `PATH` the file a flag gave, `PLUGIN_ID` the provider's plugin id, `N` the pass.

  | Case | Text |
  | --- | --- |
  | missing, looked up by name, installable | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.` |
  | missing, looked up by name, no mise package | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it there by hand (INSTALL_URL), then Check again in Settings, Agent defaults.` |
  | missing, a path given | `PROGRAM is not installed on this runtime: nothing can run at PATH, which the daemon was given with FLAG. Install it there, then Check again in Settings, Agent defaults.` |
  | missing, never looked up (the guard) | Decision 3 |
  | version unreadable (`unknown_version`: it runs; logged once at `warn`) | `PROGRAM did not say its version; SmithAgents runs it anyway.` |
  | too old | `PROGRAM VERSION is older than MINIMUM, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.` |
  | unsupported | `This daemon cannot run PROGRAM yet.` |
  | turned off: a message (a turn) | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` |
  | turned off: an intent's start | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled). The intent starts once the plugin is turned on.` |
  | turned off: a polish pass | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled).` |
  | turned off: New agent | `PROGRAM is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.` |
  | a polish pass cannot start it (`HarnessError::Spawn`) | `polish pass N could not start PROGRAM; check that it is installed, then retry` |
  | a polish pass failed in it (`HarnessError::Failed`) | `polish pass N failed in PROGRAM; retry` |
  | a polish pass under a program that is not usable | `polish pass N could not start: ` then the program's sentence (the polish form for `turned_off`) |
  | 400 `invalid_model` | `A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.` (Decision 11) |
  | the polish prompt's opening (its `ROLE`) | `You are helping turn a rough request into a precise, reviewable work item for a coding agent. You may read the repository with read-only tools; you cannot change anything.` |

- **Words.** SmithAgents. A **Workspace** is made in the app and never "runs on", "is on" or "moves to" a machine; where agents run is a **runtime**; a daemon is never a runtime (two vocabulary tests read the daemon's sentences, the app and the guides). An **agent program** is Claude Code, agy or Codex; an **agent provider** a plugin that declares `[provides.agent]`; an **adapter** the daemon's own code that runs one program (in the code, its harness).
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names in anything committed; paths in docs and tests are `/path/to/...` or a `TempDir`; made-up values look made up (`example-model`, `A1_RULE_KEY`, `given-5ecret`).
- Agents that build this never install system software and never run a global `rustup update`. `unsafe_code` is forbidden. The server crate's `Cargo.toml` gains `semver.workspace = true` (Task 8; `Cargo.lock`'s entry for the server crate gains the line `semver`, and nothing else in it changes), already a Cargo workspace dependency in `Cargo.lock`, so nothing is downloaded.
- **No change of `smithagents_core::PROTOCOL`** in this plan: `Agent.program`, `Intent.program` and `AgentDefaults`' two members are fields an older client ignores, and nothing sets a program but a `PUT` of the agent defaults. The part's one raise comes with the routes of `…-the-programs-status.md`.
- **Shared files.** The plugin-actions plan (`feat/plugin-actions`, which merges into `main` before this plan's first task; `main` is `8261e0b` today) edits `crates/server/src/plugins/manager.rs` (and `manager/actions*.rs`, `manager/commands.rs`, `manager/status.rs`), `crates/server/src/api.rs`, the client's `api.rs`, `crates/plugin-host/src/{commands,secrets,services}.rs`, `crates/server/src/bin/smithagentsd.rs`, `crates/core/src/{lib,event,plugin}.rs`, `crates/server/src/store.rs`, `crates/server/Cargo.toml` and `docs/plugins.md`. Every edit here to one of those files is an addition in place, at the place a step names (a function, never a line number), or a change inside a function that plan does not touch; nothing is reordered, renamed or reformatted there. In particular `manager/commands.rs`' `check_now` keeps its name, its parameters and its answer (`Vec<MissingCommand>`): the plugin-actions plan makes it `pub(super)` and calls it from `manager/actions/command.rs`. When another build merges into `main` while this plan is built, `main` is merged into the branch between tasks.
- **Exact names:** `smithagents_core::agent::{AgentProgram, Effort, is_model_name, INVALID_MODEL}`; `AgentProgram::{ALL, name, adapter, from_adapter}`; `Effort::word`; `Agent::program`; `smithagents_core::intent::{ProgramDefaults, ProgramSettings}`, `ProgramSettings::of`, `AgentDefaults::{program, programs}`, `Intent::program`; `smithagents_core::secrets::{ProgramSignIn, SignInRules}`, `ProgramSignIn::{from_rule, assigns}`, `SignInRules::{new, rule, program_of}`; `crate::child_env::{agent_process_env, set_agent_env, set_agent_env_from, NO_MISE_INSTALL_ON_RUN}` (equal to `smithagents_plugin_host::NO_AUTO_INSTALL`); `IntentError::InvalidModel` (`invalid_model`); `CreateAgentOptions::program`; `smithagents_server::plugins::CommandsChecked`, `PluginManager::{checked_commands, held_commands, finder}`, `PluginsView::disabled`; `manager::commands::{check_env, CODEX_CHECK_HOME}`; `crate::harness::run` (`command`, `spawn`, `RunParser`, `turn_events`, `run_to_end`, `Ended`, `STDERR_TAIL`, `tail_of`, `keep_line`, `folder_is_missing`); `smithagents_server::programs::{ProgramService, ProgramRun, Unusable, MissingWhy, USABLE_FOR, REFUSES_FOR, flag_of, can_run, unknown_version_sentence}` and, private to that module, `ProgramService::derive` and `Derived`; `AgentProvider::{program, command, fixed_env, default_model, sign_in}`; `smithagents_server::harness::programs::Programs`, `Programs::{new, connect}`; `ClaudeCodeHarness::{new, from_run}` and its fields `bin`, `version`, `rules`, `fixed_env`; `HarnessError::ProgramUnavailable`; `TurnRequest::{program, effort}`, `StructuredRequest::{program, effort}`; the migration `0010_agent_programs.sql`; the wire words `claude_code`, `agy`, `codex`, `low`, `medium`, `high`, `xhigh`, `max`.
- **Limits:** a model is 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, not starting with `-` (`AgentRole::is_model_name`, built); an answer of a check is used for a program that is usable while it is at most 60 seconds old (`USABLE_FOR`), and a program is refused only on an answer at most 10 seconds old (`REFUSES_FOR`), else it is checked again first; a check's `--version` runs from `/` for at most 10 seconds and reads at most 64 KiB (the plugin host's, built); the Codex provider's check is given `CODEX_HOME=/dev/null/codex` (Task 5).
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` (exit 75): run the same command again at once. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. A failing test is a real failure until shown otherwise; three unclean runs in a row, stop and report BLOCKED.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the co-author trailer your own session's instructions give. Never push, merge, amend, force, `git reset --hard` or `git stash` in any form.

## Decisions made while planning

The code is `main` after the mise plan (`8261e0b`), with the plugin-actions plan (`feat/plugin-actions`) merged into it before this plan's first task. Where the design and the code differ, the code wins.

1. **Two plans, not one.** The design's item 3 held at least fifteen tasks a reviewer could each accept alone. The cut: this plan builds the seam and runs everything through it; the second (`…-the-programs-status.md`) adds what a client reads and what is refused before anything is kept. `main` is whole after this one: a program that is not usable fails a turn or a pass with its sentence, as a program that cannot start fails one today.
2. **The daemon's sign-in rules get names of their own: `ProgramSignIn` (owned, with its program) in a `SignInRules`.** The design gives `SignInRule` owned lists, but `SignInRule` and `CLAUDE_CODE_SIGN_IN` are `const` data the app reads too (`crates/app/src/secrets_vm.rs`, `SIGN_IN_RULES`, for its Secrets sentence) and cannot hold a `Vec`. So both stay, as the app's copy, and the built test that holds Claude Code's manifest list equal to `CLAUDE_CODE_SIGN_IN_VARIABLES`, in its order (`crates/server/tests/agent_providers.rs`), stays too (the brief's point 7: "keeps the test that pins them equal"). The daemon reads its rules from the manifests only (Task 8). Where the sign-in design and plans 4 and 5 say `SignInRule` for the daemon's rule, the code here says `ProgramSignIn`, and `SignInRules::rule` answers `&ProgramSignIn`; the guide says so (Task 12). Cost if wrong: one more type; the app's list must grow by hand when plan 6 shows agy's and Codex's rules.
3. **Under the program guard and with no flag, a program is `missing`, with a sentence of its own** (the brief's point 1; the model is the mise plan's `mise_missing` under its switch): `PROGRAM does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no FLAG (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run PROGRAM.` It never says "not installed". Nothing is looked up and nothing runs: `runnable` answers it before any check. It replaces `HarnessError::NoAgentProgram` and `NoProgramHarness`, whose sentence named Claude Code's flag alone. `GUARD_NOTICE`, logged once at the start, is unchanged. Cost if wrong: one sentence.
4. **The trust rule gains one case, a file its group can write, kept when root or the daemon's user owns it** (as a folder its group can write already is), so that an npm under a `umask` of 002 that leaves the package's script `0775` in a `0775` folder is found (the design's own example; Task 2). Measured on this computer, metadata only: Claude Code's native installer gives `~/.local/bin` `0755` and `claude` a link to a `0755` file in `~/.local/share/claude/versions`; Homebrew's `bin` folders are `0775`, owned by the user; an npm global link points to a `0755` script under a `umask` of 022. All of them pass today; the `umask` 002 case does not. Cost: on a machine whose files are group-writable with a shared group (a `umask` of 002 on macOS, where the group is `staff`), another member of that group could change such a program between a check and a run; the folder rule already accepts that for folders, and the guide says it. **Ruled: the wide form, as written here** (the narrow form, kept only when its folder is also group-writable, either refuses the native installer's file under a `umask` of 002 in an older `0755` folder or needs a rule that follows links, which the other machine's script cannot mirror). **Its reach is every command the plugin host runs**, `gh` and a secrets provider's command (which runs with secrets) included, not `claude` alone; the guide names the reach and the shared-group case. **Coupled with the branch `feat/remote-runtimes`**: its machine check applies the finder's rule on the other machine (`crates/client/src/remote/scripts.rs`), and its test `the_tools_places_are_the_finders_in_its_order` reads `crates/plugin-host/src/commands.rs` as text. Task 2 changes exactly four places of that file and keeps every pinned first line and mark but one; the branch that merges second makes two edits, named in Task 2.
5. **One store, and how fresh an answer must be.** The answer of the last check of a plugin's commands is held in the manager (its `Live.command_checks`), with each command's state and when it ended. A status read and `runnable` for a usable program use it while it is at most 60 seconds old; `runnable` refuses a program only on an answer at most 10 seconds old, else it checks again first (so a program installed by hand runs at the next message, with no Check again). A reader that needs a check while one of the same plugin runs waits for that one; `forget` (an install, enabling, `sync_now`, new settings) lets the next reader start a fresh one. `PluginManager::command_state` stays a fresh check that neither reads nor stores the answer: its one caller is the feedback plugin's `gh`, checked before a submission, which must not trust a minute-old answer. What a reader sees while the first check runs: it waits for it (the second plan's `GET /v1/programs` never waits and says `unchecked`). **Costs, accepted:** a turn's start waits for a check that runs, at most its 10 seconds, whenever the answer is over 60 seconds old (the design checks only before it refuses; here the check also names the file the run runs), and a `--version` that hangs costs every such start 10 seconds; a program removed inside the 60 seconds fails the turn at its spawn, with the built text, while its state still reads `ok` (the second plan's `found_nothing` checks again).
6. **The harness runs the file the check found, also for a flag.** A flag's file is made absolute against the daemon's working directory at its start (built); the harness now runs that absolute file, where today a relative `--claude-bin` is resolved from each agent's folder. A bare-name flag (`--claude-bin claude-dev`) is looked up by the plugin host's lookup and its trust rule, where today it is looked up on `PATH` alone. Every test passes an absolute path. Cost if wrong: a person who relied on a relative flag meaning "in each agent's folder" (none is known).
7. **A version check that hangs for 10 seconds or prints more than 64 KiB is `unknown_version`** (the inputs' point 10): it runs, with its warning. The design's call 8 stands: a version line can change without notice, and that must never stop every agent.
8. **The tripwire logs only a real look-up** (the brief's point 5): `note_lookup` logs `AGENT_COMMAND_LOOKED_UP` only when the finder looks the command up (`CommandFinder::looks_up`), so a name the guard denies, which nothing looks up, logs nothing. It stays at `info`, once per provider per run (the inputs' point 13): three lines after a person's start, which say what is true.
9. **`AgentProvider`'s fields become private**, read through `program`, `command`, `fixed_env`, `default_model` and `sign_in` (the inputs' point 9), and `ADAPTERS` goes: an adapter is "had" when `AgentProgram::from_adapter` knows it (the inputs' point 7). Whether this build can run it is `programs::can_run`, Claude Code alone here.
10. **A `PUT` of the agent defaults replaces the record whole, as built**: a body without `program` or `programs` sets the default program to Claude Code and every model and effort to the program's own. The app keeps them (`..stored` in both places it builds a record), and no app sets them before plan 6. An app from before this plan sends `{queue_limit, limits}` alone and so resets `program` and every model and effort; nothing can have set them before plan 6, and the guide says it in one sentence (Task 12).
11. **`invalid_model`'s sentence says "ASCII letters"**, as the agent-providers plan's Decision 16 asked: the rule is `AgentRole::is_model_name`, which accepts ASCII only.
12. **`Intent.program` is always on the wire** (`null` for the default program), and `Agent.program` always (`"claude_code"`), each `#[serde(default)]` for a record without it.
13. **The polish passes run under the runtime's default program, read when each pass starts** (`AgentDefaults::program`), with its model and effort from `programs`; `SMITHAGENTS_POLISH_MODEL` wins for Claude Code only. Under agy or Codex, `unsupported` refuses the pass with its sentence; whether another program may polish instead is not built. **A `PUT` with `program: "codex"` or `"agy"` is accepted and stored** (ruled: no refusal, which plan 5 would reverse): every polish pass of that runtime then fails with its sentence, while new agents are still Claude Code's (`CreateAgentOptions::default()`), until that program's plan; a person reaches it through the API only, and the guide says it (Task 12).
14. **The daemon connects the program status to its harness after the plugins start** (`Programs::connect`), as it connects the agent's environment (`set_agent_env`), so `smithagentsd.rs`' `run` is not reordered. Nothing can run before: the scheduler and the routes start after it. A run before it would answer `unsupported`'s sentence.
15. **The runner keeps Claude Code's own words**: every message and log line of `claude.rs` that says `claude` (`claude exited with …`, `could not read claude's output: …`, `skipping unparsable claude line: …`) takes the adapter's word, `claude` for Claude Code, so each is byte for byte what it is.
16. **A command with no `install_url` and no mise package** gets the by-hand sentence without its parenthesis: `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it there by hand, then Check again in Settings, Agent defaults.` Each built-in provider has an `install_url`, so this reads only for a provider a later build adds.
17. **The events' pin is the parser's**: a turn's events equal, in order, what `parse_events` gives for each line of the fixture. The parser does not move and keeps its own tests; the pin holds the runner to passing each line through it unchanged, adding nothing.
18. **`HarnessError::ProgramTooOld` stays**, though a `claude` older than 2.1.259 can no longer run (its minimum is 2.1.331): the structured run still tells "older" from "lacks the option" by the version, now its status's.
19. **git's own runs are not changed**: `git::is_installed` and `program_version` run `git --version` as built (from `/`, the daemon's environment). git's line in the program status, through the plugin host's check, is the second plan's.
20. **Five of the sixteen seams are decided "not in this plan":** 5 (`run_command` and `run_command_status` note no look-up: nothing here runs a provider's program through them); the second half of 8 (a built-in folder provider whose runtime failed to load still claims its adapter: Decision 21 gives it a sentence); 11 (the check's environment is not agy's own folder: agy is plan 5); 14 (the app's 3 seconds for the plugin list at connect, `GET /v1/tools`: the second plan's start check and plan 6); 16 (the two test starts that clear the environment: no change, they pass `--claude-bin`).
21. **"Turned off" is said only of a plugin that is disabled.** `PluginsView::commands_usable` is false also for a plugin that failed to load or was stopped and for a manager shutting down, and the turned-off sentence says "is disabled" and "Turn the plugin on". So `runnable` asks a second, new read, `PluginsView::disabled(id)` (true only for a known plugin whose `enabled` is false): commands that may not run and a disabled plugin is `turned_off`; commands that may not run and a plugin that is enabled is `unsupported`, `This daemon cannot run PROGRAM yet.` Cost: a provider that failed to load reads as one this daemon cannot run, with no word of why; the plugin's own status says why.
22. **The Codex provider's version check is given `CODEX_HOME=/dev/null/codex`** (the coordinator's ruling 3, measured on Linux and macOS: with it `codex --version` writes nothing, exits 0 and prints its version; without it every check writes a folder under the home's `.codex/tmp`, which every plugin list does today on a machine that has Codex). It is a setting of the check only, never of a run, held daemon-side for a provider whose binding names the adapter `codex` (`manager::commands::check_env`), beside the binding's `fixed_env` and the plugin host's `CHECK_ENV`; it is not in the manifest's contract and not in `fixed_env` (the manifest rule refuses a sign-in name there, and `CODEX_HOME` is Codex's folder variable). Task 5 owns it.
23. **The version is read from `/`**, as every check is (built): a mise shim answers with its global version, whatever a repository pins (item 10 of "What changes for a person"). Ruled: accepted and said; no warning mode.
24. **`derive` and the unknown-version sentence are this plan's** (Task 8): `fn derive(&self, program, held) -> Derived`, private to `programs.rs`, is the one place a held answer becomes a state, and `pub fn unknown_version_sentence(program) -> String` the one place that sentence is written; `runnable` uses both and the second plan's `status` consumes them, so the two cannot drift.

**Ruled after the pre-flight scans (2026-12-01)** (the coordinator's rulings on the scan of this plan and of the second; they are applied in the text above and in the tasks):
- **Twelve tasks, not ten:** Task 3 became 3 (the types, the columns, the literals) and 4 (the model's validation, `ADAPTERS`); Task 8 became 9 (the requests, the harness's fields, `--effort`, the tools, `ROLE`) and 10 (`Programs`, the error, the daemon's wiring, the guard's sentence). Each was two reviews in one.
- **The guard's test asserts a line of its own** (a made-up provider's id), never that a line is absent from the test binary's one log, which every other test writes to; the unknown-version warning is counted by its plugin's id for the same reason.
- **The trust rule: the wide form**, with the four lines Task 2 changes and the two edits on `feat/remote-runtimes` named; the guide names the reach and the shared-group case.
- **`CODEX_HOME=/dev/null/codex` on the Codex provider's check** (Task 5, Decision 22): without it every plugin list writes under the home's `.codex`.
- **"What changes for a person" gained items 7 to 15**: each is something a person can meet at this merge that the list did not say.
- **A program that is not usable is logged by class only**: its sentence can name a flag's file.
- **The runner's three names are imported from `harness::run`** by `secrets/mask.rs`: the re-export through `claude` left two imports unused outside tests, which the full check refuses.
- **`derive` and `unknown_version_sentence` are produced here** (Task 8) for the second plan's status.
- **`program: "codex"` or `"agy"` in the agent defaults is stored, not refused**; the guide says what follows.
- **A mise shim's version is the global one**: accepted and said.
- **One check at a time also after its owner gave up**: the readers left decide again under the lock, so one of them checks and the others join it; `until_runs` gives up after a deadline; `note_lookup` asks `looks_up` before it spends its once-flag; an install stores the answer of the check it ran.
- **Smaller ones:** the pins of `AgentDefaults`' exact JSON are named (Task 3); no test's body is a comment; Task 1 also pins a turn's folder and standard input; the native installer's folders are set `0755`; `turned_off` is said only of a disabled plugin (Decision 21); the age of an answer is the manager's, never `checked_at` against a paused clock; the built assertions of "the claude CLI" and their files are named (Task 11); the guide's "What is built today" is rewritten (Task 12).

**Ruled after the plans were revised (2026-12-01, the coordinator):** a built test that makes an agent or
sends a message through a daemon started with no `--claude-bin` is given a stand-in `--claude-bin` and,
where it counts sequence numbers, a base read after the start's event (the second plan's Task 3; a test that
only reads is left as it is); between the first plan's Tasks 9 and 10 a refused option may read "lacks an
option" for one commit (no release falls between them); the first plan's Task 12 may correct one word of
the design ("ASCII"), a fact; `publish_if_changed` at the end of `status()` is kept (a read that finds a real
change announces it); the second plan's Task 1 stays one task.

## Review Focus

1. **A real program run, or looked up, by a test or under the guard.** Under `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` with no flag, `runnable` answers the guard's sentence and nothing of the computer runs or is looked up, for every program and every path a turn or a pass takes; a status read logs no tripwire line for a name the guard denies (Tasks 5, 8, 10: `under_the_guard_nothing_is_looked_up_or_run`, `a_name_the_guard_denies_logs_no_look_up`, `under_the_guard_a_turn_and_a_pass_run_nothing_and_say_why`, the daemon's `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn`). The Codex provider's check never writes under the home (Task 5: `the_codex_provider_s_check_is_given_a_codex_home_that_cannot_be_written`).
2. **What runs today.** Claude Code's two command lines, byte for byte, its events, and every place its installers put `claude`, found and run; every daemon test that passes `--claude-bin` (Tasks 1, 2, 10: `a_turn_s_command_line_is_what_it_was`, `a_structured_command_line_is_what_it_was`, `a_turn_gives_the_parser_s_events_of_each_line_in_order`, `a_turn_runs_in_its_folder_with_the_prompt_on_standard_input`, `claude_where_its_installers_put_it_is_found_and_run`, `the_seam_runs_the_file_the_check_found_with_the_pinned_command_line`).
3. **An agent's environment.** Another program's sign-in variable named in `[agent_env]` never reaches this program's agents; the binding's `fixed_env` wins over `[agent_env]`; `MISE_NOT_FOUND_AUTO_INSTALL=false` wins over both, for a turn and a structured run (Task 7: `each_program_s_assigned_sign_in_reaches_its_own_agents_only`, `the_daemon_s_own_variables_are_set_last`, `the_agent_program_is_told_that_mise_installs_nothing`).
4. **A program that is not usable.** Missing, a flag's file that is not there, too old, turned off, unsupported, guarded: each refuses with its exact sentence and runs nothing; a version that cannot be read runs, with one warning; a program installed by hand after a refusal runs once 10 seconds have passed; no refusal's sentence reaches the daemon's log (Tasks 8 and 10: `each_state_refuses_with_its_sentence`, `a_program_installed_after_a_refusal_runs_once_ten_seconds_have_passed`, `a_program_that_cannot_run_is_logged_by_class_and_never_with_its_sentence`).
5. **Two readers of one check.** A status read and `runnable` at once run one `--version`; when the caller of a check gives up, one of the readers left checks again and the others join it; an install's `forget` makes the next reader check again (Task 5: `two_readers_at_once_run_one_check`, `readers_left_alone_when_the_check_s_caller_gave_up_run_one_check_between_them`).

---

### Task 1: Claude Code's command lines and events, pinned

Nothing moves yet: this task only writes down, as tests, what Claude Code is run with and what its turn gives, so that every later task is held to it.

**Files:**
- Modify: `crates/server/src/harness/claude.rs` (`mod tests` only)
- Test: `crates/server/tests/claude_harness.rs` (two tests, one constant)

**Interfaces:**
- Consumes: `build_args(&TurnRequest) -> Vec<String>`, `build_structured_args(&StructuredRequest) -> Vec<String>` (private, in `claude.rs`), `smithagents_server::harness::claude_parser::parse_events(&str) -> Result<Vec<HarnessEvent>, ParseError>` (built); `claude_harness.rs`' `setup`, `req`, `collect`, `FIXTURE`, and fake-claude's `FAKE_CLAUDE_CWD_FILE` and `FAKE_CLAUDE_STDIN_FILE` (built).
- Produces: the pins `a_turn_s_command_line_is_what_it_was`, `a_structured_command_line_is_what_it_was` (in `claude.rs`), `a_turn_gives_the_parser_s_events_of_each_line_in_order` and `a_turn_runs_in_its_folder_with_the_prompt_on_standard_input` (in `claude_harness.rs`), which no later task's expected values may change. Later tasks change the helpers' struct literals (`turn`, `polish_like`, `structured`, `req`, `sreq` gain `program` and `effort` and lose `allowed_tools` in Task 9); the expected values stay.
- Leaves as built: everything; no line outside the two test modules changes.

- [ ] **Step 1: Write the tests.** In `claude.rs`' `mod tests`, beside the built `structured(model)` helper:

  ```rust
  fn turn(resume: Option<&str>, model: Option<&str>, append: Option<&str>) -> TurnRequest {
      TurnRequest {
          prompt: "p".into(),
          cwd: PathBuf::from("."),
          resume_session_id: resume.map(str::to_owned),
          model: model.map(str::to_owned),
          system_prompt_append: append.map(str::to_owned),
          env: AgentEnv::default(),
      }
  }

  /// A structured request as the polish passes make it.
  fn polish_like(model: Option<&str>, append: Option<&str>) -> StructuredRequest {
      let mut req = structured(model);
      req.allowed_tools = ["Read", "Grep", "Glob"].map(String::from).to_vec();
      req.system_prompt_append = append.map(str::to_owned);
      req
  }

  #[test]
  fn a_turn_s_command_line_is_what_it_was() {
      let plain = [
          "-p", "--output-format", "stream-json", "--verbose",
          "--include-partial-messages", "--dangerously-skip-permissions",
      ];
      assert_eq!(build_args(&turn(None, None, None)), plain);
      let mut full = plain.to_vec();
      full.extend(["--resume", "s-1", "--model", "opus", "--append-system-prompt", "be brief"]);
      assert_eq!(build_args(&turn(Some("s-1"), Some("opus"), Some("be brief"))), full);
  }

  #[test]
  fn a_structured_command_line_is_what_it_was() {
      let schema = serde_json::json!({"type": "object"}).to_string();
      let plain = [
          "-p", "--output-format", "json", "--json-schema", schema.as_str(),
          "--restricted", "--permission-mode", "dontAsk", "--permission-prompts", "none",
          "--settings", r#"{"permissions":{"blockReadsOutsideWorkingDirectories":true}}"#,
          "--no-session-persistence", "--strict-mcp-config", "--tools", "Read,Grep,Glob",
      ];
      assert_eq!(build_structured_args(&polish_like(None, None)), plain);
      let mut full = plain.to_vec();
      full.extend(["--model", "haiku", "--append-system-prompt", "terse"]);
      assert_eq!(build_structured_args(&polish_like(Some("haiku"), Some("terse"))), full);
  }
  ```

  In `claude_harness.rs`, beside `RATE_LIMITED`:

  ```rust
  /// A turn that reads, writes and runs a command.
  const TOOL_USE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/claude_stream_tool_use.jsonl");

  #[tokio::test]
  async fn a_turn_gives_the_parser_s_events_of_each_line_in_order() {
      use smithagents_server::harness::claude_parser::parse_events;
      for fixture in [FIXTURE, TOOL_USE] {
          let env = setup(&[("FAKE_CLAUDE_FIXTURE", fixture)]);
          let events = collect(&env, req(env.dir.path(), None)).await;
          let want: Vec<HarnessEvent> = std::fs::read_to_string(fixture)
              .unwrap()
              .lines()
              .filter(|line| !line.trim().is_empty())
              .flat_map(|line| parse_events(line).unwrap_or_default())
              .collect();
          assert!(want.len() > 3, "{fixture}: {want:?}");
          assert_eq!(events, want, "{fixture}");
      }
  }

  /// What the move of the spawn (Task 6) could change and no other test reads:
  /// the folder a turn runs in. The prompt on standard input is read by
  /// `turn_with_prompt`'s tests too; it is held here beside the folder.
  #[tokio::test]
  async fn a_turn_runs_in_its_folder_with_the_prompt_on_standard_input() {
      let records = tempfile::tempdir().unwrap();
      let (cwd_file, stdin_file) = (records.path().join("cwd"), records.path().join("stdin"));
      let env = setup(&[
          ("FAKE_CLAUDE_FIXTURE", FIXTURE),
          ("FAKE_CLAUDE_CWD_FILE", cwd_file.to_str().unwrap()),
          ("FAKE_CLAUDE_STDIN_FILE", stdin_file.to_str().unwrap()),
      ]);
      let work = tempfile::tempdir().unwrap();
      let r = req(work.path(), None);
      let prompt = r.prompt.clone();
      collect(&env, r).await;
      let ran_in = std::fs::read_to_string(&cwd_file).unwrap();
      assert_eq!(
          std::fs::canonicalize(ran_in.trim_end()).unwrap(),
          std::fs::canonicalize(work.path()).unwrap()
      );
      assert_eq!(std::fs::read_to_string(&stdin_file).unwrap(), prompt);
  }
  ```

  (The folder is compared as the built structured test that reads `FAKE_CLAUDE_CWD_FILE` compares it.)

- [ ] **Step 2: Run them** — `cargo test -p smithagents-server --lib harness::claude` and `cargo test -p smithagents-server --test claude_harness a_turn_`. Expected: PASS (they describe what is built; a failure here means the description is wrong, not the code: fix the test to what the code does and say so in the commit).

- [ ] **Step 3: Run the full check.** Expected: clean.

- [ ] **Step 4: Commit** — `test(server): pin Claude Code's command lines and events before the harness moves`.

---

### Task 2: Where Claude Code's installers put `claude`, found and run

The plugin host's lookup is what will find `claude` (Task 8), so each place Claude Code's own installers put it must pass its trust rule. Three of the four shapes pass as built; the fourth (npm under a `umask` of 002) does not, and the rule gains that case here (Decision 4).

**Files:**
- Modify: `crates/plugin-host/src/commands.rs`, in exactly four places and no other: the expression of `exe_mode_ok`; its doc comment; the block comment above `dir_mode_ok`; the unit test `an_executable_must_be_root_s_or_the_user_s_and_written_by_no_one_else`
- Modify: `docs/plugins.md` ("Commands", the **Lookup** bullet's sentence `and not writable by its group or by others`)
- Test: `crates/plugin-host/tests/commands.rs` (a new section after the J3 tests; the built `an_executable_its_group_can_write_is_refused` becomes the new rule's test)

**Interfaces:**
- Consumes: `CommandFinder::{new, find, check}`, `CommandState`, the test file's `script`, `set_mode` and `decl` helpers (built).
- Produces: `fn exe_mode_ok(mode: u32, owner: u32, me: u32) -> bool` becomes `(owner == 0 || owner == me) && mode & 0o111 != 0 && mode & 0o002 == 0`: a file its group can write is kept when root or the user owns it; one others can write never is.
- Leaves as built: a folder or file others can write is refused (`a_directory_others_can_write_is_not_searched`, `only_a_regular_executable_file_not_writable_by_others_counts`); another user's file is refused; the mise installer's own check of the file it placed (`placed_is_ours`, `crates/plugin-host/src/mise.rs`) is not this rule and still refuses a group-writable `mise`.
- **The reach of the change:** `exe_mode_ok` is the rule of every command the plugin host looks up, `gh` and a secrets provider's command (which is run with secrets) included, not of `claude` alone (Decision 4).
- **Pinned by the branch `feat/remote-runtimes`** (not on `main`; this task changes nothing there). Its test `the_tools_places_are_the_finders_in_its_order` (`crates/client/src/remote/scripts.rs`) reads `crates/plugin-host/src/commands.rs` as text and holds, in order, the first line of `impl Default for CommandFinder`, `fn default_dirs(`, `pub fn new(dirs`, `fn look_up(&self, name: &str)`, `pub fn find(&self, name: &str)`, `fn is_trusted_dir(`, `fn is_trusted_executable(`, `fn dir_mode_ok(` and `fn exe_mode_ok(`, each with marks inside it. **This task keeps every one of those first lines and every mark but one**: no function here is renamed, moved, reordered or given another first line, and `dir_mode_ok`'s expression (`mode & 0o002 == 0 && (mode & 0o020 == 0 || owner == 0 || owner == me)`) is not touched. The one mark that changes is `exe_mode_ok`'s: `(owner == 0 || owner == me) && mode & 0o111 != 0 && mode & 0o022 == 0` becomes `(owner == 0 || owner == me) && mode & 0o111 != 0 && mode & 0o002 == 0`, written on one line exactly so. **When the two branches meet, the branch that merges second makes two edits**: (1) in that test, the mark `mode & 0o022 == 0` becomes `mode & 0o002 == 0`; (2) in the same file's tools script, the `trusted!` macro's file test `case "$fo" in ?????w*|????????w*) fk=;; esac` loses `?????w*|` (it keeps refusing a file other users can write), so that the other machine's check finds what the daemon there now runs. The commit's body says both.

- [ ] **Step 1: Write the failing tests** in `crates/plugin-host/tests/commands.rs`, a section `// Where Claude Code's installers put it`:

  ```rust
  /// A stand-in `claude` at `path`: `--version` prints Claude Code's line and
  /// appends `version` to `<dir of path>/claude.runs`. Never the real program.
  fn claude_at(path: &Path) -> PathBuf {
      fs::create_dir_all(path.parent().unwrap()).unwrap();
      let runs = path.parent().unwrap().join("claude.runs");
      fs::write(path, format!("#!/bin/sh\necho version >> '{}'\necho '2.1.332 (Claude Code)'\n", runs.display())).unwrap();
      set_mode(path, 0o755);
      path.to_owned()
  }

  /// Claude Code's command, through the file's own `decl` helper.
  fn claude_decl() -> CommandDecl {
      decl("claude", Some("2.1.331"), &[("mise", "claude")])
  }

  /// Found by a finder of `bin` alone, and run: Ready at `bin/claude`, version 2.1.332.
  async fn found_and_run(bin: &Path, target: &Path) {
      let state = CommandFinder::new(vec![bin.to_path_buf()]).check(&claude_decl()).await;
      assert_eq!(
          state,
          CommandState::Ready { path: bin.join("claude"), version: Some(semver::Version::new(2, 1, 332)) },
          "{}", bin.display()
      );
      let runs = fs::read_to_string(target.parent().unwrap().join("claude.runs")).unwrap();
      assert_eq!(runs, "version\n", "it ran, once");
  }

  #[tokio::test]
  async fn claude_where_its_installers_put_it_is_found_and_run() {
      let root = TempDir::new().unwrap();
      let r = root.path();
      // Its native installer: ~/.local/bin/claude, a link to a file of its
      // versions folder; every folder 0755.
      let target = claude_at(&r.join("home/.local/share/claude/versions/2.1.332"));
      fs::create_dir_all(r.join("home/.local/bin")).unwrap();
      // The modes that installer gives, whatever the umask of the test's run.
      for folder in ["home/.local/bin", "home/.local/share/claude/versions", "home/.local/share/claude"] {
          set_mode(&r.join(folder), 0o755);
      }
      std::os::unix::fs::symlink(&target, r.join("home/.local/bin/claude")).unwrap();
      found_and_run(&r.join("home/.local/bin"), &target).await;
      // npm's global bin folder on PATH: a relative link to the package's
      // script (`#!/usr/bin/env node` there; a shell stand-in here).
      let target = claude_at(&r.join("npm/lib/node_modules/@anthropic-ai/claude-code/cli.js"));
      fs::create_dir_all(r.join("npm/bin")).unwrap();
      set_mode(&r.join("npm/bin"), 0o755);   // a umask of 022
      std::os::unix::fs::symlink("../lib/node_modules/@anthropic-ai/claude-code/cli.js", r.join("npm/bin/claude")).unwrap();
      found_and_run(&r.join("npm/bin"), &target).await;
      // Homebrew's /opt/homebrew/bin and /usr/local/bin: a 0775 folder the
      // user owns, a link into the Caskroom.
      for prefix in ["opt-homebrew", "usr-local"] {
          let target = claude_at(&r.join(format!("{prefix}/Caskroom/claude-code/2.1.332/claude")));
          let bin = r.join(format!("{prefix}/bin"));
          fs::create_dir_all(&bin).unwrap();
          std::os::unix::fs::symlink("../Caskroom/claude-code/2.1.332/claude", bin.join("claude")).unwrap();
          set_mode(&bin, 0o775);
          found_and_run(&bin, &target).await;
      }
  }

  #[tokio::test]
  async fn claude_that_npm_installed_under_a_umask_of_002_is_found_and_run() {
      let root = TempDir::new().unwrap();
      let r = root.path();
      let target = claude_at(&r.join("npm/lib/node_modules/@anthropic-ai/claude-code/cli.js"));
      set_mode(&target, 0o775);
      let bin = r.join("npm/bin");
      fs::create_dir_all(&bin).unwrap();
      std::os::unix::fs::symlink("../lib/node_modules/@anthropic-ai/claude-code/cli.js", bin.join("claude")).unwrap();
      set_mode(&bin, 0o775);
      found_and_run(&bin, &target).await;
  }
  ```

  The built J3 test becomes:

  ```rust
  #[test]
  fn an_executable_its_group_can_write_is_found_when_the_user_or_root_owns_it() {
      let dir = TempDir::new().unwrap();
      let gh = script(dir.path(), "gh", "exit 0");
      set_mode(&gh, 0o775);
      assert_eq!(finder(&dir).find("gh"), Some(gh.clone()));
      set_mode(&gh, 0o757);
      assert_eq!(finder(&dir).find("gh"), None, "others can write it");
  }
  ```

  and the unit test in `commands.rs`: `assert!(exe_mode_ok(0o775, me, me))`, `assert!(exe_mode_ok(0o775, root, me))`, `assert!(!exe_mode_ok(0o775, other, me), "another user's")`, `assert!(!exe_mode_ok(0o757, root, me), "world-writable")`, `assert!(!exe_mode_ok(0o777, me, me))`, the others as built.

- [ ] **Step 2: Run them and see the umask case fail** — `cargo test -p smithagents-plugin-host --test commands claude_` and `--lib commands`. Expected: `claude_that_npm_installed_under_a_umask_of_002_is_found_and_run` and the two rule tests FAIL (`Missing`, `None`); `claude_where_its_installers_put_it_is_found_and_run` PASSES.

- [ ] **Step 3: Implement** the one case in `exe_mode_ok` (the expression above, on one line), its doc comment and the block comment above `dir_mode_ok` (`What the daemon runs must not be something another user could have put there: … an executable must belong to the current user or root and be writable by no one else but its group, which a folder's rule already allows`), and the guide's Lookup sentence: `A candidate counts only if it is a regular executable file owned by root or the current user and not writable by others; one its group can write is kept, as a folder its group can write is (an npm that ran under a umask of 002 leaves its programs so). That holds for every command the daemon runs, a secrets provider's too: where files are group-writable and the group is shared (a umask of 002 on macOS, whose group is staff), another member of that group could change such a program.` Nothing else in `commands.rs` changes (see "Pinned by the branch" above).

- [ ] **Step 4: Run** `cargo test -p smithagents-plugin-host`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `fix(plugin-host): a program its group can write is kept when the user or root owns it, as npm under umask 002 leaves Claude Code`.

---

### Task 3: The program of an agent, as data

The types, the stored columns and every struct literal they touch. Nothing reads a program yet but the store and the wire; the model's validation and the end of `ADAPTERS` are Task 4.

**Files:**
- Modify: `crates/core/src/agent.rs` (`AgentProgram`, `Effort` after `Agent`'s `impl`; `Agent` gains `program`, last)
- Modify: `crates/core/src/intent.rs` (`ProgramDefaults`, `ProgramSettings` after `AgentDefaults`; `AgentDefaults` gains `program` and `programs`, last; `Intent` gains `program`, last; the test that pins `AgentDefaults`' exact JSON string, `{"queue_limit":3,"limits":{…}}`, gains `,"program":"claude_code","programs":{"claude_code":{"model":null,"effort":null},"agy":{"model":null,"effort":null},"codex":{"model":null,"effort":null}}` before its closing brace)
- Create: `crates/server/migrations/0010_agent_programs.sql`
- Modify: `crates/server/src/store.rs` (`agent_from_row`, `insert_agent_with_append`, `intent_from_row`, `insert_intent`, `update_intent`; the migration test)
- Modify: `crates/server/src/service.rs` (`CreateAgentOptions` gains `program`; `create_agent_at` stores it)
- Modify: `crates/server/src/intents.rs` (`set_agent_defaults` stores `program` and `programs` as given; `startable` and `stored_agent_defaults` keep the new members; `launch_agent`'s `CreateAgentOptions` literal)
- Modify: every struct literal of `Agent`, `Intent`, `AgentDefaults` and `CreateAgentOptions` the compiler names: about 45 of `Agent`, 24 of `Intent`, 43 of `AgentDefaults` and 10 of `CreateAgentOptions`, in the server's, the client's and the app's tests and in `crates/server/tests/queue.rs`' `stray_agent` (the app's source builds `AgentDefaults` with `..stored` and needs no change)
- Modify: the built pins of `AgentDefaults`' exact JSON, which fail once two members are always written: `crates/server/tests/api.rs`' `agent_defaults_round_trip` (its three `assert_eq!(body, json!({...}))`) and `limits_out_of_range_are_invalid_and_nothing_is_stored`: each expected body gains `"program": "claude_code"` and `"programs"` with the three programs, each `{"model": null, "effort": null}`
- Test: `crates/core/src/agent.rs`, `crates/core/src/intent.rs`, `crates/server/src/store.rs` (unit), `crates/server/tests/api.rs`

**Interfaces:**
- Consumes: nothing new.
- Produces:
  ```rust
  // smithagents_core::agent
  #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum AgentProgram { #[default] ClaudeCode, Agy, Codex }
  impl AgentProgram {
      pub const ALL: [AgentProgram; 3];
      /// "Claude Code", "agy", "Codex": every text a person reads; equal to its plugin's `name`.
      pub fn name(self) -> &'static str;
      /// "claude_code", "agy", "codex": the adapter a binding names, and the wire word.
      pub fn adapter(self) -> &'static str;
      /// The program whose adapter is `adapter`, matched exactly.
      pub fn from_adapter(adapter: &str) -> Option<AgentProgram>;
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum Effort { Low, Medium, High, Xhigh, Max }
  impl Effort { /// "low", "medium", "high", "xhigh", "max": what `--effort` is given.
      pub fn word(self) -> &'static str; }
  pub struct Agent { /* as built, then: */ #[serde(default)] pub program: AgentProgram }

  // smithagents_core::intent
  pub struct AgentDefaults {
      pub queue_limit: Option<u32>,
      #[serde(default)] pub limits: Limits,
      /// New agents and intents use it unless another is chosen; absent: Claude Code.
      #[serde(default)] pub program: AgentProgram,
      #[serde(default)] pub programs: ProgramSettings,
  }
  #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
  pub struct ProgramSettings {
      #[serde(default)] pub claude_code: ProgramDefaults,
      #[serde(default)] pub agy: ProgramDefaults,
      #[serde(default)] pub codex: ProgramDefaults,
  }
  impl ProgramSettings { pub fn of(&self, program: AgentProgram) -> &ProgramDefaults; }
  #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
  pub struct ProgramDefaults {
      /// None: the provider's `default_model` when its manifest has one, else the program's own.
      #[serde(default)] pub model: Option<String>,
      #[serde(default)] pub effort: Option<Effort>,
  }
  pub struct Intent { /* as built, then: */
      /// None: the default program of the daemon that starts it, read when its agent is made.
      #[serde(default)] pub program: Option<AgentProgram> }

  // smithagents_server
  pub struct CreateAgentOptions { /* as built, then: */ pub program: AgentProgram }   // Default: Claude Code
  ```
- A stored `program` this build does not know (a later build's word, read by this one) fails that row's read (`enum_from_str`, `StoreError::Corrupt`), and so the list it is in: accepted, nothing can write one before plans 5 and 7, and an older daemon does not open a newer database at all (the guide says so, Task 12).
- Leaves as built: every record stored before reads as it did, Claude Code for an agent (`database_from_0001_migrates_without_touching_rows`); a `PUT` of a valid record answers it as stored, now with `program` and `programs` (`agent_defaults_round_trip`, its expected bodies changed as Files says and nothing else in it).

- [ ] **Step 1: Write the failing tests.**

  In `crates/core/src/agent.rs`' tests:

  ```rust
  #[test]
  fn a_program_has_one_name_one_adapter_and_one_wire_word() {
      let rows = [
          (AgentProgram::ClaudeCode, "Claude Code", "claude_code"),
          (AgentProgram::Agy, "agy", "agy"),
          (AgentProgram::Codex, "Codex", "codex"),
      ];
      assert_eq!(AgentProgram::ALL, rows.map(|r| r.0));
      for (program, name, word) in rows {
          assert_eq!((program.name(), program.adapter()), (name, word));
          assert_eq!(serde_json::to_value(program).unwrap(), serde_json::json!(word));
          assert_eq!(AgentProgram::from_adapter(word), Some(program));
      }
      for unknown in ["", "Claude_code", "claude-code", "copilot"] {
          assert_eq!(AgentProgram::from_adapter(unknown), None, "{unknown}");
      }
      assert_eq!(AgentProgram::default(), AgentProgram::ClaudeCode);
      let words: Vec<&str> = [Effort::Low, Effort::Medium, Effort::High, Effort::Xhigh, Effort::Max].map(Effort::word).to_vec();
      assert_eq!(words, ["low", "medium", "high", "xhigh", "max"]);
      assert_eq!(serde_json::to_value(Effort::Xhigh).unwrap(), serde_json::json!("xhigh"));
  }

  #[test]
  fn an_agent_stored_without_a_program_is_a_claude_code_agent() {
      let mut json = serde_json::to_value(agent(Some("feature"))).unwrap();   // the module's built helper
      assert_eq!(json["program"], "claude_code");
      json.as_object_mut().unwrap().remove("program");
      let read: Agent = serde_json::from_value(json).unwrap();
      assert_eq!(read.program, AgentProgram::ClaudeCode);
  }
  ```

  In `crates/core/src/intent.rs`' tests:

  ```rust
  #[test]
  fn agent_defaults_carry_a_program_and_each_program_s_model_and_effort() {
      let json = serde_json::json!({
          "queue_limit": 3, "limits": {}, "program": "claude_code",
          "programs": {"claude_code": {"model": null, "effort": null},
                       "agy": {"model": "gemini-3.8-flash-medium", "effort": null},
                       "codex": {"model": null, "effort": "high"}}});
      let read: AgentDefaults = serde_json::from_value(json).unwrap();
      assert_eq!(read.programs.of(AgentProgram::Agy).model.as_deref(), Some("gemini-3.8-flash-medium"));
      assert_eq!(read.programs.of(AgentProgram::Codex).effort, Some(Effort::High));
      assert_eq!(serde_json::from_value::<AgentDefaults>(serde_json::to_value(&read).unwrap()).unwrap(), read);
      // A record stored before: Claude Code, every model and effort the program's own.
      let old: AgentDefaults = serde_json::from_value(serde_json::json!({"queue_limit": 2})).unwrap();
      assert_eq!((old.program, old.programs), (AgentProgram::ClaudeCode, ProgramSettings::default()));
  }

  #[test]
  fn an_intent_without_a_program_uses_the_default_one() {
      // `sample_intent()`: the intent the module's round-trip test already builds, lifted into a helper of that name.
      let mut json = serde_json::to_value(sample_intent()).unwrap();
      assert_eq!(json["program"], serde_json::Value::Null);
      json.as_object_mut().unwrap().remove("program");
      assert_eq!(serde_json::from_value::<Intent>(json).unwrap().program, None);
  }
  ```

  In `crates/server/src/store.rs`' tests, beside `database_from_0001_migrates_without_touching_rows`:

  ```rust
  #[tokio::test]
  async fn agents_and_intents_made_before_0010_are_claude_code_s_and_the_default_program_s() {
      let dir = tempfile::tempdir().unwrap();
      let db = dir.path().join("before-0010.db");
      let r = repo("/repos/before");
      let a = agent(r.id, "Before");
      let i = intent(r.id, "before");                       // the module's built helpers
      {
          let opts = SqliteConnectOptions::new().filename(&db).create_if_missing(true).foreign_keys(true);
          let pool = SqlitePool::connect_with(opts).await.unwrap();
          // Every migration below this one (the literal is this file's number).
          let mut m = sqlx::migrate!("./migrations");
          m.migrations = m.migrations.iter().filter(|x| x.version < 10).cloned().collect::<Vec<_>>().into();
          m.run(&pool).await.unwrap();
          insert_repo_as_before(&pool, &r).await;
          insert_agent_as_before(&pool, &a).await;
          insert_intent_as_before(&pool, &i).await;
          pool.close().await;
      }
      let store = Store::open(&db).await.unwrap();
      assert_eq!(store.get_agent(a.id).await.unwrap().unwrap().program, AgentProgram::ClaudeCode);
      assert_eq!(store.get_intent(i.id).await.unwrap().unwrap().program, None);
      // A new agent of another program, and an intent that names one, read back.
      let mut codex = agent(r.id, "Codex agent");
      codex.program = AgentProgram::Codex;
      store.insert_agent(&codex).await.unwrap();
      assert_eq!(store.get_agent(codex.id).await.unwrap().unwrap().program, AgentProgram::Codex);
      let mut named = store.get_intent(i.id).await.unwrap().unwrap();
      named.program = Some(AgentProgram::Agy);
      store.save_intent(&named).await.unwrap();
      assert_eq!(store.get_intent(i.id).await.unwrap().unwrap().program, Some(AgentProgram::Agy));
  }
  ```

  The three `insert_…_as_before(&pool, &row)` helpers are written beside the test, each one raw `INSERT` with no `program` column: the repository's and the agent's are the two statements of `database_from_0001_migrates_without_touching_rows`, copied (that test keeps its own); the intent's is the statement and binds of `Store::insert_intent` as they are before this task, copied before this task adds `program` to it. If the migration's number is set again at the merge, the literal `10` follows it.

  In `crates/server/tests/api.rs`, inside `agent_defaults_round_trip`, after its last assertion (the file's `fixture` and `call`):

  ```rust
  // A program and each program's model and effort are stored and answered.
  let body = serde_json::json!({"queue_limit": null, "program": "codex",
                                "programs": {"claude_code": {"model": "opus", "effort": "xhigh"}}});
  let (status, answer) = fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body)).await;
  assert_eq!(status, StatusCode::OK);
  assert_eq!((answer["program"].clone(), answer["programs"]["claude_code"].clone(), answer["programs"]["agy"].clone()),
             (serde_json::json!("codex"), serde_json::json!({"model": "opus", "effort": "xhigh"}),
              serde_json::json!({"model": null, "effort": null})));
  assert_eq!(fx.call(Method::GET, "/v1/settings/agent-defaults", None).await.1, answer);
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core`, `cargo test -p smithagents-server --lib store`, `--test api`. Expected: compile errors (`AgentProgram` not found).

- [ ] **Step 3: Implement** the types; the migration:

  ```sql
  -- An agent's program, for its whole life; every agent made before this is
  -- a Claude Code agent. An intent's program: NULL is the default program of
  -- the daemon that starts it.
  ALTER TABLE agents ADD COLUMN program TEXT NOT NULL DEFAULT 'claude_code';
  ALTER TABLE intents ADD COLUMN program TEXT;
  ```

  (its number is the next free one: `0010` on a `main` with the plugin-actions plan's `0009`); the store reads `program` with `enum_from_str` and writes it with `enum_to_str` in the five functions named above (the intent's as `Option`); `create_agent_at` stores `opts.program`; `set_agent_defaults` stores `program` and `programs` as given; `startable` destructures with `..`; `stored_agent_defaults` keeps `program` and `programs` as stored. Every struct literal the compiler names gains `program: AgentProgram::ClaudeCode` (an agent, a `CreateAgentOptions`), `program: None` (an intent) or `..AgentDefaults::default()`. The built JSON pins change as Files says.

- [ ] **Step 4: Run** `cargo test -p smithagents-core -p smithagents-server -p smithagents-client -p smithagents-app --no-run`, then the tests of Step 2. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(core): an agent's program, an intent's, and each program's model and effort in the agent defaults`.

---

### Task 4: A model that is a model name, and an adapter that is a program's

The one validation that comes with a stored model, and the end of the second list of adapters (the inputs' point 7).

**Files:**
- Modify: `crates/core/src/agent.rs` (`is_model_name`, `INVALID_MODEL`, after `Effort`)
- Modify: `crates/server/src/intents.rs` (`IntentError::InvalidModel`, with its arms in `code`, `logged` (by name, its text) and `status_and_code`; `set_agent_defaults` checks each model before anything is stored)
- Modify: `crates/server/src/api.rs` (its test module only: `variant()`, `VARIANTS` one longer, and a row of `every_intent_error_maps_to_a_fixed_status_and_code`, for `InvalidModel`)
- Modify: `crates/server/src/plugins/agents.rs` (`ADAPTERS` goes; `refusal` asks `AgentProgram::from_adapter`) and `crates/server/src/plugins/mod.rs` (its re-export)
- Test: `crates/core/src/agent.rs`, `crates/server/tests/api.rs`, `crates/server/tests/agent_providers.rs`

**Interfaces:**
- Consumes: Task 3's `AgentProgram`, `AgentDefaults::programs`; `smithagents_plugin_protocol::AgentRole::is_model_name` (built; the core crate already depends on the protocol crate).
- Produces:
  ```rust
  // smithagents_core::agent
  /// `AgentRole::is_model_name`: 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, not starting with `-`.
  pub fn is_model_name(text: &str) -> bool;
  pub const INVALID_MODEL: &str = "A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.";
  // smithagents_server::intents
  IntentError::InvalidModel   // Display INVALID_MODEL; code "invalid_model"; 400
  ```
- Leaves as built: a `PUT` of a valid record answers it as stored (Task 3's `agent_defaults_round_trip`); the four not-honoured sentences of `agents::refusal` (`crates/server/tests/agent_providers.rs`); which providers are honoured.

- [ ] **Step 1: Write the failing tests.** In `crates/core/src/agent.rs`' tests:

  ```rust
  #[test]
  fn a_model_is_the_agent_role_s_model_name() {
      for ok in ["opus", "gemini-3.8-flash-medium", "claude-sonnet-5-5[1m]", "a/b:c@d.e_f"] {
          assert!(is_model_name(ok), "{ok}");
      }
      for bad in ["", "-x", "with space", "modèle", &"m".repeat(101)] {
          assert!(!is_model_name(bad), "{bad}");
      }
  }
  ```

  In `crates/server/tests/api.rs`, beside its agent-defaults tests:

  ```rust
  #[tokio::test]
  async fn a_model_that_is_not_a_model_name_is_refused_and_nothing_is_stored() {
      let fx = fixture(FakeHarness::scripted(vec![]), 64).await;   // the file's fixture
      let before = fx.call(Method::GET, "/v1/settings/agent-defaults", None).await.1;
      for model in ["-x", "", "with space"] {
          let body = serde_json::json!({"queue_limit": null, "programs": {"codex": {"model": model}}});
          let (status, answer) = fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body)).await;
          assert_eq!(status, StatusCode::BAD_REQUEST, "{model:?}");
          assert_eq!(answer["error"], "invalid_model");
          assert_eq!(answer["message"], "A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.");
      }
      assert_eq!(fx.call(Method::GET, "/v1/settings/agent-defaults", None).await.1, before);
      // A model name in every program is stored.
      let body = serde_json::json!({"queue_limit": null, "programs": {
          "claude_code": {"model": "claude-sonnet-5-5[1m]"}, "agy": {"model": "gemini-3.8-flash-medium"},
          "codex": {"model": "example-model"}}});
      let (status, answer) = fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body)).await;
      assert_eq!(status, StatusCode::OK);
      assert_eq!(answer["programs"]["agy"]["model"], "gemini-3.8-flash-medium");
  }
  ```

  (`fixture` and `call` are `api.rs`' own.)

  In `crates/server/tests/agent_providers.rs`:

  ```rust
  #[test]
  fn each_program_s_name_and_adapter_are_its_built_in_plugin_s() {
      for plugin in embedded_plugins() {
          let Some(binding) = plugin.manifest.provides.agent.as_ref().and_then(|r| r.command.as_ref()) else { continue };
          let program = AgentProgram::from_adapter(&binding.adapter).expect("a built-in provider's adapter is a program's");
          assert_eq!(program.name(), plugin.manifest.name, "{}", plugin.manifest.id);
      }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core agent`, `cargo test -p smithagents-server --test api a_model_that`, `--test agent_providers each_program_s`. Expected: a compile error (`is_model_name` not found) in the core crate; the `PUT` of `-x` answers 200; `each_program_s_name_and_adapter_are_its_built_in_plugin_s` PASSES (it describes Task 3's names and the built manifests, and holds them from here on).

- [ ] **Step 3: Implement** `is_model_name` (it calls `AgentRole::is_model_name`) and `INVALID_MODEL`; `IntentError::InvalidModel` with its three arms and the test module's rows; `set_agent_defaults` refuses with it when any of the three programs' `model` is `Some` and not `is_model_name`, before anything is stored; `agents::refusal` says "this daemon does not have" when `AgentProgram::from_adapter(adapter)` is `None`; `ADAPTERS` and its re-export go.

- [ ] **Step 4: Run** `cargo test -p smithagents-core`, `cargo test -p smithagents-server --lib --test api --test agent_providers`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): a stored model is a model name, and an adapter is a program's`.

---

### Task 5: One check of a plugin's commands at a time, and one store for its answer

Today a status read that arrives while another check of the same plugin runs starts its own, and only the commands that are missing are kept (the inputs' points 2 and 3). This task keeps each command's state, lets every reader join a check that runs, keeps the tripwire for a real look-up (the brief's point 5), and gives the Codex provider's check a `CODEX_HOME` nothing can write under (Decision 22).

**Files:**
- Modify: `crates/server/src/plugins/manager/commands.rs` (`CommandCheck` and `CommandChecks` gain what is below; a new `checked`; `missing_commands` and `check_now` read through it; `install` stores no literal of its own; `note_lookup` asks `looks_up` first; `check_env` and `CODEX_CHECK_HOME`, beside `fixed_env`)
- Modify: `crates/server/src/plugins/manager.rs` (after `agent_providers`, at the end of `impl PluginManager`: `checked_commands`, `held_commands`, `finder`; `CommandsChecked` beside `Ticket`; `command_state` passes `commands::check_env(..)` where it passes `commands::fixed_env(..)`) and `crates/server/src/plugins/mod.rs` (re-export `CommandsChecked`)
- Test: `crates/server/tests/agent_providers.rs` (sections `// One check at a time` and `// The Codex provider's check`)

**Interfaces:**
- Consumes: `CommandFinder::{check_with, looks_up, install_all}`, `commands::{fixed_env, note_lookup, builtin_command, agent_binding}`, `Inner::commands_usable` (built).
- Produces:
  ```rust
  // smithagents_server::plugins
  /// What one check of a built-in plugin's commands found.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CommandsChecked {
      /// When the check ended, on the manager's wall clock.
      pub checked_at: DateTime<Utc>,
      /// Each command's state, by its `name`, in the manifest's order.
      pub states: Vec<(String, CommandState)>,
  }
  impl PluginManager {
      /// Plugin `id`'s commands as a check of them found them: the held
      /// answer when it is at most `max_age` old; else the answer of the check
      /// of this plugin that runs now, which it waits for, whatever its age;
      /// else a new check's. `UnknownPlugin`, `NotAllowed` and `Disabled`, as
      /// `command_state` refuses, before anything runs.
      pub async fn checked_commands(&self, id: &str, max_age: Duration) -> Result<CommandsChecked, ManagerError>;
      /// The held answer, whatever its age; `None` before a check of the
      /// plugin has ended (or after `forget`). Runs nothing, waits for nothing.
      pub fn held_commands(&self, id: &str) -> Result<Option<CommandsChecked>, ManagerError>;
      /// The finder the manager looks commands up with: its flags and guards.
      pub fn finder(&self) -> &CommandFinder;
  }
  // manager::commands (private)
  pub(super) struct CommandCheck { at: Instant, checked_at: DateTime<Utc>, states: Vec<(String, CommandState)>, missing: Vec<MissingCommand> }
  // CommandChecks gains the check that runs now, which a reader joins.
  async fn checked(inner: &Inner, plugin: &Managed, max_age: Duration) -> Arc<CommandCheck>;
  /// Where the Codex provider's version check is told its folder is: a path
  /// nothing can make, so the check writes nothing.
  pub(super) const CODEX_CHECK_HOME: (&str, &str) = ("CODEX_HOME", "/dev/null/codex");
  /// What the daemon sets when it CHECKS or installs `decl`: `fixed_env`'s
  /// pairs, then `CODEX_CHECK_HOME` when the binding that names `decl` names
  /// the adapter `codex`. Never given to a run of the program.
  pub(super) fn check_env<'a>(manifest: &'a Manifest, decl: &CommandDecl) -> Vec<(&'a str, &'a str)>;
  ```
- Rules: a check runs every command of the plugin, as `check_now` does today (`note_lookup`, then `check_with` its `check_env`), and stores its answer unless `forget` ran meanwhile; `forget` also lets go of the check that runs (its readers still get its answer; it is not stored, and the next reader starts a new one). **A reader decides under the `Live` lock, each time it wakes, in this order: a held answer fresh enough, take it; a check that runs, join it; else become the one that checks.** A reader whose check was dropped before it answered (its caller gave up, or the check panicked: the guard that clears `running` runs on a panic too) decides again by that same order, so of several readers left alone one checks and the others join it: never one check each. A check that panics again leaves each reader to decide again; none hangs. `missing_commands` is `checked(…, COMMAND_CHECK_TTL).missing`; `check_now` is `checked(…, Duration::ZERO).missing`.
- `install` no longer builds a `CommandCheck { at, missing }` of its own: after its `forget`, the `check_now` it already calls is `checked(…, Duration::ZERO)`, which stored the answer it found; the literal and its `live.command_checks.last = …` go, and `live.reset(..)` stays.
- `note_lookup` logs only when the finder looks the command up, and asks that BEFORE it spends the provider's once-flag: `is_agent_command(..) && inner.commands.overridden(&decl.name).is_none() && inner.commands.looks_up(&decl.name) && !plugin.looked_up.swap(true, Ordering::SeqCst)`, in that order (a denied name that came first must not hide the first real look-up).
- `check_env` is passed at the three places that pass `fixed_env` to the finder today: `checked` (through `check_with`), `PluginManager::command_state` (`check_with`) and `install` (`install_all`, whose own check of what it installed is a check). `fixed_env` itself is unchanged and stays what a run is given (Task 8's `AgentProvider::fixed_env`). `CODEX_HOME` is not in any manifest and not in `fixed_env`: `Manifest::parse` refuses a provider's sign-in or folder name there.
- Leaves as built: a plugin without resources checks its commands when its status is read, trusted 60 seconds (`plugin_manager.rs`, `feedback_plugin.rs`); an install forgets and checks again at once (`installing_a_command_checks_again_at_once_and_leaves_no_problem_behind`); `command_state` is a fresh check (Decision 5); a look-up with no flag is logged once, never under a flag (`a_look_up_of_an_agent_provider_s_command_is_logged_once_and_never_under_a_flag`); listing the plugins reads every status at once (`PluginManager::list`).

- [ ] **Step 1: Write the failing tests** (current-thread tests: one `yield_now` polls a spawned reader until it waits):

  ```rust
  /// A command `<id>-cli` whose `--version` appends `run` to `<bin>/runs`,
  /// then waits for `<bin>/go` before it prints `1.2.3`.
  fn held_cli(bin: &Path, id: &str) {
      let (runs, go) = (bin.join("runs"), bin.join("go"));
      script(bin, &format!("{id}-cli"), &format!(
          "echo run >> '{}'\nwhile [ ! -e '{}' ]; do sleep 0.01; done\necho 1.2.3", runs.display(), go.display()));
  }
  fn runs(bin: &Path) -> usize {
      std::fs::read_to_string(bin.join("runs")).map(|t| t.lines().count()).unwrap_or(0)
  }
  /// Waits until the script has started `n` times; panics after a minute.
  async fn until_runs(bin: &Path, n: usize) {
      let wait = async { while runs(bin) < n { tokio::time::sleep(std::time::Duration::from_millis(10)).await } };
      tokio::time::timeout(std::time::Duration::from_secs(60), wait)
          .await
          .unwrap_or_else(|_| panic!("the check ran {} times, not {n}", runs(bin)));
  }

  #[tokio::test]
  async fn two_readers_at_once_run_one_check() {
      let bin = TempDir::new().unwrap();
      held_cli(bin.path(), "held");
      let m = start(vec![builtin(&agent("held", "codex", &["HELD_KEY"], None))], bin.path()).await;
      let status = tokio::spawn({ let m = m.clone(); async move { m.get("held").await } });
      until_runs(bin.path(), 1).await;
      // A reader that would not take any held answer joins the running check.
      let fresh = tokio::spawn({ let m = m.clone(); async move { m.checked_commands("held", Duration::ZERO).await } });
      for _ in 0..3 { tokio::task::yield_now().await }
      std::fs::write(bin.path().join("go"), "").unwrap();
      let fresh = fresh.await.unwrap().unwrap();
      assert!(matches!(status.await.unwrap().unwrap().state, PluginState::Ready));
      assert_eq!(runs(bin.path()), 1, "one --version for both");
      assert_eq!(fresh.states.len(), 1);
      assert!(matches!(&fresh.states[0], (name, CommandState::Ready { .. }) if name == "held-cli"));
      // Held now: a reader that takes a minute-old answer runs nothing; one
      // that takes none runs one check more.
      assert_eq!(m.held_commands("held").unwrap(), Some(fresh.clone()));
      m.checked_commands("held", Duration::from_secs(60)).await.unwrap();
      assert_eq!(runs(bin.path()), 1);
      m.checked_commands("held", Duration::ZERO).await.unwrap();
      assert_eq!(runs(bin.path()), 2);
      // Enabling forgets the answer, and its status read starts a check; a
      // list meanwhile has no answer to take and waits for that check.
      std::fs::remove_file(bin.path().join("go")).unwrap();
      let enabling = tokio::spawn({ let m = m.clone(); async move { m.set_enabled("held", true).await } });
      until_runs(bin.path(), 3).await;
      let list = tokio::spawn({ let m = m.clone(); async move { m.list().await } });
      for _ in 0..3 { tokio::task::yield_now().await }
      std::fs::write(bin.path().join("go"), "").unwrap();
      enabling.await.unwrap().unwrap();
      list.await.unwrap();
      assert_eq!(runs(bin.path()), 3, "the list joined the check enabling started");
  }

  #[tokio::test]
  async fn readers_left_alone_when_the_check_s_caller_gave_up_run_one_check_between_them() {
      let bin = TempDir::new().unwrap();
      held_cli(bin.path(), "held");
      let m = start(vec![builtin(&agent("held", "codex", &["HELD_KEY"], None))], bin.path()).await;
      let reader = |m: &PluginManager| tokio::spawn({ let m = m.clone(); async move { m.checked_commands("held", Duration::ZERO).await } });
      let first = reader(&m);
      until_runs(bin.path(), 1).await;
      // Three readers join the check the first one runs.
      let joiners = [reader(&m), reader(&m), reader(&m)];
      for _ in 0..3 { tokio::task::yield_now().await }
      first.abort();
      until_runs(bin.path(), 2).await;          // one of the three checks again
      for _ in 0..3 { tokio::task::yield_now().await }
      std::fs::write(bin.path().join("go"), "").unwrap();
      for joiner in joiners {
          assert!(joiner.await.unwrap().is_ok(), "every reader left answered");
      }
      assert_eq!(runs(bin.path()), 2, "one check for the three, never one each");
  }

  #[tokio::test]
  async fn a_disabled_plugin_s_commands_are_not_checked_on_request() {
      let bin = TempDir::new().unwrap();
      script(bin.path(), "off-cli", "echo 1.2.3");
      let m = start(vec![builtin(&agent("off", "codex", &["OFF_KEY"], None))], bin.path()).await;
      m.set_enabled("off", false).await.unwrap();
      assert!(matches!(m.checked_commands("off", Duration::ZERO).await, Err(ManagerError::Disabled)));
  }

  #[tokio::test]
  async fn a_name_the_guard_denies_logs_no_look_up() {
      let logs = logs();
      let bin = TempDir::new().unwrap();
      script(bin.path(), "denied-cli", "echo 1.0.0");
      let finder = CommandFinder::new(vec![bin.path().to_path_buf()]).never_looked_up("denied-cli");
      let m = start_with(vec![builtin(&agent("denied", "codex", &["DENIED_KEY"], None))], finder).await;
      m.list().await;
      m.checked_commands("denied", Duration::ZERO).await.unwrap();
      assert!(!logs.text().contains(&format!("{AGENT_COMMAND_LOOKED_UP} plugin=denied")), "{}", logs.text());
  }

  // The Codex provider's check

  /// A command `<id>-cli` whose `--version` appends the value it was given
  /// for `CODEX_HOME` (`unset` when it has none) to `<bin>/<id>.home`, then
  /// prints `1.2.3`. Never the real program.
  fn home_cli(bin: &Path, id: &str) -> PathBuf {
      let seen = bin.join(format!("{id}.home"));
      script(bin, &format!("{id}-cli"), &format!("echo \"${{CODEX_HOME-unset}}\" >> '{}'\necho 1.2.3", seen.display()));
      seen
  }

  #[tokio::test]
  async fn the_codex_provider_s_check_is_given_a_codex_home_that_cannot_be_written() {
      let bin = TempDir::new().unwrap();
      let seen = home_cli(bin.path(), "boxed");
      let m = start(vec![builtin(&agent("boxed", "codex", &["BOXED_KEY"], None))], bin.path()).await;
      // The shared check, and the fresh one of `command_state`.
      m.checked_commands("boxed", Duration::ZERO).await.unwrap();
      assert!(matches!(m.command_state("boxed", "boxed-cli").await.unwrap(), CommandState::Ready { .. }));
      assert_eq!(std::fs::read_to_string(&seen).unwrap(), "/dev/null/codex\n/dev/null/codex\n");
  }

  #[tokio::test]
  async fn a_provider_of_another_program_is_not_given_a_codex_home() {
      let bin = TempDir::new().unwrap();
      let seen = home_cli(bin.path(), "plain");
      let m = start(vec![builtin(&agent("plain", "claude_code", &["PLAIN_KEY"], None))], bin.path()).await;
      m.checked_commands("plain", Duration::ZERO).await.unwrap();
      // A check inherits the environment of the process that runs it, so the
      // value is whatever this test run has (`unset` where it has none):
      // what is held is that the daemon did not set its own.
      assert_ne!(std::fs::read_to_string(&seen).unwrap(), "/dev/null/codex\n");
  }
  ```

  A unit test in `manager/commands.rs`, beside `fixed_env`'s: for each built-in manifest (`embedded_plugins()`), `check_env` of its agent command equals `fixed_env`'s pairs, with `("CODEX_HOME", "/dev/null/codex")` last for `codex` alone; and no built-in manifest's text holds `/dev/null/codex`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test agent_providers`. Expected: compile errors (`checked_commands` not found).

- [ ] **Step 3: Implement** `checked` (a `tokio::sync::watch` channel per running check is one way: the checker holds the sender and clears `running` when it ends or is dropped, through a guard, which a panic runs too; a joining reader clones the receiver under the `Live` lock, which is never held across an `.await`, and when the channel closes with no answer it goes back to the top of the order under the lock), the answer's `checked_at` from `inner.now()`, the three methods, `install`'s stored answer, `check_env` at its three places and `note_lookup`'s condition in its order.

- [ ] **Step 4: Run** `cargo test -p smithagents-server --test agent_providers --test plugin_manager --test feedback_plugin --test plugin_api`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): one check of a plugin's commands at a time, one answer every reader shares`.

---

### Task 6: The shared runner, out of `claude.rs`

Everything `claude.rs` does with a process moves into `harness/run.rs`, so that each program adds only its command line and its parser. Nothing a test sees changes: Task 1's pins and every test of `claude_harness.rs` hold it.

**Files:**
- Create: `crates/server/src/harness/run.rs`
- Modify: `crates/server/src/harness/claude.rs` (keeps `build_args`, `build_structured_args`, the refused-option logic, `ClaudeCodeHarness` and its `Harness` impl over `run`; it re-exports nothing of the runner)
- Modify: `crates/server/src/harness/mod.rs` (`pub(crate) mod run;`)
- Modify: `crates/server/src/secrets/mask.rs` (two `use` lines and nothing else: the one outside its tests that imports `STDERR_TAIL` from `crate::harness::claude`, and the one in its test module that imports `STDERR_TAIL`, `keep_line` and `tail_of` from there, each now from `crate::harness::run`. A re-export of the three through `claude` would leave `keep_line` and `tail_of` unused outside tests, which the full check's `clippy -D warnings` refuses)

**Interfaces:**
- Consumes: `crate::child_env::GroupKiller` (built).
- Produces (`crate::harness::run`, moved as they are, with the program's `word` in place of the literal `claude`):
  ```rust
  pub(crate) const STDERR_TAIL: &str = "; stderr: ";
  pub(crate) fn tail_of(lines: &VecDeque<String>) -> String;
  pub(crate) fn keep_line(tail: &mut VecDeque<String>, line: String);
  pub(crate) fn folder_is_missing(looked: &std::io::Result<std::fs::Metadata>) -> bool;
  /// `file` with `args` in `cwd`: stdio piped, a process group of its own, killed on drop. The caller gives it its environment.
  pub(crate) fn command(file: &Path, args: Vec<String>, cwd: &Path) -> tokio::process::Command;
  /// Starts `cmd`; a failed start in a folder that is not there is `MissingCwd`, else `Spawn`. `word` names the program in the log.
  pub(crate) async fn spawn(cmd: tokio::process::Command, cwd: &Path, word: &'static str) -> Result<Child, HarnessError>;
  /// A parser for one run's standard output, fed each line that is not blank, in order.
  pub(crate) trait RunParser: Send + 'static {
      /// The events of `line`; an error skips it (`skipping unparsable <word> line: <error>`, at warn).
      fn line(&mut self, line: &str) -> Result<Vec<HarnessEvent>, String>;
      /// What the run's end gives after its last line (Claude Code: nothing).
      fn end(&mut self) -> Vec<HarnessEvent>;
  }
  /// A turn's events: `prompt` written on stdin by its own task, each line through `parser`, then `end()`'s, the stderr tail kept, the drain after exit (1 s, at most 10 s), a stop that asks the group then kills it, and `Failed` for a non-zero exit or a lost output, with the tail.
  pub(crate) fn turn_events(child: Child, prompt: String, parser: impl RunParser, word: &'static str) -> BoxStream<'static, HarnessEvent>;
  /// A structured run to its end within `timeout`: its whole standard output and exit status; `Timeout` kills the group.
  pub(crate) async fn run_to_end(child: Child, prompt: String, timeout: Duration, word: &'static str) -> Result<Ended, HarnessError>;
  pub(crate) struct Ended { pub(crate) status: ExitStatus, pub(crate) stdout: String /* + the stderr reader */ }
  impl Ended { /// The stderr tail, drained for at most 1 s more.
      pub(crate) async fn tail(self) -> String; }
  ```
- Leaves as built: every test of `crates/server/tests/claude_harness.rs`, Task 1's pins, `crate::secrets::mask`'s tests (unchanged but for their `use` line), a turn's folder and standard input (Task 1's fourth pin), `kill_on_drop`, the process group, `GroupKiller` and the 1 s and 10 s drain (the built stop and grandchild tests of `claude_harness.rs`), and every message and log line (Decision 15).

- [ ] **Step 1: Write the failing test** in `run.rs` (with `folder_is_missing`'s and the stderr tail's unit tests moved from `claude.rs`, unchanged):

  ```rust
  /// Each line, then what the end gives: a parser of the test's own.
  struct Lines(Vec<String>);
  impl RunParser for Lines {
      fn line(&mut self, line: &str) -> Result<Vec<HarnessEvent>, String> {
          if line == "bad" { return Err("not a line".into()) }
          Ok(vec![HarnessEvent::AssistantText { text: line.to_owned() }])
      }
      fn end(&mut self) -> Vec<HarnessEvent> {
          vec![HarnessEvent::TurnCompleted { session_id: "s".into(), is_error: false, result_text: None }]
      }
  }

  #[tokio::test]
  async fn a_run_gives_each_line_s_events_then_its_end_s() {
      let cwd = tempfile::tempdir().unwrap();
      let cmd = command(Path::new("/bin/sh"), vec!["-c".into(), "printf 'a\\nbad\\n\\nb\\n'".into()], cwd.path());
      let child = spawn(cmd, cwd.path(), "sh").await.unwrap();
      let events: Vec<_> = turn_events(child, String::new(), Lines(Vec::new()), "sh").collect().await;
      assert_eq!(events, [
          HarnessEvent::AssistantText { text: "a".into() },
          HarnessEvent::AssistantText { text: "b".into() },
          HarnessEvent::TurnCompleted { session_id: "s".into(), is_error: false, result_text: None },
      ]);
  }
  ```

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-server --lib harness::run`. Expected: compile error.

- [ ] **Step 3: Move** the process code (`AbortOnDrop`, `spawn_prompt_writer`, `spawn_stderr_tail`, `give_up`, the drain constants, the read loop, the structured run's collection and wait) into `run.rs`, with `word` where the text said `claude`; Claude Code's parser is a `RunParser` of `claude.rs` over `parse_events` whose `end` gives nothing.

- [ ] **Step 4: Run** `cargo test -p smithagents-server --lib --test claude_harness`, then `cargo clippy -p smithagents-server --all-targets -- -D warnings` (an import left unused outside tests shows here, before the full check). Expected: PASS and no warning, every built test unchanged.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `refactor(server): the process of an agent program in a runner of its own`.

---

### Task 7: Each program's sign-in, kept to its own agents

The agent's environment is built per program: the sign-in rules become a set (one per program), a sign-in or folder variable of another program named in `[agent_env]` never reaches this program's agents, the binding's `fixed_env` is set over `[agent_env]`, and `MISE_NOT_FOUND_AUTO_INSTALL=false` over everything (the brief's point 3). Claude Code's harness passes its rule from the built constant here; Task 10 hands it the rules read from the manifests. Until then the set holds Claude Code's rule alone, so no variable of `[agent_env]` is dropped yet: item 7 of "What changes for a person" begins with Task 10.

**Files:**
- Modify: `crates/core/src/secrets.rs` (`ProgramSignIn`, `SignInRules` after `assigns_sign_in`; `SignInRule`, `CLAUDE_CODE_SIGN_IN`, `CLAUDE_CODE_SIGN_IN_VARIABLES` and `assigns_sign_in` stay, Decision 2)
- Modify: `crates/plugin-host/src/secrets.rs` (`NO_AUTO_INSTALL` becomes `pub`, its value and doc unchanged) and `crates/plugin-host/src/lib.rs` (`pub use secrets::NO_AUTO_INSTALL;`, a line of its own after the built `pub use` lines): one variable, written once, for what the plugin host runs and for what the harness runs
- Modify: `crates/server/src/child_env.rs` (`agent_process_env`, `set_agent_env`, `set_agent_env_from` and their tests; `set_agent_env` keeps its `#[cfg_attr(not(test), expect(dead_code))]`: nothing outside tests calls it, here or later)
- Modify: `crates/server/src/harness/claude.rs` (its command building passes `AgentProgram::ClaudeCode`, Claude Code's rule as a `SignInRules` of one, and no fixed variables)
- Test: `crates/core/src/secrets.rs`, `crates/server/src/child_env.rs`, `crates/server/tests/claude_harness.rs`

**Interfaces:**
- Consumes: Task 3's `AgentProgram`.
- Produces:
  ```rust
  // smithagents_core::secrets
  /// One agent program's sign-in rule, as its agent provider's manifest declares it.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ProgramSignIn { pub program: AgentProgram, pub variables: Vec<String>, pub folder: Option<String> }
  impl ProgramSignIn {
      pub fn from_rule(program: AgentProgram, rule: &SignInRule) -> ProgramSignIn;
      /// Whether naming `name` in `[agent_env]` assigns this program a sign-in: one of its variables, or its folder.
      pub fn assigns(&self, name: &str) -> bool;
  }
  /// One rule per program a loaded agent provider provides; no name in two.
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct SignInRules { /* private */ }
  impl SignInRules {
      /// `Err` with the first name in two rules, or the program of two rules.
      pub fn new(rules: Vec<ProgramSignIn>) -> Result<SignInRules, String>;
      pub fn rule(&self, program: AgentProgram) -> Option<&ProgramSignIn>;
      /// The program whose sign-in or folder variable `name` is.
      pub fn program_of(&self, name: &str) -> Option<AgentProgram>;
  }
  // crate::child_env
  /// Set last on every agent program's process: a program that is a mise shim never installs.
  /// The plugin host's own pair, so the two cannot differ.
  pub(crate) const NO_MISE_INSTALL_ON_RUN: (&str, &str) = smithagents_plugin_host::NO_AUTO_INSTALL;
  pub(crate) fn agent_process_env(snapshot: impl IntoIterator<Item = (OsString, OsString)>, given: &AgentEnv,
      program: AgentProgram, rules: &SignInRules, fixed: &[(String, String)]) -> Vec<(OsString, OsString)>;
  pub(crate) fn set_agent_env<'c>(cmd: &'c mut Command, given: &AgentEnv, program: AgentProgram,
      rules: &SignInRules, fixed: &[(String, String)]) -> &'c mut Command;
  pub(crate) fn set_agent_env_from<'c>(cmd: &'c mut Command, snapshot: impl IntoIterator<Item = (OsString, OsString)>,
      given: &AgentEnv, program: AgentProgram, rules: &SignInRules, fixed: &[(String, String)]) -> &'c mut Command;
  ```
- The order, the later winning (the design's "The agent's environment per program"): (1) the snapshot without `SMITHAGENTS_SECRET_*`, and without `program`'s rule's variables when `given` assigns `program` a sign-in (`rule.assigns`); (2) each variable of `given`, except one that `rules.program_of` gives to another program; (3) `fixed`; (4) `NO_MISE_INSTALL_ON_RUN`. A variable inherited from the snapshot that is another program's stays (an agent may run another program as a tool). A program with no rule in `rules` assigns nothing and drops nothing of its own.
- Leaves as built: every case of `an_assigned_sign_in_is_the_only_one_the_agent_has`, `the_rule_applied_is_the_one_handed_in`, `names_are_compared_exactly`, `a_variable_that_is_not_utf8_is_carried_as_it_is` and `the_command_is_given_exactly_what_is_built` (each given `NO_MISE_INSTALL_ON_RUN` in its expected set); `claude_is_given_claude_code_s_sign_in_rule` (likewise); `a_turn_and_a_structured_run_get_the_named_variables_and_no_plugin_secret`; the app's `SIGN_IN_RULES`.

- [ ] **Step 1: Write the failing tests.** In `child_env.rs` (a helper `rules(&[(AgentProgram, &[&str], Option<&str>)]) -> SignInRules`; every value made up):

  ```rust
  fn three() -> SignInRules {
      rules(&[
          (AgentProgram::ClaudeCode, &["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"], Some("CLAUDE_CONFIG_DIR")),
          (AgentProgram::Agy, &["GEMINI_API_KEY"], None),
          (AgentProgram::Codex, &["CODEX_API_KEY", "OPENAI_API_KEY"], Some("CODEX_HOME")),
      ])
  }

  #[test]
  fn each_program_s_assigned_sign_in_reaches_its_own_agents_only() {
      let daemon = snapshot(&[("PATH", "/usr/bin"), ("OPENAI_API_KEY", "inherited-5ecret"), ("ANTHROPIC_API_KEY", "inherited-5ecret")]);
      let given = given(&[("CLAUDE_CODE_OAUTH_TOKEN", "claude-5ecret"), ("CODEX_API_KEY", "codex-5ecret"), ("GH_TOKEN", "gh-5ecret")]);
      let claude = built_for(daemon.clone(), &given, AgentProgram::ClaudeCode, &three(), &[]);
      assert_eq!(value(&claude, "CLAUDE_CODE_OAUTH_TOKEN"), Some("claude-5ecret"));
      assert_eq!(value(&claude, "CODEX_API_KEY"), None, "another program's assigned variable");
      assert_eq!(value(&claude, "GH_TOKEN"), Some("gh-5ecret"));
      assert_eq!(value(&claude, "ANTHROPIC_API_KEY"), None, "its own inherited sign-in, assigned away");
      assert_eq!(value(&claude, "OPENAI_API_KEY"), Some("inherited-5ecret"), "another's inherited one stays");
      let codex = built_for(daemon.clone(), &given, AgentProgram::Codex, &three(), &[]);
      assert_eq!(value(&codex, "CODEX_API_KEY"), Some("codex-5ecret"));
      assert_eq!(value(&codex, "CLAUDE_CODE_OAUTH_TOKEN"), None);
      assert_eq!(value(&codex, "OPENAI_API_KEY"), None, "its own, assigned away");
      let agy = built_for(daemon, &given, AgentProgram::Agy, &three(), &[]);
      assert_eq!((value(&agy, "CLAUDE_CODE_OAUTH_TOKEN"), value(&agy, "CODEX_API_KEY")), (None, None));
      assert_eq!(value(&agy, "GH_TOKEN"), Some("gh-5ecret"));
  }

  #[test]
  fn the_daemon_s_own_variables_are_set_last() {
      let given = given(&[("AGY_CLI_DISABLE_AUTO_UPDATE", "false"), ("MISE_NOT_FOUND_AUTO_INSTALL", "true")]);
      let fixed = [("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())];
      let env = built_for(snapshot(&[("MISE_NOT_FOUND_AUTO_INSTALL", "true")]), &given, AgentProgram::Agy, &three(), &fixed);
      assert_eq!(value(&env, "AGY_CLI_DISABLE_AUTO_UPDATE"), Some("true"), "the binding's over [agent_env]");
      assert_eq!(value(&env, "MISE_NOT_FOUND_AUTO_INSTALL"), Some("false"), "over everything");
      assert_eq!(NO_MISE_INSTALL_ON_RUN, ("MISE_NOT_FOUND_AUTO_INSTALL", "false"));
  }
  ```

  In `crates/core/src/secrets.rs`:

  ```rust
  #[test]
  fn the_rules_of_the_programs_share_no_name() {
      let claude = ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN);
      assert_eq!(claude.variables, CLAUDE_CODE_SIGN_IN_VARIABLES.map(String::from).to_vec());
      assert!(claude.assigns("CLAUDE_CONFIG_DIR") && claude.assigns("ANTHROPIC_API_KEY"));
      assert!(!claude.assigns("anthropic_api_key") && !claude.assigns("CODEX_API_KEY"));
      let codex = ProgramSignIn { program: AgentProgram::Codex, variables: vec!["CODEX_API_KEY".into()], folder: Some("CODEX_HOME".into()) };
      let rules = SignInRules::new(vec![claude.clone(), codex.clone()]).unwrap();
      assert_eq!(rules.program_of("CODEX_HOME"), Some(AgentProgram::Codex));
      assert_eq!(rules.program_of("CLAUDE_CODE_OAUTH_TOKEN"), Some(AgentProgram::ClaudeCode));
      assert_eq!((rules.program_of("GH_TOKEN"), rules.rule(AgentProgram::Agy)), (None, None));
      let taken = ProgramSignIn { program: AgentProgram::Agy, variables: vec!["CODEX_HOME".into()], folder: None };
      assert_eq!(SignInRules::new(vec![codex.clone(), taken]), Err("CODEX_HOME".to_owned()));
      assert!(SignInRules::new(vec![codex.clone(), codex]).is_err(), "one rule per program");
  }
  ```

  In `crates/server/tests/claude_harness.rs`:

  ```rust
  #[tokio::test]
  async fn the_agent_program_is_told_that_mise_installs_nothing() {
      let records = tempfile::tempdir().unwrap();
      let values = records.path().join("values");
      let (env, _stdin, _files) = structured_env(&[
          ("FAKE_CLAUDE_FIXTURE", FIXTURE),
          ("FAKE_CLAUDE_ENV_VALUES", "MISE_NOT_FOUND_AUTO_INSTALL"),
          ("FAKE_CLAUDE_ENV_VALUES_FILE", values.to_str().unwrap()),
      ]);
      let mut r = req(env.dir.path(), None);
      r.env = AgentEnv::new(vec![("MISE_NOT_FOUND_AUTO_INSTALL".into(), Secret::new("true"))]);
      collect(&env, r).await;
      assert_eq!(std::fs::read_to_string(&values).unwrap(), "MISE_NOT_FOUND_AUTO_INSTALL=false\n");
      // A structured run: given nothing, then given `true` as the turn was.
      for given in [None, Some("true")] {
          std::fs::remove_file(&values).unwrap();
          let mut s = sreq(env.dir.path(), "x", PATIENCE);
          if let Some(value) = given {
              s.env = AgentEnv::new(vec![("MISE_NOT_FOUND_AUTO_INSTALL".into(), Secret::new(value))]);
          }
          env.harness.run_structured(s).await.unwrap();
          assert_eq!(std::fs::read_to_string(&values).unwrap(), "MISE_NOT_FOUND_AUTO_INSTALL=false\n", "{given:?}");
      }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core secrets`, `cargo test -p smithagents-server --lib child_env --test claude_harness`. Expected: compile errors, then the harness test's file without the line.

- [ ] **Step 3: Implement** the two types, the four-step build, and Claude Code's call: `set_agent_env_from(&mut cmd, snapshot, env, AgentProgram::ClaudeCode, claude_code_rules(), &[])`, `claude_code_rules()` a `OnceLock<SignInRules>` of `ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN)` (it stays: from Task 9 on it serves `ClaudeCodeHarness::new`, the tests' constructor, alone).

- [ ] **Step 4: Run** `cargo test -p smithagents-core -p smithagents-server --lib`, `--test claude_harness --test api --test daemon_process`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): each agent program's sign-in reaches its own agents only, and an agent's process never makes mise install`.

---

### Task 8: A program's state, and the file a run runs

`crate::programs::ProgramService` derives a program's state from its agent provider's plugin and the one answer of Task 5, and `runnable` is the one function every run asks for its file (the brief's point 1). Nothing calls it yet but its tests; Task 10 puts every run through it.

**Files:**
- Create: `crates/server/src/programs.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod programs;`, between `polish` and `queue`)
- Modify: `crates/server/src/plugins/agents.rs` (`AgentProvider`'s fields `role`, `binding` and `command` private; the accessors below; `plugin_id` stays public; the in-module test that reads `provider.binding.command` stays as it is, in the same module)
- Modify: `crates/server/src/plugins/manager.rs` (`PluginsView::disabled`, right after `PluginsView::commands_usable`; nothing else)
- Modify: `crates/server/Cargo.toml` (`semver.workspace = true`, after `hyper-util.workspace = true`) and `Cargo.lock` (the server crate's entry gains `semver`; no version in it changes and nothing is downloaded)
- Modify: `crates/server/tests/agent_providers.rs` (the one line that reads `first.binding.command` and `first.command.name` reads `first.command().name`)
- Test: `crates/server/tests/programs.rs` (new)

**Interfaces:**
- Consumes: Task 3's `AgentProgram`; Task 5's `PluginManager::{checked_commands, held_commands, finder}`, `CommandsChecked`; Task 7's `ProgramSignIn`, `SignInRules`; `PluginManager::{agent_providers, view}`, `PluginsView::commands_usable`, `CommandFinder::{overridden, looks_up}`, `OverrideTo`, `CommandState` (built).
- Produces:
  ```rust
  // smithagents_server::plugins::AgentProvider
  pub fn program(&self) -> Option<AgentProgram>;          // AgentProgram::from_adapter(self.adapter())
  pub fn command(&self) -> &CommandDecl;                   // the command its binding names
  pub fn fixed_env(&self) -> Vec<(String, String)>;        // its binding's, in name order
  pub fn default_model(&self) -> Option<&str>;
  pub fn sign_in(&self) -> Option<ProgramSignIn>;          // its variables and folder, for its program

  // smithagents_server::plugins::PluginsView
  /// Whether the plugin `id` is known and disabled (its `enabled` is false). False for an
  /// enabled plugin whose commands may not run for another reason, for an unknown id and
  /// when the manager is gone. Runs nothing; asks the secrets service nothing.
  pub fn disabled(&self, id: &str) -> bool;

  // smithagents_server::programs
  pub const USABLE_FOR: Duration = Duration::from_secs(60);
  pub const REFUSES_FOR: Duration = Duration::from_secs(10);
  /// `--claude-bin`, `--agy-bin`, `--codex-bin`: the flag that gives `program`'s file.
  pub fn flag_of(program: AgentProgram) -> &'static str;
  /// Whether this build has an adapter that runs `program`: Claude Code alone.
  pub fn can_run(program: AgentProgram) -> bool;
  /// `PROGRAM did not say its version; SmithAgents runs it anyway.`: the one place the
  /// sentence is written. The warning logs it; the second plan's status gives it as `message`.
  pub fn unknown_version_sentence(program: AgentProgram) -> String;
  #[derive(Clone)]
  pub struct ProgramService { /* PluginManager, providers by program, Arc<SignInRules>, the programs warned of */ }
  /// What a held answer says of a program (private to this module).
  enum Derived {
      /// It runs: `ProgramRun::version` is `None` for `unknown_version`.
      Run(ProgramRun),
      Refused(Unusable),
      /// It is looked up and may run, and `held` has no answer for its command: a check must say.
      Unchecked,
  }
  impl ProgramService {
      /// The state of `program` from `held`, the answer of a check of its plugin's commands
      /// (`None`: no check has ended). Runs nothing, checks nothing, logs nothing: the one
      /// place a held answer becomes a state. `runnable` calls it, and so does the second
      /// plan's `status`.
      fn derive(&self, program: AgentProgram, held: Option<&CommandsChecked>) -> Derived;
      /// Its providers and rules from `plugins.agent_providers()`, once; `SignInRules::new`
      /// cannot refuse them (`agents::honour` lets no name or adapter be two providers'),
      /// so its `Err` is an `expect` naming that reason.
      pub fn new(plugins: PluginManager) -> ProgramService;
      /// The sign-in rules of the honoured agent providers.
      pub fn rules(&self) -> Arc<SignInRules>;
      /// The one function: what a run of `program` runs, or why it does not run.
      pub async fn runnable(&self, program: AgentProgram) -> Result<ProgramRun, Unusable>;
  }
  #[derive(Debug, Clone)]
  pub struct ProgramRun {
      pub program: AgentProgram,
      /// The file the check found: a flag's, or the lookup's.
      pub file: PathBuf,
      /// The version its check read; `None` for `unknown_version`.
      pub version: Option<semver::Version>,
      pub fixed_env: Vec<(String, String)>,
      pub default_model: Option<String>,
      pub rules: Arc<SignInRules>,
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Unusable {
      TurnedOff { program: AgentProgram, plugin_id: String },
      Unsupported { program: AgentProgram },
      Missing { program: AgentProgram, why: MissingWhy },
      TooOld { program: AgentProgram, found: semver::Version, minimum: semver::Version },
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum MissingWhy {
      /// Looked up by `command` and not found.
      NotFound { command: String, installable: bool, install_url: Option<String> },
      /// A flag gave a file that does not run.
      FlagFile { flag: String, path: PathBuf },
      /// Never looked up: the program guard, and no flag.
      Guarded { flag: &'static str },
  }
  impl Unusable {
      pub fn program(&self) -> AgentProgram;
      pub fn for_message(&self) -> String;   // a turn, a message
      pub fn for_start(&self) -> String;     // after `could not start the agent: `
      pub fn for_polish(&self) -> String;    // after `polish pass N could not start: `
      /// `for_message`'s sentence for every state but `TurnedOff`, which has its own.
      pub fn for_new_agent(&self) -> String;
  }
  ```
- `derive`, in the design's order (its table "States"; `signed_out` is plan 4's): no honoured provider of `program` → `Refused(Unsupported)`; its plugin's commands may not run (`view().commands_usable(plugin_id)` false) → `Refused(TurnedOff)` when `view().disabled(plugin_id)`, else `Refused(Unsupported)` (a plugin that failed to load or was stopped, a manager shutting down: Decision 21); `!can_run(program)` → `Refused(Unsupported)`; no override names its command and the finder never looks it up → `Refused(Missing { Guarded })`; `held` is `None`, or holds no state for its command → `Unchecked`; else that command's state: `Ready` → `Run`; `UnknownVersion` → `Run` with `version: None`; `TooOld { found }` → `Refused(TooOld)` (minimum the command's `min_version`); `Missing` → `Refused(Missing)`: `FlagFile` for a path override, else `NotFound { command: <the override's name, else the command's>, installable: <a valid install.mise and no override>, install_url }`. `installable` decides the sentence only (no mise package → by hand).
- `runnable`: `derive(program, None)` first, which checks nothing, so that a program refused before any check (no provider, turned off, unsupported, guarded) never starts one; on `Unchecked`, `derive` of the answer of `checked_commands(plugin_id, USABLE_FOR)`. **When that answer refuses** (`TooOld`, `Missing`), `runnable` asks `checked_commands(plugin_id, REFUSES_FOR)` and `derive`s that one, which decides: the manager says whether the held answer is at most 10 seconds old (its own clock, `tokio::time::Instant`) and checks again when it is not. `runnable` never reads `checked_at`, which is wall-clock time and does not move with a paused test clock. On `Run` with `version: None` it logs `unknown_version_sentence(program)` at `warn` the first time in this daemon's run for that program, with `program = <name>` and `plugin = <id>` and no path. A check that could not be asked (`ManagerError`, the plugin disabled meanwhile) is `derive(program, None)` again, and an `Unchecked` then is `Unsupported`.
- `for_new_agent` is `for_message`'s sentence for `Unsupported`, `Missing` and `TooOld` (the design's "New agent with it is refused the same way"), and its own for `TurnedOff`; the second plan's New agent consumes that.
- Leaves as built: which providers are honoured and their sentences (`agent_providers.rs`); `command_state` (Decision 5); `PluginsView::commands_usable`.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/programs.rs`: a manager over `embedded_plugins()` and a finder of the test's `bin` (the helper `manager(finder: CommandFinder) -> PluginManager`, as `agent_providers.rs`' `start_with` builds one), stand-ins written by `stand_in(bin, name, version_line) -> PathBuf` (`--version` prints `version_line` and appends `version` to `<bin>/<name>.runs`; anything else appends `run`; written again over an older one), `runs_of(bin, name) -> Vec<String>` (that file's lines, none when it is not there), and the log captured as `agent_providers.rs` captures it (`logs()`, one global subscriber per test binary). **That log is shared by every test of the binary, which run at once: a test asserts only on lines that carry an id of its own, never that a line is absent from the whole log** (every manager over `embedded_plugins()` with no flag logs the look-up of `claude-code` once). For a line of its own a test builds a manager over one made-up agent provider: `manager_of(plugins: Vec<LoadedPlugin>, finder: CommandFinder) -> PluginManager` (`manager(finder)` is `manager_of(embedded_plugins(), finder)`) and `provider(id: &str, adapter: &str) -> LoadedPlugin`, a built-in plugin whose manifest is the one `agent_providers.rs`' `agent(id, adapter, &["<ID>_KEY"], None)` writes (its one command is `<id>-cli`, bound to `adapter`; the sign-in variable is made up), loaded as that file's `builtin` loads one, with a runtime that never syncs, as that file's `Refusing`; `agent`, `builtin` and `Refusing` are copied into this file, not shared across test binaries.

  ```rust
  #[tokio::test]
  async fn a_program_found_and_new_enough_runs_the_file_found() {
      let bin = TempDir::new().unwrap();
      let claude = stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
      let run = programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
      assert_eq!((run.file, run.version), (claude, Some(semver::Version::new(2, 1, 332))));
      assert_eq!((run.fixed_env, run.default_model), (vec![], None));
      let rule = run.rules.rule(AgentProgram::ClaudeCode).unwrap();
      assert_eq!(rule.variables, CLAUDE_CODE_SIGN_IN_VARIABLES.map(String::from).to_vec());
      assert_eq!(run.rules.program_of("CODEX_HOME"), Some(AgentProgram::Codex));
      assert_eq!(run.rules.program_of("GEMINI_API_KEY"), Some(AgentProgram::Agy));
      // Trusted a minute: a second run checks nothing.
      programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
      assert_eq!(runs_of(bin.path(), "claude"), ["version"]);
  }

  #[tokio::test]
  async fn each_state_refuses_with_its_sentence() {
      let bin = TempDir::new().unwrap();
      let finder = || CommandFinder::new(vec![bin.path().into()]);
      let refused = |finder: CommandFinder| async move {
          ProgramService::new(manager(finder).await).runnable(AgentProgram::ClaudeCode).await.unwrap_err()
      };
      // missing, looked up by name, installable
      let missing = refused(finder()).await;
      assert_eq!(missing.for_message(), "Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.");
      assert_eq!(missing.for_start(), missing.for_message());
      // a flag's file that is not there
      let gone = bin.path().join("nothing");
      let flagged = refused(finder().with_override("claude", CommandOverride { flag: "--claude-bin".into(), to: OverrideTo::Path(gone.clone()) })).await;
      assert_eq!(flagged.for_message(), format!("Claude Code is not installed on this runtime: nothing can run at {}, which the daemon was given with --claude-bin. Install it there, then Check again in Settings, Agent defaults.", gone.display()));
      // a flag's name that is not found: by hand
      let named = refused(finder().with_override("claude", CommandOverride { flag: "--claude-bin".into(), to: OverrideTo::Name("claude-dev".into()) })).await;
      assert_eq!(named.for_message(), "Claude Code is not installed on this runtime: no claude-dev where the daemon looks for it. Install it there by hand (https://code.claude.com/docs/en/setup), then Check again in Settings, Agent defaults.");
      // too old
      stand_in(bin.path(), "claude", "2.1.330 (Claude Code)");
      let old = refused(finder()).await;
      assert_eq!(old.for_message(), "Claude Code 2.1.330 is older than 2.1.331, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.");
      assert_eq!(old.for_polish(), old.for_message());
      // turned off
      stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      let m = manager(finder()).await;
      m.set_enabled("claude-code", false).await.unwrap();
      let off = ProgramService::new(m).runnable(AgentProgram::ClaudeCode).await.unwrap_err();
      assert_eq!(off.for_message(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.");
      assert_eq!(off.for_start(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled). The intent starts once the plugin is turned on.");
      assert_eq!(off.for_polish(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled).");
      assert_eq!(off.for_new_agent(), "Claude Code is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.");
      assert_eq!(runs_of(bin.path(), "claude"), ["version"], "only the old one ran: a turned-off program is not checked");
  }

  #[tokio::test]
  async fn agy_and_codex_are_unsupported_and_never_run() {
      let bin = TempDir::new().unwrap();
      stand_in(bin.path(), "agy", "1.5.18");
      stand_in(bin.path(), "codex", "codex-cli 0.151.0");
      let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
      for (program, sentence) in [(AgentProgram::Agy, "This daemon cannot run agy yet."), (AgentProgram::Codex, "This daemon cannot run Codex yet.")] {
          let refused = programs.runnable(program).await.unwrap_err();
          assert_eq!((refused.for_message(), refused.for_polish()), (sentence.to_owned(), sentence.to_owned()));
      }
      assert!(runs_of(bin.path(), "agy").is_empty() && runs_of(bin.path(), "codex").is_empty());
  }

  #[tokio::test]
  async fn under_the_guard_nothing_is_looked_up_or_run() {
      const GUARD: &str = "Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run Claude Code.";
      // The built-in provider: its sentence, and nothing run. No assertion on the log here.
      let bin = TempDir::new().unwrap();
      stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      let guarded = CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude");
      let refused = ProgramService::new(manager(guarded).await).runnable(AgentProgram::ClaudeCode).await.unwrap_err();
      assert_eq!(refused, Unusable::Missing { program: AgentProgram::ClaudeCode, why: MissingWhy::Guarded { flag: "--claude-bin" } });
      assert_eq!(refused.for_message(), GUARD);
      assert_eq!((refused.for_start(), refused.for_polish(), refused.for_new_agent()), (GUARD.to_owned(), GUARD.to_owned(), GUARD.to_owned()));
      assert!(!refused.for_message().contains("not installed"));
      assert!(runs_of(bin.path(), "claude").is_empty(), "nothing ran");
      // "Nothing was looked up", by a line of this test's own: a made-up
      // provider of Claude Code's adapter, alone in its manager, whose id no
      // other test of this binary has.
      let logs = logs();
      let bin = TempDir::new().unwrap();
      stand_in(bin.path(), "guarded-cli", "1.2.3");
      let finder = CommandFinder::new(vec![bin.path().into()]).never_looked_up("guarded-cli");
      let m = manager_of(vec![provider("guarded", "claude_code")], finder).await;
      let service = ProgramService::new(m.clone());
      for _ in 0..2 {
          assert_eq!(service.runnable(AgentProgram::ClaudeCode).await.unwrap_err().for_message(), GUARD);
      }
      m.list().await;                                   // a status read under the guard
      assert!(runs_of(bin.path(), "guarded-cli").is_empty(), "nothing ran");
      assert!(!logs.text().contains(&format!("{AGENT_COMMAND_LOOKED_UP} plugin=guarded")), "{}", logs.text());
  }

  #[tokio::test]
  async fn a_version_that_cannot_be_read_runs_with_one_warning() {
      // A made-up provider, so the warning counted is this test's own.
      let logs = logs();
      let bin = TempDir::new().unwrap();
      let file = stand_in(bin.path(), "mute-cli", "a build of its own");
      let programs = ProgramService::new(manager_of(vec![provider("mute", "claude_code")], CommandFinder::new(vec![bin.path().into()])).await);
      for _ in 0..2 {
          let run = programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
          assert_eq!((run.file, run.version), (file.clone(), None));
      }
      assert_eq!(unknown_version_sentence(AgentProgram::ClaudeCode), "Claude Code did not say its version; SmithAgents runs it anyway.");
      let own: Vec<String> = logs.text().lines()
          .filter(|l| l.contains("Claude Code did not say its version; SmithAgents runs it anyway.") && l.contains("plugin=mute"))
          .map(str::to_owned).collect();
      assert_eq!(own.len(), 1, "once for the two runs: {own:?}");
      assert!(own[0].contains("WARN") && !own[0].contains(&bin.path().display().to_string()), "at warn, and no path: {own:?}");
  }

  #[tokio::test]
  async fn turned_off_is_said_only_of_a_disabled_plugin() {
      let bin = TempDir::new().unwrap();
      stand_in(bin.path(), "stopped-cli", "1.2.3");
      let m = manager_of(vec![provider("stopped", "claude_code")], CommandFinder::new(vec![bin.path().into()])).await;
      let programs = ProgramService::new(m.clone());
      assert!(!m.view().disabled("stopped") && !m.view().disabled("no-such-plugin"));
      m.set_enabled("stopped", false).await.unwrap();
      assert!(m.view().disabled("stopped"));
      assert!(matches!(programs.runnable(AgentProgram::ClaudeCode).await, Err(Unusable::TurnedOff { .. })));
      // Enabled again, and the manager shut down: its commands may not run,
      // and no plugin is disabled.
      m.set_enabled("stopped", true).await.unwrap();
      m.shutdown().await;
      let refused = programs.runnable(AgentProgram::ClaudeCode).await.unwrap_err();
      assert_eq!(refused.for_message(), "This daemon cannot run Claude Code yet.");
      assert_eq!(refused.for_new_agent(), refused.for_message());
  }

  #[tokio::test]
  async fn a_program_installed_after_a_refusal_runs_once_ten_seconds_have_passed() {
      let bin = TempDir::new().unwrap();
      let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
      assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_err());
      stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_err(), "the refusal is 10 s fresh");
      // The manager's clock (`tokio::time::Instant`) is what ages the answer.
      tokio::time::pause();
      tokio::time::advance(REFUSES_FOR + Duration::from_secs(1)).await;
      tokio::time::resume();
      assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_ok());
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test programs`. Expected: compile errors.

- [ ] **Step 3: Implement** the module (`derive`, then `runnable` over it), `unknown_version_sentence`, `PluginsView::disabled`, the accessors and the sentences (the table of the Global Constraints; the guard's is Decision 3, `FLAG` its `flag_of`; the no-`install_url` case is Decision 16). Nothing in `programs.rs` reads `checked_at`.

- [ ] **Step 4: Run** `cargo test -p smithagents-server --test programs --test agent_providers --test plugin_manager`, the first of them three times over (its tests share one log and run at once: an assertion that reads another test's lines shows as a failure that comes and goes). Expected: PASS each time.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): a program's state from its plugin's, and the one function that names the file a run runs`.

---

### Task 9: A request names its program and effort, and Claude Code's harness is given its file, version and rules

The two requests gain a program and an effort, and Claude Code's adapter is given what a status will hand it: the file, the version read, the sign-in rules and the fixed variables. The daemon still builds its harness as it does today (`harness_program`); Task 10 puts the seam in front of it. With `effort: None` both command lines are Task 1's.

**Files:**
- Modify: `crates/server/src/harness/mod.rs` (`TurnRequest` and `StructuredRequest` gain `program` and `effort`; `StructuredRequest` loses `allowed_tools`, and its doc says "no tool but the adapter's read-only ones"; the request literals of its test module)
- Modify: `crates/server/src/harness/claude.rs` (`ClaudeCodeHarness`' fields; `new`, `from_run`; `--effort`; `--tools Read,Grep,Glob` written by the adapter; its command building passes `&self.rules` and `&self.fixed_env`; the harness's own `version()`, `VERSION_WAIT`, `version_of` and the `Version` tuple go, with the test `a_version_line_is_read_only_in_its_one_form`; Task 7's `claude_code_rules` serves `new` alone. In `mod tests`: `turn`, `structured` and `polish_like` gain `program: AgentProgram::ClaudeCode` and `effort: None`, and `polish_like` no longer sets `allowed_tools`, so `structured(model)` and `polish_like(model, None)` now build the same tools; the expected values of Task 1's two pins do not change)
- Modify: `crates/server/src/harness/fake.rs` (the three requests its tests build)
- Modify: `crates/server/src/service.rs` (`drive_turn`'s request: `program: agent.program`, `effort: None`; the tests' `fake_claude`, which builds `ClaudeCodeHarness::new(..)`)
- Modify: `crates/server/src/polish.rs` (`request` gives `program: AgentProgram::default()`, `effort: None`, no `allowed_tools`; `ROLE`)
- Modify: `crates/server/src/bin/smithagentsd.rs` (where `run` builds the harness from `TurnProgram::Run(bin)`: `ClaudeCodeHarness::new(bin)`; nothing else here)
- Modify: every other literal of `TurnRequest` and `StructuredRequest` the compiler names (about twelve, in the server's tests)
- Test: `crates/server/src/harness/claude.rs`, `crates/server/tests/claude_harness.rs` (`setup`, `req`, `sreq`, `counting_runs`, `start_errors`, `refused_with`), `crates/server/tests/polish.rs`, `crates/server/src/service.rs`

**Interfaces:**
- Consumes: Task 3's `AgentProgram`, `Effort`; Task 6's runner; Task 7's `set_agent_env_from`, `SignInRules`; Task 8's `ProgramRun`.
- Produces:
  ```rust
  // smithagents_server::harness
  pub struct TurnRequest { pub program: AgentProgram, pub prompt: String, pub cwd: PathBuf,
      pub resume_session_id: Option<String>, pub model: Option<String>, pub effort: Option<Effort>,
      pub system_prompt_append: Option<String>, pub env: AgentEnv }
  pub struct StructuredRequest { pub program: AgentProgram, pub prompt: String, pub cwd: PathBuf,
      pub schema: serde_json::Value, pub model: Option<String>, pub effort: Option<Effort>,
      pub system_prompt_append: Option<String>, pub timeout: Duration, pub env: AgentEnv }
  // smithagents_server::harness::claude
  #[derive(Debug, Clone)]
  pub struct ClaudeCodeHarness { pub bin: PathBuf, pub version: Option<semver::Version>, pub rules: Arc<SignInRules>, pub fixed_env: Vec<(String, String)> }
  impl ClaudeCodeHarness {
      /// `bin`, no version read, Claude Code's built rule alone, no fixed variables (tests,
      /// and the daemon until Task 10).
      pub fn new(bin: PathBuf) -> ClaudeCodeHarness;
      /// `bin: run.file`, `version: run.version`, `rules: run.rules`, `fixed_env: run.fixed_env`.
      pub fn from_run(run: &ProgramRun) -> ClaudeCodeHarness;
  }
  ```
- `--effort <word>` follows the `--model` pair in both command lines when `effort` is `Some` (and `--effort` joins `STRUCTURED_OPTIONS`, so a program that refuses it reads as one that is older or lacks the option); with `effort: None` both lines are Task 1's.
- A refused option is judged by `self.version` against `MIN_STRUCTURED_VERSION` (2.1.259): `Some` and older → `ProgramTooOld`; else, also for `None` → `ProgramLacksOption`. The harness runs no `--version` of its own any more (the brief's point 2). **For the one commit between this task and Task 10 the daemon's harness knows no version**, so a `claude` that refuses an option reads "lacks an option" where it read "must be updated"; Task 10 gives it the version its status read.
- Leaves as built: Task 1's four pins (their helpers' literals change, their expected values do not); every test of `claude_harness.rs` but the helpers named below; the refused-option sentences (`a_program_older_than_the_minimum_that_refuses_an_option_must_be_updated` and its two neighbours, now given the version); the daemon's guard (`harness_program`, `NoProgramHarness`, `GUARD_NOTICE` and their tests, untouched here).

- [ ] **Step 1: Write the failing tests.** In `claude.rs`' tests:

  ```rust
  #[test]
  fn an_effort_follows_the_model_and_is_none_by_default() {
      let mut t = turn(None, Some("opus"), None);
      t.effort = Some(Effort::High);
      assert_eq!(build_args(&t)[6..], ["--model", "opus", "--effort", "high"]);
      let mut s = polish_like(Some("haiku"), None);
      s.effort = Some(Effort::Xhigh);
      let args = build_structured_args(&s);
      assert_eq!(args[args.len() - 4..], ["--model", "haiku", "--effort", "xhigh"]);
      assert!(STRUCTURED_OPTIONS.contains(&"--effort"));
  }

  #[test]
  fn a_harness_made_from_a_run_is_given_its_file_version_rules_and_fixed_variables() {
      let rules = Arc::new(SignInRules::new(vec![ProgramSignIn::from_rule(AgentProgram::ClaudeCode, &CLAUDE_CODE_SIGN_IN)]).unwrap());
      let run = ProgramRun {
          program: AgentProgram::ClaudeCode,
          file: PathBuf::from("/path/to/claude"),
          version: Some(semver::Version::new(2, 1, 332)),
          fixed_env: vec![("A1_FIXED".into(), "on".into())],
          default_model: None,
          rules: Arc::clone(&rules),
      };
      let made = ClaudeCodeHarness::from_run(&run);
      assert_eq!((made.bin, made.version, made.fixed_env), (run.file, run.version, run.fixed_env));
      assert!(Arc::ptr_eq(&made.rules, &rules));
      let plain = ClaudeCodeHarness::new(PathBuf::from("/path/to/claude"));
      assert_eq!((plain.version, plain.fixed_env), (None, vec![]));
      assert!(plain.rules.rule(AgentProgram::ClaudeCode).is_some() && plain.rules.rule(AgentProgram::Codex).is_none());
  }
  ```

  The test `a_version_line_is_read_only_in_its_one_form` is deleted with `version_of`. In `crates/server/tests/claude_harness.rs`: `setup` builds `ClaudeCodeHarness::new(wrapper)`; `req` and `sreq` give `program: AgentProgram::ClaudeCode, effort: None` (and no `allowed_tools`); `counting_runs` returns `ClaudeCodeHarness::new(wrapper)` where it builds `ClaudeCodeHarness { bin: wrapper }`; `start_errors` builds its two requests with the new members; `refused_with` takes the version as `Option<semver::Version>` and builds `ClaudeCodeHarness { version, ..ClaudeCodeHarness::new(wrapper) }`, and each of its three tests asserts `starts == ["run"]` (the harness runs no `--version` of its own) with its sentences as built; `a_missing_claude_is_a_spawn_failure_in_a_folder_that_is_there` builds `ClaudeCodeHarness::new(dir.path().join("no-such-claude"))`. A new test there, `the_binding_s_fixed_variables_reach_a_turn_and_a_structured_run`: a harness `ClaudeCodeHarness { fixed_env: vec![("A1_FIXED".into(), "on".into())], ..ClaudeCodeHarness::new(wrapper) }`, a request whose `env` gives `A1_FIXED=off`, fake-claude's `FAKE_CLAUDE_ENV_VALUES=A1_FIXED` file reads `A1_FIXED=on` for both. In `service.rs`' tests: a Claude Code agent's turn request carries `program: AgentProgram::ClaudeCode` (`fx.harness.requests()[0].program`); an agent stored with `program: AgentProgram::Codex` (inserted through the store) has its turn's request carry `Codex`. In `crates/server/tests/polish.rs`: `pass1_request_basics` and `pass2_request_includes_answers_and_candidates` drop their `allowed_tools` assertions and assert `r.program == AgentProgram::ClaudeCode` and `r.effort == None`; `pass_one_opens_by_marking_the_request_as_untrusted` and its pass-2 sibling, which pin the whole opening with `(Read, Grep, Glob)` in it, change their expected opening to the Global Constraints' `ROLE` text, word for word, and assert the prompt does not contain `Read, Grep, Glob`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib harness --test claude_harness --test polish`. Expected: compile errors.

- [ ] **Step 3: Implement** the request members, `ClaudeCodeHarness`' fields and constructors, its command building with `set_agent_env_from(&mut cmd, snapshot, env, AgentProgram::ClaudeCode, &self.rules, &self.fixed_env)`, `--effort`, the adapter's `--tools Read,Grep,Glob`, the refused option judged by `self.version`, `ROLE`, and every literal the compiler names.

- [ ] **Step 4: Run** `cargo test -p smithagents-server` (every target). Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): a run's request names its program and effort, and Claude Code's harness is given its file, version and rules`.

---

### Task 10: Claude Code behind the seam

Every turn and every polish pass now goes through `Programs`: it asks `runnable` for the request's program and hands the request to that program's adapter, which runs the file found, with the sign-in rules read from the manifests and the binding's `fixed_env`. Claude Code's command line, parser and events do not change (Task 1's pins); its structured run reads the version its status found (the brief's point 2).

**Files:**
- Create: `crates/server/src/harness/programs.rs`
- Modify: `crates/server/src/harness/mod.rs` (`HarnessError::ProgramUnavailable` in place of `NoAgentProgram`; `NoProgramHarness` and its test go; `pub mod programs;`)
- Modify: `crates/server/src/intents.rs` (`PassFailure::user_message`: `HarnessError::ProgramUnavailable { sentence, .. }` → `polish pass N could not start: <sentence>`, in place of the `NoAgentProgram` arm; `PassFailure::logged`: that variant by name, by class; the inline test `a_pass_of_a_daemon_that_runs_no_agent_program_says_why` becomes `a_program_that_cannot_run_is_logged_by_class_and_never_with_its_sentence`)
- Modify: `crates/server/src/bin/smithagentsd.rs` (`TurnProgram`, `harness_program` and their four tests go; in `run`, `let programs = Programs::new();` and `let harness: Arc<dyn Harness> = Arc::new(programs.clone());` where the harness was built, and one line added right after `service.set_agent_env(Arc::new(secrets.clone()));`: `programs.connect(ProgramService::new(plugins.clone()));`; the imports)
- Modify: `crates/server/src/plugins/agents.rs` (`NO_PROGRAM_LOOKUP`'s doc: a run under the guard fails with its program's sentence)
- Test: `crates/server/tests/programs.rs`, `crates/server/tests/daemon_process.rs`, `crates/server/src/intents.rs`

**Interfaces:**
- Consumes: Task 8's `ProgramService::runnable`, `ProgramRun`, `Unusable::{program, for_message, for_polish}`; Task 9's `ClaudeCodeHarness::from_run` and the requests' `program`.
- Produces:
  ```rust
  // smithagents_server::harness
  /// The program cannot run here now: which one, and the sentence that says why (Task 8's).
  /// Its `Display` is the sentence, for the turn's message and the pass's; a log takes the
  /// program's name and the class only.
  #[error("{sentence}")] HarnessError::ProgramUnavailable { program: AgentProgram, sentence: String }
  // smithagents_server::harness::programs
  /// The daemon's harness: each request to the adapter of its `program`, which runs the file `runnable` names.
  #[derive(Clone, Default)]
  pub struct Programs { /* Arc<OnceLock<ProgramService>> */ }
  impl Programs { pub fn new() -> Programs; pub fn connect(&self, service: ProgramService); }
  impl Harness for Programs { /* run_turn: Unusable → Err(ProgramUnavailable { program, sentence: u.for_message() });
                                 run_structured: sentence u.for_polish(); else ClaudeCodeHarness::from_run(&run) runs it */ }
  ```
- Before `Programs::connect`, a run answers `ProgramUnavailable` with `This daemon cannot run PROGRAM yet.` (Decision 14).
- **The log:** `PassFailure::logged` gives, for `Harness(HarnessError::ProgramUnavailable { program, .. })`, `<PROGRAM> cannot run here` (`Claude Code cannot run here`), so the line reads `polish pass failed: Claude Code cannot run here`; the sentence, which for a flag's file that is gone names that file, goes to the intent's phase only (`user_message`). A turn refused the same way is recorded as the agent's message (`Agent process failed: <sentence>`) and logged by nothing (`drive_turn` records a harness's start error and does not log it; leave it so). No other place logs a `HarnessError` of this variant; if the compiler shows one, it logs the same class.
- Leaves as built: Task 1's four pins; every daemon test that passes `--claude-bin` (fake-claude without `FAKE_CLAUDE_VERSION` is `unknown_version`, which runs; each such daemon's log gains one `Claude Code did not say its version; SmithAgents runs it anyway.` at `warn`, and no test reads a log for the absence of a warning); a turn whose program cannot start is `Agent process failed: …` and the agent `Dead`, its session kept (`harness_failure_marks_agent_dead_and_keeps_session_id`); `GUARD_NOTICE` and its test; `a_pass_failure_is_logged_as_its_own_error`.

- [ ] **Step 1: Write the failing tests.** In `crates/server/tests/programs.rs`: `wrapped_claude(bin, records)` writes `<bin>/claude`, a wrapper that exports `FAKE_CLAUDE_FIXTURE` (`tests/fixtures/claude_stream_hello.jsonl`), `FAKE_CLAUDE_ARGS_FILE=<records>/args`, `FAKE_CLAUDE_CWD_FILE=<records>/cwd` and `FAKE_CLAUDE_VERSION=2.1.332 (Claude Code)`, then `exec`s `tests/bin/fake-claude` (as `claude_harness.rs`' `setup` writes one); `turn(program, cwd) -> TurnRequest` (prompt `hello`, no session, model, effort or append, an empty environment) and `structured(program, cwd) -> StructuredRequest` (schema `{"type":"object"}`, 10 s):

  ```rust
  #[tokio::test]
  async fn the_seam_runs_the_file_the_check_found_with_the_pinned_command_line() {
      let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      wrapped_claude(bin.path(), records.path());
      let programs = Programs::new();
      programs.connect(ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await));
      let cwd = TempDir::new().unwrap();
      let events: Vec<_> = programs.run_turn(turn(AgentProgram::ClaudeCode, cwd.path())).await.unwrap().collect().await;
      assert!(matches!(events.last(), Some(HarnessEvent::TurnCompleted { is_error: false, .. })), "{events:?}");
      let argv = std::fs::read_to_string(records.path().join("args")).unwrap();
      assert_eq!(argv.lines().collect::<Vec<_>>(), ["-p", "--output-format", "stream-json", "--verbose",
          "--include-partial-messages", "--dangerously-skip-permissions"]);
      assert!(records.path().join("cwd").exists(), "the wrapper the check found ran");
      for program in [AgentProgram::Agy, AgentProgram::Codex] {
          let err = programs.run_turn(turn(program, cwd.path())).await.err().unwrap();
          assert_eq!(err.to_string(), format!("This daemon cannot run {} yet.", program.name()));
      }
  }

  #[tokio::test]
  async fn under_the_guard_a_turn_and_a_pass_run_nothing_and_say_why() {
      let bin = TempDir::new().unwrap();
      stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
      let programs = Programs::new();
      programs.connect(ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude")).await));
      let cwd = TempDir::new().unwrap();
      let turn_err = programs.run_turn(turn(AgentProgram::ClaudeCode, cwd.path())).await.err().unwrap();
      let pass_err = programs.run_structured(structured(AgentProgram::ClaudeCode, cwd.path())).await.unwrap_err();
      for err in [turn_err, pass_err] {
          assert!(err.to_string().starts_with("Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1"), "{err}");
      }
      assert!(runs_of(bin.path(), "claude").is_empty());
  }
  ```

  In `crates/server/tests/programs.rs` too, a refused option through the seam reads the version the status found (the harness runs no `--version` of its own): `the_seam_gives_the_harness_the_version_its_status_read`, with `wrapped_claude` given `FAKE_CLAUDE_VERSION=2.1.332 (Claude Code)` and fake-claude told to refuse `--permission-prompts` as `claude_harness.rs`' `refused_with` tells it: `run_structured` fails with `HarnessError::ProgramLacksOption { .. }` (2.1.332 is not older than 2.1.259), and the wrapper's `--version` ran once, for the status.

  In `intents.rs`' inline tests, in place of `a_pass_of_a_daemon_that_runs_no_agent_program_says_why`:

  ```rust
  #[test]
  fn a_program_that_cannot_run_is_logged_by_class_and_never_with_its_sentence() {
      // The sentence of a flag's file that is gone names that file.
      let sentence = "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, \
                      which the daemon was given with --claude-bin. Install it there, then Check again in \
                      Settings, Agent defaults.";
      let refused = PassFailure::Harness(HarnessError::ProgramUnavailable {
          program: AgentProgram::ClaudeCode,
          sentence: sentence.into(),
      });
      assert_eq!(refused.user_message(2), format!("polish pass 2 could not start: {sentence}"));
      assert_eq!(refused.logged(), "Claude Code cannot run here");
      assert!(!refused.logged().contains("/path/to") && !refused.logged().contains("--claude-bin"));
  }
  ```

  In `daemon_process.rs`, `under_the_guard_a_daemon_given_no_claude_bin_runs_no_claude_for_a_turn` expects the last message `Agent process failed: Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run Claude Code.`; the marker stays absent; `GUARD_NOTICE` once. (The second plan's Task 3 changes this test again: the message is then refused before it is kept.)

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test programs --lib intents`. Expected: compile errors.

- [ ] **Step 3: Implement** `Programs` (each run: `runnable(request.program)`, then `ClaudeCodeHarness::from_run(&run)` runs the request; an `Unusable` is `ProgramUnavailable` with its program and its sentence), the error with both of `PassFailure`'s arms, the end of `NoProgramHarness`, `TurnProgram` and `harness_program`, and the daemon's wiring.

- [ ] **Step 4: Run** `cargo test -p smithagents-server` (every target), then `cargo test -p smithagents-client --test e2e --test intents` and `cargo test -p smithagents-app --test link --test intent_link`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): every turn and polish pass through the program's seam, Claude Code's command line unchanged`.

---

### Task 11: Model and effort through to Claude Code, and the polish passes under the default program

Each turn reads its agent's program's model and effort from the agent defaults, each polish pass the default program's, at its start; a provider's `default_model` is given when the runtime names none (agy's, in plan 5); `SMITHAGENTS_POLISH_MODEL` wins for Claude Code only; a pass's failures name its program.

**Files:**
- Modify: `crates/server/src/service.rs` (`drive_turn`: `model` and `effort` from `stored_agent_defaults(..).programs.of(agent.program)`)
- Modify: `crates/server/src/intents.rs` (`run_pass1`, `run_pass2`: the pass's program, model and effort; `polish_job` and `run_pass` keep the pass's program for `user_message`; `PassFailure::user_message(&self, pass: u8, program: AgentProgram)`; its inline tests `a_pass_failure_is_logged_as_its_own_error` and Task 10's `a_program_that_cannot_run_is_logged_by_class_and_never_with_its_sentence` pass `AgentProgram::ClaudeCode` as the new argument, their expected texts unchanged)
- Modify: `crates/server/src/polish.rs` (`pass1_request` and `pass2_request` take `program`, `model` and `effort`)
- Modify: `crates/server/src/harness/programs.rs` (a request with no `model` gets the run's `default_model`)
- Modify: the four built assertions of `the claude CLI`, which now read `Claude Code`: in `crates/server/tests/intents.rs`, `a_pass_that_could_not_start_says_what_is_missing` (`polish pass 1 could not start Claude Code; check that it is installed, then retry`) and the two that expect `polish pass 2 failed in the claude CLI; retry` and `polish pass 1 failed in the claude CLI; retry` (`… failed in Claude Code; retry`); in `crates/server/tests/secrets_api.rs`, the one list that holds `polish pass 1 failed in the claude CLI; retry`
- Test: `crates/server/src/service.rs` (unit), `crates/server/tests/intents.rs`, `crates/server/tests/secrets_api.rs`, `crates/server/tests/polish.rs`, `crates/server/tests/programs.rs`

**Interfaces:**
- Consumes: Task 3's `ProgramSettings::of`, `AgentDefaults::program`; Task 9's request members; Task 10's `Programs`; `crate::intents::stored_agent_defaults`, `IntentService::set_agent_defaults` (built).
- Produces:
  ```rust
  // smithagents_server::polish
  pub fn pass1_request(intent: &Intent, repo_root: &Path, program: AgentProgram, model: Option<String>,
      effort: Option<Effort>, env: AgentEnv) -> StructuredRequest;
  pub fn pass2_request(intent: &Intent, repo_root: &Path, program: AgentProgram, model: Option<String>,
      effort: Option<Effort>, candidates: &[Candidate], env: AgentEnv) -> StructuredRequest;
  ```
- The pass's model: under Claude Code, `SMITHAGENTS_POLISH_MODEL` when set, else `programs.claude_code.model`; under another program, its own `programs.<p>.model`. Its effort: `programs.<p>.effort`. The program is `AgentDefaults::program`, read when the pass starts (Decision 13). `user_message`'s `Spawn` and `Failed` arms read `polish pass {pass} could not start {PROGRAM}; check that it is installed, then retry` and `polish pass {pass} failed in {PROGRAM}; retry`.
- Leaves as built: with every model and effort the program's own, Claude Code's command lines are Task 1's (`agents_and_polish_with_no_settings_run_the_pinned_lines` below); `SMITHAGENTS_POLISH_MODEL` reaches a Claude Code pass (the built test at `tests/intents.rs` that sets `with_polish_model(Some("haiku"))`).

- [ ] **Step 1: Write the failing tests.** In `service.rs`' tests:

  ```rust
  #[tokio::test]
  async fn a_turn_takes_its_program_s_model_and_effort_as_they_are_at_its_start() {
      let fx = fixture_with(FakeHarness::scripted(vec![a_turn(), a_turn()]), NEVER_QUIET).await;
      let agent = fx.agent_in_a_repo().await;   // the module's helper for an idle agent
      let set = |model: &str, effort| AgentDefaults { programs: ProgramSettings {
          claude_code: ProgramDefaults { model: Some(model.into()), effort: Some(effort) }, ..Default::default() }, ..Default::default() };
      fx.store.set_setting(AGENT_DEFAULTS_KEY, &set("opus", Effort::High)).await.unwrap();
      fx.svc.send_message(agent.id, "one".into()).await.unwrap();
      fx.wait_done(agent.id).await;
      fx.store.set_setting(AGENT_DEFAULTS_KEY, &set("sonnet", Effort::Low)).await.unwrap();
      fx.svc.send_message(agent.id, "two".into()).await.unwrap();
      fx.wait_done(agent.id).await;
      let seen: Vec<_> = fx.harness.requests().iter().map(|r| (r.model.clone(), r.effort)).collect();
      assert_eq!(seen, [(Some("opus".into()), Some(Effort::High)), (Some("sonnet".into()), Some(Effort::Low))]);
  }
  ```

  (Use the module's own names for its fixture, its helper that makes an idle agent and its wait.)

  In `crates/server/tests/intents.rs`:

  The file is an integration test and cannot read `AGENT_DEFAULTS_KEY` (`pub(crate)`): the agent defaults are stored through `IntentService::set_agent_defaults`, as the file's limits tests store them. The service is built as `polish_model_is_passed_to_the_harness` builds it (`real_fx()`, `IntentService::new(..).with_polish_model(Some("haiku".into()))`); its helpers `pass1`, `pass2`, `f.h.script`, `f.h.calls()`, `f.wait_phase`, `f.wait` and `failure` are the file's own:

  ```rust
  fn text(repo: &Repo) -> CreateIntentRequest {
      CreateIntentRequest { kind: None, repo_id: Some(repo.id), seed: SeedInput::Text("x".into()) }
  }

  #[tokio::test]
  async fn a_pass_runs_under_the_default_program_with_its_model_and_effort() {
      let f = real_fx().await;
      let repo = f.repo("r1").await;
      let svc = IntentService::new(f.store.clone(), f.bus.clone(), f.h.clone(), f.agents.clone(), f.paths.clone())
          .with_polish_model(Some("haiku".into()));
      // First: Claude Code with a model and an effort of its own; the polish model wins.
      svc.set_agent_defaults(AgentDefaults { programs: ProgramSettings { claude_code: ProgramDefaults {
          model: Some("opus".into()), effort: Some(Effort::Max) }, ..Default::default() }, ..Default::default() })
          .await.unwrap();
      f.h.script(vec![pass1("T", 0), pass2(&[])]);
      let first = svc.create(text(&repo)).await.unwrap();
      f.wait_phase(first.id, Phase::Review).await;
      // Second: agy as the default program; its own model, and no polish model.
      svc.set_agent_defaults(AgentDefaults { program: AgentProgram::Agy, programs: ProgramSettings { agy: ProgramDefaults {
          model: Some("example-model".into()), effort: Some(Effort::Low) }, ..Default::default() }, ..Default::default() })
          .await.unwrap();
      f.h.script(vec![pass1("T", 0), pass2(&[])]);
      let second = svc.create(text(&repo)).await.unwrap();
      f.wait_phase(second.id, Phase::Review).await;
      let seen: Vec<_> = f.h.calls().into_iter().map(|c| (c.program, c.model, c.effort)).collect();
      let claude = (AgentProgram::ClaudeCode, Some("haiku".to_owned()), Some(Effort::Max));
      let agy = (AgentProgram::Agy, Some("example-model".to_owned()), Some(Effort::Low));
      assert_eq!(seen, [claude.clone(), claude, agy.clone(), agy], "both passes of each intent");
  }

  #[tokio::test]
  async fn a_pass_s_failures_name_its_program() {
      let f = real_fx().await;
      let repo = f.repo("r1").await;
      let failed = |i: &Intent| matches!(i.phase, Phase::Failed { .. });
      for (answer, sentence) in [
          (HarnessError::Spawn(std::io::ErrorKind::NotFound.into()),
           "polish pass 1 could not start Claude Code; check that it is installed, then retry"),
          (HarnessError::Failed("x".into()), "polish pass 1 failed in Claude Code; retry"),
      ] {
          f.h.script(vec![Err(answer)]);
          let i = f.svc.create(text(&repo)).await.unwrap();
          assert_eq!(failure(&f.wait(i.id, failed).await), (1, sentence.to_owned()));
      }
  }
  ```

  (The fake harness of this file is no `Programs`: it only records the request, so `agy` is carried, not refused. If `Phase::Failed` is matched another way by the file's own tests, match it that way.)

  In `crates/server/tests/programs.rs`, `a_provider_s_default_model_is_given_when_the_runtime_names_none`: a request with no model given to `Programs` for a provider whose manifest has a `default_model` gets that model, and one with `model: Some("opus")` keeps it. The manager is `manager_of(vec![<one plugin>], finder)` (Task 8's helper), the plugin a built-in one of the test's own: the manifest `agent("modelled", "claude_code", &["MODELLED_KEY"], None)` writes, with `default_model = "example-model"` added under `[provides.agent]`; its command `modelled-cli` is `wrapped_claude`'s wrapper under that name (around fake-claude, `FAKE_CLAUDE_VERSION=2.1.332 (Claude Code)`). Two turns through `Programs`, then the recorded argument lists: the first holds `--model example-model`, the second `--model opus`, and neither holds both.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib service --test intents --test polish --test programs`. Expected: FAIL (the requests carry no model; the failures say `the claude CLI`).

- [ ] **Step 3: Implement** `drive_turn`'s model and effort, the two pass functions and their requests, `user_message`'s two arms with the program's name, the default model in `Programs`, and the four built assertions named under Files.

- [ ] **Step 4: Run** `cargo test -p smithagents-server`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): each program's model and effort reach its turns and polish passes, read at their start`.

---

### Task 12: The guide's first part

**Files:**
- Create: `docs/agent-programs.md`
- Modify: `docs/plugins.md` (the agent's environment, under "Secrets": items 1 to 3 of **What an agent's process is given** and **The sign-in rule**; "Commands", the **Lookup** bullet's parenthesis `not an agent's turn, whose program is run as --claude-bin gives it`, and its **Version** bullet; "Agent providers", the paragraph **What is built today**, rewritten) — additions and changes in place only
- Modify: `docs/superpowers/specs/2026-11-29-agent-programs-design.md` (one word: the `invalid_model` sentence, where it is given, says `1 to 100 ASCII letters`, as the code's rule and Decision 11 do)

**Interfaces:**
- Consumes: Tasks 2 to 11 as built, and their sentences.
- Leaves as built: every other section of `docs/plugins.md`; the vocabulary tests (`crates/server/tests/vocabulary.rs` and the app's), which read the guides.

- [ ] **Step 1: Write `docs/agent-programs.md`**, in the voice of `docs/limits.md`, with these sections: **What an agent's program is** (Claude Code today; agy and Codex are agent providers this build cannot run yet, `This daemon cannot run agy yet.`; an agent keeps its program; existing agents are Claude Code's; the default program is the runtime's, in its agent defaults, and nothing in the app sets it yet); **Where a program is found** (the lookup and its folders; the trust rule: what it passes over and refuses, namely a relative `PATH` entry, a folder other users can write or one its group can write that neither root nor the daemon's user owns, a file another user owns or other users can write, and that a later `claude` in the lookup's order then runs instead, with no sentence; the group case, that it holds for every command the daemon runs, a secrets provider's too, and what it costs where the group is shared; that a `claude` which is a shell alias or function, or is only in a login shell's `PATH`, is not found, and where it must be for a daemon the app starts; that a program the lookup refuses reads "not installed" although its file is there; `--claude-bin`, `--agy-bin`, `--codex-bin`, that a relative value is made absolute when the daemon starts and a bare name is looked up as a command is; **one sentence on mise**: the version is read from `/`, so a mise shim answers with its global version, and a repository that pins another can be refused as too old although it would run there, or run although its own pin is too old; how this differs from before: the design's "Compatibility", "How Claude Code is found changes"); **Versions** (the minimum is its manifest's, 2.1.331 for Claude Code; an older one does not run, with the sentence; a version that cannot be read runs, with one warning in the log; an answer is used for 60 seconds, a refusal for 10, so a turn's start may wait for one `--version`, at most 10 seconds, and a program removed inside the minute fails its turn as a missing file does; the Codex provider's check is given `CODEX_HOME=/dev/null/codex`, so it writes nothing under the home, and a run is never given it); **A program turned off** (disabling its plugin; the sentence; a provider that failed to load reads `This daemon cannot run PROGRAM yet.`); **Model and effort** (per program, per runtime, read at each turn and pass; `invalid_model`; `--effort`'s words; `SMITHAGENTS_POLISH_MODEL` for Claude Code only; a `PUT` replaces the record whole, so an app from before this build, which sends `queue_limit` and `limits` alone, resets the program and every model and effort, and nothing sets them before the app's own screen; a default program this build cannot run, `codex` or `agy`, is stored as given, and every polish pass of that runtime then fails with `polish pass N could not start: This daemon cannot run Codex yet.` while new agents are still Claude Code's, until that program is built); **Each program's sign-in** (rules from the manifests, in the code `ProgramSignIn` where the sign-in design says `SignInRule`; a variable of another program named in `[agent_env]` reaches that program's agents only, so these eight no longer reach Claude Code's agents from `[agent_env]`: `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN`, `CODEX_HOME`, `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL`, `AGY_ADC_AUTH`, while one the daemon's own environment holds still reaches every agent; the binding's fixed variables; `MISE_NOT_FOUND_AUTO_INSTALL=false` on every agent's process and what it means for a mise shim); **Under cargo** (the program guard and its sentence; `SMITHAGENTS_NO_PROGRAM_LOOKUP=0` to run agents); **Going back** (a daemon from before this build does not open a database this one has opened: copy the database first if going back matters); **Every sentence** (the table of this plan's Global Constraints, and that a refusal is logged by its program and class, never its sentence); **Not built yet** (the status routes and event, refusing a message before it is kept, New agent with a program, an intent's program, git's line, the program hold, agy, Codex; **and Settings, Agent defaults, with its Install and its Check again, which the sentences above already name: until the app has them, install with `POST /v1/plugins/{id}/commands/{name}/install` or by hand, and a program installed by hand is found at the next message once its refusal is 10 seconds old; `POST /v1/programs/check` comes with the status routes**). Paths `/path/to/…`; "runtime", never a Workspace that runs somewhere.

- [ ] **Step 2: Change `docs/plugins.md`** where named: item 3 becomes `What the daemon sets itself: the agent provider's fixed_env, then MISE_NOT_FOUND_AUTO_INSTALL=false.`; **The sign-in rule** says each agent provider's manifest declares its program's rule, and that a program's sign-in variable named in `[agent_env]` reaches that program's agents only (the design's change set, item 12); the Lookup parenthesis says an agent's turn and a polish pass run the file this lookup found (or a flag's) and are given the same variable; the **Version** bullet gains `The Codex provider's check is also given CODEX_HOME=/dev/null/codex, so that asking Codex its version writes nothing; a run is never given it.`; under "Agent providers", the paragraph **What is built today** is rewritten, because six of its sentences are false after Tasks 7, 10 and 11: every agent runs the file its program's status found (a flag's, or the lookup's), no longer `claude` as `--claude-bin` gives it; disabling `claude-code` stops Claude Code's turns and polish passes; the state and what runs no longer differ; the manifests' sign-in rules and `default_model` are applied; agy and Codex are still not run (`This daemon cannot run agy yet.`); and it points to `docs/agent-programs.md`. In the design, the one word of Files.

- [ ] **Step 3: Run** `cargo test -p smithagents-server --test vocabulary` and `cargo test -p smithagents-app --test vocabulary` (the app's target by its name: `cargo test -p smithagents-app vocabulary` filters test functions, none of which holds that word, and runs nothing). Expected: PASS, with tests run.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `docs: agent programs, the first part: where each is found, its versions, its model, effort and sign-in`.
