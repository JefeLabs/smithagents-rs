# Area 7: Remote SSH Control Plane & `scripts.rs` Redesign (Design)

Status: implemented (2026-12-05, remed/area-7).
Audit area: **Area 7 (P2 — High-Med)**.
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 7).

---

## 1. Problem Statement & Goals

Managing remote daemons over SSH currently relies on `crates/client/src/remote/scripts.rs` (**7,257 LOC**: 1,381 LOC of 24 nested `macro_rules!` assembling 9 single-line POSIX scripts + 5,876 LOC inline tests), `ssh.rs` (1,682 LOC), `error.rs`, and `tools/fake-ssh`. Because `Script::new` (`ssh.rs:165-177`) forbids `'`, `\`, `!`, and `\n` to embed entire programs inside single-quoted `sh -c '...'` login-shell commands, the remote control plane has accumulated severe fragility and real bugs:

1. **Root-directory corruption on empty `$HOME` (`scripts.rs:121-125`):** `home!()` expands `~/` into `"$HOME/${h#??}"` without checking `[ -n "$HOME" ]`. In minimal/container environments where `$HOME` is empty, `~/.smithagents` silently expands to `/.smithagents` and passes `COPY_SCRIPT`'s `/*` check.
2. **Unmaintainable macro-shell DSL & shell portability bugs:**
   - 24 nested macros sharing ~65 1–2 letter global variables, synthesizing backslashes via `od -c`/`awk` (`L364-375`), and working around forbidden `!` via `jobs -p` (`L1069` — **broken on `zsh`**, causing 10 s stalls and false `DidNotStart` errors).
   - `login_path!` (`L644-651`) runs `"$SHELL" -lc`, which fails on `csh`/`tcsh` (and runs with no timeout of its own).
   - `MACHINE_SCRIPT` (`L777-780`) reads `/proc/net/tcp{,6}` via shell `while read` (1 byte per `read(2)` syscall in `dash`, stalling multi-second on busy hosts).
   - `TOOLS_SCRIPT` (`L1004-1042`) duplicates `CommandFinder` in POSIX shell and maintains sync via an `include_str!("../../../plugin-host/src/commands.rs")` raw source-scraping test (`L6950-7019`).
3. **SSH process-group & cleanup hazards (`ssh.rs:56-78, 442, 748-807, 1051-1300`):**
   - `OPTIONS` omits `-o ControlMaster=no -o ControlPersist=no`: if a user's `~/.ssh/config` enables `ControlPersist`, `Ssh::run` spawns a persistent master inside `smithagents`'s `process_group(0)`, causing a 1 s `DRAIN_AFTER_EXIT` stall on every call and **killing the user's unrelated SSH sessions** via `kill_group(SIGKILL)` on timeout/drop.
   - `SocketDir::new()` runs blocking `std::fs` on async workers, and `SocketDir::drop` runs 3 zero-delay remove attempts immediately after un-reaped `SIGKILL`, leaking `/tmp/smithagents-*`.
   - `socket::probe` (`L1163-1169`) opens spurious real forwarded TCP connections to the remote daemon every 50 ms.
   - `start_input` (`L590-698`) leaks its writer `JoinHandle` and swallows input errors when `ssh` exits early or breaks the pipe.
4. **Brittle framing, misclassified stderr, aggressive retries & missing remote lock:**
   - Static output prefixes (`started=`, `copied=`, `stopped=`, `moved=`, `log_bytes=`) collide with MOTD/`.profile` output, and parsers disagree on first-match vs `rposition`.
   - `Tail` collapses stderr to `last_line()` (`ssh.rs:829`), so trailing OpenSSH lines (`Connection closed by ...`, `ProxyJump` noise) break `host_key_failure()` and `permission_failure()`. Meanwhile `RemoteError::retried()` (`error.rs:174-183`) retries auth and host-key failures indefinitely (risking `fail2ban` lockouts).
   - Concurrent `install`/`activate`/`start` calls from two clients have **no remote concurrency lock** (`ops.rs:164-168`, `install.rs:226-234`).
5. **`tools/fake-ssh` divergence (`tools/fake-ssh/src/main.rs:137-167, 525-537`):** Duplicates SSH option allowlists and always runs `/bin/sh -c` even when a non-sh login shell (`zsh`/`csh`/`fish`) is configured.

### Goals
- Move post-install remote operations (`status`, `stop`, `log`, `tools`, `start`, `activate`) into structured JSON subcommands of `smithagentsd`, shrinking shell code strictly to minimal bootstrap scripts.
- Replace the 24-macro single-line `sh -c` straitjacket with clean, `shellcheck`-lintable `.sh` files streamed over `sh -s -- <args>` stdin, fixing empty `$HOME`, `zsh` `$!`, `csh`/`tcsh` login path, `/proc/net/tcp`, and deleting the `include_str!` source scraper.
- Fix SSH `ControlPersist` killing, `SocketDir` cleanup, spurious readiness TCP probes, swallowed input errors, per-call random framing sentinels, full-tail stderr classification, non-retryable auth/host-key errors, remote concurrency locking, and `fake-ssh` contract sync.

---

## 2. Delegating Post-Install Operations to `smithagentsd` Subcommands

Keep existing `--version` (`smithagentsd <v> protocol <n>`), and add focused local-management subcommands to `crates/smithagentsd` outputting single-line JSON framed by an optional `--sentinel <nonce>` flag:

| Subcommand | Replaces Script | What It Does in Safe Rust (Eliminating Shell) |
|---|---|---|
| `smithagentsd status --home <h>` | `CHECK_SCRIPT` (`running!` / `lock`) when installed | Acquires non-blocking `daemon.lock` flock check + reads `daemon.json` + checks process identity cleanly (no `dd`/`ps`/`/proc` shell parsing). |
| `smithagentsd stop --home <h>` | `STOP_SCRIPT` (85× `ps` forks!) | Verifies `daemon.lock` + `daemon.json` PID identity, sends `SIGTERM` with 15 s poll → `SIGKILL` with 2 s poll, under remote control lock. |
| `smithagentsd log --home <h>` | `LOG_SCRIPT` | Seeks to last 256 KiB of `run/daemon.log`, drops partial first line, emits last 200 lines atomically (no `wc`/`tail` races). |
| `smithagentsd tools` | `TOOLS_SCRIPT` when installed | Calls `CommandFinder::default()` directly — **zero duplication** with `plugin-host/src/commands.rs`. |
| `smithagentsd start --home <h> [--listen <addr>]` | `START_SCRIPT` body | Acquires remote control lock, rotates `daemon.log` > 10 MiB, launches detached daemon (`systemd-run --user --scope` when user manager active, else `setsid`), waits for lockfile/exit code cleanly in Rust (eliminating `jobs -p` / `zsh` bug!). |
| `smithagentsd activate --home <h> [--listen <addr>]` (invoked on `bin.new/smithagentsd`) | `ACTIVATE_SCRIPT` body | Acquires remote control lock, validates mount/ownership, stops old daemon, atomically swaps `bin` ↔ `bin.old` ↔ `bin.new`, cleans `bin.old`, and starts the new daemon. |

**Backward compatibility (`[my call]`):** Probe `smithagentsd --version` (and `protocol >= N` / `--help` capability); if a remote runs an older daemon without subcommands (or no daemon yet during first install), run the clean `.sh` bootstrap fallback for `check`, `machine`, `copy`, and legacy `stop`/`log`.

---

## 3. Replacing the Single-Line Macro DSL (`crates/client/src/remote/scripts/`)

1. **Real `.sh` files via `include_str!` + `sh -s -- <args>` stdin streaming:**
   - Replace the 1,381-LOC macro monolith with clean, readable, `shellcheck`-verified POSIX scripts under `crates/client/src/remote/scripts/`:
     - `check.sh`, `machine.sh`, `tools_bootstrap.sh`, `copy_unpack.sh`, `legacy_stop.sh`, `legacy_log.sh`, `own_connection.sh`.
   - Move the 5,876-LOC inline test suite out of `src/remote/scripts.rs` into `crates/client/tests/remote_scripts.rs`.
   - For all scripts whose stdin is unused, run `sh -s -- '<nonce>' '<arg1>' ...` and pipe the `.sh` file contents over `ssh` stdin, then close stdin. Because the script body never touches the remote login shell's command line, `'`, `\`, `!`, `$!`, `!=`, `\n`, functions, and comments work identically under `bash`, `zsh`, `dash`, `ksh`, `csh`, `tcsh`, and `fish`!
   - **Exception — `copy` (stdin carries the tar stream):** Keep a minimal ~15-line single-quote-safe `sh -c` unpacker that ONLY: (a) resolves & validates `$HOME`, (b) acquires the remote control lock, (c) unpacks `tar -x -f - -C "$h/bin.part"`, and (d) invokes `"$h/bin.part/smithagentsd" verify-copy --home "$h" --version "$v" --entries "$n"` — shifting all mount/file-count/version verification into the newly unpacked Rust binary!
2. **Concrete shell bug fixes:**
   - **Empty `$HOME` guard:** Every script checks `[ -n "$HOME" ]` and `case "$HOME" in /*) ;; *) fail "HOME is not an absolute path";; esac` before expanding `~/`; fails explicitly instead of touching `/.smithagents`.
   - **`zsh` `$!`:** Use standard POSIX `$!` (works in `sh -s` across all shells) and Rust child-process tracking in `smithagentsd start`.
   - **`csh`/`tcsh`/`fish` login `PATH`:** Dispatch on `${SHELL##*/}`: `csh|tcsh` pipes `printf 'printenv PATH\n'` to `"$SHELL" -l` under a bounded `timeout` (e.g., 5 s), `fish` runs `"$SHELL" -l -c ...`, POSIX shells run `"$SHELL" -lc ...` under bounded timeout.
   - **`/proc/net/tcp{,6}` lookup:** Replace byte-at-a-time shell `while read` with a single `awk` invocation (or Rust `BufReader` in `smithagentsd machine`).
   - **Delete `include_str!("../../../plugin-host/src/commands.rs")` scraper (`scripts.rs:6950-7019`):** Share `FINDER_FIXED_DIRS` / `CHECK_ENV` constants via `smithagents-core` (or `plugin-host` dev-dep) and replace source scraping with a **behavioral equivalence test** running both `CommandFinder` and the script/subcommand against temp directories with varied permissions.

---

## 4. `ssh.rs`, Framing Sentinels, Stderr Classification, Retries & Remote Lock

1. **`ControlMaster` / `ControlPersist` isolation (`ssh.rs:56-78`):**
   - Add `-o ControlMaster=no -o ControlPersist=no` to `OPTIONS` for **every** `ssh` command. Users' existing ControlMasters can still be reused if configured, while `smithagents` never spawns a persistent master inside its `process_group(0)`—preventing `kill_group(SIGKILL)` from killing unrelated sessions and allowing `DRAIN_AFTER_EXIT` to shrink from 1 s to 200 ms.
2. **Async `SocketDir` & leak-free `Forward` teardown (`ssh.rs:1051-1300`):**
   - Run `SocketDir::new()` via `tokio::task::spawn_blocking`.
   - Add `pub async fn Forward::close(self)`: kills `ssh`, `reap(&mut ssh).await` **first**, then removes socket + dir via `spawn_blocking`. Fallback `Drop` offloads bounded reap + cleanup rather than 3 zero-delay syscalls on an async worker.
3. **Eliminate spurious TCP readiness probes (`ssh.rs:1095-1169`):**
   - Poll readiness via `tokio::fs::symlink_metadata(&socket)` checking `is_socket() && uid() == user && (mode & 0o077) == 0` while `ssh.try_wait()?.is_none()`. Add a brief `ECONNREFUSED` retry (~50 ms total) in `Relay::connect_plain` to cover `bind → listen`, removing all spurious `direct-tcpip` connections to the remote daemon.
4. **Propagate `start_input` errors & join writer thread (`ssh.rs:503-698`):**
   - Return `io::Result<(Receiver<Chunk>, oneshot::Receiver<io::Result<()>>, JoinHandle<()>)>` from `start_input`.
   - Always check the `oneshot` writer result when `call_with_input` finishes or hits broken pipe (`Fed::Broke`) so tar/IO errors are never silently swallowed, and reap the thread cleanly.
5. **Per-invocation random framing sentinels:**
   - Generate a random 128-bit hex nonce (`SA_<32-hex>`) per SSH call; frame every script/subcommand output strictly between `BEGIN <nonce>` and `END <nonce>`. Parsers ignore all MOTD/`.profile` noise outside those bounds and reject outputs missing either sentinel.
6. **Full-tail stderr classification & non-retryable auth/host-key errors (`ssh.rs:814-924`, `error.rs:155-224`):**
   - Scan **every cleaned line** in the 4 KiB `Tail` buffer (`Tail::lines()`) to classify `SshFailureKind::{HostKey, AuthRefused, Other}` and select the matching diagnostic line as `last_line` for user display—immune to trailing `Connection closed by ...` / `ProxyJump` lines.
   - Set `RemoteError::retried() -> false` for `HostKey` and `AuthRefused` failures (stopping `DaemonLink` with `LinkFailure::Stopped` + actionable user prompt instead of retrying forever and triggering `fail2ban`).
7. **Remote install/start concurrency lock (`ops.rs:164-168`, `install.rs:226-234`):**
   - Acquire `<home>/run/control.lock` (via `fs2` in `smithagentsd` subcommands, and atomic `mkdir <home>/run/control.lock.d` with PID/stale-lock cleanup + `trap` in bootstrap shell scripts) across `copy`, `activate`, `start`, and `stop`, returning a typed `RemoteError::OperationInProgress` if held past a short wait (e.g. 5 s).

---

## 5. `tools/fake-ssh` Contract Synchronization

- Extract shared SSH option constants into a zero-dependency shared module (`crates/ssh-options` or `include!`-shared file read by both `crates/client/src/remote/ssh.rs` and `tools/fake-ssh/src/main.rs`) so `ControlMaster=no` / `ControlPersist=no` rules can never drift.
- Update `tools/fake-ssh/src/main.rs:525-537` to execute `Command::new(&shell).arg("-c").arg(command)` using the actual configured `shell` control file (instead of hardcoding `/bin/sh`) so integration tests genuinely exercise `zsh`, `csh`/`tcsh`, and `fish` login-shell behavior.

---

## 6. Testing & Verification Plan

1. **Shell lint & portability tests:** Run `shellcheck` (if installed in CI) on all `crates/client/src/remote/scripts/*.sh`; run `fake-ssh` tests across `/bin/sh`, `bash`, and `zsh` (exercising real login shell execution in `fake-ssh`).
2. **Bug regression tests:**
   - Empty `$HOME=""` with `~/.smithagents` returns explicit failure and never writes under `/`.
   - Multi-line OpenSSH stderr (`Host key verification failed.\nConnection closed by 10.0.0.1`) classifies as `HostKey` and returns `retried() == false`.
   - MOTD printing `started=1` / `smithagents_check=1` before `BEGIN <nonce>` is ignored completely.
   - `start_input` returning an `io::Error` mid-stream is surfaced even when `ssh` exits early with broken pipe.
   - Concurrent `copy`/`activate` returns `RemoteError::OperationInProgress` without corrupting `bin.new`/`bin`.
3. **Behavioral equivalence test:** Assert `smithagentsd tools` and `tools_bootstrap.sh` produce identical results to `CommandFinder` across owned/group-writable/symlinked temp dirs, replacing the deleted `include_str!` source scraper.
4. **Forward lifecycle test:** Verify `Forward::close().await` reaps `ssh` and removes `/tmp/smithagents-*` with zero leftover directories and zero spurious TCP accepts on a mock remote listener during readiness polling.

---

## 7. Owner Decisions to Check (`[my call]`)

1. **Legacy remote daemon fallback (2):** Retain slim `.sh` fallbacks (`legacy_stop.sh`, `legacy_log.sh`) when connecting to pre-subcommand daemons, vs requiring an upgrade to the new `smithagentsd` before remote stop/log/tools work.
2. **Non-retryable auth/host-key failures (4.6):** Stop `DaemonLink` immediately with actionable reconnect UI on `HostKey` and `AuthRefused` (updating existing `refused_backoff_*` tests in `crates/app/tests/link.rs` and `crates/client/tests/ssh.rs`).
3. **Zero-dep option sharing with `fake-ssh` (5):** Tiny zero-dep crate vs `include!`-shared file keeping `tools/fake-ssh` stdlib-only.
