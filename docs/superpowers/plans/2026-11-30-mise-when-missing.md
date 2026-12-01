# mise When It Is Missing: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-11-30.** All eight tasks are built, with the fixes of the whole-branch review. What differs from this document is in its rulings block ("Ruled after this plan was written") and in that review's fixes: every program the plugin host runs is given `MISE_NOT_FOUND_AUTO_INSTALL=false` (an install's own `mise use` alone is not), and a check the three settings; the `GET` refuses what the `POST` would refuse before the network (except `install_in_progress`) that can be told without writing, and is detached; four sentences differ from the table below; the proof of a placed mise has a minute, where every other check has ten seconds; the guide says of Alpine what was measured there (mise runs; Node.js is built from source and is not installed); `MiseInstaller::check_home` is gone (`check_destination` took its place).

**Goal:** An install of a built-in plugin's command installs mise first when the daemon finds none (one pinned release, checked against the SHA-256 mise published, written to the daemon's user's `~/.local/bin/mise`), installs Node.js first for an `npm:` package, and says what it will install (`GET`) and what it installed (`POST`).

**Architecture:** A new module of the plugin host, `mise.rs`, holds the pinned release (`MISE_VERSION`, `MISE_DOWNLOAD_BASE`, `MISE_RELEASES`) and `MiseInstaller`, which downloads this machine's file into a `.part` file, checks its SHA-256, gives it its name without ever replacing anything, and proves it runs. `CommandFinder` gains `install_all` (mise when missing, then Node.js for an `npm:` spec, then `mise use`, returning what it installed) and `install_plan` (the same lookups, installing nothing). The plugin manager is given its installer beside its finder (`ManagerConfig::mise`, which installs nothing by default); the daemon gives it the published one for its own `HOME`. The install route gains a `GET`, and its `POST` answers `{"plugin", "installed"}`.

**Tech Stack:** Rust stable, edition 2021; tokio, reqwest (with the rustls backend the plugin host already builds), `sha2` and `rand` (both already Cargo workspace dependencies in `Cargo.lock`), axum, serde, thiserror, semver. No new crate.

**Spec:** `docs/superpowers/specs/2026-11-29-agent-programs-design.md`: read "Installing a program, and mise", "What this changes in the plugin part (built)" (the guide's items 8 to 11 and the behaviours marked [2]), "How it is tested" ("Installing, and mise"), "Compatibility" (the install route), "What is stored" (outside the home), "Suggested split into plans" item 2, and calls 31, 32 and 35. Context: `docs/plugins.md` ("Commands", "Agent providers", "The API") and `docs/superpowers/plans/2026-11-30-agent-providers.md` (its Decision 15: this plan wires `command_overridden` into the `GET`, keeping the order `no_installer`, then `command_overridden`, then mise).

## Scope

In this plan: `crates/plugin-host/src/mise.rs` (the three constants, `MiseRelease`, `MiseInstaller`, `MiseInstallError`); the download, the checksum, the write to `~/.local/bin/mise`, the proof; `mise_install_failed` and its sentences; `mise_missing`'s one case; the installer given to the plugin manager as its finder is; Node.js first for an `npm:` spec; the route's `GET` and the `POST`'s `{"plugin", "installed"}`; the client's two calls; the tripwire, and installing mise taken away from every daemon a test starts; an install counted as the daemon's activity; the plugin guide's change set items 8 to 11. It installs only what the route already installs: `gh`, `agent-browser`, and the three agent programs, whose hints are mise's own names for native programs (`claude`, `codex`, `agy`: the coordinator's decision 97, in the agent providers plan's last task), so no Node.js is installed for any of them.

Not in this plan (later plans; nothing here may close them off): the program states, `installable`, `GET /v1/programs` (plan 3); the app's Install button and its question (plan 6); the remote machine check's `mise=` keys (plan 6).

## Where the three constants come from (for the reviewer)

- **Read on 2026-11-30**, from mise's own public GitHub releases (nothing of this project was sent): the release list through GitHub's API (`https://api.github.com/repos/jdx/mise/releases`), the release page **`https://github.com/jdx/mise/releases/tag/v2026.11.9`**, and its checksum file `https://github.com/jdx/mise/releases/download/v2026.11.9/SHASUMS256.txt` (3,688 bytes, 36 lines; its own SHA-256 was `822756167409472c5046d18ad7b0f559d600dc146bc7d85865beea7e620c8a93`).
- **The release: v2026.11.9**, published 2026-11-16 11:14 UTC, not a prerelease. The design asks for a release at least two weeks old when the plan is written; this is the newest release published at least 14 days before 2026-11-30 (v2026.11.10 came out on 2026-11-18; the newest, v2026.11.16, on 2026-11-30). It has the four plain files the design names (`-macos-arm64`, `-macos-x64`, `-linux-x64-musl`, `-linux-arm64-musl`; the Linux ones are mise's static builds).
- **Each SHA-256** is copied from `SHASUMS256.txt`, and was also equal to the `digest` GitHub lists for that file (`sha256:…`). **Each size** is the file's `size` on the same release (Decision 2).
- A download address redirects once, to `https://release-assets.githubusercontent.com/…` (seen with the checksum file): that is why a redirect to `https` is followed (Decision 5).
- **Confirmed since:** the pre-flight scan compared the four rows with the checksum file and GitHub's record by script, character for character; the coordinator downloaded `mise-v2026.11.9-linux-arm64-musl` for real on a scratch Debian machine (aarch64): its size and SHA-256 equal the row, the request was redirected from `github.com` to `release-assets.githubusercontent.com` over https, and the musl build runs on glibc (`.superpowers/roadmap/measured-tools-2026-11-30.md`).
- **To check them again:**

  ```sh
  curl -sL https://github.com/jdx/mise/releases/download/v2026.11.9/SHASUMS256.txt \
    | grep -E 'mise-v2026\.11\.9-(macos-arm64|macos-x64|linux-x64-musl|linux-arm64-musl)$'
  curl -s https://api.github.com/repos/jdx/mise/releases/tags/v2026.11.9 \
    | jq -r '.assets[] | select(.name | test("^mise-v2026\\.11\\.9-(macos-arm64|macos-x64|linux-x64-musl|linux-arm64-musl)$")) | "\(.name) \(.size) \(.digest)"'
  ```

  The two must agree with each other and with `MISE_RELEASES` (Task 2).

## Global Constraints

**Ruled after this plan was written (they win over any sentence below that differs):**
- **The switch is on only when it is exactly `1`.** `SMITHAGENTS_NO_MISE_INSTALL` set to `1` takes installing mise away; unset, empty or any other value leaves installing on. It is the meaning the tree's other switch already has (`SMITHAGENTS_NO_PROGRAM_LOOKUP`, read in `crates/server/src/bin/smithagentsd.rs` and `crates/server/src/plugins/agents.rs`): read it the same way, as a function of the variable's value, so its unit test sets no variable. Wherever this plan says "set" or tests `is_some()`, read "is exactly `1`"; the presence test asserts the value is `1`.
- **`.cargo/config.toml` already has an `[env]` table** (with `SMITHAGENTS_NO_PROGRAM_LOOKUP = "1"` and its comment). Task 4 ADDS `SMITHAGENTS_NO_MISE_INSTALL = "1"` to that table and one sentence to its comment; it makes no second table. The fake remote's wrapper exports both.
- **The tests' shared helpers are in `tools/test-support`**, and the check a test home makes of its daemon's log when it is dropped is ONE helper there (`no_program_looked_up`), which the server's two test files call too. Task 1's tripwire for mise goes into that one helper (or one beside it with the same rules: a log that is not there is clean; any other read error fails naming the log; skipped while the thread panics), never into copies.
- **The three agent programs are installed by mise's own names** (`claude`, `codex`, `agy`), native programs that need no Node.js. The only built `npm:` hint is the feedback plugin's `npm:agent-browser`.
- **An agent's turn is guarded too, in Task 1.** Today the program guard covers only the plugins' reading of `claude`, `agy` and `codex`; a daemon started by a test with no `--claude-bin` would still run this computer's real, paid `claude` on an agent's turn. Task 1 begins with one small commit: when `SMITHAGENTS_NO_PROGRAM_LOOKUP` is exactly `1` and no `--claude-bin` is given, the daemon's program for an agent's turn is a path that does not exist (so a turn fails as it does for a missing program, and nothing of this computer runs); a flag still wins; with the guard off, the default is `claude` as before. A function of the variable's value and the flag, with a unit test for each of the four cases, and one test with a real daemon started by the tests' helpers with no `--claude-bin` whose agent's turn fails without running anything.
- **Ruled while Tasks 3 to 6 were built (2026-11-30); they win over the sentences below, the guide's text of Task 8 included:**
  - **Every `--version` the daemon runs to CHECK a command, the proof of a placed mise included, runs with `MISE_NOT_FOUND_AUTO_INSTALL=false`, `MISE_DISABLE_UPDATE_WARNING=1` and `MISE_STATE_DIR=/dev/null/mise`** (measured: a program that is a mise shim with a pinned version that is not installed begins an install when it is only asked its version; with the three, mise writes nothing and asks the network nothing). Decision 23's "it still makes `~/.local/state/mise`" no longer holds, and wherever a sentence names `MISE_DISABLE_UPDATE_WARNING=1` alone, read the three. An install's own `mise use` runs without them.
  - **Four sentences differ from the table below.** Under `SMITHAGENTS_NO_MISE_INSTALL=1` the 409 `mise_missing` says: `mise is not looked up or installed here: this daemon was started with SMITHAGENTS_NO_MISE_INSTALL=1 (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_MISE_INSTALL=0 to install mise.` The proof's failure has three forms: the plan's (the file was removed); `mise 2026.11.9 was written to ~/.local/bin, but the file there now is not the one SmithAgents placed, so it was left as it is; nothing was installed`; and `mise 2026.11.9 was written to ~/.local/bin but does not run on this runtime, and it could not be removed; remove ~/.local/bin/mise before installing again`. "Other users can write" names its folder: `the home folder`, `~/.local` or `~/.local/bin`; the home and `~/.local` pass the same rule as `~/.local/bin`.
  - **The `GET` refuses what the `POST` would refuse before its first request** (this replaces Decision 20's "the home's check only"): nothing given, relative or not the user's as the home (`the daemon has no home folder`); anything already named `mise` in `~/.local/bin` that the lookup does not accept; the home, `~/.local` or `~/.local/bin` writable by other users; one of them not a folder; and a folder the daemon's user may not write, asked of the system without writing. No space left, a quota and what a sandbox refuses are known only to the install. Each is 502 `mise_install_failed` with the `POST`'s own sentence. The `GET` makes no folder, writes nothing and sets no mode.
  - **The `GET`'s handler is detached**, as the other routes that run checks are (this replaces Task 6's "not detached"): a caller that gives up does not cancel its `node --version`, which ends at its own ten seconds with its process group.
  - **A `POST` after a `GET` can still answer `install_in_progress`**: the `GET` takes no lock and says what would be installed now.
  - **The row of Task 8's guide text "mise is never installed by the daemon" is at `docs/plugins.md`'s Installing bullet**; where Task 8's Steps 2 and 4 say the `GET` answers `the daemon has no home folder` "for a home the daemon cannot use", they mean every refusal of the bullet above.



- **Nothing is downloaded and nothing is written outside the daemon's own home except as part of an install a person asked for through the route's `POST`.** Listing plugins, the new `GET`, a check, a connect and the daemon's start never download and never write there. Tests: Task 4 (`listing_checking_and_syncing_download_nothing_and_write_nothing`), Task 6 (the `GET`).
- **The one file written outside the daemon's home is `mise`, and only when it is missing** (the install's lookup, `CommandFinder::find("mise")`, finds none). A file or link named `mise` already at `~/.local/bin/mise` is never overwritten, replaced or removed, whatever it is; a partly downloaded file never has that name and is never executable; the checksum is verified before the file gets its name. Nothing else in `~/.local/bin` is read, listed, changed or removed, and the folder's own mode (and `~/.local`'s) is changed only if this install made it. (The coordinator's decision 92: an install script once removed a folder that was not SmithAgents' own.) Each case has its test in Task 3.
- **No test and no implementer ever reaches the network, runs a real `mise`, `node`, `npm`, `gh`, `agent-browser`, `claude`, `agy` or `codex` (also not with `--version`), or writes outside its own temporary folder.** The download's base address, the destination's home and the programs are all given to the code by its caller: a test gives `MiseInstaller::loopback(<its stand-in's port>, <its table>, <its TempDir>)` and a `CommandFinder` of its own folders, and no test relies on the `HOME` or `PATH` of the machine it runs on. `ManagerConfig::default()` and `MiseInstaller::default()` install no mise. Each task says how its tests are kept from the real `~/.local/bin`.
- **Installing mise is taken away from every daemon a test starts** (Task 4): `.cargo/config.toml`'s `[env]` sets `SMITHAGENTS_NO_MISE_INSTALL = "1"` for every program cargo runs, the test binaries included, so every daemon a test starts inherits it; the fake remote's daemon wrapper (`tools/test-support/src/remote.rs`, which clears the environment) exports it; a daemon with that variable set (to anything) builds `MiseInstaller::none()`. The variable can only take installing away, never say where mise comes from.
- **The tripwire** (Task 1, in the shape of the agent-providers plan's), the check behind it: a daemon that begins to install mise from the published release logs `smithagents_core::plugin::MISE_INSTALL_STARTED`; every test home that owns a daemon's log fails when it is dropped if that line is there, with no opt-out.
- **Every test start of a daemon whose plugins are read passes `--claude-bin`, `--agy-bin` and `--codex-bin`** (the agent-providers plan's rule; its tripwire fails a test that does not). **No test calls the install route (`GET` or `POST`) of a daemon it started as a process**, except for a refusal that comes before any lookup (`plugin_not_found`, `command_not_found`, `not_allowed`, `no_installer`, `command_overridden`): any other answer depends on what that computer has. Implementers never start a daemon by hand and never run the product's install by hand.
- **The download** is HTTPS to the one host `MISE_DOWNLOAD_BASE` names (`github.com`), with no credential, no cookie and no proxy, with the plugin host's user agent; it follows a redirect only to an `https` address or to the base's own origin, at most 10 (Decision 5). It is bounded in time (10 minutes for the request, its redirects and the body) and in bytes (the release file's own `size`, Decision 2). What a redirect not followed, a short body, a body longer than the file, a wrong checksum, a refused connection, a full disk and a destination that cannot be written each do is in the sentences below, each with its test in Task 3.
- **The daemon's log** never holds a secret's value or text from `secrets.toml`. What the installer logs names no path but `~/.local/bin` (in those words, never the expanded home), no address and nothing the server sent or mise printed: a failure is logged at `warn` with its `step` (`home`, `folder`, `download`, `checksum`, `write`, `proof`) and, for an I/O error, its `kind`; a success at `info`; the tripwire's line at `info`.
- **Nothing that runs today stops running.** A home with the feedback and GitHub plugins and mise present installs as today (`use --global <spec>`, nothing downloaded): the built install tests hold it, named in each task. An older app never reads the newer `POST` answer: no app calls the install route before plan 6 (`git grep -n install_plugin_command crates/app` finds nothing; the reviewer runs it), and plan 6 comes after plan 3 raises `PROTOCOL`. A newer client on an older daemon: the `POST`'s bare status is read as `installed: []`, and the `GET`'s 405 comes back as `ClientError::Api { status: 405, code: "http_405", .. }` (Tasks 6 and 7, against a stub).
- **Words.** SmithAgents. A **Workspace** is made in the app and never "runs on", "is on" or "moves to" a machine; where agents run is a **runtime**; a daemon is never a runtime. A plugin's command-line program is a **command**. A new sentence that says where something is installed or runs names the daemon's user, this runtime or this kind of machine.
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names in anything committed; paths in docs and tests are `/path/to/...` or a `TempDir`; made-up values look made up (`example-cli`, `Example CLI`).
- **No migration. No change of `smithagents_core::PROTOCOL`** (Decision 17). **No new crate:** the plugin host's `Cargo.toml` gains `sha2.workspace = true` and `rand.workspace = true` (Task 3), both already Cargo workspace dependencies in the lock, so nothing is downloaded. `unsafe_code` is forbidden. Agents that build this never install system software and never run a global `rustup update`.
- **Exact names:** `MISE_VERSION`, `MISE_DOWNLOAD_BASE`, `MISE_PLACE`, `MiseRelease { target, file, size, sha256 }`, `MISE_RELEASES`, `build_target`, `MiseInstaller::{none, published, loopback, release, destination, url, install}`, `MiseInstallError::{NoRelease, Status, Connection, TimedOut, TooLarge, Checksum, Write, Proof}`, `WriteReason::{PermissionDenied, NoSpace, NoHome, NotOurs, OthersCanWrite, FileSystem}`, `MiseInstaller::check_home` (all in `smithagents_plugin_host`); `Installed`, `InstallError::{MiseInstall, AfterInstalling, NodeFailed, NodeTimeout}`, `CommandFinder::{install_all, install_plan}`; `smithagents_core::plugin::{InstallItem, InstallPlan, InstallAnswer, MISE_INSTALL_STARTED}`; `ManagerConfig::mise`, `PluginManager::{install_plan, installing}`; `Client::install_plan`; the variable `SMITHAGENTS_NO_MISE_INSTALL`; the error code `mise_install_failed`; the wire members `will_install`, `installed`, `plugin`, and an item's `name`, `version`, `place`, `spec`.
- **Limits:** the download 10 minutes and at most the release file's `size`; at most 10 redirects; mise's `--version` (the proof, with `MISE_DISABLE_UPDATE_WARNING=1`, its standard output's first line only) and `node --version` 10 seconds each, at most 64 KiB read (the built `run_command`); `mise use --global node@lts` and `mise use --global <spec>` 10 minutes each, so one install takes at most 30 minutes; Node.js "there" is a `node` found by the lookup whose first version is at least `18.0.0`. Node.js is installed first for an `npm:` spec so that the program can run: mise installs an npm package without Node.js, but the program it installs runs on `node`, which mise's shims supply once `node` is in the global configuration (Decision 24). The `.part` file is `.mise-<16 lowercase hex digits>.part` in `~/.local/bin`, mode 0600; `mise` is mode 0755; a folder this install makes is mode 0755.
- **Sentences** (exact; `2026.11.9` is `MISE_VERSION`; `OS ARCH` is `std::env::consts::OS` and `ARCH`, as `macos aarch64`; `LABEL` is the command's `label`; `N` an exit or HTTP status):

  | Where | Text |
  | --- | --- |
  | `MiseInstallError::Status(N)`; 502 `mise_install_failed` | `mise 2026.11.9 could not be downloaded (HTTP status N); nothing was installed` |
  | `Connection` | `mise 2026.11.9 could not be downloaded (the connection failed); nothing was installed` |
  | `TimedOut` | `mise 2026.11.9 could not be downloaded within 10 minutes; nothing was installed` (Decision 3) |
  | `TooLarge` | `mise 2026.11.9 could not be downloaded: it was larger than the file mise published; nothing was installed` (Decision 2) |
  | `Checksum` | `the mise 2026.11.9 that was downloaded is not the file mise published (its SHA-256 differs), so it was deleted; nothing was installed` |
  | `Write(REASON)` | `mise could not be written to ~/.local/bin (REASON); nothing was installed`, REASON one of `permission denied`, `no space left`, `the daemon has no home folder`, `a file named mise is there that the daemon does not run`, `other users can write ~/.local/bin` (Decision 8), `a file system error` |
  | `Proof` | `mise 2026.11.9 was written to ~/.local/bin but does not run on this runtime, so it was removed; nothing was installed` |
  | `NoRelease` (never answered: the finder turns it into `MiseMissing`) | `SmithAgents has no mise for this kind of machine (OS ARCH)` |
  | `InstallError::MiseMissing`'s `Display` | `mise is not installed, and SmithAgents has no mise for this kind of machine (OS ARCH); see https://mise.jdx.dev` |
  | 409 `mise_missing` | `mise is not installed, and SmithAgents has no mise for this kind of machine (OS ARCH); install it from https://mise.jdx.dev, then try again` |
  | `NodeFailed`; 502 `install_failed` | `mise could not install Node.js (exit status N), so LABEL was not installed` (`no exit status` in place of `exit status N` when it has none) |
  | `NodeTimeout`; 502 `install_failed` | `mise could not install Node.js (it did not finish within 10 minutes), so LABEL was not installed` (Decision 13) |
  | `AfterInstalling`: its `Display`, and the route's message | the failure's own sentence (its `Display`, or the route's message for it), then `. Installed before it failed: ITEMS.`, ITEMS each item's `said()` joined by `, ` (`mise 2026.11.9`, `Node.js`) (Decision 12) |
  | `MISE_INSTALL_STARTED`, logged at `info` | `mise is not installed, so the daemon installs its published release for its own user` |
  | the installer's success, at `info` | `mise 2026.11.9 was installed into ~/.local/bin` |
  | the installer's failure, at `warn`, with `step` (and `kind`) | `mise could not be installed into ~/.local/bin` |

- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` (exit 75): run the same command again at once. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. A failing test is a real failure until shown otherwise; three unclean runs in a row, stop and report BLOCKED.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the co-author trailer your own session's instructions give. Never push, merge, amend, force, `git reset --hard` or `git stash` in any form.
- **Shared files** (`docs/plugins.md`, `crates/server/src/bin/smithagentsd.rs`, `crates/server/src/api.rs`, the plugin manager, the tests' homes) are edited exactly where each step says, adding at the end of what is extended; nothing is reordered or reformatted. When another build merges into `main` while this plan is built, `main` is merged into the branch between tasks.

## Decisions made while planning

The code is the branch as the agent-providers plan leaves it (that plan merges first, the coordinator's ruling). Where the design and the code differ, the code wins.

1. **The release is mise v2026.11.9** ("Where the three constants come from"). Cost if wrong: four rows and one constant, reviewed again.
2. **The bound in bytes is each file's published size, not 100 MB.** The design's "at most 100 MB" was its writer's guess before the files were read: the four files are 144,259,776 to 174,502,480 bytes, so every download would have failed. `MiseRelease` gains `size`, copied with the checksums; a `Content-Length` above it is refused before a byte is written, and a body is stopped one byte past it. The design's sentence said "larger than 100 MB"; it now says "larger than the file mise published". A body that ends short of the file is not the published file: the checksum's sentence, or the connection's when it ended short of its own `Content-Length`. Cost if wrong: one field per row and one sentence. **Ruled by the coordinator** (decision 96): accepted as planned.
3. **The download may take 10 minutes, not the design's 5.** **Ruled by the coordinator** (decision 96): at 5 minutes the largest file (macOS on Intel, 174.5 MB) needed about 4.7 Mbit/s; 10 needs half that, and it is the limit the same install already gives Node.js. A slower link answers `… within 10 minutes; nothing was installed`, and mise can be installed by hand. Cost if wrong: one constant and two texts.
4. **Missing, and the order.** "Missing" is the install's lookup (`find("mise")`) finding none. One install: `no_installer`, then `command_overridden` (the agent-providers plan's Decision 15), then mise (found; or `mise_missing` when this machine has no release; or installed), then Node.js, then `mise use`. Inside the installer, everything that can fail without the network comes first (the home, anything named `mise`, the folders, the folder's rule, the `.part` file), so a blocked destination costs no download.
5. **Redirects:** followed only to an `https` address, or to the base's own origin (so a test's loopback stand-in may redirect to itself), at most 10; any other is not followed, and its 3xx answers with the status sentence (`HTTP status 302`). No proxy (as every plugin request: a proxy from the environment would also take a test's loopback request elsewhere); no credential and no cookie; the plugin host's `smithagents/<version>` user agent. Cost if wrong: a person whose network forces a proxy installs mise by hand.
6. **Only two places choose where mise comes from:** `MiseInstaller::published(home)` (the constant, for the daemon) and `MiseInstaller::loopback(port, table, home)` (a test's `http://127.0.0.1:<port>`); no constructor takes an address, and no flag or variable changes it. `MiseInstaller::none()` (also `Default`, and `ManagerConfig::default()`'s) has no release and no home.
7. **The home is `HOME`**, absolute and not empty, read by the daemon binary and given to the installer: the same variable `CommandFinder::default()` searches `~/.local/bin` under, so the next lookup finds what an install placed. At the install it must be a folder the daemon's effective user owns; otherwise `the daemon has no home folder`, and nothing is written (a daemon run as root under another user's `HOME` writes no root-owned file into that user's home). So a root daemon installs into root's own home when `HOME` names it; under `sudo` with `HOME` kept (macOS's default) it answers `the daemon has no home folder`, which is safe, and the guide says "the home that `HOME` names, which the daemon's user must own" (**ruled by the coordinator**, the scan's S10). Cost if wrong: such a daemon cannot install mise.
8. **`~/.local/bin` must be a folder the daemon's user or root owns and the lookup's folder rule accepts** (`is_trusted_dir`: not writable by others, nor by its group unless root or the user owns it). **Ruled by the coordinator** (decision 96, and the scan's W3, which splits two cases): a folder the rule refuses, or one another user owns, is `WriteReason::OthersCanWrite`, REASON `other users can write ~/.local/bin`, logged with `step=folder`; a `~/.local/bin` that is not a folder at all after the folders are made (a file, a dangling link) stays `a file system error`. Another user could otherwise swap the file between its check and its run, and the lookup would never find it again.
9. **The file gets its name by a hard link, then the `.part` name is removed** (the design's "renamed"): a link never replaces anything, so a file that appears during the download is left as it was. **Ruled by the coordinator** (the scan's W1, W2 and S6):
   - The `.part` is synced, made executable through its own handle, and closed before the link and the proof (Linux refuses to run a file still open for writing, `ETXTBSY`); its device and inode are read from that handle when it is made; the guard keeps only its path, device and inode, and removes the `.part` only while that name is still that file. The proof is tried once more after "text file busy" (a fork in another of the daemon's threads can hold the file for a moment).
   - Before the link, the `.part` must still be that file; before the proof, `~/.local/bin/mise` must be a regular file, not a link, that same file, owned by the daemon's user, mode 0755. Otherwise `Proof`, and nothing that is not this install's is removed. The proof removes `mise` only while it is still the file this install placed.
   - On `EEXIST` at the link (another daemon of the same user placed its verified mise meanwhile), the install looks mise up again and goes on with the one the lookup now finds; only when it finds none is the answer `a file named mise is there that the daemon does not run`.
   - **The risk that remains:** in a `~/.local/bin` its group can write (accepted by the folder rule when the user or root owns it, as with a private group and umask 002), a member of that group can still swap `mise` in the moment between the last check and the proof's `exec`. Closing it would need running the file by its handle, which the built runner does not do.
10. **What a failed install leaves:** a folder it made stays (mode 0755, empty or as it was); a `.part` left by a daemon killed during an install of mise stays (mode 0600, or 0755 once its checksum passed), since nothing in the folder is ever listed. **Ruled by the coordinator** (decision 96): the guide says such a hidden `.mise-….part` file is safe to delete. Cost if wrong: an empty folder, or one hidden file, in `~/.local/bin`.
11. **`InstallError::MiseMissing` keeps its shape `{ install_url }`**; only its meaning and its sentences change, naming this build's kind of machine from `std::env::consts`. So `without_mise_the_error_names_its_install_page`, `install_refusals` and `install_refusals_say_why`, which the design calls false as written, stay true (an installer with no release for this machine is the default) and each gains its new sentence.
12. **What was installed before a failure** (the design says only that the sentence names it): `InstallError::AfterInstalling { installed, error }` and `. Installed before it failed: mise 2026.11.9, Node.js.` after the failure's own sentence. mise and Node.js stay installed.
13. **Node.js's time limit's sentence** (the design writes `… did not finish within 10 minutes …`): `mise could not install Node.js (it did not finish within 10 minutes), so LABEL was not installed`.
14. **Node.js "there"** is a `node` the lookup finds whose first version (read as a command's version is) is at least `18.0.0`; one whose version cannot be read is not there, so `node@lts` is installed.
15. **`install` and `install_with` stay**, as `install_all` with `MiseInstaller::none()` and its `state` only: every built caller and test keeps compiling and meaning what it meant.
16. **No test's daemon can install mise, and the tripwire checks it** (the brief's "a test that fails if the installer is ever built with the real destination under cargo test"). **Ruled by the coordinator** (the scan's W5 and S9): every daemon a test starts inherits `SMITHAGENTS_NO_MISE_INSTALL=1` from `.cargo/config.toml`'s `[env]` (or from the fake remote's wrapper) and builds `MiseInstaller::none()`, so it answers `mise_missing` and downloads nothing; a test fails if the variable is missing from the test process (Task 4). The variable only takes installing away (the design's "no flag or variable changes where mise comes from" holds), and the built `set_command_env` keeps it from every program the daemon runs. Behind it, the tripwire: only `published` logs `MISE_INSTALL_STARTED`, after this machine's release is found and before any request or write; every test home's drop fails on it with no opt-out (Task 1). `ManagerConfig::default()` and `MiseInstaller::default()` have no release and no home, so an in-process test that forgets an installer can never download or write (Tasks 2 and 4). Cost: one full rebuild the first time `[env]` changes; a developer's `cargo run` of the daemon cannot install mise either.
17. **No `PROTOCOL` change.** The route gains a `GET` and its `POST` answer changes, but no app calls the route before plan 6, which comes after plan 3's raise of the part; the client reads both `POST` answers. Cost if wrong: none for the app; a script on an older client build misreads a newer daemon's `POST`. **Ruled by the coordinator** (decision 96): no protocol number is raised.
18. **`PluginManager::install_command` answers `InstallAnswer`** (the route's answer): five built test lines read `.plugin` (Task 7 names them).
19. **The items:** mise's `name` is `mise` with `version` and `place` (the literal `~/.local/bin/mise`, never the expanded home); Node.js's `Node.js` with `spec` `node@lts`; the command's its manifest's `label` (cleaned as the manager cleans a label) with its `spec`.
20. **The `GET` takes no install lock** and installs nothing; during an install it answers what the lookups see then. **Ruled by the coordinator** (the scan's S16): where the `POST` would install mise but the home fails its check (`MiseInstaller::check_home`: none given, not a folder, not the daemon's user's), the `GET` answers the same refusal the `POST` would, `mise could not be written to ~/.local/bin (the daemon has no home folder); nothing was installed`, instead of promising an install.
21. **One reqwest client per install of mise**, built for it: installs are rare, and nothing is kept between them.
22. **An install counts as the daemon's activity.** **Ruled by the coordinator** (the scan's W4): the idle monitor counted WebSocket clients, agents, feedback submissions and waiting intents, not an install, so a local daemon with no app connected (a script or `curl` asked) stopped after 600 s idle in the middle of an install of up to 30 minutes, and dropped it. `PluginManager::installing()` joins the monitor's sum (Task 4). Remote daemons run with `--no-idle-exit` and were not affected.
23. **The proof runs `mise --version` with `MISE_DISABLE_UPDATE_WARNING=1`** and reads its standard output's first line only. **Ruled by the coordinator**, from the real measurement: without it, mise's first run in a home asks the network for its list of releases, writes a cache file and prints update warnings; with it, it asks nothing. It still makes `~/.local/state/mise`, which is mise's own and expected of a tool just installed.
24. **Node.js comes first so that the program can run, not so that it can be installed.** **Ruled by the coordinator**, from the measurement: mise 2026.11.9 installs an `npm:` package with an installer of its own, without Node.js; the program it installs ends with `exec node`, and mise's shim supplies `node` only once `node` is in the global configuration. So Task 5 stands as written, and Decision 14 judges "there". The three agent programs are no npm packages any more (decision 97: `claude`, `codex`, `agy`, mise's names for native programs that need no Node.js), so every example of an `npm:` spec here is the feedback plugin's `npm:agent-browser` or a made-up `npm:example-cli`.
25. **"Installed" is what mise installed, not that the command works.** **Ruled by the coordinator**, from the measurement (mise can exit 0 and leave a command that is not found or does not run): the `POST`'s `installed` names what mise installed; whether the command now runs is the plugin's status in the same answer, which the built install checks again after `mise use`. When that status is not `ready`, the built answer stays 200 with that status (no new code), and neither the guide nor any doc calls it a success (Task 7, Task 8).

## Review Focus

1. **Something named `mise` already in `~/.local/bin`** (the person's own script, a link, a dangling link, a folder, a file others can write, one that appears during the download): never replaced or removed; the install fails with its sentence; nothing is downloaded when it was there before (Task 3, `something_named_mise_already_there_is_never_replaced`, `one_that_appears_during_the_download_is_left_as_it_is`).
2. **A downloaded file that is not the published one** (other bytes, a short body, a body longer than the file, a connection cut mid-body): never executable, never named `mise`, never run, no `.part` left (Task 3, `a_file_that_is_not_the_published_one_is_deleted_and_never_run`, `a_body_longer_than_the_published_file_is_refused`, `a_connection_that_fails_answers_its_sentence`).
3. **A test, a listing, a check, a start or the `GET` reaching the network or the real home** (Tasks 1, 4, 6: `a_home_whose_daemon_installed_mise_fails_when_dropped_whatever_it_opted_out_of`, `the_default_config_installs_no_mise_anywhere`, `listing_checking_and_syncing_download_nothing_and_write_nothing`, `the_plan_names_what_an_install_would_install_and_installs_nothing`).
4. **The person's own `~/.local/bin`**: nothing else in it read, listed, changed or removed; its mode and `~/.local`'s unchanged; made with 0755 only when missing (Task 3, `nothing_else_in_the_person_s_folder_is_touched`, `a_missing_mise_is_downloaded_checked_placed_and_proved`).
5. **An install that fails after it installed mise or Node.js**: the sentence names what stays installed, and the next install uses that mise and downloads nothing (Tasks 4 and 5, `a_failure_after_mise_was_installed_names_it_and_mise_stays`, `without_mise_the_pinned_one_is_installed_first_and_then_used`, `mise_then_node_then_the_program_in_one_install`).

---

### Task 1: The tripwire: no test's daemon installs mise

It comes first, so that from the first commit that can install mise, a test daemon that does fails its test.

**Files:**
- Modify: `crates/core/src/plugin.rs` (`MISE_INSTALL_STARTED`, right after `AGENT_COMMAND_LOOKED_UP`)
- Modify, wherever the tree has the drop checks of `AGENT_COMMAND_LOOKED_UP` (grep it under `crates/*/tests` and `tools/`; the reviewer checks every hit):
  - shape B (the tree since `main` was merged into the branch, `858d6ac`): `tools/test-support/src/daemon.rs` (`no_mise_installed` after `no_program_looked_up`; `TestHome`'s drop), `tools/test-support/src/lib.rs` (re-exported beside `no_program_looked_up`), `tools/test-support/src/remote.rs` (`FakeRemote`'s drop), `crates/server/tests/daemon_process.rs` and `crates/server/tests/plugin_e2e.rs` (each `Daemon`'s drop);
  - shape A (the tree before that merge, should a later one bring it back): `crates/app/tests/common/mod.rs` and `crates/client/tests/common/mod.rs` (`no_mise_installed`; `TestHome`'s drops), `crates/app/tests/common/remote.rs` and the client's `FakeRemote` (their drops), and the same two server `Daemon`s.
- Test: `crates/client/tests/plugins.rs`

**Interfaces:**
- Produces:
  ```rust
  // smithagents_core::plugin
  /// What a daemon logs, at `info`, when it begins to install mise from mise's
  /// own published release into its user's home (no mise was found and a person
  /// asked for an install). No test's daemon may: every test home that owns a
  /// daemon's log fails when it is dropped if this is there, whatever its test
  /// opted out of.
  pub const MISE_INSTALL_STARTED: &str =
      "mise is not installed, so the daemon installs its published release for its own user";

  // tools/test-support/src/daemon.rs (shape B), crates/{app,client}/tests/common/mod.rs (shape A)
  /// Panics, naming `log`, when the daemon that wrote it began to install mise
  /// into this computer's user's home (MISE_INSTALL_STARTED). Called once the
  /// daemon has stopped, after `no_program_looked_up`, whatever the home opted
  /// out of; skipped while the thread panics. A log that is not there is clean;
  /// one that cannot be read fails.
  pub fn no_mise_installed(log: &Path);
  ```
  Its panic: `"{log} says \"{MISE_INSTALL_STARTED}\": a test's daemon began to install mise for this computer's user, which no test may do"`. Each drop calls it after its `no_program_looked_up` (which stays inside its `lookup_allowed` condition); the two server `Daemon`s add the same assertion to their drop's block.
- Leaves as built: `a_home_whose_daemon_looked_a_program_up_fails_when_dropped` (its last home, opted out with only the look-up line, still drops without a panic); every test that starts a daemon (nothing logs the line yet).
- **Kept from the real `~/.local/bin`:** the test writes one log line into its own `TempDir`; no daemon starts.

- [ ] **Step 1: Write the failing test** (in `crates/client/tests/plugins.rs`, after `a_home_whose_daemon_looked_a_program_up_fails_when_dropped`; the `use` of `smithagents_core::plugin` gains `MISE_INSTALL_STARTED`):

  ```rust
  #[test]
  fn a_home_whose_daemon_installed_mise_fails_when_dropped_whatever_it_opted_out_of() {
      for opted_out in [false, true] {
          let home = TestHome::new();
          std::fs::create_dir_all(home.path().join("run")).unwrap();
          let log = home.path().join("run").join("daemon.log");
          std::fs::write(&log, format!("INFO x: {MISE_INSTALL_STARTED}\n")).unwrap();
          if opted_out {
              home.allow_program_lookup();
          }
          let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(home)))
              .expect_err("the drop fails");
          let text = panic.downcast_ref::<String>().expect("a panic with text");
          assert!(text.contains(MISE_INSTALL_STARTED), "{text}");
          assert!(text.contains(&log.display().to_string()), "{text}");
      }
      assert_eq!(
          MISE_INSTALL_STARTED,
          "mise is not installed, so the daemon installs its published release for its own user"
      );
  }
  ```

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-client --test plugins a_home_whose_daemon_installed 2>&1 | tail -20`. Expected: `cannot find value MISE_INSTALL_STARTED`.

- [ ] **Step 3: Implement** the constant, `no_mise_installed` in each `common` module (or test-support), and the call in every drop of the shape the tree has.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-client --test plugins`, `cargo test -p smithagents-app --test link`, `cargo test -p smithagents-server --test daemon_process --test plugin_e2e`, `cargo test -p smithagents-test-support`. Expected: PASS, and no home's drop fails.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `test: a test's daemon that begins to install mise fails its home's drop`.

---

### Task 2: The pinned mise and the installer's shape

**Files:**
- Create: `crates/plugin-host/src/mise.rs` (the constants, `MiseRelease`, `build_target`, `MiseInstaller` without `install`; unit tests at its end)
- Modify: `crates/plugin-host/src/lib.rs` (`mod mise;`, the exports; the crate doc gains one line: the plugin host also installs mise when an install finds none)

**Interfaces:**
- Produces:
  ```rust
  // smithagents_plugin_host (mise.rs), exported from lib.rs
  /// The mise this daemon installs when none is found. Changing it is a
  /// change of these constants, reviewed: nothing is fetched at run time to
  /// decide what is trusted.
  pub const MISE_VERSION: &str = "2026.11.9";
  pub const MISE_DOWNLOAD_BASE: &str = "https://github.com/jdx/mise/releases/download";
  /// Where mise goes, as every sentence, log line and answer names it: never
  /// the expanded home.
  pub const MISE_PLACE: &str = "~/.local/bin/mise";

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct MiseRelease {
      /// The daemon's own build, `<target_os>-<target_arch>` ([`build_target`]).
      pub target: &'static str,
      /// The release's file for that target, `mise-v<version>-<platform>`.
      pub file: &'static str,
      /// Its size in bytes, as the release page lists it: the most a download reads.
      pub size: u64,
      /// Its SHA-256 in lowercase hex, copied from the release's `SHASUMS256.txt`.
      pub sha256: &'static str,
  }

  pub const MISE_RELEASES: [MiseRelease; 4] = [
      MiseRelease { target: "macos-aarch64", file: "mise-v2026.11.9-macos-arm64", size: 144_259_776,
                    sha256: "f3bb0e8cbe0217a0b52444ecc0042364563ddd1de0490313bb7e702ecab41a14" },
      MiseRelease { target: "macos-x86_64", file: "mise-v2026.11.9-macos-x64", size: 174_502_480,
                    sha256: "9ec18c3684856ee5973ede3ba4f22ca962d29965f812af7622fe06b6516adb1f" },
      MiseRelease { target: "linux-x86_64", file: "mise-v2026.11.9-linux-x64-musl", size: 161_246_480,
                    sha256: "e55de2c37a08a9dfdb3ca95490f90f914b5ef362b62761f1bb2110e5d57210f7" },
      MiseRelease { target: "linux-aarch64", file: "mise-v2026.11.9-linux-arm64-musl", size: 157_295_320,
                    sha256: "b15e52c9285a07854f4e81ec7e281625b56b0c23e4c0e8a553eb0e06fe4ae0a3" },
  ];

  /// `<std::env::consts::OS>-<std::env::consts::ARCH>`: `macos-aarch64`.
  pub fn build_target() -> String;

  /// Where mise comes from and the home it goes into. Its `Debug` names no
  /// path: `MiseInstaller { source: "published" | "loopback" | "none", releases: <n>, home: "given" | "none" }`,
  /// `source` read from `announce` (published) and the base (loopback, else none).
  #[derive(Clone)]
  pub struct MiseInstaller {
      // private: the base (`None` for `none()`), the table, the home, and
      /// Whether its install logs `MISE_INSTALL_STARTED`: true for `published` only.
      announce: bool,
  }

  impl Default for MiseInstaller { /* MiseInstaller::none() */ }

  impl MiseInstaller {
      /// Installs no mise anywhere: no release and no home. The default of the
      /// plugin manager's configuration, so a test that gives none can never
      /// download or write.
      pub fn none() -> MiseInstaller;
      /// The daemon's: `MISE_DOWNLOAD_BASE`, `MISE_RELEASES`, and the home of
      /// the user the daemon runs as (`None` when it has none). The only
      /// installer that logs `MISE_INSTALL_STARTED`.
      pub fn published(home: Option<PathBuf>) -> MiseInstaller;
      /// A test's: its loopback stand-in at `http://127.0.0.1:<port>`, its own
      /// table, its own home.
      pub fn loopback(port: u16, releases: Vec<MiseRelease>, home: PathBuf) -> MiseInstaller;
      /// The table's release for this build's machine ([`build_target`]).
      pub fn release(&self) -> Option<&MiseRelease>;
      /// `<home>/.local/bin/mise`; `None` without a home.
      pub fn destination(&self) -> Option<PathBuf>;
      /// `<base>/v<MISE_VERSION>/<file>` of this machine's release.
      pub fn url(&self) -> Option<String>;
  }
  ```
- Leaves as built: everything; nothing calls `mise.rs` yet.
- **Kept from the real `~/.local/bin`:** nothing here reads `HOME` or writes; `published` is given `/path/to/home`.

- [ ] **Step 1: Write the failing tests** (in `mise.rs`'s `mod tests`):

  ```rust
  #[test]
  fn the_pinned_release_is_named_as_mise_names_its_files() {
      assert_eq!(MISE_VERSION, "2026.11.9");
      assert!(semver::Version::parse(MISE_VERSION).is_ok());
      assert_eq!(MISE_DOWNLOAD_BASE, "https://github.com/jdx/mise/releases/download");
      let named: Vec<(&str, String)> = MISE_RELEASES.iter().map(|r| (r.target, r.file.to_owned())).collect();
      assert_eq!(named, [
          ("macos-aarch64", format!("mise-v{MISE_VERSION}-macos-arm64")),
          ("macos-x86_64", format!("mise-v{MISE_VERSION}-macos-x64")),
          ("linux-x86_64", format!("mise-v{MISE_VERSION}-linux-x64-musl")),
          ("linux-aarch64", format!("mise-v{MISE_VERSION}-linux-arm64-musl")),
      ]);
      for r in MISE_RELEASES {
          assert_eq!(r.sha256.len(), 64, "{}", r.file);
          assert!(r.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{}", r.file);
          assert!((100_000_000..300_000_000).contains(&r.size), "{}", r.file);
      }
      assert_eq!(MISE_PLACE, "~/.local/bin/mise");
  }

  #[test]
  fn the_daemon_s_installer_fetches_from_the_constant_into_the_home_it_is_given() {
      let i = MiseInstaller::published(Some("/path/to/home".into()));
      assert_eq!(i.destination(), Some(PathBuf::from("/path/to/home/.local/bin/mise")));
      match MISE_RELEASES.iter().find(|r| r.target == build_target()) {
          Some(r) => {
              assert_eq!(i.release(), Some(r));
              assert_eq!(i.url(), Some(format!("https://github.com/jdx/mise/releases/download/v2026.11.9/{}", r.file)));
          }
          None => assert_eq!((i.release(), i.url()), (None, None)),
      }
      assert_eq!(MiseInstaller::published(None).destination(), None);
      assert!(!format!("{i:?}").contains("/path/to/home"), "{i:?}");
  }

  #[test]
  fn the_default_installer_installs_nothing_anywhere() {
      for i in [MiseInstaller::default(), MiseInstaller::none()] {
          assert_eq!((i.release(), i.destination(), i.url()), (None, None, None));
      }
  }

  #[test]
  fn a_test_s_installer_is_its_loopback_stand_in_its_table_and_its_home() {
      let table = vec![MiseRelease { target: build_target().leak(), file: "mise-test", size: 3, sha256: TEST_SHA256 }];
      let i = MiseInstaller::loopback(4321, table.clone(), "/path/to/home".into());
      assert_eq!(i.url().as_deref(), Some("http://127.0.0.1:4321/v2026.11.9/mise-test"));
      assert_eq!(i.release(), table.first());
      assert_eq!(MiseInstaller::loopback(4321, Vec::new(), "/path/to/home".into()).release(), None);
  }
  ```
  (`TEST_SHA256` a made-up 64-digit hex constant of the test module.)

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --lib mise 2>&1 | tail -20`. Expected: `file not found for module mise` or `cannot find value MISE_VERSION`.

- [ ] **Step 3: Implement** as the Interfaces say, the constants exactly as written there (the reviewer checks them against "Where the three constants come from").

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-plugin-host --lib mise`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(plugin-host): the pinned mise release, its four files, their sizes and SHA-256`.

---

### Task 3: Download, check, place and prove

**Files:**
- Modify: `crates/plugin-host/src/mise.rs` (`WriteReason`, `MiseInstallError`, `MiseInstaller::{check_home, install}`; private `follows`, `write_reason`, `own_home`, `copy_checked`, `placed_is_ours`, `proof_retries`, the `.part` guard; unit tests)
- Modify: `crates/plugin-host/src/lib.rs` (exports), `crates/plugin-host/Cargo.toml` (`rand.workspace = true` and `sha2.workspace = true`, after `semver`), `crates/plugin-host/src/http.rs` (`USER_AGENT` becomes `pub(crate)`), `crates/plugin-host/src/commands.rs` (`effective_uid` (under `cfg(unix)`), both `cfg` variants of `is_trusted_dir`, and `first_version` become `pub(crate)`)
- Create: `crates/plugin-host/tests/common/stand_in.rs` (`pub mod stand_in;` in `tests/common/mod.rs`), `crates/plugin-host/tests/mise.rs`

**Interfaces:**
- Consumes: Task 2's `MiseInstaller`, constants and `build_target`; `commands.rs`'s `command_at`, `first_version`, `is_trusted_dir`, `effective_uid`; `secrets.rs`'s `run_command`, `FirstLine`, `COMMAND_TIMEOUT`; Task 1's `MISE_INSTALL_STARTED`.
- Produces:
  ```rust
  // smithagents_plugin_host (mise.rs), exported from lib.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
  pub enum WriteReason {
      #[error("permission denied")] PermissionDenied,
      #[error("no space left")] NoSpace,
      #[error("the daemon has no home folder")] NoHome,
      #[error("a file named mise is there that the daemon does not run")] NotOurs,
      /// A folder the lookup's folder rule refuses, or one another user owns.
      #[error("other users can write ~/.local/bin")] OthersCanWrite,
      #[error("a file system error")] FileSystem,
  }

  /// Why mise was not installed. Each `Display` is a fixed sentence of the
  /// Global Constraints: nothing the server sent or mise printed, no path but
  /// `~/.local/bin`.
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  pub enum MiseInstallError {
      NoRelease, Status(u16), Connection, TimedOut, TooLarge, Checksum, Write(WriteReason), Proof,
  }

  impl MiseInstaller {
      /// The home's check, step 3 below: a home given, a folder, owned by the
      /// daemon's effective user; else `Write(NoHome)`. Reads metadata only.
      pub fn check_home(&self) -> Result<(), MiseInstallError>;
      /// Installs mise for the daemon's user and answers where it is
      /// (`<home>/.local/bin/mise`). Run only when an install found no mise.
      pub async fn install(&self) -> Result<PathBuf, MiseInstallError>;
  }

  // crates/plugin-host/tests/common/stand_in.rs
  pub enum Reply {
      /// 200 with `Content-Length`.
      File(Vec<u8>),
      /// 200, `Transfer-Encoding: chunked`, ended properly.
      Chunked(Vec<u8>),
      /// That status, with a body of its own holding `5ecret`.
      Status(u16, &'static str),
      /// 302 to that `Location`.
      Redirect(String),
      /// `Content-Length: length`, then `sent`, then the connection is held open.
      Stall { length: u64, sent: Vec<u8> },
      /// `Content-Length: length`, then `sent` (shorter), then the connection is closed.
      CutShort { length: u64, sent: Vec<u8> },
  }
  /// A loopback stand-in for mise's release host, written by hand: one request
  /// per connection, answered by `reply(<its path>)`; every request's head kept.
  pub struct StandIn { pub port: u16 /* , the heads */ }
  impl StandIn {
      pub async fn start(reply: impl Fn(&str) -> Reply + Send + Sync + 'static) -> StandIn;
      pub fn paths(&self) -> Vec<String>;
      /// Each request's head, as it arrived.
      pub fn heads(&self) -> Vec<String>;
  }
  /// A fake mise's bytes: every run appends its arguments, one per line, to
  /// `log`; then `--version` writes `MISE_DISABLE_UPDATE_WARNING`'s value (or
  /// `unset`) and a line break to `<log>.env` (`mise.log.env`) and prints
  /// `version_line`, and any other run runs `then`.
  pub fn served_mise(log: &Path, version_line: &str, then: &str) -> Vec<u8>;
  /// The test's one release, for this build's machine: `mise-test`, the bytes'
  /// length and SHA-256 (its strings leaked, as the table's are `'static`).
  pub fn release_of(bytes: &[u8]) -> MiseRelease;
  /// The names in `dir`, sorted (a test's own folder only).
  pub fn names_in(dir: &Path) -> Vec<String>;
  ```
- Leaves as built: every test of `tests/commands.rs` (nothing in `commands.rs` changes but three items made `pub(crate)`).
- **Kept from the real `~/.local/bin`:** every installer in these tests is `MiseInstaller::loopback(<the stand-in's port>, …, <a TempDir>)`; the one `published` installer a unit test builds has the home `/path/to/home` and its `install` is never called; the stand-in is on 127.0.0.1.

- [ ] **Step 1: Write the failing tests.** In `tests/mise.rs` (`#![cfg(unix)]`; helpers `bin(home) = home.join(".local/bin")`, `mode(path)`, `names_in(dir)` sorted (in `tests/common/stand_in.rs`, since Task 4's tests use it too), `is_root()` by `rustix::process::geteuid().is_root()`, and `served(home, then)` building the stand-in, the bytes and the installer):

  ```rust
  #[tokio::test]
  async fn a_missing_mise_is_downloaded_checked_placed_and_proved() {
      let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      let log = work.path().join("mise.log");
      let bytes = served_mise(&log, &format!("{MISE_VERSION} macos-arm64 (2026-11-16)"), "exit 0");
      let file = bytes.clone();
      let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
      let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

      let placed = mise.install().await.unwrap();

      let bin = bin(home.path());
      assert_eq!(placed, bin.join("mise"));
      assert_eq!(std::fs::read(&placed).unwrap(), bytes);
      assert_eq!(mode(&placed), 0o755);
      assert_eq!((mode(&home.path().join(".local")), mode(&bin)), (0o755, 0o755), "made, so 0755");
      assert_eq!(names_in(&bin), ["mise"], "no .part left");
      assert_eq!(stand.paths(), [format!("/v{MISE_VERSION}/mise-test")]);
      let head = stand.heads()[0].to_ascii_lowercase();
      for header in ["authorization:", "cookie:", "proxy-authorization:"] {
          assert!(!head.contains(header), "{head}");
      }
      assert!(head.contains("user-agent: smithagents/"), "{head}");
      assert_eq!(std::fs::read_to_string(&log).unwrap(), "--version\n", "proved, nothing else run");
      assert_eq!(std::fs::read_to_string(work.path().join("mise.log.env")).unwrap(), "1\n",
                 "the proof runs with MISE_DISABLE_UPDATE_WARNING=1");
  }
  ```

  And, each in the same shape (a fresh `TempDir` home, the assertions as written):

  - `a_file_that_is_not_the_published_one_is_deleted_and_never_run`: the table holds `bytes`; the stand-in serves, in turn, `bytes` with one byte of its version line changed (`Reply::File`) and its first half (`Reply::Chunked`). Each: `Err(MiseInstallError::Checksum)`, its `to_string()` the `Checksum` sentence, `names_in(&bin)` empty, and `!log.exists()` (never run).
  - `a_body_longer_than_the_published_file_is_refused`: `bytes` plus one byte, as `Reply::File` (refused at its `Content-Length`) and as `Reply::Chunked` (stopped one byte past the size). Each: `Err(MiseInstallError::TooLarge)`, the `TooLarge` sentence, nothing in the folder, never run.
  - `an_http_status_answers_its_sentence`: `Reply::Status(404, "Not Found")` and `(500, "Internal Server Error")`: `Err(MiseInstallError::Status(404))` and `(500)`, `"mise 2026.11.9 could not be downloaded (HTTP status 404); nothing was installed"`; neither the error's `Debug`, its `Display` nor the test binary's log holds `5ecret`.
  - `a_connection_that_fails_answers_its_sentence`: a port nothing listens on (a `std::net::TcpListener` bound to `127.0.0.1:0`, its port read, then dropped), and `Reply::CutShort { length: bytes.len(), sent: <the first half> }`: each `Err(MiseInstallError::Connection)`, its sentence, nothing in the folder.
  - `a_download_that_passes_ten_minutes_is_stopped` (`#[tokio::test(start_paused = true)]`): `Reply::Stall { length: bytes.len(), sent: <10 bytes> }`: `Err(MiseInstallError::TimedOut)`, `"mise 2026.11.9 could not be downloaded within 10 minutes; nothing was installed"`, nothing in the folder. What it proves: that the download's time limit is answered `TimedOut` and leaves nothing behind. (A paused clock skips ahead as soon as the runtime waits on the loopback connection, so the limit may fire before the stand-in has read the request; the test does not claim that a stall in mid-body is what was cut.)
  - `a_redirect_is_followed_only_to_the_base_itself_or_to_https`: a stand-in that answers `/v2026.11.9/mise-test` with `Reply::Redirect("/moved/mise-test")` and `/moved/mise-test` with the file installs it, its `paths()` the two; a second that redirects to `http://127.0.0.1:<another stand-in's port>/elsewhere` answers `Err(MiseInstallError::Status(302))`, the other stand-in's `paths()` empty, nothing in the folder.
  - `something_named_mise_already_there_is_never_replaced`: in a fresh home each, `~/.local/bin/mise` is the person's own script (0755), a file others can write (0777), a link to that script, a dangling link, an empty folder. Each: `Err(MiseInstallError::Write(WriteReason::NotOurs))`, `"mise could not be written to ~/.local/bin (a file named mise is there that the daemon does not run); nothing was installed"`; its `symlink_metadata` (kind, mode, length, modified time), its link target and its bytes as before; `stand.paths()` empty (nothing downloaded); no `.part` in the folder.
  - `one_that_appears_during_the_download_is_left_as_it_is`: the stand-in's `reply` writes the person's script at `~/.local/bin/mise` before it answers the file: `Err(MiseInstallError::Write(WriteReason::NotOurs))`, the script's bytes and mode as written, `names_in(&bin) == ["mise"]` (no `.part`).
  - `nothing_else_in_the_person_s_folder_is_touched`: the test makes `~/.local` (0700) and `~/.local/bin` (0750) with a file `other` (0700, its modified time set to a fixed made-up time): after a success, `mode(.local) == 0o700`, `mode(bin) == 0o750`, `other`'s bytes, mode and modified time as before, `names_in(&bin) == ["mise", "other"]`.
  - `a_folder_the_daemon_cannot_write_answers_permission_denied` (returns at once under `is_root()`, saying why in a comment: root writes anyway): `~/.local/bin` mode 0555: `Err(MiseInstallError::Write(WriteReason::PermissionDenied))`, its sentence, the folder empty, its mode still 0555, `stand.paths()` empty; the test sets 0755 again at its end so its `TempDir` can be removed.
  - `a_folder_others_can_write_is_refused`: `~/.local/bin` mode 0777: `Err(MiseInstallError::Write(WriteReason::OthersCanWrite))`, `"mise could not be written to ~/.local/bin (other users can write ~/.local/bin); nothing was installed"`, the folder empty, its mode still 0777, nothing downloaded. Then, in a fresh home, `~/.local/bin` a dangling link: `Err(MiseInstallError::Write(WriteReason::FileSystem))`, `"mise could not be written to ~/.local/bin (a file system error); nothing was installed"`, the link as it was, nothing downloaded.
  - `a_home_that_is_not_there_is_no_home`: the home a path in the `TempDir` that does not exist, then a file: `Err(MiseInstallError::Write(WriteReason::NoHome))`, `"mise could not be written to ~/.local/bin (the daemon has no home folder); nothing was installed"`, the path still not there (or still the file), nothing downloaded.
  - `a_mise_that_does_not_prove_itself_is_removed`: a served mise whose `--version` prints `9.9.9 other`, then one whose first line is `#!/nonexistent/interpreter`: each `Err(MiseInstallError::Proof)`, `"mise 2026.11.9 was written to ~/.local/bin but does not run on this runtime, so it was removed; nothing was installed"`, `names_in(&bin)` empty; the first's log `"--version\n"` (proved, never used).
  - `the_log_names_no_path_but_the_folder`: after one success and one `Checksum` failure, the test binary's log (one global subscriber, as `tests/commands.rs`'s `logs()`) holds `mise 2026.11.9 was installed into ~/.local/bin` and `step=checksum`, and no line of the plugin host's own (target `smithagents_plugin_host`, which is what the daemon writes at its level) holds either home's path or `127.0.0.1`. (The capture records every crate at `TRACE`, and the HTTP library's own `debug` line names the address it connects to; the daemon does not write that level.)

  In `mise.rs`'s `mod tests`:

  ```rust
  #[test]
  fn a_redirect_is_followed_to_https_or_to_the_base_s_own_origin_ten_times_at_most() {
      let url = |s: &str| reqwest::Url::parse(s).unwrap();
      let github = url(MISE_DOWNLOAD_BASE);
      // As measured: github.com sends the download on to release-assets.githubusercontent.com.
      assert!(follows(&github, &url("https://release-assets.githubusercontent.com/x?sig=1"), 0));
      assert!(follows(&github, &url("https://release-assets.githubusercontent.com/x"), 9));
      assert!(!follows(&github, &url("https://release-assets.githubusercontent.com/x"), 10), "the eleventh");
      assert!(!follows(&github, &url("http://release-assets.githubusercontent.com/x"), 0));
      let test = url("http://127.0.0.1:4321");
      assert!(follows(&test, &url("http://127.0.0.1:4321/moved"), 0));
      assert!(!follows(&test, &url("http://127.0.0.1:4322/moved"), 0));
      assert!(!follows(&test, &url("http://localhost:4321/moved"), 0));
  }

  #[test]
  fn a_write_error_is_said_by_its_kind() {
      use std::io::{Error, ErrorKind as K};
      for (kind, reason) in [
          (K::PermissionDenied, WriteReason::PermissionDenied),
          (K::ReadOnlyFilesystem, WriteReason::PermissionDenied),
          (K::StorageFull, WriteReason::NoSpace),
          (K::QuotaExceeded, WriteReason::NoSpace),
          (K::FileTooLarge, WriteReason::NoSpace),
          (K::NotADirectory, WriteReason::FileSystem),
          (K::Other, WriteReason::FileSystem),
      ] {
          assert_eq!(write_reason(&Error::from(kind)), reason, "{kind:?}");
      }
  }

  #[tokio::test]
  async fn a_full_disk_stops_the_write_and_the_part_file_goes() {
      // `copy_checked` into a writer that fails with StorageFull after 4 bytes:
      assert_eq!(copied.unwrap_err(), MiseInstallError::Write(WriteReason::NoSpace));
      // the `.part` guard, dropped before it was placed, removes its file; once placed, it does not
  }

  #[test]
  fn a_home_is_the_daemon_s_only_when_its_user_owns_it() {
      // a TempDir: own_home(dir, its uid) is true; own_home(dir, its uid + 1) false;
      // a file, and a path not there, false
  }

  #[tokio::test]
  async fn only_the_published_installer_announces_its_install() {
      // `MiseInstaller { announce: true, ..MiseInstaller::loopback(<a port nothing listens on>, <a table for this machine>, <a TempDir whose .local/bin/mise is a folder>) }`:
      // install() is Err(Write(NotOurs)) before any request, and the log holds MISE_INSTALL_STARTED once;
      // the same with announce false: not at all; the same with announce true and an empty table:
      // Err(NoRelease), and not at all (no install began).
      assert!(MiseInstaller::published(None).announce && !MiseInstaller::loopback(1, Vec::new(), "/path/to/home".into()).announce);
  }

  #[test]
  fn the_proof_is_tried_again_only_after_text_file_busy() {
      use std::io::{Error, ErrorKind as K};
      assert!(proof_retries(&RunError::Spawn(Error::from(K::ExecutableFileBusy))));
      for other in [RunError::Spawn(Error::from(K::NotFound)), RunError::Timeout, RunError::TooMuchOutput] {
          assert!(!proof_retries(&other), "{other:?}");
      }
  }

  #[test]
  fn the_proof_runs_only_the_file_this_install_placed() {
      // In a TempDir: a file written and linked as steps 7 to 11 do, its device and inode kept
      // (`Placed`): placed_is_ours(path, &placed, its uid) is true at mode 0755;
      // false at mode 0775, for another uid, for a link to it, and once the name
      // was replaced by another file (a second file written beside it, then renamed over it).
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test mise 2>&1 | tail -20`. Expected: `no method named install`.

- [ ] **Step 3: Implement `MiseInstaller::install`**, in this order, each failure answered and logged as the Global Constraints say:
  1. The release for this machine, else `NoRelease` (nothing is logged: no install began).
  2. When the installer announces (`published` only), log `MISE_INSTALL_STARTED` at `info`: after the release is found, before any request or write.
  3. The home: `check_home` (given, a folder by `std::fs::metadata`, and owned by the effective user, `own_home(home, effective_uid())`), else `Write(NoHome)` (`step=home`).
  4. `std::fs::symlink_metadata(<home>/.local/bin/mise)`: `NotFound` goes on; anything there is `Write(NotOurs)`; any other error is `Write(write_reason(&e))` (each `step=write`). Nothing is read in the folder but that one name.
  5. `~/.local`, then `~/.local/bin`: `std::fs::DirBuilder` with `DirBuilderExt::mode(0o755)`; one this install made then gets `set_permissions(0o755)` (to undo a stricter umask; created at 0755, it is never wider for a moment, whatever the umask); `AlreadyExists` is left exactly as it is (a link to a folder is followed, never changed); any other error is `Write(write_reason(&e))`.
  6. The folder, links followed: not a folder (its `metadata` fails, or `!is_dir()`: a file, a dangling link) is `Write(FileSystem)`; a folder owned by neither the effective user nor root, or one `is_trusted_dir` refuses, is `Write(OthersCanWrite)` (each `step=folder`).
  7. The `.part`: `.mise-<16 lowercase hex digits>.part` in the folder (eight random bytes drawn as `crates/server/src/lifecycle.rs` draws the daemon's token), opened `create_new` with mode 0600 (`tokio::fs::OpenOptions` and its Unix `mode`); its device and inode read from that handle at once; a guard that keeps only the path, the device and the inode, and whose `Drop` removes the `.part` unless it was placed, and only while `symlink_metadata` of that name still shows that device and inode.
  8. Within one `tokio::time::timeout` of 10 minutes (`TimedOut`): a `reqwest::Client` built with `.redirect(Policy::custom(…))` (`follows(base, to, <redirects already followed>)`, counted from `Attempt::previous`, whose exact meaning the implementer reads in reqwest's own source in the Cargo registry; else `attempt.stop()`), `.no_proxy()` and `.user_agent(USER_AGENT)`; `GET <url>`; a status that is not a success is `Status(code)`; a `content_length()` above the release's `size` is `TooLarge`; then `copy_checked`: each `chunk()` written to the `.part` and added to a `sha2::Sha256`, `TooLarge` as soon as more than `size` bytes came; a `reqwest` error is `Connection` (its `Display`, which holds the address, is never logged), a write error `Write(write_reason(&e))`; then `sync_all`.
  9. The SHA-256 in lowercase hex equal to the release's, else the handle is closed, the guard removes the file and the answer is `Checksum`.
  10. Through the same handle: `set_permissions(0o755)` (an `fchmod`, so the mode goes to the file that was checked, not to whatever the name holds); then the handle is dropped, so the file is closed before anything can run it (Linux refuses to run a file still open for writing: `ETXTBSY`).
  11. `symlink_metadata(<part>)` must still show the device and inode of step 7, else `Write(FileSystem)`; `std::fs::hard_link(<part>, <folder>/mise)`: `AlreadyExists` is `Write(NotOurs)` (the finder then looks mise up again, Task 4), any other error `Write(write_reason(&e))`; the `.part` name removed; the guard marked placed.
  12. Before the proof, `placed_is_ours(<folder>/mise, &placed, effective_uid())`: `symlink_metadata` shows a regular file (not a link) with the device and inode of step 7, owned by the effective user, mode 0755. Otherwise the answer is `Proof`, and nothing is removed.
  13. The proof: `run_command(command_at(&mise, &["--version".to_string()]), &[], &[("MISE_DISABLE_UPDATE_WARNING", "1")], COMMAND_TIMEOUT, FirstLine)`, so mise neither asks the network for its releases nor prints update warnings, and only the first line of its standard output is read (its standard error is discarded, as for every command); a start that fails with `ExecutableFileBusy` is tried once more after 100 ms (`proof_retries`). Its `first_version` must equal `MISE_VERSION`. Otherwise `<folder>/mise` is removed only while `placed_is_ours` still holds, and the answer is `Proof`.
  14. Log the success at `info`; answer `<folder>/mise`.

  `follows(base, to, followed)`: `followed < 10` and (`to.scheme() == "https"` or `to.origin() == base.origin()`). Where other platforms have no counterpart (`own_home`'s owner, the folder's owner, the `.part`'s mode, device and inode, `placed_is_ours`), the code follows `commands.rs`'s pattern: the Unix rule under `cfg(unix)`, a plain folder or file check elsewhere. `write_reason`: `PermissionDenied`, `ReadOnlyFilesystem` give `PermissionDenied`; `StorageFull`, `QuotaExceeded`, `FileTooLarge` give `NoSpace`; any other `FileSystem`. `copy_checked` takes the body as a source of chunks (the response in the daemon, a list of chunks in its unit test) and any `tokio::io::AsyncWrite`. The stand-in is written by hand over `tokio::net::TcpListener` (as `crates/client/tests/answer_limits.rs` writes its server): it reads each request's head up to its blank line, keeps it, answers with `Connection: close`, and for `Stall` holds the stream until the test ends.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-plugin-host --test mise` and `cargo test -p smithagents-plugin-host --lib mise`, then `cargo test -p smithagents-plugin-host`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(plugin-host): mise is downloaded, checked against its SHA-256, placed in ~/.local/bin and proved`.

---

### Task 4: An install installs mise first when it is missing

The plugin host, the manager, the route's sentences and the daemon change together, so that no commit answers "no mise for this kind of machine" on a kind of machine that has one.

**Files:**
- Modify: `crates/core/src/plugin.rs` (`InstallItem`, after `MISE_INSTALL_STARTED`; a unit test)
- Modify: `crates/plugin-host/src/commands.rs` (`Installed`; `InstallError::{MiseInstall, AfterInstalling}`; `MiseMissing`'s doc and `Display`; `CommandFinder::install_all`; `install` and `install_with` through it; `MISE_INSTALL_URL`'s doc, now "the page `mise_missing` points to on a kind of machine SmithAgents has no mise for"; the module doc's install sentence), `crates/plugin-host/src/lib.rs` (exports)
- Modify: `crates/server/src/api.rs` (`install_error`: `mise_missing`'s message, `MiseInstall` as 502 `mise_install_failed`, `AfterInstalling`)
- Modify: `crates/server/src/plugins/manager.rs` (`ManagerConfig` gains `mise: MiseInstaller`, `Default` gives `MiseInstaller::none()`; `Inner` gains `mise`; `PluginManager::installing`, after `install_command`), `crates/server/src/plugins/manager/commands.rs` (`install` calls `install_all` with `&inner.mise`)
- Modify: `crates/server/src/bin/smithagentsd.rs` (`NO_MISE_INSTALL`, `user_home` and `mise_installer`; `run` builds `mise_installer(std::env::var_os(NO_MISE_INSTALL), std::env::var_os("HOME"))` and passes it to `start_plugins`, which puts it in `ManagerConfig`; `start_plugins`' doc; the idle monitor's sum gains `usize::from(<a clone of the manager>.installing())`; unit tests)
- Modify: `.cargo/config.toml` (a `[env]` table after `[alias]`: `SMITHAGENTS_NO_MISE_INSTALL = "1"`, with a comment: every program cargo runs, the tests and the daemons they start among them, has installing mise taken away), `tools/test-support/src/remote.rs` (`wrapper()` exports `SMITHAGENTS_NO_MISE_INSTALL=1` beside `FAKE_CLAUDE_FIXTURE`, since the fake remote clears the environment; its doc says so)
- Test: `crates/plugin-host/tests/commands.rs` (`mod common;` and `use common::stand_in::…`; new tests; one line in `without_mise_the_error_names_its_install_page`), `crates/server/tests/plugin_api.rs` (the helpers below; new tests; one line in `install_refusals_say_why`), `crates/server/tests/plugin_manager.rs` (one test), `crates/server/tests/daemon_process.rs` (one test)

**Interfaces:**
- Consumes: Tasks 2 and 3 (`MiseInstaller`, `MiseInstallError`, `MISE_VERSION`, `MISE_PLACE`).
- Produces:
  ```rust
  // smithagents_core::plugin
  /// One thing an install installs, as the install route names it.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct InstallItem {
      /// `mise`, `Node.js`, or the command's label.
      pub name: String,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub version: Option<String>,
      /// Where it goes, as a person reads it (`~/.local/bin/mise`); mise's only.
      #[serde(default, skip_serializing_if = "Option::is_none")] pub place: Option<String>,
      /// What `mise use --global` is given.
      #[serde(default, skip_serializing_if = "Option::is_none")] pub spec: Option<String>,
  }
  impl InstallItem {
      pub fn mise(version: &str, place: &str) -> InstallItem;   // name "mise"
      pub fn node(spec: &str) -> InstallItem;                   // name "Node.js"
      pub fn command(label: &str, spec: &str) -> InstallItem;
      /// As a sentence names it: `mise 2026.11.9`, `Node.js`, the label.
      pub fn said(&self) -> String;
  }

  // smithagents_plugin_host (commands.rs), exported from lib.rs
  /// What an install did.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Installed {
      /// The command's state, checked again after it.
      pub state: CommandState,
      /// What it installed, in order: mise, Node.js, the command.
      pub installed: Vec<InstallItem>,
  }
  pub enum InstallError {
      // as built: NoMiseSpec, Failed { status }, Timeout, Overridden { flag }, and:
      /// No mise was found, and the installer has no release for this build's
      /// kind of machine. (Its shape is as built.)
      MiseMissing { install_url: String },
      /// No mise was found and it could not be installed: nothing was installed.
      MiseInstall(MiseInstallError),
      /// `error` came after this install installed `installed` (mise, Node.js),
      /// which stay installed.
      AfterInstalling { installed: Vec<InstallItem>, error: Box<InstallError> },
  }
  impl CommandFinder {
      /// Installs `decl`: `NoMiseSpec`, then `Overridden`, as `install_with`
      /// refuses; then mise when `find("mise")` finds none (`MiseMissing` when
      /// `mise` has no release for this machine, `MiseInstall` when it fails;
      /// on `MiseInstall(Write(NotOurs))` it looks mise up again and goes on
      /// with the one it now finds, installing nothing, else answers that error);
      /// then `mise use --global <spec>` with the found or installed mise, as
      /// built (10 minutes, output discarded, no variable of `env`); then
      /// `check_with(decl, env)`. Run only when a person asks.
      pub async fn install_all(&self, decl: &CommandDecl, env: &[(&str, &str)], mise: &MiseInstaller)
          -> Result<Installed, InstallError>;
      // install(decl) and install_with(decl, env): as built, now
      // `install_all(decl, env, &MiseInstaller::none())` and its `state`.
  }

  // smithagents_server::plugins
  pub struct ManagerConfig { /* as built, and */ pub mise: MiseInstaller }
  impl PluginManager {
      /// Whether an install runs now (the manager's `installing` flag): the
      /// daemon's idle monitor counts it as activity.
      pub fn installing(&self) -> bool;
  }

  // bin/smithagentsd.rs
  /// Set (to anything), the daemon never installs mise: its installer is
  /// `MiseInstaller::none()`, and a missing mise answers `mise_missing`.
  const NO_MISE_INSTALL: &str = "SMITHAGENTS_NO_MISE_INSTALL";
  /// The home of the user the daemon runs as: `HOME`, when it is set, not
  /// empty and absolute.
  fn user_home(home: Option<OsString>) -> Option<PathBuf>;
  /// `MiseInstaller::none()` when `no_install` is set, whatever its value;
  /// else `MiseInstaller::published(user_home(home))`.
  fn mise_installer(no_install: Option<OsString>, home: Option<OsString>) -> MiseInstaller;
  async fn start_plugins(paths: &Paths, store: &Store, bus: &EventBus, commands: CommandFinder,
                         mise: MiseInstaller) -> Result<(PluginManager, SecretsService), Box<dyn Error>>;
  ```
- `install_error`: `MiseMissing { install_url }` is 409 `mise_missing` with its new message; `MiseInstall(MiseInstallError::NoRelease)` is answered as `MiseMissing` would be (`install_all` never returns it: it answers `MiseMissing`); any other `MiseInstall(e)` is 502 `mise_install_failed` with `e.to_string()`; `AfterInstalling { installed, error }` is `error`'s status and code, its message followed by `. Installed before it failed: ` and the items' `said()` joined by `, `, then `.`. The manager's log line for a failed install (`the command was not installed: {e}`) stays as built.
- Leaves as built (each passes unchanged): in `tests/commands.rs`, `install_runs_mise_use_global_with_the_spec_then_checks_again`, `the_spec_reaches_mise_as_one_argument`, `without_a_valid_mise_spec_nothing_runs`, `a_failing_install_reports_its_exit_status_and_nothing_it_printed`, `an_install_that_runs_for_ten_minutes_is_stopped`, `a_timed_out_install_leaves_no_process_behind`, `no_smithagents_variable_reaches_a_command_or_mise`, `a_mise_that_cannot_start_is_logged_with_its_error_kind`, `an_overridden_command_is_never_installed`, `the_check_after_an_install_is_given_the_caller_s_variables_and_mise_none`; in `plugin_api.rs`, `installing_a_command_runs_mise_use_global_and_the_plugin_becomes_ready` (the answer is still the plugin's status), `a_failing_install_answers_with_its_exit_status_and_nothing_mise_printed`, `an_install_is_refused_while_a_flag_gives_the_command_s_file`, `a_second_install_waits_for_the_first_to_end`, `a_client_that_drops_an_install_request_does_not_cancel_it`; in `plugin_manager.rs`, `installing_a_command_runs_mise_and_the_plugin_runs_at_once`, `install_refusals`, `one_install_at_a_time_released_after_a_timeout_and_a_failure`; every install test of `feedback_plugin.rs`, `agent_providers.rs` and `secret_providers.rs`; `daemon_process.rs`'s `the_program_flags_give_the_agent_providers_their_files`. These are a home with mise present: it installs as today.
- Leaves as built, too: the idle exit of a daemon with nothing running (`daemon_process.rs`'s `daemon_exits_and_removes_lockfile_when_idle` and `sigterm_and_the_idle_exit_stop_both_listeners`): `installing()` is false then.
- **Kept from the real `~/.local/bin`:** plugin-host tests give `MiseInstaller::loopback(<stand-in>, …, <TempDir>)` and a finder of their folders; server tests give `ManagerConfig { mise: MiseInstaller::loopback(…), .. }` or the default, `MiseInstaller::none()`; the daemon's `published` installer is built only in `run`, which no test calls in-process, and every daemon a test starts has `SMITHAGENTS_NO_MISE_INSTALL` from `.cargo/config.toml` (or the fake remote's wrapper), so it builds `MiseInstaller::none()`; a test's daemon that began an install of mise all the same fails its home's drop (Task 1).

- [ ] **Step 1: Write the failing tests.** In `crates/core/src/plugin.rs`:

  ```rust
  #[test]
  fn an_install_item_says_only_what_it_has() {
      let json = |i: &InstallItem| serde_json::to_value(i).unwrap();
      let mise = InstallItem::mise("2026.11.9", "~/.local/bin/mise");
      let node = InstallItem::node("node@lts");
      let browser = InstallItem::command("agent-browser", "npm:agent-browser");
      assert_eq!(json(&mise), serde_json::json!({"name": "mise", "version": "2026.11.9", "place": "~/.local/bin/mise"}));
      assert_eq!(json(&node), serde_json::json!({"name": "Node.js", "spec": "node@lts"}));
      assert_eq!(json(&browser), serde_json::json!({"name": "agent-browser", "spec": "npm:agent-browser"}));
      assert_eq!([mise.said(), node.said(), browser.said()], ["mise 2026.11.9", "Node.js", "agent-browser"]);
      for item in [mise, node, browser] {
          assert_eq!(serde_json::from_value::<InstallItem>(json(&item)).unwrap(), item);
      }
  }
  ```

  In `tests/commands.rs` (`gh` is `decl("gh", Some("2.40.0"), &[("mise", "gh")])`, labelled `GitHub CLI`; `home` a `TempDir`; `log` a file in another `TempDir`):

  ```rust
  #[tokio::test]
  async fn with_mise_found_nothing_is_downloaded() {
      // fake_mise(dir, creates_gh(dir)); a stand-in answering 500; loopback(stand, [release_of(b"unused")], home)
      let done = finder(&dir).install_all(&gh, &[], &mise).await.unwrap();
      assert_eq!(done.installed, [InstallItem::command("GitHub CLI", "gh")]);
      assert!(matches!(done.state, CommandState::Ready { .. }), "{:?}", done.state);
      assert_eq!(mise_args(dir.path()).as_deref(), Some("use\n--global\ngh\n"));
      assert!(stand.paths().is_empty());
      assert!(!home.path().join(".local").exists());
  }

  #[tokio::test]
  async fn without_mise_the_pinned_one_is_installed_first_and_then_used() {
      // no mise in `dir`; the stand-in serves served_mise(&log, MISE_VERSION, &creates_gh(dir))
      let done = finder(&dir).install_all(&gh, &[], &mise).await.unwrap();
      assert_eq!(done.installed, [InstallItem::mise(MISE_VERSION, MISE_PLACE), InstallItem::command("GitHub CLI", "gh")]);
      assert!(matches!(done.state, CommandState::Ready { .. }));
      assert_eq!(fs::read_to_string(&log).unwrap(), "--version\nuse\n--global\ngh\n");
      // The next install finds the mise it placed, and downloads nothing.
      let both = CommandFinder::new(vec![dir.path().into(), home.path().join(".local/bin")]);
      let again = both.install_all(&gh, &[], &mise).await.unwrap();
      assert_eq!(again.installed, [InstallItem::command("GitHub CLI", "gh")]);
      assert_eq!(stand.paths().len(), 1);
  }

  #[tokio::test]
  async fn without_mise_and_without_a_release_for_this_machine_mise_is_missing() {
      // loopback(stand, Vec::new(), home)
      let err = finder(&dir).install_all(&gh, &[], &mise).await.unwrap_err();
      assert_eq!(err, InstallError::MiseMissing { install_url: "https://mise.jdx.dev".into() });
      assert_eq!(err.to_string(), format!(
          "mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); see https://mise.jdx.dev",
          std::env::consts::OS, std::env::consts::ARCH));
      assert!(stand.paths().is_empty());
      assert!(!home.path().join(".local").exists());
  }

  #[tokio::test]
  async fn a_mise_that_cannot_be_installed_installs_nothing_else() {
      // the stand-in answers 404
      assert_eq!(finder(&dir).install_all(&gh, &[], &mise).await,
                 Err(InstallError::MiseInstall(MiseInstallError::Status(404))));
      assert!(!dir.path().join("gh").exists());
  }

  #[tokio::test]
  async fn a_failure_after_mise_was_installed_names_it_and_mise_stays() {
      // the served mise runs `exit 3` for anything but --version
      let err = finder(&dir).install_all(&gh, &[], &mise).await.unwrap_err();
      assert_eq!(err, InstallError::AfterInstalling {
          installed: vec![InstallItem::mise(MISE_VERSION, MISE_PLACE)],
          error: Box::new(InstallError::Failed { status: Some(3) }),
      });
      assert_eq!(err.to_string(), "mise failed (exit status 3). Installed before it failed: mise 2026.11.9.");
      assert!(home.path().join(".local/bin/mise").is_file());
  }

  #[tokio::test]
  async fn a_mise_another_daemon_placed_meanwhile_is_used_not_refused() {
      // `both` = CommandFinder::new(vec![dir, home/.local/bin]); no mise in either. The stand-in's
      // `reply`, before it answers the file, writes another mise at `home/.local/bin/mise`
      // (mode 0755: a script that appends its arguments to `dir/mise.log` and runs
      // creates_gh(dir)), as a second daemon of the same user would.
      let done = both.install_all(&gh, &[], &mise).await.unwrap();
      assert_eq!(done.installed, [InstallItem::command("GitHub CLI", "gh")], "this install placed no mise");
      assert_eq!(mise_args(dir.path()).as_deref(), Some("use\n--global\ngh\n"), "the other mise was used");
      assert_eq!(names_in(&home.path().join(".local/bin")), ["mise"], "no .part left");
  }

  #[tokio::test]
  async fn no_installer_and_an_override_come_before_mise_is_looked_for_or_installed() {
      // no mise; a loopback installer whose table has this machine's release
      assert_eq!(finder(&dir).install_all(&decl("gh", None, &[("brew", "gh")]), &[], &mise).await, Err(InstallError::NoMiseSpec));
      let over = CommandOverride { flag: "--gh-bin".into(), to: OverrideTo::Path("/path/to/gh".into()) };
      assert_eq!(finder(&dir).with_override("gh", over).install_all(&gh, &[], &mise).await,
                 Err(InstallError::Overridden { flag: "--gh-bin".into() }));
      assert!(stand.paths().is_empty());
      assert!(!home.path().join(".local").exists());
  }
  ```

  `without_mise_the_error_names_its_install_page` gains, after its `assert_eq!`: `assert_eq!(err.to_string(), format!("mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); see https://mise.jdx.dev", std::env::consts::OS, std::env::consts::ARCH));`.

  In `plugin_api.rs`, helpers after `mise_log`:

  ```rust
  /// What a stand-in for mise's release host answers to every request.
  enum MiseReply { File(Vec<u8>), Status(u16), Stall }
  /// A loopback stand-in for mise's release host, written by hand (as the
  /// plugin host's tests do), and the count of requests it saw.
  async fn mise_host(reply: MiseReply) -> (u16, Arc<AtomicUsize>);
  /// The mise the stand-in serves: `--version` prints MISE_VERSION; any other
  /// run is `fake_mise(dir)`'s.
  fn served_mise(dir: &Path) -> Vec<u8>;
  /// The test's release of `bytes`, for this build's machine.
  fn release_of(bytes: &[u8]) -> MiseRelease;
  /// `command_app`'s plugins, with a finder of `dir` and the installer
  /// `MiseInstaller::loopback(port, vec![release_of(bytes)], home)`.
  async fn mise_app(dir: &Path, port: u16, bytes: &[u8], home: &Path) -> Fx;
  ```

  ```rust
  #[tokio::test]
  async fn without_mise_an_install_installs_it_first() {
      let (dir, home) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      let bytes = served_mise(dir.path());
      let (port, requests) = mise_host(MiseReply::File(bytes.clone())).await;
      let fx = mise_app(dir.path(), port, &bytes, home.path()).await;
      let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;
      assert_eq!(status, StatusCode::OK, "{body}");
      assert_eq!(body["state"], json!({"kind": "ready"}), "{body}");
      assert_eq!(mise_log(dir.path(), "gh"), "use\n--global\ngh\n");
      assert_eq!(requests.load(Ordering::SeqCst), 1);
      assert!(home.path().join(".local/bin/mise").is_file());
  }

  #[tokio::test]
  async fn a_mise_that_cannot_be_installed_answers_mise_install_failed() {
      for (reply, message) in [
          (MiseReply::Status(404), "mise 2026.11.9 could not be downloaded (HTTP status 404); nothing was installed"),
          (MiseReply::File(b"#!/bin/sh\necho other\n".to_vec()),
           "the mise 2026.11.9 that was downloaded is not the file mise published (its SHA-256 differs), so it was deleted; nothing was installed"),
      ] {
          // a fresh dir and home; the table holds served_mise(dir)'s bytes
          let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;
          assert_error(status, &body, StatusCode::BAD_GATEWAY, "mise_install_failed");
          assert_eq!(body["message"], message);
          assert!(!home.path().join(".local/bin/mise").exists());
      }
  }

  #[tokio::test]
  async fn a_failure_after_mise_was_installed_says_that_mise_stays() {
      // mise_app as above; POST /v1/plugins/failing/commands/fail/install (the served mise exits 3 for `fail`)
      assert_error(status, &body, StatusCode::BAD_GATEWAY, "install_failed");
      assert_eq!(body["message"], "mise failed with exit status 3. Installed before it failed: mise 2026.11.9.");
  }

  #[tokio::test]
  async fn a_second_install_is_refused_while_mise_downloads() {
      // MiseReply::Stall; before anything, `fx.state.plugins.installing()` is false;
      // the first POST spawned with `router(..).oneshot(install_request(..))`;
      // the test waits until `requests` is 1, as `file_appears` waits, failing after PATIENCE;
      assert!(fx.state.plugins.installing(), "an install runs: the idle monitor counts it");
      // a second POST of another command answers 409 install_in_progress
  }

  #[tokio::test]
  async fn listing_checking_and_syncing_download_nothing_and_write_nothing() {
      // mise_app with no mise in `dir`: GET /v1/plugins, GET /v1/plugins/needs-gh,
      // POST /v1/plugins/needs-gh/resources/items/sync, POST .../enable,
      // fx.state.plugins.command_state("needs-gh", "gh")
      assert_eq!(requests.load(Ordering::SeqCst), 0);
      assert!(!home.path().join(".local").exists());
  }
  ```

  `install_refusals_say_why` gains, after its `mise_missing` assertion: `assert_eq!(body["message"], format!("mise is not installed, and SmithAgents has no mise for this kind of machine ({} {}); install it from https://mise.jdx.dev, then try again", std::env::consts::OS, std::env::consts::ARCH));`.

  In `plugin_manager.rs`:

  ```rust
  #[test]
  fn the_default_config_installs_no_mise_anywhere() {
      let mise = ManagerConfig::default().mise;
      assert_eq!((mise.release(), mise.destination(), mise.url()), (None, None, None));
  }
  ```

  In `smithagentsd.rs`'s `mod tests`:

  ```rust
  #[test]
  fn mise_goes_into_the_home_of_the_user_the_daemon_runs_as() {
      assert_eq!(user_home(Some("/path/to/home".into())), Some(PathBuf::from("/path/to/home")));
      assert_eq!(user_home(Some("".into())), None);
      assert_eq!(user_home(Some("relative/home".into())), None);
      assert_eq!(user_home(None), None);
  }

  #[test]
  fn the_variable_takes_installing_mise_away_whatever_its_value() {
      let home = || Some(OsString::from("/path/to/home"));
      assert_eq!(mise_installer(None, home()).destination(), Some(PathBuf::from("/path/to/home/.local/bin/mise")));
      for value in ["1", "0", ""] {
          let i = mise_installer(Some(value.into()), home());
          assert_eq!((i.release(), i.destination(), i.url()), (None, None, None), "{value:?}");
      }
      assert_eq!(NO_MISE_INSTALL, "SMITHAGENTS_NO_MISE_INSTALL");
  }
  ```

  In `daemon_process.rs`:

  ```rust
  #[test]
  fn every_test_has_installing_mise_taken_away() {
      assert!(
          std::env::var_os("SMITHAGENTS_NO_MISE_INSTALL").is_some(),
          "`.cargo/config.toml`'s [env] sets SMITHAGENTS_NO_MISE_INSTALL for every test, so no daemon a \
           test starts can install mise into this computer's home"
      );
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test commands 2>&1 | tail -20`. Expected: `no method named install_all`.

- [ ] **Step 3: Implement** as the Interfaces say. `install_all` keeps the built order and `install_with`'s handling of `mise use` (its `RunError` arms and their log line); what it installed is pushed as each step succeeds; a failure after anything was pushed is wrapped in `AfterInstalling`. The manager's `install` discards `installed` until Task 7. In `run`, the idle monitor's closure sums `usize::from(installs.installing())` beside the agents, submissions and waiting intents (`installs` a clone of the manager), so a daemon with no client connected does not stop in the middle of an install of up to 30 minutes.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-core plugin`, `cargo test -p smithagents-plugin-host`, `cargo test -p smithagents-server --bin smithagentsd`, `cargo test -p smithagents-server --test plugin_api --test plugin_manager --test feedback_plugin --test agent_providers --test secret_providers --test daemon_process`, `cargo test -p smithagents-test-support`. Expected: PASS (the first run after `[env]` changes rebuilds the Cargo workspace).

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(plugin-host): an install installs mise first when the daemon finds none`.

---

### Task 5: Node.js first for an `npm:` package

**Files:**
- Modify: `crates/plugin-host/src/commands.rs` (`InstallError::{NodeFailed, NodeTimeout}`; the Node.js step of `install_all`; private `NODE_SPEC = "node@lts"`, `NODE_MIN = semver::Version::new(18, 0, 0)`, and `node_is_there(&self) -> bool`)
- Modify: `crates/server/src/api.rs` (`install_error`: both as 502 `install_failed`)
- Test: `crates/plugin-host/tests/commands.rs` (`fake_node`; new tests), `crates/server/tests/plugin_api.rs` (one test)

**Interfaces:**
- Consumes: Task 4's `install_all`, `Installed`, `InstallItem`, `AfterInstalling`.
- Produces:
  ```rust
  pub enum InstallError {
      // as before, and:
      /// `mise use --global node@lts`, run first for an `npm:` spec, failed;
      /// `label` is the command's, which was not installed.
      NodeFailed { label: String, status: Option<i32> },
      /// It did not finish within 10 minutes.
      NodeTimeout { label: String },
  }
  ```
- In `install_all`, after mise and before the command's spec, for a spec that starts with `npm:` (so that the program it installs can run: Decision 24): unless `node_is_there()` (`find("node")`, then `<node> --version` run as a command's version is, its `first_version` at least `NODE_MIN`), `<mise> use --global node@lts` (10 minutes, output discarded, no variable), then `InstallItem::node(NODE_SPEC)` is pushed. A spec without `npm:` looks for no `node`.
- Leaves as built: every install of a spec without `npm:` (`gh`, `fail`, `slow`, `jq`, `aqua:cli/cli@2.41.0`): no `node` is looked for, so the built mise logs are unchanged (Task 4's list).
- **Kept from the real `~/.local/bin`:** `node` is a stand-in in the test's folder or none; the finder searches only the test's folders, so this computer's `node` is never found or run.

- [ ] **Step 1: Write the failing tests** (in `tests/commands.rs`; `npm` is `decl("example-cli", None, &[("mise", "npm:example-cli")])`, labelled `GitHub CLI` by the helper):

  ```rust
  /// A fake `node` that appends its arguments to `<dir>/node.log` and prints `prints`.
  fn fake_node(dir: &Path, prints: &str) -> PathBuf;

  #[tokio::test]
  async fn an_npm_spec_gets_node_lts_first_when_no_node_new_enough_is_found() {
      for node in [None, Some("v16.20.0"), Some("")] {
          let dir = TempDir::new().unwrap();
          fake_mise(dir.path(), "exit 0");
          if let Some(prints) = node { fake_node(dir.path(), prints); }
          let done = finder(&dir).install_all(&npm, &[], &MiseInstaller::none()).await.unwrap();
          assert_eq!(mise_args(dir.path()).as_deref(),
                     Some("use\n--global\nnode@lts\nuse\n--global\nnpm:example-cli\n"), "{node:?}");
          assert_eq!(done.installed, [InstallItem::node("node@lts"), InstallItem::command("GitHub CLI", "npm:example-cli")]);
      }
  }

  #[tokio::test]
  async fn a_node_new_enough_is_left_as_it_is() {
      for prints in ["v22.11.0", "v18.0.0"] {
          // a fresh dir, fake_mise "exit 0", fake_node(prints)
          assert_eq!(mise_args(dir.path()).as_deref(), Some("use\n--global\nnpm:example-cli\n"));
          assert_eq!(fs::read_to_string(dir.path().join("node.log")).unwrap(), "--version\n");
          assert_eq!(done.installed, [InstallItem::command("GitHub CLI", "npm:example-cli")]);
      }
  }

  #[tokio::test]
  async fn a_node_install_that_fails_stops_the_program_s() {
      // fake_mise(dir, "case \"$3\" in node@lts) exit 4 ;; esac")
      let err = finder(&dir).install_all(&npm, &[], &MiseInstaller::none()).await.unwrap_err();
      assert_eq!(err, InstallError::NodeFailed { label: "GitHub CLI".into(), status: Some(4) });
      assert_eq!(err.to_string(), "mise could not install Node.js (exit status 4), so GitHub CLI was not installed");
      assert_eq!(mise_args(dir.path()).as_deref(), Some("use\n--global\nnode@lts\n"), "never the spec");
  }

  #[tokio::test(start_paused = true)]
  async fn a_node_install_that_runs_ten_minutes_is_stopped() {
      // fake_mise(dir, "case \"$3\" in node@lts) exec sleep 600 ;; esac")
      assert_eq!(err, InstallError::NodeTimeout { label: "GitHub CLI".into() });
      assert_eq!(err.to_string(), "mise could not install Node.js (it did not finish within 10 minutes), so GitHub CLI was not installed");
  }

  #[tokio::test]
  async fn a_spec_that_is_not_npm_looks_for_no_node() {
      // fake_mise "exit 0", fake_node("v16.20.0"); install_all(gh)
      assert!(!dir.path().join("node.log").exists());
      assert_eq!(mise_args(dir.path()).as_deref(), Some("use\n--global\ngh\n"));
  }

  #[tokio::test]
  async fn mise_then_node_then_the_program_in_one_install() {
      // no mise, no node; the stand-in serves served_mise(&log, MISE_VERSION, "exit 0")
      let done = finder(&dir).install_all(&npm, &[], &mise).await.unwrap();
      assert_eq!(done.installed, [InstallItem::mise(MISE_VERSION, MISE_PLACE), InstallItem::node("node@lts"),
                                  InstallItem::command("GitHub CLI", "npm:example-cli")]);
      assert_eq!(fs::read_to_string(&log).unwrap(), "--version\nuse\n--global\nnode@lts\nuse\n--global\nnpm:example-cli\n");
      // then in a fresh home, with a stand-in of its own serving a mise that exits 4 for node@lts
      // (`finder(&dir)` does not search the first home, whose mise would answer Write(NotOurs)):
      assert_eq!(err.to_string(), "mise could not install Node.js (exit status 4), so GitHub CLI was not installed. Installed before it failed: mise 2026.11.9.");
  }
  ```

  In `plugin_api.rs`:

  ```rust
  #[tokio::test]
  async fn a_node_install_that_fails_answers_install_failed_naming_the_program() {
      // a built-in plugin `needs-npm` declaring `[[commands]] name = "example-cli", label = "Example CLI",
      // install = { mise = "npm:example-cli" }`; a fake mise in `dir` that exits 4 for node@lts; no node
      let (status, body) = fx.post("/v1/plugins/needs-npm/commands/example-cli/install").await;
      assert_error(status, &body, StatusCode::BAD_GATEWAY, "install_failed");
      assert_eq!(body["message"], "mise could not install Node.js (exit status 4), so Example CLI was not installed");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test commands node 2>&1 | tail -20`. Expected: `no variant named NodeFailed`.

- [ ] **Step 3: Implement** as the Interfaces say; `NodeFailed`'s status text is the built `exit_text`.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-plugin-host` and `cargo test -p smithagents-server --test plugin_api install`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(plugin-host): an npm: package gets Node.js first when no node of 18 or newer is found`.

---

### Task 6: What a `POST` would install, said by a `GET`

**Files:**
- Modify: `crates/core/src/plugin.rs` (`InstallPlan`, after `InstallItem`)
- Modify: `crates/plugin-host/src/commands.rs` (`CommandFinder::install_plan`)
- Modify: `crates/server/src/plugins/manager.rs` (`PluginManager::install_plan`, after `install_command`)
- Modify: `crates/server/src/api.rs` (the route `"/v1/plugins/{id}/commands/{name}/install"` becomes `get(plugin_install_plan).post(install_plugin_command)`; the handler `plugin_install_plan`, not detached)
- Modify: `crates/client/src/api.rs` (`Client::install_plan`, after `install_plugin_command`)
- Test: `crates/plugin-host/tests/commands.rs`, `crates/server/tests/plugin_api.rs`, `crates/client/tests/install_route.rs` (new: a hand-written loopback server in place of a daemon, as `answer_limits.rs`)

**Interfaces:**
- Consumes: Task 3's `MiseInstaller::check_home`; Tasks 4 and 5 (`InstallItem`, `install_all`'s order, `node_is_there`, `NODE_SPEC`).
- Produces:
  ```rust
  // smithagents_core::plugin
  /// `GET /v1/plugins/{id}/commands/{name}/install`: what a `POST` would install now, in order.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct InstallPlan { pub will_install: Vec<InstallItem> }

  // smithagents_plugin_host
  impl CommandFinder {
      /// What `install_all(decl, _, mise)` would install now, in order, with its
      /// refusals before mise (`NoMiseSpec`, `Overridden`, `MiseMissing`) and,
      /// where mise would be installed, the home's (`mise.check_home()`, as
      /// `MiseInstall(Write(NoHome))`): mise when none is found, Node.js for an
      /// `npm:` spec when none new enough is found, and always the command.
      /// Runs nothing but `node --version`; reads the home's metadata; downloads
      /// and writes nothing.
      pub async fn install_plan(&self, decl: &CommandDecl, mise: &MiseInstaller)
          -> Result<Vec<InstallItem>, InstallError>;
  }

  // smithagents_server::plugins
  impl PluginManager {
      /// The plan of installing the built-in plugin `id`'s command `command`:
      /// `UnknownPlugin`, `NotAllowed`, `UnknownCommand` as `install_command`
      /// refuses, then the finder's refusals as `ManagerError::Install`. Takes no
      /// install lock; each item's `name` cleaned as a label is.
      pub async fn install_plan(&self, id: &str, command: &str) -> Result<InstallPlan, ManagerError>;
  }

  // smithagents_client
  impl Client {
      /// What installing `id`'s command `name` would install now. Fails as the
      /// install does before it installs anything (`plugin_not_found`,
      /// `command_not_found`, `not_allowed`, `no_installer`,
      /// `command_overridden`, `mise_missing`, and `mise_install_failed` when
      /// mise would be installed but the daemon has no home folder); a daemon
      /// older than this route answers 405 (`http_405`).
      pub async fn install_plan(&self, id: &str, name: &str) -> Result<InstallPlan, ClientError>;
  }
  ```
- Leaves as built: the `POST` and every test of it (Task 4's list); the route's other refusals.
- **Kept from the real `~/.local/bin`:** as Task 4; the client's test talks to a loopback server it runs, never a daemon.

- [ ] **Step 1: Write the failing tests.** In `tests/commands.rs`:

  ```rust
  #[tokio::test]
  async fn the_plan_names_what_an_install_would_install_and_installs_nothing() {
      // a stand-in answering 500; loopback(stand, [release_of(b"unused")], home); no mise in `dir`
      fake_node(dir.path(), "v16.20.0");
      let plan = |f: &CommandFinder, d: &CommandDecl| f.install_plan(d, &mise);
      assert_eq!(plan(&finder(&dir), &npm).await.unwrap(), [
          InstallItem::mise(MISE_VERSION, MISE_PLACE), InstallItem::node("node@lts"),
          InstallItem::command("GitHub CLI", "npm:example-cli")]);
      fake_mise(dir.path(), "exit 0");
      fake_node(dir.path(), "v22.11.0");
      assert_eq!(plan(&finder(&dir), &npm).await.unwrap(), [InstallItem::command("GitHub CLI", "npm:example-cli")]);
      assert_eq!(plan(&finder(&dir), &gh).await.unwrap(), [InstallItem::command("GitHub CLI", "gh")]);
      assert_eq!(mise_args(dir.path()), None, "mise never ran");
      assert_eq!(fs::read_to_string(dir.path().join("node.log")).unwrap(), "--version\n--version\n", "gh's plan ran no node");
      assert!(stand.paths().is_empty());
      assert!(!home.path().join(".local").exists());
  }

  #[tokio::test]
  async fn the_plan_refuses_as_the_install_does_in_the_same_order() {
      // no mise; an installer with an empty table;
      // over = CommandOverride { flag: "--gh-bin".into(), to: OverrideTo::Path("/path/to/gh".into()) }
      assert_eq!(finder(&dir).install_plan(&decl("gh", None, &[("brew", "gh")]), &mise).await, Err(InstallError::NoMiseSpec));
      assert_eq!(finder(&dir).with_override("gh", over).install_plan(&gh, &mise).await,
                 Err(InstallError::Overridden { flag: "--gh-bin".into() }));
      assert_eq!(finder(&dir).install_plan(&gh, &mise).await,
                 Err(InstallError::MiseMissing { install_url: "https://mise.jdx.dev".into() }));
  }

  #[tokio::test]
  async fn the_plan_refuses_as_the_post_would_where_the_daemon_has_no_home_folder() {
      // no mise; an installer whose table has this machine's release and whose home is a
      // path in a TempDir that does not exist (then a file there)
      assert_eq!(finder(&dir).install_plan(&gh, &mise).await,
                 Err(InstallError::MiseInstall(MiseInstallError::Write(WriteReason::NoHome))));
      assert!(stand.paths().is_empty());
      // with mise found, the home is not looked at: the plan is the command alone
  }
  ```

  In `plugin_api.rs`:

  ```rust
  #[tokio::test]
  async fn get_of_the_install_route_says_what_a_post_would_install() {
      // mise_app with no mise in `dir` (its table has this machine's release)
      let (status, body) = fx.get("/v1/plugins/needs-gh/commands/gh/install").await;
      assert_eq!(status, StatusCode::OK, "{body}");
      assert_eq!(body, json!({"will_install": [
          {"name": "mise", "version": "2026.11.9", "place": "~/.local/bin/mise"},
          {"name": "Command gh", "spec": "gh"}]}));
      assert_eq!(requests.load(Ordering::SeqCst), 0);
      assert!(!home.path().join(".local").exists());
      assert_eq!(mise_log(dir.path(), "gh"), "");
      let get = |id: &str, command: &str| format!("/v1/plugins/{id}/commands/{command}/install");
      for (uri, want, code) in [
          (get("hinted", "jq"), StatusCode::BAD_REQUEST, "no_installer"),
          (get("third", "gh"), StatusCode::FORBIDDEN, "not_allowed"),
          (get("nope", "gh"), StatusCode::NOT_FOUND, "plugin_not_found"),
          (get("needs-gh", "jq"), StatusCode::NOT_FOUND, "command_not_found"),
      ] {
          let (status, body) = fx.get(&uri).await;
          assert_error(status, &body, want, code);
      }
  }

  #[tokio::test]
  async fn get_of_the_install_route_refuses_an_override_and_a_machine_without_mise() {
      // command_app (the default installer, MiseInstaller::none()): GET needs-gh/gh is 409 mise_missing
      // with the mise_missing message of the Global Constraints; the app of
      // `an_install_is_refused_while_a_flag_gives_the_command_s_file`: GET is 409 command_overridden,
      // its body without "/path/to/gh"
  }
  ```

  `every_plugin_route_needs_the_token`'s list gains `(Method::GET, "/v1/plugins/fixture/commands/gh/install")` beside the `POST`'s.

  In `crates/client/tests/install_route.rs` (a server like `answer_limits.rs`'s `serve`, answering one request with the bytes the test gives):

  ```rust
  #[tokio::test]
  async fn the_plan_is_read_and_an_older_daemon_without_the_get_says_405() {
      // answering `{"will_install":[{"name":"mise","version":"2026.11.9","place":"~/.local/bin/mise"}]}`:
      assert_eq!(client.install_plan("feedback", "gh").await.unwrap(),
                 InstallPlan { will_install: vec![InstallItem::mise("2026.11.9", "~/.local/bin/mise")] });
      // answering `HTTP/1.1 405 Method Not Allowed` with an empty body:
      assert!(matches!(client.install_plan("feedback", "gh").await,
                       Err(ClientError::Api { status: 405, ref code, .. }) if code == "http_405"));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test commands plan 2>&1 | tail -20`. Expected: `no method named install_plan`.

- [ ] **Step 3: Implement** as the Interfaces say, the refusals in `install_all`'s order (`no_installer`, `command_overridden`, then mise, then the home's check where mise would be installed). The route answers a refusal as the `POST` does (`install_error`), so the home's is 502 `mise_install_failed` with its sentence.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-plugin-host`, `cargo test -p smithagents-server --test plugin_api install`, `cargo test -p smithagents-client --test install_route`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): a GET of the install route says what a POST would install, and installs nothing`.

---

### Task 7: The `POST` answers what it installed

**Files:**
- Modify: `crates/core/src/plugin.rs` (`InstallAnswer`, after `InstallPlan`)
- Modify: `crates/server/src/plugins/manager.rs` (`install_command` answers `InstallAnswer`; its doc), `crates/server/src/plugins/manager/commands.rs` (`install` answers the items, cleaned)
- Modify: `crates/server/src/api.rs` (`install_plugin_command` answers `Json<InstallAnswer>`; its doc)
- Modify: `crates/client/src/api.rs` (`install_plugin_command` answers `InstallAnswer`, reading an older daemon's bare status as `installed: []`; its doc gains `command_overridden` and `mise_install_failed`, `mise_missing`'s new meaning, what `installed` and the status each say, and what a lost answer means, as the Interfaces give it)
- Modify, five built lines that read the answer as the status, each gaining `.plugin`: `crates/server/tests/feedback_plugin.rs` (the three `let s = m.install_command(FEEDBACK_PLUGIN_ID, "gh").await.unwrap();`), `crates/server/tests/plugin_manager.rs` (`installing_a_command_runs_mise_and_the_plugin_runs_at_once`'s and `one_install_at_a_time_released_after_a_timeout_and_a_failure`'s `let s = …unwrap();`)
- Test: `crates/server/tests/plugin_api.rs` (`installing_a_command_runs_mise_use_global_and_the_plugin_becomes_ready` reads `body["plugin"]`; `without_mise_an_install_installs_it_first` gains `installed`), `crates/client/tests/install_route.rs`

**Interfaces:**
- Consumes: Task 4's `Installed`, Task 6's types.
- Produces:
  ```rust
  // smithagents_core::plugin
  /// `POST /v1/plugins/{id}/commands/{name}/install`: the plugin's status after
  /// the install, and what the install installed, in order. `installed` names
  /// what mise installed; whether the command now runs is `plugin`'s state
  /// (checked again after `mise use`), and an answer whose state is not
  /// `ready` is no success.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct InstallAnswer { pub plugin: PluginStatus, pub installed: Vec<InstallItem> }

  // smithagents_server::plugins
  pub async fn install_command(&self, id: &str, command: &str) -> Result<InstallAnswer, ManagerError>;

  // smithagents_client
  /// … `installed` names what mise installed; whether the command now runs is
  /// the plugin's status in the same answer, and when that is not `ready` the
  /// install did not make it usable. It may take up to 30 minutes, and the
  /// client sets no time limit: an `Http` error means the answer was lost, not
  /// that the install failed. The install goes on in the daemon; a `POST`
  /// meanwhile answers `install_in_progress`, and the plugin's status tells
  /// the outcome. An older daemon's answer, the plugin's status alone, reads
  /// as `installed: []`.
  pub async fn install_plugin_command(&self, id: &str, name: &str) -> Result<InstallAnswer, ClientError>;
  ```
  The built answer when `mise use` exits 0 and the command is still missing stays as it is: 200, with the plugin's status naming the command (`needs_setup`, `not installed`); no new code (Decision 25).
  The client reads the body as `#[serde(untagged)] enum { Now(InstallAnswer), Older(PluginStatus) }`, in that order.
- Leaves as built: every refusal of the route (Tasks 4 to 6), the events an install publishes (`a_client_that_drops_an_install_request_does_not_cancel_it`), `daemon_process.rs`'s `the_program_flags_give_the_agent_providers_their_files` (it reads only refusals). An older app reads no answer of this route: `git grep -n install_plugin_command crates/app` finds nothing (the reviewer runs it before and after the task).
- **Kept from the real `~/.local/bin`:** as Task 4.

- [ ] **Step 1: Write the failing tests.** In `plugin_api.rs`, `installing_a_command_runs_mise_use_global_and_the_plugin_becomes_ready`'s two body assertions become:

  ```rust
  assert_eq!(body["plugin"]["id"], "needs-gh");
  assert_eq!(body["plugin"]["state"], json!({"kind": "ready"}), "{body}");
  assert_eq!(body["installed"], json!([{"name": "Command gh", "spec": "gh"}]));
  ```

  and `without_mise_an_install_installs_it_first`'s:

  ```rust
  assert_eq!(body["plugin"]["state"], json!({"kind": "ready"}), "{body}");
  assert_eq!(body["installed"], json!([
      {"name": "mise", "version": "2026.11.9", "place": "~/.local/bin/mise"},
      {"name": "Command gh", "spec": "gh"}]));
  ```

  and, new:

  ```rust
  #[tokio::test]
  async fn a_mise_that_exits_0_and_installs_nothing_leaves_an_answer_whose_status_says_so() {
      // command_app(dir) with `<dir>/mise` a script that only exits 0
      let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;
      assert_eq!(status, StatusCode::OK, "{body}");
      assert_eq!(body["installed"], json!([{"name": "Command gh", "spec": "gh"}]), "what mise installed");
      assert_eq!(body["plugin"]["state"]["kind"], "needs_setup", "{body}");
      assert_eq!(body["plugin"]["state"]["commands"][0]["reason"], "not installed", "{body}");
  }
  ```

  In `crates/client/tests/install_route.rs`:

  ```rust
  #[tokio::test]
  async fn the_install_s_answer_is_read_from_a_newer_and_an_older_daemon() {
      // PLUGIN: the JSON of a plugin's status (`PLUGIN_JSON` of the tests in `crates/core/src/event.rs`, copied)
      // answering `{"plugin": PLUGIN, "installed": [{"name":"Command gh","spec":"gh"}]}`:
      let answer = client.install_plugin_command("needs-gh", "gh").await.unwrap();
      assert_eq!((answer.plugin.id.as_str(), answer.installed.as_slice()),
                 ("github", &[InstallItem::command("Command gh", "gh")][..]));
      // answering PLUGIN alone, as a daemon before this plan does:
      let older = client.install_plugin_command("needs-gh", "gh").await.unwrap();
      assert_eq!((older.plugin.id.as_str(), older.installed.len()), ("github", 0));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_api installing_a_command 2>&1 | tail -20`. Expected: `body["plugin"]["id"]` is `null`.

- [ ] **Step 3: Implement** as the Interfaces say, and the five `.plugin` edits.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test plugin_api --test plugin_manager --test feedback_plugin --test agent_providers --test secret_providers --test daemon_process`, `cargo test -p smithagents-client --test install_route --test plugins`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): an install answers the plugin's status and what it installed`.

---

### Task 8: The plugin guide

**Files:**
- Modify: `docs/plugins.md` only, at the places named, as the agent-providers plan leaves it.

Leaves as built: every section and sentence the steps do not name, word for word ("In the app", the secrets sections, the GitHub and feedback plugins: item 11, their "installs it with mise" stays true and now holds where mise is missing too). No test reads the guide: Step 6 and the reviewer are its check. **Kept from the real `~/.local/bin`:** nothing here runs.

The change set: the design's items 8 to 11 of "What this changes in the plugin part (built)", what the coordinator's rulings add to them (decisions 96 and 97, the pre-flight scan's rulings), and the sentences of the agent-providers plan's "Agent providers" section that this plan makes false.

- [ ] **Step 1: "Commands", Installing (item 8).** The bullet's "mise is never installed by the daemon; if it is missing the answer is `mise_missing` with the page to install it from." becomes: when the daemon finds no mise (the lookup above), the same install installs mise first: one fixed version (`2026.11.9`), the release file for the daemon's own kind of machine (macOS on Apple silicon or Intel; Linux on x86-64 or ARM64, mise's static builds), downloaded over HTTPS from mise's GitHub releases with no credential and no proxy, into a `.mise-<16 hex digits>.part` file (mode 0600, removed however the install ends, unless the daemon itself is killed during an install of mise: then one such hidden file can be left in that folder, and it is safe to delete, since the daemon never lists or cleans the folder), checked against the SHA-256 mise published for it before it may run, then named `~/.local/bin/mise` (mode 0755) in the home that `HOME` names, which the daemon's user must own (otherwise: `the daemon has no home folder`), where mise's own installer puts it, and proved by its `--version` (run with `MISE_DISABLE_UPDATE_WARNING=1`, so it asks the network for nothing). It never asks for more rights than that user has, never runs a script, never replaces anything already named `mise` there, and reads or changes nothing else in `~/.local/bin`; the folder (and `~/.local`) is made, mode 0755, only when it is missing, and a `~/.local/bin` that other users can write is refused (`other users can write ~/.local/bin`). The download checks GitHub's certificate against the system's own certificates, so a machine or container without them cannot download mise (`the connection failed`). Then, for an `npm:` spec (the feedback plugin's `agent-browser`), when no `node` of 18 or newer is found, `mise use --global node@lts` runs before the command's spec, so that the program can run: mise installs an npm package without Node.js, but the program it installs runs on `node`, which mise's shims supply once Node.js is in the global configuration. On a Linux machine without glibc (Alpine and other musl-only systems) mise runs, its Linux builds being static, but the Node.js that `node@lts` installs does not, so a program from an `npm:` package does not run there either. The order is always mise, Node.js, the command; mise and Node.js stay installed if a later step fails. `mise_missing` now answers only on a kind of machine SmithAgents has no mise for, or on a daemon started with `SMITHAGENTS_NO_MISE_INSTALL` set (to anything), which never installs mise: the variable can only take installing away, never say where mise comes from, and the repository's tests set it for every daemon they start. "One install runs at a time, for at most 10 minutes" becomes: one install runs at a time; mise's download for at most 10 minutes and the size of its release file, Node.js's install and the command's for at most 10 minutes each, so one install can take up to 30 minutes, and the daemon does not stop for being idle while it runs. The pinned mise is raised only by a reviewed change of `MISE_VERSION` and `MISE_RELEASES` (`crates/plugin-host/src/mise.rs`), copied from mise's release page; nothing is fetched at run time to decide what is trusted. The sentence about `command_overridden` stays.

- [ ] **Step 2: "Commands", a paragraph after the bullets (item 8): What an install installs, named before and after.** `GET /v1/plugins/{id}/commands/{name}/install` answers what a `POST` would install now, in order, and installs nothing (it runs only the lookups and `node --version`), with the `POST`'s refusals (and, where mise would be installed into a home the daemon cannot use, the `POST`'s `the daemon has no home folder`); the design's example `{"will_install": [{"name": "mise", "version": "2026.11.9", "place": "~/.local/bin/mise"}, {"name": "Claude Code", "spec": "claude"}]}`, and for `agent-browser` on a runtime without Node.js `{"name": "Node.js", "spec": "node@lts"}` before `{"name": "agent-browser", "spec": "npm:agent-browser"}`; each item there only when it would be installed (the command's own always is). The `POST` answers `{"plugin": <the plugin's status>, "installed": [...]}` in the same shape: `installed` names what mise installed, and whether the command now runs is the plugin's status in the same answer (checked again after `mise use`); when that status is not `ready`, mise reported success but the command is not usable, and the status says why. A failure's message names what was installed before it (`… Installed before it failed: mise 2026.11.9.`). The `POST` may take up to 30 minutes; a client that loses the answer has not seen the install fail: it goes on in the daemon, a `POST` meanwhile answers `install_in_progress`, and the plugin's status tells the outcome.

- [ ] **Step 3: "Agent providers".** The section as the agent providers plan's guide task leaves it, with decision 97's hints (`install = { mise = "claude" }`, `{ mise = "codex" }`, `{ mise = "agy" }`, mise's own names for native programs). Where a sentence there says or implies that an Install needs mise to be there already (or answers `mise_missing` without it), it becomes: an Install of `claude-code`, `codex` or `agy` through the route installs mise first when the daemon finds none (see [commands](#commands)), then the program by mise's own name for it, a native program that needs no Node.js; the route's `GET` names what it will install beforehand. No sentence there says that Node.js is installed for any of the three.

- [ ] **Step 4: "The API" (items 9 and 10).** The `POST …/install` row gains "and mise first, and Node.js for an `npm:` spec, when they are missing; its answer is `{"plugin": <the plugin's status>, "installed": [...]}`"; a row `GET /v1/plugins/{id}/commands/{name}/install` follows it: "What a `POST` would install now, in order: `{"will_install": [...]}` (see [commands](#commands)); installs nothing; the `POST`'s refusals." In the error codes, `mise_missing` (409) gains "no mise was found, and SmithAgents has no mise for this kind of machine (or the daemon was started with `SMITHAGENTS_NO_MISE_INSTALL`); the message names it and mise's install page"; after it, `mise_install_failed` (502, mise could not be downloaded, did not match its SHA-256, could not be written or does not run; each message a fixed sentence ending `nothing was installed`; the `GET` answers it too for a home the daemon cannot use); `install_failed` (502) gains "or could not install Node.js first (`mise could not install Node.js (exit status N), so LABEL was not installed`)".

- [ ] **Step 5: "Limits".** The table gains, after its feedback rows: `| An install: mise's download; Node.js's install; the command's install | 10 minutes and at most the size of mise's release file; 10 minutes; 10 minutes |`.

- [ ] **Step 6: Check the words and item 11.** The GitHub and feedback sections' "installs it with mise" sentences stay as they are (item 11). No sentence added says a Workspace runs anywhere; a new sentence that says where something is installed names the daemon's user, this runtime or this kind of machine; no path but `~/.local/bin`, `~/.local` and `/path/to/...`; no sentence says Node.js is installed for Claude Code, Codex or agy, and every reason given for Node.js is that the program can run; no sentence calls an answer whose status is not `ready` a success; `grep -n "never installed by the daemon" docs/plugins.md` finds nothing.

- [ ] **Step 7: Run the full check.** Expected: clean.

- [ ] **Step 8: Commit** — `docs: installing mise, Node.js and a command, in the plugin guide`.
