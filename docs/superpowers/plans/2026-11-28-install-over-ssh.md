# Install Over SSH Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** From the start page, the app puts the daemon on a machine reached by SSH and keeps it there: install, upgrade, reinstall, restart, and read its log, each shown as steps; the banner offers "Install…" and "Upgrade…" when the link stopped on a missing or older daemon; a newer one is never replaced; the creation form adds a first repository; `docs/remote-runtimes.md` says how to supply a daemon for Linux.

**Architecture:** The client crate gains bundles (the folders a daemon is copied from) and a tar writer, four more remote operations (copy, activate, stop, log) behind plan 2's `Remote` trait, the Claude Code check in the check script, and `run_install`, which runs the steps of one kind (install, upgrade, reinstall, restart) and reports events. The app runs those steps on a small runtime of its own, shows them in the start page, opens (or reopens) the Workspace for the "Connect" step and adds the first repository once connected.

**Tech Stack:** Rust stable, edition 2021; tokio; `tar` (new) in the client; GPUI through `gpui-kit`; plan 2's `tools/fake-ssh`.

**Spec:** `docs/superpowers/specs/2026-11-28-workspaces-and-remote-runtimes-design.md`, plan 3 of its "Suggested split into plans". Read "Where the daemon comes from", "Install, upgrade, restart", "Claude Code on the remote machine", "Another protocol number", "Failures and their sentences", "The start page" ("New Workspace" and its first repository) and "How it is tested" before any task. It builds on plan 1 (`2026-11-28-several-workspaces.md`) and plan 2 (`2026-11-28-a-remote-daemon.md`), whose names it uses.

## Global Constraints

### Words and the repository

- The product is SmithAgents, never "singularity". The grouping is a **Workspace**, never a "Space"; Cargo's is a "Cargo workspace". The owner's own command-line tools are never named.
- The repository is public: no personal names, emails, tokens, home-directory paths, real host names or private repository names in code, tests, fixtures, comments or docs. Example destinations are `dev@build.example`; paths in docs are `/path/to/...`.
- Work only in `.worktrees/remote-runtimes` on `feat/remote-runtimes`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or a bare `git stash`. Never install anything. Never stop or signal a process you did not start.
- `unsafe` is forbidden. Plain English in comments, docs and messages.

### What a test may do (higher bar for this plan)

- **No test runs the real `ssh`**: every SSH call goes to `fake-ssh` through plan 2's per-test wrapper (`FakeSsh::program()`) or to a scripted `Remote`.
- **No test opens a connection beyond loopback or binds anything but `127.0.0.1` on port 0.** A daemon a test starts on the fake remote listens with `--listen 127.0.0.1:0`.
- **No test can reach a real `claude`.** `fake-ssh` clears the environment. The fake remote's login shell (the test's `login-sh`) sets `PATH` to `<scratch>/remote-bin:/usr/bin:/bin`. A `claude` in `remote-bin` is always a test script: for `--version` it prints `2.1.0 (Claude Code)`, otherwise it execs `crates/server/tests/bin/fake-claude`. A test that wants "Claude Code not installed" leaves `remote-bin` without one.
- A bundle in a test is a temporary folder holding the built `smithagentsd` (a hard link, else a copy), or a test script standing in for a daemon of another machine or protocol. No test reads or writes `<app home>/daemons` of the real home, and `SMITHAGENTS_DAEMONS_DIR` is passed to `BundleRoots::for_app` as an argument, never read from a test's environment.
- Every daemon a test starts on the fake remote is stopped by the fixture's `Drop`.
- Tests never run a real `gh`, `claude`, `git` host, `mise` or `agent-browser`, never capture the screen, list windows, open a native dialog or launch the app. App view tests are pure or headless (`#[gpui_kit::test]`); each task says which.

### Secrets

- The daemon's token never appears in an argument list, a log line or a URL, in code or a test's expected output. It is not an argument of the copy, activate, stop or log scripts, and the daemon log shown in the page is the daemon's own (which never holds it). Task 2 pins this.
- The app stores no credential; `app-workspaces.json` holds neither the token nor the fingerprint.

### Names, values and texts from the design

- Bundles, first match wins: (1) already there (the check's `daemon=` is this app's version and protocol: nothing is copied); (2) the app's own, when the remote's `<os>-<arch>` is this machine's: the folder of the daemon the app starts, its `smithagentsd` and `plugins/`; (3) `<app home>/daemons/<os>-<arch>/`, where `SMITHAGENTS_DAEMONS_DIR` replaces `<app home>/daemons`. Kinds of machine: `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `macos-x86_64`.
- The tar stream: `smithagentsd` mode 0700, files under `plugins/` 0600, folders 0700; a link or a special file in the bundle is refused before anything is sent. It is written by the app into `ssh`, with `-o Compression=yes` for that call. The remote unpacks it with `tar` into `<home>/bin.new` and runs `bin.new/smithagentsd --version`; anything but this app's exact line removes `bin.new` there and is reported.
- Operation limits: copy has none but fails after 60 s without progress; activate 45 s; stop 25 s (SIGTERM, 15 s, SIGKILL); log 20 s (the last 200 lines of `run/daemon.log`).
- Stop and activate signal a pid only when it is alive and its process is named `smithagentsd` (as plan 2's check decides "running").
- Check gains: `tar=1` or `tar=0`; `claude=` (the path the login shell's `PATH` finds, or empty) and `claude_version=` (the first line of `claude --version`).

| Step | Says when done |
|---|---|
| `Connect over SSH` | |
| `Check the machine` | `<OS> <arch> · <claude_version>` (`Linux x86_64 · 2.1.0 (Claude Code)`); `Linux x86_64` when Claude Code is not found |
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
| Claude Code not found (a warning; the steps go on) | `Claude Code is not installed on <name>, so agents cannot run there yet. Install it on that machine and sign in there. SmithAgents never signs in for you.` |
| after a first install, once | `SmithAgents does not check that Claude Code is signed in. To sign in: ssh <destination>, then run claude.` |

and plan 2's sentences for everything else (not installed, older, newer, did not start, port in use, SSH failures).

- Upgrade asks first: `Upgrade the daemon on <name>?` with `The daemon there stops while it is replaced. Agents working on <name> are cut off mid-turn and show as dead until they get their next message.`, buttons `Upgrade` and `Cancel`, Cancel the default. Restart asks the same way: `Restart the daemon on <name>?`. Mine, in the app's voice: Restart's text `The daemon there stops and starts again. Agents working on <name> are cut off mid-turn and show as dead until they get their next message.`, button `Restart`; Reinstall asks `Reinstall the daemon on <name>?` with Upgrade's text, button `Reinstall`.
- The row menu of an SSH Workspace gains `Restart daemon…`, `Reinstall daemon…` and `Show daemon log`, enabled on the open Workspace too. The banner's buttons: `Install…` (not installed, or unusable), `Upgrade…` (older), `Edit…` (port in use), `Workspaces…` (not answering); a newer daemon gets none.
- First repository (every runtime): folder mode's three choices (`ADD_CHOICES`) and a path, blank by default, with `You can add repositories later in Settings.` under it. It is added once the shell is connected; if the daemon refuses it, the Workspace stays, Settings shows "Source repositories" and the status bar has the daemon's sentence (`repo_error_text`).
- An upgrade is never automatic, and a newer daemon is never replaced: no install, upgrade or reinstall copies anything onto a machine whose daemon is newer.
- `PROTOCOL` stays as plan 2 left it; no database migration.

### Files this plan shares with C1's app plan

`crates/app/src/view_models.rs` (here only `BannerVm::action` in `connection_banner`), `crates/app/src/link.rs` (two `LinkErrorKind`s), `crates/app/src/shell_state.rs` (one `ShellEvent`). Keep edits there to what the task names.

### Dependency

- `tar` (new; nothing in `Cargo.lock` writes a tar stream): the newest version that builds, `default-features = false`, in `crates/client`. Read its documentation in the Cargo registry folder before using it. It writes headers with modes, owner and times set by the caller.

### The full check and commits

- The last step of every task, from the worktree root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Before it, `pgrep -fl 'cargo test --workspace'` and wait for any other to end. Judge by `cargo test exit 0`, the clippy, fmt and themegen exits of 0, and no test `smithagentsd` listed; never by pass counts. Known flakes: the `smithagents-plugin-protocol` lib tests aborting inside `stabby`, wall-clock tests in `crates/server/tests/claude_harness.rs`, `a_command_sees_no_smithagents_variable`. Unclean only because of one: run the gate again and record both verdicts; three unclean runs in a row: stop and report BLOCKED.
- One commit per task in the style of `git log`, a body that says what and why, ending with your session's co-author trailer.

## Review Focus

1. **A working daemon stopped or replaced by a copy that is not right**: a copy that fails halfway, a bundle built for another machine, or one of another protocol. The running daemon stays, `bin` is untouched, `bin.new` is removed. Pinned in Task 2 (`a_wrong_bundle_is_removed_there_and_the_running_daemon_is_untouched`) and Task 3 (`an_upgrade_whose_copy_fails_leaves_the_old_daemon_running`).
2. **A signal to a process that is not the daemon**: a lockfile whose pid now belongs to another program. Stop and activate send nothing to it. Pinned in Task 2 (`stop_signals_only_the_daemon`).
3. **A newer daemon replaced by this app's older one.** No kind of run copies anything; the banner offers nothing. Pinned in Task 3 (`a_newer_daemon_is_never_replaced`) and Task 5.
4. **A bundle that carries more than it should**: a symbolic link (say `plugins/x -> /etc`) or a special file. Refused before one byte is sent. Pinned in Task 1 (`a_link_or_special_file_in_a_bundle_is_refused`).
5. **A copy that stalls, and "Try again".** The stalled `ssh` is killed after the stall limit, the step fails with its sentence, and "Try again" runs the steps again from the first. Pinned in Task 2 (`a_copy_without_progress_is_given_up`) and Task 4 (`try_again_runs_the_steps_again`).

## Decisions made while planning

1. **The orchestration is the client's** (`run_install` over the `Remote` trait, reporting events); the texts and the "Connect" and "Add the repository" steps are the app's, because they need the shell. Cost if wrong: none outside `install.rs`.
2. **An "Install" run that finds an older daemon stops at the check with plan 2's "older" sentence**, so the owner goes through Upgrade's confirmation; an "Upgrade" run on a machine with no daemon installs.
3. **"Try again" runs every step again from the first**: the check is cheap, and the machine may have changed meanwhile.
4. **After an install, upgrade, reinstall or restart of the open Workspace, `AppRoot` reopens it** (a new shell and link), because a link that stopped on "not installed" does not retry by itself, and a restarted daemon has a new token.
5. **The banner's "Edit…" opens the edit form of the open Workspace**, which the row menu keeps disabled: the link has stopped on the port, so nothing is connected to desynchronise; saving reopens the Workspace.
6. **The scripts share their shell functions** (finding the home, telling whether a pid is the daemon, waiting for the lockfile) through one prelude joined to each script when it is sent, so start (plan 2) and activate start the daemon the same way.
7. **Sizes are decimal megabytes**, rounded to the nearest whole, at least 1 (`48 MB`, `31 of 48 MB`).
8. **The app's own bundle** is the folder of `AppConfig::daemon_bin`: only its `smithagentsd` and `plugins/` are taken, never anything else in that folder.

---

### Task 1: Bundles and the tar stream

Tests: unit and integration tests in `crates/client` on temporary folders (no SSH).

**Files:**
- Create: `crates/client/src/remote/bundle.rs`
- Modify: `Cargo.toml` (workspace: `tar`), `crates/client/Cargo.toml`, `crates/client/src/remote/mod.rs`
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
      /// <daemons_dir>/<os>-<arch>/ when it holds one, else NoBundle naming that folder.
      pub fn find(&self, os: &str, arch: &str) -> Result<Bundle, BundleError>;
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct BundleFile { pub path: PathBuf /* relative: smithagentsd, plugins/... */, pub dir: bool, pub size: u64 }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Bundle { pub folder: PathBuf, pub files: Vec<BundleFile>, pub size: u64 }
  #[derive(Debug, thiserror::Error)]
  pub enum BundleError {
      NoBundle { folder: PathBuf },
      /// A symbolic link or a file that is neither a regular file nor a folder.
      NotAFile { path: PathBuf },
      Io { path: PathBuf, source: io::Error },
  }
  /// The bundle's tar stream: smithagentsd 0700, files under plugins/ 0600, folders 0700,
  /// owner and group 0, times 0, no names but the bundle's own; written as it goes.
  pub fn write_tar(bundle: &Bundle, out: impl Write) -> io::Result<()>;
  /// "48 MB": decimal megabytes, rounded, at least 1.
  pub fn megabytes(bytes: u64) -> u64;
  ```
- `find` reads the folder with `symlink_metadata`, so a link is seen as one; `plugins/` is walked in name order; only `smithagentsd` and `plugins/` are taken from a folder.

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
                       Err(BundleError::NoBundle { folder }) if folder == d.join("linux-aarch64")));
      assert_eq!(BundleRoots::for_app(&home, &bin, Some("/path/to/elsewhere".into())).daemons_dir,
                 PathBuf::from("/path/to/elsewhere"));
      assert_eq!(BundleRoots::for_app(&home, &bin, Some("".into())).daemons_dir, home.join("daemons"));
  }

  #[test]
  fn only_the_daemon_and_its_plugins_are_taken() {
      // the own folder also holds host-desktop and deps/: the bundle lists smithagentsd,
      // plugins/, plugins/a/, plugins/a/lib.so, in that order; size is the files' total
  }

  #[test]
  fn a_link_or_special_file_in_a_bundle_is_refused() {
      // plugins/x a symbolic link to a folder outside: NotAFile { path: .. plugins/x }
      // smithagentsd itself a symbolic link: NotAFile
  }

  #[test]
  fn the_tar_stream_has_the_modes_and_nothing_else() {
      // write_tar into a Vec; read back with tar::Archive: the entries are exactly the bundle's,
      // smithagentsd mode 0o700, plugins/a/lib.so 0o600, folders 0o700, uid 0, mtime 0, and
      // no entry is a link; unpacked with /usr/bin/tar -x -f - -C <tmp> (as the remote does)
      // the files' bytes equal the bundle's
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

### Task 2: Copy, activate, stop, log, and the Claude Code check

Tests: unit tests of the parser; tokio tests in `crates/client/tests/remote.rs` with plan 2's `FakeRemote` and the real daemon.

**Files:**
- Modify: `crates/client/src/remote/scripts.rs` (`PRELUDE`, `COPY_SCRIPT`, `ACTIVATE_SCRIPT`, `STOP_SCRIPT`, `LOG_SCRIPT`; the check's new keys; start uses the prelude), `crates/client/src/remote/check.rs` (`tar`, `claude`), `crates/client/src/remote/ops.rs` (the trait's four methods; `SshRemote`), `crates/client/src/remote/ssh.rs` (`run_with_input`), `crates/client/src/remote/error.rs`
- Modify, to keep compiling: the scripted `Remote`s of `crates/client/tests/common/mod.rs` and `crates/app/tests/common/remote.rs` gain the four methods
- Test: `crates/client/src/remote/check.rs`, `crates/client/tests/remote.rs`, `crates/client/tests/common/mod.rs` (`FakeRemote::remote_bin()`, `with_claude()`, `bundle_of_this_daemon()`, `bundle_script(line)`)

**Interfaces:**
- Consumes: Task 1's `Bundle`, `write_tar`; plan 2's `Remote`, `Ssh`, `CheckReport`, `RemoteError`.
- Produces:
  ```rust
  // check.rs
  pub struct CheckReport { /* plan 2's fields, plus */
      /// None from a check that does not report it.
      pub tar: Option<bool>,
      pub claude: Option<ClaudeFound>,
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ClaudeFound { pub path: String, pub version: String }   // the first line of --version

  // error.rs: RemoteError gains
  NoTar, CopyFailed { last_line: String }, WrongBundle { folder: PathBuf, got: Option<String> },
  DidNotStop, NoBundle { os: String, arch: String, folder: PathBuf }, BadBundle { path: PathBuf }
  // retried(): CopyFailed is retried by "Try again" only (false here, as for every install step)

  // ssh.rs
  /// Runs the script with `input` written to its stdin as it is produced; gives up (killing
  /// ssh) when no byte was taken for `stall`. With `-o Compression=yes`.
  pub async fn run_with_input(&self, script: &str, args: &[&str],
      input: impl FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
      progress: &(dyn Fn(u64) + Send + Sync), stall: Duration) -> Result<SshOutput, RemoteError>;

  // ops.rs: Remote gains
  fn copy<'a>(&'a self, bundle: &'a Bundle, progress: &'a (dyn Fn(u64) + Send + Sync))
      -> BoxFuture<'a, Result<(), RemoteError>>;      // into <home>/bin.new, checked (stall 60 s)
  fn activate(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>>;    // 45 s
  fn stop(&self) -> BoxFuture<'_, Result<(), RemoteError>>;                // 25 s
  fn log(&self) -> BoxFuture<'_, Result<Vec<String>, RemoteError>>;        // 20 s, at most 200 lines
  ```
- Scripts (POSIX `sh`, no single quote; the prelude's functions find the home, tell whether the lockfile's pid is the daemon, and wait up to 10 s for a daemon's lockfile):
  - **Check** adds `tar=1|0` (`command -v tar`), and with the login shell's `PATH` (`"$SHELL" -lc "command -v claude"`) `claude=<path>` and `claude_version=<first line of claude --version>`, both empty when not found.
  - **Copy** (home, the expected version line): removes `bin.new`, makes it (0700), `tar -x -f - -C bin.new`, runs `bin.new/smithagentsd --version`; the exact expected line prints `copied=1`; anything else removes `bin.new` and prints `copied=0` and `got=<its first line, or empty>`. The progress counts bytes taken by `ssh`'s stdin.
  - **Stop** (home): when the lockfile's pid is the daemon, SIGTERM, wait 15 s for it to end, SIGKILL; prints `stopped=1` (also when nothing ran) or `stopped=0`.
  - **Activate** (home, listen): stops as Stop does (`stopped=0` ends it there, nothing moved), then replaces `bin` with `bin.new` (the old `bin` moved aside and removed after), then starts as plan 2's start does and prints its answer.
  - **Log** (home): `log_begin=1` and the last 200 lines of `run/daemon.log`.
- `SshRemote::copy`: `WrongBundle { folder: bundle.folder, got }` on `copied=0` (`got` None for an empty line); a failed `tar` or `ssh` is `CopyFailed { last_line }`. `activate` and `stop`: `stopped=0` is `DidNotStop`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // check.rs unit tests
  #[test]
  fn the_check_says_tar_and_claude() {
      // "tar=0" -> Some(false); "claude=/path/to/claude\nclaude_version=2.1.0 (Claude Code)" ->
      // Some(ClaudeFound { .. }); "claude=" -> None; a check of plan 2 (no keys) -> tar None, claude None
  }

  // crates/client/tests/remote.rs (FakeRemote, the real daemon)
  #[tokio::test]
  async fn the_check_finds_claude_only_on_the_login_paths_test_script() {
      assert_eq!(remote.check().await.unwrap().claude, None);    // no remote-bin/claude
      fake.with_claude();
      let found = remote.check().await.unwrap().claude.unwrap();
      assert_eq!(found.version, "2.1.0 (Claude Code)");
      assert!(found.path.starts_with(&fake.remote_bin().display().to_string()));
  }

  #[tokio::test]
  async fn a_bundle_is_copied_checked_and_activated() {
      // no daemon on the remote; bundle_of_this_daemon()
      let progress = Mutex::new(Vec::new());
      remote.copy(&bundle, &|n| progress.lock().unwrap().push(n)).await.unwrap();
      assert_eq!(*progress.lock().unwrap().last().unwrap(), tar_len(&bundle));
      // <home>/bin.new/smithagentsd mode 0700; <home>/bin absent
      let info = remote.activate().await.unwrap();
      // <home>/bin/smithagentsd exists, bin.new is gone, info.pid is alive, the check says running
      // the copy call had "-o Compression=yes"
  }

  #[tokio::test]
  async fn a_wrong_bundle_is_removed_there_and_the_running_daemon_is_untouched() {
      // a daemon running from bin (put by hand); bundle_script("smithagentsd 0.1.0 protocol 99")
      let err = remote.copy(&other, &|_| {}).await.unwrap_err();
      assert_eq!(err, RemoteError::WrongBundle { folder: other.folder.clone(), got: Some("smithagentsd 0.1.0 protocol 99".into()) });
      // bin.new is gone, bin/smithagentsd unchanged (same bytes), the daemon's pid alive and the same
      // a script that exits 126 printing nothing: got None
  }

  #[tokio::test]
  async fn a_copy_without_progress_is_given_up() {
      // fake.hang() for the copy call; run_with_input with stall 300 ms
      assert!(matches!(err, RemoteError::CopyFailed { .. }));
      // the hanging fake-ssh's pid is gone within 5 s
  }

  #[tokio::test]
  async fn stop_signals_only_the_daemon() {
      // a lockfile naming the pid of a `sleep 30` the test started: stop() answers Ok, the sleep is alive
      // a real daemon: stop() ends it within 25 s and its lockfile is gone
  }

  #[tokio::test]
  async fn the_log_is_the_last_200_lines() {
      // run/daemon.log with 250 numbered lines: log() answers lines 51 to 250
  }

  #[tokio::test]
  async fn the_install_puts_no_token_in_an_argument_or_a_log_line() {
      // log_capture() (plan 2); copy, activate, log; the activated daemon's token (from its lockfile)
      // is in no fake-ssh call's arguments, in no captured log line, and in no line log() answered
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test remote copy 2>&1 | head -20`.

- [ ] **Step 3: The scripts and the prelude**, then the parser, the runner's input, and `SshRemote`'s four methods, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 5: Commit** — `feat(client): copy, activate, stop and read the log of a daemon over SSH`.

---

### Task 3: The steps of an install, an upgrade, a reinstall and a restart

Tests: tokio tests in `crates/client/tests/install.rs` with a scripted `Remote` (no SSH), and one end to end with `FakeRemote`.

**Files:**
- Create: `crates/client/src/remote/install.rs`
- Modify: `crates/client/src/remote/mod.rs`
- Test: `crates/client/tests/install.rs`

**Interfaces:**
- Consumes: Tasks 1 and 2; plan 2's `version_order`, `DaemonVersion::this_build`.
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
      Progress { done: u64, total: u64 },
      Done(Step, StepNote),
      Failed(Step, RemoteError),
  }
  #[derive(Debug, Clone, PartialEq)]
  pub enum StepNote { None, Machine { os: String, arch: String, claude: Option<ClaudeFound>, tar: Option<bool> },
                      Copied { bytes: u64 }, AlreadyInstalled, Started(DaemonInfo) }
  /// Runs `kind`'s steps on `remote`, reporting each; returns the daemon running at the end.
  pub async fn run_install(remote: &dyn Remote, kind: InstallKind, bundles: &BundleRoots,
                           events: &mut (dyn FnMut(InstallEvent) + Send)) -> Result<DaemonInfo, (Step, RemoteError)>;
  ```
- The rules, in order:
  1. `check`: an SSH failure fails `Ssh`; `NoCheck` fails `Check`; else `Ssh` and `Check` are done (`Machine`).
  2. A newer daemon fails `Check` with `Newer` whatever the kind. An older one fails `Check` with `Older` for `Install` (the owner goes through Upgrade); `Upgrade` and `Reinstall` go on.
  3. `Copy` (not for `Restart`): needed for `Reinstall`, or when the daemon is missing, unusable or older; else `AlreadyInstalled`. When needed: `tar=0` fails it with `NoTar`; `bundles.find(os, arch)` fails it with `NoBundle` or `BadBundle`; then `copy`, with `Progress` events, done `Copied`.
  4. `Start`: after a copy, `activate`; for `Restart`, `stop` then `start`; else `start`. Done `Started`.
  - The old daemon is stopped only inside `activate` or `Restart`'s `stop`, both after every check and the copy succeeded.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn an_install_runs_its_four_steps_in_order() {
      // scripted: check Missing with tar and claude; copy ok (reporting progress); activate answers info
      // the events, with the Progress ones left out:
      //   Running(Ssh), Done(Ssh, None), Running(Check), Done(Check, Machine { .. }),
      //   Running(Copy), Done(Copy, Copied { bytes }), Running(Start), Done(Start, Started(info))
      assert_eq!(scripted.calls(), ["check", "copy", "activate"]);
  }

  #[tokio::test]
  async fn the_right_daemon_is_not_copied_again() {
      // Found(this build), not running: Done(Copy, AlreadyInstalled); calls ["check", "start"]
      // Reinstall on the same: calls ["check", "copy", "activate"]
  }

  #[tokio::test]
  async fn a_newer_daemon_is_never_replaced() {
      for kind in [Install, Upgrade, Reinstall] {
          // check Found(newer): Err((Check, Newer{..})); calls ["check"]: nothing copied, nothing stopped
      }
  }

  #[tokio::test]
  async fn an_install_on_an_older_daemon_asks_for_the_upgrade() {
      // Install: Err((Check, Older{..})); Upgrade: calls ["check", "copy", "activate"]
  }

  #[tokio::test]
  async fn an_upgrade_whose_copy_fails_leaves_the_old_daemon_running() {
      // check Found(older), running Some(old); copy fails CopyFailed: Err((Copy, ..)); calls ["check", "copy"]
      // end to end with FakeRemote: the daemon put by hand is running; a Reinstall whose copy is made
      // to fail (a bundle whose tar stream the fake remote's tar refuses: fake.fail for the copy call):
      // the daemon's pid is still alive, bin is unchanged, and bin.new is gone
  }

  #[tokio::test]
  async fn no_tar_or_no_bundle_stops_at_the_copy() {
      // tar=0: Err((Copy, NoTar)); empty BundleRoots: Err((Copy, NoBundle { os: "linux", arch: "x86_64",
      // folder: <daemons_dir>/linux-x86_64 }))
  }

  #[tokio::test]
  async fn a_restart_stops_then_starts() { /* calls ["check", "stop", "start"]; no Copy event */ }

  #[tokio::test]
  async fn an_install_over_ssh_works_end_to_end() {
      // FakeRemote with no daemon, with_claude(), bundle_of_this_daemon() under daemons_dir/<os>-<arch>
      // run_install(Install) -> the daemon runs from <home>/bin; plan 2's Connector then connects over HTTPS
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test install 2>&1 | head -20`.

- [ ] **Step 3: Implement `install.rs`**, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 5: Commit** — `feat(client): the steps of installing, upgrading and restarting a remote daemon`.

---

### Task 4: The steps in the start page

Tests: pure (`tests/install_vm.rs`) and headless (`tests/app_root.rs`), with a scripted `Remote` (no SSH).

**Files:**
- Create: `crates/app/src/install_vm.rs`, `crates/app/src/remote_runner.rs`, `crates/app/src/views/workspaces/steps.rs`, `crates/app/src/views/workspaces/daemon_log.rs`
- Modify: `crates/app/src/lib.rs` (modules; `AppConfig` gives `BundleRoots::for_app(app_home, daemon_bin, env SMITHAGENTS_DAEMONS_DIR)`), `crates/app/src/app_root.rs` (`AppRootOptions::remotes`, `AppRootOptions::bundles`; `run_steps`, `reopen`), `crates/app/src/workspace_vm.rs` (`row_menu` gains the SSH items), `crates/app/src/views/workspaces/{mod,remove}.rs` (row menu; the confirmations)
- Test: `crates/app/tests/install_vm.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/workspace_vm.rs`

**Interfaces:**
- Consumes: Task 3's `run_install`, `InstallEvent`, `InstallKind`; plan 2's `SshRuntime::remote_config`, `remote_failure_text`, `PathInUse`; plan 1's page and `AppRoot`.
- Produces:
  ```rust
  // install_vm.rs (pure)
  pub const STEP_LABELS: [&str; 6] = ["Connect over SSH", "Check the machine", "Copy the daemon",
                                       "Start the daemon", "Connect", "Add the repository"];
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum StepState { Pending, Running(Option<String>), Done(Option<String>), Failed(String) }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct StepsVm { pub rows: Vec<(&'static str, StepState)>, pub warnings: Vec<String>,
                       pub try_again: bool, pub note: Option<String> }
  /// The labels of `kind`'s steps, then "Connect", then "Add the repository" when
  /// `with_repository`; all pending.
  pub fn steps_vm(kind: InstallKind, with_repository: bool) -> StepsVm;
  impl StepsVm {
      pub fn apply(&mut self, name: &str, destination: &str, event: &InstallEvent);
      pub fn connected(&mut self, path: Option<&PathInUse>);         // Connect done
      pub fn link_stopped(&mut self, sentence: &str);                 // Connect failed
      pub fn repository(&mut self, result: Result<(), String>);       // Add the repository
      /// Once, after a first install finished: the sign-in note.
      pub fn finished_install(&mut self, destination: &str);
  }
  pub fn machine_text(os: &str, arch: &str, claude: Option<&ClaudeFound>) -> String;  // "Linux x86_64 · 2.1.0 (Claude Code)"
  pub fn connect_step_text(path: Option<&PathInUse>) -> String;                    // "HTTPS, port 7443", ...
  pub fn copy_progress_text(done: u64, total: u64) -> String;                      // "31 of 48 MB"
  pub fn install_failure_text(name: &str, destination: &str, error: &RemoteError) -> String;
  pub fn confirm_texts(kind: InstallKind, name: &str) -> Option<(String, String, &'static str)>;  // title, text, button; None for Install

  // remote_runner.rs
  /// A tokio runtime on a thread of its own for remote operations outside a link; dropping it
  /// cancels what still runs (an ssh it started is killed).
  pub struct RemoteRunner { /* .. */ }
  impl RemoteRunner {
      pub fn start() -> Self;
      pub fn run<T: Send + 'static>(&self, work: BoxFuture<'static, T>) -> impl Future<Output = Option<T>>;
  }

  // app_root.rs
  pub type RemoteFactory = Box<dyn Fn(&SshRuntime) -> Arc<dyn Remote>>;
  pub struct AppRootOptions { /* plan 1's fields, plus */ pub remotes: RemoteFactory, pub bundles: BundleRoots }
  impl AppRoot {
      /// Shows the page on the steps of `kind` for SSH Workspace `id` (after its confirmation for
      /// Upgrade, Reinstall and Restart, Cancel the default), runs them on the RemoteRunner, then
      /// opens the Workspace (or reopens it when it is the open one) for "Connect".
      pub fn run_steps(&mut self, id: &WorkspaceId, kind: InstallKind, window: &mut Window, cx: &mut Context<Self>);
      /// Drops the open Workspace's shell and builds it again.
      pub fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>);
  }
  ```
- `Create Workspace` for an SSH runtime saves the entry, then `run_steps(id, Install)`. The row menu of an SSH Workspace adds `Restart daemon…` (Restart), `Reinstall daemon…` (Reinstall) and `Show daemon log` (the page shows `Daemon log of <name>`, the lines in a monospaced, scrollable block, `The log is empty.` when there is none, and a `Back` button); these stay enabled on the open Workspace. "Connect" is done when the open shell's model is `Connected` (its text from `connect_step_text(model.data_path())`), and failed when its link reports `LinkFailure::Stopped`. "Try again" runs the steps again from the first. Claude Code not found adds its warning and the steps go on. `run` builds `AppRootOptions::remotes` as `SshRemote::new(runtime.remote_config(&app.ssh_program))`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/install_vm.rs (pure)
  #[test]
  fn the_steps_say_what_they_did() {
      let mut vm = steps_vm(InstallKind::Install, true);
      assert_eq!(vm.rows.iter().map(|r| r.0).collect::<Vec<_>>(), STEP_LABELS);
      vm.apply("build box", "dev@build.example", &Done(Step::Check, machine("linux", "x86_64", Some("2.1.0 (Claude Code)"))));
      assert_eq!(vm.rows[1].1, StepState::Done(Some("Linux x86_64 · 2.1.0 (Claude Code)".into())));
      vm.apply(.., &Progress { done: 31_000_000, total: 48_000_000 });
      assert_eq!(vm.rows[2].1, StepState::Running(Some("31 of 48 MB".into())));
      vm.apply(.., &Done(Step::Copy, StepNote::Copied { bytes: 48_000_000 }));
      assert_eq!(vm.rows[2].1, StepState::Done(Some("48 MB".into())));
      vm.connected(Some(&PathInUse::PortForward(ForwardReason::Unreachable { host: "build.example".into(), port: 7443 })));
      assert_eq!(vm.rows[4].1, StepState::Done(Some("SSH port-forward: port 7443 cannot be reached from this computer".into())));
      // Restart's steps: no "Copy the daemon"; without a repository: no "Add the repository"
  }

  #[test]
  fn claude_code_missing_is_a_warning_and_the_steps_go_on() {
      // Done(Check, Machine { claude: None, .. }): the row reads "Linux x86_64" and warnings ==
      // ["Claude Code is not installed on build box, so agents cannot run there yet. Install it on that machine and sign in there. SmithAgents never signs in for you."]
      // finished_install: note == "SmithAgents does not check that Claude Code is signed in. To sign in: ssh dev@build.example, then run claude."
  }

  #[test]
  fn every_install_failure_has_its_sentence() {
      // NoBundle { "linux", "x86_64", "/path/to/daemons/linux-x86_64" }:
      // "There is no SmithAgents daemon for Linux x86_64 on this computer. Put smithagentsd for that kind of machine in /path/to/daemons/linux-x86_64, then try again."
      // NoTar, CopyFailed, DidNotStop: their rows; WrongBundle with got None:
      // "The daemon in /path/to/daemons/linux-x86_64 is not a program that machine can run; this app needs smithagentsd 0.1.0 protocol 2."
      // any other error: plan 2's remote_failure_text; a failed step sets try_again
  }

  #[test]
  fn the_confirmations_read_as_the_design_says() {
      assert_eq!(confirm_texts(InstallKind::Upgrade, "build box"), Some((
          "Upgrade the daemon on build box?".into(),
          "The daemon there stops while it is replaced. Agents working on build box are cut off mid-turn and show as dead until they get their next message.".into(),
          "Upgrade")));
      assert_eq!(confirm_texts(InstallKind::Install, "build box"), None);
  }

  // crates/app/tests/app_root.rs (headless; remotes = a factory returning a ScriptedRemote; offline shells)
  #[gpui_kit::test]
  fn a_new_ssh_workspace_is_installed_in_the_page_then_opened(cx: &mut TestAppContext) {
      // Create with "Another machine, over SSH": the page shows the steps; the scripted remote answers
      // Missing, copy, activate; when the steps end the Workspace is open and Connect is done
      // the note about signing in is shown
  }

  #[gpui_kit::test]
  fn try_again_runs_the_steps_again(cx: &mut TestAppContext) {
      // first check answers SshFailed: Connect over SSH failed with its sentence and "Try again";
      // the second answers Missing...: every step done; the scripted remote saw two checks
  }

  #[gpui_kit::test]
  fn restart_asks_first_and_cancel_is_the_default(cx: &mut TestAppContext) {
      // the row's Restart daemon…: "Restart the daemon on build box?"; Enter: nothing called;
      // Restart: calls check, stop, start, and the open Workspace is reopened (a new shell entity)
  }

  #[gpui_kit::test]
  fn show_daemon_log_shows_its_lines(cx: &mut TestAppContext) { /* log answers ["a", "b"]: both shown; Back returns */ }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test install_vm 2>&1 | head -20`.

- [ ] **Step 3: `install_vm.rs`, `RemoteRunner`**, as under Interfaces.

- [ ] **Step 4: The steps and log views, the row menu's items, the confirmations, `run_steps` and `reopen`.** The steps' events reach GPUI through a channel a foreground task drains, as the link's actions do.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): install, upgrade, reinstall and restart a remote daemon from the start page`.

---

### Task 5: "Install…" and "Upgrade…" from the banner

Tests: pure (`tests/view_models.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/link.rs` (`LinkErrorKind::PortInUse`, `LinkErrorKind::NotAnswering`; the mapping of plan 2), `crates/app/src/view_models.rs` (`BannerVm::action`, `BannerAction`), `crates/app/src/views/banner.rs` (the button), `crates/app/src/shell_state.rs` (`ShellEvent::BannerAction`), `crates/app/src/app_root.rs` (handles it)
- Test: `crates/app/tests/view_models.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: Task 4's `run_steps`; plan 2's `LinkFailure::Stopped`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum BannerAction { Install, Upgrade, Edit, Workspaces }
  impl BannerAction { pub fn label(self) -> &'static str; }  // "Install…", "Upgrade…", "Edit…", "Workspaces…"
  pub struct BannerVm { pub text: String, pub severity: BannerSeverity, pub action: Option<BannerAction> }
  ShellEvent::BannerAction(BannerAction)
  ```
- `connection_banner`: `Stopped` of kind `NotInstalled` offers Install, `Older` Upgrade, `PortInUse` Edit; `Other` of kind `NotAnswering` (from the third failure in a row) offers Workspaces; `Newer` and everything else, none. The banner draws the action as a button after its text; a click asks the state to emit the event. `AppRoot`: Install runs `run_steps(open, Install)`; Upgrade shows the page on the Upgrade confirmation; Edit opens the edit form of the open Workspace (Decision 5) and saving it reopens the Workspace; Workspaces shows the page.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/view_models.rs
  #[test]
  fn the_banner_offers_what_the_owner_can_do() {
      let stopped = |kind| LinkFailure::Stopped { message: "x".into(), kind };
      assert_eq!(banner(&stopped(LinkErrorKind::NotInstalled)).action, Some(BannerAction::Install));
      assert_eq!(banner(&stopped(LinkErrorKind::Older)).action, Some(BannerAction::Upgrade));
      assert_eq!(banner(&stopped(LinkErrorKind::Newer)).action, None);
      assert_eq!(banner(&stopped(LinkErrorKind::PortInUse)).action, Some(BannerAction::Edit));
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
      // "Upgrade…": "Upgrade the daemon on build box?" with Cancel focused; Cancel: nothing called
  }

  #[gpui_kit::test]
  fn a_newer_daemon_offers_nothing(cx: &mut TestAppContext) {
      // Stopped Newer: the banner reads plan 2's newer sentence and has no button; the scripted remote saw no copy
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test view_models banner_offers 2>&1 | head -20`.

- [ ] **Step 3: Implement**, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): Install… and Upgrade… from the connection banner`.

---

### Task 6: The first repository of a new Workspace

Tests: pure (`tests/workspace_vm.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/views/workspaces/form.rs` (the field), `crates/app/src/workspace_vm.rs` (`validate_first_repository`), `crates/app/src/app_root.rs` (`PendingRepository`, added once connected), `crates/app/src/install_vm.rs` (the step's result)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: folder mode's `ADD_CHOICES`, `validate_repo_path_input_in`, `repo_error_text`, `CLONE_UNSUPPORTED_TEXT`, `ABSOLUTE_PATH_TEXT`; plan 2's `ShellState::repo_path_home`; Task 4's steps.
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

  // app_root.rs
  impl AppRoot {
      /// Plan 2's create_workspace, with the first repository: kept until the new Workspace's shell
      /// is connected, then added through its agent commands with the path expanded by
      /// `validate_repo_path_input_in(path, state.repo_path_home())`.
      pub fn create_workspace(&mut self, name: String, runtime: Runtime, first: Option<FirstRepository>,
                              window: &mut Window, cx: &mut Context<Self>) -> Result<WorkspaceId, String>;
  }
  ```
- The form shows, for every runtime, the three choices of `ADD_CHOICES` (the first selected) and the path field, labelled `First repository`, with `You can add repositories later in Settings.` under it. A refusal shows under the path and nothing is sent. Once added, nothing more; when the daemon refuses it, the Workspace stays, Settings is shown on Source repositories (`request_settings_focus(SettingsSection::Repositories)`) and the status bar shows `repo_error_text` as an Error. For an SSH Workspace the same result also completes "Add the repository".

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

  // crates/app/tests/app_root.rs (headless; offline shells whose fake agent commands record add_repo)
  #[gpui_kit::test]
  fn the_first_repository_is_added_once_connected(cx: &mut TestAppContext) {
      // local Workspace, "An existing git repository", "/path/to/repo": after Create, the new
      // shell's commands got add_repo("/path/to/repo", Git) once, after it was Connected
  }

  #[gpui_kit::test]
  fn a_refused_first_repository_leaves_the_workspace_and_says_why(cx: &mut TestAppContext) {
      // the fake answers repo_overlaps: the Workspace is still listed and open, the Settings pane
      // is shown on Source repositories, the status reads
      // "That folder overlaps another repository of this Workspace." as an Error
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

### Task 7: `docs/remote-runtimes.md`

Tests: none of its own; the gate still runs.

**Files:**
- Create: `docs/remote-runtimes.md`

- [ ] **Step 1: Write the document**, in the voice of `docs/feedback.md`, with these sections and facts, and nothing personal (`dev@build.example`, `/path/to/...`):
  - **What a Workspace on another machine is**: an SSH destination, the daemon there in `<home>/bin`, its data in `<home>`; the app keeps only `app-workspaces.json` (no token, no fingerprint, no password, no key).
  - **What the machine needs**: an SSH server the owner reaches without a prompt (`ssh dev@build.example` works in a terminal; a key with a passphrase is in the agent), a POSIX `sh` (not Windows; a login shell other than `csh`), `tar`; Claude Code installed and signed in there by the owner (`ssh dev@build.example`, then `claude`).
  - **Where the daemon comes from**: the three places in order, `SMITHAGENTS_DAEMONS_DIR`, the folder names (`linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `macos-x86_64`), and what a bundle holds (`smithagentsd`, `plugins/`). Making one for Linux: build on a Linux machine (the remote itself will do, with Rust, a C compiler and a few gigabytes of memory) with `cargo build --release -p smithagents-server` and `cargo plugins pack --release`, then leave `target/release/smithagentsd` and `target/release/plugins/` in `<home>/bin/` there, or copy them into `<daemons folder>/linux-x86_64/` here; or cross-compile on this computer with a tool you install yourself. SmithAgents builds and downloads nothing.
  - **How the app talks to it**: HTTPS to port 7443 (changeable) with a certificate made at each start and checked against the fingerprint read over SSH, never a prompt to trust one; the SSH port-forward when the port cannot be reached, or always with "Always an SSH port-forward". **Security note**: with HTTPS, the daemon listens on every interface of that machine (`0.0.0.0`, changeable under Advanced) and answers nothing without the Workspace's token, but it runs agents with their permissions bypassed: choose "Always an SSH port-forward", or a firewall, when that port should not be open.
  - **Install, upgrade, restart, the log**: the steps; an upgrade asks first and cuts off working agents; a newer daemon is never replaced ("Update this app"); there is no automatic way back.
  - **When something is wrong**: the design's recovery table, in prose, with the sentences the app shows.
  - **Limits**: no Windows; one known limit, a machine that ends a user's processes when the last session closes stops the daemon with the SSH session (the next connect starts it again; running it as a service of that machine is the fix, and is not done by SmithAgents).

- [ ] **Step 2: Check it** against the design's sections it restates (names, ports, folders, sentences) and against `rules.md`'s public-repository rule: no home path, no real host, no owner's tool.

- [ ] **Step 3: Run the gate.** Expected: clean.

- [ ] **Step 4: Commit** — `docs: remote runtimes: what a machine needs, where the daemon comes from, and recovery`.

---

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" list (the wrong bundle, the upgrade whose copy fails, the newer daemon, stop and a reused pid, the token in no argument or log) and the Review Focus above, then the three plans' branch as a whole against the design's "Calls made for the owner".
- An owner can create a Workspace on another machine from the start page, see it installed step by step, upgrade, reinstall and restart its daemon, read its log, and recover from the banner.
- Nothing is pushed and no pull request is opened.
