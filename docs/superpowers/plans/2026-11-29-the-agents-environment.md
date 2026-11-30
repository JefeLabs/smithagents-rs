# The Agent's Environment Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The owner names, per Workspace, the variables every agent's process is given, each as a pointer in `[agent_env]`; a turn, an intent's start and a polish pass get them resolved or are refused before anything is kept or made; what a turn prints is masked; and each Workspace's agents run under the sign-in assigned to that Workspace, with no sign-in variable inherited from the daemon overriding it.

**Architecture:** `secrets.toml` gains the table `[agent_env]`, read and written by plan 1's file module and resolved by the secrets service, which keeps a state per variable beside the plugins' secrets and answers `agent_env()` as an `AgentEnv` (names and `Secret`s). The agent service takes a source of agent environments as a seam, as it takes the limits monitor; it resolves at a message before the message is kept, the intent service before an agent is made and before a polish pass, and the result travels in `TurnRequest` and `StructuredRequest` to the harness. The harness builds the agent's process environment in the server's own `child_env` from one snapshot: the daemon's variables without `SMITHAGENTS_SECRET_*`, without the sign-in variables of the agent's program when the Workspace assigns that program a sign-in (Claude Code's are the only ones yet), then the named variables. A masking adapter on the turn's stream, and a pass over a polish pass's answer, replace every given value of eight bytes or more by `[NAME]` before anything is stored, published or logged.

**Tech Stack:** Rust stable (edition 2021), tokio, axum 0.8, serde, `toml_edit` (plan 1's), futures; nothing new.

**Spec:** `docs/superpowers/specs/2026-11-28-secrets-service-design.md` ("The agent's environment", "When a secret is resolved", "Routes", "How it is tested"). Built after plans 1 and 2 (`docs/superpowers/plans/2026-11-28-secrets-service.md`, `docs/superpowers/plans/2026-11-28-secret-providers.md`), whose types and names it uses as they define them, on the branch rebased onto `main` with resource and usage limits and several Workspaces merged.

## Scope

In this plan: `[agent_env]` in the file, on the wire and in the overview; its routes and client calls; the check of the agent environment; resolving at a message, at an intent's start and before a polish pass; the harness given its variables; the sign-in rule; masking; waking the queue after a secrets change; the owner's case of one sign-in per Workspace, proved end to end; the guides.

Not in this plan: the app's Secrets section (plan 4, `2026-11-29-secrets-in-the-app.md`); containers, a sign-in screen and a sign-in service (later parts of the roadmap); variables per repository or per agent (the file leaves room: `[repo_env.<repository id>]`); an agent's process given only the named variables. Nothing here may close them off.

## Global Constraints

- **The anti-goal.** No value is written to disk, logged, put in an event, a route's answer, an error message, a `Debug` output, the database or an agent's transcript as the daemon stores it. A value exists only as a `Secret`; its text is taken (`Secret::expose`) only in `crates/plugin-host/src/services.rs`, in the plugin host's `set_command_env`, in this plan's `child_env::agent_process_env` and in this plan's masking module. Messages name a variable, a state and a fixed sentence; never a value, a reference, a command's arguments or anything a command or an agent printed. A sign-in variable's value (a subscription token, an API key) is a credential like any other secret. **The log never holds text from `secrets.toml`** (plans 1 and 2 after plan 2's whole-branch review; the coordinator's ruling of 2026-11-29): not the variable or provider an `[agent_env]` entry POINTS to (`env = "…"`, `provider = "…"`), and not the variable it SETS either, which is a key of the file and could be a pasted token. A log line names a plugin or "the agent's environment", a state and a fixed sentence or a reason's class (`resolve::logged`, and the file module's `Reason::class`); the overview and the API's answers say which variable.
- **The log lines that exist already.** The daemon logs a failed start, a failed polish pass and a failed turn with the error as it is (`crates/server/src/intents.rs`, `queue.rs`, `service.rs`: find every `tracing` call that formats an error on those three paths). This plan's failures carry `[agent_env]` names and the secrets service's sentences, so each of those lines logs this failure's CLASS only (`the agent's environment could not be put together` and how many variables did not resolve), never its sentence: the error type that carries the sentence gets a method for the log's text, as plans 1 and 2 did, and the task that makes the failure has a test that writes a token-like name as an `[agent_env]` key, fails a start, a polish pass and a turn, and searches the WHOLE log for it.
- **The daemon's token** is never logged and never put in a URL.
- **Words.** SmithAgents; a Workspace, never a "Space"; an **agent runtime** is the machine or container where agents run, never a word for a daemon; a plugin's program is a **command**. The owner's own command-line tools are never named (`acme-cli`); the reference provider is the made-up `fake-vault`.
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names anywhere committed; docs use `/path/to/...`.
- **Tests** never run a real `claude`, `gh`, `git` host, `ssh`, `mise`, `agent-browser` or provider, never read a real token, never use the network beyond loopback, never capture the screen or launch the app. `claude` is `crates/server/tests/bin/fake-claude`; a test learns an agent's environment from the NAMES it records, and the values only of the variables the test names, which hold the test's own fake values. A variable a test sets in its own process has a name no other test uses (`A1_…`); a sign-in variable (`ANTHROPIC_API_KEY` and the rest) is set only in the environment of a daemon a test spawns, or in an injected snapshot, never in the test process. A test against a real daemon never asks for a check of everything (`{}`). A "no value in the log" assertion runs on a current-thread runtime, or says why every line of the code under test is logged on the test's thread: `crate::test_log` captures only that thread.
- **`unsafe_code` is forbidden.** Rust stable, edition 2021. No system software is installed. No new crate dependency.
- **`[agent_env]`.** The one table of `secrets.toml` that is not a plugin's (a plugin id has no `_`). Each key a variable's name, each value one of the three pointers. A name matches `^[A-Za-z_][A-Za-z0-9_]{0,127}$` and is not reserved: one starting with `SMITHAGENTS_`, `LD_` or `DYLD_`, `PATH` and `HOME` (`CommandDecl::is_reserved_env_name`, plan 2). At most 64. A variable has its entry and nothing else (no daemon variable, no plugin command). Every named variable is required. There is no literal form.
- **What an agent's process is given**, in this order, the later winning: (1) one snapshot of the daemon's environment without any `SMITHAGENTS_SECRET_*` variable, and without any of the variables of the agent program's sign-in rule (`SignInRule::variables`; Claude Code's rule is `CLAUDE_CODE_SIGN_IN`, the only program yet) when `[agent_env]` assigns that program a sign-in (Decision 1); (2) each variable of `[agent_env]`, set to its value, replacing an inherited one of the same name; (3) what the daemon sets itself (nothing in this plan; the agent programs part, E1, later adds `AGY_CLI_DISABLE_AUTO_UPDATE=true` for agy's processes, and keeps a sign-in variable of one program named in `[agent_env]` from the agents of another). Built with `env_clear` and one `env` per variable. Both a turn and a polish pass get it; git and every command the daemon runs get none of it.
- **The sign-in rule of an agent program** (`smithagents_core::secrets::SignInRule`: the variables that pick the program's account or where its requests go, and the variable that names its own folder). The rule is data: the code that applies it knows no program, so the agent programs part (E1) adds agy's and Codex's rules beside Claude Code's without changing that code. Claude Code's is the one constant `CLAUDE_CODE_SIGN_IN`: its `folder` is `CLAUDE_CONFIG_DIR`, and its `variables` are `CLAUDE_CODE_SIGN_IN_VARIABLES`, 19 names in three groups, from Claude Code's documentation pages as fetched on 2026-11-29:
  1. the provider switches: `CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`, `CLAUDE_CODE_USE_FOUNDRY`, `CLAUDE_CODE_USE_MANTLE`, `CLAUDE_CODE_USE_ANTHROPIC_AWS`, `CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD`;
  2. the credentials: `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CODE_OAUTH_REFRESH_TOKEN`, `AWS_BEARER_TOKEN_BEDROCK`, `ANTHROPIC_AWS_API_KEY`, `ANTHROPIC_FOUNDRY_API_KEY`, `ANTHROPIC_FOUNDRY_AUTH_TOKEN`, `ANTHROPIC_IDENTITY_TOKEN_FILE`, `ANTHROPIC_PROFILE`, `ANTHROPIC_FEDERATION_RULE_ID`;
  3. where requests go: `ANTHROPIC_BASE_URL`, `ANTHROPIC_CUSTOM_HEADERS`.

  `[agent_env]` assigns Claude Code a sign-in when it names one of them or `CLAUDE_CONFIG_DIR` (`assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name)`); then none of the 19 is inherited from the daemon, and only what `[agent_env]` names is set. Left inherited on purpose: the provider-specific addresses, regions and skip-auth switches (inert once the provider switches are gone), and `GOOGLE_APPLICATION_CREDENTIALS` and the general `AWS_*` variables (an agent's own tools use them). The daemon promises only that the assigned variables are set and the others of the list are not inherited; an `apiKeyHelper` in Claude Code's settings (the user's or a repository's) outranks an assigned subscription token, and the daemon cannot remove a settings key; nothing Claude Code prints says which account ran a turn, and the daemon does not check it.
- **When.** For each turn, when its message arrives, before it is kept; when an intent's agent is started, before anything of the start (repository checks aside) is made; before a polish pass starts. Never at the daemon's start.
- **Masking.** Every value given to a turn, of at least 8 bytes, is replaced by `[NAME]` wherever it appears exactly in the turn's assistant text (streamed and stored), tool lines, result text and failure messages, before any of it is stored, published or logged; the same in every string of a polish pass's answer and in its error messages. Streamed text is held back only while its end could be the start of a value.
- **Sentences** (exact; `NAME`, `SENTENCE`, `REASON`, `N` filled in):

  | Where | Text |
  | --- | --- |
  | one variable or several do not resolve | `the agent's environment could not be put together: NAME (SENTENCE); NAME (SENTENCE). See Settings, Secrets.` (one `NAME (SENTENCE)` per variable that does not resolve, by name) |
  | the file cannot be used | `the agent's environment could not be put together: secrets.toml cannot be used: REASON. See Settings, Secrets.` |
  | an intent's start | `last_start_error`: `could not start the agent: ` and the sentence above |
  | a polish pass | `polish pass N could not start: ` and the sentence above |
  | the file, a name breaks the rule | REASON `agent_env.NAME: this name is not a variable's name (a letter or _, then up to 127 letters, digits or _)` (not plan 1's `agent_env.NAME: a variable's name is …`, which an entry whose `env` names no variable keeps: the coordinator's ruling of 2026-11-29); the log's class `an agent variable's name is not valid` |
  | the file, a reserved name | REASON `agent_env.NAME: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)`; the log's class `an agent variable's name is reserved` |
  | the file, a 65th variable | REASON `agent_env has more than 64 variables`; the log's class the same (it names nothing the owner wrote) |
  | masking | `[NAME]` |

  A name in a file's sentence is shown as plan 1's `shown` shows it (64 characters, then `…`; control and format characters escaped). Each of the three new reasons is a variant of the file module's `Reason`, with its class beside its sentence, so while the file cannot be used the log line says `secrets.toml cannot be used: CLASS`, never `NAME`. A variable's failure is logged as `a variable of the agent's environment did not resolve: ` followed by `resolve::logged`'s text (such as `its entry's variable is not set`), with no field that names the variable.
- **Routes**, behind the token, errors `{"error", "message"}`:

  | Route | Answer |
  | --- | --- |
  | `PUT /v1/secrets/agent-env/{name}` (body: a pointer, as plan 1's PUT) | 200, the variable's `AgentVariable` after one resolution |
  | `DELETE /v1/secrets/agent-env/{name}` | 204 |
  | `POST /v1/secrets/check` `{"agent_env": true}` | 200, the overview, after resolving every variable |
  | `POST /v1/agents/{id}/messages`, `.../chat`, `POST /v1/intents/{id}/send` | 409 `agent_env_unresolved`, the sentence above |

  | Status | Code | Message |
  | --- | --- | --- |
  | 400 | `invalid_variable` | `A variable's name is a letter or _, then up to 127 letters, digits or _.` / `The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the daemon's: an agent's variable cannot have one.` / `A Workspace's agents are given at most 64 variables.` |
  | 404 | `variable_not_found` | `no variable of that name` |
  | 400 | `bad_request` | check: `the body must be {}, {"plugin_id": "<id>"} or {"agent_env": true}` |

  `invalid_pointer`, `unknown_provider`, `secrets_file_unusable` and `io_error` as plan 1 and 2 give them.
- **The wire:** `GET /v1/secrets` gains `"agent_env": [{"name", "origin", "state", "message", "checked_at"}]`, sorted by name. `agent_env` is a required member of the overview and of the check request, a change a peer relies on, and plan 1 merges into `main` on its own with protocol 5 (plan 1's decision 2): so Task 1 sets `smithagents_core::PROTOCOL` to the number on `main` plus one, which the coordinator sets again after the rebase.
- **Rulings made while plan 1 was built** (`.superpowers/sdd/2026-11-28-secrets-service/progress.md`): the plugin host's `set_command_env` stays the one builder of every command the plugin host runs; the service overrides `resolve` and never reaches the default; every write of `secrets.toml` runs under the service's one lock; a provider pointer's `Debug` shows its reference's length only; a plugin's own command that is not installed is not remembered.
- **The full check**, the last step before each task's commit, from the worktree's root: run only `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` means: run the same command again at once. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. A failing test is a real failure until shown otherwise; never load the machine on purpose.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the session's co-author trailer. Never push, merge, amend, force, `git reset --hard` or bare `git stash`.

## Decisions made while planning

1. **A sign-in assigned in `[agent_env]` is the only one the agent's process has** (the coordinator's ruling of 2026-11-29, on Claude Code's documentation pages themselves). The design says what the process inherits (everything but `SMITHAGENTS_SECRET_*`) and that a named variable replaces an inherited one of its name; it is silent on an inherited variable of another name that the agent's program ranks higher. Claude Code ranks, highest first, cloud-provider credentials when a provider switch is set, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY`, an `apiKeyHelper`'s output, `CLAUDE_CODE_OAUTH_TOKEN`, profile and federation credentials, then the stored login, which `CLAUDE_CONFIG_DIR` picks. So when `[agent_env]` names any of the 19 `CLAUDE_CODE_SIGN_IN_VARIABLES` or `CLAUDE_CONFIG_DIR`, none of the 19 is inherited from the daemon; only what `[agent_env]` names is set. When it names none, the process inherits as today. `CLAUDE_CONFIG_DIR` itself is inherited unless named (it also holds Claude Code's settings, history and plugins). The rule is applied as data, one `SignInRule` per agent program, passed by the program's harness; this plan builds Claude Code's only (the agent programs part, E1, adds agy's and Codex's).
   - **Why `ANTHROPIC_BASE_URL` and `ANTHROPIC_CUSTOM_HEADERS` are in the list:** an inherited gateway address or header would otherwise receive the Workspace's assigned credential. An owner who wants a gateway together with an assigned sign-in names `ANTHROPIC_BASE_URL` in `[agent_env]` too (a pointer to the daemon's own variable, `{ env = "ANTHROPIC_BASE_URL" }`), which sets it again.
   - **Left inherited on purpose:** the provider-specific addresses, regions and skip-auth switches (`ANTHROPIC_BEDROCK_BASE_URL`, `CLOUD_ML_REGION`, `CLAUDE_CODE_SKIP_BEDROCK_AUTH` and their kin), which are inert once the provider switches are gone; and `GOOGLE_APPLICATION_CREDENTIALS` and the general `AWS_*` variables, which an agent's own tools use.
   - **What it cannot do:** an `apiKeyHelper` in Claude Code's settings (the user's or a repository's) outranks an assigned subscription token, and the daemon cannot remove a settings key; and nothing in Claude Code's output says which account ran a turn.

   Cost if wrong: an unlisted variable that selects another account or address passes through, or an owner relying on an inherited key beside an assigned token loses it; the list is one constant (`CLAUDE_CODE_SIGN_IN_VARIABLES`) and the rule one function over a `SignInRule`.
2. **A missing agent-environment secret is a start failure, not a hold**, as the design says: the intent keeps its state, `last_start_error` says why, Send answers 409, and a queued intent is tried again at later passes. It is no `Hold` of the limits (it is not a limit, and `LimitsStatus` says nothing of it); the app already shows a start error ("The agent could not start: …"). Since `[agent_env]` is the Workspace's, every intent fails alike, so no intent behind a failing one could start instead. `IntentService::startable` is not touched: the resolution is the first step of `launch_agent`.
3. **Waking the queue:** the scheduler's pass runs on a `secrets_updated` event too, beside `agent_updated` and `agent_closed`. A check, a write or a changed file that changes a state publishes it, so an intent whose start failed for its environment starts after the check that finds it resolving, with no other step. A pass that fails again changes no state and publishes nothing, so it cannot loop.
4. **One resolution per start.** `launch_agent` resolves once and hands the `AgentEnv` to the agent's first message (`send_message_with`), so the environment cannot resolve for the start and fail for the brief, leaving an agent behind.
5. **The agent's process environment is built in `crates/server/src/child_env.rs`** (`agent_process_env` and `set_agent_env`), not by the plugin host's `set_command_env`: an agent keeps the daemon's other `SMITHAGENTS_*` variables (`SMITHAGENTS_HOME`) and the plugin host removes every one. Both build from one snapshot with `env_clear`. git keeps `remove_plugin_secrets` as it is (it is given nothing of `[agent_env]`, and nothing outside tests sets a `SMITHAGENTS_SECRET_*` variable while the daemon runs). Cost if wrong: git's removal keeps reading the environment twice.
6. **`TurnRequest` and `StructuredRequest` gain `env: AgentEnv`** and lose `PartialEq`/`Eq` (`TurnRequest` had them; nothing compares whole requests). `AgentEnv`'s `Debug` prints its names only; it has no `PartialEq`, no `Serialize`.
7. **A failed resolution is logged at `warn` only when its state or sentence differs from what was last found for that consumer, else at `debug`**, for plugin secrets and variables alike: a queued intent tried at every pass would otherwise log the same warning each time.
8. **The agent environment is resolved four at a time**, as a check resolves.
9. **The check body** takes `"agent_env": true` (false is the same as absent); a body with both `plugin_id` and `agent_env` is `bad_request`.
10. **`PUT .../agent-env/{name}` resolves the variable once**, as the plugin PUT does, and answers its status; `DELETE` answers 204 with nothing, as the design says.
11. **The owner's case is proved with real daemons**: two homes (two Workspaces), each `[agent_env]` giving `CLAUDE_CODE_OAUTH_TOKEN` from its own pointer, both daemons started with the same fake `CLAUDE_CODE_USE_BEDROCK` (a provider switch), `ANTHROPIC_API_KEY` (a credential) and `ANTHROPIC_BASE_URL` (the address); each agent's `fake-claude` records its own token and none of the three.
12. **The guides.** The agent's environment goes into the Secrets section of `docs/plugins.md`; `docs/workspaces.md` gains one short section, "A sign-in per Workspace", pointing to it.

## Review Focus

1. **A sign-in the daemon inherited overriding the Workspace's.** A daemon started with a provider switch, a credential or a gateway address (`CLAUDE_CODE_USE_BEDROCK`, `ANTHROPIC_API_KEY`, `ANTHROPIC_BASE_URL`) in its environment, and `[agent_env]` giving `CLAUDE_CODE_OAUTH_TOKEN`: the agent's process holds the token and none of the others; two Workspaces' agents each hold their own. (Tasks 4, 8) What no test can cover: an `apiKeyHelper` in Claude Code's settings still outranks the assigned token, and nothing in Claude Code's output says which account ran a turn; the guide says both.
2. **A value in what the daemon keeps:** an agent that prints its token (in text, split across two streamed pieces, in a tool line, a result, a failure), a polish pass that returns it, a fake-claude stderr line that holds it; the transcript, the events, the log, the database, a `Debug` print of a request. (Tasks 5, 6, 7, 8)
3. **A start that leaves something behind:** an intent whose variable does not resolve, on its first try and its tenth, leaves no agent, worktree or branch, and starts after a check passes with no other event. (Task 7)
4. **A refused message that is kept anyway**, or a turn that starts without a named variable: the message is not in the transcript and the next one starts a turn. (Task 6)
5. **A name the owner should not use:** `PATH`, `HOME`, `LD_PRELOAD`, `DYLD_INSERT_LIBRARIES`, `SMITHAGENTS_HOME`, a 65th variable, written by hand or through the route, refused with its sentence and nothing written. (Tasks 1, 3)

---

### Task 1: `[agent_env]` in the file and on the wire

**Files:**
- Modify: `crates/core/src/lib.rs` (`PROTOCOL`: the number on `main` plus one, which the coordinator sets again after the rebase; see Global Constraints, the wire), `crates/core/src/secrets.rs` (`AgentVariable`, `SecretsOverview::agent_env`, `CheckRequest::agent_env`, `SignInRule`, `CLAUDE_CODE_SIGN_IN_VARIABLES`, `CLAUDE_CODE_SIGN_IN`, `assigns_sign_in`), `crates/server/src/secrets/file.rs` (`AGENT_ENV`, the table's checks), `crates/server/src/secrets/mod.rs` (`unused` leaves `[agent_env]` out; the overview's new member, empty until Task 2)
- Test: `crates/core/src/secrets.rs`, `crates/server/src/secrets/file.rs`

**Interfaces:**
- Produces:
  ```rust
  // smithagents_core::secrets
  /// A variable of `[agent_env]`: where it points and how it was last found. Never its value.
  pub struct AgentVariable { pub name: String, pub origin: SecretOrigin, pub state: SecretState,
                             pub message: Option<String>, pub checked_at: Option<DateTime<Utc>> }
  // SecretsOverview gains, after `plugins`:  pub agent_env: Vec<AgentVariable>,
  // CheckRequest gains:  #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub agent_env: bool,
  /// The sign-in rule of one agent program: the variables that pick its account
  /// or where its requests go, and the variable that names its own folder. Data:
  /// another program's rule is another constant, not new code.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct SignInRule {
      pub variables: &'static [&'static str],
      pub folder: Option<&'static str>,
  }
  pub const CLAUDE_CODE_SIGN_IN_VARIABLES: [&str; 19] = [
      // Provider switches.
      "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY",
      "CLAUDE_CODE_USE_MANTLE", "CLAUDE_CODE_USE_ANTHROPIC_AWS", "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
      // Credentials.
      "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
      "AWS_BEARER_TOKEN_BEDROCK", "ANTHROPIC_AWS_API_KEY", "ANTHROPIC_FOUNDRY_API_KEY",
      "ANTHROPIC_FOUNDRY_AUTH_TOKEN", "ANTHROPIC_IDENTITY_TOKEN_FILE", "ANTHROPIC_PROFILE",
      "ANTHROPIC_FEDERATION_RULE_ID",
      // Where requests go: an inherited gateway would receive the assigned credential.
      "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS",
  ];
  /// Claude Code's sign-in rule: the 19 above, and its folder variable.
  pub const CLAUDE_CODE_SIGN_IN: SignInRule = SignInRule {
      variables: &CLAUDE_CODE_SIGN_IN_VARIABLES,
      folder: Some("CLAUDE_CONFIG_DIR"),
  };
  /// Whether naming `name` in `[agent_env]` assigns the program of `rule` a sign-in:
  /// one of `rule.variables`, or `rule.folder`.
  pub fn assigns_sign_in(rule: &SignInRule, name: &str) -> bool;

  // server::secrets::file
  pub(crate) const AGENT_ENV: &str = "agent_env";
  pub(crate) const MAX_AGENT_VARIABLES: usize = 64;
  // Entries keep `[agent_env]`'s variables as ("agent_env", NAME).
  ```
- `CLAUDE_CODE_SIGN_IN_VARIABLES`' doc says where the list comes from (Claude Code's documentation pages on authentication, environment variables, Amazon Bedrock, Google Vertex AI and Microsoft Foundry, as fetched on 2026-11-29), names its three groups and why the two address variables are in it, says what is left inherited on purpose (the provider-specific addresses, regions and skip-auth switches, inert without a provider switch; `GOOGLE_APPLICATION_CREDENTIALS` and the general `AWS_*` variables, which an agent's own tools use), and that it is the one place to change Claude Code's list. `SignInRule`'s doc says a rule is data, one per agent program, that the code applying it knows no program, and that this plan builds Claude Code's only.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/core/src/secrets.rs: OVERVIEW_JSON gains, after "plugins":
  //   "agent_env":[{"name":"GH_TOKEN","origin":{"kind":"provider","provider":"fake-vault","reference":"team/github-token"},"state":"signed_out","message":"Fake Vault is not signed in","checked_at":"2026-11-28T10:15:00Z"}]
  // and `the_overview_has_its_pinned_json_and_round_trips` covers it.
  #[test]
  fn the_check_body_names_the_agent_environment_and_the_sign_in_variables_are_known() {
      assert!(serde_json::from_str::<CheckRequest>(r#"{"agent_env":true}"#).unwrap().agent_env);
      assert_eq!(serde_json::to_string(&CheckRequest { plugin_id: None, agent_env: false }).unwrap(), "{}");
      assert_eq!(CLAUDE_CODE_SIGN_IN_VARIABLES.len(), 19);
      assert_eq!(CLAUDE_CODE_SIGN_IN.variables, &CLAUDE_CODE_SIGN_IN_VARIABLES[..]);
      assert_eq!(CLAUDE_CODE_SIGN_IN.folder, Some("CLAUDE_CONFIG_DIR"));
      for name in ["CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY",
                   "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS", "CLAUDE_CONFIG_DIR"] {
          assert!(assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name), "{name}");
      }
      // left inherited on purpose
      for name in ["GH_TOKEN", "NPM_TOKEN", "AWS_REGION", "AWS_ACCESS_KEY_ID", "GOOGLE_APPLICATION_CREDENTIALS",
                   "ANTHROPIC_BEDROCK_BASE_URL", "CLOUD_ML_REGION", "CLAUDE_CODE_SKIP_BEDROCK_AUTH"] {
          assert!(!assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name), "{name}");
      }
  }

  // crates/server/src/secrets/file.rs
  #[test]
  fn the_agent_environment_table_is_read_with_its_rules() {
      let entries = parse("[agent_env]\nGH_TOKEN = { provider = \"fake-vault\", reference = \"team/github-token\" }\n\
                           NPM_TOKEN = { env = \"WORK_NPM_TOKEN\" }\n").unwrap();
      assert_eq!(entries[&k("agent_env", "NPM_TOKEN")], Pointer::Env("WORK_NPM_TOKEN".into()));
      for (text, reason) in [
          ("[agent_env]\nPATH = { env = \"X\" }\n", "agent_env.PATH: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)"),
          ("[agent_env]\nHOME = { env = \"X\" }\n", "agent_env.HOME: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)"),
          ("[agent_env]\nLD_PRELOAD = { env = \"X\" }\n", "agent_env.LD_PRELOAD: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)"),
          ("[agent_env]\nDYLD_INSERT_LIBRARIES = { env = \"X\" }\n", "agent_env.DYLD_INSERT_LIBRARIES: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)"),
          ("[agent_env]\nSMITHAGENTS_HOME = { env = \"X\" }\n", "agent_env.SMITHAGENTS_HOME: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)"),
          ("[agent_env]\n\"1X\" = { env = \"X\" }\n", "agent_env.1X: this name is not a variable's name (a letter or _, then up to 127 letters, digits or _)"),
          ("[agent_env]\nGH_TOKEN = \"literal-5ecret\"\n", "agent_env.GH_TOKEN must be { env = ... }, { command = [...] } or { provider = ..., reference = ... }"),
      ] {
          let err = parse(text).unwrap_err();
          assert_eq!(err, reason, "{text:?}");
          assert!(!err.contains("literal-5ecret"));
      }
      // 64 variables parse; a 65th: "agent_env has more than 64 variables"
      // a plugin table named agent-env (a plugin id) is a plugin's, not this table
  }

  #[test]
  fn an_app_edit_of_the_agent_environment_keeps_the_rest_of_the_file() {
      // write_entry(Set { table: "agent_env", key: "GH_TOKEN", .. }) into a file with a plugin table
      // and comments: both are kept, the new table is a standard [agent_env]; removing its last key
      // removes the table, as for a plugin's
  }
  ```

  In `crates/server/tests/secrets.rs`: the overview's `unused` never lists an `[agent_env]` entry, and `agent_env` is empty (Task 2 fills it).

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core secrets` and `cargo test -p smithagents-server --lib secrets::file 2>&1 | head -30`.

- [ ] **Step 3: Write the types and the table's checks** as under Interfaces: in `document`, the table `agent_env` is read before the plugin-id check; each key is checked with `is_variable_name`, then `CommandDecl::is_reserved_env_name`, then the count, then its pointer as any entry's. `PROTOCOL` goes up as under Files.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-core` and `cargo test -p smithagents-server --lib secrets::`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): the agent environment table of secrets.toml, on the wire`.

---

### Task 2: The service resolves the agent environment

**Files:**
- Create: `crates/server/src/secrets/agent_env.rs` (`AgentEnv`, `AgentEnvSource`)
- Modify: `crates/server/src/secrets/mod.rs` (states per consumer, the overview's `agent_env`, `CheckScope::AgentEnv`, `agent_env()`, `set_variable`, `remove_variable`, `SecretsError`'s new variants, the logging rule of Decision 7)
- Test: `crates/server/tests/secrets.rs`, unit tests in `agent_env.rs`

**Interfaces:**
- Consumes: Task 1; plans 1 and 2's service, memory and provider resolution.
- Produces:
  ```rust
  // smithagents_server::secrets
  /// The variables an agent's process is given, each with its value, sorted by name.
  /// `Debug` prints the names only: `AgentEnv(["GH_TOKEN", "NPM_TOKEN"])`.
  #[derive(Clone, Default)]
  pub struct AgentEnv { /* Vec<(String, Secret)> */ }
  impl AgentEnv {
      pub fn new(vars: Vec<(String, Secret)>) -> AgentEnv;
      pub fn names(&self) -> impl Iterator<Item = &str>;
      pub fn get(&self, name: &str) -> Option<&Secret>;
      pub fn is_empty(&self) -> bool;
      pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Secret)>;
  }

  #[async_trait]
  pub trait AgentEnvSource: Send + Sync {
      /// Every variable of `[agent_env]`, resolved now (four at a time); or the
      /// sentence of Global Constraints. No file, or no table: an empty `AgentEnv`.
      async fn agent_env(&self) -> Result<AgentEnv, String>;
  }
  impl AgentEnvSource for SecretsService;

  pub enum CheckScope { All, Plugin(String), AgentEnv }      // All now covers the variables too

  // SecretsError gains
  #[error("{0}")] InvalidVariable(&'static str),          // 400 invalid_variable
  #[error("no variable of that name")] VariableNotFound,  // 404 variable_not_found

  impl SecretsService {
      /// Adds or replaces the variable; resolves it once; answers its status.
      pub async fn set_variable(&self, name: &str, input: &PointerInput) -> Result<AgentVariable, SecretsError>;
      /// Removes the variable; `VariableNotFound` when the file has no such entry.
      pub async fn remove_variable(&self, name: &str) -> Result<(), SecretsError>;
  }
  ```
- States are kept per consumer, a plugin's secret or a variable; a variable's origin is its entry's. `set_variable` checks, in order: the name (`InvalidVariable` with the name sentence, then the reserved sentence), the pointer (`InvalidPointer`), a provider pointer names a provider (`UnknownProvider`), the count (a new name as the 65th: `InvalidVariable` with the count sentence); then writes under the service's one lock (`FileUnusable`, `Io`). A failure of a variable is logged with the field `state` and `resolve::logged`'s class, never with the variable's name (a key of the file): the overview names it.

- [ ] **Step 1: Write the failing tests** (`crates/server/tests/secrets.rs`, its fixture)

  ```rust
  #[tokio::test]
  async fn the_agent_environment_is_every_variable_resolved_or_why_not() {
      assert!(fx.svc.agent_env().await.unwrap().is_empty(), "no file: no variables");
      std::env::set_var("A1_AGENT_ENV_V1", "one-5ecret");
      fx.write("[agent_env]\nA_ONE = { env = \"A1_AGENT_ENV_V1\" }\nB_TWO = { command = [\"sh\", \"-c\", \"echo two-5ecret\"] }\n", 0o600);
      let env = fx.svc.agent_env().await.unwrap();
      assert_eq!(env.names().collect::<Vec<_>>(), ["A_ONE", "B_TWO"]);
      assert_eq!(env.get("B_TWO").unwrap().expose(), "two-5ecret");
      assert_eq!(format!("{env:?}"), r#"AgentEnv(["A_ONE", "B_TWO"])"#);
      fx.write("[agent_env]\nA_ONE = { env = \"A1_AGENT_ENV_UNSET_V1\" }\nB_TWO = { command = [\"sh\", \"-c\", \"exit 3\"] }\n", 0o600);
      assert_eq!(fx.svc.agent_env().await.unwrap_err(),
          "the agent's environment could not be put together: A_ONE (the variable A1_AGENT_ENV_UNSET_V1 is not set); \
           B_TWO (its command failed (exit status 3)). See Settings, Secrets.");
      fx.write("[agent_env]\nA_ONE = { env = \"X\" }\n", 0o666);
      assert_eq!(fx.svc.agent_env().await.unwrap_err(),
          "the agent's environment could not be put together: secrets.toml cannot be used: it is writable by group or others. See Settings, Secrets.");
  }

  #[tokio::test]
  async fn the_overview_and_a_check_cover_the_variables() {
      // [agent_env] A_ONE (env, unset), B_TWO (command that echoes, logging its runs)
      // overview: agent_env == [A_ONE unchecked, B_TWO unchecked], origins env / command (args counted)
      // check(AgentEnv): A_ONE empty "the variable .. is not set", B_TWO ok with checked_at; the
      //   command ran once; check(Plugin("fixture-gh")) runs no command of [agent_env]; check(All) runs it again
      // a SecretsUpdated was published for each state that changed, and none for a check that changed none
  }

  #[tokio::test]
  async fn a_variable_is_set_and_removed_and_each_refusal_has_its_sentence() {
      let v = fx.svc.set_variable("GH_TOKEN", &PointerInput::Env { name: "A1_AGENT_SET_V3".into() }).await.unwrap();
      assert_eq!((v.name.as_str(), v.state), ("GH_TOKEN", SecretState::Empty));
      assert!(fx.read().contains("[agent_env]") && fx.read().contains("GH_TOKEN = { env = \"A1_AGENT_SET_V3\" }"));
      for (name, want) in [
          ("1X", "A variable's name is a letter or _, then up to 127 letters, digits or _."),
          ("PATH", "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the daemon's: an agent's variable cannot have one."),
          ("SMITHAGENTS_HOME", "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the daemon's: an agent's variable cannot have one."),
      ] { /* Err(InvalidVariable(want)); the file's bytes unchanged */ }
      // 63 more variables set: the 65th new name is InvalidVariable("A Workspace's agents are given at most 64 variables."),
      //   and replacing one of the 64 is accepted
      fx.svc.remove_variable("GH_TOKEN").await.unwrap();
      assert!(matches!(fx.svc.remove_variable("GH_TOKEN").await, Err(SecretsError::VariableNotFound)));
  }

  #[tokio::test]
  async fn a_repeated_failure_is_logged_at_warn_once() {
      // current-thread runtime; [agent_env] A_ONE = { env = "A1_AGENT_LOG_UNSET" }:
      // agent_env() three times: test_log holds one warn line "a variable of the agent's environment
      // did not resolve: its entry's variable is not set" with state=empty, and the repeats at debug
      // only; neither A_ONE nor A1_AGENT_LOG_UNSET nor "5ecret" anywhere in it
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test secrets agent 2>&1 | head -20`.

- [ ] **Step 3: Write `agent_env.rs` and the service's part** as under Interfaces. The sentence is built in `agent_env.rs`, the only place it is written.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test secrets` and `--lib secrets::`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): the secrets service resolves the agent environment`.

---

### Task 3: The agent environment's routes and client calls

**Files:**
- Modify: `crates/server/src/api.rs` (two routes; `POST /v1/secrets/check` reads `agent_env`; `From<SecretsError>` maps the two new variants), `crates/client/src/api.rs`
- Test: `crates/server/tests/secrets_api.rs`, `crates/client/tests/secrets.rs`

**Interfaces:**
- Consumes: Task 2.
- Produces:
  ```rust
  // routes: PUT and DELETE /v1/secrets/agent-env/{name}, as under Global Constraints
  impl Client {
      pub async fn set_agent_variable(&self, name: &str, pointer: &PointerInput) -> Result<AgentVariable, ClientError>;
      pub async fn remove_agent_variable(&self, name: &str) -> Result<(), ClientError>;
      pub async fn check_agent_env(&self) -> Result<SecretsOverview, ClientError>;
  }
  ```
- The PUT body is read as plan 1's plugin PUT reads it (a command pointer is `invalid_pointer`; a body that is not a pointer is `bad_request` with plan 1's fixed sentence). The mutating routes run `detached`. The client builds the path as `plugin_url` does (the name percent-encoded; an empty, `.` or `..` name answered as not found).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/secrets_api.rs
  #[tokio::test]
  async fn an_agent_variable_is_set_checked_and_removed_through_the_routes() {
      let url = "/v1/secrets/agent-env/GH_TOKEN";
      let (status, body) = fx.call(Method::PUT, url, Some(json!({"kind": "env", "name": "A1_API_AGENT_V1"}))).await;
      assert_eq!((status, &body["name"], &body["state"]), (StatusCode::OK, &json!("GH_TOKEN"), &json!("empty")));
      let (status, body) = fx.call(Method::POST, "/v1/secrets/check", Some(json!({"agent_env": true}))).await;
      assert_eq!((status, &body["agent_env"][0]["name"]), (StatusCode::OK, &json!("GH_TOKEN")));
      assert_eq!(fx.gh_runs(), Vec::<String>::new(), "no plugin secret was resolved");
      let (status, _) = fx.call(Method::DELETE, url, None).await;
      assert_eq!(status, StatusCode::NO_CONTENT);
      for (method, path, body, want, code) in [
          (Method::DELETE, url, json!(null), 404, "variable_not_found"),
          (Method::PUT, "/v1/secrets/agent-env/PATH", json!({"kind": "env", "name": "X"}), 400, "invalid_variable"),
          (Method::PUT, "/v1/secrets/agent-env/LD_PRELOAD", json!({"kind": "env", "name": "X"}), 400, "invalid_variable"),
          (Method::PUT, url, json!({"kind": "command", "program": "sh", "args": 1}), 400, "invalid_pointer"),
          (Method::PUT, url, json!({"kind": "provider", "provider": "no-vault", "reference": "x"}), 400, "unknown_provider"),
          (Method::POST, "/v1/secrets/check", json!({"plugin_id": "fixture-gh", "agent_env": true}), 400, "bad_request"),
      ] { /* status and code as listed, messages as Global Constraints; secrets.toml unchanged by a refusal */ }
  }

  // crates/client/tests/secrets.rs, against the real daemon (A1_CLIENT_AGENT_VAR set for it alone)
  #[tokio::test]
  async fn a_client_sets_checks_and_removes_an_agent_variable() {
      // set_agent_variable("NPM_TOKEN", env A1_CLIENT_AGENT_VAR) -> state Ok; check_agent_env() lists it Ok;
      // remove_agent_variable twice: Ok, then Api { status: 404, code: "variable_not_found" };
      // remove_agent_variable for "a/b", "..", "": Api { status: 404, .. }; the daemon's log holds no value
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test secrets_api agent 2>&1 | head -20`.

- [ ] **Step 3: Write the routes and the calls.**

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test secrets_api` and `cargo test -p smithagents-client --test secrets`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): routes and client calls for the agent environment`.

---

### Task 4: The agent's process is given its environment

**Files:**
- Modify: `crates/server/src/child_env.rs` (`agent_process_env`, `set_agent_env`), `crates/server/src/harness/mod.rs` (`TurnRequest::env`, `StructuredRequest::env`; `TurnRequest` loses `PartialEq, Eq`), `crates/server/src/harness/claude.rs` (`command` builds with `set_agent_env` and Claude Code's rule, `&CLAUDE_CODE_SIGN_IN`), `crates/server/src/harness/fake.rs`, `crates/server/src/service.rs` and `crates/server/src/polish.rs` (`env: AgentEnv::default()` for now), `crates/server/tests/bin/fake-claude` (its environment's names and the values it is asked for)
- Test: `crates/server/src/child_env.rs` (unit), `crates/server/tests/claude_harness.rs`

**Interfaces:**
- Consumes: Task 1's `SignInRule`, `CLAUDE_CODE_SIGN_IN`, `assigns_sign_in`; Task 2's `AgentEnv`.
- Produces:
  ```rust
  // harness
  pub struct TurnRequest { /* as before */ pub env: AgentEnv }          // Debug, Clone
  pub struct StructuredRequest { /* as before */ pub env: AgentEnv }

  // child_env
  /// What an agent's process is given, from `snapshot` (the daemon's environment,
  /// read once): without `SMITHAGENTS_SECRET_*`; without any of `rule.variables`
  /// when `given` names one that `assigns_sign_in(rule, _)`; then each of `given`,
  /// replacing an inherited variable of the same name. It knows no program: the
  /// harness of the agent's program passes that program's rule.
  pub(crate) fn agent_process_env(snapshot: impl IntoIterator<Item = (OsString, OsString)>,
                                  given: &AgentEnv, rule: &SignInRule) -> Vec<(OsString, OsString)>;
  /// `env_clear`, then `agent_process_env(std::env::vars_os(), given, rule)`, one `env` per variable.
  pub(crate) fn set_agent_env(cmd: &mut Command, given: &AgentEnv, rule: &SignInRule) -> &mut Command;
  ```
- `fake-claude` gains: `FAKE_CLAUDE_ENV_NAMES_FILE` (overwritten each run with its environment's names, one per line, never a value); `FAKE_CLAUDE_ENV_VALUES` (names separated by spaces) and `FAKE_CLAUDE_ENV_VALUES_FILE` (overwritten with `NAME=value` for those names only). Its header documents both, and says a test names only variables that hold its own fake values.
- `ClaudeCodeHarness::command` takes the request's `env` and calls `set_agent_env(&mut cmd, &env, &CLAUDE_CODE_SIGN_IN)` instead of `remove_plugin_secrets`; a turn and a structured run alike. Both functions stay in `child_env.rs`, callable by any harness, with no program named inside them.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/child_env.rs: an injected snapshot, never the process's environment
  #[test]
  fn an_assigned_sign_in_is_the_only_one_the_agent_has() {
      // One variable of each group of CLAUDE_CODE_SIGN_IN_VARIABLES: a provider switch, a credential, the base address;
      // and some that stay inherited on purpose.
      let snapshot = [("PATH", "/usr/bin"), ("HOME", "/path/to/home"), ("SMITHAGENTS_HOME", "/path/to/sa"),
                      ("SMITHAGENTS_SECRET_X__TOKEN", "plugin-5ecret"),
                      ("CLAUDE_CODE_USE_BEDROCK", "1"), ("ANTHROPIC_API_KEY", "api-5ecret"),
                      ("ANTHROPIC_BASE_URL", "https://gateway.invalid"), ("ANTHROPIC_AUTH_TOKEN", "auth-5ecret"),
                      ("CLAUDE_CODE_OAUTH_TOKEN", "inherited-5ecret"), ("CLAUDE_CONFIG_DIR", "/path/to/cfg"),
                      ("AWS_REGION", "eu-west-1"), ("CLOUD_ML_REGION", "europe-west1"), ("GH_TOKEN", "old")]
          .map(|(k, v)| (OsString::from(k), OsString::from(v)));
      let given = AgentEnv::new(vec![("CLAUDE_CODE_OAUTH_TOKEN".into(), Secret::new("assigned-5ecret")),
                                     ("GH_TOKEN".into(), Secret::new("new-5ecret"))]);
      let env: HashMap<_, _> = agent_process_env(snapshot.clone(), &given, &CLAUDE_CODE_SIGN_IN).into_iter().collect();
      assert_eq!(value(&env, "CLAUDE_CODE_OAUTH_TOKEN"), Some("assigned-5ecret"));
      assert_eq!(value(&env, "GH_TOKEN"), Some("new-5ecret"));
      for gone in ["CLAUDE_CODE_USE_BEDROCK", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN",
                   "SMITHAGENTS_SECRET_X__TOKEN"] {
          assert_eq!(value(&env, gone), None, "{gone}");
      }
      for kept in ["PATH", "HOME", "SMITHAGENTS_HOME", "CLAUDE_CONFIG_DIR", "AWS_REGION", "CLOUD_ML_REGION"] {
          assert!(env.contains_key(OsStr::new(kept)), "{kept}");
      }
      // Present when no sign-in is assigned: given only GH_TOKEN, CLAUDE_CODE_USE_BEDROCK, ANTHROPIC_API_KEY,
      //   ANTHROPIC_BASE_URL and the inherited CLAUDE_CODE_OAUTH_TOKEN pass as today; SMITHAGENTS_SECRET_X__TOKEN does not
      // Present again when named: given CLAUDE_CODE_OAUTH_TOKEN, CLAUDE_CODE_USE_BEDROCK ("1"),
      //   ANTHROPIC_API_KEY ("named-api-5ecret") and ANTHROPIC_BASE_URL ("https://named.invalid"): each holds the
      //   given value, ANTHROPIC_AUTH_TOKEN is still gone
      // given only CLAUDE_CONFIG_DIR: every CLAUDE_CODE_SIGN_IN_VARIABLES name is gone and CLAUDE_CONFIG_DIR is the given one
      // given nothing at all: the snapshot minus SMITHAGENTS_SECRET_*, as remove_plugin_secrets left it
      // another rule (a test's own, SignInRule { variables: &["A1_RULE_KEY"], folder: Some("A1_RULE_HOME") }),
      //   with the snapshot above plus A1_RULE_KEY ("inherited") and A1_RULE_HOME ("/path/to/old"):
      //   given A1_RULE_KEY ("given-5ecret"): A1_RULE_KEY is the given one, and CLAUDE_CODE_USE_BEDROCK,
      //   ANTHROPIC_API_KEY, ANTHROPIC_BASE_URL and CLAUDE_CODE_OAUTH_TOKEN are kept (only that rule's list is
      //   dropped); given only A1_RULE_HOME: A1_RULE_KEY is gone and A1_RULE_HOME is the given one
  }

  // crates/server/tests/claude_harness.rs (the test's own SMITHAGENTS_SECRET_A1_HARNESS__TOKEN set
  // in its process; FAKE_CLAUDE_ENV_* in the wrapper script)
  #[tokio::test]
  async fn a_turn_and_a_structured_run_get_the_named_variables_and_no_plugin_secret() {
      // TurnRequest with env { A1_GIVEN_VAR: "given-5ecret" }: the names file holds A1_GIVEN_VAR, PATH and
      // FAKE_CLAUDE_FIXTURE (the daemon's own) and no SMITHAGENTS_SECRET_ name; the values file (asked for
      // A1_GIVEN_VAR only) is "A1_GIVEN_VAR=given-5ecret"; the same for a StructuredRequest
      // format!("{req:?}") of both requests holds "A1_GIVEN_VAR" and no "5ecret"
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib child_env 2>&1 | head -20`.

- [ ] **Step 3: Write it** as under Interfaces; every construction of the two requests gets `env` (the service's and polish's an empty one until Tasks 6 and 7).

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --lib child_env` and `--test claude_harness`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): an agent's process is given its variables, and an assigned sign-in is the only one`.

---

### Task 5: Masking

**Files:**
- Create: `crates/server/src/secrets/mask.rs`
- Modify: `crates/server/src/secrets/mod.rs` (`mod mask;`)
- Test: unit tests in `mask.rs`

**Interfaces:**
- Consumes: Task 2's `AgentEnv`; `HarnessEvent`.
- Produces (crate-private):
  ```rust
  pub(crate) const MIN_MASKED_BYTES: usize = 8;
  /// The values given to one turn or pass, as `Secret`s, longest first. `Debug` names only.
  pub(crate) struct Masker { /* Vec<(String name, Secret)> */ }
  impl Masker {
      pub(crate) fn new(env: &AgentEnv) -> Masker;             // values of 8 bytes or more
      pub(crate) fn is_empty(&self) -> bool;
      /// Every exact occurrence of a value replaced by `[NAME]`.
      pub(crate) fn mask(&self, text: &str) -> String;
      /// Every string of `value`, object keys included.
      pub(crate) fn mask_json(&self, value: &mut serde_json::Value);
  }
  /// The turn's events with every value masked: assistant text is held back only
  /// while its end could be the start of a value, and what is held is given out,
  /// masked, before the next event of another kind and at the stream's end; an event
  /// with nothing to give out yet is not sent. Tool names and summaries, result
  /// text and failure messages are masked whole.
  pub(crate) fn masked_events(events: BoxStream<'static, HarnessEvent>, masker: Masker)
      -> BoxStream<'static, HarnessEvent>;
  ```
- With an empty `Masker`, `masked_events` returns the stream as it is.

- [ ] **Step 1: Write the failing tests**

  ```rust
  fn masker() -> Masker {
      Masker::new(&AgentEnv::new(vec![("GH_TOKEN".into(), Secret::new("ghx-12345-5ecret")),
                                      ("SHORT".into(), Secret::new("7-bytes")),
                                      ("NPM_TOKEN".into(), Secret::new("npm-5ecret-longer"))]))
  }

  #[test]
  fn every_occurrence_of_a_value_of_eight_bytes_or_more_is_masked() {
      let m = masker();
      assert_eq!(m.mask("a ghx-12345-5ecret b ghx-12345-5ecret"), "a [GH_TOKEN] b [GH_TOKEN]");
      assert_eq!(m.mask("7-bytes stays"), "7-bytes stays");
      assert_eq!(m.mask("npm-5ecret-longer"), "[NPM_TOKEN]");
      let mut v = json!({"title": "ghx-12345-5ecret", "items": ["x npm-5ecret-longer"], "ghx-12345-5ecret": 1});
      m.mask_json(&mut v);
      assert!(!v.to_string().contains("5ecret"), "{v}");
      assert_eq!(format!("{m:?}"), r#"Masker(["NPM_TOKEN", "GH_TOKEN"])"#);   // longest first
  }

  #[tokio::test]
  async fn a_value_split_across_two_pieces_is_masked_and_ordinary_text_is_not_held() {
      let events = vec![text("token: ghx-123"), text("45-5ecret done"), text("plain "), text("words"),
                        tool("Bash", "echo ghx-12345-5ecret"), completed(Some("ghx-12345-5ecret")),
                        failed("stderr: ghx-12345-5ecret")];
      let out: Vec<HarnessEvent> = masked_events(stream::iter(events).boxed(), masker()).collect().await;
      let joined: String = texts(&out);
      assert_eq!(joined, "token: [GH_TOKEN] doneplain words");
      assert!(!format!("{out:?}").contains("5ecret"), "{out:?}");
      // "plain " came out before "words" arrived: the third event out is AssistantText "plain "
      // a text whose end is "gh" (a value's start) is held until the next piece or a tool line
      // the order of non-text events is kept; a stream that ends while text is held gives it out
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib secrets::mask 2>&1 | head -20`.

- [ ] **Step 3: Write `mask.rs`** as under Interfaces. Replacement runs longest value first, so a value inside another is not cut; a held suffix is the longest one that is a proper prefix of a value, on a character boundary.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --lib secrets::`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): mask the values given to a turn in what it prints`.

---

### Task 6: A message is refused, or its turn runs with its variables, masked

**Files:**
- Modify: `crates/server/src/service.rs` (`set_agent_env`, `agent_env`, `ServiceError::AgentEnvUnresolved`, `send_message` and `send_message_with`, `run_turn` and `drive_turn` given the `AgentEnv`, the masked stream, the failure text masked), `crates/server/src/api.rs` (nothing new: 409 comes from `status_and_code`)
- Test: `crates/server/src/service.rs` (unit tests), `crates/server/tests/api.rs`

**Interfaces:**
- Consumes: Task 2's `AgentEnvSource`, Task 4's `TurnRequest::env`, Task 5's `Masker` and `masked_events`.
- Produces:
  ```rust
  impl AgentService {
      /// Connects the source of agent environments (the daemon does this before
      /// the scheduler starts). Without one, every turn is given no variables.
      pub fn set_agent_env(&self, source: Arc<dyn AgentEnvSource>);
      /// The agent environment now, or `AgentEnvUnresolved` with its sentence.
      pub(crate) async fn agent_env(&self) -> Result<AgentEnv, ServiceError>;
      /// `send_message` with an environment resolved already (an intent's start).
      pub(crate) async fn send_message_with(&self, id: AgentId, text: String, env: AgentEnv)
          -> Result<ChatMessage, ServiceError>;
  }
  // ServiceError gains
  /// A variable of the agent environment does not resolve: the message is not kept.
  #[error("{0}")] AgentEnvUnresolved(String),          // 409 "agent_env_unresolved"
  ```
- `send_message` takes the agent's reservation and its folder as today, then resolves the environment, and only then keeps the message and spawns the turn. The turn's stream is `masked_events(stream, Masker::new(&env))`; a harness error's text recorded as the failure is masked too.

- [ ] **Step 1: Write the failing tests** (unit tests in `service.rs`, with a test `AgentEnvSource` whose answer the test switches)

  ```rust
  #[tokio::test]
  async fn a_message_is_refused_and_not_kept_while_a_variable_does_not_resolve() {
      fx.svc.set_agent_env(Arc::new(source.clone()));
      source.fail("the agent's environment could not be put together: GH_TOKEN (Fake Vault is not signed in). See Settings, Secrets.");
      let err = fx.svc.send_message(agent.id, "hi".into()).await.unwrap_err();
      assert!(matches!(&err, ServiceError::AgentEnvUnresolved(s) if s.contains("GH_TOKEN (Fake Vault is not signed in)")));
      assert_eq!(err.status_and_code(), (StatusCode::CONFLICT, "agent_env_unresolved"));
      assert!(fx.messages(agent.id).await.is_empty(), "the refused message is not kept");
      assert!(fx.harness.requests().is_empty());
      assert!(!fx.svc.turn_in_flight(agent.id));
      source.give(&[("GH_TOKEN", "ghx-12345-5ecret")]);
      fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
      // the turn ran: the harness was given GH_TOKEN (requests()[0].env.get("GH_TOKEN") exposes the value)
  }

  // Review Focus 2.
  #[tokio::test]
  async fn what_a_turn_prints_is_masked_before_it_is_kept_or_published() {
      // FakeHarness scripted: AssistantText "token ghx-123", AssistantText "45-5ecret", ToolUse "Bash"/"echo ghx-12345-5ecret",
      // TurnCompleted result "ghx-12345-5ecret"; a second turn: Failed "stderr ghx-12345-5ecret"
      // every stored message, every TurnDelta and MessageAppended event: no "5ecret"; the reply reads
      // "token [GH_TOKEN]", the tool line "Bash: echo [GH_TOKEN]", the failure "Agent process failed: stderr [GH_TOKEN]"
  }
  ```

  In `crates/server/tests/api.rs`: `POST /v1/agents/{id}/messages` and `POST /v1/agents/{id}/chat` answer 409 `agent_env_unresolved` with the sentence while the fixture's source fails, and the transcript (`GET .../messages`) holds nothing.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib service::tests::a_message_is_refused 2>&1 | head -20`.

- [ ] **Step 3: Write it** as under Interfaces.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --lib service` and `--test api`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): a message is refused until the agent environment resolves, and its turn is masked`.

---

### Task 7: An intent's start, a polish pass, and the queue

**Files:**
- Modify: `crates/server/src/intents.rs` (`launch_agent` resolves first and uses `send_message_with`; `PassFailure::AgentEnv`; the passes resolve before their run and mask their answer and errors), `crates/server/src/polish.rs` (the requests take an `AgentEnv`), `crates/server/src/queue.rs` (`next_agent_update` wakes on `SecretsUpdated` too; its module doc), `crates/server/src/bin/smithagentsd.rs` (`start_plugins` before the scheduler; `service.set_agent_env(Arc::new(secrets.clone()))` before `Scheduler::start`)
- Test: `crates/server/tests/intents.rs`, `crates/server/tests/queue.rs`, `crates/server/tests/polish.rs` (or where pass failures are tested today)

**Interfaces:**
- Consumes: Task 6's `agent_env`, `send_message_with`; Task 5's `Masker`.
- Produces:
  - `launch_agent`, after loading the repository and before any check that runs git or makes anything: `agents.agent_env()`; a failure is `IntentError::Service(ServiceError::AgentEnvUnresolved(s))`, recorded by `start_reserved` as `could not start the agent: <s>` (its existing `agent_start_error`), answered by Send as 409 `agent_env_unresolved`.
  - `PassFailure::AgentEnv(String)`, whose `user_message(pass)` is `polish pass {pass} could not start: {sentence}`; the pass resolves before `run_structured`, gives the request its `env`, masks `result.value` with `mask_json` and a `HarnessError`'s message with `mask` before it is logged or kept.
  - The scheduler's pass runs on `EventKind::SecretsUpdated {}` as on an agent's update.

- [ ] **Step 1: Write the failing tests** (an `IntentService` and `Scheduler` over a `SecretsService` with a scratch home, `[agent_env] GH_TOKEN = { command = ["sh", "-c", "cat <value file>"] }`, the value file empty: `its command printed nothing`)

  ```rust
  // Review Focus 3.
  #[tokio::test]
  async fn an_intent_whose_environment_does_not_resolve_leaves_nothing_and_starts_after_a_check() {
      // Send on a Complete intent (git repository fixture): Err with code agent_env_unresolved;
      let intent = fx.intents.get(id).await.unwrap();
      assert_eq!(intent.state, IntentState::Complete);
      assert_eq!(intent.last_start_error.as_deref(), Some(
          "could not start the agent: the agent's environment could not be put together: GH_TOKEN (its command printed nothing). See Settings, Secrets."));
      // no open agent, no worktree folder under the home, no branch intent/<slug> in the repository
      // the same intent queued behind a running turn (queue limit 1): when the turn ends, and after nine
      //   more scheduler passes (run_pass), it is still Queued with that error, and nothing was made
      fx.write_value("ghx-12345-5ecret\n");
      fx.secrets.check(CheckScope::AgentEnv).await.unwrap();       // no kick, no other event
      // within PATIENCE: the intent is Sent, its agent exists, and its first message was given GH_TOKEN
  }

  #[tokio::test]
  async fn a_polish_pass_does_not_start_without_its_environment_and_its_answer_is_masked() {
      // the source fails: the intent's phase is Failed { pass: 1, message:
      //   "polish pass 1 could not start: the agent's environment could not be put together: GH_TOKEN (..). See Settings, Secrets." }
      //   and the harness got no structured request
      // the source gives GH_TOKEN; retry_polish: the structured request's env holds GH_TOKEN, the scripted
      //   answer's title "Fix ghx-12345-5ecret" is saved as "Fix [GH_TOKEN]"; a scripted HarnessError::Failed
      //   holding the value is logged without it (current-thread runtime, test_log)
  }
  ```

  In `crates/server/tests/queue.rs`: a `SecretsUpdated` event alone wakes a pass (a queued intent that can start, with every other trigger idle, starts after one is published).

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test intents environment 2>&1 | head -20`.

- [ ] **Step 3: Write it** as under Interfaces. In the daemon, move `start_plugins` (which makes the secrets service and connects it to the manager) above `IntentService::new`, and connect the agent service to it before the scheduler's first pass; say so in a comment beside the limits monitor's.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-server --test intents --test queue --test polish`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(server): an intent's start and a polish pass need the agent environment, and a change wakes the queue`.

---

### Task 8: One sign-in per Workspace, end to end, and the guides

**Files:**
- Modify: `crates/server/tests/daemon_process.rs` (two tests), `crates/server/tests/secrets_api.rs` (the proof that no value goes anywhere gains the agent's paths), `docs/plugins.md` (the Secrets section: "The agent's environment"), `docs/workspaces.md` (a section "A sign-in per Workspace")
- Test: the two named test files

**Interfaces:**
- Consumes: everything above.
- Produces: no new type.

- [ ] **Step 1: Write the tests**

  ```rust
  // crates/server/tests/daemon_process.rs. Review Focus 1: the owner's case.
  #[tokio::test]
  async fn each_workspaces_agents_run_under_its_own_assigned_sign_in() {
      // Two homes, `one` and `two` (two Workspaces), each with secrets.toml (0600):
      //   [agent_env]\nCLAUDE_CODE_OAUTH_TOKEN = { env = "A1_WS_<ONE|TWO>_TOKEN" }
      // Every daemon below is spawned (spawn_with_env, --git-bin <scratch>/no-such-git) with the same environment,
      // holding one variable of each group of CLAUDE_CODE_SIGN_IN_VARIABLES:
      //   A1_WS_ONE_TOKEN=fake-one-5ecret, A1_WS_TWO_TOKEN=fake-two-5ecret,
      //   CLAUDE_CODE_USE_BEDROCK=1 (a provider switch), ANTHROPIC_API_KEY=fake-api-5ecret (a credential),
      //   ANTHROPIC_BASE_URL=https://gateway.invalid (the address),
      //   FAKE_CLAUDE_FIXTURE=<a hello fixture>, FAKE_CLAUDE_ENV_NAMES_FILE=<scratch>/<name>-names,
      //   FAKE_CLAUDE_ENV_VALUES=CLAUDE_CODE_OAUTH_TOKEN, FAKE_CLAUDE_ENV_VALUES_FILE=<scratch>/<name>-values
      // In each: a plain folder, an agent, one message; the turn ends Done.
      const GROUPS: [&str; 3] = ["CLAUDE_CODE_USE_BEDROCK", "ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL"];
      assert_eq!(read(values_one).trim(), "CLAUDE_CODE_OAUTH_TOKEN=fake-one-5ecret");
      assert_eq!(read(values_two).trim(), "CLAUDE_CODE_OAUTH_TOKEN=fake-two-5ecret");
      for names in [names_one, names_two] {
          for gone in GROUPS {
              assert!(!lines(&names).contains(&gone), "absent when a sign-in is assigned: {gone}");
          }
          assert!(lines(&names).contains(&"FAKE_CLAUDE_FIXTURE"), "the daemon's own environment is inherited");
          assert!(!lines(&names).iter().any(|n| n.starts_with("SMITHAGENTS_SECRET_")));
      }
      // A third daemon whose secrets.toml names no sign-in variable: its agent's names hold all three of GROUPS (as today).
      // A fourth whose [agent_env] gives CLAUDE_CODE_OAUTH_TOKEN and names the three again, each a pointer to
      //   the daemon's own variable (`CLAUDE_CODE_USE_BEDROCK = { env = "CLAUDE_CODE_USE_BEDROCK" }` and so on):
      //   its agent's names hold all three again (the owner's way to keep a gateway with an assigned sign-in).
      // Each daemon's log, and the bytes of its database file and "-wal" file, hold no "5ecret".
  }

  #[tokio::test]
  async fn a_message_is_refused_by_a_real_daemon_while_its_sign_in_does_not_resolve() {
      // secrets.toml: [agent_env] CLAUDE_CODE_OAUTH_TOKEN = { env = "A1_WS_UNSET_TOKEN" } (not set for the daemon)
      // send_message -> Api { status: 409, code: "agent_env_unresolved", message:
      //   "the agent's environment could not be put together: CLAUDE_CODE_OAUTH_TOKEN (the variable A1_WS_UNSET_TOKEN is not set). See Settings, Secrets." }
      // messages(agent) is empty; fake-claude never ran (no names file)
  }
  ```

  In `crates/server/tests/secrets_api.rs`, the proof that no value goes anywhere gains: `[agent_env] GH_TOKEN` (an `env` pointer to `agent-5ecret` in `A1_API_LEAK_AGENT`) set through `PUT .../agent-env/GH_TOKEN`; a turn of a `FakeHarness` agent scripted to print `agent-5ecret` in its text (split in two pieces), a tool line, its result and, on a second turn, its failure; a polish pass whose scripted answer holds it. Absent: every answer, event, the transcript, the log capture, `secrets.toml`, the database bytes, `format!("{:?}")` of every `TurnRequest` and `StructuredRequest` the harness recorded. Present: `requests()[0].env.get("GH_TOKEN")` exposes `agent-5ecret`.

- [ ] **Step 2: Run them** — `cargo test -p smithagents-server --test daemon_process sign_in --test secrets_api`. Expected: PASS (each task before built what they prove; a failure here is a bug in the task that owns it).

- [ ] **Step 3: Write the guides.** In the Secrets section of `docs/plugins.md`, "The agent's environment": `[agent_env]` with the design's example (`GH_TOKEN` from the fake vault, `NPM_TOKEN` from a variable), the name rule and the reserved names, at most 64, every variable required, no literal form; what an agent's process is given, in order, and the sign-in rule (one rule per agent program, Claude Code's the only one yet) with Claude Code's 19 sign-in variables in their three groups and `CLAUDE_CONFIG_DIR`, why the gateway address and headers are among them, what is left inherited on purpose, and that an owner who wants a gateway with an assigned sign-in names `ANTHROPIC_BASE_URL` in `[agent_env]` too (`{ env = "ANTHROPIC_BASE_URL" }`); that turns and polish passes get them and git and commands do not; when they are resolved and what a refusal does (a message 409, an intent's start error, a failed polish pass, the queue tried again after a check); masking and its limits (exact values of 8 bytes or more; an agent that encodes or splits a value is not caught; what Claude Code writes to its own session files is Claude Code's); the two routes and `{"agent_env": true}`; and the known limits, stated plainly: an `apiKeyHelper` in Claude Code's settings (the user's or a repository's) outranks an assigned subscription token, and the daemon cannot remove a settings key; and nothing in Claude Code's output says which account ran a turn, so the daemon sets the assigned variables and does not check the account. In `docs/workspaces.md`, "A sign-in per Workspace": each Workspace's daemon reads its own `<home>/secrets.toml`; to run a Workspace's agents under their own subscription, give its `[agent_env]` a `CLAUDE_CODE_OAUTH_TOKEN` pointer (a token `claude setup-token` makes, behind a variable, a command or a provider; never the token itself in the file), or a `CLAUDE_CONFIG_DIR` holding that Workspace's own login; the daemon's own sign-in variables then do not reach its agents; a link to the Secrets section. Every daemon the app starts gets the app's environment, so two Workspaces point at two different variables (or commands), never at one.

- [ ] **Step 4: Check the guides against the code** — `git grep -n -E 'agent_env_unresolved|invalid_variable|variable_not_found|CLAUDE_CODE_OAUTH_TOKEN' -- crates/server/src crates/core/src docs`. Expected: each code in both the code and `docs/plugins.md`.

- [ ] **Step 5: Run the full check**, then commit — `test(server): each Workspace's agents run under their own sign-in, and the guides say how`.

---

## After the last task

- The whole-branch review reads the diff against the design's "Worth a test" items this plan owns (a message refused by a file with a mistake; an agent's process holding each named variable, the daemon's own and no `SMITHAGENTS_SECRET_*`; an intent that leaves nothing on its first and tenth try and starts after a check; a refused message not in the transcript; a value split across two pieces masked and a seven-byte one not) and the Review Focus, and checks that `Secret::expose` is called only where Global Constraints allow.
- Plan 4 (`2026-11-29-secrets-in-the-app.md`) follows in the same worktree. Nothing is pushed or merged.
