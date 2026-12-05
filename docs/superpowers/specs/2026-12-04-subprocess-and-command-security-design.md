# Area 3: Subprocess Hygiene, Command Runner & Secret Isolation (Design)

Status: partially implemented — Phase A (server: harness caps, O(N) masker, panic hygiene) 2026-12-05, remed/area-3; Phase B (plugin-host) pending Area 2.
Audit area: **Area 3 (P1 — High)**.
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 7).

---

## 1. Problem Statement & Goals

Across `crates/plugin-host` and `crates/server`, external subprocess execution and output masking have six concrete security, correctness, and performance defects:

1. **Ambient daemon environment leakage into plugin commands (`crates/plugin-host/src/secrets.rs:383-408`):** `set_command_env()` clears the environment and then copies **every** variable from `std::env::vars_os()` except `SMITHAGENTS_*`. Any ambient secret in the daemon's environment (`AWS_SECRET_ACCESS_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `NPM_TOKEN`, `GITHUB_TOKEN`, etc.) leaks into every `gh`, `work`, `mise`, `op`, `--version` probe, and `secrets.toml` command.
2. **Directory trust & symlink/ancestor loopholes (`crates/plugin-host/src/commands.rs:1032-1091`):**
   - `dir_mode_ok` allows `0o775` whenever `owner == 0 || owner == me` regardless of group—meaning any member of macOS `staff` or Linux shared groups can unlink/replace binaries inside a search directory (while `exe_mode_ok` right below explicitly rejects shared-group writes!). It also allows `0o755` owned by an unrelated non-root `other` user.
   - `is_trusted_dir` and `is_trusted_executable` check only the leaf metadata, ignoring symlink owners, ancestor directories, and canonical target parent directories (`/opt/homebrew/bin/foo -> /tmp/attacker_777/foo_755` passes!).
3. **`mise.rs` SSRF redirects, global user config mutation, opaque failures & non-Unix deletion bug (`crates/plugin-host/src/{mise.rs,commands.rs}`):**
   - `MiseInstaller::download` (`mise.rs:577-590, 646-648`) follows up to 10 redirects to *any* `https://` URL with **no `PublicOnly` DNS SSRF filter**.
   - `mise_use` (`commands.rs:963-986`) runs `mise use --global <spec>` mutating the user's `~/.config/mise/config.toml` and `~/.local/share/mise`, while discarding all stderr (`Stdio::null()`).
   - On `#[cfg(not(unix))]`, `Placed` (`mise.rs:795-823`) is an empty struct that always compares equal (`Placed::of(&a) == Placed::of(&b) == true`), risking deletion of unrelated user files on proof failure (`mise.rs:940-943`).
   - `TooMuchOutput` (`commands.rs:245-251`, `secrets.rs:424`) hardcodes `"more than 64 KiB"` even for `256 KiB` (`WholeOutput`) and `5 MiB` (`WholePage`).
4. **Unbounded subprocess stdout & line buffering in `crates/server/src/harness/run.rs`:** `run_to_end()` (`L390-404`) collects structured stdout into an unbounded `Vec<u8>`, and `turn_events()` (`L228, 256`) and `spawn_stderr_tail()` (`L111-112`) use `BufReader::lines().next_line()` with no maximum line length—vulnerable to daemon OOM from a single huge line or runaway output.
5. **Quadratic/multiplicative secret masking (`crates/server/src/secrets/mask.rs:154-283, 448-463, 724-758`):** `Masker::next()` scans char-by-char across all configured secrets ($O(N \times |S| \times L)$); `TurnMasking::give_out()` rescans `held` from byte 0 on every chunk ($O(N^2)$); `mask_for_log()` allocates a fresh `String` per secret name.
6. **Raw dynamic panic payload leakage in `AgentService::abort_turn` (`crates/server/src/service.rs:1138-1141, 1456-1464`):** `panic_message()` formats dynamic `String` panic payloads into persisted assistant messages and `tracing::error!` logs, contradicting the daemon's `PANIC_MESSAGE_WITHHELD` invariant (`lifecycle.rs:184-200`) because a panic can carry secrets outside one turn's `Masker`.

### Goals
- Switch `plugin-host/src/secrets.rs::set_command_env` to a strict explicit env allowlist (preserving legitimate CLI/keyring/proxy functionality while stripping all ambient secrets).
- Align `dir_mode_ok` with `exe_mode_ok` and enforce full symlink + ancestor verification across `commands.rs` and `mise.rs`.
- Harden `mise.rs` (SSRF `PublicOnly` redirects, SmithAgents-private `MISE_*` dirs instead of `--global`, bounded sanitized stderr tail on failure, SHA-256 non-Unix `Placed`, exact `TooMuchOutput { limit }`).
- Bound all stdout/stderr reads in `harness/run.rs`, upgrade `secrets/mask.rs` to $O(N)$ Aho-Corasick + incremental prefix trie, and restore `PANIC_MESSAGE_WITHHELD` in `service.rs`.

---

## 2. Explicit Subprocess Environment Allowlist (`crates/plugin-host/src/secrets.rs`)

Keep the boundary between **agent turns** (`crates/server/src/child_env.rs::agent_process_env`, which runs `claude`/`agy`/`codex` under `SignInRules` + `[agent_env]`) and **utility/plugin commands** (`crates/plugin-host/src/secrets.rs::set_command_env`) crisp.

Replace `set_command_env`'s copy-everything-except-`SMITHAGENTS_*` loop (`secrets.rs:383-408`) with an explicit allowlist:

1. **Universal OS / runtime baseline (always passed from parent env when present):**
   - Core POSIX: `PATH`, `HOME`, `USER`, `LOGNAME`, `SHELL`, `TMPDIR`, `TMP`, `TEMP`, `LANG`, `LC_ALL`, `LC_CTYPE`, `TZ`, `TERM`
   - XDG: `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR`
   - TLS & corporate proxies: `SSL_CERT_FILE`, `SSL_CERT_DIR`, `CURL_CA_BUNDLE`, `NODE_EXTRA_CA_CERTS`, `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`, `http_proxy`, `https_proxy`, `no_proxy`
   - Keychain / desktop session IPC (needed for `gh` and `op` biometric/keyring auth):
     - Unix/Linux: `DBUS_SESSION_BUS_ADDRESS`, `GNOME_KEYRING_CONTROL`, `SSH_AUTH_SOCK`, `DISPLAY`, `WAYLAND_DISPLAY`
     - macOS: `SSH_AUTH_SOCK`, `__CF_USER_TEXT_ENCODING`, `SECURITYSESSIONID`
2. **Scoped per-command allowlist (`extra_allowlist: &[&str]` on `CommandRun` / provider calls):**
   - `gh`: adds `GH_CONFIG_DIR` (never ambient `GH_TOKEN`/`GITHUB_TOKEN` or `GH_HOST` — users authenticate via `gh` keyring or explicit `secrets.toml` `env = "GH_TOKEN"`).
   - `op` / secret provider commands & `secrets.toml` `command` pointers: allow explicit `OP_SERVICE_ACCOUNT_TOKEN`, `OP_ACCOUNT`, `OP_CONFIG_DIR`, `OP_BIOMETRIC_UNLOCK_ENABLED`, `OP_CONNECT_HOST`, `OP_CONNECT_TOKEN` (only on provider/secret-command runs, never on unrelated plugins) plus each command's declared `[[commands]].env` secrets.
   - `mise`: never inherits ambient `MISE_*`; receives only baseline + explicit isolated `MISE_*` dirs in `own`.
   - `work`, `claude --version`, `agy --version`, `codex --version`: baseline + existing `own` (`AGY_CLI_DISABLE_AUTO_UPDATE`, `CODEX_HOME=/dev/null/codex`) only.
3. **Precedence order preserved:** `allowlist(parent)` → `declared` (resolved plugin command secrets) → `own` (caller-forced overrides). Ambient `AWS_*`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `NPM_TOKEN`, `SMITHAGENTS_*`, etc. never enter any utility subprocess.

---

## 3. Hardening Directory Trust, Symlinks & Ancestors (`commands.rs`, `mise.rs`)

### 3.1 Closing `dir_mode_ok` (`crates/plugin-host/src/commands.rs:1032-1035`)
Align `dir_mode_ok` strictly with `exe_mode_ok` (`commands.rs:1048-1057`):
```rust
fn dir_mode_ok(mode: u32, owner: u32, group: u32, me: u32, my_group: u32) -> bool {
    let plain = (owner == 0 || owner == me) && mode & 0o022 == 0;
    let private_group =
        me != 0 && owner == me && mode & 0o002 == 0 && group == my_group && my_group == me;
    plain || private_group
}
```
- Rejects both `0o775` on shared groups (`staff`, `admin`, `wheel`, `users`) and `0o755` owned by an unrelated non-root user.
- When a tool exists in a rejected `0o775` directory (e.g. legacy multi-user Homebrew `/opt/homebrew/bin`), emit an actionable diagnostic (`"found in a group-writable directory; tighten permissions with chmod g-w"`). `[my call]`

### 3.2 Full Symlink & Ancestor Validation (`commands.rs:1070-1091`, `mise.rs:488-516`)
- Add `trusted_ancestors(path: &Path, me: u32, my_group: u32) -> bool`:
  - Walks every prefix from `/` to `path` via `fs::symlink_metadata(p)`:
    - Symlink component: require `uid == 0 || uid == me` (symlinks have `0o777` on Linux so check owner) and verify its resolved target (bounded to 16 hops).
    - Directory component: `/` is allowed; root-owned sticky directories (`owner == 0 && mode & 0o1000 != 0`, e.g., `/tmp`, `/private/tmp`) are allowed *only* as ancestors when the child below is owned by `me`/`root`; every other directory must satisfy `dir_mode_ok`.
- `is_trusted_dir(dir)` requires `trusted_ancestors(dir)` AND `trusted_ancestors(&fs::canonicalize(dir)?)`.
- `is_trusted_executable(path)` checks `symlink_metadata(path)` owner if symlink, canonicalizes to `real`, verifies `is_trusted_dir(real.parent()?)`, and checks `symlink_metadata(&real)` is a regular file passing `exe_mode_ok`.
- Reuse this exact helper in `mise.rs::folder_is_trusted` / `check_dir`.

---

## 4. `mise.rs` & `commands.rs` Operational Hardening

### 4.1 `PublicOnly` SSRF Protection on `mise` Redirects (`mise.rs:577-590, 646-648`)
- Promote `http::PublicOnly` (`http.rs:333`) and `http::is_ip_host` (`http.rs:302`) to `pub(crate)`.
- In `MiseInstaller::download`: attach `.dns_resolver(Arc::new(crate::http::PublicOnly))` whenever `!self.allow_http` (production).
- In `follows(to, base, allow_http)` (`mise.rs:646-648`): for production (`!allow_http`), require `scheme == "https"`, `port_or_known_default() == Some(443)`, empty userinfo, DNS domain (`!is_ip_host`), and host matching GitHub release domains (`github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`, or `*.githubusercontent.com`). `[my call]`

### 4.2 Private SmithAgents `mise` Directories & Bounded Stderr Diagnostics
- Stop running `mise use --global` against the user's `~/.config/mise/config.toml` and `~/.local/share/mise`:
  - Create `<SMITHAGENTS_HOME>/mise/{data,config,cache,state}` with `0o700` permissions.
  - Pass `MISE_DATA_DIR`, `MISE_CONFIG_DIR`, `MISE_CACHE_DIR`, `MISE_STATE_DIR`, and `MISE_GLOBAL_CONFIG_FILE=<home>/mise/config/config.toml` via `own` in `mise_use` (`commands.rs:963-986`). (Keep `MISE_STATE_DIR=/dev/null/mise` strictly for `mise --version` proof runs in `mise.rs:958-963`.)
  - Add `mise_home: Option<PathBuf>` to `CommandFinder` so `<home>/mise/data/shims` is searched ahead of `~/.local/share/mise/shims` without ever touching the user's personal mise config.
- Capture a bounded stderr tail (`MAX_STDERR_BYTES = 8 * 1024`, draining stdout + stderr concurrently via `tokio::try_join!` to prevent pipe deadlock) during `mise_use`, sanitize control chars via `text::line`, and log at `tracing::warn!` on failure (while keeping regular `CommandFinder::run` errors free of stdout/stderr).

### 4.3 Non-Unix `Placed` Fix & Parameterized `TooMuchOutput { limit }`
- **`Placed` (`mise.rs:795-823`):** On `#[cfg(not(unix))]`, store `{ size: u64, sha256: [u8; 32] }` (from the verified download digest) instead of an empty struct, and verify both file length and streaming SHA-256 before `remove_file` on proof failure (`mise.rs:940-943`).
- **`TooMuchOutput { limit: u64 }` (`secrets.rs:424`, `commands.rs:245-251`):** Pass the actual limit from `read_bounded` and format `"the command printed more than {}"` (`64 KiB` / `256 KiB` / `5 MiB`), deleting the manual error-string rewrites in `crates/server/src/plugins/manager/{page.rs,actions/command.rs}`.

---

## 5. Server Subprocess Caps, $O(N)$ Aho-Corasick Masking & Panic Hygiene

### 5.1 Bounded Stdout & Line Reads (`crates/server/src/harness/run.rs`)
- Add `read_bounded_line<R: AsyncBufRead + Unpin>(reader, buf, max_bytes) -> io::Result<BoundedLine>` using `fill_buf()`/`consume()` scanning for `b'\n'` without unbounded buffering:
  - `MAX_STRUCTURED_STDOUT_BYTES = 8 * 1024 * 1024` (8 MiB) in `run_to_end()` (`L390-404`): on overflow, kill process group (`GroupKiller`), reap child, and return `Err(HarnessError::InvalidOutput("command stdout exceeded 8 MiB limit".into()))`.
  - `MAX_EVENT_LINE_BYTES = 16 * 1024 * 1024` (16 MiB) in `turn_events()` (`L228, 256`): on overflow, kill process group and emit `HarnessEvent::Failed`.
  - `MAX_STDERR_LINE_BYTES = 64 * 1024` (64 KiB) in `spawn_stderr_tail()` (`L111-112`): retain prefix up to cap, discard remainder until `\n`/EOF without allocating, and pass truncated line to `keep_line`.

### 5.2 $O(N)$ Secret Masking (`crates/server/src/secrets/mask.rs`)
Add `aho-corasick = "1.1.5"` (already in `Cargo.lock:137`) to `crates/server/Cargo.toml`:
- Compile `values_ac: AhoCorasick` over `self.values` (ordered `(Reverse(matched_len), name)`) with `MatchKind::LeftmostLongest` and `AhoCorasickKind::DFA`, preserving **100% identical tie-breaking** to `Masker::next()` in $O(N)$ time.
- Compile `log_marks_ac: AhoCorasick` over all `[NAME]` marks so `Masker::mask_for_log()` (`L202-212`) runs in a single $O(N)$ pass instead of $O(N \times |S|)$ `String::replace` allocations.
- Build a compact ~40-LOC safe-Rust prefix trie (`failure` links + `proper_prefix_depth` + `longest_name`) alongside `values_ac` so `TurnMasking::give_out(more: true)` (`L724-758`) advances `prefix_state` incrementally at $O(1)$ amortized per byte—eliminating quadratic rescanning of `self.held` while keeping byte-identical output across every streaming/cut-summary/multiline test (`mask.rs:876-1968`).
- Pre-index multiline secret lines in `read_tail()` (`L292-323`) for $O(\text{line\_len})$ lookup at `\n` boundaries.

### 5.3 Restoring `PANIC_MESSAGE_WITHHELD` in `crates/server/src/service.rs`
- Rewrite `service.rs:1456-1464` `panic_message` (and unify with Area 4's shared `panic_util`) to match `lifecycle.rs:184-200`:
  ```rust
  fn panic_message(payload: &(dyn Any + Send)) -> String {
      let detail = payload
          .downcast_ref::<&'static str>()
          .copied()
          .unwrap_or(crate::lifecycle::PANIC_MESSAGE_WITHHELD);
      format!("panic: {detail}")
  }
  ```
- Dynamic `String` panics (`panic!("{secret}")`) emit `"turn aborted: panic: (message withheld)"` in both persisted messages and logs; static `&'static str` literals remain preserved (and still pass through `masker` as defense in depth). Update `service.rs:4287-4352` to test both formatted-String withholding and static-literal preservation.

---

## 6. Testing & Verification Plan

1. **Env allowlist tests (`crates/plugin-host/tests/commands.rs`, `crates/server/tests/secret_providers.rs`):** Set ambient `AWS_SECRET_ACCESS_KEY` / `OPENAI_API_KEY` in parent env and assert `gh`, `work`, `mise`, `--version`, and provider commands never observe them, while `PATH`, `HOME`, `XDG_*`, declared secrets, and scoped `GH_CONFIG_DIR`/`OP_*` work.
2. **Trust & symlink tests (`crates/plugin-host/tests/commands.rs`):** Reject `0o775` shared-group directories, `0o755` other-user-owned directories, symlinks owned by another user, and symlinks pointing into writable target directories; allow root-owned sticky `/tmp` ancestors cleanly.
3. **`mise` hardening tests (`crates/plugin-host/tests/mise.rs`, `commands.rs`):** Verify redirect to `https://127.0.0.1/` or non-GitHub host is blocked in production mode; verify `mise use` writes strictly under `<home>/mise/` and never touches `$HOME/.config/mise`; verify `TooMuchOutput { limit }` formats exact `64 KiB`/`256 KiB`/`5 MiB`; verify non-Unix `Placed` rejects a swapped file with mismatched SHA-256.
4. **Harness & masker tests (`crates/server/src/harness/run.rs`, `secrets/mask.rs`, `service.rs`):**
   - Emit 10 MiB structured stdout and a 20 MiB newline-less line from a fake CLI; assert bounded RAM, process-group kill, and clean error.
   - All existing `mask.rs` tests pass identically, plus a benchmark/stress test feeding 64 secrets × 1 MiB streamed 1-byte-at-a-time completes in milliseconds.
   - `service.rs` test verifies formatted `String` panic containing a non-turn secret persists and logs `"turn aborted: panic: (message withheld)"`.

---

## 7. Owner Decisions to Check (`[my call]`)

1. **Strict `0o775` shared-group directory rejection (3.1):** Rejecting `0o775` `me:staff` / `me:admin` (including older multi-user macOS Homebrew installs) with a clear `chmod g-w` diagnostic so `dir_mode_ok` matches `exe_mode_ok`.
2. **`mise` redirect host allowlist (4.1):** Restricting production `mise` download redirects to `github.com` / `*.githubusercontent.com` on HTTPS:443 + `PublicOnly` DNS (vs allowing any public HTTPS:443 host under `PublicOnly` DNS).
3. **Private `mise` shims precedence (4.2):** Searching `<SMITHAGENTS_HOME>/mise/data/shims` ahead of user `~/.local/share/mise/shims` (so SmithAgents-installed versions are deterministic and never overwrite user global tool versions).
