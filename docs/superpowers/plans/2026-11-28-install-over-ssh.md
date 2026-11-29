# Install Over SSH Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** From the start page, the app checks a machine reached by SSH without changing anything on it, then puts the daemon there and keeps it there: install, upgrade, reinstall, restart and its log, each shown as steps; the daemon is started so that it outlives the SSH session wherever the machine allows it; the banner offers "Install…", "Upgrade…", "Edit…" and "Workspaces…" when the link stopped on what each fixes, and a newer daemon is never replaced; the New form adds a first repository; the guide says what a machine needs and how to supply a daemon for Linux, and a person can run all of it against a Linux container on purpose.

**Architecture:** One dev-only crate holds the test helpers the client's and the app's tests share. The client crate gains bundles and their tar stream, a runner call that streams standard input, five operations behind plan 2's `Remote` trait (`check_machine`, `copy`, `activate`, `stop`, `log`) with the scripts they run, and `run_install`, which runs the steps of one kind and says what stops them (`install_stops`). The app runs those operations on a runtime of its own (`RemoteRunner`), builds each `Remote` from a Workspace's runtime and the app's `ssh` program (`RemoteOptions`), shows the check, the steps and the log in the start page, opens or reopens the Workspace for "Connect", and adds the first repository once connected. The link gains the slow backoff for the forward's own refused sign-in, a pace for sessions that end at once, and three texts.

**Tech Stack:** Rust stable, edition 2021; tokio; `tar` (new) in the client; GPUI through `gpui-kit`; `tools/fake-ssh`; a new dev-only crate `tools/test-support`; a new opt-in tool `tools/remote-acceptance` (it needs Docker and is run by a person only).

**Spec:** `docs/superpowers/specs/2026-11-28-workspaces-and-remote-runtimes-design.md`, plan 3 of its "Suggested split into plans". Read "SSH: what runs, and how", "Where the daemon comes from", "Install, upgrade, restart", "Claude Code on the remote machine", "Another protocol number", "Failures and their sentences" (and the known limit under it), "The start page" ("New Workspace" and its first repository) and "How it is tested" before any task. It builds on plan 1 (`2026-11-28-several-workspaces.md`) and plan 2 (`2026-11-28-a-remote-daemon.md`), both built and merged into `main` at 5286173: the names below are the code's at that commit, and where plan 2's text and the code differ, the code is right. Decision 74 of the roadmap (a check of SSH access and of the machine before anything is installed) is this plan's Task 6 and Task 8. The names the check gives the tools are the agent-programs design's (`docs/superpowers/specs/2026-11-29-agent-programs-design.md`, on `feat/agent-programs`: "Where a program must be", its remote check).

## Scope

In this plan: the shared test helpers; the link's backoff for the forward, its pace and its texts; bundles and the tar stream; the daemon started outside the SSH session; copy, activate, stop and the log; "Check the machine"; the steps of install, upgrade, reinstall and restart; the page's check, steps, confirmations and log; the banner's buttons; the first repository; the guide; the acceptance run.

**Not in this plan** (do not build any of it here):

- Installing an agent program, Node.js or mise on the other machine: the agent-programs part (E1) does it, through the daemon there. The check here only reports what is there.
- A machine created by a runtime provider (part B2). `RemoteConfig` has no identity file, known-hosts file or extra `ssh` option of its own, and this plan adds none: every call uses the owner's SSH setup as it is.
- Several runtimes in one Workspace (part B3): every type here has the entry's one `runtime`.
- A container per agent (part B4).
- Checking that an agent program is signed in, or signing in (decision 12 below).
- Any change to the wire: see `PROTOCOL` under the Global Constraints.

## Global Constraints

### Words and the repository

- The product is SmithAgents; its older name is never used. The grouping is a **Workspace**, never a "Space"; Cargo's is a "Cargo workspace". The machine or container where a Workspace's agents run is a **runtime**; a daemon is never a runtime. The owner's own command-line tools are never named.
- Nothing new may assume Claude Code is the only agent program: wherever a check, a sentence or a type speaks of agent programs it names Claude Code, agy and Codex alike (the agent-programs design's names: `claude`, `agy`, `codex`; shown as "Claude Code", "agy", "Codex").
- The repository is public: no personal names, emails, tokens, home-directory paths, real host names or private repository names in code, tests, fixtures, comments, docs or the acceptance tool. Example destinations are `dev@build.example`; paths in docs are `/path/to/...`; the acceptance run's own host name is `build.example.local`, defined only in the SSH configuration it writes.
- Work only in `.worktrees/remote-runtimes` on `feat/remote-runtimes`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or a bare `git stash`. Never install anything. Never stop or signal a process you did not start.
- No implementer runs an ad-hoc shell command that deletes folders, copies system programs, writes outside the worktree or starts a background process outside `cargo test`. No implementer or reviewer runs `tools/remote-acceptance/run.sh`, `docker`, or anything of `claude`, `agy`, `codex`, `gh` or `mise`.
- `unsafe` is forbidden. Plain English in comments, docs and messages, in the voice of the surrounding code.

### What a test may do (higher bar for this plan)

- **No test runs the real `ssh`**: every SSH call goes to `fake-ssh` through `smithagents_test_support::FakeSsh` (its `program()`), or to a scripted `Remote`.
- **No test opens a connection beyond loopback or binds anything but `127.0.0.1` on port 0.** A daemon a test starts on the fake remote listens with `--listen 127.0.0.1:0`.
- **No test can reach a real `claude`, `agy`, `codex`, `mise` or `gh`.** `fake-ssh` runs a command with the environment cleared, then `HOME`, `SHELL`, `PATH=/usr/bin:/bin` and `LC_ALL=C`; the fake remote's login shell reads no profile. The tools the check looks for are stand-in scripts in the fake remote's `remote-bin` folder that answer `--version` only (`claude`: `2.1.332 (Claude Code)`; `git`: `git version 2.43.0`; `mise`: `2026.10.19 macos-arm64 (2026-10-19)`; `agy`: `1.5.18`; `codex`: `codex-cli 0.151.0`), and a test that wants one missing leaves it out. The fake remote's default login `PATH` also holds `/usr/bin:/bin`, so the support crate refuses loudly, naming the program, when `claude`, `agy`, `codex` or `mise` is in either (decision 27). A daemon a test starts is the wrapper `FakeRemote` puts there (the built `smithagentsd` with `--claude-bin <fake-claude>` and fake-claude's fixture).
- **A bundle in a test** is a temporary folder holding that wrapper as `smithagentsd` (its `--version` is the built daemon's, this build's line), or a test script standing in for a daemon of another machine or protocol, with a `plugins/` folder of fixture files when the test needs one. No test reads or writes `<app home>/daemons` of the real home. `SMITHAGENTS_DAEMONS_DIR` is read only by `smithagents_app::run` and passed to `BundleRoots::for_app` as an argument; no test sets or reads it.
- Every daemon a test starts on the fake remote is stopped by the fixture's `Drop`, which signals only a process that is that home's daemon.
- No test or build of this branch opens the real `~/.smithagents`.
- Tests never run a real `gh`, `claude`, `git` host, `mise` or `agent-browser`, never capture the screen, list windows, open a native dialog or launch the app. App view tests are pure or headless (`#[gpui_kit::test]`); each task says which.
- `smithagents-test-support` is used by integration tests (`tests/`) only: a unit test inside `crates/client/src` would see a second copy of the client's types.

### What reaches the other machine

- Every value in a script's arguments is one of plan 2's checked types: `RemoteHome` and `Destination` (through `ShellWord::from(&RemoteHome)`; the destination only as `ssh`'s argument after `--`), `ShellWord::new` for any other text, `ShellWord::from(SocketAddr)` for a listen address, and `ShellWord::from(u16)` (Task 6) for a port. A script is a `Script` constant built with `checked(..)` (one line, no single quote, no backslash, no `!`, no line break: a compile error otherwise), reading its arguments only inside double quotes, printing each value with `printf "key=%s" "$v"; echo`. Nothing read back from the other machine is ever passed to a script, and the lockfile's numbers are used as numbers only.
- Every call that runs a command (`Ssh::run`, `Ssh::run_with_input`, `Ssh::run_on_own_connection`) carries `-o ClearAllForwardings=yes`; the copy adds `-o Compression=yes`; the check of a connection of its own adds `-o ControlMaster=no -o ControlPath=none`. The port-forward's own command line is unchanged (it would clear its own `-L`).
- Every wait has a limit:

| Call | Limit |
| --- | --- |
| check (the link's, as built) | 20 s |
| start (as built) | 20 s |
| machine (the check and the machine's readings) | 20 s; each `busctl` inside it `--timeout=2` |
| tools | 35 s; each program's `--version` 5 s |
| a connection of its own | 20 s |
| copy | no total; fails after 60 s without a byte taken, and 60 s after the last byte for its answer |
| activate | 45 s |
| stop | 25 s (SIGTERM, 15 s, SIGKILL) |
| log | 20 s |

### Text from the other machine

Everything the other machine prints that is shown or logged is cleaned by `smithagents_core::text` (its `hidden` list) and bounded; everything else is kept as text and never shown or logged:

| Text | Rule |
| --- | --- |
| `ssh`'s last stderr line, a failing remote command's last line (copy's `failed=`, activate's `moved=0` line) | `clean` (`ssh.rs`): hidden characters removed, a tab a space, trimmed, 256 characters |
| the copied daemon's `--version` line (`got=`) | `clean`, 256 characters |
| a log line (Show daemon log) | each run of 64 or more ASCII hex digits replaced by `[hidden]` first, then `text::line(line, 1000)`; at most 200 lines |
| a tool's `--version` first line | `text::line(line, 200)` |
| a tool's path, the login shell | `text::line(text, 1024)` and `text::line(text, 200)`; the path is never shown or logged in this version |
| `os` and `arch` when shown | `text::line(text, 32)` |
| a remote daemon's error answer (`ClientError::Api`) | message `text::line(message, 500)`; code kept only when 1 to 64 of `a-z 0-9 _`, else `http_<status>` |
| numbers (free space, sizes, ports, exit codes) | read as digits only, else unknown |

### Secrets

- The daemon's token and its certificate's fingerprint never appear in an argument list, a log line, a URL, a sentence or a view, and are never written by an install. The copy, stop and log scripts never print the lockfile; activate prints it on standard output only (as start does), which is never logged. The log view reads `run/daemon.log` alone, which the daemon never writes a token to; if one ever did, the view hides every run of 64 or more hex digits (the token's and the fingerprint's length), keeps the lines in memory only while it shows, and logs none of them. Task 5 pins this.
- The app stores no credential; `app-workspaces.json` holds neither the token nor the fingerprint.

### Names, values and texts from the design

- Bundles, first match wins: (1) already there (the check's `daemon=` is this app's version and protocol: nothing is copied); (2) the app's own, when the remote's `<os>-<arch>` is this machine's: the folder of `AppConfig::daemon_bin`, its `smithagentsd` and `plugins/`; (3) `<app home>/daemons/<os>-<arch>/`, where `SMITHAGENTS_DAEMONS_DIR` replaces `<app home>/daemons`. Kinds of machine: `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `macos-x86_64`.
- On the other machine the daemon is `<folder>/bin/smithagentsd` (that exact file name: the running check matches the executable's name) with its built-in plugins in `<folder>/bin/plugins/`, the one folder the daemon loads native plugins from (`crates/plugin-loader`'s `builtin_dir`), each file and folder there owned by that user and writable by no one else.
- The tar stream: ustar headers; `smithagentsd` mode 0700; a file under `plugins/` 0700 when the bundle's file has an execute bit (a library, as `cargo plugins pack` makes it 0755), else 0600; folders 0700; owner and group 0, times 0; a link or a special file in the bundle is refused before anything is sent. It is written by the app into `ssh`, with `-o Compression=yes` for that call. The remote unpacks it with `tar` into `<home>/bin.new` and runs `bin.new/smithagentsd --version`; anything but this app's exact line removes `bin.new` there and is reported.
- Stop and activate signal a pid only when it is alive and its process is named `smithagentsd` (plan 2's `running!`).

| Step | Says when done |
|---|---|
| `Connect over SSH` | |
| `Check the machine` | `<OS> <arch>`, then ` · <tool> <version>` for each tool found with a version, in the order git, mise, Claude Code, agy, Codex: `Linux x86_64 · git 2.43.0 · Claude Code 2.1.332` |
| `Copy the daemon` | `48 MB`, or `Already installed`; while running `31 of 48 MB` |
| `Start the daemon` | |
| `Connect` | `HTTPS, port 7443`, or `SSH port-forward: port 7443 cannot be reached from this computer` |
| `Add the repository` (only when one was given) | |

Each step is pending, running, done or failed with its sentence; a failure shows `Try again`.

| When | Sentence |
|---|---|
| no bundle | `There is no SmithAgents daemon for <OS> <arch> on this computer. Put smithagentsd for that kind of machine in <folder>, then try again.` |
| no `tar` | `tar is not installed on <name>. SmithAgents needs it to copy the daemon.` |
| the copy fails | `Copying the daemon to <name> failed: <last line>` |
| the copied daemon is the wrong one | `The daemon in <folder> is <what it printed, or "not a program that machine can run">; this app needs smithagentsd <version> protocol <n>.` |
| the daemon does not stop | `The daemon on <name> did not stop.` |
| after a first install, once, when Claude Code was found there | `SmithAgents does not check that Claude Code is signed in. To sign in: ssh <destination>, then run claude.` (one function, `install_sign_in_note`) |

and plan 2's sentences (`remote_failure_text`) for everything else (not installed, cannot be used, older, newer, did not start, port in use, SSH failures). The check's own lines are Task 8's table.

- Upgrade asks first: `Upgrade the daemon on <name>?` with `The daemon there stops while it is replaced. Agents working on <name> are cut off mid-turn and show as dead until they get their next message.`, buttons `Upgrade` and `Cancel`, Cancel the default. Restart asks the same way: `Restart the daemon on <name>?` with `The daemon there stops and starts again. Agents working on <name> are cut off mid-turn and show as dead until they get their next message.`, button `Restart`. Reinstall asks `Reinstall the daemon on <name>?` with Upgrade's text, button `Reinstall`.
- The row menu of an SSH Workspace gains `Check the machine`, `Restart daemon…`, `Reinstall daemon…` and `Show daemon log`, enabled on the open Workspace too. The banner's buttons: `Install…` (not installed, or unusable), `Upgrade…` (older), `Edit…` (port in use), `Workspaces…` (not answering); a newer daemon gets none.
- First repository (every runtime): folder mode's three choices (`ADD_CHOICES`) and a path, blank by default, labelled `First repository`, with `You can add repositories later in Settings.` under it. It is added once the shell is connected; if the daemon refuses it, the Workspace stays, Settings shows "Source repositories" and the status bar has the daemon's sentence (`repo_error_text`).
- An upgrade is never automatic, and a newer daemon is never replaced: no install, upgrade, reinstall or restart copies or stops anything on a machine whose daemon is newer.
- **`PROTOCOL`**: this plan changes no route, event, error code, lockfile field or health field, so `smithagents_core::PROTOCOL` stays the number on `main` (5 at 5286173; other branches have taken 6 and 7) and no task changes it. A task that finds it must change the wire stops and says so: then the rule is the number on `main` plus one, which the coordinator sets again after the rebase. No database migration.

### Files other builds change

Other branches change `crates/app/src/link.rs`, `shell.rs`, `shell_state.rs`, `model.rs` and `view_models.rs` too. Keep every edit there to what the task names; never reorder, rename or reformat what a task does not change.

### Dependency

- `tar` (new; nothing in `Cargo.lock` writes a tar stream): the newest version that builds on the workspace's toolchain, `default-features = false` (which leaves out its `xattr`), in `crates/client`; and `filetime`, which every `tar` 0.4 requires and which is not in `Cargo.lock` either. No other new third-party crate. Neither is in the Cargo registry folder yet: read `tar`'s documentation there once the first build has fetched it, before using it (`Header::new_ustar`, `set_mode`, `set_uid`, `set_mtime`, `Builder::append`).

### The full check and commits

- The last step of every task, from the worktree root, in the foreground with the longest timeout you have: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. If it prints `GATE BUSY`, run the very same command again, as often as it says so; never look for another check with `pgrep` and never wait by other means. Judge by `cargo test exit 0`, the clippy, fmt and themegen exits of 0, and no test `smithagentsd` listed; never by pass counts. Known flakes: the `smithagents-plugin-protocol` lib tests aborting inside `stabby`, wall-clock tests in `crates/server/tests/claude_harness.rs`, `a_command_sees_no_smithagents_variable`. Unclean only because of one: run the gate again and record both verdicts; three unclean runs in a row: stop and report BLOCKED.
- One commit per task in the style of `git log`, a body that says what and why, ending with your session's co-author trailer.

## Review Focus

1. **A working daemon stopped or replaced by a copy that is not right**: a copy that fails halfway, a bundle built for another machine or of another protocol. The running daemon stays and `bin` is untouched; a copy that ran there and was refused removes `bin.new`, and one killed in the middle leaves it for the next copy to remove (decision 28). Pinned in Task 5 (`a_wrong_bundle_is_removed_there_and_the_running_daemon_is_untouched`) and Task 7 (`an_upgrade_whose_copy_fails_leaves_the_old_daemon_running`).
2. **A signal to a process that is not the daemon**: a lockfile whose pid now belongs to another program. Stop and activate send nothing to it. Pinned in Task 5 (`stop_signals_only_the_daemon`).
3. **A newer daemon replaced by this app's older one.** No kind of run copies or stops anything; the banner offers nothing. Pinned in Task 7 (`a_newer_daemon_is_never_replaced`) and Task 10 (`a_newer_daemon_offers_nothing`).
4. **A check that changes the machine it checks**, or one that hangs on a program that never answers. Nothing on the fake remote differs after "Check the machine", and a `--version` that never ends costs 5 s, not the check. Pinned in Task 6 (`the_machine_check_changes_nothing_there`, `a_program_that_never_answers_its_version_costs_five_seconds`).
5. **A secret or hostile text from the other machine where a person reads it**: a token-shaped run in `daemon.log`, control characters in a tool's version line or a daemon's error body. Hidden or cleaned before it is shown, and never logged. Pinned in Task 5 (`the_install_puts_no_token_in_an_argument_or_a_log_line`, `a_token_in_the_log_is_never_shown`), Task 6 (`what_the_machine_prints_is_cleaned_and_bounded`) and Task 2 (`a_remote_daemons_error_body_is_one_bounded_line`).

## Decisions made while planning

1. **The orchestration is the client's** (`run_install` and `install_stops` over the `Remote` trait, reporting events); the texts and the "Connect" and "Add the repository" steps are the app's, because they need the shell. Cost if wrong: none outside `install.rs`.
2. **An "Install" run that finds an older daemon stops at the check with plan 2's "older" sentence**, so the owner goes through Upgrade's confirmation; an "Upgrade" run on a machine with no daemon installs.
3. **"Try again" runs every step again from the first**: the check is cheap, and the machine may have changed meanwhile.
4. **After an install, upgrade, reinstall or restart of the open Workspace, `AppRoot` reopens it** (a new shell and link): a link that stopped on "not installed" does not retry by itself, and a restarted daemon has a new token.
5. **The banner's "Edit…" opens the Edit form of the open Workspace**, and saving it reopens the Workspace. Today `AppRoot::edit_workspace` refuses the open Workspace (`OPEN_ANOTHER_FIRST`); Task 10 lets it through while that Workspace's link has stopped (nothing is connected to get out of step). The row menu keeps Edit disabled on the open one. Cost if wrong: one condition.
6. **The scripts share their shell by the fragments plan 2 built** (`home!`, `digits!`, `running!` in `scripts.rs`, joined with `concat!`), not a prelude joined at run time: Task 4 adds `lingers!` and `launch!`, Task 5 `stop!` and `start_body!` (all of start after the home, which start and activate both run, so activate re-types none of it), Task 6 `check_body!` (the link's check and the machine check share it, and `CHECK_SCRIPT` stays the same text) and `login_path!` (carved out of `start_body!`: start's `PATH` from the login shell, now also the tools' lookup). Cost if wrong: none (a compile-time join).
7. **Sizes are decimal megabytes**, rounded to the nearest whole, at least 1 (`48 MB`, `31 of 48 MB`); from 1000 MB on, whole gigabytes (`12 GB`).
8. **The app's own bundle** is the folder of `AppConfig::daemon_bin`: only its `smithagentsd` and `plugins/` are taken, never anything else in that folder (the app bundle's `Contents/MacOS` also holds the app).
9. **One dev-only crate of test helpers, first** (`tools/test-support`, package `smithagents-test-support`, found by the Cargo workspace's `tools/*`). Both crates' `tests/common` keep their own helpers and re-export the moved ones, so no test file changes but where two copies' signatures differed. Integration tests only (a unit test of the client would see a second copy of its types). Cost if wrong: an import line per test file.
10. **"Check the machine" is three SSH calls, one implementation** (`Remote::check_machine`, used by the start page and by the install's "Check the machine" step): the link's check with the machine's readings (20 s), the tools (35 s), and a connection of its own (20 s). The link's own check at every connect stays `CHECK_SCRIPT`, unchanged, so a connect costs nothing more. A failure of the first call ends the check; the other two keep their own failure. Cost if wrong: one SSH sign-in more per check than one call would take.
11. **A blocker is what would stop an install, and nothing in the check stops Create.** A line is a blocker when its error is one of `install_stops` (Task 7), or when SSH itself fails; the rest are fine or warnings. Create saves the Workspace whatever the check said and runs its steps, which stop at the first blocker with "Try again", as the design has a failed step retried from the row ("a machine can be set up afterwards"). Ruled so by the coordinator: nothing in the check refuses Create, a blocker included, since the check is optional and refusing Create after one would punish checking.
12. **Whether a program is signed in is "not checked" for all three.** Claude Code's `claude auth status` has no verified exit codes yet (the sign-in part, A2, verifies and uses them), and a status command may refresh a stored login, which writes on the machine; agy's only status is its plan run, which needs its own folder there and writes logs; Codex's `login status` prints part of a key and has no recordings (decision 65). So each found program's line ends `· sign-in not checked`, and the install's note says how to sign in. Cost if wrong: a line says "not checked" where a check was possible; A2 fills it.
13. **Each program's `--version` gets 5 s without writing a file and without `$!`** (which holds a `!`): inside the command substitution that reads its output, a background job is watched with `kill -0 %%` and ended with `kill %%` then `kill -s KILL %%` after 5 s. Where a shell cannot do that, the program is bounded by the tools call's 35 s only, which then fails alone ("The tools there could not be checked: …"), never the machine's or the daemon's lines. Cost if wrong: on such a shell a hanging program hides the other tools' versions.
14. **The daemon is started outside the SSH session's scope where the machine allows it.** On a systemd machine where this user lingers (logind's `Linger` for `user/_<uid>` reads `b true`) and `systemd-run --user --scope --quiet -- true` succeeds, start and activate run the daemon's command line as built after `systemd-run --user --scope --quiet --`: it then lives in a scope of the user's own service manager, which outlives the session (lingering keeps that manager), whether or not logind ends a session's processes at logout. Everywhere else it is started as today, inside the session, which survives logout wherever logind does not end a session's processes (most distributions' default). Where logind ends them (`KillUserProcesses` reads `b true`) and the user does not linger, nothing without root keeps it: the check's line says so and names `loginctl enable-linger` (which may ask for an administrator), which SmithAgents never runs. No root, no service installed, no setting changed. Cost if wrong: where the user lingers, the daemon lives and ends with that user's service manager (it ends when lingering is turned off and the last session closes, or by `systemctl --user` there), and a probe that fails falls back to today's way; the readings are `busctl` property reads, unverified on a real systemd machine (the acceptance container has no systemd).
15. **A refused sign-in of the port-forward itself backs off like a refused key** (30 s doubling to 10 minutes): `permission_failure()` and `host_key_failure()` read `ForwardFailed` as they read `SshFailed`, and its sentence gains the same hints, the permission one naming the forward's own test (`ssh -o ControlMaster=no -o ControlPath=none <destination> true`). Cost if wrong: such a failure waits longer before the next try, as the check's already does.
16. **A remote daemon's error bodies are cleaned and bounded in the client, for a remote daemon only** (`Client::from_another_machine`, used by the Connector): a local daemon's texts reach the app as on `main`. Cost if wrong: a local daemon's error with a control character shows it, as today.
17. **A remote link whose session ends soon after its connect waits longer each time.** The backoff is reset only by a session that stayed connected for `LinkConfig::steady` (30 s for a remote link; zero, which always resets, for a local one, as on `main`); a shorter one leaves it doubling, as a failed connect does. Cost if wrong: a remote daemon that drops its stream every 20 s is asked again more slowly.
18. **An events handshake over tungstenite's limit reads a sentence of the client's own**: `Error::AttackAttempt` (an answer head over 64 KiB, or in too many pieces) becomes a `ClientError` variant of its own, `EventsHandshakeTooLarge`, reading `event stream failed: the daemon's answer to the event stream's handshake is too large to read`, with no word of the library's in it (wrapping it in `tungstenite::Error::Io` would put `IO error:` there). Cost: the four exhaustive matches of `ClientError` in the app gain it beside `Ws`.
19. **Show daemon log reads the end of `run/daemon.log` only**: at most its last 256 KiB, of those the last 200 lines, and its size; `daemon.log.1` is never read. The log is rotated only at a start (over 10 MiB), and a remote daemon never restarts by itself, so the view says how large the whole log is. Cost if wrong: an older error is in `daemon.log.1`, read by hand.
20. **A kind of machine names a folder only when its names are plain**: an `os` and an `arch` of 1 to 32 of `a-z 0-9 _` each (Rust's names are) make `<daemons>/<os>-<arch>`; anything else finds no bundle, and its sentence names no folder. The other machine's `uname` answer can never steer a path on this computer.
21. **The guide stays `docs/workspaces.md`** ("A Workspace on another machine"), where plan 2 wrote it, rather than a second document `docs/remote-runtimes.md` as the design first named it; the acceptance run's own `README.md` sits with its tool. Cost if wrong: a file name.
22. **The questions before an upgrade, a reinstall and a restart, and the Remove question, are one function of the start page** (`views/workspaces/confirm.rs`, `ask`), with `remove.rs`'s rules (Cancel focused, Enter is Cancel, only the confirm button goes ahead). The plugin-tools branch has the same rule as `views/question.rs` (not on `main` at 5286173); whichever of the two branches merges second makes the start page use that one file at its rebase. Cost if wrong: one rename at a rebase.
23. **The install's note is one function** (`install_sign_in_note(destination)`, the sign-in part replaces its text), shown once after a first install when Claude Code was found there; agy's and Codex's lines already say "sign-in not checked".
24. **The check's sentences for missing programs are the agent-programs design's, one function each, without its "install … from Settings, Agent defaults" clause**, which is not true until that part's app plan; that plan adds the clause in the same functions. The machine's name in a check line is the Workspace's name as shown, or, for the New form's check before a name is typed, the SSH destination.
25. **One SSH operation of the page at a time** (a check, the steps or a log read): while one runs, the items that would start another are disabled under `Wait for the steps under way to end.`; the link's own calls are not counted. There is no Cancel for the steps: each has a limit, and killing `ssh` in the middle of activate would leave the machine half done.
26. **The acceptance run is a Cargo workspace member binary** (`tools/remote-acceptance`, so the gate compiles it against the code) **with a shell script and an image definition**, run by a person on purpose (`run.sh`): never a test, never part of the gate, never run by an implementer or a reviewer.
27. **The fake remote's default login `PATH` ends in `/usr/bin:/bin`**, so a tool a test leaves out of `remote-bin` is looked up there too. Rather than trust that no real `claude`, `agy`, `codex` or `mise` lives there, the support crate checks before any check through a `FakeRemote` and panics, naming the program and the folder, when one does (Task 6). Cost: on a machine that has one of them in `/usr/bin` or `/bin` (a distribution's package, say), every test that checks the machine through a `FakeRemote` fails, loudly, until the stand-in machine gets a lookup path of its own (a login `PATH` of the test's folders only, with what the login shell itself needs); the gate's machine has none there.
28. **A copy killed in the middle leaves `bin.new` there** (a stall, an input error, a dropped connection: nothing on the other machine runs to remove it); the next copy removes it before anything else, and `bin` and the running daemon are never touched by it. Review Focus 1's halfway copy is pinned by a copy that runs there and is refused (Task 7).

---

### Task 1: One crate of test helpers

Tests: none of its own: a refactor whose tests are every existing test of `crates/client` and `crates/app`, unchanged in their assertions.

**Files:**
- Create: `tools/test-support/Cargo.toml` (package `smithagents-test-support`, version, edition, license and `publish` from the workspace, `[lints] workspace = true`; dependencies `smithagents-client` and `smithagents-core` by path, and the workspace's `tokio`, `futures`, `tempfile`, `tracing`, `tracing-subscriber`, `rustix` with `process`), `tools/test-support/src/lib.rs`, `tools/test-support/src/daemon.rs`, `tools/test-support/src/remote.rs`, `tools/test-support/src/logs.rs`
- Modify: `crates/client/Cargo.toml` and `crates/app/Cargo.toml` (`[dev-dependencies] smithagents-test-support = { path = "../../tools/test-support" }`), `crates/client/tests/common/mod.rs`, `crates/app/tests/common/mod.rs`, `crates/app/tests/common/remote.rs` (the moved items' definitions go; each keeps its own and re-exports the moved ones with `pub use smithagents_test_support::…`), `crates/client/tests/remote.rs` (only its local `https_on` goes) and `crates/client/tests/connect.rs` (only its local `https_on` and `running` go), the call sites listed under Interfaces, `Cargo.lock` (the new package's entry and its dependency lines, nothing else)

**Interfaces:**
- Consumes: the helpers as built in `crates/client/tests/common/mod.rs` and `crates/app/tests/common/{mod,remote}.rs`.
- Produces (`smithagents_test_support`), with the client copy's signatures unless said:

| Moved | From |
| --- | --- |
| `daemon_bin`, `fake_ssh_bin`, `fake_claude`, `claude_fixture`, `shell_script`, `chmod`, `git`, `init_repo`, `READY_PATIENCE` | both crates' tests |
| `TestHome`, `stop_daemon`, `stop_a_starting_daemon`, `runs_the_daemon_of`, `pid_alive` | both (the client's `stop_daemon`, which signals only a process that is that home's daemon, is the one kept) |
| `FakeSsh`, `FakeRemote`, `ScriptedRemote`, `Asked`, `Forwards`, `scripted_config`, `check_report` | both |
| `https_on`, `running`, `not_running`, `local_daemon` | the app's `common/remote.rs`, and the client's `tests/remote.rs` (`https_on`) and `tests/connect.rs` (`https_on`, `running`) |
| `log_capture`, `Captured` | the client's (later tasks use them from both crates) |

  ```rust
  /// The client's: the app's one-argument calls pass `Some("127.0.0.1")`, the address the
  /// app's copy always set.
  pub fn scripted_config(https: Option<HttpsListen>, https_address: Option<&str>) -> RemoteConfig;
  impl FakeRemote {
      /// The client's: `run/daemon.log` in `home` (the app's `log()` has no caller in its tests).
      pub fn log(&self, home: &Path) -> String;
      /// The app's: renames `~/.smithagents/bin/smithagentsd`, a running daemon goes on.
      pub fn remove_daemon(&self);
  }
  impl ScriptedRemote {
      /// The app's.
      pub fn times(&self, what: Asked) -> usize;
      /// What it was asked, each with when.
      pub fn asked_at(&self) -> Vec<(Asked, std::time::Instant)>;
  }
  ```
- Stays in each crate: the client's TLS servers (`TlsServer`, `tls_server`, `echo`, `Counted`), `ensure_ready`, the plugin and git-host fixtures, `connect_patiently`, `an_agent_answers`, `free_port`; the app's `Switch`, `ui`, `root`, `intents`, `feedback*` and `tools`.
- The crate finds the workspace root from its own `CARGO_MANIFEST_DIR` (two levels below it, as `crates/client` is). Its `lib.rs` says it is dev-only and for integration tests only.

- [ ] **Step 1: Make the crate** with the table's items, copied from the client's `tests/common/mod.rs` and, for what only the app had, from the app's; where the copies differ, the union, with the client's behaviour kept under the shared name.

- [ ] **Step 2: Make both crates' tests use it**: remove the moved definitions from their `tests/common`, re-export them, and change only the calls whose signature differed (the app's `scripted_config(https)` becomes `scripted_config(https, Some("127.0.0.1"))`, so a later app test with HTTPS through a `ScriptedRemote` still names an address and never asks a route). No assertion is changed or removed.

- [ ] **Step 3: Check that nothing is defined twice**: `grep -rn "pub struct FakeSsh\|pub struct ScriptedRemote\|pub struct FakeRemote\|pub fn daemon_bin\|pub struct TestHome\|pub fn stop_daemon" crates/*/tests tools/test-support` lists `tools/test-support` only. Then `cargo test -p smithagents-client --tests` and `cargo test -p smithagents-app --tests`: every test as before.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `test: one crate of the helpers the client's and the app's tests share`.

---

### Task 2: The link: a refused port-forward backs off; three texts and one pace

Tests: unit tests in `crates/client/src/remote/error.rs` and `crates/app/src/link.rs`; tokio tests in `crates/client/tests/{answer_limits,connect}.rs` and `crates/app/tests/link.rs`; pure tests in `crates/app/tests/workspace_vm.rs`.

**Files:**
- Modify: `crates/client/src/remote/error.rs` (`ssh_message` reads `ForwardFailed` too), `crates/client/src/api.rs` (`Client::from_another_machine`, the error bodies, `ClientError::EventsHandshakeTooLarge` and `open_events`'s use of it), `crates/client/src/remote/connect.rs` (`client_for`, `connect.rs:534`, the one production `Client::new` there, becomes `Client::new(..).from_another_machine()`; the two in its `#[cfg(test)]` module stay), `crates/app/src/workspace_vm.rs` (`remote_failure_text`'s `ForwardFailed` arm), `crates/app/src/link.rs` (`LinkConfig::steady`, the pace in `run`), `crates/app/tests/common/remote.rs` (`Switch::end_each_events_socket`)
- Modify, to keep compiling, each edit limited to adding `| ClientError::EventsHandshakeTooLarge` beside `ClientError::Ws(_)` in an exhaustive match, read as `Ws` is: `crates/app/src/intent_vm.rs` (`daemon_text`), `crates/app/src/view_models.rs` (`repo_error_text`), `crates/app/src/feedback/submit_vm.rs` (`send_failure`, `submit_error_text`)
- Test: as above

**Interfaces:**
- Consumes: plan 2's `RemoteError`, `LinkConfig`, `Exit::Refused`, `Connector`, `Switch`; Task 1's `ScriptedRemote::asked_at`.
- Produces:
  ```rust
  // crates/client/src/remote/error.rs: unchanged signatures; host_key_failure() and
  // permission_failure() now read RemoteError::ForwardFailed { last_line } as they read SshFailed.

  // crates/client/src/api.rs
  /// The most characters of a remote daemon's error message the client keeps.
  pub const MAX_ERROR_MESSAGE_CHARS: usize = 500;
  pub enum ClientError { /* as built, plus */
      /// tungstenite refused the events handshake's answer for its size or its pieces
      /// (`tungstenite::Error::AttackAttempt`): a text of the client's own, none of the library's.
      #[error("event stream failed: the daemon's answer to the event stream's handshake is too large to read")]
      EventsHandshakeTooLarge,
  }
  impl Client {
      /// For a daemon on another machine: every `ClientError::Api` it makes has its message as
      /// `text::line(message, MAX_ERROR_MESSAGE_CHARS)`, and its code only when it is 1 to 64
      /// of `a-z 0-9 _`, else `http_<status>`. `is_too_large` still reads the client's own code.
      pub fn from_another_machine(self) -> Client;
  }

  // crates/app/src/link.rs
  pub struct LinkConfig { /* as built, plus */
      /// A session connected for less than this does not reset the backoff: the next wait goes
      /// on doubling, as after a failed connect. 30 s for a remote link (`LinkConfig::remote`);
      /// zero for a local one (`LinkConfig::new`), which always resets, as on `main`.
      pub steady: Duration,
  }

  // crates/app/tests/common/remote.rs
  impl Switch {
      /// Carries every connection, and ends each events socket as soon as its upgrade is through.
      pub fn end_each_events_socket(&self);
  }
  ```
- `remote_failure_text`'s `ForwardFailed { last_line }`: `The SSH port-forward to <destination> failed: <last_line>` as built, then for a host-key failure ` Run "ssh <destination>" once in a terminal to accept that machine's host key.`, and for a permission failure ` The port-forward signs in on a connection of its own: check that "ssh -o ControlMaster=no -o ControlPath=none <destination> true" works in a terminal without asking anything.`
- `open_events`: `Ok(Err(tungstenite::Error::AttackAttempt))` is `ClientError::EventsHandshakeTooLarge`, whose text holds no word of the library's (no `IO error:`, no `Attack attempt detected`), so the banner's second line reads `could not reach the daemon: event stream failed: the daemon's answer to the event stream's handshake is too large to read`. For a local daemon too (it never sends one). The app reads it wherever it reads `ClientError::Ws`: the daemon could not be reached.
- `run`: on `reached`, `delay = backoff_min` only when the session was connected for at least `config.steady`; `refused_delay` and `announced` as built. A running link's `LinkConfig` does not change, so a test of two `steady` values starts two links.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // error.rs unit tests (other_lines_are_neither drops its ForwardFailed lines)
  #[test]
  fn a_refused_port_forward_is_read_as_a_refused_call() {
      let forward = |line: &str| RemoteError::ForwardFailed { last_line: line.into() };
      assert!(forward("dev@build.example: Permission denied (publickey).").permission_failure());
      assert!(forward("Host key verification failed.").host_key_failure());
      for line in ["Could not request local forwarding.",
                   "the port-forward's socket was answered by another user's program",
                   "the temporary folder cannot be trusted: another user owns it or can write in it"] {
          assert!(!forward(line).permission_failure() && !forward(line).host_key_failure(), "{line}");
      }
  }

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_refused_port_forward_says_what_to_try() {
      let text = remote_failure_text("build box", "dev@build.example", &RemoteError::ForwardFailed {
          last_line: "dev@build.example: Permission denied (publickey).".into() });
      assert_eq!(text, "The SSH port-forward to dev@build.example failed: dev@build.example: Permission denied (publickey). The port-forward signs in on a connection of its own: check that \"ssh -o ControlMaster=no -o ControlPath=none dev@build.example true\" works in a terminal without asking anything.");
  }

  // crates/app/tests/link.rs
  #[tokio::test]
  async fn a_refused_sign_in_of_the_port_forward_is_asked_again_slowly() {
      // a ScriptedRemote: checks answer running(<a local daemon's info, no tls>), the Workspace
      // always forwards, forward_as(Fails(ForwardFailed { "dev@build.example: Permission denied (publickey)." }));
      // refused limits 150 ms to 300 ms, the ordinary backoff 10 ms:
      // asked_at()'s checks are at least 150, 300 and 300 ms apart; the banner's text is the sentence above
  }

  #[tokio::test]
  async fn a_session_that_ends_at_once_waits_longer_each_time() {
      // a local daemon behind a Switch with end_each_events_socket(); a ScriptedRemote whose
      // check answers running(<its info with the Switch's port>), forwards AsAsked;
      // backoff 100 ms to 2 s, steady 1 h: the checks come at least 100, 200 and 400 ms apart
      // then a second link, steady 300 ms, behind a Switch that carries: after a session of more
      // than 300 ms is ended (switch.take_over(), then switch.carry()), the next wait is back to
      // about 100 ms
  }

  // link.rs unit test (no support crate in a unit test: the remote is an SshRemote of a
  // RemoteConfig made by hand, which runs nothing until asked)
  #[test]
  fn a_local_link_always_resets_its_backoff() {
      assert_eq!(LinkConfig::new(home, bin, "0.1.0".into()).steady, Duration::ZERO);
      assert_eq!(LinkConfig::remote(remote, "build box".into(), "0.1.0".into()).steady, Duration::from_secs(30));
  }

  // crates/client/tests/answer_limits.rs: a_snapshot_or_an_events_answer_over_its_limit_says_so
  // now expects "event stream failed: the daemon's answer to the event stream's handshake is too large to read"
  // as the whole of error.to_string(), and no "IO error" and no "Attack attempt" in it

  // crates/client/tests/connect.rs (a stand-in loopback server behind the relay)
  #[tokio::test]
  async fn a_remote_daemons_error_body_is_one_bounded_line() {
      // the stand-in answers a request with 409 {"error":"x\u001b[31m","message":"<ESC>[31m, U+202E, a line break and 1 MiB of text>"}
      // through the Connector's client: ClientError::Api { status: 409, code: "http_409", message }
      // where message has no control or hidden character, no line break, and at most 500 characters;
      // {"error":"repo_overlaps","message":"That folder overlaps another repository of this Workspace."}
      // reads as it is; a client of Client::new (a local daemon) keeps both bodies as on main
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test link refused_sign_in_of_the_port_forward 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `fix(client,app): a refused port-forward backs off; remote texts are bounded; a short session waits longer`.

---

### Task 3: Bundles and the tar stream

Tests: unit and integration tests in `crates/client` on temporary folders (no SSH).

**Files:**
- Create: `crates/client/src/remote/bundle.rs`
- Modify: `Cargo.toml` (workspace: `tar`), `crates/client/Cargo.toml`, `crates/client/src/remote/mod.rs` (exports), `Cargo.lock` (limited to the `tar` and `filetime` package entries and the client's new dependency line; no other line changes)
- Test: `crates/client/tests/bundle.rs`

**Interfaces:**
- Produces:
  ```rust
  /// The app's own daemon: this machine's kind and the folder its smithagentsd is in.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct OwnDaemon { pub os: String, pub arch: String, pub folder: PathBuf }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct BundleRoots { pub own: Option<OwnDaemon>, pub daemons_dir: PathBuf }
  impl BundleRoots {
      /// own: std::env::consts::{OS, ARCH} and `daemon_bin`'s folder; daemons_dir: the
      /// non-empty `daemons_dir_env` (SMITHAGENTS_DAEMONS_DIR, read by the caller), else <app home>/daemons.
      pub fn for_app(app_home: &Path, daemon_bin: &Path, daemons_dir_env: Option<OsString>) -> Self;
      /// The own folder when os-arch is this machine's and it holds a smithagentsd, else
      /// <daemons_dir>/<os>-<arch>/ when it holds one, else NoBundle naming that folder. An os or
      /// an arch that is not 1 to 32 of a-z 0-9 _ names no folder: NoBundle { folder: None }.
      pub fn find(&self, os: &str, arch: &str) -> Result<Bundle, BundleError>;
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct BundleFile { pub path: PathBuf /* relative: smithagentsd, plugins/... */, pub dir: bool, pub size: u64, pub mode: u32 /* as sent */ }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Bundle { pub folder: PathBuf, pub files: Vec<BundleFile>, pub size: u64 }
  impl Bundle {
      /// The bundle in `folder`: its smithagentsd and its plugins/, read with symlink_metadata.
      pub fn read(folder: &Path) -> Result<Bundle, BundleError>;
  }
  #[derive(Debug, thiserror::Error)]
  pub enum BundleError {
      /// No smithagentsd for that kind of machine; where it would go, when its names can name a folder.
      NoBundle { folder: Option<PathBuf> },
      /// In the bundle `folder`, `file` (relative to it) is a symbolic link, or neither a regular
      /// file nor a folder.
      NotAFile { folder: PathBuf, file: PathBuf },
      /// In the bundle `folder`, `file` has a name ustar cannot hold.
      TooLong { folder: PathBuf, file: PathBuf },
      /// In the bundle `folder`, `file` could not be read.
      Io { folder: PathBuf, file: PathBuf, source: io::Error },
  }
  /// The bundle's tar stream (ustar): smithagentsd 0700; a file under plugins/ 0700 when it has
  /// an execute bit in the bundle, else 0600; folders 0700; owner and group 0, times 0, no names
  /// but the bundle's own; written as it goes.
  pub fn write_tar(bundle: &Bundle, out: impl Write) -> io::Result<()>;
  /// The exact length of `write_tar`'s stream, headers, padding and end blocks included,
  /// computed from the bundle's files without reading them: what a copy's progress counts to.
  pub fn tar_len(bundle: &Bundle) -> u64;
  /// "48 MB": decimal megabytes, rounded, at least 1.
  pub fn megabytes(bytes: u64) -> u64;
  ```
- `read` and `find` take only `smithagentsd` (a regular file) and `plugins/` (walked in name order, a folder before what it holds) from a folder. The `Display` of every `BundleError` names no path (the app's sentence names the folder; a log line never holds a path of the owner's home).

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[test]
  fn the_first_bundle_wins_and_a_missing_one_names_its_folder() {
      // own = this machine's kind with folder A (holding smithagentsd); daemons_dir D with
      // D/linux-x86_64/smithagentsd
      let roots = BundleRoots { own: Some(own(&a)), daemons_dir: d.clone() };
      assert_eq!(roots.find(OS, ARCH).unwrap().folder, a);
      assert_eq!(roots.find("linux", "x86_64").unwrap().folder, d.join("linux-x86_64"));
      assert!(matches!(roots.find("linux", "aarch64"),
                       Err(BundleError::NoBundle { folder: Some(f) }) if f == d.join("linux-aarch64")));
      assert_eq!(BundleRoots::for_app(&home, &bin, Some("/path/to/elsewhere".into())).daemons_dir,
                 PathBuf::from("/path/to/elsewhere"));
      assert_eq!(BundleRoots::for_app(&home, &bin, Some("".into())).daemons_dir, home.join("daemons"));
  }

  #[test]
  fn a_kind_that_cannot_name_a_folder_finds_nothing() {
      let long = "a".repeat(33);
      for (os, arch) in [("../x", "x86_64"), ("linux", "x86_64/.."), ("Linux", "x86_64"), ("", "x86_64"),
                         ("linux", long.as_str())] {
          assert!(matches!(roots.find(os, arch), Err(BundleError::NoBundle { folder: None })), "{os} {arch}");
      }
  }

  #[test]
  fn only_the_daemon_and_its_plugins_are_taken() {
      // the own folder also holds host-desktop and deps/: the bundle lists smithagentsd,
      // plugins/, plugins/a/, plugins/a/lib.so (0755 there), plugins/a/plugin.toml (0644), in that
      // order, with modes 0o700, 0o700, 0o700, 0o700, 0o600; size is the files' total
  }

  #[test]
  fn a_link_or_special_file_in_a_bundle_is_refused() {
      // plugins/x a symbolic link to a folder outside: NotAFile { folder: a, file: "plugins/x" }
      // smithagentsd itself a symbolic link: NotAFile { file: "smithagentsd", .. }; a FIFO under plugins/: NotAFile
      // no error's Display holds the scratch folder's path
  }

  #[test]
  fn the_tar_stream_has_the_modes_and_nothing_else() {
      // write_tar into a Vec; read back with tar::Archive: the entries are exactly the bundle's,
      // ustar, with its modes, uid 0, mtime 0, no entry a link; unpacked with /usr/bin/tar -x -f - -C <tmp>
      // (as the remote does) the files' bytes equal the bundle's; the Vec's length is tar_len(&bundle),
      // for an empty plugins/ and for files of 0, 1, 511, 512 and 513 bytes
  }

  #[test]
  fn sizes_read_in_whole_megabytes() {
      assert_eq!(megabytes(48_000_000), 48);
      assert_eq!(megabytes(31_499_999), 31);
      assert_eq!(megabytes(1), 1);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test bundle 2>&1 | head -20`.

- [ ] **Step 3: Implement `bundle.rs`** as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(client): bundles of the daemon, and their tar stream`.

---

### Task 4: The daemon starts outside the SSH session where it can

Tests: the scripts' unit tests in `crates/client/src/remote/scripts.rs` (its fake machine, every `sh` of `shells()` and every login shell installed); tokio tests in `crates/client/tests/remote.rs`.

**Files:**
- Modify: `crates/client/src/remote/scripts.rs` (fragments `lingers!` and `launch!`; `START_SCRIPT` launches through `launch!`; its doc comment; the tests' `Machine` gains `systemd(..)` and its stand-in daemon writes `smithagentsd.pid`)
- Test: `crates/client/src/remote/scripts.rs` (tests), `crates/client/tests/remote.rs`

**Interfaces:**
- Consumes: plan 2's `START_SCRIPT`, `home!`, `digits!`, `running!`, `parse_start`.
- Produces (fragments, for Tasks 5 and 6):
  - `lingers!`: `lg=1` when `busctl --timeout=2 get-property org.freedesktop.login1 /org/freedesktop/login1/user/_<id -u> org.freedesktop.login1.User Linger` prints `b true`, `lg=0` for `b false`, else empty (no `busctl`, no answer, anything else).
  - `launch!`: with `p` (the login shell's `PATH`), `h`, `g`, `lg` (`START_SCRIPT` runs `lingers!` before it) and the arguments set as `START_SCRIPT` sets them: when `lg=1`, `sr="$(command -v systemd-run)"` is not empty and `"$sr" --user --scope --quiet -- true </dev/null >/dev/null 2>&1` succeeds, runs `PATH="$p" "$sr" --user --scope --quiet -- nohup "$h/bin/smithagentsd" --home "$h" --no-idle-exit "$@" </dev/null >>"$g" 2>&1 &`; else the same command line without `"$sr" --user --scope --quiet --`, as built. `systemd-run --scope` execs the command in its own process, so `jobs -p` still gives the daemon's pid and `running!` its name.
- `START_SCRIPT`'s answer is unchanged (`parse_start` is not touched). The busctl and systemd-run command lines are from systemd's `busctl(1)`, `systemd-run(1)` and `org.freedesktop.login1(5)`; no test runs a real one (stand-ins on the fake machine's `PATH`; the gate's machine has neither program), and the acceptance container has no systemd. On a Linux machine with systemd where the test user lingers, a fake remote's start would go through that machine's real `systemd-run --user --scope`: harmless (the fixture still stops the daemon by its pid), and said in the test module's comment.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // scripts.rs tests: Machine gains systemd(linger: Option<bool>, scope_works: bool): stand-ins
  // busctl (prints "b true"/"b false" for the Linger property of user/_<uid>, exit 1 for anything
  // else or when linger is None) and systemd-run (requires "--user --scope --quiet --", appends
  // its arguments to <scratch>/systemd-run.calls, then exits 1 when !scope_works, else writes its
  // own $$ to <scratch>/systemd-run.pid, shifts past "--" and execs the rest). The Machine's
  // stand-in daemon also writes its own $$ to smithagentsd.pid beside smithagentsd.args (its
  // lockfile names this test's process, so the lockfile proves nothing about who launched it)
  #[test]
  fn the_daemon_is_started_outside_the_session_where_the_user_lingers() {
      for shell in shells() {
          let m = Machine::new(shell); m.systemd(Some(true), true);
          // the start answers started=1 with the stand-in daemon's lockfile, and systemd-run.calls is
          // "--user --scope --quiet -- true" then
          // "--user --scope --quiet -- nohup <home>/bin/smithagentsd --home <home> --no-idle-exit"
          // systemd-run.pid (the launch's: the probe, which execs `true`, writes it first and the launch then writes it again) equals smithagentsd.pid:
          // the daemon runs in the process systemd-run exec'd into
      }
  }

  #[test]
  fn without_lingering_or_a_user_manager_it_starts_as_before() {
      // systemd(Some(false), true), systemd(None, true), systemd(Some(true), false), and no stand-ins at all:
      // started=1 as before; systemd-run.calls holds at most the probe line, and smithagentsd.pid is
      // not systemd-run.pid; the daemon's arguments are those of plan 2's test
      // the_daemon_put_by_hand_is_found_started_and_found_running
  }

  // the_scripts_arrive_whole_through_every_login_shell also runs a start with systemd(Some(true), true)
  ```

  ```rust
  // crates/client/tests/remote.rs (fake-ssh; the fake remote's PATH has no systemd-run, as this machine's)
  #[tokio::test]
  async fn a_machine_without_systemd_starts_the_daemon_as_before() {
      // FakeRemote::new(): start() answers the daemon's lockfile; started_args as before
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --lib scripts::tests::the_daemon_is_started_outside 2>&1 | tail -20`.

- [ ] **Step 3: Implement** the two fragments and `START_SCRIPT`'s launch through `launch!`; update the script's doc comment (it says why `nohup` is not what keeps the daemon, and now how it leaves the session).

- [ ] **Step 4: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 5: Commit** — `feat(client): the daemon is started outside the SSH session where the user lingers`.

---

### Task 5: The runner's standard input; copy, activate, stop and the log

Tests: unit tests of the parsers and the scripts (`scripts.rs`'s fake machine, every shell); tokio tests in `crates/client/tests/{ssh,remote}.rs` with `FakeRemote` and the wrapper of the real daemon; `fake-ssh`'s own unit tests; pure tests in `crates/app/tests/workspace_vm.rs`.

**Files:**
- Modify: `crates/client/src/remote/ssh.rs` (`run_with_input`; `ShellWord`'s `From<u16>` comes in Task 6), `crates/client/src/remote/scripts.rs` (`stop!`; `start_body!`, carved out of `START_SCRIPT`, which keeps the same text; `COPY_SCRIPT`, `ACTIVATE_SCRIPT`, `STOP_SCRIPT`, `LOG_SCRIPT`), `crates/client/src/remote/ops.rs` (the trait's four methods; `SshRemote`'s; `parse_copy`, `parse_activate`, `parse_stop`, `parse_log`; `DaemonLog`), `crates/client/src/remote/error.rs` (three variants), `crates/client/src/remote/mod.rs` (exports), `tools/fake-ssh/src/main.rs` (`Compression=yes`), `tools/test-support/src/remote.rs` (`ScriptedRemote`'s answers; `FakeRemote::bundle_of_this_daemon`, `bundle_script`, `bundle_with_file`; and, limited to this, `FakeRemote::without_daemon()` puts `daemon_home()` among the homes its `Drop` stops, so a daemon that copy and activate start there is stopped too: `stop_daemon` does nothing where there is no lockfile), `crates/app/src/workspace_vm.rs` (`remote_failure_text`'s three arms)
- Modify, to keep compiling: `crates/app/tests/link.rs` (`FailingChecks`: the four methods `unreachable!`), `crates/client/tests/connect.rs` (`GatedChecks`: the four delegate to `inner`)
- Create: `crates/client/tests/install_secrets.rs` (the token test alone in its binary, as `connect_secrets.rs` is: `log_capture` captures only there)
- Test: as above

**Interfaces:**
- Consumes: Task 3's `Bundle`, `write_tar`, `tar_len`; Task 4's `launch!`, `lingers!`; plan 2's `Remote`, `Ssh::run`, `Ssh::args`, `RUN_OPTIONS`, `clean`, `parse_start`, `running!`, `RemoteError`, `DaemonVersion::line`.
- Produces:
  ```rust
  // ssh.rs
  /// Runs `sh -c '<script>' smithagents <args quoted>` as `run` does (its arguments plus
  /// `-o Compression=yes` before `-p`), with what `input` writes as its standard input. `input`
  /// runs on a thread of its own, writing into a pipe of at most four 64 KiB chunks; each chunk
  /// `ssh` takes is told to `progress` with the bytes taken so far. No byte taken for `stall`:
  /// the call's process group is killed, SshTimedOut. Once `input` returned, standard input is
  /// closed and the answer gets `finish`: else SshTimedOut, the same error (a caller cannot tell
  /// the two apart, and says nothing that would). An `input` that fails kills the call:
  /// BadAnswer("what was sent could not be read: <error>"). `ssh` ending before it took everything
  /// (a broken pipe) is no error of its own: the call ends as its exit says (255: SshFailed).
  pub async fn run_with_input(&self, script: &Script, args: &[ShellWord],
      input: impl FnOnce(&mut dyn std::io::Write) -> std::io::Result<()> + Send + 'static,
      progress: &(dyn Fn(u64) + Send + Sync), stall: Duration, finish: Duration)
      -> Result<SshOutput, RemoteError>;

  // ops.rs: Remote gains
  /// Into <home>/bin.new, checked against `expected`'s line (stall 60 s, finish 60 s).
  fn copy<'a>(&'a self, bundle: &'a Bundle, expected: &'a DaemonVersion,
      progress: &'a (dyn Fn(u64) + Send + Sync)) -> BoxFuture<'a, Result<(), RemoteError>>;
  /// Stops the daemon there, puts bin.new in bin's place, starts the daemon as start does (45 s).
  fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>>;
  /// 25 s.
  fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>>;
  /// 20 s.
  fn log(&self) -> BoxFuture<'_, Result<DaemonLog, RemoteError>>;

  /// The end of run/daemon.log there.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct DaemonLog {
      /// At most the last 200 lines of its last 256 KiB, each with every run of 64 or more ASCII
      /// hex digits replaced by "[hidden]", then text::line(line, 1000); blank ones dropped.
      pub lines: Vec<String>,
      /// The whole file's size; None when it was not read.
      pub bytes: Option<u64>,
  }

  // error.rs: RemoteError gains (none retried by the link; their Display names no path)
  CopyFailed { last_line: String },
  WrongBundle { folder: PathBuf, got: Option<String>, needed: DaemonVersion },
  DidNotStop,
  ```
- Scripts (POSIX `sh`, `Script` constants, `printf "key=%s" "$v"; echo` for every value):
  - **Copy** (`$1` home, `$2` the expected line `ShellWord::new(&expected.line())`): a home that is not absolute once `~/` is expanded prints `copied=0` and `failed=the folder is not an absolute path there`; else makes the home when missing (`mkdir -p`, then 0700 when it made it), removes `bin.new`, makes it (0700), `tar -x -f - -C <home>/bin.new` from standard input; a failure of `mkdir` or `tar` removes `bin.new` and prints `copied=0` and `failed=<its last stderr line>`. Then `[ -f bin.new/smithagentsd ]` and `bin.new/smithagentsd --version </dev/null 2>/dev/null`, its first line of the first 4 KiB: the exact `$2` prints `copied=1`; anything else removes `bin.new` and prints `copied=0` and `got=<that line, or empty>`.
  - **Stop** (`$1` home), fragment `stop!`: when `running!` says the lockfile's pid is the daemon, SIGTERM, `kill -0` every 0.2 s for up to 15 s, then SIGKILL and 2 s more; prints `stopped=1` (also when nothing ran) or `stopped=0`.
  - **Start**, fragment `start_body!`: `START_SCRIPT` from `a="$2"` to its end (the `running!` answer, `run/`, the log's move, `login_path`'s text, `lingers!`, `launch!`, the wait), the same text; `START_SCRIPT` becomes `concat!(home!(), start_body!())`, byte for byte what it was (a test compares it with the text at the end of Task 4).
  - **Activate** (`$1` home, `$2` listen or empty): no `bin.new` prints `moved=0` and `failed=nothing was copied there` and stops nothing. Else `stop!` (`stopped=0` ends it there, nothing moved); then `bin.old` removed, `bin`, when there (a first install has none), moved to `bin.old`, `bin.new` to `bin`, `bin.old` removed when there, `moved=1`; a move that fails puts `bin.old`, when there, back as `bin` and prints `moved=0` and `failed=<its last line>`. Then, once the daemon was stopped, `start_body!`, so the daemon in `bin` (the new one, or the old one put back) runs, and its answer as start prints it. ACTIVATE re-types none of START's text.
  - **Log** (`$1` home): `log_bytes=<the size of run/daemon.log, digits>` (`0` when there is none), `log_begin=1`, then `tail -c 262144 run/daemon.log | tail -n 200`. It reads nothing else.
- `SshRemote::copy`: `copied=1` is Ok; `got=` is `WrongBundle { folder: bundle.folder, got: (non-empty).then(clean), needed: expected }`; `failed=` is `CopyFailed { last_line: clean(..) }`; a runner error is `CopyFailed` with ssh's last line, `no answer in time` for `SshTimedOut` (a stall, or no answer once all was sent: the runner does not tell them apart), or the input's error. A copy that is killed (a stall, an input error) can leave `bin.new` there; the next copy removes it before anything else. `stop`: `stopped=0` is DidNotStop. `activate`: `stopped=0` is DidNotStop; `moved=0` is `CopyFailed`; then `parse_start` on the rest (PortInUse, DidNotStart as built).
- `fake-ssh`: `Compression=yes` joins `KNOWN_OPTIONS`, allowed on a command only (refused on a forward and on `-G`). A command's standard input already reaches the fake remote's `sh` as it is (`run` inherits it): nothing else to learn for the stream. `hang` reads none of it, so a writer stalls once the pipe is full; `fail` exits before reading, so the writer meets a broken pipe.
- `remote_failure_text` gains: `CopyFailed` `Copying the daemon to <name> failed: <last_line>`; `WrongBundle` `The daemon in <folder> is <got, or "not a program that machine can run">; this app needs smithagentsd <version> protocol <n>.`; `DidNotStop` `The daemon on <name> did not stop.`
- Support crate: `Asked::{Copy, Activate, Stop, Log}`; `ScriptedRemote::{answer_copies, answer_activates, answer_stops, answer_logs}` (each `Vec<Result<_, RemoteError>>`, in turn then the last again; a scripted copy reports `tar_len(bundle)` to `progress` in two halves, as a real one counts the stream's bytes); `FakeRemote::bundle_of_this_daemon(&self) -> Bundle` (a folder of its scratch with the wrapper as `smithagentsd` and `plugins/fixture/` holding `lib.so` 0755 and `plugin.toml` 0644), `bundle_script(&self, version_line: &str) -> Bundle` (a `smithagentsd` script printing that line for `--version`; `""` prints nothing and exits 126), `bundle_with_file(&self, bytes: u64) -> Bundle` (this daemon's bundle plus `plugins/big.bin` of that size).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/client/tests/ssh.rs (fake-ssh)
  #[tokio::test]
  async fn standard_input_reaches_the_remote_command_as_it_is_written() {
      // Script::new("cat > got"), 3 MiB of numbered bytes as input: <remote home>/got holds them
      // exactly; progress's last report is 3 MiB; the call's arguments hold "-o Compression=yes" and
      // "-o ClearAllForwardings=yes"; a plain run's do not hold Compression
  }

  #[tokio::test]
  async fn a_copy_without_progress_is_given_up() {
      // fake.ssh().hang(); 8 MiB of input, stall 300 ms: SshTimedOut within 5 s, and the hanging
      // fake-ssh's pid is gone within 5 s
  }

  #[tokio::test]
  async fn an_ssh_that_ends_before_its_input_says_why() {
      // fake.ssh().fail(255, "Connection closed by 192.0.2.1 port 22"); 8 MiB of input:
      // SshFailed { last_line: "Connection closed by 192.0.2.1 port 22" }, no panic, no write error
  }

  // crates/client/tests/remote.rs (FakeRemote, the wrapper of the real daemon)
  #[tokio::test]
  async fn a_bundle_is_copied_checked_and_activated() {
      // no daemon on the remote; bundle_of_this_daemon()
      let progress = Mutex::new(Vec::new());
      remote.copy(&bundle, &DaemonVersion::this_build(), &|n| progress.lock().unwrap().push(n)).await.unwrap();
      assert_eq!(*progress.lock().unwrap().last().unwrap(), tar_len(&bundle));
      // <home>/bin.new/smithagentsd mode 0700; bin.new/plugins/fixture/lib.so 0700, plugin.toml 0600;
      // <home>/bin absent
      let info = remote.activate().await.unwrap();
      // <home>/bin/smithagentsd and <home>/bin/plugins/fixture/ exist, bin.new is gone, info.pid is
      // alive, the check says running
  }

  #[tokio::test]
  async fn a_wrong_bundle_is_removed_there_and_the_running_daemon_is_untouched() {
      // a daemon running from bin (FakeRemote::new()); bundle_script("smithagentsd 0.1.0 protocol 99")
      let err = remote.copy(&other, &DaemonVersion::this_build(), &|_| {}).await.unwrap_err();
      assert_eq!(err, RemoteError::WrongBundle { folder: other.folder.clone(),
          got: Some("smithagentsd 0.1.0 protocol 99".into()), needed: DaemonVersion::this_build() });
      // bin.new is gone, bin/smithagentsd unchanged (same bytes), the daemon's pid alive and the same
      // bundle_script(""): got None
  }

  #[tokio::test]
  async fn stop_signals_only_the_daemon() {
      // a lockfile naming the pid of a `sleep 30` the test started: stop() answers Ok, the sleep is alive
      // a running daemon: stop() ends it within 25 s, and its lockfile is gone
  }

  #[tokio::test]
  async fn activate_without_a_copy_stops_nothing() {
      // a daemon running from bin, no bin.new: CopyFailed { last_line: "nothing was copied there" },
      // and the daemon of bin is the same pid, alive
  }

  #[tokio::test]
  async fn the_log_is_the_end_of_run_daemon_log() {
      // run/daemon.log with 250 numbered lines: log() answers lines 51 to 250 and bytes = its size;
      // no run/daemon.log: lines empty, bytes Some(0); daemon.log.1 with "old" is never in the answer
  }

  #[tokio::test]
  async fn a_token_in_the_log_is_never_shown() {
      // run/daemon.log holds "token=" + 64 hex digits and "sha256:" + 64 hex digits and a 40-hex commit id:
      // the answer holds "[hidden]" twice, the commit id as it is, and no 64-hex run
  }

  // crates/client/tests/install_secrets.rs (alone in its binary, a current-thread test)
  #[tokio::test]
  async fn the_install_puts_no_token_in_an_argument_or_a_log_line() {
      // log_capture(); copy, activate, log: the activated daemon's token and fingerprint (from its
      // lockfile) are in no fake-ssh call's arguments, in no captured log line and in no DaemonLog
      // line; the capture holds the runner's own debug lines (so it did capture)
  }

  // fake-ssh unit test
  #[test]
  fn compression_is_a_commands_only() { /* allowed on a command; refused on -G and on a forward */ }

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn every_copy_failure_has_its_sentence() {
      // CopyFailed { "tar: write error" }: "Copying the daemon to build box failed: tar: write error"
      // WrongBundle { "/path/to/daemons/linux-x86_64", None, 0.1.0 protocol 5 }:
      // "The daemon in /path/to/daemons/linux-x86_64 is not a program that machine can run; this app needs smithagentsd 0.1.0 protocol 5."
      // DidNotStop: "The daemon on build box did not stop."
  }
  ```

  The scripts' unit tests add `copy_activate_stop_and_log_read_the_same_in_every_shell` (each script under every `sh` of `shells()`, on the fake machine, with a stand-in daemon; activate with and without a `bin` there) and `the_start_is_the_same_text` (`START_SCRIPT` against the text Task 4 left), and the scripts' `Script` check (`the_scripts_travel_in_single_quotes`) covers the four new constants.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test remote copied 2>&1 | head -20`.

- [ ] **Step 3: The fragments and scripts**, then the runner's input, the parsers, `SshRemote`'s four methods, `fake-ssh`'s option, the support crate's helpers and the three sentences, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 5: Commit** — `feat(client): copy, activate, stop and read the log of a daemon over SSH`.

---

### Task 6: Check the machine

Tests: unit tests of the parsers and the scripts (`scripts.rs`'s fake machine, every shell, every login shell); tokio tests in `crates/client/tests/remote.rs` with `FakeRemote`; `fake-ssh`'s unit tests.

**Files:**
- Create: `crates/client/src/remote/machine.rs` (the types and the parsers)
- Modify: `crates/client/src/remote/scripts.rs` (`check_body!`, `login_path!`; `MACHINE_SCRIPT`, `TOOLS_SCRIPT`, `OWN_CONNECTION_SCRIPT`; `CHECK_SCRIPT` and `START_SCRIPT` built from the fragments, the same text), `crates/client/src/remote/ssh.rs` (`run_on_own_connection`; `impl From<u16> for ShellWord`), `crates/client/src/remote/ops.rs` (`Remote::check_machine`; `SshRemote`'s), `crates/client/src/remote/mod.rs`, `tools/fake-ssh/src/main.rs` (a command's own connection), `tools/test-support/src/remote.rs` (`Asked::CheckMachine`, `ScriptedRemote::answer_machine_checks`, `machine_check(...)`; `FakeRemote::with_tools`, `login_path`)
- Modify, to keep compiling: `crates/app/tests/link.rs` (`FailingChecks`), `crates/client/tests/connect.rs` (`GatedChecks`)
- Test: as above

**Interfaces:**
- Consumes: Task 4's `lingers!`; Task 5's `start_body!`; plan 2's `CHECK_SCRIPT`, `parse_check`, `CheckReport`, `Ssh::args`, `clean`.
- Produces:
  ```rust
  // machine.rs
  /// What "Check the machine" found. Nothing in it is a secret but `check.running`'s lockfile,
  /// whose Debug hides the token and the fingerprint.
  #[derive(Debug, Clone, PartialEq)]
  pub struct MachineCheck {
      /// The link's check, as Remote::check answers it: the machine, the daemon there, the one running.
      pub check: CheckReport,
      pub machine: Machine,
      /// The tools' call; its failure leaves the rest.
      pub tools: Result<Tools, RemoteError>,
      /// A command on a connection of its own (ControlMaster=no, ControlPath=none), as the port-forward signs in.
      pub own_connection: Result<(), RemoteError>,
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Machine {
      /// $SHELL there (text::line, 200); None when empty.
      pub login_shell: Option<String>,
      pub tar: bool,
      /// The daemon home exists there.
      pub home_exists: bool,
      /// `test -w` of the home, or of the nearest folder above it that exists; None: none was found.
      pub writable: Option<bool>,
      /// Free bytes where the home is or would be (df -Pk); None when not read.
      pub free_bytes: Option<u64>,
      /// logind's KillUserProcesses (b true / b false); None where it cannot be read.
      pub ends_processes_at_logout: Option<bool>,
      /// This user's Linger; None where it cannot be read.
      pub lingers: Option<bool>,
      /// The user's own service manager answers (busctl --user, the systemd Manager's Version).
      pub user_manager: Option<bool>,
      /// Something listens on the Workspace's HTTPS port (/proc/net/tcp and tcp6, state 0A); None
      /// where it cannot be read, or the Workspace has no HTTPS.
      pub port_listening: Option<bool>,
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Tool { Git, Mise, ClaudeCode, Agy, Codex }
  impl Tool {
      pub const ALL: [Tool; 5];
      pub const AGENT_PROGRAMS: [Tool; 3];      // ClaudeCode, Agy, Codex
      pub fn command(self) -> &'static str;     // "git", "mise", "claude", "agy", "codex"
      pub fn shown(self) -> &'static str;       // "git", "mise", "Claude Code", "agy", "Codex"
  }
  /// Its `Debug` leaves out `path` (as `SshOutput`'s leaves out stdout), so a `?check` log line,
  /// or anything that prints a MachineCheck's Debug, carries no path of that machine.
  #[derive(Clone, PartialEq, Eq)]
  pub struct ToolFound {
      /// Where command -v found it under the login shell's PATH (text::line, 1024): never shown or logged here.
      pub path: String,
      /// The first line its --version printed within 5 s (text::line, 200); None: nothing in time.
      pub version_line: Option<String>,
  }
  impl ToolFound {
      /// The first word of the line that starts with a digit and holds a ".", without a trailing
      /// ")" or ","; else the whole line: "2.1.332 (Claude Code)" is "2.1.332", "git version 2.43.0"
      /// "2.43.0", "codex-cli 0.151.0" "0.151.0".
      pub fn version(&self) -> Option<&str>;
  }
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct Tools { /* one Option<ToolFound> per Tool */ }
  impl Tools {
      pub fn get(&self, tool: Tool) -> Option<&ToolFound>;
      pub fn with(self, tool: Tool, found: ToolFound) -> Tools;
  }
  pub fn parse_machine(stdout: &str) -> Result<(CheckReport, Machine), RemoteError>;
  pub fn parse_tools(stdout: &str) -> Result<Tools, RemoteError>;

  // ssh.rs
  /// As `run`, with `-o ControlMaster=no -o ControlPath=none` before `-p`: never the owner's shared connection.
  pub async fn run_on_own_connection(&self, script: &Script, args: &[ShellWord], limit: Duration)
      -> Result<SshOutput, RemoteError>;
  /// A port's digits, which no rule refuses.
  impl From<u16> for ShellWord;

  // ops.rs: Remote gains
  /// MACHINE_SCRIPT (home, the HTTPS port or empty; 20 s), then TOOLS_SCRIPT (35 s), then
  /// OWN_CONNECTION_SCRIPT on a connection of its own (20 s). Err: the first call's failure
  /// (SSH, NoCheck, BadAnswer), and nothing more is run.
  fn check_machine(&self) -> BoxFuture<'_, Result<MachineCheck, RemoteError>>;
  ```
- Scripts:
  - `check_body!` is `CHECK_SCRIPT`'s whole text; `CHECK_SCRIPT = checked(check_body!())` is the same text as at 5286173 (a test compares it). `login_path!` is carved out of Task 5's `start_body!`: start's `PATH` from the login shell (`p=…`), so `START_SCRIPT` and `ACTIVATE_SCRIPT` keep the same text (Task 5's `the_start_is_the_same_text` still passes).
  - **Machine** (`$1` home, `$2` port or empty): `check_body!`, then `smithagents_machine=1` and, one line each: `login_shell=$SHELL`; `tar=1|0` (`command -v tar`); `home_exists=1|0`; `writable=1|0|` (`test -w` of the home or its nearest existing folder above; empty when none); `free_kb=<digits>|` (the fourth field of `df -Pk <that folder>`'s second line); `logout_kill=1|0|` (`busctl --timeout=2 get-property org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager KillUserProcesses`); `linger=1|0|` (`lingers!`); `user_manager=1|0|` (`busctl --user --timeout=2 get-property org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager Version` answers); `port_listening=1|0|` (with `$2`: a line of `/proc/net/tcp` or `/proc/net/tcp6` whose local address ends in `:<$2 as four hex digits>` and whose state is `0A`, read by `while read -r`; empty without `/proc/net/tcp` or without `$2`). It writes nothing, starts nothing that stays, and reads no lockfile but `running!`'s.
  - **Tools** (no argument): `login_path!`, then `smithagents_tools=1` and, for each of `git`, `mise`, `claude`, `agy`, `codex` in that order, `<name>=<command -v <name> under PATH="$p">` and `<name>_version=<the first line of its --version, at most 4 KiB read, within 5 s>` (both empty when not found; `agy`'s with `AGY_CLI_DISABLE_AUTO_UPDATE=true`), the 5 s by decision 13.
  - **Own connection**: `echo smithagents_alone=1`; Ok when the line came back, else BadAnswer.
- `fake-ssh`: on a command, `ControlMaster=no` and `ControlPath=none` may be given together (a connection of its own) or not at all; one alone is refused; a forward must still have both; `-G` neither.
- Support crate: `machine_check(daemon: DaemonFound, running: Option<DaemonInfo>) -> MachineCheck` (a Linux x86_64 machine, its `CheckReport` built here with `os: "linux"`, `arch: "x86_64"`, not through `check_report`, which gives this computer's kind; with tar, a writable home, 50 GB free, no logind readings, git and Claude Code found, both connections fine); `FakeRemote::with_tools(&self, tools: &[Tool])` (the stand-ins of the Global Constraints in `<scratch>/remote-bin`), `FakeRemote::login_path(&self, dirs: &[&Path])` (the fake remote's login shell gives its commands `PATH` of these folders; by default `<scratch>/remote-bin:/usr/bin:/bin`).
- **No test reaches a real agent program or mise through that default `PATH`**: before any check through a `FakeRemote`, the support crate looks in `/usr/bin` and `/bin` for `claude`, `agy`, `codex` and `mise`, and panics, naming the program and the folder, when one is there (decision 27). On the gate's machine none is.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // machine.rs unit tests
  #[test]
  fn the_machine_says_what_it_has() {
      // a check answer, then "smithagents_machine=1", "login_shell=/bin/zsh", "tar=0", "home_exists=0",
      // "writable=1", "free_kb=48828125", "logout_kill=1", "linger=", "user_manager=0", "port_listening=":
      // Machine { login_shell: Some("/bin/zsh"), tar: false, home_exists: false, writable: Some(true),
      //   free_bytes: Some(50_000_000_000), ends_processes_at_logout: Some(true), lingers: None,
      //   user_manager: Some(false), port_listening: None }
      // no "smithagents_machine=1": BadAnswer; "free_kb=12x": free_bytes None
  }

  #[test]
  fn what_the_machine_prints_is_cleaned_and_bounded() {
      // login_shell and every *_version holding ESC, U+202E, U+2028 and a 1 MiB word: no hidden
      // character, no line break, at most 200 characters; a path of 2000 characters: 1024
  }

  #[test]
  fn a_tools_version_is_its_first_version_word() {
      // "2.1.332 (Claude Code)" -> "2.1.332"; "git version 2.43.0" -> "2.43.0";
      // "mise 2026.10.19 macos-arm64 (2026-10-19)" -> "2026.10.19"; "codex-cli 0.151.0" -> "0.151.0";
      // "1.5.18" -> "1.5.18"; "unknown build" -> "unknown build"; version_line None -> None
      // format!("{found:?}") and format!("{check:?}") hold no tool's path
  }

  // scripts.rs tests
  #[test]
  fn the_links_check_is_the_same_text() { assert_eq!(CHECK_SCRIPT.as_str(), CHECK_AT_5286173); }

  #[test]
  fn the_machine_and_tools_scripts_read_the_same_in_every_shell() {
      // every sh of shells(): a stand-in busctl ("b true" for KillUserProcesses, "b false" for
      // Linger, an answer for the user manager), df answering one line, the fake machine's /proc
      // replaced by a folder whose net/tcp lists :1D13 in state 0A: logout_kill=1, linger=0,
      // user_manager=1, port_listening=1 for port 7443 and 0 for 7444
  }
  ```

  ```rust
  // crates/client/tests/remote.rs (FakeRemote)
  #[tokio::test]
  async fn the_machine_check_changes_nothing_there() {
      // FakeRemote::new() with_tools(&Tool::ALL): every file and folder under the scratch's remote
      // home (name, size, mode, modification time) is the same before and after check_machine();
      // the answer has tar true, home_exists true, writable Some(true), every tool found with its
      // stand-in's version line, own_connection Ok, and the check's daemon Found(this build)
  }

  #[tokio::test]
  async fn the_tools_are_found_on_the_login_shells_path_only() {
      // with_tools(&[ClaudeCode]) and login_path(&[remote-bin and a folder with the login shell's own
      // printenv]): claude found, its path under remote-bin; git, mise, agy, codex None
  }

  #[tokio::test]
  async fn a_program_that_never_answers_its_version_costs_five_seconds() {
      // remote-bin/agy execs a 60 s sleep on --version (exec: without job control, kill %% signals the
      // job's own process only, and a sleep run as its child would hold the pipe): check_machine()
      // returns within 15 s, agy found with version_line None, the other tools' lines read; no
      // stand-in process is left alive
  }

  #[tokio::test]
  async fn the_own_connection_check_never_rides_a_shared_one() {
      // the third recorded call has "-o ControlMaster=no -o ControlPath=none" and
      // "-o ClearAllForwardings=yes"; the first two have neither ControlMaster nor ControlPath
  }

  #[tokio::test]
  async fn a_check_that_ssh_cannot_make_runs_nothing_more() {
      // fake.ssh().fail(255, "dev@build.example: Permission denied (publickey)."):
      // Err(SshFailed { that line }), and fake-ssh recorded one call
  }

  // fake-ssh unit test
  #[test]
  fn a_command_rides_its_own_connection_whole_or_not_at_all() { /* both: ok; one alone: refused */ }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test remote machine 2>&1 | head -20`.

- [ ] **Step 3: Implement** the fragments, the three scripts, the parsers, `run_on_own_connection`, `check_machine`, `fake-ssh`'s rule and the support crate's helpers, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 5: Commit** — `feat(client): check the machine over SSH, changing nothing there`.

---

### Task 7: The steps of an install, an upgrade, a reinstall and a restart

Tests: tokio tests in `crates/client/tests/install.rs` with a scripted `Remote` (no SSH), and one end to end with `FakeRemote`; pure tests in `crates/app/tests/workspace_vm.rs`.

**Files:**
- Create: `crates/client/src/remote/install.rs`
- Modify: `crates/client/src/remote/mod.rs`, `crates/client/src/remote/error.rs` (five variants), `crates/app/src/workspace_vm.rs` (their sentences; `machine_kind_text`, `size_text`)
- Test: `crates/client/tests/install.rs`, `crates/app/tests/workspace_vm.rs`

**Interfaces:**
- Consumes: Tasks 3, 5 and 6; plan 2's `version_order`, `DaemonVersion::this_build`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum InstallKind { Install, Upgrade, Reinstall, Restart }
  /// The client's steps; the app adds "Connect" and "Add the repository".
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Step { Ssh, Check, Copy, Start }
  impl InstallKind { pub fn steps(self) -> &'static [Step]; }   // Restart has no Copy
  #[derive(Debug, Clone, PartialEq)]
  pub enum InstallEvent {
      Running(Step),
      /// `done`: the tar stream's bytes `ssh` took so far; `total`: `tar_len(&bundle)`, the
      /// stream's exact length, so the progress a person sees never ends above its total.
      Progress { done: u64, total: u64 },
      Done(Step, StepNote),
      Failed(Step, RemoteError),
  }
  #[derive(Debug, Clone, PartialEq)]
  pub enum StepNote { None, Machine(Box<MachineCheck>), Copied { bytes: u64 }, AlreadyInstalled, Started(DaemonInfo) }
  /// What would stop a run of `kind` on the machine `check` describes, each, in the order the
  /// steps meet them (see the rules). Empty: nothing would.
  pub fn install_stops(check: &MachineCheck, kind: InstallKind, bundles: &BundleRoots,
                       expected: &DaemonVersion) -> Vec<RemoteError>;
  /// Runs `kind`'s steps on `remote`, telling `events` each; the daemon running at the end.
  pub async fn run_install(remote: &dyn Remote, kind: InstallKind, bundles: &BundleRoots,
                           expected: &DaemonVersion, events: &(dyn Fn(InstallEvent) + Send + Sync))
      -> Result<DaemonInfo, (Step, RemoteError)>;

  // error.rs: RemoteError gains (none retried by the link; their Display names no path, and
  // NoBundle's names neither its os nor its arch, which are the other machine's uname words)
  NoTar,
  /// `folder`: where a bundle would go; None when the kind's names cannot name a folder.
  NoBundle { os: String, arch: String, folder: Option<PathBuf> },
  /// `path`: the bundle's folder; `reason`: "<the file, relative to it>: <what is wrong>", made in
  /// install.rs from Task 3's BundleError fields (NotAFile: "is a link or a special file";
  /// TooLong: "has a name too long to copy"; Io: "could not be read: <the io error>").
  BadBundle { path: PathBuf, reason: String },
  /// The home there, or the folder it would be made in, cannot be written.
  NotWritable,
  /// Less free there than the bundle and 100 MB.
  NoRoom { free: u64, needed: u64 },

  // workspace_vm.rs
  /// "Linux x86_64", "macOS aarch64"; another os or arch as text::line(text, 32).
  pub fn machine_kind_text(os: &str, arch: &str) -> String;
  /// "850 MB", "12 GB" (decision 7).
  pub fn size_text(bytes: u64) -> String;
  ```
- The rules, in order:
  1. `check_machine`: an SSH failure (`SshMissing`, `SshFailed`, `SshTimedOut`) fails `Ssh`; any other error (`NoCheck`, `BadAnswer`) fails `Check`; else `Ssh` and `Check` are done (`Machine`).
  2. `install_stops`, for every kind: a newer daemon is `Newer`. For `Install`, an older one is `Older` (the owner goes through Upgrade). For `Restart`: `Missing` is `NotInstalled`, `Unusable` `Unusable`, an older one `Older` (a restart replaces nothing). Each of these fails `Check`.
  3. The copy is needed for `Reinstall`, or when the daemon is missing, unusable or older; else `Copy` is done `AlreadyInstalled`. When needed, `install_stops` goes on: `!machine.tar` is `NoTar`; `writable == Some(false)` is `NotWritable`; `bundles.find(os, arch)` failing is `NoBundle` or `BadBundle`; `free_bytes` known and below the bundle's size plus 100 MB is `NoRoom { free, needed }` (only with a bundle found: without one there is no size to need). The first of them fails `Copy`; otherwise `copy`, with `Progress { done, total: tar_len(&bundle) }` events, done `Copied { bytes: tar_len(&bundle) }`.
  4. `Start`: after a copy, `activate`; for `Restart`, `stop` then `start`; else `start`. Done `Started`.
  - The old daemon is stopped only inside `activate` or `Restart`'s `stop`, both after every check and the copy succeeded. A connection of its own that failed stops nothing here (the app's "Connect" step tells).
- `remote_failure_text` gains: `NoTar` `tar is not installed on <name>. SmithAgents needs it to copy the daemon.`; `NoBundle` with a folder `There is no SmithAgents daemon for <machine_kind_text> on this computer. Put smithagentsd for that kind of machine in <folder>, then try again.`, without one `There is no SmithAgents daemon for <machine_kind_text>, a kind of machine SmithAgents does not know.`; `BadBundle` `The daemon in <path> cannot be copied: <reason>` (`plugins/x: is a link or a special file`); `NotWritable` `The folder of this Workspace on <name> cannot be written, so the daemon cannot be put there. Choose another folder with Edit…, or make it writable there.`; `NoRoom` `Only <size_text(free)> free on <name>; the daemon needs <size_text(needed)>.`

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn an_install_runs_its_four_steps_in_order() {
      // scripted: machine check Missing with tar; copy ok (reporting progress); activate answers info
      // the events, with the Progress ones left out:
      //   Running(Ssh), Done(Ssh, None), Running(Check), Done(Check, Machine(..)),
      //   Running(Copy), Done(Copy, Copied { bytes }), Running(Start), Done(Start, Started(info))
      assert_eq!(scripted.asked(), [Asked::CheckMachine, Asked::Copy, Asked::Activate]);
  }

  #[tokio::test]
  async fn the_right_daemon_is_not_copied_again() {
      // Found(this build), not running: Done(Copy, AlreadyInstalled); asked [CheckMachine, Start]
      // Reinstall on the same: [CheckMachine, Copy, Activate]
  }

  #[tokio::test]
  async fn a_newer_daemon_is_never_replaced() {
      for kind in [Install, Upgrade, Reinstall, Restart] {
          // Found(newer): Err((Check, Newer{..})); asked [CheckMachine]: nothing copied, nothing stopped
      }
  }

  #[tokio::test]
  async fn an_install_on_an_older_daemon_asks_for_the_upgrade() {
      // Install: Err((Check, Older{..})); Upgrade: [CheckMachine, Copy, Activate]
  }

  #[tokio::test]
  async fn an_upgrade_whose_copy_fails_leaves_the_old_daemon_running() {
      // Found(older), running Some(old); copy fails CopyFailed: Err((Copy, ..)); asked [CheckMachine, Copy]
      // end to end with FakeRemote::new() (its daemon running): a Reinstall whose bundle is
      // bundle_script("smithagentsd 0.1.0 protocol 99") under daemons_dir/<os>-<arch>: the copy runs
      // there, makes bin.new and refuses it: Err((Copy, WrongBundle { .. })), the daemon's pid is
      // still alive, bin is unchanged (same bytes), and bin.new is gone
  }

  #[tokio::test]
  async fn install_stops_names_every_stop_in_order() {
      // machine: tar false, writable Some(false), free 10 MB; no bundle: install_stops(Install) is
      // [NoTar, NotWritable, NoBundle { "linux", "x86_64", Some(<daemons_dir>/linux-x86_64) }];
      // with a bundle of 48 MB and free 120 MB (the rest fine): [NoRoom { 120 MB, 148 MB }]
      // run_install stops at the first: Err((Copy, NoTar)), asked [CheckMachine]
  }

  #[tokio::test]
  async fn a_restart_stops_then_starts() { /* asked [CheckMachine, Stop, Start]; no Copy event */ }

  #[tokio::test]
  async fn an_install_over_ssh_works_end_to_end() {
      // FakeRemote::without_daemon(), bundle_of_this_daemon() copied under daemons_dir/<os>-<arch>
      // of this machine's kind (own: None): run_install(Install) -> the daemon runs from <home>/bin
      // with its plugins in <home>/bin/plugins; plan 2's Connector then connects over HTTPS
  }

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn every_install_stop_has_its_sentence() {
      // NoBundle { "linux", "x86_64", Some("/path/to/daemons/linux-x86_64") }:
      // "There is no SmithAgents daemon for Linux x86_64 on this computer. Put smithagentsd for that kind of machine in /path/to/daemons/linux-x86_64, then try again."
      // NoTar: "tar is not installed on build box. SmithAgents needs it to copy the daemon."
      // NoRoom { 120_000_000, 148_000_000 }: "Only 120 MB free on build box; the daemon needs 148 MB."
      // BadBundle { "/path/to/daemons/linux-x86_64", "plugins/x: is a link or a special file" }:
      // "The daemon in /path/to/daemons/linux-x86_64 cannot be copied: plugins/x: is a link or a special file"
      // NotWritable, NoBundle without a folder: their sentences above
      // no new variant's Display holds a path, an os or an arch
  }

  #[tokio::test]
  async fn the_progress_ends_at_its_total() {
      // scripted copy reporting tar_len(&bundle) in two halves: the last Progress has done == total
      // == tar_len(&bundle), and Done(Copy, Copied { bytes }) has the same number
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test install 2>&1 | head -20`.

- [ ] **Step 3: Implement `install.rs`**, the five variants and their sentences, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 5: Commit** — `feat(client): the steps of installing, upgrading and restarting a remote daemon`.

---

### Task 8: The page reaches other machines: "Check the machine" from the form and a row

Tests: pure (`crates/app/tests/check_vm.rs`, `tests/workspace_vm.rs`) and headless (`tests/app_root.rs`), with a scripted `Remote` (no SSH).

**Files:**
- Create: `crates/app/src/remote_runner.rs`, `crates/app/src/check_vm.rs`, `crates/app/src/views/workspaces/check.rs`
- Modify: `crates/app/src/lib.rs` (modules; `open_main_window` builds `RemoteOptions`), `crates/app/src/app_root.rs` (`RemoteOptions` in `AppRootOptions`; the runner; `run_check`; one operation at a time), `crates/app/src/workspace_vm.rs` (`RowMenuVm::check`), `crates/app/src/views/workspaces/{mod,form}.rs` (the form's button and the list under its fields; the row's item; `PageEvent::Check`), `crates/app/tests/common/root.rs` (`no_remote()`), every `AppRootOptions { .. }` of `crates/app/tests/app_root.rs` and `crates/app/tests/start_page_log.rs` (gains `remote: no_remote(..)`), `tools/test-support/src/remote.rs` (limited to `ScriptedRemote::hold_machine_checks`)
- Test: `crates/app/tests/check_vm.rs`, `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 6's `MachineCheck`, `Tool`, `ToolFound`; Task 7's `install_stops`, `machine_kind_text`, `size_text`, `InstallKind`; plan 2's `SshRuntime::remote_config`, `remote_failure_text`, `AppConfig::ssh_program`.
- Produces:
  ```rust
  // remote_runner.rs
  /// A tokio runtime on a thread of its own for the page's operations over SSH; dropping it
  /// cancels what still runs (an ssh it started is killed with its process group).
  pub struct RemoteRunner { /* .. */ }
  impl RemoteRunner {
      pub fn start() -> std::io::Result<RemoteRunner>;
      /// None when the runner is gone before `work` ends.
      pub fn run<T: Send + 'static>(&self, work: BoxFuture<'static, T>) -> impl Future<Output = Option<T>> + 'static;
  }

  // app_root.rs
  /// Builds the Remote of a Workspace on another machine (or of the New form's values).
  pub type RemoteFactory = Box<dyn Fn(&SshRuntime) -> Arc<dyn Remote>>;
  pub struct RemoteOptions { pub remotes: RemoteFactory, pub bundles: BundleRoots }
  pub struct AppRootOptions { /* as built, plus */ pub remote: RemoteOptions }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum CheckTarget { New { name: Option<String>, runtime: SshRuntime }, Listed(WorkspaceId) }
  // views/workspaces/mod.rs: PageEvent gains
  /// The New form's `Check the machine` (its fields checked as Create's), or a row's.
  Check(CheckTarget),
  // and the element ids of the list
  pub const CHECK_ID: &str = "workspace-check";               // the list, in the form or the page
  pub const CHECK_BUTTON_ID: &str = "workspace-form-check";   // the New form's button
  pub const CHECK_AGAIN_ID: &str = "workspace-check-again";
  /// Line `line` of section `section` (both from 0).
  pub fn check_line_id(section: usize, line: usize) -> ElementId;  // "workspace-check-<section>-<line>"
  // tools/test-support/src/remote.rs
  impl ScriptedRemote {
      /// Until the returned function is called, every check_machine waits (then answers as queued).
      pub fn hold_machine_checks(&self) -> impl FnOnce() + Send;
  }
  impl AppRoot {
      /// Runs "Check the machine" for `target` on the runner and shows its list (in the New form,
      /// or in the page for a listed Workspace); a second while one operation runs is refused.
      pub fn run_check(&mut self, target: CheckTarget, window: &mut Window, cx: &mut Context<Self>);
  }

  // lib.rs
  pub const DAEMONS_DIR_ENV: &str = "SMITHAGENTS_DAEMONS_DIR";
  // open_main_window: RemoteOptions {
  //   remotes: Box::new(move |ssh| Arc::new(SshRemote::new(ssh.remote_config(&ssh_program)))),
  //   bundles: BundleRoots::for_app(&app_home, &daemon_bin, std::env::var_os(DAEMONS_DIR_ENV)) }

  // check_vm.rs (pure)
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Severity { Fine, Warning, Blocker }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CheckLineVm { pub severity: Severity, pub text: String }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CheckSectionVm { pub title: &'static str, pub lines: Vec<CheckLineVm> }
  pub const CHECK_LABEL: &str = "Check the machine";
  pub const CHECK_AGAIN_LABEL: &str = "Check again";
  pub const SSH_SECTION: &str = "SSH";
  pub const MACHINE_SECTION: &str = "The machine";
  pub const TOOLS_SECTION: &str = "Tools";
  pub const SMITHAGENTS_SECTION: &str = "SmithAgents there";
  pub const ONE_OPERATION_TEXT: &str = "Wait for the steps under way to end.";
  /// The list, `name` the machine's name in its lines (decision 24).
  pub fn check_sections(name: &str, ssh: &SshRuntime, result: &Result<MachineCheck, RemoteError>,
                        bundles: &BundleRoots, expected: &DaemonVersion) -> Vec<CheckSectionVm>;
  /// The Warning lines' texts, for the steps (Task 9).
  pub fn check_warnings(name: &str, ssh: &SshRuntime, check: &MachineCheck,
                        bundles: &BundleRoots, expected: &DaemonVersion) -> Vec<String>;
  /// "Check the machine"'s done text: machine_kind_text, then " · <tool> <version>" per tool found
  /// with a version, in Tool::ALL's order.
  pub fn machine_text(check: &MachineCheck) -> String;
  pub fn own_connection_text(destination: &str, error: &RemoteError) -> String;
  pub fn git_missing_text(name: &str) -> String;
  pub fn no_agent_program_text(name: &str) -> String;
  /// None when none or all three of the agent programs are missing.
  pub fn missing_programs_text(name: &str, missing: &[Tool]) -> Option<String>;

  // workspace_vm.rs
  pub struct RowMenuVm { /* as built, plus */ pub check: Option<bool> }  // Some for an SSH Workspace, also the open one
  ```
- The lines, by section, in this order (a line's severity first; `<name>`, `<destination>`, `<home>` (the Workspace's folder as typed) and `<port>` are the app's own values; a blocker is a line whose error is in `install_stops(check, InstallKind::Install, ..)`, or SSH's own failure):

| Section | When | Severity | Text |
| --- | --- | --- | --- |
| SSH | the first call passed | Fine | `<destination> answers over SSH: its host key is known on this computer, and your key is accepted without a prompt.` |
| SSH | it failed (`SshMissing`, `SshFailed`, `SshTimedOut`) | Blocker | `remote_failure_text(name, destination, error)` (its host-key and permission hints included), then the list ends with the Fine line `Nothing else could be checked until SSH gets through.` |
| SSH | SSH got through, but the check could not run there (`NoCheck`, `BadAnswer`) | Blocker | its `remote_failure_text`, then the list ends with the Fine line `Nothing else could be checked.` |
| SSH | its own connection passed | Fine | `A connection of its own, as the SSH port-forward makes, signs in without a prompt too.` |
| SSH | it failed | Blocker when the Workspace always uses the port-forward, else Warning | `own_connection_text`: `A connection of its own to <destination>, as the SSH port-forward makes, did not sign in: <ssh's last line, or "no answer in time">. Check that "ssh -o ControlMaster=no -o ControlPath=none <destination> true" works in a terminal without asking anything.` |
| The machine | a bundle found, or none needed | Fine | `<OS> <arch>. This app has a daemon for it.` (none needed: `<OS> <arch>.`) |
| The machine | `NoBundle`, `BadBundle` | Blocker | its sentence (Task 7) |
| The machine | always | Fine | `A POSIX sh runs there; your login shell is <login shell>.` (without the clause when it is empty) |
| The machine | the home exists and can be written / does not exist and can be made | Fine | `<home> can be written.` / `<home> does not exist yet, and can be made.` |
| The machine | `NotWritable` | Blocker (Warning when no copy is needed) | its sentence |
| The machine | `writable` None | Warning | `Whether <home> can be written could not be checked.` |
| The machine | free read: at least 1 GB / under that / `NoRoom` | Fine / Warning / Blocker | `<size> free there.` / `Only <size> free there; agents' worktrees need room.` / its sentence |
| The machine | tar there / `NoTar` | Fine / Blocker (Warning when no copy is needed) | `tar is there.` / its sentence |
| The machine | logind keeps processes | Fine | `This machine keeps a user's processes after logout, so the daemon keeps running.` |
| The machine | it ends them, lingering on, the user manager answers | Fine | `This machine ends a user's processes at logout. Lingering is on, so SmithAgents starts the daemon outside the SSH session where "systemd-run --user" works there, and it keeps running.` (the start's own probe decides, decision 14: the line does not promise more) |
| The machine | it ends them, lingering on, no user manager | Warning | `This machine ends a user's processes at logout, and your user's service manager does not answer over SSH there, so the daemon stops when the SSH session that started it closes. The next connect starts it again.` |
| The machine | it ends them, no lingering | Warning | `This machine ends a user's processes at logout, so the daemon stops when the SSH session that started it closes. The next connect starts it again. To keep it running, run "loginctl enable-linger" on that machine once (it may ask for an administrator): SmithAgents then starts the daemon outside the SSH session. SmithAgents never changes that setting itself.` |
| Tools | a tool found with a version | Fine | `<tool> <version>`; an agent program's ends ` · sign-in not checked` |
| Tools | found, no version | Warning | `<tool> is there, but did not say its version within 5 seconds.` (an agent program's adds ` It is used anyway.`) |
| Tools | git missing | Warning | `git_missing_text`: `git is not installed on <name>, so agents there can work only in plain folders until it is installed.` |
| Tools | mise or an agent program missing | Fine | `<tool>: not found.` |
| Tools | none of the three agent programs | Warning | `no_agent_program_text`: `No agent program is installed on <name>, so agents cannot run there yet. Install Claude Code, agy or Codex on that machine, and sign in there. SmithAgents never signs in for you.` |
| Tools | one or two of them missing | Fine | `missing_programs_text`: `Not found on <name>: <the missing ones, in Tool's order, joined by ", ">. Agents there can use <the found ones, joined by " and "> only until they are installed.` |
| Tools | the tools call failed | Warning | `The tools there could not be checked: <remote_failure_text>` |
| SmithAgents there | missing / this version / unusable | Fine / Fine / Warning | `No SmithAgents daemon in <home> yet; an install puts one there.` / `This app's daemon (<version>, protocol <n>) is installed there.` (`… is installed there, and running.`) / Unusable's sentence and ` Reinstall daemon… replaces it.` |
| SmithAgents there | older | Blocker | Older's sentence and ` An install stops here; Upgrade… on the Workspace's banner replaces it, after asking.` |
| SmithAgents there | newer | Blocker | Newer's sentence |
| SmithAgents there | with HTTPS and the port read: free / this Workspace's daemon's / another's | Fine / Fine / Warning | `Port <port> is free there.` / `Port <port> is this Workspace's daemon's.` / PortInUse's sentence |

  A line with nothing read (no logind, no `/proc`, no free space) is left out.
- The New form, for "Another machine, over SSH", has the button `Check the machine` beside `Create Workspace`: it checks the fields as Create does (a refusal shows under its field and nothing runs), then the list shows under the fields, `Checking <destination>…` while it runs; a change to any field clears it. A row of an SSH Workspace has the item `Check the machine`, enabled on the open Workspace too, which shows the list in the page with `Check again` and the page's way back. The check runs only on a press, never while typing; while any operation of the page runs, the form's button and the row items that start one are disabled under `ONE_OPERATION_TEXT`. Each line's accessible name begins `Fine: `, `Warning: ` or `Blocker: `.
- `AppRoot` owns one `RemoteRunner`; results reach GPUI through a channel a foreground task drains, as the link's actions do. Test support: `no_remote(scratch: &Path) -> RemoteOptions` in `tests/common/root.rs` (a factory whose Remote answers every call `SshMissing` and runs nothing; `BundleRoots { own: None, daemons_dir: <scratch>/daemons }`).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/check_vm.rs (pure)
  #[test]
  fn a_good_machine_reads_fine() {
      // machine_check(Missing, None) with a bundle for linux-x86_64: the four sections in order,
      // every line Fine; SSH's first line "dev@build.example answers over SSH: its host key is known on this computer, and your key is accepted without a prompt."
      assert_eq!(machine_text(&check), "Linux x86_64 · git 2.43.0 · Claude Code 2.1.332");
  }

  #[test]
  fn what_stops_an_install_is_a_blocker_and_nothing_else_is() {
      // tar false, no bundle, free 50 MB: the tar and bundle lines are Blockers with install_stops'
      // sentences; the free line is the Warning "Only 50 MB free there; agents' worktrees need room."
      // (no bundle: no size to need); with a 48 MB bundle and 120 MB free, the NoRoom line is a
      // Blocker; git missing is a Warning; mise missing is Fine "mise: not found."
      // Found(this build) with tar false: the tar line is a Warning (no copy needed)
      // Err(NoCheck): one SSH Blocker line, its sentence, then "Nothing else could be checked."
  }

  #[test]
  fn an_ssh_failure_says_why_and_nothing_else_is_checked() {
      // Err(SshFailed { "Host key verification failed." }): one SSH Blocker line, the plan 2
      // sentence with "Run \"ssh dev@build.example\" once in a terminal to accept that machine's host key.",
      // then "Nothing else could be checked until SSH gets through."
  }

  #[test]
  fn the_programs_lines_name_all_three() {
      // none found: the no_agent_program_text Warning; Claude Code only:
      // "Not found on build box: agy, Codex. Agents there can use Claude Code only until they are installed."
      // and "Claude Code 2.1.332 · sign-in not checked"
  }

  #[test]
  fn the_logout_lines_say_what_keeps_the_daemon() {
      // (kill Some(true), linger Some(false)): the "loginctl enable-linger" Warning;
      // (Some(true), Some(true), user manager Some(true)): Fine; (Some(false), ..): Fine; (None, ..): no line
  }

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn an_ssh_row_offers_its_check_also_when_open() { /* check: Some(true) on an open SSH row; None on Local */ }

  // crates/app/tests/app_root.rs (headless; remote = a factory returning a ScriptedRemote)
  #[gpui_kit::test]
  fn the_new_form_checks_the_machine_only_when_asked(cx: &mut TestAppContext) {
      // typing a destination asks nothing; Check the machine: one CheckMachine asked, the list shows
      // under the fields; a field changed: the list is gone; an invalid destination: its refusal, nothing asked
  }

  #[gpui_kit::test]
  fn a_row_checks_its_machine_and_create_is_never_stopped(cx: &mut TestAppContext) {
      // a row's Check the machine shows the list in the page; the New form's check with a Blocker
      // line still lets Create Workspace save the Workspace
  }

  #[gpui_kit::test]
  fn one_operation_runs_at_a_time(cx: &mut TestAppContext) {
      // let release = scripted.hold_machine_checks(); a row's Check the machine: the form's button
      // and the rows' items are disabled under "Wait for the steps under way to end."; release():
      // the list shows and they come back
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test check_vm 2>&1 | head -20`.

- [ ] **Step 3: `remote_runner.rs`, `check_vm.rs`**, as under Interfaces.

- [ ] **Step 4: The list's view, the form's button, the row's item, `run_check`, `RemoteOptions` in `run` and the tests' `no_remote()`.**

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): check a machine over SSH from the New form and a Workspace's row`.

---

### Task 9: The steps, the confirmations and the daemon's log in the start page

Tests: pure (`tests/install_vm.rs`) and headless (`tests/app_root.rs`), with a scripted `Remote` (no SSH).

**Files:**
- Create: `crates/app/src/install_vm.rs`, `crates/app/src/views/workspaces/steps.rs`, `crates/app/src/views/workspaces/daemon_log.rs`, `crates/app/src/views/workspaces/confirm.rs`
- Modify: `crates/app/src/lib.rs` (modules), `crates/app/src/app_root.rs` (`run_steps`, `reopen`, `show_daemon_log`; Create for an SSH runtime runs Install; `PageEvent::Steps` and `PageEvent::ShowLog`), `crates/app/src/workspace_vm.rs` (`RowMenuVm`'s daemon items; `install_sign_in_note`), `crates/app/src/views/workspaces/{mod,remove}.rs` (the row menu; `WorkspacesPage::ask_steps`; the two events; the Remove question asked through `confirm::ask`, its ids `REMOVE_*` as built)
- Modify, two plan 2 tests whose Create no longer opens an SSH Workspace (`crates/app/tests/app_root.rs`), limited to what they read after `Create`: `a_new_ssh_workspace_is_saved_then_opened` (at 4479-4498) now asserts the Workspace saved and listed with the same JSON, `last_opened` and the open id unchanged, and the page shown on the steps with `Connect over SSH` failed with `The ssh program was not found on this computer.` (its `no_remote` answers `SshMissing`); `the_form_refuses_under_each_field_and_sends_nothing` (at 4598-4599) takes the new id from the list, not from `open_id`
- Test: `crates/app/tests/install_vm.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/workspace_vm.rs`

**Interfaces:**
- Consumes: Task 7's `run_install`, `InstallEvent`, `InstallKind`, `Step`, `StepNote`; Task 8's `RemoteRunner`, `RemoteOptions`, `check_warnings`, `machine_text`; Task 5's `DaemonLog`; plan 2's `PathInUse`, `ForwardReason`, `remote_failure_text`, `LinkFailure::Stopped`, `ShellModel::data_path`.
- Produces:
  ```rust
  // install_vm.rs (pure)
  pub const STEP_LABELS: [&str; 6] = ["Connect over SSH", "Check the machine", "Copy the daemon",
                                       "Start the daemon", "Connect", "Add the repository"];
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum StepState { Pending, Running(Option<String>), Done(Option<String>), Failed(String) }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct StepsVm { pub title: String, pub rows: Vec<(&'static str, StepState)>, pub warnings: Vec<String>,
                       pub try_again: bool, pub note: Option<String> }
  /// The labels of `kind`'s steps, then "Connect", then "Add the repository" when `with_repository`;
  /// all pending. Title: "Installing on <name>", "Upgrading the daemon on <name>",
  /// "Reinstalling the daemon on <name>", "Restarting the daemon on <name>".
  pub fn steps_vm(kind: InstallKind, name: &str, with_repository: bool) -> StepsVm;
  /// What the steps' texts need: the Workspace's name as shown, its runtime, the bundles and
  /// the version this app needs.
  #[derive(Debug, Clone)]
  pub struct StepsContext { pub name: String, pub ssh: SshRuntime, pub bundles: BundleRoots, pub expected: DaemonVersion }
  impl StepsVm {
      /// The check's warnings (check_warnings) join `warnings` when Check is done.
      pub fn apply(&mut self, context: &StepsContext, event: &InstallEvent);
      pub fn connected(&mut self, path: Option<&PathInUse>);         // Connect done
      pub fn link_stopped(&mut self, sentence: &str);                 // Connect failed
      pub fn repository(&mut self, result: Result<(), String>);       // Add the repository
      /// Once, after an install whose check found Claude Code: install_sign_in_note.
      pub fn finished_install(&mut self, destination: &str, claude_found: bool);
  }
  pub fn connect_step_text(path: Option<&PathInUse>) -> String;   // "HTTPS, port 7443", "SSH port-forward: port 7443 cannot be reached from this computer"
  pub fn copy_progress_text(done: u64, total: u64) -> String;     // "31 of 48 MB"
  /// title, text, button; None for Install.
  pub fn confirm_texts(kind: InstallKind, name: &str) -> Option<(String, String, &'static str)>;
  pub fn daemon_log_title(name: &str) -> String;                  // "Daemon log of <name>"
  /// "The last 200 lines of run/daemon.log, which holds 34 MB in all."; "The log is empty."
  pub fn daemon_log_caption(log: &DaemonLog) -> String;

  // workspace_vm.rs
  /// The note after a first install; the sign-in part replaces its text here, and only here.
  pub fn install_sign_in_note(destination: &str) -> String;
  pub struct RowMenuVm { /* as Task 8 left it, plus, Some(true) for an SSH Workspace, also the open one */
      pub restart: Option<bool>, pub reinstall: Option<bool>, pub log: Option<bool> }
  pub const RESTART_LABEL: &str = "Restart daemon…";
  pub const REINSTALL_LABEL: &str = "Reinstall daemon…";
  pub const LOG_LABEL: &str = "Show daemon log";

  // views/workspaces/confirm.rs
  /// The element ids of a question's parts.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct QuestionIds { pub title: &'static str, pub text: &'static str,
      pub cancel: &'static str, pub confirm: &'static str }
  /// The Remove question's: REMOVE_TITLE_ID, REMOVE_DESCRIPTION_ID, REMOVE_CANCEL_ID, REMOVE_CONFIRM_ID, as built.
  pub const REMOVE_QUESTION: QuestionIds;
  /// The questions before an upgrade, a reinstall and a restart.
  pub const DAEMON_QUESTION: QuestionIds = QuestionIds { title: "workspace-daemon-question-title",
      text: "workspace-daemon-question-text", cancel: "workspace-daemon-question-cancel",
      confirm: "workspace-daemon-question-confirm" };
  /// The start page's one question (decision 22): title, text, Cancel (focused, and what Enter
  /// does) and the confirm button, the only way to `go_ahead`; danger for Remove, primary else.
  pub(super) struct Question { pub title: String, pub text: String, pub confirm: &'static str,
      pub danger: bool, pub ids: QuestionIds }
  pub(super) fn ask(question: Question, go_ahead: impl Fn(&mut Window, &mut App) + 'static,
      window: &mut Window, cx: &mut App);

  // views/workspaces/mod.rs
  impl WorkspacesPage {
      /// Asks confirm_texts(kind, name)'s question for Workspace `id` (none for Install), then says
      /// PageEvent::Steps; Cancel says nothing. The root calls it for the banner's Upgrade… (Task 10).
      pub fn ask_steps(&mut self, id: WorkspaceId, kind: InstallKind, window: &mut Window, cx: &mut Context<Self>);
  }
  // PageEvent gains
  /// Run `kind`'s steps for `id`, its question (if any) answered.
  Steps { id: WorkspaceId, kind: InstallKind },
  /// A row's Show daemon log.
  ShowLog(WorkspaceId),
  // element ids (these, QuestionIds and the two questions' ids re-exported from views::workspaces,
  // as its other ids are)
  pub const STEPS_ID: &str = "workspace-steps";
  pub const STEPS_TITLE_ID: &str = "workspace-steps-title";
  /// Row `n` of the steps (from 0), its label and its state's text inside it.
  pub fn step_row_id(n: usize) -> ElementId;                  // "workspace-step-<n>"
  pub const TRY_AGAIN_ID: &str = "workspace-steps-try-again";
  pub const STEPS_WARNINGS_ID: &str = "workspace-steps-warnings";
  pub const STEPS_NOTE_ID: &str = "workspace-steps-note";
  pub const LOG_ID: &str = "workspace-daemon-log";
  pub const LOG_TITLE_ID: &str = "workspace-daemon-log-title";
  pub const LOG_CAPTION_ID: &str = "workspace-daemon-log-caption";
  pub const LOG_BACK_ID: &str = "workspace-daemon-log-back";
  /// The row menu's items, by label: RESTART_LABEL, REINSTALL_LABEL, LOG_LABEL, CHECK_LABEL.

  // app_root.rs
  impl AppRoot {
      /// Shows the page on the steps of `kind` for SSH Workspace `id` (the page asked first for
      /// Upgrade, Reinstall and Restart), runs them on the runner, then opens the Workspace (or
      /// reopens it when it is the open one) for "Connect".
      pub fn run_steps(&mut self, id: &WorkspaceId, kind: InstallKind, window: &mut Window, cx: &mut Context<Self>);
      /// Drops the open Workspace's shell and builds it again.
      pub fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>);
      /// Reads the log on the runner and shows it in the page.
      pub fn show_daemon_log(&mut self, id: &WorkspaceId, window: &mut Window, cx: &mut Context<Self>);
  }
  ```
- `Create Workspace` for an SSH runtime saves the entry (as built), keeps the page shown, and runs `run_steps(id, Install)` there instead of opening the Workspace at once. The row menu of an SSH Workspace shows `Check the machine`, `Restart daemon…`, `Reinstall daemon…` and `Show daemon log` after a separator below `Edit…` and `Remove…` (the line `Open another Workspace first.` stays above those two only); all four stay enabled on the open Workspace, and are disabled under `ONE_OPERATION_TEXT` while an operation runs. `Show daemon log` shows `daemon_log_title`, `daemon_log_caption`, the lines in a monospaced, scrollable block, and `Back`; the lines are never logged and never saved. "Connect" is done when the open shell's model is `Connected` (its text `connect_step_text(model.data_path())`), and failed with the banner's text when its link reports `LinkFailure::Stopped`; while the link retries it stays running (its link's banner says why), as long as it takes. The page's one operation (decision 25) ends when `run_install` returns: "Connect" and "Add the repository" do not hold it, so the check, the steps and the log are offered again while the link connects. "Try again" runs the steps again from the first. While the steps run, the page's way back and Escape still close the page; the steps go on and the page shows them again when it is shown.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/install_vm.rs (pure)
  #[test]
  fn the_steps_say_what_they_did() {
      let mut vm = steps_vm(InstallKind::Install, "build box", true);
      assert_eq!(vm.rows.iter().map(|r| r.0).collect::<Vec<_>>(), STEP_LABELS);
      vm.apply(&context, &Done(Step::Check, StepNote::Machine(Box::new(check))));
      assert_eq!(vm.rows[1].1, StepState::Done(Some("Linux x86_64 · git 2.43.0 · Claude Code 2.1.332".into())));
      vm.apply(.., &Progress { done: 31_000_000, total: 48_000_000 });
      assert_eq!(vm.rows[2].1, StepState::Running(Some("31 of 48 MB".into())));
      vm.apply(.., &Done(Step::Copy, StepNote::Copied { bytes: 48_000_000 }));
      assert_eq!(vm.rows[2].1, StepState::Done(Some("48 MB".into())));
      vm.connected(Some(&PathInUse::PortForward(ForwardReason::Unreachable { host: "build.example".into(), port: 7443 })));
      assert_eq!(vm.rows[4].1, StepState::Done(Some("SSH port-forward: port 7443 cannot be reached from this computer".into())));
      // Restart's steps: no "Copy the daemon"; without a repository: no "Add the repository"
  }

  #[test]
  fn the_checks_warnings_join_the_steps_and_they_go_on() {
      // a check with no agent program and no git: warnings == [git_missing_text, no_agent_program_text]
      // and the Copy step still runs
      // finished_install("dev@build.example", true): note ==
      // "SmithAgents does not check that Claude Code is signed in. To sign in: ssh dev@build.example, then run claude."
      // finished_install(.., false): no note
  }

  #[test]
  fn a_failed_step_says_why_and_offers_try_again() {
      // Failed(Step::Copy, NoTar): row 2 Failed("tar is not installed on build box. SmithAgents needs it to copy the daemon.") and try_again
  }

  #[test]
  fn the_confirmations_read_as_the_design_says() {
      assert_eq!(confirm_texts(InstallKind::Upgrade, "build box"), Some((
          "Upgrade the daemon on build box?".into(),
          "The daemon there stops while it is replaced. Agents working on build box are cut off mid-turn and show as dead until they get their next message.".into(),
          "Upgrade")));
      assert_eq!(confirm_texts(InstallKind::Install, "build box"), None);
      // Restart and Reinstall as the Global Constraints say
  }

  #[test]
  fn the_log_says_how_much_it_shows() {
      // DaemonLog { 200 lines, Some(34_000_000) }: "The last 200 lines of run/daemon.log, which holds 34 MB in all."
      // no lines: "The log is empty."
  }

  // crates/app/tests/app_root.rs (headless; remote = a factory returning a ScriptedRemote; offline shells)
  #[gpui_kit::test]
  fn a_new_ssh_workspace_is_installed_in_the_page_then_opened(cx: &mut TestAppContext) {
      // Create with "Another machine, over SSH": the page shows the steps; the scripted remote answers
      // the machine check Missing (Claude Code found), copy, activate; when the steps end the Workspace
      // is open and Connect is done; the note about signing in is shown
  }

  #[gpui_kit::test]
  fn try_again_runs_the_steps_again(cx: &mut TestAppContext) {
      // first machine check answers SshFailed: Connect over SSH failed with its sentence and "Try again";
      // the Workspace is listed; the second answers Missing...: every step done; two CheckMachine asked
  }

  #[gpui_kit::test]
  fn restart_asks_first_and_cancel_is_the_default(cx: &mut TestAppContext) {
      // the row's Restart daemon…: "Restart the daemon on build box?"; Enter: nothing asked;
      // Restart: asked CheckMachine, Stop, Start, and the open Workspace is reopened (a new shell entity)
  }

  #[gpui_kit::test]
  fn show_daemon_log_shows_its_lines(cx: &mut TestAppContext) {
      // log answers DaemonLog { ["a", "[hidden]"], Some(10) }: both shown with the caption; Back returns
  }

  #[gpui_kit::test]
  fn the_operation_ends_when_the_steps_do(cx: &mut TestAppContext) {
      // an install whose steps end, the shell's link still connecting: Connect is running, and the
      // rows' Check the machine and Show daemon log are enabled again
  }

  #[gpui_kit::test]
  fn the_remove_question_is_the_pages_one_question(cx: &mut TestAppContext) {
      // Remove…: the question as before (its ids, Cancel focused, Enter cancels, Remove removes)
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test install_vm 2>&1 | head -20`.

- [ ] **Step 3: `install_vm.rs` and `install_sign_in_note`**, as under Interfaces.

- [ ] **Step 4: The steps and log views, `confirm::ask` (and Remove through it), the row menu's items, `run_steps`, `reopen` and `show_daemon_log`.** The steps' events reach GPUI through a channel a foreground task drains, as the link's actions do.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): install, upgrade, reinstall and restart a remote daemon from the start page`.

---

### Task 10: The banner's buttons

Tests: pure (`tests/view_models.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/link.rs` (`LinkErrorKind::PortInUse`, `LinkErrorKind::NotAnswering`; `stopped_kind` and `RemoteSource::sentence`), `crates/app/src/view_models.rs` (`BannerVm::action`, `BannerAction`, in `connection_banner` only), `crates/app/src/views/banner.rs` (the button), `crates/app/src/shell_state.rs` (`ShellEvent::BannerAction`), `crates/app/src/app_root.rs` (handles it; the open Workspace's Edit while its link stopped)
- Modify, each edit limited to what is said: `crates/app/src/shell.rs` (its exhaustive match on `ShellEvent`, `shell.rs:591-624`, gains `ShellEvent::BannerAction(_) => {}`: the root acts on it; nothing else there changes), `crates/app/src/workspace_vm.rs` (`cannot_listen_on`, `workspace_vm.rs:713`, becomes `pub(crate)`, so `stopped_kind` reads the daemon's line with the one function that `remote_failure_text` reads it with), `crates/app/tests/link.rs` (in `final_failures_stop_the_link_and_transient_ones_retry`, the awaited "is not answering" failure's `kind` becomes `LinkErrorKind::NotAnswering`; no other expectation changes)
- Test: `crates/app/tests/view_models.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 9's `run_steps`, `reopen`, `WorkspacesPage::ask_steps`, `DAEMON_QUESTION`; plan 2's `LinkFailure::Stopped`, `RemoteError::{PortInUse, DidNotStart, NotAnswering}`, `cannot_listen_on`.
- Produces:
  ```rust
  // link.rs: LinkErrorKind gains PortInUse (a stop on RemoteError::PortInUse, or DidNotStart with
  // exit 4 whose log's last line is the daemon's "could not listen on" line) and NotAnswering (the
  // retried RemoteError::NotAnswering { in_a_row >= 3 })
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum BannerAction { Install, Upgrade, Edit, Workspaces }
  impl BannerAction { pub fn label(self) -> &'static str; }  // "Install…", "Upgrade…", "Edit…", "Workspaces…"
  pub struct BannerVm { pub text: String, pub severity: BannerSeverity, pub action: Option<BannerAction> }
  ShellEvent::BannerAction(BannerAction)
  ```
- `connection_banner`: `Stopped` of kind `NotInstalled` offers Install, `Older` Upgrade, `PortInUse` Edit; `Other` of kind `NotAnswering` offers Workspaces; `Newer` and everything else, none. The banner draws the action as a button after its text; a click asks the state to emit the event. `AppRoot`: Install runs `run_steps(open, Install)`; Upgrade shows the page and calls `page.ask_steps(open, InstallKind::Upgrade, ..)` (its question's ids `DAEMON_QUESTION`); Edit shows the page with the open Workspace's Edit form, which `edit_workspace` accepts while that Workspace's link has stopped (decision 5), and saving it reopens the Workspace; Workspaces shows the page.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/view_models.rs (`banner(failure)` is a helper of this test file, written over
  // `connection_banner("build box", &Connection::Reconnecting, Some(failure)).unwrap()`)
  #[test]
  fn the_banner_offers_what_the_owner_can_do() {
      let stopped = |kind| LinkFailure::Stopped { message: "x".into(), kind };
      assert_eq!(banner(&stopped(LinkErrorKind::NotInstalled)).action, Some(BannerAction::Install));
      assert_eq!(banner(&stopped(LinkErrorKind::Older)).action, Some(BannerAction::Upgrade));
      assert_eq!(banner(&stopped(LinkErrorKind::Newer)).action, None);
      assert_eq!(banner(&stopped(LinkErrorKind::PortInUse)).action, Some(BannerAction::Edit));
      let other = LinkFailure::Other { message: "x".into(), kind: LinkErrorKind::NotAnswering };
      assert_eq!(banner(&other).action, Some(BannerAction::Workspaces));
      assert_eq!(BannerAction::Upgrade.label(), "Upgrade…");
  }

  // crates/app/tests/app_root.rs (headless)
  #[gpui_kit::test]
  fn install_from_the_banner_runs_the_steps_and_reopens(cx: &mut TestAppContext) {
      // the open SSH Workspace's shell reports Stopped NotInstalled (its link_failure seam); click
      // the banner's "Install…": the page shows the steps; when they end, a new shell is open
  }

  #[gpui_kit::test]
  fn upgrade_from_the_banner_asks_first(cx: &mut TestAppContext) {
      // "Upgrade…": "Upgrade the daemon on build box?" with Cancel focused; Cancel: nothing asked
  }

  #[gpui_kit::test]
  fn edit_from_the_banner_edits_the_open_workspace(cx: &mut TestAppContext) {
      // Stopped PortInUse: "Edit…" opens the open Workspace's Edit form; HTTPS port 7444, Save:
      // the list holds 7444 and the Workspace is reopened; the row menu's Edit stays disabled on it
  }

  #[gpui_kit::test]
  fn a_newer_daemon_offers_nothing(cx: &mut TestAppContext) {
      // Stopped Newer: the banner reads plan 2's newer sentence and has no button; the scripted remote saw no copy
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test view_models banner_offers 2>&1 | head -20`.

- [ ] **Step 3: Implement**, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): Install…, Upgrade…, Edit… and Workspaces… from the connection banner`.

---

### Task 11: The first repository of a new Workspace

Tests: pure (`tests/workspace_vm.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/views/workspaces/form.rs` (the field), `crates/app/src/views/workspaces/mod.rs` (`PageEvent::Create` gains `first`), `crates/app/src/workspace_vm.rs` (`validate_first_repository`), `crates/app/src/app_root.rs` (`create_workspace` gains `first`; kept until connected, then added), `crates/app/src/install_vm.rs` (the step's result), the test calls of `create_workspace` (`crates/app/tests/app_root.rs:4291`, `:4703`, `:5005`, limited to passing `None`)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: folder mode's `ADD_CHOICES`, `validate_repo_path_input_in`, `repo_error_text`, `CLONE_UNSUPPORTED_TEXT`, `ABSOLUTE_PATH_TEXT`; `ShellState::agent_commands()` and `AgentCommands::add_repo` (`link.rs:735`; the app's `DaemonLink` is one, a test's recording fake another, as Settings adds a repository at `views/settings/repositories.rs:346-349`); plan 2's `ShellState::repo_path_home`, `ShellState::request_settings_focus`; Task 9's steps.
- Produces:
  ```rust
  // workspace_vm.rs
  pub const FIRST_REPOSITORY_LABEL: &str = "First repository";
  pub const FIRST_REPOSITORY_HELP: &str = "You can add repositories later in Settings.";
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct FirstRepository { pub choice: AddSourceControl, pub path: String }   // the path as typed, trimmed
  /// Blank: None. A URL: CLONE_UNSUPPORTED_TEXT. Else it must be absolute or start with "~"
  /// (expanded once connected, against the daemon's home): ABSOLUTE_PATH_TEXT otherwise.
  pub fn validate_first_repository(choice: AddSourceControl, input: &str)
      -> Result<Option<FirstRepository>, &'static str>;

  // views/workspaces/mod.rs
  PageEvent::Create { name: String, runtime: Runtime, first: Option<FirstRepository> }

  // app_root.rs
  impl AppRoot {
      /// As built, with the first repository: kept until the new Workspace's shell is connected,
      /// then added through the shell's `AgentCommands` (`state.agent_commands()`: the link in the
      /// app) with the path expanded by `validate_repo_path_input_in(path, state.repo_path_home().as_deref())`.
      pub fn create_workspace(&mut self, name: String, runtime: Runtime, first: Option<FirstRepository>,
                              window: &mut Window, cx: &mut Context<Self>) -> Result<WorkspaceId, String>;
  }
  ```
- The form shows, for every runtime, the three choices of `ADD_CHOICES` (the first selected) and the path field, labelled `First repository`, with `You can add repositories later in Settings.` under it. A refusal shows under the path and nothing is sent. Once added, nothing more; when the daemon refuses it, the Workspace stays, Settings is shown on Source repositories (`request_settings_focus(SettingsSection::Repositories)`) and the status bar shows `repo_error_text` as an Error. `AppRoot` keeps the first repository by the new Workspace's id until it is added; for an SSH Workspace `run_steps` then builds its steps with "Add the repository" (`steps_vm(.., true)`), and the same result completes that step. Every call of `create_workspace` in the tests passes `None` where it has no first repository.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_first_repository_is_optional_and_never_a_url() {
      assert_eq!(validate_first_repository(AddSourceControl::None, "  "), Ok(None));
      assert_eq!(validate_first_repository(AddSourceControl::Git, "https://example.com/x.git"), Err(CLONE_UNSUPPORTED_TEXT));
      assert_eq!(validate_first_repository(AddSourceControl::None, "src/app"), Err(ABSOLUTE_PATH_TEXT));
      assert_eq!(validate_first_repository(AddSourceControl::NewGit, " ~/src/app "),
                 Ok(Some(FirstRepository { choice: AddSourceControl::NewGit, path: "~/src/app".into() })));
  }

  // crates/app/tests/app_root.rs (headless; shells built with `commands: Some(<a fake AgentCommands
  // that records add_repo and answers as told>)` and a model that is not connected yet (the offline
  // shells of tests/common/root.rs are Connected as they are built); the test applies the actions,
  // DaemonHostLoaded and ConnectionChanged(Connected), itself)
  #[gpui_kit::test]
  fn the_first_repository_is_added_once_connected(cx: &mut TestAppContext) {
      // local Workspace, "An existing git repository", "/path/to/repo": after Create, the new
      // shell's commands got add_repo("/path/to/repo", Git) once, after it was Connected
  }

  #[gpui_kit::test]
  fn a_refused_first_repository_leaves_the_workspace_and_says_why(cx: &mut TestAppContext) {
      // the fake answers repo_overlaps: the Workspace is still listed and open, the Settings pane
      // is shown on Source repositories, the status reads
      // "That folder overlaps another repository of this Workspace, or SmithAgents' own folder."
      // as an Error (repo_error_text's text for repo_overlaps, view_models.rs:850-851)
  }

  #[gpui_kit::test]
  fn on_a_remote_workspace_tilde_is_its_users_home(cx: &mut TestAppContext) {
      // SSH Workspace; first "~/src/app"; the shell gets DaemonHostLoaded(user_home "/path/to/home")
      // then Connected: add_repo("/path/to/home/src/app", None); "Add the repository" is done
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm first_repository 2>&1 | head -20`.

- [ ] **Step 3: Implement**, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a new Workspace's first repository`.

---

### Task 12: The guide, and an acceptance run a person makes

Tests: none of their own; the gate compiles the acceptance tool (a Cargo workspace member) and runs everything else. The tool itself is never run by the implementer, the reviewer or any test.

**Files:**
- Modify: `docs/workspaces.md` ("A Workspace on another machine" and its parts, "A new Workspace", "What a new Workspace starts without", "Switching and quitting", "Not built / known gaps")
- Create: `tools/remote-acceptance/Cargo.toml` (package `remote-acceptance`, workspace fields, `[lints] workspace = true`; dependencies `smithagents-client` and `smithagents-core` by path, the workspace's `tokio`), `tools/remote-acceptance/src/main.rs`, `tools/remote-acceptance/run.sh`, `tools/remote-acceptance/image/Dockerfile`, `tools/remote-acceptance/README.md`
- Modify: `Cargo.lock` (limited to the new package's entry; no other line changes)

**The guide** (`docs/workspaces.md`, in its voice, nothing personal: `dev@build.example`, `/path/to/...`). Check each sentence against the code before writing it:
- **Before the first connect** becomes **What that machine needs**: an SSH server you reach without a prompt (`ssh dev@build.example` works in a terminal; a key with a passphrase is in the agent), also on a connection of its own (item 3 as built, now with "Check the machine" testing it); a POSIX `sh` (not Windows) and the login shells the design lists; `tar`; free space; an agent program (Claude Code, agy or Codex) and `git` on the login shell's `PATH`, installed and signed in there by you (`ssh dev@build.example`, then `claude`, `agy` or `codex`); the logout item rewritten: where logind ends a user's processes at logout, `loginctl enable-linger` once (it may ask for an administrator) makes SmithAgents start the daemon outside the SSH session, so it keeps running; without lingering it ends with the SSH session that started it, and the next connect starts it again. Your own forwards: item 5 as built.
- **Check the machine**: from the New form and a row; what each section says; that it changes nothing there and signs in twice (the second as the port-forward does); that a blocker is what stops an install, and that Create still saves the Workspace.
- **Where the daemon comes from**: the three places in order, `SMITHAGENTS_DAEMONS_DIR`, the folder names (`linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `macos-x86_64`), and what a bundle holds (`smithagentsd`, `plugins/`). Making one for Linux: build on a Linux machine (that machine itself will do, with Rust, a C compiler and a few gigabytes of memory) with `cargo build --release -p smithagents-server --bin smithagentsd` and `cargo plugins pack --release`, then leave `target/release/smithagentsd` and `target/release/plugins/` in `<folder>/bin/` there, or copy them into `<daemons folder>/linux-x86_64/` here; or cross-compile on this computer with a tool you install yourself. SmithAgents builds and downloads nothing.
- **Install, upgrade, reinstall, restart, the log**: the steps and what each says; Create installs; an upgrade, a reinstall and a restart ask first and cut off working agents; a newer daemon is never replaced ("Update this app"); there is no automatic way back; Show daemon log reads the end of `run/daemon.log` (decision 19) and hides token-shaped text; the banner's four buttons.
- **When something is wrong**: the design's recovery table, in prose, with the sentences the app shows.
- **Opening it**: a refused sign-in of the port-forward itself now waits 30 s doubling to 10 minutes too (the sentence that says it is retried every 30 s at most goes).
- **A new Workspace**: the first repository and `Check the machine`.
- **Not built / known gaps**: no Windows; the logout limit without lingering; no automatic way back after an upgrade; whether a program is signed in is not checked; an agent program is installed by hand there until the agent-programs part; the remove and Restart items' questions.

**The acceptance run** (`tools/remote-acceptance/`), the coordinator's scratch run made a tool of the repository:
- `main.rs` drives the client's real code: `SshRemote` with the `ssh` program it is given, `check_machine`, `run_install` with `BundleRoots { own: None, daemons_dir }`, the `Connector` (two connects, health through the relay), `stop`, `log`, and prints one line per step (what it answered, in lines of its own as `machine_text` writes them: the kind of machine and each tool's version, never a tool's path, never a `Debug` of a whole report; a token or a fingerprint never: the types hide them, and the tool prints no `DaemonInfo` field but the pid). Its arguments: `--ssh <program> --destination <dest> --home <home> --https <port|none> --daemons <dir> <steps…>`; `--https <port>` makes the daemon listen on `0.0.0.0:<port>` there (`HttpsListen { ip: 0.0.0.0, port }`), so the container's published port reaches it; steps `check-machine`, `install`, `upgrade`, `reinstall`, `connect`, `restart`, `log`, `stop`. It has no default `ssh` program: without `--ssh` it refuses to run, so it can never use the owner's own SSH configuration by accident.
- `run.sh` (POSIX `sh`; it needs Docker and installs nothing): makes `target/remote-acceptance/` (git-ignored with `target/`); makes a scratch key pair there (`ssh-keygen -t ed25519 -N ""`); builds the image `smithagents-acceptance` from `image/Dockerfile` and starts the container `smithagents-acceptance` with its SSH port and its HTTPS port published on `127.0.0.1` only; puts the public key in the container's `dev` user's `authorized_keys`; writes a `known_hosts` of its own from the container's host key and an SSH configuration of its own (`Host build.example.local`, `HostName 127.0.0.1`, the published port, `User dev`, `IdentityFile` the scratch key, `IdentitiesOnly yes`, `IdentityAgent none`, `UserKnownHostsFile` its own, `GlobalKnownHostsFile /dev/null`, `StrictHostKeyChecking yes`, `ControlMaster no`), and an `ssh` wrapper that runs `ssh -F <that file> "$@"`, so no file of yours is read; builds the daemon for Linux inside the container from the worktree mounted read-only (`cargo build -p smithagents-server --bin smithagentsd` and `cargo plugins pack`, with `CARGO_TARGET_DIR` in a folder of the container's own, so nothing is written into the mount) and copies it into `target/remote-acceptance/daemons/linux-<the container's arch>/`; then runs `cargo run -p remote-acceptance --` with that wrapper and the steps, for each login shell and `/bin/sh` asked (`--login-shell`, `--sh`, set in the container with `usermod -s` and a link of `/bin/sh`, as the scratch run did); removes the container at the end unless `--keep`. It holds no key, no home path and no host name of anyone's.
- `image/Dockerfile`: a Debian system with an SSH server that takes keys only, the usual tools, the login shells the design lists, busybox, and a Rust toolchain to build the daemon, its one user `dev`; with a comment saying what it is for:

  ```dockerfile
  FROM rust:1-slim-bookworm
  RUN apt-get update && apt-get install -y --no-install-recommends \
        openssh-server procps ca-certificates build-essential cmake pkg-config perl git \
        bash dash zsh fish tcsh ksh busybox-static \
   && rm -rf /var/lib/apt/lists/* && mkdir -p /run/sshd
  RUN useradd -m -s /bin/bash dev \
   && mkdir -p /home/dev/.ssh && chmod 700 /home/dev/.ssh && chown -R dev:dev /home/dev \
   && printf '%s\n' 'PasswordAuthentication no' 'KbdInteractiveAuthentication no' 'PermitRootLogin no' \
        'PubkeyAuthentication yes' 'AllowUsers dev' 'AllowTcpForwarding yes' 'AllowStreamLocalForwarding yes' \
        'LogLevel VERBOSE' > /etc/ssh/sshd_config.d/smithagents.conf
  EXPOSE 22 7443
  CMD ["/usr/sbin/sshd", "-D", "-e"]
  ```
- `README.md`: how to run it, what it needs (Docker; nothing is installed), what it leaves (the image, unless removed), and what it proves that the tests cannot: the real OpenSSH client and server (option parsing, `-G`, `ClearAllForwardings`, `ControlMaster=no`, `Compression`, the Unix-socket forward and its peer check), a real login shell of each kind, a real Linux with its own `tar`, `dd`, `ps` and `/proc`, the daemon built for Linux with its plugins folder rules, the copy through a real `ssh` and a real GNU `tar`, and HTTPS through a published port. What it cannot: systemd-logind (the container runs no systemd, so decision 14's path is not shown there), real agent programs, another processor than the container's. It is never a test and never part of the gate.

- [ ] **Step 1: Write the guide's parts**, as above.

- [ ] **Step 2: Write the acceptance tool**: `Cargo.toml`, `main.rs`, `run.sh`, the Dockerfile and the README. Check `run.sh` with `sh -n tools/remote-acceptance/run.sh` (it parses and runs nothing); do not run it, `docker`, or the tool.

- [ ] **Step 3: Check both** against the design's sections they restate (names, ports, folders, sentences), against the code (every sentence quoted from it), and against the public-repository rule: no home path, no real host, no key, no owner's tool.

- [ ] **Step 4: Run the gate.** Expected: clean (the gate compiles `remote-acceptance`; it has no test that runs anything).

- [ ] **Step 5: Commit** — `docs: what a machine needs, where the daemon comes from, and an acceptance run a person makes`.

---

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" list (the wrong bundle, the upgrade whose copy fails, the newer daemon, stop and a reused pid, the token in no argument or log) and the Review Focus above, then the three plans' branch as a whole against the design's "Calls made for the owner".
- The coordinator runs `tools/remote-acceptance/run.sh` once against its container, after the review: install, connect over both paths, restart, the log and stop through the real `ssh`.
- An owner can check a machine, create a Workspace on it from the start page, see it installed step by step, upgrade, reinstall and restart its daemon, read its log, and recover from the banner.
- Nothing is pushed and no pull request is opened.
