# Secret Providers and Command Environments Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A built-in plugin can fill the secrets role with a command (`[provides.secrets]`), a secret can point at it with a reference, a plugin's command is given the secrets its declaration names as variables, and a check that finds a held plugin's secrets resolving renews it.

**Architecture:** The protocol crate reads three new declarations: `[[commands]] env`, the looser `hosts` rule for a secret only commands use, and `[provides.secrets]` with its `command` binding. The plugin host adds the declared layer to the one way a command's environment is built, a run that answers a provider's one line, and a default `command_env` on `SecretSource`. The manager gives its commands their variables and lends the secrets service a weak view of itself (`PluginsView`), through which the service asks whether a provider is turned on and renews a held plugin after a check; the service never holds the manager alive, so there is no loop. The service resolves a provider reference by running the provider's command in the daemon's home, under the memories plan 1 built.

**Tech Stack:** Rust stable (edition 2021), tokio, serde, `toml`, thiserror; nothing new.

**Spec:** `docs/superpowers/specs/2026-11-28-secrets-service-design.md` ("Providers", "A plugin's commands", "What a failure does to a plugin run", "How it is tested"). Built on `docs/superpowers/plans/2026-11-28-secrets-service.md` (plan 1), which must be finished first: this plan names its types as plan 1 defines them.

## Scope

In this plan: `[provides.secrets]` and its command binding; `[[commands]] env`; the `hosts` rule; a fake provider (`fake-vault`) for tests and docs; resolving a provider reference and its states; renewing a held plugin after a check; the guide's parts on these.

Not in this plan: `[agent_env]` and everything an agent is given (plan 3, which also wakes the intent queue after a check); the app (plan 4); a provider fulfilled by plugin code, an installed plugin as a provider, writing into a provider (`store`): each needs a later part. Nothing here may close them off.

## Global Constraints

- **Everything in plan 1's Global Constraints holds** (the anti-goal, the token, words, the public repository, the tests' rules, `unsafe`, the sentences and wire names, the full check, commits). Repeated here where this plan's tasks need them.
- **The anti-goal.** No value is written to disk, logged, put in an event, a route's answer, an error message or a `Debug` output. A secret reaches a command only as a variable, never as an argument (arguments show in the process list). `Secret::expose` is called only in `crates/plugin-host/src/services.rs` and in `set_command_env`. Logs never hold a value, a reference, a command's arguments, anything a command printed, or any text of `secrets.toml` (an entry's variable or provider, a table or a key: while the file cannot be used, the log gives the reason's class, such as `an entry has the wrong shape`, and the overview and the API's answers the full sentence). The service's log line for a failed resolution goes through `resolve::logged` (plan 1), which today gives every failure of a file's provider pointer one fixed sentence; when this plan lets a provider answer `signed_out`, `failed` or `unavailable`, extend `logged` with one fixed sentence per state, so the log still repeats neither the provider's id as the owner wrote it, nor its reference, nor its sentence.
- **Tests** run no real provider, `gh`, `mise` or other installed program: the provider is `crates/server/tests/bin/fake-vault`, copied into the test's own scratch `bin`, the only place its `CommandFinder` looks. No test depends on a variable being set on this machine; a variable a test sets has a name no other test uses. The made-up provider is `fake-vault` ("Fake Vault", command label "Fake Vault CLI").
- **The contract stays 1.** `CONTRACT_VERSION`, the WIT and the dylib ABI do not change: the role and its binding are declarations read by the host only. Every new manifest table is `#[serde(deny_unknown_fields)]` and `#[non_exhaustive]`; every new `ManifestError` variant has a sentence in `rule()` that quotes nothing from the file.
- **`smithagents_core::PROTOCOL` does not change here.** Plan 1 merges into `main` on its own with protocol 5, and this plan changes nothing a peer relies on (plan 1's decision 2), so it keeps the number on `main`.
- **The manifest, exactly:**

  ```toml
  [[commands]]
  name = "fake-vault"
  label = "Fake Vault CLI"
  env = { FAKE_VAULT_CONFIG = "config" }     # variable name -> one of the manifest's [[secrets]] keys

  [[secrets]]
  key = "config"
  label = "Device configuration"
  help = "Set FAKE_VAULT_CONFIG where the daemon starts."

  [provides.secrets]
  reference_label = "Path"                   # default "Reference"; 1 to 64 characters
  reference_example = "team/github-token"    # optional; at most 128 characters

  [provides.secrets.command]                 # the binding
  name = "fake-vault"                        # one of the manifest's [[commands]]
  args = ["get", "{reference}"]
  timeout_secs = 10                          # default 10; 1 to 60
  not_found_exit = [3]                       # optional
  signed_out_exit = [4]                      # optional
  ```

  - `env`: a name matches `^[A-Za-z_][A-Za-z0-9_]{0,127}$` and is not reserved (starting with `SMITHAGENTS_`, `LD_` or `DYLD_`, or `PATH` or `HOME`); at most 16 per command; each value is a declared secret key.
  - A secret that a command's `env` names may leave `hosts` out whatever the manifest's hosts; it then has none, and the host refuses to put it in any request.
  - A secret's `from_command` may not name a command that has `env`.
  - `[provides.secrets]` without `command` is refused: `a secrets provider fulfilled by code needs a newer contract`.
  - `{reference}` appears exactly once in `args`, as a whole argument.
- **Resolving a reference.** The provider's plugin must be loaded, built in, enabled and not failed; its command found and new enough; the secrets its command's `env` names must resolve. Then the daemon runs the command in the daemon's home, with the reference as one argument and those secrets as variables, under every rule commands have. The value is the one line it prints.
- **The provider's sentences** (`NAME` is the provider plugin's `name`; the design's table, completed):

  | The command | State | Sentence |
  | --- | --- | --- |
  | exits 0 and prints one line | `ok` | |
  | exits 0 and prints nothing, or exits with a `not_found_exit` code | `empty` | `NAME has nothing at its reference` |
  | exits with a `signed_out_exit` code | `signed_out` | `NAME is not signed in` |
  | exits with any other code / is ended by a signal | `failed` | `NAME failed (exit status N)` / `NAME failed (no exit status)` |
  | runs past `timeout_secs` | `failed` | `NAME did not answer within N s` |
  | prints a second line, or more than 64 KiB | `failed` | `NAME printed more than one line` |
  | could not be started / its answer was lost | `failed` | `NAME could not be started` / `NAME's answer was lost` |
  | no loaded built-in plugin of that id provides secrets | `unavailable` | `no plugin named ID provides secrets` |
  | the plugin is disabled, failed, did not load, or the daemon is stopping | `unavailable` | `NAME is turned off` |
  | its command is missing or too old | `unavailable` | `NAME needs LABEL (COMMAND): REASON` (`not installed`, `could not read its version`, `older than the required version V`) |
  | a secret its command needs does not resolve | `unavailable` | `NAME is not set up: SENTENCE` (that secret's own sentence) |
  | a provider's own secret points at a provider | `failed` | `a provider's own secret cannot point at a provider` |

- **Routes.** `PUT /v1/secrets/plugins/{plugin_id}/{key}` now accepts a provider pointer naming a loaded built-in plugin that declares `[provides.secrets]` (else `400 unknown_provider`), and refuses a provider pointer for a provider's own secret: `400 invalid_pointer`, `A provider's own secret cannot point at a provider.` A command whose `env` secret does not resolve is not run; through the API that is `409 plugin_not_ready` with `KEY: SENTENCE`.
- **Renewal.** A check that finds every declared secret of a plugin in its scope resolving, while that plugin is held in `needs_auth`, renews it as enabling does: `needs_auth` is cleared and its resources are due now.
- **The full check**, as the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout; judged by `cargo test`'s exit and the three other exits; `GATE BUSY` (exit 75): the same command again; known flakes as in plan 1.
- **Commits:** one per task, in the style of `git log`, ending with the session's co-author trailer. Never push, merge, amend or force.

## Decisions made while planning

1. **A secret named by a command's `env` that leaves `hosts` out has no hosts, also when the manifest has exactly one.** The design says "even when the manifest has no host or several"; with one host, binding it there would let a vault's device configuration be sent to the plugin's service if the plugin asked. A secret no command names keeps today's rule. If wrong: one line of `Manifest::parse`.
2. **The host refuses a secret with no hosts even under the loopback exemption** (tests), where today any declared secret may be sent: "the host refuses to put it in any request".
3. **The service reaches the manager through `PluginsView`, a weak handle** the daemon gives it with `SecretsService::connect` right after `PluginManager::start`. A provider resolution that begins before `connect` waits for it ("no run may resolve a secret before the service can reach the manager"); a manager that is gone counts as turned off.
4. **"No plugin named ID provides secrets"** when no loaded built-in plugin of that id declares the role, installed plugins included (only built-in plugins' commands run); **"NAME is turned off"** when it does but cannot run its commands now (the rule of `PluginManager::run_command`).
5. **A provider's output** is split into lines, each trimmed; empty lines are ignored; exactly one is the value, two or more are `printed more than one line` (also for more than 64 KiB).
6. **Exit codes** in `not_found_exit` and `signed_out_exit` are 1 to 255, and a code is in at most one list.
7. **`reference_label`** is filled with `Reference` by `Manifest::parse` when absent, so the overview never has to.
8. **The provider's command is checked (found, new enough) before each run** that memory does not answer; the overview's `usable` comes only from what runs nothing (turned off, command not found).
9. **A command whose `env` secret does not resolve** is `ManagerError::CommandSecret { key, sentence }`, answered as `409 plugin_not_ready` with `KEY: SENTENCE`: no new error code. Its text and its `Debug` name the key only, so it is safe to log as it is (the sentence can name what `secrets.toml` points at; changed in Task 3's review). The feedback plugin's own command has no `env`, so its paths do not change.
10. **Forgetting a provider plugin** (enabled, given settings, synced by hand) also drops what its references answered, so enabling the vault counts at once.
11. **Renewal is per plugin in the check's scope**; waking the intent queue after a check is plan 3's (it has no consumer before then).
12. **The guide.** Providers and command variables are documented in the Secrets section; outside it only what this plan would otherwise leave false changes: the two rows of the manifest rules table (`from_command.command`, a secret's `hosts`), the manifest example's `hosts` comment, and the secrets bullet of "Not built yet".

## Review Focus

1. **A vault signed out, then signed in.** Every plugin that points at it is `needs_auth` with `token: Fake Vault is not signed in`; after the sign-in, one check (its failures were remembered 30 s) clears `needs_auth` on all of them and they run, with no other step. (Task 5)
2. **A provider's secrets leaking:** its own secret on its argument list (it must be a variable only), in a plugin's HTTP request (it has no hosts), in a log or an event; the reference in a log; a failing provider's output in a sentence. (Tasks 1, 2, 4)
3. **A provider command that hangs, prints two lines, or prints too much.** Each fails with its sentence; after `timeout_secs` nothing it started is left running; half a secret is never used. (Tasks 2, 4)
4. **A loop of pointers:** a provider's own secret pointed at a provider is refused by the route and, written by hand, fails with its sentence; nothing waits on itself. (Task 4)
5. **A provider asked before the manager is connected, or while the vault plugin is disabled.** The first waits; the second is `Fake Vault is turned off`, and enabling the plugin counts at once. (Task 4)

---

### Task 1: The manifest: command variables, the `hosts` rule, and the secrets role

**Files:**
- Modify: `crates/plugin-protocol/src/manifest.rs` (`CommandDecl::env`, `Manifest::provides`, the new types, the checks in `parse`, the new `ManifestError` variants and their `rule()` sentences, the docs of `SecretDecl::hosts` and `SecretDecl::from_command`), `crates/plugin-protocol/src/lib.rs` (exports)
- Modify: `crates/plugin-host/src/services.rs` (`check_secret`)
- Test: `crates/plugin-protocol/tests/manifest.rs`, `crates/plugin-host/tests/http_policy.rs`

**Interfaces:**
- Produces:
  ```rust
  // CommandDecl gains
  /// Variable name to one of the manifest's secret keys: set whenever the
  /// daemon runs this command for this plugin, except to read its version or
  /// to install it.
  #[serde(default)] pub env: BTreeMap<String, String>,

  // Manifest gains
  /// The roles the plugin fills.
  #[serde(default)] pub provides: Provides,

  #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
  #[serde(deny_unknown_fields)] #[non_exhaustive]
  pub struct Provides { #[serde(default)] pub secrets: Option<SecretsRole> }

  #[serde(deny_unknown_fields)] #[non_exhaustive]
  pub struct SecretsRole {
      #[serde(default = "...")] pub reference_label: String,     // "Reference" when absent
      #[serde(default)] pub reference_example: Option<String>,
      /// The binding. After `parse` it is always `Some`.
      #[serde(default)] pub command: Option<SecretsCommand>,
  }

  #[serde(deny_unknown_fields)] #[non_exhaustive]
  pub struct SecretsCommand {
      pub name: String,
      #[serde(default)] pub args: Vec<String>,
      #[serde(default = "...")] pub timeout_secs: u32,            // 10
      #[serde(default)] pub not_found_exit: Vec<i32>,
      #[serde(default)] pub signed_out_exit: Vec<i32>,
  }
  impl SecretsCommand {
      /// `args` with the whole argument `{reference}` replaced by `reference`.
      pub fn args_for(&self, reference: &str) -> Vec<String>;
  }
  pub const REFERENCE_PLACEHOLDER: &str = "{reference}";
  pub const MAX_COMMAND_ENV: usize = 16;

  impl CommandDecl {
      /// `^[A-Za-z_][A-Za-z0-9_]{0,127}$`.
      pub fn is_valid_env_name(name: &str) -> bool;
      /// Starts with `SMITHAGENTS_`, `LD_` or `DYLD_`, or is `PATH` or `HOME`.
      pub fn is_reserved_env_name(name: &str) -> bool;
  }
  ```

  | New `ManifestError` | `Display` | `rule()` |
  | --- | --- | --- |
  | `BadCommandEnvName { command, name }` | `command {command:?}: env name {name:?} is not a variable name (a letter or _, then up to 127 letters, digits or _)` | `a command's env names a variable that is not valid` |
  | `ReservedCommandEnvName { command, name }` | `command {command:?}: env name {name:?} is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)` | `a command's env names a reserved variable` |
  | `TooManyCommandEnv(command)` | `command {command:?} sets more than 16 variables` | `a command's env sets more than 16 variables` |
  | `UnknownCommandEnvSecret { command, key }` | `command {command:?}: env names the secret {key:?}, which the manifest does not declare` | `a command's env names a secret the plugin does not declare` |
  | `CommandWithEnvAsSource { key, command }` | `secret {key:?}: from_command names {command:?}, which needs secrets of its own` | `a secret is printed by a command that needs secrets itself` |
  | `ProviderNeedsCommand` | `a secrets provider fulfilled by code needs a newer contract` | the same |
  | `ProviderUnknownCommand(name)` | `[provides.secrets.command] names {name:?}, which is not one of the manifest's commands` | `a secrets provider's command is not one the plugin declares` |
  | `ProviderReferenceArg` | `[provides.secrets.command] args must hold {reference} exactly once, as a whole argument` | `a secrets provider's arguments must hold the reference once, as a whole argument` |
  | `ProviderTimeout(secs)` | `[provides.secrets.command] timeout_secs {secs} is outside 1 to 60` | `a secrets provider's timeout is outside 1 to 60 seconds` |
  | `ProviderExitCodes` | `[provides.secrets.command] an exit code must be 1 to 255 and in only one of not_found_exit and signed_out_exit` | `a secrets provider's exit codes are not valid` |

  `reference_label` (at most 64) and `reference_example` (at most 128) are checked with `check_text` (`BadText`, fields `provides.secrets reference_label` and `provides.secrets reference_example`).
- `HostServices::check_secret` refuses a declared secret whose hosts are empty, for every request, also under the loopback exemption: `secret {key:?} is not allowed in any request`.

- [ ] **Step 1: Write the failing tests** (`crates/plugin-protocol/tests/manifest.rs`, with its `with` and `err` helpers; `VAULT` is the manifest of Global Constraints without its comments, with `id = "fake-vault"`, `name = "Fake Vault"`, `version = "0.1.0"`, `contract = 1`, `host = "in-process"` and no `hosts`)

  ```rust
  #[test]
  fn the_fake_vault_manifest_parses() {
      let m = Manifest::parse(VAULT).unwrap();
      assert_eq!(m.commands[0].env, BTreeMap::from([("FAKE_VAULT_CONFIG".into(), "config".into())]));
      assert!(m.secrets[0].hosts.is_empty(), "named by a command's env: no hosts");
      let role = m.provides.secrets.as_ref().unwrap();
      assert_eq!((role.reference_label.as_str(), role.reference_example.as_deref()), ("Path", Some("team/github-token")));
      let cmd = role.command.as_ref().unwrap();
      assert_eq!((cmd.name.as_str(), cmd.timeout_secs), ("fake-vault", 10));
      assert_eq!((cmd.not_found_exit.as_slice(), cmd.signed_out_exit.as_slice()), (&[3][..], &[4][..]));
      assert_eq!(cmd.args_for("team/x"), ["get", "team/x"]);
      let bare = VAULT.replace("reference_label = \"Path\"", "").replace("timeout_secs = 10", "");
      let m = Manifest::parse(&bare).unwrap();
      assert_eq!(m.provides.secrets.unwrap().reference_label, "Reference");
  }

  #[test]
  fn a_secret_only_a_command_uses_may_leave_its_hosts_out() {
      // with two manifest hosts, VAULT's `config` without hosts parses, hosts empty
      // with exactly one manifest host, it is still empty (Decision 1)
      // a secret no command names keeps the old rule: SecretHostsRequired with two hosts
  }

  #[test]
  fn each_broken_rule_is_refused_with_its_sentence() {
      for (text, want) in [
          (VAULT.replace("FAKE_VAULT_CONFIG = ", "\"1BAD\" = "), ManifestError::BadCommandEnvName { command: "fake-vault".into(), name: "1BAD".into() }),
          (VAULT.replace("FAKE_VAULT_CONFIG", "SMITHAGENTS_X"), ManifestError::ReservedCommandEnvName { command: "fake-vault".into(), name: "SMITHAGENTS_X".into() }),
          (VAULT.replace("FAKE_VAULT_CONFIG", "DYLD_INSERT_LIBRARIES"), ManifestError::ReservedCommandEnvName { command: "fake-vault".into(), name: "DYLD_INSERT_LIBRARIES".into() }),
          (VAULT.replace("FAKE_VAULT_CONFIG", "PATH"), ManifestError::ReservedCommandEnvName { command: "fake-vault".into(), name: "PATH".into() }),
          (VAULT.replace("= \"config\" }", "= \"nope\" }"), ManifestError::UnknownCommandEnvSecret { command: "fake-vault".into(), key: "nope".into() }),
          (VAULT.replace("args = [\"get\", \"{reference}\"]", "args = [\"get\"]"), ManifestError::ProviderReferenceArg),
          (VAULT.replace("\"{reference}\"]", "\"{reference}\", \"{reference}\"]"), ManifestError::ProviderReferenceArg),
          (VAULT.replace("\"{reference}\"]", "\"--ref={reference}\"]"), ManifestError::ProviderReferenceArg),
          (VAULT.replace("timeout_secs = 10", "timeout_secs = 61"), ManifestError::ProviderTimeout(61)),
          (VAULT.replace("timeout_secs = 10", "timeout_secs = 0"), ManifestError::ProviderTimeout(0)),
          (VAULT.replace("signed_out_exit = [4]", "signed_out_exit = [3]"), ManifestError::ProviderExitCodes),
          (VAULT.replace("not_found_exit = [3]", "not_found_exit = [0]"), ManifestError::ProviderExitCodes),
          (VAULT.replace("not_found_exit = [3]", "not_found_exit = [256]"), ManifestError::ProviderExitCodes),
          (VAULT.replace("[provides.secrets.command]\nname = \"fake-vault\"", "[provides.secrets.command]\nname = \"other\""), ManifestError::ProviderUnknownCommand("other".into())),
          (no_binding(VAULT), ManifestError::ProviderNeedsCommand),          // [provides.secrets.command] removed
      ] {
          let e = err(&text);
          assert_eq!(e, want, "{text}");
          assert!(!e.rule().contains('"'), "{}", e.rule());
      }
      // 17 variables on one command: TooManyCommandEnv("fake-vault")
      // a from_command naming fake-vault (which has env): CommandWithEnvAsSource { key, command }
      // [provides.hosts] (a role this build does not know): ManifestError::Toml
      // reference_label of 65 characters, a blank one, reference_example of 129: BadText
      assert_eq!(err(&no_binding(VAULT)).rule(), "a secrets provider fulfilled by code needs a newer contract");
  }

  // crates/plugin-host/tests/http_policy.rs
  #[tokio::test]
  async fn a_secret_with_no_hosts_is_sent_nowhere_not_even_to_loopback() {
      // a manifest whose `config` secret is named by a command's env and has no hosts,
      // StaticSecrets holding a value for it, the loopback policy:
      // a request with Auth::Bearer { secret: "config" } to the test server is refused
      // (HttpError::Denied naming the key, not the value) and the server saw no connection
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-protocol --test manifest fake_vault 2>&1 | head -20`.

- [ ] **Step 3: Write the declarations and the checks.** In `parse`: each command's `env` (names, reserved, at most 16) with the commands; after the secrets are read, each `env` value names one of them; the set of keys any command's `env` names decides the `hosts` rule; a `from_command` that names a command with `env` is refused; `[provides.secrets]` last (binding present, its command declared, the placeholder, the timeout, the exit codes, the two texts).

- [ ] **Step 4: Run them** — `cargo test -p smithagents-plugin-protocol` and `cargo test -p smithagents-plugin-host --test http_policy`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(plugin-protocol): command variables, secrets only commands use, and the secrets role`.

---

### Task 2: The plugin host: a command's secrets, and a provider's one line

**Files:**
- Modify: `crates/plugin-host/src/secrets.rs` (`set_command_env` gains the declared layer; `SecretSource::command_env`; a one-line output mode of `run_command`), `crates/plugin-host/src/commands.rs` (`run_with_secrets`, `run_provider`, `ProviderAnswer`), `crates/plugin-host/src/lib.rs`
- Test: `crates/plugin-host/tests/commands.rs`, `crates/plugin-host/tests/secrets.rs`

**Interfaces:**
- Consumes: Task 1's `CommandDecl::env`; plan 1's `set_command_env`, `Unresolved`, `resolve`.
- Produces:
  ```rust
  /// One snapshot of the daemon's environment without `SMITHAGENTS_*`, then
  /// `declared` (the variables a manifest's `env` names, set to their secrets'
  /// values), then `own` (which wins). No `SMITHAGENTS_*` name from either.
  pub(crate) fn set_command_env(cmd: &mut tokio::process::Command,
                                declared: &[(String, Secret)], own: &[(&str, &str)]);

  impl CommandFinder {
      /// `run`, with `secrets` as the declared layer.
      pub async fn run_with_secrets(&self, name: &str, run: CommandRun<'_>,
                                    secrets: &[(String, Secret)]) -> Result<Option<String>, CommandRunError>;
      /// A secrets provider's command: as `run_with_secrets`, but its answer is
      /// read whole (at most 64 KiB) and judged by lines.
      pub async fn run_provider(&self, name: &str, run: CommandRun<'_>,
                                secrets: &[(String, Secret)]) -> Result<ProviderAnswer, CommandRunError>;
  }
  #[derive(Debug)]
  pub enum ProviderAnswer { Value(Secret), Nothing, MoreThanOneLine }

  #[async_trait]
  pub trait SecretSource {
      /// The variables `decl` (a command of `plugin`) names in its `env`, each with
      /// its secret; or, for the first that does not resolve, its key and its sentence, apart.
      async fn command_env(&self, plugin: &PluginId, decl: &CommandDecl)
          -> Result<Vec<(String, Secret)>, (String, Unresolved)>;     // default, through `resolve`
      // get, resolve, forget as plan 1 left them
  }
  ```
- `check` and `install` pass no declared layer: the design gives a command its variables "except to read its version or to install it".

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/plugin-host/tests/commands.rs. The design's "while another thread sets one",
  // for a command given secrets and for a provider's command.
  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_command_given_secrets_sees_them_and_never_a_smithagents_variable() {
      // the setter thread of plan 1's race test, with names of this test only
      let declared = vec![("FAKE_VAULT_CONFIG".to_string(), Secret::new("cfg-5ecret")),
                          ("SMITHAGENTS_SNEAKY".to_string(), Secret::new("sneaky-5ecret"))];
      let own = [("FAKE_VAULT_CONFIG", "own-wins")];
      // 30 rounds: run_with_secrets("dump", .., &declared) with own = &[] ->
      //   the dump holds FAKE_VAULT_CONFIG=cfg-5ecret, PATH and HOME, no SMITHAGENTS_ name;
      // with `own` -> FAKE_VAULT_CONFIG=own-wins;
      // run_provider("dump-one", ..) the same, and `ps`-free: the value never on its argument list
      //   (the script writes "$@" to args.txt: it holds no "cfg-5ecret")
  }

  #[tokio::test]
  async fn a_provider_s_answer_is_one_line_or_why_not() {
      for (body, want) in [
          ("printf 'vault-5ecret\\n'", "Value(vault-5ecret)"),
          ("printf '\\n  vault-5ecret  \\n\\n'", "Value(vault-5ecret)"),
          ("exit 0", "Nothing"),
          ("printf 'a\\nb\\n'", "MoreThanOneLine"),
      ] { /* run_provider -> Ok(answer) matching `want` (the value through expose) */ }
      // exit 4 -> Err(Failed { status: Some(4) }); 70 000 bytes -> Err(TooMuchOutput);
      // `sleep 600` with a 1 s timeout -> Err(Timeout), and its process group is gone after (as the
      // install timeout test checks with `alive`)
      assert_eq!(format!("{:?}", ProviderAnswer::Value(Secret::new("v-5ecret"))), "Value(Secret(..))");
  }

  // crates/plugin-host/tests/secrets.rs
  #[tokio::test]
  async fn command_env_names_the_first_secret_that_does_not_resolve() {
      // a CommandDecl read from JSON with env {"A_VAR": "one", "B_VAR": "two"};
      // StaticSecrets with only `one`: Err(("two", Unresolved("nothing is configured for it")))
      // with both: Ok([("A_VAR", one), ("B_VAR", two)]) in the map's order
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test commands provider 2>&1 | head -20`.

- [ ] **Step 3: Write them** as under Interfaces. `run_command` gains a third output mode for `run_provider`: read at most 64 KiB, then split into lines as Decision 5 says. A `SMITHAGENTS_*` name in `declared` is left out (the manifest refuses one, but the environment is built the same whatever its caller).

- [ ] **Step 4: Run them** — `cargo test -p smithagents-plugin-host`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(plugin-host): a command is given its secrets as variables, and a provider answers one line`.

---

### Task 3: The manager runs a command with its secrets, and lends the service a view

**Files:**
- Modify: `crates/server/src/plugins/manager.rs` (`run_command`; `ManagerError::CommandSecret`; `PluginsView`; `PluginManager::view`), `crates/server/src/plugins/manager/commands.rs` (`missing_command` becomes `pub(crate)`), `crates/server/src/plugins/mod.rs` (exports), `crates/server/src/api.rs` (`From<ManagerError>`, `sync_plugin_resource`'s list)
- Test: `crates/server/tests/plugin_manager.rs`

**Interfaces:**
- Consumes: Task 2's `command_env`, `run_with_secrets`.
- Produces:
  ```rust
  // ManagerError gains
  /// A secret the command's `env` names does not resolve. The command did not run.
  /// Its text and `Debug` name the key only; only the 409 carries the sentence.
  #[error("the command's secret {key} did not resolve")]
  CommandSecret { key: String, sentence: String },  // API: 409 plugin_not_ready, `KEY: SENTENCE`

  /// What the secrets service may ask of the manager without keeping it alive.
  #[derive(Clone)]
  pub struct PluginsView(/* Weak<Inner> */);
  impl PluginsView {
      /// Whether the plugin `id`'s commands may run now, by `run_command`'s rule
      /// (loaded, allowed to run, enabled, not stopped, the manager not shut down).
      /// False for an unknown id and when the manager is gone.
      pub fn commands_usable(&self, id: &str) -> bool;
      /// Renews `id` as enabling does (`Live::reset`, sync rows saved, the
      /// scheduler woken, its status published) when it is held in `needs_auth`;
      /// whether it did.
      pub async fn renew_held(&self, id: &str) -> bool;
  }
  impl PluginManager { pub fn view(&self) -> PluginsView; }

  pub(crate) fn missing_command(decl: &CommandDecl, state: &CommandState) -> Option<MissingCommand>;
  ```
- `run_command` resolves the command's `env` with `command_env` before it runs anything, and runs with `run_with_secrets`. `command_state` and `install_command` are unchanged.

- [ ] **Step 1: Write the failing tests**

  ```rust
  #[tokio::test]
  async fn a_command_is_given_the_secrets_its_env_names_and_not_run_without_them() {
      // a built-in plugin "env-plug": [[commands]] name = "dump", env = { DUMP_TOKEN = "token" };
      // [[secrets]] key = "token" (no hosts); bin/dump writes `env` to a file and prints "done"
      let m = env.start_with(vec![builtin(manifest, rt)], secrets(&[("env-plug", "token", "env-5ecret")]), cfg).await;
      assert_eq!(m.run_command("env-plug", "dump", run_in(&[], work)).await.unwrap().as_deref(), Some("done"));
      assert!(dumped().lines().any(|l| l == "DUMP_TOKEN=env-5ecret"));
      // without the secret: Err(ManagerError::CommandSecret { key: "token", sentence: "nothing is configured for it" }),
      // and bin/dump did not run (the file is not written again)
      // command_state("env-plug", "dump") with a min_version: the version run's env has no DUMP_TOKEN
  }

  #[tokio::test]
  async fn the_view_says_whether_a_plugin_s_commands_may_run_and_renews_a_held_plugin() {
      // a built-in plugin with a resource and a secret nothing provides: after run_due it is NeedsAuth
      let view = m.view();
      assert!(view.commands_usable("signed"));
      assert!(!view.commands_usable("no-such"));
      // a source that now resolves it (a test source whose value can be switched on):
      assert!(view.renew_held("signed").await);
      assert_eq!(status(&m, "signed").await.state, PluginState::Ready);
      m.run_due().await;
      assert_eq!(rt.calls(), 3, "its resources were due at once");
      assert!(!view.renew_held("signed").await, "not held any more");
      m.set_enabled("signed", false).await.unwrap();
      assert!(!view.commands_usable("signed"));
      drop(m);   // and every other handle
      assert!(!view.commands_usable("signed"), "the view keeps nothing alive");
  }
  ```

  In `crates/server/tests/plugin_api.rs` (or wherever `sync_plugin_resource` is tested), nothing changes; `api.rs` maps `CommandSecret` to `409 plugin_not_ready` with `KEY: SENTENCE`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test plugin_manager command_is_given 2>&1 | head -20`.

- [ ] **Step 3: Write them** as under Interfaces.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test plugin_manager --test feedback_plugin`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): a plugin's command is run with its secrets, and the manager lends a weak view`.

---

### Task 4: The fake vault, and resolving a reference

**Files:**
- Create: `crates/server/tests/bin/fake-vault` (mode 0755), `crates/server/tests/common/vault.rs`, `crates/server/tests/secret_providers.rs`, `crates/server/src/secrets/provider.rs`
- Modify: `crates/server/tests/common/mod.rs` (`pub mod vault;`), `crates/server/src/secrets/mod.rs` (`connect`, provider pointers in `resolve`, `forget`, `overview().providers`, `set_pointer`'s checks), `crates/server/src/secrets/resolve.rs` (`Memory::remember`; a provider pointer no longer answers in `follow`), `crates/server/src/bin/smithagentsd.rs` (`connect` right after the manager starts), `crates/server/tests/secrets_api.rs` (the leak proof gains the provider's paths)

**Interfaces:**
- Consumes: Task 1's `SecretsRole`, Task 2's `run_provider` and `command_env`, Task 3's `PluginsView` and `missing_command`; plan 1's `SecretsService`, `Memory`, `Source`, `Outcome`.
- Produces:
  ```rust
  impl SecretsService {
      /// Given once, right after the manager starts. Until then a provider
      /// resolution waits; the overview shows every provider as turned off.
      pub fn connect(&self, plugins: PluginsView);
  }
  impl Memory {
      /// The memory and single flight of `follow`, around any resolution of
      /// `source`: a provider's run is remembered as a command's is.
      pub(crate) async fn remember(&self, source: &Source, run: impl Future<Output = Outcome>) -> Outcome;
  }
  // secrets::provider
  /// Resolves `reference` with the provider `provider`, by Global Constraints' rules and sentences.
  pub(crate) async fn resolve_reference(svc: &SecretsService, provider: &PluginId, reference: &str) -> Outcome;
  ```
- `Memory::follow` is given only variables and commands from here on: the service sends a provider pointer to `remember` with `resolve_reference` (except an unknown provider id, which is answered at once and not remembered). The provider's own secrets are resolved through the service's `resolve` (boxed, since the call is recursive; the own-secret rule keeps it one level deep). The command runs with `CommandRun { args: &binding.args_for(reference), cwd: <home>, env: &[], timeout: binding.timeout_secs }`.
- `forget(plugin)` also drops the remembered answers of every reference of `plugin` when it is a provider.
- The overview's `providers`: every loaded built-in plugin with `[provides.secrets]`, by id: `usable` false with `NAME is turned off` when `PluginsView::commands_usable` says no (or before `connect`), false with `NAME needs LABEL (COMMAND): not installed` when the finder does not find its command, else true and no message; `reference_label`, `reference_example` from the manifest.
- `set_pointer` with a provider pointer: for a plugin that is itself a provider, `InvalidPointer("A provider's own secret cannot point at a provider.")`; for a provider id that is no loaded built-in plugin with the role, `UnknownProvider(id)`.
- **`fake-vault`**, in the style of `fake-gh`'s header: its control directory is `FAKE_VAULT_DIR`, else `<directory of the script>/../vault`. Every run appends `"$*"` to `calls.log`, its environment to `env.log` and its working directory (`pwd -P`) to `cwd.log`; then, in this order: `hang` exists: writes its pid to `hang.pid` and sleeps 600 s as the same process; `fail`: prints `LEAK-vault-stdout` and `LEAK-vault-stderr` on the two streams and exits 1; `signed-out`: exits 4; `not-found`: exits 3; `two-lines`: prints `first` and `second`; else prints the file `value` (nothing when it is absent) and exits 0.
- **`common::vault`:** `FakeVault::new(root) -> FakeVault { bin, dir }` copies the script to `<root>/bin/fake-vault` and creates `<root>/vault`; `finder()`, `calls()`, `env_log()`, `cwd_log()`, `set(file, text)`, `clear(file)`; `pub const VAULT_MANIFEST: &str` (the Global Constraints' manifest with `id = "fake-vault"`, `name = "Fake Vault"`, `version = "0.1.0"`, `contract = 1`, `host = "in-process"`); `pub fn vault_plugin() -> LoadedPlugin` (built in, a runtime whose `sync` panics: a provider is never synced).

- [ ] **Step 1: Write the failing tests** (`secret_providers.rs`: a service over a scratch home with `FakeVault`'s finder, a manager started with the service as its source and `vault_plugin()` plus `jira-plug` (built in, one resource, `[[secrets]] token`, a counting runtime) and `other-plug`, then `svc.connect(m.view())`; `secrets.toml` holds `[fake-vault] config = { command = ["sh", "-c", "echo cfg-5ecret"] }` and `[jira-plug] token = { provider = "fake-vault", reference = "team/jira-token" }`)

  ```rust
  #[tokio::test]
  async fn a_reference_is_resolved_by_the_provider_s_command() {
      vault.set("value", "vault-5ecret\n");
      assert_eq!(value(&fx, "jira-plug", "token").await.as_deref(), Some("vault-5ecret"));
      assert_eq!(vault.calls(), ["get team/jira-token"]);
      assert!(vault.env_log().lines().any(|l| l == "FAKE_VAULT_CONFIG=cfg-5ecret"));
      assert!(!vault.env_log().lines().any(|l| l.starts_with("SMITHAGENTS_")));
      assert_eq!(vault.cwd_log().trim(), fs::canonicalize(&fx.home).unwrap().to_str().unwrap(), "run in the daemon's home");
      // remembered: a second resolution does not run it again
  }

  #[tokio::test]
  async fn each_answer_of_the_provider_has_its_state_and_sentence() {
      for (control, state, sentence) in [
          ("not-found", Empty, "Fake Vault has nothing at its reference"),
          ("signed-out", SignedOut, "Fake Vault is not signed in"),
          ("fail", Failed, "Fake Vault failed (exit status 1)"),
          ("two-lines", Failed, "Fake Vault printed more than one line"),
      ] {
          vault.set(control, "");
          let st = fx.check_one("jira-plug", "token").await;      // check({"plugin_id": "jira-plug"})
          assert_eq!((st.state, st.message.as_deref()), (state, Some(sentence)));
          vault.clear(control);
      }
      // no value file: Empty, "Fake Vault has nothing at its reference"
      // nothing printed a LEAK- line anywhere: overview JSON, events, the log capture
  }

  // Review Focus 3.
  #[tokio::test]
  async fn a_provider_that_hangs_is_stopped_after_its_timeout() {
      // VAULT_MANIFEST with timeout_secs = 1; `hang` set:
      // the state is Failed, "Fake Vault did not answer within 1 s", and the pid in hang.pid is gone
  }

  // Review Focus 5.
  #[tokio::test]
  async fn a_provider_that_cannot_be_reached_says_why() {
      // disabled: Unavailable "Fake Vault is turned off"; enabled again (which forgets it): ok at once
      // its command removed from bin: Unavailable "Fake Vault needs Fake Vault CLI (fake-vault): not installed"
      // its own secret's entry an env pointer to an unset A1_PROV_UNSET_V1:
      //   Unavailable "Fake Vault is not set up: the variable A1_PROV_UNSET_V1 is not set"
      // { provider = "no-vault", reference = "x" }: Unavailable "no plugin named no-vault provides secrets"
      // a provider id that is an installed plugin declaring the role: the same sentence
      // the overview: providers == [ProviderInfo { plugin_id: "fake-vault", name: "Fake Vault",
      //   usable, message, reference_label: "Path", reference_example: Some("team/github-token") }]
      //   in each of these cases, with usable and message as Task 4's Interfaces say
  }

  #[tokio::test]
  async fn a_provider_asked_before_the_manager_is_connected_waits_for_it() {
      // a service not yet connected: a resolution of jira-plug.token is still pending after
      // 100 ms (tokio::time::timeout); connect(m.view()); the same future then completes ok
  }

  // Review Focus 4.
  #[tokio::test]
  async fn a_provider_s_own_secret_cannot_point_at_a_provider() {
      // set_pointer("fake-vault", "config", provider fake-vault/x):
      //   Err(InvalidPointer("A provider's own secret cannot point at a provider.")), file unchanged
      // written by hand: [fake-vault] config = { provider = "fake-vault", reference = "x" }:
      //   config is Failed "a provider's own secret cannot point at a provider";
      //   jira-plug.token is Unavailable "Fake Vault is not set up: a provider's own secret cannot point at a provider"
      //   and the vault was never run (calls() empty); the whole test finishes within 5 s
  }

  #[tokio::test]
  async fn two_plugins_with_one_reference_run_the_provider_once() {
      // jira-plug.token and other-plug.token both { provider = "fake-vault", reference = "team/shared" },
      // fake-vault sleeping 0.3 s before it prints: tokio::join! of both resolutions, one line in calls.log
  }
  ```

  In `crates/server/tests/secrets_api.rs`, the leak proof's fixture gains `vault_plugin()` (connected) and its paths: `vault-5ecret` printed by the fake vault for a provider pointer set through `PUT`, `cfg-5ecret` the vault's own secret (from a hand-written command pointer), and a `fail` round. Absent from every answer, event, log line, `secrets.toml`, the database bytes and the `Debug` prints, and from the vault's `calls.log` (its arguments); present in the vault's `env.log` as `FAKE_VAULT_CONFIG=cfg-5ecret`, and in the loopback server's header for the plugin whose token points at the vault.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test secret_providers 2>&1 | head -20`.

- [ ] **Step 3: Write the script and the helper**, then `provider.rs`, `remember`, `connect`, and the service's changes as under Interfaces. In the daemon, `start_plugins` calls `secrets.connect(manager.view())` before it returns.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test secret_providers --test secrets --test secrets_api`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): a secret can point at a provider, which resolves its reference with a command`.

---

### Task 5: A check renews a held plugin, and the guide

**Files:**
- Modify: `crates/server/src/secrets/mod.rs` (`check`), `docs/plugins.md` (the Secrets section; outside it only what Decision 12 names)
- Test: `crates/server/tests/secret_providers.rs`

**Interfaces:**
- Consumes: Task 3's `PluginsView::renew_held`; Task 4's fixture.
- Produces: after a check has resolved its scope, every plugin of the scope whose declared secrets all resolved is renewed through `renew_held` (nothing happens to one that is not held). `check` keeps its signature.

- [ ] **Step 1: Write the failing test**

  ```rust
  // Review Focus 1.
  #[tokio::test]
  async fn one_check_after_signing_in_renews_every_plugin_that_waited_on_the_vault() {
      // jira-plug and other-plug, each with a resource, both tokens pointing at fake-vault
      vault.set("signed-out", "");
      m.run_due().await;
      for id in ["jira-plug", "other-plug"] {
          assert_eq!(status(&m, id).await.state, PluginState::NeedsAuth {
              missing: vec!["token".into()], message: "token: Fake Vault is not signed in".into() });
      }
      vault.clear("signed-out");
      vault.set("value", "vault-5ecret\n");
      m.run_due().await;
      assert!(matches!(status(&m, "jira-plug").await.state, PluginState::NeedsAuth { .. }), "held until asked");
      fx.svc.check(CheckScope::All).await.unwrap();       // the failure was remembered: a check runs it again
      m.run_due().await;
      for id in ["jira-plug", "other-plug"] {
          assert_eq!(status(&m, id).await.state, PluginState::Ready);
      }
      assert_eq!((jira_rt.calls(), other_rt.calls()), (1, 1), "each ran once, with no other step");
      // a check while the vault is still signed out renews nothing
  }
  ```

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-server --test secret_providers one_check 2>&1 | head -20`.

- [ ] **Step 3: Renew after a check** as under Interfaces.

- [ ] **Step 4: Write the guide.** In the Secrets section of `docs/plugins.md`: a "Providers" part (what a provider is, the fake vault's manifest as the example with `[provides.secrets]` and its binding, every rule of Global Constraints, the provider pointer, how a reference is resolved, the sentence table, that only a built-in plugin is a provider, that a provider's own secrets come from the machine, that the contract stays 1 and a provider fulfilled by code waits for a later one); a "A command's secrets" part (`[[commands]] env`, its name rule and reserved names, that a secret reaches a command only as a variable and not when its version is read or it is installed, the `hosts` rule, that a `from_command` may not name such a command); renewal after a check. Replace plan 1's sentence that a provider pointer is `unavailable` until a plugin provides secrets. In "Not built yet", the Keeper bullet becomes: a provider fulfilled by plugin code, an installed plugin as a provider, and a plugin for a real vault (the fake vault is the only provider). Outside the Secrets section, change only what Decision 12 names.

- [ ] **Step 5: Check the guide against the code** — `git grep -n -E 'provides\.secrets|not_found_exit|signed_out_exit|reference_label|timeout_secs' -- crates/plugin-protocol/src docs/plugins.md`. Expected: each in both.

- [ ] **Step 6: Run them** — `cargo test -p smithagents-server --test secret_providers`. Expected: PASS.

- [ ] **Step 7: Run the full check**, then commit — `feat(server): a check renews the plugins it finds signed in again, and the guide's providers`.

---

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" items this plan owns (a command's environment while another thread sets a variable, for a plugin's command with `env` and the provider's command; the vault signed out then signed in; a provider's own secret pointed at a provider; two consumers of one pointer; the three manifest refusals) and the Review Focus, and checks that `expose()` is called only in `services.rs` and `set_command_env`.
- Plans 3 and 4 are written later; nothing is pushed or merged.
