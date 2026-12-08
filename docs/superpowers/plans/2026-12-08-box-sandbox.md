# Strands Box (Sandboxes Plan 2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-08.** Written against `main` at `d1c1a1e` (`PROTOCOL` 15; state migrations up to `0019`; sandboxes plan 1, "Isolation providers and the record", merged as `424d6a4`); `main` at `15eabf8` changes no file this plan touches. Pre-flight 1 (`.superpowers/roadmap/drafts/sbxp2-preflight.md`) is ruled in `.superpowers/roadmap/sbxp2-rulings-1.md`, and pre-flight 2 (`.superpowers/roadmap/drafts/sbxp2-preflight2.md`) in `.superpowers/roadmap/sbxp2-rulings-2.md`; every ruling of both is applied here. **Built and merged into `main` as `89b5bf3` (2026-12-08).** Thirteen tasks: 1 to 12, with Task 4 in two (4a and 4b), each its own commit, each reviewed; then a whole-plan review and a two-round fix wave. **Where the code differs from the text below (read these before planning on this plan):** (1) decision 223: `SandboxAdapter::sweep(&self, file: &Path, keep: &[AgentId])`, the service hands over the file its lookup found, and the adapter never looks for its tool (Task 12's "Corrected by decision 223" paragraph); (2) decision 224: when a clean that reached the tool is refused or times out, whatever the turn's end, the service retries it once on its own task scope after `SANDBOX_STOP_GRACE` + 5 s (`AfterTurn` carries the request; the seam has a method the service calls then, a no-op by default; the retry holds a copy of the run with no environment values; a spawn error is not retried; the daemon's stop cancels it); the review's other option, waiting for the tool's group to be down before the record, is left for plan 3, where Docker Sandboxes meets the same race; (3) a failed `profile create` deletes only a profile that call made. Rulings: `.superpowers/roadmap/sbxp2-final-rulings.md`. Not accepted until the owner's real runs R-B2, R-B3 and R-B8 (a box killed after its grace can be cleaned). **This plan merges into `main` alone:** it is built on one branch, `feat/box-sandbox`, cut from `main` by the coordinator, and merged alone after its own final review; plans 3 (Docker Sandboxes) and 4 (the app and the guides) come later. **Until plan 4, nothing a person reads says why a route was not given:** a route the tool cannot place is in `RouteTable::unplaced`, which no record member, sentence or screen shows yet (Decisions 12 and 28). "Sandboxes plan 2" of the four plans of the sandbox design (item 2 of its "Suggested split into plans"). It also builds, for every tool, the adapter-agnostic carries of plan 1 (`sandboxes-later-plans.md` items 1 to 6, 8 and 9; decision 213), and items 7 and 11 for `box`; plan 3 (Docker Sandboxes) is planned against this text once it is committed. **No wire change** (no new member, type, route or event): `PROTOCOL` is not raised and `tools/contractgen` is not touched. **No migration** (no new stored word or column: Decision 14). The plan merges whole: the daemon registers the adapter and embeds the manifest only in Task 12, so before it no daemon can make a Strands Box agent. R-B2 and R-B3 (the owner's word) gate the tool's acceptance, not this merge (call 25).

**Goal:** A folder or worktree agent can be guarded by Strands Box: the daemon finds and checks `box`, makes one profile per agent in a box home of its own, rewrites the profile's sign-in, routes and git grant before each turn, runs each turn as `box run`, keeps the turn's record and cleans its box, deletes the profile at close, and sweeps what a crash, a refusal or a stop left; and the sandbox rules every tool shares (the creation outside the lock, the hold, the sign-in, the bounded check, the after-steps at a stop, the sweep) are built once, for plan 3 to reuse.

**Architecture:** The adapter is `sandbox::strands_box::StrandsBox`, built in Tasks 5 to 10 as public pieces (the box runner and its environment, the check, the profile, the git grant and the profile's rewrite, the turn's arguments and stderr sorter, the record and its box's clean, the sweep), each tested against `fake-box`, a guarded stand-in script with a control folder, and assembled into `impl SandboxAdapter` in Task 11. Tasks 1 to 4b change only what every tool shares: the program hold, the sign-in and the routes of a sandboxed turn, the creation path (`prepare` outside the creation lock, in a task of its own), the seam (a per-turn stderr sorter, `Arc<SandboxRun>`, `sweep`, a branch folder per agent), the bounded check (Task 4a) and the start sweep (Task 4b). Task 12 embeds the manifest, adds `--box-bin`, registers the adapter and adds the daemon-level canaries.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, serde_json, `toml_edit` (already a dependency of `smithagents-server`), `semver`, `rustix`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md` (all of it; its "Strands Box" section above all), with decisions 142, 146, 193, 205, 207, 213 and 215 in `.superpowers/roadmap/decisions.md`; the carries in `.superpowers/roadmap/sandboxes-later-plans.md`; the runs in `.superpowers/roadmap/recordings/box/FINDINGS.md` (2026-12-05) and `.superpowers/roadmap/recordings/box/R-B-FINDINGS-2026-12-08.md` (R-B1, R-B4, R-B5, R-B6, R-B7, and at its end the coordinator's confirmations on box 0.3.3: Decision 13's texts and the whole-profile and `--all` clean). Where the runs and the design differ, the runs hold ("Where the design is wrong", below). Plan 1 (`docs/superpowers/plans/2026-12-07-isolation-providers-and-the-record.md`) is the contract: its seam, its test adapter and its record store.

## Global Constraints

**Carried from the brief, word for word**

- The daemon's log never holds a token, a path, a secret's value, a variable's value, what a person typed, a box ID with a path, or a turn record's text; box's stderr names host paths and grants, so it is masked before it is kept and never logged.
- A sandbox is never a runtime, and an agent in a sandbox is never a runtime; a Workspace (never "Space") groups runtimes and never runs on a machine. Guides and comments name no decision, plan, task, branch, R-number or fix-list item.
- SmithAgents never installs, updates or configures `box`, and never changes its global settings.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Builders never load the machine on purpose (no `yes`, CPU burners, parallel loops, stress runs).
- **No tool is run.** `fake-box` (a stand-in script, as `fake-claude` and the plan-1 test adapter are) stands in for `box`. No test runs a real `box`, `sbx`, `docker`, `ssh`, `gh`, `mise`, `claude`, `agy`, `codex`, `cargo`, `npm` or `node`, not even `--version`; `SMITHAGENTS_NO_SANDBOX_LOOKUP` stays set for every test; a test never clears a guard or removes a stand-in flag. Every `box` invocation the daemon makes carries `BOX_TELEMETRY=0 DO_NOT_TRACK=1`, and the daemon never changes box's global settings or `~/.strands`.

**Carried from `rules.md`, plan-common and plan 1**

- Never push, merge, run `gh`, or install anything (no `brew`, no global `rustup update`); never stop a process the builder did not start.
- A stand-in is a guarded `#!` script with its guard line (holding `STAND_IN_WARM_UP` and `exit`) in its first five lines, written by `smithagents_test_support::shell_script` (or, for `fake-box`, copied from the tree as `FakeDocker` copies `fake-docker`) and warmed only through `smithagents_test_support::warm`. The tree's `fake-claude` is run as a program file the way the existing tests run it (never warmed, never given `STAND_IN_WARM_UP`).
- `unsafe` stays forbidden. Real `git` is used in tests, as the existing tests use it.
- Words: `crates/server/tests/vocabulary.rs` fails on "Workspace" in any case anywhere in `crates/server/src` and `crates/core/src` (comments too). The daemon says "this runtime", "the daemon", "sandbox", "Strands Box", "box". The program is "SmithAgents" in sentences.
- Lints: the six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) on all new code, tests included; the branch never raises `main`'s count (2936 at `d1c1a1e`). No `unwrap`/`expect` outside `#[test]` functions and `#[cfg(test)]` modules (a helper in a `tests/` file uses `unwrap_or_else(|e| panic!("…: {e}"))`; a poisoned lock is taken with `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning a `Result` has a `# Errors` section; no function over about 100 lines after `rustfmt` (split a test into named helpers before it grows past it); no `as` cast that can wrap. A closure counts as a function for `cognitive_complexity`: count the crate's warnings before the first edit and after the last, and report both.
- Every item lands in the task whose code or tests first use it: clippy denies `dead_code` on every target. The adapter's pieces (Tasks 5 to 10) are `pub` items of the `pub mod sandbox::strands_box` (a `pub` item of a library is never dead), each used by its own task's tests; a `pub(crate)` item, a test helper or a `FakeBox` method is added only in the task that calls it.
- **Every test plugin manager's finder** is `CommandFinder::new(vec![<the test's own folder>])` or `..ManagerConfig::default()`, never `CommandFinder::default()`. A folder a manager's finder reads never holds a canary or a stand-in `box` (those live in a folder of their own, given to the sandbox service by its flag), except Task 12's `the_plugin_manager_never_runs_box`, whose finder's folder holds `fake-box` as `box` to show that the manager never runs it.
- No test sets a variable of its own process (`std::env::set_var`) or clears its own environment; a test hands a child its variables (`Command::env`) or hands a function a snapshot. **No new file holds `env_clear(`**: every box process is given its environment by `child_env::set_sandbox_env` (in `crates/server/src/child_env.rs`, already listed by `every_cleared_environment_keeps_both_switches`).
- **Folders in tests.** The folder rule refuses `/tmp`, `/private/tmp` and the home folder itself (Task 6). A test that makes a Strands Box agent or a profile puts its daemon home and its repositories under `tempfile::Builder::new().tempdir_in(env!("CARGO_TARGET_TMPDIR"))`, never under `tempfile::tempdir()`, so the test passes wherever the system's temporary folder is (it is `/tmp` on Linux). `warm` accepts scripts there (under the target folder). The folder rule's own tests are unit tests over literal paths.
- Paths in tests and fixtures are `/path/to/…`, never a real home; a recorded line used as a fixture has its paths replaced so.
- A test that pauses tokio's clock resumes it before any store call (the in-memory store has one connection, and a paused clock jumps to its acquire time-out). While it is paused, a test waits on a condition with `std::time::Instant` and `let_others_run` (a yield and a 20 ms thread sleep), never with a tokio sleep, which would move the paused clock.

**Names, texts and limits (exact)**

- The profile of an agent is `sa-<id12>`: `sa-` and the first 12 hex digits of the agent id (`id.0.simple()`). Box's home is `<home>/box` (`BOX_HOME`), box's `HOME` is `<home>/box/home`. The daemon keeps no list of boxes: a turn's box is cleaned by its ID right after its record, and the start sweep cleans every finished box of the daemon's box home (Decisions 3 and 6).
- A box ID is `b-` and 16 lower-case hex digits; anything else read from box is ignored and never passed as an argument.
- Box's environment, on every call: `BOX_ENV_ALLOWLIST` = `PATH`, `USER`, `LOGNAME`, `TMPDIR`, `LANG`, `HOMEBREW_PREFIX` (`sandbox::routes`, Task 1; from the daemon's environment at its start, each when set); then what the call is given (a binding's `fixed_env`; for a turn only, the values its routes read), less every name box sets itself; then, **last, so they win**, `HOME=<home>/box/home`, `BOX_HOME=<home>/box`, `BOX_TELEMETRY=0`, `DO_NOT_TRACK=1`, `NO_COLOR=1`, `RUSTUP_HOME` and `CARGO_HOME` (Decision 4). The names box sets itself are one list, `sandbox::routes::box_sets_itself` (Task 1): every `BOX_*`, the allowlist's six, `HOME`, `DO_NOT_TRACK`, `NO_COLOR`, `RUSTUP_HOME` and `CARGO_HOME`; a route on one of them is unplaced (Decision 28). Never `SSH_AUTH_SOCK`, a `DOCKER_*`, a cloud key or a `SMITHAGENTS_*` variable.
- The calls, every one seen on box 0.3.3 (the runs, and the coordinator's confirmations at the end of `R-B-FINDINGS-2026-12-08.md`; Decision 13), each in one function with its text pinned:
  - `box profile create sa-<id12> --with claude,<pack> --policy <policy> --tools <t1,t2> --option claude.host=anthropic --option agent.skip-permissions=true --option claude.path=<file>`, then `--option` and each of the seven imports off: `claude.import-skills=false`, `claude.import-settings=false`, `claude.import-app-state=false`, `claude.import-memory=false`, `claude.import-env=false`, `claude.import-mcp=false`, `claude.import-hooks=false`.
  - `box run sa-<id12> --no-banner -- <the program's args without --dangerously-skip-permissions>`.
  - `box runs history <box ID> --format json`.
  - `box profile clean sa-<id12> --box-id <box ID> --no-ask` (after a turn's record).
  - `box profile clean --all --no-ask` (the start sweep: `box: removed all N boxes`, or `box: no boxes found`, exit 0); `box profile clean sa-<id12> --no-ask` (the sweep's fallback: `box: removed N boxes of profile sa-<id12>`, or `box: no boxes found for profile sa-<id12>`, exit 0). A running box stops either, and nothing is removed (box's help).
  - `box profile delete sa-<id12> --no-ask` (`box: deleted profile sa-<id12>`, exit 0); `box --version` (`box 0.3.3`).
- `<pack>`: `anthropic` when the turn's sign-in is `ANTHROPIC_API_KEY`, else `claude-subscription` (`CLAUDE_CODE_OAUTH_TOKEN`); in `profile.toml`'s `packs` it is `"@box/anthropic"` (R-B6) or `"@box/claude-subscription"` (the confirmations). `<policy>`: `open`, `scoped`, `locked` (the agent's `sandbox.policy`). `<tools>`: the agent defaults' `strands_box.tools` at creation, joined with `,`.
- The profile's parts the daemon owns, rewritten before every turn (R-B6): the one model pack in `packs`; one table `[egress.sa-<n>]` per inject route, `n` from 1 in the route table's order, with `destinations = [hosts]`, `secret.ref = "env://NAME"` and, for a `{"name": H}` header, `secret.header = "H"`; one `[agent.env]` entry `NAME = { from = "env:NAME" }` per plain route. Once, at creation, for a worktree agent: the git grant (Decision 1).
- Times: a box call other than a turn is bounded by `BOX_CALL_FOR` = 30 s; the history read by plan 1's `RECORD_READ_FOR` (20 s) and `RECORD_MAX_BYTES` (16 MiB); the check by `SANDBOX_CHECK_FOR` = 10 s; a stop's grace is plan 1's `SANDBOX_STOP_GRACE` (10 s); the after-steps of a turn that ends while the daemon stops are bounded by `AFTER_TURN_WHEN_STOPPING` = 2 s; the start sweep by `SANDBOX_SWEEP_FOR` = 120 s.
- Sentences a person reads (the design's, exactly; LINE is box's error line, a path under the home folder written `~/…`):
  - `sandbox_folder_refused`: `Strands Box cannot guard a folder under /tmp or the home folder itself. Move the repository, or choose no sandbox.`
  - `sandbox_setup_failed` (502): `Strands Box could not set up this agent: LINE.` (LINE at most 200 characters).
  - `sandbox_program_unusable`: `Strands Box cannot run this runtime's claude (FILE): it needs Claude Code's native program, not a script.`
  - A turn's failure: box's error line becomes the failure's sentence, masked, `~/…`, at most 300 characters, after `claude exited with <status>. `.
- Sentences this plan writes (the design has none for these cases; plan 4 shows them):
  - `sign_in_not_carried(kind)` (Decision 11, Task 1): Strands Box `Claude Code's sign-in on this runtime is a variable Strands Box does not carry: it carries ANTHROPIC_API_KEY or CLAUDE_CODE_OAUTH_TOKEN only. In Settings, Sign-ins, assign Claude Code a token from claude setup-token, or add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`; Docker Sandboxes `Claude Code's sign-in on this runtime is a variable Docker Sandboxes does not carry: it carries ANTHROPIC_API_KEY only. Add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`
  - `sandbox_setup_failed` with a LINE the daemon writes: `Strands Box could not set up this agent: its profile could not be read.`, `…: its profile could not be written.` (Decision 25, Task 7), `…: its repository could not be read.`, `…: its branch has no folder of its own.` (Task 7), `…: its folder could not be read.`, `…: box did not answer in time.`, `…: box could not be started.` (Task 6).

**The checks each task runs** (the full check is the coordinator's):

- Every cargo command under `nice -n 10`, in the foreground, from the worktree's root.
- The touched crates' `--lib` whole (`nice -n 10 cargo test -p <crate> --lib`, with `--features test-util` for `smithagents-server`), plus each touched integration target whole (`--test <name>`).
- `nice -n 10 cargo fmt --all --check`.
- CLIPPY(crates) = `nice -n 10 cargo clippy -p <each touched crate> --all-targets --features <the crate's test-util, where it has one> -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`: exit 0, no `error` line, and the count of the six never rises.
- No task changes the wire, so none runs `contractgen`.
- Then the commit (one per task, in the style of `git log`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`). After it, the coordinator runs the full check, `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, judged by `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0` and the baseline count, never by pass counts.

## Decisions made while planning

The brief's seven questions first (each a proposal; the coordinator rules), then the carries, then the rest. *Cost* is what a wrong call costs.

1. **A boxed worktree agent's branch has a folder of its own** (question 1, R-B1). The narrowest grant that commits is the branch's ref folder, and `agent_branch` puts every agent's branch in `refs/heads/agent/`. So the service asks the adapter (`SandboxAdapter::own_branch_folder`, Task 2) and, when it says so, names a worktree agent's branch `agent/<hex8>/<slug>` (the agent id's first 8 hex digits; `agent/<slug>-<hex8>` for every other agent, as today). A branch the caller chose (`opts.branch`: an intent's `intent/<slug>`, or its retry `intent/<slug>-<hex>`) gets the same folder after its first segment: `intent/<hex8>/<slug>`; a one-segment name `fix` becomes `agent/<hex8>/fix`. The name is checked again after the change (`git::is_valid_branch_name` and `MAX_BRANCH_BYTES`; else `InvalidBranch`). The grant is the branch's parent folder, `refs/heads/agent/<hex8>` (and `logs/refs/heads/agent/<hex8>`), so a boxed agent can move its own branch and no other; `main`, tags and other agents' branches stay closed. The worktree's own `worktrees/<name>` is read from the worktree's `.git` file (`gitdir: …`), never guessed from the branch. Agents without a sandbox keep today's names. *Cost:* a boxed agent's branch looks different (`agent/1a2b3c4d/mercury`); an app that parses branch names (none does today) would meet a second shape. Accepting the shared folder instead would let one boxed agent move every other agent's branch of the repository.
2. **`packed-refs.lock`** (question 2): git prints `error: Unable to create '…/packed-refs.lock': Operation not permitted` inside the box, on git's own stderr, which Claude Code's Bash tool captures into the agent's conversation; it never reaches box's stderr, so the turn's sorter never sees it and does nothing with it. The brief is unchanged (`SANDBOX_SENTENCE` already says a refused command is said and not retried; `DEPENDENCIES_IN_SANDBOX` already says not to fetch). The guide (plan 4) says: "In Strands Box, git prints an error about `packed-refs.lock` after each commit or branch change; the change is made. A boxed agent cannot delete a branch or fetch." *Cost:* an agent may spend a step on the line; a brief sentence later.
3. **A plain route may carry any value; the run's folder goes with the record** (question 3, R-B6). Whether a variable is a secret is not known (every `[agent_env]` value is the person's choice), and a plain route is the person's "the agent can read this value". Box writes a plain route's value into `<BOX_HOME>/r/<box ID>/box.toml` (0644 in a 0700 folder of the daemon's home). So the turn's sorter names the box (`SandboxRun::run_id`) the moment box's first line names it, and after the turn the adapter cleans the box (`profile clean … --box-id … --no-ask`) right after its record is read, **also when the record could not be read** (the design left that one to the sweep; cleaning at once keeps a value off the disk sooner, and the record is already lost). The daemon keeps no list of boxes: whatever a turn did not clean (a clean refused or cut by a stop, a turn whose box ID was never read, a daemon that died during the turn) is cleaned at the next start, where the sweep runs one `box profile clean --all --no-ask` over the daemon's own box home (Decision 6); closing deletes the profile with every box of it. So a plain route's value stays in box's run folder until that turn's box is cleaned, right after its record, or at the daemon's next start. The guide (plan 4) says so beside the route editor. *Cost:* a plain value can sit on disk in the daemon's home until the next start.
4. **`cargo`: the daemon gives box `RUSTUP_HOME` and `CARGO_HOME`** (question 4, R-B7) on every box call: the daemon's own values when they are set at its start, else `<the person's home>/.rustup` and `<the person's home>/.cargo`, each only when that folder exists (a grant on a missing path can be refused). They are paths, not secrets; box gives the agent none of its environment. `cargo` is not refused or removed from the tools. A toolchain installed after an agent's profile was made reaches only agents made after it (R-B7: the pack takes its links at the first run); the guide says so. *Cost:* if box's cargo pack reads more of `~/.cargo` than `bin`, an agent can read it; R-B7 saw only `bin`.
5. **Stopping** (question 5, R-B4) needs no new code in `GroupKiller`: the runner's `give_up` already sends TERM to box's group and waits `stop().grace` (`SANDBOX_STOP_GRACE`, 10 s) through `GroupKiller::stop_after`, and the guard's drop sends KILL to the group. Box passes TERM to the agent and the Shell's children (which run in groups of their own) and ties them to itself, so KILL to box's group ends them all (R-B4); that is box's and is not emulated: a shell script cannot tie children of other groups to itself. Task 11's test pins what the daemon does with the adapter's own grace (TERM first; box alive past the runner's 2 s; KILL once the grace is over), with `fake-box` in its `hold-term` mode (it records each TERM and goes on, and waits on a child that ignores TERM, as R-B4's Shell command did), the pid-file and term-file pattern of `a_dropped_sandboxed_turn_waits_the_adapter_s_grace_before_kill`. The grace rests on `GroupKiller` as it is; nothing here is built on a change to `child_env.rs`'s `has_ended`. **At the daemon's stop box's grace is cut short.** The turn's stream is dropped, so the runner sends TERM and waits in `give_up`; but the runner is an untracked task, which `tasks.shutdown` (5 s) does not wait for. The turn's after-steps run first, bounded by `AFTER_TURN_WHEN_STOPPING` (2 s, Decision 16): the record is read while box may still be ending, so it is kept as read and may lack box's last entries, and the clean is refused while box still runs and is left to the next start's sweep. Box's group is KILLed when the runtime drops the runner's task, after `run()` returns (after the after-steps, the engine's removals, the other shutdowns and the store's close). *Cost:* at a stop, a record that may lack its last entries; nothing in safety.
6. **`box profile clean`** (question 6): after each turn's record (`--box-id`, `--no-ask`, `BOX_CALL_FOR`); on any refusal (box's "still running", a non-zero exit, a timeout) the line `a Strands Box run was not cleaned; left to the sweep` is logged with the agent id only, and the turn's outcome does not change. The start sweep (Task 10), after deleting the profiles of agents no longer open, runs **one** `box profile clean --all --no-ask` (`BOX_CALL_FOR`) when an `sa-` profile is left: every finished box of the daemon's box home is cleaned, whether or not its ID was ever read, at the cost of one call whatever the number of agents (seen on box 0.3.3: `box: removed all N boxes`, or `box: no boxes found`, exit 0). The box home is the daemon's own: a profile there that is not named `sa-` and 12 hex digits is not one the daemon made, so it is never deleted, but its finished boxes are cleaned with the rest. Only when that call is refused or fails (a box still runs: one left by a daemon that was killed) does it fall back to `box profile clean sa-<id12> --no-ask` for each kept profile in agent-id order (the profiles' names sorted), each under `BOX_CALL_FOR`, all under the service's `SANDBOX_SWEEP_FOR` (120 s); each refusal is logged by agent id. A sweep cut by its 120 s leaves the profiles after the cut to the next start, which begins again at the first: the order is fixed, and this is the rare path. Closing runs `box profile delete sa-<id12> --no-ask`, which removes the profile with its boxes; a refusal is plan 1's `sandbox not removed; left to the sweep`. *Cost:* while a box from a killed daemon still runs, each start costs one call more per kept profile.
7. **The owner's calls this plan builds in**: the section below.
8. **`prepare` runs outside the creation lock, in a task of its own** (item 1, M4, M5). Under the lock: the name, the colour and the id are chosen and held in `Inner::making` (B4's reservation, now shared with containers), the folder or worktree is made. Outside it: the provider's `guards` is checked again for the isolation actually made (M5), then the sweep gate is waited for (Task 4b adds it) and `prepare` runs. Under the lock again: the repository is read again (a worktree agent's repository that lost source control is `NeedsSourceControl`; a folder agent's that gained it is `InvalidIsolation`, `A folder is for a repository without source control.`), then the row is inserted. Any failure after a successful `prepare` asks the adapter to `remove(discard: true)` (M4) and takes back the worktree under the lock (`discard_unsaved`). The making after the checks runs in a spawned task, as `create_container_agent`'s does, so a request that is dropped cannot leave a profile and a worktree with no row. Unsandboxed creation is unchanged. *Cost:* none in behaviour; a slow `prepare` no longer holds every repository's creation.
9. **A sandboxed run holds the program only on a usage limit** (item 2; decision 207's correction). `RunWatch::sandboxed()`: an answer counts (it lifts as any does); a `rejected` usage-limit reading is read **first** and counts, beside a refusal too (it is the account's own limit, read from the API through the tool's proxy, and the host's agents use the same assigned sign-in); after it, a refusal is `NotCounted` whether or not the program began, and a run that failed before it began is `NotCounted` (the tool's proxy, its pack or its own failure may have caused them); a run that began and failed with neither is `Answered`, as any run's. `note_turn` stays skipped. `docs/sign-ins.md`'s "What a turn tells the sign-in service" says so. *Cost:* a key refused inside a box holds nothing, so the queue keeps starting sandboxed agents on it until a host turn is refused and holds; each such start fails at once.
10. **The sign-in a sandbox carries** (item 3). The route table's `sign_in` keeps only the variables the tool carries: Strands Box `ANTHROPIC_API_KEY` and `CLAUDE_CODE_OAUTH_TOKEN`; Docker Sandboxes `ANTHROPIC_API_KEY`. The program's other sign-in variables in the environment (`ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN`, the Bedrock and Vertex switches, …) go to a new list `uncarried`, never to `held_back` (no route can pass them: plan 1's `SIGN_IN_RULE`). When `ANTHROPIC_API_KEY` is there it is the sign-in and the token is not given. *Cost:* a runtime whose key goes through `ANTHROPIC_BASE_URL` reaches Anthropic's own host from a box; the guide (plan 4) says so.
11. **The refusal when the sign-in is a variable the tool does not carry** (item 3's re-read of I2's sentence). Plan 1's `SIGN_IN_NEEDS_VARIABLE` says the sign-in "is kept in a folder or in the machine's own login", untrue of a runtime signed in with `ANTHROPIC_AUTH_TOKEN` or Bedrock's variables. So the check is: `sign_in` not empty passes; else `uncarried` not empty is `sandbox_sign_in_needs_variable` with `sign_in_not_carried(kind)`: Strands Box `Claude Code's sign-in on this runtime is a variable Strands Box does not carry: it carries ANTHROPIC_API_KEY or CLAUDE_CODE_OAUTH_TOKEN only. In Settings, Sign-ins, assign Claude Code a token from claude setup-token, or add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`; Docker Sandboxes `Claude Code's sign-in on this runtime is a variable Docker Sandboxes does not carry: it carries ANTHROPIC_API_KEY only. Add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`; else `SIGN_IN_NEEDS_VARIABLE`, unchanged. Both end with plan 1's warning (decision 205, I2): a key added to Secrets reaches every Claude Code agent of the runtime, not only the sandboxed one. Whether a setup token works for Docker Sandboxes stays R-S7's (plan 3). *Cost:* one more sentence for plan 4 to show.
12. **The header a route puts its value in** (Strands Box). `{"name": H}` is `secret.header = "H"` (R-B6); `bearer` writes no `header` key (box 0.3.3's profile guide and every shipped bearer pack write a bearer token so; not yet seen on the wire, which is R-B2's). Box 0.3.3 has **no key for `token` or `basic_auth`** (confirmed), so for Strands Box such a route is **unplaced**: `RouteTable::unplaced` (Task 1) holds its name with `Unplaced::Header`, and it is given to nothing. It is never put in `held_back`, whose sentence (`Not given to this sandboxed agent: NAME. Give each a route in Settings to pass it.`) is untrue of a route that exists; the record's `held_back` stays the names with no route. Docker Sandboxes' arm is unchanged here (its inject routes stay in `held_back`; plan 3 moves them, and its `basic_auth`, to `unplaced`). **For the owner:** the design's "says so" for a header the tool cannot place (a sentence beside the route, and a refusal at the route's save) waits for plan 4: no screen or client reads a record before it, and this plan changes no wire; "For later plans" hands plan 4 the record member and the two sentences. Plan 1's `the_four_outcomes_for_strands_box` and `gh_route()` use a `token` route: Task 1 changes them to `bearer` (GitHub's API takes `Authorization: Bearer` for every token), which hides no regression (the inject path stays pinned by the bearer route) and pins a `token` route as unplaced. *Cost:* a `token` or `basic_auth` route reaches no boxed agent, and a record between this plan's merge and plan 4's omits its name, read by no screen; a wrong default for `bearer` fails that host's requests and leaks nothing (the value goes only to the route's hosts).
13. **Every text box is given or read is pinned in one place, and one is still unseen.** The runs saw the create options, `run`, `runs history`, `profile clean --box-id --no-ask`, the `@box/anthropic` word in `packs`, `[egress.sa-N]` and `[agent.env]`, the stderr lines and the record's JSON. The coordinator's confirmations on box 0.3.3 (the last two sections of `R-B-FINDINGS-2026-12-08.md`) saw the rest, each one function or constant pinned by a unit test, which `fake-box` follows: the `--version` line `box 0.3.3` (`version_of_line`: the first `MAJOR.MINOR.PATCH` of the first line); `profile delete <name> --no-ask` answering `box: deleted profile <name>` (`delete_args`); `claude.import-mcp=false` and `claude.import-hooks=false` accepted (`CREATE_IMPORTS_OFF`); the subscription pack's word `@box/claude-subscription` (`SUBSCRIPTION_PACK`); `packs` a top-level array, first in the file (`PACKS_KEY`); the grant tables' keys `read` and `write` (`grant_tables`); `profile clean <name> --no-ask` and `profile clean --all --no-ask` with their answers (Task 10); and that no route key names a scheme (no key for `token` or `basic_auth`: Decision 12). **Still unseen: the bearer form on the wire** (a route with no `secret.header` is how box's bearer packs are written; which header box then sends is R-B2's). **These `fake-box` texts are the fake's own**, found nowhere in `recordings/box/`; the daemon reads only each one's exit code, except a refused create's stderr, whose text the tests give:
  - `box: error: BOX_HOME is not set` (exit 2) and the default `could not start Claude Code` of a refused `profile create` (Task 6);
  - `box: error: could not delete NAME` (Task 6), and R-B4's `--no-ask` sentence on `profile delete` (seen only for `clean`) and with `box: error: ` before it (the findings quote it bare);
  - `box: error: no box ID` of a refused `runs history` (Task 9);
  - the refusal of a whole-profile or `--all` clean while a box runs (box's help says such a clean is refused; the words were seen only for `--box-id`, R-B4) (Task 10).

  The `run` stderr lines, `✓ Wrote profile NAME.`, the `--box-id` clean's answers and the delete's answer are box's. The result word of a denied entry is documented, not seen (`deny`, `DENIED_RESULT`).
14. **No migration** (item 11): no `SandboxKind` word is added and no column; the daemon keeps no list of boxes, and the sweep reads box's profile folders and the store's open agents. *Cost:* none.
15. **The bounded check, Check's lock and the minimum version** (item 4, M3; Task 4a). `answer` bounds `adapter.check` by `SANDBOX_CHECK_FOR`; one that does not answer in time is held `unknown` with plan 1's sentence `LABEL could not be checked. Press Check.` (`decided(kind, SandboxState::Unknown, could_not_be_checked(kind))`), so a person reading the `unknown` status gets a sentence, and `ready` refuses with it through its existing path, unchanged. `check()` takes `tool.checking` and uses an answer taken after the press, else checks. The service compares a `ready` answer's version with the provider's `min_version` (`too_old` with plan 1's sentence), so no adapter repeats the manifest's minimum. *Cost:* none.
16. **The after-steps while the daemon stops** (item 5): when the daemon's token is cancelled, `after_turn` is bounded by `AFTER_TURN_WHEN_STOPPING`; one cut off is kept `unreadable` (plan 1's sentence) and its box is left to the next start's sweep (Task 4b). Otherwise the after-steps run whole (the history's 20 s and the clean's 30 s bound them). *Cost:* a record lost at a stop, said as unreadable.
17. **`found_nothing` is skipped for a sandboxed place** (item 6): a `Spawn` `NotFound` there is the tool's file, never the program's. *Cost:* none.
18. **The start sweep is generic, with a gate** (item 8). `SandboxAdapter::sweep(&self, file: &Path, keep: &[AgentId])` (corrected by decision 223: the service hands over the file its lookup found, as `check` and `prepare` take it; the adapter never looks for its tool) removes what the tool holds for any agent not in `keep` (the open agents of its kind: a closed agent and one with no row are both left out) and what earlier turns left. The service runs it once at the start for each honoured, enabled tool whose file is found, in a task under `SANDBOX_SWEEP_FOR`, behind a gate that `prepare`, `before_turn` and `remove` wait for (as the engine's start sweep does), so a profile being made is never swept (Task 4b). Strands Box's sweep (Task 10, Decision 6) runs no box when its profiles folder holds no `sa-` profile. *Cost:* the first sandboxed creation of a run waits for the sweep.
19. **The run is held once** (item 9, M2): `TurnPlace::Sandboxed(Arc<SandboxRun>)`.
20. **A per-turn stderr sorter** (the seam changes: "Where the design is wrong", 1). `SandboxAdapter::stderr_line` becomes `stderr_sorter(&self, run: &Arc<SandboxRun>) -> Box<dyn StderrSorter>`; the sorter sees the turn's lines in order, may name the tool's run in `SandboxRun::run_id`, and gives the failure's sentence; a run with a sorter waits for its stderr reader on a clean exit too. A `ToolError` line is no longer kept in the tail: it is the sentence (`<word> exited with <status>. <sentence>`), so no tool line is said twice. The test adapter's sorter gives its first error line as it is, so plan 1's `the_tool_s_stderr_is_sorted` holds. *Cost:* plan 3 implements one method more.
21. **The program file box is given** (R-B5). `SandboxedAgent` gains `made_with: Option<MadeWith>` (the program's file and version as the program check found them, Strands Box's tools, the route table's sign-in names), set for `prepare` only. The adapter follows a mise shim (the found file's folder is named `shims` and `<that folder>/../installs/claude/<checked version>/claude` exists: R-B5's layout) and passes the file as found otherwise (not canonicalised: box treats a link as it chooses). The file must begin as a native program (Mach-O, universal or ELF: `is_native_program`), else `sandbox_program_unusable`. Integration tests give the program check a stand-in shim and lay a non-script file with an ELF header in the installs folder, which nothing runs (`fake-box` runs `fake-claude` itself). A Claude Code update after the agent was made changes nothing in its profile: its turns run the version it was made with while that file is there, and fail with box's error once it is gone; the guide says to make a new agent then. *Cost:* an agent whose program was removed by an update stops working until it is replaced.
22. **The manager never runs an isolation provider's command.** The plugin manager checks every command of a plugin when its status is read, with the base allowlist (the person's `HOME`) and an agent binding's `fixed_env` only: with the box manifest embedded it would run `box --version` without `BOX_TELEMETRY=0 DO_NOT_TRACK=1`. So the manager's check of a command that an isolation binding names only finds it (`UnknownVersion` with its path, read as not needing set-up, or missing), never runs it (Task 12); the sandbox service's check, with box's environment, is the one that runs `box`. *Cost:* the plugin's own status shows no version for `box`; the programs status shows it.
23. **Who reads `fixed_env`.** The adapter carries `BOX_TELEMETRY=0` and `DO_NOT_TRACK=1` itself on every call (the check and the sweep are given no agent, so no binding's `fixed_env`), and gives box the agent's `fixed_env` where it has one, less the names box sets itself (Decision 28: the manifest's two are set by box's own names anyway). *Cost:* none.
24. **A profile's creation that fails after `create`** (a grant that cannot be written) deletes the profile before answering, so `prepare` leaves nothing behind on its own refusal. *Cost:* none.
25. **What `before_turn` refuses.** A profile whose `profile.toml` cannot be read or written is `sandbox_setup_failed` with `Strands Box could not set up this agent: its profile could not be read.` (or `written`). The ref folders of a worktree agent's grant are made again before every turn (`create_dir_all`), since `git pack-refs` can remove an empty one and box drops a grant on a path that does not exist (R-B1). *Cost:* none.
26. **A repository whose refs are a reftable** has no ref folder to grant; it is not detected. Its first commit in the box fails with git's own words in the agent's conversation; the guide (plan 4) says Strands Box guards a worktree of a repository with files refs only. *Cost:* a confusing first turn for such a repository.
27. **The guide is plan 4's** (the design gives `docs/sandboxes.md` to plan 4). This plan writes only `docs/sign-ins.md`'s sentence (Task 1); every sentence the guide must say of what is built here is in "For later plans".
28. **Box's own names win, and a route on one is unplaced** (pre-flight F7). A route's variable can be named anything a secret can (`route_refusal` checks a valid name, no repeat, not a sign-in variable), so a routed `BOX_HOME`, `BOX_TELEMETRY` or `DO_NOT_TRACK` would otherwise move box's home or turn telemetry on for a turn. One list, `sandbox::routes::box_sets_itself` (Task 1: every `BOX_*`, `BOX_ENV_ALLOWLIST`'s six, `HOME`, `DO_NOT_TRACK`, `NO_COLOR`, `RUSTUP_HOME`, `CARGO_HOME`), is used twice: `route_table`'s Strands Box arm puts a route on such a name in `unplaced` as `Unplaced::ToolsOwnName` (given to nothing, never into box's environment); and `BoxEnv::with` (Task 5) drops such a name from what it is given and sets box's own names last, so they win whatever reaches it. `BOX_ENV_ALLOWLIST` is that list's, not a second one. No refusal at the route's save in this plan (plan 4's, with Decision 12's). *Cost:* a person's variable named like one of box's is not given to a boxed agent; plan 4 says to rename it.

### Where the design is wrong (the runs and the code hold)

1. **A stateless stderr sorter cannot sort box's stderr.** Box's notes run over several lines; the lines after the first are indented and name host paths without `box:` (B1-turn.err, P0). And the box ID is on a line of the turn, which a stateless `stderr_line(&self, line)` cannot give back to that turn's `after_turn`. So the seam gets a per-turn sorter (Decision 20).
2. **The narrow grant is the branch's folder, not `refs` and `logs`** (R-B1: `refs` and `logs` whole let the agent move `main`), and it needs no `deny_write`: no write grant reaches `config`, `hooks`, `packed-refs` or another worktree. The design's `[filesystem] deny_write` is not written.
3. **The product's branch names share one folder** (R-B1), so a narrow grant needs a folder per boxed agent (Decision 1); the design did not know it.
4. **Every ref update in the box prints an error and deleting a branch fails** (`packed-refs.lock`, R-B1); the design did not know it (Decision 2).
5. **A plain route's value is written to disk by box** (R-B6). The design says "the file holds a variable's name and never a value", true of `profile.toml` and false of the run's `box.toml` (Decision 3).
6. **`cargo` needs `RUSTUP_HOME` and `CARGO_HOME`** from the first run of the profile (R-B7); the design's "a tool that needs the person's home is not offered until then" is answered by Decision 4.
7. **TERM alone may never end box** (R-B4: a Shell command that ignores TERM keeps box waiting). The design's "TERM, KILL after 10 seconds" is right and is what the runner does; the design's reason ("box took up to 4 seconds") is not the only one.
8. **`box runs list sa-<id12> --format json`** (the design's fallback when stderr has no box ID) was never run and its JSON is unknown: it is not used. A turn whose stderr names no box ID keeps an `unreadable` record and cleans nothing then (box made no box, or the daemon cannot name it); the next start's `box profile clean --all --no-ask` removes such a box (Decision 6).
9. **The manager would run `box --version` without box's environment** once the manifest is embedded (Decision 22); the design assumed the sandbox service's check was the only one.
10. **The check and the sweep are given no `fixed_env`** (the seam's `check(&self, file)`), so the adapter carries the two telemetry variables itself (Decision 23).
11. **`SIGN_IN_NEEDS_VARIABLE` is untrue for an uncarried variable** once the sign-in check is narrowed (Decision 11).
12. **`fake-box` cannot be steered by variables** (the design's "answers its version by a variable", `FAKE_BOX_EXIT`): the daemon gives box only `BOX_ENV_ALLOWLIST` and its own names, so no variable of a test reaches it. It reads a control folder beside itself, as `fake-docker` does, and records the values of box's own non-secret variables (`BOX_TELEMETRY`, `DO_NOT_TRACK`, `NO_COLOR`, `HOME`, `BOX_HOME`, `RUSTUP_HOME`, `CARGO_HOME`) beside the names of the rest, so a test can see `BOX_TELEMETRY=0` on every call.
13. **A record that cannot be read leaves its box to the sweep** (the design); here it is cleaned at once (Decision 3).
14. **The design's route example (`"header": "token"` for `api.github.com`) assumes box places every header.** Box 0.3.3 has a key for a named header only (no key is the bearer form); there is none for `token` or `basic_auth`, so such a route is unplaced for Strands Box (Decision 12), and the design's sentence and refusal for it wait for plan 4. This changes plan 1's merged `the_four_outcomes_for_strands_box` (its `GH_TOKEN` route becomes `bearer`).
15. **The design's sweep cleans what the daemon named.** A box whose ID line was never read (the daemon died, or box's first line was cut) would then keep a plain route's value until the agent is closed. Box 0.3.3 cleans every finished box of a box home in one call (`profile clean --all --no-ask`, seen), so the start sweep runs that, and the daemon keeps no list of boxes (Decision 6).

### The owner's calls this plan builds in

- 4. Strands Box wraps a worktree in place with a narrow grant on the repository's git folder (`hooks` and `config` closed): built as R-B1 found it, with a branch folder per boxed agent (Tasks 2, 7). *Cost if wrong:* Strands Box guards folder agents only, one manifest word (`guards`).
- 5. One profile per agent in the daemon's own `BOX_HOME`, every import off, the policy fixed at creation, tools `git` unless chosen (Task 6). *Cost if wrong:* one profile per daemon would share sessions, memory and instructions between agents.
- 6. A box per turn, cleaned after its record is read, and at the next start what a turn did not clean (Tasks 9, 10, 11). *Cost if wrong:* rules that count over time restart at each turn.
- 11 and 25. An API key first; the subscription token offered, "not yet tried with a real key" until R-B3 (Tasks 1, 7; the words are plan 4's). *Cost if wrong:* a person may choose a sign-in that fails at its first turn.
- 12. SmithAgents never runs `box telemetry` or any global box setup; telemetry is off per call by environment (Tasks 5, 12). *Cost if wrong:* none in safety.
- 19. The minimum is the version of the real runs, `0.3.3` (Tasks 4a, 12). *Cost if wrong:* an older box that works is refused as too old.
- 20. A folder under `/tmp`, or the home folder, is refused before box runs (Task 6). *Cost if wrong:* none: box refuses them itself, less clearly.
- 21. Box runs with a `HOME` of the daemon's own, and only the person's `RUSTUP_HOME` and `CARGO_HOME` paths reach it (Tasks 5, 6; Decision 4). *Cost if wrong:* a tool pack that reads another part of the person's home fails until it is given.

### Files shared with other branches (each named in the task that touches it)

- `feat/hosts-through-plugins` (A3 plans 2a to 4): this plan does **not** touch `PluginManager::launch`'s notes loops, `manager/status.rs`, `core/plugin.rs`, `core/event.rs`, `core/lib.rs`, `tools/contractgen` or the secrets service. It touches `crates/server/src/plugins/manager.rs` in `command_state` only and `crates/server/src/plugins/manager/commands.rs` in `Checking::run` (Task 12), away from plan 2a's hunks: mechanical. `crates/server/src/service/error.rs` is not touched (plan 2a adds `ServiceError::Host`). `crates/server/src/plugins/embedded.rs` and the six embedded-id assertions (Task 12) would conflict only if an A3 plan embeds a plugin too; the merge then lists both.
- `crates/server/tests/plugin_e2e.rs` (Task 12): `the_real_daemon_runs_packed_wasm_plugins_and_survives_a_panic` gains `"strands-box"` in its ids list and its in-process arm, and a `strands-box` assertion; plan 2a Task 3 edits the `github` provides assertion of the same test, about 20 lines below: separate hunks, a mechanical merge.
- `crates/smithagentsd/src/main.rs`, `crates/smithagentsd/src/remote_ops.rs` and `crates/smithagentsd/tests/daemon_process.rs` (Task 12): the daemon's start, `WRAPPER_FLAGS` and two canary tests; a few lines each, beside the engine's and plan 1's sandbox lines.
- `docs/sign-ins.md` (Task 1): one sentence of "What a turn tells the sign-in service".

## Review Focus

1. **A boxed agent can move no other agent's branch, and its own still commits.** The grant names only the agent's own ref folder and log folder, both made again before each turn, and its own `worktrees/<name>` read from its `.git` file; two boxed agents of one repository get two folders (Task 7: `the_grant_names_only_this_agent_s_folders`, `the_ref_folders_are_made_again_before_a_turn`; Task 2: `two_boxed_worktree_agents_get_branches_in_folders_of_their_own`).
2. **No value or path reaches the log, an argument or `profile.toml`.** Route values go only into box's environment for `run`; the profile names variables; box's stderr (host paths, grants) is masked, `~/…`, cut and never logged; the record is kept masked (Task 7: `the_rewrite_names_variables_and_never_a_value`; Task 8: `box_s_notes_and_their_indented_lines_are_dropped`; Task 11: `no_value_or_box_path_reaches_the_log_an_argument_or_the_profile`).
3. **Every box call carries box's environment and nothing more.** `--version`, `profile create`, `run`, `runs history`, `profile clean`, `profile delete` and the sweep's calls all carry `BOX_TELEMETRY=0`, `DO_NOT_TRACK=1`, the daemon's own `HOME` and `BOX_HOME`, and never `SSH_AUTH_SOCK`; the manager never runs `box` and no route or binding can replace box's own names (Task 1: `a_route_on_a_name_box_sets_itself_is_unplaced`; Task 5: `every_box_call_carries_box_s_environment_only`, `box_s_own_names_win_over_what_it_is_given`; Task 11: `every_call_of_an_agent_s_life_carries_box_s_environment`; Task 12: `the_plugin_manager_never_runs_box`).
4. **A stop, a refused clean or a crash leaves nothing for ever.** A box that ignores TERM is killed after the grace; a clean refused because box still runs, and a box whose ID was never read, are cleaned by the next start's one `profile clean --all` (or, when that is refused, each kept profile's clean); a profile of a closed agent or of no row is deleted by the sweep; the sweep waits for nothing being prepared and nothing is prepared while it runs; a creation that fails after `prepare`, or whose request is dropped, removes the profile and the worktree (Task 11: `a_dropped_boxed_turn_terms_box_and_kills_it_after_the_grace`; Task 9: `a_clean_refused_while_box_runs_is_left_to_the_sweep`; Task 10: `the_sweep_cleans_every_finished_box_in_one_call`, `a_refused_clean_all_falls_back_to_each_kept_profile_in_order`, `the_sweep_deletes_closed_and_unknown_profiles_and_keeps_open_ones`; Task 4b: `the_start_sweep_keeps_open_agents_and_holds_preparing_until_it_ends`; Task 2: `a_creation_that_fails_after_prepare_removes_the_sandbox_and_the_worktree`).
5. **A sandboxed run never holds the host's agents wrongly, and a vanished tool is never charged to Claude Code.** A refused sandboxed run (before or after the program began) and one that failed before it began hold nothing; its usage limit does, beside a refusal too; a missing `box` leaves Claude Code's check alone (Task 1: `a_sandboxed_refusal_after_the_program_began_counts_nothing_and_its_usage_limit_still_holds`, `a_refused_sandboxed_turn_holds_nothing_and_its_usage_limit_holds`, `a_sandboxed_turn_whose_tool_is_gone_leaves_the_program_s_check_alone`).

## For later plans

Read by the planners of plans 3 and 4; this plan builds none of it.

- **Plan 3 (Docker Sandboxes)** implements the seam this plan changed: `stderr_sorter` (a per-turn `StderrSorter`), `sweep(keep)`, and `own_branch_folder` (false: its branch is made at creation by call 27). It reuses `RunWatch::sandboxed`, the narrowed sign-in (its `carried_sign_in` is `ANTHROPIC_API_KEY` only; `sign_in_not_carried(DockerSandboxes)` is written), the bounded check and its minimum, the start sweep and its gate, `MadeWith`, `AFTER_TURN_WHEN_STOPPING`, and the creation outside the lock (its per-repository lock goes around its own git writes; the shared `Making` reservation is there). Its embedded manifest follows Task 12's pattern, including the manager's no-run rule (already general). **Its routes move to `unplaced`:** Docker Sandboxes' `basic_auth` routes and its inject routes it cannot place leave `held_back` for `RouteTable::unplaced` with `Unplaced::Header` (this plan leaves Docker's arm as plan 1 made it), and names Docker Sandboxes sets itself, if any, get a list of their own beside `box_sets_itself` (`Unplaced::ToolsOwnName`).
- **Plan 4 (the app and the guides)** says, in `docs/sandboxes.md` and beside the controls:
  - A boxed worktree agent's branch sits in a folder of its own (`agent/<hex8>/<name>`, `intent/<hex8>/<slug>`), so it can move its own branch and no other.
  - "In Strands Box, git prints an error about `packed-refs.lock` after each commit or branch change; the change is made. A boxed agent cannot delete a branch or fetch."
  - A plain route's value is written by Strands Box into the turn's run folder in the daemon's home: a plain route's value stays in box's run folder until that turn's box is cleaned, right after its record, or at the daemon's next start; closing the agent removes all of it.
  - `cargo` works in a box made after Rust was installed; a toolchain installed later reaches only agents made after it.
  - The sign-in refusals of Decision 11 end with plan 1's warning that a key in Secrets reaches every Claude Code agent of the runtime.
  - The sign-ins a box carries: `ANTHROPIC_API_KEY` first, `CLAUDE_CODE_OAUTH_TOKEN` "not yet tried with a real key" (R-B3); `ANTHROPIC_BASE_URL` and the other sign-in variables do not reach a box; the subscription pack adds the token to every request to `api.anthropic.com` from any program in the box.
  - **The unplaced routes (Decisions 12 and 28).** Plan 4 adds the record's member (`unplaced`, each name with its reason: a wire change then; the record's `held_back` stays the names with no route), shows its two sentences, and builds the design's refusal at the route's save for both reasons:
    - `Unplaced::Header`: `Strands Box cannot place the header of NAME, NAME: change each route's header to bearer or a named header.`
    - `Unplaced::ToolsOwnName`: `Strands Box sets NAME, NAME itself, so a route of that name is not given: rename the variable.`
  - A `token` or `basic_auth` route is not given to a Strands Box agent; `bearer` and a named header are passed.
  - After a Claude Code update removes the version an agent was made with, its turns fail with box's error: make a new agent.
  - Strands Box guards a worktree of a repository whose branches are files (not a reftable).
  - A refused or before-it-began sandboxed run holds nothing; its usage limit holds Claude Code as any run's does.
- **The coordinator:** R-B2 shows the bearer form on the wire (which header box sends for a route with no `secret.header`), the one text Decision 13 still lists as unseen. `sandboxes-later-plans.md` already holds the plan 3 item above (Docker's `basic_auth` and inject routes to `unplaced`) and the plan 4 item (the record's `unplaced`, its two sentences, the refusal at the route's save); this plan does not edit that file.

---

## Tasks

Tasks 1 to 4b change what every sandbox tool shares and are built against the test adapter (`FakeSandbox`); Task 4 is two tasks, 4a and 4b, each its own commit. Tasks 5 to 10 build Strands Box's pieces as public items of `sandbox::strands_box`, each tested against `fake-box`. Task 11 makes them the adapter; Task 12 gives it to the daemon.

### Task 1: The sandboxed turn's hold, the sign-in a sandbox carries, and a vanished tool

Items 2, 3 and 6 of the carries; Decisions 9 to 12, 17 and 28.

**Files:**
- Modify: `crates/server/src/program_hold.rs` (`RunWatch::sandboxed`, `RunWatch::failed`; unit tests)
- Modify: `crates/server/src/service/turn.rs` (`drive_turn` marks a sandboxed watch; `run_turn`'s comment on what counts)
- Modify: `crates/server/src/sandbox/routes.rs` (`RouteTable::uncarried`, `RouteTable::unplaced`, `Unplaced`, `carried_sign_in`, `BOX_ENV_ALLOWLIST`, `box_sets_itself`, the API key first, Strands Box's headers and box's own names; unit tests, `docker_sandboxes_holds_inject_routes_back_until_r_s10` included)
- Modify: `crates/server/src/service/sandboxes.rs` (`sign_in_check`, `sign_in_not_carried`, used by `check_new_sandbox` and `sandbox_place`; a unit test)
- Modify: `crates/server/src/service/mod.rs` (`sign_in_not_carried` joins the existing `pub use sandboxes::{…}` beside `SIGN_IN_NEEDS_VARIABLE`, as plan 1 made its sentence reachable, so the integration test can call it)
- Modify: `crates/server/src/harness/programs.rs` (`Programs::run_turn`: no `found_nothing` for a sandboxed place)
- Modify: `crates/server/tests/sandboxed_agents.rs` (`SxSetup::holds`, `Sx::hold_of`, `Sx::request_with_gone_tool`, `gh_route` to `bearer`, three tests)
- Modify: `docs/sign-ins.md` ("What a turn tells the sign-in service": the sandboxed sentence)

**Interfaces:**
- Consumes: `RunWatch`, `RunEnd`, `HarnessEvent::{AssistantText, Refusal, RateLimit, Failed}`, `route_table`, `place`, `SecretRoute`, `RouteKind`, `RouteTable`, `SandboxCode::SignInNeedsVariable`, `SIGN_IN_NEEDS_VARIABLE`, `ProgramService::with_holds`, `Programs::new(service, tasks)`, `TaskScope::active_count`.
- Produces:
  - `impl RunWatch { pub fn sandboxed(&mut self) }`: the run is a sandbox tool's. `failed()` then reads, after an answer (`answered`, as for any run), a `rejected` usage-limit reading first (`Limit`, beside a refusal too); then a refusal is `NotCounted` whether or not the program began; then a run that began is `Answered` and one that never began `NotCounted`.
  - `pub struct RouteTable { …, pub uncarried: Vec<String>, pub unplaced: Vec<(String, Unplaced)> }`: `uncarried` holds the program's own sign-in variables in the environment that the tool does not carry; `unplaced` holds each routed name the tool cannot place, with its reason, sorted by name. Neither is passed or put in `held_back`.
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Unplaced { Header, ToolsOwnName }` (tool-agnostic, server-side only: no wire type): `Header`, the tool has no way to put the route's value in its header; `ToolsOwnName`, the tool sets a variable of that name itself.
  - `pub fn carried_sign_in(kind: SandboxKind) -> &'static [&'static str]`: `StrandsBox` → `["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"]`; `DockerSandboxes` → `["ANTHROPIC_API_KEY"]`.
  - `pub const BOX_ENV_ALLOWLIST: [&str; 6] = ["PATH", "USER", "LOGNAME", "TMPDIR", "LANG", "HOMEBREW_PREFIX"];` (the daemon's variables box is given, each when set) and `pub fn box_sets_itself(name: &str) -> bool`: `name` begins `BOX_`, or is one of `BOX_ENV_ALLOWLIST`, `HOME`, `DO_NOT_TRACK`, `NO_COLOR`, `RUSTUP_HOME`, `CARGO_HOME`. The one list of box's own names (Decision 28); Task 5 reads both.
  - `route_table` (same signature): an own sign-in variable goes to `sign_in` when `carried_sign_in(kind)` holds it, else to `uncarried`; when `sign_in` holds `ANTHROPIC_API_KEY`, it is the only one kept. For `StrandsBox`, a name with a route (inject or plain) that `box_sets_itself` holds goes to `unplaced` as `ToolsOwnName`; else an inject route whose header is `Token` or `BasicAuth` goes to `unplaced` as `Header`; `Bearer` and `Name` inject routes are `inject`. A name with no route is `held_back` as today. `DockerSandboxes`' arm is unchanged (its inject routes stay `held_back`).
  - `pub fn sign_in_not_carried(kind: SandboxKind) -> String` (in `service/sandboxes.rs`), exactly: `StrandsBox` → `Claude Code's sign-in on this runtime is a variable Strands Box does not carry: it carries ANTHROPIC_API_KEY or CLAUDE_CODE_OAUTH_TOKEN only. In Settings, Sign-ins, assign Claude Code a token from claude setup-token, or add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`; `DockerSandboxes` → `Claude Code's sign-in on this runtime is a variable Docker Sandboxes does not carry: it carries ANTHROPIC_API_KEY only. Add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.` (each ends with plan 1's warning of `SIGN_IN_NEEDS_VARIABLE`). And `fn sign_in_check(kind: SandboxKind, table: &RouteTable) -> Result<(), ServiceError>`: `sign_in` not empty passes; else `uncarried` not empty refuses `sandbox_sign_in_needs_variable` with `sign_in_not_carried(kind)`; else with `SIGN_IN_NEEDS_VARIABLE`.

- [ ] **Step 1: Write the failing unit tests** — in `program_hold.rs`'s `mod tests`:

```rust
fn a_sandboxed_watch() -> RunWatch {
    let mut watch = RunWatch::default();
    watch.streaming();
    watch.sandboxed();
    watch
}

fn rejected() -> HarnessEvent {
    HarnessEvent::RateLimit(RateLimitReading {
        status: PlanStatus::Rejected,
        window: "five_hour".into(),
        resets_at: None,
        utilization: None,
    })
}

#[test]
fn a_sandboxed_refusal_and_a_sandboxed_run_that_never_began_count_nothing() {
    let mut refused = a_sandboxed_watch();
    refused.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
    assert_eq!(refused.failed(), RunEnd::NotCounted);
    assert_eq!(a_sandboxed_watch().failed(), RunEnd::NotCounted);
    // The control: on the host both count.
    let mut host = RunWatch::default();
    host.streaming();
    host.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
    assert_eq!(host.failed(), RunEnd::Refused);
}

#[test]
fn a_sandboxed_usage_limit_and_answer_count_as_any_run_s() {
    let mut limited = a_sandboxed_watch();
    limited.see(&rejected());
    assert_eq!(limited.failed(), RunEnd::Limit { resets_at: None });
    assert_eq!(a_sandboxed_watch().completed(), RunEnd::Answered);
    let mut ran = a_sandboxed_watch();
    ran.see(&HarnessEvent::AssistantText { text: "working".into() });
    assert_eq!(ran.failed(), RunEnd::Answered, "a run that began and failed with no refusal counts as any run's");
}

#[test]
fn a_sandboxed_refusal_after_the_program_began_counts_nothing_and_its_usage_limit_still_holds() {
    let mut began = a_sandboxed_watch();
    began.see(&HarnessEvent::AssistantText { text: "working".into() });
    began.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
    assert_eq!(began.failed(), RunEnd::NotCounted);
    // The usage limit is read first: beside a refusal, it still holds.
    let mut limited = a_sandboxed_watch();
    limited.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
    limited.see(&rejected());
    assert_eq!(limited.failed(), RunEnd::Limit { resets_at: None });
    // The control: on the host a refusal after the program began is a refusal.
    let mut host = RunWatch::default();
    host.streaming();
    host.see(&HarnessEvent::AssistantText { text: "working".into() });
    host.see(&HarnessEvent::Refusal(Refusal::AuthenticationFailed));
    assert_eq!(host.failed(), RunEnd::Refused);
}
```

In `service/sandboxes.rs`' `mod tests`:

```rust
#[test]
fn a_sign_in_the_tool_does_not_carry_is_said_with_plan_1_s_warning() {
    assert_eq!(
        sign_in_not_carried(SandboxKind::StrandsBox),
        "Claude Code's sign-in on this runtime is a variable Strands Box does not carry: it carries ANTHROPIC_API_KEY or CLAUDE_CODE_OAUTH_TOKEN only. In Settings, Sign-ins, assign Claude Code a token from claude setup-token, or add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key."
    );
    assert_eq!(
        sign_in_not_carried(SandboxKind::DockerSandboxes),
        "Claude Code's sign-in on this runtime is a variable Docker Sandboxes does not carry: it carries ANTHROPIC_API_KEY only. Add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key."
    );
}
```

In `routes.rs`' `mod tests`: change `routes()`'s `GH_TOKEN` route to `RouteHeader::Bearer` and `the_four_outcomes_for_strands_box`'s expected header with it; add a `token` route `TOKEN_ROUTED` (hosts `["git.example.com"]`) to `routes()` and `"TOKEN_ROUTED"` to `NAMES` (`[&str; 7]`). In `the_four_outcomes_for_strands_box`, `held_back` stays `["NPM_TOKEN"]` and `assert_eq!(t.unplaced, [("TOKEN_ROUTED".to_owned(), Unplaced::Header)]);` is added. In `docker_sandboxes_holds_inject_routes_back_until_r_s10` (Docker's arm is unchanged), `held_back` becomes `["GH_TOKEN", "NPM_TOKEN", "TOKEN_ROUTED"]` and `assert!(t.unplaced.is_empty());` is added. Then:

```rust
#[test]
fn a_sandbox_carries_only_its_tool_s_sign_in_and_the_key_first() {
    let names = ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_BASE_URL"];
    let t = route_table(SandboxKind::StrandsBox, AgentProgram::ClaudeCode, names, &rules(), &[]);
    assert_eq!(t.sign_in, ["ANTHROPIC_API_KEY"]);
    assert_eq!(t.uncarried, ["ANTHROPIC_BASE_URL"]);
    assert!(t.held_back.is_empty());
    let token = route_table(SandboxKind::StrandsBox, AgentProgram::ClaudeCode, ["CLAUDE_CODE_OAUTH_TOKEN"], &rules(), &[]);
    assert_eq!(token.sign_in, ["CLAUDE_CODE_OAUTH_TOKEN"]);
    let docker = route_table(SandboxKind::DockerSandboxes, AgentProgram::ClaudeCode, ["CLAUDE_CODE_OAUTH_TOKEN"], &rules(), &[]);
    assert!(docker.sign_in.is_empty());
    assert_eq!(docker.uncarried, ["CLAUDE_CODE_OAUTH_TOKEN"]);
}

#[test]
fn a_route_on_a_name_box_sets_itself_is_unplaced() {
    let own = vec![
        SecretRoute { variable: "BOX_TELEMETRY".into(), kind: RouteKind::Plain, hosts: vec![], header: None },
        SecretRoute {
            variable: "CARGO_HOME".into(),
            kind: RouteKind::Inject,
            hosts: vec!["api.example.com".into()],
            header: Some(RouteHeader::Bearer),
        },
    ];
    let names = ["ANTHROPIC_API_KEY", "BOX_TELEMETRY", "CARGO_HOME"];
    let t = route_table(SandboxKind::StrandsBox, AgentProgram::ClaudeCode, names, &rules(), &own);
    assert!(t.plain.is_empty() && t.inject.is_empty() && t.held_back.is_empty(), "{t:?}");
    assert_eq!(
        t.unplaced,
        [("BOX_TELEMETRY".to_owned(), Unplaced::ToolsOwnName), ("CARGO_HOME".to_owned(), Unplaced::ToolsOwnName)]
    );
    for name in ["BOX_HOME", "BOX_ANYTHING", "HOME", "PATH", "USER", "LOGNAME", "TMPDIR", "LANG", "HOMEBREW_PREFIX",
                 "DO_NOT_TRACK", "NO_COLOR", "RUSTUP_HOME", "CARGO_HOME"] {
        assert!(box_sets_itself(name), "{name}");
    }
    assert!(!box_sets_itself("LOG_LEVEL") && !box_sets_itself("BOXED") && !box_sets_itself("GH_TOKEN"));
    // Docker Sandboxes' arm is unchanged: its plain route passes.
    let docker = route_table(SandboxKind::DockerSandboxes, AgentProgram::ClaudeCode, names, &rules(), &own);
    assert_eq!(docker.plain, ["BOX_TELEMETRY"]);
    assert!(docker.unplaced.is_empty());
}
```

(`ANTHROPIC_BASE_URL` and `ANTHROPIC_AUTH_TOKEN` are Claude Code sign-in variables: `plugins/embedded/claude-code.toml`.)

- [ ] **Step 2: Write the failing integration tests** — in `tests/sandboxed_agents.rs`: `SxSetup` gains `holds: bool` (default `false`); `Sx::build` calls `.with_holds(store.clone(), Arc::new(SystemClock)).await.unwrap_or_else(|e| panic!("the program holds did not load: {e}"))` on the `ProgramService` when it is set (`with_holds` answers a `Result<ProgramService, StoreError>`); `Sx::hold_of(&self, program) -> Option<ProgramHold>` reads `self.programs.status().await` as `program_holds.rs`'s `hold_of` does. `gh_route()`'s header becomes `RouteHeader::Bearer`. Then:

```rust
/// The program began, then was refused, then the run failed.
fn refused_then_fails() -> Vec<HarnessEvent> {
    vec![
        HarnessEvent::AssistantText { text: "working".into() },
        HarnessEvent::Refusal(Refusal::AuthenticationFailed),
        fails().remove(0),
    ]
}

fn limited_then_fails() -> Vec<HarnessEvent> {
    let reading = RateLimitReading { status: PlanStatus::Rejected, window: "five_hour".into(), resets_at: None, utilization: None };
    vec![HarnessEvent::RateLimit(reading), fails().remove(0)]
}

#[tokio::test]
async fn a_refused_sandboxed_turn_holds_nothing_and_its_usage_limit_holds() {
    let harness = Arc::new(FakeHarness::scripted(vec![refused_then_fails(), limited_then_fails()]));
    let sx = Sx::with(harness, SxSetup { holds: true, ..SxSetup::default() }).await;
    let agent = sx.strands_agent().await;
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Dead);
    assert!(sx.hold_of(AgentProgram::ClaudeCode).await.is_none(), "a refusal inside a sandbox held the host's agents");
    assert!(sx.svc.send_message(agent.id, "again".into()).await.is_ok());
    assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Dead);
    assert!(sx.hold_of(AgentProgram::ClaudeCode).await.is_some(), "the account's usage limit did not hold");
    sx.assert_the_tool_never_ran();
}

#[tokio::test]
async fn a_sign_in_the_tool_does_not_carry_is_refused_with_its_own_sentence() {
    let env = env_of(&[("ANTHROPIC_AUTH_TOKEN", "auth-5ecret")]);
    let sx = Sx::with(a_harness(), SxSetup { env, ..SxSetup::default() }).await;
    let (status, code, sentence) = refusal_of(sx.make(Some(SandboxChoice::StrandsBox)).await);
    assert_eq!((status, code.as_str()), (409, "sandbox_sign_in_needs_variable"));
    assert_eq!(sentence, sign_in_not_carried(SandboxKind::StrandsBox));
    no_agent_row(&sx).await;
}

#[tokio::test]
async fn a_sandboxed_turn_whose_tool_is_gone_leaves_the_program_s_check_alone() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    let tasks = TaskScope::new();
    let harness = Programs::new(sx.programs.clone(), tasks.clone());
    // A run whose tool file is not there: the spawn is NotFound.
    let request = sx.request_with_gone_tool(&agent);
    let started = harness.run_turn(request).await;
    assert!(matches!(&started, Err(HarnessError::Spawn(e)) if e.kind() == std::io::ErrorKind::NotFound));
    assert_eq!(tasks.active_count(), 0, "a missing tool file started a check of Claude Code");
}
```

The integration test imports `smithagents_server::service::sign_in_not_carried` (the re-export). `Sx::request_with_gone_tool` builds a `TurnRequest` (as `sandbox_seam.rs`'s `Seam::request` does) whose place is a `SandboxRun` of `agent` with `adapter: sx.fake.clone()`, `tool: sx.tools.path().join("gone")`, the routes `ANTHROPIC_API_KEY` as `sign_in`, and `env` the Sx's.

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib program_hold`, `nice -n 10 cargo test -p smithagents-server --lib sandbox::routes`, `nice -n 10 cargo test -p smithagents-server --lib service::sandboxes`, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents`: the new tests fail (no `sandboxed`, no `uncarried`, no `unplaced` or `box_sets_itself`, a `found_nothing` task is active, the hold is set by the refusal).

- [ ] **Step 4: Write the code**
  - `RunWatch` gains `sandboxed: bool` and `pub fn sandboxed(&mut self)`. In `failed()`, after the `streaming` and `answered` checks, a sandboxed run returns `self.sandboxed_failed()`, a private method of its own (so `failed` stays simple): `match (self.rejected, self.refusal) { (Some(resets_at), _) => RunEnd::Limit { resets_at }, (None, Some(_)) => RunEnd::NotCounted, (None, None) if self.began => RunEnd::Answered, (None, None) => RunEnd::NotCounted }`. The host's path is unchanged. The doc comment says why: a sandbox's proxy, its pack or the tool itself may cause a refusal or a failure before the program began, and the account's usage limit is the account's own.
  - `drive_turn`: `if matches!(place, TurnPlace::Sandboxed(_)) { watch.sandboxed(); }` beside the container line. `run_turn`'s comment on `sandboxed_turn` says: its readings are never noted; its usage limit and its answers count for the program's hold, its refusals and failures before it began do not.
  - `route_table`: as Produces; `place` gains the Strands Box rules (a name `box_sets_itself` holds, checked before the route's kind; then the header), and `unplaced` is sorted by name. The doc comments list the tool's carried names by `carried_sign_in`, and say that an unplaced route is given to nothing and is not a held-back name (whose sentence asks for a route).
  - `sign_in_check` replaces the two `if table.sign_in.is_empty()` blocks of `check_new_sandbox` and `sandbox_place`.
  - `Programs::run_turn`: the `found_nothing` spawn runs only when `!matches!(req.place, TurnPlace::Sandboxed(_))` (read before `req` moves); the comment says a sandboxed spawn's file is the tool's.
  - `docs/sign-ins.md`, "What a turn tells the sign-in service": replace the sandboxed sentence with: "A sandboxed agent's turns are not told to it either: what one reads is the sandbox's own sign-in, so it holds nothing as another sign-in. The program hold reads only some of its runs: its answers and a usage limit count as a host agent's do, but a refused sign-in, whenever it comes, or a run that failed before it began holds nothing, since the sandbox itself may have caused it." The guide names no plan or decision.

- [ ] **Step 5: Run them and see them pass** — the three commands of Step 3, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test sandbox_seam --test program_holds --test programs --test sign_ins`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 6: Commit**

```bash
git add crates/server/src/program_hold.rs crates/server/src/service/turn.rs crates/server/src/sandbox/routes.rs crates/server/src/service/sandboxes.rs crates/server/src/service/mod.rs crates/server/src/harness/programs.rs crates/server/tests/sandboxed_agents.rs docs/sign-ins.md
git commit -m "$(cat <<'MSG'
feat(server): a sandboxed run holds only on a usage limit, and carries only its tool's sign-in

A sandbox's own proxy or failure no longer holds the host's agents, a
sign-in variable the tool does not carry is refused with its own
sentence, a route the tool cannot place is given to nothing, and a
missing tool file never starts a check of the program.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 2: A sandboxed agent is made outside the creation lock, with a branch folder of its own

Item 1 of the carries (and M4, M5); Decisions 1 and 8.

**Files:**
- Modify: `crates/server/src/sandbox/mod.rs` (`SandboxAdapter::own_branch_folder`, a default method)
- Modify: `crates/server/src/sandbox/fake.rs` (`FakeSandbox::with_branch_folder`, `FakeSandbox::holding_prepare`)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_at` sends a sandboxed creation to `create_sandboxed_agent`; `place_new_agent` shared by both paths; `boxed_branch`; unit tests)
- Modify: `crates/server/src/service/containers.rs` (`Making` and its reservation shared: `pub(super)`, `Making::reserve`)
- Modify: `crates/server/src/service/sandboxes.rs` (`create_sandboxed_agent`, `make_sandboxed_agent`, `save_sandboxed_agent`, `sandboxed_join_failed`; `prepare_sandbox` no longer takes back)
- Modify: `crates/server/tests/sandboxed_agents.rs` (`Sx::until_prepared`, `Sx::until_rows`, three tests)

**Interfaces:**
- Consumes: `Inner::making`, `Inner::taken`, `RepoCoordinator::with_create_lock`, `git::create_worktree_with`, `git::is_valid_branch_name`, `MAX_BRANCH_BYTES`, `discard_unsaved`, `agent_branch`, `NewSandbox`, `SandboxAdapter::remove`, `DAEMON_STOPPING`, `does_not_guard`.
- Produces:
  - `fn own_branch_folder(&self) -> bool { false }` on `SandboxAdapter`: whether a worktree agent this tool guards gets a branch in a folder of its own.
  - `FakeSandbox::with_branch_folder(&self)` (it then answers `true`); `FakeSandbox::holding_prepare(&self, gate: Arc<tokio::sync::Notify>)` (its `prepare` records the call, then waits for `gate.notified()`; the lock is never held across the wait).
  - `pub(super) fn boxed_branch(chosen: Option<&str>, name: &str, id: AgentId) -> String`: with `h` the id's first 8 hex digits: none chosen → `agent/<h>/<slug of name, as agent_branch slugs it>`; `a/b…` → `a/<h>/b…`; a one-segment `b` → `agent/<h>/b`.
  - `pub(super) struct Making` with `pub(super) fn reserve(inner: &Arc<Inner>, id: AgentId, name: String, color: AgentColor) -> Making` (pushes the entry; the `Drop` takes it out as today); `choose_container_agent` uses it.
  - `pub(super) async fn create_sandboxed_agent(&self, repo_id: RepoId, opts: CreateAgentOptions, commit: Option<String>, new: NewSandbox) -> Result<Agent, ServiceError>`: runs `make_sandboxed_agent` in a spawned task (`tokio::spawn(..).await.unwrap_or_else(sandboxed_join_failed)`).
  - `fn sandboxed_join_failed(e: tokio::task::JoinError) -> Result<Agent, ServiceError>`: a panic is raised again; a cancelled task is `ServiceError::Sandbox(SandboxRefusal { code: SandboxCode::Unavailable, sentence: DAEMON_STOPPING.to_owned() })`.

- [ ] **Step 1: Write the failing tests** — in `service/agents.rs`'s `mod tests`:

```rust
#[test]
fn a_boxed_branch_gets_a_folder_of_the_agent_s_own() {
    let id = AgentId::new();
    let h = &id.0.simple().to_string()[..8];
    assert_eq!(boxed_branch(None, "Mercury", id), format!("agent/{h}/mercury"));
    assert_eq!(boxed_branch(Some("intent/fix-login"), "Mercury", id), format!("intent/{h}/fix-login"));
    assert_eq!(boxed_branch(Some("intent/fix-login-1a2b"), "Mercury", id), format!("intent/{h}/fix-login-1a2b"));
    assert_eq!(boxed_branch(Some("fix"), "Mercury", id), format!("agent/{h}/fix"));
}
```

(the slug of `"Mercury"` is whatever `agent_branch` makes of it before its `-<hex8>`; write the expectation from that function.)

In `tests/sandboxed_agents.rs` (`Sx::until_prepared(&self, n)` polls `self.fake.prepared().len() >= n`, and `Sx::until_rows(&self, n)` polls `self.store.list_agents(false)` until it holds `n` rows, each with `tokio::task::yield_now` and a short sleep, under the file's `WAIT` (10 s), as its other waits do):

```rust
#[tokio::test]
async fn two_boxed_worktree_agents_get_branches_in_folders_of_their_own() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.with_branch_folder();
    let (one, two) = (sx.strands_agent().await, sx.strands_agent().await);
    for agent in [&one, &two] {
        let h = &agent.id.0.simple().to_string()[..8];
        let branch = agent.branch.as_deref().unwrap_or_else(|| panic!("a worktree agent has a branch"));
        assert!(branch.starts_with(&format!("agent/{h}/")), "{branch}");
    }
    // An agent with no sandbox keeps today's name.
    let host = sx.make(None).await.unwrap_or_else(|e| panic!("the host agent was refused: {e}"));
    let h = &host.id.0.simple().to_string()[..8];
    assert!(host.branch.as_deref().is_some_and(|b| b.starts_with("agent/") && b.ends_with(&format!("-{h}"))));
}

#[tokio::test]
async fn a_creation_that_fails_after_prepare_removes_the_sandbox_and_the_worktree() {
    let sx = Sx::new(a_harness()).await;
    let gate = Arc::new(Notify::new());
    sx.fake.holding_prepare(Arc::clone(&gate));
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let making = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox)).await
    });
    sx.until_prepared(1).await;
    // The creation lock is free while the tool prepares: the repository can lose source control.
    sx.svc.set_source_control(sx.git.id, false).await.unwrap_or_else(|e| panic!("the switch was refused: {e}"));
    gate.notify_one();
    let made = making.await.unwrap_or_else(|e| panic!("the making's task failed: {e}"));
    assert!(matches!(made, Err(ServiceError::NeedsSourceControl)), "{made:?}");
    let removed = sx.fake.calls().into_iter().filter(|c| matches!(c, FakeCall::Remove { discard: true, .. })).count();
    assert_eq!(removed, 1, "the tool was not asked to remove what it prepared");
    no_agent_row(&sx).await;
    assert!(!sx.fake.prepared()[0].folder.exists(), "the worktree was not taken back");
}

#[tokio::test]
async fn a_dropped_creation_request_still_ends_with_its_row() {
    let sx = Sx::new(a_harness()).await;
    let gate = Arc::new(Notify::new());
    sx.fake.holding_prepare(Arc::clone(&gate));
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let request = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox)).await
    });
    sx.until_prepared(1).await;
    request.abort();
    gate.notify_one();
    sx.until_rows(1).await;
    let prepared = sx.fake.prepared()[0].id;
    let rows = sx.store.list_agents(false).await.unwrap_or_else(|e| panic!("no rows: {e}"));
    assert_eq!(rows.iter().map(|a| a.id).collect::<Vec<_>>(), [prepared]);
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib service::agents`, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents`: no `boxed_branch`; the second test deadlocks on the lock today (`set_source_control` waits on the creation lock): give that call a `tokio::time::timeout(WAIT, ..)` so the failure is quick and named.

- [ ] **Step 3: Write the code**
  - `own_branch_folder` and the two `FakeSandbox` methods as Produces.
  - `Making` and `Making::reserve` in `service/containers.rs`, `pub(super)`; `choose_container_agent` calls `reserve`.
  - In `service/agents.rs`, split `create_agent_at`'s body under the lock: `place_new_agent(&self, repo: &Repo, opts: &CreateAgentOptions, commit: Option<String>, id: AgentId, name: &str, branch_folder: bool) -> Result<Placed, ServiceError>` with `struct Placed { worktree_path: PathBuf, branch: Option<String>, base: Option<String> }` makes the folder or worktree as today; when `branch_folder` and the repository has source control, the branch is `boxed_branch(opts.branch.as_deref(), name, id)`, checked by `git::is_valid_branch_name` and `MAX_BRANCH_BYTES` (else `ServiceError::InvalidBranch`) before git runs. `create_agent_at` keeps the unsandboxed path under one lock as today and, when `check_sandbox_of` answers `Some(new)`, returns `self.create_sandboxed_agent(repo_id, opts, commit, new).await`.
  - `make_sandboxed_agent` (in `service/sandboxes.rs`), in this order:
    1. Under `with_create_lock`: read the repository; `taken`; name, colour and id; `Making::reserve`; `place_new_agent(.., new.ready.adapter.own_branch_folder())`; build the `Agent` (isolation from the place made; `sandbox: Some(new.sandbox)`). Return it with the guard, the repository's path and the base.
    2. Outside the lock: the made isolation is checked against `new.ready.provider.guards` (refused with `does_not_guard`, after the worktree is taken back under the lock); then `prepare_sandbox`.
    3. `save_sandboxed_agent`, under `with_create_lock`: read the repository again: a worktree agent's repository that `is_plain()` is `NeedsSourceControl`; a folder agent's that is not is `InvalidIsolation`; then `insert_agent_with_append`.
    4. Any failure after a successful `prepare`: `new.ready.adapter.remove(&sandboxed, true)` (a refusal is logged by `left_to_the_sweep`), then `discard_unsaved` under the creation lock. A failure before it: `discard_unsaved` only. The guard is dropped last; `AgentCreated` is published after the insert.
  - `prepare_sandbox` no longer calls `discard_unsaved` (its caller does).
  - No function passes about 100 lines: `make_sandboxed_agent` calls the three steps by name.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test containers --test intents --test api`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`). (`set_source_control`'s own tests are in `service/tests.rs`, under `--lib`.)

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/sandbox/mod.rs crates/server/src/sandbox/fake.rs crates/server/src/service/agents.rs crates/server/src/service/containers.rs crates/server/src/service/sandboxes.rs crates/server/tests/sandboxed_agents.rs
git commit -m "$(cat <<'MSG'
feat(server): a sandboxed agent is prepared outside the creation lock

The tool's set-up no longer holds every repository's creation; the
repository is read again before the row is saved, a failure after the
set-up asks the tool to remove it, and a worktree agent of a tool that
asks for it gets a branch in a folder of its own.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 3: The seam for a tool with state: one run per turn, a per-turn stderr sorter, and what the agent was made with

Item 9 (M2) and the seam changes of Decisions 20 and 21.

**Files:**
- Modify: `crates/server/src/sandbox/mod.rs` (`StderrSorter`; `stderr_sorter` replaces `stderr_line`; `SandboxRun::run_id`; `SandboxedAgent::made_with`, `MadeWith`; `StderrLine::ToolError`'s doc; the module's tests' `a_run`, and `a_run_s_debug_holds_no_path_name_or_value`, which builds `TurnPlace::Sandboxed(Arc::new(run.clone()))`)
- Modify: `crates/server/src/sandbox/fake.rs` (`FakeSorter`)
- Modify: `crates/server/src/harness/mod.rs` (`TurnPlace::Sandboxed(Arc<SandboxRun>)`)
- Modify: `crates/server/src/harness/run.rs` (`RunShape::stderr`, `spawn_stderr_tail`, `is_kept`, the failure's sentence)
- Modify: `crates/server/src/harness/claude.rs` (the sandboxed `RunShape`)
- Modify: `crates/server/src/service/sandboxes.rs` (`NewSandbox::made_with`, `check_new_sandbox` reads it; `sandboxed_agent` takes it; `sandbox_place` builds an `Arc`; `after_sandboxed_turn` takes `Arc<SandboxRun>`)
- Modify: `crates/server/src/service/turn.rs` (`sandboxed = Arc::clone(run)`)
- Modify: `crates/server/tests/sandbox_seam.rs` (`Probe`'s sorter; `Seam::run` an `Arc`; two tests)
- Modify: `crates/server/tests/sandboxed_agents.rs` (`sandboxed()` derefs the `Arc`; Task 1's `Sx::request_with_gone_tool` builds its `SandboxRun` with `run_id` and its `SandboxedAgent` with `made_with: None`, and its place as `TurnPlace::Sandboxed(Arc::new(run))`; one test)

**Interfaces:**
- Consumes: `RunShape`, `spawn_stderr_tail`, `ProgramService::runnable` (`ProgramRun { file, version, .. }`), `BoxSettings::tools`, `RouteTable::sign_in`.
- Produces:

```rust
/// Sorts one turn's stderr, line by line in order, and gives the failure's sentence.
pub trait StderrSorter: Send {
    /// What `line` is: only `Program` lines are kept in the failure's tail.
    fn line(&mut self, line: &str) -> StderrLine;
    /// The tool's own error, said after `<word> exited with <status>. `; `None` when it wrote none.
    fn sentence(&self) -> Option<String>;
}

// In `SandboxAdapter`, replacing `fn stderr_line(&self, line: &str) -> StderrLine`:
/// A sorter for the turn `run`; it may set `run.run_id` once.
fn stderr_sorter(&self, run: &Arc<SandboxRun>) -> Box<dyn StderrSorter>;

pub struct SandboxRun { /* as today */ pub run_id: std::sync::OnceLock<String> }

/// What the agent was made with, for `prepare` only (`None` at a turn and at close).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadeWith {
    /// The program's file and version as its check found them.
    pub program_file: PathBuf,
    pub program_version: Option<semver::Version>,
    /// The defaults' Strands Box tools at creation (empty for another tool).
    pub tools: Vec<String>,
    /// The route table's sign-in names at creation.
    pub sign_in: Vec<String>,
}
pub struct SandboxedAgent { /* as today */ pub made_with: Option<MadeWith> }

pub enum TurnPlace { /* … */ Sandboxed(Arc<SandboxRun>) }
pub(crate) struct RunShape { /* … */ pub(crate) stderr: Option<Box<dyn StderrSorter>> }
pub(crate) struct NewSandbox { pub ready: ReadySandbox, pub sandbox: AgentSandbox, pub made_with: MadeWith }
```

  `StderrLine::ToolError`'s doc: "The tool's own error: its sentence, not kept in the tail." `MadeWith`'s `Debug` prints no path when derived? It does: write `Debug` by hand for `MadeWith` (the version, the counts of tools and sign-in names, no path), as `SandboxedAgent`'s is.

- [ ] **Step 1: Write the failing tests** — in `tests/sandbox_seam.rs`: `Seam::run` becomes `Arc<SandboxRun>` (the request's place is `TurnPlace::Sandboxed(Arc::clone(&self.run))`); `TOOL_BODY` prints `fake-sandbox: run seam-1` to stderr before its other lines; `FakeSorter` sets `run.run_id` from a `fake-sandbox: run <id>` line. Then:

```rust
#[tokio::test]
async fn the_tool_s_error_is_the_failure_s_sentence_and_said_once() {
    let message = failure_message_of(&seam(&[("FAKE_CLAUDE_EXIT", "1")])).await;
    assert!(message.starts_with("claude exited with "), "{message}");
    assert!(message.contains(". fake-sandbox error: the tool broke"), "{message}");
    assert_eq!(message.matches("fake-sandbox error: the tool broke").count(), 1, "{message}");
    assert!(!message.contains("fake-sandbox: run"), "{message}");
}

#[tokio::test]
async fn the_sorter_writes_the_run_the_turn_carries() {
    let s = seam(&[]);
    collect(&s).await;
    assert_eq!(s.run.run_id.get().map(String::as_str), Some("seam-1"));
}
```

`failure_message_of(seam: &Seam) -> String` is new: the lines of `the_tool_s_stderr_is_sorted` that run the turn with the file's `collect` and find its `Failed` message, made a helper which that test then uses too (`FAKE_CLAUDE_EXIT` is the stand-in's switch). In `tests/sandboxed_agents.rs`:

```rust
#[tokio::test]
async fn prepare_is_given_what_the_agent_was_made_with() {
    let sx = Sx::new(a_harness()).await;
    sx.strands_agent().await;
    let made = sx.fake.prepared()[0].made_with.clone().unwrap_or_else(|| panic!("prepare had no made_with"));
    assert!(made.program_file.ends_with("bin/claude"), "{:?}", made.program_file);
    assert_eq!(made.program_version, Some(semver::Version::new(2, 1, 332)));
    assert_eq!(made.tools, BoxSettings::default().tools);
    assert_eq!(made.sign_in, ["ANTHROPIC_API_KEY"]);
}
```

(`Sx`'s default environment carries `ANTHROPIC_API_KEY`.)

`the_sorter_writes_the_run_the_turn_carries` runs a turn that ends well, so it also pins the wait for the reader.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test sandbox_seam --test sandboxed_agents` (they do not build).

- [ ] **Step 3: Write the code**
  - The types as Produces. `SandboxRun::run_id` is set only by a sorter; `Clone` of a run copies it.
  - `run.rs`: `type SharedSorter = Arc<std::sync::Mutex<Box<dyn StderrSorter>>>`; `turn_events_shaped` wraps `shape.stderr` into one, gives a clone to `spawn_stderr_tail`, whose `is_kept` keeps a line only when the sorter is absent or answers `Program` (the lock taken with `.unwrap_or_else(PoisonError::into_inner)`). After the drain, the failure is `format!("{word} exited with {s}. {sentence}")` when the sorter has a sentence, else as today (`explain`, then none). The tail follows as today. **A run with a sorter that ends well also waits for its stderr reader** (up to `DRAIN_AFTER_EXIT`) before the stream ends: today a clean exit returns before the drain and drops the reader, so a sorter could miss the line that names the tool's run.
  - `claude.rs`'s sandboxed `RunShape`: `stderr: Some(place.adapter.stderr_sorter(place))`.
  - `FakeSandbox::stderr_sorter` gives a `FakeSorter`: `CHATTER` lines `Dropped` (and `fake-sandbox: run <id>` sets `run_id`), `ERROR` lines `ToolError` (the first is the sentence, as it is), the rest `Program`. `Probe` in `sandbox_seam.rs` gives a sorter that answers `Program`.
  - `check_new_sandbox`: after the sign-in check, `programs.runnable(program)` (an `Unusable` here is `ServiceError::ProgramUnavailable` as `create_agent_with_program` makes it); `made_with` from its `file` and `version`, the defaults' `strands_box.tools` for `StrandsBox` (else empty), and `table.sign_in`. `sandboxed_agent` takes `made_with: Option<MadeWith>`: `Some` in `prepare_sandbox`, `None` in `sandbox_place` and `remove_sandbox`. `sandbox_place` returns `TurnPlace::Sandboxed(Arc::new(run))` after `before_turn(&run)`.
  - Every `SandboxRun { .. }` and `SandboxedAgent { .. }` literal (`sandbox/mod.rs`'s `a_run`, `tests/sandbox_seam.rs`, `service/sandboxes.rs`, `tests/sandboxed_agents.rs`' `request_with_gone_tool`) gains the new fields, and every `TurnPlace::Sandboxed(..)` (the same files, and `sandbox/mod.rs`' `a_run_s_debug_holds_no_path_name_or_value`) takes an `Arc`.

- [ ] **Step 4: Run them and see them pass** — Step 2's command, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test sandbox_seam --test sandboxes --test claude_harness` (`sandbox_seam` and `sandboxed_agents` are the targets that build a `TurnPlace::Sandboxed` or a `RunShape`; `claude_harness` runs the harness the sorter changes), `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/sandbox/mod.rs crates/server/src/sandbox/fake.rs crates/server/src/harness/mod.rs crates/server/src/harness/run.rs crates/server/src/harness/claude.rs crates/server/src/service/sandboxes.rs crates/server/src/service/turn.rs crates/server/tests/sandbox_seam.rs crates/server/tests/sandboxed_agents.rs
git commit -m "$(cat <<'MSG'
feat(server): a sandboxed turn is one run with a stderr sorter of its own

The turn's stderr is sorted by a sorter made for that turn, which can
name the tool's run and gives the failure's sentence; the run is shared
by the harness and the after-steps; prepare is told what the agent was
made with.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 4a: The bounded check, Check's lock and the minimum

Item 4 of the carries (and M3); Decision 15.

**Files:**
- Modify: `crates/server/src/sandbox/service.rs` (`SANDBOX_CHECK_FOR`, `answer`, `check`, `held_from`)
- Modify: `crates/server/tests/sandboxed_agents.rs` (`Sx::sandboxes`; three tests)

**Interfaces:**
- Consumes: `Tool::checking`, `Held::at`, `decided`, `IsolationProvider::command().min_version`, `sandbox::too_old`, `could_not_be_checked`, `SandboxService::status`, `FakeSandbox::{with_check_taking, answering}`.
- Produces:
  - `pub const SANDBOX_CHECK_FOR: Duration = Duration::from_secs(10);` (in `sandbox/service.rs`).
  - `answer` bounded; `check()` behind `tool.checking`; `held_from` comparing a `ready` answer with `min_version`. No new type and no new store call.

- [ ] **Step 1: Write the failing tests** — in `tests/sandboxed_agents.rs` (`Sx::sandboxes()` is `self.programs.sandboxes().unwrap_or_else(|| panic!("no sandbox service"))`):

```rust
#[tokio::test]
async fn a_check_that_does_not_answer_is_unknown_and_refuses() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.with_check_taking(SANDBOX_CHECK_FOR + Duration::from_secs(1));
    // `ready` and `status` make no store call, so the clock may stand still here.
    tokio::time::pause();
    let refused = sx.sandboxes().ready(SandboxKind::StrandsBox).await;
    let sentence = refused.map(|_| ()).map_err(|r| r.sentence);
    assert_eq!(sentence, Err(could_not_be_checked(SandboxKind::StrandsBox)));
    let status = sx.sandboxes().status();
    let strands = status.iter().find(|s| s.provider == SandboxKind::StrandsBox).unwrap_or_else(|| panic!("no status"));
    assert_eq!(strands.state, SandboxState::Unknown);
    assert_eq!(strands.sentence, Some(could_not_be_checked(SandboxKind::StrandsBox)), "an unknown status says why");
    tokio::time::resume();
}

#[tokio::test]
async fn two_checks_pressed_at_once_run_one() {
    // In real time: `check()` reads the store, which a paused clock would time out.
    let sx = Sx::new(a_harness()).await;
    sx.strands_agent().await; // the tool is now wanted
    let before = sx.fake.calls().iter().filter(|c| matches!(c, FakeCall::Check)).count();
    sx.fake.with_check_taking(Duration::from_secs(1));
    let (a, b) = tokio::join!(sx.sandboxes().check(), sx.sandboxes().check());
    assert_eq!(a, b);
    let after = sx.fake.calls().iter().filter(|c| matches!(c, FakeCall::Check)).count();
    assert_eq!(after - before, 1, "the second press ran a check of its own");
}

#[tokio::test]
async fn a_ready_answer_below_the_minimum_is_too_old() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.answering(ToolAnswer { state: SandboxState::Ready, version: Some("0.3.2".into()), warnings: Vec::new() });
    let refused = sx.sandboxes().ready(SandboxKind::StrandsBox).await.map(|_| ()).map_err(|r| r.sentence);
    assert_eq!(refused, Err(sandbox::too_old(SandboxKind::StrandsBox, Some("0.3.2"), Some("0.3.3"))));
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents` (no `SANDBOX_CHECK_FOR`; once it builds: the first waits out the check, the second counts two checks, the third is ready).

- [ ] **Step 3: Write the code**
  - `answer`: `tokio::time::timeout(SANDBOX_CHECK_FOR, tool.adapter.check(&file))`; a timeout logs `sandbox tool check did not answer in time` at `debug` with the provider and is held as `decided(kind, SandboxState::Unknown, could_not_be_checked(kind))`: the status a person reads says the sentence, and `ready` refuses with it through its existing path, unchanged.
  - `check()`: for each wanted tool, `let pressed = Instant::now(); let _alone = tool.checking.lock().await;` then the held answer when `held.at >= pressed`, else `run_check`.
  - `held_from`: a `Ready` answer whose version parses (`semver::Version::parse`) and is below the provider's `min_version` is `TooOld` with `too_old(kind, version, minimum)`; a `Ready` answer with no version, or one that does not parse, stays `Ready`.

- [ ] **Step 4: Run them and see them pass** — Step 2's command, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test sandbox_seam --test sandboxes --test isolation_providers`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/sandbox/service.rs crates/server/tests/sandboxed_agents.rs
git commit -m "$(cat <<'MSG'
feat(server): a sandbox tool's check is bounded, and Check waits for one running

A check that does not answer in time is unknown and says so, a second
press of Check takes the answer of the check already running, and a
ready tool below its plugin's minimum is too old.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 4b: The after-steps at a stop, and the start sweep behind its gate

Items 5 and 8 of the carries; Decisions 16 and 18.

**Files:**
- Modify: `crates/server/src/sandbox/mod.rs` (`SandboxAdapter::sweep`)
- Modify: `crates/server/src/sandbox/fake.rs` (`FakeCall::Sweep`)
- Modify: `crates/server/src/sandbox/service.rs` (`SANDBOX_SWEEP_FOR`, `begin_sweep`, `after_sweep`, `SandboxSweepGate`, `sweep_sandboxes_at_start`)
- Modify: `crates/server/src/store/agents.rs` (`open_sandboxed_agent_ids`)
- Modify: `crates/server/src/service/sandboxes.rs` (`AFTER_TURN_WHEN_STOPPING`; the gate waited for in `make_sandboxed_agent` before `prepare`, in `sandbox_place` before `before_turn`, in `remove_sandbox`; the bounded after-step)
- Modify: `crates/server/tests/sandboxed_agents.rs` (`word_of`; `Sx` keeps its `TaskScope`; `let_others_run`, `Sx::until_call`, `Sx::record_states`, `Sx::worktree_count`, `Sx::until_worktrees`; two tests)
- Modify: `crates/server/tests/sandbox_seam.rs` (`Probe::sweep`)

**Interfaces:**
- Consumes: `TaskScope::cancelled`, `ToolRecord::Unreadable`, `has_open_sandboxed_agent`'s reading of `sandbox_json`, `make_sandboxed_agent` (Task 2), the test helper `Sx::sandboxes` (Task 4a).
- Produces:
  - `async fn sweep(&self, file: &Path, keep: &[AgentId]);` on `SandboxAdapter` (required; `file` is the path the tool's lookup found, decision 223): removes what the tool holds of any agent not in `keep` and what earlier turns left; logs by agent id only; never fails.
  - `FakeCall::Sweep { keep: Vec<AgentId> }`.
  - `pub const SANDBOX_SWEEP_FOR: Duration = Duration::from_secs(120);` (in `sandbox/service.rs`).
  - `pub struct SandboxSweepGate(tokio::sync::watch::Sender<bool>)` (its `Drop` sends `false`); `impl SandboxService { pub fn begin_sweep(&self) -> SandboxSweepGate; pub async fn after_sweep(&self) }`: `after_sweep` answers at once when no sweep was begun.
  - `pub async fn sweep_sandboxes_at_start(service: SandboxService, store: Store, gate: SandboxSweepGate)`: for each tool not turned off whose lookup finds a file, `keep = store.open_sandboxed_agent_ids(kind)` (a store error logs the provider and skips that tool: never a sweep with nothing kept), then `adapter.sweep(path, &keep)` with the lookup's `Found { path }` under `SANDBOX_SWEEP_FOR` (one that does not end in time is logged by provider and dropped); the gate is dropped at the end.
  - `pub async fn open_sandboxed_agent_ids(&self, kind: SandboxKind) -> Result<Vec<AgentId>, StoreError>` (the open agents whose `sandbox_json`'s provider is `kind`, as `has_open_sandboxed_agent` reads it).
  - `pub const AFTER_TURN_WHEN_STOPPING: Duration = Duration::from_secs(2);` (in `service/sandboxes.rs`).

- [ ] **Step 1: Write the failing tests** — in `tests/sandboxed_agents.rs`. `word_of` gains `FakeCall::Sweep { .. } => "sweep"`. `Sx` keeps `tasks: TaskScope`: a clone is taken in `Sx::build` before the scope moves into the services. `let_others_run` is `sandbox_seam.rs`' helper (a yield, then a 20 ms thread sleep), copied. `Sx::until_call(&self, word)` polls `word_of` over `fake.calls()` under `WAIT`; `Sx::record_states(&self, id)` reads the agent's stored records' states as plan 1's record tests read them; `Sx::worktree_count(&self)` counts the entries of `<sx.git.path>/.git/worktrees` (none: 0), and `Sx::until_worktrees(&self, n)` polls it under `WAIT`. `close_agent` is the service's close as `closing_a_sandboxed_agent_removes_its_sandbox…` calls it. Both tests run in real time (the store is read and written throughout).

```rust
#[tokio::test]
async fn an_after_step_cut_by_the_daemon_s_stop_is_kept_unreadable() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.strands_agent().await;
    sx.fake.with_after_turn_taking(Duration::from_secs(600));
    let mut rx = live(&sx);
    assert!(sx.svc.send_message(agent.id, "go".into()).await.is_ok());
    sx.until_call("after_turn").await; // `FakeSandbox` records `AfterTurn` before it waits
    sx.tasks.cancel();
    // The 2 s bound passes in real time, inside `turn_end`'s `WAIT`.
    turn_end(&mut rx, agent.id).await;
    assert_eq!(sx.record_states(agent.id).await, ["unreadable"]);
}

#[tokio::test]
async fn the_start_sweep_keeps_open_agents_and_holds_preparing_until_it_ends() {
    let sx = Sx::new(a_harness()).await;
    let (open, closed) = (sx.strands_agent().await, sx.strands_agent().await);
    sx.svc.close_agent(closed.id).await.unwrap_or_else(|e| panic!("the close was refused: {e}"));
    let worktrees = sx.worktree_count();
    let gate = sx.sandboxes().begin_sweep();
    let (svc, repo) = (sx.svc.clone(), sx.git.id);
    let making = tokio::spawn(async move {
        svc.create_agent_with_sandbox(repo, None, None, None, Some(SandboxChoice::StrandsBox)).await
    });
    // The third agent's worktree is made before the gate is waited for: wait for it, then give the making a few turns.
    sx.until_worktrees(worktrees + 1).await;
    for _ in 0..5 {
        let_others_run().await;
    }
    assert_eq!(sx.fake.prepared().len(), 2, "a profile was prepared while the sweep was held");
    sweep_sandboxes_at_start(sx.sandboxes().clone(), sx.store.clone(), gate).await;
    let made = making.await.unwrap_or_else(|e| panic!("the making's task failed: {e}"));
    assert!(made.is_ok(), "{made:?}");
    let calls = sx.fake.calls();
    let swept: Vec<_> = calls.iter().filter_map(|c| match c { FakeCall::Sweep { keep } => Some(keep.clone()), _ => None }).collect();
    assert_eq!(swept, [vec![open.id]]);
    let sweep_at = calls.iter().position(|c| matches!(c, FakeCall::Sweep { .. }));
    let third_prepare_at = calls.iter().enumerate().filter(|(_, c)| matches!(c, FakeCall::Prepare(_))).nth(2).map(|(i, _)| i);
    assert!(sweep_at.is_some() && sweep_at < third_prepare_at, "the third agent was prepared before the sweep: {calls:?}");
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents` (no `sweep`, no gate, no `AFTER_TURN_WHEN_STOPPING`).

- [ ] **Step 3: Write the code**
  - The gate as Produces (a `watch::channel(false)` kept in the service's `Inner`; `begin_sweep` sends `true` and returns the sender's clone wrapped; `after_sweep` waits for `false`).
  - `after_sandboxed_turn`: the after-step is pinned and raced with `self.inner.tasks.cancelled()`; when the daemon stops first, the rest of it is given `AFTER_TURN_WHEN_STOPPING`, and one that does not end then is `AfterTurn { record: ToolRecord::Unreadable }` (logged by agent id and provider: `a sandbox's after-steps were cut by the daemon's stop`).
  - `after_sweep` is awaited before `prepare` (in `make_sandboxed_agent`, outside the lock, after the worktree is made), before `before_turn` (in `sandbox_place`) and before `remove` (in `remove_sandbox`).
  - `FakeSandbox::sweep` records `FakeCall::Sweep { keep: keep.to_vec() }`; `Probe::sweep` does nothing.
  - The daemon does not call `sweep_sandboxes_at_start` yet (Task 12, with the adapter).

- [ ] **Step 4: Run them and see them pass** — Step 2's command, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test sandbox_seam --test sandboxes --test isolation_providers`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/sandbox/mod.rs crates/server/src/sandbox/fake.rs crates/server/src/sandbox/service.rs crates/server/src/store/agents.rs crates/server/src/service/sandboxes.rs crates/server/tests/sandboxed_agents.rs crates/server/tests/sandbox_seam.rs
git commit -m "$(cat <<'MSG'
feat(server): a sandbox tool sweeps its leftovers at the start, and a stop bounds the after-steps

Each tool sweeps what closed agents and earlier turns left before
anything is prepared, and a turn's after-steps are bounded once the
daemon stops, its record then kept as unreadable.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 5: `fake-box`, box's environment, the box runner and the check

Decisions 4, 13 (the version line), 23, 28; Global Constraints' environment.

**Files:**
- Create: `crates/server/tests/bin/fake-box` (this task: the guard, the control folder, `calls.log`, `--version`, `hang`)
- Create: `tools/test-support/src/fake_box.rs` (`FakeBox`, `FakeBoxCall`); Modify: `tools/test-support/src/lib.rs` (`mod fake_box; pub use fake_box::{FakeBox, FakeBoxCall};`)
- Modify: `crates/server/src/child_env.rs` (`box_process_env`)
- Modify: `crates/server/src/sandbox/mod.rs` (`pub mod strands_box;`)
- Create: `crates/server/src/sandbox/strands_box/mod.rs` (module doc; `pub mod env; pub mod runner; pub mod check;`), `…/env.rs`, `…/runner.rs`, `…/check.rs`
- Create: `crates/server/tests/box_sandbox.rs` (its helpers and this task's tests). It needs no `[[test]]` entry: `smithagents-server` dev-depends on itself with `test-util` (`crates/server/Cargo.toml`), so every integration target has it, as `sandboxed_agents` and `sandbox_seam` do; no task touches `Cargo.toml`.

**Interfaces:**
- Consumes: `child_env::set_sandbox_env`, `harness::run::command`, `child_env::GroupKiller`, `ToolAnswer`, `SandboxState`, `SANDBOX_CHECK_FOR` (Task 4a), `sandbox::routes::{BOX_ENV_ALLOWLIST, box_sets_itself}` (Task 1).
- Produces:

```rust
// child_env.rs
/// `snapshot`'s pairs whose name is in `sandbox::routes::BOX_ENV_ALLOWLIST` (Task 1: never a
/// secret, a socket or a cloud key), in the list's order.
pub(crate) fn box_process_env(snapshot: &[(OsString, OsString)]) -> Vec<(OsString, OsString)>;

// strands_box/env.rs
/// Set on every box call, whatever the binding says.
pub const BOX_TELEMETRY_OFF: [(&str, &str); 2] = [("BOX_TELEMETRY", "0"), ("DO_NOT_TRACK", "1")];
/// What the adapter is made from. `Clone`, and no `Debug`: it holds the daemon's variables.
#[derive(Clone)]
pub struct BoxConfig {
    /// The daemon's home: box's home is `<home>/box`, its HOME `<home>/box/home`.
    pub home: PathBuf,
    /// The person's home: `~/…` in sentences, and cargo's default folders.
    pub user_home: Option<PathBuf>,
    /// The daemon's environment at its start.
    pub env: Vec<(OsString, OsString)>,
}
impl BoxConfig {
    pub fn box_home(&self) -> PathBuf;
    pub fn box_user_home(&self) -> PathBuf;
}
/// box's environment, read once: the allowlist's pairs, and box's own names (HOME, BOX_HOME,
/// the two telemetry variables, NO_COLOR=1, cargo's folders).
pub struct BoxEnv { /* private */ }
impl BoxEnv {
    pub fn new(config: &BoxConfig, exists: impl Fn(&Path) -> bool) -> BoxEnv;
    /// The allowlist's pairs, then `more` less every name `box_sets_itself` holds (a later
    /// name replaces an earlier one), then box's own names last, so they win.
    pub fn with(&self, more: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)>;
}
/// RUSTUP_HOME and CARGO_HOME: the daemon's own values when set, else
/// `<user_home>/.rustup` and `<user_home>/.cargo` when that folder exists.
pub fn cargo_homes(env: &[(OsString, OsString)], user_home: Option<&Path>, exists: impl Fn(&Path) -> bool) -> Vec<(OsString, OsString)>;

// strands_box/runner.rs
pub const BOX_CALL_FOR: Duration = Duration::from_secs(30);
pub struct BoxCall { pub args: Vec<String>, pub cwd: PathBuf, pub env: Vec<(OsString, OsString)>, pub timeout: Duration, pub max_out: usize }
pub struct BoxOutput { pub code: Option<i32>, pub stdout: Vec<u8>, /** At most 64 KiB; names host paths: never logged. */ pub stderr: String }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxCallError { Spawn(std::io::ErrorKind), TimedOut, TooLarge }
/// Runs `file` with `call`'s arguments in its own process group, with exactly `call.env`
/// (through `set_sandbox_env`), stdin empty; past `timeout`, or past `max_out` bytes of
/// stdout, the group is killed.
///
/// # Errors
/// [`BoxCallError`] when it cannot start, does not end in time, or says too much.
pub async fn call_box(file: &Path, call: BoxCall) -> Result<BoxOutput, BoxCallError>;

// strands_box/check.rs
/// The version box's `--version` line says: the first `MAJOR.MINOR.PATCH` in it.
pub fn version_of_line(line: &str) -> Option<semver::Version>;
/// `box --version` under `SANDBOX_CHECK_FOR`: `ready` with the version read, else `unknown`.
pub async fn check_box(file: &Path, env: &BoxEnv, config: &BoxConfig) -> ToolAnswer;
```

**`fake-box`, this task** (a `#!/bin/sh` script; line 2 is `[ -z "$STAND_IN_WARM_UP" ] || exit 0`; written as `fake-docker` is, whose argument check and `json_string` it copies). Its control folder is `<its folder>/../box` (`FakeBox` makes `<root>/bin/box` and `<root>/box`), since the daemon gives box only its own variables. Every call appends one line to `calls.log`: `{"args":[…],"env":[names, sorted, as fake-docker reads them],"set":{…}}`, where `set` holds the values of `BOX_TELEMETRY`, `DO_NOT_TRACK`, `NO_COLOR`, `HOME`, `BOX_HOME`, `RUSTUP_HOME` and `CARGO_HOME` that are set (never another value). Then:
- `hang` holds a subcommand word (`--version`, `create`, `run`, `history`, `clean`, `delete`): that call starts `sleep 600` in the background, writes its pid to `hang.child.pid`, then its own to `hang.pid` (through a temporary name), and waits.
- `--version`: prints the file `version`, else `box 0.3.3`; exit 0.
- Anything else: `fake-box: <words> is not faked` on stderr, exit 64.

`FakeBox` (this task): `source()`, `new(root)` (copies, `chmod 0o755`, `warm`), `file()`, `dir()`, `set(name, text)`, `calls() -> Vec<FakeBoxCall>` with `pub struct FakeBoxCall { pub args: Vec<String>, pub env: Vec<String>, pub set: BTreeMap<String, String> }`, and `pid_of(name) -> String`: synchronous, it reads the control file `name` once it holds a pid, polling with a 20 ms thread sleep under a bound of its own, `const PID_WAIT: Duration = Duration::from_secs(60)` in `fake_box.rs` (test-support cannot see a test file's `PATIENCE`), and panics past it. Both callers ask after box has started (`call_box` has returned; `run_turn` spawns box before it returns), so a thread sleep blocks nothing they wait for.

- [ ] **Step 1: Write the failing tests** — in `crates/server/tests/box_sandbox.rs` (helpers: `const PATIENCE: Duration = Duration::from_secs(60)`, as `sandbox_seam.rs`' is; `fn a_dir() -> TempDir` = `tempfile::Builder::new().tempdir_in(env!("CARGO_TARGET_TMPDIR"))`; `fn snapshot(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)>`; `fn names_of(call: &FakeBoxCall) -> Vec<&str>` leaves out what a shell sets itself, `PWD`, `OLDPWD`, `SHLVL` and `_`):

```rust
#[tokio::test]
async fn every_box_call_carries_box_s_environment_only() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    let config = BoxConfig {
        home: dir.path().join("home"),
        user_home: Some("/path/to/person".into()),
        env: snapshot(&[
            ("PATH", "/usr/bin:/bin"), ("USER", "someone"), ("LANG", "C"),
            ("HOME", "/path/to/person"), ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("AWS_SECRET_ACCESS_KEY", "aws-5ecret"), ("SMITHAGENTS_NO_SANDBOX_LOOKUP", "1"),
            ("DOCKER_HOST", "unix:///path/to/docker.sock"), ("RUSTUP_HOME", "/path/to/rustup"),
        ]),
    };
    let env = BoxEnv::new(&config, |_| false);
    let answer = check_box(fake.file(), &env, &config).await;
    assert_eq!((answer.state, answer.version.as_deref()), (SandboxState::Ready, Some("0.3.3")));
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].args, ["--version"]);
    assert_eq!(
        names_of(&calls[0]),
        ["BOX_HOME", "BOX_TELEMETRY", "DO_NOT_TRACK", "HOME", "LANG", "NO_COLOR", "PATH", "RUSTUP_HOME", "USER"]
    );
    let set = &calls[0].set;
    assert_eq!((set["BOX_TELEMETRY"].as_str(), set["DO_NOT_TRACK"].as_str()), ("0", "1"));
    assert_eq!(PathBuf::from(&set["HOME"]), config.home.join("box/home"));
    assert_eq!(PathBuf::from(&set["BOX_HOME"]), config.home.join("box"));
    assert_eq!(set["RUSTUP_HOME"], "/path/to/rustup");
}

#[tokio::test]
async fn box_s_own_names_win_over_what_it_is_given() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    let config = BoxConfig { home: dir.path().join("home"), user_home: None, env: snapshot(&[("PATH", "/usr/bin:/bin")]) };
    let env = BoxEnv::new(&config, |_| false);
    // Straight to `with`, never through `route_table`, which would hide the order.
    let given = env.with(snapshot(&[
        ("BOX_TELEMETRY", "1"), ("BOX_HOME", "/path/to/elsewhere"), ("DO_NOT_TRACK", "0"),
        ("PATH", "/path/to/elsewhere/bin"), ("LOG_LEVEL", "debug"),
    ]));
    let call = BoxCall {
        args: vec!["--version".into()], cwd: dir.path().to_path_buf(), env: given,
        timeout: BOX_CALL_FOR, max_out: 4096,
    };
    assert!(call_box(fake.file(), call).await.is_ok());
    let calls = fake.calls();
    let set = &calls[0].set;
    assert_eq!((set["BOX_TELEMETRY"].as_str(), set["DO_NOT_TRACK"].as_str()), ("0", "1"));
    assert_eq!(PathBuf::from(&set["BOX_HOME"]), config.home.join("box"));
    assert!(names_of(&calls[0]).contains(&"LOG_LEVEL"), "a name box does not set was dropped");
}

#[tokio::test]
async fn a_version_box_does_not_say_is_unknown() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("version", "strands box, a build of the day");
    let config = BoxConfig { home: dir.path().join("home"), user_home: None, env: snapshot(&[("PATH", "/usr/bin:/bin")]) };
    let answer = check_box(fake.file(), &BoxEnv::new(&config, |_| false), &config).await;
    assert_eq!((answer.state, answer.version), (SandboxState::Unknown, None));
}

#[tokio::test]
async fn a_call_that_outlasts_its_time_is_cut_and_its_group_ends() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());
    fake.set("hang", "--version");
    let call = BoxCall {
        args: vec!["--version".into()], cwd: dir.path().to_path_buf(),
        env: snapshot(&[("PATH", "/usr/bin:/bin")]), timeout: Duration::from_millis(500), max_out: 4096,
    };
    assert_eq!(call_box(fake.file(), call).await.map(|_| ()), Err(BoxCallError::TimedOut));
    let child = fake.pid_of("hang.child.pid");
    until_gone(&child).await;
}
```

In `strands_box/check.rs`'s and `env.rs`'s `mod tests`:

```rust
#[test]
fn the_version_is_the_first_of_the_first_line() {
    assert_eq!(version_of_line("box 0.3.3"), Some(Version::new(0, 3, 3)));
    assert_eq!(version_of_line("box version 0.10.2 (1a2b3c4)\nmore"), Some(Version::new(0, 10, 2)));
    assert_eq!(version_of_line("strands box, a build of the day"), None);
}

#[test]
fn cargo_s_folders_are_the_daemon_s_else_the_person_s_that_exist() {
    let person = Path::new("/path/to/person");
    let own = pairs(&[("RUSTUP_HOME", "/path/to/rustup")]);
    let cargo = |p: &Path| p == Path::new("/path/to/person/.cargo");
    assert_eq!(cargo_homes(&own, Some(person), cargo), pairs(&[("RUSTUP_HOME", "/path/to/rustup"), ("CARGO_HOME", "/path/to/person/.cargo")]));
    assert_eq!(cargo_homes(&[], Some(person), |_| false), pairs(&[]));
    assert_eq!(cargo_homes(&[], None, |_| true), pairs(&[]));
}
```

`FakeBox::pid_of` is added here (its first caller). The helpers, one line each: `async fn until_gone(pid: &str)` (in `box_sandbox.rs`) polls `rustix::process::test_kill_process` for the pid until it fails, with a 20 ms `tokio::time::sleep`, and panics past `PATIENCE`; `fn pairs(p: &[(&str, &str)]) -> Vec<(OsString, OsString)>` (in `env.rs`' `mod tests`) is `snapshot`'s twin for the unit tests.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test box_sandbox` and `nice -n 10 cargo test -p smithagents-server --lib sandbox::strands_box` (they do not build).

- [ ] **Step 3: Write the code** — as Interfaces. `BoxEnv::new` reads `config.env` once and keeps two lists: the allowlist's pairs (`box_process_env`), and box's own names in this order: `HOME`, `BOX_HOME`, `BOX_TELEMETRY_OFF`, `NO_COLOR=1`, then `cargo_homes(&config.env, config.user_home.as_deref(), exists)`. `with(more)` is the allowlist's pairs, then `more`'s pairs whose name `box_sets_itself` does not hold, then box's own names, a later name replacing an earlier one: so nothing given to box can move its home, turn its telemetry on, or change its `PATH`. `call_box` uses `harness::run::command(file, args, &cwd)`, then `child_env::set_sandbox_env`, `stdin(Stdio::null())`, both outputs piped, `kill_on_drop(true)`; a `GroupKiller::of(child.id())` is killed on a timeout or too much output and disarmed after `wait` answers; stdout is read up to `max_out` (more is `TooLarge`), stderr up to 64 KiB (the rest drained and dropped). `check_box` makes `box_home()` and `box_user_home()` (`create_dir_all`, then mode 0700 through `std::os::unix::fs::PermissionsExt`) before it runs box; a call that fails, a non-zero exit or no version is `unknown`. Every comment names no plan or run.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-test-support`, `nice -n 10 cargo test -p smithagentsd --test daemon_process every_cleared_environment_keeps_both_switches`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagents-test-support`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/tests/bin/fake-box tools/test-support/src/fake_box.rs tools/test-support/src/lib.rs crates/server/src/child_env.rs crates/server/src/sandbox/mod.rs crates/server/src/sandbox/strands_box crates/server/tests/box_sandbox.rs
git commit -m "$(cat <<'MSG'
feat(server): Strands Box's environment, its runner and its check

Every box call gets the daemon's own HOME and BOX_HOME, telemetry off
and a short allowlist of the daemon's variables, and box's own names
win over anything it is given; a call is bounded and its process group
is ended with it. A stand-in fake-box records each call's arguments
and the names of its variables.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 6: The profile: the folder rule, the program file, `profile create` and `profile delete`

Decisions 13 (the import options, `profile delete`), 21, 24; the owner's calls 5, 20.

**Files:**
- Modify: `crates/server/tests/bin/fake-box` (`profile create`, `profile delete`)
- Modify: `tools/test-support/src/fake_box.rs` (`FakeBox::profile_text`)
- Modify: `crates/server/src/sandbox/record.rs` (`home_as_tilde` becomes `pub(crate)`)
- Modify: `crates/server/src/sandbox/strands_box/mod.rs` (`pub mod profile;`); Create: `crates/server/src/sandbox/strands_box/profile.rs`
- Modify: `crates/server/tests/box_sandbox.rs` (five tests)

**Interfaces:**
- Consumes: `call_box`, `BoxEnv`, `BoxConfig`, `SandboxedAgent::made_with`, `BoxPolicy`, `SandboxRefusal`, `SandboxCode::{FolderRefused, ProgramUnusable, SetupFailed}`, `record::home_as_tilde`.
- Produces:

```rust
pub const FOLDER_REFUSED: &str = "Strands Box cannot guard a folder under /tmp or the home folder itself. Move the repository, or choose no sandbox.";
/// Every import of the person's Claude Code set-up, off (box 0.3.3 accepts all seven).
pub const CREATE_IMPORTS_OFF: [&str; 7] = [
    "claude.import-skills=false", "claude.import-settings=false", "claude.import-app-state=false",
    "claude.import-memory=false", "claude.import-env=false", "claude.import-mcp=false", "claude.import-hooks=false",
];
pub fn id12(id: AgentId) -> String;               // the id's first 12 hex digits
pub fn profile_name(id: AgentId) -> String;       // "sa-" + id12
/// Whether box would refuse `folder` (or, for a worktree, `repository`): under `/tmp` or
/// `/private/tmp`, or the person's home itself. Paths are given canonical.
pub fn folder_refused(folder: &Path, repository: Option<&Path>, user_home: Option<&Path>) -> bool;
/// The file box is given: a mise shim's install of `version` when there is one, else `found`.
pub fn claude_path(found: &Path, version: Option<&semver::Version>, exists: impl Fn(&Path) -> bool) -> PathBuf;
/// Whether `head` (a file's first bytes) begins a Mach-O, a universal or an ELF program.
pub fn is_native_program(head: &[u8]) -> bool;
/// `anthropic` when `sign_in` holds ANTHROPIC_API_KEY, else `claude-subscription`.
pub fn model_pack(sign_in: &[String]) -> &'static str;
pub fn create_args(name: &str, pack: &str, policy: BoxPolicy, tools: &[String], claude: &Path) -> Vec<String>;
pub fn delete_args(name: &str) -> Vec<String>;
/// What a box line says, without `box: ` / `strands-box: ` and a following `error: `,
/// the home as `~`, cut to `max` characters, with no `.` at its end.
pub fn box_line_text(line: &str, user_home: Option<&Path>, max: usize) -> String;
/// `Strands Box could not set up this agent: LINE.` from box's stderr: its first error line,
/// else its last line, else `box exited with <code>`; LINE at most 200 characters.
pub fn setup_failed(stderr: &str, code: Option<i32>, user_home: Option<&Path>) -> SandboxRefusal;
/// The folder rule, the program, then `box profile create` in the agent's folder.
///
/// # Errors
/// `sandbox_folder_refused`, `sandbox_program_unusable` or `sandbox_setup_failed`.
pub async fn create_profile(file: &Path, env: &BoxEnv, config: &BoxConfig, agent: &SandboxedAgent) -> Result<(), SandboxRefusal>;
/// `box profile delete <name> --no-ask` (by name: the sweep deletes profiles that have no agent).
/// Its refusal's sentence is never shown: a close reads only that it failed and logs plan 1's
/// `sandbox not removed; left to the sweep`, and the sweep logs the profile's name and leaves
/// it to the next start.
///
/// # Errors
/// `sandbox_setup_failed` (its code is what callers read) when box refuses or does not answer.
pub async fn delete_profile(file: &Path, env: &BoxEnv, config: &BoxConfig, name: &str) -> Result<(), SandboxRefusal>;
```

`create_args` is, in this order: `profile create <name> --with claude,<pack> --policy <policy word> --tools <tools joined by ,> --option claude.host=anthropic --option agent.skip-permissions=true --option claude.path=<claude>`, then `--option` and each of `CREATE_IMPORTS_OFF`. A program the adapter cannot read, a missing `made_with`, or a file whose head is not native is `sandbox_program_unusable` with `Strands Box cannot run this runtime's claude (FILE): it needs Claude Code's native program, not a script.` (FILE with the home as `~`). `create_profile` makes `box_home()` and `box_user_home()` (0700) first; box's env is `env.with(agent.fixed_env)`; the call is `BOX_CALL_FOR`, 64 KiB. No value is in its environment (only `fixed_env`), so its stderr needs no masker.

**`fake-box`, this task.** `profile create NAME … --with claude,PACK …`: with no `BOX_HOME` set, `box: error: BOX_HOME is not set` and exit 2; when the file `create-exit` holds a number, `box: error: ` and the file `create-error` (else `could not start Claude Code`) on stderr, exit with it, nothing made; else `$BOX_HOME/profiles/NAME/profile.toml` is written as

```toml
packs = ["@box/claude", "@box/PACK", "@box/git"]

[project]
access = "write"
```

and `✓ Wrote profile NAME.` printed; exit 0. `profile delete NAME --no-ask`: without `--no-ask`, `box: error: box asks before it removes anything; pass --no-ask to remove without a terminal`, exit 1; when `delete-exit` holds a number, `box: error: could not delete NAME`, exit with it; else the profile's folder and every `$BOX_HOME/r/<id>` whose `profile` file names NAME are removed, `box: deleted profile NAME` (box 0.3.3's words), exit 0. `FakeBox::profile_text(box_home, name) -> String` reads a profile's file.

- [ ] **Step 1: Write the failing tests** — unit tests in `profile.rs`:

```rust
#[test]
fn the_folder_rule_refuses_tmp_and_the_home_folder_itself() {
    let home = Some(Path::new("/path/to/person"));
    assert!(folder_refused(Path::new("/tmp/work"), None, home));
    assert!(folder_refused(Path::new("/private/tmp/work"), None, home));
    assert!(folder_refused(Path::new("/path/to/person"), None, home));
    assert!(folder_refused(Path::new("/path/to/work/wt"), Some(Path::new("/private/tmp/repo")), home));
    assert!(!folder_refused(Path::new("/path/to/person/code/work"), None, home));
    assert!(!folder_refused(Path::new("/private/var/tmp/work"), None, home));
    assert!(!folder_refused(Path::new("/tmpfiles/work"), None, home));
}

#[test]
fn a_shim_is_followed_to_its_install_and_a_script_is_not_native() {
    let shim = Path::new("/path/to/mise/data/shims/claude");
    let v = Version::new(2, 1, 339);
    let install = PathBuf::from("/path/to/mise/data/installs/claude/2.1.339/claude");
    assert_eq!(claude_path(shim, Some(&v), |p| p == install), install);
    assert_eq!(claude_path(shim, Some(&v), |_| false), shim);
    assert_eq!(claude_path(shim, None, |_| true), shim);
    assert_eq!(claude_path(Path::new("/path/to/bin/claude"), Some(&v), |_| true), PathBuf::from("/path/to/bin/claude"));
    assert!(is_native_program(b"\x7fELF\x02\x01"));
    assert!(is_native_program(&[0xcf, 0xfa, 0xed, 0xfe]));
    assert!(is_native_program(&[0xca, 0xfe, 0xba, 0xbe]));
    assert!(!is_native_program(b"#!/bin/sh"));
    assert!(!is_native_program(b""));
}

#[test]
fn the_create_and_delete_arguments() {
    let tools = vec!["git".to_owned(), "npm".to_owned()];
    let args = create_args("sa-0123456789ab", "anthropic", BoxPolicy::Scoped, &tools, Path::new("/path/to/claude"));
    let want = [
        "profile", "create", "sa-0123456789ab", "--with", "claude,anthropic", "--policy", "scoped",
        "--tools", "git,npm", "--option", "claude.host=anthropic", "--option", "agent.skip-permissions=true",
        "--option", "claude.path=/path/to/claude", "--option", "claude.import-skills=false",
        "--option", "claude.import-settings=false", "--option", "claude.import-app-state=false",
        "--option", "claude.import-memory=false", "--option", "claude.import-env=false",
        "--option", "claude.import-mcp=false", "--option", "claude.import-hooks=false",
    ];
    assert_eq!(args, want);
    assert_eq!(delete_args("sa-0123456789ab"), ["profile", "delete", "sa-0123456789ab", "--no-ask"]);
    assert_eq!(model_pack(&["CLAUDE_CODE_OAUTH_TOKEN".into()]), "claude-subscription");
}

#[test]
fn a_box_line_is_said_without_its_prefix_with_the_home_as_tilde() {
    let home = Some(Path::new("/path/to/person"));
    assert_eq!(box_line_text("box: error: could not start /path/to/person/bin/claude.", home, 200), "could not start ~/bin/claude");
    assert_eq!(box_line_text("strands-box: error[B0119]: containment setup failed", home, 200), "error[B0119]: containment setup failed");
    assert_eq!(box_line_text(&format!("box: error: {}", "x".repeat(400)), home, 200).chars().count(), 200);
}
```

In `tests/box_sandbox.rs` (helper `fn an_agent(dir: &Path, isolation: Isolation) -> SandboxedAgent`: a folder `dir/work` made, `made_with` with `program_file` a file `dir/claude` whose bytes are `b"\x7fELF"` and zeros (never run), version 2.1.339, tools `["git"]`, sign-in `["ANTHROPIC_API_KEY"]`, `policy: Some(BoxPolicy::Scoped)`, `fixed_env` the manifest's two):

```rust
#[tokio::test]
async fn a_profile_is_made_in_the_daemon_s_box_home_with_every_import_off() {
    let (dir, fake, config, env) = a_box();   // a_dir, FakeBox, BoxConfig over `dir/home`, BoxEnv
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    let calls = fake.calls();
    // Not a shim, so the file is given as the program check found it (never canonicalised).
    let claude = agent.made_with.as_ref().map(|m| m.program_file.clone()).unwrap_or_default();
    assert_eq!(calls[0].args, create_args(&profile_name(agent.id), "anthropic", BoxPolicy::Scoped, &["git".into()], &claude));
    assert!(fake.profile_text(&config.box_home(), &profile_name(agent.id)).contains("\"@box/anthropic\""));
}

#[tokio::test]
async fn box_s_refusal_is_the_setup_sentence_and_nothing_is_left() {
    let (dir, fake, mut config, _) = a_box();
    config.user_home = Some(dir.path().to_path_buf());
    let env = BoxEnv::new(&config, |_| false);
    fake.set("create-exit", "1");
    fake.set("create-error", &format!("could not start Claude Code at {}/claude", dir.path().display()));
    let agent = an_agent(dir.path(), Isolation::Folder);
    let refused = create_profile(fake.file(), &env, &config, &agent).await.err().unwrap_or_else(|| panic!("box's refusal was not said"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(refused.sentence, "Strands Box could not set up this agent: could not start Claude Code at ~/claude.");
    assert!(!config.box_home().join("profiles").join(profile_name(agent.id)).exists());
}

#[tokio::test]
async fn a_script_is_not_given_to_box() {
    let (dir, fake, config, env) = a_box();
    let mut agent = an_agent(dir.path(), Isolation::Folder);
    let script = shell_script(&dir.path().join("claude-script"), "echo '2.1.339 (Claude Code)'");
    if let Some(made) = agent.made_with.as_mut() { made.program_file = script; }
    let refused = create_profile(fake.file(), &env, &config, &agent).await.err().unwrap_or_else(|| panic!("a script was given to box"));
    assert_eq!(refused.code, SandboxCode::ProgramUnusable);
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn a_profile_is_deleted_with_no_ask_and_its_runs_with_it() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    delete_profile(fake.file(), &env, &config, &profile_name(agent.id)).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    assert_eq!(fake.calls()[1].args, delete_args(&profile_name(agent.id)));
    assert!(!config.box_home().join("profiles").join(profile_name(agent.id)).exists());
}

#[tokio::test]
async fn a_refused_delete_is_refused_and_the_profile_stays() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    fake.set("delete-exit", "1");
    let refused = delete_profile(fake.file(), &env, &config, &profile_name(agent.id)).await.err()
        .unwrap_or_else(|| panic!("a refused delete was not said"));
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert!(config.box_home().join("profiles").join(profile_name(agent.id)).exists(), "box refused, so nothing was deleted");
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::strands_box`, `nice -n 10 cargo test -p smithagents-server --test box_sandbox`.

- [ ] **Step 3: Write the code** — as Interfaces. `create_profile`: the folder and, for a worktree, the repository are canonicalised (`std::fs::canonicalize`; one that fails is `sandbox_setup_failed` with `its folder could not be read`) before `folder_refused`; then `made_with` (`None` is `sandbox_program_unusable`, FILE `claude`), `claude_path(&file, version, Path::exists)`, its first 4 bytes read (`std::fs::File::open` + `read`; a failure is unusable), `is_native_program`; then the call in the agent's folder. A non-zero exit is `setup_failed(&out.stderr, out.code, user_home)`; `TimedOut` is `Strands Box could not set up this agent: box did not answer in time.`; `Spawn` is `…: box could not be started.`. `profile_name` and `id12` read `id.0.simple()`.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test box_sandbox --test sandboxed_agents`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagents-test-support`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/tests/bin/fake-box tools/test-support/src/fake_box.rs crates/server/src/sandbox/record.rs crates/server/src/sandbox/strands_box crates/server/tests/box_sandbox.rs
git commit -m "$(cat <<'MSG'
feat(server): a Strands Box profile per agent, made with every import off

A folder under /tmp or the home folder itself is refused before box
runs, box is given Claude Code's native program (a mise shim is
followed), and box's refusal is said with the home folder as ~.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 7: The worktree's git grant, and the profile's rewrite before each turn

Decisions 1 (the grant), 10, 12, 13 (the grant keys, `packs`, the subscription pack), 25; the owner's calls 4, 11.

**Files:**
- Modify: `crates/server/src/sandbox/strands_box/mod.rs` (`pub mod grant; pub mod rewrite;`); Create: `…/grant.rs`, `…/rewrite.rs`
- Modify: `crates/server/tests/box_sandbox.rs` (four tests)

**Interfaces:**
- Consumes: `git::common_dir`, `toml_edit::DocumentMut`, `InjectRoute`, `RouteHeader`, `SandboxRun`, `setup_failed`, `profile_name`, `model_pack`.
- Produces:

```rust
// grant.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitGrant { pub read: Vec<PathBuf>, pub write: Vec<PathBuf> }
/// The branch's own folder: its first two segments when the second is 8 hex digits.
pub fn grant_folder(branch: &str) -> Option<&str>;
/// Read the git folder; write `objects`, the branch's ref folder and log folder, and the
/// worktree's own entry. `None` when the branch has no folder of its own.
pub fn git_grant(common: &Path, worktree_entry: &Path, branch: &str) -> Option<GitGrant>;
/// Writes `grant` into `[agent.filesystem]` and `[tool.git.filesystem]`: `read` and `write`
/// arrays, each path once.
pub fn grant_tables(doc: &mut toml_edit::DocumentMut, grant: &GitGrant);
/// The worktree's entry in the git folder, from its `.git` file's `gitdir: ` line.
///
/// # Errors
/// The file cannot be read or holds no such line.
pub fn worktree_entry(folder: &Path) -> std::io::Result<PathBuf>;
/// Makes the ref and log folders the grant writes (git can remove an empty one).
///
/// # Errors
/// A folder cannot be made.
pub fn make_ref_folders(grant: &GitGrant) -> std::io::Result<()>;
/// The grant of a worktree agent (`None` for a folder agent): `common_dir`, the entry, the branch.
///
/// # Errors
/// `sandbox_setup_failed` when git, the entry or the branch cannot be read.
pub async fn grant_of(agent: &SandboxedAgent) -> Result<Option<GitGrant>, SandboxRefusal>;

// rewrite.rs
pub const PACKS_KEY: &str = "packs";
pub const ANTHROPIC_PACK: &str = "@box/anthropic";
/// Claude Code's subscription sign-in pack, as box writes it in `packs`.
pub const SUBSCRIPTION_PACK: &str = "@box/claude-subscription";
pub fn profile_file(box_home: &Path, id: AgentId) -> PathBuf;   // <box_home>/profiles/sa-<id12>/profile.toml
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewriteError { Unreadable }
/// The parts the daemon owns, made again: the one model pack in `packs`, one
/// `[egress.sa-N]` per inject route, one `[agent.env]` entry per plain route.
///
/// # Errors
/// `Unreadable` when `packs` is missing or is not an array.
pub fn rewrite(doc: &mut toml_edit::DocumentMut, pack: &str, inject: &[InjectRoute], plain: &[String]) -> Result<(), RewriteError>;
/// Reads, changes and writes back `path` (a temporary file beside it, then a rename).
///
/// # Errors
/// `sandbox_setup_failed`: `…: its profile could not be read.` or `…: its profile could not be written.`
pub fn edit_profile(path: &Path, change: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<(), RewriteError>) -> Result<(), SandboxRefusal>;
/// Before a turn: the ref folders made again, then the rewrite for `run`'s routes.
///
/// # Errors
/// As `grant_of` and `edit_profile`.
pub async fn prepare_turn(box_home: &Path, run: &SandboxRun) -> Result<(), SandboxRefusal>;
```

The rewrite's rules: in `packs`, `ANTHROPIC_PACK` and `SUBSCRIPTION_PACK` are taken out and the turn's (`ANTHROPIC_PACK` for `anthropic`, else `SUBSCRIPTION_PACK`) is added; every key of `[egress]` that begins `sa-` is taken out, then `[egress.sa-N]` (N from 1, in the routes' order) gets `destinations = [hosts]`, `secret.ref = "env://NAME"`, and `secret.header = "H"` for a `{"name": H}` header (a `bearer` route has no header key; a `token` or `basic_auth` route is unplaced by `route_table` and never reaches here, and is passed over if one does); in `[agent.env]`, each entry whose value is `{ from = "env:<its own name>" }` is taken out, then `NAME = { from = "env:NAME" }` per plain route. Anything else in the file is left as box wrote it.

- [ ] **Step 1: Write the failing tests** — unit tests in `grant.rs` and `rewrite.rs`:

```rust
#[test]
fn the_grant_names_only_this_agent_s_folders() {
    let common = Path::new("/path/to/repo/.git");
    let entry = Path::new("/path/to/repo/.git/worktrees/mercury");
    let grant = git_grant(common, entry, "agent/1a2b3c4d/mercury").unwrap_or_else(|| panic!("no grant"));
    assert_eq!(grant.read, [PathBuf::from("/path/to/repo/.git")]);
    assert_eq!(grant.write, [
        "/path/to/repo/.git/objects",
        "/path/to/repo/.git/refs/heads/agent/1a2b3c4d",
        "/path/to/repo/.git/logs/refs/heads/agent/1a2b3c4d",
        "/path/to/repo/.git/worktrees/mercury",
    ].map(PathBuf::from));
    // A branch in the shared folder is never granted.
    assert_eq!(git_grant(common, entry, "agent/mercury-1a2b3c4d"), None);
    assert_eq!(grant_folder("intent/1a2b3c4d/fix/login"), Some("intent/1a2b3c4d"));
}

#[test]
fn the_grant_is_in_both_tables_once() {
    let mut doc: DocumentMut = "packs = []\n".parse().unwrap_or_else(|e| panic!("{e}"));
    let grant = GitGrant { read: vec!["/path/to/g".into()], write: vec!["/path/to/g/objects".into()] };
    grant_tables(&mut doc, &grant);
    grant_tables(&mut doc, &grant);
    for table in [&doc["agent"]["filesystem"], &doc["tool"]["git"]["filesystem"]] {
        assert_eq!(table["read"].as_array().map(|a| a.len()), Some(1));
        assert_eq!(table["write"].as_array().and_then(|a| a.get(0)).and_then(|v| v.as_str()), Some("/path/to/g/objects"));
    }
}

#[test]
fn the_rewrite_replaces_what_the_daemon_owns_and_nothing_else() {
    let mut doc: DocumentMut = CREATED.parse().unwrap_or_else(|e| panic!("{e}"));  // fake-box's profile, with `@box/anthropic`
    let inject = [
        InjectRoute { variable: "GH_TOKEN".into(), hosts: vec!["api.github.com".into()], header: RouteHeader::Bearer },
        InjectRoute { variable: "X_KEY".into(), hosts: vec!["api.example.com".into()], header: RouteHeader::Name("x-api-key".into()) },
    ];
    rewrite(&mut doc, "anthropic", &inject, &["LOG_LEVEL".into()]).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(strings(&doc["packs"]), ["@box/claude", "@box/git", "@box/anthropic"]);
    assert_eq!(doc["egress"]["sa-1"]["secret"]["ref"].as_str(), Some("env://GH_TOKEN"));
    assert!(doc["egress"]["sa-1"]["secret"].get("header").is_none());
    assert_eq!(doc["egress"]["sa-2"]["secret"]["header"].as_str(), Some("x-api-key"));
    assert_eq!(strings(&doc["egress"]["sa-2"]["destinations"]), ["api.example.com"]);
    assert_eq!(doc["agent"]["env"]["LOG_LEVEL"]["from"].as_str(), Some("env:LOG_LEVEL"));
    assert_eq!(doc["project"]["access"].as_str(), Some("write"));
    rewrite(&mut doc, "claude-subscription", &[], &[]).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(strings(&doc["packs"]), ["@box/claude", "@box/git", "@box/claude-subscription"]);
    assert!(doc.get("egress").and_then(|e| e.get("sa-1")).is_none());
    assert!(doc.get("agent").and_then(|a| a.get("env")).and_then(|e| e.get("LOG_LEVEL")).is_none());
    let mut broken: DocumentMut = "[project]\n".parse().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rewrite(&mut broken, "anthropic", &[], &[]), Err(RewriteError::Unreadable));
}
```

In `tests/box_sandbox.rs` (helper `a_worktree_agent(dir)`: a real repository made by `smithagents_test_support::init_repo` under `a_dir()`, a worktree on `agent/<h>/mercury` made with real `git worktree add -b`, the agent's `branch` that name, `repository` the repository):

```rust
#[tokio::test]
async fn the_ref_folders_are_made_again_before_a_turn() {
    let (dir, fake, config, env) = a_box();
    let agent = a_worktree_agent(dir.path());
    create_profile(fake.file(), &env, &config, &agent).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    let grant = grant_of(&agent).await.unwrap_or_else(|r| panic!("{}", r.sentence)).unwrap_or_else(|| panic!("no grant"));
    let refs = grant.write[1].clone();
    git(&agent.repository, &["pack-refs", "--all"]);
    let _ = std::fs::remove_dir_all(&refs);
    prepare_turn(&config.box_home(), &a_run(agent, routes_of(&["ANTHROPIC_API_KEY"], &[], &[]))).await
        .unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    assert!(refs.is_dir());
}

#[tokio::test]
async fn the_rewrite_names_variables_and_never_a_value() {
    let (dir, fake, config, env) = a_box();
    let agent = an_agent(dir.path(), Isolation::Folder);
    create_profile(fake.file(), &env, &config, &agent).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    let run = a_run_with_values(agent, &[("ANTHROPIC_API_KEY", "key-5ecret"), ("GH_TOKEN", "gh-5ecret"), ("LOG_LEVEL", "plain-5ecret")]);
    prepare_turn(&config.box_home(), &run).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    let text = fake.profile_text(&config.box_home(), &profile_name(run.agent.id));
    assert!(!text.contains("5ecret"), "{text}");
    assert!(text.contains("env://GH_TOKEN") && text.contains("env:LOG_LEVEL"), "{text}");
}
```

(`a_run`, `routes_of` and `a_run_with_values` build a `SandboxRun` with a `FakeSandbox` adapter, the routes given — `GH_TOKEN` an inject route to `api.github.com` with `bearer`, `LOG_LEVEL` plain — and an `AgentEnv` of the pairs.)

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::strands_box`, `nice -n 10 cargo test -p smithagents-server --test box_sandbox`.

- [ ] **Step 3: Write the code** — as Interfaces. `grant_of` runs `git::common_dir(&agent.repository)` (an error is `…: its repository could not be read.`), `worktree_entry(&agent.folder)` (made absolute against the folder when relative), and `git_grant` (`None` is `…: its branch has no folder of its own.`). `edit_profile` writes the new text to `profile.toml.sa-tmp` beside it with the old file's mode, then renames it. `prepare_turn`: for a worktree agent, `grant_of` and `make_ref_folders`; then `edit_profile(profile_file(..), |doc| rewrite(doc, model_pack(&run.routes.sign_in), &run.routes.inject, &run.routes.plain))`.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/sandbox/strands_box crates/server/tests/box_sandbox.rs
git commit -m "$(cat <<'MSG'
feat(server): a boxed worktree's narrow git grant, and the profile made again before each turn

A worktree agent may write its git folder's objects, its own branch's
ref and log folders and its own worktree entry, nothing more. Before a
turn the profile's model pack, routes and plain variables are written
again from the routes, by name only.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 8: The turn's arguments, and box's stderr sorted

Decisions 3 (the box named at its first line), 20; "Where the design is wrong" 1.

**Files:**
- Modify: `crates/server/src/sandbox/strands_box/mod.rs` (`pub mod turn;`); Create: `…/turn.rs`
- Modify: `crates/server/tests/box_sandbox.rs` (two tests)

**Interfaces:**
- Consumes: `StderrSorter`, `StderrLine`, `SandboxRun::run_id`, `box_line_text`, `profile_name`.
- Produces:

```rust
// turn.rs
/// Whether `text` is a box ID: `b-` and 16 lower-case hex digits.
pub fn is_box_id(text: &str) -> bool;
/// `run sa-<id12> --no-banner -- <args without --dangerously-skip-permissions>`.
pub fn run_args(id: AgentId, program_args: Vec<String>) -> Vec<String>;
/// The box ID that `box: running profile <p> with box ID <id> (…` names, when it is one.
pub fn box_id_of(line: &str) -> Option<&str>;
/// Sorts one boxed turn's stderr: box's lines and their indented continuations are box's;
/// box's error lines are the sentence (the first; masked later with the failure, the home
/// as `~`, at most 300 characters); the first line naming the box sets `run.run_id`.
pub struct BoxSorter { /* private */ }
impl BoxSorter { pub fn new(run: Arc<SandboxRun>, user_home: Option<PathBuf>) -> BoxSorter; }
impl StderrSorter for BoxSorter { /* … */ }
```

The sorting rules: a line beginning `box:` or `strands-box:` is box's: one beginning `box: error:` or `strands-box: error[` is `ToolError`, any other `Dropped`; a line beginning `error[` and a code (one capital letter and four digits) and `]:` is `ToolError` (the runs' table shows these lines; whether box writes them with a prefix was not recorded); a line beginning with two spaces after one of box's lines is `Dropped` (its continuation); any other line is `Program`, and ends a run of box's lines.

- [ ] **Step 1: Write the failing tests** — unit tests in `turn.rs`:

```rust
#[test]
fn a_box_id_is_b_and_16_hex_digits() {
    assert!(is_box_id("b-0123456789abcdef"));
    for not in ["b-0123456789ABCDEF", "b-0123", "x-0123456789abcdef", "b-0123456789abcdef0", "../b-0123456789abcdef"] {
        assert!(!is_box_id(not), "{not}");
    }
}

#[test]
fn the_turn_runs_the_profile_without_box_s_own_permission_switch() {
    let id = AgentId::new();
    let args = vec!["-p".to_owned(), "--dangerously-skip-permissions".to_owned(), "--output-format".to_owned(), "stream-json".to_owned()];
    let want = ["run".to_owned(), profile_name(id), "--no-banner".to_owned(), "--".to_owned(), "-p".to_owned(), "--output-format".to_owned(), "stream-json".to_owned()];
    assert_eq!(run_args(id, args), want);
    assert_eq!(box_id_of("box: running profile sa-0123456789ab with box ID b-0000000000000001 (records: /path/to/r)"), Some("b-0000000000000001"));
    assert_eq!(box_id_of("box: running profile sa-0123456789ab with box ID ../x (records: /path/to/r)"), None);
}
```

In `tests/box_sandbox.rs` (the stderr shape of the recorded runs, every path a placeholder):

```rust
const BOX_STDERR: [&str; 9] = [
    "box: running profile sa-0123456789ab with box ID b-0000000000000001 (records: /path/to/home/box/r/b-0000000000000001/records.jsonl)",
    "box: to reuse this box run: box run sa-0123456789ab --box-id b-0000000000000001",
    "box: policy history: BOX_HOME=/path/to/home/box box runs history b-0000000000000001",
    "strands-box: note[B0301]: box b-0000000000000001 created · config /path/to/home/box/r/b-0000000000000001/box.toml",
    "strands-box: note[B0201]: [tool.git] runs /path/to/git with no policy decision over these paths:",
    "  read        /path/to/work  (read-write)",
    "  exec        /path/to/git  (command, implicit)",
    "strands-box: note[B0302]: starting workload",
    "a line of the program's own",
];

#[test]
fn box_s_notes_and_their_indented_lines_are_dropped() {
    let dir = a_dir();
    let run = Arc::new(a_run(an_agent(dir.path(), Isolation::Folder), routes_of(&["ANTHROPIC_API_KEY"], &[], &[])));
    let mut sorter = BoxSorter::new(Arc::clone(&run), Some("/path/to/person".into()));
    let sorted: Vec<StderrLine> = BOX_STDERR.iter().map(|line| sorter.line(line)).collect();
    assert_eq!(sorted[..8], [StderrLine::Dropped; 8]);
    assert_eq!(sorted[8], StderrLine::Program);
    assert_eq!(sorter.sentence(), None);
    assert_eq!(run.run_id.get().map(String::as_str), Some("b-0000000000000001"));
}

#[test]
fn box_s_first_error_is_the_sentence() {
    let dir = a_dir();
    let run = Arc::new(a_run(an_agent(dir.path(), Isolation::Folder), routes_of(&["ANTHROPIC_API_KEY"], &[], &[])));
    let mut sorter = BoxSorter::new(run, Some("/path/to/person".into()));
    assert_eq!(sorter.line("strands-box: error[B0119]: containment setup failed at /path/to/person/work"), StderrLine::ToolError);
    assert_eq!(sorter.line("error[H0401]: apply failed: grant is too broad"), StderrLine::ToolError);
    assert_eq!(sorter.line("  /path/to/person/work"), StderrLine::Dropped);
    assert_eq!(sorter.sentence().as_deref(), Some("error[B0119]: containment setup failed at ~/work"));
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::strands_box`, `nice -n 10 cargo test -p smithagents-server --test box_sandbox`.

- [ ] **Step 3: Write the code** — as Interfaces. `BoxSorter` keeps whether the last line was box's and the first error's text (`box_line_text(line, user_home, 300)`); it sets `run.run_id` once, on the first line `box_id_of` reads (`box_id_of` answers only what `is_box_id` holds).

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/sandbox/strands_box crates/server/tests/box_sandbox.rs
git commit -m "$(cat <<'MSG'
feat(server): a boxed turn's arguments, and its stderr sorted

box's notes and their indented lines, which name host paths, are never
kept; its first error is the turn's sentence; the line that names the
turn's box names it for the turn's after-steps.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 9: The turn's record, and its box cleaned

Decisions 3, 6, 13 (`deny`); "Where the design is wrong" 8 and 13.

**Files:**
- Modify: `crates/server/tests/bin/fake-box` (`runs history`, `profile clean`)
- Modify: `crates/server/src/sandbox/strands_box/mod.rs` (`pub mod history;`); Create: `…/history.rs`
- Modify: `crates/server/tests/box_sandbox.rs` (`mod common;`, `a_finished_turn`, `BOX_ID`; four tests)

**Interfaces:**
- Consumes: `call_box`, `RECORD_READ_FOR`, `RECORD_MAX_BYTES`, `ToolRecord`, `RecordEntry`, `AfterTurn`, `SandboxRun::run_id`, `is_box_id`, `profile_name`.
- Produces:

```rust
/// Documented by box, not seen in a run: the result of a denied action.
pub const DENIED_RESULT: &str = "deny";
pub fn history_args(box_id: &str) -> Vec<String>;              // runs history <id> --format json
pub fn clean_args(profile: &str, box_id: &str) -> Vec<String>; // profile clean <profile> --box-id <id> --no-ask
/// box's history as a record: every object of the array an entry (`denied` when its
/// `result` is `deny`), counted by `result` and by `action` (a word not known is counted
/// under itself); anything but a JSON array of objects is `Unreadable`.
pub fn record_of(json: &[u8]) -> ToolRecord;
/// Cleans `box_id` of `profile` (`BOX_CALL_FOR`); when box refuses, fails or does not
/// answer, `a Strands Box run was not cleaned; left to the sweep` is logged with `agent`
/// only, and the next start's sweep cleans it. Whether it was cleaned.
pub async fn clean_box(file: &Path, env: &BoxEnv, config: &BoxConfig, agent: AgentId, profile: &str, box_id: &str) -> bool;
/// After a boxed turn: with no box ID, `Unreadable` and nothing run; else the history
/// (`RECORD_READ_FOR`, `RECORD_MAX_BYTES`; a failure, a non-zero exit or too much is
/// `Unreadable`), then the clean, whatever the history was.
pub async fn after_box_turn(file: &Path, env: &BoxEnv, config: &BoxConfig, run: &SandboxRun) -> AfterTurn;
```

**`fake-box`, this task.** `runs history ID --format json`: when `history-exit` holds a number, `box: error: no box ID` and exit with it; else prints the file `history`, or else this array (the recorded shape; the `deny` entry is the documented word, with a placeholder path):

```json
[
{"time":"2026-12-06T03:22:23.243055000Z","result":"installed","enforced":null,"action":"policy","resource":"policy.dw","rule":null,"reason":null},
{"time":"2026-12-06T03:22:24.959714000Z","result":"permit","enforced":null,"action":"net:connect","resource":"api.anthropic.com:443","rule":"route_anthropic_connect","reason":null},
{"time":"2026-12-06T03:22:25.000000000Z","result":"deny","enforced":true,"action":"fs:write","resource":"/path/to/person/.ssh/config","rule":null,"reason":"not granted"}
]
```

`profile clean NAME --box-id ID --no-ask`: without `--no-ask`, box's sentence of R-B4 (`box: error: box asks before it removes anything; pass --no-ask to remove without a terminal`), exit 1; when the file `running` (profile names whose box still runs, one per line) names NAME, `box: error: ID is still running, so nothing was removed; exit that box, then run box profile clean again`, exit 1; else `$BOX_HOME/r/ID` is removed and `box: removed box ID of profile NAME` printed, exit 0. Any other `profile clean` is `fake-box: … is not faked` until Task 10.

- [ ] **Step 1: Write the failing tests** — unit tests in `history.rs`:

```rust
#[test]
fn the_history_is_every_entry_and_its_counts() {
    let ToolRecord::Read { entries, counts, .. } = record_of(FIXTURE.as_bytes()) else { panic!("unreadable") };
    assert_eq!(entries.len(), 3);
    assert_eq!(entries.iter().filter(|e| e.denied).count(), 1);
    assert_eq!(counts["result"]["permit"], 1);
    assert_eq!(counts["result"]["deny"], 1);
    assert_eq!(counts["action"]["fs:write"], 1);
    assert_eq!(record_of(b"{\"not\":\"an array\"}"), ToolRecord::Unreadable);
    assert_eq!(record_of(b"[1, 2]"), ToolRecord::Unreadable);
    assert_eq!(history_args("b-0000000000000001"), ["runs", "history", "b-0000000000000001", "--format", "json"]);
    assert_eq!(clean_args("sa-0123456789ab", "b-0000000000000001"), ["profile", "clean", "sa-0123456789ab", "--box-id", "b-0000000000000001", "--no-ask"]);
}
```

In `tests/box_sandbox.rs` (helper `a_finished_turn(dir, config, fake, env, box_id) -> SandboxRun`: a profile made, `run_id` set to `box_id`, and `<box_home>/r/<box_id>/profile` written as fake-box's `run` will write it in Task 11; `const BOX_ID: &str = "b-0000000000000001"`). The file gains `mod common;` here, for `common::logs::logs()`: the binary's one global subscriber, which every log test of `box_sandbox.rs` (Tasks 9, 10, 11) calls first, as `sandboxed_agents.rs`' do. One subscriber serves the binary's thirty or so tests, so: a line that must be there is read only with `logs().lines_with(&[text, &agent_id.to_string()])`, the test's own agent id in it (a line keyed by the provider alone is shown through `fake.calls()` instead); a text that must not be there is read on `logs().text()` whole only when it is the test's own (its temporary folder, its invented value); otherwise the absence of a message is read per agent id (`lines_with(&[text, id])` empty).

```rust
#[tokio::test]
async fn a_turn_s_box_is_read_then_cleaned() {
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert!(matches!(after.record, ToolRecord::Read { .. }));
    let words: Vec<_> = fake.calls().iter().skip(1).map(|c| c.args[..2].join(" ")).collect();
    assert_eq!(words, ["runs history", "profile clean"]);
    assert!(!config.box_home().join("r").join(BOX_ID).exists());
}

#[tokio::test]
async fn a_clean_refused_while_box_runs_is_left_to_the_sweep() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    fake.set("running", &profile_name(run.agent.id));
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert!(matches!(after.record, ToolRecord::Read { .. }), "the record does not wait for the clean");
    assert!(config.box_home().join("r").join(BOX_ID).exists(), "box refused, so nothing was removed");
    let lines = logs.lines_with(&["a Strands Box run was not cleaned", &run.agent.id.to_string()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    // Every test of the binary shares the box ID, so it is read on this agent's line only.
    assert!(!lines[0].contains(BOX_ID) && !lines[0].contains('/'), "{}", lines[0]);
    assert!(!logs.text().contains(&dir.path().display().to_string()), "a path of this test was logged");
}

#[tokio::test]
async fn an_unreadable_history_still_cleans_its_box() {
    let (dir, fake, config, env) = a_box();
    let run = a_finished_turn(dir.path(), &config, &fake, &env, BOX_ID).await;
    fake.set("history-exit", "1");
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert_eq!(after.record, ToolRecord::Unreadable);
    assert!(!config.box_home().join("r").join(BOX_ID).exists());
}

#[tokio::test]
async fn a_turn_with_no_box_id_runs_no_box() {
    let (dir, fake, config, env) = a_box();
    let run = a_run(an_agent(dir.path(), Isolation::Folder), routes_of(&["ANTHROPIC_API_KEY"], &[], &[]));
    let after = after_box_turn(fake.file(), &env, &config, &run).await;
    assert_eq!(after.record, ToolRecord::Unreadable);
    assert!(fake.calls().is_empty());
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::strands_box`, `nice -n 10 cargo test -p smithagents-server --test box_sandbox`.

- [ ] **Step 3: Write the code** — as Interfaces. `record_of` keeps each object's members as the entry's `fields` (plan 1's `keep` masks every string and orders denied entries first); `totals` and `note` are `None`. A box ID read from `run.run_id` is used only when `is_box_id` holds.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/tests/bin/fake-box crates/server/src/sandbox/strands_box crates/server/tests/box_sandbox.rs
git commit -m "$(cat <<'MSG'
feat(server): a boxed turn's record is box's history, and its box is cleaned after

The history is read whole into entries and counts; the box is cleaned
whether or not it could be read, and a box that box will not clean is
left to the next start's sweep.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 10: The start sweep for box: profiles of closed agents deleted, every finished box cleaned

Decisions 6, 18; "Where the design is wrong" 15; the design's start-up sweep.

**Files:**
- Modify: `crates/server/tests/bin/fake-box` (`profile clean NAME --no-ask` and `profile clean --all --no-ask`)
- Modify: `crates/server/src/sandbox/strands_box/mod.rs` (`pub mod sweep;`); Create: `…/sweep.rs`
- Modify: `crates/server/tests/box_sandbox.rs` (four tests)

**Interfaces:**
- Consumes: `delete_profile`, `call_box`, `BOX_CALL_FOR`, `profile_name`, `id12`, `a_finished_turn` and `common::logs::logs()` (Task 9); the service bounds the whole sweep by `SANDBOX_SWEEP_FOR` and holds creation behind its gate (Task 4b).
- Produces:

```rust
/// `profile clean --all --no-ask`: every finished box of every profile in box's home.
pub fn clean_all_args() -> Vec<String>;
/// `profile clean <profile> --no-ask`: every finished box of one profile.
pub fn clean_profile_args(profile: &str) -> Vec<String>;
/// The profiles under `<box_home>/profiles` named `sa-` and 12 hex digits that no agent
/// of `keep` owns. Any other folder there is not one the daemon made and is never deleted
/// (`clean --all` still cleans its finished boxes).
pub fn profiles_to_delete(box_home: &Path, keep: &[AgentId]) -> Vec<String>;
/// The kept agents whose profile is there, with its name, sorted by name (the agent ids' order).
pub fn profiles_to_clean(box_home: &Path, keep: &[AgentId]) -> Vec<(AgentId, String)>;
/// Deletes each of `profiles_to_delete`; then, when `profiles_to_clean` is not empty, one
/// `clean --all`, and only when box refuses it, fails or does not answer, each kept profile's
/// clean in order. Runs no box when the profiles folder holds no `sa-` profile. Each call is
/// `BOX_CALL_FOR`; a refusal is logged by agent id or profile name, never a path or box's words.
pub async fn sweep_box(file: &Path, env: &BoxEnv, config: &BoxConfig, keep: &[AgentId]);
```

The sweep runs once, at the daemon's start, before anything is prepared (Task 4b's gate), so no box of a turn of this daemon runs while it cleans; a box that still runs was left by a daemon that was killed, and box refuses to clean it. The fallback is the rare path: it is taken only while such a box runs, it goes through the kept profiles in a fixed order, and a sweep cut by the service's 120 s leaves the profiles after the cut to the next start, which begins again at the first.

**`fake-box`, this task.** `profile clean NAME --no-ask` (no `--box-id`): when `running` names NAME, `box: error: a box of profile NAME is still running, so nothing was removed` (the fake's own words: box's were seen for `--box-id` only; the daemon reads the exit code), exit 1; else every `$BOX_HOME/r/<id>` whose `profile` file names NAME is removed, and `box: removed N boxes of profile NAME` printed when N is not 0, else `box: no boxes found for profile NAME`; exit 0. `profile clean --all --no-ask`: when `running` holds any line, `box: error: a box is still running, so nothing was removed` (the fake's own words), exit 1; else every `$BOX_HOME/r/<id>` is removed, and `box: removed all N boxes` printed when N is not 0, else `box: no boxes found`; exit 0. Without `--no-ask`, both answer R-B4's sentence, exit 1, as the `--box-id` form does.

- [ ] **Step 1: Write the failing tests** — a unit test in `sweep.rs`:

```rust
#[test]
fn the_sweep_s_clean_arguments() {
    assert_eq!(clean_all_args(), ["profile", "clean", "--all", "--no-ask"]);
    assert_eq!(clean_profile_args("sa-0123456789ab"), ["profile", "clean", "sa-0123456789ab", "--no-ask"]);
}
```

In `tests/box_sandbox.rs`:

```rust
#[tokio::test]
async fn the_sweep_deletes_closed_and_unknown_profiles_and_keeps_open_ones() {
    let (dir, fake, config, env) = a_box();
    let [open, closed, unknown] = [1, 2, 3].map(|n| an_agent(&dir.path().join(format!("a{n}")), Isolation::Folder));
    for agent in [&open, &closed, &unknown] {
        create_profile(fake.file(), &env, &config, agent).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    }
    std::fs::create_dir_all(config.box_home().join("profiles/someone-else")).unwrap_or_else(|e| panic!("{e}"));
    let before = fake.calls().len();
    sweep_box(fake.file(), &env, &config, &[open.id]).await;
    let calls = &fake.calls()[before..];
    let mut deleted: Vec<String> = calls.iter().filter(|c| c.args[1] == "delete").map(|c| c.args[2].clone()).collect();
    deleted.sort();
    let mut want = vec![profile_name(closed.id), profile_name(unknown.id)];
    want.sort();
    assert_eq!(deleted, want);
    assert_eq!(calls.last().map(|c| c.args.clone()), Some(clean_all_args()), "the kept profile's boxes were not cleaned");
    assert!(config.box_home().join("profiles").join(profile_name(open.id)).exists());
    assert!(config.box_home().join("profiles/someone-else").exists());
}

#[tokio::test]
async fn the_sweep_cleans_every_finished_box_in_one_call() {
    let (dir, fake, config, env) = a_box();
    // One box whose clean was refused, and one whose ID line the daemon never read.
    let named = a_finished_turn(&dir.path().join("one"), &config, &fake, &env, "b-0000000000000001").await;
    let unnamed = a_finished_turn(&dir.path().join("two"), &config, &fake, &env, "b-0000000000000002").await;
    let before = fake.calls().len();
    sweep_box(fake.file(), &env, &config, &[named.agent.id, unnamed.agent.id]).await;
    let calls = &fake.calls()[before..];
    assert_eq!(calls.iter().map(|c| c.args.clone()).collect::<Vec<_>>(), [clean_all_args()]);
    assert!(!config.box_home().join("r/b-0000000000000001").exists());
    assert!(!config.box_home().join("r/b-0000000000000002").exists());
    assert!(config.box_home().join("profiles").join(profile_name(named.agent.id)).exists(), "a kept profile was deleted");
}

#[tokio::test]
async fn a_refused_clean_all_falls_back_to_each_kept_profile_in_order() {
    let logs = common::logs::logs();
    let (dir, fake, config, env) = a_box();
    let mut runs = Vec::new();
    for (n, id) in ["b-0000000000000001", "b-0000000000000002", "b-0000000000000003"].into_iter().enumerate() {
        runs.push(a_finished_turn(&dir.path().join(format!("a{n}")), &config, &fake, &env, id).await);
    }
    runs.sort_by_key(|run| profile_name(run.agent.id));
    // The second profile's box still runs: a daemon that was killed left it.
    fake.set("running", &profile_name(runs[1].agent.id));
    let keep: Vec<AgentId> = runs.iter().map(|run| run.agent.id).collect();
    let before = fake.calls().len();
    sweep_box(fake.file(), &env, &config, &keep).await;
    let all = fake.calls();
    let recorded = &all[before..];
    for call in recorded {
        assert_eq!((call.set["BOX_TELEMETRY"].as_str(), call.set["DO_NOT_TRACK"].as_str()), ("0", "1"), "{:?}", call.args);
    }
    // The refused `--all` is shown here, by the calls: its log line names no agent.
    let calls: Vec<Vec<String>> = recorded.iter().map(|c| c.args.clone()).collect();
    let mut want = vec![clean_all_args()];
    want.extend(runs.iter().map(|run| clean_profile_args(&profile_name(run.agent.id))));
    assert_eq!(calls, want);
    let left: Vec<bool> = runs.iter().map(|run| config.box_home().join("r").join(run.run_id.get().map(String::as_str).unwrap_or_default()).exists()).collect();
    assert_eq!(left, [false, true, false], "only the running box's profile kept its boxes");
    // Each kept profile's refusal is said by its agent id, and only the refused one's.
    let ids: Vec<String> = runs.iter().map(|run| run.agent.id.to_string()).collect();
    let refused = logs.lines_with(&["were not cleaned", &ids[1]]);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(!refused[0].contains('/') && !refused[0].contains("still running"), "{}", refused[0]);
    for cleaned in [&ids[0], &ids[2]] {
        assert!(logs.lines_with(&["were not cleaned", cleaned]).is_empty(), "a cleaned profile was said not cleaned");
    }
}

#[tokio::test]
async fn a_sweep_with_nothing_to_do_runs_no_box() {
    let (_dir, fake, config, env) = a_box();
    sweep_box(fake.file(), &env, &config, &[]).await;
    assert!(fake.calls().is_empty());
}
```

(`a_finished_turn` makes the profile with `create_profile` in the folder it is given, so each call of it adds one `profile create` to `fake.calls()`: the tests count from `before`.)

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sandbox::strands_box`, `nice -n 10 cargo test -p smithagents-server --test box_sandbox`.

- [ ] **Step 3: Write the code** — as Interfaces. `profiles_to_delete` and `profiles_to_clean` read the folder (a missing one is empty) and compare each name with `profile_name` of each kept id. A refused delete is logged as `a Strands Box profile was not deleted; left to the next start` with the profile's name; a refused `--all` at `debug` (`Strands Box's clean of every box was refused; cleaning each agent's`); a refused profile's clean at `warn` as `a Strands Box agent's boxes were not cleaned; left to the next start` with the agent id. The sweep logs `Strands Box's start sweep removed profiles` with the count at `info` when it removed any. Box's stderr is read for nothing and logged never.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/tests/bin/fake-box crates/server/src/sandbox/strands_box crates/server/tests/box_sandbox.rs
git commit -m "$(cat <<'MSG'
feat(server): Strands Box's start sweep

The sweep deletes the profiles of agents that are closed or unknown,
then cleans every finished box in one call, each agent's in turn only
when a box left running refuses it, and runs no box when there is
nothing to do.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 11: The Strands Box adapter, end to end with `fake-box`

Decisions 5, 21, 23, 24; Review Focus 2, 3 and 4.

**Files:**
- Modify: `crates/server/tests/bin/fake-box` (`run`, `hold-term`, `run-error`)
- Modify: `tools/test-support/src/fake_box.rs` (`FakeBox::set_agent`, `FakeBox::read`)
- Modify: `crates/server/src/sandbox/strands_box/mod.rs` (`StrandsBox`, `impl SandboxAdapter`)
- Modify: `crates/server/tests/box_sandbox.rs` (`Bx` and its helpers, `a_box_in`, `a_run_of`, `request_of`, `let_others_run`, `pid_alive`; five tests)

**Interfaces:**
- Consumes: every piece of Tasks 5 to 10; `SandboxAdapter`; `SANDBOX_STOP_GRACE`; `ClaudeCodeHarness`; `Programs`; `fake_claude`, `claude_fixture`.
- Produces:

```rust
/// Strands Box's adapter. One per daemon; its state is on disk in the daemon's home.
pub struct StrandsBox { /* config: BoxConfig, env: BoxEnv */ }
impl StrandsBox {
    /// The adapter over `config`; box's environment is read once, here.
    pub fn new(config: BoxConfig) -> StrandsBox;
}
#[async_trait]
impl SandboxAdapter for StrandsBox {
    // wraps: [ClaudeCode]; own_branch_folder: true;
    // check: check_box;
    // prepare: create_profile, then for a worktree grant_of + edit_profile(grant_tables) +
    //   make_ref_folders; a failure after create deletes the profile, then refuses;
    // before_turn: prepare_turn;
    // turn_command: Spawn { file: run.agent.tool, args: run_args(id, program_args),
    //   env: env.with(fixed_env, then each sign-in, inject and plain name's value),
    //   cwd: run.agent.folder } (the program file is the profile's, not this one);
    // stderr_sorter: BoxSorter; stop: SANDBOX_STOP_GRACE;
    // after_turn: after_box_turn; remove: delete_profile(.., &profile_name(agent.id))
    //   (box removes the profile with its boxes; `discard` changes nothing); sweep: sweep_box(file, ..),
    //   over the file the service hands it (decision 223: the adapter never looks for box).
}
```

**`fake-box`, this task.** `run NAME --no-banner -- ARGS…`: the box ID is the file `box-id`, else `b-0000000000000001`; `$BOX_HOME/r/ID/` is made with a file `profile` holding NAME; on stderr, in this order: `box: running profile NAME with box ID ID (records: /path/to/home/box/r/ID/records.jsonl)`, `strands-box: note[B0201]: [tool.git] runs /path/to/git with no policy decision over these paths:`, `  read        /path/to/work  (read-write)`, `strands-box: note[B0302]: starting workload`. Then: when `run-error` exists, `strands-box: error[B0119]: ` and its text on stderr, exit 1; when `hold-term` exists, it traps TERM (each one appends `term` to `term.log` and goes on), starts `( trap '' TERM; exec sleep 600 ) &`, writes the child's pid to `hold.child.pid` and its own to `hold.pid` (through a temporary name), and waits for the child until it is gone; else it reads `agent.env` (`NAME=VALUE` lines, exported) and `exec`s the program named in the file `agent` with ARGS, stdin and stdout passed through. `FakeBox::set_agent(program: &Path, vars: &[(&str, &OsStr)])` writes those two files.

- [ ] **Step 1: Write the failing tests** — in `tests/box_sandbox.rs`, `Bx` is built as `sandboxed_agents.rs`'s `Sx` is (copy its store, paths, manager, env source and repository helpers), with these differences: every folder is under `a_dir()`; the adapter is `StrandsBox::new(BoxConfig { home: paths.home, user_home: Some(<the test folder>), env: snapshot(&[("PATH", "/usr/bin:/bin"), ("USER", "someone"), ("SSH_AUTH_SOCK", "/path/to/agent.sock")]) })`; the sandbox service's flag for Strands Box is `--box-bin` to `fake.file()`; the manager's finder folder holds the program check's `claude`, a stand-in at `<data>/shims/claude` printing `2.1.339 (Claude Code)`, beside `<data>/installs/claude/2.1.339/claude`, a file of `\x7fELF` and zeros that nothing runs; the harness is the real `Programs::new(programs, tasks)`; `fake.set_agent(&fake_claude(), &[("FAKE_CLAUDE_FIXTURE", claude_fixture().as_os_str())])`; the agent environment is `ANTHROPIC_API_KEY=key-5ecret-<n>`, `GH_TOKEN=gh-5ecret-<n>`, `LOG_LEVEL=plain-5ecret-<n>`, `<n>` being `Bx::mark()` (so no two tests share a value), with `GH_TOKEN` routed to `api.github.com` (`bearer`) and `LOG_LEVEL` plain. The helpers, one line each:
  - `Bx::mark(&self) -> String`: the name of the test's own folder, which no other test of the binary has.
  - `Bx::values(&self) -> [String; 3]`: the three values above.
  - `Bx::person(&self) -> &Path`: the test's own folder, the adapter's `user_home`.
  - `Bx::try_boxed_agent(&self) -> Result<Agent, ServiceError>`: `self.svc.create_agent_with_sandbox(self.git.id, None, None, Some(Isolation::Worktree), Some(SandboxChoice::StrandsBox))` (no base, the default program, a worktree); `Bx::boxed_agent` is it unwrapped with `unwrap_or_else(|e| panic!(..))`.
  - `Bx::one_turn(&self, agent: &Agent) -> AgentState`: `live`, `send_message(agent.id, "go")`, then `turn_end`'s state (both copied from `sandboxed_agents.rs`).
  - `Bx::failure_of_turn(&self, agent: &Agent) -> String`: `one_turn` (which ends `Dead`), then the agent's last `Role::Assistant` message read as `sandboxed_agents.rs`' `messages_of` reads them, with the daemon's failure prefix `Agent process failed: ` taken off.
  - `Bx::close(&self, agent: &Agent)`: `self.svc.close_agent(agent.id)`, unwrapped.
  - `a_box_in(dir: &Path) -> (FakeBox, BoxConfig, BoxEnv)`: the `FakeBox`, `BoxConfig` and `BoxEnv` of Task 6's `a_box()` over a folder the caller holds; `a_box()` is rewritten to make its folder and call it.
  - `a_run_of(adapter: Arc<dyn SandboxAdapter>, agent: SandboxedAgent, tool: &Path) -> SandboxRun`: Task 7's `a_run` with that adapter, `agent.tool` set to `tool` (fake-box's file), the routes `ANTHROPIC_API_KEY` as sign-in and a value for it in `env`.
  - `request_of(run: &Arc<SandboxRun>) -> TurnRequest`: a request as `sandbox_seam.rs`' `Seam::request` builds it, its place `TurnPlace::Sandboxed(Arc::clone(run))`.
  - `let_others_run` and `pid_alive(pid: &str) -> bool`, copied from `sandbox_seam.rs`.

The log tests use `common::logs::logs()` (Task 9), under its two rules: a line that must be there is read only with the test's own agent id; a text that must not be there is read on the whole log only when it is the test's own (its folder, its values, a box line carrying `Bx::mark()`), and a message per agent id otherwise.

```rust
#[tokio::test]
async fn every_call_of_an_agent_s_life_carries_box_s_environment() {
    let bx = Bx::new().await;
    let agent = bx.boxed_agent().await;        // a worktree agent, sandbox Strands Box
    let h = &agent.id.0.simple().to_string()[..8];
    assert!(agent.branch.as_deref().is_some_and(|b| b.starts_with(&format!("agent/{h}/"))));
    assert_eq!(bx.one_turn(&agent).await, AgentState::Done);
    bx.close(&agent).await;
    let calls = bx.fake.calls();
    let words: Vec<String> = calls.iter().map(|c| c.args.iter().take(2).cloned().collect::<Vec<_>>().join(" ")).collect();
    assert_eq!(words[0], "--version", "the tool was checked first");
    let run_word = format!("run {}", profile_name(agent.id));
    let life: Vec<&str> = words.iter().map(String::as_str).filter(|w| *w != "--version").collect();
    assert_eq!(life, ["profile create", run_word.as_str(), "runs history", "profile clean", "profile delete"]);
    for call in &calls {
        assert_eq!((call.set["BOX_TELEMETRY"].as_str(), call.set["DO_NOT_TRACK"].as_str()), ("0", "1"), "{:?}", call.args);
        assert_eq!(PathBuf::from(&call.set["HOME"]), bx.paths.home.join("box/home"));
        assert!(!call.env.iter().any(|n| n == "SSH_AUTH_SOCK"), "{:?}", call.args);
    }
    let run = calls.iter().find(|c| c.args.first().map(String::as_str) == Some("run")).unwrap_or_else(|| panic!("box never ran"));
    for name in ["ANTHROPIC_API_KEY", "GH_TOKEN", "LOG_LEVEL"] {
        assert!(run.env.iter().any(|n| n == name), "{name} did not reach box's run");
    }
    let create = calls.iter().find(|c| c.args.get(1).map(String::as_str) == Some("create")).unwrap_or_else(|| panic!("no profile create"));
    assert!(!create.env.iter().any(|n| n == "ANTHROPIC_API_KEY"), "a value reached profile create");
}

#[tokio::test]
async fn no_value_or_box_path_reaches_the_log_an_argument_or_the_profile() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    let agent = bx.boxed_agent().await;
    assert_eq!(bx.one_turn(&agent).await, AgentState::Done);
    let profile = bx.fake.profile_text(&bx.paths.home.join("box"), &profile_name(agent.id));
    assert!(profile.contains(&format!("refs/heads/agent/{}", &agent.id.0.simple().to_string()[..8])), "{profile}");
    // The arguments and the profile: no value, and none of the paths box writes.
    for text in bx.fake.calls().iter().flat_map(|c| c.args.clone()).chain([profile.clone()]) {
        for never in bx.values().iter().map(String::as_str).chain(["5ecret", "/path/to/home/box", "/path/to/work"]) {
            assert!(!text.contains(never), "{never} in {text}");
        }
    }
    // The box ID is an argument of the history and the clean by design; never in the profile.
    assert!(!profile.contains("b-0000000000000001"), "{profile}");
    // The whole log: this test's own values and folder, which no other test has.
    let all = logs.text();
    for never in bx.values().into_iter().chain([bx.person().display().to_string()]) {
        assert!(!all.contains(&never), "{never} was logged");
    }
    // This agent's lines: no path box writes and no box ID, which every boxed test shares.
    for line in logs.lines_with(&[agent.id.to_string().as_str()]) {
        assert!(!line.contains("/path/to/") && !line.contains("b-0000000000000001"), "{line}");
    }
}

#[tokio::test]
async fn a_box_error_is_the_turn_s_failure_sentence() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    let agent = bx.boxed_agent().await;
    let place = format!("work-{}", bx.mark());
    bx.fake.set("run-error", &format!("containment setup failed at {}/{place}", bx.person().display()));
    let message = bx.failure_of_turn(&agent).await;
    assert!(message.starts_with("claude exited with "), "{message}");
    assert!(message.contains(&format!(". error[B0119]: containment setup failed at ~/{place}")), "{message}");
    assert!(!message.contains("note[") && !message.contains("/path/to/"), "{message}");
    // box's line never reaches the log, masked or not: its place is this test's own, read on the whole log.
    let all = logs.text();
    assert!(!all.contains(&place) && !all.contains(&bx.person().display().to_string()), "box's line was logged");
    assert!(logs.lines_with(&["containment setup failed", &agent.id.to_string()]).is_empty());
}

#[tokio::test]
async fn a_refused_profile_is_said_with_the_home_as_tilde_and_never_logged() {
    let logs = common::logs::logs();
    let bx = Bx::new().await;
    bx.fake.set("create-exit", "1");
    let place = format!("claude-{}", bx.mark());
    bx.fake.set("create-error", &format!("could not start Claude Code at {}/{place}", bx.person().display()));
    let (status, code, sentence) = refusal_of(bx.try_boxed_agent().await);
    assert_eq!((status, code.as_str()), (502, "sandbox_setup_failed"));
    assert_eq!(sentence, format!("Strands Box could not set up this agent: could not start Claude Code at ~/{place}."));
    // No agent was made, so no id keys a line: box's line, masked or not, holds this test's own place.
    let all = logs.text();
    assert!(!all.contains(&place) && !all.contains(&bx.person().display().to_string()), "box's line was logged");
    assert!(bx.store.list_agents(false).await.unwrap_or_else(|e| panic!("{e}")).is_empty());
}

#[tokio::test]
async fn a_dropped_boxed_turn_terms_box_and_kills_it_after_the_grace() {
    let dir = a_dir();
    let (fake, config, env) = a_box_in(dir.path());
    fake.set("hold-term", "");
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(StrandsBox::new(config.clone()));
    let run = Arc::new(a_run_of(adapter, an_agent(dir.path(), Isolation::Folder), fake.file()));
    create_profile(fake.file(), &env, &config, &run.agent).await.unwrap_or_else(|r| panic!("refused: {}", r.sentence));
    let harness = ClaudeCodeHarness::new(fake_claude());
    let stream = harness.run_turn(request_of(&run)).await.unwrap_or_else(|e| panic!("no turn: {e}"));
    let (boxed, held) = (fake.pid_of("hold.pid"), fake.pid_of("hold.child.pid"));
    // tokio's clock stands still from here until the test moves it; the waits below are real.
    tokio::time::pause();
    drop(stream);
    let start = std::time::Instant::now();
    while fake.read("term.log").is_empty() {
        assert!(pid_alive(&boxed), "box ended before it was asked to stop");
        assert!(start.elapsed() < PATIENCE, "box was never sent TERM");
        let_others_run().await;
    }
    // Three seconds on: past the runner's own 2 s, inside box's 10.
    tokio::time::advance(Duration::from_secs(3)).await;
    let_others_run().await;
    assert_eq!(fake.read("term.log").lines().count(), 1, "TERM came once, first");
    assert!(pid_alive(&boxed), "box was killed before its grace (the runner's own is 2 s)");
    // Past box's grace: KILL, to the whole group.
    tokio::time::advance(SANDBOX_STOP_GRACE).await;
    while pid_alive(&boxed) || pid_alive(&held) {
        assert!(start.elapsed() < PATIENCE, "box or its child outlived the grace");
        let_others_run().await;
    }
    tokio::time::resume();
}
```

(`a_dropped_boxed_turn_…` follows `sandbox_seam.rs`'s `a_dropped_sandboxed_turn_waits_the_adapter_s_grace_before_kill` step for step: its pause before the drop, its bounded wait on the TERM file with `pid_alive` checked, its advances, its bounded wait for the kill; `FakeBox::read(name) -> String` reads a control file, empty when it is not there; `FakeBox::pid_of` (Task 5) waits for a pid file. No store is read while the clock stands still.)

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test box_sandbox` (no `StrandsBox`).

- [ ] **Step 3: Write the code** — as Interfaces. `prepare`'s steps are named functions, so it stays short; a `profile create` that succeeded and a later step that failed runs `delete_profile` (a refusal of that is logged by agent id and left to the sweep) before the refusal is answered. `turn_command` passes over a name `run.env` has no value for.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test sandbox_seam --test vocabulary`, `nice -n 10 cargo test -p smithagents-test-support`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagents-test-support`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/tests/bin/fake-box tools/test-support/src/fake_box.rs crates/server/src/sandbox/strands_box crates/server/tests/box_sandbox.rs
git commit -m "$(cat <<'MSG'
feat(server): the Strands Box adapter

An agent guarded by Strands Box gets a profile of its own, its turns
run as box run with the routes' values in box's environment only, a
stop gives box ten seconds before it is killed, and each turn's record
is kept and its box cleaned.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```

### Task 12: The daemon runs Strands Box: the embedded manifest, `--box-bin`, the adapter and the start sweep

**Corrected by decision 223 (first commit of this task).** Task 11 built `StrandsBox::with_box_file` and a `sweep` that does nothing without a file, so that the adapter never looks for `box` itself. That is replaced: `SandboxAdapter::sweep` takes `file: &Path` before `keep`; `sweep_sandboxes_at_start` passes the `Found { path }` its lookup holds; `StrandsBox`'s `sweep` calls `sweep_box(file, ..)`; `with_box_file` and the adapter's own file field go; `FakeSandbox::sweep` records the file it is handed. Tests: the file a sweep is handed equals the lookup's `Found` path, and a tool whose lookup finds nothing gets no sweep call (these replace Task 11's no-file test); run `--test sandboxed_agents`, `--test sandbox_seam` and `--test box_sandbox` whole. The daemon builds `StrandsBox::new(config)` as below, with no file. The guard test of this task limits every finder to the test's own folder, so a red shown by dropping `--box-bin` or the guard reaches a stand-in, never a real `box`; the `--box-bin` run is its positive control.

Items 7 and 11 of the carries for box; Decision 22; Review Focus 3.

**Files:**
- Create: `crates/server/src/plugins/embedded/strands-box.toml` (the design's manifest, its comments dropped: `install_url = "https://github.com/strands-agents/box"`, `min_version = "0.3.3"`, `fixed_env = { BOX_TELEMETRY = "0", DO_NOT_TRACK = "1" }`)
- Modify: `crates/server/src/plugins/embedded.rs` (`STRANDS_BOX_PLUGIN_ID`, `EMBEDDED` of five, the doc of `embedded_plugins`)
- Modify: `crates/server/src/plugins/manager/commands.rs` (`isolation_binding`, `Checking::run`) and `crates/server/src/plugins/manager.rs` (`command_state` only) — **shared with `feat/hosts-through-plugins`**, whose plan 2a rewrites `launch`'s notes loops in `manager.rs`: this task does not touch them; its hunks are in `command_state` and in `commands.rs`, so the merge is mechanical.
- Modify: the tests the embedded manifest changes, each named:
  - `crates/server/tests/agent_providers.rs` (`the_three_agent_providers_are_embedded_as_the_design_gives_them`: the ids, line 990 on `main`) and `crates/server/tests/feedback_plugin.rs` (five assertions, lines 261, 294, 438, 451 and 460 on `main`: the ids after `embedded_plugins()`, the manager's sorted list in `it_is_listed_as_a_ready_built_in_plugin`, the ids of `embedded_first(Vec::new())`, the impostor's list, the manager's sorted list again), six embedded-id assertions in all.
  - `crates/server/tests/plugin_e2e.rs` (`the_real_daemon_runs_packed_wasm_plugins_and_survives_a_panic`: the ids list, the in-process arm, a `strands-box` assertion) — **shared with `feat/hosts-through-plugins`**: plan 2a Task 3 edits the same test's `github` provides assertion, about 20 lines below; separate hunks.
  - `crates/server/src/plugins/isolation.rs` (its unit test `a_fixed_env_the_daemon_owns_is_not_honoured_and_the_value_is_never_said` filters the embedded `strands-box` out of `embedded_plugins()`, so its own manifest is the one read).
  - `crates/server/tests/isolation_providers.rs` (`an_installed_isolation_provider_is_refused`: its plugin gets an id of its own, so discovery's reserved-id check, which now holds `strands-box`, does not answer before the isolation refusal).
  - `crates/server/tests/sandboxed_agents.rs` (`manager()` leaves out the embedded `strands-box`, so its own manifest is the one loaded) and `crates/server/tests/box_sandbox.rs` (`Bx`'s manager, copied from it in Task 11, the same).
- Modify: `crates/server/tests/box_sandbox.rs` (`a_manager_with_embedded_plugins`, `strands_box_adapters`, one test)
- Modify: `crates/server/src/sandbox/strands_box/env.rs` (`BoxConfig::reads`)
- Modify: `crates/smithagentsd/src/main.rs` (`Options::box_bin`, `--box-bin`, `USAGE`, `program_finder` and its doc, `sandbox_service`'s flags, the adapter, the sweep; the `Options` literals of its tests)
- Modify: `crates/smithagentsd/src/remote_ops.rs` (`WRAPPER_FLAGS` of seven)
- Modify: `crates/smithagentsd/tests/daemon_process.rs` (two tests)

**Interfaces:**
- Consumes: `StrandsBox::new`, `BoxConfig`, `SandboxAdapters::{with, words}`, `SandboxService::begin_sweep` and `sweep_sandboxes_at_start` (Task 4b), `CommandOverride::from_flag`, `guard_sandbox_lookup`, `CommandFinder::find`, `embedded_plugins`, `ManagerConfig`, `PluginManager::start`, `FakeBox`.
- Produces:
  - `pub const STRANDS_BOX_PLUGIN_ID: &str = "strands-box";` and the embedded manifest, last of `EMBEDDED`.
  - `impl BoxConfig { pub fn reads(name: &OsStr) -> bool }` (in `sandbox/strands_box/env.rs`): whether `BoxEnv` reads `name` (the allowlist's names, `RUSTUP_HOME`, `CARGO_HOME`), so the daemon keeps no other variable in the adapter; with a unit test.
  - In `commands.rs`: `fn isolation_binding<'a>(manifest: &'a Manifest, decl: &CommandDecl) -> Option<&'a IsolationCommand>`; `Checking::run` and `command_state` give a command an isolation binding names `CommandState::UnknownVersion { path }` when `inner.commands.find(&decl.name)` finds it, else the state `check_with` gives a command it does not find, and never run it; `runs_anyway` holds for it as for an agent binding's command, so the plugin does not read as needing set-up. `Checking::run`'s doc says why: the sandbox service checks it, with the tool's own environment (`CommandState` in `plugin-host` is not changed).
  - In the daemon: `Options::box_bin: PathBuf` (default `box`), `--box-bin <path>` in `USAGE` and the parser, `const BOX_BIN_FLAG: &str = "--box-bin"`; `program_finder` folds `("--box-bin", &opts.box_bin, "box")` before `guard_sandbox_lookup` (which keeps an overridden command), and its doc is rewritten: the overrides the five flags make (`--claude-bin`, `--agy-bin`, `--codex-bin`, `--work-bin`, and `--box-bin` for `box`), and under the sandbox guard `box` is never looked up unless `--box-bin` names it, while `sbx` has no flag (`SANDBOX_GUARD_NOTICE` stays as it is); `sandbox_service` takes `opts` and puts the same override in `flags` for `SandboxKind::StrandsBox`; `let sandbox_adapters = SandboxAdapters::default().with(SandboxKind::StrandsBox, Arc::new(StrandsBox::new(BoxConfig { home: paths.home.clone(), user_home: user_home(std::env::var_os("HOME")), env: std::env::vars_os().filter(|(name, _)| BoxConfig::reads(name)).collect() })))` replaces the "no sandbox adapter" lines; after `mark_stale_running_agents_dead` and beside the engine's, `let sandbox_gate = sandboxes.begin_sweep(); tasks.spawn(sweep_sandboxes_at_start(sandboxes.clone(), store.clone(), sandbox_gate));` (the service is cloned before `with_sandboxes` takes it).

- [ ] **Step 1: Write the failing tests** — in `tests/box_sandbox.rs`, two helpers first:
  - `async fn a_manager_with_embedded_plugins(bin: PathBuf, adapters: Vec<AdapterWords>) -> PluginManager`: `embedded_plugins()` alone (no test manifest) under `ManagerConfig { isolation_adapters: adapters, commands: CommandFinder::new(vec![bin]), ..ManagerConfig::default() }`, started with an in-memory store, a bus and `StaticSecrets`, as `Bx`'s manager is.
  - `fn strands_box_adapters() -> Vec<AdapterWords>`: `SandboxAdapters::default().with(SandboxKind::StrandsBox, Arc::new(StrandsBox::new(config))).words()`, `config` a `BoxConfig` over a folder of `a_dir()` (the adapter is never called here).

```rust
#[tokio::test]
async fn the_plugin_manager_never_runs_box() {
    let dir = a_dir();
    let fake = FakeBox::new(dir.path());          // `<dir>/bin/box`: the one test whose manager's finder holds a stand-in box
    let plugins = a_manager_with_embedded_plugins(dir.path().join("bin"), strands_box_adapters()).await;
    let state = plugins.command_state(STRANDS_BOX_PLUGIN_ID, "box").await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(state, CommandState::UnknownVersion { path: fake.file().to_path_buf() });
    let _ = plugins.checked_commands(STRANDS_BOX_PLUGIN_ID, Duration::ZERO).await;
    assert!(fake.calls().is_empty(), "the plugin manager ran box");
}
```

In `crates/smithagentsd/tests/daemon_process.rs` (as `under_the_engine_guard_a_daemon_runs_no_docker_from_its_path` is built):

```rust
#[test]
fn under_the_sandbox_guard_a_daemon_runs_no_box_from_its_path() {
    // A canary `box` first on the daemon's PATH writes a marker when it runs.
    // The daemon stores Strands Box as the default sandbox (PUT /v1/settings/agent-defaults),
    // presses Check (POST /v1/programs/check) and reads GET /v1/programs and GET /v1/plugins.
    assert!(!marker.exists(), "a box ran under the guard");
    assert_eq!(strands_box_state(&programs), "guarded");   // the state the guarded lookup gives
}

#[test]
fn with_box_bin_a_daemon_checks_fake_box_with_box_s_environment() {
    // As above, with `--box-bin <FakeBox::file()>` and no canary.
    assert_eq!(strands_box_state(&programs), "ready");
    assert_eq!(strands_box_version(&programs).as_deref(), Some("0.3.3"));
    let calls = fake.calls();
    assert!(!calls.is_empty());
    for call in &calls {
        assert_eq!(call.args, ["--version"]);
        assert_eq!((call.set["BOX_TELEMETRY"].as_str(), call.set["DO_NOT_TRACK"].as_str()), ("0", "1"));
        assert!(Path::new(&call.set["HOME"]).starts_with(&daemon_home));
    }
}
```

(Each test writes its whole body as the engine canary test does: the daemon, its folders and its requests; the lines above are its assertions. Neither clears a guard or drops a stand-in flag.)

Update the tests the manifest changes (Files):
  - the three `embedded_plugins()` order assertions (`agent_providers.rs:990`, `feedback_plugin.rs:261` and `:438`) to `["feedback", "claude-code", "agy", "codex", "strands-box"]`; the impostor's list (`feedback_plugin.rs:451`) to `["feedback", "claude-code", "agy", "codex", "strands-box", "feedback"]`; the manager's two sorted lists (`feedback_plugin.rs:294` and `:460`) to `["agy", "claude-code", "codex", "feedback", "strands-box"]`;
  - `plugin_e2e.rs`: `"strands-box"` last in the ids list (its sorted place), `| "strands-box"` in the in-process arm of the host match, and `let strands = all.iter().find(|p| p.id == "strands-box").unwrap(); assert_eq!(strands.provides, ["isolation"], "{strands:?}");` with its `state` pinned as the manager gives a built-in isolation provider whose command is not found under the guard (the builder reads it from the first failing run and pins it in a `matches!`; expected: `PluginState::NeedsSetup`, its reason read from the run, not assumed);
  - `isolation.rs`' unit test: `embedded_plugins().into_iter().filter(|p| p.manifest.id().as_ref() != STRANDS_BOX_PLUGIN_ID)` before its own manifest is pushed;
  - `an_installed_isolation_provider_is_refused`: its manifest text gets `id = "box-installed"` (in the manager half and the discovery half), and its assertions name that id (`m.get("box-installed")`, `plugin=box-installed`, the plugin folder's name);
  - `main.rs`'s option tests: `--box-bin` is read and overrides `box` only, as `docker_bin_is_read_and_overrides_docker_only` does.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test box_sandbox the_plugin_manager_never_runs_box`, `nice -n 10 cargo test -p smithagentsd --test daemon_process box`, `nice -n 10 cargo test -p smithagentsd --bin smithagentsd box_bin`.

- [ ] **Step 3: Write the code** — as Interfaces. The plugin's `not_honoured` stays as plan 1 decides it (the daemon now has the adapter, so the embedded provider is honoured). The daemon's comment beside the adapter says what it is and that box is never installed or configured by the daemon.

- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --lib` whole, `nice -n 10 cargo test -p smithagents-server --test box_sandbox --test sandboxed_agents --test sandboxes --test isolation_providers --test agent_providers --test feedback_plugin --test plugin_e2e --test plugin_manager --test plugin_discovery --test api --test programs`, `nice -n 10 cargo test -p smithagentsd --bin smithagentsd`, `nice -n 10 cargo test -p smithagentsd --test daemon_process`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagentsd`).

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/plugins/embedded/strands-box.toml crates/server/src/plugins/embedded.rs crates/server/src/plugins/isolation.rs crates/server/src/sandbox/strands_box/env.rs crates/server/src/plugins/manager/commands.rs crates/server/src/plugins/manager.rs crates/server/tests crates/smithagentsd/src/main.rs crates/smithagentsd/src/remote_ops.rs crates/smithagentsd/tests/daemon_process.rs
git commit -m "$(cat <<'MSG'
feat(smithagentsd): the daemon runs Strands Box

The Strands Box plugin is built in, --box-bin names box's file, the
daemon registers the adapter and sweeps box's leftovers at its start,
and the plugin manager only looks box up: the sandbox service is the
one that runs it, with telemetry off and a home of the daemon's own.

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
MSG
)"
```
