# Add a Runtime on Another Machine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-02.** All thirteen tasks are built, each reviewed on its own, and the branch was reviewed whole in three parts (what runs on the other machine, the life of a run in the app, what the owner is shown): no Critical finding; one Important, in this plan's own text (the section "What 'Several runtimes in a Workspace, one shown at a time' calls from here", corrected below); the fix wave also made a reopen wait for steps that run, dropped a record of no daemon at every runtime that may be the same place, removed a folder from the root's log lines, and corrected the guide in six places. What differs from the tasks as written: a question never says less than its run does (`Asked { unanswered, nothing_runs }`, `RemoteError::RunsThere`); the app's lock warnings name no path. Left for the plan after this one: the banner's buttons and a runtime's first repository.

**Goal:** On the Workspaces page, the app checks the machine of a runtime on another machine without changing anything there, and installs, upgrades, reinstalls and restarts the daemon on that runtime, each after a question that names what changes and where, shown as steps that say what each is doing and for how long, with Cancel during the copy and the daemon's log; no run stops a daemon newer than this app, no run touches a folder that is not SmithAgents' own (a stray file in the daemon's own folder is named, never removed), the open Workspace's link never meets a run, and the app's log holds nothing the machine or the owner said.

**Architecture:** First the client library closes what the machine side still owed: the folder rule tests kinds and hidden entries, removes only what a run made, and names the stray entries of the daemon's own `bin`; the tools' check writes nothing and looks where the daemon there will look. Then `run_install` asks a daemon that runs there what it is (over a path of its own, a `Connector` for one question), refuses when it is newer (decision 90) and, unless told to go on, when it does not answer; and the machine check tells when SSH got through (S8). The app runs the library's operations on a runner of its own (`RemoteRunner`), builds a `Remote` from a runtime (`RemoteOptions`), and shows the check, the questions, the steps and the log on the Workspaces page, on the row of a runtime on another machine. Every operation takes a Workspace and a runtime, never "the Workspace's one runtime", so that the later "Add runtime…" form calls them unchanged. The open Workspace's link is held off for a run on its machine and folder and the Workspace reopened after (D42's reconnect, written as a call that takes the runtime).

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (`=0.11.0`); tokio; `crates/client`'s `remote` module and its POSIX `sh` scripts; `tools/test-support` and `tools/fake-ssh`. No new crate.

**Spec:** `docs/superpowers/specs/2026-11-30-workspace-runtimes-design.md` (wins wherever the two differ): section 1 (both tables of sentences), D2, D3, D41, D42, D45, D46, D47, D48, "The plans". `docs/superpowers/specs/2026-11-28-workspaces-and-remote-runtimes-design.md`: "SSH: what runs, and how", "Where the daemon comes from", "Install, upgrade, restart", "Claude Code on the remote machine", "Another protocol number", "Failures and their sentences". It replaces the screens (Tasks 8 to 12) of `docs/superpowers/plans/2026-11-28-install-over-ssh.md` (the roadmap's decision 88), whose machine side (its Tasks 1 to 7) is built and merged; the decisions numbered there ("the install plan's decision 13") keep their numbers. It carries the MUST list S1 to S6 of that plan's whole-branch review, the residues R1 to R8 of its last read-through and of the coordinator's measurement of the real tools, the roadmap's decisions 89, 90, 92, 95 and 97, and the coordinator's rulings on this plan's pre-flight scan.

**Where it starts.** `main` after both `feat/remote-runtimes` (the install plan's machine side) and `feat/workspace-runtimes` (the first plan of "a Workspace and its runtimes") have merged. Names below are those of that merged tree; no line number is given. Task 1's first step checks what this plan assumes of it (see "Decisions made while planning", 1).

## Global Constraints

### Words and the repository

- The product is SmithAgents; its older name is never used. The grouping is a **Workspace**, never a "Space"; Cargo's is a "Cargo workspace". A Workspace is made in this app and has its runtimes; it never "runs on", "is on" or "moves to" a machine: say it of the runtime ("a Workspace whose runtime is another machine"). A **runtime** is a destination where a daemon runs and manages its agents; a daemon is never a runtime, and is named through its runtime ("the daemon on build box").
- Every `<name>` in a title, a question or a sentence of these screens is the **runtime's shown name** (`runtime_shown_name`, D2): its own name, else "This computer" or the SSH destination. Never the Workspace's name, but in the one sentence that names the Workspace whose chat tabs close (W9). Tests give the Workspace and its runtime different names ("Studio" and "build box"), so a wrong name fails.
- Texts a person reads are quoted from "Names and texts" below (the designs' words, the later design's where it rewrote one, the coordinator's rulings, and this plan's own where it says so). An implementer composes none.
- The vocabulary test (`crates/app/tests/vocabulary.rs`) reads `crates/app/src`, `crates/client/src` and `docs/*.md` and refuses, in any case: "Where it runs", "Workspace on another machine", "Workspace on this computer", "Workspaces on this computer", "Workspaces on one computer", "Workspace runs", "Workspace is on", "remote Workspace", "local Workspace", "SSH Workspace", "Workspace's daemon", "Workspace's token", "Workspace's machine", "this Workspace on", "Workspace's banner", "daemon of a Workspace". Every comment, doc, test name and guide line a task writes passes it; test files too, which the test does not read and reviewers check by eye.
- The repository is public: no personal names, emails, tokens, home-directory paths, real host names or private repository names in code, tests, fixtures, comments or docs. Machines are `dev@build.example`, `dev@logged-host.example` and `logged-address.example`; folders are `~/.smithagents` and `/path/to/...`.
- Work only in the worktree and on the branch the coordinator gives. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or `git stash` in any form. Never install anything (no `brew`, no global `rustup update`). Never stop or signal a process you did not start. `unsafe` is forbidden. Plain English in comments, docs and messages, in the voice of the surrounding code.
- No migration and no `smithagents_core::PROTOCOL` change: the daemon (`crates/server`) is not touched. A task that finds it must be stops and says so.

### What a test may do

- No test runs a real `ssh`, `scp`, `tar` over a network, Docker, `claude`, `agy`, `codex`, `mise` or `gh`; every SSH call goes to `fake-ssh` (`smithagents_test_support::FakeSsh`, `FakeRemote`) or to a scripted `Remote` (`ScriptedRemote`, or the app's `no_remote`); the scripts' own tests run them in a scratch folder under each shell of `shells()` (`/bin/sh`, `/bin/dash`, `/bin/ksh`, `/bin/zsh --emulate sh`, those installed). No test searches this computer's `/opt/homebrew/bin` or `/usr/local/bin` for a tool: the tools script takes those two folders as its arguments, and `fake-ssh` gives it its fake machine's folders of those names (Task 2). No test binds anything but `127.0.0.1`, captures the screen, lists windows, opens a native dialog, launches the app, or opens the real app home or the real `~/.smithagents`; every app home is a `tempfile` folder. No test sets or reads `SMITHAGENTS_DAEMONS_DIR`.
- The app's tests of the page are headless (`#[gpui_kit::test]`). The page and the root read time from GPUI's clock (`cx.background_executor().now()`), which a test moves with `cx.executor().advance_clock`. A test whose runner or link thread hands it results calls `allow_link_threads(cx)` and waits with `common::page::until` (a deadline of `READY_PATIENCE`), never with a bare sleep; an absence is shown by something that has ended (a joined thread), not by waiting.
- No implementer runs `fake-ssh` by hand, the product's scripts, or anything of the list above.

### What changes a machine, and when

- **Nothing is changed on a machine before a person has said yes to a question that names what will be changed and where.** Install, Upgrade, Reinstall and Restart each ask first ("Names and texts"); Cancel is the default and Enter is Cancel (`views::question::ask`'s rules); "Try again" asks again; a run that stopped because the daemon there did not answer asks a second question before it stops it (B3). A check changes nothing (the library's promise, kept, and made true of the tools' `--version` by Task 2): from a form that has not been confirmed nothing but `Remote::check_machine` is called.
- **Decisions 92 and 95.** No script removes, replaces or moves a folder that is not SmithAgents' own, and nothing is removed for the owner, not even a `.DS_Store`: a stray entry in the daemon's own `bin` stops the run, and the app names it.
- **S1.** From the start of a run until it has ended, whatever the ending, no link of this app starts or reaches the daemon of that machine and folder: the open Workspace's link is held off (`ShellState::hold_link_off`) when its runtime reaches the same machine and folder (`SshRuntime::same_place_and_folder`: the destination, the SSH port and the folder as typed), whichever Workspace the run is for, and the Workspace is reopened after (`AppRoot::reconnect`). Opening a Workspace whose runtime reaches the run's machine and folder (compared when the Open is asked) is refused until then.
- **S2 and decision 90.** Before anything stops a daemon that runs there, the run asks that daemon what it is (`Remote::ask_running`) and refuses, at "Check the machine" and with the "newer" sentence, when it is newer, whatever its program file says; when it does not answer, the run stops before it would stop it (`RemoteError::DidNotAnswer`) and goes on only after a question that says so (`Unanswered::Proceed`). Its mirror: an Upgrade that finds this app's program file while an older program still runs stops and starts it; an Install refuses there with the "older" sentence, whose hint points at Upgrade…. An Install never stops a daemon that runs.
- **S3.** One run for a machine and folder at a time: the page runs one operation at a time (a check, a run, a log's read), for every machine; an app process that does not hold the app home's lock runs no install, upgrade, reinstall or restart (its items are disabled under `RUNS_ELSEWHERE_TEXT`; its check still runs).
- **S4.** A folder whose `bin` is not SmithAgents' own is said before Create (the form's check: a Blocker line) and before any byte is copied (the run stops at "Copy the daemon" with `ForeignBin`'s or `StrayInBin`'s sentence). When the library's copy or activation refuses by itself, the app shows that refusal's sentence word for word ("Copying the daemon to build box failed: the folder bin there is not a SmithAgents daemon's, and was left as it is").
- **S5.** Cancel is offered while "Copy the daemon" runs, and at no other time; the steps then say what it left, and every other ending says what it left too. A run the page's way back hides goes on; a switch of Workspace leaves it going; quitting ends its `ssh` (each case: Task 9).
- An upgrade is never automatic, a newer daemon is never replaced, and no run copies or stops anything on a machine whose daemon (its file, or the one running) is newer.

### Text from the other machine

What the other machine says is never trusted. Shown only cleaned and bounded, and never logged: ssh's last line and a command's (`clean`, 256 characters), `os` and `arch` (`machine_kind_text`, 32 each), a login shell (`text::line`, 200), a tool's version line (`text::line`, 200), a daemon log's line (`DaemonLog`'s rule), and the names of the entries of `bin` that are not SmithAgents' own (`text::line`, 64 each, at most five, a name holding a line break counted and never printed). The app's `<home>` in a sentence is the folder as typed, never the machine's `home` or `user_home`.

### What the app logs

- **S6.** Never the `Debug` of `InstallEvent`, `MachineCheck`, `Machine`, `BinOthers`, `CheckReport`, `RemoteError`, `BundleError`, `ForwardReason` (it holds a host), `SshRuntime`, `RemoteConfig`, `CheckTarget`, `CheckLineVm`, `CheckSectionVm`, `CheckState`, `StepsVm`, `StepRowVm`, `StepsContext`, `ConnectState` or `DaemonLog`, nor the `Display` of a `RemoteError` (ssh's last line can name a user and a host): a failure is logged by `link::logged_remote_error` (one fixed text per variant).
- The app's log, and the client's, never hold a runtime's name, a Workspace's name, a destination, a host, a folder, a machine's answer (an `os`, an `arch`, a login shell, a tool's line, an entry's name), a failure's sentence, a daemon log's line, a status's text, or anything the owner typed; never the daemon's token or a certificate's fingerprint. They may hold ids (`workspace = %id`, `runtime = %id`), a step's and a kind's `Debug` (`Step`, `InstallKind`), a port, counts and durations. Task 12's test holds this over a whole run, at TRACE, after proving its capture works.

### What the log view promises

The view of "Show daemon log" shows at most the last 200 lines of the end of `run/daemon.log` there (`DaemonLog`, the install plan's decision 19), each with every run of 64 or more ASCII hex digits replaced by `[hidden]` (the library does it), keeps them in memory only while it shows them, and never logs, saves or copies them. It promises nothing more: the daemon masks the values of its secrets as `crates/server/src/secrets/mask.rs` says, with the limits listed there and in `docs/plugins.md` (a value under 8 bytes, a value printed changed, a cut fragment), and a pointer's text (a variable's name, a command and its arguments) can be in its log. The view says so in its note ("Names and texts").

### Waits

Every wait is bounded and shown. A running step, the check while it runs and the log's read show what they do and the time passed (`elapsed_text`, refreshed every second). The bounds are the library's: machine 30 s, tools 45 s, own connection 20 s; the question to a running daemon, its path (a route 10 s, then a pinned connection 5 s with its handshake 10 s, or a port-forward ready within 15 s) and one health request of 5 s, again over the forward when HTTPS fails: about 50 s at most; copy 60 s without progress and 60 s for its answer, activate 60 s, stop 35 s, start 30 s, log 20 s. The "Connect" row follows the reopened link, whose every attempt has the link's own limits; it never holds the page's operation.

### Keyboard and screen reader

Every new control is reached with Tab and worked with Enter or Space, and has an accessible name that says what it does and to which runtime (the functions under "Names and texts"; a menu item's name is its label, and the menu's button already names the runtime and its Workspace, `runtime_menu_label`). A state is never told by colour alone: a check line's name begins "Fine: ", "Warning: " or "Blocker: ", and a step row's says "pending", "running", "done" or "failed", each drawn with an icon of its own shape. Tests read these names (`ElementSnapshot::label`, through `common::page::name`) as the Workspaces page's and the Secrets section's tests do.

### What keeps running

Nothing that runs today stops running. Each task says which built behaviour it leaves as it is, with the test that holds it:
- a Workspace whose runtime is this computer (its runtime's menu is `["Edit…"]`: `a_workspace_on_the_page_has_its_runtimes_rows_and_two_menus`, `the_keyboard_goes_through_a_card_open_then_its_menu_then_its_runtimes`; `creating_a_workspace_makes_its_folder_and_saves_it_then_opens_it`);
- a runtime on another machine whose daemon was put there by hand, in a `bin` of its own (`an_ssh_link_connects_through_the_relay_and_says_the_path`, `reopening_a_stopped_workspace_drops_its_old_link_first`; the scripts' `activates` and `after_a_crash_between_the_moves`; Create still saves and opens it: `a_new_workspace_whose_runtime_is_another_machine_is_saved_then_opened`, edited in Task 10 only to answer the new question with Cancel);
- an older `app-workspaces.json` (`crates/app/tests/workspaces_older_app.rs`): no task writes the list but as built.

### Names and texts

Exact; `<name>` the runtime's shown name, `<destination>` and `<folder>` the runtime's values as typed (`SshRuntime::destination`, `SshRuntime::home`), never the machine's answer. "Planner" marks a text this plan composed; "coordinator" one the coordinator ruled.

| Where | Text | Source |
|---|---|---|
| runtime menu items (another machine), after a separator below `Edit…` | `Check the machine`, `Upgrade…`, `Restart daemon…`, `Reinstall daemon…`, `Show daemon log` | D42, D45, D41 |
| a disabled item's line, the form's line while busy | `Wait for the steps under way to end.` (`ONE_OPERATION_TEXT`) | install plan |
| a second app process's line over the run items | `SmithAgents is already open on this computer. Install, upgrade, reinstall and restart in the window opened first.` (`RUNS_ELSEWHERE_TEXT`) | planner |
| `RemoteError::StrayInBin` (decision 95) | one entry: `The daemon's bin folder on <name> also holds <entries>, which is not SmithAgents' own. Remove it there, then try again.`; more: `The daemon's bin folder on <name> also holds <entries>, which are not SmithAgents' own. Remove them there, then try again.`; `<entries>`: each name in double quotes, joined by `, ` with ` and ` before the last (`".DS_Store"`, `"a" and "b"`); when there are more than the names, the names joined by `, ` and then ` and <the rest> more` (`"a", "b", "c", "d", "e" and 2 more`); with no name printable, `1 entry` or `<count> entries`; the number of the verb and the pronoun is the count's | decision 95; the number and the entries' form coordinator |
| `RemoteError::ForeignBin` (a `bin` without the daemon's program as a plain file) | as built: `The daemon's folder on <name> has a bin folder that is not SmithAgents' own, so the daemon cannot be put there. Choose another folder with Edit….` | decision 92 |
| after a sentence that says "with Edit…" (`ForeignBin`, `NotWritable`, `PortInUse`, a start that could not listen) when the runtime is the open Workspace's | ` To change its SSH fields, open another Workspace first.` | planner (S28) |
| `RemoteError::RunsWithoutProgram` | `A SmithAgents daemon is running on <name>, but its program there is missing or cannot be used. Reinstall daemon… replaces it, after asking.` | planner |
| `RemoteError::DidNotAnswer` | `The daemon on <name> did not answer, so its version is not known.` | coordinator (B3) |
| Install's question | `Install the daemon on <name>?` / `SmithAgents puts its daemon in <folder> on <destination>, unless this app's is there already, and starts it there.`, and with HTTPS ` It listens on port <port> on every address there and keeps running after this app quits.` (with a listen address other than `0.0.0.0` or `::`: ` It listens on port <port> at <listen address> there and keeps running after this app quits.`) / `Install` | planner; the clause coordinator (S8) |
| Upgrade's question | `Upgrade the daemon on <name>?` / `The daemon there stops while it is replaced. Agents working on <name> are cut off mid-turn and show as dead until they get their next message.` (Install's text when the last check of that runtime found no daemon there) / `Upgrade` | earlier design; S5 coordinator |
| Reinstall's question | `Reinstall the daemon on <name>?` / Upgrade's text / `Reinstall` | install plan |
| Restart's question | `Restart the daemon on <name>?` / `The daemon there stops and starts again. Agents working on <name> are cut off mid-turn and show as dead until they get their next message.` / `Restart` | earlier design |
| the second question (B3) | the kind's title; its text begins `The daemon on <name> did not answer, so its version is not known. ` then the kind's text; the kind's button | coordinator |
| every question, when the run will hold the open Workspace's link | its text ends ` This window's chat tabs of <Workspace> close, and this app connects to the daemon there again when the steps end.` (`<Workspace>` the open Workspace's shown name) | coordinator (W9) |
| steps' titles | `Installing on <name>`, `Upgrading the daemon on <name>`, `Reinstalling the daemon on <name>`, `Restarting the daemon on <name>` | D42, install plan |
| step labels | `Connect over SSH`, `Check the machine`, `Copy the daemon`, `Start the daemon`, `Connect` | earlier design |
| done and running texts | Check: `machine_text` (`Linux x86_64 · git 2.43.0 · Claude Code 2.1.332`); Copy: `48 MB` or `Already installed`, running `31 of 48 MB`; Connect: `Connected`, `HTTPS, port 7443`, `SSH port-forward: port 7443 cannot be reached from this computer` (`Unreachable`), `SSH port-forward` (any other reason, which the popover says), `Not followed: another Workspace was opened.` (S20) | earlier design; `Connected`, `SSH port-forward` and `Not followed…` planner |
| time passed, after a running text | ` · 12 s`, ` · 1 min 5 s`; alone `12 s` | planner |
| buttons | `Check again`, `Try again`, `Cancel`, `Close` | install plan; `Close` planner |
| the open runtime's banner while held | its headline is `<steps' title>: this app connects to the daemon there again when the steps end.`, alone | planner; S7 coordinator |
| the banner of a stopped link, until the next plan's buttons (W4), a second element under its text | not installed or unusable: `Upgrade… on this runtime's row, on the Workspaces page, puts this app's daemon there, after asking.`; older: `Upgrade… on this runtime's row, on the Workspaces page, replaces it, after asking.` | coordinator |
| endings, under the rows | at "Connect over SSH" or "Check the machine", or a stop before the copy (`NoTar`, `NotWritable`, `ForeignBin`, `StrayInBin`, `NoBundle`, `BadBundle`, `NoRoom`): `Nothing was changed on <name>.`; any other failure of the copy: `Nothing was stopped or replaced on <name>. A part of the copy may be left in the daemon's folder there; the next copy removes it.`; Cancel: the Copy row `Cancelled.` and `The copy was cancelled. Nothing was stopped or replaced on <name>. A part of the copy may be left in the daemon's folder there; the next copy removes it.` | planner |
| endings at "Start the daemon" (W2) | `DidNotStop`: `Nothing was replaced on <name>: the daemon there did not stop, and still runs.`; `CopyFailed`: `The new daemon could not be put in place on <name>; the daemon that was there is back in its place.`; `DidNotStart` or `PortInUse` after a copy: `The new daemon is in place on <name>, and is not running.`; `DidNotStart` or `PortInUse` of a Restart: `The daemon on <name> was stopped and did not start again.`; SSH's own failure or an answer that could not be read: `What runs on <name> now is not known. Check the machine, on this runtime's row, says what is there.`; a start that copied and stopped nothing: none | coordinator |
| after "The daemon on <name> did not stop." (S11) | ` To stop it by hand on that machine, see "Switching and quitting" in the Workspaces guide.` | planner |
| after an "older" sentence in a step or a check line (S18) | ` Upgrade… on this runtime's row replaces it, after asking.` (the check line keeps its ` An install stops here;` before it) | D3's second table |
| after a first install, once, when Claude Code was found | `SmithAgents does not check that Claude Code is signed in. To sign in: ssh <destination>, then run claude.` (`install_sign_in_note`) | earlier design |
| a row's check, its title | `Check the machine: <name>` | planner |
| the log | title `Daemon log of <name>`; caption `The last 200 lines of run/daemon.log, which holds 34 MB in all.` / `The log is empty.`; note `The daemon writes a secret's value it knows as [secret], except as the plugins guide's "What masking cannot do" says, and its log can name a secret's variable or command. This view also hides runs of 64 or more hex digits, and SmithAgents keeps none of these lines.` | D42, install plan; note coordinator (S9) |
| accessible names | form's button `Check the machine of <name>`; Check again `Check the machine of <name> again`; Try again `Try again: <steps' title>`; Cancel `Cancel the copy to <name>`; Close `Close: <title>`; a check line `Fine: <text>` / `Warning: …` / `Blocker: …`; a step row `<label>: <pending/running/done/failed>[, <text>]` | planner |

The check's lines are Task 5's table. Every other sentence is `remote_failure_text(<name>, <destination>, error)` as the merged base has it (section 1's two tables).

### Files other builds change

Other branches change `crates/app/src/link.rs`, `shell.rs`, `shell_state.rs`, `app_root.rs`, `views/workspaces/*`, `crates/client/src/remote/*`, `tools/fake-ssh` and `tools/test-support/src/remote.rs`. Keep every edit there to what the task names; never reorder, rename or reformat what a task does not change. The root's run code lives in a child module of its own (`crates/app/src/app_root/runs.rs`, an `impl AppRoot` that sees its private fields), so that `app_root.rs` itself changes in a few small places.

### The full check and commits

- The last step of every task, from the worktree's root, in the foreground with the longest timeout you have: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. If it prints `GATE BUSY` (exit 75), run the very same command again, as often as it says so; never look for another check with `pgrep` and never wait by other means. Judge it by `cargo test exit 0`, the clippy, fmt and themegen exits of 0, and no test `smithagentsd` left; never by pass counts. There is no known flaky test on this base: a failing test is real until shown otherwise. Three unclean runs in a row: stop and report BLOCKED.
- One commit per task, in the style of `git log`, with a body that says what changed and why, ending with your session's co-author trailer. The committed tree is the checked tree.

## Review Focus

1. **A running daemon newer than this app, whose program file there is missing, unusable or older** (decision 90), or **one that does not answer** (B3): no kind of run stops the first; the second is stopped only after its own question. Pinned in Task 3 (`a_running_newer_daemon_is_never_stopped_whatever_its_file_says`, `a_daemon_that_does_not_answer_is_stopped_only_after_its_own_question`) and Task 8 (`a_newer_running_daemon_is_refused_before_anything_stops`, `a_daemon_that_does_not_answer_is_asked_about_again`).
2. **The open Workspace's link starting the old program in the middle of a run** (S1), whichever Workspace the run is for: held off from the start of the run to its end, the Workspace reopened, and never opened meanwhile. Pinned in Task 8 (`the_open_runtimes_link_is_held_off_for_the_whole_run`, `a_switch_during_a_run_never_opens_the_held_runtime`).
3. **A folder that is not SmithAgents' own** (S4, decisions 92 and 95): a `bin` of hidden files only, a file named `plugins`, a folder named `smithagentsd`, a folder whose listing fails, a leftover another run made, a stray file beside the daemon. Never removed; said by the form's check before Create; refused before a byte is copied, with the stray entries named; the library's own refusal shown word for word. Pinned in Task 1 (`a_bin_that_is_not_smithagents_own_is_never_touched`, `a_copy_that_fails_removes_only_what_it_made`, `a_first_install_removes_no_bin_old_it_did_not_move`), Task 6 (`a_folder_that_is_not_smithagents_own_is_said_before_create`) and Task 8 (`a_folder_that_is_not_smithagents_own_is_refused_before_a_byte_is_copied`).
4. **A run ended half way**: Cancel only during the copy, never during the start, and never claimed for a copy that had already ended; what every ending leaves, the start's included; the page closed, a quit. Pinned in Task 7 (`a_failed_start_says_what_the_run_left`) and Task 9 (`cancel_is_offered_during_the_copy_only_and_says_what_it_leaves`, `a_cancel_after_the_copy_ended_changes_nothing`, `quitting_during_a_run_ends_its_ssh_and_activates_nothing`).
5. **The app's or the client's log holding a runtime's name, a destination, a host, a folder, a machine's answer, a sentence, a daemon log's line, a token or a fingerprint** (S6). Pinned in Task 12 (`a_whole_run_logs_nothing_the_machine_or_the_owner_said`).

## Decisions made while planning

1. **The base.** Planned against `main` after both branches merged, which neither has today. Assumed of it, and checked by Task 1's first step: `remote_failure_text(runtime, destination, error)` takes the runtime's shown name and covers the install's variants (`CopyFailed`, `WrongBundle`, `DidNotStop`, `NoTar`, `NoBundle`, `BadBundle`, `NotWritable`, `NoRoom`, `ForeignBin`) with section 1's second table's words; `machine_kind_text` and `size_text` are in `workspace_vm.rs`; the tests' shared helpers are in `tools/test-support` and both the app's and the client's `tests/common` use them (the scan added the client's, S35); `Workspace::runtimes()` exists and the first is the one used ("one runtime per Workspace still"); `RuntimeMenuVm { edit, reason }`, `views::question::ask`, `ShellState::stop_link` and `crates/app/tests/vocabulary.rs` exist, and `crates/app/src` and `crates/client/src` pass it. Cost if wrong: the first step stops with the name that is missing.
2. **Thirteen tasks** (the coordinator ruled it, waiving the limit of twelve by one): the folder rule's residues first, then the tools script, then the library's question and its callback as one task, then the app.
3. **R1 to R6 are one commit in the client, first**, as the coordinator's inputs ask; it also gives the app's `remote_failure_text` the arm of the new variant `StrayInBin`, because that match is exhaustive and the gate builds the app. R1 and R2 are closed by "remove only what this run made" (no test of another run's folder can be right at the moment it is removed). The read-through's "not verified" folder whose listing fails is settled (a listing that fails is not SmithAgents' own); a `bin` that is a mount point is not tested (a test cannot mount), and by reading, with R2, nothing is removed there. The sentence agrees in number with the count (the coordinator ruled it, S2).
4. **R7 and R8 are Task 2, in the client and its two test tools** (the coordinator ruled the task, decision 97). The two fixed folders the daemon's finder searches (`/opt/homebrew/bin`, `/usr/local/bin`) reach the tools script as its two arguments, from one constant of the client, and `fake-ssh` gives the script its fake machine's folders of those names. Why (planner, found while applying the ruling): on the computer the gate runs on, `/opt/homebrew/bin` holds a real `codex`, so a test through `fake-ssh` would otherwise run it. Cost if wrong: one constant and one replacement in a test tool.
5. **S2 asks the daemon its health over a path of its own** (a `Connector` made for one question: HTTPS pinned to the lockfile's fingerprint where the runtime has HTTPS and the daemon listens, else a port-forward to its loopback port), not a protocol number in the lockfile, which would change the daemon. The run asks only when nothing else stops it at the check and a daemon runs. **A daemon that does not answer** (or answers no version), the coordinator ruled (B3): with `Unanswered::Refuse` a run that would stop it ends at the check with `RemoteError::DidNotAnswer`, and the page then asks a second question that says so; its yes runs the same kind with `Unanswered::Proceed`. An Install keeps `RunsWithoutProgram`. Cost if wrong: one parameter, one variant, one question.
6. **The mirror** (S2's second half): an Upgrade whose check finds this app's program file while the daemon running there answers older stops and starts it ("Copy the daemon" says "Already installed"); an Install there refuses with "older" and its hint. Cost if wrong: one rule in `run_install`.
7. **An Install never stops a daemon that runs** (`RemoteError::RunsWithoutProgram`, a new variant, not retried): its question does not say that anything stops. The check says so before Create (the coordinator ruled it, W5). Cost if wrong: one variant, one sentence and one check line.
8. **S8 in the library**: `Remote::check_machine` takes a `connected` callback, called when the first of its three calls answered, so "Connect over SSH" is done before the tools' call (up to 45 s) and the connection of its own (20 s) run. It is one task with the question (the coordinator ruled it): the same trait, the same implementers, the same test-support file. Cost: eleven call sites in the client's tests gain `&|| {}`.
9. **An Install asks too**, because "nothing is changed before a question" is a rule of this plan and the earlier design gave Install none; with HTTPS its question also says the daemon listens and keeps running (the coordinator ruled it, S8). **Create** keeps what it does today (save, open) and then asks Install's question; Cancel leaves the Workspace open as built (a daemon put there by hand keeps working with no run). Cost if wrong: one question to drop.
10. **"Upgrade…" is on the runtime's row** (D41: "with 'Upgrade…' on its row"; D3's second table: "Upgrade… on this runtime's row"), with Check the machine, Restart daemon…, Reinstall daemon… and Show daemon log (D45). An Upgrade where no daemon is installs (the install plan's decision 2); its question then reads Install's text when the last check of that runtime found no daemon (the coordinator ruled it, S5). Until the next plan's buttons, the banner of a link stopped on "not installed", "unusable" or "older" points at it (the coordinator ruled it, W4).
11. **"Try again" asks its question again**: the button names nothing that stops. Cost: one more click.
12. **S1 holds from the start of the run** (before its check, not only before the copy), because the run's events reach the page later than the runner acts. Every run that held a link reopens its Workspace, whatever its ending; a reopen closes the window's chat tabs as a switch does, and the question says so beforehand when the run will hold the open Workspace's link (the coordinator ruled it, W9). While held, the banner's headline is the note itself (S7, ruled). Cost: a run that failed at the check also reopens.
13. **S3 across processes**: a second app process (no lock on the app home) runs no install, upgrade, reinstall or restart, its items disabled under `RUNS_ELSEWHERE_TEXT` (the coordinator ruled it, S21); its own link can still meet the first process's run, which the guide's known gaps say. Two computers' apps on one machine and folder are not kept apart (nothing on that machine is a lock); the library's activation and copy refuse to nest folders (the install plan's fix m5), and after Task 1 neither removes what another run made.
14. **Cancel is a wrapper of the `Remote`** (`CancelCopy`, in the app) whose copy races a cancel signal: nothing but the copy can be ended, so no Cancel can land in the activation; a Cancel that comes after the copy ended changes nothing and is not said (the coordinator ruled it, W1). The library is not changed for it.
15. **Quitting drops the runner**, which stops and joins its thread: an `ssh` under way is killed with its process group, and what the machine then holds the next connect reads (Task 9 says it per step). Task 4 builds it; Task 9 tests it.
16. **Every ending says what it left** (S5), the five failures of "Start the daemon" with the coordinator's texts (W2). A start that copied and stopped nothing says only its sentence; an Upgrade's mirror restart whose start fails reads as such a start (the steps do not tell its stop apart). Cost if wrong: one more event from the library.
17. **The acceptance tool is not in this plan**: the earlier design does not ask for one (its "How it is tested" is `fake-ssh` and a real daemon over loopback), and the coordinator's real runs are outside the repository.
18. **The log view's promise**, read again (MUST): the library hides runs of 64 hex digits; the daemon masks values with known limits and can log a pointer's text; so the view promises what the app does and says the rest in its note (the coordinator's wording, S9). Its view is Task 11, with the failed start's way to it (the review's S12) and its lines reached by the keyboard.
19. **Built log lines that broke the log rule are changed** in Task 12 (the coordinator ruled the split, and B2 and W6): the link's "daemon link failed: …", "daemon link stopped: …" and "the daemon on the other machine was not reached: …" log the failure's text today, and `ShellState::set_status` logs a status's text; each logs a kind instead, `logged_remote_error` keeping the words two tests read ("cannot be used", "not answering"). The client's `Connector` logs a host on three lines, which Task 3 changes (it edits that file).
20. **One operation at a time** is the old rule (the install plan's decision 25), with its sentence; Create on another machine is disabled while one runs, because it asks Install's question: built and tested in Task 10 (the coordinator ruled the move, S12).
21. **The tests of the page live in a new binary** (`crates/app/tests/another_machine.rs`) with helpers of their own (`tests/common/page.rs`), written there rather than moved out of `app_root.rs`, which other branches edit. Its `name` helper reads an element's accessible name, not a `Label`'s value (S36).
22. **Only the runtime in use has a menu** (the first plan's decision 6): a runtime of `more_runtimes` gets no install items until the second plan gives every runtime its menu.
23. **S28**: a sentence that says "with Edit…" gains, when the runtime is the open Workspace's, a clause that its SSH fields change once another Workspace is open (D46; the coordinator ruled it).
24. **A stale lock file whose process number another folder's daemon took** (S29) is not in this plan (the coordinator ruled it): it goes into "The plan after this one" and the guide's known gaps.

---

### Task 1: The folder rule's last residues (R1 to R6), after the base is checked

Tests: the scripts' unit tests (`crates/client/src/remote/scripts.rs`, under every shell of `shells()`), `crates/client/src/remote/machine.rs`'s and `error.rs`'s, `crates/client/tests/install.rs`, and one sentence in `crates/app/tests/workspace_vm.rs`.

**Files:**
- Modify: `crates/client/src/remote/scripts.rs` (`ours!`, `copy_failed!`, `COPY_SCRIPT`, `ACTIVATE_SCRIPT`, `MACHINE_SCRIPT` and their docs; the tests' `BinHolds` and `a_bin_that_holds`), `crates/client/src/remote/machine.rs` (`Machine::bin_others`, `BinOthers`, `Machine::bin_refusal`, `parse_machine` and a reader of every value of a key, `BinFolder`'s docs), `crates/client/src/remote/install.rs` (`plan` stops with `bin_refusal`), `crates/client/src/remote/error.rs` (`StrayInBin`; its tests), `crates/client/src/remote/mod.rs` (exports `BinOthers`), `tools/test-support/src/remote.rs` (`machine_check`'s `Machine` gains `bin_others: None`), `crates/app/src/workspace_vm.rs` (`remote_failure_text`'s arm for `StrayInBin`, nothing else: the match is exhaustive)
- Modify, limited to the new field or variant: the `Machine { .. }` literals of `machine.rs`'s and `scripts.rs`'s tests (`bin_others: None` where the test is not about it); `a_bin_that_holds`'s expectation for `BinHolds::TheDaemonAndAnother` and `crates/client/tests/install.rs`'s `a_reinstall_never_touches_a_bin_that_is_not_smithagents_own`, which now read `StrayInBin { names: vec!["tool".into()], count: 1 }` where they read `ForeignBin`
- Test: as above

**Interfaces:**
- Consumes: the scripts' fragments as built (`ours!`, `daemon_name!`, `plugins_name!`, `copy_failed!`), the tests' `Machine` (`shells()`, `stand_in_program`, `place_stand_in`, `contents`).
- Produces:
  ```rust
  // machine.rs
  pub struct Machine { /* as built, plus */
      /// What `bin` holds that is not SmithAgents' own, read when `bin` is a real folder there
      /// that is not a link, can be listed and is not SmithAgents' own (`BinFolder::NotOurs`);
      /// None otherwise, or when the answer had no such lines.
      pub bin_others: Option<BinOthers>,
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct BinOthers {
      /// `bin/smithagentsd` is a plain file there, not a link.
      pub has_daemon: bool,
      /// Up to five entries that are not SmithAgents' own, in the order the shell listed them,
      /// each `text::line(name, 64)`, those with nothing left dropped: the other machine's words,
      /// shown in a sentence only and never logged.
      pub names: Vec<String>,
      /// How many such entries there are in all (digits alone; else the names' count).
      pub count: u64,
  }
  impl Machine {
      /// What a `bin` that is not SmithAgents' own stops a copy with: `StrayInBin` when it holds the
      /// daemon's program (decision 95: the owner removes the others there), else `ForeignBin`;
      /// None for any other `bin`.
      pub fn bin_refusal(&self) -> Option<RemoteError>;
  }

  // error.rs
  /// The daemon's own `bin` there also holds entries that are not SmithAgents' own: `names` (up to
  /// five, cleaned and cut) of `count` in all. Nothing is removed for the owner (decision 95). Not
  /// retried; the `Display` names none of them.
  #[error("the daemon's bin folder there holds entries that are not SmithAgents' own")]
  StrayInBin { names: Vec<String>, count: u64 },
  ```
- **The rules**, each in its script's doc:
  - **R1.** `copy_failed!` removes `bin.part` only, and only where this run made it (after a failed `tar`, or a failed `mv` of it to `bin.new`); after a failed `mkdir` of the home or of `bin.part` it removes nothing; it never removes `bin.new`.
  - **R2.** ACTIVATE removes `bin.old` at its end only when this run moved `bin` there (a first install, which had no `bin`, removes none).
  - **R3.** `ours!` tests kinds: `smithagentsd` is SmithAgents' own only as a plain file that is not a link, `plugins` only as a folder that is not a link; anything else under either name is not. It also lists the folder with `ls -A`, and a listing that fails (an ACL, a network share, where the mode says it can be listed) is not SmithAgents' own: the glob would read it as empty. No script holds `!`, `'` or `\` (`checked` refuses them).
  - **R4.** The tests hold hidden entries (below).
  - **R5.** The docs say what is so: `ours!`'s ("every script tests a folder it did not itself just make" holds after R1 and R2), COPY's (what a failed `mkdir`, `tar` or `mv` removes), and `BinFolder::Ours`'s and MACHINE's `bin=` (kinds, not names).
  - **R6** (decision 95). MACHINE prints, after `port_listening=` (its last key until now), when `bin=other` and `bin` is a real folder, not a link, that can be listed: `bin_daemon=1|0`, `bin_others=<count>`, then one `bin_other=<name>` per entry that is not SmithAgents' own, up to five; a name that holds a line break is counted and not printed, so no line it prints can be read as another key. `parse_machine` reads every `bin_other=` line (a reader of every value of a key beside `Keys::get`, which keeps the first), at most five kept, into `bin_others`. `plan` (so `install_stops` and `run_install`) stops the copy with `machine.bin_refusal()` where it stopped it with `ForeignBin`. Nothing is removed for the owner.
  - **A `bin` that is a mount point** is not tested (a test cannot make one): by reading, ACTIVATE's `mv` of it fails with its line (EBUSY) and, with R2, nothing is removed.
- The app's sentence for `StrayInBin` is "Names and texts"'s, its number the count's.

- [ ] **Step 1: Check the base.** In the worktree, each of these must hold; if one does not, stop and report which, changing nothing:
  ```sh
  git grep -n "pub fn remote_failure_text(runtime: &str, destination: &str, error: &RemoteError)" crates/app/src/workspace_vm.rs
  git grep -n "RemoteError::ForeignBin =>" crates/app/src/workspace_vm.rs
  git grep -n "pub fn machine_kind_text\|pub fn size_text" crates/app/src/workspace_vm.rs
  git grep -n "pub fn runtimes(&self) -> &\[RuntimeEntry\]" crates/app/src/workspaces.rs
  git grep -n "pub struct RuntimeMenuVm" crates/app/src/workspace_vm.rs
  git grep -n "pub(crate) fn ask(" crates/app/src/views/question.rs
  git grep -n "pub(crate) fn stop_link" crates/app/src/shell_state.rs
  git grep -n "smithagents_test_support" crates/app/tests/common/remote.rs crates/client/tests/common/mod.rs
  git grep -n "macro_rules! ours\|macro_rules! copy_failed" crates/client/src/remote/scripts.rs
  test -f crates/app/tests/vocabulary.rs && test -f tools/test-support/src/remote.rs
  git grep -n -i "this Workspace on\|Workspace's banner\|Workspace on another machine" crates/app/src crates/client/src   # expect no line
  ```

- [ ] **Step 2: Write the failing tests**
  ```rust
  // crates/client/src/remote/scripts.rs (tests): BinHolds gains, each run by
  // a_bin_that_is_not_smithagents_own_is_never_touched under every shell, with its assertions as
  // built (the machine reads NotOurs; COPY answers copied=0/not_ours=bin and makes no bin.new or
  // bin.part; ACTIVATE with a whole bin.new planted answers moved=0/not_ours=bin; every file, mode
  // and link target of bin stays the same; the daemon runs on with the same lockfile and launches):
  enum BinHolds { /* as built, plus */
      /// `.hidden` alone (R4): a bin of hidden files is never read as empty.
      OnlyHidden,
      /// The daemon's program, `plugins/` and `.DS_Store` (R4, R6).
      TheDaemonPluginsAndHidden,
      /// A file named `plugins`, and nothing else (R3).
      AFileNamedPlugins,
      /// A folder named `smithagentsd`, holding the daemon's program (R3).
      AFolderNamedTheDaemon,
      /// A link named `smithagentsd`, to the daemon's program elsewhere (R3).
      ALinkNamedTheDaemon,
      /// The daemon's program, and a link named `plugins` to a folder elsewhere (R3, R6).
      ALinkNamedPlugins,
      /// The daemon's program and six files of the owner's (R6: five names, and the count).
      TheDaemonAndSixOthers,
      /// The daemon's program and `plugins/`, with a stand-in `ls` that fails for this folder (R3).
      AnUnlistableBin,
  }
  // and what each makes install_stops(Reinstall) answer:
  //   TheDaemonAndAnother            [StrayInBin { names: vec!["tool".into()], count: 1 }]
  //   TheDaemonPluginsAndHidden      [StrayInBin { names: vec![".DS_Store".into()], count: 1 }]
  //   ALinkNamedPlugins              [StrayInBin { names: vec!["plugins".into()], count: 1 }]
  //   TheDaemonAndSixOthers          [StrayInBin { names: <five of the six>, count: 6 }]
  //   OtherFiles, ALink, OnlyHidden, AFileNamedPlugins, AFolderNamedTheDaemon,
  //   ALinkNamedTheDaemon, AnUnlistableBin   [ForeignBin]
  //   Nothing                        []

  #[test]
  fn a_copy_that_fails_removes_only_what_it_made() {
      // under every shell: (1) a stand-in `tar` that makes `bin.new/marked` (as another run would) and
      // exits 2: COPY answers copied=0 and failed=, `bin.part` is gone, `bin.new/marked` is still there;
      // (2) a stand-in `mkdir` that makes `bin.part/marked` and exits 1 when asked for `bin.part`:
      // copied=0, `bin.part/marked` is still there.
  }

  #[test]
  fn a_first_install_removes_no_bin_old_it_did_not_move() {
      // under every shell: no `bin`, a whole `bin.new`, and a stand-in `mv` that makes
      // `bin.old/owners-file` before it moves `bin.new` to `bin`: ACTIVATE answers moved=1, and
      // `bin.old/owners-file` is still there; with a `bin` there before, `bin.old` is removed as built.
  }

  #[test]
  fn the_machine_names_what_is_not_smithagents_own() {
      // MACHINE over TheDaemonAndSixOthers: bin=other, bin_daemon=1, bin_others=6, five bin_other= lines;
      // over a bin holding a file whose name holds a line break and `notes`: bin_others=2 and one
      // bin_other=notes line
  }

  // crates/client/src/remote/machine.rs (tests)
  #[test]
  fn the_stray_entries_are_read_cleaned_and_bounded() {
      // an answer with bin=other, bin_daemon=1, bin_others=7 and six bin_other= lines, one of 300
      // characters with an escape: bin_others == Some(BinOthers { has_daemon: true, names: <five, the
      // long one cut to 64 and its escape gone>, count: 7 }); bin_others=x: count is the names' count;
      // no bin_daemon line: None; bin=ours with the lines: None
      assert_eq!(machine.bin_refusal(), Some(RemoteError::StrayInBin { names, count: 7 }));
      // has_daemon false: Some(RemoteError::ForeignBin); bin Ours, Absent or None: None
  }

  // crates/client/src/remote/error.rs (tests): what_stops_an_install_logs_no_path_and_no_kind_of_machine
  // gains StrayInBin { names: vec!["logged-entry".into()], count: 1 }, whose Display holds no "logged-entry";
  // transient_failures_are_retried_and_the_owners_are_not gains it as not retried.

  // crates/client/tests/install.rs
  // a_reinstall_never_touches_a_bin_that_is_not_smithagents_own: (Copy, StrayInBin { names: vec!["tool".into()], count: 1 })
  // install_stops_names_every_stop_in_order: StrayInBin takes ForeignBin's place where bin_others holds the daemon

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn a_stray_entry_in_the_daemons_bin_is_named_and_left_for_the_owner() {
      let stray = |names: &[&str], count| RemoteError::StrayInBin { names: names.iter().map(|n| n.to_string()).collect(), count };
      let text = |e| remote_failure_text("build box", "dev@build.example", &e);
      assert_eq!(text(stray(&[".DS_Store"], 1)),
          "The daemon's bin folder on build box also holds \".DS_Store\", which is not SmithAgents' own. Remove it there, then try again.");
      assert_eq!(text(stray(&["a", "b"], 2)),
          "The daemon's bin folder on build box also holds \"a\" and \"b\", which are not SmithAgents' own. Remove them there, then try again.");
      assert_eq!(text(stray(&["a", "b", "c", "d", "e"], 7)),
          "The daemon's bin folder on build box also holds \"a\", \"b\", \"c\", \"d\", \"e\" and 2 more, which are not SmithAgents' own. Remove them there, then try again.");
      assert_eq!(text(stray(&[], 1)),
          "The daemon's bin folder on build box also holds 1 entry, which is not SmithAgents' own. Remove it there, then try again.");
      assert_eq!(text(stray(&[], 2)),
          "The daemon's bin folder on build box also holds 2 entries, which are not SmithAgents' own. Remove them there, then try again.");
  }
  ```
  Each new kind and test must fail without its rule: show it by undoing the rule once (the hidden half of `ours!`, a kind test, the `ls -A` test, R1's and R2's conditions) and record what failed in the report.

- [ ] **Step 3: Run them and see them fail** — `cargo test -p smithagents-client --lib scripts 2>&1 | tail -30`.

- [ ] **Step 4: Implement** as under Interfaces. What keeps running: a daemon put there by hand in a `bin` of its own is upgraded as before (`activates`, `after_a_crash_between_the_moves`, the end-to-end reinstall once `tool` is gone); an empty `bin` is installed over (`BinHolds::Nothing`); `CHECK_SCRIPT` and `START_SCRIPT` keep the texts their pins hold (`the_links_check_is_the_same_text`, `the_start_is_the_same_text`): only COPY, ACTIVATE and MACHINE change, and `ours!` is used by those three alone.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `fix(client): the folder rule tests kinds and hidden entries, removes only what a run made, and names what else is in the daemon's bin`.

---

### Task 2: The tools script writes nothing and looks where the daemon looks (R7, R8)

Tests: the scripts' unit tests (`crates/client/src/remote/scripts.rs`, under every shell of `shells()`), `tools/fake-ssh`'s own tests, `crates/client/tests/remote.rs` (through `fake-ssh`).

**Files:**
- Modify: `crates/client/src/remote/scripts.rs` (`TOOLS_SCRIPT` and its doc; a fragment `finder_path!` with the comment that names the finder; the tests' tools stand-in, which records the environment it was run with), `crates/client/src/remote/ops.rs` (`SshRemote::check_machine` gives `TOOLS_SCRIPT` the two fixed folders; `FINDER_FIXED_DIRS`), `crates/client/src/remote/mod.rs` (exports `FINDER_FIXED_DIRS`), `tools/fake-ssh/src/main.rs` (gives the fake machine's folders for the two fixed ones), `tools/test-support/src/remote.rs` (`FakeSsh` makes those two folders in its scratch folder and says where: `FakeSsh::fixed_dir`)
- Test: as above

**Interfaces:**
- Consumes: Task 1's scripts; the daemon's finder as built (`CommandFinder::default` and `default_dirs` in `crates/plugin-host/src/commands.rs`), read, not changed.
- Produces:
  ```rust
  // ops.rs
  /// The two fixed folders the daemon's own finder searches after the login `PATH` and mise's
  /// shims (`CommandFinder::default`), which the tools script is given as its two arguments.
  pub const FINDER_FIXED_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

  // tools/test-support/src/remote.rs
  impl FakeSsh {
      /// The fake machine's folder that `fake-ssh` gives the tools script in the place of
      /// `FINDER_FIXED_DIRS[i]`: `<scratch>/fixed-<i>`, made empty.
      pub fn fixed_dir(&self, i: usize) -> PathBuf;
  }
  ```
- **R7.** Every `--version` the script runs is given `MISE_DISABLE_UPDATE_WARNING=1`, `MISE_STATE_DIR=/dev/null/mise` and `CODEX_HOME=/dev/null/codex`, and `agy`'s also `AGY_CLI_DISABLE_AUTO_UPDATE=true`, as built (decision 97: measured, all four then print their version, exit 0 and write nothing; `MISE_OFFLINE`, `MISE_QUIET` and `MISE_NO_CONFIG` do not do it). The doc says so, and "It writes nothing" becomes true of the programs it runs.
- **R8.** `mise`, `claude`, `agy` and `codex` are found as the daemon there will find them, in its order: the login shell's `PATH`; mise's shims folder, `<data dir>/shims`, the data folder being `MISE_DATA_DIR`, else `$XDG_DATA_HOME/mise`, else `$HOME/.local/share/mise` (an empty variable read as unset); the script's two arguments (`FINDER_FIXED_DIRS`); `$HOME/.local/bin`; a folder that is not an absolute path is left out. `git` stays the login `PATH`'s. Each `--version` runs with `PATH` set to the list it was found in. The order is written once, in `finder_path!`'s doc, which names `CommandFinder::default` in `crates/plugin-host/src/commands.rs`; a test pins the list the script builds.
- `fake-ssh` replaces, in the command it runs, each argument word `'/opt/homebrew/bin'` and `'/usr/local/bin'` (as the client's `quote` writes them) by the fake machine's folder (`$FAKE_SSH_DIR/fixed-0`, `…/fixed-1`), and nothing else; so no test searches this computer's own.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/client/src/remote/scripts.rs (tests), under every shell
  #[test]
  fn a_version_request_writes_nothing_and_calls_nobody() {
      // the five stand-ins record their environment (`env > <name>.env`); after TOOLS_SCRIPT, for each of
      // mise, claude, agy and codex: MISE_DISABLE_UPDATE_WARNING=1, MISE_STATE_DIR=/dev/null/mise and
      // CODEX_HOME=/dev/null/codex are in it, and AGY_CLI_DISABLE_AUTO_UPDATE=true only in agy's
  }

  #[test]
  fn the_tools_are_found_where_the_daemon_there_finds_them() {
      // a stand-in `claude` alone in each place in turn, the others nowhere: `<home>/.local/share/mise/shims`;
      // `$MISE_DATA_DIR/shims`; `$XDG_DATA_HOME/mise/shims`; the first and the second argument's folder;
      // `<home>/.local/bin`: found there (its path), its version read with PATH the searched list.
      // One on the login PATH and one in the shims: the login PATH's. A `git` in the shims folder only: not found.
      // MISE_DATA_DIR set but empty: the default shims folder.
  }

  #[test]
  fn the_tools_places_are_the_finders_in_its_order() {
      // finder_path! run alone, HOME=/path/to/home, login PATH "/a:/b", arguments /x and /y, then printing
      // the list it built, one folder a line:
      // ["/a", "/b", "/path/to/home/.local/share/mise/shims", "/x", "/y", "/path/to/home/.local/bin"];
      // with MISE_DATA_DIR=/m: "/m/shims" in the third place; with XDG_DATA_HOME=/d: "/d/mise/shims";
      // a login PATH entry "rel": left out
  }

  // tools/fake-ssh (tests)
  #[test]
  fn the_fixed_folders_are_the_fake_machines() {
      // a command "sh -c 'printf %s \"$1\" \"$2\"' sh '/opt/homebrew/bin' '/usr/local/bin'" prints the two
      // fake folders; a command holding "/usr/local/bin" elsewhere than as a quoted argument word is run as it is
  }

  // crates/client/tests/remote.rs
  #[tokio::test]
  async fn the_check_finds_a_tool_only_the_daemon_would_find() {
      // FakeRemote; a stand-in `codex` in fake.ssh().fixed_dir(0) only: check_machine's tools hold codex with
      // that path; nothing outside the fake machine was searched (`calls()` hold the two arguments as sent)
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --lib tools 2>&1 | tail -30`.

- [ ] **Step 3: Implement**, as under Interfaces; the stand-ins of test-support's `FakeRemote` (`with_tools`, `stand_in_tool`) answer as before. What keeps running: the tools' lines and their bounds (`the_machine_and_tools_scripts_read_the_same_in_every_shell`, `a_program_that_never_answers_its_version_costs_five_seconds`); `the_machine_check_changes_nothing_there`; the support crate's refusal of a real tool on the fake machine's `PATH` (the install plan's decision 27).

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `fix(client): the tools' check writes nothing and finds each program where the daemon there will`.

---

### Task 3: The library asks a running daemon what it is before anything stops it, and the check says when SSH got through

Tests: `crates/client/tests/install.rs` (scripted), `crates/client/tests/connect.rs` and `crates/client/tests/remote.rs` (the real daemon over `fake-ssh`), `crates/client/tests/install_secrets.rs`, `crates/client/src/remote/error.rs`'s tests, `crates/app/tests/workspace_vm.rs` (pure).

**Files:**
- Modify: `crates/client/src/remote/ops.rs` (`Remote::ask_running`; `Remote::check_machine` takes `connected`; `SshRemote`'s of both), `crates/client/src/remote/connect.rs` (`Connector::ask`; `ForwardReason::logged`; the three log lines that name a host: "the relay uses HTTPS", "HTTPS cannot be used: …" and "the relay uses the SSH port-forward" log the port and `ForwardReason::logged`, never `host`), `crates/client/src/remote/install.rs` (`Unanswered`; the question and its rules; `connected`), `crates/client/src/remote/error.rs` (`RunsWithoutProgram`, `DidNotAnswer`; its two tests), `crates/client/src/remote/mod.rs` (exports `Unanswered`), `tools/test-support/src/remote.rs` (`Asked::AskRunning`, `ScriptedRemote::answer_running`, `ScriptedRemote::check_machine` calls `connected` before an `Ok` answer, `ScriptedRemote::hold`), `crates/app/src/workspace_vm.rs` (`remote_failure_text`'s two arms, nothing else)
- Modify, each limited to what is said: the test impls of `Remote` gain `ask_running` and the new `check_machine` (`OverCounting` in `crates/client/tests/install.rs` and `GatedChecks` in `crates/client/tests/connect.rs` delegate to their inner remote; `FailingChecks` in `crates/app/tests/link.rs`: `unreachable!("no check passes")`); every direct call `remote.check_machine()` in `crates/client/tests/{remote,connect,install,install_secrets}.rs` becomes `check_machine(&|| {})`; the client's test helper `run` (`crates/client/tests/install.rs`) and `install_secrets.rs` pass `Unanswered::Refuse`; in `crates/client/tests/install.rs` the `asked()` sequences of `the_right_daemon_is_not_copied_again`, `an_install_on_an_older_daemon_asks_for_the_upgrade` (its Upgrade), `an_upgrade_whose_copy_fails_leaves_the_old_daemon_running` and `a_restart_stops_then_starts` gain `Asked::AskRunning` right after `Asked::CheckMachine` where their check found a daemon running; an end-to-end test whose run finds a daemon running gains the question's calls in what `fake-ssh` recorded (`scripts_run` names a port-forward `forward`), nothing else of it
- Test: as above

**Interfaces:**
- Consumes: Task 1's `Machine::bin_refusal` (through `plan`), Task 2's `TOOLS_SCRIPT`; `Connector::{start, open_path, client_for, disconnect}`, `Client::health_within`, `DaemonVersion::is_version`, `version_order`.
- Produces:
  ```rust
  // ops.rs, in trait Remote
  /// What the daemon the lockfile `info` names says it is: one health request (5 s) over a path
  /// of its own, HTTPS pinned to `info`'s fingerprint where this runtime has HTTPS and the
  /// daemon listens, else an SSH port-forward to its loopback port. Its version and protocol,
  /// whatever they are. Err: it could not be reached, another pid answered, or no version
  /// (`NotAnswering { in_a_row: 1 }`), or SSH's own failure. Changes nothing there; nothing of
  /// it is kept or logged.
  fn ask_running<'a>(&'a self, info: &'a DaemonInfo) -> BoxFuture<'a, Result<DaemonVersion, RemoteError>>;
  // SshRemote: a Connector of its own over `SshRemote::new(self.config.clone())`, dropped after.
  /// As built; `connected` is called once, when the first call (MACHINE_SCRIPT) answered and was
  /// read, before the tools' call and the connection of its own. Never called when that call fails.
  fn check_machine<'a>(&'a self, connected: &'a (dyn Fn() + Send + Sync))
      -> BoxFuture<'a, Result<MachineCheck, RemoteError>>;

  // connect.rs
  impl Connector {
      /// Steps 4 to 6 of a connect for the daemon `info` names, without refusing another
      /// version: its version and protocol. Afterwards the relay carries nothing and no daemon is
      /// known (as `disconnect` leaves it).
      pub async fn ask(&mut self, info: &DaemonInfo) -> Result<DaemonVersion, RemoteError>;
  }
  impl ForwardReason {
      /// What a log says of it: "always", "no HTTPS", "proxied", "unreachable", "impostor".
      pub fn logged(&self) -> &'static str;
  }

  // install.rs
  /// What a run does with a daemon that runs there and did not answer its question, when the
  /// run would stop it (B3).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Unanswered {
      /// It ends at the check with `DidNotAnswer`: the owner is asked again first.
      Refuse,
      /// It goes on: the owner said yes to a question that said it did not answer.
      Proceed,
  }
  pub async fn run_install(remote: &dyn Remote, kind: InstallKind, bundles: &BundleRoots,
      expected: &DaemonVersion, unanswered: Unanswered,
      events: &(dyn Fn(InstallEvent) + Send + Sync)) -> Result<DaemonInfo, (Step, RemoteError)>;

  // error.rs
  /// An install found a daemon running whose program file there is missing or cannot be used:
  /// an install stops no daemon. Not retried.
  #[error("a daemon runs there whose program is missing or cannot be used")]
  RunsWithoutProgram,
  /// A daemon runs there and did not answer what it is, and the run would have stopped it. Not retried.
  #[error("the daemon there did not answer")]
  DidNotAnswer,

  // tools/test-support/src/remote.rs
  pub enum Asked { /* as built, plus */ AskRunning }
  impl ScriptedRemote {
      /// The questions to a running daemon from now on: these in turn, then the last again. With
      /// none given it answers this build's version (`DaemonVersion::this_build()`): a test that
      /// does not care sees the run it saw before this question existed.
      pub fn answer_running(&self, answers: Vec<Result<DaemonVersion, RemoteError>>);
      /// Until the returned function is called, every later call of `what`'s kind (any port for a
      /// Forward) waits, then answers as queued. It waits by awaiting, never by blocking a thread,
      /// so a runtime that is dropped meanwhile ends it. A held check of the machine waits after
      /// `connected` was called; a held copy after its first half's progress was told.
      pub fn hold(&self, what: Asked) -> impl FnOnce() + Send + 'static;
  }
  ```
- `run_install`: `Running(Ssh)`; on `connected`: `Done(Ssh, None)`, `Running(Check)` (a `Remote` that never calls it, a test's, is told both when its check returns, as built). Then, when `plan` does not stop the run and `check.check.running` is `Some(info)`, the run asks `remote.ask_running(&info)` before `Done(Check)` is told; with `asked` the answer when it is `Ok`:
  1. `asked` newer than `expected` (`version_order`): fails at `Check` with `Newer { running: asked, needed: expected }`, every kind.
  2. Install, and the copy is needed (the file is missing or unusable): `Older { running: asked, .. }` when `asked` is older, else `RunsWithoutProgram` (also when the daemon did not answer).
  3. Install, the file is this app's, `asked` older: `Older { running: asked, .. }`.
  4. Upgrade, the file is this app's, `asked` older: the "Start the daemon" step stops the daemon (`Remote::stop`) and then starts it (`Remote::start`), as a restart does.
  5. The daemon did not answer, and the run would stop it (an Upgrade or a Reinstall that activates, a Restart): with `Unanswered::Refuse` it fails at `Check` with `DidNotAnswer`; with `Proceed` it goes on.
  6. Otherwise the run goes on as built.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/client/tests/install.rs
  #[tokio::test]
  async fn a_running_newer_daemon_is_never_stopped_whatever_its_file_says() {
      // A daemon runs (info(4242)) and answers newer() when asked.
      let cases = [
          (DaemonFound::Missing, [Install, Upgrade, Reinstall].as_slice()),
          (DaemonFound::Unusable, [Install, Upgrade, Reinstall].as_slice()),
          (DaemonFound::Found(older()), [Upgrade, Reinstall].as_slice()),
          (DaemonFound::Found(this()), [Install, Upgrade, Reinstall, Restart].as_slice()),
      ];
      for (daemon, kinds) in cases {
          for &kind in kinds {
              let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
              remote.answer_running(vec![Ok(newer())]);
              let (answer, events) = run(&*remote, kind, &bundles).await;
              assert_eq!(answer, Err((Check, RemoteError::Newer { running: newer(), needed: this() })), "{daemon:?} {kind:?}");
              assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning], "{daemon:?} {kind:?}");
              assert_told_in_order(&events, kind);
          }
      }
  }

  #[tokio::test]
  async fn an_older_program_beside_this_apps_file_is_restarted_by_an_upgrade_and_refused_by_an_install() {
      let check = machine_check(DaemonFound::Found(this()), Some(info(4242)));
      let remote = remote_with(check.clone());
      remote.answer_running(vec![Ok(older())]);
      let (answer, events) = run(&*remote, Upgrade, &bundles).await;
      assert_eq!(answer.unwrap().pid, 6161);
      assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning, Asked::Stop, Asked::Start]);
      assert!(steps(&events).contains(&Done(Copy, StepNote::AlreadyInstalled)));
      let remote = remote_with(check);
      remote.answer_running(vec![Ok(older())]);
      let (answer, _) = run(&*remote, Install, &bundles).await;
      assert_eq!(answer, Err((Check, RemoteError::Older { running: older(), needed: this() })));
      assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
  }

  #[tokio::test]
  async fn an_install_never_stops_a_daemon_that_runs() {
      for daemon in [DaemonFound::Missing, DaemonFound::Unusable] {
          for answer in [Ok(this()), Err(RemoteError::NotAnswering { in_a_row: 1 })] {
              let remote = remote_with(machine_check(daemon.clone(), Some(info(4242))));
              remote.answer_running(vec![answer.clone()]);
              let (ran, _) = run(&*remote, Install, &bundles).await;
              assert_eq!(ran, Err((Check, RemoteError::RunsWithoutProgram)), "{daemon:?} {answer:?}");
              assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
          }
      }
  }

  #[tokio::test]
  async fn a_daemon_that_does_not_answer_is_stopped_only_after_its_own_question() {
      let silent = || Err(RemoteError::NotAnswering { in_a_row: 1 });
      // Reinstall over a missing file, a daemon running and silent:
      let remote = remote_with(machine_check(DaemonFound::Missing, Some(info(4242))));
      remote.answer_running(vec![silent()]);
      let (ran, _) = run_with(&*remote, Reinstall, &bundles, Unanswered::Refuse).await;
      assert_eq!(ran, Err((Check, RemoteError::DidNotAnswer)));
      assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning]);
      let remote = remote_with(machine_check(DaemonFound::Missing, Some(info(4242))));
      remote.answer_running(vec![silent()]);
      let (ran, _) = run_with(&*remote, Reinstall, &bundles, Unanswered::Proceed).await;
      assert_eq!(ran.unwrap().pid, 5151);
      assert_eq!(remote.asked(), [Asked::CheckMachine, Asked::AskRunning, Asked::Copy, Asked::Activate]);
      // A Restart: Refuse ends at the check; Proceed asks Stop, Start. An Upgrade whose file is this
      // app's and whose daemon is silent stops nothing (a start only): it goes on with Refuse too.
  }

  #[tokio::test]
  async fn nothing_is_asked_when_nothing_runs_or_the_check_stops_the_run() {
      // machine_check(Missing, None), Install: asked [CheckMachine, Copy, Activate];
      // machine_check(Found(newer()), Some(info(4242))), Upgrade: Err((Check, Newer { running: newer(), .. })), asked [CheckMachine];
      // a ForeignBin stop (machine.bin = Some(BinFolder::NotOurs), bin_others None), Reinstall, a daemon running:
      // Err((Copy, ForeignBin)), asked [CheckMachine]
  }

  #[tokio::test]
  async fn ssh_is_done_once_the_machine_answered() {
      let remote = remote_with(machine_check(DaemonFound::Missing, None));
      let release = remote.hold(Asked::CheckMachine);
      let events = Arc::new(Mutex::new(Vec::new()));
      let run = tokio::spawn(/* run_install(Install) on that Arc'd remote, telling `events` */);
      // until events holds Running(Check): then
      assert_eq!(steps(&events.lock().unwrap()), [Running(Ssh), Done(Ssh, StepNote::None), Running(Check)]);
      release();
      assert!(run.await.unwrap().is_ok());
  }

  // crates/client/tests/remote.rs
  #[tokio::test]
  async fn the_machine_check_says_when_ssh_got_through() {
      let fake = FakeRemote::new();
      let remote = SshRemote::new(fake.config(None));
      let calls_then = Mutex::new(None);
      remote.check_machine(&|| *calls_then.lock().unwrap() = Some(fake.ssh().calls().len())).await.unwrap();
      assert_eq!(*calls_then.lock().unwrap(), Some(1), "told after the machine's call, before the tools'");
      fake.ssh().fail(255, "ssh: connect to host build.example port 22: Connection refused");
      let told = AtomicBool::new(false);
      assert!(remote.check_machine(&|| told.store(true, SeqCst)).await.is_err());
      assert!(!told.load(SeqCst));
  }

  // crates/client/tests/connect.rs (FakeRemote, this daemon started there as the existing tests start it)
  #[tokio::test]
  async fn a_running_daemon_is_asked_what_it_is_over_a_path_of_its_own() {
      // with https_on(0) and the address 127.0.0.1 (pinned HTTPS), then with no HTTPS (the port-forward):
      assert_eq!(remote.ask_running(&info).await, Ok(DaemonVersion::this_build()));
      // the daemon runs on with the same lockfile; no `ssh -N` call is left running (fake.ssh());
      let other = DaemonInfo { pid: info.pid + 1, ..info.clone() };
      assert_eq!(remote.ask_running(&other).await, Err(RemoteError::NotAnswering { in_a_row: 1 }));
  }

  // crates/client/tests/install_secrets.rs: the texts searched gain everything a run that asks
  // told and logged, and `fake-ssh`'s recorded calls of the question; neither the token nor the
  // fingerprint is in any of them (the test's own assertions, unchanged).

  // crates/client/src/remote/error.rs (tests): what_stops_an_install_logs_no_path_and_no_kind_of_machine
  // and transient_failures_are_retried_and_the_owners_are_not gain RunsWithoutProgram and DidNotAnswer
  // (not retried; their Display holds no name).

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn an_install_that_finds_a_daemon_running_says_how_to_replace_it() {
      assert_eq!(remote_failure_text("build box", "dev@build.example", &RemoteError::RunsWithoutProgram),
          "A SmithAgents daemon is running on build box, but its program there is missing or cannot be used. Reinstall daemon… replaces it, after asking.");
      assert_eq!(remote_failure_text("build box", "dev@build.example", &RemoteError::DidNotAnswer),
          "The daemon on build box did not answer, so its version is not known.");
  }
  ```
  (`run_with` is the test file's `run` with its `Unanswered` given; `run` passes `Refuse`.)

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test install running 2>&1 | tail -20`.

- [ ] **Step 3: Implement** as under Interfaces: `Connector::ask` reuses `open_path` and `client_for` and the pid and `is_version` tests of `health`, without `this_apps`; in `SshRemote::ask_running` a relay that cannot start answers `NotAnswering { in_a_row: 1 }`. `run_install` asks once; nothing of the answer is logged. What keeps running: the link's own connect (`CHECK_SCRIPT`, `Connector::connect`) is not touched but for its log lines, so a runtime whose daemon was put there by hand connects as before (`an_ssh_link_connects_through_the_relay_and_says_the_path`); every run that finds no daemon running asks nothing more (`an_install_runs_its_four_steps_in_order`); the order every install test asserts (`assert_told_in_order`), and the check's three calls and their limits.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `fix(client): a run asks a running daemon what it is before anything stops it, and the check says when SSH got through`.

---

### Task 4: The runner and the seams the page uses

Tests: `crates/app/tests/remote_runner.rs` (new; plain tests), `crates/app/tests/workspaces.rs` (pure). Every existing app test passes with `no_remote`.

**Files:**
- Create: `crates/app/src/remote_runner.rs`, `crates/app/tests/remote_runner.rs`
- Modify: `crates/app/src/lib.rs` (module; `DAEMONS_DIR_ENV`; `remote_options`; `open_main_window` passes it), `crates/app/src/app_root.rs` (`RemoteOptions` and `RemoteFactory`; `AppRootOptions::remote`; `AppRoot::remote`; the root owns one `RemoteRunner`, started as it is built, dropped by `shut_down`), `crates/app/src/workspaces.rs` (`SshRuntime::same_place_and_folder`), `crates/app/src/link.rs` (`logged_remote_error`, beside `logged_client_error`), `crates/app/tests/common/root.rs` (`no_remote`, `scripted_remote`, `daemons_with_bundle`)
- Modify, limited to adding `remote: no_remote(<that test's scratch folder>)`: every `AppRootOptions { .. }` in `crates/app/tests/app_root.rs` and `crates/app/tests/start_page_log.rs`
- Test: `crates/app/tests/remote_runner.rs`, `crates/app/tests/workspaces.rs`

**Interfaces:**
- Consumes: `BundleRoots::for_app`, `SshRemote::new`, `SshRuntime::remote_config`, `AppConfig::{app_home, daemon_bin, ssh_program}`; Tasks 1 and 3's `RemoteError` variants.
- Produces:
  ```rust
  // remote_runner.rs
  /// A tokio runtime on a thread of its own for the page's operations over SSH. Dropping it
  /// cancels what still runs (an `ssh` it started is killed with its process group), then stops
  /// and joins its thread.
  pub struct RemoteRunner { /* .. */ }
  impl RemoteRunner {
      /// Panics, as the link's thread does, when the system cannot start a thread or a runtime.
      pub fn start() -> RemoteRunner;
      /// Runs `work` there; the answer, or None when the runner went first or the work panicked
      /// (so a run's end is always seen). The future is awaited on GPUI's foreground (it needs no
      /// tokio runtime to be polled).
      pub fn run<T: Send + 'static>(&self, work: BoxFuture<'static, T>) -> impl Future<Output = Option<T>> + 'static;
  }

  // app_root.rs
  /// Builds the Remote of a runtime on another machine (or of the New form's values).
  pub type RemoteFactory = Box<dyn Fn(&SshRuntime) -> Arc<dyn Remote>>;
  pub struct RemoteOptions { pub remotes: RemoteFactory, pub bundles: BundleRoots }
  pub struct AppRootOptions { /* as built, plus */ pub remote: RemoteOptions }
  impl AppRoot {
      /// How the root reaches another machine.
      pub fn remote(&self) -> &RemoteOptions;
  }

  // lib.rs
  pub const DAEMONS_DIR_ENV: &str = "SMITHAGENTS_DAEMONS_DIR";
  /// `remotes`: `SshRemote::new(ssh.remote_config(&app.ssh_program))`; `bundles`:
  /// `BundleRoots::for_app(&app.app_home, <daemon_bin canonicalised, as given when that fails>,
  /// daemons_dir_env)` (S14: a link to the daemon names the folder it is in). `run` passes
  /// `std::env::var_os(DAEMONS_DIR_ENV)`; nothing else reads it.
  pub fn remote_options(app: &AppConfig, daemons_dir_env: Option<OsString>) -> RemoteOptions;

  // workspaces.rs
  impl SshRuntime {
      /// The same destination, SSH port and folder as typed: one daemon's place (D11 compares the same).
      pub fn same_place_and_folder(&self, other: &SshRuntime) -> bool;
  }

  // link.rs
  /// A failure on the way to another machine as the app's log gives it: one fixed text per
  /// variant, never a field (ssh's last line can name a user and a host, an entry's name or a
  /// version a machine's own words): its `Display` where that holds no field ("the daemon there
  /// cannot be used", "the daemon is not answering", …), "ssh failed", "the SSH port-forward
  /// failed", "the answer could not be read", "the daemon there is older", "the daemon there is newer".
  pub fn logged_remote_error(error: &RemoteError) -> &'static str;

  // tests/common/root.rs
  /// A factory whose Remote answers every call SshMissing and runs nothing (its check of the
  /// machine never calls `connected`); bundles: `own` None, `daemons_dir` <scratch>/daemons.
  pub fn no_remote(scratch: &Path) -> RemoteOptions;
  /// A factory giving `remote` for every runtime, recording the runtimes it was asked for; bundles
  /// `daemons_with_bundle(scratch)`. (A test names this alias `common::root::Asked` and
  /// test-support's enum `common::remote::Asked`, each by its path.)
  pub fn scripted_remote(scratch: &Path, remote: Arc<ScriptedRemote>) -> (RemoteOptions, Asked<SshRuntime>);
  /// <scratch>/daemons with a `linux-x86_64` bundle: a stand-in `smithagentsd` of 4 bytes and an
  /// empty `plugins/` (what `machine_check` reports needs it).
  pub fn daemons_with_bundle(scratch: &Path) -> BundleRoots;
  ```

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/remote_runner.rs
  #[test]
  fn a_works_answer_comes_back() {
      let runner = RemoteRunner::start();
      assert_eq!(futures::executor::block_on(runner.run(Box::pin(async { 7 }))), Some(7));
  }

  #[test]
  fn a_work_that_panics_answers_none() {
      let runner = RemoteRunner::start();
      assert_eq!(futures::executor::block_on(runner.run(Box::pin(async { panic!("boom") }))), None::<u8>);
      assert_eq!(futures::executor::block_on(runner.run(Box::pin(async { 7 }))), Some(7), "it runs on");
  }

  #[test]
  fn dropping_the_runner_ends_what_runs() {
      // work: a future that never ends, holding a guard whose Drop sets a flag
      let runner = RemoteRunner::start();
      let answer = runner.run(work);
      drop(runner);
      assert!(dropped.load(SeqCst), "its thread was joined: the guard went before drop returned");
      assert_eq!(futures::executor::block_on(answer), None);
  }

  #[test]
  fn a_remote_error_is_logged_by_its_kind_alone() {
      // every variant, those with text built with "dev@logged-host.example: Permission denied (publickey).",
      // entry names "logged-entry" and paths under /path/to/logged-folder:
      for error in every_variant() {
          let logged = logged_remote_error(&error);
          assert!(!logged.contains("logged-"), "{logged}");
          assert!(!logged.is_empty());
      }
      assert!(logged_remote_error(&RemoteError::Unusable).contains("cannot be used"));
      assert!(logged_remote_error(&RemoteError::NotAnswering { in_a_row: 3 }).contains("not answering"));
  }

  #[test]
  fn the_bundles_name_the_folder_the_daemon_is_in() {
      // <scratch>/real/smithagentsd, and <scratch>/bin/smithagentsd a symbolic link to it
      let options = remote_options(&app_with_daemon_bin(scratch.join("bin/smithagentsd")), None);
      assert_eq!(options.bundles.own.unwrap().folder, scratch.join("real").canonicalize().unwrap());
      assert_eq!(options.bundles.daemons_dir, app_home.join("daemons"));
      assert_eq!(remote_options(&app, Some("/path/to/daemons".into())).bundles.daemons_dir, PathBuf::from("/path/to/daemons"));
  }

  // crates/app/tests/workspaces.rs
  #[test]
  fn one_place_and_folder_is_the_destination_port_and_folder_as_typed() {
      let a = SshRuntime::new(Destination::parse("dev@build.example").unwrap());
      assert!(a.same_place_and_folder(&SshRuntime { https_port: 7444, data_path: DataPathChoice::PortForward, ..a.clone() }));
      assert!(!a.same_place_and_folder(&SshRuntime { port: Some(2222), ..a.clone() }));
      assert!(!a.same_place_and_folder(&SshRuntime { home: RemoteHome::parse("~/other").unwrap(), ..a.clone() }));
      assert!(!a.same_place_and_folder(&SshRuntime::new(Destination::parse("dev@gpu.example").unwrap())));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test remote_runner 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. What keeps running: every test of `crates/app/tests/app_root.rs` and `start_page_log.rs`, unchanged but for the field.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a runner for the page's operations over SSH, and the seams it is built from`.

---

### Task 5: What "Check the machine" says (pure)

Tests: `crates/app/tests/check_vm.rs` (new, pure).

**Files:**
- Create: `crates/app/src/check_vm.rs`, `crates/app/tests/check_vm.rs`
- Modify: `crates/app/src/lib.rs` (module)

**Interfaces:**
- Consumes: Tasks 1 to 3's `MachineCheck`, `Machine`, `Machine::bin_refusal`, `BinFolder`, `BinOthers`, `Tool`, `ToolFound`, `install_stops`, `InstallKind`; `remote_failure_text`, `machine_kind_text`, `size_text`; `SshRuntime`, `DataPathChoice`.
- Produces:
  ```rust
  // check_vm.rs (pure: no GPUI)
  /// What is checked: the New form's values (`name` the runtime's shown name: the runtime name
  /// typed, else the destination), or a listed runtime on another machine.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum CheckTarget {
      New { name: String, runtime: SshRuntime },
      Listed { workspace: WorkspaceId, runtime: RuntimeId },
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Severity { Fine, Warning, Blocker }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CheckLineVm { pub severity: Severity, pub text: String }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CheckSectionVm { pub title: &'static str, pub lines: Vec<CheckLineVm> }
  /// While it runs: whether SSH got through, and since when (GPUI's clock); then its sections.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum CheckState { Running { connected: bool, since: Instant }, Done(Vec<CheckSectionVm>) }
  pub const CHECK_LABEL: &str = "Check the machine";
  pub const CHECK_AGAIN_LABEL: &str = "Check again";
  pub const SSH_STEP: &str = "Connect over SSH";
  pub const SSH_SECTION: &str = "SSH";
  pub const MACHINE_SECTION: &str = "The machine";
  pub const TOOLS_SECTION: &str = "Tools";
  pub const SMITHAGENTS_SECTION: &str = "SmithAgents there";
  pub const ONE_OPERATION_TEXT: &str = "Wait for the steps under way to end.";
  /// " To change its SSH fields, open another Workspace first." (S28)
  pub const EDIT_ON_OPEN_TEXT: &str;
  /// What the check says, `name` the runtime's shown name, `ssh` its values as typed, `open`
  /// whether it is the open Workspace's runtime (S28: a "with Edit…" sentence gains EDIT_ON_OPEN_TEXT).
  pub fn check_sections(name: &str, ssh: &SshRuntime, open: bool, result: &Result<MachineCheck, RemoteError>,
                        bundles: &BundleRoots, expected: &DaemonVersion) -> Vec<CheckSectionVm>;
  /// The Warning lines' texts, which the steps show (Task 7).
  pub fn check_warnings(name: &str, ssh: &SshRuntime, open: bool, check: &MachineCheck,
                        bundles: &BundleRoots, expected: &DaemonVersion) -> Vec<String>;
  /// "Check the machine"'s done text: machine_kind_text, then " · <tool> <version>" for each tool
  /// found with a version, in Tool::ALL's order.
  pub fn machine_text(check: &MachineCheck) -> String;
  /// The running line: SSH_STEP or CHECK_LABEL, then " · " and the time passed.
  pub fn check_running_text(connected: bool, since: Instant, now: Instant) -> String;
  pub fn check_title(name: &str) -> String;                   // "Check the machine: build box"
  pub fn check_button_label(name: &str) -> String;            // "Check the machine of build box"
  pub fn check_again_label(name: &str) -> String;             // "Check the machine of build box again"
  pub fn line_label(line: &CheckLineVm) -> String;            // "Fine: …", "Warning: …", "Blocker: …"
  /// "12 s" under a minute, "1 min 5 s" from it (whole seconds, rounded down).
  pub fn elapsed_text(passed: Duration) -> String;
  pub fn own_connection_text(destination: &str, error: &RemoteError) -> String;
  pub fn git_missing_text(name: &str) -> String;
  pub fn no_agent_program_text(name: &str) -> String;
  /// None when none or all three agent programs are missing.
  pub fn missing_programs_text(name: &str, missing: &[Tool]) -> Option<String>;
  /// " Upgrade… on this runtime's row replaces it, after asking." (D3's second table)
  pub const UPGRADE_HINT: &str;
  ```
- **The lines**, by section, in this order. A Blocker is a line whose error is in `install_stops(check, InstallKind::Install, ..)`, or SSH's own failure, or the daemon running beside a missing or unusable file (W5). `<home>` is `ssh.home` as typed, never the machine's `home`; a line with nothing read is left out but the "not checked" line of a Linux machine without a usable `timeout`. The logout lines are the planner's rewording of the install plan's for the MUST item on `KillExcludeUsers` and `KillOnlyUsers` (accepted by the coordinator, S10).

| Section | When | Severity | Text |
| --- | --- | --- | --- |
| SSH | the first call passed | Fine | `<destination> answers over SSH: its host key is known on this computer, and your key is accepted without a prompt.` |
| SSH | `SshMissing`, `SshFailed`, `SshTimedOut` | Blocker | `remote_failure_text(name, destination, error)`; then the list ends with the Fine line `Nothing else could be checked until SSH gets through.` |
| SSH | `NoCheck`, `BadAnswer` | Blocker | its `remote_failure_text`; then the Fine line `Nothing else could be checked.` |
| SSH | its own connection passed | Fine | `A connection of its own, as the SSH port-forward makes, signs in without a prompt too.` |
| SSH | it failed | Blocker when the runtime always uses the port-forward, else Warning | `A connection of its own to <destination>, as the SSH port-forward makes, did not sign in: <ssh's last line, or "no answer in time">. Check that "ssh -o ControlMaster=no -o ControlPath=none <destination> true" works in a terminal without asking anything.` |
| The machine | a bundle found / none needed | Fine | `<OS> <arch>. This app has a daemon for it.` / `<OS> <arch>.` |
| The machine | `NoBundle`, `BadBundle` | Blocker | its sentence |
| The machine | always | Fine | `A POSIX sh runs there; your login shell is <login shell>.` (without the clause when there is none) |
| The machine | the folder exists and can be written / does not exist and can be made | Fine | `<home> can be written.` / `<home> does not exist yet, and can be made.` |
| The machine | `NotWritable` | Blocker (Warning when no copy is needed) | its sentence (and `EDIT_ON_OPEN_TEXT` when `open`) |
| The machine | `writable` None | Warning | `Whether <home> can be written could not be checked.` |
| The machine | `bin` is not SmithAgents' own (S4, decisions 92 and 95) | Blocker (Warning when no copy is needed) | the sentence of `machine.bin_refusal()`: `StrayInBin`'s, naming the entries, when `bin` holds the daemon's program; else `ForeignBin`'s (and `EDIT_ON_OPEN_TEXT` when `open`) |
| The machine | free: 1 GB or more / under / `NoRoom` | Fine / Warning / Blocker | `<size> free there.` / `Only <size> free there; agents' worktrees need room.` / its sentence (decision 89's rounding) |
| The machine | tar / `NoTar` | Fine / Blocker (Warning when no copy is needed) | `tar is there.` / its sentence |
| The machine | logind does not end a user's processes (`b false`) | Fine | `This machine does not end a user's processes at logout: the daemon started inside the SSH session is still running after that session ends.` |
| The machine | it is set to, the user lingers, the user manager answers | Fine | `This machine is set to end users' processes at logout. Lingering is on, so SmithAgents starts the daemon outside the SSH session where "systemd-run --user" works there, and it keeps running after the session ends. SmithAgents does not read whether that setting leaves your user out.` |
| The machine | it is set to, the user lingers, the user manager does not answer | Warning | `This machine is set to end users' processes at logout, and your user's service manager does not answer over SSH there, so the daemon is started inside the SSH session and may stop when that session closes. The next connect starts it again. SmithAgents does not read whether that setting leaves your user out.` |
| The machine | it is set to, the user does not linger (or that was not read) | Warning | `This machine is set to end users' processes at logout, so the daemon may stop when the SSH session that started it closes; the next connect starts it again. To keep it running, run "loginctl enable-linger" there once, as that user: on most machines it needs no administrator; where it is refused, an administrator has to run it. From the next start, SmithAgents then starts the daemon outside the SSH session where "systemd-run --user" works there. SmithAgents never runs it and never changes that setting itself. SmithAgents does not read whether that setting leaves your user out.` |
| The machine | Linux, `usable_timeout` false | Fine | `Whether this machine ends a user's processes at logout was not checked: it has no "timeout" that takes "-k". Without one, SmithAgents starts the daemon inside the SSH session, so where the machine ends a user's processes at logout, the daemon stops when that session closes.` |
| Tools | found with a version | Fine | `<tool> <version>`; an agent program's ends ` · sign-in not checked` |
| Tools | found, no version | Warning | `<tool> is there, but did not say its version within 5 seconds.` (an agent program's adds ` It is used anyway.`) |
| Tools | git missing | Warning | `git is not installed on <name>, so agents there can work only in plain folders until it is installed.` |
| Tools | mise, or one agent program, missing | Fine | `<tool>: not found.` |
| Tools | none of the three agent programs | Warning | `No agent program is installed on <name>, so agents cannot run there yet. Install Claude Code, agy or Codex on that machine, and sign in there. SmithAgents never signs in for you.` |
| Tools | one or two of them missing | Fine | `Not found on <name>: <the missing, in Tool's order, joined by ", ">. Agents there can use <the found, joined by " and "> only until they are installed.` |
| Tools | the tools' call failed | Warning | `The tools there could not be checked: <remote_failure_text>` |
| SmithAgents there | missing / this version / unusable, nothing running | Fine / Fine / Warning | `No SmithAgents daemon in <home> yet; an install puts one there.` / `This app's daemon (<version>, protocol <n>) is installed there.` (`… is installed there, and running.`) / Unusable's sentence and ` Reinstall daemon… replaces it, after asking.` |
| SmithAgents there | missing or unusable, and a daemon running (W5) | Blocker | `RunsWithoutProgram`'s sentence |
| SmithAgents there | older | Blocker | Older's sentence, ` An install stops here;` and `UPGRADE_HINT` |
| SmithAgents there | newer | Blocker | Newer's sentence |
| SmithAgents there | HTTPS, the port read (S10 of the review) | Fine / Fine / Warning | not listening: `Port <port> is free there.`; the running daemon's lockfile names that port: `Port <port> is this runtime's daemon's.`; else listening: PortInUse's sentence (and `EDIT_ON_OPEN_TEXT` when `open`) |

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/check_vm.rs (`ssh()` is dev@build.example's defaults; `bundles` a linux-x86_64 bundle of 48 MB)
  #[test]
  fn a_good_machine_reads_fine() {
      let sections = check_sections("build box", &ssh(), false, &Ok(machine_check(DaemonFound::Missing, None)), &bundles, &this());
      assert_eq!(sections.iter().map(|s| s.title).collect::<Vec<_>>(), [SSH_SECTION, MACHINE_SECTION, TOOLS_SECTION, SMITHAGENTS_SECTION]);
      assert!(sections.iter().flat_map(|s| &s.lines).all(|l| l.severity == Severity::Fine));
      assert_eq!(sections[0].lines[0].text, "dev@build.example answers over SSH: its host key is known on this computer, and your key is accepted without a prompt.");
      assert_eq!(machine_text(&machine_check(DaemonFound::Missing, None)), "Linux x86_64 · git 2.43.0 · Claude Code 2.1.332");
  }

  #[test]
  fn what_stops_an_install_is_a_blocker_and_nothing_else_is() {
      // tar false, no bundle, 50 MB free: tar and bundle Blockers with their sentences, the free line the
      // Warning "Only 50 MB free there; agents' worktrees need room."; a 48 MB bundle and 120 MB free: the
      // NoRoom Blocker, remote_failure_text's sentence for it (decision 89's rounding); git missing a Warning;
      // mise missing the Fine "mise: not found."; Found(this) with tar false: the tar line a Warning;
      // Err(NoCheck): one Blocker, its sentence, then "Nothing else could be checked."
  }

  #[test]
  fn a_folder_that_is_not_smithagents_own_is_a_blocker_and_its_strays_are_named() {
      let mut check = machine_check(DaemonFound::Missing, None);
      check.machine.bin = Some(BinFolder::NotOurs);
      let line = find_line(&check_sections("build box", &ssh(), false, &Ok(check.clone()), &bundles, &this()), MACHINE_SECTION, "bin folder");
      assert_eq!(line, CheckLineVm { severity: Severity::Blocker, text:
          "The daemon's folder on build box has a bin folder that is not SmithAgents' own, so the daemon cannot be put there. Choose another folder with Edit….".into() });
      // open: the same text and " To change its SSH fields, open another Workspace first."
      check.machine.bin_others = Some(BinOthers { has_daemon: true, names: vec![".DS_Store".into()], count: 1 });
      // the line is now StrayInBin's: "The daemon's bin folder on build box also holds \".DS_Store\", which is not SmithAgents' own. Remove it there, then try again."
      // with this app's daemon there (no copy needed): the same text, a Warning
  }

  #[test]
  fn a_daemon_running_beside_a_missing_program_is_said_before_create() {
      // machine_check(Missing, Some(info)) and machine_check(Unusable, Some(info)): the SmithAgents there line is the Blocker
      // "A SmithAgents daemon is running on build box, but its program there is missing or cannot be used. Reinstall daemon… replaces it, after asking."
  }

  #[test]
  fn an_ssh_failure_says_why_and_nothing_else_is_checked() {
      // Err(SshFailed { "Host key verification failed." }): one SSH Blocker, the sentence with
      // "Run \"ssh dev@build.example\" once in a terminal to accept that machine's host key.", then
      // "Nothing else could be checked until SSH gets through."; three sections fewer
  }

  #[test]
  fn the_programs_lines_name_all_three() {
      // none found: the no_agent_program_text Warning; Claude Code only:
      // "Not found on build box: agy, Codex. Agents there can use Claude Code only until they are installed."
      // and "Claude Code 2.1.332 · sign-in not checked"
  }

  #[test]
  fn the_logout_lines_say_no_more_than_was_read() {
      // (Some(true), Some(false), _): the Warning holding "loginctl enable-linger", "on most machines it needs
      // no administrator" and "SmithAgents does not read whether that setting leaves your user out.", and
      // neither "needs root" nor "needs an administrator"; (Some(true), Some(true), Some(true)): Fine;
      // (Some(true), Some(true), Some(false)): Warning; (Some(false), ..): Fine; (None, ..) with a usable
      // timeout: no line; Linux with usable_timeout false: the "was not checked" Fine; macOS so: no line
  }

  #[test]
  fn the_port_is_this_runtimes_daemons_only_when_its_lockfile_says_so() {
      // port_listening Some(true), the running daemon's tls port 7443: Fine "Port 7443 is this runtime's daemon's.";
      // Some(true) and no daemon running: the Warning "Port 7443 is already in use on build box. Choose another HTTPS port for this runtime.";
      // Some(false): "Port 7443 is free there."; the port-forward: no port line
  }

  #[test]
  fn an_older_daemon_points_at_upgrade_on_its_row() {
      // Found(older()): Blocker ending " An install stops here; Upgrade… on this runtime's row replaces it, after asking."
      // Unusable, nothing running: the Warning ending " Reinstall daemon… replaces it, after asking."
  }

  #[test]
  fn the_time_and_the_names_read_as_said() {
      assert_eq!(elapsed_text(Duration::from_millis(12_900)), "12 s");
      assert_eq!(elapsed_text(Duration::from_secs(65)), "1 min 5 s");
      let t = Instant::now();
      assert_eq!(check_running_text(false, t, t + Duration::from_secs(3)), "Connect over SSH · 3 s");
      assert_eq!(check_running_text(true, t, t + Duration::from_secs(9)), "Check the machine · 9 s");
      assert_eq!(line_label(&CheckLineVm { severity: Severity::Warning, text: "x".into() }), "Warning: x");
      assert_eq!(check_button_label("build box"), "Check the machine of build box");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test check_vm 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. Nothing in `check_vm.rs` logs. What keeps running: no built code changes (a new module).

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): what checking a runtime's machine says, line by line`.

---

### Task 6: "Check the machine" from the New form and a runtime's row

Tests: headless (`crates/app/tests/another_machine.rs`, new), pure (`crates/app/tests/workspace_vm.rs`).

**Files:**
- Create: `crates/app/src/views/workspaces/check.rs` (the list's view), `crates/app/src/app_root/runs.rs` (the root's operations: `run_check` here, the runs in later tasks), `crates/app/tests/another_machine.rs`, `crates/app/tests/common/page.rs` (`click`, `press`, `frame`, `fill`, `label` (what a `Label` reads), `name` (an element's accessible name, `ElementSnapshot::label`), `drawn`, `has_focus`, `menu_lines`, `choose_in_menu`, `open_runtime_menu`, `dialog_open`, `open_id`, `shell_state`, `current_shell`, `banner_text`, `until`, and `open_with(cx, home, list: Value, remote: RemoteOptions, shells: ShellFactory, list_read_only: bool) -> (WindowHandle<Root>, Entity<AppRoot>)`; written new, after `app_root.rs`'s private ones of the same names)
- Modify: `crates/app/src/workspace_vm.rs` (`RuntimeMenuVm::daemon`), `crates/app/src/views/workspaces/mod.rs` (`PageEvent::Check`, `PageEvent::ClosePanel`; the page's panel and its busy state; the runtime menu's item; ids), `crates/app/src/views/workspaces/form.rs` (the button and the list, built as part of the runtime's group of fields, which "Add runtime…" will reuse; cleared on any change of a field; the busy line), `crates/app/src/app_root.rs` (`mod runs;`; the one operation), `crates/app/tests/common/mod.rs` (`pub mod page;`)
- Modify, limited to what is said: `crates/app/tests/workspace_vm.rs`'s helpers that build a `RuntimeMenuVm` (`in_use` sets `daemon` from its runtime's place; `runtime_menu` takes it as a third argument, `true` only for build box's in `the_workspace_menu_and_the_runtime_menu`); `crates/app/tests/app_root.rs`'s `at_the_apps_window_size_the_page_shows_the_focused_field_and_the_first_refusal`, whose list of Tab stops gains `CHECK_BUTTON_ID` before `CREATE_ID`, both ways (B1)

**Interfaces:**
- Consumes: Task 4's `RemoteRunner`, `RemoteOptions`, `logged_remote_error`; Task 5's `CheckTarget`, `CheckState`, `check_sections`, the labels and names; `form.rs`'s `place`.
- Produces:
  ```rust
  // workspace_vm.rs
  pub struct RuntimeMenuVm { pub edit: bool, pub reason: Option<&'static str>,
      /// The install over SSH's items (a runtime on another machine): they show after a separator.
      pub daemon: bool }

  // views/workspaces/mod.rs
  pub enum PageEvent { /* as built, plus */
      /// The New form's `Check the machine` (its fields checked as Create's), a row's, or `Check again`.
      Check(CheckTarget),
      /// A panel's `Close`: its operation has ended.
      ClosePanel,
  }
  /// What the page disables while an operation runs, the Workspaces whose runtime a run holds
  /// (Task 8), and whether this app process may run anything that changes a machine (Task 8).
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct Busy { pub running: bool, pub held: Vec<WorkspaceId>, pub runs_elsewhere: bool }
  impl WorkspacesPage {
      pub fn set_busy(&mut self, busy: Busy, cx: &mut Context<Self>);
      /// The New form's list (no-op without a New form).
      pub fn show_form_check(&mut self, state: CheckState, cx: &mut Context<Self>);
      /// A row's check, in the page's panel, above the cards; it takes the place of another panel.
      pub fn show_check(&mut self, target: CheckTarget, title: String, state: CheckState, cx: &mut Context<Self>);
      pub fn close_panel(&mut self, cx: &mut Context<Self>);
      /// A line above the cards: why the last operation was refused; it goes with the next list.
      pub fn operation_failed(&mut self, text: String, cx: &mut Context<Self>);
  }
  pub const CHECK_ID: &str = "workspace-check";               // the list, in the form or the panel
  pub const CHECK_BUTTON_ID: &str = "workspace-form-check";
  pub const CHECK_AGAIN_ID: &str = "workspace-check-again";
  pub const CHECK_TITLE_ID: &str = "workspace-check-title";
  pub const CHECK_RUNNING_ID: &str = "workspace-check-running";
  pub const PANEL_CLOSE_ID: &str = "workspace-panel-close";
  pub const FORM_BUSY_ID: &str = "workspace-form-busy";
  pub const OPERATION_ERROR_ID: &str = "workspace-operation-error";
  /// Line `line` of section `section` (both from 0): "workspace-check-<section>-<line>".
  pub fn check_line_id(section: usize, line: usize) -> ElementId;

  // app_root/runs.rs
  impl AppRoot {
      /// Runs "Check the machine" for `target` on the runner and shows it (in the New form, or in the
      /// page's panel for a listed runtime), updating it as SSH gets through and each second of
      /// GPUI's clock. Refused, nothing asked: another operation runs (ONE_OPERATION_TEXT); the
      /// runtime is not a listed runtime on another machine. Allowed in an app process without the
      /// app home's lock. It records, per listed runtime, whether this check found no daemon there
      /// (Task 8's questions read it).
      pub fn run_check(&mut self, target: CheckTarget, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String>;
  }
  ```
- The form, with "Another machine, over SSH": `Check the machine` beside `Create Workspace`, after `Cancel` and before `Create Workspace` in the Tab order (B1), its accessible name `check_button_label(<runtime name typed, else the destination>)`; pressed, the fields are checked as Create's (a refusal under its field, nothing asked), then the list shows under the fields (`CHECK_RUNNING_ID` while it runs); any change of a field clears it. A listed runtime on another machine has `Check the machine` in its menu, enabled on the open Workspace too, after a separator below `Edit…`; it shows the panel: `check_title`, the list, `Check again` and `Close` (`Close` only once it has ended). While any operation runs: the form's `Check the machine` is disabled with `ONE_OPERATION_TEXT` under the buttons (`FORM_BUSY_ID`); in a runtime's menu that line stands after the separator, above the install items, which are disabled under it (S33); `Check again` is disabled. The root logs `workspace`, `runtime` and a fixed text only.
- What keeps running: a runtime on this computer has no new item (`a_workspace_on_the_page_has_its_runtimes_rows_and_two_menus`); the Tab stops of the page without a form (`the_keyboard_goes_through_a_card_open_then_its_menu_then_its_runtimes`); the form's order and refusals (`a_new_workspace_whose_runtime_is_another_machine_is_saved_then_opened`, `the_form_refuses_under_each_field_and_sends_nothing`).

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/another_machine.rs (Studio's runtime: "build box" at dev@build.example, ~/.smithagents)
  #[gpui_kit::test]
  fn the_new_form_checks_the_machine_only_when_asked(cx: &mut TestAppContext) {
      // New Workspace, Another machine, typing a destination: scripted.asked() is empty.
      // An invalid destination, then Check the machine: its refusal under the field, nothing asked.
      // "dev@build.example", Check: one CheckMachine asked; the list under the fields;
      assert_eq!(name(cx, window, check_line_id(0, 0)), "Fine: dev@build.example answers over SSH: its host key is known on this computer, and your key is accepted without a prompt.");
      // a field changed: the list is gone (not drawn); nothing more asked.
  }

  #[gpui_kit::test]
  fn a_runtimes_row_checks_its_machine_and_create_is_never_stopped(cx: &mut TestAppContext) {
      // Studio's runtime menu begins with these (later tasks add items after them):
      assert!(menu_lines(cx, window).starts_with(&["Edit…".to_owned(), "Check the machine".to_owned()]));
      // choosing it: the panel titled "Check the machine: build box", its lines; Close takes it away.
      // The New form's check answering a Blocker (no tar): Create Workspace still saves the Workspace.
  }

  #[gpui_kit::test]
  fn one_operation_runs_at_a_time_and_says_how_long(cx: &mut TestAppContext) {
      let release = scripted.hold(Asked::CheckMachine);
      // a row's Check the machine: CHECK_RUNNING_ID reads "Check the machine · 0 s" once SSH got through
      // (the hold comes after `connected`); cx.executor().advance_clock(Duration::from_secs(3)): "Check the machine · 3 s";
      // the form's button and the row's items are disabled, FORM_BUSY_ID reads "Wait for the steps under way to end.",
      let refused = cx.update_window(window.into(), |_, window, cx| {
          root.update(cx, |root, cx| root.run_check(target.clone(), window, cx))
      }).unwrap();
      assert_eq!(refused, Err(ONE_OPERATION_TEXT.into()));
      assert_eq!(scripted.times(Asked::CheckMachine), 1);
      release();
      // the list shows; the items are enabled again.
  }

  #[gpui_kit::test]
  fn a_folder_that_is_not_smithagents_own_is_said_before_create(cx: &mut TestAppContext) {
      // the check answers machine.bin = Some(BinFolder::NotOurs): a line of the form's list is named
      // "Blocker: The daemon's folder on build box has a bin folder that is not SmithAgents' own, so the daemon cannot be put there. Choose another folder with Edit…."
  }

  #[gpui_kit::test]
  fn the_check_is_reached_and_read_by_the_keyboard(cx: &mut TestAppContext) {
      // Tab from the address field reaches CANCEL_FORM_ID, then CHECK_BUTTON_ID, named "Check the machine of dev@build.example",
      // then CREATE_ID; Enter on the button runs it; each line's name begins "Fine: ", "Warning: " or "Blocker: ";
      // the runtime's menu: Enter on its button, Down to "Check the machine", Enter: the panel; Tab reaches Check again, then Close.
  }

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn only_a_runtime_on_another_machine_has_the_daemons_items() {
      // workspace_rows: build box's runtime menu daemon: true; a runtime on this computer: false; a kept one: no menu
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test another_machine 2>&1 | tail -20`.

- [ ] **Step 3: The list's view, the form's button, the menu's item, the panel, `run_check`, the busy state**, as under Interfaces. Results reach GPUI through a channel a foreground task drains, as the link's actions do; a GPUI timer notifies the page each second while a check runs, and every time shown is read from `cx.background_executor().now()`.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): check a runtime's machine from the New form and from its row`.

---

### Task 7: The questions, the steps and their endings (pure)

Tests: `crates/app/tests/install_vm.rs` (new, pure).

**Files:**
- Create: `crates/app/src/install_vm.rs`, `crates/app/tests/install_vm.rs`
- Modify: `crates/app/src/lib.rs` (module)

**Interfaces:**
- Consumes: `InstallKind`, `InstallEvent`, `Step`, `StepNote`, `RemoteError`, `PathInUse`, `ForwardReason`, `DaemonInfo`; Task 5's `machine_text`, `check_warnings`, `elapsed_text`, `UPGRADE_HINT`, `EDIT_ON_OPEN_TEXT`; `remote_failure_text`, `size_text`.
- Produces:
  ```rust
  // install_vm.rs (pure)
  pub const COPY_STEP: &str = "Copy the daemon";
  pub const START_STEP: &str = "Start the daemon";
  pub const CONNECT_STEP: &str = "Connect";
  pub const UPGRADE_LABEL: &str = "Upgrade…";
  pub const RESTART_LABEL: &str = "Restart daemon…";
  pub const REINSTALL_LABEL: &str = "Reinstall daemon…";
  pub const TRY_AGAIN_LABEL: &str = "Try again";
  pub const CLOSE_LABEL: &str = "Close";
  pub const CANCELLED_TEXT: &str = "Cancelled.";
  pub const RUNS_ELSEWHERE_TEXT: &str = "SmithAgents is already open on this computer. Install, upgrade, reinstall and restart in the window opened first.";
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum StepState { Pending, Running { text: Option<String>, since: Instant }, Done(Option<String>), Failed(String) }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct StepRowVm { pub label: &'static str, pub state: StepState }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct StepsVm { pub title: String, pub rows: Vec<StepRowVm>, pub warnings: Vec<String>,
      pub note: Option<String>, pub ending: Option<String>, pub try_again: bool,
      /// Offered while "Copy the daemon" runs, never else.
      pub cancel: bool, pub ended: bool }
  /// What the steps' texts need: the runtime's shown name and values, whether it is the open
  /// Workspace's (S28), the bundles, the version.
  #[derive(Debug, Clone)]
  pub struct StepsContext { pub name: String, pub ssh: SshRuntime, pub open: bool, pub bundles: BundleRoots, pub expected: DaemonVersion }
  /// How the reconnected runtime stands, for the "Connect" row; `Left` when the shell it
  /// followed went (a switch, S20).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ConnectState { Waiting(Option<String>), Connected(Option<PathInUse>), Stopped(String), Left }
  /// What a question says beyond its kind.
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct QuestionContext {
      /// The run before ended with DidNotAnswer (B3): the second question.
      pub unanswered: bool,
      /// The run will hold the open Workspace's link: that Workspace's shown name (W9).
      pub holds_open: Option<String>,
      /// The last check of this runtime found no daemon there (S5).
      pub none_there: bool,
  }
  /// `kind`'s steps (`InstallKind::steps`), then "Connect" when `connect`; all pending.
  pub fn steps_vm(kind: InstallKind, name: &str, connect: bool) -> StepsVm;
  pub fn steps_title(kind: InstallKind, name: &str) -> String;
  impl StepsVm {
      /// One event; Check's done text is machine_text and its warnings join `warnings`; Progress is
      /// "31 of 48 MB"; a Failed step's text is `step_failure_text`; `cancel` follows Copy.
      pub fn apply(&mut self, context: &StepsContext, event: &InstallEvent, now: Instant);
      /// The run's end: `ended`; `try_again` for an Err but DidNotAnswer (whose second question the
      /// root asks); `ending` per "Names and texts", the start's by W2; with `cancelled` and an
      /// `Err((Step::Copy, _))` the Copy row reads CANCELLED_TEXT and the ending is the cancel's (W1).
      pub fn end(&mut self, context: &StepsContext, kind: InstallKind,
                 result: &Result<DaemonInfo, (Step, RemoteError)>, cancelled: bool);
      pub fn connect(&mut self, state: ConnectState, now: Instant);
      /// Once, after an install whose check found Claude Code.
      pub fn finished_install(&mut self, destination: &str, claude_found: bool);
      /// Row `n`'s text at `now`: its state's text, and while it runs " · <time passed>".
      pub fn row_text(&self, n: usize, now: Instant) -> String;
      /// "<label>: pending|running|done|failed[, <row_text>]".
      pub fn row_label(&self, n: usize, now: Instant) -> String;
  }
  /// remote_failure_text, then for DidNotStop the S11 sentence, for Older UPGRADE_HINT, and for a
  /// "with Edit…" sentence on the open runtime EDIT_ON_OPEN_TEXT.
  pub fn step_failure_text(context: &StepsContext, error: &RemoteError) -> String;
  pub fn connect_step_text(path: Option<&PathInUse>) -> String;
  pub fn copy_progress_text(done: u64, total: u64) -> String;   // "31 of 48 MB"
  /// title, text, confirm button: "Names and texts", with S5, S8, B3 and W9 by `context`.
  pub fn confirm_texts(kind: InstallKind, name: &str, ssh: &SshRuntime, context: &QuestionContext)
      -> (String, String, &'static str);
  /// The open runtime's banner headline while a run holds its link.
  pub fn held_text(title: &str) -> String;
  pub fn install_sign_in_note(destination: &str) -> String;
  pub fn try_again_label(title: &str) -> String;     // "Try again: Installing on build box"
  pub fn cancel_copy_label(name: &str) -> String;    // "Cancel the copy to build box"
  pub fn close_label(title: &str) -> String;         // "Close: Installing on build box"
  ```

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/install_vm.rs
  #[test]
  fn the_steps_say_what_they_did() {
      let t = Instant::now();
      let mut vm = steps_vm(InstallKind::Install, "build box", true);
      assert_eq!(vm.title, "Installing on build box");
      assert_eq!(vm.rows.iter().map(|r| r.label).collect::<Vec<_>>(),
                 ["Connect over SSH", "Check the machine", "Copy the daemon", "Start the daemon", "Connect"]);
      vm.apply(&context, &Done(Step::Check, StepNote::Machine(Box::new(check))), t);
      assert_eq!(vm.rows[1].state, StepState::Done(Some("Linux x86_64 · git 2.43.0 · Claude Code 2.1.332".into())));
      vm.apply(&context, &Running(Step::Copy), t);
      assert!(vm.cancel);
      vm.apply(&context, &Progress { done: 31_000_000, total: 48_000_000 }, t);
      assert_eq!(vm.row_text(2, t + Duration::from_secs(12)), "31 of 48 MB · 12 s");
      assert_eq!(vm.row_label(2, t + Duration::from_secs(12)), "Copy the daemon: running, 31 of 48 MB · 12 s");
      vm.apply(&context, &Done(Step::Copy, StepNote::Copied { bytes: 48_000_000 }), t);
      assert!(!vm.cancel);
      assert_eq!(vm.rows[2].state, StepState::Done(Some("48 MB".into())));
      vm.connect(ConnectState::Connected(Some(PathInUse::PortForward(ForwardReason::Unreachable { host: "build.example".into(), port: 7443 }))), t);
      assert_eq!(vm.rows[4].state, StepState::Done(Some("SSH port-forward: port 7443 cannot be reached from this computer".into())));
      assert_eq!(steps_vm(InstallKind::Restart, "build box", false).rows.len(), 3);
      // ConnectState::Left: the row reads "Not followed: another Workspace was opened."
  }

  #[test]
  fn the_questions_read_as_the_designs_and_the_rulings_say() {
      let ssh = SshRuntime::new(Destination::parse("dev@build.example").unwrap());
      let none = QuestionContext::default();
      assert_eq!(confirm_texts(InstallKind::Upgrade, "build box", &ssh, &none), (
          "Upgrade the daemon on build box?".into(),
          "The daemon there stops while it is replaced. Agents working on build box are cut off mid-turn and show as dead until they get their next message.".into(),
          "Upgrade"));
      assert_eq!(confirm_texts(InstallKind::Install, "build box", &ssh, &none), (
          "Install the daemon on build box?".into(),
          "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, unless this app's is there already, and starts it there. It listens on port 7443 on every address there and keeps running after this app quits.".into(),
          "Install"));
      // the port-forward: Install's text without the second sentence
      // S5: Upgrade with none_there: Upgrade's title and button, Install's text
      let silent = QuestionContext { unanswered: true, ..none.clone() };
      assert_eq!(confirm_texts(InstallKind::Reinstall, "build box", &ssh, &silent).1,
          "The daemon on build box did not answer, so its version is not known. The daemon there stops while it is replaced. Agents working on build box are cut off mid-turn and show as dead until they get their next message.");
      let held = QuestionContext { holds_open: Some("Studio".into()), ..none };
      assert!(confirm_texts(InstallKind::Restart, "build box", &ssh, &held).1.ends_with(
          " This window's chat tabs of Studio close, and this app connects to the daemon there again when the steps end."));
  }

  #[test]
  fn a_failed_step_says_why_and_what_the_run_left() {
      // Failed(Copy, NoTar) then end(.., Err((Copy, NoTar)), false): row 2 Failed("tar is not installed on build box. SmithAgents needs it to copy the daemon."),
      // ending "Nothing was changed on build box.", try_again; the same ending for StrayInBin, ForeignBin, RunsWithoutProgram and DidNotAnswer (no try_again for this one);
      // Failed(Copy, CopyFailed { "the folder bin there is not a SmithAgents daemon's, and was left as it is" }):
      // row 2 "Copying the daemon to build box failed: the folder bin there is not a SmithAgents daemon's, and was left as it is",
      // ending "Nothing was stopped or replaced on build box. A part of the copy may be left in the daemon's folder there; the next copy removes it.";
      // Failed(Check, Older { .. }): its sentence and " Upgrade… on this runtime's row replaces it, after asking.";
      // context.open and Failed(Copy, ForeignBin): its sentence and " To change its SSH fields, open another Workspace first."
  }

  #[test]
  fn a_failed_start_says_what_the_run_left() {
      // Upgrade with Copied, Failed(Start, DidNotStop): row "The daemon on build box did not stop. To stop it by hand on that machine, see \"Switching and quitting\" in the Workspaces guide.",
      // ending "Nothing was replaced on build box: the daemon there did not stop, and still runs.";
      // Upgrade with Copied, Failed(Start, CopyFailed { .. }): "The new daemon could not be put in place on build box; the daemon that was there is back in its place.";
      // Reinstall with Copied, Failed(Start, DidNotStart { .. }) or PortInUse: "The new daemon is in place on build box, and is not running.";
      // Restart, Failed(Start, DidNotStart { .. }): "The daemon on build box was stopped and did not start again.";
      // Upgrade with Copied, Failed(Start, SshTimedOut): "What runs on build box now is not known. Check the machine, on this runtime's row, says what is there.";
      // Install with AlreadyInstalled, Failed(Start, DidNotStart { .. }): no ending
  }

  #[test]
  fn a_cancel_is_said_only_for_a_copy_it_ended() {
      // end(.., Err((Copy, CopyFailed { .. })), true): row 2 Failed("Cancelled."), cancel false, ending
      // "The copy was cancelled. Nothing was stopped or replaced on build box. A part of the copy may be left in the daemon's folder there; the next copy removes it."
      // end(.., Ok(info), true) and end(.., Err((Start, DidNotStop)), true): the run's own texts, no "Cancelled."
  }

  #[test]
  fn the_checks_warnings_join_the_steps_and_the_note_comes_once() {
      // a check with no agent program and no git: warnings == [git_missing_text, no_agent_program_text];
      assert_eq!(install_sign_in_note("dev@build.example"),
          "SmithAgents does not check that Claude Code is signed in. To sign in: ssh dev@build.example, then run claude.");
      // finished_install(.., false): no note
  }

  #[test]
  fn the_held_banner_and_the_names_read_as_said() {
      assert_eq!(held_text("Upgrading the daemon on build box"),
          "Upgrading the daemon on build box: this app connects to the daemon there again when the steps end.");
      assert_eq!(cancel_copy_label("build box"), "Cancel the copy to build box");
      assert_eq!(try_again_label("Installing on build box"), "Try again: Installing on build box");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test install_vm 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. Nothing in `install_vm.rs` logs. What keeps running: no built code changes (a new module).

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): the questions, the steps and their endings for a runtime on another machine`.

---

### Task 8: Upgrade, reinstall and restart from a runtime's row, its link held off

Tests: headless (`crates/app/tests/another_machine.rs`), pure (`crates/app/tests/view_models.rs`).

**Files:**
- Create: `crates/app/src/views/workspaces/steps.rs`
- Modify: `crates/app/src/views/workspaces/mod.rs` (the menu's `Upgrade…`, `Restart daemon…`, `Reinstall daemon…`; `WorkspacesPage::ask_steps`; `show_steps`; `PageEvent::Ask` and `PageEvent::Steps`; Open disabled on a held card; ids), `crates/app/src/app_root/runs.rs` (`run_steps`, `reopen`, `reconnect`; the hold; the question's context; the second question after `DidNotAnswer`), `crates/app/src/app_root.rs` (`open_workspace` and `open_from_card` refuse a held runtime, the second with a status: two small edits), `crates/app/src/shell_state.rs` (`hold_link_off`; `banner` and `status_message` say the hold, nothing else of them changes), `crates/app/src/view_models.rs` (`BannerVm::hint`; `connection_banner` sets it, `status_to_show` does not read it), `crates/app/src/views/banner.rs` (the hint under the text, an element of its own), `crates/app/tests/common/root.rs` (`linked_shells`)
- Modify, limited to the new field: `crates/app/tests/workspace_vm.rs`'s helper `banner` builds `BannerVm { .., hint: None }`
- Test: `crates/app/tests/another_machine.rs`, `crates/app/tests/view_models.rs`

**Interfaces:**
- Consumes: Task 3's rules, `Unanswered`, `answer_running` and `hold`; Task 4's runner and factory; Task 6's panel, `Busy`, `run_check`'s one operation and its record of the last check; Task 7's `StepsVm`, `confirm_texts`, `QuestionContext`, `held_text`, `steps_title`; `views::question::{ask, Question}`; `ShellState::stop_link`.
- Produces:
  ```rust
  // views/workspaces/mod.rs
  pub enum PageEvent { /* plus */
      /// A runtime menu's Upgrade…, Restart daemon… or Reinstall daemon…: the root asks its question.
      Ask { workspace: WorkspaceId, runtime: RuntimeId, kind: InstallKind },
      /// A question confirmed.
      Steps { workspace: WorkspaceId, runtime: RuntimeId, kind: InstallKind, unanswered: Unanswered },
  }
  /// The questions' element ids (`views::question::Question`'s `title_id`, `description_id`, `cancel_id`, `confirm_id`).
  pub const DAEMON_QUESTION_TITLE_ID: &str = "workspace-daemon-question-title";
  pub const DAEMON_QUESTION_TEXT_ID: &str = "workspace-daemon-question-text";
  pub const DAEMON_QUESTION_CANCEL_ID: &str = "workspace-daemon-question-cancel";
  pub const DAEMON_QUESTION_CONFIRM_ID: &str = "workspace-daemon-question-confirm";
  pub const STEPS_ID: &str = "workspace-steps";
  pub const STEPS_TITLE_ID: &str = "workspace-steps-title";
  pub const TRY_AGAIN_ID: &str = "workspace-steps-try-again";
  pub const STEPS_WARNINGS_ID: &str = "workspace-steps-warnings";
  pub const STEPS_NOTE_ID: &str = "workspace-steps-note";
  pub const STEPS_ENDING_ID: &str = "workspace-steps-ending";
  /// Row `n` of the steps (from 0): "workspace-step-<n>"; its name is `StepsVm::row_label`.
  pub fn step_row_id(n: usize) -> ElementId;
  impl WorkspacesPage {
      /// Asks `confirm_texts(kind, .., context)`'s question for the runtime `runtime` of Workspace
      /// `workspace` as the cards last given hold it (`views::question::ask`: Cancel focused, Enter
      /// is Cancel, the confirm button the only way on), then says PageEvent::Steps with
      /// `Unanswered::Proceed` when `context.unanswered`, else `Refuse`. A runtime no longer listed
      /// asks nothing.
      pub fn ask_steps(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId, kind: InstallKind,
                       context: QuestionContext, window: &mut Window, cx: &mut Context<Self>);
      /// The steps, in the panel; they take the place of another panel and stay until Close.
      pub fn show_steps(&mut self, vm: StepsVm, cx: &mut Context<Self>);
  }

  // shell_state.rs
  impl ShellState {
      /// Stops the link (as stop_link), shows the connection as Reconnecting, and makes `note` the
      /// banner's whole text (its headline, S7) and the status's, until the shell goes.
      pub(crate) fn hold_link_off(&mut self, note: String, cx: &mut Context<Self>);
  }

  // view_models.rs
  pub struct BannerVm { /* as built, plus */
      /// Under the text, until the next plan's buttons (W4): where the way out is.
      pub hint: Option<&'static str> }
  pub const BANNER_HINT_ID: &str = "connection-banner-hint";   // in views/banner.rs

  // app_root/runs.rs
  impl AppRoot {
      /// Runs `kind`'s steps (its question answered) for the runtime `runtime` of Workspace
      /// `workspace` on the runner, showing the page on them. Before the run, the open Workspace's
      /// link is held off when its runtime reaches the same machine and folder (S1); after it, whatever
      /// its ending, `reconnect`; an end with DidNotAnswer then asks the second question. Refused,
      /// nothing asked: another operation runs (ONE_OPERATION_TEXT); no app home lock
      /// (RUNS_ELSEWHERE_TEXT); not a listed runtime on another machine. The refusal is said on the
      /// page (`operation_failed`).
      pub fn run_steps(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId, kind: InstallKind,
                       unanswered: Unanswered, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String>;
      /// Drops the open Workspace's shell and builds it again (a new link).
      pub fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>);
      /// The app connects to that runtime again after a run: today, with one runtime used per open
      /// Workspace, it reopens the open Workspace when its link was held for this run, and does
      /// nothing otherwise. (From the third plan of "a Workspace and its runtimes" it restarts that
      /// runtime's link alone.)
      pub fn reconnect(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId, window: &mut Window, cx: &mut Context<Self>);
  }

  // tests/common/root.rs
  /// `offline_shells`' options with the model left Connecting and, for a runtime on another
  /// machine, a link over `link_remote` (backoff 10 ms to 50 ms): a test sees the link ask.
  pub fn linked_shells(app_home: &Path, link_remote: Arc<ScriptedRemote>) -> ShellFactory;
  ```
- A runtime on another machine's menu: `Edit…`, a separator, the busy line when there is one, `Check the machine`, `Upgrade…`, `Restart daemon…`, `Reinstall daemon…`, each enabled on the open Workspace too and disabled under `ONE_OPERATION_TEXT` while an operation runs; in an app process without the app home's lock, `Upgrade…`, `Restart daemon…` and `Reinstall daemon…` are disabled under `RUNS_ELSEWHERE_TEXT` (S21; `Busy::runs_elsewhere`). Each of the three emits `PageEvent::Ask`; the root builds the `QuestionContext` (`holds_open` when the run will hold the open Workspace's link, by `same_place_and_folder`; `none_there` from its record of the last check of that runtime) and calls `ask_steps`. The steps panel: the title (`STEPS_TITLE_ID`), the rows as a list (each a list item named `row_label`, with an icon per state), the warnings, the note, the ending, `Try again` (asks the question again, then runs every step again from the first) and `Close` once ended; a GPUI timer notifies each second while a row runs. In this task `steps_vm(.., connect: false)`: the "Connect" row comes with Task 9. The page's way back and Escape still close the page while the steps run; showing the page again shows them.
- **Held** (S1, S17, S18): while a run holds a runtime's machine and folder, Open of a Workspace whose runtime reaches them, compared by `same_place_and_folder` when the Open is asked, is refused by `open_workspace` (nothing is built, the open Workspace stays) and by `open_from_card` (with `ONE_OPERATION_TEXT` in the status bar, or the held note says why, S19), and the page's Open on those cards is disabled (`Busy::held`, computed again whenever the root gives the page its cards or its busy state).
- **The banner** (W4): `connection_banner` sets `hint` for a `LinkFailure::Stopped` of kind `NotInstalled` (not installed, or unusable) and `Older`, with "Names and texts"'s two lines; the banner draws it as an element of its own (`BANNER_HINT_ID`, its text its accessible name) under the text, whose own name does not change; the status bar does not show it.
- What keeps running: the runtime on this computer (`a_workspace_on_the_page_has_its_runtimes_rows_and_two_menus`); a runtime whose daemon was put there by hand is touched only by a run its owner confirmed (`an_ssh_link_connects_through_the_relay_and_says_the_path`); the Remove question (`the_remove_question_gives_the_focus_back_to_the_open_form`); the banner's and the status bar's texts as built (`a_stopped_link_is_an_error_banner_with_its_sentence`, `a_runtime_renamed_while_its_link_fails_shows_its_new_name_where_it_is_a_label`).

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/another_machine.rs
  #[gpui_kit::test]
  fn restart_asks_first_and_cancel_is_the_default(cx: &mut TestAppContext) {
      // Lab's runtime menu (Lab not open): ["Edit…", "Check the machine", "Upgrade…", "Restart daemon…", "Reinstall daemon…"];
      // Restart daemon…: the question;
      assert_eq!(label(cx, window, DAEMON_QUESTION_TITLE_ID), "Restart the daemon on build box?");
      assert!(has_focus(cx, window, DAEMON_QUESTION_CANCEL_ID));
      press(cx, window, "enter");
      assert!(scripted.asked().is_empty());
      // again, and Restart (click DAEMON_QUESTION_CONFIRM_ID): asked CheckMachine, AskRunning, Stop, Start;
      // the panel titled "Restarting the daemon on build box", every row done.
      // The open Studio's Restart daemon…: its text ends " This window's chat tabs of Studio close, and this app connects to the daemon there again when the steps end."
  }

  #[gpui_kit::test]
  fn an_upgrade_runs_its_steps_and_says_what_each_did(cx: &mut TestAppContext) {
      // machine_check(Found(older()), Some(info)); Upgrade… → Upgrade: rows
      // "Connect over SSH: done", "Check the machine: done, Linux x86_64 · git 2.43.0 · Claude Code 2.1.332",
      // "Copy the daemon: done, <size>", "Start the daemon: done"; asked [CheckMachine, AskRunning, Copy, Activate]
      // After a row's check that found no daemon: Upgrade…'s question reads Install's text (S5).
  }

  #[gpui_kit::test]
  fn the_open_runtimes_link_is_held_off_for_the_whole_run(cx: &mut TestAppContext) {
      // Studio open, its shell from linked_shells(link_remote) whose checks answer Err(SshTimedOut): the link asks again and again
      until(cx, "the link asks", |_| link_remote.times(Asked::Check) >= 2);
      let check = scripted.hold(Asked::CheckMachine);
      // Upgrade… → Upgrade; at once, before the run's check has answered:
      assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_none()), "held from the start");
      assert_eq!(banner_text(cx, window),
          "Upgrading the daemon on build box: this app connects to the daemon there again when the steps end.");
      let before = link_remote.times(Asked::Check);
      let held = current_shell(cx, &root);
      check();
      until(cx, "the Workspace reopened", |cx| current_shell(cx, &root) != held);
      assert!(shell_state(cx, &root).read_with(cx, |state, _| state.link().is_some()));
      until(cx, "the new link asks", |_| link_remote.times(Asked::Check) > before);
      // Lab, not open, whose runtime is on the same machine and folder: its run holds Studio's link and reopens Studio.
      // A run on a Workspace's runtime on another machine and folder holds nothing: the link asks on.
  }

  #[gpui_kit::test]
  fn a_switch_during_a_run_never_opens_the_held_runtime(cx: &mut TestAppContext) {
      // Studio open, its run held: Open on Main switches (the run goes on); Open on Studio is disabled, and
      // root.open_workspace(Studio) (through cx.update_window) leaves Main open and asks the factory nothing;
      // the card menu's Studio: Main stays, the status reads "Wait for the steps under way to end.";
      // the run ends: Studio is not reopened, its Open is enabled again
  }

  #[gpui_kit::test]
  fn a_newer_running_daemon_is_refused_before_anything_stops(cx: &mut TestAppContext) {
      // machine_check(Missing, Some(info)); scripted.answer_running(vec![Ok(newer())]); Reinstall… → Reinstall:
      // "Check the machine: failed, build box runs a newer SmithAgents daemon (0.1.0, protocol <n+1>; this app has 0.1.0, protocol <n>). Update this app to use it."
      // asked [CheckMachine, AskRunning]; the ending "Nothing was changed on build box."
  }

  #[gpui_kit::test]
  fn a_daemon_that_does_not_answer_is_asked_about_again(cx: &mut TestAppContext) {
      // machine_check(Missing, Some(info)); answer_running(vec![Err(NotAnswering { in_a_row: 1 })]); Reinstall… → Reinstall:
      // "Check the machine: failed, The daemon on build box did not answer, so its version is not known.", no Try again,
      // and a second question: "Reinstall the daemon on build box?" with
      // "The daemon on build box did not answer, so its version is not known. The daemon there stops while it is replaced. …";
      // Cancel: nothing more asked; Reinstall… again, Reinstall, then the second question's Reinstall:
      // the second run asks CheckMachine, AskRunning, Copy, Activate
  }

  #[gpui_kit::test]
  fn a_folder_that_is_not_smithagents_own_is_refused_before_a_byte_is_copied(cx: &mut TestAppContext) {
      // machine.bin NotOurs, Upgrade: "Copy the daemon: failed, The daemon's folder on build box has a bin folder that is not SmithAgents' own, so the daemon cannot be put there. Choose another folder with Edit…."
      // (on the open Studio's runtime, followed by " To change its SSH fields, open another Workspace first."); asked [CheckMachine] (no Copy);
      // with bin_others Some(BinOthers { has_daemon: true, names: vec![".DS_Store".into()], count: 1 }):
      // "Copy the daemon: failed, The daemon's bin folder on build box also holds \".DS_Store\", which is not SmithAgents' own. Remove it there, then try again.";
      // the check says Ours but the copy answers CopyFailed { the library's not_ours line }:
      // "Copying the daemon to build box failed: the folder bin there is not a SmithAgents daemon's, and was left as it is"
  }

  #[gpui_kit::test]
  fn two_runs_never_meet_on_one_machine_and_folder(cx: &mut TestAppContext) {
      // Studio and Lab, both on dev@build.example and ~/.smithagents; Studio's copy held: Lab's install items
      // disabled under "Wait for the steps under way to end.";
      // run_steps(&lab, &lab_runtime, InstallKind::Restart, Unanswered::Refuse) through cx.update_window: Err(ONE_OPERATION_TEXT)
      assert_eq!(scripted.times(Asked::CheckMachine), 1);
      // an app process without the app home's lock (open_with(.., list_read_only: true)): Upgrade…, Restart daemon… and
      // Reinstall daemon… disabled under RUNS_ELSEWHERE_TEXT; run_steps is Err(RUNS_ELSEWHERE_TEXT) and nothing asked;
      // its Check the machine still runs.
  }

  #[gpui_kit::test]
  fn try_again_asks_again_and_runs_every_step(cx: &mut TestAppContext) {
      // first machine check Err(SshFailed { "Connection refused" }): "Connect over SSH: failed, SSH to dev@build.example failed: Connection refused",
      // the ending "Nothing was changed on build box."; Try again: the question again; Restart: every row done; CheckMachine asked twice
  }

  #[gpui_kit::test]
  fn the_steps_are_reached_and_read_by_the_keyboard(cx: &mut TestAppContext) {
      // the menu by Enter and the arrows, the question by Tab and Space; the steps list named "Upgrading the daemon on build box";
      // each row's name says its state in words; Tab reaches Try again ("Try again: Upgrading the daemon on build box") and Close.
  }

  // crates/app/tests/view_models.rs
  #[test]
  fn until_the_banners_buttons_the_banner_points_at_the_row() {
      let stopped = |kind| LinkFailure::Stopped { message: "x".into(), kind };
      let hint = |kind| connection_banner("build box", &Connection::Reconnecting, Some(&stopped(kind))).unwrap().hint;
      assert_eq!(hint(LinkErrorKind::NotInstalled), Some("Upgrade… on this runtime's row, on the Workspaces page, puts this app's daemon there, after asking."));
      assert_eq!(hint(LinkErrorKind::Older), Some("Upgrade… on this runtime's row, on the Workspaces page, replaces it, after asking."));
      assert_eq!(hint(LinkErrorKind::Newer), None);
      // status_to_show of the NotInstalled failure: its text as built, without the hint
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test another_machine run 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. The run's events reach GPUI through a channel a foreground task drains; `run_install` gets the runtime's `Remote` from the factory and `StepsContext` from the runtime as listed when the run starts. No test waits by a sleep: `link().is_none()` is shown at once (`stop_link` joins the link's thread).

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): upgrade, reinstall and restart a runtime's daemon, its link held off meanwhile`.

---

### Task 9: How a run ends: Connect, Cancel, a closed page, a quit

Tests: headless (`crates/app/tests/another_machine.rs`), plain (`crates/app/tests/remote_runner.rs`).

**Files:**
- Modify: `crates/app/src/remote_runner.rs` (`CancelCopy`), `crates/app/src/app_root/runs.rs` (the "Connect" row from the reconnected shell, and its end when that shell goes; Cancel), `crates/app/src/views/workspaces/mod.rs` (`PageEvent::CancelCopy`), `crates/app/src/views/workspaces/steps.rs` (Cancel on the Copy row)
- Test: `crates/app/tests/another_machine.rs`, `crates/app/tests/remote_runner.rs`

**Interfaces:**
- Consumes: Task 3's `Remote` (both methods delegated); Task 4's runner, which `shut_down` drops; Task 7's `ConnectState`, `StepsVm::{connect, end}`, `cancel_copy_label`; Task 8's `run_steps`, `reconnect`.
- Produces:
  ```rust
  // remote_runner.rs
  /// A Remote whose copy ends at once, as a failed copy, when `cancel` is called while it runs;
  /// every other call is the inner remote's, untouched. So Cancel can end the copy and nothing else.
  pub struct CancelCopy { /* .. */ }
  impl CancelCopy {
      pub fn new(inner: Arc<dyn Remote>) -> (Arc<CancelCopy>, CopyCanceller);
  }
  #[derive(Clone)]
  pub struct CopyCanceller { /* .. */ }
  impl CopyCanceller {
      pub fn cancel(&self);
      /// True only when `cancel` ended a copy that was running (W1): a cancel before the copy began
      /// or after it ended changes nothing and is not said.
      pub fn cancelled(&self) -> bool;
  }

  // views/workspaces/mod.rs
  pub enum PageEvent { /* plus */ CancelCopy }
  pub const CANCEL_COPY_ID: &str = "workspace-steps-cancel";
  ```
- **Connect.** A run whose `reconnect` reopened a shell has its steps built with `connect: true`; the root follows the new shell's state: `Connected` (with `ShellModel::data_path`) is done, a banner that is an error (`LinkFailure::Stopped`) is failed with its text, otherwise it runs with the link's last failure as its text. When that shell goes (a switch), the row ends `ConnectState::Left` (S20). It does not hold the page's operation.
- **Cancel** (S5): drawn on the Copy row while it runs, named `cancel_copy_label`, and nowhere else; it ends the copy (`CopyCanceller::cancel`); the steps end with the cancel's ending when `cancelled()`; nothing more is asked of the remote.
- **The page closed** (its way back, Escape): the run goes on; the page shown again shows the steps.
- **A switch of Workspace**: the run goes on (the runner is the root's); Task 8 refuses to open the held runtime meanwhile.
- **Quitting** (`AppRoot::shut_down`, Task 4): the runner is dropped and its thread joined, so an `ssh` under way is killed with its process group. What the machine then holds is what the next connect reads: during the check, nothing changed; during the copy, a `bin.part` the next copy removes; during an activation or a restart, the old daemon running, or stopped with `bin` as it was, or the new one in `bin` and stopped, which the link's next connect starts (an older one reads "older" there).
- **The app killed** (no drop runs, S30): its `ssh` calls live on in their own process groups and usually finish their scripts on the other machine; the next start's link may meet an activation still running there, and reads what it finds when it connects.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/remote_runner.rs
  #[test]
  fn a_cancel_after_the_copy_ended_changes_nothing() {
      // CancelCopy over a ScriptedRemote whose copy answers Ok: copy() returns Ok; then cancel(): cancelled() is false.
      // A held copy: cancel() while it runs: the copy answers Err(CopyFailed { .. }) at once, cancelled() is true.
      // cancel() before the copy began: cancelled() false, the copy runs as queued.
  }

  // crates/app/tests/another_machine.rs
  #[gpui_kit::test]
  fn connect_follows_the_reopened_runtime(cx: &mut TestAppContext) {
      // a Restart of the open runtime, its new link (linked_shells) connecting: "Connect: running, <time>";
      // the shell's model Connected over HTTPS port 7443: "Connect: done, HTTPS, port 7443";
      // another run whose new link stops on NotInstalled: "Connect: failed, SmithAgents is not installed on build box."
      // A switch to Main while Connect runs: "Connect: done, Not followed: another Workspace was opened."
      // A Restart of a runtime of a Workspace that is not open: no "Connect" row.
  }

  #[gpui_kit::test]
  fn cancel_is_offered_during_the_copy_only_and_says_what_it_leaves(cx: &mut TestAppContext) {
      let check = scripted.hold(Asked::CheckMachine);
      // Upgrade: while the check is held, no CANCEL_COPY_ID is drawn
      check();
      let copy = scripted.hold(Asked::Copy);
      // at "Copy the daemon": CANCEL_COPY_ID drawn, named "Cancel the copy to build box"; click it:
      // "Copy the daemon: failed, Cancelled.", the ending
      // "The copy was cancelled. Nothing was stopped or replaced on build box. A part of the copy may be left in the daemon's folder there; the next copy removes it."
      assert!(!scripted.asked().contains(&Asked::Activate));
      copy();
      // a run held at Activate: no CANCEL_COPY_ID is drawn
  }

  #[gpui_kit::test]
  fn closing_the_page_leaves_the_run_going(cx: &mut TestAppContext) {
      // a held copy; Escape: the page hides; release; until the run ends; cmd-shift-o: the steps, all done
  }

  #[gpui_kit::test]
  fn quitting_during_a_run_ends_its_ssh_and_activates_nothing(cx: &mut TestAppContext) {
      let release = scripted.hold(Asked::Copy);
      // an Upgrade at "Copy the daemon"; the window closes (cx.update_window(.., |_, window, _| window.remove_window())),
      // which shuts the root down and joins the runner's thread; then
      release();
      assert_eq!(scripted.times(Asked::Activate), 0, "the run went with the runner");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test another_machine cancel 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. What keeps running: a switch with no run under way (`switching_drops_the_first_shell_and_stops_its_link`), quitting with none (`quitting_with_the_window_open_shuts_the_engine_down_once`).

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a run's Connect, its Cancel during the copy, and what each ending leaves`.

---

### Task 10: A new Workspace whose runtime is another machine is installed after its question

Tests: headless (`crates/app/tests/another_machine.rs`, `crates/app/tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/app_root.rs` (`PageEvent::Create` with `Place::Ssh`: after `create_workspace`, the page lists the Workspaces and the root asks Install's question for the new runtime), `crates/app/src/views/workspaces/form.rs` (with "Another machine, over SSH", `Create Workspace` is disabled while an operation runs, under the busy line: S12)
- Modify, limited to what it reads after `Create Workspace`: `crates/app/tests/app_root.rs`'s `a_new_workspace_whose_runtime_is_another_machine_is_saved_then_opened` clicks `DAEMON_QUESTION_CANCEL_ID` before its assertions, which stay as they are (`the_form_refuses_under_each_field_and_sends_nothing` ends on its create with the question open, which it does not read: unchanged)
- Test: `crates/app/tests/another_machine.rs`

**Interfaces:**
- Consumes: Task 8's `WorkspacesPage::ask_steps`, `run_steps`, `QuestionContext`; Task 9's Connect.
- Produces: no new item. `Create Workspace` with "Another machine, over SSH" saves the Workspace and opens it, as built (its link starts), then asks `Install the daemon on <name>?` (its context: `holds_open` the new Workspace's name). **Install** shows the page on the steps (`run_steps(new, its runtime, InstallKind::Install, Unanswered::Refuse)`: S1 holds the new Workspace's link), with "Connect" after; after a first install whose check found Claude Code, the sign-in note. **Cancel** leaves the Workspace open, as built.

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[gpui_kit::test]
  fn a_new_workspace_on_another_machine_asks_then_installs_then_connects(cx: &mut TestAppContext) {
      // New Workspace "Studio", runtime name "build box", Another machine, dev@build.example, Create:
      // the Workspace is open (as built), and the question reads "Install the daemon on build box?" with
      // "SmithAgents puts its daemon in ~/.smithagents on dev@build.example, unless this app's is there already, and starts it there.
      //  It listens on port 7443 on every address there and keeps running after this app quits. This window's chat tabs of Studio close,
      //  and this app connects to the daemon there again when the steps end.";
      // Install: the page on "Installing on build box"; machine_check(Missing, None), copy, activate: every row done;
      // the new shell reopened, "Connect" done; STEPS_NOTE_ID reads
      // "SmithAgents does not check that Claude Code is signed in. To sign in: ssh dev@build.example, then run claude."
  }

  #[gpui_kit::test]
  fn a_failed_install_leaves_the_new_workspace_open_and_offers_try_again(cx: &mut TestAppContext) {
      // the copy answers CopyFailed: the Workspace is listed and open, "Copy the daemon: failed, Copying the daemon to build box failed: …", Try again
  }

  #[gpui_kit::test]
  fn create_on_another_machine_waits_for_an_operation_under_way(cx: &mut TestAppContext) {
      // a row's check held: with Another machine chosen, Create Workspace is disabled under "Wait for the steps under way to end.";
      // with This computer chosen it is enabled and creates as built
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test another_machine new_workspace 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. What keeps running: `creating_a_workspace_makes_its_folder_and_saves_it_then_opens_it`, `a_create_in_a_second_app_process_is_refused_and_changes_nothing`, and `a_new_workspace_whose_runtime_is_another_machine_is_saved_then_opened` (with its Cancel).

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a new Workspace whose runtime is another machine is installed after its question`.

---

### Task 11: The daemon's log

Tests: pure (`crates/app/tests/install_vm.rs`), headless (`crates/app/tests/another_machine.rs`).

**Files:**
- Create: `crates/app/src/views/workspaces/daemon_log.rs`
- Modify: `crates/app/src/install_vm.rs` (the log's texts), `crates/app/src/views/workspaces/mod.rs` (`Show daemon log` in the menu; `PageEvent::ShowLog`; the panel; ids), `crates/app/src/views/workspaces/steps.rs` (a failed "Start the daemon" offers `Show daemon log`: the review's S12), `crates/app/src/app_root/runs.rs` (`show_daemon_log`)
- Modify, limited to the menu's list: Task 8's `restart_asks_first_and_cancel_is_the_default` ends its expected menu with `Show daemon log`, nothing else of it changes

**Interfaces:**
- Consumes: the library's `DaemonLog`, `Remote::log`; Task 6's panel and operation; Task 8's steps panel.
- Produces:
  ```rust
  // install_vm.rs
  pub const LOG_LABEL: &str = "Show daemon log";
  pub const LOG_NOTE_TEXT: &str;                       // "Names and texts"
  pub fn daemon_log_title(name: &str) -> String;       // "Daemon log of build box"
  /// "The last 200 lines of run/daemon.log, which holds 34 MB in all."; "The log is empty."
  pub fn daemon_log_caption(log: &DaemonLog) -> String;

  // views/workspaces/mod.rs
  pub enum PageEvent { /* plus */ ShowLog { workspace: WorkspaceId, runtime: RuntimeId } }
  pub const LOG_ID: &str = "workspace-daemon-log";
  pub const LOG_TITLE_ID: &str = "workspace-daemon-log-title";
  pub const LOG_CAPTION_ID: &str = "workspace-daemon-log-caption";
  pub const LOG_NOTE_ID: &str = "workspace-daemon-log-note";
  pub const STEPS_LOG_ID: &str = "workspace-steps-log";
  /// Line `n` of the log (from 0): "workspace-daemon-log-<n>".
  pub fn log_line_id(n: usize) -> ElementId;
  impl WorkspacesPage { pub fn show_log(&mut self, title: String, log: Result<DaemonLog, String>, cx: &mut Context<Self>); }

  // app_root/runs.rs
  impl AppRoot {
      /// Reads the log of the runtime's daemon on the runner (one operation) and shows it in the panel:
      /// the title, the caption, the note, the lines (monospaced, scrollable), Close; a failure's sentence
      /// in its place. The lines are kept by the panel alone and go with it.
      pub fn show_daemon_log(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String>;
  }
  ```
- `Show daemon log` is the last item of a runtime on another machine's menu, enabled on the open Workspace too, disabled while an operation runs. It asks nothing (it changes nothing). **The lines** (S34) are a list (`LOG_ID`, `Role::List`, named `daemon_log_title`) that is one Tab stop and scrolls with the arrow keys and Page Up and Page Down; each line is a list item whose name is its text.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // crates/app/tests/install_vm.rs
  #[test]
  fn the_log_says_how_much_it_shows() {
      assert_eq!(daemon_log_caption(&DaemonLog { lines: vec!["a".into(); 200], bytes: Some(34_000_000) }),
                 "The last 200 lines of run/daemon.log, which holds 34 MB in all.");
      assert_eq!(daemon_log_caption(&DaemonLog { lines: vec![], bytes: Some(0) }), "The log is empty.");
      assert_eq!(daemon_log_title("build box"), "Daemon log of build box");
  }

  // crates/app/tests/another_machine.rs
  #[gpui_kit::test]
  fn show_daemon_log_shows_its_lines_and_its_promise(cx: &mut TestAppContext) {
      // log answers DaemonLog { ["started", "[hidden]"], Some(10) }: the title, the caption, LOG_NOTE_ID reads LOG_NOTE_TEXT,
      // both lines; Close: gone; the menu ends with "Show daemon log"
  }

  #[gpui_kit::test]
  fn the_logs_lines_are_reached_and_read_by_the_keyboard(cx: &mut TestAppContext) {
      // Tab reaches LOG_ID, a list named "Daemon log of build box"; name(log_line_id(0)) == "started"; Down scrolls it
  }

  #[gpui_kit::test]
  fn a_failed_start_offers_its_log(cx: &mut TestAppContext) {
      // activate answers DidNotStart { exit: Some(1), log: ["…", "boom"] }: "Start the daemon: failed, The daemon did not start on build box.\nboom";
      // STEPS_LOG_ID drawn; clicking it shows the log panel (Log asked once)
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test another_machine log 2>&1 | tail -20`.

- [ ] **Step 3: Implement**, as under Interfaces. What keeps running: the steps panel as Task 8 built it, the menu but for its last item.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): a runtime's daemon log on the page`.

---

### Task 12: The app's own log over a whole run

Tests: a binary of its own with one test (`crates/app/tests/another_machine_log.rs`, a global subscriber at TRACE).

**Files:**
- Create: `crates/app/tests/another_machine_log.rs`
- Modify, each limited to the log line named (decision 19): `crates/app/src/link.rs` (the lines "daemon link failed: …" and "daemon link stopped: …" log `kind = ?failure.kind()` and no message; "the daemon on the other machine was not reached: …" logs `logged_remote_error`), `crates/app/src/shell_state.rs` (`set_status` logs `kind = ?message.kind`, not the message); `crates/app/tests/link_secrets.rs`'s one expected line "daemon link stopped: SmithAgents is not installed on build box." becomes "daemon link stopped" (B2), nothing else of it changes
- What keeps running: `a_link_error_is_logged_by_its_kind_and_code_only` and `final_failures_stop_the_link_and_transient_ones_retry` (`crates/app/tests/link.rs`), and `crates/app/tests/version_text_log.rs` (its "cannot be used" and "not answering" come from `logged_remote_error`, Task 4), unchanged.

**Interfaces:**
- Consumes: everything this plan built; test-support's `stop_daemon` and `stop_a_starting_daemon`; `FakeRemote`, `FakeSsh::answer_g`.
- Produces: no product item.

- [ ] **Step 1: Write the test**
  ```rust
  // crates/app/tests/another_machine_log.rs: one test, a global subscriber at TRACE into a buffer
  #[gpui_kit::test]
  fn a_whole_run_logs_nothing_the_machine_or_the_owner_said(cx: &mut TestAppContext) {
      // First the capture is proved: a trace! line from this thread and one from a spawned thread are both in it;
      // after the runs below, a line the runner's thread writes and a line the link's thread writes are in it too (S23).
      // Workspace "logged workspace name", runtime "logged runtime name" at dev@logged-host.example, folder ~/logged-folder;
      // a guard stops any daemon of that folder on drop (stop_daemon, stop_a_starting_daemon: W7).
      // 1. Over fake-ssh with the real daemon (FakeRemote::without_daemon, bundles of this daemon), the runtime's
      //    "Address this computer connects to" 127.0.0.1 (S25): the New form's check, Create, Install (copy, activate),
      //    Connect through the reopened link, Show daemon log, Restart.
      // 2. A second runtime whose address is "logged-address.example", which cannot be reached: its connect falls back to
      //    the port-forward (W6).
      // 3. Over a ScriptedRemote whose answers carry the marked words (os "loggedos", arch "loggedarch", login shell
      //    "/bin/loggedsh", tool lines "logged-tool 1.2.3", ssh's last line "dev@logged-host.example: Permission
      //    denied (publickey).", log lines "logged daemon line", a stray entry "logged-entry"): an install that is
      //    refused (Newer), one that fails at each step (Ssh, Check, Copy with StrayInBin, Start), a Cancel, a daemon
      //    that does not answer and its second question.
      let text = captured.text();
      for word in ["logged workspace name", "logged runtime name", "logged-host", "logged-address", "logged-folder",
                   "loggedos", "loggedarch", "loggedsh", "logged-tool", "logged daemon line", "logged-entry",
                   token.expose(), fingerprint_hex] {
          assert!(!text.contains(word), "the log holds {word:?}");
      }
      // and no sentence the page showed (each row's text, each ending, each question's text) is in it
  }
  ```

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-app --test another_machine_log 2>&1 | tail -20` (the link's lines hold the runtime's name until they change).

- [ ] **Step 3: Change the named log lines**, as under Files.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `fix(app): the app's log holds nothing of the machine over a whole run`.

---

### Task 13: The guide

Tests: none of its own; the vocabulary test reads the guide.

**Files:**
- Modify: `docs/workspaces.md` ("A runtime on another machine" and "Before the first connect", "A new Workspace", "Switching and quitting", "Not built / known gaps")

**The guide**, in its voice, each sentence checked against the code before it is written (`dev@build.example`, `/path/to/...`, nothing personal):
- **Before the first connect** becomes **What that machine needs**, keeping its anchor `<a id="before-the-first-connect"></a>` (the guide links it three times): an SSH server you reach without a prompt, also on a connection of its own (item 3 as built, now with "Check the machine" testing it); a POSIX `sh` (not Windows); `tar`; free space; an agent program (Claude Code, agy or Codex) and `git`, installed and signed in there by you: the check looks for the programs where the daemon there will (the login shell's `PATH`, mise's shims folder, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`; `git` on the login `PATH` alone), and asks each its version without letting it write or call out; the logout item rewritten from the install plan's decision 14, saying no more than it measured (the same limits as Task 5's lines, and that SmithAgents does not read whether logind leaves your user out); your own forwards (item 5 as built).
- **Check the machine**: from the New form and a runtime's row; its four sections; that it changes nothing there and signs in twice (the second as the port-forward does); that a Blocker is what stops an install, and that Create still saves the Workspace.
- **Where the daemon comes from**: already there; this app's own, for a machine of this computer's kind; `<app home>/daemons/<os>-<arch>/` (`SMITHAGENTS_DAEMONS_DIR` replaces `<app home>/daemons`); the folder names (`linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `macos-x86_64`); what a bundle holds (`smithagentsd`, `plugins/`). Making one for Linux: build on a Linux machine with `cargo build --release -p smithagents-server --bin smithagentsd` and `cargo plugins pack --release`, then copy them into that folder here, or leave them in `<folder>/bin/` there. SmithAgents builds and downloads nothing.
- **The daemon's folder there is SmithAgents' own** (decisions 92 and 95): its `bin` may hold the daemon's program, a plain file and not a link, and its `plugins` folder, a folder and not a link, and nothing else. A `bin` that holds anything else, a hidden file such as `.DS_Store` included, is never touched: the run stops before anything is copied and says which entries; remove them there (SmithAgents never does), or choose another folder for a `bin` that is not the daemon's.
- **Install, upgrade, reinstall, restart**: Create asks to install; a runtime's row has Upgrade…, Restart daemon… and Reinstall daemon… (an upgrade where none is installs); each asks first, and what each question says, including that the window's chat tabs close when the open Workspace's runtime is the one worked on; the steps, what each says and the time passed; Cancel during the copy and what it leaves; what each failure of a step leaves; a daemon newer than this app is never stopped or replaced, even when its program there is missing or older ("Update this app"); a daemon that does not answer is stopped only after a second question that says so; an install never stops a daemon that runs; while a run works on the open Workspace's runtime the app does not connect to it, and connects again after; until the banner has buttons of its own, it says where Upgrade… is; one run at a time; a second app process runs none; no automatic way back after an upgrade.
- **Show daemon log**: the end of `run/daemon.log` (at most 200 lines), what it hides and what it cannot (the view's note).
- **Opening it**: a refused sign-in of the port-forward itself now waits 30 s doubling to 10 minutes too (the sentence that says "every 30 seconds at most" goes: the install plan's Task 2 built it).
- **Not built / known gaps**: the line "The page has no 'Restart daemon…', 'Reinstall daemon…' or 'Show daemon log' yet." goes; no Windows; the logout limit; no automatic way back after an upgrade; whether a program is signed in is not checked; the banner offers no button yet (the next plan); two computers' apps are not kept apart on one machine and folder, and a second app process's own link can start or reach the daemon while the first process's run works there (the mirror recovers an older program left running); a stale lock file whose process number another folder's daemon took after a restart of that machine can make a stop signal that other daemon, after the question that says it did not answer (S29).

- [ ] **Step 1: Write the guide's parts**, as above.

- [ ] **Step 2: Check them** against the code (every quoted sentence is the code's), against both designs' sections they restate, and against the public-repository rule. No code changes in this task.

- [ ] **Step 3: Run the gate.** Expected: clean (the vocabulary test passes).

- [ ] **Step 4: Commit** — `docs: a runtime on another machine is checked, installed, upgraded and restarted from the app`.

---

## The plan after this one

Cut here because this plan has thirteen tasks (the coordinator waived the limit by one) and leaves working software: the folder rule's residues closed, the tools' check made true, the check, install (from Create), upgrade, reinstall and restart with their questions, steps and endings, the log, the whole MUST list and its log rule. What is left, one task each:

1. **The banner's buttons** (the install plan's old Task 10 in D42's frame): `Install…` (not installed, unusable), `Upgrade…` (older), `Edit…` (port in use: the open runtime's Edit form, with D46's exception while its link has stopped and a reconnect after saving), `Workspaces…` (not answering); a newer daemon offers none. They replace the banner's two second lines of this plan (W4). `ShellEvent::BannerAction` names the runtime the banner is about; each calls `AppRoot`'s question and `run_steps` of this plan.
2. **The first repository of a runtime** (old Task 11 in D42's frame): a field of the runtime's group in the New form (and later "Add runtime…"), kept by Workspace and runtime until that runtime is connected, then added; a "Add the repository" row after "Connect".
3. **The guide's remaining part**: the banner's buttons and the first repository.
4. **A stale lock file whose process number another folder's daemon took** (S29): a stop could signal that other daemon. Two ways out: a health answer that names the daemon's folder, or the scripts naming the daemon's home when they test the process; either changes what the daemon says or what the scripts read.
5. **S9** (an activation's answer saying whether the old daemon came back after `moved=0`), **S15** (bundle builds remap the builder's paths, for the bundle scripts) and the acceptance runs: the coordinator's, outside the repository.

**What "Several runtimes in a Workspace, one shown at a time" calls from here** (its "Add runtime…"): its form's group, which holds the check's button and list (Task 6), sends `PageEvent::Check(CheckTarget::New { name, runtime })`; once "Add runtime" has saved the runtime, the root asks through `AppRoot::ask_about(workspace, new_runtime, InstallKind::Install, ..)` (or `ask_install`), never `WorkspacesPage::ask_steps` itself (Task 8): only the root's question sets what a confirm may start, and the page's confirm reaches `question_confirmed`, which starts the steps (`run_steps(workspace, runtime, kind, asked: Asked, ..)` is the way tests start them, not the page's); after the run `AppRoot::reconnect(workspace, runtime, ..)`, whose body the third plan replaces with a restart of that runtime's link alone; `SshRuntime::same_place_and_folder` (Task 4) for D11's refusal; `RuntimeMenuVm::daemon` on every runtime's menu once each has one; `run_check`, `show_daemon_log` and the steps take any listed runtime, not only the first.

## After the last task

- The whole-branch review reads the diff against the MUST list (S1 to S6, decisions 90, 92, 95 and 97), the residues R1 to R8, the scan's rulings, the Review Focus above, both designs' "Worth a test" lists for these screens, section 1's two tables, and the log rule.
- The coordinator's real run, outside every test, on the scratch machines: Task 1's folder kinds under the five shells (as the read-through's runs); Task 2's tools check over mise's shims, with nothing written; Check the machine from the form and a row; Create with an install; Upgrade from an older daemon; Restart; Reinstall; Cancel during a copy; Show daemon log; the folder that is not SmithAgents' own; a `.DS_Store` beside the daemon; a newer daemon running beside an older file; a daemon that does not answer.
- The install plan's document (`docs/superpowers/plans/2026-11-28-install-over-ssh.md`) is marked as replaced for its Tasks 8 to 12 by this plan, by the coordinator.
- Nothing is pushed and no pull request is opened until the owner asks.
