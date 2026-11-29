# A Remote Daemon Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Workspace whose runtime is another machine reached by SSH works end to end when the daemon was put there by hand: the app checks the machine and starts the daemon over SSH, and talks to it through a loopback relay over HTTPS to a certificate it pins, or through an SSH port-forward when HTTPS cannot be used.

**Architecture:** The daemon gains `--version`, `--no-idle-exit`, and `--listen`, which adds a TLS listener with a certificate made at each start; its lockfile gains `tls` (port and fingerprint) and its health answer gains `host`. The client crate gains `remote`: an `ssh` runner, two POSIX `sh` scripts (check and start), a relay on `127.0.0.1` that carries each connection over pinned TLS or a port-forward, and the connect sequence, all behind one `Remote` trait. The app's link runs that sequence for an SSH runtime; the app's list, form, card and Settings learn the SSH runtime. Nothing above the client crate knows the daemon is remote: the native client and the chat pages reach `http://127.0.0.1:<relay port>` with the token, as for a local daemon.

**Tech Stack:** Rust stable, edition 2021; tokio, axum 0.8 (`axum::serve::Listener`), `rustls` and `tokio-rustls` with the `aws-lc-rs` provider named explicitly, `rcgen` (new), `sha2`, `semver`; GPUI through `gpui-kit` for the app; a new test-only program, `tools/fake-ssh`.

**Spec:** `docs/superpowers/specs/2026-11-28-workspaces-and-remote-runtimes-design.md`, plan 2 of its "Suggested split into plans". Read "The daemon: three flags and a second listener", "Talking to a remote daemon: the relay", "SSH: what runs, and how", "Connecting, every time", "Another protocol number", "Failures and their sentences", "Repositories on a remote Workspace", "When the connection drops" and "How it is tested" before any task. It builds on `docs/superpowers/plans/2026-11-28-several-workspaces.md` (plan 1), whose names it uses.

## Global Constraints

### Words and the repository

- The product is SmithAgents, never "singularity". The grouping is a **Workspace**, never a "Space"; Cargo's is a "Cargo workspace". The owner's own command-line tools are never named.
- The repository is public: no personal names, emails, tokens, home-directory paths, host names of real machines or private repository names in code, tests, fixtures, comments or docs. Example destinations are `dev@build.example`; paths in docs are `/path/to/...`.
- Work only in `.worktrees/remote-runtimes` on `feat/remote-runtimes`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or a bare `git stash`. Never install anything. Never stop or signal a process you did not start.
- `unsafe` is forbidden. Plain English in comments, docs and messages.

### What a test may do (higher bar for this plan)

- **No test runs the real `ssh`.** Every SSH call in a test goes to `fake-ssh` (built from `tools/fake-ssh`, passed in by path as `RemoteConfig::ssh_program`) or to a scripted `Remote`. The default program `ssh` is named only in `host-desktop`'s `main` (`AppConfig::ssh_program`).
- **No test opens a connection beyond loopback, and no test binds anything but `127.0.0.1` on a port the system picks (port 0).** A daemon a test starts listens with `--listen 127.0.0.1:0`; `0.0.0.0` appears in tests only as a value written to or read from a file. `fake-ssh` refuses a forward whose ends are not `127.0.0.1`.
- **A TLS test makes its own certificate in memory** (`rcgen` in the test); nothing is written to disk.
- `fake-ssh` runs a remote command with its environment cleared, then `HOME` set to the fake remote folder, `SHELL` set to a test script that reads no profile, and `PATH=/usr/bin:/bin`, so no `claude` on this machine can be found. A daemon on the fake remote is a test wrapper at `<remote home>/bin/smithagentsd` that execs the built `smithagentsd` with `--claude-bin` set to `crates/server/tests/bin/fake-claude`. Every daemon a test starts on the fake remote is stopped by the fixture's `Drop` (SIGTERM through its lockfile, as `stop_daemon` does).
- Tests never run a real `gh`, `claude`, `git` host, `mise` or `agent-browser`, never capture the screen, list windows, open a native dialog or launch the app. App view tests are pure or headless (`#[gpui_kit::test]`); each task says which.

### Secrets

- The daemon's token never appears in an argument list (of `ssh`, of the daemon, of any program), a log line or a URL, in code or in a test's expected output. It travels only from the remote to the app on the standard output of `ssh`, which is never logged, and to the daemon in the `Authorization` header inside TLS or the SSH port-forward.
- The fingerprint is treated the same way: its `Debug` does not show its digits, it has no `Display`, and it is never logged or written on this computer.
- The app stores no credential: `app-workspaces.json` holds neither, and no type that holds them is serialized into it.
- Tasks 2, 6 and 8 each have a test that pins this for what they add.

### Names, values and texts from the design

- Daemon flags: `--version` prints `smithagentsd <version> protocol <n>` and exits 0; `--no-idle-exit`; `--listen <ip>:<port>`. When the address cannot be bound: exit code 4 and `smithagentsd: could not listen on <ip>:<port>: <reason>`; when it is in use, `<reason>` starts with `address in use: ` (`smithagents_core::daemon::LISTEN_IN_USE`, added in Task 5): only that is `PortInUse`, any other exit 4 is `DidNotStart`. Exit 3 (another daemon for the home) is unchanged.
- TLS: TLS 1.3 only, ALPN `http/1.1` and HTTP/1.1 only (no HTTP/2), no session tickets and no session resumption, the same router and token check; a handshake gets 10 s, and each request head 10 s (the first after the handshake and each later one on a kept-alive connection; a connection upgraded to the events WebSocket is not cut by it); every request without the valid token (decided from the request, by the routes' own check) is answered with `Connection: close` and its connection closed, whatever the answer; the same CORS layer on both listeners, so a preflight over HTTPS (it carries no token) is answered as on loopback and then its connection closed; at most 128 TLS connections open at once and at most 32 from one peer, counted by its IPv4 address or its IPv6 /64 (an IPv4 address written as IPv6 counts as the IPv4 address), further ones closed, with one warning that names no peer at most once a minute; a read buffer of at most 64 KiB per HTTPS connection (a longer head is refused with hyper's 431, a body streams through). On both listeners each events socket is pinged every 20 s (`WS_PING_EVERY`) and closed after 45 s without any frame from its client (`WS_SILENCE_LIMIT`). Certificate: ECDSA P-256, self-signed, made at each start, kept in memory only. Fingerprint: `sha256:` and 64 lowercase hex digits of the SHA-256 of the certificate's DER.
- What the HTTPS listener's limits ask of the link (Tasks 3, 6 and 7): a TLS connection closed at accept, or whose handshake is closed, counts as "HTTPS cannot be reached" when the path is chosen at connect, so the link takes the SSH port-forward.
- A link already on HTTPS whose new connections are refused (the listener full) falls back to the SSH port-forward at its next reconnect.
- Lockfile with `--listen`: `{"pid":..,"port":..,"token":"..","version":"..","tls":{"port":7443,"fingerprint":"sha256:<64 hex>"}}`; without it, no `tls` key.
- `GET /v1/health` gains `"host": {"os": .., "arch": .., "user_home": ..}`: Rust's `std::env::consts::OS` and `ARCH`, `user_home` `null` when unknown. No new route, no new error code.
- Every SSH call: `ssh -T -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=15 -o ServerAliveCountMax=3 [-p <port>] -- <destination> <command>`; a command (the check, the start) adds `-o ClearAllForwardings=yes` before `-p` (the wave's I6). A remote command is `sh -c '<script>' smithagents <quoted arguments>`: the script a `Script`, each argument a `ShellWord` (Task 4). Limits: check 20 s, start 20 s, `ssh -G` 10 s. The forward adds `-N -o ExitOnForwardFailure=yes -o StreamLocalBindMask=0177 -o ControlMaster=no -o ControlPath=none -L <socket>:127.0.0.1:<port>` before `--` (Task 4's review: its local end is a Unix-domain socket in a private folder, and it never rides the owner's shared connection, so it signs in on a connection of its own).
- The SSH paths (the runner, the forward, the relay's port-forward upstream) are Unix only, as the process-group kill is.
- Destination: 1 to 255 characters of `A-Z a-z 0-9 . _ @ : % [ ] -`, not starting with `-`; with an `@`, the user (before the last one) and the host (after it) are not empty and the host does not start with `-`. Remote home: absolute or starting with `~/`, at most 1024 characters, no single quote, no backslash (a `fish` login shell reads it as an escape inside single quotes), no `!` (a `csh` or `tcsh` login shell reads it as a history event inside single quotes; ruled at Task 5's review), no line break. Ports 1 to 65535 in the Workspace file and the form.
- Relay: `127.0.0.1`, a port the system picks, kept for as long as the Workspace is open. HTTPS upstream: TCP connect 5 s, handshake 10 s, TCP keepalive (idle 30 s, a probe every 10 s, three probes); health through the relay 5 s. At most 16 connections carried at once to an HTTPS upstream (each `set_upstream` with a count of its own), at most 64 waiting for a turn (one more closed at accept), a turn within 10 s or closed. A port-forward takes no turn. At most 128 connections are held in all, a port-forward's and the waiting ones included; one more is closed at accept (added at the whole-branch review). A carried connection ends when either side ends.
- Backoff of an SSH runtime's link: 0.5 s doubling to 30 s. A local link keeps 0.5 s to 10 s.
- `PROTOCOL` stays `main`'s: 4 when this plan was written, 5 since `main` was merged into the branch; this plan does not change it (health's `host` and the lockfile's `tls` are fields an older peer ignores). No database migration.

| When | Sentence | The link |
|---|---|---|
| `ssh` is not found | `The ssh program was not found on this computer.` | stops |
| `ssh` is there but cannot be started (not executable, too many open files) | `SSH to <destination> failed: ssh could not be started: <the system's reason>` | retries |
| `ssh` exits 255 | `SSH to <destination> failed: <the last line ssh printed>` | retries |
| …a host-key failure | adds ` Run "ssh <destination>" once in a terminal to accept that machine's host key.` | |
| …a permission failure | adds ` SmithAgents uses your SSH keys and agent and never asks for a password. Check that "ssh <destination>" works in a terminal without asking anything.` | |
| no answer within the limit | `SSH to <destination> did not answer in time.` | retries |
| no `smithagents_check=1` | `<destination> answered, but SmithAgents could not run its check there. It needs a POSIX sh on that machine.` | stops |
| no daemon there | `SmithAgents is not installed on <name>.` | stops |
| the daemon cannot run or say its version | `The SmithAgents daemon on <name> cannot be used by this app.` | stops |
| an older daemon | `<name> runs an older SmithAgents daemon (<v>, protocol <p>; this app needs <v>, protocol <p>).` | stops |
| a newer daemon | `<name> runs a newer SmithAgents daemon (<v>, protocol <p>; this app has <v>, protocol <p>). Update this app to open it.` | stops |
| the daemon does not start | `The daemon did not start on <name>.` (its log's last line on a second line) | stops |
| …with exit code 4 | `Port <port> is already in use on <name>. Choose another HTTPS port for this Workspace.` | stops |
| health fails on both paths, three times in a row | `The daemon on <name> is not answering.` | retries |
| the port-forward fails | `The SSH port-forward to <destination> failed: <last line>` | retries |

- Port-forward reasons (the card's tooltip): `Port <port> on <host> cannot be reached from this computer.`, `Port <port> on <host> is answered by something other than this Workspace's daemon.`, `This Workspace always uses an SSH port-forward.` Mine, in the app's voice: `<host> is reached through another machine, so this Workspace uses an SSH port-forward.`; `The daemon on <name> was started without HTTPS. It uses HTTPS after its next start.`
- Card line: `<destination> · HTTPS`, `<destination> · SSH port-forward`, only `<destination>` while not connected.
- Form: as the design's table "New Workspace", every label, default, placeholder, help text and refusal quoted there. Remove: `The daemon and everything in <home> on <destination> stay as they are.` Settings: `Repository path on <name>`, and no `Browse…` for an SSH runtime.

### Files this plan shares with C1's app plan

`crates/app/src/link.rs` (the snapshot and the connect), `crates/app/src/model.rs` (two new actions), `crates/app/src/view_models.rs` (here only `LinkFailure::Stopped` in `connection_banner`), `crates/app/src/shell_state.rs`, `crates/app/tests/link.rs`. Keep edits there to what the task names.

### Dependencies

- `rustls` and `tokio-rustls`: at the versions already in `Cargo.lock` (0.23 and 0.26), `default-features = false`, features `std` and `aws_lc_rs` (`tokio-rustls`: `aws_lc_rs`). The provider is named explicitly (`rustls::crypto::aws_lc_rs::default_provider()`), never taken from a process default. **Why this provider:** `aws-lc-rs` is already compiled into the daemon and the workspace (through the plugin host's `reqwest`); `ring` is in `Cargo.lock` but not built, so choosing it would add a second crypto library and give `rustls` two providers to pick from.
- `rcgen` (new; no crate in `Cargo.lock` writes an X.509 certificate): the newest version that builds, `default-features = false`, feature `aws_lc_rs`. In the server, and as a dev-dependency of the client for test certificates.
- `sha2` (in `Cargo.lock`; D1 adds it too): in `crates/core`, for the fingerprint. If D1's `sha2` line is on `main` when the task runs, use it; else the newest version that builds. The coordinator unifies the line at the rebase.
- `semver` (a workspace dependency already): in `crates/client`, for comparing versions.
- `tracing-subscriber` (workspace): a dev-dependency of the client, to capture logs in the token test.
- Read each new version's own documentation in the Cargo registry folder before using it.

### The full check and commits

- The last step of every task, from the worktree root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Before it, `pgrep -fl 'cargo test --workspace'` and wait for any other to end. Judge by `cargo test exit 0`, the clippy, fmt and themegen exits of 0, and no test `smithagentsd` listed; never by pass counts. Known flakes: the `smithagents-plugin-protocol` lib tests aborting inside `stabby`, wall-clock tests in `crates/server/tests/claude_harness.rs`, `a_command_sees_no_smithagents_variable`. Unclean only because of one: run the gate again and record both verdicts; three unclean runs in a row: stop and report BLOCKED.
- One commit per task in the style of `git log`, a body that says what and why, ending with your session's co-author trailer.

## Review Focus

1. **The token sent to something that is not the daemon.** A certificate whose SHA-256 is not the fingerprint read over SSH, or a TLS server on the HTTPS port that is not the daemon, must get no byte of a request. Pinned in Task 3 (`a_certificate_that_does_not_match_gets_no_byte`) and Task 6 (`a_port_answered_by_something_else_uses_the_forward_and_never_sees_the_token`).
2. **A value that escapes into a shell or into `ssh`'s options**: a destination such as `-oProxyCommand=x`, a home with a single quote, `$(…)`, backticks or a line break. Refused, or passed as one literal argument. Pinned in Task 4 (`a_destination_or_home_that_could_escape_is_refused`) and Task 5 (`a_home_with_shell_characters_is_one_literal_folder`).
3. **The token in an argument list, a log line, a URL or `app-workspaces.json`.** Pinned in Task 2 (`the_token_and_the_fingerprint_are_not_in_the_daemons_log`), Task 6 (`the_token_is_in_no_ssh_argument_and_no_log_line`) and Task 8 (`the_token_and_the_fingerprint_are_never_in_the_list`).
4. **A lockfile that names a pid of another program, or a login script that prints before the check.** Never taken for the daemon; the check still parses. Pinned in Task 5 (`a_pid_of_another_program_is_not_the_daemon`, `noise_before_the_marker_is_ignored`).
5. **The daemon restarted, or the link dropped and back**: the new token and fingerprint are read over SSH, the relay keeps its port, a transient SSH failure is retried and "not installed" is not. Pinned in Task 6 (`a_daemon_restarted_behind_the_link_is_found_again`) and Task 7 (`final_failures_stop_the_link_and_transient_ones_retry`).

## Decisions made while planning

1. **`aws-lc-rs`, not `ring`,** is the TLS provider (see Dependencies). Cost if wrong: one provider line in each of two crates and `rcgen`'s feature.
2. **The fingerprint, the version line and the host live in `smithagents-core`** (`Fingerprint`, `DaemonVersion`, `HostInfo`, `TlsEndpoint`), so the daemon that writes them and the client that reads them share one definition; core gains `sha2`.
3. **`--listen` is bound in `main`** right after the instance lock and before the runtime starts, with `std::net::TcpListener`, so a busy port exits 4 and a second daemon for the home still exits 3.
4. **The check of this plan reports no `claude` and no `tar`**; plan 3 adds those keys. The parser ignores keys it does not know, so plan 3 changes no parser rule.
5. **Final and retried failures** follow the design table's "Then" column: a failure that needs the owner (no `ssh`, no POSIX sh, not installed, unusable, older, newer, did not start, port in use) stops the link until the Workspace is opened again; SSH failures, timeouts, a failed forward and a daemon that does not answer are retried with backoff. "Not answering" shows its sentence from the third failure in a row; before that the banner shows its headline alone.
6. **`LinkConfig` becomes `{ daemon: DaemonPlace, version, backoff.., snapshot_timeout }`** with `DaemonPlace::Local { home, daemon_bin, spawn }` and `DaemonPlace::Remote { remote: Arc<dyn Remote>, workspace }`. `LinkConfig::new` keeps its signature; tests that set `spawn` use `spawn_mut()`.
7. **The daemon's host and the path in use reach the views as model actions** (`Action::DaemonHostLoaded`, `Action::DataPathChanged`), sent by the link before `Connected`, as the other loads are.
8. **The relay is the client crate's** and lives as long as the link; dropping the link drops the relay and kills the forward's `ssh`, a process the link started.
9. **`https_port` 0 is allowed in the client crate** (the system picks the port, for tests); the Workspace file and the form keep 1 to 65535.
10. **A forward's local end is a Unix-domain socket** (replaced at Task 4's review; it was a loopback port found by binding `127.0.0.1:0` and closing it, and another local program could take that port while `ssh` signed in, then receive the daemon's token): `<a fresh folder, mode 0700, in the system's temporary folder or /tmp>/forward`, at most 100 bytes and none of `: \ % $`; ready once it accepts; the guard kills `ssh`'s group, then removes the socket and the folder. Not done yet: sweeping folders a killed app left behind, and ending the forward's `ssh` when the app is killed.
11. **Edit cannot move a Workspace between runtimes** (a non-goal of the design): in the edit form "Where it runs" is a line, not a choice.
12. **A connection without the token is kept short** (ruled at Task 2's review and its second round): each request head gets 10 s; every request without the valid token closes its connection after its answer, decided from the request by the routes' own check, so no answer (a CORS preflight, a 404) keeps a stranger's connection; the HTTPS port has the loopback port's CORS (`api::https_router` is `api::router`), so a page's preflight is answered and then its connection closed (reversed at Task 3's review: Task 2's second round had taken CORS off the HTTPS port, but the app's pages are browsers behind the relay and their preflights carry no token); one peer holds at most 32 of the 128 slots, counted by its IPv4 address or its IPv6 /64; and the HTTPS listener is served by hyper's HTTP/1 builder (not `axum::serve`, which sets no timer) with no session tickets. Why: the handshake limit and the cap alone covered only the time before the handshake, so a peer without the token could finish 128 handshakes and then hold every slot for as long as it liked, closing the HTTPS port to everyone else; a request answered without the token, or one IPv6 network with its 2^64 addresses, would have done the same. Not done: setting slots aside for connections that have shown the token. Cost if wrong: an honest but very slow client is cut when a request head takes more than 10 s, and must reconnect; a peer spread over many networks can still fill the slots by reconnecting, and a link then uses the SSH port-forward.

---

### Task 1: The daemon says its version, stays up when asked, and says its host

Tests: unit tests in `smithagentsd.rs` and `core::daemon`, process tests in `crates/server/tests/daemon_process.rs`, a client test.

**Files:**
- Modify: `crates/core/src/daemon.rs` (`DaemonVersion`, `HostInfo`), `crates/server/src/bin/smithagentsd.rs` (`--version`, `--no-idle-exit`), `crates/server/src/api.rs` (`health` gains `host`), `crates/client/src/api.rs` (`Health::host`)
- Test: `crates/core/src/daemon.rs`, `crates/server/src/bin/smithagentsd.rs`, `crates/server/tests/daemon_process.rs`, `crates/client/tests/ensure.rs`

**Interfaces:**
- Produces:
  ```rust
  // core::daemon
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct DaemonVersion { pub version: String, pub protocol: u32 }
  impl DaemonVersion {
      /// smithagents_core::VERSION and PROTOCOL.
      pub fn this_build() -> Self;
      /// "smithagentsd <version> protocol <n>"
      pub fn line(&self) -> String;
      /// The line `--version` prints, else None.
      pub fn parse_line(text: &str) -> Option<Self>;
  }
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct HostInfo { pub os: String, pub arch: String, pub user_home: Option<String> }
  impl HostInfo {
      /// std::env::consts::{OS, ARCH}; the user's home when known and UTF-8.
      pub fn this_machine() -> Self;
  }

  // client::Health
  #[serde(default)] pub host: Option<HostInfo>,
  ```
- `Options` gains `idle_exit: bool` (default true); `Invocation` gains `Version`. `--version` is recognised anywhere among the arguments, prints `DaemonVersion::this_build().line()` and exits 0 before logging, the lock or anything else. With `--no-idle-exit` the stop future has no idle branch. Health computes `HostInfo::this_machine()` per request (no new field on `AppState`).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // core::daemon
  #[test]
  fn the_version_line_round_trips() {
      let v = DaemonVersion { version: "0.1.0".into(), protocol: 2 };
      assert_eq!(v.line(), "smithagentsd 0.1.0 protocol 2");
      assert_eq!(DaemonVersion::parse_line("smithagentsd 0.1.0 protocol 2\n"), Some(v));
      for bad in ["", "smithagentsd 0.1.0", "smithagentsd  protocol 2", "other 0.1.0 protocol 2",
                  "smithagentsd 0.1.0 protocol x", "usage: smithagentsd [--home <dir>]"] {
          assert_eq!(DaemonVersion::parse_line(bad), None, "{bad:?}");
      }
  }

  // smithagentsd.rs unit tests
  #[test]
  fn version_and_no_idle_exit_are_flags() {
      assert_eq!(parse(&["--version"]), Ok(Invocation::Version));
      assert_eq!(parse(&["--claude-bin", "/bin/fake", "--version"]), Ok(Invocation::Version));
      let Ok(Invocation::Run(opts)) = parse(&["--no-idle-exit"]) else { panic!() };
      assert!(!opts.idle_exit);
      // defaults_without_flags and all_flags gain idle_exit: true
  }

  // crates/server/tests/daemon_process.rs
  #[tokio::test]
  async fn version_prints_the_version_line_and_starts_nothing() {
      // Command::new(DAEMON).args(["--home", <scratch home>, "--version"])
      assert_eq!(stdout, format!("smithagentsd {} protocol {}\n", smithagents_core::VERSION, smithagents_core::PROTOCOL));
      assert!(status.success());
      assert!(!home.exists(), "no home, no lock, no lockfile");
  }

  #[tokio::test]
  async fn no_idle_exit_keeps_an_idle_daemon_up() {
      // spawned with ["--idle-timeout-secs", "1", "--no-idle-exit"]; no client
      // sleep 3 s: still running and its lockfile still there; SIGTERM then removes it as before
  }

  #[tokio::test]
  async fn health_says_the_host() {
      // body["host"] == json!({"os": std::env::consts::OS, "arch": std::env::consts::ARCH,
      //                        "user_home": <this user's home as text>})
  }

  // crates/client/tests/ensure.rs
  #[test]
  fn a_health_answer_without_host_still_decodes() {
      // a health JSON of the previous version (no "host") decodes with host == None
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core the_version_line 2>&1 | head -20`. Expected: no `DaemonVersion`.

- [ ] **Step 3: Implement** as under Interfaces. `USAGE` lists the two new flags.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(server): smithagentsd --version, --no-idle-exit, and the host in health`.

---

### Task 2: The daemon's HTTPS listener

Tests: unit tests in `crates/server/src/tls.rs` (in-process, loopback), process tests in `daemon_process.rs`, unit tests in `core::daemon`.

**Files:**
- Create: `crates/server/src/tls.rs`
- Modify: `Cargo.toml` (workspace: `rustls`, `tokio-rustls`, `rcgen`, `sha2`), `crates/core/Cargo.toml` (`sha2`), `crates/core/src/daemon.rs` (`Fingerprint`, `TlsEndpoint`, `DaemonInfo::tls`), `crates/server/Cargo.toml`, `crates/server/src/lib.rs` (`pub mod tls;`), `crates/server/src/bin/smithagentsd.rs` (`--listen`, exit 4, both listeners under one stop)
- Modify, to keep compiling: every `DaemonInfo { .. }` literal gains `tls: None` (`crates/core/src/daemon.rs`, `crates/server/src/lifecycle.rs`, `crates/client/tests/{event_stream,feedback_form,ensure}.rs`)
- Test: `crates/core/src/daemon.rs`, `crates/server/src/tls.rs`, `crates/server/tests/daemon_process.rs`

**Interfaces:**
- Consumes: Task 1's flags.
- Produces:
  ```rust
  // core::daemon
  /// "sha256:" and 64 lowercase hex digits. Debug: "Fingerprint(<redacted>)"; no Display.
  #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(try_from = "String", into = "String")]
  pub struct Fingerprint(String);
  impl Fingerprint {
      pub fn of_der(der: &[u8]) -> Self;
      pub fn parse(text: &str) -> Option<Self>;
      pub fn as_str(&self) -> &str;
  }
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct TlsEndpoint { pub port: u16, pub fingerprint: Fingerprint }
  pub struct DaemonInfo { /* as before */
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub tls: Option<TlsEndpoint>,
  }

  // server::tls
  pub const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);
  pub const HEAD_LIMIT: Duration = Duration::from_secs(10);       // decision 12
  pub const MAX_TLS_CONNECTIONS: usize = 128;
  pub const MAX_PER_ADDRESS: usize = MAX_TLS_CONNECTIONS / 4;      // decision 12: per IPv4 address or IPv6 /64
  pub struct TlsLimits { pub handshake: Duration, pub head: Duration, pub max_open: usize, pub max_per_address: usize }
  /// A new ECDSA P-256 key and self-signed certificate, in memory only: the server
  /// configuration (TLS 1.3 only, ALPN http/1.1, the aws-lc-rs provider, no session
  /// tickets or resumption) and the fingerprint.
  pub fn make_server_config() -> Result<(Arc<rustls::ServerConfig>, Fingerprint), TlsError>;
  /// Hands out connections whose handshake is done: handshakes run in their own tasks under
  /// `limits.handshake`; a connection beyond `limits.max_open` open ones, or beyond
  /// `limits.max_per_address` from its address, is closed at once; a connection's slot is
  /// freed when it closes. (Decision 12: not an `axum::serve::Listener` any more.)
  pub struct TlsListener { /* .. */ }
  impl TlsListener {
      pub fn new(listener: tokio::net::TcpListener, config: Arc<rustls::ServerConfig>, limits: TlsLimits) -> Self;
  }
  /// Serves the router (`api::https_router`: the loopback router, CORS included) over HTTP/1.1 with hyper's builder
  /// (a timer, `header_read_timeout` = `limits.head`, upgrades) until `stop`, then shuts each
  /// connection down gracefully; every answer to a request without `token`
  /// (`api::carries_token`) gets `Connection: close`.
  pub async fn serve(listener: TlsListener, app: Router, token: Arc<str>, stop: impl Future<Output = ()> + Send + 'static);
  #[derive(Debug, thiserror::Error)] pub enum TlsError { /* rcgen and rustls failures */ }
  ```
- `smithagentsd`: `Options` gains `listen: Option<SocketAddr>` (`--listen <ip>:<port>`, a usage error when it does not parse). `main` binds it with `std::net::TcpListener` right after the instance lock; on failure it prints `smithagentsd: could not listen on <ip>:<port>: <reason>` to stderr and exits 4. `run` makes the certificate, serves the router on both listeners with one stop (signal or idle) for both, and writes `tls: Some(TlsEndpoint { port: <bound port>, fingerprint })` in the lockfile. The log line at start names the HTTPS port, never the fingerprint.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // core::daemon
  #[test]
  fn a_fingerprint_is_the_sha256_of_the_der_and_never_printed() {
      let f = Fingerprint::of_der(b"abc");
      assert_eq!(f.as_str(), "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
      assert_eq!(Fingerprint::parse(f.as_str()), Some(f.clone()));
      for bad in ["", "sha256:", "sha256:BA78..", "sha1:..", /* 63 and 65 digits */] {
          assert_eq!(Fingerprint::parse(bad), None);
      }
      assert!(!format!("{f:?}").contains("ba7816bf"));
      assert!(!format!("{:?}", TlsEndpoint { port: 7443, fingerprint: f }).contains("ba7816bf"));
  }

  #[test]
  fn a_lockfile_without_tls_reads_and_one_with_tls_reads_in_an_older_shape() {
      // {"pid":1,"port":2,"token":"t","version":"v"} reads with tls None and writes back without a "tls" key
      // the lockfile with "tls" decodes into a struct of the previous shape
      //   (#[derive(Deserialize)] struct Older { pid: u32, port: u16, token: String, version: String })
  }

  // crates/server/src/tls.rs (tokio tests, loopback, a client config in the test that records
  // the certificate it was shown)
  #[tokio::test]
  async fn the_certificate_shown_is_the_fingerprint() { /* SHA-256 of the presented DER == fingerprint */ }

  #[tokio::test]
  async fn only_tls_13_with_http_11_is_spoken() {
      // a client limited to TLS 1.2 fails the handshake; a TLS 1.3 client negotiates ALPN "http/1.1"
  }

  #[tokio::test]
  async fn connections_beyond_the_limit_are_closed() {
      // TlsLimits { handshake: 10 s, max_open: 2 }: two handshaken connections stay open, a third
      // TCP connection reads EOF; after one of the two closes, a new one handshakes
  }

  #[tokio::test]
  async fn a_handshake_that_does_not_come_is_given_up() {
      // TlsLimits { handshake: 200 ms, max_open: 2 }: a TCP connection that sends nothing reads EOF
      // within 2 s, and its slot is free again
  }

  // crates/server/tests/daemon_process.rs
  #[tokio::test]
  async fn listen_serves_the_same_api_over_https_behind_the_token() {
      // spawned with ["--listen", "127.0.0.1:0"]
      let info = daemon.wait_for_lockfile(&home).await;
      let tls = info.tls.clone().expect("tls in the lockfile");
      assert_ne!(tls.port, 0);
      // over tokio-rustls with a recording verifier: GET /v1/health with the token -> 200 and the
      // daemon's pid; without it -> 401; the certificate shown hashes to tls.fingerprint
      // the plain loopback port still answers as before
  }

  #[tokio::test]
  async fn a_busy_listen_address_exits_4() {
      let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
      let port = busy.local_addr().unwrap().port();
      // spawned with ["--listen", &format!("127.0.0.1:{port}")]
      assert_eq!(status.code(), Some(4));
      assert!(log.starts_with(&format!("smithagentsd: could not listen on 127.0.0.1:{port}: ")));
      assert!(read_lockfile(&home).unwrap().is_none());
  }

  #[tokio::test]
  async fn without_listen_the_lockfile_has_no_tls() {
      // the lockfile's raw JSON has no "tls" key
  }

  #[tokio::test]
  async fn the_token_and_the_fingerprint_are_not_in_the_daemons_log() {
      // after a start with --listen and one HTTPS request: the log holds neither the token nor
      // the fingerprint's 64 digits, and `ps -o args=` of the daemon holds no token
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core fingerprint 2>&1 | head -20`.

- [ ] **Step 3: Dependencies**, as under Global Constraints.

- [ ] **Step 4: `Fingerprint`, `TlsEndpoint`, `DaemonInfo::tls`**, and `tls: None` in every literal.

- [ ] **Step 5: `server::tls`.** Handshakes run in spawned tasks that hand finished streams to `accept` through a channel, so a slow handshake never holds the next accept; the slot is an owned semaphore permit held by `TlsConnection`, which delegates `AsyncRead` and `AsyncWrite` to the TLS stream.

- [ ] **Step 6: `--listen` in `smithagentsd`**, as under Interfaces. Both `axum::serve` calls take the same router (WebSocket upgrades included) and end on the same stop.

- [ ] **Step 7: Run the gate.** Expected: clean.

- [ ] **Step 8: Commit** — `feat(server): --listen serves the API over TLS to a certificate made at each start`.

---

### Task 3: The pinned connection and the relay

Tests: tokio tests in `crates/client/tests/relay.rs` (loopback only; test certificates from `rcgen` in memory; one real daemon through the existing `TestHome`).

**Files:**
- Create: `crates/client/src/remote/mod.rs`, `crates/client/src/remote/pin.rs`, `crates/client/src/remote/relay.rs`
- Modify: `crates/client/Cargo.toml` (`rustls`, `tokio-rustls`; dev: `rcgen`, `tracing-subscriber`), `crates/client/src/lib.rs` (`pub mod remote;`)
- Test: `crates/client/tests/relay.rs`, `crates/client/tests/common/mod.rs` (`tls_server` helper)

**Interfaces:**
- Consumes: Task 2's `Fingerprint`, a daemon's `TlsEndpoint`.
- Produces:
  ```rust
  // client::remote::pin
  #[derive(Debug, thiserror::Error)]
  pub enum PinError {
      #[error("could not connect: {0}")] Unreachable(io::Error),   // TCP refused, unreachable, or 5 s
      #[error("the certificate does not match")] Mismatch,   // or the pinned one from a peer that cannot sign for it
      #[error("the connection was closed")] Closed,         // ended or reset before the handshake finished (a full listener)
      #[error("the TLS handshake failed: {0}")] Handshake(io::Error),   // something that is not this TLS 1.3 server, or 10 s
  }
  /// TCP to host:port (5 s), then a TLS 1.3 handshake (10 s, ALPN http/1.1) accepted only
  /// when the certificate's SHA-256 is `fingerprint` and the handshake's signature verifies
  /// against that certificate. Names, dates and the system's roots play no part.
  pub async fn connect_pinned(host: &str, port: u16, fingerprint: &Fingerprint)
      -> Result<tokio_rustls::client::TlsStream<TcpStream>, PinError>;

  // client::remote::relay
  #[derive(Clone, PartialEq, Eq)]
  pub enum Upstream {
      Tls { host: String, port: u16, fingerprint: Fingerprint },
      /// The local end of a port-forward: a Unix-domain socket (Task 4's review).
      Plain { socket: PathBuf },
  }
  /// A listener on 127.0.0.1 (a port the system picks) that carries each connection it
  /// accepts to the upstream set when it was accepted; with none, it is closed. Bytes are
  /// copied only after the upstream connection (and, for TLS, the pinned handshake) is up.
  /// Dropping it closes the listener and every connection it carries.
  pub struct Relay { /* .. */ }   // Debug: its port only
  /// Default: 16 carried to one `Upstream::Tls`, 64 waiting, a turn within 10 s.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct RelayLimits { pub tls_carried: usize, pub waiting: usize, pub turn: Duration }
  impl Relay {
      pub async fn start() -> io::Result<Relay>;   // start_with(RelayLimits::default())
      pub async fn start_with(limits: RelayLimits) -> io::Result<Relay>;
      pub fn port(&self) -> u16;
      pub fn set_upstream(&self, upstream: Option<Upstream>);
  }
  ```
- The relay's turns (ruled at Task 3's review): a connection carried to an `Upstream::Tls` takes one of `tls_carried` turns, its handshake included; each `set_upstream` starts a count of its own, so connections still carried to the old upstream do not count against the new one; a port-forward takes no turn; it is counted in the relay-wide limit of 128 held connections, which the whole-branch review added (before it, only the app's file descriptors and the forward's `ssh` bounded it). Without a free turn a connection waits, unread, at most `turn`, and at most `waiting` connections wait (one more is closed at accept). A carried connection ends when either side ends: when the upstream ends or fails, what it sent is flushed and the local side shut down without waiting for the local peer; when the local side ends, the upstream is shut down. `connect_pinned` sets TCP keepalive (idle 30 s, a probe every 10 s, three probes; `socket2`). `Client::with_pool_idle` passes another pool idle time than 5 s (for a test).
- `remote/mod.rs` re-exports `connect_pinned`, `PinError`, `Relay`, `RelayLimits`, `Upstream`. The verifier is a `rustls::client::danger::ServerCertVerifier` built on `rustls::crypto::aws_lc_rs::default_provider()`: `verify_server_cert` compares `Fingerprint::of_der(end_entity)`; `verify_tls13_signature` uses `rustls::crypto::verify_tls13_signature` with the provider's algorithms; `verify_tls12_signature` refuses. Nothing here logs a byte it copies.
- Test helper in `tests/common/mod.rs`: `tls_server(handler) -> (port, Fingerprint, Arc<AtomicUsize> /* application bytes received */)`, a server on `127.0.0.1:0` with an `rcgen` certificate made in memory.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn a_matching_certificate_connects() {
      let (port, fingerprint, _) = tls_server(echo).await;
      let mut tls = connect_pinned("127.0.0.1", port, &fingerprint).await.unwrap();
      // writes "ping", reads "ping"
  }

  #[tokio::test]
  async fn a_certificate_that_does_not_match_gets_no_byte() {
      let (port, _, received) = tls_server(echo).await;
      let other = Fingerprint::of_der(b"another certificate");
      assert!(matches!(connect_pinned("127.0.0.1", port, &other).await, Err(PinError::Mismatch)));
      // through a relay set to that upstream: a client writes "GET /v1/health ... Authorization:
      // Bearer <token>"; its connection is closed and the server received 0 application bytes
      assert_eq!(received.load(Ordering::SeqCst), 0);
  }

  #[tokio::test]
  async fn a_closed_port_is_unreachable() {
      let port = free_port();   // bound on 127.0.0.1:0, then dropped
      assert!(matches!(connect_pinned("127.0.0.1", port, &any).await, Err(PinError::Unreachable(_))));
  }

  #[tokio::test]
  async fn the_relay_carries_the_daemons_api_over_pinned_tls() {
      // TestHome with ensure_daemon_with(.., ["--claude-bin", fake-claude, "--listen", "127.0.0.1:0"])
      let relay = Relay::start().await.unwrap();
      relay.set_upstream(Some(Upstream::Tls { host: "127.0.0.1".into(), port: tls.port, fingerprint: tls.fingerprint }));
      let client = Client::new(&DaemonInfo { port: relay.port(), tls: None, ..info.clone() });
      assert_eq!(client.health().await.unwrap().pid, info.pid);
      // the events WebSocket opens through the relay, and adding a repository sends its event
  }

  #[tokio::test]
  async fn the_relay_keeps_its_port_and_follows_its_upstream() {
      // Plain { socket: <a socket carried to the daemon's loopback port> }: health answers; then None: a new connection is
      // closed at once; then Tls again: answers; relay.port() never changed
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test relay 2>&1 | head -20`.

- [ ] **Step 3: Implement** `pin.rs` and `relay.rs` as under Interfaces. The relay's connections are tasks in a `JoinSet` the relay owns.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(client): a loopback relay that carries connections over pinned TLS or a port-forward`.

---

### Task 4: `fake-ssh` and the SSH runner

Tests: unit tests in `tools/fake-ssh`; tokio tests in `crates/client/tests/ssh.rs` with `fake-ssh` (loopback only).

**Files:**
- Create: `tools/fake-ssh/Cargo.toml` (package `fake-ssh`, `[[bin]] fake-ssh`, std only), `tools/fake-ssh/src/main.rs`, `crates/client/src/remote/config.rs`, `crates/client/src/remote/ssh.rs`, `crates/client/src/remote/error.rs`
- Modify: `crates/client/src/remote/mod.rs`, `crates/client/tests/common/mod.rs` (`fake_ssh_bin`, `FakeSsh`)
- Test: `tools/fake-ssh/src/main.rs`, `crates/client/tests/ssh.rs`

**Interfaces:**
- Produces:
  ```rust
  // client::remote::config
  /// 1..=255 of `A-Z a-z 0-9 . _ @ : % [ ] -`, not starting with '-'; with an '@', neither
  /// part empty and the host (after the last '@') not starting with '-'.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] #[serde(try_from = "String", into = "String")]
  pub struct Destination(String);
  impl Destination { pub fn parse(text: &str) -> Result<Self, InvalidRemote>; pub fn as_str(&self) -> &str; }
  /// Absolute or starting with "~/", at most 1024 characters, no single quote, no backslash,
  /// no `!`, no line break (nor a NUL).
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] #[serde(try_from = "String", into = "String")]
  pub struct RemoteHome(String);
  impl RemoteHome { pub fn parse(text: &str) -> Result<Self, InvalidRemote>; pub fn as_str(&self) -> &str; }
  /// A host name or an IP address: 1..=255 of the destination's characters but '@', not starting with '-'.
  pub fn parse_address(text: &str) -> Result<String, InvalidRemote>;
  #[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
  pub enum InvalidRemote { Empty, Characters, TooLong, NotAbsolute }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct HttpsListen { pub ip: IpAddr, pub port: u16 }   // port 0: the system picks
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct RemoteConfig {
      pub ssh_program: PathBuf,
      pub destination: Destination,
      pub ssh_port: Option<u16>,
      pub home: RemoteHome,
      /// None: always the port-forward; the daemon opens no network port.
      pub https: Option<HttpsListen>,
      /// Where this computer connects for HTTPS; None: `ssh -G`'s hostname.
      pub https_address: Option<String>,
  }

  // client::remote::error
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  pub enum RemoteError {
      SshMissing,
      SshFailed { last_line: String },
      SshTimedOut,
      NoCheck,
      NotInstalled,
      Unusable,
      Older { running: DaemonVersion, needed: DaemonVersion },
      Newer { running: DaemonVersion, needed: DaemonVersion },
      DidNotStart { exit: Option<i32>, log: Vec<String> },
      PortInUse { port: u16 },
      NotAnswering { in_a_row: u32 },
      ForwardFailed { last_line: String },
      /// An answer that does not read as the contract says (a lock line that is not JSON).
      BadAnswer(String),
  }
  impl RemoteError {
      /// Retried by the link: SshFailed, SshTimedOut, NotAnswering, ForwardFailed, BadAnswer.
      pub fn retried(&self) -> bool;
      pub fn host_key_failure(&self) -> bool;   // SshFailed whose line says "Host key verification failed" or "REMOTE HOST IDENTIFICATION HAS CHANGED"
      pub fn permission_failure(&self) -> bool; // SshFailed whose line says "Permission denied"
  }

  // client::remote::ssh
  /// One argument in single quotes; refuses a single quote, a backslash, a `!`, a line break
  /// and a NUL, so POSIX shells, csh, tcsh and fish read the same word.
  pub fn quote(arg: &str) -> Result<String, InvalidRemote>;
  /// One word `quote` carries as it is (Task 4's review: `run` takes checked values).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ShellWord(String);
  impl ShellWord { pub fn new(text: &str) -> Result<Self, InvalidRemote>; pub fn as_str(&self) -> &str; }
  impl From<&RemoteHome> for ShellWord;
  /// A script of this crate, checked once for the same characters: one line, no ', no \ and no !.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct Script(&'static str);
  impl Script { pub const fn new(text: &'static str) -> Result<Self, InvalidRemote>; pub const fn as_str(&self) -> &'static str; }
  pub struct Ssh { /* program, destination, port */ }
  pub struct SshOutput { pub status: i32, pub stdout: String, pub stderr_last_line: String }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Route { Direct { host: String }, Proxied { host: String } }
  impl Ssh {
      pub fn new(config: &RemoteConfig) -> Self;
      /// The arguments of one call, for `command` (already quoted): the options of the
      /// Global Constraints, then `--`, the destination and `command`.
      pub fn args(&self, command: &str) -> Vec<OsString>;
      /// Runs `sh -c '<script>' smithagents <args quoted>` there, giving up after `limit`
      /// (the process group is killed; also when the call is dropped). Exit 255: SshFailed
      /// with stderr's last line; a program that is not found: SshMissing; any other failure
      /// to start it: SshFailed "ssh could not be started: <the system's reason>" (Task 4's
      /// review). Standard output is never logged.
      pub async fn run(&self, script: &Script, args: &[ShellWord], limit: Duration) -> Result<SshOutput, RemoteError>;
      /// `ssh -G [-p <port>] -- <destination>` (no connection, 10 s): `hostname`, and Proxied
      /// when `proxyjump` or `proxycommand` is set to something other than `none`.
      pub async fn route(&self) -> Result<Route, RemoteError>;
      /// `ssh` with the call's options plus `-N -o ExitOnForwardFailure=yes
      /// -o StreamLocalBindMask=0177 -o ControlMaster=no -o ControlPath=none
      /// -L <socket>:127.0.0.1:<remote_port>`, held open; ready once the socket accepts
      /// (15 s), else ForwardFailed with the last line it printed. Unix only.
      pub async fn forward(&self, remote_port: u16) -> Result<Forward, RemoteError>;
  }
  /// A port-forward held open; dropping it ends it (the `ssh` it started is killed, then its
  /// socket and folder are removed).
  pub struct Forward { /* socket, a guard */ }
  impl Forward {
      pub fn new(socket: PathBuf, guard: impl Send + Sync + 'static) -> Self;
      pub fn socket(&self) -> &Path;
  }
  ```
- `fake-ssh` (std only): `FAKE_SSH_DIR` names its control folder (missing: exit 255 with `fake-ssh: FAKE_SSH_DIR is not set`). Each call writes its arguments, each followed by a NUL, to `calls/<6-digit sequence>`, and its pid to `pids/<the same sequence>`. It reads `-T`, `-N`, `-G`, `-o <v>`, `-p <n>`, `-L <spec>` and `--`; the word after `--` is the destination; the rest, joined with spaces, is the command. It checks every call before `fail` or `hang` apply (Task 4's review): `--` always, `-o BatchMode=yes` on all but `-G`, only the `-o` values the runner passes, and the forward's four options on a forward and on nothing else. Control files: `fail` (`<code>` and a line: that line to stderr, exit with the code, nothing run), `hang` (write the pid to `hang.pid`, then sleep until killed), `G` (printed for `-G`), `home` (the fake remote's `HOME`), `shell` (its `SHELL`, default `/bin/sh`). A command runs as `/bin/sh -c <command>` in `home` with the environment cleared, then `HOME`, `SHELL`, `PATH=/usr/bin:/bin` and `LC_ALL=C`; stdin, stdout and stderr pass through; the exit code is the command's. `-N -L <socket>:127.0.0.1:P` listens on that Unix-domain socket (in a private folder inside a temporary folder) and copies each connection to `127.0.0.1:P` until killed; any other `-L`, the TCP form too, is refused (exit 255); a socket path that is taken prints `unix_listener: cannot bind to path <socket>: Address already in use` and `Could not request local forwarding.`, and exits 255.
- `tests/common/mod.rs`: `fake_ssh_bin()` builds it once (`cargo build --quiet -p fake-ssh --bin fake-ssh`, as `daemon_bin` does); `FakeSsh::new(scratch)` makes the control folder, a remote home `<scratch>/remote` (its `home` file), a login shell script that reads no profile (`<scratch>/login-sh`, its `shell` file), and `<scratch>/ssh`, a wrapper script that sets `FAKE_SSH_DIR` to this test's control folder and execs the built `fake-ssh` with its arguments. `FakeSsh::program()` is that wrapper: it is what `RemoteConfig::ssh_program` names, so no test changes its own process's environment. Also `FakeSsh::calls() -> Vec<Vec<String>>`, `fail(code, line)`, `hang()`, `answer_g(text)`, `config(destination, home) -> RemoteConfig`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/client/tests/ssh.rs
  #[test]
  fn a_destination_or_home_that_could_escape_is_refused() {
      for d in ["-oProxyCommand=x", "-p", "dev@host name", "dev@host;rm", "a\nb", "", &"a".repeat(256)] {
          assert!(Destination::parse(d).is_err(), "{d:?}");
      }
      for d in ["dev@build.example", "build", "dev@[2001:db8::1]", "dev@host:22", "a%b"] {
          assert!(Destination::parse(d).is_ok(), "{d:?}");
      }
      for h in ["relative", "~user/x", "~/it's", "/a\nb", &format!("/{}", "a".repeat(1024))] {
          assert!(RemoteHome::parse(h).is_err(), "{h:?}");
      }
      assert!(RemoteHome::parse("~/.smithagents").is_ok() && RemoteHome::parse("/srv/sa").is_ok());
      assert_eq!(quote("a b $(x) `y` \"z\"").unwrap(), "'a b $(x) `y` \"z\"'");
      assert!(quote("it's").is_err() && quote("a\nb").is_err() && quote("a\rb").is_err());
  }

  #[test]
  fn every_call_has_the_same_options_and_the_destination_after_two_dashes() {
      // with ssh_port Some(2222):
      assert_eq!(ssh.args("true"), ["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10",
          "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-p", "2222",
          "--", "dev@build.example", "true"]);
  }

  #[tokio::test]
  async fn a_script_runs_on_the_fake_remote_with_its_arguments_as_given() {
      let out = ssh.run("printf \"%s|%s\" \"$HOME\" \"$1\"", &["a b $(touch pwned)"], secs(20)).await.unwrap();
      assert_eq!(out.stdout, format!("{}|a b $(touch pwned)", remote.display()));
      assert!(!remote.join("pwned").exists());
  }

  #[tokio::test]
  async fn ssh_failures_say_what_ssh_said() {
      fake.fail(255, "Host key verification failed.");
      let err = ssh.run("true", &[], secs(20)).await.unwrap_err();
      assert_eq!(err, RemoteError::SshFailed { last_line: "Host key verification failed.".into() });
      assert!(err.host_key_failure() && err.retried());
      fake.fail(255, "dev@build.example: Permission denied (publickey).");
      assert!(ssh.run("true", &[], secs(20)).await.unwrap_err().permission_failure());
      let missing = Ssh::new(&RemoteConfig { ssh_program: scratch.join("no-such-ssh"), ..config });
      assert_eq!(missing.run("true", &[], secs(20)).await.unwrap_err(), RemoteError::SshMissing);
  }

  #[tokio::test]
  async fn a_call_that_does_not_answer_is_given_up_and_killed() {
      fake.hang();
      assert_eq!(ssh.run("true", &[], Duration::from_millis(300)).await.unwrap_err(), RemoteError::SshTimedOut);
      // the pid in hang.pid is gone within 5 s
  }

  #[tokio::test]
  async fn the_route_comes_from_ssh_g() {
      fake.answer_g("user dev\nhostname 127.0.0.1\nport 22\nproxycommand none\n");
      assert_eq!(ssh.route().await.unwrap(), Route::Direct { host: "127.0.0.1".into() });
      fake.answer_g("hostname build.example\nproxyjump bastion\n");
      assert_eq!(ssh.route().await.unwrap(), Route::Proxied { host: "build.example".into() });
      // the -G call has no BatchMode and no command: ["-G", "--", "dev@build.example"]
  }

  #[tokio::test]
  async fn a_forward_carries_a_loopback_port_and_ends_with_its_handle() {
      // a TCP echo server on 127.0.0.1:0 stands for the remote port
      let forward = ssh.forward(echo_port).await.unwrap();
      // forward.socket() echoes; the recorded call has -N, ExitOnForwardFailure=yes and the
      // forward's other options, and -L <socket>:127.0.0.1:<echo_port> (Task 4's review: a
      // Unix-domain socket in a fresh folder of this user's)
      drop(forward);
      // its ssh is killed, then its socket and its folder are removed
  }

  #[tokio::test]
  async fn a_forward_that_cannot_bind_fails_with_ssh_s_line() {
      fake.fail(255, "Could not request local forwarding.");
      assert_eq!(ssh.forward(1).await.unwrap_err(),
                 RemoteError::ForwardFailed { last_line: "Could not request local forwarding.".into() });
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test ssh 2>&1 | head -20`.

- [ ] **Step 3: `fake-ssh`**, with unit tests of its argument reading (the destination after the options; `-p 22` skipped; a forward to `10.0.0.1` refused).

- [ ] **Step 4: `config.rs`, `error.rs`, `ssh.rs`**, as under Interfaces. The runner uses `tokio::process::Command` with `kill_on_drop(true)`, stdin null, stdout and stderr piped; it never logs stdout, and logs at debug only the call's options and the exit status.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(client): run commands over the system ssh, and fake-ssh for the tests`.

---

### Task 5: Check and start

Tests: unit tests in `crates/client/src/remote/check.rs`; tokio tests in `crates/client/tests/remote.rs` with `fake-ssh` and the real daemon on the fake remote.

**Files:**
- Create: `crates/client/src/remote/scripts.rs` (`CHECK_SCRIPT`, `START_SCRIPT`), `crates/client/src/remote/check.rs`, `crates/client/src/remote/ops.rs` (`Remote`, `SshRemote`)
- Modify: `crates/client/Cargo.toml` (`semver`), `crates/client/src/remote/mod.rs`, `crates/client/tests/common/mod.rs` (`FakeRemote`)
- Test: `crates/client/src/remote/check.rs`, `crates/client/tests/remote.rs`

**Interfaces:**
- Consumes: Task 4's `Ssh`, `RemoteConfig`, `RemoteError`, `Forward`, `Route`; Task 1's `DaemonVersion`; Task 2's `DaemonInfo::tls`.
- Produces:
  ```rust
  // check.rs
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum DaemonFound { Missing, Unusable, Found(DaemonVersion) }
  #[derive(Debug, Clone, PartialEq)]
  pub struct CheckReport {
      /// Rust's names: "linux", "macos" (from `uname -s`), "x86_64", "aarch64" (from `uname -m`).
      pub os: String, pub arch: String,
      pub user_home: Option<String>,
      /// The daemon home, `~/` expanded there.
      pub home: String,
      pub daemon: DaemonFound,
      /// The running daemon's lockfile; only when its pid is alive and named smithagentsd.
      pub running: Option<DaemonInfo>,
  }
  /// Lines before `smithagents_check=1` are ignored; without it, NoCheck. Unknown keys are
  /// ignored. A `lock=` that is not a lockfile is BadAnswer.
  pub fn parse_check(stdout: &str) -> Result<CheckReport, RemoteError>;
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum VersionOrder { Same, Older, Newer }
  /// The protocol first; then the version, as semver (a version that is not semver is Older).
  pub fn version_order(running: &DaemonVersion, needed: &DaemonVersion) -> VersionOrder;

  // ops.rs
  /// What the app does on the daemon's machine. The link and (in plan 3) the start page take
  /// it; tests use a scripted one.
  pub trait Remote: Send + Sync + 'static {
      fn config(&self) -> &RemoteConfig;
      fn check(&self) -> BoxFuture<'_, Result<CheckReport, RemoteError>>;
      /// Starts the daemon (always safe); the lockfile of the daemon running now.
      fn start(&self) -> BoxFuture<'_, Result<DaemonInfo, RemoteError>>;
      fn route(&self) -> BoxFuture<'_, Result<Route, RemoteError>>;
      fn forward(&self, remote_port: u16) -> BoxFuture<'_, Result<Forward, RemoteError>>;
  }
  pub struct SshRemote { /* config, Ssh */ }
  impl SshRemote { pub fn new(config: RemoteConfig) -> Self; }
  impl Remote for SshRemote { /* check: CHECK_SCRIPT with the home, 20 s; start: START_SCRIPT with
      the home and the listen address (empty for none), 20 s; exit 4 from the daemon:
      PortInUse { port }; any other end: DidNotStart */ }
  ```
- The scripts are POSIX `sh`, one line each, with no single quote, no backslash and no `!` (they travel inside single quotes; a `fish` login shell reads `\` there as an escape, and a `csh` or `tcsh` one reads `!` as a history event, so `$!`, `!=`, `[!…]` and `if !` are all out): they are `Script` constants, and a unit test builds each one (Task 4's review). Print a line without `\n`: `printf "%s" "$v"; echo`. Both expand a home that starts with `~/` against `$HOME` and use it only inside double quotes.
  - **Check** prints, after any noise: `smithagents_check=1`, `os=`, `arch=`, `user_home=`, `home=`, `daemon=` (`<home>/bin/smithagentsd --version`'s line, of the first 4 KiB it printed; empty when missing; `unusable` when it fails, prints nothing or more than one line; a line whose version is not 1 to 64 of `0-9 A-Z a-z . + -` is read as unusable too, the wave's I1), `running=` (1 only when the lockfile's pid is digits alone (read one character at a time by a `case`, never as arithmetic: ksh93 would run a command in `a[$(…)]`), alive (`kill -0`), and named `smithagentsd`: the line of `/proc/<pid>/comm` where it can be read (Linux, busybox's, whose `ps` has no `-p`), else what `ps -p <pid> -o comm=` prints (macOS); Task 6's fix round), and `lock=` with the lockfile's one line, only with `running=1`.
  - **Start** takes the home and the listen address. A daemon of the home that runs already is answered at once with `started=1` and its `lock=`: nothing is started and no log moved (Task 5's review). Otherwise it makes `<home>/run` (0700; a failure prints `started=0`, `exit=<that command's status>`, `log_begin=1` and its message, so an empty `exit=` means only "still starting after 10 s"), moves `run/daemon.log` to `daemon.log.1` when it is over 10 MB, takes `PATH` from a marker line `"$SHELL" -lc` prints on a line of its own (keeping its own when that fails), and runs `<home>/bin/smithagentsd --home <home> --no-idle-exit [--listen <listen>]` with `nohup` (which does not protect it: the daemon handles SIGHUP itself, and it gets none because `ssh -T` gives the session no terminal), stdin from `/dev/null`, output appended to `run/daemon.log`, in the background. It waits up to 10 s for a lockfile whose pid is alive and named `smithagentsd`, then prints `started=1` and `lock=<line>`. When the daemon ends first: exit code 3 means another daemon holds the home, so it waits for that one's lockfile the same way; any other code prints `started=0`, `exit=<code>`, `log_begin=1` and the log's last 20 lines. Its end is watched only when `jobs -p` printed its pid as digits alone (zsh as `/bin/sh` prints a job line; Task 6's fix round): otherwise it waits for the lockfile only, and a daemon that ended is "still starting" after the 10 s, never a false "did not start".
- `FakeRemote` (tests): a `FakeSsh` whose remote home holds `.smithagents/bin/smithagentsd`, a wrapper script that exports the fake-claude variables and execs the built daemon with `--claude-bin <fake-claude> "$@"`; `FakeRemote::config(https: Option<HttpsListen>)` with destination `dev@build.example`, home `~/.smithagents`, `https_address: Some("127.0.0.1")`; `FakeRemote::daemon_home()`; its `Drop` stops the daemon named by that home's lockfile.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // check.rs unit tests
  #[test]
  fn noise_before_the_marker_is_ignored() {
      let out = "Welcome to the box\nsmithagents_check=1\nos=Linux\narch=x86_64\nuser_home=/path/to/home\n\
                 home=/path/to/home/.smithagents\ndaemon=smithagentsd 0.1.0 protocol 2\nrunning=0\nfuture=1\n";
      let r = parse_check(out).unwrap();
      assert_eq!((r.os.as_str(), r.arch.as_str()), ("linux", "x86_64"));
      assert_eq!(r.daemon, DaemonFound::Found(DaemonVersion { version: "0.1.0".into(), protocol: 2 }));
      assert_eq!(r.running, None);
      assert_eq!(parse_check("bash: sh: not found\n").unwrap_err(), RemoteError::NoCheck);
      // "daemon=" -> Missing, "daemon=unusable" -> Unusable; "arch=arm64" and "aarch64" -> "aarch64";
      // "os=Darwin" -> "macos"; "running=1" with "lock={not json" -> BadAnswer
  }

  #[test]
  fn versions_compare_by_protocol_then_version() {
      let v = |version: &str, protocol| DaemonVersion { version: version.into(), protocol };
      assert_eq!(version_order(&v("0.1.0", 2), &v("0.1.0", 2)), VersionOrder::Same);
      assert_eq!(version_order(&v("0.9.0", 1), &v("0.1.0", 2)), VersionOrder::Older);
      assert_eq!(version_order(&v("0.1.0", 2), &v("0.2.0", 2)), VersionOrder::Older);
      assert_eq!(version_order(&v("0.3.0", 2), &v("0.2.0", 2)), VersionOrder::Newer);
      assert_eq!(version_order(&v("0.1.0", 3), &v("0.9.0", 2)), VersionOrder::Newer);
  }

  #[test]
  fn the_scripts_travel_in_single_quotes() {
      // Task 4's review: the scripts are `Script`s; building each one checks it.
      for script in [CHECK_SCRIPT, START_SCRIPT] { assert!(Script::new(script.as_str()).is_ok()); }
  }

  // crates/client/tests/remote.rs (FakeRemote; the real daemon)
  #[tokio::test]
  async fn a_machine_without_the_daemon_says_so() {
      // no bin/smithagentsd
      let r = remote.check().await.unwrap();
      assert_eq!((r.daemon, r.running), (DaemonFound::Missing, None));
      assert_eq!(r.home, format!("{}/.smithagents", fake.remote_home().display()));
  }

  #[tokio::test]
  async fn the_daemon_put_by_hand_is_found_started_and_found_running() {
      assert_eq!(remote.check().await.unwrap().daemon, DaemonFound::Found(DaemonVersion::this_build()));
      let info = remote.start().await.unwrap();            // HttpsListen { 127.0.0.1, 0 }
      assert!(info.tls.as_ref().is_some_and(|tls| tls.port != 0));
      let again = remote.check().await.unwrap();
      assert_eq!(again.running.map(|i| i.pid), Some(info.pid));
      assert_eq!(remote.start().await.unwrap().pid, info.pid, "a second start finds the first");
      // the daemon's command line (ps -o args=) has --no-idle-exit and --listen 127.0.0.1:0
  }

  #[tokio::test]
  async fn a_pid_of_another_program_is_not_the_daemon() {
      // a lockfile written by the test naming the pid of a `sleep 30` the test started
      assert_eq!(remote.check().await.unwrap().running, None);
      // the sleep is still alive (the check signals nothing); the test kills it
  }

  #[tokio::test]
  async fn a_busy_https_port_is_port_in_use() {
      let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
      // config with HttpsListen { 127.0.0.1, <busy port> }
      assert_eq!(remote.start().await.unwrap_err(), RemoteError::PortInUse { port: busy_port });
  }

  #[tokio::test]
  async fn a_daemon_that_cannot_start_says_how_it_ended() {
      // bin/smithagentsd is a script that prints "boom" and exits 7
      let RemoteError::DidNotStart { exit, log } = remote.start().await.unwrap_err() else { panic!() };
      assert_eq!(exit, Some(7));
      assert_eq!(log.last().map(String::as_str), Some("boom"));
  }

  #[tokio::test]
  async fn a_home_with_shell_characters_is_one_literal_folder() {
      // home "~/sa $(touch pwned) `touch pwned2`": check reports home "<remote>/sa $(touch pwned) `touch pwned2`"
      // and no file named pwned or pwned2 exists anywhere under the scratch folder
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --lib check 2>&1 | head -20`.

- [ ] **Step 3: `check.rs` and `scripts.rs`**, as under Interfaces.

- [ ] **Step 4: `Remote` and `SshRemote`.** `start`'s answer: `started=1` with `lock=` is the `DaemonInfo`; `started=0` with `exit=4` is `PortInUse { port: <the configured port> }`; else `DidNotStart`.

- [ ] **Step 5: Run the gate.** Expected: clean, and `pgrep -fl smithagentsd` lists no test daemon.

- [ ] **Step 6: Commit** — `feat(client): check a machine and start its daemon over SSH`.

---

### Task 6: Connecting, every time

Tests: tokio tests in `crates/client/tests/connect.rs`: with a scripted `Remote` and a daemon the test starts directly (`ensure_daemon_with`, `--listen 127.0.0.1:0`), and end to end with `FakeRemote`.

**Files:**
- Create: `crates/client/src/remote/connect.rs`
- Modify: `crates/client/src/remote/mod.rs`, `crates/client/tests/common/mod.rs` (`ScriptedRemote`, `log_capture`)
- Test: `crates/client/tests/connect.rs`

**Interfaces:**
- Consumes: Tasks 3 to 5.
- Produces:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ForwardReason {
      Always,                                   // the Workspace always uses the forward
      NoHttps,                                  // the running daemon was started without --listen
      Proxied { host: String },
      Unreachable { host: String, port: u16 },
      Impostor { host: String, port: u16 },
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum PathInUse { Https { host: String, port: u16 }, PortForward(ForwardReason) }
  pub struct Connected {
      /// A client on the relay: http://127.0.0.1:<relay port>, the daemon's token.
      pub client: Client,
      pub token: DaemonToken,
      pub pid: u32,
      pub path: PathInUse,
      pub host: Option<HostInfo>,
  }
  pub struct Connector { /* remote, expected version, relay, last known daemon, forward, failures in a row */ }
  /// Default: health through the relay within 5 s (a test passes it short).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct ConnectLimits { pub health: Duration }
  impl Connector {
      /// Starts the relay; it keeps its port for the Connector's life.
      pub async fn start(remote: Arc<dyn Remote>, expected: DaemonVersion) -> io::Result<Self>;
      pub async fn start_with(remote: Arc<dyn Remote>, expected: DaemonVersion, limits: ConnectLimits) -> io::Result<Self>;
      pub fn relay_port(&self) -> u16;
      /// The design's six steps; see below.
      pub async fn connect(&mut self) -> Result<Connected, RemoteError>;
  }
  ```
- `connect`:
  1. When this Connector was connected before **over pinned HTTPS**: health through the relay as it stands (5 s). The same pid answering: done, with no SSH. When it was connected over a **port-forward** (ruled at Task 6's review: when the daemon is gone, any process on that machine can take its loopback port and answer health with its pid, version and protocol, and the forward would carry the person's requests to it): the relay carries nothing while `check` runs (one SSH call); when the check's lockfile names the same pid AND the same port as the daemon this Connector last connected to, the forward is kept and health through it (5 s) finishes the connect; otherwise the steps go on from step 4 with that lockfile.
  2. `check`. 3. Missing: `NotInstalled`; Unusable: `Unusable`; another version: `Older` or `Newer` (`version_order`); found and not running: `start`; running: its lockfile.
  4. With `https` set and a `tls` entry in the lockfile: the address is `https_address`, else `route()`'s host; `Proxied` skips HTTPS (`ForwardReason::Proxied`).
  5. One `connect_pinned` probe: success sets the relay to `Upstream::Tls`; `Unreachable` and `Mismatch` start a forward (reasons `Unreachable`, `Impostor`). No `https`: `Always`; no `tls`: `NoHttps`. A forward is opened afresh (the previous one dropped) whenever this step picks it; the relay is set to `Upstream::Plain { socket: forward.socket() }`.
  6. Health through the relay (5 s): the pid must be the lockfile's and the version and protocol this app's. On HTTPS, a failure tries the forward before giving up. A failure on both paths is `NotAnswering { in_a_row }`, counted across calls and reset by a success.
  - As built (Task 6): the lockfile's pid answering with another version or protocol is `Older` or `Newer`, at once. When the last path fails with an answer (a 401, another pid) or a closed connection, not a timeout, the lockfile is read again once, from step 2: a daemon that restarted after the check has a new token and new ports. Every `connect` hands back a new `Client` (`Connected`'s doc says so). The relay is switched to a new forward before the one before is dropped, so it never carries to a socket that was removed; a `connect` that fails, or whose future is dropped before it ends (Task 6's review), leaves the relay with no upstream, holds no forward and knows no daemon; dropping the Connector stops the relay, then the forward. `the_token_is_in_no_ssh_argument_and_no_log_line` is in `crates/client/tests/connect_secrets.rs`, alone in its binary.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // with ScriptedRemote (answers queued per call; records which were made) and a daemon
  // started by the test with --listen 127.0.0.1:0
  #[tokio::test]
  async fn https_is_used_when_the_port_answers_with_the_daemons_certificate() {
      let mut c = Connector::start(scripted(check_running(&info)), DaemonVersion::this_build()).await.unwrap();
      let connected = c.connect().await.unwrap();
      assert_eq!(connected.path, PathInUse::Https { host: "127.0.0.1".into(), port: tls.port });
      assert_eq!(connected.pid, info.pid);
      assert_eq!(connected.client.health().await.unwrap().host, Some(HostInfo::this_machine()));
  }

  #[tokio::test]
  async fn a_closed_https_port_uses_the_forward_and_says_why() {
      // the lockfile given by check names tls.port = a free port; forward() gives a socket carried to the daemon's loopback port
      assert_eq!(c.connect().await.unwrap().path,
                 PathInUse::PortForward(ForwardReason::Unreachable { host: "127.0.0.1".into(), port: free }));
  }

  #[tokio::test]
  async fn a_port_answered_by_something_else_uses_the_forward_and_never_sees_the_token() {
      let (impostor_port, _, received) = tls_server(echo).await;
      // check names tls.port = impostor_port with the daemon's real fingerprint
      let connected = c.connect().await.unwrap();
      assert!(matches!(connected.path, PathInUse::PortForward(ForwardReason::Impostor { .. })));
      connected.client.list_repos().await.unwrap();
      assert_eq!(received.load(Ordering::SeqCst), 0);
  }

  #[tokio::test]
  async fn always_the_forward_asks_no_route_and_makes_no_tls_connection() {
      // config https None: path PortForward(Always); the scripted remote saw no route() call
      // proxied: route() answers Proxied { host: "build.example" } -> PortForward(Proxied { .. })
  }

  #[tokio::test]
  async fn a_connected_link_comes_back_without_ssh() {
      c.connect().await.unwrap();
      let calls = scripted.calls().len();
      c.connect().await.unwrap();
      assert_eq!(scripted.calls().len(), calls, "the same pid answered: no check");
  }

  #[tokio::test]
  async fn a_daemon_restarted_behind_the_link_is_found_again() {
      let first = c.connect().await.unwrap();
      let port = c.relay_port();
      // stop_daemon, start a new one (new token, new fingerprint), queue its lockfile on check
      let second = c.connect().await.unwrap();
      assert_ne!(second.token, first.token);
      assert_ne!(second.pid, first.pid);
      assert_eq!(c.relay_port(), port);
  }

  #[tokio::test]
  async fn the_daemon_is_started_only_when_it_is_the_right_one_and_not_running() {
      // Missing -> NotInstalled; Unusable -> Unusable; Found(older) -> Older{..}; Found(newer) -> Newer{..}:
      //   start() never called
      // Found(this build), running None -> start() called once, then connected
  }

  #[tokio::test]
  async fn a_daemon_that_does_not_answer_is_counted() {
      // check names a lockfile whose ports answer nothing (free ports); forward answers a free port
      for n in 1..=3 { assert_eq!(c.connect().await.unwrap_err(), RemoteError::NotAnswering { in_a_row: n }); }
  }

  // end to end, FakeRemote with the real ssh runner
  #[tokio::test]
  async fn a_remote_daemon_put_by_hand_works_end_to_end_over_https() {
      // SshRemote::new(fake.config(Some(HttpsListen { 127.0.0.1, 0 }))); Connector::connect
      // -> starts the daemon, path Https; create a repository, an agent, send "hi": the turn
      // ends Done and its reply is fake-claude's
  }

  #[tokio::test]
  async fn a_remote_daemon_works_end_to_end_over_the_port_forward() {
      // fake.config(None): path PortForward(Always); the same agent round trip
  }

  #[tokio::test]
  async fn the_token_is_in_no_ssh_argument_and_no_log_line() {
      // log_capture(): a subscriber at TRACE writing to a buffer, set with
      // tracing::subscriber::set_default for this current-thread test; the HTTPS end-to-end flow above
      let token = connected.token.expose().to_owned();
      let fingerprint_digits = /* the lockfile's tls.fingerprint without "sha256:" */;
      for call in fake.calls() { for arg in call {
          assert!(!arg.contains(&token) && !arg.contains(&fingerprint_digits)); } }
      assert!(!captured.contains(&token) && !captured.contains(&fingerprint_digits));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-client --test connect 2>&1 | head -20`.

- [ ] **Step 3: Implement `connect.rs`**, as under Interfaces.

- [ ] **Step 4: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 5: Commit** — `feat(client): connect to a remote daemon over HTTPS, or an SSH port-forward`.

---

### Task 7: The link for an SSH runtime

Tests: pure (`tests/workspace_vm.rs`, `tests/view_models.rs`, `tests/model.rs`), link tests (`tests/link.rs`: a scripted `Remote` for failures, `fake-ssh` and the real daemon for one end-to-end connect), and `tests/workspaces.rs`.

**Files:**
- Modify: `crates/app/src/link.rs` (`LinkConfig`, `DaemonPlace`, the remote branch, `LinkFailure::Stopped`, `LinkErrorKind`), `crates/app/src/model.rs` (`Action::DaemonHostLoaded`, `Action::DataPathChanged`), `crates/app/src/view_models.rs` (`connection_banner` handles `Stopped`), `crates/app/src/workspace_vm.rs` (`remote_failure_text`), `crates/app/src/lib.rs` (`shell_options` keeps building local links through `LinkConfig::new`)
- Modify, to keep compiling: `crates/app/tests/{link,intent_link,feedback_link,menu_and_keys,workspaces}.rs` (`spawn_mut()`, `home()`); every test that reads a connect's actions in order (`loads_then_connected` in `tests/link.rs`, the connect in `tests/intent_link.rs`) expects `DaemonHostLoaded(Some(_))` and `DataPathChanged(None)` between the feedback settings and `Connected`
- Test: `crates/app/tests/link.rs`, `crates/app/tests/model.rs`, `crates/app/tests/view_models.rs`, `crates/app/tests/workspace_vm.rs`, `crates/app/tests/common/remote.rs` (new: `ScriptedRemote`, and `fake_ssh_bin` and `FakeRemote` as in the client's tests)

**Interfaces:**
- Consumes: Task 6's `Connector`, `Connected`, `PathInUse`; Task 5's `Remote`; Task 1's `Health::host`.
- Produces:
  ```rust
  // link.rs
  #[derive(Debug, Clone)]
  pub struct LinkConfig { pub daemon: DaemonPlace, pub version: String,
                          pub backoff_min: Duration, pub backoff_max: Duration, pub snapshot_timeout: Duration }
  #[derive(Clone)]   // Debug by hand: a Remote prints as its destination
  pub enum DaemonPlace {
      Local { home: PathBuf, daemon_bin: PathBuf, spawn: SpawnOptions },
      /// `workspace` is the Workspace's name, for the sentences.
      Remote { remote: Arc<dyn Remote>, workspace: String },
  }
  impl LinkConfig {
      pub fn new(home: PathBuf, daemon_bin: PathBuf, version: String) -> Self;     // as today
      /// Backoff 0.5 s to 30 s.
      pub fn remote(remote: Arc<dyn Remote>, workspace: String, version: String) -> Self;
      pub fn home(&self) -> Option<&Path>;
      pub fn spawn_mut(&mut self) -> Option<&mut SpawnOptions>;
  }
  pub enum LinkFailure { VersionMismatch { .. }, Other { .. },
      /// A failure the link does not retry: it waits until the Workspace is opened again.
      Stopped { message: String, kind: LinkErrorKind } }
  pub enum LinkErrorKind { /* as before, plus */ NotInstalled, Older, Newer }

  // model.rs
  Action::DaemonHostLoaded(Option<HostInfo>)     // ShellModel::daemon_host() -> Option<&HostInfo>
  Action::DataPathChanged(Option<PathInUse>)     // ShellModel::data_path() -> Option<&PathInUse>

  // workspace_vm.rs
  /// The sentence of the Global Constraints' table for `error`, with the Workspace's name and
  /// destination; empty for NotAnswering with in_a_row below 3.
  pub fn remote_failure_text(workspace: &str, destination: &str, error: &RemoteError) -> String;
  ```
- The link, for `DaemonPlace::Remote`: makes one `Connector` before its loop (a relay that cannot start is `Stopped` with `SmithAgents could not open its local relay: <error>`), and in each session calls `connect`: a retried error is `LinkFailure::Other { message: remote_failure_text(..), kind: Unreachable }` and the loop backs off; any other is `LinkFailure::Stopped` (kind `NotInstalled` for `NotInstalled` and `Unusable`, `Older`, `Newer`, else `StartFailed`) and the loop stops retrying and waits until the link is dropped. On success it fetches the snapshot through `connected.client` as for a local daemon, sends `DaemonHostLoaded(health.host)` and `DataPathChanged(Some(path))` before `ConnectionChanged(Connected)`, and the endpoint for the chat tabs is the relay's port and the token. A local link sends `DaemonHostLoaded(health.host)` and `DataPathChanged(None)`.
- `connection_banner`: `Stopped` is an Error banner whose text is the message (its first line the headline), whatever the connection state, as `VersionMismatch` is.
- As built (Task 7, with the rulings of the reviews of Tasks 2 to 6): `LinkConfig` keeps main's limits fields and gains `events_silence` (45 s) and `still_starting` (60 s). The connect's actions are `Snapshot`, `IntentsLoaded`, `AgentDefaultsLoaded`, `FeedbackSettingsLoaded`, `LimitsLoaded` (or `LimitsUnknown`), `PluginsLoaded` (or `PluginsUnknown`, `main`'s, since the merge), `DaemonHostLoaded`, `DataPathChanged`, `ConnectionChanged(Connected)`: the two new ones come after main's limits status and plugins. A remote link's events stream is `Client::events_until_silent`: no frame of any kind (a ping counts) for `events_silence` ends it, and the link connects again. A local link's has no such limit, as on `main` (a daemon built before the pings sends none; fix round 1). `DidNotStart { exit: None }` (still starting) shows only the headline and is asked again after the backoff, until `still_starting` has passed since the first such answer in a row; then it is `Stopped` with the "did not start" sentence and the last log line of the FIRST such answer (each later start launched another daemon, which logged that one runs; fix round 1). A `DidNotStart { exit: Some(4) }` whose last log line is the daemon's `could not listen on <ip>:<port>` names that port in `The daemon on <name> could not listen on port <port>. Choose another HTTPS port for this Workspace.`; a `BadAnswer` (retried) is `<destination> answered, but SmithAgents could not read the answer: <what>`. `Connector::pause()` (client) clears the relay's upstream when it is a forward and keeps the forward and the daemon known; the link calls it the moment a session ends (its events stream ended, a request or a limits read found its connection lost, or the snapshot failed), before any wait. On a remote link, a command or a limits read whose connection could not be made or ended before its answer ends the session as the stream's end does, so a link on HTTPS whose new connections are closed at accept connects again and takes the forward; a local link reports it as the command's failure alone, as on `main`. A `Stopped` link calls `Connector::disconnect()`: the relay keeps its port with no upstream (a connection to it is closed at accept, nothing read), the forward and its `ssh` go, and no daemon is known (a connection the relay already carries over HTTPS goes on until either side ends it: it reaches the pinned daemon, so no token is exposed); the relay goes when the link is dropped (fix round 1: the chat pages still send the token to that port). The link's runtime is shut down without waiting for a blocking task (a host name being looked up), so a stop never waits on the network.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn every_remote_failure_has_its_sentence() {
      let t = |e| remote_failure_text("build box", "dev@build.example", &e);
      assert_eq!(t(RemoteError::SshMissing), "The ssh program was not found on this computer.");
      assert_eq!(t(RemoteError::SshFailed { last_line: "Connection timed out".into() }),
                 "SSH to dev@build.example failed: Connection timed out");
      assert_eq!(t(RemoteError::SshFailed { last_line: "Host key verification failed.".into() }),
                 "SSH to dev@build.example failed: Host key verification failed. Run \"ssh dev@build.example\" once in a terminal to accept that machine's host key.");
      // permission, SshTimedOut, NoCheck, NotInstalled, Unusable, DidNotStart (with its log's last
      // line on a second line), PortInUse { port: 7443 }, ForwardFailed: each its row of the table
      let v = |version: &str, protocol| DaemonVersion { version: version.into(), protocol };
      assert_eq!(t(RemoteError::Older { running: v("0.1.0", 2), needed: v("0.1.0", 3) }),
                 "build box runs an older SmithAgents daemon (0.1.0, protocol 2; this app needs 0.1.0, protocol 3).");
      assert_eq!(t(RemoteError::Newer { running: v("0.1.0", 4), needed: v("0.1.0", 3) }),
                 "build box runs a newer SmithAgents daemon (0.1.0, protocol 4; this app has 0.1.0, protocol 3). Update this app to open it.");
      assert_eq!(t(RemoteError::NotAnswering { in_a_row: 2 }), "");
      assert_eq!(t(RemoteError::NotAnswering { in_a_row: 3 }), "The daemon on build box is not answering.");
  }

  // crates/app/tests/view_models.rs
  #[test]
  fn a_stopped_link_is_an_error_banner_with_its_sentence() {
      let stopped = LinkFailure::Stopped { message: "SmithAgents is not installed on build box.".into(), kind: LinkErrorKind::NotInstalled };
      let banner = connection_banner("build box", &Connection::Connecting, Some(&stopped)).unwrap();
      assert_eq!((banner.text.as_str(), banner.severity), ("SmithAgents is not installed on build box.", BannerSeverity::Error));
  }

  // crates/app/tests/link.rs
  #[tokio::test]
  async fn final_failures_stop_the_link_and_transient_ones_retry() {
      // ScriptedRemote whose check answers NotInstalled; backoff 50 to 200 ms
      // the link reports Stopped { "SmithAgents is not installed on build box.", NotInstalled }
      // and after 1 s the scripted check was called once
      // ScriptedRemote whose check answers SshFailed { "Connection timed out" }: last_failure is
      // Other with "SSH to dev@build.example failed: Connection timed out", and check is called again
  }

  #[tokio::test]
  async fn an_ssh_link_connects_through_the_relay_and_says_the_path() {
      // FakeRemote and fake-ssh as in the client's tests; LinkConfig::remote(Arc::new(SshRemote::new(
      //   fake.config(Some(HttpsListen { 127.0.0.1, 0 })))), "build box", version)
      // actions, in order: Snapshot, IntentsLoaded, AgentDefaultsLoaded, FeedbackSettingsLoaded,
      // DaemonHostLoaded(Some(host)), DataPathChanged(Some(PathInUse::Https { .. })), ConnectionChanged(Connected)
      let (port, token) = link.connection_info().unwrap();
      assert_eq!(port, relay port);   // not the daemon's own ports
      // create_agent through the link succeeds
  }

  // crates/app/tests/model.rs
  #[test]
  fn the_host_and_the_path_are_kept_until_replaced() { /* apply both actions; read them back; None clears */ }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm remote 2>&1 | head -20`.

- [ ] **Step 3: `LinkConfig`, `DaemonPlace`**, and the test edits to keep compiling (`*config.spawn_mut().unwrap() = ..`, `.home()`).

- [ ] **Step 4: The remote branch of the link, the two actions, `Stopped` in the banner, the sentences**, as under Interfaces.

- [ ] **Step 5: Run the gate.** Expected: clean, no test daemon left.

- [ ] **Step 6: Commit** — `feat(app): the link of a Workspace on another machine, over the relay`.

---

### Task 8: SSH Workspaces in the list and the form

Tests: pure (`tests/workspaces.rs`, `tests/workspace_vm.rs`) and headless (`tests/app_root.rs`).

**Files:**
- Modify: `crates/app/src/workspaces.rs` (`Runtime::Ssh`, `SshRuntime`, `DataPathChoice`; `add`, `update`), `crates/app/src/lib.rs` (`AppConfig::ssh_program`; `shell_options(app, workspace, folder)`), `crates/app/src/app_root.rs` (`ShellFactory` takes the Workspace; `create_workspace` and `edit_workspace` take a runtime), `crates/app/src/workspace_vm.rs` (`runtime_line` returns `String`; the field validators; the SSH remove text), `crates/app/src/views/workspaces/{mod,form,remove}.rs`, `crates/host-desktop/src/main.rs` (`ssh_program: "ssh".into()`)
- Modify, to keep compiling: `crates/app/tests/common/root.rs` (`offline_shells`), plan 1's tests that call `shell_options`, `create_workspace`, `rename_workspace`, and those that read `WHERE_ID` as a line (it is now a radio group whose selected choice reads `This computer`)
- Test: `crates/app/tests/workspaces.rs`, `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`

**Interfaces:**
- Consumes: plan 1's list, form, page and `AppRoot`; Task 4's `Destination`, `RemoteHome`, `parse_address`; Task 7's `LinkConfig::remote`.
- Produces:
  ```rust
  // workspaces.rs
  pub enum Runtime { Local, Ssh(SshRuntime) }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct SshRuntime {
      pub destination: Destination, pub port: Option<u16>, pub home: RemoteHome,
      pub data_path: DataPathChoice, pub https_port: u16, pub https_listen: IpAddr,
      pub https_address: Option<String>,
  }
  pub enum DataPathChoice { Auto, PortForward }   // "auto", "port_forward"
  impl SshRuntime {
      /// Defaults of the form: home ~/.smithagents, Auto, 7443, 0.0.0.0, no address.
      pub fn new(destination: Destination) -> Self;
      pub fn remote_config(&self, ssh_program: &Path) -> RemoteConfig;
  }
  impl WorkspaceList {
      pub fn add(&mut self, name: String, runtime: Runtime) -> WorkspaceId;   // add_local stays, calling it
      /// Known entries only, and never from one kind of runtime to the other.
      pub fn update(&mut self, id: &WorkspaceId, name: String, runtime: Runtime) -> bool;
  }

  // lib.rs
  pub struct AppConfig { pub app_home: PathBuf, pub daemon_bin: PathBuf, pub version: String, pub ssh_program: PathBuf }
  /// Local: as plan 1. SSH: LinkConfig::remote(Arc::new(SshRemote::new(runtime.remote_config(&app.ssh_program))),
  /// workspace.name, version); its app files in `folder` all the same.
  pub fn shell_options(app: &AppConfig, workspace: &Workspace, folder: &Path) -> ShellOptions;

  // app_root.rs
  pub type ShellFactory = Box<dyn FnMut(&Workspace, &Path) -> ShellOptions>;
  impl AppRoot {
      pub fn create_workspace(&mut self, name: String, runtime: Runtime, window: &mut Window, cx: &mut Context<Self>) -> Result<WorkspaceId, String>;
      /// Replaces plan 1's rename_workspace; refused on the open Workspace.
      pub fn edit_workspace(&mut self, id: &WorkspaceId, name: String, runtime: Runtime, cx: &mut Context<Self>) -> Result<(), String>;
  }

  // workspace_vm.rs
  pub const DESTINATION_REQUIRED: &str = "Enter an SSH destination";
  pub const DESTINATION_INVALID: &str = "An SSH destination is user@host or a host name, without spaces.";
  pub const PORT_INVALID: &str = "Enter a port from 1 to 65535";
  pub const HOME_INVALID: &str = "Enter an absolute path, or one that starts with ~/";
  pub const LISTEN_INVALID: &str = "Enter an IP address, such as 0.0.0.0.";          // mine
  pub const ADDRESS_INVALID: &str = "Enter a host name or an IP address.";            // mine
  pub fn validate_destination(input: &str) -> Result<Destination, &'static str>;
  /// Blank is None when `optional`, else PORT_INVALID.
  pub fn validate_port(input: &str, optional: bool) -> Result<Option<u16>, &'static str>;
  pub fn validate_remote_home(input: &str) -> Result<RemoteHome, &'static str>;
  pub fn validate_listen(input: &str) -> Result<IpAddr, &'static str>;
  pub fn validate_address(input: &str) -> Result<Option<String>, &'static str>;
  pub fn runtime_line(runtime: &Runtime) -> String;   // "This computer", or the destination
  pub fn remove_ssh_text(ssh: &SshRuntime) -> String; // "The daemon and everything in <home> on <destination> stay as they are."
  ```
- The file's `ssh` entry is exactly the design's shape (`"kind": "ssh", "destination", "port", "home", "data_path", "https_port", "https_listen", "https_address"`); an `ssh` entry that does not validate is kept whole and never opened (`Entry::Unreadable`, listed as `This version of SmithAgents cannot read this Workspace.`, written back as read; ruled at Task 8's review), as an entry of an unknown kind is, so the file is not set aside for it. A valid `ssh` entry is no longer `Newer`.
- The form, New: "Where it runs" is a radio group, `This computer` (selected) and `Another machine, over SSH`; the SSH fields appear for the second, with the design table's labels, defaults, placeholders and help texts, in its order; `HTTPS port` and the two Advanced fields only with the HTTPS choice. Edit: "Where it runs" is a line naming the runtime, and for SSH the same fields, filled. Each field's refusal shows under it; nothing is sent while one shows. The page's rows read `runtime_line`; the Remove question of an SSH Workspace reads `remove_ssh_text`. Element ids follow plan 1's pattern (`workspace-where`, `workspace-destination`, `workspace-ssh-port`, `workspace-home`, `workspace-connection`, `workspace-https-port`, `workspace-listen`, `workspace-address`, and `-error` for each line under a field).
- As built (Task 8, with the rulings of Tasks 4, 5 and 7): the home's field maps each of `RemoteHome::parse`'s refusals to its sentence: `Empty` and `NotAbsolute` are `HOME_INVALID`, `Characters` is `HOME_CHARACTERS_INVALID` (`Enter a path without a single quote, a backslash, an exclamation mark or a line break.`), `TooLong` is `HOME_TOO_LONG`; so `~/it's` and `it's` answer the characters' sentence, not `HOME_INVALID` as Step 1's sketch has it. The destination's `TooLong` is `DESTINATION_TOO_LONG` (`An SSH destination has at most 255 characters.`). The fields are trimmed before they are checked. Radio ids: `workspace-where-local`, `workspace-where-ssh`, `workspace-connection-https`, `workspace-connection-forward`; the design's texts under fields have ids ending `-help`. With the port-forward chosen, the HTTPS port and the Advanced fields are hidden and not checked, and give what the form started with when they hold what is refused. `AppRoot::create_workspace` and `edit_workspace` check a runtime's ports (not 0) and address again (`PORT_INVALID`, `ADDRESS_INVALID`), as they check the name, so nothing the file would not read back is saved; an edit to the other kind of runtime answers `Where a Workspace runs cannot be changed.` `shell_options` names a remote link with the Workspace's name as shown (`shown_name_or_id`). `PageEvent::Rename` became `PageEvent::Edit { id, name, runtime }`, and `Create` gained `runtime`. An `ssh` entry's `port` and `https_address` may be `null` or left out; an entry's error names only its place, its id and the key (`has no valid runtime.<key>`). `SshRuntime`'s `Debug` shows the destination and the SSH port only. The old link goes in `AppRoot::open_workspace`: `Shell::shut_down` drops it (its thread joined, its relay and `ssh` with it) before `build_shell` asks the factory for the next shell. Fix round 1: an `ssh` entry with a value this version refuses, or a blank name, no longer sets the file aside: it is `Entry::Unreadable { id, name, raw }`, listed as `This version of SmithAgents cannot read this Workspace.` (`UNREADABLE_TEXT`) with only Remove…, written back as read, never opened or edited (one with the id `local`, or a name that is not text, still sets the file aside). `remove_ssh_text` adds `The daemon keeps running there until you stop it.` (the remote daemon runs with `--no-idle-exit`). The page scrolls (`WorkspacesPage::reveal`, a `ScrollHandle` on the page): each part of the form that holds a focus stop scrolls into view when the keyboard moves the focus into it (fix round 2: not a focus the pointer moves, nor the window becoming active again), a refused submit focuses the first field refused and scrolls it into view with its refusal, and a form just shown is scrolled to its name field once (the wave: an Edit chosen with the pointer from a row far down). The choices are gpui-base `Radio`s with their place in the set, in groups that say they are vertical; the arrow keys move to the other choice and choose it, with the Settings pane's actions (the wave).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspaces.rs
  #[test]
  fn an_ssh_workspace_round_trips_in_the_designs_shape() {
      let ssh = SshRuntime::new(Destination::parse("dev@build.example").unwrap());
      let id = list.add("build box".into(), Runtime::Ssh(ssh.clone()));
      store.save(&list).unwrap();
      assert_eq!(read_json(&store.path())["workspaces"][1], json!({"id": id.as_str(), "name": "build box",
          "runtime": {"kind": "ssh", "destination": "dev@build.example", "port": null,
                      "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
                      "https_listen": "0.0.0.0", "https_address": null}}));
      assert_eq!(store.load().list, list);
  }

  #[test]
  fn an_ssh_entry_that_does_not_validate_makes_the_list_unreadable() {
      // destination "-oProxyCommand=x"; home "relative"; https_port 0; https_listen "nowhere": each set aside
  }

  #[test]
  fn an_ssh_workspace_gets_a_remote_link_and_keeps_its_app_files_here() {
      let options = shell_options(&app, &workspace, &folder);   // app.ssh_program = "/path/to/fake-ssh"
      let Some(DaemonPlace::Remote { remote, workspace: name }) = options.link.map(|l| l.daemon) else { panic!() };
      assert_eq!(remote.config(), &ssh.remote_config(Path::new("/path/to/fake-ssh")));
      assert_eq!(name, "build box");
      assert_eq!(options.app_state.unwrap().path(), folder.join("app-state.json"));
  }

  #[test]
  fn update_never_moves_a_workspace_to_another_runtime() { /* local -> Ssh refused; Ssh -> Ssh accepted */ }

  #[tokio::test]
  async fn the_token_and_the_fingerprint_are_never_in_the_list() {
      // an SSH Workspace whose runtime is FakeRemote's (fake-ssh, HTTPS on 127.0.0.1:0), saved;
      // its link built by shell_options and started until Connected (the production path)
      // the token (DaemonLink::connection_info) and the lockfile's fingerprint digits are known;
      // app-workspaces.json's bytes contain neither, nor does any file under the Workspace's folder
  }

  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_ssh_fields_refuse_with_the_designs_sentences() {
      assert_eq!(validate_destination(" "), Err(DESTINATION_REQUIRED));
      assert_eq!(validate_destination("-oProxyCommand=x"), Err(DESTINATION_INVALID));
      assert_eq!(validate_destination("dev@build example"), Err(DESTINATION_INVALID));
      assert_eq!(validate_port("", true), Ok(None));
      for p in ["0", "65536", "x", "-1"] { assert_eq!(validate_port(p, true), Err(PORT_INVALID)); }
      assert_eq!(validate_port("", false), Err(PORT_INVALID));
      for h in ["relative", "~/it's", "~user"] { assert_eq!(validate_remote_home(h), Err(HOME_INVALID)); }
      assert_eq!(remove_ssh_text(&ssh), "The daemon and everything in ~/.smithagents on dev@build.example stay as they are.");
  }

  // crates/app/tests/app_root.rs (headless, offline shells)
  #[gpui_kit::test]
  fn a_new_ssh_workspace_is_saved_then_opened(cx: &mut TestAppContext) {
      // New Workspace; choose "Another machine, over SSH": the SSH fields show with ~/.smithagents,
      // HTTPS chosen, 7443, 0.0.0.0; destination "dev@build.example"; Create
      // app-workspaces.json lists it with the defaults; the factory was asked for it (its Workspace's
      // runtime is Ssh); the row reads "dev@build.example"
  }

  #[gpui_kit::test]
  fn the_form_refuses_under_each_field_and_sends_nothing(cx: &mut TestAppContext) {
      // destination "-x": "An SSH destination is user@host or a host name, without spaces." under it;
      // HTTPS port "70000": "Enter a port from 1 to 65535"; folder "it's": "Enter an absolute path,
      // or one that starts with ~/"; app-workspaces.json unchanged
      // choosing "Always an SSH port-forward" hides the HTTPS port and the Advanced fields
  }

  #[gpui_kit::test]
  fn editing_an_ssh_workspace_keeps_its_runtime(cx: &mut TestAppContext) {
      // "Where it runs" reads "Another machine, over SSH" and is not a choice; HTTPS port 8443, Save:
      // the file says 8443
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspaces ssh 2>&1 | head -20`.

- [ ] **Step 3: The list and `shell_options`**, then the factory's new argument through `AppRoot` and the test helper.

- [ ] **Step 4: The validators and the form**, as under Interfaces.

- [ ] **Step 5: Run the gate.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(app): Workspaces on another machine in the list and the form`.

---

### Task 9: The card's path line, and repositories on a remote

Tests: pure (`tests/workspace_vm.rs`) and headless (`tests/app_root.rs`, `tests/settings_pane.rs`).

**Files:**
- Modify: `crates/app/src/workspace_vm.rs` (`card_vm` takes the path; `forward_reason_text`; `repo_path_label`), `crates/app/src/views/workspaces/card.rs`, `crates/app/src/shell.rs` (`ShellOptions::workspace_is_remote`), `crates/app/src/shell_state.rs` (`workspace_is_remote`, `repo_path_home`), `crates/app/src/views/settings/repositories.rs`, `crates/app/src/app_root.rs` (sets `workspace_is_remote`)
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/settings_pane.rs`

**Interfaces:**
- Consumes: Task 7's model actions; Task 8's `Runtime::Ssh`; plan 1's `card_vm`, `WorkspaceCard`.
- Produces:
  ```rust
  // workspace_vm.rs
  /// Plan 1's card_vm with the path in use. An SSH Workspace's line: "<destination> · HTTPS",
  /// "<destination> · SSH port-forward", or "<destination>" while not connected; on the forward
  /// the tooltip adds forward_reason_text on a third line.
  pub fn card_vm(workspace: &Workspace, connection: &Connection, failure: Option<&LinkFailure>,
                 path: Option<&PathInUse>) -> CardVm;
  pub fn forward_reason_text(workspace: &str, reason: &ForwardReason) -> String;
  /// "Repository path", or "Repository path on <name>" for a Workspace on another machine.
  pub fn repo_path_label(workspace: &str, remote: bool) -> String;

  // shell.rs / shell_state.rs
  ShellOptions { /* .. */ pub workspace_is_remote: bool }
  impl ShellState {
      pub fn workspace_is_remote(&self) -> bool;
      /// What `~` means in the repository path: the daemon's `host.user_home` when the health
      /// answer had one; else this computer's home for a local Workspace, and None for a remote one.
      pub fn repo_path_home(&self) -> Option<PathBuf>;
  }
  ```
- The Source repositories section validates with `validate_repo_path_input_in(raw, state.repo_path_home().as_deref())`; its field's accessible name and label are `repo_path_label(..)`; `Browse…` is not drawn for a remote Workspace. A URL still answers `Cloning from a URL is not supported yet. Enter a local path.`
- As built (Task 9): `card_vm_with(workspace, status, path)` takes the path too, and the card reads it from its shell's model (`ShellModel::data_path`). The path is said only while the card's status is connected; a local Workspace ignores one. The other two port-forward reasons: `<host> is reached through another machine, so this Workspace uses an SSH port-forward.` (`Proxied`) and `The daemon on <name> was started without HTTPS. It uses HTTPS after its next start.` (`NoHttps`, the Workspace's name as shown). `CardVm` gains `runtime_a11y_label` (`Runtime: <line>`). The runtime's line is `CARD_RUNTIME_ID` (`workspace-card-runtime`, in `views/workspaces/card.rs` with the card's other ids), a `Role::Group` around the line's `Label` inside the expanded card's button, under the name; the compact card has none. The expanded card now has the tooltip the compact one had (on a frame around its button), so the reason for a port-forward shows in both modes. The path field has a visible label over it in both kinds of Workspace (`REPO_PATH_LABEL_ID`, `repo-path-label`), reading what its accessible name reads. For a Workspace on another machine, a late add given up is matched by its path alone (the path is not resolved on this computer's disk), `~` in the typed text is read with the same `repo_path_home` when it is compared, and the pane's `browse` does nothing.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_card_says_how_a_remote_workspace_is_reached() {
      let https = PathInUse::Https { host: "build.example".into(), port: 7443 };
      assert_eq!(card_vm(&ssh_ws, &Connection::Connected, None, Some(&https)).line, "dev@build.example · HTTPS");
      let fwd = PathInUse::PortForward(ForwardReason::Unreachable { host: "build.example".into(), port: 7443 });
      let vm = card_vm(&ssh_ws, &Connection::Connected, None, Some(&fwd));
      assert_eq!(vm.line, "dev@build.example · SSH port-forward");
      assert_eq!(vm.tooltip, "build box\ndev@build.example · SSH port-forward\nPort 7443 on build.example cannot be reached from this computer.");
      assert_eq!(card_vm(&ssh_ws, &Connection::Reconnecting, None, Some(&https)).line, "dev@build.example");
      assert_eq!(forward_reason_text("build box", &ForwardReason::Impostor { host: "build.example".into(), port: 7443 }),
                 "Port 7443 on build.example is answered by something other than this Workspace's daemon.");
      assert_eq!(forward_reason_text("build box", &ForwardReason::Always), "This Workspace always uses an SSH port-forward.");
      assert_eq!(repo_path_label("build box", true), "Repository path on build box");
  }

  // crates/app/tests/settings_pane.rs (headless)
  #[gpui_kit::test]
  fn a_remote_workspace_expands_tilde_on_its_machine_and_offers_no_browse(cx: &mut TestAppContext) {
      // workspace_is_remote: true; dispatch DaemonHostLoaded(Some(HostInfo { os: "linux", arch: "x86_64",
      //   user_home: Some("/path/to/home") })); type "~/src/app", Add
      // the fake commands got add_repo("/path/to/home/src/app"); BROWSE_REPO_ID is not drawn; the field's
      // label reads "Repository path on build box"
      // with no host loaded: "~/src/app" answers "Enter an absolute path" and nothing is sent
  }

  #[gpui_kit::test]
  fn a_local_workspace_uses_the_daemons_home_or_this_computers(cx: &mut TestAppContext) {
      // host with user_home: that home; host None (a daemon from before this part): this computer's home
  }

  // crates/app/tests/app_root.rs (headless)
  #[gpui_kit::test]
  fn the_card_of_a_remote_workspace_follows_its_path(cx: &mut TestAppContext) {
      // an SSH Workspace open (offline shells); dispatch DataPathChanged(Some(PortForward(Always))) and Connected
      // the card's label reads "Workspace build box, dev@build.example · SSH port-forward, connected"
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test workspace_vm card 2>&1 | head -20`.

- [ ] **Step 3: Implement**, as under Interfaces. `AppRoot` sets `workspace_is_remote` from the Workspace's runtime and passes the model's path to the card.

- [ ] **Step 4: Run the gate.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): the card says how a remote Workspace is reached; repositories on its machine`.

---

### Task 10: A runtime's readings leave the status bar for a popover on its line

Added on 2026-11-29, at the owner's request: "the resource display on footer should be listed in runtime info area not on app shell", and "we can display info about each runtime as a onHover pop over". The machine's numbers and the queue's hold are one runtime's, so they go with the runtime, under the Workspace's name. A Workspace has one runtime in this plan; a later part (one Workspace on several runtimes) turns the runtime's line into a selector whose rows each carry the same popover.

Tests: pure (`tests/limits_vm.rs`, `tests/workspace_vm.rs`) and headless (`tests/status_bar.rs`, `tests/app_root.rs`, and the card's own test file).

**Files:**
- Modify: `crates/app/src/limits_vm.rs` (`LimitsZoneVm` and `limits_zone` become `RuntimeInfoVm` and `runtime_info`), `crates/app/src/shell_state.rs` (`limits_zone` becomes `runtime_info`), `crates/app/src/workspace_vm.rs` (`CardVm` gains `held`), `crates/app/src/views/workspaces/card.rs` (the runtime's line, its mark and its popover), `crates/app/src/views/status_bar.rs` (the left zone and `STATUS_LIMITS_ID` go), `crates/app/src/shell.rs` (what it passes to each), `docs/limits.md`, `docs/workspaces.md`
- Test: `crates/app/tests/limits_vm.rs`, `crates/app/tests/workspace_vm.rs`, `crates/app/tests/status_bar.rs`, `crates/app/tests/app_root.rs`, the card's tests

**Interfaces:**
- Consumes: Task 9's `card_vm` and the card's runtime line as its own element; the limits' `limits_zone` and its texts (on `main`).
- Produces:
  ```rust
  // limits_vm.rs
  /// What a runtime's popover says. `None` unless connected with a status.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct RuntimeInfoVm {
      /// While an intent is Queued and a hold on every intent other than `spacing` exists: the
      /// first such hold, as `limits_zone` wrote it ("Queue held: CPU use is at 91%").
      pub held: Option<String>,
      /// The machine's numbers that are known, in this order, each as `limits_zone` wrote it:
      /// "CPU 91%", "Memory 6.1 GB free", "Disk 80 GB free". A number that is not available is left out.
      pub readings: Vec<String>,
  }
  impl RuntimeInfoVm {
      /// One line for a screen reader: the hold, then the readings joined with ", ".
      pub fn text(&self) -> String;
  }
  pub fn runtime_info(model: &ShellModel, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<RuntimeInfoVm>;
  pub const NO_READINGS_TEXT: &str = "No readings yet.";

  // views/workspaces/card.rs
  pub const CARD_RUNTIME_ID: &str = "workspace-card-runtime";        // the runtime's line
  pub const CARD_RUNTIME_MARK_ID: &str = "workspace-card-runtime-mark";
  pub const RUNTIME_INFO_ID: &str = "runtime-info";                  // the popover
  ```
- **The runtime's line** is the card's second line (`CardVm::line`), its own element under the Workspace's name. Its accessible name is `Runtime: <line>`, with `, queue held` after it while `held` is some. While held it carries a 6 px dot in `status-warn` at its end (`CARD_RUNTIME_MARK_ID`), as a rail tool's mark is drawn, so a hold is seen without the pointer. A click on the line opens the card's menu as a click anywhere on the card does.
- **The popover** (`RUNTIME_INFO_ID`) shows while the pointer rests on the runtime's line and while that line has the keyboard's focus (the line is a tab stop); it never takes the focus, and leaving the line or Escape closes it. It holds, top to bottom: the line's own text; the hold's sentence in `status-warn`, when there is one; the readings, one per line. Not connected: the line's text and the connection's own word as the card says it. Connected with no status yet: `No readings yet.`. In the compact card (the left pane collapsed) the popover is on the card itself.
- The card's own tooltip (`CardVm::tooltip`) stays on the Workspace's name and no longer covers the runtime's line: two tooltips never show at once.
- **The status bar** loses its left zone: `STATUS_LIMITS_ID` is removed, and `status_bar(message, native, cx)` has no `limits` parameter. Its message, error dot, version and right zone are as they were.
- No wording changes except the two new texts (`Runtime: ` and `No readings yet.`): the hold's sentence and each reading are exactly what `limits_zone` wrote.
- After a switch of Workspace the popover shows the NEW Workspace's daemon's readings (each Workspace has its own daemon and model); nothing of the Workspace that was left is shown.
- `docs/limits.md`: "The status bar's left zone" becomes the runtime's popover (where it is, what it holds, the mark), and "How fresh" and "While the app is not connected" name the popover. `docs/workspaces.md`: the card's second line is the runtime, with its popover and its mark.
- As built (Task 10, with the rulings of Task 9's review): the kit has no popover that opens on focus (its hover card's open state is private), so the popover is the kit's `Popup` host with the hover card's delays (600 ms to open, 300 ms to close after the pointer has left the line and the popover) and the kit's popover surface; it hangs under the whole card, is at most 400 px wide and as high as the room under the card (it scrolls beyond), and Escape closes it while it shows, wherever the focus is (a keystroke interceptor), and goes no further. On an SSH port-forward the popover says why on its own line under the runtime's line, and `CardVm::reason` holds it: the tooltip (`CardVm::tooltip`, `"{name}\n{line}"`) is on the name (`CARD_NAME_ID`, `workspace-card-name`) and no longer says it. The popover's text after the line is the line's accessible description and the popover's name (a `Tooltip`). `card_vm(.., held)` and `card_vm_with(.., held)` take the hold; `card_status_text` gives the connection's word. In the compact card the popover is on the card and names the Workspace first; the kit's button there is presentational and out of the Tab order, and the square inside it (`CARD_MARKER_ID`, `workspace-marker`) is the card's one keyboard stop, a `Button` named as the card and described by the popover's text (the kit's button takes a description only with a tooltip of its own). Connected with a status that holds no hold and no number, the popover says `No readings yet.` too. The status bar keeps its empty left half, so its message stays centered.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/limits_vm.rs: the cases of limits_zone's tests, as runtime_info
  #[test]
  fn a_runtimes_info_holds_the_hold_first_and_then_what_the_machine_reads() {
      // connected, CPU 91 %, 6.1 GB free, 80 GB free, nothing queued:
      //   held None; readings ["CPU 91%", "Memory 6.1 GB free", "Disk 80 GB free"]
      // an intent Queued and a hold on every intent: held Some("Queue held: CPU use is at 91%"),
      //   the readings still listed; text() == "Queue held: CPU use is at 91%, CPU 91%, Memory 6.1 GB free, Disk 80 GB free"
      // a `spacing` hold alone: held None; a number that is not available is left out; not connected: None
  }

  // the card's tests (headless)
  #[gpui_kit::test]
  fn a_runtimes_readings_show_in_a_popover_on_its_line(cx: &mut TestAppContext) {
      // connected with a status: no RUNTIME_INFO_ID element; hover CARD_RUNTIME_ID: the popover is drawn with
      // "This computer", "CPU 42%", "Memory 6.1 GB free", "Disk 120 GB free", in that order; the pointer leaves: gone
      // Tab to the runtime's line: the popover is drawn, the focus stays on the line; Escape: gone
      // the line's accessible name is "Runtime: This computer"
  }

  #[gpui_kit::test]
  fn a_held_queue_marks_the_runtimes_line(cx: &mut TestAppContext) {
      // an intent Queued and a hold: CARD_RUNTIME_MARK_ID is drawn in status-warn without any hover;
      // the accessible name ends ", queue held"; the popover's second line is the hold's sentence in status-warn;
      // the hold ends: no mark
  }

  // crates/app/tests/status_bar.rs
  #[gpui_kit::test]
  fn the_status_bar_shows_no_readings(cx: &mut TestAppContext) {
      // connected with a status and a hold: no element STATUS_LIMITS_ID; the message, the version and the right zone are drawn as before
  }

  // crates/app/tests/app_root.rs
  #[gpui_kit::test]
  fn a_switch_shows_the_other_workspaces_readings(cx: &mut TestAppContext) {
      // local reads CPU 42 %, studio CPU 7 %: open studio, hover its runtime's line: "CPU 7%", and no "CPU 42%" anywhere
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test limits_vm a_runtimes_info 2>&1 | tail -20`. Expected: unresolved import `runtime_info`.

- [ ] **Step 3: `RuntimeInfoVm` and `runtime_info`**, from `limits_zone` (the same reading of the model's limits; nothing new is computed). The old name and type are removed, not kept beside the new ones.

- [ ] **Step 4: The card and the status bar** as under Interfaces. Use the kit's own hover and focus popover (a tooltip that takes an element, or its hover card): say in the report which, and what delay it has.

- [ ] **Step 5: The two guides.**

- [ ] **Step 6: Run the gate.** Expected: clean.

- [ ] **Step 7: Commit** — `feat(app): a runtime's readings show in a popover on its line, not in the status bar`.

---

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" list (the token, the wrong fingerprint, the restarted daemon, the closed and the impostor port, the escaping destination and home, the noisy check, the reused pid, `--listen` on a busy port, `--no-idle-exit`) and the Review Focus above.
- A Workspace on a machine where `smithagentsd` (with `plugins/` beside it) was put in `<home>/bin` by hand opens, starts its daemon and works over HTTPS or the port-forward; a machine without it says `SmithAgents is not installed on <name>.` Plan 3 (install over SSH) follows on this branch.
- Nothing is pushed and no pull request is opened.
