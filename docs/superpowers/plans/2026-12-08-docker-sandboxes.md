# Docker Sandboxes (Sandboxes Plan 3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-08.** A draft with the coordinator's rulings applied: `.superpowers/roadmap/sbxp3-rulings-0.md` (decision 229) the pre-flight's, `.superpowers/roadmap/sbxp3-rulings-1.md` (decision 231, on `drafts/sbxp3-preflight.md`), the planner's open points', `.superpowers/roadmap/sbxp3-rulings-2.md` (decision 234), and the second pre-flight's, `.superpowers/roadmap/sbxp3-rulings-3.md` (decision 237, on `drafts/sbxp3-preflight2.md`). Tasks 7 to 10 wait for the coordinator's batch of runs (Decision 22), which now also runs the fetch with sbx's stored words and the guards' canaries (Decision 23). Written against `main` at `6eaa656c` (`PROTOCOL` 15; state migrations up to `0019`; sandboxes plans 1 and 2 merged; small fix 70 merged, decision 239; re-synced to it on 2026-12-09). It changes no wire type and adds no migration. **Built and merged into `main` on 2026-12-09, alone:** all twelve tasks; the whole-plan review and its fix rounds approved; the branch took `main` with hosts through plugins and the vocabulary in the app at `12b3d868`, so it sits on `main`'s `PROTOCOL` 17 with none raised here. What follows is the record of how it was built. Where plan 2's text and the code on `main` differ, the code holds (plan 2's status line: the sweep is handed the tool's file; a refused or timed-out clean is retried once by the service; a failed `profile create` deletes only what it made). **How it was built:** Tasks 1 to 6 built and approved first; `main` `31774e9b` (B4 plan 3) taken in at `118a5ee9`, still `PROTOCOL` 16 there and none raised here. The coordinator's batch ran on 2026-12-09 ("The batch's answers", after Decision 22): shapes 2 to 4 shown, shape 1 not, so Tasks 7 and 8 are built; the third batch ran on 2026-12-09 and Tasks 9 and 10 go; the fourth batch ran on 2026-12-09 (a removed key's `secrets` entry; "The fourth batch's answers", after the third's) and was ruled by decision 253, and Task 12 is built.
>
> - **Branch and merge (decisions 234 and 239).** Built on its own branch, `feat/docker-sandboxes`, cut from `main` at `6eaa656c`, where small fix 70 (`fix/sandboxed-folder-over-git-folder`, the double registration's checks, Decision 23's guard 5) is merged, and merged into `main` alone. What this plan says of fix 70 (its functions, sentences, constants and test helpers) is as `main` has them at `6eaa656c`.

**Goal:** A folder or worktree agent can be guarded by Docker Sandboxes: the daemon finds and checks `sbx`, makes one sandbox per agent (a clone of the repository for a worktree agent, the folder itself for a folder agent), starts it for each turn and runs Claude Code inside with its key held by sbx, brings the agent's branch back to this computer after every turn, keeps the turn's network record, stops the sandbox again, asks before a close that would lose work, removes the sandbox at close, and sweeps what a crash or a stop left.

**Architecture:** Five changes to what every tool shares come first, built against the test adapter (`FakeSandbox`): a lock per repository keyed by its own git folder, which B4's worktree creation and take-back take before the creation lock (Task 1); a sandbox that brings its own program, checked by its binding only, Docker's routes and its idea brief (Task 2); a worktree agent whose working copy is the tool's own (`worktree_work = "own_copy"`): its branch made here at the base commit, no host worktree (Task 3); the seam's turn end, a sentence for the conversation, a question before close and an exit sentence (Task 4). Then the adapter is built in `sandbox::docker_sandboxes` as public pieces, each tested against `fake-sbx`, a guarded stand-in script with a control folder (Tasks 5 to 10), assembled into `impl SandboxAdapter for DockerSandboxes` (Task 11) and given to the daemon with its embedded manifest and `--sbx-bin` (Task 12). The adapter keeps one small private file per agent in the daemon's home (the sandbox's name, the repository, the branch, where the daemon last left the branch, the last record's totals, the placeholders a turn set), so no column and no wire type changes.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, serde_json, `semver`, `sha2` (already a dependency of `smithagents-server`). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md` (all of it; "Docker Sandboxes" and "Suggested split into plans", item 3, above all), with decisions 142, 146, 193, 205, 207, 213, 217, 223, 224, 226 and 227 in `.superpowers/roadmap/decisions.md`; the carries in `.superpowers/roadmap/sandboxes-later-plans.md` (items 7 and 10, "A route the tool cannot place"); the runs in `.superpowers/roadmap/recordings/sbx/FINDINGS.md` (2026-12-05) and `.superpowers/roadmap/recordings/sbx/R-S-FINDINGS-2026-12-08.md`, which hold where they differ from the design ("Where the design is wrong", below); `.superpowers/roadmap/sbxp2-final-rulings.md` (option (a), left to this plan). Plans 1 and 2 (`docs/superpowers/plans/2026-12-07-isolation-providers-and-the-record.md`, `docs/superpowers/plans/2026-12-08-box-sandbox.md`) built the seam and the adapter-agnostic carries; this plan adds only what is Docker Sandboxes' own and the seam pieces it needs.

## Global Constraints

**Carried from the brief, word for word**

- The daemon's log never holds a token, a path, a secret's value or placeholder, a variable's value, what a person typed, a sandbox's name with a path, or a turn record's text; sbx's stderr names host paths and accounts, so it is masked before it is kept and never logged; `secret rm`'s stdout (it shows part of the value) is never kept.
- A sandbox is never a runtime, and an agent in a sandbox is never a runtime; a Workspace (never "Space") groups runtimes and never runs on a machine. Guides and comments name no decision, plan, task, branch, R-number or fix-list item.
- SmithAgents never installs, updates or configures `sbx`, and never changes its global settings.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Builders never load the machine on purpose (no `yes`, CPU burners, parallel loops, stress runs).
- **No tool is run.** `fake-sbx` (a stand-in script, as `fake-box` is) stands in for `sbx`, following the shapes the findings quote (stdout and stderr lines, exit codes, the remote added at start and removed at stop, the refs kept). No test runs a real `sbx`, `box`, `docker`, `ssh`, `gh`, `mise`, `claude`, `agy`, `codex`, `cargo`, `npm` or `node`, not even `--version`; `SMITHAGENTS_NO_SANDBOX_LOOKUP` stays set for every test; a test never clears a guard or removes a stand-in flag. Every `sbx` call the daemon makes carries `--no-input`, is made with no `SSH_AUTH_SOCK` (sbx forwards the client's agent at creation), and never changes sbx's global settings, global secrets or global policy; the daemon never runs `sbx secret ls`, `login`, `logout`, `reset` or `prune`.

**Carried from `rules.md`, plan-common and plans 1 and 2**

- Never push, merge, run `gh`, or install anything (no `brew`, no global `rustup update`); never stop a process the builder did not start.
- A stand-in is a guarded `#!` script with its guard line (holding `STAND_IN_WARM_UP` and `exit`) in its first five lines, copied from the tree by `smithagents_test_support::FakeSbx` (as `FakeBox` copies `fake-box`) and warmed only through `smithagents_test_support::warm`. The tree's `fake-claude` is run as a program file the way the existing tests run it.
- `unsafe` stays forbidden. Real `git` is used in tests (local folders only, as the existing tests use it); `fake-sbx` runs real `git` on local folders too, never on a host.
- Words: `crates/server/tests/vocabulary.rs` fails on "Workspace" in any case anywhere in `crates/server/src` and `crates/core/src` (comments too). The daemon says "this runtime", "the daemon", "sandbox", "Docker Sandboxes", "sbx". The program is "SmithAgents" in sentences.
- Lints: the six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) on all new code, tests included; the branch never raises `main`'s count (judge against the count of the `main` the branch last took; 2936 is the last recorded figure). No `unwrap`/`expect` outside `#[test]` functions and `#[cfg(test)]` modules (a helper in a `tests/` file uses `unwrap_or_else(|e| panic!("…: {e}"))`); `# Errors` on every public function returning a `Result`; no function over about 100 lines.
- Every item lands in the task whose code or tests first use it: clippy denies `dead_code` on every target. The adapter's pieces (Tasks 5 to 10) are `pub` items of the `pub mod sandbox::docker_sandboxes` (a `pub` item of a library is never dead), each used by its own task's tests; a `pub(crate)` item, a test helper or a `FakeSbx` method is added only in the task that calls it.
- **Every test plugin manager's finder** is `CommandFinder::new(vec![<the test's own folder>])` or `..ManagerConfig::default()`, never `CommandFinder::default()`. A folder a manager's finder reads never holds a canary or a stand-in `sbx`, except Task 12's `the_plugin_manager_never_runs_sbx`, whose finder's folder holds `fake-sbx` as `sbx`, as `the_plugin_manager_never_runs_box`'s holds `fake-box`.
- No test sets a variable of its own process (`std::env::set_var`) or clears its own environment. **No new file holds `env_clear(`**: every sbx process is given its environment by `child_env::set_sandbox_env` (read only: `crates/server/src/child_env.rs` is not edited), and so is every git Docker Sandboxes' steps run in a person's repository (`git::HostGit` opened with sbx's environment; the fetch runs sbx's `uploadpack`): sbx's environment, git's own settings (`GIT_OWN_ENV`) and the guards' variables (Decision 23), and nothing else.
- **Every git call this plan makes in a person's repository** goes through `git::HostGit` (Task 1) and carries the guards of Decision 23; none calls a shared `git::` helper there. The calls are the table "Every git call in a person's repository"; a new one is added to it with its guards.
- **Folders in tests.** A test that makes a Docker Sandboxes agent puts its daemon home and its repositories under `tempfile::Builder::new().tempdir_in(env!("CARGO_TARGET_TMPDIR"))`. Paths in tests and fixtures are `/path/to/…`, never a real home; a recorded line used as a fixture has its paths replaced so.
- **No function that holds a `RepoGuard` calls one that takes it** (a tokio mutex is not re-entrant): a piece that runs sbx under the lock calls `call_sbx` with the call's args builder directly; the pieces that take the lock (`start_sandbox`, `bring_back`, `remove_sandbox`, `sweep`, `make_sandbox`) are called one after another, never inside each other's guard.
- A test that pauses tokio's clock resumes it before any store call; while paused it waits on a condition with `std::time::Instant` and `let_others_run`, never a tokio sleep.
- **Identities in tests** are invented: `Test User` / `test@example.invalid`, as `crates/server/src/git/tests.rs` writes them; the repository's own `user.name` and `user.email` are set by the test with `git config`, never read from the machine.

**Names, texts and limits (exact)**

- A sandbox is `sa-<h6>-<id12>`: `<h6>` the first 6 hex digits of the SHA-256 of the daemon's home path as bytes; `<id12>` the first 12 hex digits of the agent id (`id.0.simple()`, as Strands Box's profile name). `sandbox_name(home, id)`, Task 6.
- The daemon's own files: `<home>/sandboxes/` (`Paths::sandboxes_dir`, Task 3); a worktree agent's `worktree_path` is the empty `<home>/sandboxes/<agent id>/` (`Paths::sandbox_agent_dir`, Task 3), where the host's `sbx exec` runs; the adapter's file of an agent is `<home>/sandboxes/<agent id>.json` (`AgentFile`, Task 6), a private file (`paths::write_private_file` / `replace_private_file`).
- sbx's environment, on every call: `SBX_ENV_ALLOWLIST` = `PATH`, `HOME`, `USER`, `LOGNAME`, `TMPDIR`, `LANG`, and on Linux also `XDG_CONFIG_HOME`, `XDG_RUNTIME_DIR`, `DBUS_SESSION_BUS_ADDRESS` (from the daemon's environment at its start, each when set; `HOME` is the person's, where sbx keeps its own state), then `SBX_NO_TELEMETRY=1` (the binding's `fixed_env`), then, for a turn's `exec` only, the values of the turn's plain routes. Never `SSH_AUTH_SOCK`, never a `DOCKER_*` or `SBX_*` name of the daemon's.
- The calls, each built by one function with its list pinned by a test (`N` the sandbox's name; every call begins `--no-input`):
  - `create`: `--no-input create --name N --cpus C --memory Mm --skills=off --clone claude <repository>` (worktree) and `--no-input create --name N --cpus C --memory Mm --skills=off claude <folder>` (folder). `C` is the smaller of `SBX_MAX_CPUS` (4) and `std::thread::available_parallelism()`, 2 without a reading; `M` the smaller of `SBX_MAX_MEMORY_MIB` (8192) and half of `MachineProbe::memory()`'s `total_bytes`, in whole MiB, 4096 without a reading (Decision 5, Task 6).
  - `start`: `--no-input run -d --name N`. `stop`: `--no-input stop N`. `rm`: `--no-input rm --force N`.
  - `exec` at creation and close: `--no-input exec -w <repository> N -- git -c core.hooksPath=/dev/null -c core.fsmonitor=false <args>`, with `<args>` one of `config user.name <name>`, `config user.email <email>`, `switch -c <branch> <commit>`, `status --porcelain`, `rev-parse HEAD`.
  - the turn: `--no-input exec -i -w <work folder> -e ANTHROPIC_API_KEY=<SBX_KEY_STAND_IN> [-e NAME=<placeholder> …] [-e NAME …] N -- claude <the program's args>`.
  - the key: `--no-input secret set anthropic --sandbox N`, the value and a newline on stdin. A custom secret: `--no-input secret set-custom --sandbox N --host H [--host H …] --env NAME --placeholder sa-<id12>-{rand} --value-stdin`, the value on stdin with no newline.
  - their removal: `--no-input secret rm anthropic --sandbox N -f` and `--no-input secret rm --placeholder P --sandbox N -f`, stdout never read (`Stdio::null()`).
  - the record: `--no-input policy log N --json --limit 0`.
  - the check: `--no-input --version`, `--no-input diagnose --format json`, `--no-input policy ls` (stdout never read).
- `SBX_KEY_STAND_IN` = `sk-ant-api03-smithagents-stand-in` (shaped like a key, never a secret).
- The fetch, in the host repository, through `HostGit` with sbx's environment (the isolated git's arguments, the guards of Decision 23, no `SSH_AUTH_SOCK`; Task 9): first the address question `git ls-remote --upload-pack=<words> --get-url /sandbox/N`, which must answer `/sandbox/N` byte for byte, and the refusal when the repository's own git folder has `objects/info/alternates`; then `git fetch --no-tags --no-recurse-submodules --no-prune --no-write-fetch-head --no-auto-maintenance --upload-pack=<words> /sandbox/N +refs/heads/<branch>:refs/sandboxes/N/<branch>`, `<words>` sbx's command built by the daemon, each word quoted for the shell (Task 9: the repository's stored `remote.sandbox-N.*` is not read). The move: `git update-ref -m "smithagents: the sandbox's commits" refs/heads/<branch> <new> <old>`.
- `--no-input`: the one sbx process the daemon does not start itself is the upload-pack command git runs for the fetch. Its words carry `--no-input` when the coordinator's batch shows sbx accepts it there; otherwise they are the one exception, because git drives that command's stdin and stdout (Task 9).
- Times: an sbx call other than `create`, a turn or the record is bounded by `SBX_CALL_FOR` = 30 s; `create` by `SBX_CREATE_FOR` = 300 s (the first pulls the kit's image, about 380 MB); the record's read by plan 1's `RECORD_READ_FOR` (20 s) and `RECORD_MAX_BYTES` (16 MiB); the whole check by the service's `SANDBOX_CHECK_FOR` (10 s; a dropped call ends its group), each of its calls by `SBX_CALL_FOR`; the close's question by `UNDELIVERED_FOR` = 20 s whole; a stop's grace is `SANDBOX_STOP_GRACE` (10 s); the after-steps while the daemon stops are bounded by plan 2's `AFTER_TURN_WHEN_STOPPING` (2 s) less `STOPPING_MARGIN` (200 ms, so the adapter's last stop ends inside the service's bound), their `sbx stop` by `STOPPING_STOP_FOR` = 1 s; a Docker step's wait for a repository's lock by `REPO_WAIT_FOR` = 60 s (the waiters and their bounds: Decision 1).
- Sentences a person reads (the design's where it has one; LINE is sbx's or git's last error line, masked, a path under the home folder written `~/…`, at most 200 characters; BRANCH the agent's branch; NAME the sandbox's name):
  - `sandbox_folder_refused`: `Docker Sandboxes cannot guard this folder: it is a linked worktree, whose git folder is outside it. Choose the worktree isolation for this repository.`
  - `sandbox_folder_refused` for the two orders of a double registration (Decision 23, guard 5): small fix 70's sentences on `main`, not this plan's (`repo_coord.rs`' `GIT_FOLDER_HELD`, `COULD_NOT_CHECK`, `COULD_NOT_READ_NEW`, `GIT_FOLDER_OPEN`, `GIT_FOLDER_OPEN_ADDING` and `GIT_FOLDER_OPEN_SWITCHING`). This plan writes none.
  - `sandbox_setup_failed` (502): `Docker Sandboxes could not set up this agent: LINE.`; with a LINE the daemon writes: `its sandbox did not answer in time`, `its branch could not be made in its sandbox`, `its branch is not on this computer`, `its sandbox could not be stopped`, `its file could not be written`, and the guards' (Decision 23; composed): `this repository borrows another repository's objects`, `this computer's git is older than 2.45, or did not say its version`, `the repository's git configuration could not be read`; and the making's refusals before anything is made: `SmithAgents knows Docker Sandboxes' address only on macOS`, `SmithAgents does not know this computer's home folder` (each for a worktree agent only, whose work could never come back) and `a path SmithAgents must give git is not valid text` (the folder agent's folder, the worktree agent's repository, or for a worktree agent its home folder or sbx's file).
  - A turn refused before it starts (502 `sandbox_setup_failed`): `Docker Sandboxes could not start this agent's sandbox: LINE.` (with the daemon's LINEs `its file could not be read`, `its file could not be written`, `its repository is busy with another sandbox`) and `Docker Sandboxes could not give this agent's sandbox its key: LINE.`
  - A turn's failure, after `claude exited with <status>. `: `Docker Sandboxes could not run the agent: LINE.` (sbx's `error:` line, at most 300 characters); for status 127, when sbx wrote no error line: `This agent's sandbox has no claude. Close the agent and make a new one.`
  - Said in the conversation after a turn (`AfterTurn::said`): `This computer's BRANCH has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/NAME/BRANCH.`; `The sandbox's commits on BRANCH could not be copied to this computer: LINE. SmithAgents tries again after the next turn and when the agent is closed.` (with the daemon's LINEs `its repository was busy`, `its file could not be written`, `the fetch from the sandbox failed`, `its sandbox could not be started`, `its sandbox could not be stopped`, `its branch is not on this computer`, `git could not read this computer's branch`, `git could not ask for the sandbox's address`, `the repository's git folder could not be read`, `SmithAgents knows Docker Sandboxes' address only on macOS`, `SmithAgents does not know this computer's home folder`, `a path SmithAgents must give git is not valid text`, and the guards': `this repository's git configuration rewrites the sandbox's address` (as ruled), `this repository borrows another repository's objects`, `this computer's git is older than 2.45, or did not say its version`, `the repository's git configuration could not be read`); `SmithAgents cannot tell where it last left this computer's BRANCH, so the sandbox's commits were not put on it. They are under refs/sandboxes/NAME/BRANCH.`
  - `undelivered_work` (409, B4's code): `This agent's sandbox holds changes that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them.`; `This agent's sandbox holds commits that are not on this computer's BRANCH. They are under refs/sandboxes/NAME/BRANCH until the agent is closed. Close it and discard them only if you do not need them.`; `This agent's sandbox holds commits that are not on this computer's BRANCH, and they could not be copied here. Close it and discard them only if you do not need them.`; `This agent's sandbox could not be asked whether it holds work that is not on this computer. Close it and discard that work only if you do not need it.`
  - The record's reset note: `Counted since this sandbox was made, not for this turn alone.`

**The checks each task runs** (the full check is the coordinator's):

- Every cargo command under `nice -n 10`, in the foreground, from the worktree's root.
- The touched crates' `--lib` whole (`nice -n 10 cargo test -p <crate> --lib`, with `--features test-util` for `smithagents-server`), plus each touched integration target whole (`--test <name>`).
- `nice -n 10 cargo fmt --all --check`.
- CLIPPY(crates) = `nice -n 10 cargo clippy -p <each touched crate> --all-targets --features <the crate's test-util, where it has one> -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`: exit 0, no `error` line, and the count of the six never rises.
- No task changes the wire, so none runs `contractgen`.
- Then the commit (one per task, in the style of `git log`, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`). After it, the coordinator runs the full check, `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, judged by `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0` and the baseline count, never by pass counts.

## Decisions made while planning

The brief's nine questions first (each a proposal; the coordinator rules), then the rest. *Cost* is what a wrong call costs.

1. **The per-repository lock** (question 1; Task 1). `repo_lock::RepoLocks` holds one `tokio::sync::Mutex` per repository, keyed by the repository's own git folder (`git rev-parse --path-format=absolute --git-common-dir` through `HostGit`, with Decision 23's guards; canonicalized), looked up once per repository path and kept; a path git cannot read, or cannot read with its guards (`HostGit::open` refuses, as on a git older than 2.45), is its own key and is not kept, so on such a git, or for a repository whose configuration cannot be read (`ConfigUnread`) on any git, two worktrees of one repository take two locks. Two registered repositories that are worktrees of one repository share one lock. Lock order: **a repository's lock, then `repos_lock`, then `create_lock`; no repository lock is ever taken while either is held.** In particular nothing under the creation lock ever takes a repository's lock (small fix 70's review, M4): fix 70's `refuse_folder_over_registered` reads every registered repository's folders while holding the creation lock (`refuse_repo_under_folder_agents` too, while a sandboxed folder agent is open), with git and file reads only. This plan does **not** move B4's worktree checkout off the creation lock: `create_agent_at` takes the repository's lock and then runs `with_create_lock` exactly as today, the checkout inside it, and the own-copy placement (Task 3) also runs inside the creation lock. So every worktree creation, B4's or a sandboxed one, has finished or not begun while a sandboxed folder agent's save (fix 70's check again, under the creation lock) runs, and that save takes no repository's lock. Were a later change to move the checkout onto the repository's lock alone, that save would have to take the lock of every git folder its folder holds, in key order, before the creation lock; this plan does not. So B4's worktree creation (`create_agent_at`) and the sandboxed placement (`make_sandboxed_agent` around `place_sandboxed_agent`) read the repository's path first (one store read before the creation lock) and take its lock before `with_create_lock`; a VM's start in repository A then holds only A's writers, and every other repository's creation goes on. `take_back_unsaved` takes the repository's lock, then the creation lock, as it takes the creation lock today; `discard_unsaved` documents that its caller holds the lock (it is called inside `create_agent_at`'s section, and a tokio mutex is not re-entrant). Docker Sandboxes takes the lock (Tasks 6 to 10) around each call that writes the repository's `.git/config` or refs: `create` (the sandbox starts and sbx writes its remote), `run -d`, `stop` and `rm --force` (sbx adds the remote at every start and removes it at every stop and `rm`), the fetch with the branch's move, and the deletion of `refs/sandboxes/N/`; each call holds it for that call only, never across a turn or the close's question. A folder agent's sandbox takes none (its repository has no source control, so no B4 writer runs in it). Not covered: Feedback's worktrees (`feedback/repo.rs`), made in META, which is any registered repository with source control, so a Docker agent may work in it too; a clash with them is git's `config.lock` (or a ref's `.lock`) refusal, said as that step's failure ("On a clash", below). Feedback's worktrees under the repository lock stay in "Later". *Cost:* one more store read per creation; a Docker agent's `create` holds that repository's agent creation for as long as it runs: about 3 s, 19 s for the first on a machine, and up to `SBX_CREATE_FOR` (300 s) when the kit's image is pulled; ruled: `create` stays inside the lock, which holds only that repository's writers; a repository whose source control is turned on between the read and the creation lock is made without its lock once (git's own `config.lock` then refuses a clash instead of losing a write).

   **Who waits for a repository's lock, and for how long** (ruled). `RepoLocks` gives three ways to take it (Task 1): `lock` (waits), `lock_within(repo, wait)` (`None` past `wait`) and `try_lock` (never waits for the mutex). `REPO_WAIT_FOR` is 60 s (`SbxConfig::repo_wait`; tests give 300 ms). No adapter wait outlives the daemon's stop: the service drops a turn's after-steps at `AFTER_TURN_WHEN_STOPPING`, cancels `clean_again` with its task scope, and drops open requests after the shutdown grace; a step the stop cuts is the next start's sweep's.
   - B4's worktree creation (`create_agent_at`, with `discard_unsaved` inside it): `lock`, in the person's request, with no bound of its own. Every holder is bounded: the longest are B4's own checkout (`CHECKOUT_TIMEOUT`, 600 s) and a Docker `create` with its removal (`SBX_CREATE_FOR` + `SBX_CALL_FOR`). When the daemon stops, the request is dropped after `SHUTDOWN_GRACE` (5 s), as every open request is.
   - The sandboxed placement and its take-back (`make_sandboxed_agent` around `place_sandboxed_agent`; `take_back_unsaved`), and Docker's `prepare` (`make_sandbox`'s `create`, its removal and its `stop`): `lock`, in the making's own task, which the daemon's stop does not wait for. The placement's wait is raced with the stop (`TaskScope::token`), so the request is answered at once with the refusal a cancelled making gets today (`DAEMON_STOPPING`, `sandbox_unavailable`). What a cut making leaves is a branch at its base commit and an empty `<home>/sandboxes/<id>/` (the sweep removes the folder; the branch stays, as B4's does when a daemon is killed mid-creation), or a sandbox whose file was written first (the sweep removes it).
   - A turn's start (`start_sandbox`'s `run -d`): `lock_within(REPO_WAIT_FOR)`; past it the turn is refused `Docker Sandboxes could not start this agent's sandbox: its repository is busy with another sandbox.`
   - A turn's after-steps (`after_steps`: the first `stop`, the second `run -d`, `bring_back`, the last `stop`): `lock_within(REPO_WAIT_FOR)` each; past it that step is skipped. A skipped fetch is said (`could not be copied: its repository was busy`); a skipped stop leaves `cleaned` false, so `clean_again` runs once and then the sweep.
   - The daemon-stopping path (`after_steps` with `stopping`): the key's and placeholders' removal first, while the sandbox still runs (it takes no lock), then the `stop` with `try_lock` only. When the lock is held, the `stop` is skipped and the next start's sweep stops the sandbox (Decision 2).
   - `clean_again`: the removals, then the stop under the repository's lock (`locked_call_until`), all within one deadline, `CLEAN_AGAIN_FOR` (45 s), each step given what is left; on the service's task scope. The service tries it again while a holder has the agent, for the tool's longest hold, `repo_wait + clean_again_for` (105 s: another clearing up's whole bound, then one turn's whole wait for the same lock), after the first try that finds it held and one wait (15 s) more: made at most about 135 s after the turn's end, a message refused as a clearing up until about 180 s. A longer run is left to the agent's next turn, its close or the start sweep.
   - The close's question (`undelivered`): its `run -d` and `bring_back` inside `UNDELIVERED_FOR` (20 s whole), its last `stop` `lock_within(REPO_WAIT_FOR)`; a close the daemon's stop drops leaves the sandbox running until the sweep.
   - `remove` (`rm` and the refs' deletion) and the start sweep: `lock_within(REPO_WAIT_FOR)`; past it, refused and logged (`remove`) or skipped (the sweep), and left to the next start. Nothing else takes a lock before the sweep ends: makings wait for it.

   **What the lock cannot cover** (ruled). sbx writes `.git/config` itself when an exec starts a stopped sandbox, and when a sandbox stops by itself; a self-stop is normal, not an error. The daemon relies on neither: each exec of its own follows its own `run -d` under the lock, and the fetch tolerates a remote that is gone (it starts the sandbox once, Decision h). **On a clash** (another writer holds git's `config.lock` or a ref's `.lock`), the daemon's step fails as any refusal of that call does. sbx's or git's line is said by the step's own sentence (setup failed, could not start, could not be copied, could not be asked), or logged by agent id (a stop, a removal). The step is tried again at the next turn, the next close or the next start's sweep. **No step retries in a loop:** the only retries are the fetch's one start (Decision h) and `clean_again`'s one call. What sbx does when it meets a held `config.lock` is unseen (the coordinator's batch, Decision 22).
2. **A stopped turn** (question 2; Tasks 4 and 9). The seam's `SandboxTurnEnd` gains `ended_by_itself`: the turn completed and its stream ran to its own end (the client exited after the result and was never given up on), set by the service from `RunWatch::ran_out` (`drive_turn`'s and `wait_for_exit`'s end of stream) and `done`; and `stopping` (the daemon's stop has begun). Both tools are given both; only Docker Sandboxes reads them. "The group is down" (option (a)) is not the signal: R-S3 shows the `sbx exec` client's group goes down while the program inside runs on. Docker's order: when the turn did not end by itself (stopped, cut by the daemon, failed, or given up after the result), `sbx stop` first (0.4 s; it ends everything inside); when the daemon is stopping (ruled, as amended): first `secret rm anthropic --sandbox N -f` and each of the turn's placeholders' removals, while the sandbox still runs (no run has shown a removal from a stopped sandbox), bounded together so that `STOPPING_STOP_FOR` (1 s) of the adapter's bound is left: the service's `AFTER_TURN_WHEN_STOPPING` (2 s, inside the 5 s shutdown grace) less `STOPPING_MARGIN` (200 ms), 1.8 s, so the removals have 0.8 s; then `sbx stop` (`try_lock`, bounded by what is left, at most `STOPPING_STOP_FOR`). The coordinator's batch (Decision 22, which also records the stored `uploadpack`'s words) decides whether this order may change; until then the removals come first. For a kept agent, the start sweep's removals likewise start the sandbox first, unless the batch shows a removal from a stopped sandbox works (Decision 6, Task 10). Nothing else runs on this path (no fetch, no record: the next turn's fetch brings the whole branch, so nothing is lost). **Residual:** a removal the bound cuts, or a daemon killed outright, leaves the key and the placeholders' values held by sbx, scoped to that one sandbox, until the next start's sweep removes them; the sandbox stays running too when its stop was cut or the lock was held. The agent's file says whether a key or placeholder may still be held (`AgentFile::secrets_held`), so the sweep knows which sandboxes to start for their removal (Decision 6). After-steps already running when the daemon's stop begins are given the same 2 s by the service and dropped where they are; their key is the next start's sweep's as well; otherwise `sbx run -d` again for the fetch and the record, then the secrets' removal and `sbx stop`. **Residual of a panic:** a panic in `after_steps` is caught by the service (`record_after`'s `catch_unwind`, `service/sandboxes.rs`) and asks no `clean_again`, so the key, the placeholders and a program still running inside stay until the agent's next turn (its `before_turn` starts and its after-steps clean), its close (`rm`) or the next start's sweep (`secrets_held` is still `true`). Strands Box keeps plan 2's retry as built and ignores the fields. *Cost:* about 2 s more after a turn that did not end by itself; none in safety.
3. **The fetched refs** (question 3; Tasks 9 and 10). The daemon fetches only the agent's branch, into `refs/sandboxes/N/<branch>` (sbx's own second fetch spec, kept after a stop and after `rm`), with `--no-tags`. The move and every sentence read and name `refs/sandboxes/N/<branch>`, never `sandbox-N/…` (gone at every stop). The daemon deletes every ref under `refs/sandboxes/N/` under the repository's lock, at close right after `sbx rm --force` answered 0 (Task 6's `remove`), and in the start sweep for an agent not kept after its `rm` answered 0 (Task 10); never before the sandbox is gone. "Where the daemon last left the branch" (the design's "last fetch", call 27) is kept in the adapter's file, not in `sandbox_json`: a value no screen reads, written by the adapter after each move, with no store access from the adapter and no migration. **The crash rule:** before `git update-ref <new> <old>` the file records `moving_to = <new>` beside `last_fetch = <old>`; after it, `last_fetch = <new>` and no `moving_to`. A branch at either is "where the daemon left it". A missing or unreadable file means no move, and the agent says so (`SmithAgents cannot tell where it last left …`). *Cost:* a file lost by hand stops the moves of that agent's branch, said each turn; the work stays under `refs/sandboxes/N/`.
4. **The identity a sandboxed agent commits as** (question 4; Task 6). The person's git identity on this computer, read once at creation from the host repository (`HostGit::identity`, as `git::commit_identity` reads it but under Decision 23's guards: the repository's own `user.name` and `user.email` win over the person's global ones), made safe by `Identity::or_default` (B4's container rule, decision 150: an empty value, one starting `-` or holding a control character becomes `DEFAULT_NAME` (`SmithAgents agent`) or `DEFAULT_EMAIL` (`agent@smithagents.invalid`)), and written into the clone's own `.git/config` with two `sbx exec … git config user.name|user.email <value>` calls, each value one argument (never through a shell). Never written into a folder agent's repository (a folder agent is told not to commit). `Identity` is imported from `crates/server/src/engine/container.rs` (a shared file, read only). *Cost:* a person who wants agents to commit under another name sets it in the repository's own config before making the agent; a later change reaches only agents made after it.
5. **The sandbox's size** (question 5; Task 6; changed by the ruling). `--cpus` is the smaller of `SBX_MAX_CPUS` (4) and `std::thread::available_parallelism()`, read once when the daemon starts; `--memory` is the smaller of `SBX_MAX_MEMORY_MIB` (8192) and half of `MachineProbe::memory()`'s `total_bytes` (`crates/server/src/limits/probe.rs`; `MemoryReading` in `crates/core/src/limits.rs`), read at each `create`, as a whole number of MiB with sbx's `m` suffix. Without a reading (or a reading of 0) the daemon passes 2 CPUs and 4096 MiB. The two caps are constants, which plan 4's Settings may change. `sandbox_size(cpus, memory)` is a pure function; the adapter is given its probe (`SbxConfig::probe`, the daemon's own `SysinfoProbe`), so a test gives a `ScriptedProbe`. Without these flags a sandbox takes every CPU and half the memory (R-S2). *Cost:* a build that needs more fails inside the sandbox, and the agent says so.
6. **Custom secrets** (question 6; Tasks 7, 9, 10). Each inject route whose header is `bearer`, `token` or a named header is set per turn with `set-custom --sandbox N --host H… --env NAME --placeholder sa-<id12>-{rand} --value-stdin` (R-S10's shape: no `--header`, whose effect is unseen), the placeholder read from stdout's `Generated placeholder:` line only when it starts `sa-<id12>-` and holds only `A-Z a-z 0-9 - _` (at most 128 bytes); the turn's `exec` gets `-e NAME=<placeholder>` (sbx does not export it). The placeholders live in the adapter's memory for the turn (`DockerSandboxes::turns`) and in the agent's file (for the sweep), never in a log. A `basic_auth` route is unplaced (`Unplaced::Header`: the agent would encode the placeholder, which the proxy can then not find). A refused or unreadable `set-custom` gives the turn no such variable, logged by agent id and the variable's name; the turn runs. After the turn, on the daemon-stopping path (Decision 2), in `clean_again` and in the sweep for a kept agent, `secret rm anthropic --sandbox N -f` first, then `secret rm --placeholder P --sandbox N -f` for each, stdout never read, always while the sandbox runs: `clean_again` and the sweep start it first (`run -d`, under the lock) for an agent whose file says `secrets_held`, and stop it after, unless the coordinator's batch shows a removal from a stopped sandbox works (then the start is dropped, by the coordinator's ruling). `secrets_held` is written `true` before `give_key` runs and `false` once every removal answered 0; any exit status is accepted (removing nothing exits 0, R-S10), and the file forgets the placeholders once each answered 0. *Cost:* a multi-host route sbx refuses (several `--host` are unseen) reaches the agent as nothing, logged; a placeholder left by a crash is removed at the next start or with the sandbox.
7. **The checks' states** (question 7; Task 5). `--version` (first word that reads as a version, a leading `v` dropped); `diagnose --format json`, read whatever its exit status, only `checks[].id` and `checks[].status` of `daemon`, `authentication` and `global-network-policy`; all three `pass` is `ready`. Otherwise `policy ls` (stdout never read): stderr's first line exactly `error: not signed in to Docker` is `not_signed_in`. Anything else is `unknown`, which `held_from` (unchanged) shows with no sentence and `ready()` refuses with plan 1's `Docker Sandboxes could not be checked. Press Check.` `needs_policy` is never answered until R-S5b shows what a machine with no preset says. No warning is built (the global-secret warning needs `sbx secret ls`, the owner's R-S6; no `SSH_AUTH_SOCK` is ever passed). *Cost:* a signed-out machine whose daemon runs, and one with no preset, read "could not be checked" until R-S5b; never a false `ready`.
8. **The repository's objects** (question 8). The clone borrows this computer's objects through `alternates` (read only). The daemon never runs `gc` (its git has `gc.auto=0`, `maintenance.auto=false`), deletes the agent's branch only during a failed creation (when the clone holds nothing of its own), and deletes `refs/sandboxes/N/` only after the sandbox is removed. While a sandbox lives, everything the clone's branch needs from this computer is reachable from this computer's `agent/<name>` (made at the base commit, moved to the clone's head) or from `refs/sandboxes/N/<branch>`; what the clone made itself is in its own objects. So nothing the daemon does takes an object a clone needs. A person's own `git gc --prune=now` after deleting the agent's branch here could. The guide (plan 4) says: "While an agent's sandbox is open, do not delete its branch on this computer and then prune the repository (`git gc --prune=now`): the sandbox's copy borrows this computer's objects. git's ordinary `gc` keeps them." *Cost:* none from the daemon.
9. **The owner's calls this plan builds in**: the section below.
10. **A sandbox that brings its own program** (Task 2). Docker Sandboxes runs the kit's `claude` inside the VM, so the design's "Program check: the binding only" is built: `SandboxKind::runs_its_own_program()` (true for Docker Sandboxes) makes the five places that ask `ProgramService::runnable` ask `ProgramService::binding` instead (`Programs::run_turn`, `usable_for_message`, `create_agent_with_sandbox`, `check_new_sandbox`, `admit_start`), and `MadeWith::program_file` becomes an `Option` (`None` for such a tool; Strands Box's `create_profile` refuses `None` as it refuses a missing `made_with`). The sign-in source's two `runnable` calls (`sign_ins/sources.rs`) are the host's and stay. *Cost:* none; a Docker agent on a runtime without Claude Code works, as the design says, but an intent on that runtime is still refused at its polish pass, which runs this computer's program (`run_structured` asks `runnable`, `programs.rs:167`, and is never sandboxed).
11. **Docker's own names** (Task 2; decision 217). A route on a name sbx's client needs or sets itself is `Unplaced::ToolsOwnName`: `SBX_ENV_ALLOWLIST`'s names (both lists), `SSH_AUTH_SOCK`, and any name beginning `SBX_` or `DOCKER_`, because a plain route is `-e NAME` copied from the client's environment and would replace the client's own `HOME` or `PATH` value inside the sandbox. *Cost:* such a route is not given (plan 4 says why).
12. **The sentence after a turn has a channel** (Task 4). `AfterTurn` gains `said: Option<String>`; the service appends it, masked, to the agent's conversation as a `Tool` message after the turn's own messages and before its end state is published. The record's `note` stays the reset note (no screen reads records before plan 4). *Cost:* none; a `Tool` message is shown as any tool line.
13. **The question before close** (Task 4, Task 10). A new seam method, `SandboxAdapter::undelivered(&self, agent) -> Undelivered` (default `Nothing`), is asked by `close_agent_with` before the row is closed, for a sandboxed agent whose work is not on this computer (`!agent.works_on_host()`, the design's predicate), unless the body says `discard_undelivered`. `remove` cannot ask: it runs after the row is closed and only logs. When the tool cannot be resolved (not provided, turned off, no file, no repository), the close is refused with the "could not be asked" sentence. Docker's answer starts the sandbox, fetches and moves the branch, asks `git status --porcelain` and `git rev-parse HEAD` inside, and **always stops the sandbox again**, refused or not, within `UNDELIVERED_FOR`; a time-out or a failed step is the "could not be asked" sentence. *Cost:* closing a sandbox whose tool is gone needs `discard_undelivered`.
14. **An exit sentence from the tool** (Task 4). `SandboxAdapter::exit_sentence(&self) -> fn(i32) -> Option<&'static str>` (default none) becomes the sandboxed turn's `RunShape::explain`, so status 127 says `This agent's sandbox has no claude. …`; the sorter's sentence (sbx's `error:` line) still wins. *Cost:* none.
15. **A worktree agent whose copy is the tool's** (Task 3; call 27). When the provider's `worktree_work` is `own_copy` and the repository has source control, the placement makes no worktree: it resolves the base to a commit of this computer (`opts.commit`, else `refs/heads/<opts.base>`, else the default branch), refuses a taken branch name as B4 does (`GitError::BranchExists`), makes `agent/<name>` there (`HostGit::create_branch`, under Decision 23's guards), and makes the empty `<home>/sandboxes/<agent id>/` as the agent's `worktree_path`, all under the repository's lock and the creation lock. Its take-back, decided by what was placed (`Placed::own_copy`), deletes the branch only while it still points at that commit (`HostGit::delete_branch_at`) and removes the empty folder. *Cost:* the branch shows here before the agent's first commit (the design's call 27).
16. **The adapter's own file per agent** (Tasks 6 to 10; replaces the design's `sandbox_json` "last fetch" and its `sbx ls --json` sweep). `<home>/sandboxes/<agent id>.json` holds the sandbox's name, the repository's path (worktree agents), the branch, `last_fetch`, `moving_to`, the last record's totals and the turn's placeholders. It is written before `sbx create` runs, so every sandbox the daemon made has one, and the start sweep reads these files, never `sbx ls --json`, whose answer when it succeeds no run has shown. *Cost:* a sandbox whose file a person deleted is never swept (they remove it with `sbx rm`); none in safety.
17. **The record's previous totals** (Task 8). Kept unmasked in the agent's file (hosts and counts; no value), written only after a read that succeeded, so an unreadable turn does not reset the next one's differences. The stored record's `totals_json` keeps the masked totals as plan 1 built it. *Cost:* none.
18. **A runner of its own** (Task 5). `docker_sandboxes::runner::call_sbx` is modelled on Strands Box's `call_box` (own process group, exactly the given environment through `set_sandbox_env`, bounded time and output) and adds stdin for a value and a stdout that is never read. Strands Box's built runner is not changed. *Cost:* about 100 lines that a later clean-up may share.
19. **Placement of the turn's `-w`** (call 23): a worktree agent's exec takes `-w <the repository's path>` (the clone sits at the host path inside); a folder agent's takes `-w <the folder>`; the host client runs in the agent's `worktree_path`.
20. **`SandboxRun::env`'s doc** (Task 7): Docker's `before_turn` reads the sign-in's value and each inject route's value to give them to sbx on stdin; the doc says so ("`before_turn` and `turn_command` read a value, for the names `routes` lets through").
21. **No migration and no wire change.** No `SandboxKind` word, no column and no wire type are added: the kind word `docker_sandboxes` is stored by plan 1, `undelivered_work` and `sandbox_folder_refused` are on the wire already, and the adapter's state is its own file. So `PROTOCOL` stays and no `0020` is written. *Cost:* none.
22. **Shapes no run shows** (ruled: the free runs were NOT made; the coordinator's batch, which ends in one sandbox's removal, waits for the owner's word). **Four are load-bearing, and Tasks 7 to 10 are built only after the batch shows them; Tasks 1 to 6 do not wait:** (1) `secret rm anthropic --sandbox N -f` removing a key that was set, on a running and on a stopped sandbox, read through `sbx inspect`'s `auth_mode`. A removal's exit cannot show it, since a removal of nothing exits 0 and its stdout is never read; until that run, Tasks 7 and 9 do not trust a removal. (2) `policy log N --json --limit 0`'s real top-level shape, from the plan's exact call (`--limit 0` included, as ruled); Task 8's reader is built on the two shapes below and follows the batch's if it differs. A blocked entry's shape stays unseen (nothing inside the batch's sandbox reaches a blocked host), so Task 8 reads `blocked` tolerantly: an entry that cannot be read is counted as unreadable, never as allowed. (3) Whether sbx honours a held `.git/config.lock`, at a start and at a stop (Decision 1); the batch also times each `secret rm`, since the stopping path gives the key and every placeholder what `STOPPING_STOP_FOR` leaves of `AFTER_TURN_WHEN_STOPPING`. (4) The fetch with sbx's stored words (ruled): the batch records the stored `remote.sandbox-N.uploadpack`'s exact words and then, while the sandbox runs and after a commit made inside, runs the fetch with those words given as `--upload-pack` and the URL `/sandbox/N`, plain and then with Decision 23's guards, with `--no-input` inside the words tried, and Decision 23's canaries on both gits (2.54 and 2.56), printing only exit codes, whether the ref arrived and whether each canary ran. Task 9 is built only after it. The rest stay tolerant as the daemon reads them: `sbx ls --json`'s answer (not used, Decision 16); `stop` of a stopped sandbox and `run -d` of a running one (the daemon stops after each use and starts before each, so it meets neither in normal flows; the sweep accepts any exit of `stop`); `rm --force` of a missing name (a non-zero exit keeps the agent's file, so the sweep tries again at each start); `set-custom` with several `--host` (a refusal gives nothing, Decision 6); the argument order of the service form of `secret rm` (R-S10 removed a service never set with exit 0; any exit is accepted); `diagnose`'s exit status with the real home (read whatever it is); the top-level shape of `policy log --json` (Task 8 reads an array of per-host objects, or an object whose array members are named `allowed` and `blocked`; anything else is an unreadable record); whether `exec` passes the program's exit status through (127 for a missing `claude`: when it does not, the sentence of Decision 14 is simply not said); `secret rm` against a stopped sandbox (until the batch shows it works, every removal runs while the sandbox runs: Decision 6).

   **The batch's answers (2026-12-09; `.superpowers/roadmap/recordings/sbx/R-S-BATCH2-FINDINGS-2026-12-09.md`).**
   - **(1) A key's removal: not shown.** The batch's read of `sbx inspect` was void (it saw no `auth_mode` even right
     after a set, its own positive control). What it shows: `secret set` exits 0; `secret rm anthropic --sandbox N -f`
     exits 0 on a running and on a stopped sandbox (0.17 s and 0.16 s), and so does a placeholder's removal on a
     stopped one (0.17 s). A third batch reads `sbx inspect N --json` (the form the earlier runs used). **Tasks 7 and 8
     are built now** (Task 7 sets the key and treats no removal's exit as proof); **Tasks 9 and 10 wait for the third
     batch**, and are ruled again if it shows a removal that does not remove.
   - **(2) `policy log N --json --limit 0`: shown.** An object `{"allowed": [...], "blocked": [...]}` (this plan's
     second shape); an allowed entry has six members, a blocked one eight; their names come from the third batch, and
     Task 8 reads as written (an entry without a string `host` and an integer `count` is unreadable, never allowed).
   - **(3) A held `.git/config.lock`: shown; sbx honours it.** A start with the lock held exits 0 with the warning `Git
     remote sandbox-N is not ready: cannot read clone remote url: …` and writes no remote; a stop with it held exits 0
     and leaves the remote; the lock stays in both. The daemon never reads that remote, so neither matters to it.
   - **(4) The fetch with sbx's stored words: shown, plain and guarded, on both gits.** The stored words, which
     `upload_pack_command` builds (the home and the sbx file are the parameters; each word quoted for the shell):
     `env -u DOCKER_SANDBOXES_APP_NAME DOCKER_SANDBOXES_API='<home>/Library/Application Support/com.docker.sandboxes/sandboxes/sandboxd/sandboxd.sock' '<sbx file>' upload-pack '<name>'`.
     The remote also holds two fetch specs, `+refs/heads/*:refs/remotes/sandbox-N/*` and
     `+refs/heads/*:refs/sandboxes/N/*`. (The second batch put `--no-input` where `env` refused it; the third batch
     placed it right before `upload-pack`, where sbx takes it: see below.)
   - **Decision 23's canaries:** each configuration ran its command unguarded and none ran guarded, on both gits.
   - **A gone name:** `rm --force` and `stop` of a name sbx does not have exit 1 (`error: sandbox 'N' not found`). A
     sandbox's name is gone when a readable `sbx ls --json` (a list of objects with `name`) does not list it; Task 7's
     first commit gives `remove_sandbox` that rule (a failed `rm` of a name not listed forgets the file), which the
     close path and Task 10's sweep share; an unreadable list leaves the file, logged.
   - **After `rm`:** no `sandbox-N` remote is left, and `refs/sandboxes/N/*` is (Decision 3).
   - **sbx's version:** the third batch prints it; the minimum stays `0.55.0` until then.
   **The third batch's answers (2026-12-09; `.superpowers/roadmap/recordings/sbx/R-S-BATCH3-FINDINGS-2026-12-09.md`).**
   - **sbx `v0.55.0`;** the minimum stays `0.55.0`.
   - **(1) A key's removal: shown, as sbx stops using the key.** `sbx inspect N --json`'s `auth_mode` reads
     `api_key · anthropic` after `secret set` and `none · anthropic` after `secret rm anthropic --sandbox N -f`, on a
     running and on a stopped sandbox, and stays `none` after a start. `inspect`'s `secrets` list still names
     `anthropic` after a removal (it was empty before the first set), so whether sbx keeps a stored value is not shown:
     the fourth batch read each entry's `source` after each removal ("The fourth batch's answers", below). This plan
     says "sbx stops using the key", never "the key is removed". Tasks 9 and 10 make the same removal call either way.
   - **(2) `policy log`'s entries:** an allowed entry is `{sandbox_id, host, proxy_type, count, first_seen,
     last_seen}`; a blocked one adds `rule` and `reason`. `totals_of` reads `host` and `count` (and `proxy_type`, `rule`,
     `reason`) as written; the other members are not read.
   - **`ls --json` lists a stopped sandbox** (`status: stopped`): the gone-name rule stands.
   - **(4) `--no-input` in the upload-pack words: sbx takes it.** Placed between the sbx file and `upload-pack`
     (`env -u DOCKER_SANDBOXES_APP_NAME DOCKER_SANDBOXES_API='<home>/Library/Application Support/com.docker.sandboxes/sandboxes/sandboxd/sandboxd.sock' '<sbx file>' --no-input upload-pack '<name>'`),
     the guarded fetch exited 0 on both gits with the inside commit arriving. So the words carry `--no-input` there, and
     every sbx process the daemon runs has it. The socket path is macOS's: on another system `upload_pack_command` has
     no words, and the fetch is refused (`NotCopied`, LINE `SmithAgents knows Docker Sandboxes' address only on macOS`).
     A worktree agent that could never deliver is not made: off macOS, its making is refused with the LINE above;
     with no home folder, with `SmithAgents does not know this computer's home folder` (a folder agent's work does
     not come back, so a folder agent is not refused). Either kind of agent is refused when a path sbx or git must
     be given is not valid text (the folder agent's folder, the worktree agent's repository, and for a worktree
     agent also the home folder or sbx's file), with LINE `a path SmithAgents must give git is not valid text`: the
     path would be changed in the words, so nothing is made, and the service takes back the branch and the folder it
     had placed.

   **The fourth batch's answers (2026-12-09; `.superpowers/roadmap/recordings/sbx/R-S-BATCH4-FINDINGS-2026-12-09.md`;
   ruled by decision 253).** sbx `v0.55.0`; one plain sandbox, removed, made again under the same name, removed.
   - **A key's entry stays listed.** After `secret set anthropic`, `inspect`'s `secrets` is
     `[anthropic, source "uploaded"]`; after `secret rm anthropic --sandbox N -f`, `auth_mode` is `none · anthropic`
     and `secrets` is still `[anthropic/uploaded]`, also after a second removal.
   - **A custom secret's placeholder removal takes its entry away** (`secret rm --placeholder P`): `PROBE_C` is gone.
   - **The entry outlives the sandbox:** after `rm --force N` and a `create` under the same name, `auth_mode` is
     `none · anthropic` and `secrets` is `[anthropic/uploaded]` again. Fresh names on fresh folders started with `[]`,
     so the entry is kept per name or per folder; the batches (3 and 4) did not tell the two apart.
   - **Every call exited 0.** The batch read names and sources only; whether sbx keeps the key's VALUE under the entry
     is not shown (`secret ls`, the one command that would say, is one these runs never use); decision 253 adds that
     `sbx secret rm --help` says nothing of what a removal leaves (the recordings never run `--help`).
   - **Ruled (decision 253): Docker Sandboxes keeps keys, and the plan and the guide say what sbx leaves, for good:**
     "SmithAgents asks sbx to remove the key after each turn and sbx then stops using it; sbx's own list keeps the key's
     name, also after the sandbox is removed; SmithAgents cannot clear that entry or tell whether sbx keeps a value
     under it." The owner is told it as a decision they can reverse (it is their key). Task 12 goes in its turn. The
     fix-list option is under "Later".
23. **The way back's guards** (the pre-flight's W1, ruled: every guard is required, and a step is refused when a guard cannot be made, never "goes on as before"; Tasks 1, 3, 6, 9 and 10). Whoever can write the person's repository's configuration could make the daemon's own git run a command on this computer: an `insteadOf` that turns `/sandbox/N` into `ssh://…` with a `core.sshCommand`, or into `ext::…` with `protocol.ext.allow`; `core.alternateRefsCommand` with an `objects/info/alternates` file; a hook defined by name (`hook.<name>.event`), which git 2.54 runs at any ref write whatever `core.hooksPath` says; a promisor remote's lazy fetch, whose own `uploadpack` runs here. A sandboxed folder agent of the same repository can write that configuration (it works in its folder, `.git` included). So the way back (the fetch, the branch's move, the refs' deletion and the address question) is made safe against any configuration of the repository, and so is every other git call this plan makes in a person's repository ("Every git call in a person's repository", below). All of them go through one type, `git::HostGit` (Task 1), opened once per sequence of steps:
   1. **No transport but `file`, no lazy fetch.** Every call runs with `GIT_ALLOW_PROTOCOL=file` (it overrides every `protocol.*.allow`) and `GIT_NO_LAZY_FETCH=1`.
   2. **The address question.** Before the fetch, `git ls-remote --upload-pack=<words> --get-url /sandbox/N`, with the fetch's arguments and environment; the fetch goes on only when its one line is `/sandbox/N` byte for byte (decision 228's rule), else `NotCopied` with the LINE `this repository's git configuration rewrites the sandbox's address`.
   3. **Hooks by name, read strictly.** `HostGit::open` reads the names the configuration gives hooks (`git config -z --name-only --get-regexp ^hook\.`, with the opening's own environment and guards 1 and 4) and refuses the step, said with the LINE `the repository's git configuration could not be read`, when the read fails, times out or is cut at its output limit. It never leaves a name out: a name is kept byte for byte, whatever it holds. Each name is switched off through git's own `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>` = `hook.<name>.enabled` and `GIT_CONFIG_VALUE_<n>` = `false`, set by the daemon after `UNWANTED_ENV` and the inherited numbered variables are removed (the isolated git removes them; with an exact environment, `set_sandbox_env`'s clear does), never with `-c`: git reads a `-c` key up to its first `=`, so `-c 'hook.a=b.enabled=false'` does not switch off a hook named `a=b` (run below). The isolated git's own switches stay: `core.hooksPath=/dev/null`, and `hook.<event>.enabled=false` for every event. The read also lists the command line's settings (decision 237, run by the coordinator on both gits: `git -c hook.x.enabled=false config --name-only --get-regexp '^hook\.'` lists `hook.x.enabled`, and so does a setting passed through `GIT_CONFIG_COUNT`), so the names it returns are the configuration's and every event of those switches; they are kept as names and switched off again, which is harmless (a hook named like an event is already off by that very key). `--local` is not used: it would drop them, but also every hook defined outside the repository's own file.
   4. **Alternates.** Every call passes `-c core.alternateRefsCommand=` (it holds even when the file appears after a check), and the fetch is ALSO refused, LINE `this repository borrows another repository's objects`, when the repository's own git folder (`--git-common-dir`) has `objects/info/alternates`: an empty `core.alternateRefsCommand` stops the command (run below), but git then runs its own `for-each-ref` in the alternate repository, under that repository's configuration. A Docker worktree agent of such a repository is refused at its making too, with the same LINE (Task 6), so the person learns it before any work is done. The fetch also passes `--no-tags --no-recurse-submodules --no-prune --no-write-fetch-head --no-auto-maintenance` (decision 234: both gits here list it under `git fetch -h`, checked 2026-12-08) and the daemon's own `--upload-pack` words, each word shell-quoted (the sbx path the daemon found may hold a space).
   5. **The double registration, both orders: small fix 70's, not this plan's** (decisions 234 and 239; on `main` at `6eaa656c`). Fix 70 refuses both orders for every sandboxed agent, whatever the tool, in `repo_coord.rs`, comparing a folder agent's folder with every folder a repository's git runs from (`git_folders`: the repository's own folder, its common and its own git folder (`git::common_dir`, `git::git_dir`), its hooks folder as the person's git is configured (`git::hooks_dir`), and what its `.git` names; the names also walked link by link with `walk`, which never reads a link inside the folder asked about): `refuse_folder_over_registered` (a sandboxed folder agent whose folder holds, or lies inside, one of those folders of a repository registered with source control; a registration whose folder is not there is skipped; one git cannot read refuses, `COULD_NOT_CHECK`), called by `place_sandboxed_agent` for a repository without source control and again by `save_sandboxed_agent` right before the row is inserted, with `GIT_FOLDER_HELD`; `refuse_repo_under_folder_agents(store, repo_id, repo_path, sentence, unreadable)` (a repository with source control while an open sandboxed folder agent's folder holds, or lies inside, one of its folders; with no such agent open it asks nothing of git, and with one, a repository git cannot read, or a walk that fails, refuses with `unreadable`), called by `place_sandboxed_agent` for a repository with source control and by B4's `create_agent_at` (both `GIT_FOLDER_OPEN`, `COULD_NOT_CHECK`), by `add_repo` with source control (`GIT_FOLDER_OPEN_ADDING`, `COULD_NOT_READ_NEW`) and by `set_source_control` turning it on (`GIT_FOLDER_OPEN_SWITCHING`, `COULD_NOT_READ_NEW`). A Docker Sandboxes agent is made through the same `make_sandboxed_agent` path (`place_sandboxed_agent`, then `save_sandboxed_agent`), so the checks hold for it: this plan writes no check and no sentence for guard 5, and Task 3 keeps two tests that show the checks for the Docker kind. The same-repository order cannot happen (checked by the coordinator at fix 70's review, and so on `main`): a sandboxed agent's isolation is Folder only in a repository without source control (`service/sandboxes.rs`), the save refuses a Folder agent in a repository with it (`InvalidIsolation`), and source control is not turned on while the repository has any open agent (`RepoInUse`) or while a sandboxed folder agent holds one of its folders (`GIT_FOLDER_OPEN_SWITCHING`).

   **The git they need.** `GIT_CONFIG_COUNT` and its numbered variables are read from git 2.31; `GIT_NO_LAZY_FETCH` from git 2.45 (as `git/worktree.rs` notes for the untrusted checkout); hooks defined in configuration run from 2.54 (`HOOKS_FROM_CONFIGURATION`). The daemon's own floor is git 2.36 (`Checkout::Untrusted`'s "every git from 2.36 up"; Feedback's guide), so its minimum reads guard 3's variables. But on 2.36 to 2.44 guard 1's `GIT_NO_LAZY_FETCH` cannot be made (git's release notes put `--no-lazy-fetch` and `GIT_NO_LAZY_FETCH` in 2.45.0; an older git ignores the variable without a word), so `HostGit::open` asks git's version at each opening (`program_version`, never kept, as the daemon asks it everywhere) and refuses below 2.45.0, or when the version cannot be read (as below the floor), with the LINE `this computer's git is older than 2.45, or did not say its version`, which names the version needed and never a path: no Docker worktree agent is made on such a git (Task 3), a way back on it is not copied and is said, and `RepoLocks` keys its repositories by path (Decision 1). Ruled (decision 234). The floor covers only the calls of "Every git call in a person's repository"; the daemon's own minimum for everything else is unchanged. A3's branch also reads git's version (`git/exec.rs`' `parse_version`, which `program_version` uses here): shared at the merge, and one reader survives.

   **Races.** The environment and command-line guards (1, guard 3's variables, guard 4's `-c`) hold whatever the repository's configuration becomes between a check and a call. They do not catch a hook named after the strict read (until the next opening reads it), an `insteadOf` written after the address question (the fetch then follows it, but only to a `file` path, under guards 1, 3 and 4), or an alternates file written after the check (guard 4's command-line part still holds for the fetch). **The boundary is that no sandboxed agent can write the repository's configuration:** a Strands Box worktree agent's grant keeps `config` read only; a Docker worktree agent's copy is in its VM; a sandboxed folder agent over a registered repository's git folder is refused by (5), fix 70's checks. A Strands Box worktree agent CAN write `objects/info/alternates` (its grant writes `objects`): guard 4's command-line part covers the fetch; the grant's narrowing is small-fixes item 72.

   **Run by the coordinator** (`.superpowers/roadmap/recordings/sbx/W1-canaries-local-2026-12-08.md`, 2026-12-08, no sbx: a plain local repository standing in for the sandbox, git's own `git-upload-pack` as the `--upload-pack` words, under `env -i`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null` and a home of its own, on Apple git 2.54.0 and git 2.56.1, each canary a `touch` of a new file; "Same results on both gits"), as recorded:
   - `url.ssh://…insteadOf <URL>` + `core.sshCommand` canary: unguarded "fetch rc 128, canary RAN"; guarded "`ls-remote --get-url` no longer answers the URL; fetch with `GIT_ALLOW_PROTOCOL=file` rc 128, canary did not run".
   - `objects/info/alternates` + `core.alternateRefsCommand` canary: unguarded "fetch rc 0, canary RAN"; guarded "`-c core.alternateRefsCommand=` (empty): rc 0, canary did not run".
   - `hook.canary.event=reference-transaction` (a hook by name), with `core.hooksPath=/dev/null`: unguarded "fetch rc 0, canary RAN (both gits)"; guarded "`-c hook.canary.enabled=false`: rc 0, canary did not run".
   - A promisor remote (`extensions.partialClone`, `remote.evil.uploadpack` canary), lazy fetch by `cat-file -e <missing>`: unguarded "rc 1, canary RAN"; guarded "`GIT_NO_LAZY_FETCH=1`: rc 1, canary did not run".
   - A hook named `a=b`: "Positive control (no switch): the canary RAN. `-c 'hook.a=b.enabled=false'`: the canary RAN (git reads the key up to the first `=`). `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0='hook.a=b.enabled' GIT_CONFIG_VALUE_0=false`: the canary did not run."
   - "Positive control: a plain fetch with `--upload-pack=git-upload-pack <path>` rc 0 on both gits."

   **Not run:** sbx's stored words given on the command line, and `--no-input` inside them (the batch, Decision 22 (4)); `ext::`; all the guards together on one real fetch; a configuration in the person's global file (the runs shut it out with `GIT_CONFIG_GLOBAL=/dev/null`, while the daemon's fetch reads the person's `HOME`; guards 1 to 4 do not depend on which file holds a setting, and the strict read reads the global file too). The batch runs the same canaries against both real gits before Task 9 is built.

   **Every configuration named as able to run a command during these calls, and the guard that stops it:**

   | Configuration | What it would run | Stopped by |
   |---|---|---|
   | `url.<base>.insteadOf` turning `/sandbox/N` into `ssh://…`, with `core.sshCommand` (or an inherited `GIT_SSH_COMMAND`) | the ssh command | 1 (`GIT_ALLOW_PROTOCOL=file`) and 2 (the address question) |
   | `insteadOf` to `ext::<command>`, with `protocol.ext.allow=always` | the `ext::` command | 1 (it overrides every `protocol.*.allow`) and 2 |
   | `remote.<x>.uploadpack` (`remote.sandbox-N.uploadpack` rewritten) | the stored command | the daemon's own `--upload-pack` words and URL: no remote's name is fetched, so no `remote.*` key is read for the fetch |
   | `uploadpack.*` | nothing here: read by the upload-pack inside the VM, from the clone's configuration | not on this computer |
   | `core.alternateRefsCommand` with `objects/info/alternates` | the command, in the fetch's negotiation | 4 (`-c core.alternateRefsCommand=` on every call, and the fetch refused while the file is there) |
   | a hook defined by name (`hook.<name>.event`, `hook.<name>.command`), on `reference-transaction` or any other event | the hook, at the fetch's ref write, the move, the branch's making and deletion, the refs' deletion | 3 (each name off through `GIT_CONFIG_*`; every event off by `-c`; `core.hooksPath=/dev/null`) |
   | a promisor remote (`extensions.partialClone`, `remote.<x>.promisor`) and its own `uploadpack` or transport | the remote's command, at a lazy fetch of a missing object | 1 (`GIT_NO_LAZY_FETCH=1`, and only `file` allowed) |
   | `fetch.prune`, `remote.<x>.prune` | nothing; refs under the refspec's destination would be deleted | `--no-prune` |
   | `fetch.recurseSubmodules`, `submodule.*` | a submodule's fetch | `--no-recurse-submodules` |
| `submodule.recurse`, `submodule.propagateBranches` | the porcelain branch command making the branch in each active submodule through a child git in the submodule's git folder, whose hooks by name are the submodule's (by git's `builtin/branch.c`, the setting is or-ed with the option) | row 7 makes the branch with a create-only `update-ref`, which never recurses (decision 237) |
| `maintenance.auto`, `gc.auto`, `maintenance.<task>.*`, `gc.*` | `git maintenance run --auto` or `gc --auto`, started by git after the fetch or a ref write, running past the call (and the repository's lock) | the isolated settings on every call (`gc.auto=0`, `maintenance.auto=false`) and `--no-auto-maintenance` on the fetch (decision 234) |

   *Cost:* a person whose repository uses alternates, or a folder agent over a registered repository's git folder, cannot use that combination with Docker Sandboxes, said by a sentence (the folder agent's refusal is fix 70's, for every tool; one registered repository with source control that git cannot read refuses every sandboxed folder agent until it reads again or its source control is turned off, as `COULD_NOT_CHECK` tells the person); on git 2.36 to 2.44 no Docker worktree agent is made and no way back runs (said); every sequence of steps asks git's version and the hook names first (two more git calls); and a refused opening at a take-back or a removal (git changed, or the configuration broke, between the making and the take-back or close) leaves things the person is never told of, logged by agent id only: `take_back_unsaved` leaves `agent/<name>` at its base commit, and `remove_sandbox` and the sweep leave `refs/sandboxes/N/*` and then forget the file, so nothing deletes those refs later; they stay until deleted by hand (decision 237).

### Every git call in a person's repository (Decision 23)

Each row runs through `HostGit`, whose every command carries guard 1 (`GIT_ALLOW_PROTOCOL=file`, `GIT_NO_LAZY_FETCH=1`), guard 3 (the hook names read strictly at the opening, off through `GIT_CONFIG_*`; every event off; `core.hooksPath=/dev/null`) and guard 4's command-line part (`-c core.alternateRefsCommand=`), on top of the isolated git's arguments (`ISOLATED_CONFIG`, `gc.auto=0` and `maintenance.auto=false` among them, so no call starts automatic maintenance; decision 234). "Isolated" is the daemon's isolated git's environment (the daemon's, less `UNWANTED_ENV` and the inherited numbered variables, plus the isolated git's own settings); "sbx's" is exactly `SbxEnv::call_env(&[])`, `GIT_OWN_ENV` and the guards' variables (`set_sandbox_env`). A refused opening (`Unguarded`) is said with its LINE where the row says "said".

| # | The call (task, `HostGit` method) | git's words after the guards | Environment | Guards | When the opening is refused, or the call fails |
|---|---|---|---|---|---|
| 1 | Every opening (`HostGit::open`): git's version | `--version`, in `/` (no repository and no configuration is read), `main`'s `program_version()` | the daemon's (`git_command`) | none needed | unreadable or below 2.45: `Unguarded::GitTooOld` |
| 2 | Every opening: the hook names | `config -z --name-only --get-regexp ^hook\.` | the opening's | 1, 4; 3 by event and `core.hooksPath` (it is the read) | fails, times out or is cut: `Unguarded::ConfigUnread` |
| 3 | The lock's key (Task 1, `git_folder` via `RepoLocks::git_folder_of`) | `rev-parse --path-format=absolute --git-common-dir` | isolated | 1, 3, 4 | the path is its own key, not kept (Decision 1) |
| 4 | The branch's name (Task 3, `valid_branch_name`) | main's checks of `is_valid_branch_name`, then `check-ref-format --branch <name>` | isolated | 1, 3, 4 | the making is refused before anything is made: `sandbox_setup_failed`, `Docker Sandboxes could not set up this agent: LINE.` (the guard's LINE); a name git refuses is `invalid_branch`, as B4 answers it |
| 5 | The base commit (Task 3, `commit_of`) | `rev-parse --verify --end-of-options <rev>^{commit}` | isolated | 1, 3, 4 | as row 4; a name that is no commit is `branch_not_found`, as B4 answers it |
| 6 | A local branch's commit (Tasks 3, 6, 9, `branch_commit`) | `for-each-ref --format=%(objectname) %(refname) refs/heads/<branch>` | isolated (Task 3); sbx's (Tasks 6, 9) | 1, 3, 4 | Task 3: as row 4; Task 6: the making refused with the guard's LINE; Task 9: not copied, said |
| 7 | The branch made (Task 3, `create_branch`) | `update-ref refs/heads/<branch> <commit> ""` (create only; plumbing, which never recurses into submodules, where the porcelain branch command can from configuration: decision 237) | isolated | 1, 3, 4 | as row 4; a taken name is found first by row 6 (`branch_exists`); a non-zero exit is `GitError::Failed`; nothing is made |
| 8 | The branch taken back (Task 3, `delete_branch_at`) | `update-ref -d refs/heads/<branch> <commit>` | isolated | 1, 3, 4 | the branch stays at its base commit, logged by agent id, as a failed B4 take-back is |
| 9 | The identity (Task 6, `identity`) | `rev-parse --git-dir`; `config --get user.name`; `config --get user.email` | sbx's | 1, 3, 4 | the opening refused: the making refused with the guard's LINE; a failed read after it: the defaults (`Identity::or_default`) |
| 10 | The git folder's alternates (Tasks 6, 9, `borrows_objects`) | `rev-parse --path-format=absolute --git-common-dir`, then whether `objects/info/alternates` is there (no git) | sbx's | 1, 3, 4 | at the making: refused, `this repository borrows another repository's objects`; on the way back: not copied, said |
| 11 | The address question (Task 9, `sandbox_address`) | `ls-remote --upload-pack=<words> --get-url /sandbox/N` | sbx's | 1, 3, 4; it is guard 2 | not copied, said (`… rewrites the sandbox's address`, or the guard's LINE) |
| 12 | The fetch (Task 9, `fetch_sandbox_branch`) | `fetch --no-tags --no-recurse-submodules --no-prune --no-write-fetch-head --no-auto-maintenance --upload-pack=<words> /sandbox/N +refs/heads/<branch>:refs/sandboxes/N/<branch>` | sbx's | 1, 3, 4; after 2 and 4's refusal | not copied, said (git's last line, masked) |
| 13 | A fetched ref's commit (Tasks 9, 10, `ref_commit`) | `for-each-ref --format=%(objectname) %(refname) refs/sandboxes/N/<branch>` | sbx's | 1, 3, 4 | Task 9: not copied, said; Task 10: `CANNOT_ASK` |
| 14 | Whether a worktree has the branch (Task 9, `branch_checked_out`) | `worktree list --porcelain -z` | sbx's | 1, 3, 4 | not moved: `Left`, said |
| 15 | The move (Task 9, `move_branch`) | `update-ref -m "smithagents: the sandbox's commits" refs/heads/<branch> <new> <old>` | sbx's | 1, 3, 4 | not moved, said (`Left` when it was refused) |
| 16 | Whether the sandbox's head is on the branch (Task 10, `is_on_branch`) | `rev-parse --verify --quiet --end-of-options` of the branch's tip and of the commit; `merge-base --is-ancestor <commit> <tip>` | sbx's | 1, 3, 4 | `CANNOT_ASK` |
| 17 | The refs' deletion (Tasks 6, 10, `delete_refs_under`) | `for-each-ref --format=%(refname) refs/sandboxes/N/`, then `update-ref -d <ref>` for each | sbx's | 1, 3, 4 | after `rm` answered 0: the refs stay (they hold only the sandbox's commits), logged by agent id; the file is forgotten as before |
| 18 | Automatic maintenance git would start after a call (none runs: switched off) | `maintenance run --auto` or `gc --auto`, which git starts itself after a fetch or a ref write and which could outlive the repository's lock | the call's | the isolated settings on every call (`-c gc.auto=0`, `-c maintenance.auto=false`) and `--no-auto-maintenance` on the fetch (row 12) | nothing runs, so nothing fails |

Not in the table, because the daemon's git does not run them in a person's repository: what sbx itself runs (its remote's writing at a start, a stop and `rm`; its clone at `create`); git inside the sandbox (`sbx exec … git`, on the clone's own configuration in its VM); B4's own calls, which this plan does not change (`create_agent_at`'s worktree, `discard_unsaved`); small fix 70's reads of each registered repository's folders (`git::common_dir`, `git::git_dir`, `git::hooks_dir` and its `.git` file, guard 5's checks on `main`; not this plan's); and the tests' and `fake-sbx`'s own git.

### Where the design is wrong (the runs and the code hold)

1. **(a) The remote comes and goes with the sandbox** (R-S8): sbx adds `sandbox-N` at every start and removes it at every stop and `rm`, deleting `refs/remotes/sandbox-N/*`; `refs/sandboxes/N/*` stays. The design's sentences name `sandbox-NAME/…`; they name `refs/sandboxes/NAME/…` here, and the daemon removes `refs/sandboxes/N/` (Decision 3). For the same reason `held_commits` says "until the agent is closed" where the design says "until the sandbox is removed": the refs stay after `rm` until the daemon deletes them, at the close. A person's `git fetch --all` does not fail on a stopped sandbox; the design's "[documented]" guide line is wrong and is not written.
2. **(b) TERM to the `sbx exec` client does not reach the program inside** (R-S3); the design's "the after-steps, whose `sbx stop` stops the VM" runs the fetch and the record while the program may still write. `sbx stop` comes first (Decision 2).
3. **(c) Custom secrets** (R-S10): sbx does not export NAME to `exec`, so the daemon passes `-e NAME=<placeholder>` with a placeholder it shapes; `--header` is not passed (R-S10 ran without it); `secret rm` prints part of the value; a removal of nothing exits 0 (the design says it fails). Decision 6.
4. **(d) No git identity inside** (R-S8): the design is silent; Decision 4.
5. **(e) The clone borrows this computer's objects** through `alternates`: Decision 8.
6. **(f) sbx forwards the client's SSH agent at creation** (R-S9): no call carries `SSH_AUTH_SOCK` (the design's allowlist already leaves it out); the fetch's git, which runs sbx's `uploadpack` command, has it removed too. The design's call 17 warning of "a fixed SSH agent socket" has nothing to warn of and is not built.
7. **(g) A create takes every CPU and half the memory unless told** (R-S2): Decision 5.
8. **(h) An exec on a stopped sandbox starts it and says so on stderr; an idle sandbox once stopped by itself** (R-S2): every turn starts its sandbox (`run -d`), the sorter drops `✓ sandbox N — started`, and a fetch that fails right after a turn that ended by itself starts the sandbox once and fetches again.
9. **A create leaves the sandbox running** (R-S2); the design's "[documented]" "stops by itself when no session holds it" is wrong for 0.55.0. `prepare` stops it after the clone's set-up (call 7: running only during a turn and its after-steps).
10. **The design's fetch (`git fetch sandbox-<n>`) follows tags and brings every branch of the clone**: a tag the agent makes inside would land in this computer's `refs/tags`. The daemon fetches the agent's branch alone with `--no-tags` (Decision 3).
11. **The program check is not the binding's in the code**: five places ask `runnable` for any non-container agent, so a Docker agent would need Claude Code on this computer (Decision 10).
12. **The close cannot ask through `remove`**, which runs after the row is closed and only logs (Decision 13).
13. **The design's sweep reads `sbx ls --json`**, whose successful answer no run has shown; the sweep reads the daemon's own files (Decision 16).
14. **"Last fetch" in `sandbox_json`** would need the adapter to write the store, or a seam change and a migration; it is the adapter's file, with a crash rule the design does not have (Decision 3).
15. **The design's `exec` and `secret` lines lack `--no-input`**; every call carries it.

### The owner's calls this plan builds in

- 2. A Docker Sandboxes agent on a repository with source control is `isolation: "worktree"`, its working copy in the sandbox, told apart by `works_on_host()` (Tasks 3, 4, 10). *Cost if wrong:* a fourth isolation value, and every rule of the shape table read again.
- 3. Docker Sandboxes clones the host repository (`--clone`) and mounts a folder agent's folder (Task 6). *Cost if wrong:* a mountless sandbox would need a push credential inside and lose unpushed work.
- 7. One sandbox per agent, running only during a turn and its after-steps (Tasks 6, 7, 9). *Cost if wrong:* about 2 s to start the VM before each turn; kept running, it holds memory between turns.
- 8. Nothing is pushed from a sandbox; the branch is moved to the sandbox's head after each turn, even when not a fast-forward, unless it moved here or is checked out here; closing refuses while the sandbox holds what this computer lacks (Tasks 9, 10). *Cost if wrong:* until A3, the owner pushes a sandboxed agent's branch by hand.
- 10. sbx keeps the key during a turn only, set before and removed after, scoped to the agent's sandbox (Tasks 7, 9), removed on the daemon-stopping path too, before the sandbox's stop, while it still runs. *Residual:* a daemon killed outright, or a removal its stop bound cuts, leaves the key scoped to that sandbox until the next start's sweep (Decision 2); a removal is trusted only once the coordinator's batch shows it (Decision 22). *Cost if wrong:* Docker Sandboxes ruled out for keys.
- 11 and 25. An API key only; no subscription sign-in for Docker Sandboxes (plan 2's narrowed sign-in, reused). *Cost if wrong:* an owner who signs in only with the subscription cannot use Docker Sandboxes until R-S7.
- 12. SmithAgents never runs `sbx policy init`, `login`, `settings`, a global `secret`, `secret ls`, `reset` or `prune` (every task; Review Focus 1). *Cost if wrong:* one more step for the person, once per machine.
- 13. Docker Sandboxes' per-turn rows are differences of its running totals (Task 8). *Cost if wrong:* no exact per-turn network log exists in the tool.
- 19. The minimum is `0.55.0`, the version of the real runs (Task 12). *Cost if wrong:* an older sbx that works is refused as too old.
- 23. The turn's `exec` takes `-w` the repository's path (worktree) or the folder (Task 7). *Cost if wrong:* every turn starts a new session.
- 26. Inject routes go through `set-custom` now that R-S10 is made; a refusal gives the turn nothing for that route and never refuses it (Task 7). *Cost if wrong:* an agent that needs a token for a host gets none and says so; nothing leaks.
- 27. The worktree agent's branch is made here at creation, at the base commit, with B4's rule for a taken name; the clone switches to it (Tasks 3, 6). *Cost if wrong:* none in safety.
- 28. A folder agent works in place; a linked worktree (`.git` a file) is refused `sandbox_folder_refused` (Task 6). *Cost if wrong:* such an agent can write the repository's hooks and config, as a folder agent without a sandbox can.
- 29. A Docker worktree agent takes no folder claim; one lock per repository covers its writers (Tasks 1, 6, 9, 10). *Cost if wrong:* a VM's start holds that repository's other writers for seconds.

### Files shared with other branches (each named in the task that touches it)

`feat/hosts-through-plugins` (A3 plans 2a to 4), as at `73b48ff4`: plan 2b's clone is on the branch (`Inner::cloning`, `add_clone`, `begin_clone`, `register_clone`, `take_back_clone` in `repo_coord.rs`, `clone_templates_dir` in `paths.rs`, `remove_clone_templates` in `main.rs`), and it changes `daemon_process.rs` (two tests), `core/agent.rs`, `core/lib.rs`, `service/error.rs`, `hosts.rs` and the API; its `git/exec.rs` also removes the inherited git token in `git_command` and adds `HooksOff::read_strictly`, `read_strictly_outside` and `strict`. It adds a repository by cloning; it does not touch `service/agents.rs`' agent creation. The merges stay mechanical.

- `crates/server/src/repo_coord.rs` (Task 1): a field of `Inner`, its line in `new`, and two methods. Plan 2b Task 5 adds `Inner::cloning` beside it and edits `add_repo` and `set_source_control`, which this plan does not touch: adjacent lines in `Inner` and `new`, a mechanical merge.
- `crates/server/src/git/mod.rs` (Task 1): `mod sandbox;` and `pub use sandbox::*;` in name order; the branch adds `credential` and `clone` lines: mechanical.
- `crates/server/src/lib.rs` (Task 1): `pub mod repo_lock;`: mechanical.
- `crates/server/src/paths.rs` (Task 3): `sandboxes_dir`, `sandbox_agent_dir`; plan 2b Task 5 adds `clone_templates_dir`: mechanical.
- `crates/server/src/engine/container.rs`: read only (`Identity`, Task 6); the branch edits other items of it.
- `crates/server/src/child_env.rs`: read only (`set_sandbox_env`, `GroupKiller`).
- `crates/server/src/service/containers.rs`: read only (`refuse`, `ContainerCode::UndeliveredWork`, Task 4).
- `crates/server/src/git/exec.rs` (Tasks 1, 9, 10): shared with `feat/hosts-through-plugins`, which changes it; read only here (decision 234). `HostGit` is built in this plan's own `git/sandbox.rs` over these `pub(super)` items of it, which A3's merge must keep or move with `HostGit`: `isolated_command` (with `ISOLATED_CONFIG`, `UNWANTED_ENV`, `INHERITED_CONFIG_PREFIXES` and `configured_hooks_off` inside it), `run`, `Ran`, `OUTPUT_MAX`, `program_version` (over `parse_version`) and `Version`, and `local_timeout` (`pub(crate)`); and `git/worktree.rs`' `HOOK_KEYS` and `HOOK_KEYS_PATTERN`, read only too. A change of those on the branch reaches the guards: the merge reads Decision 23's table again. Two of them meet A3's at the merge. **Git's version:** `program_version` over `parse_version`, which A3's branch calls as `main` has it (no second reader at `73b48ff4`); should one appear, one survives, and an unreadable version still refuses (Decision 23). **The strict hook-name reader** (decision 237): A3's branch has `HooksOff::read_strictly` and `HooksOff::read_strictly_outside` (`git/exec.rs`, over `HooksOff::strict`, which reads with `hook_names`: lossy UTF-8, no check of a cut answer). One reader survives the merge, whichever branch merges second, returning every name as bytes and refusing any exit but 0 and 1, a spawn or time-out error and an answer of `OUTPUT_MAX` bytes or more (`HostGit::open`'s contract, Task 1). `HostGit` passes every name it returns through `GIT_CONFIG_*` and refuses none for its bytes; A3's `HooksOff::strict` keeps refusing (`NotSafe`) a name `is_hook_name` rejects, since its callers (`git/clone.rs`) switch hooks off by `-c`, which cannot hold `a=b`. Both branches' tests survive the merge unchanged; Task 1's holds a name with a byte that is not UTF-8.
- `crates/smithagentsd/src/main.rs`, `remote_ops.rs`, `crates/smithagentsd/tests/daemon_process.rs` (Task 12): the flag, the adapter's registration, two canary tests; the `KEPT` list is not touched. Plan 2b adds one line after `RepoCoordinator::new` and tests of its own: mechanical.
- `crates/server/tests/plugin_e2e.rs` (Task 12): `"docker-sandboxes"` in the ids list and its in-process arm, as plan 2 added `"strands-box"`: separate hunks.
- `crates/server/src/plugins/mod.rs` (Task 12): the re-export of `DOCKER_SANDBOXES_PLUGIN_ID`; the branch adds two lines of its own: mechanical. `plugins/manager.rs`, which the branch rewrites in part (`add_notes`), is not touched by this plan.
- `crates/server/src/service/agents.rs` (Tasks 1, 2, 3, 4) is not changed by the branch today; it is B4's worktree creation path (Task 1), the program check (Task 2), `Placed` (Task 3) and the close (Task 4), named in each task.

The B4 plan 3 draft (`feat/isolation-in-the-app`, `drafts/2026-12-08-isolation-in-the-app.md`) builds beside it too:

- `crates/server/src/service/mod.rs` (Task 9 adds `AFTER_TURN_WHEN_STOPPING` to `pub use sandboxes::{…}`; the draft re-exports two sentences): separate names in the same lists, mechanical.
- `crates/server/src/service/containers.rs`: read only here (`refuse`, `ContainerCode::UndeliveredWork`); the draft adds `ContainerCode::ImageBuilding`: no conflict.

## Review Focus

1. **No sbx call carries more than sbx's environment, and none changes sbx's global state.** Every call begins `--no-input`, carries `SBX_ENV_ALLOWLIST`, `SBX_NO_TELEMETRY=1` and, for a turn only, its plain routes; never `SSH_AUTH_SOCK` (also not the fetch's git, which runs sbx's `uploadpack`; that upload-pack also receives what git passes its program, the guards' variables among them, so the repository's hook names may reach it in `GIT_CONFIG_KEY_<n>`: not secrets, and the switches only turn things off; decision 234); no value on a command line (stdin only); `secret ls`, `login`, `logout`, `reset`, `prune`, `settings`, `policy init|reset|allow|deny` never run; `secret rm`'s stdout never read (Task 5: `every_sbx_call_carries_only_sbx_s_environment`; Task 11: `a_whole_agent_life_runs_only_the_calls_it_names`).
2. **A stopped turn never meets a program that still runs.** `sbx stop` comes before the fetch and the record when the turn did not end by itself; `fake-sbx`'s exec that ignores TERM, as R-S3's did, is gone before the fetch runs (Task 9: `a_stopped_turn_stops_the_sandbox_before_its_fetch_and_record`; Task 11: `a_turn_given_up_on_ends_the_program_inside_before_the_way_back`).
3. **The branch moves only from where the daemon left it, and nothing else of the person's repository changes.** Moved even when not a fast-forward when this computer's branch is where the daemon left it and no folder has it checked out; left alone with the sentence otherwise; no tag and no other branch of the clone arrives; the crash rule keeps a half-done move movable (Task 9: `the_branch_moves_from_where_the_daemon_left_it_only`, `a_tag_made_in_the_sandbox_never_reaches_this_computer`, `a_move_cut_after_update_ref_is_still_where_the_daemon_left_it`).
4. **One repository's VM start holds no other repository's agents, and no wait outlives the daemon's stop.** With repository A's lock held, an agent of repository B is made; one of A waits; the lock order never deadlocks with the creation lock; a waiting making is refused when the daemon stops; the stopping path never waits for a lock and its key removal ends inside the grace (Task 1: `a_held_repository_lock_holds_only_that_repository_s_creation`, `a_sandboxed_making_waiting_for_its_repository_is_refused_when_the_daemon_stops`; Task 9: `while_the_daemon_stops_a_held_lock_skips_the_stop_and_never_the_key`, `while_the_daemon_stops_a_hung_removal_is_cut_inside_the_grace`).
5. **A close never loses work silently.** 409 `undelivered_work` for uncommitted changes, for commits this computer lacks, and when the sandbox cannot be asked; the sandbox it started is stopped again; `discard_undelivered` closes, removes the sandbox and then `refs/sandboxes/N/` (Task 10: `a_close_asks_the_sandbox_and_stops_it_again`; Task 11: `closing_with_undelivered_work_is_refused_until_discarded`).
6. **Every git call in a person's repository runs with its guards, and a guard that cannot be made refuses the step.** Every row of "Every git call in a person's repository" goes through `HostGit`; no shared `git::` helper runs there; each guard has a test whose canary runs with the test's own plain git and not through the daemon's, and the floor has one that runs a git saying it is older (Task 1: `an_older_git_or_one_that_does_not_say_its_version_gives_no_host_git`; Task 3: `a_docker_worktree_agent_over_an_unreadable_configuration_is_refused_and_nothing_is_made`; Task 10: `a_git_without_its_guards_cannot_be_asked`; Task 9: `the_fetch_runs_no_transport_but_file_and_no_lazy_fetch`, `the_fetch_never_runs_an_alternate_refs_command`, `the_fetch_never_starts_automatic_maintenance`, `a_hook_by_name_is_off_by_its_name_on_every_git_here` (every git of `programs_to_test()`), `a_hook_by_name_never_runs_whatever_its_name`, `a_rewritten_sandbox_address_is_never_fetched`, `a_repository_that_borrows_objects_is_never_fetched`, `an_unreadable_configuration_stops_the_way_back`; Task 3, guard 5 for the Docker kind, fix 70's checks: `a_docker_folder_agent_over_a_registered_repository_s_git_folder_is_refused`, `a_docker_worktree_agent_is_refused_while_a_sandboxed_folder_agent_holds_its_git_folder`).

## For later plans

Read by the planner of plan 4 and the coordinator; this plan builds none of it.

- **Plan 4 (the app and the guides)** says, in `docs/sandboxes.md` and beside the controls:
  - A Docker Sandboxes worktree agent works in its sandbox's own copy of the repository; its branch `agent/<name>` is made on this computer when the agent is made, and after each turn the sandbox's commits are put on it, even after an amend or a rebase, unless the branch moved here or is checked out here; then the agent says so and the commits wait under `refs/sandboxes/NAME/BRANCH` until the agent is closed.
  - Closing such an agent asks the sandbox first and refuses while it holds uncommitted changes or commits this computer lacks on the agent's branch (commits on other branches inside the sandbox, and stashes, are not asked about); "discard" closes it anyway and removes `refs/sandboxes/NAME/`.
  - Each turn gives sbx the agent's Anthropic key: what "sbx" is, and what "the key" is, before the sentence below says what is left of it.
  - The key, word for word (decision 253): "SmithAgents asks sbx to remove the key after each turn and sbx then stops using it; sbx's own list keeps the key's name, also after the sandbox is removed; SmithAgents cannot clear that entry or tell whether sbx keeps a value under it." `docs/sandboxes.md` already holds it, in its "Docker Sandboxes" part; plan 4 extends that part and keeps the sentence.
  - A sandboxed agent commits as the repository's `user.name` and `user.email` (else the person's global ones) when it was made.
  - Each sandbox has at most 4 CPUs and 8 GiB of memory, and never more than this computer's CPUs or half its memory.
  - The objects rule of Decision 8, word for word.
  - sbx adds a `sandbox-NAME` remote to the repository's `.git/config` while the sandbox runs and removes it when it stops.
  - Inject routes: `bearer`, `token` and a named header are given as a placeholder the agent passes; `basic_auth` is not given (`Unplaced::Header`: `Docker Sandboxes cannot place the header of NAME, NAME: change each route's header to bearer, token or a named header.`); a route named one of sbx's own names is not given (`Unplaced::ToolsOwnName`: `Docker Sandboxes sets NAME, NAME itself, so a route of that name is not given: rename the variable.`); "not yet tried with a real host" until R-S1.
  - "could not be checked" for a signed-out machine with a running sbx daemon, or one with no network preset, until R-S5b.
- **The coordinator's batch** (Decision 22; before Tasks 7 to 10 are built, ending in one sandbox's removal, on the owner's word): a key's removal by `secret rm anthropic --sandbox N -f` on a running and on a stopped sandbox, read through `sbx inspect`'s `auth_mode`; `policy log N --json --limit 0`'s top-level shape, by the plan's exact call (a blocked entry's shape may stay unseen: Task 8 reads it tolerantly); whether sbx honours a held `.git/config.lock` at a start and at a stop, and each `secret rm`'s duration; the stored `remote.sandbox-N.uploadpack`'s exact words, and then, while the sandbox runs and after a commit made inside (`sbx exec … git commit --allow-empty`), the fetch with those words as `--upload-pack` and the URL `/sandbox/N` under `env -i` with sbx's environment, plain and then with Decision 23's guards, with `--no-input` inside the words tried; Decision 23's canaries on both gits (2.54 and 2.56); printing only exit codes, whether the ref arrived and whether each canary ran. Then, as free runs: `sbx ls --json` signed in; `stop` of a stopped sandbox, `run -d` of a running one, `rm --force` of a name that is gone; `set-custom` with two `--host`; `secret rm anthropic --sandbox N -f`'s order of words; `secret rm` against a stopped sandbox; whether `exec` passes the program's exit status (127) through; `diagnose --format json`'s exit with every check passing; `policy log N --json --limit 0`'s top-level shape (allowed and blocked). R-S5b, R-S1, R-S6 and R-S7 stay the owner's.
- **Later:** Settings for the sandbox's CPU and memory caps; Feedback's worktrees under the repository lock; sharing one runner between the two adapters; an invented value set under the key's name before each removal (`secret set` with a value of no worth), so that sbx's kept entry holds nothing of the person's, once `secret set` on a stopped sandbox is shown to work (decision 253's option, fix list).

---

## Tasks

Tasks 1 to 4 change what every sandbox tool shares and are built against the test adapter (`FakeSandbox`), registered under the `docker_sandboxes` kind where a task needs Docker's rules. Tasks 5 to 10 build Docker Sandboxes' pieces as public items of `sandbox::docker_sandboxes`, each tested against `fake-sbx` in the new integration target `crates/server/tests/docker_sandbox.rs`. Task 11 makes them the adapter and runs whole agents through the service; Task 12 gives it to the daemon. Nothing is reachable from the built daemon before Task 12.

**Tasks 1 to 6 do not wait for the batch; they are built in order, one at a time. Tasks 7 to 10 are built only after the coordinator's batch (Decision 22) has shown a key's removal through `sbx inspect`, `policy log N --json --limit 0`'s shape, what sbx does with a held `config.lock`, and the fetch with sbx's stored words with Decision 23's guards and canaries on both gits; where the batch differs from what a task says, the coordinator rules the task again before it is built.** Tasks 11 and 12 follow Task 10.

The tests need git 2.45 or later on the machine that runs them (Decision 23: below it `HostGit` refuses); both gits here (2.54 and 2.56) are.

The tests name harness helpers (`Sx::docker`, `Sx::create_worktree_agent`, `Sx::send`, `Sx::until_idle`, `Sx::close`, `Sx::is_open`, `Sx::failure_text`; `T::…` and `Dx::…` in `docker_sandbox.rs`). Each one `main` lacks is added in the task that first uses it, as a thin wrapper over what the file already has (`Sx::with` and `SxSetup`, `Sx::make`, `Sx::messages_of`, `Sx::state_of`, `Sx::records_of`, `refusal_of`; `box_sandbox.rs`' `Bx` for `Dx`); `ServiceError::status_and_code` gives `(StatusCode, &str)`. Only `FakeSbx` and `FakeSbxCall` go in `tools/test-support`.

### Task 1: One lock per repository, taken by B4's worktree creation before the creation lock

Decisions 1 and 23 (question 1; the guarded git every later task uses). **This task touches B4's worktree creation, `repo_coord` and git.** Shared files: `crates/server/src/repo_coord.rs`, `crates/server/src/git/mod.rs`, `crates/server/src/lib.rs` (mechanical merges with `feat/hosts-through-plugins`); `crates/server/src/service/agents.rs` (B4's creation path; not changed by that branch); `crates/server/src/git/exec.rs`, read only (shared with `feat/hosts-through-plugins`, which changes it: `HostGit` is built over its `isolated_command`, `run`, `OUTPUT_MAX`, `local_timeout`, `program_version` and `Version`, so the merge reads Decision 23's table again).

**Files:**
- Create: `crates/server/src/repo_lock.rs` (`RepoLocks`, `RepoGuard`; unit tests)
- Create: `crates/server/src/git/sandbox.rs` (`HostGit`, `Unguarded`, `GIT_OWN_ENV`, `GUARDS_FROM`, `guards_hold_on`; its tests in `crates/server/src/git/tests.rs`' style, in the file's own `#[cfg(test)] mod tests`)
- Read only: `crates/server/src/git/exec.rs`, `crates/server/src/git/worktree.rs` (`HOOK_KEYS`, `HOOK_KEYS_PATTERN`), `crates/server/src/child_env.rs` (`set_sandbox_env`)
- Modify: `crates/server/src/git/mod.rs` (`mod sandbox;` and `pub use sandbox::*;`, in name order after `repo`)
- Modify: `crates/server/src/lib.rs` (`pub mod repo_lock;`, in name order)
- Modify: `crates/server/src/repo_coord.rs` (`Inner::git_locks`, `RepoCoordinator::git_locks`, `RepoCoordinator::git_lock_of`; the lock order in `Inner`'s doc)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_at`: the repository read and its lock before `with_create_lock`)
- Modify: `crates/server/src/service/sandboxes.rs` (`make_sandboxed_agent`: the lock around `place_sandboxed_agent`; `take_back_unsaved`: the lock before the creation lock)
- Modify: `crates/server/src/service/repos.rs` (`discard_unsaved`'s doc: the caller holds the repository's lock)
- Modify: `crates/server/src/service/tests.rs` (one test)
- Modify: `crates/server/tests/sandboxed_agents.rs` (one test)

**Interfaces:**
- Consumes: `git::exec`'s `isolated_command`, `run`, `Ran`, `OUTPUT_MAX`, `local_timeout`, `program_version`, `Version` and `git::worktree`'s `HOOK_KEYS`, `HOOK_KEYS_PATTERN` (all `pub(super)`, visible from `git/sandbox.rs`), `child_env::set_sandbox_env`; `RepoCoordinator`, `Repo::is_plain`, `with_create_lock`; `TaskScope::token`, `DAEMON_STOPPING` (read only).
- Produces:
  - In `git/sandbox.rs` (Decision 23): `pub const GUARDS_FROM: (u32, u32, u32) = (2, 45, 0);` and `#[must_use] pub fn guards_hold_on(version: Option<(u32, u32, u32)>) -> bool` (a version at or after `GUARDS_FROM`). `pub const GIT_OWN_ENV: [(&str, &str); 8]`: what the isolated git sets itself, for a git given an exact environment (`GIT_TERMINAL_PROMPT=0`, `LC_ALL=C`, `LANGUAGE=C`, `GIT_EDITOR=:`, `GIT_ASKPASS=` (empty), `GCM_INTERACTIVE=never`, `GIT_LITERAL_PATHSPECS=1`, `GIT_NO_REPLACE_OBJECTS=1`). `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Unguarded { GitTooOld, ConfigUnread }` with `#[must_use] pub fn line(self) -> &'static str` (`this computer's git is older than 2.45, or did not say its version`; `the repository's git configuration could not be read`).
  - `pub struct HostGit { root: PathBuf, hooks: Vec<OsString>, env: Option<Vec<(OsString, OsString)>> }` (no `Debug`: it holds values) and `impl HostGit { pub async fn open(root: &Path, env: Option<&[(OsString, OsString)]>) -> Result<HostGit, Unguarded>; pub async fn git_folder(&self) -> Result<PathBuf, GitError>; pub(super) fn command(&self, args: &[&str]) -> tokio::process::Command }`. `open`: `program_version()`, refused `GitTooOld` unless `guards_hold_on` (a version that cannot be read, `Err` or `None`, refuses as below the floor; decision 234); then the hook names, read with `command` itself (no names yet) and `HOOK_KEYS` and `HOOK_KEYS_PATTERN`, by `run(…, local_timeout(), None, OUTPUT_MAX)`: exit 1 is none; exit 0 is each NUL-separated key `hook.<name>.<key>` (split at its last `.`; a `hook.<key>` names none), each name once in git's order, kept as bytes (`OsString`, never through `from_utf8_lossy`, never filtered by `is_hook_name`: the names travel in variables, not in `-c`); any other exit, a spawn or time-out error, or an answer of `OUTPUT_MAX` bytes or more (it may be cut) is `ConfigUnread`. `command(args)`: `isolated_command(root, ["-c", "core.alternateRefsCommand=", args…])`, then `GIT_ALLOW_PROTOCOL=file`, `GIT_NO_LAZY_FETCH=1` and, when there are names, `GIT_CONFIG_COUNT=<n>`, `GIT_CONFIG_KEY_<i>=hook.<name>.enabled`, `GIT_CONFIG_VALUE_<i>=false` set on it after `isolated_command` removed `UNWANTED_ENV` and the inherited numbered variables (with `env` `None`); with `env` `Some(e)`, `set_sandbox_env(cmd, e, then GIT_OWN_ENV, then those variables)`. `git_folder`: `rev-parse --path-format=absolute --git-common-dir`, its one line, canonicalized (`tokio::fs::canonicalize`). `# Errors`: `open`'s `Unguarded`; `git_folder`'s, a folder that is not in a git repository, or git's failure. Every later task adds the `HostGit` methods its rows of "Every git call in a person's repository" name, in the task that first calls each.
  - `#[derive(Clone, Default)] pub struct RepoLocks { inner: Arc<std::sync::Mutex<LockTable>> }` with `struct LockTable { keys: HashMap<PathBuf, PathBuf>, locks: HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>> }`.
  - `impl RepoLocks { pub fn new() -> RepoLocks; pub async fn git_folder_of(&self, repo_root: &Path) -> Option<PathBuf>; pub async fn key_of(&self, repo_root: &Path) -> PathBuf; pub async fn lock(&self, repo_root: &Path) -> RepoGuard; pub async fn lock_within(&self, repo_root: &Path, wait: Duration) -> Option<RepoGuard>; pub async fn try_lock(&self, repo_root: &Path) -> Option<RepoGuard> }`: `git_folder_of` is the repository's own git folder (`HostGit::open(repo_root, None)` then `git_folder`), looked up once per `repo_root` and kept in `keys` once read; `None` when the opening is refused or git cannot read it (nothing kept). `key_of` is `git_folder_of`, else `repo_root` itself. `lock` waits for the key's mutex (made on first use, never removed: one per repository) and holds it in the guard; `lock_within` gives up after `wait` (`None`); `try_lock` never waits for the mutex (`tokio::sync::Mutex::try_lock_owned`; the key's lookup may still run git once). The `std` mutex is never held across an await. The module doc lists who waits and how long (Decision 1's list, without its numbers' history).
  - `pub struct RepoGuard { _held: tokio::sync::OwnedMutexGuard<()> }` (no `Debug` needed; `#[must_use]`).
  - `impl RepoCoordinator { pub fn git_locks(&self) -> RepoLocks; pub(crate) async fn git_lock_of(&self, repo: &Repo) -> Option<RepoGuard> }`: `None` for a plain repository (no git runs for it), else `self.inner.git_locks.lock(&repo.path)`.
  - `Inner`'s doc: "Lock order: a repository's git lock (`git_locks`), then `repos_lock`, then `create_lock`. No git lock is taken while either of the two is held."

- [ ] **Step 1: Write the failing tests.** In `repo_lock.rs`' `mod tests` (real `git` in a `tempfile::Builder::new().tempdir_in(env!("CARGO_TARGET_TMPDIR"))` folder, with a `git(dir, args)` helper as `service/tests.rs` writes one):

```rust
#[tokio::test]
async fn a_repository_and_its_linked_worktree_share_one_key_and_others_do_not() {
    let tmp = tmp();
    let a = repo(&tmp, "alpha");
    let b = repo(&tmp, "beta");
    let linked = tmp.path().join("alpha-linked");
    git(&a, &["worktree", "add", "-b", "side", linked.to_str().unwrap()]);
    let locks = RepoLocks::new();
    let key = locks.key_of(&a).await;
    assert_eq!(key, std::fs::canonicalize(a.join(".git")).unwrap());
    assert_eq!(locks.key_of(&linked).await, key);
    assert_ne!(locks.key_of(&b).await, key);
    // A folder git cannot read is its own key.
    let plain = tmp.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    assert_eq!(locks.git_folder_of(&plain).await, None);
    assert_eq!(locks.key_of(&plain).await, plain);
}

#[tokio::test]
async fn one_repository_s_lock_waits_and_another_s_does_not() {
    let tmp = tmp();
    let (a, b) = (repo(&tmp, "alpha"), repo(&tmp, "beta"));
    let locks = RepoLocks::new();
    let held = locks.lock(&a).await;
    let other = tokio::time::timeout(Duration::from_secs(10), locks.lock(&b)).await;
    assert!(other.is_ok(), "another repository's lock waited");
    let again = tokio::time::timeout(Duration::from_millis(200), locks.lock(&a)).await;
    assert!(again.is_err(), "the held repository's lock was given twice");
    assert!(locks.try_lock(&a).await.is_none());
    assert!(locks.lock_within(&a, Duration::from_millis(200)).await.is_none());
    assert!(locks.try_lock(&b).await.is_some());
    drop(held);
    assert!(tokio::time::timeout(Duration::from_secs(10), locks.lock(&a)).await.is_ok());
}
```

In `git/sandbox.rs`' `mod tests` (real `git`, folders as above):

```rust
#[tokio::test]
async fn a_host_git_command_carries_every_guard() {
    use std::os::unix::ffi::OsStrExt;
    let tmp = tmp();
    let repo = repo(&tmp, "alpha");
    // A name `-c` cannot hold, a plain one, and one with a byte that is not UTF-8, in that order.
    let odd = |key: &[u8]| OsStr::from_bytes(key).to_owned();
    for (key, value) in [
        (OsString::from("hook.a=b.event"), "reference-transaction"), (OsString::from("hook.a=b.command"), "true"),
        (OsString::from("hook.plain.event"), "pre-commit"), (OsString::from("hook.plain.command"), "true"),
        (odd(b"hook.n\xffx.event"), "pre-commit"), (odd(b"hook.n\xffx.command"), "true"),
    ] {
        git_os(&repo, &[OsStr::new("config"), &key, OsStr::new(value)]);
    }
    // The test's own HOME and PATH, so no person's configuration is read.
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let env: Vec<(OsString, OsString)> = vec![("HOME".into(), home.into()), ("PATH".into(), std::env::var_os("PATH").unwrap_or_default())];
    let host = HostGit::open(&repo, Some(&env)).await.unwrap_or_else(|e| panic!("{e:?}"));
    let cmd = host.command(&["status"]);
    let args: Vec<&OsStr> = cmd.as_std().get_args().collect();
    let at = args.iter().position(|a| *a == "status").unwrap();
    assert_eq!(args[at - 2..at], [OsStr::new("-c"), OsStr::new("core.alternateRefsCommand=")]);
    assert!(!args.iter().any(|a| a.as_bytes().windows(3).any(|w| w == b"a=b") || a.as_bytes().contains(&0xff)), "a hook's name went into -c");
    let env: HashMap<&OsStr, Option<&OsStr>> = cmd.as_std().get_envs().collect();
    let set = |k: &str| env.get(OsStr::new(k)).copied().flatten();
    assert_eq!(set("GIT_ALLOW_PROTOCOL"), Some(OsStr::new("file")));
    assert_eq!(set("GIT_NO_LAZY_FETCH"), Some(OsStr::new("1")));
    let count: usize = set("GIT_CONFIG_COUNT").and_then(OsStr::to_str).and_then(|c| c.parse().ok()).expect("GIT_CONFIG_COUNT");
    let keys: Vec<&OsStr> = (0..count).map(|i| set(&format!("GIT_CONFIG_KEY_{i}")).expect("a key for every number")).collect();
    assert!((0..count).all(|i| set(&format!("GIT_CONFIG_VALUE_{i}")) == Some(OsStr::new("false"))), "a value is not false");
    // Containment, in the configuration's order: the command line's event switches are listed too (Decision 23 (3)).
    let ours = [OsStr::new("hook.a=b.enabled"), OsStr::new("hook.plain.enabled"), OsStr::from_bytes(b"hook.n\xffx.enabled")];
    let at: Vec<usize> = ours.iter().map(|k| keys.iter().position(|x| x == k).unwrap_or_else(|| panic!("{k:?} is not switched off"))).collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "the names are not in the configuration's order");
}

#[tokio::test]
async fn a_configuration_that_cannot_be_read_gives_no_host_git() {
    let tmp = tmp();
    let repo = repo(&tmp, "alpha");
    let config = repo.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[hook \"broken\"\n");
    std::fs::write(&config, text).unwrap();
    assert_eq!(HostGit::open(&repo, None).await.err(), Some(Unguarded::ConfigUnread));
}

#[test]
fn the_guards_hold_from_git_2_45() {
    assert!(!guards_hold_on(Some((2, 44, 9))));
    assert!(guards_hold_on(Some((2, 45, 0))));
    assert!(guards_hold_on(Some((2, 56, 1))));
    assert!(!guards_hold_on(None));
}

#[tokio::test]
async fn an_older_git_or_one_that_does_not_say_its_version_gives_no_host_git() {
    let tmp = tmp();
    let repo = repo(&tmp, "alpha");
    for said in ["git version 2.44.9", "git version unknown"] {
        let stand_in = git_that_says(&tmp, said);
        assert_eq!(with_git_program(stand_in, HostGit::open(&repo, None)).await.err(), Some(Unguarded::GitTooOld), "{said}");
    }
    assert!(HostGit::open(&repo, None).await.is_ok(), "the real git here is refused");
}
```

(`HostGit` has no `Debug`, so `open`'s `Result` is read through `.err()` and `unwrap_or_else` on the `Unguarded`. `git_os`: the module's `git` helper over `&OsStr` arguments. `git_that_says(&tmp, said)`: a guarded `smithagents_test_support::shell_script` that answers `--version` with `said` and runs the real git (`program()`, read before the stand-in is in scope) with every other argument list; written beside `git/sandbox.rs`' tests, modelled on `git/tests.rs`' private `git_that_was_older`. `with_git_program` is `git::exec`'s (`test-util`), a task-local, so it reaches only a test that calls `HostGit` in its own task: a service test cannot use it, since `create_sandboxed_agent` makes the agent in a task of its own (Task 3 uses an unreadable configuration instead).)

In `service/tests.rs`:

```rust
#[tokio::test]
async fn a_held_repository_lock_holds_only_that_repository_s_creation() {
    let fx = fixture(vec![]).await;
    let other_dir = fx.tmp.path().join("other-repo");
    std::fs::create_dir(&other_dir).unwrap();
    git(&other_dir, &["init", "-b", "main"]);
    git(&other_dir, &["commit", "--allow-empty", "-m", "init"]);
    let other = fx.svc.add_repo(&other_dir, AddSourceControl::Git).await.unwrap();
    let held = fx.repo_coord.git_locks().lock(&fx.repo.path).await;
    let made = tokio::time::timeout(Duration::from_secs(30), fx.svc.create_agent(other.id)).await;
    assert!(made.expect("another repository's creation waited for this one's lock").is_ok());
    let svc = fx.svc.clone();
    let id = fx.repo.id;
    let mut waiting = tokio::spawn(async move { svc.create_agent(id).await });
    assert!(tokio::time::timeout(Duration::from_millis(300), &mut waiting).await.is_err(), "a creation in the locked repository went on");
    drop(held);
    let agent = tokio::time::timeout(Duration::from_secs(30), waiting).await.unwrap().unwrap().unwrap();
    assert!(agent.worktree_path.is_dir());
}
```

In `tests/sandboxed_agents.rs`: `a_sandboxed_making_waiting_for_its_repository_is_refused_when_the_daemon_stops` (the repository's lock held by the test; a sandboxed creation waits; the test cancels the service's task scope; the creation answers `sandbox_unavailable` with `The daemon is stopping.` within the file's `WAIT` (10 s), and `FakeSandbox::prepared()` is empty).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib repo_lock`, `… --lib git::sandbox` and `… --lib a_held_repository_lock`: they do not compile (`RepoLocks`, `HostGit`, `git_locks` are missing).
- [ ] **Step 3: Implement.** `git/sandbox.rs` begins with the module doc "The git this computer runs in a person's repository for a sandboxed agent's tool, every call with its guards: no transport but `file` and no lazy fetch, every hook off by event and by name, no alternate refs command, no automatic maintenance. A guard that cannot be made refuses the step." and holds `HostGit` as the Interfaces say. `repo_lock.rs` as the Interfaces say; its doc names the lock order. `RepoCoordinator::new` makes `git_locks: RepoLocks::new()`. In `create_agent_at`, after the sandboxed early return: read the repository (`store.get_repo(repo_id)`, `RepoNotFound` as today), `let _git = self.inner.repo_coord.git_lock_of(&repo).await;`, then `with_create_lock` exactly as today (it reads the repository again under the lock, as it must). In `make_sandboxed_agent`: read the repository's path the same way and hold `git_lock_of` around `place_sandboxed_agent` only, dropped as soon as it returns (before the guards check, since `take_back_unsaved` takes it again, and before the adapter's `prepare`); its wait is raced with the daemon's stop (`tokio::select!`, `biased;`, the stop's arm first, on `self.inner.tasks.token().cancelled()`), and a cut wait is refused as `sandboxed_join_failed` refuses a cancelled making (`SandboxCode::Unavailable`, `DAEMON_STOPPING`). In `take_back_unsaved`: `let _git = self.inner.repo_coord.git_locks().lock(repository).await;` before `with_create_lock` (its repository is never plain: it has a base). `discard_unsaved`'s doc gains "Its caller holds the repository's git lock (`RepoCoordinator::git_lock_of`)."
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test box_sandbox --test intents --test containers`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).
- [ ] **Step 5: Commit** — `feat(server): one lock per repository, taken before the creation lock, and a guarded git for a person's repository` with a body naming the order, that B4's worktree creation and take-back take it, and the guards.

### Task 2: A sandbox that brings its own program; Docker's routes; the idea brief in a sandbox's copy

Decisions 6, 10 and 11; the carries' item 10 (the `SandboxCopy` idea rule) and "A route the tool cannot place". **This task touches B4's agent creation check** (`service/agents.rs`, `create_agent_with_sandbox`).

**Files:**
- Modify: `crates/core/src/sandbox.rs` (`SandboxKind::runs_its_own_program`; a unit test)
- Modify: `crates/server/src/harness/programs.rs` (`Programs::run_turn`: a sandboxed place of such a kind takes the binding; `run_container_turn` becomes `run_bound_turn`, its doc naming both places)
- Modify: `crates/server/src/service/turn.rs` (`usable_for_message`)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_with_sandbox`: the program check by the binding for such a kind)
- Modify: `crates/server/src/service/sandboxes.rs` (`check_new_sandbox`: the binding for such a kind; `MadeWith` with `program_file: None`)
- Modify: `crates/server/src/sandbox/mod.rs` (`MadeWith::program_file: Option<PathBuf>`, `program_version` unchanged; its `Debug` and the unit test that builds one)
- Modify: `crates/server/src/sandbox/strands_box/profile.rs` (`create_profile`: `made.program_file` `None` refuses as a missing `made_with` does)
- Modify: `crates/server/src/intents/execution.rs` (`admit_start(program, host_program: bool)`, its caller)
- Modify: `crates/server/src/sandbox/routes.rs` (`SBX_ENV_ALLOWLIST`, `SBX_LINUX_ENV`, `sbx_sets_itself`, `unplaced_by_sbx`, Docker's arm of `place`; tests)
- Modify: `crates/server/src/brief.rs` (`compose`: `Place::SandboxCopy { .. } if idea_of(intent).is_some()`, in the system append and in "Depends on")
- Modify: `crates/server/tests/box_sandbox.rs` (its `MadeWith` literals, `program_file: Some(…)`, at about lines 353, 373 and 493)
- Modify: `crates/server/tests/common/sandbox.rs` (`DOCKER_SANDBOXES_MANIFEST`, the Docker test manifest with `worktree_work = "own_copy"`)
- Modify: `crates/server/tests/brief.rs`, `crates/server/tests/sandboxed_agents.rs` (tests; `SxSetup::real_harness`, `SxSetup::tool`, `Sx::docker_without_claude`, `Sx::strands_without_claude`)

**Interfaces:**
- Consumes: `ProgramService::binding`, `ProgramBinding`, `ClaudeCodeHarness::for_binding`, `Unusable::{for_message, for_new_agent, for_start}`, `RouteTable`, `Unplaced`, `RouteHeader`, `IDEA_SYSTEM_APPEND`, `SANDBOX_REFUSALS`, `sandbox_copy_opening`.
- Produces:
  - `impl SandboxKind { #[must_use] pub fn runs_its_own_program(self) -> bool }`: `true` for `DockerSandboxes` (its kit's program runs in its VM), `false` for `StrandsBox`.
  - `Programs::run_turn`: `TurnPlace::Container(_)`, and `TurnPlace::Sandboxed(run)` with `run.agent.kind.runs_its_own_program()`, go to `run_bound_turn` (the binding, `ClaudeCodeHarness::for_binding`); every other place asks `runnable` as today.
  - `usable_for_message`: the binding when `is_container(agent)` or `agent.sandbox.is_some_and(|s| s.provider.runs_its_own_program())`. `create_agent_with_sandbox`: for such a `sandbox`, `programs.binding(program)` (refused `ProgramUnavailable(unusable.for_new_agent())`) instead of `runnable`. `check_new_sandbox`: for such a kind, `programs.binding(program)` refused as `runnable` is, and `MadeWith { program_file: None, program_version: None, .. }`. `admit_start(program, host_program)`: `runnable` when `host_program`, else the binding; its caller (`execution.rs`, where `sandbox` is the intent's `Option<SandboxKind>`) passes `isolation != Isolation::Container && !sandbox.is_some_and(SandboxKind::runs_its_own_program)`.
  - `pub const SBX_ENV_ALLOWLIST: [&str; 6] = ["PATH", "HOME", "USER", "LOGNAME", "TMPDIR", "LANG"];`, `pub const SBX_LINUX_ENV: [&str; 3] = ["XDG_CONFIG_HOME", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"];`, `pub fn sbx_sets_itself(name: &str) -> bool`: one of either list, `SSH_AUTH_SOCK`, or a name beginning `SBX_` or `DOCKER_`.
  - `place` for `DockerSandboxes`: a route on `sbx_sets_itself` → `unplaced(ToolsOwnName)`; an inject route with header `BasicAuth` → `unplaced(Header)`; an inject route with `Bearer`, `Token` or `Name(_)` → `inject` (`InjectRoute { variable, hosts, header }`); a plain route → `plain`; no route → `held_back`.
  - `compose`: `Place::SandboxCopy { repository } if idea_of(intent).is_some()` → system append `"{opening} Prepare the idea package the intent describes and nothing else: do not implement the idea, do not push, and do not open a pull request. Commit your work inside the issue folder and stop. {SANDBOX_REFUSALS}"` with `opening = sandbox_copy_opening(&repository)`; "Depends on": `depends` alone (as a sandboxed worktree's idea), by an arm `Place::SandboxCopy { .. } if idea_of(intent).is_some() => parts.push(depends)` put beside `Place::SandboxedWorktree if idea_of(intent).is_some()`, before the arm that adds `DEPENDENCIES_IN_SANDBOX` (without it the test's last assertion fails).

- [ ] **Step 1: Write the failing tests.** `core/sandbox.rs`:

```rust
#[test]
fn only_docker_sandboxes_runs_its_own_program() {
    assert!(SandboxKind::DockerSandboxes.runs_its_own_program());
    assert!(!SandboxKind::StrandsBox.runs_its_own_program());
}
```

`routes.rs` (replacing `docker_sandboxes_holds_inject_routes_back_until_r_s10`; `routes()` already holds `GH_TOKEN` bearer and `TOKEN_ROUTED` token):

```rust
#[test]
fn docker_sandboxes_injects_bearer_token_and_named_routes_and_leaves_basic_auth_unplaced() {
    let mut routes = routes();
    routes.push(SecretRoute { variable: "BASIC_ROUTED".into(), kind: RouteKind::Inject, hosts: vec!["git.example.com".into()], header: Some(RouteHeader::BasicAuth) });
    routes.push(SecretRoute { variable: "NAMED_ROUTED".into(), kind: RouteKind::Inject, hosts: vec!["api.example.com".into()], header: Some(RouteHeader::Name("X-Api-Key".into())) });
    let names = ["GH_TOKEN", "TOKEN_ROUTED", "BASIC_ROUTED", "NAMED_ROUTED", "NPM_TOKEN"];
    let t = route_table(SandboxKind::DockerSandboxes, AgentProgram::ClaudeCode, names, &rules(), &routes);
    let injected: Vec<_> = t.inject.iter().map(|r| r.variable.as_str()).collect();
    assert_eq!(injected, ["GH_TOKEN", "TOKEN_ROUTED", "NAMED_ROUTED"]);
    assert_eq!(t.unplaced, [("BASIC_ROUTED".to_owned(), Unplaced::Header)]);
    assert!(!t.held_back.contains(&"GH_TOKEN".to_owned()));
}

#[test]
fn a_route_on_a_name_sbx_needs_is_unplaced() {
    for name in ["HOME", "PATH", "SSH_AUTH_SOCK", "SBX_NO_TELEMETRY", "DOCKER_HOST", "XDG_RUNTIME_DIR"] {
        assert!(sbx_sets_itself(name), "{name}");
        let routes = [SecretRoute { variable: name.into(), kind: RouteKind::Plain, hosts: vec![], header: None }];
        let t = route_table(SandboxKind::DockerSandboxes, AgentProgram::ClaudeCode, [name], &rules(), &routes);
        assert_eq!(t.unplaced, [(name.to_owned(), Unplaced::ToolsOwnName)], "{name}");
        assert!(t.plain.is_empty());
    }
    assert!(!sbx_sets_itself("BOX_TELEMETRY"));
}
```

(`a_route_on_a_name_box_sets_itself_is_unplaced`' Docker assertion, `BOX_TELEMETRY` plain, stays.) `tests/brief.rs`:

```rust
#[test]
fn an_idea_agent_in_a_sandbox_s_copy_prepares_the_idea_and_does_not_implement_it() {
    let place = Place::SandboxCopy { repository: "/path/to/alpha".into() };
    let b = compose(&idea_fixture(), &deps(), place);
    assert!(b.system_append.starts_with("Work only in this folder, /path/to/alpha (in its sandbox), a copy of the repository made for you."));
    assert!(b.system_append.contains("do not implement the idea"));
    assert!(b.system_append.ends_with(SANDBOX_REFUSALS));
    assert!(!b.system_append.contains("Satisfy every acceptance criterion"));
    assert!(!b.first_message.contains(DEPENDENCIES_IN_SANDBOX));
}
```

(`idea_fixture()` and `deps()` as the file's sandboxed-worktree idea test builds them.) `tests/sandboxed_agents.rs` (its `Sx` harness, the `FakeSandbox` registered as `SandboxKind::DockerSandboxes` with the Docker test manifest of `tests/common/sandbox.rs`, added in this task as `DOCKER_SANDBOXES_MANIFEST`, `worktree_work = "own_copy"`; the program service built over a bin folder with **no** `claude` file; and the real harness, since only `Programs::run_turn` calls `turn_command`):

```rust
#[tokio::test]
async fn a_sandbox_that_brings_its_program_needs_none_on_this_computer() {
    let sx = Sx::docker_without_claude().await;
    let agent = sx.create_folder_agent().await.expect("made with no claude on this computer");
    sx.send(agent.id, "hello").await.expect("a turn is placed");
    sx.until_idle(agent.id).await;
    assert!(sx.fake.calls().iter().any(|c| matches!(c, FakeCall::TurnCommand { .. })));
    // No host claude was looked up: the making was given none.
    let made = sx.fake.prepared().pop().and_then(|a| a.made_with).expect("made with");
    assert!(made.program_file.is_none());
    // The control: Strands Box runs this computer's claude, so it is refused.
    let boxed = Sx::strands_without_claude().await;
    let refused = boxed.create_folder_agent().await.unwrap_err();
    assert!(matches!(refused, ServiceError::ProgramUnavailable(_)));
}
```

(The harness, as ruled: `SxSetup` gains `real_harness: bool` and `tool: Option<String>`. With `real_harness`, `Sx::with` builds `Programs::new(programs.clone(), tasks.clone())` after the program service and uses it as the harness (the harness it was given is not used); `tool` is the body of a guarded `smithagents_test_support::shell_script` stand-in written as the tool file in place of the file's canary, printing `fake-claude`'s init and result lines, so the `FakeSandbox`'s `turn_command`, which spawns `run.agent.tool`, runs it and never the canary. `SxSetup`'s hand-written `Default` (`main`'s `tests/sandboxed_agents.rs`, about lines 111 to 124) gains `real_harness: false, tool: None`. `Sx::docker_without_claude()` is `Sx::with(a_harness(), SxSetup { kind: SandboxKind::DockerSandboxes, manifest: DOCKER_SANDBOXES_MANIFEST.to_owned(), real_harness: true, tool: Some(PRINTS_A_RESULT.to_owned()), ..SxSetup::default() })` (`SandboxKind::DockerSandboxes` written out: the file's bare `DockerSandboxes` is `SandboxChoice`'s); `Sx::strands_without_claude()` is the same with `SandboxKind::StrandsBox` and `STRANDS_BOX_MANIFEST`. `PRINTS_A_RESULT` is the stand-in's body (`fake-claude`'s init and result lines, then exit 0), a `const` added in this task beside the helpers. Every other test of the file keeps `Sx::new(a_harness())`. `create_folder_agent`, `send`, `until_idle` are the file's helpers or thin wrappers added here. A folder agent is used so Task 3's placement is not needed yet.)

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-core --lib only_docker`, `nice -n 10 cargo test -p smithagents-server --features test-util --lib routes`, `nice -n 10 cargo test -p smithagents-server --test brief an_idea_agent_in_a_sandbox`, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents a_sandbox_that_brings`.
- [ ] **Step 3: Implement** as the Interfaces say. `MadeWith`'s `Debug` prints `program_file` as `is_some()` (never a path). `create_profile`: `let Some(file) = made.program_file.as_deref() else { return Err(program_unusable("claude", user_home)); };`.
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-core --lib`, `nice -n 10 cargo test -p smithagents-server --features test-util --lib`, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test box_sandbox --test brief --test intents --test programs --test containers`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-core`, `smithagents-server`).
- [ ] **Step 5: Commit** — `feat(server): a sandbox that brings its program is checked by its binding; Docker Sandboxes' routes and idea brief`.

### Task 3: A worktree agent whose working copy is the tool's own

Decisions 15 and 23 (call 27; guard 5 is small fix 70's, on `main` at `6eaa656c`: this task only shows it holds for the Docker kind). Before the seam's task, so that its close tests make a real Docker worktree agent. **This task touches B4's placement** (the sandboxed path only, and `Placed` in `service/agents.rs`) and adds `HostGit` methods (rows 4 to 8 of "Every git call in a person's repository"); no shared `git::` helper runs in the repository. Shared file: `crates/server/src/paths.rs` (mechanical: plan 2b adds `clone_templates_dir`).

**Files:**
- Modify: `crates/server/src/paths.rs` (`Paths::sandboxes_dir`, `Paths::sandbox_agent_dir`; a unit test)
- Modify: `crates/server/src/git/sandbox.rs` (`HostGit::{valid_branch_name, commit_of, branch_commit, create_branch, delete_branch_at}`)
- Modify: `crates/server/src/service/agents.rs` (`Placed::own_copy`; its two literals in `place_new_agent`, `own_copy: false`)
- Modify: `crates/server/src/service/sandboxes.rs` (`place_sandboxed_agent`: the own-copy arm, after fix 70's checks, which it keeps as they are; `place_own_copy`; `Made::own_copy`; `take_back_unsaved`: the own-copy take-back)
- Modify: `crates/server/tests/common/sandbox.rs` (`DOCKER_SANDBOXES_MANIFEST` from Task 2 is reused; `docker_words()`)
- Modify: `crates/server/tests/sandboxed_agents.rs` (`Sx::docker`, `Sx::create_worktree_agent`, `Sx::create_worktree_agent_on`, `Sx::git`; tests; the two guard 5 tests reuse fix 70's helpers in this file on `main`: `register_plain_with_git`, `register_linked_worktree`, `insert_git_row`, `refusal_of`, `no_agent_row`, `Sx::left_of`, `GIT_FOLDER_SENTENCE`, `GIT_FOLDER_OPEN_SENTENCE`)

**Interfaces:**
- Consumes: `IsolationProvider::worktree_work`, `WorktreeWork::OwnCopy`, `HostGit`, `Unguarded`, `RepoCoordinator::{git_lock_of, git_locks}` (Task 1), `agent_branch`, `MAX_BRANCH_BYTES`, `Placed`; fix 70's `refuse_folder_over_registered` and `refuse_repo_under_folder_agents` (`repo_coord.rs`, called by `place_sandboxed_agent` and `save_sandboxed_agent` as `main` has them, with `GIT_FOLDER_HELD`, `GIT_FOLDER_OPEN` and `COULD_NOT_CHECK`).
- Produces:
  - `impl Paths { pub fn sandboxes_dir(&self) -> PathBuf /* <home>/sandboxes */; pub fn sandbox_agent_dir(&self, id: AgentId) -> PathBuf /* <home>/sandboxes/<id> */ }`.
  - `HostGit` (`git/sandbox.rs`), each through `HostGit::command` (Decision 23's guards): `pub async fn valid_branch_name(&self, name: &str) -> Result<bool, GitError>` (`git::is_valid_branch_name`'s checks before git runs, then `check-ref-format --branch <name>`, its exit status only); `pub async fn commit_of(&self, rev: &str) -> Result<String, GitError>` (the full commit id `rev` names: `rev-parse --verify --end-of-options <rev>^{commit}`; `rev` refused when option-like; `GitError::Failed` for a name that is no commit); `pub async fn branch_commit(&self, branch: &str) -> Result<Option<String>, GitError>` (as `git::local_branch_commit`: one `for-each-ref` of `refs/heads/<branch>`, only that ref byte for byte); `pub async fn create_branch(&self, branch: &str, commit: &str) -> Result<(), GitError>` (decision 237: `update-ref refs/heads/<branch> <commit> ""`, a create-only plumbing write, the empty old value meaning "must not exist": no submodule recursion, no `branch.*` setting, no tracking, where the porcelain branch command can recurse into submodules from configuration; `branch` checked by `valid_branch_name` and `commit` a full commit id from `commit_of` before it runs, else `UnsafeArgument`; a non-zero exit is `GitError::Failed`, as `create_branch`'s failure is today, and nothing is made: the coordinator ran it on both gits, 0 and the ref at the commit; again, 128 `reference already exists`; a tree, a missing object and a bad name, 128 each); `pub async fn delete_branch_at(&self, branch: &str, commit: &str) -> Result<(), GitError>` (as `git::delete_branch_at`: `update-ref -d refs/heads/<branch> <commit>`, `commit` a full commit id).
  - `async fn place_own_copy(&self, repo: &Repo, opts: &CreateAgentOptions, commit: Option<String>, id: AgentId, name: &str) -> Result<Placed, ServiceError>` (`service/sandboxes.rs`, called under the creation lock, the repository's lock held by the caller): one `HostGit::open(&repo.path, None)`, whose refusal is `sandbox_setup_failed` `Docker Sandboxes could not set up this agent: LINE.` (`Unguarded::line`) before anything is made; the branch is `opts.branch` or `agent_branch(name, id)`, at most `MAX_BRANCH_BYTES` and `valid_branch_name` (else `InvalidBranch`); a taken branch (`branch_commit` is `Some`) is `GitError::BranchExists`; the base is `commit` (checked by `commit_of`), else `refs/heads/<opts.base>` (`branch_commit`, `BranchNotFound` when absent), else `branch_commit` of `repo.default_branch()`; `create_branch(&branch, &base)`; the folder `paths.sandbox_agent_dir(id)` is made empty (`ensure_private_dir`); `Placed { worktree_path: that folder, branch: Some(branch), base: Some(base commit), own_copy: true }`.
  - `Placed` gains `pub(super) own_copy: bool` (`true` only from `place_own_copy`; `false` in `place_new_agent`'s two literals), and `Made` carries it to `take_back_unsaved` (its three calls in `make_sandboxed_agent` pass `made.own_copy`).
  - `place_sandboxed_agent`: fix 70's checks first, as fix 70 has them (guard 5); then `place_own_copy` when `new.ready.provider.worktree_work == Some(WorktreeWork::OwnCopy)` and the repository has source control; otherwise `place_new_agent` as today.
  - `take_back_unsaved(repository, agent, base, own_copy)`: decided by what was placed (as ruled), never by `works_on_host()`: when `own_copy`, under the repository's lock, `HostGit::open(repository, None)` and `delete_branch_at(branch, base)` (the branch only while it still points at the base commit; a refused opening or a failed deletion leaves the branch, logged by agent id) and `remove_dir` of the empty folder; otherwise as today. So a Docker manifest whose `worktree_work` is not `own_copy` (the test file's `in_place` manifest) is not refused, and its B4 worktree is taken back as B4's.
  - Guard 5 (Decision 23) is fix 70's: a Docker Sandboxes agent is made through `make_sandboxed_agent` (`place_sandboxed_agent`, then `save_sandboxed_agent`), the path fix 70's checks are on, so they hold for it with no check and no sentence of this plan's; the two tests below show it for the Docker kind.

- [ ] **Step 1: Write the failing tests** in `tests/sandboxed_agents.rs` (`Sx::docker()`: the `FakeSandbox` registered as `docker_sandboxes` with `DOCKER_SANDBOXES_MANIFEST`):

```rust
#[tokio::test]
async fn a_docker_worktree_agent_gets_its_branch_here_and_no_worktree() {
    let sx = Sx::docker().await;
    let base = sx.git(&["rev-parse", "main"]);
    let agent = sx.create_worktree_agent().await.unwrap();
    let branch = agent.branch.clone().unwrap();
    assert!(branch.starts_with("agent/mercury-"));
    assert_eq!(agent.isolation, Isolation::Worktree);
    assert!(!agent.works_on_host());
    assert_eq!(agent.worktree_path, sx.paths.sandbox_agent_dir(agent.id));
    assert!(agent.worktree_path.is_dir());
    assert_eq!(std::fs::read_dir(&agent.worktree_path).unwrap().count(), 0);
    assert_eq!(sx.git(&["rev-parse", &format!("refs/heads/{branch}")]), base);
    // No worktree of this computer has it.
    assert!(!sx.git(&["worktree", "list", "--porcelain"]).contains(&format!("refs/heads/{branch}")));
}

#[tokio::test]
async fn a_refused_set_up_takes_back_the_branch_and_the_folder() {
    let sx = Sx::docker().await;
    sx.fake.refusing_prepare(SandboxRefusal { code: SandboxCode::SetupFailed, sentence: "no".into() });
    let before = sx.git(&["for-each-ref", "refs/heads/"]);
    assert!(sx.create_worktree_agent().await.is_err());
    assert_eq!(sx.git(&["for-each-ref", "refs/heads/"]), before);
    assert_eq!(std::fs::read_dir(sx.paths.sandboxes_dir()).map(|d| d.count()).unwrap_or(0), 0);
}

#[tokio::test]
async fn a_taken_branch_is_refused_as_b4_refuses_it_and_nothing_is_made() {
    let sx = Sx::docker().await;
    sx.git(&["branch", "taken"]);
    let refused = sx.create_worktree_agent_on("taken").await.unwrap_err();
    assert_eq!(refused.status_and_code().1, "branch_exists");
    assert!(sx.fake.prepared().is_empty());
}

#[tokio::test]
async fn a_docker_worktree_agent_over_an_unreadable_configuration_is_refused_and_nothing_is_made() {
    let sx = Sx::docker().await;
    let config = sx.git.path.join(".git/config");
    let kept = std::fs::read_to_string(&config).unwrap();
    let before = sx.git(&["for-each-ref", "refs/heads/"]);
    std::fs::write(&config, format!("{kept}[hook \"broken\"\n")).unwrap();
    let refused = sx.create_worktree_agent().await.unwrap_err();
    assert_eq!(refused.status_and_code().1, "sandbox_setup_failed");
    assert_eq!(refused.to_string(), "Docker Sandboxes could not set up this agent: the repository's git configuration could not be read.");
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    assert_eq!(std::fs::read_dir(sx.paths.sandboxes_dir()).map(|d| d.count()).unwrap_or(0), 0);
    // Restored before the refs are read back: no branch was made.
    std::fs::write(&config, kept).unwrap();
    assert_eq!(sx.git(&["for-each-ref", "refs/heads/"]), before);
}

#[tokio::test]
async fn a_docker_folder_agent_over_a_registered_repository_s_git_folder_is_refused() {
    let sx = Sx::docker().await;
    // `p` holds a git repository but is added with no source control; its linked worktree `w` is added with it.
    let plain = register_plain_with_git(&sx).await;
    let _linked = register_linked_worktree(&sx, &plain).await;
    let result = sx.svc.create_agent_with_sandbox(plain.id, None, None, None, Some(SandboxChoice::DockerSandboxes)).await;
    assert_eq!(refusal_of(result), (409, "sandbox_folder_refused".to_owned(), GIT_FOLDER_SENTENCE.to_owned()));
    assert!(sx.fake.prepared().is_empty(), "the tool was set up");
    no_agent_row(&sx).await;
}

#[tokio::test]
async fn a_docker_worktree_agent_is_refused_while_a_sandboxed_folder_agent_holds_its_git_folder() {
    let sx = Sx::docker().await;
    let plain = register_plain_with_git(&sx).await;
    let folder = sx.svc.create_agent_with_sandbox(plain.id, None, None, None, Some(SandboxChoice::DockerSandboxes)).await
        .unwrap_or_else(|e| panic!("the folder agent was refused: {e}"));
    // Registration refuses this while the folder agent is open, so the row is saved directly (as fix 70's test does).
    let path = sx._tmp.path().join("w");
    common::git(&plain.path, &["worktree", "add", "-b", "linked", &path.to_string_lossy()]);
    let linked = insert_git_row(&sx, std::fs::canonicalize(&path).unwrap_or(path)).await;
    let left = sx.left_of(&linked);
    let result = sx.svc.create_agent_with_sandbox(linked.id, None, None, None, Some(SandboxChoice::DockerSandboxes)).await;
    assert_eq!(refusal_of(result), (409, "sandbox_folder_refused".to_owned(), GIT_FOLDER_OPEN_SENTENCE.to_owned()));
    assert_eq!(sx.left_of(&linked), left, "a branch or a folder was made");
    assert_eq!(sx.fake.prepared().len(), 1, "only the folder agent was prepared");
    sx.svc.close_agent(folder.id).await.unwrap_or_else(|e| panic!("the folder agent was not closed: {e}"));
}
```

(The helpers and both sentences are fix 70's, in this file on `main` at `6eaa656c`: `GIT_FOLDER_SENTENCE` is `GIT_FOLDER_HELD`'s words ("This folder holds, or lies inside, a folder the git of a repository registered with source control runs from (its git folder, its hooks folder or its own folder), …") and `GIT_FOLDER_OPEN_SENTENCE` is `GIT_FOLDER_OPEN`'s; no sentence of this plan's replaces them.)

(The refused opening's test, traced as decision 237 asks, on `main` at `6eaa656c`: with `.git/config` broken, nothing before `place_own_copy` refuses first, so the refusal asserted is `place_own_copy`'s own opening: `sandbox_setup_failed`, `Docker Sandboxes could not set up this agent: the repository's git configuration could not be read.`, nothing prepared, no folder under `sandboxes_dir`, no branch. `create_agent_with_sandbox` and `check_sandbox_of` read only the store and the tool's readiness (`FakeSandbox`, no git; `fake-sbx` does not run in this file); `make_sandboxed_agent`'s `git_lock_of` asks `RepoLocks::git_folder_of`, whose refused opening (`ConfigUnread`) keys the lock by the path and keeps nothing (Decision 1); in `place_sandboxed_agent`, fix 70's `refuse_repo_under_folder_agents` first lists the open sandboxed folder agents and, with none open (none is in this test), returns before any git runs, so `git::common_dir`'s refusal of the broken configuration is never reached; then `place_own_copy`'s `HostGit::open` answers `ConfigUnread` before any branch or folder is made (the name's `Making` reservation is dropped with the error). `program_version` runs `--version` in `/`, which reads no configuration. Were a sandboxed folder agent open, fix 70's check would refuse first, `sandbox_folder_refused` with `COULD_NOT_CHECK` (it fails closed while one is open); this test opens none, so it asserts `place_own_copy`'s answer.)

`paths.rs`: `sandbox_dirs_are_under_the_home` asserts `/path/to/home/sandboxes` and `/path/to/home/sandboxes/<id>`.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents a_docker_worktree a_refused_set_up a_taken_branch a_docker_folder_agent_over`. The two guard 5 tests may pass already, since fix 70's checks are on `main`; they guard that the Docker kind never misses them.
- [ ] **Step 3: Implement** as the Interfaces say. `Sx::create_worktree_agent` makes the agent through `create_agent_with_sandbox` (worktree isolation, sandbox `docker_sandboxes`). `git/sandbox.rs`' own tests gain one per `HostGit` method (its command's words, as Task 1's test reads them: the guards' keys by containment, the `HostGit` opened with the test's own `HOME` and `PATH`; and a real run in a test repository).
- [ ] **Step 4: Run them and see them pass** — the command of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test box_sandbox --test intents`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).
- [ ] **Step 5: Commit** — `feat(server): a worktree agent whose copy is the tool's gets its branch here and no worktree`.

### Task 4: The seam: how a turn ended, a sentence for the conversation, the question before close, an exit sentence

Decisions 2, 12, 13 and 14 (question 2's seam half). **This task touches the close of every agent** (`service/agents.rs`, `close_agent_with`; not changed by `feat/hosts-through-plugins`). `crates/server/src/service/containers.rs` is read only (`refuse`, `ContainerCode::UndeliveredWork`).

**Files:**
- Modify: `crates/server/src/sandbox/mod.rs` (`SandboxTurnEnd`'s two fields, `AfterTurn::said`, `Undelivered`, `CANNOT_ASK`, `SandboxAdapter::undelivered`, `SandboxAdapter::exit_sentence`; docs)
- Modify: `crates/server/src/program_hold.rs` (`RunWatch::ran_out`, `RunWatch::has_run_out`; a unit test)
- Modify: `crates/server/src/service/turn.rs` (`drive_turn` and `wait_for_exit` mark the stream's own end; `run_turn` passes `ended_by_itself` and `stopping`)
- Modify: `crates/server/src/service/sandboxes.rs` (`after_sandboxed_turn` takes the two, appends `said`; `record_after` returns the record and `said`; `sandbox_undelivered`)
- Modify: `crates/server/src/service/agents.rs` (`close_agent_with` asks `sandbox_undelivered` before `store.close_agent`)
- Modify: `crates/server/src/harness/claude.rs` (the sandboxed `RunShape::explain` is `place.adapter.exit_sentence()`)
- Modify: `crates/server/src/sandbox/fake.rs` (`FakeCall::AfterTurn`'s two fields, `FakeCall::Undelivered`, `FakeSandbox::{saying, holding_undelivered, explaining_127}`)
- Modify: `crates/server/src/sandbox/strands_box/history.rs` (its two `AfterTurn` literals, at about lines 173 and 191, gain `said: None`; nothing else; `strands_box/mod.rs` holds only the function)
- Modify: every literal of `SandboxTurnEnd` and `AfterTurn`, and every use of `FakeCall::AfterTurn` (`git grep -n 'SandboxTurnEnd {\|AfterTurn {' -- crates/server`): `service/sandboxes.rs` (the one `SandboxTurnEnd`), `sandbox/mod.rs`' unit test, `sandbox/fake.rs`, `crates/server/tests/sandbox_seam.rs`; in `crates/server/tests/sandboxed_agents.rs`, the value in an `assert_eq!`/`contains` at about line 1323 gains `ended_by_itself: true, stopping: false` (a value cannot take `..`), the pattern at about line 1374 gains `..`, and `word_of` (about line 595, an exhaustive match with no wildcard) gains `FakeCall::Undelivered(_) => "undelivered"`. `crates/server/tests/box_sandbox.rs` holds none.
- Modify: `crates/server/tests/sandboxed_agents.rs` (tests)

**Interfaces:**
- Consumes: `RunWatch`, `wait_for_exit`, `drive_turn`, `TaskScope::token`, `AgentService::append`, `Role::Tool`, `Masker`, `refuse`, `ContainerCode::UndeliveredWork`, `SandboxService::{provided, tool_file, after_sweep}`, `Agent::works_on_host`, `sandboxed_agent`, `RunShape`.
- Produces:
  - `pub struct SandboxTurnEnd { pub done: bool, pub ended_by_itself: bool, pub stopping: bool }`: `ended_by_itself`, the turn completed and its stream ran to its own end (its process exited after the result and was never given up on); `stopping`, the daemon's stop had begun when the after-steps began.
  - `pub struct AfterTurn { pub record: ToolRecord, pub clean_again_after: Option<Duration>, pub said: Option<String> }`: `said`, a sentence the service appends to the agent's conversation, masked, as a `Tool` message, after the turn's own messages and before its end state.
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum Undelivered { Nothing, Held(String) }` (`Held`'s sentence is shown to a person; `Debug` prints it: no value or path is ever in it).
  - In `SandboxAdapter`: `async fn undelivered(&self, _agent: &SandboxedAgent) -> Undelivered { Undelivered::Nothing }` ("Before the agent is closed, unless its work may be discarded: whether its sandbox holds work this computer lacks. Asked only for an agent whose work is not on this computer."); `fn exit_sentence(&self) -> fn(i32) -> Option<&'static str> { |_| None }` ("A sentence for the turn's exit status, said when the sorter gave none.").
  - `impl RunWatch { pub fn ran_out(&mut self); #[must_use] pub fn has_run_out(&self) -> bool }`.
  - `pub const CANNOT_ASK: &str = "This agent's sandbox could not be asked whether it holds work that is not on this computer. Close it and discard that work only if you do not need it.";` in `sandbox/mod.rs` (the service's answer when the tool cannot be resolved, and Docker's when its question fails, Task 10).
  - `impl AgentService { pub(super) async fn sandbox_undelivered(&self, agent: &Agent, discard: bool) -> Result<(), ServiceError> }`: `Ok` when `discard`, when the agent has no sandbox, or when `agent.works_on_host()`; else resolves the tool as `remove_sandbox` does (provided, its file, the repository's path) and `refuse(ContainerCode::UndeliveredWork, CANNOT_ASK)` when any is missing; waits for the start sweep (`after_sweep`); `Undelivered::Held(s)` is `refuse(ContainerCode::UndeliveredWork, s)`.
  - `FakeCall::AfterTurn { agent, done, ended_by_itself, stopping }`, `FakeCall::Undelivered(AgentId)`; `FakeSandbox::saying(&self, sentence: &str)` (each `after_turn` says it), `FakeSandbox::holding_undelivered(&self, sentence: &str)`, `FakeSandbox::explaining_127(&self)` (its `exit_sentence` gives `the fake's exit sentence` for 127).

- [ ] **Step 1: Write the failing tests.** `program_hold.rs`:

```rust
#[test]
fn a_watch_knows_whether_its_stream_ran_out() {
    let mut watch = RunWatch::default();
    assert!(!watch.has_run_out());
    watch.ran_out();
    assert!(watch.has_run_out());
}
```

`tests/sandboxed_agents.rs` (the file's `Sx` with the `FakeSandbox`; the tests that need a turn command reuse Task 2's real harness through `Sx::with_tool(body)`, Task 2's Docker set-up with `body` as the tool stand-in (guarded, written with `smithagents_test_support::shell_script`, printing `fake-claude`'s init and result lines and then exiting 0, or, for the lingering case, `exec sleep 600`, or exiting 127); every other test keeps `Sx::new(a_harness())`):

```rust
#[tokio::test]
async fn a_turn_that_ends_by_itself_tells_the_tool_so() {
    let sx = Sx::new(a_harness()).await;
    let agent = sx.create_folder_agent().await.unwrap();
    sx.send(agent.id, "hello").await.unwrap();
    sx.until_idle(agent.id).await;
    assert!(sx.fake.calls().contains(&FakeCall::AfterTurn { agent: agent.id, done: true, ended_by_itself: true, stopping: false }));
}

#[tokio::test]
async fn a_turn_given_up_after_its_result_did_not_end_by_itself() {
    let sx = Sx::with_tool(lingering_tool).await;
    sx.fake.with_grace(Duration::from_millis(200));
    let agent = sx.create_folder_agent().await.unwrap();
    sx.send(agent.id, "hello").await.unwrap();
    sx.until_idle(agent.id).await;
    assert!(sx.fake.calls().contains(&FakeCall::AfterTurn { agent: agent.id, done: true, ended_by_itself: false, stopping: false }));
}

#[tokio::test]
async fn what_the_tool_says_after_a_turn_is_a_tool_message_of_the_conversation() {
    let sx = Sx::new(a_harness()).await;
    sx.fake.saying("This computer's agent/mercury-1a2b3c4d has changed.");
    let agent = sx.create_folder_agent().await.unwrap();
    sx.send(agent.id, "hello").await.unwrap();
    sx.until_idle(agent.id).await;
    let messages = sx.messages(agent.id).await;
    let last = messages.last().unwrap();
    assert_eq!(last.role, Role::Tool);
    assert_eq!(last.text, "This computer's agent/mercury-1a2b3c4d has changed.");
}

#[tokio::test]
async fn a_close_is_refused_while_the_sandbox_holds_work_unless_discarded() {
    let sx = Sx::docker().await; // the fake registered as Docker Sandboxes, `own_copy`
    let agent = sx.create_worktree_agent().await.unwrap();
    sx.fake.holding_undelivered("This agent's sandbox holds changes that are not committed.");
    let refused = sx.close(agent.id, false).await.unwrap_err();
    assert_eq!(refused.status_and_code().1, "undelivered_work");
    assert!(sx.is_open(agent.id).await);
    assert!(!sx.fake.calls().iter().any(|c| matches!(c, FakeCall::Remove { .. })));
    sx.close(agent.id, true).await.unwrap();
    assert!(!sx.is_open(agent.id).await);
    assert!(sx.fake.calls().contains(&FakeCall::Remove { agent: agent.id, discard: true }));
}

#[tokio::test]
async fn a_close_that_cannot_ask_the_sandbox_is_refused_unless_discarded() {
    let sx = Sx::docker().await;
    let agent = sx.create_worktree_agent().await.unwrap();
    sx.turn_off_the_tool().await; // the plugin turned off in Plugins, as the file's turned-off test does
    let refused = sx.close(agent.id, false).await.unwrap_err();
    assert_eq!(refused.to_string(), "This agent's sandbox could not be asked whether it holds work that is not on this computer. Close it and discard that work only if you do not need it.");
    sx.close(agent.id, true).await.unwrap();
}

#[tokio::test]
async fn a_folder_agent_s_close_never_asks() {
    let sx = Sx::docker().await;
    let agent = sx.create_folder_agent().await.unwrap();
    sx.fake.holding_undelivered("held");
    sx.close(agent.id, false).await.unwrap();
    assert!(!sx.fake.calls().contains(&FakeCall::Undelivered(agent.id)));
}

#[tokio::test]
async fn the_tool_s_exit_sentence_follows_its_exit_status() {
    let sx = Sx::with_tool(exiting_127_tool).await;
    sx.fake.explaining_127();
    let agent = sx.create_folder_agent().await.unwrap();
    sx.send(agent.id, "hello").await.unwrap();
    sx.until_idle(agent.id).await;
    assert!(sx.failure_text(agent.id).await.contains("the fake's exit sentence"));
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib a_watch_knows` and `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents` (the new ones fail or do not compile).
- [ ] **Step 3: Implement.** `wait_for_exit`'s `Ok(None)` arm calls `watch.ran_out()` before returning; `drive_turn`'s `let Some(event) = next else { … }` calls it before `record_failure`. `run_turn`: `let ended_by_itself = done && watch.has_run_out(); let stopping = self.inner.tasks.token().is_cancelled();`. `after_sandboxed_turn(message_id, run, started_at, SandboxTurnEnd { … }, &masker)`; after the record is stored, `if let Some(said) = said { self.append(agent, Role::Tool, &masker.mask(&said)).await }` (an append that fails is logged by the agent id and the store's class, as the record's insert is). A `record_after` cut by the stop or a panic says nothing. `close_agent_with`: `self.sandbox_undelivered(&agent, discard_undelivered).await?;` right after the container's `ask_before_close` and before `store.close_agent`. In `claude.rs`, `explain: place.adapter.exit_sentence()`. The fake's `after_turn` returns `said` from `saying`, its `undelivered` pushes `FakeCall::Undelivered` and answers `Held` from `holding_undelivered`.
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test sandbox_seam --test box_sandbox --test containers --test program_holds`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).
- [ ] **Step 5: Commit** — `feat(server): the seam tells a tool how its turn ended, lets it speak after a turn, and asks it before a close`.

### Task 5: `fake-sbx`, sbx's environment, the sbx runner and the check

Decisions 7 and 18; R-S5's part. Review Focus 1.

**Files:**
- Create: `crates/server/src/sandbox/docker_sandboxes/mod.rs` (the module's doc; `pub mod check; pub mod env; pub mod runner;`), `env.rs`, `runner.rs`, `check.rs` (unit tests in each)
- Modify: `crates/server/src/sandbox/mod.rs` (`pub mod docker_sandboxes;`)
- Create: `crates/server/tests/bin/fake-sbx` (the stand-in; `chmod +x`)
- Create: `tools/test-support/src/fake_sbx.rs` (`FakeSbx`, `FakeSbxCall`); Modify: `tools/test-support/src/lib.rs` (`mod fake_sbx; pub use fake_sbx::{FakeSbx, FakeSbxCall};`)
- Create: `crates/server/tests/docker_sandbox.rs` (the integration target of Tasks 5 to 11)

**Interfaces:**
- Consumes: `child_env::{set_sandbox_env, GroupKiller}` (read only), `harness::run::command`, `SBX_ENV_ALLOWLIST`, `SBX_LINUX_ENV`, `sbx_sets_itself` (Task 2), `ToolAnswer`, `SandboxState`, `Paths`.
- Produces:
  - `env.rs`: `pub const SBX_TELEMETRY_OFF: (&str, &str) = ("SBX_NO_TELEMETRY", "1");` `pub struct SbxEnv { vars: Vec<(OsString, OsString)> }` (no `Debug`: values); `impl SbxEnv { #[must_use] pub fn from_daemon() -> SbxEnv; #[must_use] pub fn from_snapshot<I: IntoIterator<Item = (OsString, OsString)>>(vars: I, linux: bool) -> SbxEnv; #[must_use] pub fn call_env(&self, plain: &[(String, OsString)]) -> Vec<(OsString, OsString)>; #[must_use] pub fn user_home(&self) -> Option<&Path> }`: `from_snapshot` keeps only `SBX_ENV_ALLOWLIST`'s names (and `SBX_LINUX_ENV`'s when `linux`), each once; `from_daemon` is `from_snapshot(std::env::vars_os(), cfg!(target_os = "linux"))`; `call_env` is those, then `SBX_TELEMETRY_OFF`, then each of `plain` whose name is not `sbx_sets_itself`. `pub const REPO_WAIT_FOR: Duration = Duration::from_secs(60);` `pub struct SbxConfig { pub paths: Paths, pub env: SbxEnv, pub probe: Arc<dyn MachineProbe>, pub cpus: Option<usize>, pub repo_wait: Duration }` (`probe`: where `--memory` is read at each `create`; `cpus`: `std::thread::available_parallelism()` read once by the daemon; `repo_wait`: how long a Docker step outside a making waits for a repository's lock, the daemon's `REPO_WAIT_FOR`; all three used from Task 6; tests give `ScriptedProbe::plenty()`, `Some(8)` and 300 ms unless a test says otherwise).
  - `runner.rs`: `pub const SBX_CALL_FOR: Duration = Duration::from_secs(30);` `pub const SBX_CREATE_FOR: Duration = Duration::from_secs(300);` `pub enum SbxOut { Keep { max: usize }, Drop }`; `pub struct SbxCall { pub args: Vec<String>, pub cwd: PathBuf, pub env: Vec<(OsString, OsString)>, pub stdin: Option<Vec<u8>>, pub stdout: SbxOut, pub timeout: Duration }` (no `Debug`); `pub struct SbxOutput { pub code: Option<i32>, pub stdout: Vec<u8>, pub stderr: String }` (no `Debug`; stderr at most 64 KiB); `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum SbxCallError { Spawn(std::io::ErrorKind), TimedOut, TooLarge }`; `pub async fn call_sbx(file: &Path, call: SbxCall) -> Result<SbxOutput, SbxCallError>`: as `call_box` (own group, exactly `env` through `set_sandbox_env`, killed past `timeout` or past `max` bytes of kept stdout, a dropped call kills its group), with stdin piped when `stdin` is `Some` (written whole, then closed; the buffer is overwritten with zeros once written, then dropped) else null, and stdout `Stdio::null()` for `SbxOut::Drop` (never read, never kept). `pub fn args(words: &[&str]) -> Vec<String>`: `--no-input` then `words`.
  - `check.rs`: `pub async fn check_sbx(file: &Path, config: &SbxConfig) -> ToolAnswer`; `#[must_use] pub fn version_of(stdout: &str) -> Option<String>` (the first whitespace word that, with one leading `v` dropped, parses as `semver::Version`); `#[must_use] pub fn three_checks(stdout: &[u8]) -> Option<BTreeMap<String, String>>` (`checks[].id` → `checks[].status` for `daemon`, `authentication`, `global-network-policy` only; `None` when the JSON or its `checks` array cannot be read; no other member is read); `#[must_use] pub fn state_of(checks: Option<&BTreeMap<String, String>>, refused: Option<&str>) -> SandboxState` (all three `pass` → `Ready`; else `refused == Some("error: not signed in to Docker")` → `NotSignedIn`; else `Unknown`). `check_sbx` runs `--no-input --version` (no version → `Unknown` with no version), then `--no-input diagnose --format json` (stdout kept up to 1 MiB, read whatever the exit), then, unless `Ready`, `--no-input policy ls` (stdout `Drop`; stderr's first line, trimmed at its end), each bounded by `SBX_CALL_FOR` (the service cuts the whole check at `SANDBOX_CHECK_FOR`, and a dropped call ends its group), in the daemon's home folder (`config.paths.home`), with `config.env.call_env(&[])`. No warning is ever given.
  - `fake-sbx` (first calls; Tasks 6 to 10 add theirs): guard line second; control folder `<this script's folder>/../sbx`; `calls.log`, one JSON line per call, `{"args":[...],"env":[names, sorted],"set":{...},"stdin":true|false}` where `set` holds the value of `SBX_NO_TELEMETRY` when set and no other value (never `HOME`'s, which is a path); `--version` prints `version` (else `sbx version v0.55.0`); `diagnose --format json` prints `diagnose` (else a recorded-shaped document with 20 checks, all `pass`; `id`, `name`, `status`, `message`, `hint`, `detail` each, with invented texts) and exits with `diagnose-exit` (else 0); `policy ls` prints `policy-ls-err` on stderr and exits 1 when that file is there, else prints a two-line table and exits 0; `secret ls`, `login`, `logout`, `reset`, `prune`, `settings`, `daemon`, `policy init|reset|allow|deny` write `forbidden` in the control folder and exit 2; any call without `--no-input` first does the same.
  - `FakeSbx`: `pub fn source() -> PathBuf`, `pub fn new(root: &Path) -> FakeSbx` (copies the script to `<root>/bin/sbx`, makes `<root>/sbx`, warms it through `warm`), `pub fn file(&self) -> &Path`, `pub fn dir(&self) -> &Path`, `pub fn pid_of(&self, name: &str) -> String`, `pub fn set(&self, name: &str, text: &str)`, `pub fn read(&self, name: &str) -> String`, `pub fn calls(&self) -> Vec<FakeSbxCall>`, `pub fn forbidden_ran(&self) -> bool`; `pub struct FakeSbxCall { pub args: Vec<String>, pub env: Vec<String>, pub set: BTreeMap<String, String>, pub stdin: bool }`.

- [ ] **Step 1: Write the failing tests.** `env.rs`:

```rust
#[test]
fn sbx_is_given_its_allowlist_telemetry_off_and_a_turn_s_plain_routes_only() {
    let snapshot = [
        ("PATH", "/usr/bin"), ("HOME", "/path/to/home"), ("USER", "someone"), ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
        ("DOCKER_PASSWORD", "5ecret-d0cker"), ("AWS_SECRET_ACCESS_KEY", "5ecret-aws"), ("XDG_RUNTIME_DIR", "/run/user/1000"),
    ].map(|(n, v)| (OsString::from(n), OsString::from(v)));
    let mac = SbxEnv::from_snapshot(snapshot.clone(), false);
    let names = |env: Vec<(OsString, OsString)>| env.into_iter().map(|(n, _)| n.into_string().unwrap()).collect::<Vec<_>>();
    assert_eq!(names(mac.call_env(&[])), ["PATH", "HOME", "USER", "SBX_NO_TELEMETRY"]);
    let linux = SbxEnv::from_snapshot(snapshot, true);
    assert_eq!(names(linux.call_env(&[])), ["PATH", "HOME", "USER", "XDG_RUNTIME_DIR", "SBX_NO_TELEMETRY"]);
    let plain = [("LOG_LEVEL".to_owned(), OsString::from("debug")), ("HOME".to_owned(), OsString::from("/elsewhere"))];
    let with = linux.call_env(&plain);
    assert_eq!(names(with.clone()), ["PATH", "HOME", "USER", "XDG_RUNTIME_DIR", "SBX_NO_TELEMETRY", "LOG_LEVEL"]);
    assert!(with.iter().any(|(n, v)| n == "HOME" && v == "/path/to/home"));
    assert_eq!(linux.user_home(), Some(Path::new("/path/to/home")));
}
```

`check.rs`:

```rust
#[test]
fn the_check_reads_three_checks_and_one_refused_line_only() {
    let doc = br#"{"version":"v0.55.0","checks":[
        {"id":"daemon","name":"d","status":"pass","message":"m","hint":"","detail":""},
        {"id":"authentication","name":"a","status":"pass","message":"m","hint":"","detail":""},
        {"id":"global-network-policy","name":"g","status":"pass","message":"m","hint":"","detail":""},
        {"id":"binary-version","name":"b","status":"warn","message":"m","hint":"","detail":""}],
        "summary":{"pass":3,"warn":1,"fail":0,"skip":0}}"#;
    let checks = three_checks(doc).unwrap();
    assert_eq!(checks.len(), 3);
    assert_eq!(state_of(Some(&checks), None), SandboxState::Ready);
    let no_daemon = br#"{"checks":[{"id":"daemon","status":"fail"},{"id":"authentication","status":"skip"},{"id":"global-network-policy","status":"skip"}]}"#;
    let checks = three_checks(no_daemon).unwrap();
    assert_eq!(state_of(Some(&checks), Some("error: not signed in to Docker")), SandboxState::NotSignedIn);
    assert_eq!(state_of(Some(&checks), Some("error: something else")), SandboxState::Unknown);
    assert_eq!(state_of(None, None), SandboxState::Unknown);
    assert_eq!(three_checks(b"not json"), None);
}

#[test]
fn a_version_is_the_first_word_that_reads_as_one() {
    assert_eq!(version_of("sbx version v0.55.0 (abc123)").as_deref(), Some("0.55.0"));
    assert_eq!(version_of("0.56.1\n").as_deref(), Some("0.56.1"));
    assert_eq!(version_of("no version here"), None);
}
```

`tests/docker_sandbox.rs` (`fake-sbx` through `FakeSbx`; `Paths { home }` under `CARGO_TARGET_TMPDIR`; the `SbxEnv` from a snapshot holding `SSH_AUTH_SOCK`, `DOCKER_PASSWORD` and `AWS_SECRET_ACCESS_KEY` with invented values):

```rust
#[tokio::test]
async fn every_sbx_call_carries_only_sbx_s_environment() {
    let t = T::new();
    assert_eq!(check_sbx(t.sbx.file(), &t.config).await.state, SandboxState::Ready);
    t.sbx.set("diagnose", NO_DAEMON);
    t.sbx.set("policy-ls-err", "error: not signed in to Docker\n  try: sbx login\n");
    assert_eq!(check_sbx(t.sbx.file(), &t.config).await.state, SandboxState::NotSignedIn);
    for call in t.sbx.calls() {
        assert_eq!(call.args.first().map(String::as_str), Some("--no-input"), "{:?}", call.args);
        for name in names_of(&call) {
            assert!(SBX_ENV_ALLOWLIST.contains(&name) || SBX_LINUX_ENV.contains(&name) || name == "SBX_NO_TELEMETRY", "{name}");
        }
        assert_eq!(call.set.get("SBX_NO_TELEMETRY").map(String::as_str), Some("1"));
    }
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_value_goes_on_stdin_and_a_dropped_stdout_is_never_read() {
    let t = T::new();
    let out = call_sbx(t.sbx.file(), SbxCall { args: args(&["secret", "set", "anthropic", "--sandbox", "sa-000000-000000000000"]), cwd: t.home(), env: t.config.env.call_env(&[]), stdin: Some(b"5ecret-key-0042\n".to_vec()), stdout: SbxOut::Drop, timeout: SBX_CALL_FOR }).await.unwrap();
    assert_eq!(out.code, Some(0));
    assert!(out.stdout.is_empty());
    assert!(t.sbx.calls().last().unwrap().stdin);
}

#[tokio::test]
async fn a_call_past_its_time_is_killed_with_its_group() {
    let t = T::new();
    t.sbx.set("hang", "--version");
    let started = std::time::Instant::now();
    let out = call_sbx(t.sbx.file(), SbxCall { args: args(&["--version"]), cwd: t.home(), env: t.config.env.call_env(&[]), stdin: None, stdout: SbxOut::Keep { max: 1024 }, timeout: Duration::from_millis(500) }).await;
    assert_eq!(out.err(), Some(SbxCallError::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(10), "a time-out of 500 ms took longer than 10 s");
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}
```

(`names_of(&FakeSbxCall)`: the call's names less `PWD`, `OLDPWD`, `SHLVL` and `_`, which the shell sets itself, as `box_sandbox.rs`' `names_of`. `fake-sbx`'s `hang` holds a subcommand word, as `fake-box`'s does: that call starts `sleep 600`, writes its pid to `hang.child.pid`, then its own to `hang.pid`, and waits; `FakeSbx::pid_of` reads one. `NO_DAEMON` is the no-daemon document above as a `const`.)

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib docker_sandboxes` and `nice -n 10 cargo test -p smithagents-server --test docker_sandbox`: they do not compile.
- [ ] **Step 3: Implement** as the Interfaces say. The module doc of `docker_sandboxes`: "Docker Sandboxes (`sbx`): one sandbox per agent, a clone of the repository or the agent's folder, started for each turn and stopped after it. Every call begins `--no-input` and is given only sbx's own environment; a value reaches sbx on stdin only; nothing sbx prints is logged."
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-test-support`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagents-test-support`).
- [ ] **Step 5: Commit** — `feat(server): sbx's environment, its runner and its check, with fake-sbx`.

### Task 6: The sandbox's making and removal

Decisions 3 (the removal of `refs/sandboxes/N/`), 4, 5, 16 and 23 (rows 6, 9, 10 and 17 of "Every git call in a person's repository": every git call here goes through `HostGit` with sbx's environment); calls 3, 27 and 28. Holds the repository's lock (Task 1) around `create`, `stop`, `rm` and the refs' deletion. `crates/server/src/engine/container.rs` is read only (`Identity`, `DEFAULT_NAME`, `DEFAULT_EMAIL`).

**Files:**
- Create: `crates/server/src/sandbox/docker_sandboxes/name.rs` (`sandbox_name`, `id12` reused from `strands_box::profile`), `state.rs` (`AgentFile`), `create.rs` (`create_args`, `git_args`, `make_sandbox`, `remove_sandbox`, the sentences); `mod.rs` gains `pub mod create; pub mod name; pub mod state;`
- Modify: `crates/server/src/git/sandbox.rs` (`HostGit::{identity, borrows_objects, delete_refs_under}`; their tests)
- Modify: `crates/server/tests/bin/fake-sbx` (`create`, `run -d`, `stop`, `rm`, `exec` of `git`)
- Modify: `tools/test-support/src/fake_sbx.rs` (`FakeSbx::clone_of`, `FakeSbx::running`, `FakeSbx::calls_named`, `FakeSbxCall::word` (the first argument after `--no-input`, or `upload-pack`))
- Modify: `crates/server/tests/docker_sandbox.rs` (tests)

**Interfaces:**
- Consumes: `SandboxedAgent`, `SandboxRefusal`, `SandboxCode::{FolderRefused, SetupFailed}`, `HostGit::{open, branch_commit}`, `Unguarded` (Tasks 1, 3), `Identity::or_default`, `RepoLocks` (Task 1), `call_sbx`, `SbxConfig`, `record::home_as_tilde`, `paths::{write_private_file, replace_private_file}`.
- Produces:
  - `name.rs`: `#[must_use] pub fn sandbox_name(home: &Path, id: AgentId) -> String` (`sa-<h6>-<id12>`); `#[must_use] pub fn is_sandbox_name(text: &str) -> bool` (`sa-`, 6 hex, `-`, 12 hex).
  - `state.rs`: `#[derive(Clone, PartialEq, Serialize, Deserialize)] pub struct AgentFile { pub name: String, pub repository: Option<PathBuf>, pub branch: Option<String>, pub last_fetch: Option<String>, pub moving_to: Option<String>, pub totals: Option<serde_json::Value>, pub placeholders: Vec<(String, String)>, pub secrets_held: bool }` (`Debug` by hand: the name's presence and counts only); `pub fn file_of(paths: &Paths, id: AgentId) -> PathBuf` (`<home>/sandboxes/<id>.json`); `pub async fn read(paths: &Paths, id: AgentId) -> Option<AgentFile>`; `pub async fn write(paths: &Paths, id: AgentId, file: &AgentFile) -> std::io::Result<()>` (`replace_private_file`, the folder made private first); `pub async fn forget(paths: &Paths, id: AgentId)` (the file and the empty `<home>/sandboxes/<id>/`, each when there); `pub async fn every(paths: &Paths) -> Vec<(AgentId, AgentFile)>` (each `<uuid>.json` that reads).
  - `create.rs`: `pub const SBX_MAX_CPUS: usize = 4; pub const SBX_MAX_MEMORY_MIB: u64 = 8192;` (the caps), `pub const SBX_CPUS_UNREAD: usize = 2; pub const SBX_MEMORY_MIB_UNREAD: u64 = 4096;`; `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct SandboxSize { pub cpus: usize, pub memory_mib: u64 }`; `#[must_use] pub fn sandbox_size(cpus: Option<usize>, memory: Option<MemoryReading>) -> SandboxSize` (the smaller of the cap and the reading, `memory` being half of `total_bytes` in whole MiB; a missing reading or one of 0 is the unread value); `#[must_use] pub fn create_args(name: &str, folder: &Path, clone: bool, size: SandboxSize) -> Vec<String>` (`--cpus <cpus> --memory <memory_mib>m`); `#[must_use] pub fn git_args(name: &str, repository: &Path, git: &[&str]) -> Vec<String>` (`exec -w <repository> N -- git -c core.hooksPath=/dev/null -c core.fsmonitor=false <git>`); `#[must_use] pub fn start_args(name: &str) -> Vec<String>`, `stop_args`, `rm_args`; `#[must_use] pub fn line_of(stderr: &str, user_home: Option<&Path>, max: usize) -> String` (the last line beginning `error: `, without it, else the last line that does not begin with a space, `✓` or `○`, else empty; the home `~`; at most `max` characters; no `.` at its end); `pub async fn make_sandbox(file: &Path, config: &SbxConfig, locks: &RepoLocks, agent: &SandboxedAgent) -> Result<(), SandboxRefusal>`; `pub async fn remove_sandbox(file: &Path, config: &SbxConfig, locks: &RepoLocks, id: AgentId) -> Result<(), SandboxRefusal>`.
  - `HostGit` (`git/sandbox.rs`): `pub async fn identity(&self) -> Result<(Option<String>, Option<String>), GitError>` (as `git::commit_identity`: `rev-parse --git-dir`, then `config --get user.name` and `config --get user.email`, an exit 1 being a key not set, an empty value `None`); `pub async fn borrows_objects(&self) -> Result<bool, GitError>` (whether `git_folder()`'s `objects/info/alternates` exists, read with `symlink_metadata`: any entry counts); `pub async fn delete_refs_under(&self, prefix: &str) -> Result<usize, GitError>` (`prefix` must be `refs/sandboxes/<sandbox name>/`, else `UnsafeArgument`; `for-each-ref --format=%(refname) <prefix>` then `update-ref -d` for each; the count deleted).
- `make_sandbox`, in order: a path that is not text (the folder agent's folder, the worktree agent's repository) is refused `SetupFailed` (`a path SmithAgents must give git is not valid text`), before anything is written or run; a folder agent (`agent.branch` is `None`) whose `<folder>/.git` is a file is refused `FolderRefused` with the sentence, before anything runs; for a worktree agent, with no way back (the way back's `upload_pack_command` has no words: off macOS, with no home folder, or with a home or sbx file that is not text) it is refused `SetupFailed` with the LINE `why_no_words` gives, as the way back's own refusal does, before anything runs; then `HostGit::open(repository, Some(&config.env.call_env(&[])))` (refused: `Docker Sandboxes could not set up this agent: LINE.`, `Unguarded::line`) and `borrows_objects` (`true`: refused with `this repository borrows another repository's objects`, since no way back could run, Decision 23 guard 4; a failed read: refused with `the repository's git configuration could not be read`), before anything runs; the agent's file is written (`name`, `repository` and `branch` for a worktree agent, `last_fetch` = `branch_commit(branch)` through that `HostGit`), refused `its file could not be written`; `create` (worktree: `--clone`, the repository, and from here to the `stop` below one hold of the repository's lock, so no exec of the making starts the sandbox unguarded; folder: the folder, no lock; the size `sandbox_size(config.cpus, config.probe.memory())`, read at this call), bounded by `SBX_CREATE_FOR`, in `agent.folder`; a failure (non-zero, time-out) runs `rm --force` once (any answer), forgets the file and answers `Docker Sandboxes could not set up this agent: LINE.` (`line_of`, the person's home `~`, at most 200; `its sandbox did not answer in time` for a time-out). A worktree agent then gets, in the running sandbox, `git config user.name <name>`, `git config user.email <email>` (from that `HostGit`'s `identity()` through `Identity::or_default`; a failed read gives the defaults) and `git switch -c <branch> <last_fetch>`; a failure removes as above with `its branch could not be made in its sandbox`. Last, `stop`, and the lock is let go; a failure removes as above with `its sandbox could not be stopped`.
- `make_sandbox` takes the lock with `lock` (the making's own wait, Decision 1); `remove_sandbox` with `lock_within(config.repo_wait)`, refused `SetupFailed` (`its repository is busy with another sandbox`) past it, left to the sweep.
- `remove_sandbox`: `rm --force` (under the repository's lock when the file names one); on exit 0, for a file with a repository, under the lock, `HostGit::open(repository, Some(&config.env.call_env(&[])))` and `delete_refs_under("refs/sandboxes/<N>/")` (a refused opening or a failed deletion leaves the refs, which hold only the sandbox's commits, logged by agent id), then `forget`; a non-zero exit or a time-out keeps the file and answers `SetupFailed` (`could not remove its sandbox`), which the service logs as left to the sweep.
- `fake-sbx`: `create --name N … [--clone] claude <path>`: with `--clone`, a real `git clone --quiet --no-hardlinks <path> <control>/sandboxes/N/clone` (the clone's `.git/objects/info/alternates` names `<path>/.git/objects`, as `--clone` borrows; the clone gets no identity: `git config --unset` of both in it), then as a start (below); without it, `<control>/sandboxes/N/folder` holds the path; it records `N` in `sandboxes/N/created` and is RUNNING after (`running` holds `N`); `create-exit` (a number) prints `create-err` (else `  ✓ workspace — Git repository at /path/to/repo` then `error: could not create sandbox`) on stderr and exits with it, making nothing. A start (`run -d --name N`, and `create`): `N` into `running`; for a clone sandbox, the host repository's `.git/config` gains `remote.sandbox-N.url = /sandbox/N` (as sbx writes it; Task 9's `upload-pack` arm maps that path to the clone), `remote.sandbox-N.fetch` `+refs/heads/*:refs/remotes/sandbox-N/*` and `+refs/heads/*:refs/sandboxes/N/*` (with real `git config --add`). `stop N`: `N` out of `running`; any process it started for `N` (its `pids` file) killed; the remote's section removed with `git config --remove-section` and each ref under `refs/remotes/sandbox-N/` deleted; `refs/sandboxes/N/` left. `rm --force N`: a stop, then `sandboxes/N` removed; `rm-exit` (a number) makes it fail. `exec [-i] -w W [-e …] N -- git …`: runs real `git` in the clone (`W` must be the host repository's path, mapped to the clone) or in the folder; an exec of a stopped sandbox starts it and prints `✓ sandbox N — started` on stderr; missing `-w` prints `fake-sbx: exec without -w` and exits 2.
- `FakeSbx::clone_of(&self, name: &str) -> PathBuf`, `FakeSbx::running(&self) -> Vec<String>`, `FakeSbx::calls_named(&self, word: &str) -> Vec<FakeSbxCall>`, `FakeSbxCall::word(&self) -> String`.
- The test harness `T` gains `T::with_repo_on(probe: Arc<dyn MachineProbe>, cpus: Option<usize>)`; `T::with_repo` is it with `ScriptedProbe::plenty()` and `Some(8)`.

- [ ] **Step 1: Write the failing tests** — unit tests in `create.rs` (exact lists), `name.rs`, `state.rs`; then in `tests/docker_sandbox.rs` (a repository `alpha` with an invented identity in its own config, `Test User` / `test@example.invalid`, its branch `agent/mercury-1a2b3c4d` made at `main`, a `SandboxedAgent` for it as Task 3 places it):

```rust
#[test]
fn the_create_and_exec_lists_are_exact() {
    let size = SandboxSize { cpus: 4, memory_mib: 8192 };
    assert_eq!(create_args("sa-0a1b2c-0123456789ab", Path::new("/path/to/alpha"), true, size), args(&["create", "--name", "sa-0a1b2c-0123456789ab", "--cpus", "4", "--memory", "8192m", "--skills=off", "--clone", "claude", "/path/to/alpha"]));
    assert_eq!(create_args("sa-0a1b2c-0123456789ab", Path::new("/path/to/notes"), false, size), args(&["create", "--name", "sa-0a1b2c-0123456789ab", "--cpus", "4", "--memory", "8192m", "--skills=off", "claude", "/path/to/notes"]));
    assert_eq!(git_args("sa-0a1b2c-0123456789ab", Path::new("/path/to/alpha"), &["status", "--porcelain"]), args(&["exec", "-w", "/path/to/alpha", "sa-0a1b2c-0123456789ab", "--", "git", "-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "status", "--porcelain"]));
    assert_eq!(start_args("sa-0a1b2c-0123456789ab"), args(&["run", "-d", "--name", "sa-0a1b2c-0123456789ab"]));
    assert_eq!(rm_args("sa-0a1b2c-0123456789ab"), args(&["rm", "--force", "sa-0a1b2c-0123456789ab"]));
}

#[test]
fn the_size_is_the_machine_s_under_the_caps() {
    const GIB: u64 = 1024 * 1024 * 1024;
    let reading = |total: u64| Some(MemoryReading { available_bytes: total / 4, total_bytes: total });
    assert_eq!(sandbox_size(Some(16), reading(64 * GIB)), SandboxSize { cpus: 4, memory_mib: 8192 });
    assert_eq!(sandbox_size(Some(2), reading(6 * GIB)), SandboxSize { cpus: 2, memory_mib: 3072 });
    assert_eq!(sandbox_size(None, None), SandboxSize { cpus: 2, memory_mib: 4096 });
    assert_eq!(sandbox_size(Some(8), reading(0)), SandboxSize { cpus: 4, memory_mib: 4096 });
}

#[tokio::test]
async fn the_create_is_given_the_size_its_probe_reads() {
    // A large machine, a small one and no reading, each through a probe the test gives.
    for (cpus, total, want) in [(Some(16), Some(64u64 << 30), ["4", "8192m"]), (Some(2), Some(6u64 << 30), ["2", "3072m"]), (None, None, ["2", "4096m"])] {
        let probe = ScriptedProbe::plenty();
        probe.set_memory(total.map(|total| MemoryReading { available_bytes: total / 4, total_bytes: total }));
        let t = T::with_repo_on(Arc::new(probe), cpus);
        make_sandbox(t.sbx.file(), &t.config, &t.locks, &t.worktree_agent()).await.unwrap();
        let create = t.sbx.calls_named("create").pop().unwrap();
        let at = |flag: &str| create.args[create.args.iter().position(|a| a == flag).unwrap() + 1].clone();
        assert_eq!([at("--cpus"), at("--memory")], want);
    }
}

#[tokio::test]
async fn a_worktree_agent_s_sandbox_is_a_clone_on_its_branch_with_the_person_s_identity_and_stopped() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent).await.unwrap();
    let name = sandbox_name(&t.paths.home, agent.id);
    let clone = t.sbx.clone_of(&name);
    assert_eq!(t.git_in(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "agent/mercury-1a2b3c4d");
    assert_eq!(t.git_in(&clone, &["config", "--local", "user.name"]), "Test User");
    assert_eq!(t.git_in(&clone, &["config", "--local", "user.email"]), "test@example.invalid");
    assert!(t.sbx.running().is_empty(), "the sandbox runs after its making");
    assert!(!t.git(&["config", "--list"]).contains(&format!("remote.sandbox-{name}")));
    let file = state::read(&t.paths, agent.id).await.unwrap();
    assert_eq!(file.last_fetch, Some(t.git(&["rev-parse", "main"])));
    // The repository's own config never gains an identity.
    assert_eq!(t.git(&["config", "--local", "--get-all", "user.name"]), "Test User");
}

#[tokio::test]
async fn a_linked_worktree_folder_is_refused_before_sbx_runs() {
    let t = T::with_repo();
    let linked = t.linked_worktree("side");
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &t.folder_agent(&linked)).await.unwrap_err();
    assert_eq!(refused.code, SandboxCode::FolderRefused);
    assert_eq!(refused.sentence, "Docker Sandboxes cannot guard this folder: it is a linked worktree, whose git folder is outside it. Choose the worktree isolation for this repository.");
    assert!(t.sbx.calls().is_empty());
}

#[tokio::test]
async fn a_failed_create_removes_what_it_made_and_says_sbx_s_line() {
    let t = T::with_repo();
    t.sbx.set("create-exit", "1");
    t.sbx.set("create-err", &format!("  ✓ workspace — Git repository at {}\nerror: no space left under {}/x\n", t.repo.display(), t.user_home.display()));
    let agent = t.worktree_agent();
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent).await.unwrap_err();
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(refused.sentence, "Docker Sandboxes could not set up this agent: no space left under ~/x.");
    assert_eq!(t.sbx.calls().last().unwrap().args, rm_args(&sandbox_name(&t.paths.home, agent.id)));
    assert!(state::read(&t.paths, agent.id).await.is_none());
}

#[tokio::test]
async fn removal_deletes_the_fetched_refs_only_after_rm_answered() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent).await.unwrap();
    let name = sandbox_name(&t.paths.home, agent.id);
    t.git(&["update-ref", &format!("refs/sandboxes/{name}/agent/mercury-1a2b3c4d"), "main"]);
    t.sbx.set("rm-exit", "1");
    assert!(remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id).await.is_err());
    assert!(!t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty(), "a refused rm took the refs");
    assert!(state::read(&t.paths, agent.id).await.is_some());
    t.sbx.set("rm-exit", "");
    remove_sandbox(t.sbx.file(), &t.config, &t.locks, agent.id).await.unwrap();
    assert!(t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty());
    assert!(state::read(&t.paths, agent.id).await.is_none());
    assert_eq!(t.git(&["rev-parse", "agent/mercury-1a2b3c4d"]), t.git(&["rev-parse", "main"]), "the agent's branch stays");
}
```

Plus `a_folder_agent_s_sandbox_mounts_its_folder` (the `create` list has no `--clone`; no `git config` and no `switch` call; stopped after), `a_failed_switch_removes_the_sandbox` (`fake-sbx`'s `exec-git-exit` file fails the `switch`; sentence `… its branch could not be made in its sandbox.`; `rm --force` called; file forgotten), `the_repository_lock_is_held_around_create` (with the repository's lock held by the test, `make_sandbox` makes no call within 300 ms; after the drop it ends), and `a_repository_that_borrows_objects_is_refused_before_sbx_runs` (an `objects/info/alternates` file in the repository's git folder: `SetupFailed`, `Docker Sandboxes could not set up this agent: this repository borrows another repository's objects.`, no call made, no file written).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib docker_sandboxes` and `nice -n 10 cargo test -p smithagents-server --test docker_sandbox`.
- [ ] **Step 3: Implement** as the Interfaces say. Every sbx call goes through `call_sbx` with `config.env.call_env(&[])`. Nothing sbx printed is logged; a refusal is logged by the service by its code.
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-test-support`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagents-test-support`).
- [ ] **Step 5: Commit** — `feat(server): a Docker sandbox made as a clone on its branch or on its folder, and removed with its fetched refs`.

### Task 7: A turn's pieces: the start, the key, the custom secrets, the exec and its stderr

Decisions 6, 19 and 20; calls 10, 23 and 26. Holds the repository's lock around `run -d` only. **Built only after the coordinator's batch (Decision 22).** A key's removal (Task 9) is read from its exit only because the batch shows, through `sbx inspect`'s `auth_mode`, that an exit 0 of `secret rm anthropic --sandbox N -f` removes a key set here, on a running and on a stopped sandbox; if the batch shows otherwise, this task and Task 9 are ruled again before they are built.

**Files:**
- Create: `crates/server/src/sandbox/docker_sandboxes/turn.rs` (unit tests); `mod.rs` gains `pub mod turn;`
- Modify: `crates/server/src/sandbox/mod.rs` (`SandboxRun::env`'s doc only, Decision 20)
- Modify: `crates/server/tests/bin/fake-sbx` (`secret set`, `secret set-custom`, `exec -i … -- claude`)
- Modify: `tools/test-support/src/fake_sbx.rs` (`FakeSbx::with_claude`, `FakeSbx::secrets_of`)
- Modify: `crates/server/tests/docker_sandbox.rs` (tests)

**Interfaces:**
- Consumes: `call_sbx`, `args`, `SbxConfig`, `SbxEnv::call_env`, `AgentFile`, `start_args`, `line_of`, `RepoLocks`, `InjectRoute`, `RouteHeader`, `StderrSorter`, `StderrLine`, `id12` (Strands Box's, reused).
- Produces:
  - `pub const SBX_KEY_STAND_IN: &str = "sk-ant-api03-smithagents-stand-in";` `pub const KEY_VARIABLE: &str = "ANTHROPIC_API_KEY";`
  - `pub async fn start_sandbox(file: &Path, config: &SbxConfig, locks: &RepoLocks, state: &AgentFile) -> Result<(), SandboxRefusal>`: `run -d --name N` under the repository's lock (`lock_within(config.repo_wait)`) when `state.repository` is `Some`, bounded by `SBX_CALL_FOR`; refused `SetupFailed` `Docker Sandboxes could not start this agent's sandbox: LINE.` (`its sandbox did not answer in time` for a time-out; `its repository is busy with another sandbox` when the lock was not had in time, and no call is made).
  - `pub async fn give_key(file: &Path, config: &SbxConfig, name: &str, key: &str) -> Result<(), SandboxRefusal>`: `secret set anthropic --sandbox N`, `key` and a newline on stdin, stdout `Drop`; refused `Docker Sandboxes could not give this agent's sandbox its key: LINE.` An empty `key` is refused so with `no key was given`, and no call is made.
  - `#[must_use] pub fn set_custom_args(name: &str, route: &InjectRoute, id: AgentId) -> Vec<String>`; `#[must_use] pub fn placeholder_of(stdout: &str, id: AgentId) -> Option<String>` (the text after `Generated placeholder:` on its line, trimmed, only when it starts `sa-<id12>-`, holds only ASCII letters, digits, `-` and `_`, and is at most 128 bytes); `pub async fn set_custom(file: &Path, config: &SbxConfig, name: &str, id: AgentId, route: &InjectRoute, value: &str) -> Option<String>` (the value on stdin with no newline, stdout kept up to 64 KiB and read for the placeholder only, then dropped; `None` on any refusal, time-out or unread placeholder; never logs).
  - `#[must_use] pub fn exec_args(name: &str, work: &Path, placeholders: &[(String, String)], plain: &[String], program_args: Vec<String>) -> Vec<String>`: `--no-input exec -i -w <work> -e ANTHROPIC_API_KEY=<SBX_KEY_STAND_IN>`, then `-e NAME=<placeholder>` for each placeholder in order, then `-e NAME` for each plain name, then `N -- claude` and `program_args`.
  - `#[must_use] pub fn work_folder(agent: &SandboxedAgent) -> &Path`: `agent.repository` for a worktree agent (`agent.isolation == Isolation::Worktree`), else `agent.folder`.
  - `pub struct SbxSorter { error: Option<String>, after_error: bool, user_home: Option<PathBuf> }`, `impl SbxSorter { #[must_use] pub fn new(user_home: Option<PathBuf>) -> SbxSorter }`, `impl StderrSorter for SbxSorter`: a line whose first non-space character is `✓` or `○` is `Dropped`; a line beginning `error: ` is `ToolError`, the first one the sentence `Docker Sandboxes could not run the agent: LINE.` (`line_of`'s rule, at most 300 characters); a line beginning two spaces right after an error line is `Dropped` (sbx's `  try: …`); every other line is `Program`. It never sets `run_id`.
  - `pub const NO_CLAUDE: &str = "This agent's sandbox has no claude. Close the agent and make a new one.";` `#[must_use] pub fn exit_sentence(code: i32) -> Option<&'static str>` (`NO_CLAUDE` for 127).
  - `fake-sbx`: `secret set anthropic --sandbox N` reads stdin to its end and writes `secrets/N/anthropic` holding `set` (never the value); `secret-set-exit` fails it with `secret-set-err` on stderr. `secret set-custom --sandbox N --host H… --env NAME --placeholder P --value-stdin`: reads stdin, makes a placeholder by putting six hex digits for `{rand}` in `P`, writes `secrets/N/custom/<placeholder>` holding `NAME` and the hosts (never the value), and prints R-S10's two stdout lines and its stderr line with that placeholder; `set-custom-exit` fails it. `exec -i -w W [-e …] N -- claude ARGS`: each `-e NAME=VALUE` whose value is neither `SBX_KEY_STAND_IN` nor a placeholder of `secrets/N/custom/` makes it print `fake-sbx: a value reached exec` on stderr and exit 3 (the test sees exit 3); the program is `claude`'s control file (`FakeSbx::with_claude`, the tree's `fake-claude`), run in the clone (`W` mapped) or the folder, in a process group of its own (so a TERM to the client's group does not reach it, as with sbx), with the client's stdin, given only `PATH=/usr/bin:/bin`, `HOME=/home/agent` and the `-e` variables (a bare `-e NAME` copies the client's value); its pid is added to `sandboxes/N/pids`; the client waits for it and exits with its status; a TERM to the client makes the client print `error: context canceled` on stderr and exit 1, leaving the program running. An exec on a sandbox not in `running` starts it first and prints `✓ sandbox N — started` on stderr.
  - `FakeSbx::with_claude(&self, program: &Path)`, `FakeSbx::secrets_of(&self, name: &str) -> Vec<String>` (the file names under `secrets/N/`, `custom/…` included).

- [ ] **Step 1: Write the failing tests.** `turn.rs`:

```rust
#[test]
fn the_turn_s_exec_list_is_exact() {
    let placeholders = [("GH_TOKEN".to_owned(), "sa-0123456789ab-0a1b2c".to_owned())];
    let plain = ["LOG_LEVEL".to_owned()];
    let program = vec!["-p".to_owned(), "--output-format".to_owned(), "stream-json".to_owned()];
    assert_eq!(
        exec_args("sa-0a1b2c-0123456789ab", Path::new("/path/to/alpha"), &placeholders, &plain, program),
        args(&["exec", "-i", "-w", "/path/to/alpha", "-e", "ANTHROPIC_API_KEY=sk-ant-api03-smithagents-stand-in", "-e", "GH_TOKEN=sa-0123456789ab-0a1b2c", "-e", "LOG_LEVEL", "sa-0a1b2c-0123456789ab", "--", "claude", "-p", "--output-format", "stream-json"])
    );
}

#[test]
fn a_custom_secret_s_list_is_exact_and_names_no_value() {
    let id = AgentId(uuid::Uuid::parse_str("01234567-89ab-cdef-0123-456789abcdef").unwrap());
    let route = InjectRoute { variable: "GH_TOKEN".into(), hosts: vec!["api.github.com".into(), "uploads.github.com".into()], header: RouteHeader::Bearer };
    assert_eq!(set_custom_args("sa-0a1b2c-0123456789ab", &route, id), args(&["secret", "set-custom", "--sandbox", "sa-0a1b2c-0123456789ab", "--host", "api.github.com", "--host", "uploads.github.com", "--env", "GH_TOKEN", "--placeholder", "sa-0123456789ab-{rand}", "--value-stdin"]));
}

#[test]
fn a_placeholder_is_read_only_in_its_own_shape() {
    let id = AgentId(uuid::Uuid::parse_str("01234567-89ab-cdef-0123-456789abcdef").unwrap());
    let out = "Created custom secret sa-0123456789ab-0a1b2c for target api.github.com env GH_TOKEN (sa-0a1b2c-0123456789ab)\nGenerated placeholder:  sa-0123456789ab-0a1b2c\n";
    assert_eq!(placeholder_of(out, id).as_deref(), Some("sa-0123456789ab-0a1b2c"));
    for bad in ["Generated placeholder:  other-0a1b2c\n", "Generated placeholder:  sa-0123456789ab-0a 1b\n", "Generated placeholder:  sa-0123456789ab-$(x)\n", ""] {
        assert_eq!(placeholder_of(bad, id), None, "{bad}");
    }
}

#[test]
fn the_sorter_drops_sbx_s_lines_and_says_its_error() {
    let mut s = SbxSorter::new(Some(PathBuf::from("/path/to/home")));
    assert_eq!(s.line("✓ sandbox sa-0a1b2c-0123456789ab — started"), StderrLine::Dropped);
    assert_eq!(s.line("  ○ workspace"), StderrLine::Dropped);
    assert_eq!(s.line("a line of the program's"), StderrLine::Program);
    assert_eq!(s.line("error: could not reach /path/to/home/.sbx/sock"), StderrLine::ToolError);
    assert_eq!(s.line("  try: sbx login"), StderrLine::Dropped);
    assert_eq!(s.line("error: a second one"), StderrLine::ToolError);
    assert_eq!(s.sentence().as_deref(), Some("Docker Sandboxes could not run the agent: could not reach ~/.sbx/sock."));
    assert_eq!(exit_sentence(127), Some(NO_CLAUDE));
    assert_eq!(exit_sentence(1), None);
}
```

`tests/docker_sandbox.rs` (a made sandbox from Task 6's `make_sandbox`):

```rust
#[tokio::test]
async fn a_turn_s_start_gives_the_key_and_secrets_on_stdin_and_no_value_on_a_command_line() {
    let t = T::with_repo();
    let agent = t.worktree_agent();
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent).await.unwrap();
    let state = state::read(&t.paths, agent.id).await.unwrap();
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &state).await.unwrap();
    give_key(t.sbx.file(), &t.config, &state.name, "5ecret-key-0042").await.unwrap();
    let route = InjectRoute { variable: "GH_TOKEN".into(), hosts: vec!["api.github.com".into()], header: RouteHeader::Bearer };
    let placeholder = set_custom(t.sbx.file(), &t.config, &state.name, agent.id, &route, "5ecret-gh-0042").await.unwrap();
    assert!(placeholder.starts_with(&format!("sa-{}-", &agent.id.0.simple().to_string()[..12])));
    assert_eq!(t.sbx.running(), [state.name.clone()]);
    let secrets = t.sbx.secrets_of(&state.name);
    assert!(secrets.contains(&"anthropic".to_owned()));
    assert!(secrets.contains(&format!("custom/{placeholder}")));
    for call in t.sbx.calls() {
        let line = call.args.join(" ");
        assert!(!line.contains("5ecret"), "a value on a command line: {:?}", call.args.first());
    }
    assert!(!std::fs::read_to_string(t.sbx.dir().join("calls.log")).unwrap().contains("5ecret"));
}

#[tokio::test]
async fn a_refused_start_and_a_refused_key_say_sbx_s_line() {
    let t = T::with_made_sandbox().await;
    t.sbx.set("run-exit", "1");
    t.sbx.set("run-err", "error: the sandbox's virtual machine did not start\n");
    let refused = start_sandbox(t.sbx.file(), &t.config, &t.locks, &t.state().await).await.unwrap_err();
    assert_eq!(refused.sentence, "Docker Sandboxes could not start this agent's sandbox: the sandbox's virtual machine did not start.");
    t.sbx.set("secret-set-exit", "1");
    t.sbx.set("secret-set-err", "error: not signed in to Docker\n");
    let refused = give_key(t.sbx.file(), &t.config, &t.state().await.name, "5ecret-key-0042").await.unwrap_err();
    assert_eq!(refused.sentence, "Docker Sandboxes could not give this agent's sandbox its key: not signed in to Docker.");
    let calls = t.sbx.calls().len();
    assert!(give_key(t.sbx.file(), &t.config, &t.state().await.name, "").await.is_err());
    assert_eq!(t.sbx.calls().len(), calls, "an empty key reached sbx");
}

#[tokio::test]
async fn a_refused_custom_secret_gives_the_turn_nothing_for_it() {
    let t = T::with_made_sandbox().await;
    t.sbx.set("set-custom-exit", "1");
    let route = InjectRoute { variable: "GH_TOKEN".into(), hosts: vec!["api.github.com".into()], header: RouteHeader::Bearer };
    assert_eq!(set_custom(t.sbx.file(), &t.config, &t.state().await.name, t.agent.id, &route, "5ecret-gh-0042").await, None);
}
```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib docker_sandboxes` and `nice -n 10 cargo test -p smithagents-server --test docker_sandbox`.
- [ ] **Step 3: Implement** as the Interfaces say. `SandboxRun::env`'s doc becomes "The resolved environment; `before_turn` and `turn_command` read a value, for the names `routes` lets through."
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-test-support`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagents-test-support`).
- [ ] **Step 5: Commit** — `feat(server): a Docker turn's start, its key and secrets on stdin, its exec and its stderr`.

### Task 8: The record: the turn's differences of sbx's running totals

Decision 17; call 13. **Built only after the coordinator's batch (Decision 22)** has shown `policy log N --json --limit 0`'s top-level shape, from the plan's exact call: `totals_of` reads the two shapes below, and the batch's shape instead or as well when it differs (the coordinator rules the change); any other answer is an unreadable record. A blocked entry's shape stays unseen (ruled), so `blocked` is read tolerantly: an entry the reader does not recognise is counted as unreadable, never as allowed.

**Files:**
- Create: `crates/server/src/sandbox/docker_sandboxes/record.rs` (unit tests); `mod.rs` gains `pub mod record;`
- Modify: `crates/server/tests/bin/fake-sbx` (`policy log N --json --limit 0`)
- Modify: `crates/server/tests/docker_sandbox.rs` (one test)

**Interfaces:**
- Consumes: `call_sbx`, `SbxOut::Keep`, `RECORD_READ_FOR`, `RECORD_MAX_BYTES`, `ToolRecord`, `RecordEntry`.
- Produces:
  - `#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)] pub struct HostTotal { pub host: String, pub blocked: bool, pub count: u64, pub proxy_type: Option<String>, pub rule: Option<String>, pub reason: Option<String> }` (`Debug` by hand: `blocked` and `count` only).
  - `pub const RESET_NOTE: &str = "Counted since this sandbox was made, not for this turn alone.";`
  - `#[must_use] pub fn policy_log_args(name: &str) -> Vec<String>`; `#[must_use] pub fn totals_of(stdout: &[u8]) -> Option<(Vec<HostTotal>, u64)>`: a JSON array of per-host objects, or an object whose array members `allowed` and `blocked` hold them (anything else at the top is `None`); with each entry's totals, the count of entries that could not be read. An entry is read only with a string `host` and a non-negative integer `count`, and `proxy_type`, `rule`, `reason` (strings when present); no other member's value is read. It is blocked when it is under `blocked`, or, in an array, when it has `rule` or `reason`; it is allowed only under `allowed`, or, in an array, when its members are only those of the recorded allowed entry (`count`, `host`, `proxy_type`, `sandbox_id`, `first_seen`, `last_seen`). Any other entry (no `host`, a negative `count`, an unknown member in an array) is unreadable: counted, never taken as allowed.
  - `#[must_use] pub fn turn_record(now: &[HostTotal], unreadable: u64, before: Option<&[HostTotal]>) -> ToolRecord`: keyed by `(host, blocked)`; with `before`, each key whose count rose is an entry whose `count` is the rise; with none (the first turn), or when any key's count fell or a key of `before` is gone (sbx's log was reset), every total is an entry as it is and `note` is `RESET_NOTE` (none for the first turn). An entry's fields: `host`, `count`, `result` (`allowed` or `blocked`), and `proxy_type`, `rule`, `reason` when present; `denied` is `blocked`. `counts`: `{"hosts": {"allowed": <entries allowed>, "blocked": <entries blocked>}}`, and `"unreadable": <n>` beside them when this answer held `n` entries that could not be read (`turn_record` takes `n` as a third argument). `totals`: `now` as JSON.
  - `pub async fn read_totals(file: &Path, config: &SbxConfig, name: &str) -> Option<(Vec<HostTotal>, u64)>`: the call bounded by `RECORD_READ_FOR`, stdout kept up to `RECORD_MAX_BYTES`; a non-zero exit, a cut or an unreadable answer is `None`.
- `fake-sbx`: `policy log N --json --limit 0` prints `policy-log` (else `[]`) and exits with `policy-log-exit` (else 0).

- [ ] **Step 1: Write the failing tests.** `record.rs`:

```rust
fn total(host: &str, blocked: bool, count: u64) -> HostTotal {
    HostTotal { host: host.into(), blocked, count, proxy_type: Some("forward".into()), rule: blocked.then(|| "default".into()), reason: blocked.then(|| "not allowed".into()) }
}

#[test]
fn a_turn_s_entries_are_the_rises_since_the_last_turn() {
    let before = [total("api.anthropic.com", false, 10), total("telemetry.example.com", true, 2)];
    let now = [total("api.anthropic.com", false, 14), total("telemetry.example.com", true, 2), total("registry.npmjs.org", false, 3)];
    let ToolRecord::Read { entries, counts, totals, note } = turn_record(&now, 0, Some(&before)) else { panic!("unreadable") };
    let rows: Vec<_> = entries.iter().map(|e| (e.fields["host"].as_str().unwrap(), e.fields["count"].as_u64().unwrap())).collect();
    assert_eq!(rows, [("api.anthropic.com", 4), ("registry.npmjs.org", 3)]);
    assert_eq!(counts["hosts"]["allowed"], 2);
    assert_eq!(counts["hosts"]["blocked"], 0);
    assert_eq!(note, None);
    assert_eq!(totals.unwrap().as_array().unwrap().len(), 3);
}

#[test]
fn the_first_turn_is_the_totals_and_a_fall_is_a_reset() {
    let now = [total("api.anthropic.com", false, 5), total("telemetry.example.com", true, 1)];
    let ToolRecord::Read { entries, note, .. } = turn_record(&now, 0, None) else { panic!("unreadable") };
    assert_eq!(entries.len(), 2);
    assert!(entries[1].denied);
    assert_eq!(note, None);
    let before = [total("api.anthropic.com", false, 9)];
    let ToolRecord::Read { entries, note, .. } = turn_record(&now, 0, Some(&before)) else { panic!("unreadable") };
    assert_eq!(entries.len(), 2);
    assert_eq!(note.as_deref(), Some(RESET_NOTE));
}

#[test]
fn the_totals_are_read_in_either_shape_and_nothing_else() {
    let array = br#"[{"count":3,"first_seen":"t","last_seen":"t","host":"api.anthropic.com","proxy_type":"forward","sandbox_id":"s"},
                    {"count":1,"host":"telemetry.example.com","proxy_type":"forward","rule":"default","reason":"not allowed","sandbox_id":"s"}]"#;
    let (read, unreadable) = totals_of(array).unwrap();
    assert_eq!(unreadable, 0);
    assert_eq!(read.len(), 2);
    assert!(!read[0].blocked && read[1].blocked);
    let object = br#"{"allowed":[{"count":3,"host":"api.anthropic.com"}],"blocked":[{"count":1,"host":"telemetry.example.com"}]}"#;
    assert_eq!(totals_of(object).unwrap().0.len(), 2);
    for bad in [&b"not json"[..], br#"{"rows":[]}"#] {
        assert_eq!(totals_of(bad), None);
    }
    // An entry it cannot read is counted as unreadable, never as allowed.
    for odd in [&br#"[{"count":-1,"host":"h"}]"#[..], br#"[{"count":1}]"#, br#"[{"count":1,"host":"h","verdict":"deny"}]"#] {
        assert_eq!(totals_of(odd), Some((vec![], 1)));
    }
    let (read, unreadable) = totals_of(br#"{"allowed":[],"blocked":[{"count":2,"host":"h","verdict":"deny"}]}"#).unwrap();
    assert!(read[0].blocked && unreadable == 0);
}
```

`tests/docker_sandbox.rs`: `the_record_is_read_with_its_exact_list_and_a_refusal_is_unreadable` (`policy-log` set to the array above: two totals; the call's args are `policy_log_args(N)`; `policy-log-exit` 1 gives `None`).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib docker_sandboxes::record` and `nice -n 10 cargo test -p smithagents-server --test docker_sandbox the_record`.
- [ ] **Step 3: Implement** as the Interfaces say.
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-server --test docker_sandbox`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).
- [ ] **Step 5: Commit** — `feat(server): a Docker turn's record is the rise of sbx's totals since the last turn`.

### Task 9: The way back: stop first when the turn did not end by itself, fetch the branch, move it from where the daemon left it

Decisions 2, 3, 8 and 23 (guards 1 to 4; rows 6, 10 to 15 and 18 of "Every git call in a person's repository"); calls 7, 8 and 10. Review Focus 2, 3 and 6. **Built only after the coordinator's batch (Decision 22), which now also runs the fetch with sbx's stored words, plain and with the guards, and the guards' canaries on both gits;** the removals' exits are trusted as Task 7 says. **This task adds `HostGit` methods** (`crates/server/src/git/sandbox.rs`, this plan's own file; `git/exec.rs`, shared with and changed by `feat/hosts-through-plugins`, is read only).

**Files:**
- Modify: `crates/server/src/git/sandbox.rs` (`HostGit::{sandbox_address, fetch_sandbox_branch, ref_commit, branch_checked_out, move_branch}`; tests in its own module, the lazy fetch's guard among them)
- Create: `crates/server/src/sandbox/docker_sandboxes/back.rs` (`upload_pack_command`, `bring_back`, `remove_secrets`, `after_steps`, `STOPPING_STOP_FOR`, the said sentences); `mod.rs` gains `pub mod back;`
- Modify: `crates/server/src/service/mod.rs` (`AFTER_TURN_WHEN_STOPPING` joins the `pub use sandboxes::{…}` list, so the adapter and the tests read the service's bound)
- Modify: `crates/server/tests/bin/fake-sbx` (the start writes `remote.sandbox-N.uploadpack`; the `upload-pack` arm; `run -d` records whether a program of the sandbox still ran; `secret rm`)
- Modify: `tools/test-support/src/fake_sbx.rs` (`FakeSbxCall::inner_alive`)
- Modify: `crates/server/tests/docker_sandbox.rs` (tests)

**Interfaces:**
- Consumes: `HostGit::{open, branch_commit, borrows_objects}`, `Unguarded` (Tasks 1, 3, 6; `HostGit::command` stays inside `git`, so every call of this task is a method of this task's), `git::exec`'s `run`, `OUTPUT_MAX` (`pub(super)`, read only), `is_sandbox_name` (Task 6), `AgentFile`, `state::write`, `start_args`, `stop_args`, `read_totals`, `turn_record`, `RepoLocks::{lock_within, try_lock}`, `SbxConfig::repo_wait`, `AFTER_TURN_WHEN_STOPPING`.
- Produces:
  - `HostGit` (`git/sandbox.rs`), each through `HostGit::command`, so with Decision 23's guards and with the environment the `HostGit` was opened with (Docker's steps open it with `config.env.call_env(&[])`: sbx's environment, `GIT_OWN_ENV` and the guards' variables, so the fetch, which runs sbx's `uploadpack`, has no `SSH_AUTH_SOCK`): `pub async fn sandbox_address(&self, upload_pack: &str, sandbox: &str) -> Result<bool, GitError>` (guard 2: `ls-remote --upload-pack=<upload_pack> --get-url /sandbox/<sandbox>`; `true` only when its stdout is `/sandbox/<sandbox>` and one line end, byte for byte); `pub async fn fetch_sandbox_branch(&self, upload_pack: &str, sandbox: &str, branch: &str) -> Result<Option<String>, GitError>`: `fetch --no-tags --no-recurse-submodules --no-prune --no-write-fetch-head --no-auto-maintenance --upload-pack=<upload_pack> /sandbox/<sandbox> +refs/heads/<branch>:refs/sandboxes/<sandbox>/<branch>` (no remote's name, so no `remote.*` key is read for it), bounded by `SBX_CALL_FOR`, then `ref_commit` of the fetched ref (`None` when absent); it runs the fetch only (the address question and the alternates refusal are `bring_back`'s, so a test reaches each guard alone); `sandbox` must pass `is_sandbox_name` and `branch` `git::is_valid_branch_name`'s checks before git, else `UnsafeArgument`; `pub async fn ref_commit(&self, refname: &str) -> Result<Option<String>, GitError>` (one `for-each-ref` of that ref, only it byte for byte, as `branch_commit`); `pub async fn move_branch(&self, branch: &str, new: &str, old: &str) -> Result<(), GitError>`: `update-ref -m "smithagents: the sandbox's commits" refs/heads/<branch> <new> <old>` (both full commit ids, else `UnsafeArgument`); `pub async fn branch_checked_out(&self, branch: &str) -> Result<bool, GitError>`: whether `worktree list --porcelain -z` has a `branch refs/heads/<branch>` field.
  - `back.rs`: `#[must_use] pub fn upload_pack_command(file: &Path, name: &str, user_home: Option<&Path>) -> String`: sbx's command for the sandbox `name`, in the words the coordinator's batch records for 0.55.0, built from the sbx file the daemon's lookup found (each word quoted for the shell git hands it to), with `--no-input` among them only when the batch shows sbx accepts it there (S13); `pub const SAID_LEFT: &str` (`This computer's {branch} has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch}.`), `SAID_NOT_COPIED` (`The sandbox's commits on {branch} could not be copied to this computer: {line}. SmithAgents tries again after the next turn and when the agent is closed.`), `SAID_CANNOT_TELL` (`SmithAgents cannot tell where it last left this computer's {branch}, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch}.`), each filled by a small function.
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum Brought { Same, Moved, Left, NotCopied, CannotTell }`.
  - `pub async fn bring_back(file: &Path, config: &SbxConfig, locks: &RepoLocks, paths: &Paths, id: AgentId, state: &mut AgentFile, start_if_stopped: bool) -> (Brought, Option<String>)`: for a worktree agent only (`state.repository` and `state.branch`; a folder agent is `(Same, None)`), under the repository's lock, which it takes itself and holds for the fetch, the start and the move, every git call through one `HostGit::open(repository, Some(&config.env.call_env(&[])))` (Decision 23): a refused opening is `NotCopied` (LINE `Unguarded::line`); `borrows_objects` `true` is `NotCopied` (LINE `this repository borrows another repository's objects`, one constant shared with the making's; a failed read: on the way back `the repository's git folder could not be read`, at the making `the repository's git configuration could not be read`); with `words` = `upload_pack_command(…)`, `sandbox_address(words, name)` `false` is `NotCopied` (LINE `this repository's git configuration rewrites the sandbox's address`; a failure: git's last line); each before the fetch, so nothing is fetched. Then the fetch; when it fails and `start_if_stopped`, `run -d` once (through `call_sbx` and `start_args`, never `start_sandbox`, which takes the lock) and the fetch again; a failed fetch is `NotCopied` with `SAID_NOT_COPIED` (LINE: `the fetch from the sandbox failed`). Then, with `here` this computer's branch commit (`branch_commit`, the same `HostGit`; a failed read is `NotCopied`, git's last line) and `left` = `state.last_fetch` and `state.moving_to`: no `last_fetch` → `CannotTell`; `fetched == here` → `Same` (and `last_fetch = here`, `moving_to` none, written when it changed); `here` not in `left`, or `branch_checked_out` → `Left` with `SAID_LEFT`; else `moving_to = fetched` written, `move_branch(fetched, here)`, then `last_fetch = fetched` and no `moving_to` written: `Moved`. A refused `update-ref` (the branch moved between the read and the move) clears `moving_to` and is `Left`. A file that cannot be written before the move is `NotCopied` (`its file could not be written`), and the branch is not moved.
  - `pub async fn remove_secrets(file: &Path, config: &SbxConfig, name: &str, placeholders: &[(String, String)], until: Option<tokio::time::Instant>) -> bool`: `secret rm anthropic --sandbox N -f` first, then `secret rm --placeholder P --sandbox N -f` for each, stdout `Drop`, each bounded by `SBX_CALL_FOR` or by what is left before `until` (a call with nothing left is not made); `true` when every call was made and exited 0. Never takes the repository's lock (a removal does not write the repository).
  - `pub const STOPPING_STOP_FOR: Duration = Duration::from_millis(1000);`
  - `pub struct AfterSteps { pub record: ToolRecord, pub said: Option<String>, pub cleaned: bool }` (`Debug`: the record's and `cleaned`); `pub async fn after_steps(file: &Path, config: &SbxConfig, locks: &RepoLocks, paths: &Paths, id: AgentId, placeholders: &[(String, String)], turn: &SandboxTurnEnd) -> AfterSteps`, in this order: the agent's file (none: `Unreadable`, nothing said, `cleaned` false); **when `turn.stopping`** (the daemon's stop has begun; ruled, as amended): with `until` = now + `AFTER_TURN_WHEN_STOPPING` less `STOPPING_MARGIN` (200 ms), first `remove_secrets(…, Some(until - STOPPING_STOP_FOR))` while the sandbox still runs (`secrets_held` written `false` when it answered `true`), then `sbx stop` under `try_lock` (skipped when the lock is held), bounded by what is left before `until`, at most `STOPPING_STOP_FOR`; and nothing more (`Unreadable`, `cleaned` false); what is cut is the next start's sweep's. Otherwise: when `!turn.ended_by_itself`, `sbx stop` (under `lock_within(config.repo_wait)`); then, when it was stopped above, `run -d` (the same); `bring_back` (`start_if_stopped` = `turn.ended_by_itself`); `read_totals` and `turn_record` with its count of unreadable entries and the file's `totals`, the file's `totals` replaced only after a read; `remove_secrets(…, None)`; `sbx stop` (under `lock_within(config.repo_wait)`); `placeholders` forgotten and `secrets_held` written `false` in the file when `remove_secrets` answered `true`. `cleaned`: the removal and the last stop both answered 0. A step whose lock was not had in time is skipped: a skipped start or fetch is said (`SAID_NOT_COPIED`, LINE `its repository was busy`), a skipped stop leaves `cleaned` false. `bring_back` takes the lock with `lock_within(config.repo_wait)` too, and is `NotCopied` (`its repository was busy`) without it.
- **The fetch's command** (the pre-flight's W3 and S13, ruled; decision 228's class). sbx writes the `sandbox-N` remote into the repository's `.git/config` (`url = /sandbox/N` and an `uploadpack` command naming sbx's file and its socket under the person's home), and anything that writes that file can rewrite it. The daemon never fetches by the remote's name: it gives git the URL `/sandbox/N` and its own `--upload-pack=<upload_pack_command(...)>`, built from the sbx file the daemon found, the sandbox's name and the person's home (for the socket), in sbx's stored words as the coordinator's batch records them, each word shell-quoted. So no `remote.sandbox-N.*` key is read for the fetch, and it runs with sbx's environment, `GIT_OWN_ENV` and the guards' variables only. The batch runs that fetch with the stored words while the sandbox runs and after a commit made inside, plain and then with Decision 23's guards, and tries `--no-input` inside the words; `upload_pack_command` carries `--no-input` only when that run shows sbx accepts it there, else the command is the one exception the Names give (git drives its stdin). **Only if the batch shows a word the daemon cannot build** (a token or a path sbx makes per sandbox), the coordinator rules (b): read the stored `uploadpack` through the same `HostGit` and use it only when it is word for word the recorded shape (its first word the sbx file the daemon found, the sandbox's name in its place, no other text); otherwise no fetch, said `could not be copied: the repository's sandbox remote is not the one sbx made`. git still applies the repository's `url.<base>.insteadOf` to the URL it is given: the address question (Decision 23, guard 2) refuses the fetch when it does.
- `fake-sbx`: a clone sandbox's start also writes `remote.sandbox-N.uploadpack` = `<this script> upload-pack` (sbx's remote runs sbx itself, R-S8; the fake's arm takes the words the batch records, and `upload_pack_command` gives the fake's file in tests); `upload-pack DIR` logs its call like any other (with `"upload_pack":true`); `DIR` is what git hands it, `/sandbox/N`, which is no folder here: the arm maps it to `<control>/sandboxes/N/clone` (`N` must be a sandbox the fake made, else it prints `fake-sbx: no sandbox N` and exits 128) and runs `exec git upload-pack <that clone>`; it is taken with or without a leading `--no-input` (the words carry it only when the batch shows sbx accepts it, S13; git runs it as the remote's `uploadpack`), and it never writes `forbidden`; every git `fake-sbx` itself runs in the host repository (the remote's writing and removal, the refs' deletion) runs with `FAKE_SBX_OWN_GIT=1` in its environment, so a canary hook can tell the stand-in's git from the daemon's; `run -d` logs `"inner_alive":true` when a pid of `sandboxes/N/pids` still runs; `secret rm --placeholder P --sandbox N -f` and `secret rm anthropic --sandbox N -f` remove what `secret set*` wrote, print a table with a `SECRET` column (`abcdef...wxyz`, invented) on stdout, and exit 0 whether or not there was anything (R-S10). `claude-lingers` makes the program inside, after `claude`'s run, ignore TERM and sleep 600 in its own group: a program that outlives its client.

- [ ] **Step 1: Write the failing tests** in `tests/docker_sandbox.rs` (`T::with_made_sandbox()`: Task 6's sandbox of `alpha`; `t.commit_inside(&["…"])` commits in the clone with `git -c user.name=Test User -c user.email=test@example.invalid commit --allow-empty -m …`, real git in the fake's clone folder; `t.ended()`, `t.stopped()`, `t.stopping()` build `SandboxTurnEnd`s):

```rust
#[tokio::test]
async fn the_branch_moves_from_where_the_daemon_left_it_only() {
    let t = T::with_made_sandbox().await;
    let branch = "agent/mercury-1a2b3c4d";
    // A fast-forward, then an amend made inside (not a fast-forward): both moved.
    let first = t.commit_inside("one");
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert_eq!(steps.said, None);
    assert_eq!(t.git(&["rev-parse", branch]), first);
    let amended = t.amend_inside("one, amended");
    after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert_eq!(t.git(&["rev-parse", branch]), amended);
    assert!(t.git(&["reflog", "--format=%H", branch]).contains(&first), "the old head stays in the reflog");
    // This computer's branch moved here: left alone, and said.
    let here = t.git(&["commit-tree", "-p", &amended, "-m", "made here", &format!("{amended}^{{tree}}")]);
    t.git(&["update-ref", &format!("refs/heads/{branch}"), &here]);
    t.commit_inside("two");
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    let name = t.state().await.name;
    assert_eq!(steps.said.unwrap(), format!("This computer's {branch} has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch}."));
    assert_eq!(t.git(&["rev-parse", branch]), here);
    // Checked out by a worktree here: left alone too.
    t.git(&["update-ref", &format!("refs/heads/{branch}"), &amended]);
    let linked = t.linked_worktree_on(branch);
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert!(steps.said.unwrap().contains("has changed or is checked out"));
    drop(linked);
}

#[tokio::test]
async fn a_tag_made_in_the_sandbox_never_reaches_this_computer() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    t.git_inside(&["tag", "v-made-inside"]);
    t.git_inside(&["branch", "another-branch"]);
    after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert_eq!(t.git(&["tag", "--list"]), "");
    assert!(!t.git(&["for-each-ref", "--format=%(refname)"]).contains("another-branch"));
}

#[tokio::test]
async fn a_move_cut_after_update_ref_is_still_where_the_daemon_left_it() {
    let t = T::with_made_sandbox().await;
    let branch = "agent/mercury-1a2b3c4d";
    let before = t.git(&["rev-parse", branch]);
    let cut = t.commit_inside("one");
    // The daemon stopped after update-ref and before it wrote the file.
    t.git(&["update-ref", &format!("refs/heads/{branch}"), &cut, &before]);
    let mut state = t.state().await;
    state.moving_to = Some(cut.clone());
    state::write(&t.paths, t.agent.id, &state).await.unwrap();
    let next = t.commit_inside("two");
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert_eq!(steps.said, None);
    assert_eq!(t.git(&["rev-parse", branch]), next);
    let state = t.state().await;
    assert_eq!((state.last_fetch.as_deref(), state.moving_to.as_deref()), (Some(next.as_str()), None));
}

#[tokio::test]
async fn a_stopped_turn_stops_the_sandbox_before_its_fetch_and_record() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    let inner = t.lingering_exec().await; // an exec whose program ignores TERM, its client then TERMed
    assert!(t.is_running(&inner));
    after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.stopped()).await;
    let order: Vec<String> = t.sbx.calls().iter().skip_while(|c| c.args.get(1).map(String::as_str) != Some("stop")).map(|c| c.word()).collect();
    assert_eq!(order, ["stop", "run", "upload-pack", "policy", "secret", "stop"]);
    let run = t.sbx.calls_named("run").pop().unwrap();
    assert!(!run.inner_alive, "the program inside still ran when the sandbox was started again");
    assert!(!t.is_running(&inner));
}

#[tokio::test]
async fn a_turn_cut_by_the_daemon_s_stop_stops_its_sandbox_and_removes_its_key_inside_the_grace() {
    let t = T::with_made_sandbox().await;
    let placeholders = t.set_turn_secrets().await; // the key and one GH_TOKEN placeholder, as Task 7 sets them
    let before = t.sbx.calls().len();
    let started = std::time::Instant::now();
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &placeholders, &t.stopping()).await;
    let words: Vec<String> = t.sbx.calls()[before..].iter().map(FakeSbxCall::word).collect();
    assert_eq!(words, ["secret", "secret", "stop"], "the key goes while the sandbox still runs");
    assert!(t.sbx.secrets_of(&t.state().await.name).is_empty());
    assert!(!t.state().await.secrets_held);
    assert_eq!(steps.record, ToolRecord::Unreadable);
    assert!(started.elapsed() < AFTER_TURN_WHEN_STOPPING + Duration::from_millis(500));
}

#[tokio::test]
async fn while_the_daemon_stops_a_held_lock_skips_the_stop_and_never_the_key() {
    let t = T::with_made_sandbox().await;
    let placeholders = t.set_turn_secrets().await;
    let held = t.locks.lock(&t.repo).await;
    let before = t.sbx.calls().len();
    after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &placeholders, &t.stopping()).await;
    let words: Vec<String> = t.sbx.calls()[before..].iter().map(FakeSbxCall::word).collect();
    assert_eq!(words, ["secret", "secret"]);
    drop(held);
}

#[tokio::test]
async fn while_the_daemon_stops_a_hung_removal_is_cut_inside_the_grace() {
    let t = T::with_made_sandbox().await;
    let placeholders = t.set_turn_secrets().await;
    t.sbx.set("hang", "secret");
    let before = t.sbx.calls().len();
    let started = std::time::Instant::now();
    after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &placeholders, &t.stopping()).await;
    assert!(started.elapsed() < AFTER_TURN_WHEN_STOPPING + Duration::from_millis(500));
    let words: Vec<String> = t.sbx.calls()[before..].iter().map(FakeSbxCall::word).collect();
    assert_eq!(words, ["secret", "stop"], "the cut removal leaves the stop its second");
    assert!(t.state().await.secrets_held, "a cut removal is the sweep's");
    t.wait_until_gone(&t.sbx.pid_of("hang.child.pid"));
}

#[tokio::test]
async fn a_held_repository_lock_skips_the_fetch_and_says_so() {
    let t = T::with_made_sandbox().await; // `config.repo_wait` is 300 ms in tests
    t.commit_inside("one");
    let held = t.locks.lock(&t.repo).await;
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert!(steps.said.unwrap().ends_with("could not be copied to this computer: its repository was busy. SmithAgents tries again after the next turn and when the agent is closed."));
    assert!(!steps.cleaned, "a stop skipped for the lock must leave the sandbox to clean_again");
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    drop(held);
}

#[tokio::test]
async fn a_rewritten_uploadpack_in_the_repository_is_never_run() {
    let t = T::with_made_sandbox().await;
    t.commit_inside("one");
    let ran = t.dir().join("canary-ran");
    let canary = t.write_canary("canary", &ran); // a guarded script that writes `ran` when run
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &t.state().await).await.unwrap();
    t.git(&["config", &format!("remote.sandbox-{}.uploadpack", t.state().await.name), canary.to_str().unwrap()]);
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert!(!ran.exists(), "the repository's stored command was run");
    assert_eq!(steps.said, None, "the daemon's own command fetched");
    // Positive control: the last stop removed the remote, so start again, rewrite again, and the
    // test's own git, fetching by the remote's name, runs it.
    let name = t.state().await.name;
    start_sandbox(t.sbx.file(), &t.config, &t.locks, &t.state().await).await.unwrap();
    t.git(&["config", &format!("remote.sandbox-{name}.uploadpack"), canary.to_str().unwrap()]);
    t.git_exit(&["fetch", &format!("sandbox-{name}")]);
    assert!(ran.exists(), "the canary does not run, so this test proves nothing");
}

#[tokio::test]
async fn the_fetch_runs_sbx_with_its_environment_only() {
    let t = T::with_made_sandbox().await; // its snapshot holds SSH_AUTH_SOCK, DOCKER_PASSWORD and GIT_SSH_COMMAND
    t.commit_inside("one");
    after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    let pack = t.sbx.calls_named("upload-pack").pop().expect("the fetch ran sbx's upload-pack");
    // The guards' variables, and what git itself sets for the program it runs.
    const GIT_GIVES: [&str; 5] = ["GIT_ALLOW_PROTOCOL", "GIT_NO_LAZY_FETCH", "GIT_CONFIG_COUNT", "GIT_CONFIG_PARAMETERS", "GIT_PROTOCOL"];
    for name in names_of(&pack) {
        assert!(SBX_ENV_ALLOWLIST.contains(&name) || SBX_LINUX_ENV.contains(&name) || name == "SBX_NO_TELEMETRY" || GIT_OWN_ENV.iter().any(|(own, _)| *own == name) || GIT_GIVES.contains(&name) || is_numbered_config(&name), "{name}");
    }
    for never in ["SSH_AUTH_SOCK", "DOCKER_PASSWORD", "GIT_SSH_COMMAND"] {
        assert!(!pack.env.contains(&never.to_owned()), "{never}");
    }
}

#[tokio::test]
async fn a_hook_by_name_never_runs_whatever_its_name() {
    let t = T::with_made_sandbox().await;
    let branch = "agent/mercury-1a2b3c4d";
    let ran = t.dir().join("hook-ran");
    // A guarded script that writes `ran` when run, unless fake-sbx's own git runs it.
    let canary = t.write_canary_skipping("hook", &ran, "FAKE_SBX_OWN_GIT");
    for name in ["a=b", "plain"] {
        t.git(&["config", &format!("hook.{name}.event"), "reference-transaction"]);
        t.git(&["config", &format!("hook.{name}.command"), canary.to_str().unwrap()]);
    }
    let first = t.commit_inside("one");
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert_eq!(steps.said, None);
    assert_eq!(t.git(&["rev-parse", branch]), first, "the fetch and the move ran");
    assert!(!ran.exists(), "a hook by name ran in the daemon's git");
    // Positive control: the test's own plain git runs it (hooks by name run from git 2.54).
    t.git(&["update-ref", "refs/heads/control", &first]);
    if t.git_is_at_least(2, 54, 0) {
        assert!(ran.exists(), "the canary does not run, so this test proves nothing");
    }
}

#[tokio::test]
async fn a_rewritten_sandbox_address_is_never_fetched() {
    let t = T::with_made_sandbox().await;
    let branch = "agent/mercury-1a2b3c4d";
    let before = t.git(&["rev-parse", branch]);
    let name = t.state().await.name;
    let ran = t.dir().join("ssh-ran");
    let canary = t.write_canary("ssh", &ran);
    t.git(&["config", "url.ssh://example.invalid/.insteadOf", "/sandbox/"]);
    t.git(&["config", "core.sshCommand", canary.to_str().unwrap()]);
    t.commit_inside("one");
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert!(steps.said.unwrap().contains("could not be copied to this computer: this repository's git configuration rewrites the sandbox's address."));
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    assert!(!ran.exists());
    assert_eq!(t.git(&["rev-parse", branch]), before);
    // Positive control: the test's own plain git follows the rewrite and runs the command.
    t.git_exit(&["fetch", &format!("/sandbox/{name}"), "+refs/heads/main:refs/control/main"]);
    assert!(ran.exists(), "the canary does not run, so this test proves nothing");
}

#[tokio::test]
async fn a_repository_that_borrows_objects_is_never_fetched() {
    let t = T::with_made_sandbox().await;
    let other = t.other_repository("other"); // a repository of the test's, one commit on main
    let ran = t.dir().join("alternates-ran");
    let canary = t.write_canary("alternates", &ran);
    // Written after the making (the making refuses it, Task 6).
    std::fs::write(t.repo.join(".git/objects/info/alternates"), format!("{}\n", other.join(".git/objects").display())).unwrap();
    t.git(&["config", "core.alternateRefsCommand", canary.to_str().unwrap()]);
    t.commit_inside("one");
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert!(steps.said.unwrap().contains("could not be copied to this computer: this repository borrows another repository's objects."));
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    assert!(!ran.exists());
    // Positive control: the test's own plain fetch runs the command.
    t.git_exit(&["fetch", "--no-tags", other.to_str().unwrap(), "+refs/heads/main:refs/control/main"]);
    assert!(ran.exists(), "the canary does not run, so this test proves nothing");
}

#[tokio::test]
async fn an_unreadable_configuration_stops_the_way_back() {
    let t = T::with_made_sandbox().await;
    let branch = "agent/mercury-1a2b3c4d";
    let before = t.git(&["rev-parse", branch]);
    t.commit_inside("one");
    let config = t.repo.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[hook \"broken\"\n");
    std::fs::write(&config, text).unwrap();
    let steps = after_steps(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id, &[], &t.ended()).await;
    assert!(steps.said.unwrap().contains("could not be copied to this computer: the repository's git configuration could not be read."));
    assert!(t.sbx.calls_named("upload-pack").is_empty());
    // Positive control: the test's own plain git cannot read it either.
    assert!(![0, 1].contains(&t.git_exit(&["config", "-z", "--name-only", "--get-regexp", "^hook\\."])));
    std::fs::write(&config, std::fs::read_to_string(&config).unwrap().replace("[hook \"broken\"\n", "")).unwrap();
    assert_eq!(t.git(&["rev-parse", branch]), before);
}
```

(`a_hook_by_name_never_runs_whatever_its_name` is the whole path's check: on git 2.56 the event switch alone keeps its canary off, so the names' own test is `git/sandbox.rs`' `a_hook_by_name_is_off_by_its_name_on_every_git_here`, below, which runs every git here. `is_numbered_config(name)`: `GIT_CONFIG_KEY_<n>` or `GIT_CONFIG_VALUE_<n>`, `n` digits only; a name git sets for its program that `GIT_GIVES` lacks is added there only with a comment saying where git sets it; `t.write_canary_skipping(name, ran, var)`: `write_canary`'s script, writing `ran` only when `var` is not set in its environment; `t.git_exit(args)`: the test's own plain git, its exit code, not checked, with `GIT_SSH_COMMAND` and `GIT_SSH` removed from that command's own environment (a child's, never the test process's), so a control through ssh runs `core.sshCommand`, the canary, and never a real ssh; `t.git_is_at_least(x, y, z)`: the test's git's version; `t.other_repository(name)`: a repository with one commit beside `alpha`.)

In `git/sandbox.rs`' `mod tests` (no sandbox: the module's `git` helper and `git_may_fail` are the test's own plain git, `git_may_fail` with `GIT_SSH_COMMAND` and `GIT_SSH` removed from its command's own environment, as `t.git_exit`; `canary(&tmp, name, &ran)` a guarded `smithagents_test_support::shell_script` that writes `ran` and exits 1; `upload_pack_in(&tmp, &repo)` a guarded stand-in that runs `exec git upload-pack <repo>` whatever path git hands it):

```rust
#[tokio::test]
async fn the_fetch_runs_no_transport_but_file_and_no_lazy_fetch() {
    let tmp = tmp();
    let repo = repo(&tmp, "alpha");
    let name = "sa-000000-000000000000"; // a name `is_sandbox_name` takes, so git runs
    let ran = tmp.path().join("ran");
    let canary = canary(&tmp, "canary", &ran);
    // The address rewritten to ssh, with a command for it; the fetch alone, past the address question.
    git(&repo, &["config", "url.ssh://example.invalid/.insteadOf", "/sandbox/"]);
    git(&repo, &["config", "core.sshCommand", canary.to_str().unwrap()]);
    let host = HostGit::open(&repo, None).await.unwrap_or_else(|e| panic!("{e:?}"));
    let refused = host.fetch_sandbox_branch("git-upload-pack", name, "main").await;
    assert!(matches!(refused, Err(GitError::Failed { .. } | GitError::Command { .. })), "git ran and refused: {refused:?}");
    assert!(!ran.exists(), "ssh ran under the guards");
    git_may_fail(&repo, &["fetch", &format!("/sandbox/{name}"), "+refs/heads/main:refs/control/main"]);
    assert!(ran.exists(), "the canary does not run, so this test proves nothing");
    std::fs::remove_file(&ran).unwrap();
    // A promisor remote whose own command would run at a lazy fetch of a missing object.
    git(&repo, &["config", "--unset", "url.ssh://example.invalid/.insteadOf"]);
    for (key, value) in [("extensions.partialClone", "evil"), ("remote.evil.url", tmp.path().to_str().unwrap()), ("remote.evil.promisor", "true"), ("remote.evil.uploadpack", canary.to_str().unwrap())] {
        git(&repo, &["config", key, value]);
    }
    let missing = "0123456789abcdef0123456789abcdef01234567";
    let host = HostGit::open(&repo, None).await.unwrap_or_else(|e| panic!("{e:?}"));
    let _ = host.command(&["cat-file", "-e", missing]).output().await;
    assert!(!ran.exists(), "a lazy fetch ran under the guards");
    git_may_fail(&repo, &["cat-file", "-e", missing]);
    assert!(ran.exists(), "the canary does not run, so this test proves nothing");
}

#[tokio::test]
async fn the_fetch_never_runs_an_alternate_refs_command() {
    let tmp = tmp();
    let alpha = repo(&tmp, "alpha");
    let other = repo(&tmp, "other");
    let inside = repo(&tmp, "inside"); // stands in for the sandbox's copy
    // A commit alpha lacks, so each fetch negotiates (and would ask the alternates).
    git(&inside, &["-c", "user.name=Test User", "-c", "user.email=test@example.invalid", "commit", "--allow-empty", "-m", "made inside"]);
    let name = "sa-000000-000000000000";
    let ran = tmp.path().join("ran");
    let canary = canary(&tmp, "canary", &ran);
    std::fs::write(alpha.join(".git/objects/info/alternates"), format!("{}\n", other.join(".git/objects").display())).unwrap();
    git(&alpha, &["config", "core.alternateRefsCommand", canary.to_str().unwrap()]);
    let pack = upload_pack_in(&tmp, &inside);
    let host = HostGit::open(&alpha, None).await.unwrap_or_else(|e| panic!("{e:?}"));
    let fetched = host.fetch_sandbox_branch(pack.to_str().unwrap(), name, "main").await.expect("the fetch ran");
    assert!(fetched.is_some());
    assert!(!ran.exists(), "the alternate refs command ran under the guards");
    git_may_fail(&alpha, &["fetch", &format!("--upload-pack={}", pack.display()), &format!("/sandbox/{name}"), "+refs/heads/main:refs/control/main"]);
    assert!(ran.exists(), "the canary does not run, so this test proves nothing");
}

#[tokio::test]
async fn the_fetch_never_starts_automatic_maintenance() {
    let tmp = tmp();
    let alpha = repo(&tmp, "alpha");
    let inside = repo(&tmp, "inside");
    let pack = upload_pack_in(&tmp, &inside);
    // A stand-in git that writes each argument on a line of `args`, then runs the real git.
    let recorder = recording_git(&tmp, &program());
    let host = HostGit::open(&alpha, None).await.unwrap_or_else(|e| panic!("{e:?}"));
    with_git_program(recorder, host.fetch_sandbox_branch(pack.to_str().unwrap(), "sa-000000-000000000000", "main"))
        .await
        .expect("the fetch ran");
    let recorded = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    let args: Vec<&str> = recorded.lines().collect();
    let at = args.iter().position(|a| *a == "fetch").expect("a fetch was recorded");
    assert!(args[at..].contains(&"--no-auto-maintenance"));
    for setting in ["maintenance.auto=false", "gc.auto=0"] {
        assert!(args[..at].windows(2).any(|pair| pair == ["-c", setting]), "{setting}");
    }
}

#[tokio::test]
async fn a_hook_by_name_is_off_by_its_name_on_every_git_here() {
    let (mut controls_ran, mut a_2_54_here) = (0, false);
    for (program, said) in programs_to_test() {
        if !guards_hold_on(parse_version(&said)) {
            println!("{said}: below the floor, so HostGit refuses it; not tried");
            continue;
        }
        let tmp = tmp();
        let alpha = repo(&tmp, "alpha");
        let ran = tmp.path().join("ran");
        let canary = canary(&tmp, "canary", &ran);
        for name in ["a=b", "plain"] {
            git(&alpha, &["config", &format!("hook.{name}.event"), "reference-transaction"]);
            git(&alpha, &["config", &format!("hook.{name}.command"), canary.to_str().unwrap()]);
        }
        let head = git(&alpha, &["rev-parse", "HEAD"]);
        with_git_program(program.clone(), async {
            let host = HostGit::open(&alpha, None).await.unwrap_or_else(|e| panic!("{said}: {e:?}"));
            let out = host.command(&["update-ref", "refs/heads/guarded", &head]).output().await.unwrap();
            assert!(out.status.success(), "{said}: the guarded update-ref failed");
        })
        .await;
        assert!(!ran.exists(), "{said}: a hook by name ran under HostGit");
        // The control: the same write through the isolated git with no names, so only the event
        // switch the isolated git always adds can keep the canary from running.
        with_git_program(program.clone(), async {
            let _ = isolated_command(&alpha, &["update-ref", "refs/heads/control", &head]).output().await;
        })
        .await;
        if ran.exists() {
            controls_ran += 1;
        } else if runs_hooks_from_configuration(&said) {
            println!("{said}: the control's canary did not run (this git honours the event switch)");
        }
        a_2_54_here |= parse_version(&said).is_some_and(|(major, minor, _)| (major, minor) == (2, 54));
    }
    assert!(controls_ran > 0 || !a_2_54_here, "a 2.54 git is here and no control ran its canary: this test proves nothing");
}
```

(Decision 237, the names' own test: `programs_to_test`, `with_git_program`, `runs_hooks_from_configuration` and `parse_version` are `main`'s `git::exec` (`test-util` or `pub(super)`). Below 2.54 no hook from configuration runs at all; 2.54.0 (Apple's `/usr/bin/git`) has no event switch, so there only the names stop the canary; 2.56.1 honours the event switch, so its control's not running is printed, not failed. A merge that switched the names back to `-c` fails here on a 2.54 git.)

(`recording_git(&tmp, git)`: a guarded `smithagents_test_support::shell_script` that appends `"$@"` to `<tmp>/args`, one per line, then `exec`s `git` with them; `with_git_program` is `git::exec`'s, for this task only (`test-util`).)

Plus: `a_fetch_that_fails_right_after_a_turn_starts_the_sandbox_once` (the test stops the fake's sandbox behind the daemon's back, as R-S2's idle stop: `run -d` then the fetch; `said` none); `a_lost_file_s_branch_is_not_moved_and_said` (`last_fetch` none → `SAID_CANNOT_TELL`, branch unchanged); `the_secrets_are_removed_after_the_turn_and_their_output_is_never_read` (two placeholders set in Task 7's way; after the steps `secrets_of` is empty, the file's `placeholders` empty, and the steps' `cleaned`; `secret rm`'s table never appears in anything the test can read from the daemon's side: `AfterSteps`' `Debug`, the record, the file); `a_folder_agent_s_way_back_fetches_nothing` (no `upload-pack` call; the record is read; the sandbox stopped).

`git/sandbox.rs`' other tests: `move_branch` refuses a non-commit-id; `branch_checked_out` sees a linked worktree's branch and not another; `fetch_sandbox_branch` and `sandbox_address` refuse `../x` as a sandbox name and `-x` as a branch; `sandbox_address` answers `true` with no rewrite (as the coordinator's positive control: `/sandbox/<name>` byte for byte) and `false` with an `insteadOf` on `/sandbox/`; each method's command holds `-c core.alternateRefsCommand=` and the guards' variables (Task 1's reading: the keys by containment, the `HostGit` opened with the test's own `HOME` and `PATH`).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib git::sandbox` and `nice -n 10 cargo test -p smithagents-server --test docker_sandbox`.
- [ ] **Step 3: Implement** as the Interfaces say. `bring_back`'s LINE is masked by `after_steps`' caller (the adapter masks `said` with the run's masker in Task 11) and has the person's home as `~` here. `upload_pack_command`'s words are the batch's (with or without `--no-input`, S13); a canary test whose positive control does not run is a failed test, never skipped (the hook's control is asserted from git 2.54, where hooks by name run).
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-test-support`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagents-test-support`).
- [ ] **Step 5: Commit** — `feat(server): a Docker turn's way back stops first, fetches only its branch and moves it from where the daemon left it`.

### Task 10: The question before a close, and the start sweep

Decisions 1, 3, 6, 13, 16 and 23 (rows 13, 16 and 17 of "Every git call in a person's repository"); call 8. Review Focus 5 and 6. **Built only after the coordinator's batch (Decision 22);** the sweep's removals are trusted as Task 7 says.

**Files:**
- Modify: `crates/server/src/git/sandbox.rs` (`HostGit::is_on_branch`; its test)
- Create: `crates/server/src/sandbox/docker_sandboxes/close.rs` (`undelivered`, `sweep`, the held sentences; unit tests); `mod.rs` gains `pub mod close;`
- Modify: `crates/server/tests/bin/fake-sbx` (`exec … -- git status --porcelain` and `rev-parse HEAD` in the clone; `exec-git-out-<word>` control files)
- Modify: `crates/server/tests/docker_sandbox.rs` (tests)

**Interfaces:**
- Consumes: `bring_back`, `Brought`, `remove_secrets`, `git_args`, `start_args`, `stop_args`, `rm_args`, `HostGit::{open, ref_commit, delete_refs_under}`, `Unguarded`, `state::{read, every, forget, write}`, `Undelivered`, `CANNOT_ASK` (Task 4).
- Produces (`git/sandbox.rs`): `HostGit::is_on_branch(&self, commit: &str, branch: &str) -> Result<bool, GitError>`, as `git::is_on_branch` (`commit` a full commit id, else `UnsafeArgument`; `rev-parse --verify --quiet --end-of-options` of `refs/heads/<branch>` and of the commit, then `merge-base --is-ancestor <commit> <tip>`), every call through `HostGit::command`.
- Produces:
  - `pub const UNDELIVERED_FOR: Duration = Duration::from_secs(20);`
  - `pub const HELD_UNCOMMITTED: &str = "This agent's sandbox holds changes that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them.";` `#[must_use] pub fn held_commits(branch: &str, name: &str) -> String` (`This agent's sandbox holds commits that are not on this computer's BRANCH. They are under refs/sandboxes/NAME/BRANCH until the agent is closed. Close it and discard them only if you do not need them.`); `#[must_use] pub fn held_not_copied(branch: &str) -> String` (`This agent's sandbox holds commits that are not on this computer's BRANCH, and they could not be copied here. Close it and discard them only if you do not need them.`).
  - `pub async fn undelivered(file: &Path, config: &SbxConfig, locks: &RepoLocks, paths: &Paths, id: AgentId) -> Undelivered`: no file, or one that does not read: `Held(CANNOT_ASK)`; a folder agent's file: `Nothing`, no call. Else, within `UNDELIVERED_FOR` as one bound (the lock's waits included): `run -d` (under `lock_within(config.repo_wait)`; not had: `CANNOT_ASK`, and nothing was started); `bring_back` (`start_if_stopped` false); inside, `git status --porcelain` (stdout kept up to 1 MiB, only whether it is empty is read; never logged): not empty → `Held(HELD_UNCOMMITTED)`; inside, `git rev-parse HEAD` (a full commit id, else `CANNOT_ASK`); then one `HostGit::open(repository, Some(&config.env.call_env(&[])))` (refused: `CANNOT_ASK`, the guards cannot be made); its `is_on_branch(head, branch)` → `Nothing`; else, when its `ref_commit("refs/sandboxes/N/<branch>")` is `head` → `Held(held_commits)`; else `Held(held_not_copied)`. A time-out or any failed step: `Held(CANNOT_ASK)`. Then, when this question started the sandbox, the timed-out case included, `sbx stop` (under `lock_within(config.repo_wait)`, bounded by `SBX_CALL_FOR`; a stop not made is logged by agent id and left to the sweep).
  - `pub async fn sweep(file: &Path, config: &SbxConfig, locks: &RepoLocks, paths: &Paths, keep: &[AgentId])`: the files of `state::every` (in agent id order), every agent not in `keep` first, then every kept one. Every lock is taken with `lock_within(config.repo_wait)`; an agent whose lock was not had is skipped and left to the next start. An agent not in `keep`: `rm --force` (under the lock when it names a repository); when it answered 0, under the lock, `HostGit::open(repository, Some(&config.env.call_env(&[])))` and its `delete_refs_under("refs/sandboxes/N/")` (a refused opening or a failed deletion leaves the refs, which hold only the sandbox's commits, logged by agent id), and `forget`; else the file stays for the next start. An agent in `keep` whose file says `secrets_held`: `run -d` (under the lock; the removal runs while the sandbox runs, as amended, until the batch shows a removal from a stopped sandbox works), `remove_secrets(…, None)` with the file's placeholders (the key first), then `sbx stop` (under the lock), any exit accepted; one whose file does not: `sbx stop` only, any exit accepted; the placeholders forgotten and `secrets_held` written `false` when the removal answered `true`. Then each empty folder `<home>/sandboxes/<uuid>/` of an agent neither in `keep` nor with a file is removed. Logs by agent id and outcome only; never fails.
- `fake-sbx`: `exec -w W N -- git …` runs real `git` in the clone; `exec-git-exit` makes every such call fail (as Task 6 has it).

- [ ] **Step 1: Write the failing tests** in `tests/docker_sandbox.rs`:

```rust
#[tokio::test]
async fn a_close_asks_the_sandbox_and_stops_it_again() {
    let t = T::with_made_sandbox().await;
    assert_eq!(undelivered(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id).await, Undelivered::Nothing);
    assert!(t.sbx.running().is_empty());
    // Uncommitted changes inside.
    std::fs::write(t.clone_dir().join("notes.txt"), "draft").unwrap();
    assert_eq!(undelivered(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id).await, Undelivered::Held(HELD_UNCOMMITTED.to_owned()));
    assert!(t.sbx.running().is_empty());
    std::fs::remove_file(t.clone_dir().join("notes.txt")).unwrap();
    // Commits this computer's branch lacks, because the branch moved here.
    let here = t.move_branch_here();
    t.commit_inside("one");
    let name = t.state().await.name;
    assert_eq!(undelivered(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id).await, Undelivered::Held(held_commits("agent/mercury-1a2b3c4d", &name)));
    assert_eq!(t.git(&["rev-parse", "agent/mercury-1a2b3c4d"]), here, "the question moved a branch that moved here");
    assert!(t.sbx.running().is_empty());
}

#[tokio::test]
async fn a_close_whose_question_fails_or_hangs_cannot_ask_and_still_stops() {
    let t = T::with_made_sandbox().await;
    t.sbx.set("exec-git-exit", "1");
    assert_eq!(undelivered(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id).await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(t.sbx.running().is_empty());
    t.sbx.set("exec-git-exit", "");
    t.sbx.set("hang", "exec");
    let started = std::time::Instant::now();
    assert_eq!(undelivered(t.sbx.file(), &t.config, &t.locks, &t.paths, t.agent.id).await, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(started.elapsed() < UNDELIVERED_FOR + SBX_CALL_FOR);
    assert_eq!(t.sbx.calls().last().unwrap().word(), "stop");
}

#[tokio::test]
async fn the_sweep_removes_unkept_sandboxes_with_their_refs_and_clears_kept_ones() {
    let t = T::with_two_made_sandboxes().await; // `kept` and `gone`, both of `alpha`
    let gone = t.state_of(t.gone.id).await;
    t.git(&["update-ref", &format!("refs/sandboxes/{}/agent/venus-00000000", gone.name), "main"]);
    let mut kept = t.state_of(t.kept.id).await;
    kept.placeholders = vec![("GH_TOKEN".into(), "sa-0123456789ab-0a1b2c".into())];
    kept.secrets_held = true;
    state::write(&t.paths, t.kept.id, &kept).await.unwrap();
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[t.kept.id]).await;
    assert!(state::read(&t.paths, t.gone.id).await.is_none());
    assert!(t.git(&["for-each-ref", &format!("refs/sandboxes/{}/", gone.name)]).is_empty());
    assert!(state::read(&t.paths, t.kept.id).await.unwrap().placeholders.is_empty());
    let words: Vec<String> = t.sbx.calls().iter().map(FakeSbxCall::word).collect();
    assert!(words.ends_with(&["rm".into(), "run".into(), "secret".into(), "secret".into(), "stop".into()]), "{words:?}");
    assert!(!state::read(&t.paths, t.kept.id).await.unwrap().secrets_held);
    // A kept agent whose file holds nothing is only stopped: no start.
    let before = t.sbx.calls().len();
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[t.kept.id]).await;
    let words: Vec<String> = t.sbx.calls()[before..].iter().map(FakeSbxCall::word).collect();
    assert_eq!(words, ["stop"]);
    assert!(!t.sbx.forbidden_ran());
}

#[tokio::test]
async fn a_refused_rm_in_the_sweep_keeps_the_file_and_the_refs() {
    let t = T::with_made_sandbox().await;
    let name = t.state().await.name;
    t.git(&["update-ref", &format!("refs/sandboxes/{name}/agent/mercury-1a2b3c4d"), "main"]);
    t.sbx.set("rm-exit", "1");
    sweep(t.sbx.file(), &t.config, &t.locks, &t.paths, &[]).await;
    assert!(state::read(&t.paths, t.agent.id).await.is_some());
    assert!(!t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty());
}
```

Plus `held_sentences_name_the_ref_that_stays` (unit, `close.rs`: `held_commits` and `held_not_copied` exactly as Global Constraints write them), `a_folder_agent_is_never_asked` (no call), `a_git_without_its_guards_cannot_be_asked` (decision 237: `undelivered` called under `smithagents_server::git::with_git_program` with a guarded stand-in git that answers `--version` with `git version 2.44.9` and runs the real git for the rest, as Task 1's `git_that_says`; `fake-sbx` runs its own git, so only the daemon's says 2.44: the question's `run -d` answered 0 (asserted first, from `fake-sbx`'s log), then `Held(CANNOT_ASK)`, and the sandbox it started is stopped again), and in `git/sandbox.rs` `is_on_branch_answers_as_main_s` (an ancestor, a commit not on the branch, a missing branch, a short id refused, through `HostGit`).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --lib docker_sandboxes::close`, `… --lib git::sandbox` and `nice -n 10 cargo test -p smithagents-server --test docker_sandbox`.
- [ ] **Step 3: Implement** as the Interfaces say.
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).
- [ ] **Step 5: Commit** — `feat(server): a Docker sandbox is asked before a close, stopped again, and swept at the start`.

### Task 11: The adapter, and whole agents through the service

Decisions 2, 6, 12, 13 and 14 assembled. Review Focus 1, 2 and 5.

**Files:**
- Modify: `crates/server/src/sandbox/docker_sandboxes/mod.rs` (`DockerSandboxes`, `impl SandboxAdapter for DockerSandboxes`)
- Modify: `crates/server/tests/docker_sandbox.rs` (the `Dx` harness, as `box_sandbox.rs`' `Bx`; tests)
- Modify: `crates/server/tests/common/sandbox.rs` (`DOCKER_SANDBOXES_MANIFEST` becomes the design's whole manifest, the text Task 12 embeds)
- Modify: `crates/server/tests/bin/fake-sbx` (`exec-exit` and `exec-err`: a turn's `exec -i` prints `exec-err` on stderr and exits with `exec-exit`, running no program)

**Interfaces:**
- Consumes: every piece of Tasks 5 to 10; `SandboxAdapter`; `SANDBOX_STOP_GRACE`; `RepoLocks`.
- Produces:
  - `pub struct DockerSandboxes { config: SbxConfig, locks: RepoLocks, turns: std::sync::Mutex<HashMap<AgentId, Vec<(String, String)>>> }`; `impl DockerSandboxes { #[must_use] pub fn new(config: SbxConfig, locks: RepoLocks) -> DockerSandboxes }`. `locks` is the daemon's `RepoCoordinator::git_locks()`.
  - `wraps`: `[ClaudeCode]`. `check`: `check_sbx`. `prepare`: `make_sandbox`. `own_branch_folder`: `false`.
  - `before_turn`: the agent's file (none: refused `Docker Sandboxes could not start this agent's sandbox: its file could not be read.`); `start_sandbox`; the key, the value of `KEY_VARIABLE` when `routes.sign_in` holds it (no other sign-in name is ever given to sbx), through `give_key`, with the file's `secrets_held` written `true` first (a refused write: `sbx stop`, refused `… its file could not be written.`), a refusal `sbx stop`s and refuses; each `routes.inject` route through `set_custom`, its placeholder kept; the placeholders written to the file (refused: `remove_secrets`, `sbx stop`, refused `… could not start this agent's sandbox: its file could not be written.`) and kept in `turns`. Each of these `sbx stop`s (it rewrites the repository's `.git/config`, Decision 1) is taken under `lock_within(config.repo_wait)`; a stop not made (the lock not had in time, or a failed stop) is logged by agent id and leaves the sandbox running, with `secrets_held` true in its file, until the agent's next turn, its close or the next start's sweep; the turn is refused with its sentence either way.
  - `turn_command`: `Spawn { file: run.agent.tool, args: exec_args(sandbox_name(home, id), work_folder(&run.agent), &placeholders, &plain names with a value, program_args), env: config.env.call_env(&plain pairs), cwd: run.agent.folder }`.
  - `stderr_sorter`: `SbxSorter::new(config.env.user_home())`. `stop`: `SANDBOX_STOP_GRACE`. `exit_sentence`: `turn::exit_sentence`.
  - `after_turn`: the turn's placeholders (`turns`, removed; else the file's), `after_steps`, then `AfterTurn { record, said, clean_again_after: (!cleaned && !turn.stopping).then_some(SANDBOX_STOP_GRACE + Duration::from_secs(5)) }`.
  - `clean_again`: when the file says `secrets_held`, the key and the file's placeholders through `remove_secrets` (`secrets_held` written `false` when it answered `true`); then, whatever the file says, `sbx stop` under `locked_call_until`; one deadline, `config.clean_again_for` (45 s in production), bounds it all, each step given what is left of it; logged by agent id when a step is refused or has no time left ("left to the sweep"). It starts nothing: no `run -d`.
  - `remove`: `remove_sandbox`. `undelivered`: `close::undelivered`. `sweep`: `close::sweep`.

- [ ] **Step 1: Write the failing tests** (`Dx`: a service with the plugin manager holding `DOCKER_SANDBOXES_MANIFEST` as its only isolation provider, the sandbox service's override for `docker_sandboxes` pointing at `FakeSbx`'s file, `DockerSandboxes::new(config, repo_coord.git_locks())`, `fake-claude` as the program inside through `FakeSbx::with_claude`, a key in the agent environment and a `GH_TOKEN` inject route; everything under `CARGO_TARGET_TMPDIR`; the log captured as `box_sandbox.rs` captures it):

```rust
#[tokio::test]
async fn a_whole_agent_life_runs_only_the_calls_it_names() {
    let dx = Dx::new().await;
    let agent = dx.create_worktree_agent().await.unwrap();
    dx.send(agent.id, "hello").await.unwrap();
    dx.until_idle(agent.id).await;
    dx.close(agent.id, false).await.unwrap();
    let words: Vec<String> = dx.sbx.calls().iter().map(FakeSbxCall::word).collect();
    assert_eq!(words, [
        "create", "exec", "exec", "exec", "stop",            // made: identity, branch, stopped
        "run", "secret", "secret", "exec",                    // a turn: start, key, GH_TOKEN, claude
        "upload-pack", "policy", "secret", "secret", "stop",  // its way back
        "run", "upload-pack", "exec", "exec", "stop",         // the close's question
        "rm",                                                 // removed
    ]);
    for call in dx.sbx.calls() {
        // The upload-pack's words carry `--no-input` only when the batch showed sbx takes it there.
        if call.word() != "upload-pack" {
            assert_eq!(call.args[0], "--no-input");
        }
        for name in names_of(&call) {
            assert!(!["SSH_AUTH_SOCK", "DOCKER_PASSWORD", "AWS_SECRET_ACCESS_KEY", "ANTHROPIC_API_KEY", "GH_TOKEN"].contains(&name), "{name}");
        }
    }
    assert!(!dx.sbx.forbidden_ran());
    let raw = std::fs::read_to_string(dx.sbx.dir().join("calls.log")).unwrap();
    for never in [dx.key(), dx.gh_token(), dx.user_home_text()] {
        assert!(!raw.contains(never));
    }
    let log = dx.log();
    for never in [dx.key(), dx.gh_token(), &dx.repo_text(), &dx.sandbox_name(agent.id), "abcdef...wxyz"] {
        assert!(!log.contains(never), "the log holds what it never may");
    }
}

#[tokio::test]
async fn closing_with_undelivered_work_is_refused_until_discarded() {
    let dx = Dx::new().await;
    let agent = dx.create_worktree_agent().await.unwrap();
    dx.send(agent.id, "hello").await.unwrap();
    dx.until_idle(agent.id).await;
    dx.move_branch_here(&agent);
    dx.commit_inside(&agent, "one");
    let refused = dx.close(agent.id, false).await.unwrap_err();
    assert_eq!(refused.status_and_code(), (StatusCode::CONFLICT, "undelivered_work"));
    assert!(dx.is_open(agent.id).await);
    assert!(dx.sbx.running().is_empty());
    let name = dx.sandbox_name(agent.id);
    dx.close(agent.id, true).await.unwrap();
    assert!(!dx.is_open(agent.id).await);
    assert_eq!(dx.sbx.calls().last().unwrap().word(), "rm");
    assert!(dx.git(&["for-each-ref", &format!("refs/sandboxes/{name}/")]).is_empty());
    assert!(state::read(&dx.paths, agent.id).await.is_none());
}

#[tokio::test]
async fn a_turn_given_up_on_ends_the_program_inside_before_the_way_back() {
    let dx = Dx::new().await;
    dx.sbx.set("claude-lingers", "1"); // the program inside prints its result, then ignores TERM and sleeps
    let agent = dx.create_worktree_agent().await.unwrap();
    dx.send(agent.id, "hello").await.unwrap();
    dx.until_turn_ends(agent.id).await; // the service's give-up after the result, three phases as box_sandbox.rs
    let calls = dx.sbx.calls();
    let after = calls.iter().position(|c| c.word() == "exec" && c.args.contains(&"-i".to_owned())).unwrap();
    let words: Vec<String> = calls[after + 1..].iter().map(FakeSbxCall::word).collect();
    assert_eq!(words[..3], ["stop", "run", "upload-pack"]);
    assert!(!dx.sbx.calls_named("run").pop().unwrap().inner_alive);
}

#[tokio::test]
async fn sbx_s_error_is_the_turn_s_failure_and_a_missing_claude_says_so() {
    let dx = Dx::new().await;
    let agent = dx.create_worktree_agent().await.unwrap();
    dx.sbx.set("exec-exit", "1");
    dx.sbx.set("exec-err", "error: the sandbox lost its connection\n");
    dx.send(agent.id, "hello").await.unwrap();
    dx.until_idle(agent.id).await;
    assert!(dx.failure_text(agent.id).await.ends_with("Docker Sandboxes could not run the agent: the sandbox lost its connection."));
    dx.sbx.set("exec-exit", "127");
    dx.sbx.set("exec-err", "");
    dx.send(agent.id, "again").await.unwrap();
    dx.until_idle(agent.id).await;
    assert!(dx.failure_text(agent.id).await.ends_with(NO_CLAUDE));
}
```

Plus: `the_turn_s_record_is_kept_as_the_rise_since_the_last_turn` (two turns, `policy-log` rising; the stored records' entries and the second's counts; `totals_json` masked); `a_branch_moved_here_is_said_in_the_conversation` (the `Tool` message after the turn, `SAID_LEFT` with the branch and `refs/sandboxes/NAME/…`); `a_refused_key_refuses_the_turn_and_stops_the_sandbox` (502 `sandbox_setup_failed`, `running` empty, no `exec -i`); `a_folder_agent_works_in_its_folder` (a commit made by the test inside the folder is on this computer at once; no `upload-pack`; the close asks nothing).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --test docker_sandbox`.
- [ ] **Step 3: Implement** as the Interfaces say; `turns` is a `std::sync::Mutex` never held across an await; `Debug` of `DockerSandboxes` prints nothing of `config` or `turns`.
- [ ] **Step 4: Run them and see them pass** — the command of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagents-server --test sandboxed_agents --test sandbox_seam --test box_sandbox`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`).
- [ ] **Step 5: Commit** — `feat(server): Docker Sandboxes as an isolation provider's adapter`.

### Task 12: The daemon runs Docker Sandboxes: its built-in manifest, `--sbx-bin`, its sweep and the canaries

Carries item 7; call 19. Shared files: `crates/smithagentsd/src/main.rs`, `crates/smithagentsd/src/remote_ops.rs`, `crates/smithagentsd/tests/daemon_process.rs` (the `KEPT` list is not touched), `crates/server/tests/plugin_e2e.rs` (mechanical merges with `feat/hosts-through-plugins`), as plan 2's `54fb2816` touched them for Strands Box.

**Files:**
- Create: `crates/server/src/plugins/embedded/docker-sandboxes.toml` (the design's manifest: `id = "docker-sandboxes"`, `name = "Docker Sandboxes"`, `host = "in-process"`, `min_version = "0.55.0"`, `worktree_work = "own_copy"`, `records = ["network_hosts"]`, `secrets = "injected"`, `adapter = "docker_sandboxes"`, `command = "sbx"`, `fixed_env = { SBX_NO_TELEMETRY = "1" }`)
- Modify: `crates/server/src/plugins/embedded.rs` (`DOCKER_SANDBOXES_PLUGIN_ID`; `EMBEDDED` gains it, six), `crates/server/src/plugins/mod.rs` (its re-export; shared, mechanical), `crates/server/src/plugins/manager/commands.rs` (its tests' list of built-in manifests), `crates/server/src/plugins/isolation.rs` (its tests that leave the embedded providers out leave both)
- Modify: `crates/server/src/sandbox/docker_sandboxes/env.rs` (`SbxEnv::reads(name: &OsStr) -> bool`, for the daemon's snapshot)
- Modify: `crates/server/tests/common/sandbox.rs` (`DOCKER_SANDBOXES_MANIFEST` is `include_str!` of the embedded file), `crates/server/tests/agent_providers.rs`, `crates/server/tests/feedback_plugin.rs`, `crates/server/tests/isolation_providers.rs`, `crates/server/tests/plugin_e2e.rs`, `crates/server/tests/sandboxed_agents.rs` (each list of the built-in plugin ids gains `docker-sandboxes`; any assertion that Docker Sandboxes is not honoured for want of an adapter is read again: with no adapter registered in that test it still holds); in `sandboxed_agents.rs`, `manager()`, which removes the embedded Strands Box before the test's manifests are added, removes the embedded `docker-sandboxes` too, so the test's own Docker manifest (its `in_place` one included) is the one listed and never dropped as a second listing ("a plugin id is listed twice; the first is kept", `plugins/manager.rs`), with a test that a manager built with the `in_place` manifest answers `worktree_work` `in_place`
- Modify: `crates/server/tests/docker_sandbox.rs` (`the_plugin_manager_never_runs_sbx`)
- Modify: `crates/smithagentsd/src/main.rs` (`SBX_BIN_FLAG = "--sbx-bin"`, `Options::sbx_bin`, `USAGE`, `program_finder`'s list and doc, `sandbox_flags` for both tools, `docker_sandboxes(paths, repo_coord.git_locks())`, the registration beside Strands Box's; unit tests)
- Modify: `crates/smithagentsd/src/remote_ops.rs` (`WRAPPER_FLAGS` gains `--sbx-bin`: eight)
- Modify: `crates/smithagentsd/tests/daemon_process.rs` (three tests)

**Interfaces:**
- Consumes: `DockerSandboxes::new`, `SbxConfig`, `SbxEnv::from_snapshot`, `RepoCoordinator::git_locks`, `CommandOverride::from_flag`, `FakeSbx`.
- Produces: `pub const DOCKER_SANDBOXES_PLUGIN_ID: &str = "docker-sandboxes";`; `--sbx-bin <path>`, read as `--box-bin` is; `fn docker_sandboxes(paths: &Paths, locks: RepoLocks) -> DockerSandboxes` (main.rs: the snapshot of the daemon's environment filtered by `SbxEnv::reads`, `cfg!(target_os = "linux")`; `probe: Arc::new(SysinfoProbe::new())`, the adapter's own, so the limits monitor's wiring is not touched; `cpus: std::thread::available_parallelism().ok().map(NonZeroUsize::get)`; `repo_wait: REPO_WAIT_FOR`); the adapters `SandboxAdapters::default().with(StrandsBox, …).with(DockerSandboxes, …)`. The sandbox guard's notice is unchanged (it already names `sbx`); `program_finder`'s doc now says `sbx` is looked up only where `--sbx-bin` names it.

- [ ] **Step 1: Write the failing tests.** `main.rs`:

```rust
#[test]
fn sbx_bin_is_read_and_overrides_sbx_only() {
    assert_eq!(opts(&[]).sbx_bin, PathBuf::from("sbx"));
    let flags = sandbox_flags(&opts(&["--sbx-bin", "/path/to/sbx", "--box-bin", "/path/to/box"]));
    assert_eq!(flags.get(&SandboxKind::DockerSandboxes), Some(&CommandOverride::from_flag("--sbx-bin", Path::new("/path/to/sbx"), "sbx").unwrap()));
    assert!(flags.contains_key(&SandboxKind::StrandsBox));
    assert_eq!(parse(&["--sbx-bin", ""]), Err("--sbx-bin needs a value".to_owned()));
    assert!(USAGE.contains("[--box-bin <path>] [--sbx-bin <path>]"));
}
```

`tests/docker_sandbox.rs` (as `box_sandbox.rs`' `the_plugin_manager_never_runs_box`, with a copy of its `a_manager_with_embedded_plugins` and a `docker_sandboxes_adapters()` that gives `DockerSandboxes`' words, the adapter never called):

```rust
#[tokio::test]
async fn the_plugin_manager_never_runs_sbx() {
    let dir = a_dir();
    let fake = FakeSbx::new(dir.path());
    let plugins = a_manager_with_embedded_plugins(dir.path().join("bin"), docker_sandboxes_adapters()).await;
    let state = plugins
        .command_state(DOCKER_SANDBOXES_PLUGIN_ID, "sbx")
        .await
        .unwrap_or_else(|e| panic!("the state was refused: {e}"));
    assert_eq!(state, CommandState::UnknownVersion { path: fake.file().to_path_buf() });
    let checked = plugins
        .checked_commands(DOCKER_SANDBOXES_PLUGIN_ID, Duration::ZERO)
        .await
        .unwrap_or_else(|e| panic!("the check was refused: {e}"));
    assert!(matches!(checked.states.as_slice(), [(name, CommandState::UnknownVersion { .. })] if name == "sbx"), "{:?}", checked.states);
    assert!(fake.calls().is_empty(), "the plugin manager ran sbx");
}
```

`daemon_process.rs`: `under_the_sandbox_guard_a_daemon_runs_no_sbx_from_its_path` (a canary named `sbx` first on the daemon's `PATH`, no `--sbx-bin`: never run; the programs status says Docker Sandboxes is missing; the log names no folder of the canary), `with_sbx_bin_a_daemon_checks_fake_sbx_with_sbx_s_environment` (`--sbx-bin` names `FakeSbx`'s file: the check's three calls, each `--no-input`, each with sbx's names only though the daemon's environment holds `SSH_AUTH_SOCK` and `DOCKER_PASSWORD` with invented values; the status `ready`), `a_daemon_removes_a_sandbox_no_agent_owns_at_its_start` (an agent file of an id with no row in `<home>/sandboxes/`: `rm --force <its name>` is called at the start and the file is gone).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagentsd --bin smithagentsd sbx_bin`, `nice -n 10 cargo test -p smithagents-server --test docker_sandbox the_plugin_manager_never_runs_sbx`, `nice -n 10 cargo test -p smithagentsd --test daemon_process sbx`.
- [ ] **Step 3: Implement** as the Interfaces say, in the places plan 2's Strands Box commit took (`git show 54fb2816 --stat`).
- [ ] **Step 4: Run them and see them pass** — the commands of Step 2, then `nice -n 10 cargo test -p smithagents-server --features test-util --lib` whole, `nice -n 10 cargo test -p smithagentsd --bin smithagentsd`, `nice -n 10 cargo test -p smithagents-server --test docker_sandbox --test box_sandbox --test sandboxed_agents --test isolation_providers --test agent_providers --test feedback_plugin --test plugin_e2e`, `nice -n 10 cargo test -p smithagentsd --test daemon_process`, `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-server`, `smithagentsd`).
- [ ] **Step 5: Commit** — `feat(smithagentsd): the daemon runs Docker Sandboxes`.
