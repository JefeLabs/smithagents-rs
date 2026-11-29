# The Secrets Service Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One service in the daemon reads `secrets.toml` when it changes, follows every pointer a plugin's secret has, remembers what it found for a short while, says the state of each secret in a sentence, and is shown and edited through four routes, without a value ever leaving the request or process it was given to.

**Architecture:** A new module, `crates/server/src/secrets/`, holds `SecretsService`: the only reader and writer of `<home>/secrets.toml`, the only place a pointer is followed, and the keeper of the two memories (values five minutes, failures 30 seconds) and of each secret's last state. It implements the plugin host's `SecretSource`, so `HostServices` and `PluginManager::start` keep their signatures; the trait gains `resolve`, which answers a value or a sentence, and the manager builds `needs_auth` from those sentences. `ConfiguredSecrets` and `CommandSecrets` are folded into the service. The plugin host keeps `Secret`, `SecretSource`, `StaticSecrets` and the running of commands, whose environment is now built one way, from one snapshot.

**Tech Stack:** Rust stable (edition 2021), tokio, axum 0.8, serde, `toml_edit` (the 0.25 already in `Cargo.lock`), thiserror, tracing.

**Spec:** `docs/superpowers/specs/2026-11-28-secrets-service-design.md`. Read it before any task: every name, state and sentence below comes from it. This is the first of its four plans ("Suggested split into plans", 1).

## Scope

In this plan: the module, the three pointer forms, reading the file on change and writing it, the states, the two memories, the one way a command's environment is built, the plugin manager wired to the service, the new sentences, the core wire types, `GET /v1/secrets`, `POST /v1/secrets/check`, `PUT` and `DELETE /v1/secrets/plugins/{plugin_id}/{key}`, the client calls, the `secrets_updated` event, the protocol number, and the Secrets section of `docs/plugins.md`.

Not in this plan, and nothing here may close them off: `[provides.secrets]`, its command binding, `[[commands]] env`, the `hosts` rule, the fake vault, resolving a provider's reference and renewing a plugin after a check (plan 2, `2026-11-28-secret-providers.md`); `[agent_env]`, its routes, resolving at a message, at an intent's start and before a polish pass, the harness's variables, masking and waking the queue (plan 3); the app's Secrets section (plan 4).

## Global Constraints

- **The anti-goal.** The daemon persists no credential and none is exposed to the UI. A secret is always a pointer: a variable's name, a command, or a reference a provider resolves. No value is written to disk, logged, put in an event, a route's answer, an error message or a `Debug` output. A value exists only as a `Secret`; its text is taken (`Secret::expose`) only in `crates/plugin-host/src/services.rs` (the request header), and in plan 2's and plan 3's environment builder and masking. Messages name a plugin, a key, a table, a line, a variable, a state and one of the fixed sentences below. Logs never hold text from `secrets.toml`: the only variable a log names is the daemon's own (`SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`) and the only key one a plugin declares; an `env` entry's variable, a provider entry's provider, and a table or a key of the file are the owner's text and may be a pasted token, so where the wire's sentence names them (it goes to the owner's app only) the log says `its entry's variable is not set`, `its entry's variable is not valid UTF-8` or `its entry's provider does not provide secrets`, and while the file cannot be used it gives the reason's class (`a table is not a plugin id`, `an entry has the wrong shape`, or the TOML reason with its line; the guide's Secrets section lists them). Neither ever names a value, a reference, a command's arguments, or anything a command printed.
- **The daemon's token** is never logged and never put in a URL.
- **Words.** The product is SmithAgents. The grouping is a Workspace, never a "Space". A plugin's command-line program is a **command**; a **tool** is an icon-rail entry. The owner's own command-line tools are never named: write "the owner's own command-line tools" or `acme-cli`. The reference provider in tests and docs is the made-up `fake-vault` ("Fake Vault").
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Paths in docs are `/path/to/...` (the design's `/opt/homebrew/bin/gh` may stay: it names no person).
- **Tests** never run a real `gh`, `claude`, `git` host, `ssh`, `mise`, `agent-browser` or provider, never use the network beyond loopback, never capture the screen, open a native dialog or launch the app. Every program a test runs is `sh`, a standard tool, or a script the test wrote into its own scratch directory, found by a `CommandFinder` that looks there only. No test reads the developer's real environment for a secret or depends on a variable being set on this machine; a variable a test sets has a name no other test uses. A test against the real daemon never asks for a check of everything (`{}`): a built-in GitHub plugin beside the daemon binary would run the machine's `gh`.
- **`unsafe_code` is forbidden.** Rust stable, edition 2021. No system software is installed. One new crate dependency: `toml_edit` in `smithagents-server`, the version already in `Cargo.lock` (0.25, through `proc-macro-crate`) with its default features (`display` brings `toml_writer`, also already in the lock), so nothing new is downloaded. Read its documentation in the Cargo registry folder before using it.
- **The file.** `<home>/secrets.toml`. One table per plugin id; each key one of three pointers: `{ env = "NAME" }`, `{ command = ["program", "arg", ...] }`, `{ provider = "<plugin id>", reference = "<text>" }`. `NAME` matches `^[A-Za-z_][A-Za-z0-9_]{0,127}$`. A reference is 1 to 1024 characters, holds no control character and does not begin with `-`. A command has at least one item, all strings, the first not empty. A file writable by group or others cannot be used. A missing file is no entries.
- **The order for a plugin's secret:** its entry in the file, which decides alone, also when it resolves to nothing; else the daemon's variable `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>` when it is set and not empty; else, for a built-in plugin, the declaration's `from_command`; else nothing (`not_set`). While the file cannot be used, every resolution fails with the file's sentence and nothing else is tried.
- **Memories** (tokio's clock): what a command or a provider answered is remembered per pointer, a value for five minutes, a failure for 30 seconds; two consumers of one pointer share one resolution, and while one runs the others wait for it. A variable is read at each use and never remembered. Everything is dropped when a changed file is read or the service writes it; a plugin's pointers when it is forgotten (enabled, given settings, synced by hand, refused by its service); a scope's pointers when it is checked.
- **States**, on the wire in snake case: `unchecked`, `ok`, `not_set`, `empty`, `signed_out`, `unavailable`, `failed`. Kept in memory only.
- **Sentences** (exact; `NAME`, `N`, `LABEL`, `HELP`, `ID`, `REASON`, `TABLE`, `KEY` are filled in):

  | When | State | Sentence |
  | --- | --- | --- |
  | nothing points anywhere | `not_set` | `nothing is configured for it` |
  | an `env` pointer's variable is unset or empty | `empty` | `the variable NAME is not set` |
  | a variable is not valid UTF-8 | `failed` | `the variable NAME is not valid UTF-8` |
  | a `command` pointer printed nothing | `empty` | `its command printed nothing` |
  | ... exited with status N / was ended by a signal | `failed` | `its command failed (exit status N)` / `its command failed (no exit status)` |
  | ... ran past 10 s | `failed` | `its command did not finish within 10 s` |
  | ... printed more than 64 KiB | `failed` | `its command printed more than 64 KiB` |
  | ... could not be started / its answer was lost | `failed` | `its command could not be started` / `its command's answer was lost` |
  | a plugin's `from_command` is not installed | `unavailable` | `needs LABEL (NAME): not installed` |
  | ... failed or printed nothing | `signed_out` | `LABEL is not signed in`, or `LABEL is not signed in. HELP` when the secret has `help` |
  | ... ran past 10 s / printed more than 64 KiB | `failed` | `LABEL did not answer within 10 s` / `LABEL printed more than 64 KiB` |
  | ... could not be started / its answer was lost | `failed` | `LABEL could not be started` / `LABEL's answer was lost` |
  | a `provider` pointer (until plan 2) | `unavailable` | `no plugin named ID provides secrets` |
  | the file cannot be used | `failed` | `secrets.toml cannot be used: REASON` |

  `REASON`, the file's: `it is writable by group or others`; `it cannot be read`; `it is not valid TOML (line N)` (or `it is not valid TOML` without a line); `[TABLE] is not a plugin id`; `NAME must be a table of secrets`; `TABLE.KEY must be { env = ... }, { command = [...] } or { provider = ..., reference = ... }`; `TABLE.KEY: a variable's name is a letter or _, then up to 127 letters, digits or _`; `TABLE.KEY: a reference is 1 to 1024 characters, holds no control character and does not begin with -`; `TABLE.KEY: a provider is named by its plugin id`.

  A plugin's `needs_auth` message: one `KEY: SENTENCE` per missing secret, joined by `; ` (`token: GitHub CLI is not signed in. Run: gh auth login`).
- **The wire.** Origins: `{"kind": "none"}`, `{"kind": "env", "name": ...}`, `{"kind": "command", "program": ..., "args": <count>}`, `{"kind": "provider", "provider": ..., "reference": ...}`, `{"kind": "daemon_variable", "name": ...}`, `{"kind": "plugin_command", "command": ..., "label": ...}`. A command's arguments are counted, never sent. The app sets only `{"kind": "env", "name": ...}` and `{"kind": "provider", "provider": ..., "reference": ...}`.
- **Routes**, all behind the token; errors `{"error": "<code>", "message": "<text>"}`: `GET /v1/secrets`; `POST /v1/secrets/check` (body `{}` or `{"plugin_id": "<id>"}`); `PUT /v1/secrets/plugins/{plugin_id}/{key}` (body: a pointer); `DELETE /v1/secrets/plugins/{plugin_id}/{key}`. `DELETE` joins the CORS methods.

  | Status | Code | Message |
  | --- | --- | --- |
  | 400 | `bad_request` | PUT: `the body must be {"kind": "env", "name": ...} or {"kind": "provider", "provider": ..., "reference": ...}`; check: `the body must be {} or {"plugin_id": "<id>"}` (fixed: a parser's message can quote a value) |
  | 400 | `invalid_pointer` | `A command pointer is written in secrets.toml on the daemon's machine.` / `A variable's name is a letter or _, then up to 127 letters, digits or _.` / `A reference is 1 to 1024 characters, holds no control character and does not begin with -.` / `A provider is named by its plugin id.` |
  | 400 | `unknown_provider` | `no plugin by that name provides secrets` (fixed: the id is the client's own text; a provider pointer in the file still resolves to `no plugin named ID provides secrets`, `unavailable`) |
  | 404 | `plugin_not_found` | `no such plugin` |
  | 404 | `secret_not_declared` | `the plugin declares no secret with that key` |
  | 409 | `secrets_file_unusable` | the file's sentence |
  | 500 | `io_error` | `secrets.toml could not be written.` |
- **The event:** `{"type": "secrets_updated", "data": {}}`, sent when the service writes the file, when a changed file is read (not the first read), and when a secret's state or sentence changes.
- **`smithagents_core::PROTOCOL`:** the number on `main` plus one, which the coordinator sets again after the rebase (Task 7).
- **The new file's first line:** `# Where SmithAgents finds secrets. Pointers only: never put a value here.`
- **The full check**, as the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. `GATE BUSY` (exit 75): run the same command again. Known flakes (the `smithagents-plugin-protocol` lib tests aborting in `stabby`, wall-clock tests in `crates/server/tests/claude_harness.rs`, `a_command_sees_no_smithagents_variable`): run the whole gate again and record both verdicts; three unclean runs in a row, stop and report BLOCKED.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the session's co-author trailer. Never push, merge, amend, force, `git reset --hard` or bare `git stash`. Work only in `.worktrees/secrets-service` on `feat/secrets-service`.

## Decisions made while planning

1. **The manager keeps `Arc<dyn SecretSource>`.** The trait gains `resolve(plugin, key) -> Result<Secret, Unresolved>` with a default built on `get` (no value: `nothing is configured for it`; an error: `it could not be resolved`, the error logged). The service overrides it with its own sentences; `is_explicit` goes. Why: the fixtures of eight test files start the manager with `StaticSecrets` or a source of their own, and the manager needs only a value or a sentence. If wrong: `PluginManager::start` takes the service type instead, and those fixtures build one.
2. **`[agent_env]` is wholly plan 3's.** Here a file with `[agent_env]` cannot be used (`[agent_env] is not a plugin id`), the overview has no `agent_env` member and a check takes no `agent_env`. Plan 3 adds all three. Plan 1 merges into `main` on its own with protocol 5 (decided after the whole-branch review): plan 2 changes nothing a peer relies on and keeps that number; plan 3 adds a required member to the overview and to the check request, so its Task 1 takes the number on `main` plus one, which the coordinator sets again after the rebase. Cost if wrong: none outside this part.
3. **Variables are read at each use and never remembered** ("read when the secret is used"); only what a command or a provider answers is remembered. Today every value was cached; the daemon's own environment does not change while it runs.
4. **A memory's key** is the pointer itself: a command's whole argument list; a plugin's `from_command` with its command, arguments, label and help (two plugins with the same command and words share one run); a provider and reference (plan 2). Dropping a key removes its slot, so a resolution in flight stores its answer nowhere.
5. **A plugin's own command's sentences** (not in the design): see the table. Not installed is `unavailable`, in the voice of `needs_setup`; failing or printing nothing is today's `signed_out` sentence.
6. **A changed file** is one whose modification time, size or (Unix) inode or permission bits differ from the last read, so a file replaced by rename is seen even with the same size and time, and a `chmod 600` that makes it usable counts at once. An edit in place within the clock's resolution, keeping the size, is not seen.
7. **While the file cannot be used**, a secret's origin is shown as if the file had no entries, its resolution fails with the file's sentence, and `unused` is empty.
8. **Writes.** Read again under a lock, one entry changed with `toml_edit`, the whole file written to a new file of mode 0600 in the target's directory and renamed over it. A link is followed: its target is replaced. Removing the last key of a table removes the table. Removing an entry that is not there writes nothing. A file that did not exist starts with the comment line and a blank line.
9. **The routes' bodies** are refused with fixed sentences, never with the JSON parser's own message, which quotes a string it did not expect.
10. **An `env` pointer's name** must now match the variable-name rule; a file today's daemon reads with an odd name (`{ env = "my-var" }`) cannot be used, with its sentence. A hand edit fixes it.
11. **The routes are documented inside the Secrets section** of `docs/plugins.md`, not in its API table: the rest of the guide is not this part's.
12. **The process-level proof** that no value reaches the daemon's log is a client test against the real daemon (Task 8); the in-process proof is Task 7's.
13. **Reading the file** uses `std::fs` under a short lock, never held across an `.await`: it is one small file, as the daemon read it at start before.
14. **`SecretsService::new` takes the `LoadedPlugin` list**, keeping the first plugin of an id, as the manager does.
15. **A plugin's own command that is not installed is not remembered**: the next use looks for it again (decided in Task 4's review). Why: nothing ran and nothing answered, looking it up costs two `metadata` calls per search directory and logs nothing, and remembering it would hide an install for 30 seconds, since an install drops nothing. If wrong (the lookups prove costly): the `ran` flag in `secrets/resolve.rs` remembers it too, and an install must then drop the plugin's pointers.

## Review Focus

1. **A `secrets.toml` with a mistake, or writable by group or others.** Every resolution fails with the file's sentence; a plugin with a `from_command` or a set daemon variable does not fall back to it; fixing the file is enough, with no restart. (Task 5)
2. **A value where a person can read it:** a route's answer (a 400 included), an event, a log line, `secrets.toml` after an edit, the database, a `Debug` print of a pointer whose command has a pasted token as an argument, a sentence made from a failing command's output. (Tasks 2, 3, 4, 7, 8)
3. **The app's edit damaging the owner's file:** comments or other entries lost, the mode left wider than 0600, a link replaced by a plain file, a file that cannot be used written over. (Tasks 3, 7)
4. **An entry changed by hand while the daemon runs:** the old remembered value used after the change, or a change made by replacing the file missed. (Tasks 3, 5)
5. **A signed-out command run over and over, or twice at once:** two consumers of one pointer asked at once run it once; a failure is remembered 30 seconds; a check or a forget runs it again at once. (Tasks 4, 5)

---

### Task 1: The wire types and the event

**Files:**
- Create: `crates/core/src/secrets.rs`
- Modify: `crates/core/src/lib.rs` (`pub mod secrets;`), `crates/core/src/event.rs` (`SecretsUpdated`, `TYPES`, its fixture), `crates/app/src/model.rs` (`apply_event`: the new kind changes nothing the shell draws)
- Test: `crates/core/src/secrets.rs`, `crates/core/src/event.rs`

**Interfaces:**
- Produces (all `Debug, Clone, PartialEq, Serialize, Deserialize`; enums `rename_all = "snake_case"`):
  ```rust
  // smithagents_core::secrets
  pub enum SecretState { Unchecked, Ok, NotSet, Empty, SignedOut, Unavailable, Failed }   // + Copy, Eq
  impl SecretState { pub fn name(self) -> &'static str }        // "unchecked", "ok", ...

  #[serde(tag = "kind")]
  pub enum SecretOrigin {
      None,
      Env { name: String },
      Command { program: String, args: usize },
      Provider { provider: String, reference: String },
      DaemonVariable { name: String },
      PluginCommand { command: String, label: String },
  }

  /// A pointer the app may set.
  #[serde(tag = "kind", deny_unknown_fields)]
  pub enum PointerInput { Env { name: String }, Provider { provider: String, reference: String } }

  pub enum FileState { Ok, Missing, Unusable }
  pub struct FileStatus { pub state: FileState, pub message: Option<String> }
  pub struct ProviderInfo { pub plugin_id: String, pub name: String, pub usable: bool,
                            pub message: Option<String>, pub reference_label: String,
                            pub reference_example: Option<String> }
  pub struct SecretStatus { pub key: String, pub label: String, pub help: Option<String>,
                            pub origin: SecretOrigin, pub state: SecretState,
                            pub message: Option<String>, pub checked_at: Option<DateTime<Utc>> }
  pub struct PluginSecrets { pub plugin_id: String, pub name: String, pub secrets: Vec<SecretStatus> }
  pub struct UnusedEntry { pub table: String, pub key: String }
  pub struct SecretsOverview { pub file: FileStatus, pub providers: Vec<ProviderInfo>,
                               pub plugins: Vec<PluginSecrets>, pub unused: Vec<UnusedEntry> }
  #[serde(deny_unknown_fields)]
  pub struct CheckRequest { #[serde(default, skip_serializing_if = "Option::is_none")] pub plugin_id: Option<String> }

  // smithagents_core::event
  EventKind::SecretsUpdated {}          // {"type": "secrets_updated", "data": {}}
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/core/src/secrets.rs
  const OVERVIEW_JSON: &str = r#"{"file":{"state":"ok","message":null},"providers":[{"plugin_id":"fake-vault","name":"Fake Vault","usable":true,"message":null,"reference_label":"Path","reference_example":"team/github-token"}],"plugins":[{"plugin_id":"github","name":"GitHub","secrets":[{"key":"token","label":"GitHub sign-in","help":"Run: gh auth login","origin":{"kind":"plugin_command","command":"gh","label":"GitHub CLI"},"state":"ok","message":null,"checked_at":"2026-11-28T10:15:00Z"}]}],"unused":[{"table":"gihub","key":"token"}]}"#;

  #[test]
  fn the_overview_has_its_pinned_json_and_round_trips() {
      assert_eq!(serde_json::to_string(&overview()).unwrap(), OVERVIEW_JSON);
      assert_eq!(serde_json::from_str::<SecretsOverview>(OVERVIEW_JSON).unwrap(), overview());
  }

  #[test]
  fn every_origin_and_state_is_spelled_as_the_design_says() {
      for (origin, json) in [
          (SecretOrigin::None, r#"{"kind":"none"}"#),
          (env("WORK_NPM_TOKEN"), r#"{"kind":"env","name":"WORK_NPM_TOKEN"}"#),
          (command("/opt/homebrew/bin/gh", 2), r#"{"kind":"command","program":"/opt/homebrew/bin/gh","args":2}"#),
          (provider("fake-vault", "team/jira-token"), r#"{"kind":"provider","provider":"fake-vault","reference":"team/jira-token"}"#),
          (daemon_variable("SMITHAGENTS_SECRET_GITHUB__TOKEN"), r#"{"kind":"daemon_variable","name":"SMITHAGENTS_SECRET_GITHUB__TOKEN"}"#),
          (plugin_command("gh", "GitHub CLI"), r#"{"kind":"plugin_command","command":"gh","label":"GitHub CLI"}"#),
      ] {
          assert_eq!(serde_json::to_string(&origin).unwrap(), json);
      }
      let states = [Unchecked, Ok, NotSet, Empty, SignedOut, Unavailable, Failed];
      let names = ["unchecked", "ok", "not_set", "empty", "signed_out", "unavailable", "failed"];
      for (state, name) in states.into_iter().zip(names) {
          assert_eq!(serde_json::to_value(state).unwrap(), json!(name));
          assert_eq!(state.name(), name);
      }
  }

  #[test]
  fn the_app_sets_a_variable_or_a_provider_and_never_a_command() {
      let read = |t: &str| serde_json::from_str::<PointerInput>(t);
      assert_eq!(read(r#"{"kind":"env","name":"X"}"#).unwrap(), PointerInput::Env { name: "X".into() });
      assert!(matches!(read(r#"{"kind":"provider","provider":"fake-vault","reference":"a/b"}"#), Ok(PointerInput::Provider { .. })));
      assert!(read(r#"{"kind":"command","program":"sh","args":0}"#).is_err());
      assert!(read(r#"{"kind":"env","name":"X","value":"v"}"#).is_err());
      assert!(serde_json::from_str::<CheckRequest>(r#"{"agent_env":true}"#).is_err());
      assert_eq!(serde_json::from_str::<CheckRequest>("{}").unwrap().plugin_id, None);
  }
  ```

  In `crates/core/src/event.rs`, `every_kind()` gains
  `(EventKind::SecretsUpdated {}, r#"{"type":"secrets_updated","data":{}}"#.into())`; the two existing tests then cover it.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core secrets 2>&1 | head -30`. Expected: `unresolved import` / `cannot find type SecretsOverview`.

- [ ] **Step 3: Write the types** as under Interfaces, with a doc line on each type saying what it is in the design's words. `EventKind::TYPES` grows by one; `type_name` gains the arm. In `crates/app/src/model.rs`, `EventKind::SecretsUpdated {}` joins the arm that returns `false`.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-core`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(core): the wire types of the secrets service and its event`.

---

### Task 2: The plugin host: one way to build a command's environment, a secret's command, and `resolve`

**Files:**
- Modify: `crates/plugin-host/src/secrets.rs` (`set_command_env`, `secret_from_argv`, `Unresolved`, `SecretSource::resolve`), `crates/plugin-host/src/commands.rs` (`CommandFinder::secret`; `run` passes its variables through `set_command_env`), `crates/plugin-host/src/lib.rs` (exports)
- Test: `crates/plugin-host/tests/commands.rs`, `crates/plugin-host/tests/secrets.rs`

**Interfaces:**
- Produces:
  ```rust
  /// Clears `cmd`'s environment, then sets every variable of one snapshot of the
  /// daemon's environment (`std::env::vars_os()`, read once) whose name does not
  /// start with `SMITHAGENTS_`, then each of `own` (what the daemon's code sets for
  /// this command, which wins; a `SMITHAGENTS_*` name in it is left out).
  pub(crate) fn set_command_env(cmd: &mut tokio::process::Command, own: &[(&str, &str)]);

  /// A `secrets.toml` command pointer: `argv[0]` (a path, or a name the system
  /// looks up) with the rest as its arguments, run as every command is, for at
  /// most 10 s, from the daemon's working directory as today. The first line it
  /// printed, trimmed, as a secret; `None` when it printed nothing. An empty
  /// `argv` is `NotStarted`.
  pub async fn secret_from_argv(argv: &[String]) -> Result<Option<Secret>, CommandRunError>;

  impl CommandFinder {
      /// `<name> <args>` found as `find` finds it (`NotFound` otherwise) and run
      /// from `/` for at most 10 s: its first line, trimmed, as a secret.
      pub async fn secret(&self, name: &str, args: &[String]) -> Result<Option<Secret>, CommandRunError>;
  }

  /// Why a secret has no value: one sentence for a person, naming no value and
  /// quoting nothing a command printed.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Unresolved(pub String);
  pub const NOTHING_CONFIGURED: &str = "nothing is configured for it";
  pub const NOT_RESOLVED: &str = "it could not be resolved";

  #[async_trait]
  pub trait SecretSource: Send + Sync {
      async fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Secret>, SecretError>;
      /// The value, or why there is none. By default from `get`: no value is
      /// `NOTHING_CONFIGURED`; an error is logged (plugin, key and the error) and
      /// is `NOT_RESOLVED`.
      async fn resolve(&self, plugin: &PluginId, key: &str) -> Result<Secret, Unresolved>;
      fn is_explicit(&self, ..) -> bool;   // unchanged here; removed in Task 6
      fn forget(&self, plugin: &PluginId);  // unchanged
  }
  ```
- A failure of the two new functions maps as `CommandFinder::run` maps it today (`Spawn` is `NotStarted` with the error's kind logged and no path, `Lost` is `OutputLost`, and so on). `secret_from_argv` logs no program name: an argument may be a pasted token, and the program is file text.

- [ ] **Step 1: Write the failing tests** (in `crates/plugin-host/tests/commands.rs`, `#![cfg(unix)]` already)

  ```rust
  // Review Focus 2; the design's "while another thread sets one".
  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_command_never_sees_a_smithagents_variable_while_another_thread_sets_one() {
      let stop = Arc::new(AtomicBool::new(false));
      let setter = {
          let stop = Arc::clone(&stop);
          std::thread::spawn(move || {
              while !stop.load(Ordering::Relaxed) {
                  std::env::set_var("SMITHAGENTS_SECRET_RACE_A1__TOKEN", "race-5ecret");
                  std::env::set_var("SMITHAGENTS_TEST_RACE_A1", "race-5ecret");
                  std::env::remove_var("SMITHAGENTS_SECRET_RACE_A1__TOKEN");
                  std::env::remove_var("SMITHAGENTS_TEST_RACE_A1");
              }
          })
      };
      let (commands, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      let dump = work.path().join("env.txt");
      script(commands.path(), "dump", &format!("env > '{}'; echo dumped", dump.display()));
      let argv = vec!["/bin/sh".to_string(), "-c".into(), format!("env > '{}'; echo dumped", dump.display())];
      for round in 0..30 {
          let given = [("GIVEN_A1", "yes"), ("SMITHAGENTS_GIVEN_A1", "race-5ecret")];
          finder(&commands).run("dump", run_in(&[], work.path(), &given)).await.unwrap();
          assert_clean(&dump, round, true);
          assert_eq!(secret_from_argv(&argv).await.unwrap().map(|s| s.expose().to_owned()).as_deref(), Some("dumped"));
          assert_clean(&dump, round, false);
          assert!(finder(&commands).secret("dump", &[]).await.unwrap().is_some());
          assert_clean(&dump, round, false);
      }
      stop.store(true, Ordering::Relaxed);
      setter.join().unwrap();
  }
  // assert_clean(path, round, given): the dump has PATH and HOME, no name that starts
  // with SMITHAGENTS_, no "race-5ecret", and GIVEN_A1=yes exactly when `given`.

  #[tokio::test]
  async fn a_secret_command_gives_its_first_line_and_errors_carry_no_output() {
      let dir = TempDir::new().unwrap();
      let sh = |body: &str| vec!["/bin/sh".to_string(), "-c".into(), body.to_string()];
      let line = |r: Result<Option<Secret>, CommandRunError>| r.map(|s| s.map(|s| s.expose().to_owned()));
      assert_eq!(line(secret_from_argv(&sh("printf '  cmd-5ecret  \\nsecond\\n'")).await), Ok(Some("cmd-5ecret".into())));
      assert_eq!(line(secret_from_argv(&sh("exit 0")).await), Ok(None));
      assert_eq!(line(secret_from_argv(&sh("echo out-5ecret; echo err-5ecret >&2; exit 3")).await), Err(CommandRunError::Failed { status: Some(3) }));
      assert_eq!(line(secret_from_argv(&sh("head -c 70000 /dev/zero | tr '\\0' x")).await), Err(CommandRunError::TooMuchOutput));
      assert_eq!(line(secret_from_argv(&["/nonexistent/smithagents-no-such-program".into()]).await), Err(CommandRunError::NotStarted));
      assert_eq!(line(secret_from_argv(&[]).await), Err(CommandRunError::NotStarted));
      // Without a shell, `$HOME;` reaches the program as it is.
      assert_eq!(line(secret_from_argv(&["echo".into(), "$HOME;".into(), "x".into()]).await), Ok(Some("$HOME; x".into())));
      script(dir.path(), "gh", "echo gh-5ecret");
      assert!(finder(&dir).secret("gh", &["auth".into(), "token".into()]).await.unwrap().is_some());
      assert_eq!(finder(&dir).secret("absent", &[]).await.unwrap_err(), CommandRunError::NotFound);
      let secret = finder(&dir).secret("gh", &[]).await.unwrap().unwrap();
      assert_eq!(format!("{secret:?}"), "Secret(..)");
  }

  // crates/plugin-host/tests/secrets.rs
  #[tokio::test]
  async fn a_source_s_resolve_says_why_there_is_no_value() {
      let fixed = StaticSecrets(HashMap::from([(("p-plug".into(), "token".into()), "v".into())]));
      assert_eq!(fixed.resolve(&id("p-plug"), "token").await.unwrap().expose(), "v");
      assert_eq!(fixed.resolve(&id("p-plug"), "other").await.unwrap_err(), Unresolved(NOTHING_CONFIGURED.into()));
      // A source whose `get` fails (this file's own `Broken`, answering
      // `SecretError::NotUnicode { name: "SOMETHING" }`): its error is logged, never the sentence.
      let err = Broken.resolve(&id("p-plug"), "token").await.unwrap_err();
      assert_eq!(err, Unresolved(NOT_RESOLVED.into()));
      assert!(!err.0.contains("SOMETHING"));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test commands a_secret_command 2>&1 | head -20`. Expected: `cannot find function secret_from_argv`.

- [ ] **Step 3: Build every command's environment one way.** Start from `run_command` as it is on `main` when this task runs: a fix on its own branch (`fix/known-flakes`) rebuilds a command's environment from one snapshot and will be on `main` first. If `run_command` already clears the environment and sets each variable from one snapshot, keep that code as `set_command_env`'s body and do not undo it; otherwise write it so. Never remove names from the live environment. `run_command` takes `own: &[(&str, &str)]` and calls `set_command_env`; `CommandFinder::run` passes `run.env` there instead of filtering it itself; `check` and `install` pass `&[]`.

- [ ] **Step 4: Write `secret_from_argv`, `CommandFinder::secret`, `Unresolved` and `resolve`** as under Interfaces, sharing one mapping from `RunError` to `CommandRunError` with `run`.

- [ ] **Step 5: Run them** — `cargo test -p smithagents-plugin-host`. Expected: PASS.

- [ ] **Step 6: Run the full check**, then commit — `feat(plugin-host): one way to build a command's environment, and a secret's command`.

---

### Task 3: `secrets.toml`: pointers, reading on change, writing

**Files:**
- Create: `crates/server/src/secrets/mod.rs` (the module's doc and `mod pointer; mod file;` only, for now), `crates/server/src/secrets/pointer.rs`, `crates/server/src/secrets/file.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod secrets;`), `crates/server/src/paths.rs` (`secrets_path`), `Cargo.toml` (`toml_edit` in `[workspace.dependencies]`, with a comment that it is already in the lock through `proc-macro-crate`), `crates/server/Cargo.toml` (`toml_edit.workspace = true`)
- Test: unit tests in `pointer.rs` and `file.rs`

**Interfaces:**
- Produces (crate-private):
  ```rust
  // paths
  impl Paths { pub fn secrets_path(&self) -> PathBuf }      // <home>/secrets.toml

  // secrets::pointer
  #[derive(Clone, PartialEq, Eq, Hash)]
  pub(crate) enum Pointer { Env(String), Command(Vec<String>), Provider { provider: PluginId, reference: String } }
  /// Names and counts only: `Env("NAME")`, `Command { program: "/opt/homebrew/bin/gh", args: 2 }`,
  /// `Provider { provider: "fake-vault", reference: "team/x" }`. Never a command's arguments.
  impl fmt::Debug for Pointer
  impl Pointer {
      pub(crate) fn origin(&self) -> SecretOrigin;
      /// The pointer the app asked for, or the route's `invalid_pointer` sentence.
      pub(crate) fn from_input(input: &PointerInput) -> Result<Pointer, &'static str>;
  }
  pub(crate) fn is_variable_name(name: &str) -> bool;   // ^[A-Za-z_][A-Za-z0-9_]{0,127}$
  pub(crate) fn is_reference(text: &str) -> bool;       // 1..=1024 chars, no control char, not starting with '-'
  pub(crate) const COMMAND_BY_HAND: &str;   // "A command pointer is written in secrets.toml on the daemon's machine."
  pub(crate) const BAD_VARIABLE_NAME: &str; // the route sentences of Global Constraints
  pub(crate) const BAD_REFERENCE: &str;
  pub(crate) const BAD_PROVIDER: &str;

  // secrets::file
  pub(crate) type Entries = BTreeMap<(String, String), Pointer>;   // (table, key)
  pub(crate) enum FileRead { Missing, Read(Entries), Unusable(String) }  // the whole sentence
  pub(crate) struct SecretsFile { /* path, stamp of the last read, FileRead */ }
  impl SecretsFile {
      pub(crate) fn new(path: PathBuf) -> SecretsFile;    // reads nothing
      /// Reads the file again when its stamp (modification time, size, Unix inode
      /// and permission bits; none when it is missing) differs from the last read. True when it read
      /// a changed file, false on the first read and when nothing changed.
      pub(crate) fn refresh(&mut self) -> bool;
      pub(crate) fn current(&self) -> &FileRead;
      pub(crate) fn status(&self) -> FileStatus;
  }
  /// The entries, or the file's REASON (without "secrets.toml cannot be used: ").
  pub(crate) fn parse(text: &str) -> Result<Entries, String>;
  pub(crate) const HEADER: &str = "# Where SmithAgents finds secrets. Pointers only: never put a value here.";
  pub(crate) enum Edit<'a> { Set { table: &'a str, key: &'a str, pointer: &'a Pointer },
                             Remove { table: &'a str, key: &'a str } }
  pub(crate) enum WriteError { Unusable(String), Io(std::io::Error) }
  /// Reads the file again (refusing one that cannot be used, with its sentence),
  /// applies `edit`, and replaces the file atomically with mode 0600 through any
  /// link. False when there was nothing to change (removing what is not there).
  pub(crate) fn write_entry(path: &Path, edit: Edit<'_>) -> Result<bool, WriteError>;
  ```
- Reading checks the mode on the open handle, as `read_private` does today, and takes the stamp from the same handle. Parsing uses `toml_edit`; a syntax error's line comes from the error's span. Writing parses the text just read into a `toml_edit::DocumentMut`, so comments and layout outside the edited entry are kept; a pointer is written as an inline table (`{ env = "NAME" }`, `{ provider = "fake-vault", reference = "team/x" }`, `{ command = [...] }`); a new table is a standard `[table]`. The new file is created with mode 0600 (`create_new`) in the directory of the target (the link's target, when `secrets.toml` is a link), written, synced and renamed over the target.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // file.rs
  #[test]
  fn the_three_pointer_forms_are_read() {
      let entries = parse("[github]\ntoken = { command = [\"/opt/homebrew/bin/gh\", \"auth\", \"token\"] }\n\
                           [fake-vault]\nconfig = { env = \"FAKE_VAULT_CONFIG\" }\n\
                           [jira]\ntoken = { provider = \"fake-vault\", reference = \"team/jira-token\" }\n").unwrap();
      assert_eq!(entries[&k("github", "token")], Pointer::Command(argv(&["/opt/homebrew/bin/gh", "auth", "token"])));
      assert_eq!(entries[&k("fake-vault", "config")], Pointer::Env("FAKE_VAULT_CONFIG".into()));
      assert_eq!(entries[&k("jira", "token")], Pointer::Provider { provider: "fake-vault".parse().unwrap(), reference: "team/jira-token".into() });
  }

  #[test]
  fn each_mistake_has_its_sentence_and_quotes_no_value() {
      for (text, reason) in [
          ("[gh]\n\ntoken = \"literal-5ecret\n", "it is not valid TOML (line 3)"),
          ("[Not_An_Id]\ntoken = { env = \"X\" }\n", "[Not_An_Id] is not a plugin id"),
          ("[agent_env]\nGH_TOKEN = { env = \"X\" }\n", "[agent_env] is not a plugin id"),
          ("lit-plug = \"literal-5ecret\"\n", "lit-plug must be a table of secrets"),
          ("[lit-plug]\ntoken = \"literal-5ecret\"\n", SHAPE_LIT_TOKEN),
          ("[lit-plug]\ntoken = { value = \"literal-5ecret\" }\n", SHAPE_LIT_TOKEN),
          ("[lit-plug]\ntoken = { env = \"literal-5ecret\", command = [\"x\"] }\n", SHAPE_LIT_TOKEN),
          ("[lit-plug]\ntoken = { command = [] }\n", SHAPE_LIT_TOKEN),
          ("[lit-plug]\ntoken = { command = [\"\"] }\n", SHAPE_LIT_TOKEN),
          ("[lit-plug]\ntoken = { command = [\"prog\", 3] }\n", SHAPE_LIT_TOKEN),
          ("[lit-plug]\ntoken = { env = \"literal-5ecret\" }\n", "lit-plug.token: a variable's name is a letter or _, then up to 127 letters, digits or _"),
          ("[lit-plug]\ntoken = { provider = \"fake-vault\", reference = \"-literal-5ecret\" }\n", "lit-plug.token: a reference is 1 to 1024 characters, holds no control character and does not begin with -"),
          ("[lit-plug]\ntoken = { provider = \"Literal-5ecret\", reference = \"a\" }\n", "lit-plug.token: a provider is named by its plugin id"),
      ] {
          let err = parse(text).unwrap_err();
          assert_eq!(err, reason, "{text:?}");
          assert!(!err.contains("literal-5ecret") && !err.contains("Literal-5ecret"), "{err}");
      }
  }
  // SHAPE_LIT_TOKEN = "lit-plug.token must be { env = ... }, { command = [...] } or { provider = ..., reference = ... }"

  #[cfg(unix)]
  #[test]
  fn a_file_others_can_write_cannot_be_used_and_a_missing_one_is_empty() {
      // modes 0o666, 0o646, 0o620: status() == FileStatus { state: Unusable,
      //   message: Some("secrets.toml cannot be used: it is writable by group or others") }
      // no file: refresh() is false, current() is Missing, status().state == Missing
  }

  #[cfg(unix)]
  #[test]
  fn a_change_is_read_once_and_a_replacement_is_seen() {
      // write a file; refresh() == false (the first read); refresh() == false (unchanged)
      // rewrite it with another entry: refresh() == true and current() holds the new entry
      // write a new file of the same size, give it the old file's modification time
      // (File::set_modified), rename it over: refresh() == true
      // chmod 0o666: refresh() == true and it cannot be used; chmod 0o600: refresh() == true, read again
      // delete it: refresh() == true and current() is Missing
  }

  #[cfg(unix)]
  #[test]
  fn an_edit_keeps_comments_and_other_entries_and_leaves_mode_0600() {
      let text = "# mine\n[github]   # the CLI\ntoken = { command = [\"gh\", \"auth\", \"token\"] }\n\n[other-plug]\nkey = { env = \"OTHER\" }  # keep\n";
      // file written with mode 0o600, then:
      write_entry(&path, Edit::Set { table: "other-plug", key: "new-key", pointer: &Pointer::Env("NEW_ONE".into()) }).unwrap();
      let after = fs::read_to_string(&path).unwrap();
      for kept in ["# mine", "# the CLI", "token = { command = [\"gh\", \"auth\", \"token\"] }", "key = { env = \"OTHER\" }  # keep"] {
          assert!(after.contains(kept), "{kept:?} lost:\n{after}");
      }
      assert!(after.contains("new-key = { env = \"NEW_ONE\" }"), "{after}");
      assert_eq!(mode(&path), 0o600);
      // removing other-plug.key and other-plug.new-key removes the [other-plug] table;
      // removing an entry that is not there returns Ok(false) and leaves the bytes as they were
  }

  #[cfg(unix)]
  #[test]
  fn a_new_file_starts_with_its_comment_and_a_link_is_followed() {
      // no file: Set github.token = Env("GH") creates it: first line HEADER, mode 0o600
      // secrets.toml a link to elsewhere/real.toml (mode 0o600): after a Set, secrets.toml
      // is still a link (symlink_metadata().file_type().is_symlink()) and real.toml holds the entry
  }

  #[cfg(unix)]
  #[test]
  fn a_file_that_cannot_be_used_is_never_written() {
      // mode 0o644 is fine; mode 0o664 file: write_entry -> Err(WriteError::Unusable(
      //   "secrets.toml cannot be used: it is writable by group or others")), bytes unchanged
      // "[gh]\n\ntoken = \"oops\n": Err(Unusable(".. it is not valid TOML (line 3)")), bytes unchanged
  }

  // pointer.rs
  #[test]
  fn a_pointer_prints_names_and_counts_only() {
      let p = Pointer::Command(argv(&["/opt/homebrew/bin/gh", "--token", "pasted-5ecret"]));
      assert_eq!(format!("{p:?}"), r#"Command { program: "/opt/homebrew/bin/gh", args: 2 }"#);
      assert!(!format!("{p:#?}").contains("5ecret"));
      assert_eq!(p.origin(), SecretOrigin::Command { program: "/opt/homebrew/bin/gh".into(), args: 2 });
  }

  #[test]
  fn the_app_s_pointer_is_checked_with_the_route_s_sentences() {
      assert_eq!(Pointer::from_input(&env_input("GH_TOKEN")), Ok(Pointer::Env("GH_TOKEN".into())));
      for bad in ["", "1X", "A-B", "É", &"A".repeat(129)] {
          assert_eq!(Pointer::from_input(&env_input(bad)), Err(BAD_VARIABLE_NAME));
      }
      assert!(Pointer::from_input(&env_input(&"A".repeat(128))).is_ok());
      for bad in ["", "-x", "a\nb", "a\u{7}b", &"r".repeat(1025)] {
          assert_eq!(Pointer::from_input(&provider_input("fake-vault", bad)), Err(BAD_REFERENCE));
      }
      assert_eq!(Pointer::from_input(&provider_input("Fake_Vault", "a")), Err(BAD_PROVIDER));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib secrets:: 2>&1 | head -30`. Expected: `file not found for module` / unresolved names.

- [ ] **Step 3: Write `pointer.rs`, then `file.rs`**, as under Interfaces. A key's name in a plugin table is not checked (an undeclared one is listed as unused later). `[agent_env]` is not special here (Decision 2).

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --lib secrets::`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): secrets.toml read on change and written atomically, with three pointer forms`.

---

### Task 4: Following a pointer, and the two memories

**Files:**
- Create: `crates/server/src/secrets/resolve.rs`
- Modify: `crates/server/src/secrets/mod.rs` (`mod resolve;`)
- Test: unit tests in `resolve.rs` (`#[cfg(unix)]` where they run `sh`)

**Interfaces:**
- Consumes: Task 2's `secret_from_argv`, `CommandFinder::secret`, `CommandRunError`; Task 3's `Pointer`.
- Produces (crate-private):
  ```rust
  /// What a secret's value comes from. `Debug` names and counts only, as `Pointer`'s.
  #[derive(Clone, PartialEq, Eq, Hash)]
  pub(crate) enum Source {
      File(Pointer),
      DaemonVariable(String),
      PluginCommand { command: String, args: Vec<String>, label: String, help: Option<String> },
  }
  impl Source { pub(crate) fn origin(&self) -> SecretOrigin; }

  #[derive(Debug, Clone)]
  pub(crate) enum Outcome { Value(Secret), Missing { state: SecretState, sentence: String } }

  pub(crate) const VALUE_TTL: Duration = Duration::from_secs(5 * 60);
  pub(crate) const FAILURE_TTL: Duration = Duration::from_secs(30);

  /// What commands answered, per source, and the running of them.
  pub(crate) struct Memory { /* finder; Mutex<HashMap<Source, Arc<tokio::sync::Mutex<Option<(Instant, Outcome)>>>>> */ }
  impl Memory {
      pub(crate) fn new(finder: CommandFinder) -> Memory;
      /// The outcome of `source`: a variable is read now; a command's answer is
      /// taken from memory while fresh (a value 5 min, a failure 30 s, on tokio's
      /// clock), else run once while every other asker of the same source waits.
      pub(crate) async fn follow(&self, source: &Source) -> Outcome;
      pub(crate) fn drop_source(&self, source: &Source);
      pub(crate) fn drop_all(&self);
  }
  ```
- Each outcome's state and sentence are those of the Global Constraints' table. A `Provider` pointer is, in this plan, `unavailable` with `no plugin named ID provides secrets`, and is not remembered. A variable read is never remembered.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn a_variable_is_read_at_each_use() {
      let memory = Memory::new(CommandFinder::new(vec![]));
      let src = Source::File(Pointer::Env("A1_RESOLVE_VAR_Q1".into()));
      assert_missing(memory.follow(&src).await, SecretState::Empty, "the variable A1_RESOLVE_VAR_Q1 is not set");
      std::env::set_var("A1_RESOLVE_VAR_Q1", "first-5ecret");
      assert_value(memory.follow(&src).await, "first-5ecret");
      std::env::set_var("A1_RESOLVE_VAR_Q1", "second-5ecret");
      assert_value(memory.follow(&src).await, "second-5ecret");
      std::env::set_var("A1_RESOLVE_VAR_Q1", "");
      assert_missing(memory.follow(&src).await, SecretState::Empty, "the variable A1_RESOLVE_VAR_Q1 is not set");
      std::env::remove_var("A1_RESOLVE_VAR_Q1");
  }

  #[tokio::test]
  async fn each_command_failure_has_its_sentence_and_none_of_its_output() {
      for (body, state, sentence) in [
          ("exit 0", Empty, "its command printed nothing"),
          ("echo out-5ecret; echo err-5ecret >&2; exit 3", Failed, "its command failed (exit status 3)"),
          ("kill -9 $$", Failed, "its command failed (no exit status)"),
          ("head -c 70000 /dev/zero | tr '\\0' x", Failed, "its command printed more than 64 KiB"),
      ] {
          let out = Memory::new(no_finder()).follow(&sh_source(body)).await;
          assert_missing(out.clone(), state, sentence);
          assert!(!format!("{out:?}").contains("5ecret"));
      }
      let gone = Source::File(Pointer::Command(vec!["/nonexistent/smithagents-no-such-program".into()]));
      assert_missing(Memory::new(no_finder()).follow(&gone).await, Failed, "its command could not be started");
      let provider = Source::File(Pointer::Provider { provider: "fake-vault".parse().unwrap(), reference: "team/x".into() });
      assert_missing(Memory::new(no_finder()).follow(&provider).await, Unavailable, "no plugin named fake-vault provides secrets");
  }

  #[tokio::test]
  async fn a_plugin_s_own_command_says_signed_out_with_its_help() {
      // dir/gh: `exit 1` -> SignedOut "GitHub CLI is not signed in. Run: gh auth login" (help Some)
      //                     SignedOut "GitHub CLI is not signed in" (help None)
      // dir/gh: `exit 0` (prints nothing) -> SignedOut, same sentence
      // no gh in dir -> Unavailable "needs GitHub CLI (gh): not installed"
      // dir/gh: `echo gh-5ecret` -> Value "gh-5ecret"
  }

  // Review Focus 5. `follow` runs the command unpaused; the clock is paused only
  // while no process runs (a paused clock would race the command's timeout).
  #[tokio::test]
  async fn a_value_is_remembered_five_minutes_and_a_failure_thirty_seconds() {
      // runs.log counts the runs; value file printed by `cat`
      let src = sh_source(&format!("echo run >> '{runs}'; cat '{value}'"));
      fs::write(&value, "v1-5ecret\n").unwrap();
      assert_value(memory.follow(&src).await, "v1-5ecret");
      fs::write(&value, "v2-5ecret\n").unwrap();
      tokio::time::pause();
      tokio::time::advance(VALUE_TTL - Duration::from_secs(1)).await;
      assert_value(memory.follow(&src).await, "v1-5ecret");      // remembered, not run
      tokio::time::advance(Duration::from_secs(2)).await;
      tokio::time::resume();
      assert_value(memory.follow(&src).await, "v2-5ecret");
      assert_eq!(count(&runs), 2);
      // a failing source: run, remembered 29 s (same failure, no run), run again after 31 s
      // drop_source(&src) and drop_all(): the next follow runs it at once
  }

  #[tokio::test]
  async fn two_askers_of_one_command_at_once_run_it_once() {
      let src = sh_source(&format!("echo run >> '{runs}'; sleep 0.3; echo shared-5ecret"));
      let (a, b) = tokio::join!(memory.follow(&src), memory.follow(&src));
      assert_value(a, "shared-5ecret");
      assert_value(b, "shared-5ecret");
      assert_eq!(count(&runs), 1);
  }

  #[test]
  fn a_source_prints_no_argument() {
      let s = Source::PluginCommand { command: "gh".into(), args: vec!["--token".into(), "pasted-5ecret".into()], label: "GitHub CLI".into(), help: None };
      assert!(!format!("{s:?}").contains("5ecret"));
      assert_eq!(s.origin(), SecretOrigin::PluginCommand { command: "gh".into(), label: "GitHub CLI".into() });
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib secrets::resolve 2>&1 | head -20`.

- [ ] **Step 3: Write `resolve.rs`** as under Interfaces. A dropped slot is removed from the map: a resolution still running on it keeps its answer to itself and the next asker runs the source again. Sentences are `const`s or small functions in this file, the only place they are written.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --lib secrets::`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): follow a secret's pointer, remembering values five minutes and failures 30 seconds`.

---

### Task 5: The service

**Files:**
- Modify: `crates/server/src/secrets/mod.rs`
- Create: `crates/server/tests/secrets.rs`
- Test: `crates/server/tests/secrets.rs`; the daemon-variable name's unit test in `mod.rs`

**Interfaces:**
- Consumes: Tasks 1 to 4.
- Produces:
  ```rust
  // smithagents_server::secrets
  #[derive(Clone)]
  pub struct SecretsService { /* Arc<Inner> */ }

  pub enum CheckScope { All, Plugin(String) }

  #[derive(Debug, thiserror::Error)]
  pub enum SecretsError {
      #[error("no such plugin")] UnknownPlugin,
      #[error("the plugin declares no secret with that key")] NotDeclared,
      #[error("{0}")] InvalidPointer(&'static str),
      #[error("no plugin by that name provides secrets")] UnknownProvider,
      #[error("{0}")] FileUnusable(String),
      #[error("secrets.toml could not be written.")] Io,
  }

  impl SecretsService {
      /// Reads nothing and resolves nothing. Keeps, of each plugin id, the first.
      pub fn new(paths: &Paths, plugins: &[LoadedPlugin], finder: CommandFinder, bus: EventBus) -> SecretsService;
      /// Runs nothing (it reads the file when it has changed).
      pub async fn overview(&self) -> SecretsOverview;
      /// Drops what is remembered for the scope, resolves it now, four at a time,
      /// and answers the overview. One check at a time; a second waits.
      pub async fn check(&self, scope: CheckScope) -> Result<SecretsOverview, SecretsError>;
      /// Writes the entry, resolves it once, answers its status.
      pub async fn set_pointer(&self, plugin: &str, key: &str, input: &PointerInput) -> Result<SecretStatus, SecretsError>;
      /// Removes the entry (nothing is written when there is none), resolves the
      /// secret once, answers its status.
      pub async fn remove_pointer(&self, plugin: &str, key: &str) -> Result<SecretStatus, SecretsError>;
  }

  #[async_trait]
  impl SecretSource for SecretsService {
      async fn get(..) -> Result<Option<Secret>, SecretError>;   // Ok(self.resolve(..).await.ok())
      async fn resolve(..) -> Result<Secret, Unresolved>;        // the order of Global Constraints
      fn forget(&self, plugin: &PluginId);                        // drops that plugin's sources
  }

  /// SMITHAGENTS_SECRET_<PLUGIN>__<KEY>: upper case, '-' as '_'; None for a key
  /// outside the manifest's rule (moved from the plugin host, with its test).
  pub(crate) fn daemon_variable(plugin: &PluginId, key: &str) -> Option<String>;
  ```
- Kept in memory per `(plugin, key)`: the origin it was resolved under, its state, its sentence and when (`Utc::now()`). The overview shows `unchecked` (no sentence, `checked_at` null) when nothing was found yet or the origin has changed since. Every resolution of a plugin secret records what it found; a failure is logged at `warn` as `a secret did not resolve: <sentence>` with the fields `plugin`, `key` and `state` (by name), and nothing else, where the sentence is `resolve::logged`'s: the wire's, except that it holds no text from `secrets.toml` (an entry's variable or provider becomes `its entry's ...`, and the file's sentence its reason's class).
- The overview: `file` from `SecretsFile::status`; `providers` empty (plan 2 fills it); `plugins`, sorted by id, each loaded plugin that declares a secret, enabled or not, with its secrets in manifest order (`label`, `help`); `unused`, sorted, the file's entries whose table is no loaded plugin or whose key that plugin does not declare.
- `set_pointer` checks, in this order: the plugin is loaded (`UnknownPlugin`), declares the key (`NotDeclared`), the pointer's rules (`InvalidPointer`), a provider pointer names a provider (`UnknownProvider`: every one, until plan 2); then writes under one lock (`FileUnusable`, `Io`, logging the error's kind only). After a write the service reads the file again, which drops every memory and publishes `secrets_updated`.

- [ ] **Step 1: Write the failing tests** (`crates/server/tests/secrets.rs`; a fixture with a scratch home, a scratch `bin` that only its `CommandFinder` searches, a bus it subscribes to, and plugins loaded from manifest text with `runtime: Err("never runs".into())`. `fixture-gh` is built in and declares `token` with `help = "Run: gh auth login"` and `from_command = { command = "gh", args = ["auth", "token"] }`; `plain-plug` is installed and declares `token`. The fixture takes more plugins by id: a test that sets a `SMITHAGENTS_SECRET_*` variable gives it a plugin id no other test uses (`order-plug`, `decide-plug`, `fallback-plug` below, each built in with the same `from_command`), because the variable is process-wide.)

  ```rust
  #[tokio::test]
  async fn a_plugin_secret_follows_its_entry_then_the_daemon_variable_then_its_command() {
      fx.gh("echo gh-5ecret");                          // writes bin/gh, logging its runs
      assert_eq!(value(&fx, "order-plug", "token").await.as_deref(), Some("gh-5ecret"));
      std::env::set_var("SMITHAGENTS_SECRET_ORDER_PLUG__TOKEN", "daemon-5ecret");
      assert_eq!(value(&fx, "order-plug", "token").await.as_deref(), Some("daemon-5ecret"));
      std::env::set_var("A1_SVC_ENTRY_V1", "entry-5ecret");
      fx.write("[order-plug]\ntoken = { env = \"A1_SVC_ENTRY_V1\" }\n", 0o600);
      assert_eq!(value(&fx, "order-plug", "token").await.as_deref(), Some("entry-5ecret"));
      assert_eq!(fx.gh_runs(), ["auth token"]);
      // an installed plugin's from_command would never run: plain-plug has none, and is not_set
      assert_eq!(fx.svc.resolve(&id("plain-plug"), "token").await.unwrap_err(), Unresolved("nothing is configured for it".into()));
      // remove both variables before the end
  }

  #[tokio::test]
  async fn an_entry_decides_alone_even_when_it_gives_nothing() {
      std::env::set_var("SMITHAGENTS_SECRET_DECIDE_PLUG__TOKEN", "daemon-5ecret");
      fx.gh("echo gh-5ecret");
      fx.write("[decide-plug]\ntoken = { env = \"A1_SVC_NEVER_SET_V2\" }\n", 0o600);
      assert_eq!(fx.svc.resolve(&id("decide-plug"), "token").await.unwrap_err(), Unresolved("the variable A1_SVC_NEVER_SET_V2 is not set".into()));
      fx.write("[decide-plug]\ntoken = { command = [\"true\"] }\n", 0o600);
      assert_eq!(fx.svc.resolve(&id("decide-plug"), "token").await.unwrap_err(), Unresolved("its command printed nothing".into()));
      assert_eq!(fx.gh_runs(), Vec::<String>::new());
  }

  // Review Focus 1.
  #[tokio::test]
  async fn a_file_with_a_mistake_resolves_nothing_until_it_is_fixed() {
      fx.gh("echo gh-5ecret");
      std::env::set_var("SMITHAGENTS_SECRET_FALLBACK_PLUG__TOKEN", "daemon-5ecret");
      for (text, mode, sentence) in [
          ("[fixture-gh]\ntoken = { env = \"X\" }\n", 0o666, "secrets.toml cannot be used: it is writable by group or others"),
          ("[fixture-gh]\n\ntoken = \"literal-5ecret\n", 0o600, "secrets.toml cannot be used: it is not valid TOML (line 3)"),
      ] {
          fx.write(text, mode);
          for plugin in ["fixture-gh", "fallback-plug"] {
              assert_eq!(fx.svc.resolve(&id(plugin), "token").await.unwrap_err(), Unresolved(sentence.into()));
          }
          let o = fx.svc.overview().await;
          assert_eq!((o.file.state, o.file.message.as_deref()), (FileState::Unusable, Some(sentence)));
      }
      assert_eq!(fx.gh_runs(), Vec::<String>::new(), "no fallback to the plugin's command");
      fx.write("[other-plug]\nkey = { env = \"X\" }\n", 0o600);    // fixed: no restart
      assert_eq!(value(&fx, "fixture-gh", "token").await.as_deref(), Some("gh-5ecret"));
      assert_eq!(value(&fx, "fallback-plug", "token").await.as_deref(), Some("daemon-5ecret"));
      assert!(fx.events().contains(&EventKind::SecretsUpdated {}));
  }

  // Review Focus 4.
  #[tokio::test]
  async fn an_entry_changed_by_hand_is_used_at_the_next_resolution() {
      fx.write("[fixture-gh]\ntoken = { command = [\"sh\", \"-c\", \"echo old-5ecret\"] }\n", 0o600);
      assert_eq!(value(&fx, "fixture-gh", "token").await.as_deref(), Some("old-5ecret"));
      fx.write("[fixture-gh]\ntoken = { command = [\"sh\", \"-c\", \"echo new-5ecret\"] }\n", 0o600);
      assert_eq!(value(&fx, "fixture-gh", "token").await.as_deref(), Some("new-5ecret"));
  }

  #[tokio::test]
  async fn the_overview_runs_nothing_and_shows_origins_and_last_states() {
      fx.gh("echo gh-5ecret");
      fx.write("[plain-plug]\ntoken = { command = [\"/bin/sh\", \"-c\", \"echo pasted-5ecret\"] }\n[gihub]\ntoken = { env = \"X\" }\n", 0o600);
      let o = fx.svc.overview().await;
      assert_eq!(fx.gh_runs(), Vec::<String>::new());
      let gh = secret(&o, "fixture-gh", "token");
      assert_eq!(gh.origin, SecretOrigin::PluginCommand { command: "gh".into(), label: "GitHub CLI".into() });
      assert_eq!((gh.state, gh.checked_at), (SecretState::Unchecked, None));
      assert_eq!(gh.help.as_deref(), Some("Run: gh auth login"));
      assert_eq!(secret(&o, "plain-plug", "token").origin, SecretOrigin::Command { program: "/bin/sh".into(), args: 2 });
      assert_eq!(o.unused, [UnusedEntry { table: "gihub".into(), key: "token".into() }]);
      assert_eq!(o.file, FileStatus { state: FileState::Ok, message: None });
      assert!(o.providers.is_empty());
      assert!(!serde_json::to_string(&o).unwrap().contains("5ecret"));
      fx.svc.resolve(&id("fixture-gh"), "token").await.unwrap();
      let gh = secret(&fx.svc.overview().await, "fixture-gh", "token");
      assert_eq!(gh.state, SecretState::Ok);
      assert!(gh.checked_at.is_some());
      // a new entry for it: its origin is now env, and its state unchecked again
      fx.write("[fixture-gh]\ntoken = { env = \"A1_SVC_OV_V5\" }\n", 0o600);
      let gh = secret(&fx.svc.overview().await, "fixture-gh", "token");
      assert_eq!((gh.state, gh.checked_at), (SecretState::Unchecked, None));
  }

  // Review Focus 5.
  #[tokio::test]
  async fn a_check_runs_a_remembered_command_again_and_a_scope_runs_only_its_own() {
      fx.gh("exit 1");                                  // signed out: remembered 30 s
      fx.svc.resolve(&id("fixture-gh"), "token").await.unwrap_err();
      fx.svc.resolve(&id("fixture-gh"), "token").await.unwrap_err();
      assert_eq!(fx.gh_runs().len(), 1);
      let o = fx.svc.check(CheckScope::Plugin("fixture-gh".into())).await.unwrap();
      assert_eq!(fx.gh_runs().len(), 2);
      let gh = secret(&o, "fixture-gh", "token");
      assert_eq!((gh.state, gh.message.as_deref()), (SecretState::SignedOut, Some("GitHub CLI is not signed in. Run: gh auth login")));
      fx.svc.check(CheckScope::Plugin("plain-plug".into())).await.unwrap();
      assert_eq!(fx.gh_runs().len(), 2);
      fx.svc.check(CheckScope::All).await.unwrap();
      assert_eq!(fx.gh_runs().len(), 3);
      assert!(matches!(fx.svc.check(CheckScope::Plugin("no-such".into())).await, Err(SecretsError::UnknownPlugin)));
  }

  #[tokio::test]
  async fn two_plugins_with_one_pointer_asked_at_once_run_it_once() {
      // fixture-gh.token and plain-plug.token both { command = ["sh", "-c", "echo run >> <log>; sleep 0.3; echo shared-5ecret"] }
      // tokio::join! of both resolutions: both values, one line in the log
  }

  #[tokio::test]
  async fn setting_a_pointer_writes_the_file_and_answers_its_state() {
      std::env::set_var("A1_SVC_SET_V7", "set-5ecret");
      let status = fx.svc.set_pointer("plain-plug", "token", &PointerInput::Env { name: "A1_SVC_SET_V7".into() }).await.unwrap();
      assert_eq!(status.origin, SecretOrigin::Env { name: "A1_SVC_SET_V7".into() });
      assert_eq!(status.state, SecretState::Ok);
      assert!(fx.read().contains("token = { env = \"A1_SVC_SET_V7\" }"));
      assert!(!fx.read().contains("set-5ecret"));
      assert!(fx.events().contains(&EventKind::SecretsUpdated {}));
      for (plugin, key, input, want) in [
          ("no-such", "token", env_in("X"), "UnknownPlugin"),
          ("plain-plug", "nope", env_in("X"), "NotDeclared"),
          ("plain-plug", "token", env_in("1X"), "InvalidPointer"),
          ("plain-plug", "token", provider_in("fake-vault", "team/x"), "UnknownProvider"),
      ] { /* the error's variant is `want`; the file's bytes are unchanged */ }
      fx.chmod_file(0o666);
      let before = fx.read();
      assert!(matches!(fx.svc.set_pointer("plain-plug", "token", &env_in("Y")).await,
          Err(SecretsError::FileUnusable(s)) if s == "secrets.toml cannot be used: it is writable by group or others"));
      assert_eq!(fx.read(), before);
  }

  #[tokio::test]
  async fn removing_a_pointer_lets_the_variable_or_the_command_apply() {
      fx.gh("echo gh-5ecret");
      fx.svc.set_pointer("fixture-gh", "token", &env_in("A1_SVC_NEVER_SET_V8")).await.unwrap();
      let status = fx.svc.remove_pointer("fixture-gh", "token").await.unwrap();
      assert_eq!(status.origin, SecretOrigin::PluginCommand { command: "gh".into(), label: "GitHub CLI".into() });
      assert_eq!(status.state, SecretState::Ok);
      assert!(!fx.read().contains("fixture-gh"));
      // removing again writes nothing (same bytes, same modification time) and answers the same status
  }

  #[tokio::test]
  async fn forgetting_a_plugin_drops_only_its_values() {
      // two plugins, two command pointers that `cat` one value file; old value cached for both;
      // the file changes; forget(fixture-gh): fixture-gh gives the new value, plain-plug still the old
  }

  #[tokio::test]
  async fn a_state_change_publishes_once() {
      // resolve a not_set secret three times: one SecretsUpdated (unchecked -> not_set), not three
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test secrets 2>&1 | head -20`. Expected: unresolved import `SecretsService`.

- [ ] **Step 3: Write the service** as under Interfaces. The file and the states are behind `std::sync::Mutex`es never held across an `.await`; checks take a `tokio::sync::Mutex<()>`, writes another. A check's resolutions run through `futures::stream::iter(..).map(..).buffer_unordered(4)`.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test secrets` and `--lib secrets::`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): the secrets service: one reader of secrets.toml, states, overview and check`.

---

### Task 6: The manager and the daemon use the service

**Files:**
- Modify: `crates/server/src/plugins/manager/run.rs` (`missing_secrets` through `resolve`; the message), `crates/server/src/plugins/manager/commands.rs` (remove `with_command_secrets`, `auth_message`, `secret_command`; module doc), `crates/server/src/plugins/manager.rs` (`launch` uses `secrets` as given; doc lines that name `CommandSecrets`), `crates/server/src/bin/smithagentsd.rs` (`start_plugins`)
- Modify: `crates/plugin-host/src/secrets.rs`, `crates/plugin-host/src/lib.rs`: remove `ConfiguredSecrets`, `CommandSecrets`, `SecretSource::is_explicit`, the file reading and parsing, `ValueCache`, `env_var_name` (moved in Task 5), `from_command`, `command_secret`, and the `SecretError` variants nothing builds any more (keep `NotUnicode`)
- Modify: `crates/plugin-protocol/src/manifest.rs` (`SecretDecl::from_command`'s doc: the daemon's secrets service runs it)
- Test: `crates/server/tests/plugin_manager.rs`; `crates/plugin-host/tests/secrets.rs` and `crates/plugin-host/tests/commands.rs` (what tested the removed types is deleted: Task 5's tests cover each behaviour; `no_smithagents_variable_reaches_a_command_or_mise` asks `CommandFinder::secret` for the token instead)

**Interfaces:**
- Consumes: Task 2's `resolve`, Task 5's `SecretsService`.
- Produces:
  - `Problem::NeedsAuth { missing, message }`: `missing` the keys, `message` one `KEY: SENTENCE` per key joined by `"; "`, through `clean_message`.
  - `smithagentsd`'s `start_plugins` returns `(PluginManager, SecretsService)`: the service is made from the plugin list before the manager, and the manager takes `Arc::new(service.clone())`. Nothing is read or resolved at start; the old "secrets.toml is not used" log line and its fallback go.

- [ ] **Step 1: Change the tests to what the design says** (in `crates/server/tests/plugin_manager.rs`; a helper starts the manager with a `SecretsService` over a scratch home and the same `CommandFinder` as its `ManagerConfig`, for every test whose manifest has a `from_command`)

  ```rust
  // a_missing_secret_needs_auth_naming_it_and_the_plugin_is_not_called
  assert_eq!(message, "token: nothing is configured for it");
  // ... with BrokenSecrets:
  assert_eq!(message, "token: it could not be resolved; other: it could not be resolved");

  // a_command_that_is_not_signed_in_needs_auth_with_its_help_and_none_of_its_output
  message: "token: GitHub CLI is not signed in. Run: gh auth login".into()
  message: "token: GitHub CLI is not signed in".into()
  assert!(text.contains("a secret did not resolve") && text.contains("plugin=helped key=token state=signed_out"), "{text}");
  assert!(!text.contains("5ecret"), "{text}");

  // a_secrets_toml_entry_without_a_value_is_named_rather_than_the_command
  message: "token: the variable SMITHAGENTS_TEST_UNSET_PINNED_TOKEN is not set".into()
  assert_eq!(gh_runs(dir.path()), ["--version"]);

  // a_command_backed_secret_signs_a_builtin_plugin_in_after_the_configured_sources:
  // its second half writes a secrets.toml entry { env = "<a name only this test sets>" }
  // in place of StaticSecrets; gh is then asked for --version only.

  #[tokio::test]
  async fn a_secrets_toml_that_cannot_be_used_holds_every_plugin_with_its_sentence() {
      // secrets.toml mode 0o666; a built-in plugin whose token has from_command (gh signed in)
      // after run_due: NeedsAuth { missing: ["token"], message:
      //   "token: secrets.toml cannot be used: it is writable by group or others" }, gh asked for --version only
      // chmod 0o600, sync_now, run_due: Ready
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_manager needs_auth 2>&1 | head -30`.

- [ ] **Step 3: Wire it.** `missing_secrets` resolves each declared secret with `resolve` and returns `(key, sentence)` pairs; `ready` builds the message from them. Remove what the Files list names. The daemon's `start_plugins` builds `SecretsService::new(paths, &plugins, CommandFinder::default(), bus.clone())`, passes it to the manager and returns both (Task 7 puts the service in `AppState`).

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test plugin_manager` and `cargo test -p smithagents-plugin-host`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `refactor(server): the plugin manager and the daemon get secrets from the secrets service`.

---

### Task 7: The routes and the protocol number

**Files:**
- Modify: `crates/server/src/api.rs` (`AppState.secrets`, four routes, `From<SecretsError> for ApiError`, `Method::DELETE` in `cors_layer`), `crates/server/src/bin/smithagentsd.rs` (`AppState`), `crates/core/src/lib.rs` (`PROTOCOL`), `crates/server/Cargo.toml` (`[[test]] name = "secrets_api"`, `required-features = ["test-util"]`)
- Modify, to keep compiling: the `AppState` of `crates/server/tests/{api,feedback_api,feedback_github,feedback_idea,plugin_api,plugin_e2e}.rs` (a `SecretsService` over the fixture's own home, no plugins, an empty `CommandFinder`)
- Create: `crates/server/tests/secrets_api.rs`

**Interfaces:**
- Consumes: Task 5's service and `SecretsError`; Task 1's wire types.
- Produces:
  ```rust
  pub struct AppState { /* as before */ pub secrets: SecretsService }
  // GET    /v1/secrets                               -> 200 SecretsOverview
  // POST   /v1/secrets/check   CheckRequest          -> 200 SecretsOverview
  // PUT    /v1/secrets/plugins/{plugin_id}/{key}     -> 200 SecretStatus
  // DELETE /v1/secrets/plugins/{plugin_id}/{key}     -> 200 SecretStatus
  pub const PROTOCOL: u32 = /* main's number plus one */;
  ```
- The three mutating routes run `detached`. The PUT body is read as a JSON value first: `{"kind": "command", ...}` is `invalid_pointer` with `A command pointer is written in secrets.toml on the daemon's machine.`; any body that is not a `PointerInput` is `bad_request` with the fixed sentence. A check body that is not a `CheckRequest` is `bad_request` with its fixed sentence; an unknown `plugin_id` is `plugin_not_found`. `SecretsError` maps as the Global Constraints' table; `Io` logs nothing more (the service logged the kind).
- `PROTOCOL`: set it to the number on `main` plus one (4 as `main` stands at this writing), which the coordinator sets again after the rebase; its doc comment is unchanged.

- [ ] **Step 1: Write the failing tests** (`secrets_api.rs`: a fixture like `api.rs`'s, with the store opened on a file in its scratch directory, a `SecretsService` over its home with `fixture-gh` (built in, `from_command` gh), `plain-plug` (installed; its manifest declares a host and `localhost` is added after parsing, as `crates/plugin-host/tests/http_policy.rs` does), `leak-plug` and `fail-plug`, the same plugins given to the manager with runtimes that never load, and a log capture installed once for the binary as in `plugin_manager.rs`)

  ```rust
  #[tokio::test]
  async fn the_overview_and_a_check() {
      let (status, body) = fx.call(Method::GET, "/v1/secrets", None).await;
      assert_eq!(status, StatusCode::OK);
      assert_eq!(body["plugins"][0]["plugin_id"], "fixture-gh");
      assert_eq!(body["plugins"][0]["secrets"][0]["state"], "unchecked");
      assert_eq!(fx.gh_runs(), Vec::<String>::new());
      let (status, body) = fx.call(Method::POST, "/v1/secrets/check", Some(json!({"plugin_id": "fixture-gh"}))).await;
      assert_eq!((status, &body["plugins"][0]["secrets"][0]["state"]), (StatusCode::OK, &json!("ok")));
      let (status, body) = fx.call(Method::POST, "/v1/secrets/check", Some(json!({"plugin_id": "no-such"}))).await;
      assert_eq!((status, &body["error"]), (StatusCode::NOT_FOUND, &json!("plugin_not_found")));
      let (status, body) = fx.call(Method::POST, "/v1/secrets/check", Some(json!({"plugin_id": 7}))).await;
      assert_eq!((status, body["message"].as_str().unwrap()), (StatusCode::BAD_REQUEST, r#"the body must be {} or {"plugin_id": "<id>"}"#));
  }

  #[tokio::test]
  async fn a_plugin_pointer_is_set_and_removed_and_each_refusal_has_its_code() {
      let url = "/v1/secrets/plugins/plain-plug/token";
      let (status, body) = fx.call(Method::PUT, url, Some(json!({"kind": "env", "name": "A1_API_SET_V1"}))).await;
      assert_eq!((status, &body["origin"]), (StatusCode::OK, &json!({"kind": "env", "name": "A1_API_SET_V1"})));
      assert_eq!(body["state"], "empty");
      assert_eq!(body["message"], "the variable A1_API_SET_V1 is not set");
      let (status, body) = fx.call(Method::DELETE, url, None).await;
      assert_eq!((status, &body["origin"], &body["state"]), (StatusCode::OK, &json!({"kind": "none"}), &json!("not_set")));
      for (method, path, body, want, code) in [
          (Method::PUT, url, json!({"kind": "command", "program": "sh", "args": ["x"]}), 400, "invalid_pointer"),
          (Method::PUT, url, json!({"kind": "env", "name": "1X"}), 400, "invalid_pointer"),
          (Method::PUT, url, json!({"kind": "provider", "provider": "fake-vault", "reference": "-x"}), 400, "invalid_pointer"),
          (Method::PUT, url, json!({"kind": "provider", "provider": "fake-vault", "reference": "team/x"}), 400, "unknown_provider"),
          (Method::PUT, url, json!({"kind": "env", "name": "X", "value": "body-5ecret"}), 400, "bad_request"),
          (Method::PUT, url, json!({"kind": "env", "name": 12}), 400, "bad_request"),
          (Method::PUT, "/v1/secrets/plugins/no-such/token", json!({"kind": "env", "name": "X"}), 404, "plugin_not_found"),
          (Method::PUT, "/v1/secrets/plugins/plain-plug/nope", json!({"kind": "env", "name": "X"}), 404, "secret_not_declared"),
          (Method::DELETE, "/v1/secrets/plugins/plain-plug/nope", json!(null), 404, "secret_not_declared"),
      ] { /* status and code as listed; for command: message == COMMAND_BY_HAND; the answer never holds "5ecret" */ }
      // secrets.toml mode 0o666: PUT -> 409 secrets_file_unusable,
      //   message "secrets.toml cannot be used: it is writable by group or others", bytes unchanged
      // (unix) home made 0o500 with no secrets.toml: PUT -> 500 io_error "secrets.toml could not be written."; mode restored after
  }

  #[tokio::test]
  async fn delete_is_among_the_cors_methods() {
      // OPTIONS /v1/secrets/plugins/plain-plug/token with Origin and
      // Access-Control-Request-Method: DELETE -> access-control-allow-methods contains DELETE
  }

  // Review Focus 2: the proof that a value goes nowhere, for what this plan adds.
  #[tokio::test]
  async fn no_secret_value_reaches_an_answer_an_event_a_log_the_file_or_the_database() {
      // Values, all ending in "-5ecret":
      //   var-5ecret      in A1_API_LEAK_VAR, behind plain-plug.token = { env = .. } set through PUT
      //   cmd-5ecret      printed by a command pointer written by hand for fixture-gh.token, whose
      //                   argument list also holds "arg-5ecret" (a pasted token)
      //   daemon-5ecret   in SMITHAGENTS_SECRET_LEAK_PLUG__TOKEN, leak-plug's only source
      //   gh-5ecret       printed by bin/gh for fixture-gh after its entry is DELETEd
      //   fail-5ecret     printed on both streams by a command pointer of fail-plug that exits 2
      // Drive: GET /v1/secrets, POST /v1/secrets/check {} , each PUT and DELETE above, and one
      // request through HostServices::new(&plain_plug_manifest_with_localhost, Arc::new(svc), loopback)
      // to an axum server on 127.0.0.1 that records the Authorization header it got.
      // Absent ("5ecret" nowhere): every answer's body; every event the bus carried (serialised);
      // secrets.toml; the log capture; the bytes of the database file and of its "-wal" file;
      // format!("{:?}") of the overview and of each SecretStatus; PluginManager::list() serialised.
      // Present: "Bearer var-5ecret" in the header the loopback server recorded.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test secrets_api 2>&1 | head -20`.

- [ ] **Step 3: Write the routes**, the error mapping and the CORS method; add `secrets` to `AppState` in the daemon (from Task 6's `start_plugins`) and in the six fixtures; set `PROTOCOL`.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test secrets_api --test api`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): the secrets routes, and the protocol goes up`.

---

### Task 8: The client and the guide

**Files:**
- Modify: `crates/client/src/api.rs`, `crates/client/tests/common/mod.rs` (`install_plugin` and `chmod` move here from `plugins.rs`), `crates/client/tests/plugins.rs` (uses them), `docs/plugins.md` (the "Secrets" section only)
- Create: `crates/client/tests/secrets.rs`

**Interfaces:**
- Consumes: Task 7's routes; Task 1's types.
- Produces:
  ```rust
  impl Client {
      pub async fn secrets(&self) -> Result<SecretsOverview, ClientError>;
      /// `None`: everything. Fails with `plugin_not_found` for an unknown id.
      pub async fn check_secrets(&self, plugin_id: Option<&str>) -> Result<SecretsOverview, ClientError>;
      pub async fn set_plugin_secret(&self, plugin_id: &str, key: &str, pointer: &PointerInput) -> Result<SecretStatus, ClientError>;
      pub async fn remove_plugin_secret(&self, plugin_id: &str, key: &str) -> Result<SecretStatus, ClientError>;
  }
  ```
- Paths are built as `plugin_url` builds them: each segment percent-encoded, and an empty, `.` or `..` segment answered here as not found.

- [ ] **Step 1: Write the failing test** (against the real daemon, with the wasm fixture plugin `plugins.rs` installs, whose `token` it declares)

  ```rust
  #[tokio::test]
  async fn a_client_reads_checks_sets_and_removes_a_pointer_and_the_daemon_logs_no_value() {
      // daemon spawned with env A1_CLIENT_SECRET_VAR=client-5ecret (SpawnOptions)
      let o = client.secrets().await.unwrap();
      let ours = o.plugins.iter().find(|p| p.plugin_id == "fixture-wasm").expect("listed");
      assert_eq!(ours.secrets[0].state, SecretState::Unchecked);
      let status = client.set_plugin_secret("fixture-wasm", "token", &PointerInput::Env { name: "A1_CLIENT_SECRET_VAR".into() }).await.unwrap();
      assert_eq!(status.state, SecretState::Ok);
      let o = client.check_secrets(Some("fixture-wasm")).await.unwrap();   // never None here: see Global Constraints
      assert_eq!(o.plugins.iter().find(|p| p.plugin_id == "fixture-wasm").unwrap().secrets[0].state, SecretState::Ok);
      let err = client.set_plugin_secret("fixture-wasm", "token", &PointerInput::Provider { provider: "fake-vault".into(), reference: "team/x".into() }).await.unwrap_err();
      assert!(matches!(&err, ClientError::Api { status: 400, code, .. } if code == "unknown_provider"), "{err:?}");
      let status = client.remove_plugin_secret("fixture-wasm", "token").await.unwrap();
      assert_eq!((status.origin, status.state), (SecretOrigin::None, SecretState::NotSet));
      for odd in ["a/b", "..", ".", "a?b", ""] {
          assert!(matches!(client.remove_plugin_secret(odd, "token").await, Err(ClientError::Api { status: 404, .. })), "{odd:?}");
      }
      let file = fs::read_to_string(home.path().join("secrets.toml")).unwrap_or_default();
      assert!(!file.contains("client-5ecret"));
      assert!(!home.log().contains("client-5ecret"), "the daemon's log");
  }
  ```

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-client --test secrets 2>&1 | head -20`. Expected: `no method named secrets`.

- [ ] **Step 3: Write the four calls.**

- [ ] **Step 4: Rewrite the "Secrets" section of `docs/plugins.md`** so that an owner and a plugin author can work from it alone, keeping its paragraphs on what agents and git inherit, on hosts and on "no secret value appears ...": the secrets service and that the daemon keeps no value; the order a plugin's secret is looked for in; `secrets.toml` with the three pointer forms, their rules, an example (the design's, without `[agent_env]`), that a file with a mistake stops every resolution until it is fixed and why, that it is read when it changes, that the daemon writes it for the app (comments kept, mode 0600, links followed) and that a command pointer is written by hand; that a provider pointer is `unavailable` until a plugin provides secrets; the states and their sentences; when a secret is resolved and how long it is held; the `needs_auth` message; the four routes with their bodies, answers and error codes; the `secrets_updated` event. The rest of the guide does not change.

- [ ] **Step 5: Check the guide against the code** — `git grep -n -E 'invalid_pointer|unknown_provider|secret_not_declared|secrets_file_unusable|secrets_updated' -- crates/server/src docs/plugins.md`. Expected: each code in both.

- [ ] **Step 6: Run it** — `cargo test -p smithagents-client --test secrets --test plugins`. Expected: PASS.

- [ ] **Step 7: Run the full check**, then commit — `feat(client): the secrets calls, and the guide's Secrets section`.

---

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" list (the items this plan owns) and the Review Focus above, and searches the diff for `expose()`: only `services.rs` may call it.
- Plan 2 (`2026-11-28-secret-providers.md`) follows in the same worktree.
- Nothing is pushed or merged; the coordinator merges into the local `main`.
