# Agent Providers, a Category of Plugin: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-11-30.** All nine tasks are built and merged into `main`, with the fixes of the whole-branch review. Three things differ from this document. The three manifests' `install` hints are mise's own names (`claude`, `codex`, `agy`), not the npm names Task 8 gives and Task 9's guide sentence repeats: a measurement recorded in the design showed that the npm hint for Claude Code installs a program that does not run. A plugin list whose caller gives up keeps running and keeps its answer. And under cargo a daemon finds the three programs only where a flag gives them (`SMITHAGENTS_NO_PROGRAM_LOOKUP` set to `1` in `.cargo/config.toml`), so that no test can run a real one.

**Goal:** Claude Code, agy and Codex are each a built-in plugin of the category "agent provider": declared by `[provides.agent]`, fulfilled by a command binding, listed with `"provides": ["agent"]`, their commands checked as every plugin command is (with the binding's fixed variables, and overridden by `--claude-bin`, `--agy-bin` and `--codex-bin`). No agent runs through any of it yet.

**Architecture:** The protocol crate learns the declaration (`AgentRole`: the sign-in rule, the default model, how plan windows are read) and its one binding (`AgentCommand`: adapter, command, plan-run arguments, fixed variables), with their rules. The plugin host's `CommandFinder` gains overrides (a command's name to a file, or to another name) and a version check given the caller's variables, and calls a version it cannot read `CommandState::UnknownVersion`. The plugin manager says each plugin's categories in its status, honours an agent provider only when its adapter is one the daemon has and no plugin before it claimed that adapter or its sign-in variables (the embedded plugins come first), drops an installed one, checks the bound command with its `fixed_env` and reads an unknown version as ready for it. Three manifests are embedded beside the feedback plugin's; the daemon's three flags become the finder's overrides. The harness, the agent service and the intent service are not touched: the harness still runs `--claude-bin` as today.

**Tech Stack:** Rust stable, edition 2021; serde, toml, thiserror, semver, tokio, axum; no new dependency.

**Spec:** `docs/superpowers/specs/2026-11-29-agent-programs-design.md`: read "Agent providers: a category of plugin", "Where a program must be" (the overrides, the version check given `fixed_env`, `UnknownVersion`, the flags, `command_overridden`), "What this changes in the plugin part (built)" (this plan takes the guide's items 1 to 7, the parenthesis of item 10, and the behaviours marked [1]), "How it is tested" (the flags; Agent providers), "Compatibility" and "Suggested split into plans", item 1. Context: `docs/plugins.md` ("The manifest", "Commands", "Host modes and discovery", "The API").

## Scope

In this plan: `[provides.agent]` and `[provides.agent.command]`, their rules, refusals and notes; the categories and the status's `provides`; the refusal of an installed plugin that declares the role; which agent providers the daemon honours and the `not_honoured` sentences of the others; the three built-in plugins `claude-code`, `agy` and `codex`; `CommandFinder`'s overrides, `check_with` and `install_with`; `CommandState::UnknownVersion`, read as `needs_setup` for every plugin that is not an agent provider and as `ready` for one; `--agy-bin` and `--codex-bin` beside `--claude-bin`, all three the overrides; the install route's `command_overridden`; the plugin guide's change set items 1 to 7.

Not in this plan (later plans of the design; nothing here may close them off): `AgentProgram`, `Effort`, the program of an agent or intent, `GET /v1/programs`, the program states, `installable`, the sign-in rules read from the manifests (plan 3); the program hold and plan windows per program (plan 4); agy's adapter and plan run (plan 5); the app (plan 6); Codex's adapter (plan 7, parked); mise installed when missing, Node.js, the install route's `GET` and `{"plugin", "installed"}` (plan 2); `[sign_in]` (the sign-in part's first plan).

## Global Constraints

- **The contract is designed apart from how it is fulfilled** (the owner's rule: plugins are not all command-line integrations). `[provides.agent]` (`AgentRole`) is the declaration; `[provides.agent.command]` (`AgentCommand`) is one binding, and a command is the only binding built. No field of `AgentRole`, no rule of it and no sentence about it names a process, a flag or an argument: those are the binding's (`adapter`, `command`, `plan_windows_args`, `fixed_env`). `sign_in_folder` is a variable naming a folder, which a binding without a process leaves out (the design's own reading of an HTTP binding). A plugin never starts an agent's process, never sees its environment and supplies no code: the binding names one of the daemon's compiled-in adapters.
- **No agent runs through it yet.** `ClaudeCodeHarness { bin: opts.claude_bin }` is built as today and every test that passes `--claude-bin` runs unchanged. The sign-in rule, the default model and the plan windows of the manifests are data nothing reads in this plan (plan 3 switches the reader of the sign-in rule; a test of Task 8 pins Claude Code's list equal, in its order, to `smithagents_core::secrets::CLAUDE_CODE_SIGN_IN_VARIABLES`, which the daemon applies today).
- **A real run of `claude`, `agy` or `codex` spends the owner's money: no test, no task step and no implementer ever runs one, also not with `--version`.** Never a real `mise`, `gh`, `agent-browser` or `ssh`, no network beyond loopback. The stand-ins: `crates/server/tests/bin/fake-claude` (with `--version` alone it prints `FAKE_CLAUDE_VERSION`, or exits 1 when that is unset, and records nothing), shell scripts a test writes into its own temporary folder (the `script` helpers of `crates/plugin-host/tests/commands.rs`, `crates/server/tests/feedback_plugin.rs` and `plugin_manager.rs`), `FakeCommands` (`crates/server/tests/common/feedback.rs`), and a path in the test's own folder that nothing makes. Every test this plan adds that checks a command gives its manager or finder the test's own folders (`CommandFinder::new(vec![dir])`), never `CommandFinder::default()`. **A daemon a test starts whose plugins, tools or catalog are read (by the test, or by the app's link when it connects) is started with `--claude-bin`, `--agy-bin` and `--codex-bin`**, each at a stand-in or at a path that does not exist (Task 7 states the rule and lists the places): otherwise it would run the machine's own programs for their version. **A forgotten flag is loud** (Task 7): a daemon that looks an agent provider's command up because no flag names it logs `smithagents_core::plugin::AGENT_COMMAND_LOOKED_UP` once, and every test home that owns a daemon's log fails when it is dropped if that line is there. The tests' shared helpers may have moved when Task 7 is built (into the crate `tools/test-support`, which the install-over-SSH plan's machine-side part brings; the coordinator's decision 88 merges it into `main` first): Task 7 then puts the flags, `no_agy_or_codex` and the drop check there, because the rule binds, not a list of today's files. A stand-in records only the variables a test names, never the whole environment (the developer's holds real credentials). Codex is parked: its manifest is embedded as the design gives it; nothing here needs a recording.
- **Every value of a built-in manifest is copied from the design**, never from memory: the three manifests are in Task 8, word for word. The design gives no `install.mise` for agy, no `default_model` for Claude Code or Codex, and no `sign_in_folder` for agy: so none is written.
- **Nothing that runs today stops running:** a home with the feedback and GitHub plugins, a daemon started with `--claude-bin`, every route's answer for a plugin that is not an agent provider (with the one new member `provides`), a plugin with a command whose version cannot be read (still `needs_setup`, `could not read its version`), the install route for every command no flag overrides. An older app ignores `provides`. Each task names the built behaviour it must leave as it is and the test that holds it.
- **The log** never holds a secret's value or text from `secrets.toml`, and gains no line holding a path under a person's home beyond what it logs today: a refused installed agent provider is logged in the form of every refused folder (`plugin rejected`, its directory and its reason, as `start_plugins` logs it today) or, when the manager drops one, with its id only; `command_overridden` and its log line name the flag, never the path; nothing logs an override's file.
- **Words.** SmithAgents. A **Workspace** is made in the app and never "runs on", "is on" or "moves to" a machine; where agents run is a **runtime**; a daemon is never a runtime. A plugin's command-line program is a **command**; a **tool** is an entry on the app's icon rail. An **agent provider** is a plugin that declares `[provides.agent]`; an **adapter** is the daemon's own code that runs one agent program, named by the binding. The categories' words are `context`, `agent`, `secrets` (and `runtime`, planned).
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names in anything committed; paths in docs are `/path/to/...`; made-up values look made up (`EXAMPLE_API_KEY`, `example-1.5-fast`).
- **No migration** (`crates/server/migrations` gains nothing), **no change of `smithagents_core::PROTOCOL`** (`provides` is a member an older client ignores; the part's one raise belongs to the plans that add routes and events). **No new crate dependency.** `unsafe_code` is forbidden. Nothing is installed on the machine; no global `rustup update`.
- **Shared files** (`docs/plugins.md`, `crates/server/src/bin/smithagentsd.rs`, the plugin manager, the app's and the client's test helpers) are edited exactly where each step says, adding at the end of what is extended; nothing is reordered or reformatted. When another build merges into `main` while this plan is built, `main` is merged into the branch between tasks.
- **Exact names:** `Provides::agent`, `AgentRole`, `AgentCommand`, `PlanWindows` (`InTurn`, `OwnRun`, `NotRead`; words `in_turn`, `own_run`, `none`); `ManifestError::{AgentNeedsCommand, AgentSignInVariable, AgentDefaultModel, AgentUnknownCommand, AgentPlanWindowsArgs, AgentFixedEnv}`; `ManifestNote::UnknownPlanWindows`; `CommandState::UnknownVersion`; `CommandOverride`, `OverrideTo`; `CommandFinder::{with_override, overridden, check_with, install_with}`; `InstallError::Overridden`; `PluginStatus::provides`; `smithagents_core::plugin::AGENT_COMMAND_LOOKED_UP`; `smithagents_server::plugins::{ADAPTERS, AgentProvider, CLAUDE_CODE_PLUGIN_ID, AGY_PLUGIN_ID, CODEX_PLUGIN_ID}`; `PluginManager::agent_providers`; `no_agy_or_codex`; the plugin ids `claude-code`, `agy`, `codex`; the adapters `claude_code`, `agy`, `codex`; the error code `command_overridden`.
- **Limits:** at most 32 sign-in variables; at most 8 `fixed_env` variables, each value 1 to 256 characters; `plan_windows_args` 1 to 16 arguments of 1 to 128 characters; a model 1 to 100 characters. A variable's name is `^[A-Za-z_][A-Za-z0-9_]{0,127}$` and not reserved (`CommandDecl::is_valid_env_name`, `CommandDecl::is_reserved_env_name`: `SMITHAGENTS_*`, `LD_*`, `DYLD_*`, `PATH`, `HOME`). A model is 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, not starting with `-`.
- **Sentences** (exact; `"WORD"` and `"NAME"` are the manifest's word as Rust's `{:?}` writes a string, quotes included, as the built notes write a role; `NAME` unquoted is a variable's name; `FLAG` is the flag as typed):

  | Where | Text |
  | --- | --- |
  | `AgentNeedsCommand`'s `rule()` and `Display` | `an agent provider fulfilled by code needs a newer contract` |
  | `AgentSignInVariable` | `an agent provider's sign-in variable is not a valid, unreserved name, or is named twice` |
  | `AgentDefaultModel` | `an agent provider's default_model is not a model name` |
  | `AgentUnknownCommand` | `[provides.agent.command] names a command the manifest does not declare, or one with env` |
  | `AgentPlanWindowsArgs` | `[provides.agent.command] plan_windows_args must be given with plan_windows = "own_run" only, as 1 to 16 plain arguments` |
  | `AgentFixedEnv` | `[provides.agent.command] fixed_env holds a name or a value that is not allowed` |
  | `ManifestNote::UnknownPlanWindows` | `[provides.agent] plan_windows is "WORD", which this build does not know, so no plan windows are read` |
  | `not_honoured`: an adapter this daemon does not have | `[provides.agent.command] names the adapter "NAME", which this daemon does not have, so it is unsupported here and provides no agent program` |
  | `not_honoured`: an adapter a plugin before it provides | `[provides.agent.command] names the adapter "NAME", which another plugin provides, so this one provides no agent program` |
  | `not_honoured`: a variable a provider before it names | `[provides.agent] names NAME, which is already another agent provider's sign-in variable, so this one provides no agent program` |
  | an installed plugin that declares the role (discovery's reason; the manager's log) | `plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built` |
  | `InstallError::Overridden`; 409 `command_overridden` | `this daemon was started with FLAG, so it runs that file; an install would not change what runs` |
  | `AGENT_COMMAND_LOOKED_UP`, logged at `info` with `plugin = <id>` | `an agent provider's command is looked up: no flag gives its file` |

- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` (exit 75): run the same command again at once. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. No known flaky test on `main`: a failing test is a real failure until shown otherwise; three unclean runs in a row, stop and report BLOCKED.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the co-author trailer your own session's instructions give. Never push, merge, amend, force, `git reset --hard` or `git stash` in any form.

## Decisions made while planning

The code on `main` (8b11517) is newer than the design's memory of it; where they differ the code wins.

1. **No migration and no protocol change.** The design expected its migrations at 0008 and 0009 and named `PROTOCOL` 5; `main` has migration 0008 (`0008_intent_origin_kind`) and `PROTOCOL` 7. This plan stores nothing and adds only a member an older client ignores, so it needs neither. Cost if wrong: none built depends on it; the part's raise comes with plan 3's routes.
2. **`Display` of the six new refusals is their `rule()` sentence.** The design gives the `rule()` sentences only; the older variants' `Display` names a key or host. These six quote nothing from the file, so the two are the same text. Cost if wrong: a manifest author who parses in a test learns the rule, not which variable broke it.
3. **`plan_windows` may be left out, and is then `none`**; `plan_windows_args` is "present" when the key is written at all, so `plan_windows_args = []` is refused (0 arguments) and so are arguments beside an unknown word (the design's rule: given with `own_run` only). The design's three manifests all give `plan_windows`; it does not say whether it is required. Cost if wrong: one `Option` becomes a required field.
4. **The unknown `plan_windows` word is a note of the protocol crate** (`ManifestNote::UnknownPlanWindows`, judged from the file like an unknown role); the three other `not_honoured` cases are the plugin manager's, which sees every plugin. Notes reach `not_honoured` in the built order: the manifest's, then the load notes (icon files), then the manager's agent sentence.
5. **The daemon's adapters are a constant in this plan**, `smithagents_server::plugins::ADAPTERS = ["claude_code", "agy", "codex"]` (the design's "fixed list", the wire names of `AgentProgram`), because `AgentProgram` comes with plan 3, which derives the list from `AgentProgram::ALL` and removes the constant. An adapter of the list is "had" whether or not this build can run it yet: that is plan 3's `unsupported`, not a load note.
6. **Which providers are honoured is decided once, at the manager's start, in load order** (embedded first, then built-in folders by id), whatever each plugin's enabled state: a disabled provider keeps its adapter and its variables, and a plugin that is not honoured claims nothing. `PluginManager::agent_providers()` answers the honoured ones (plan 3 reads it). A plugin that is not honoured still loads and still lists `"agent"` in `provides`: categories are what the manifest declares.
7. **An installed plugin that declares `[provides.agent]` is refused twice**: by discovery (the design's reason, logged as every refused folder) and, should a list bypass discovery, dropped by the manager at its start with the same sentence and the plugin's id, as `load_runtime` refuses an installed `dylib` that bypassed discovery.
8. **Overrides.** A flag's value equal to the command's own name is no override (it is each flag's default, so a daemon started without the flags overrides nothing, and `--claude-bin claude` is what runs today); a value holding `/` is a file, made absolute against the daemon's working directory at its start (the version check runs from `/`); any other value is a name looked up in place of the command's. An override is kept by `CommandFinder` with the flag that gave it, and both kinds refuse an install (`command_overridden`, the flag named, never the path). The design says a flag's file runs "as given, with no lookup and no check of who owns it": `find` answers it when it is a regular file (after links) with an execute bit, else nothing (so a missing path is `not installed`, and the folders are never searched instead). The harness keeps the flag's value as given, as today. So for a RELATIVE value the check and the harness can mean two files (the harness runs it from the agent's folder): accepted here, since the state is advice and the tests pass absolute paths; plan 3, which makes the harness run the file the check found, owns it.
9. **`check_with` and `install_with` beside `check` and `install`.** The design says `check` "takes the caller's variables"; adding the `_with` forms keeps the dozens of callers and tests of `check`/`install` as they are (each is the `_with` form with no variables). `install_with`'s variables reach only the check after the install, never mise.
10. **`MissingReason` keeps its one variant, `NotFound`**, so every `Missing { reason: MissingReason::NotFound }` match stays as written; `UnreadableVersion` goes, as the design says.
11. **`UnknownVersion` is read as ready for the command an agent provider's binding names**, decided from the manifest's declaration (each built-in provider has one command); any other command of any plugin keeps `could not read its version`. `command_state` answers the raw state (`UnknownVersion`).
12. **`PluginStatus` is the core crate's**, so `crates/core/src/plugin.rs` gains `provides` (last on the wire, `#[serde(default)]`), and the four struct literals that build a status (`core` event test, the server's status, two app test helpers) gain the member. The rest of the app is not touched.
13. **The guide gains a section of its own, "Agent providers"**, after "Commands" (the declaration, its binding, the rules, the three built-in manifests, the flags), and the Contents line its link; every other item of the change set goes exactly where the design names it.
14. **The embedded list keeps `feedback` first** (`feedback`, `claude-code`, `agy`, `codex`), so `embedded_plugins()[0]` stays the feedback plugin for the tests that index it.
15. **Plans 1 and 2 may merge in either order** (the design's words). If this one merges first, Install of Claude Code or Codex with mise present runs `mise use --global npm:…` without first making sure of Node.js, and fails with mise's exit status where Node.js is missing, as the feedback plugin's `npm:agent-browser` does today; plan 2 adds Node.js. The design's "touch different code" is not so: both plans change `CommandFinder::install`, `InstallError`, `install_error` and the guide's Installing bullet and error codes, and plan 2's new `GET …/install` must refuse `command_overridden` too. Whichever merges second wires `Overridden` into plan 2's `install_plan` and its `GET`, keeping the order `no_installer`, then `command_overridden`, then mise.
16. **A model name is ASCII** (letters, digits and `. _ : / @ [ ] -`), where the design says "letters": it reaches `--model` as one argument, and every recorded slug is ASCII. Plan 3's `invalid_model` sentence should then say "ASCII letters".
17. **Listing the plugins settles them at once** (S7 of the pre-flight scan, Task 6). Read in the manager: `status::status` holds no lock across an `.await` (a plugin's `Live` is a `std` mutex taken only inside blocks, documented "Never held across an `.await`"; the command check's cache is per plugin, with its epoch), the plugin map is fixed after the start, and `futures` is already a dependency (`manager/run.rs`). So `PluginManager::list` awaits every plugin's status together with `futures::future::join_all`, which keeps the order: three version checks of a second each cost the listing about a second, not three. Nothing about how the manager locks or orders its state changes. `catalog()` stays one plugin after another (nothing in the app reads it). And `status::tools` skips the command check of a plugin that declares no `[[tools]]` (it returns no tool whatever the state), so a connect no longer checks each program twice.
18. **The tripwire's sentence is a constant of the core crate**, `smithagents_core::plugin::AGENT_COMMAND_LOOKED_UP`, so the daemon and every test home (in `crates/app`, `crates/client`, `crates/server` or `tools/test-support`) read one text, never a copy. It is logged once per plugin per daemon run, at the manager's every look-up of an agent provider's bound command with no override (a status read's check, `command_state`, and an install's check after mise).

## Review Focus

1. **A real agent program run by a test.** A test-started daemon whose plugins are listed (by the test, or by the app's link at connect) checks every agent provider's command, so without the flags it would run the developer's own `claude`, `agy` and `codex --version`. Every such start gets the three flags (Task 7), the end-to-end test of the packed plugins shows agy and Codex `not installed`, proof that nothing on the machine was found (Task 8), and a forgotten flag fails the test whose home owns the daemon's log (Task 7's tripwire). What the tripwire does not catch: a daemon whose log no test home owns (started by hand with `Command::new` and no drop check), and an in-process manager (there the finder is the test's own folder, by the rule above, so no real program can be found).
2. **A version line that cannot be read.** `gh` and a secrets provider's command stay `needs_setup` (`could not read its version`); an agent provider's command is `ready`; the same unreadable command declared by a plain plugin beside it is `needs_setup` (Tasks 2, 6).
3. **A flag's value.** A relative path, a missing file, a file that is not executable, a link, a file others can write, a bare name equal to the command, another bare name, an empty value: each is what Decision 8 says, an install is refused naming the flag and never the path, and a missing path is never replaced by a lookup (Tasks 3, 7, 8).
4. **A plugin claiming what another has.** A plugin folder named `claude-code`, `agy` or `codex`; a built-in folder plugin binding `claude_code` or naming `ANTHROPIC_API_KEY`; an installed plugin declaring `[provides.agent]`: refused, or loaded and not honoured with its sentence, or not loaded and not listed (Tasks 5, 8).
5. **The file's text shown back.** An adapter or a `plan_windows` word holding a line break, a bidi mark or 5,000 characters: `not_honoured` is one cleaned line of at most 1 KiB; a refusal quotes nothing from the file (Tasks 1, 5).

---

### Task 1: `[provides.agent]` and its binding in the manifest

**Files:**
- Modify: `crates/plugin-protocol/src/manifest.rs` (`Provides` gains `agent` after `secrets`; new `AgentRole`, `AgentCommand`, `PlanWindows` after `SecretsCommand`'s impl; six `ManifestError` variants at the end of the enum and their `rule()` arms; `ManifestNote::UnknownPlanWindows`; a `check_agent_role` called at the end of `Manifest::parse`, after the secrets role's check; the unit test `the_rule_sentences_state_the_limits_in_force` gains a row)
- Modify: `crates/plugin-protocol/src/lib.rs` (the exports; the crate doc's lists of types that can gain fields and enums that can gain variants)
- Test: `crates/plugin-protocol/tests/manifest.rs` (new tests at the end; `a_manifest_without_the_new_declarations_has_none` and `unknown_keys_are_rejected_at_every_level` each gain lines)

**Interfaces:**
- Produces:
  ```rust
  // smithagents_plugin_protocol (manifest.rs), exported from lib.rs
  pub struct Provides {
      pub secrets: Option<SecretsRole>,
      /// `[provides.agent]`: the plugin provides an agent program.
      #[serde(default)]
      pub agent: Option<AgentRole>,
  }

  /// The agent role, the declaration: what is provided (an agent program, its
  /// sign-in rule, its default model, how its plan windows are read), never
  /// how. Only a built-in plugin may declare it.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[serde(deny_unknown_fields)]
  #[non_exhaustive]
  pub struct AgentRole {
      /// The variables that pick the program's account or where its requests go.
      #[serde(default)] pub sign_in_variables: Vec<String>,
      /// The variable that names the program's own folder of sign-in and settings.
      #[serde(default)] pub sign_in_folder: Option<String>,
      /// The model given when the runtime names none.
      #[serde(default)] pub default_model: Option<String>,
      /// `in_turn`, `own_run` or `none` (the default); see [`AgentRole::windows`].
      #[serde(default)] pub plan_windows: Option<String>,
      /// The binding. After [`Manifest::parse`] it is always `Some`.
      #[serde(default)] pub command: Option<AgentCommand>,
  }
  impl AgentRole {
      /// How its plan windows are read: `NotRead` when `plan_windows` is left
      /// out or is a word this build does not know (which `Manifest::notes` names).
      pub fn windows(&self) -> PlanWindows;
      /// Its sign-in variables in order, then its folder variable.
      pub fn sign_in_names(&self) -> impl Iterator<Item = &str> + '_;
      /// 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, not starting with `-`.
      pub fn is_model_name(text: &str) -> bool;
  }

  /// `[provides.agent.command]`: the binding, by one of the manifest's
  /// commands, run by the daemon's compiled-in adapter `adapter`.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[serde(deny_unknown_fields)]
  #[non_exhaustive]
  pub struct AgentCommand {
      pub adapter: String,
      /// The `name` of one of the manifest's `[[commands]]`, one without `env`.
      pub command: String,
      /// The arguments of the run that reads the plan windows (`own_run` only).
      #[serde(default)] pub plan_windows_args: Option<Vec<String>>,
      /// Set on every process the daemon starts of this command, its version
      /// check included.
      #[serde(default)] pub fixed_env: BTreeMap<String, String>,
  }

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  #[non_exhaustive]
  pub enum PlanWindows { InTurn, OwnRun, NotRead }
  impl PlanWindows {
      pub const ALL: [PlanWindows; 3];          // InTurn, OwnRun, NotRead
      pub fn name(self) -> &'static str;        // "in_turn", "own_run", "none"
      pub fn parse(word: &str) -> Option<PlanWindows>;
  }

  // ManifestError gains (each Display = its rule(), Global Constraints' sentences):
  AgentNeedsCommand, AgentSignInVariable, AgentDefaultModel,
  AgentUnknownCommand, AgentPlanWindowsArgs, AgentFixedEnv,
  // ManifestNote gains:
  UnknownPlanWindows { word: String },
  ```
- Private constants beside them: `MAX_SIGN_IN_VARIABLES = 32`, `MAX_FIXED_ENV = 8`, `MAX_FIXED_ENV_VALUE_CHARS = 256`, `MAX_PLAN_WINDOWS_ARGS = 16`, `MAX_PLAN_WINDOWS_ARG_CHARS = 128`, `MAX_MODEL_CHARS = 100`.
- Leaves as built: every manifest without `[provides.agent]` parses as before: the whole of `tests/manifest.rs` passes unchanged but for the lines this task adds.

- [ ] **Step 1: Write the failing tests** (in `crates/plugin-protocol/tests/manifest.rs`, a new section `// --------------------------------------------------- agent providers`):

  ```rust
  const AGENT: &str = r#"
  id = "example-agent"
  name = "Example Agent"
  version = "0.1.0"
  contract = 1
  host = "in-process"

  [[commands]]
  name = "example"
  label = "Example CLI"
  min_version = "1.0.0"

  [provides.agent]
  sign_in_variables = ["EXAMPLE_API_KEY", "EXAMPLE_BASE_URL"]
  sign_in_folder = "EXAMPLE_HOME"
  default_model = "example-1.5-fast"
  plan_windows = "own_run"

  [provides.agent.command]
  adapter = "agy"
  command = "example"
  plan_windows_args = ["-p", "/usage"]
  fixed_env = { EXAMPLE_NO_UPDATE = "true" }
  "#;

  #[test]
  fn an_agent_provider_declares_what_it_provides_and_binds_it_to_a_command() {
      let m = Manifest::parse(AGENT).unwrap();
      let role = m.provides.agent.as_ref().unwrap();
      assert_eq!(role.sign_in_variables, ["EXAMPLE_API_KEY", "EXAMPLE_BASE_URL"]);
      assert_eq!(role.sign_in_folder.as_deref(), Some("EXAMPLE_HOME"));
      assert_eq!(role.default_model.as_deref(), Some("example-1.5-fast"));
      assert_eq!(role.windows(), PlanWindows::OwnRun);
      assert_eq!(
          role.sign_in_names().collect::<Vec<_>>(),
          ["EXAMPLE_API_KEY", "EXAMPLE_BASE_URL", "EXAMPLE_HOME"]
      );
      let b = role.command.as_ref().unwrap();
      assert_eq!((b.adapter.as_str(), b.command.as_str()), ("agy", "example"));
      assert_eq!(b.plan_windows_args.as_deref(), Some(&["-p".to_owned(), "/usage".to_owned()][..]));
      assert_eq!(b.fixed_env, BTreeMap::from([("EXAMPLE_NO_UPDATE".to_owned(), "true".to_owned())]));
      assert!(m.notes.is_empty());
      assert_eq!(m.provides.secrets, None);

      // Beside the binding's two keys, everything may be left out.
      let bare = Manifest::parse(&agent_only_binding("adapter = \"codex\"\ncommand = \"example\"\n")).unwrap();
      let role = bare.provides.agent.as_ref().unwrap();
      assert!(role.sign_in_variables.is_empty() && role.sign_in_folder.is_none());
      assert_eq!((role.default_model.as_deref(), role.windows()), (None, PlanWindows::NotRead));
      let b = role.command.as_ref().unwrap();
      assert!(b.plan_windows_args.is_none() && b.fixed_env.is_empty());

      assert_eq!(PlanWindows::ALL.map(PlanWindows::name), ["in_turn", "own_run", "none"]);
      for w in PlanWindows::ALL {
          assert_eq!(PlanWindows::parse(w.name()), Some(w));
      }
      assert_eq!(PlanWindows::parse("In_Turn"), None);
  }

  /// AGENT's head (through its `[[commands]]`) with only `[provides.agent]`
  /// and a binding of the lines given.
  fn agent_only_binding(binding: &str) -> String;

  #[test]
  fn each_rule_of_an_agent_provider_refuses_with_its_sentence() {
      use ManifestError as E;
      let many = |n: usize| (0..n).map(|i| format!("\"V{i}\"")).collect::<Vec<_>>().join(", ");
      let args = |n: usize| (0..n).map(|_| "\"a\"").collect::<Vec<_>>().join(", ");
      let envs = |n: usize| (0..n).map(|i| format!("E{i} = \"1\"")).collect::<Vec<_>>().join(", ");
      let with_env_command = AGENT.replace(
          "min_version = \"1.0.0\"\n",
          "min_version = \"1.0.0\"\nenv = { EXAMPLE_TOKEN = \"token\" }\n\n[[secrets]]\nkey = \"token\"\nlabel = \"Token\"\n",
      );
      let cases: Vec<(String, E)> = vec![
          (AGENT.split("[provides.agent.command]").next().unwrap().to_owned(), E::AgentNeedsCommand),
          (AGENT.replace("\"EXAMPLE_BASE_URL\"]", "\"EXAMPLE_API_KEY\"]"), E::AgentSignInVariable),
          (AGENT.replace("EXAMPLE_BASE_URL", "1BAD"), E::AgentSignInVariable),
          (AGENT.replace("EXAMPLE_BASE_URL", "PATH"), E::AgentSignInVariable),
          (AGENT.replace("EXAMPLE_BASE_URL", "LD_PRELOAD"), E::AgentSignInVariable),
          (AGENT.replace("EXAMPLE_BASE_URL", "DYLD_INSERT_LIBRARIES"), E::AgentSignInVariable),
          (AGENT.replace("EXAMPLE_BASE_URL", "SMITHAGENTS_HOME"), E::AgentSignInVariable),
          (AGENT.replace("\"EXAMPLE_API_KEY\", \"EXAMPLE_BASE_URL\"", &many(33)), E::AgentSignInVariable),
          (AGENT.replace("sign_in_folder = \"EXAMPLE_HOME\"", "sign_in_folder = \"EXAMPLE_API_KEY\""), E::AgentSignInVariable),
          (AGENT.replace("sign_in_folder = \"EXAMPLE_HOME\"", "sign_in_folder = \"HOME\""), E::AgentSignInVariable),
          (AGENT.replace("sign_in_folder = \"EXAMPLE_HOME\"", "sign_in_folder = \"bad name\""), E::AgentSignInVariable),
          (AGENT.replace("example-1.5-fast", "-fast"), E::AgentDefaultModel),
          (AGENT.replace("example-1.5-fast", ""), E::AgentDefaultModel),
          (AGENT.replace("example-1.5-fast", "two words"), E::AgentDefaultModel),
          (AGENT.replace("example-1.5-fast", &"m".repeat(101)), E::AgentDefaultModel),
          (AGENT.replace("command = \"example\"", "command = \"nope\""), E::AgentUnknownCommand),
          (with_env_command, E::AgentUnknownCommand),
          (AGENT.replace("plan_windows = \"own_run\"", "plan_windows = \"in_turn\""), E::AgentPlanWindowsArgs),
          (AGENT.replace("plan_windows = \"own_run\"", "plan_windows = \"nightly\""), E::AgentPlanWindowsArgs),
          (AGENT.replace("plan_windows_args = [\"-p\", \"/usage\"]\n", ""), E::AgentPlanWindowsArgs),
          (AGENT.replace("[\"-p\", \"/usage\"]", "[]"), E::AgentPlanWindowsArgs),
          (AGENT.replace("[\"-p\", \"/usage\"]", &format!("[{}]", args(17))), E::AgentPlanWindowsArgs),
          (AGENT.replace("\"/usage\"", "\"\""), E::AgentPlanWindowsArgs),
          (AGENT.replace("\"/usage\"", &format!("\"{}\"", "u".repeat(129))), E::AgentPlanWindowsArgs),
          (AGENT.replace("\"/usage\"", "\"/us\\nage\""), E::AgentPlanWindowsArgs),
          (AGENT.replace("EXAMPLE_NO_UPDATE = \"true\"", &envs(9)), E::AgentFixedEnv),
          (AGENT.replace("EXAMPLE_NO_UPDATE", "PATH"), E::AgentFixedEnv),
          (AGENT.replace("EXAMPLE_NO_UPDATE", "\"1BAD\""), E::AgentFixedEnv),
          (AGENT.replace("EXAMPLE_NO_UPDATE", "EXAMPLE_API_KEY"), E::AgentFixedEnv),
          (AGENT.replace("EXAMPLE_NO_UPDATE", "EXAMPLE_HOME"), E::AgentFixedEnv),
          (AGENT.replace("\"true\"", "\"\""), E::AgentFixedEnv),
          (AGENT.replace("\"true\"", &format!("\"{}\"", "t".repeat(257))), E::AgentFixedEnv),
          (AGENT.replace("\"true\"", "\"tr\\tue\""), E::AgentFixedEnv),
      ];
      for (text, want) in cases {
          let got = err(&text);
          assert_eq!(got, want, "{text}");
          assert_eq!(got.to_string(), got.rule(), "Display is the rule");
      }
      for (e, sentence) in [
          (E::AgentNeedsCommand, "an agent provider fulfilled by code needs a newer contract"),
          (E::AgentSignInVariable, "an agent provider's sign-in variable is not a valid, unreserved name, or is named twice"),
          (E::AgentDefaultModel, "an agent provider's default_model is not a model name"),
          (E::AgentUnknownCommand, "[provides.agent.command] names a command the manifest does not declare, or one with env"),
          (E::AgentPlanWindowsArgs, "[provides.agent.command] plan_windows_args must be given with plan_windows = \"own_run\" only, as 1 to 16 plain arguments"),
          (E::AgentFixedEnv, "[provides.agent.command] fixed_env holds a name or a value that is not allowed"),
      ] {
          assert_eq!(e.rule(), sentence);
      }
      // The limits themselves are allowed: 32 variables, 16 arguments, 8 variables
      // of 256 characters, a model of 100.
      for text in [
          AGENT.replace("\"EXAMPLE_API_KEY\", \"EXAMPLE_BASE_URL\"", &many(32)),
          AGENT.replace("[\"-p\", \"/usage\"]", &format!("[{}]", args(16))),
          AGENT.replace("EXAMPLE_NO_UPDATE = \"true\"", &envs(8)),
          AGENT.replace("\"true\"", &format!("\"{}\"", "t".repeat(256))),
          AGENT.replace("example-1.5-fast", &"m".repeat(100)),
      ] {
          Manifest::parse(&text).unwrap();
      }
  }

  #[test]
  fn a_plan_windows_word_this_build_does_not_know_loads_and_is_noted() {
      let text = AGENT
          .replace("plan_windows = \"own_run\"", "plan_windows = \"nightly\"")
          .replace("plan_windows_args = [\"-p\", \"/usage\"]\n", "");
      let m = Manifest::parse(&text).unwrap();
      assert_eq!(m.provides.agent.as_ref().unwrap().windows(), PlanWindows::NotRead);
      assert_eq!(m.notes, [ManifestNote::UnknownPlanWindows { word: "nightly".into() }]);
      assert_eq!(
          m.notes[0].to_string(),
          "[provides.agent] plan_windows is \"nightly\", which this build does not know, so no plan windows are read"
      );
  }

  #[test]
  fn a_model_name_is_letters_digits_and_a_few_marks() {
      for ok in ["gemini-3.8-flash-medium", "claude-sonnet-5-5[1m]", "gpt-5.1-codex", "models/x@2:y_z", &"m".repeat(100)] {
          assert!(AgentRole::is_model_name(ok), "{ok}");
      }
      for bad in ["", "-m", "a b", "modèle", "a\nb", &"m".repeat(101)] {
          assert!(!AgentRole::is_model_name(bad), "{bad:?}");
      }
  }
  ```

  And in the existing tests: `a_manifest_without_the_new_declarations_has_none` gains `assert_eq!(m.provides.agent, None);` (twice, beside each `secrets` assertion); `unknown_keys_are_rejected_at_every_level` gains three cases, each `ManifestError::Toml { .. }`: an unknown key in `[provides.agent]`, an unknown key in `[provides.agent.command]`, and a `[provides.runtime]` table. In `manifest.rs`'s own `the_rule_sentences_state_the_limits_in_force`, the row `(ManifestError::AgentPlanWindowsArgs, MAX_PLAN_WINDOWS_ARGS)`.

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-plugin-protocol --test manifest 2>&1 | head -30`. Expected: `no field agent` / `cannot find type PlanWindows`.

- [ ] **Step 3: Add the types and the check.** `check_agent_role(role: &AgentRole, commands: &[CommandDecl]) -> Result<(), ManifestError>` checks, in this order, stopping at the first that fails: the binding is there (`AgentNeedsCommand`); at most 32 sign-in variables, each valid, unreserved and listed once, and the folder (when given) valid, unreserved and not among them (`AgentSignInVariable`); `default_model`, when given, `is_model_name` (`AgentDefaultModel`); the binding's `command` is a declared command with an empty `env` (`AgentUnknownCommand`); `plan_windows_args` is `Some` exactly when `plan_windows` is the word `own_run`, then with 1 to 16 arguments, each 1 to 128 characters with no `char::is_control` (`AgentPlanWindowsArgs`); at most 8 `fixed_env` variables, each name valid, unreserved and not one of `sign_in_names()`, each value 1 to 256 characters with no control character (`AgentFixedEnv`). `Manifest::parse` then adds `UnknownPlanWindows` with `add_note` when `plan_windows` is a word `PlanWindows::parse` does not know. Update `Manifest::parse`'s doc ("each rule `[provides.secrets]`, `[provides.agent]` and their bindings break") and the crate doc's two lists in `lib.rs`.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-plugin-protocol`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(plugin-protocol): [provides.agent], an agent provider's declaration and its command binding`.

---

### Task 2: A version that cannot be read is `UnknownVersion`

The plugin host's state changes shape; every reader says exactly what it said before.

**Files:**
- Modify: `crates/plugin-host/src/commands.rs` (`CommandState::UnknownVersion`; `MissingReason::UnreadableVersion` removed and its doc moved to the new variant; `check`; a unit test at the end of `mod tests`)
- Modify: `crates/server/src/plugins/manager/commands.rs` (`missing_command`), `crates/server/src/secrets/provider.rs` (`command_log`), `crates/server/src/feedback/github.rs` (`command_readiness` and its doc)
- Test: `crates/plugin-host/tests/commands.rs` (the assertions of `a_version_that_cannot_be_read_is_missing_only_when_a_minimum_is_set`, renamed, and of `more_than_64_kib_of_output_is_refused`)

**Interfaces:**
- Produces:
  ```rust
  // smithagents_plugin_host
  pub enum CommandState {
      Ready { path: PathBuf, version: Option<semver::Version> },
      Missing { reason: MissingReason },
      TooOld { found: semver::Version },
      /// Found at `path`, but a `min_version` is set and `<name> --version`
      /// printed no version (or failed), so it cannot be said to be new enough.
      /// A plugin reads it as `needs_setup` (`could not read its version`),
      /// except an agent provider's command, which runs with a warning.
      UnknownVersion { path: PathBuf },
  }
  pub enum MissingReason { NotFound }
  ```
- Leaves as built (each test passes unchanged): `plugin_manager.rs` `a_command_too_old_or_without_a_readable_version_needs_setup_saying_why`; `secret_providers.rs` `a_provider_s_command_is_checked_for_its_version_before_it_runs` (sentence `… could not read its version`, log `its entry's provider's command's version could not be read`); every `feedback_*` test.

- [ ] **Step 1: Write the failing tests.** In `tests/commands.rs`, rename the test to `a_version_that_cannot_be_read_is_unknown_only_when_a_minimum_is_set` and make both of its `Missing { reason: UnreadableVersion }` expectations `CommandState::UnknownVersion { path: path.clone() }` (the second, the script that prints a version and exits 1, at the same path), and its middle assertion, which moves `path` today, `CommandState::Ready { path: path.clone(), version: None }`; in `more_than_64_kib_of_output_is_refused`, `CommandState::UnknownVersion { path: dir.path().join("gh") }`. In `commands.rs`'s `mod tests`, a pin (it passes before any change, since `first_version` already reads all three lines; it holds the design's recorded lines so that no later change of `first_version` loses one):

  ```rust
  #[test]
  fn the_agent_programs_version_lines_are_read() {
      // As the design recorded them (Claude Code 2.1.332, Codex 0.151.0, agy 1.5.18).
      let v = |s: &str| first_version(s).map(|v| v.to_string());
      assert_eq!(v("2.1.332 (Claude Code)").as_deref(), Some("2.1.332"));
      assert_eq!(v("codex-cli 0.151.0").as_deref(), Some("0.151.0"));
      assert_eq!(v("1.5.18").as_deref(), Some("1.5.18"));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-host --test commands 2>&1 | head -30`. Expected: `no variant named UnknownVersion` (the pin passes already).

- [ ] **Step 3: Change the state and its readers.** `check` answers `UnknownVersion { path }` where it answered `Missing { reason: UnreadableVersion }`. `missing_command` maps `UnknownVersion { .. }` to `could not read its version`; `command_log` maps it to `LOG_NO_VERSION`; `command_readiness` maps it to `could not read its version`.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-plugin-host` and `cargo test -p smithagents-server --test plugin_manager --test secret_providers --test feedback_plugin`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `refactor(plugin-host): a version that cannot be read is UnknownVersion, read as before`.

---

### Task 3: Overrides, a check given variables, and `command_overridden`

**Files:**
- Modify: `crates/plugin-host/src/commands.rs` (`CommandOverride`, `OverrideTo`; `CommandFinder` gains `overrides: BTreeMap<String, CommandOverride>`, `with_override`, `overridden`, `check_with`, `install_with`; `find` answers an override first; `check` and `install` become the `_with` forms with no variables; `InstallError::Overridden`; the module doc's "Each is found by its bare name…" gains the override; unit tests)
- Modify: `crates/plugin-host/src/lib.rs` (exports)
- Modify: `crates/server/src/api.rs` (`install_error`: the new arm)
- Test: `crates/plugin-host/tests/commands.rs`, `crates/server/tests/plugin_api.rs`

**Interfaces:**
- Consumes: Task 2's `CommandState`.
- Produces:
  ```rust
  // smithagents_plugin_host (commands.rs), exported from lib.rs
  /// What a daemon flag says about one command.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum OverrideTo {
      /// This file, as given: no lookup, and no check of who owns it or who
      /// can write it.
      Path(PathBuf),
      /// This name, looked up in place of the command's own.
      Name(String),
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CommandOverride {
      /// The flag that gave it (`--claude-bin`): an install's refusal names it.
      pub flag: String,
      pub to: OverrideTo,
  }
  impl CommandOverride {
      /// `None` when `value` is `command` itself (the flag's default); a value
      /// holding `/` is a file, made absolute against the working directory
      /// (`std::path::absolute`, kept as given if that fails); any other value
      /// is a name (lossy if not UTF-8).
      pub fn from_flag(flag: &str, value: &Path, command: &str) -> Option<CommandOverride>;
  }
  impl CommandFinder {
      pub fn with_override(self, command: &str, over: CommandOverride) -> CommandFinder;
      pub fn overridden(&self, command: &str) -> Option<&CommandOverride>;
      /// `check`, with `env` given to `<command> --version` as the caller's
      /// variables (a `SMITHAGENTS_*` name among them is left out, as always).
      pub async fn check_with(&self, decl: &CommandDecl, env: &[(&str, &str)]) -> CommandState;
      /// `install`: refused with `Overridden` (after `NoMiseSpec`, before mise
      /// is looked for) when an override names `decl`; `env` reaches only the
      /// check after the install, never mise.
      pub async fn install_with(&self, decl: &CommandDecl, env: &[(&str, &str)])
          -> Result<CommandState, InstallError>;
  }
  pub enum InstallError {
      // as built, and:
      #[error("this daemon was started with {flag}, so it runs that file; an install would not change what runs")]
      Overridden { flag: String },
  }
  ```
- `find(name)`: `name` must pass `CommandDecl::is_valid_name` as today; with `OverrideTo::Path(p)`, `Some(p)` when `p` (links followed) is a regular file with an execute bit (`mode & 0o111 != 0` on Unix, `is_file` elsewhere), else `None`, and the folders are never searched; with `OverrideTo::Name(n)`, the folders are searched for `n` (which must itself pass `is_valid_name`) with the built trust rule; with none, as built. `run`, `run_with_secrets`, `run_status`, `run_provider` and `secret` find through it, so an override holds for them too.
- `install_error`: `InstallError::Overridden { flag }` is 409 `command_overridden` with its sentence.
- Leaves as built: every test of `tests/commands.rs` and `plugin_api.rs`'s install tests (`install_refusals_say_why`, `a_second_install_waits_for_the_first_to_end`, …) pass unchanged: a finder with no override is the finder of today.

- [ ] **Step 1: Write the failing tests.** In `commands.rs`'s `mod tests`:

  ```rust
  #[test]
  fn a_flag_is_a_file_a_name_or_nothing() {
      let o = |value: &str| CommandOverride::from_flag("--claude-bin", Path::new(value), "claude");
      assert_eq!(o("claude"), None, "the flag's default overrides nothing");
      assert_eq!(o("/bin/fake").map(|o| o.to), Some(OverrideTo::Path("/bin/fake".into())));
      assert_eq!(o("bin/fake").map(|o| o.to),
                 Some(OverrideTo::Path(std::env::current_dir().unwrap().join("bin/fake"))));
      assert_eq!(o("claude-dev").map(|o| o.to), Some(OverrideTo::Name("claude-dev".into())));
      assert_eq!(o("/bin/fake").map(|o| o.flag).as_deref(), Some("--claude-bin"));
  }
  ```

  In `tests/commands.rs`, a section `// ---------------------------------------------------------------- overrides`:

  ```rust
  fn at(path: &Path) -> CommandOverride {
      CommandOverride { flag: "--gh-bin".into(), to: OverrideTo::Path(path.to_owned()) }
  }

  #[test]
  fn an_overridden_file_is_run_as_given_and_nothing_is_looked_up() {
      let (dir, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      script(dir.path(), "gh", "exit 0");                  // in the folders: never used
      let given = script(elsewhere.path(), "my-gh", "exit 0");
      let f = |p: &Path| finder(&dir).with_override("gh", at(p));
      assert_eq!(f(&given).find("gh"), Some(given.clone()));
      assert_eq!(f(&given).overridden("gh").map(|o| o.flag.as_str()), Some("--gh-bin"));
      set_mode(&given, 0o777);
      assert_eq!(f(&given).find("gh"), Some(given.clone()), "no check of who can write it");
      set_mode(&given, 0o644);
      assert_eq!(f(&given).find("gh"), None, "not executable");
      let link = elsewhere.path().join("link");
      std::os::unix::fs::symlink(&given, &link).unwrap();
      set_mode(&given, 0o755);
      assert_eq!(f(&link).find("gh"), Some(link.clone()), "a link is followed");
      let missing = elsewhere.path().join("nothing-here");
      assert_eq!(f(&missing).find("gh"), None, "never the folders' gh instead");
      assert_eq!(f(elsewhere.path()).find("gh"), None, "a folder is no file");
      // Other commands are looked up as before.
      script(dir.path(), "jq", "exit 0");
      assert_eq!(f(&missing).find("jq"), Some(dir.path().join("jq")));
  }

  #[test]
  fn an_overriding_name_is_looked_up_in_place_of_the_command_s() {
      let dir = TempDir::new().unwrap();
      script(dir.path(), "gh", "exit 0");
      let dev = script(dir.path(), "gh-dev", "exit 0");
      let named = |n: &str| finder(&dir).with_override("gh",
          CommandOverride { flag: "--gh-bin".into(), to: OverrideTo::Name(n.into()) });
      assert_eq!(named("gh-dev").find("gh"), Some(dev));
      assert_eq!(named("Gh Dev").find("gh"), None);
      assert_eq!(named("../gh").find("gh"), None);
  }

  #[tokio::test]
  async fn a_version_check_is_given_the_caller_s_variables_and_never_a_smithagents_one() {
      let dir = TempDir::new().unwrap();
      // `--version` writes the two variables a test names, then the version.
      script(dir.path(), "agy",
          "printf '%s %s\\n' \"${T3_FIXED-unset}\" \"${SMITHAGENTS_T3-unset}\" > \"$(dirname \"$0\")/seen\"; echo 1.5.18");
      let d = decl("agy", Some("1.5.18"), &[]);
      let seen = || fs::read_to_string(dir.path().join("seen")).unwrap();
      assert_eq!(
          finder(&dir).check_with(&d, &[("T3_FIXED", "true"), ("SMITHAGENTS_T3", "x")]).await,
          CommandState::Ready { path: dir.path().join("agy"), version: Some(semver::Version::new(1, 5, 18)) }
      );
      assert_eq!(seen(), "true unset\n");
      finder(&dir).check(&d).await;
      assert_eq!(seen(), "unset unset\n", "check gives none");
  }

  #[tokio::test]
  async fn an_overridden_command_is_never_installed() {
      let (dir, elsewhere) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      fake_mise(dir.path(), "exit 0");
      let f = finder(&dir).with_override("gh", at(&elsewhere.path().join("gh")));
      assert_eq!(
          f.install_with(&decl("gh", None, &[("mise", "gh")]), &[]).await,
          Err(InstallError::Overridden { flag: "--gh-bin".into() })
      );
      assert_eq!(f.install(&decl("gh", None, &[("brew", "gh")])).await, Err(InstallError::NoMiseSpec),
                 "no mise package is said first");
      assert_eq!(mise_args(dir.path()), None, "mise never ran");
      let e = InstallError::Overridden { flag: "--gh-bin".into() };
      assert_eq!(e.to_string(),
          "this daemon was started with --gh-bin, so it runs that file; an install would not change what runs");
  }

  #[tokio::test]
  async fn the_check_after_an_install_is_given_the_caller_s_variables_and_mise_none() {
      let dir = TempDir::new().unwrap();
      let seen = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
      script(dir.path(), "gh",
          "printf '%s\\n' \"${T3_AFTER-unset}\" > \"$(dirname \"$0\")/gh.seen\"; echo gh version 2.41.0");
      fake_mise(dir.path(),
          &format!("printf '%s\\n' \"${{T3_AFTER-unset}}\" > '{}/mise.seen'", dir.path().display()));
      let state = finder(&dir)
          .install_with(&decl("gh", Some("2.40.0"), &[("mise", "gh")]), &[("T3_AFTER", "1")])
          .await
          .unwrap();
      assert!(matches!(state, CommandState::Ready { .. }), "{state:?}");
      assert_eq!(seen("mise.seen"), "unset\n", "mise gets none of it");
      assert_eq!(seen("gh.seen"), "1\n", "the check after it does");
  }
  ```

  In `crates/server/tests/plugin_api.rs` (its `use smithagents_plugin_host::{…}` gains `CommandOverride` and `OverrideTo`), after `install_refusals_say_why`:

  ```rust
  #[tokio::test]
  async fn an_install_is_refused_while_a_flag_gives_the_command_s_file() {
      let dir = TempDir::new().unwrap();
      fake_mise(dir.path());
      let over = CommandOverride {
          flag: "--gh-bin".into(),
          to: OverrideTo::Path("/path/to/gh".into()),
      };
      let fx = app(
          |_gate| vec![builtin(manifest("needs-gh", &command("gh")), Arc::new(Fixture))],
          StaticSecrets(Default::default()),
          ManagerConfig {
              commands: CommandFinder::new(vec![dir.path().to_path_buf()]).with_override("gh", over),
              ..ManagerConfig::default()
          },
      )
      .await;
      let (status, body) = fx.post("/v1/plugins/needs-gh/commands/gh/install").await;
      assert_error(status, &body, StatusCode::CONFLICT, "command_overridden");
      assert_eq!(body["message"],
          "this daemon was started with --gh-bin, so it runs that file; an install would not change what runs");
      assert!(!body.to_string().contains("/path/to/gh"), "{body}");
      assert_eq!(mise_log(dir.path(), "gh"), "", "mise never ran");
  }
  ```

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-plugin-host 2>&1 | head -30`. Expected: `cannot find type CommandOverride`.

- [ ] **Step 3: Implement** as the Interfaces say. `find` keeps its `is_valid_name(name)` gate first. `CommandFinder::new` makes a finder with no override; `Default` too.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-plugin-host` and `cargo test -p smithagents-server --test plugin_api install`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(plugin-host): a flag can give a command's file, and a version check takes the caller's variables`.

---

### Task 4: A plugin's categories in its status

**Files:**
- Modify: `crates/core/src/plugin.rs` (`PluginStatus` gains `provides` as its last member; the docs of the struct, `for_event` and `apply_event` name it; tests)
- Modify: `crates/core/src/event.rs` (the test literal `plugin_status()` gains `provides: vec![]`; `PLUGIN_JSON` ends `…"not_honoured":[],"provides":[]}`)
- Modify: `crates/server/src/plugins/manager/status.rs` (`provides(manifest)`, set in `status`)
- Modify, to keep compiling: `crates/app/tests/common/tools.rs` (its two `PluginStatus { … }` literals gain `provides: Vec::new()`)
- Create: `crates/server/tests/agent_providers.rs` (needs no `[[test]]` entry: it uses nothing behind `test-util`)

**Interfaces:**
- Consumes: Task 1's `Provides::agent`.
- Produces:
  ```rust
  // smithagents_core::plugin::PluginStatus, after `not_honoured`:
  /// The categories its manifest declares, in this order: `context`
  /// (`[[resources]]` or `[[tools]]`), `agent` (`[provides.agent]`), `secrets`
  /// (`[provides.secrets]`). Empty for none. Never changes while the daemon
  /// runs, so `plugin_updated` leaves it out. An older client ignores it.
  #[serde(default)]
  pub provides: Vec<String>,

  // server::plugins::manager::status
  fn provides(manifest: &Manifest) -> Vec<String>;
  ```
- `for_event` clears `provides`; `apply_event` keeps the held status's.
- Test helpers of `agent_providers.rs`, made here because this task's test uses each of them, and used by Tasks 5 to 8: `start(plugins: Vec<LoadedPlugin>, bin: &Path) -> PluginManager` (a fresh in-memory store, `StaticSecrets` with nothing, `ManagerConfig { commands: CommandFinder::new(vec![bin]), ..default }`); `builtin(text: &str) -> LoadedPlugin` (the manifest parsed, `Origin::Builtin`, a runtime that answers every sync with a contract error, no icons or notes); `status(m, id) -> PluginStatus`. Each later helper arrives with the first test that uses it (`installed`, `logs` and `agent` in Task 5, `script` in Task 6, `start_with` in Task 7): an integration test file has no `#![allow(dead_code)]`, and none is added anywhere.
- Leaves as built: `core`'s `an_events_status_leaves_out_what_the_plugin_declares`, `an_events_status_merged_into_the_full_one_gives_it_back` and the older status's test pass with the new member set as below; every route's answer is as before but for the added member.

- [ ] **Step 1: Write the failing tests.** In `crates/core/src/plugin.rs`: `declared_status()` sets `status.provides = vec!["context".into()]`; the test that reads `OLDER_STATUS` asserts `status.provides.is_empty()`; `an_events_status_leaves_out_what_the_plugin_declares` asserts `event.provides.is_empty()` and clears `rest.provides`; `what_a_plugin_declares_on_the_wire` asserts `value["provides"] == json!(["context"])`.

  In the new `crates/server/tests/agent_providers.rs` (module doc: built-in agent providers, the plugin categories, and how the manager honours, checks and refuses agent providers; every command is a script the test writes into its own folder):

  ```rust
  #[tokio::test]
  async fn each_plugin_says_what_it_provides_in_the_table_s_order() {
      let bin = TempDir::new().unwrap();
      let head = |id: &str| format!("id = \"{id}\"\nname = \"N {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n");
      let resource = "[[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n";
      let vault = "[[commands]]\nname = \"vault-cli\"\nlabel = \"Vault\"\n\
                   [provides.secrets]\n[provides.secrets.command]\nname = \"vault-cli\"\nargs = [\"get\", \"{reference}\"]\n";
      let agent = "[[commands]]\nname = \"agent-cli\"\nlabel = \"Agent\"\n\
                   [provides.agent]\n[provides.agent.command]\nadapter = \"codex\"\ncommand = \"agent-cli\"\n";
      let m = start(vec![
          builtin(&format!("{}{resource}", head("records"))),
          builtin(&format!("{}{vault}", head("vault"))),
          builtin(&format!("{}{vault}{resource}", head("both"))),
          builtin(&format!("{}{agent}", head("agent"))),
          builtin(&format!("{}[[commands]]\nname = \"plain-cli\"\nlabel = \"Plain\"\n", head("plain"))),
      ], bin.path()).await;
      for (id, want) in [("records", &["context"][..]), ("vault", &["secrets"]), ("both", &["context", "secrets"]),
                         ("agent", &["agent"]), ("plain", &[])] {
          assert_eq!(status(&m, id).await.provides, want, "{id}");
      }
      // Disabled, it still provides what it declares.
      assert_eq!(m.set_enabled("agent", false).await.unwrap().provides, ["agent"]);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core plugin` and `cargo test -p smithagents-server --test agent_providers`. Expected: `no field provides`.

- [ ] **Step 3: Add the member and compute it.** `provides(manifest)` pushes `context` when `resources` or `tools` is not empty, then `agent` when `provides.agent` is `Some`, then `secrets` when `provides.secrets` is `Some`.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-core` and `cargo test -p smithagents-server --test agent_providers --test plugin_api`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): a plugin's status says what it provides`.

---

### Task 5: Which agent providers the daemon honours, and none installed

**Files:**
- Create: `crates/server/src/plugins/agents.rs`
- Modify: `crates/server/src/plugins/mod.rs` (`mod agents;`; export `ADAPTERS`, `AgentProvider`)
- Modify: `crates/server/src/plugins/manager.rs` (`launch`: drop an installed agent provider, then `agents::honour` before `prepare`, its sentences appended to each plugin's `notes`; `Inner` gains `agents: Vec<AgentProvider>`; `PluginManager::agent_providers`)
- Modify: `crates/server/src/plugins/discovery.rs` (`check_dir`: the refusal, right after the host-mode `match`)
- Test: `crates/server/tests/agent_providers.rs`, `crates/server/tests/plugin_discovery.rs`

**Interfaces:**
- Consumes: Task 1's `AgentRole`, `AgentCommand`; Task 4's test helpers.
- Produces:
  ```rust
  // crate::plugins::agents
  /// The daemon's compiled-in adapters, which an agent provider's binding names.
  pub const ADAPTERS: [&str; 3] = ["claude_code", "agy", "codex"];
  /// Discovery's reason for an installed plugin that declares `[provides.agent]`.
  pub(crate) const INSTALLED_AGENT_PROVIDER: &str = "plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built";

  /// An agent provider the daemon honours.
  #[derive(Debug, Clone)]
  pub struct AgentProvider {
      pub plugin_id: String,
      /// Its `[provides.agent]`.
      pub role: AgentRole,
      /// Its `[provides.agent.command]`, held here so no reader has to
      /// `expect` it out of `role`.
      pub binding: AgentCommand,
      /// The `[[commands]]` entry its binding names.
      pub command: CommandDecl,
  }
  impl AgentProvider {
      /// `binding.adapter`.
      pub fn adapter(&self) -> &str;
  }

  /// The providers among `plugins` the daemon honours, in their order, and,
  /// aligned with `plugins`, each one's sentence when its `[provides.agent]`
  /// is not honoured (empty for every other plugin).
  pub(crate) fn honour(plugins: &[LoadedPlugin]) -> (Vec<AgentProvider>, Vec<Vec<String>>);

  // PluginManager
  /// The agent providers the daemon honours, in load order, whatever each
  /// one's enabled state.
  pub fn agent_providers(&self) -> Vec<AgentProvider>;
  ```
- `honour`: walking the plugins in order, a plugin that declares `[provides.agent]` gets the first sentence that applies and claims nothing: its adapter is not in `ADAPTERS`; its adapter is one an honoured plugin before it has; one of its `sign_in_names()` is one of an honoured plugin's before it (the first such name in its order). Otherwise it is honoured and claims its adapter and its names. A role without a binding, or whose binding names a command the manifest lacks (neither passes `Manifest::parse`; only a manifest deserialized without it can be one), is not honoured, with no sentence: there is no panic path.
- Leaves as built: `plugin_discovery.rs`'s every test; `plugin_manager.rs` and `plugin_api.rs` (no plugin there declares the role, so `not_honoured` and the lists are as before).

- [ ] **Step 1: Write the failing tests.** In `agent_providers.rs`, three helpers that later tasks use too: `installed(text: &str) -> LoadedPlugin` (as `builtin`, with `Origin::Installed`); `logs()`, a global subscriber capturing everything the test binary logs (as `plugin_api.rs`'s `logs()` and `Logs`); and

  ```rust
  /// A made-up agent provider: one command `<id>-cli` (label `<id> CLI`,
  /// `min_version = "1.0.0"`), `[provides.agent]` naming `variables` and
  /// `folder`, and a binding to `adapter`.
  fn agent(id: &str, adapter: &str, variables: &[&str], folder: Option<&str>) -> String {
      let vars = variables.iter().map(|v| format!("\"{v}\"")).collect::<Vec<_>>().join(", ");
      let folder = folder.map(|f| format!("sign_in_folder = \"{f}\"\n")).unwrap_or_default();
      format!(
          "id = \"{id}\"\nname = \"Agent {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\n\
           [[commands]]\nname = \"{id}-cli\"\nlabel = \"{id} CLI\"\nmin_version = \"1.0.0\"\n\n\
           [provides.agent]\nsign_in_variables = [{vars}]\n{folder}\n\
           [provides.agent.command]\nadapter = \"{adapter}\"\ncommand = \"{id}-cli\"\n"
      )
  }
  ```

  Then the tests:

  ```rust
  #[tokio::test]
  async fn the_first_plugin_to_provide_an_adapter_or_a_variable_keeps_it() {
      let bin = TempDir::new().unwrap();
      let m = start(vec![
          builtin(&agent("first", "codex", &["FIRST_KEY"], Some("FIRST_HOME"))),
          builtin(&agent("second", "codex", &["SECOND_KEY"], None)),
          builtin(&agent("third", "agy", &["FIRST_HOME"], None)),
          builtin(&agent("fourth", "copilot", &["FOURTH_KEY"], None)),
          builtin(&agent("fifth", "agy", &["FIFTH_KEY"], Some("FIRST_KEY"))),
          builtin(&agent("sixth", "agy", &["SIXTH_KEY"], None)),
          // "second" was not honoured, so it claimed nothing: its variable is free.
          builtin(&agent("seventh", "claude_code", &["SECOND_KEY"], None)),
      ], bin.path()).await;
      let honoured: Vec<(String, String)> = m.agent_providers().iter()
          .map(|p| (p.plugin_id.clone(), p.adapter().to_owned())).collect();
      assert_eq!(honoured, [("first".into(), "codex".into()), ("sixth".into(), "agy".into()),
                            ("seventh".into(), "claude_code".into())]);
      let first = &m.agent_providers()[0];
      assert_eq!((first.binding.command.as_str(), first.command.name.as_str()), ("first-cli", "first-cli"));
      for (id, sentence) in [
          ("second", "[provides.agent.command] names the adapter \"codex\", which another plugin provides, so this one provides no agent program"),
          ("third", "[provides.agent] names FIRST_HOME, which is already another agent provider's sign-in variable, so this one provides no agent program"),
          ("fourth", "[provides.agent.command] names the adapter \"copilot\", which this daemon does not have, so it is unsupported here and provides no agent program"),
          ("fifth", "[provides.agent] names FIRST_KEY, which is already another agent provider's sign-in variable, so this one provides no agent program"),
      ] {
          let s = status(&m, id).await;
          assert_eq!(s.not_honoured, [sentence], "{id}");
          assert!(s.builtin && s.enabled, "{id} still loads as a built-in plugin");
          assert_eq!(s.provides, ["agent"], "{id}");
      }
      assert!(status(&m, "first").await.not_honoured.is_empty());
      assert!(status(&m, "seventh").await.not_honoured.is_empty());
      // A disabled provider keeps what it claimed.
      m.set_enabled("first", false).await.unwrap();
      assert_eq!(m.agent_providers().len(), 3);
  }

  #[tokio::test]
  async fn a_word_from_the_file_is_shown_back_as_one_short_line() {
      let bin = TempDir::new().unwrap();
      let long = format!("ev\\nil\\u202E{}", "x".repeat(5000));
      let text = agent("noisy", "codex", &["NOISY_KEY"], None)
          .replace("adapter = \"codex\"", &format!("adapter = \"{long}\""))
          .replace("[provides.agent]\n", "[provides.agent]\nplan_windows = \"night\\nly\\u202E\"\n");
      let m = start(vec![builtin(&text)], bin.path()).await;
      let notes = status(&m, "noisy").await.not_honoured;
      assert_eq!(notes.len(), 2, "{notes:?}");   // the word's note, then the adapter's
      for note in &notes {
          assert!(!note.contains('\n') && !note.contains('\u{202E}'), "{note}");
          assert!(note.len() <= 1024, "{}", note.len());
      }
      assert!(notes[1].ends_with('…'), "the long one is cut");
  }

  #[tokio::test]
  async fn an_installed_plugin_never_provides_an_agent_program() {
      let logs = logs();   // a global subscriber, as plugin_api.rs's `logs()`
      let bin = TempDir::new().unwrap();
      let m = start(vec![installed(&agent("theirs", "codex", &["THEIRS_KEY"], None))], bin.path()).await;
      assert!(m.get("theirs").await.is_none(), "not listed");
      assert!(m.list().await.is_empty() && m.agent_providers().is_empty());
      let logged = logs.text();
      assert!(logged.contains("plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built"), "{logged}");
      assert!(logged.contains("theirs"), "{logged}");
  }
  ```

  In `plugin_discovery.rs`:

  ```rust
  #[test]
  fn an_installed_plugin_may_not_provide_an_agent_program_and_a_built_in_one_may() {
      const ROLE: &str = "[[commands]]\nname = \"my-agent\"\nlabel = \"My agent\"\n\
                          [provides.agent]\n[provides.agent.command]\nadapter = \"codex\"\ncommand = \"my-agent\"\n";
      let tmp = tempfile::tempdir().unwrap();
      let dir = plain_plugin(tmp.path(), "my-agent", ROLE);
      assert_eq!(
          reason_for(tmp.path(), &dir),
          "plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built"
      );
      let builtin = tempfile::tempdir().unwrap();
      plain_plugin(builtin.path(), "my-agent", ROLE);
      let (found, rejected) = discover(Some(builtin.path()), Path::new("/nonexistent"));
      assert!(rejected.is_empty(), "{rejected:?}");
      assert_eq!(found[0].manifest().id.as_ref(), "my-agent");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test agent_providers --test plugin_discovery`. Expected: `no method agent_providers`, and the installed plugin found.

- [ ] **Step 3: Implement.** In `launch`, after the id filter: a plugin with `Origin::Installed` that declares the role is dropped, logged `tracing::warn!(plugin = %id, reason = agents::INSTALLED_AGENT_PROVIDER, "plugin rejected")`; then `honour`, each sentence pushed onto that plugin's `notes` (which `prepare` cleans with `clean_message`, after the manifest's notes and the icon notes). In `check_dir`, `Origin::Installed` with `manifest.provides.agent.is_some()` is `Err(INSTALLED_AGENT_PROVIDER.into())`, placed right after the host-mode `match`. `discovery.rs`'s module doc gains one line.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test agent_providers --test plugin_discovery --test plugin_manager`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): agent providers are honoured once per adapter and variable, and never installed`.

---

### Task 6: An agent provider's command: its fixed variables, and a version it cannot read

**Files:**
- Modify: `crates/server/src/plugins/manager/commands.rs` (two private functions; `check_now` and `install` use them)
- Modify: `crates/server/src/plugins/manager.rs` (`command_state` checks with the variables; `list` settles every plugin at once, Decision 17)
- Modify: `crates/server/src/plugins/manager/status.rs` (`tools`: a plugin that declares no `[[tools]]` answers no tool before its state is read)
- Test: `crates/server/tests/agent_providers.rs`

**Interfaces:**
- Consumes: Task 2's `UnknownVersion`; Task 3's `check_with`, `install_with`; Task 1's `AgentCommand::fixed_env`.
- Produces (private to the manager):
  ```rust
  /// What the daemon sets when it checks or installs `decl`: the agent
  /// binding's `fixed_env` when the binding names `decl`, else nothing.
  fn fixed_env<'a>(manifest: &'a Manifest, decl: &CommandDecl) -> Vec<(&'a str, &'a str)>;
  /// Whether `decl` is the command an agent provider's binding names: a
  /// version it cannot read is then no reason to set it up.
  fn is_agent_command(manifest: &Manifest, decl: &CommandDecl) -> bool;
  ```
- `check_now`: `check_with(decl, &fixed_env(..))`; `UnknownVersion` of an agent command adds no `MissingCommand`. `install`: `install_with(decl, &fixed_env(..))`. `command_state`: `check_with(decl, &fixed_env(..))`, answered as found (`UnknownVersion` included).
- `PluginManager::list`: `futures::future::join_all` over the plugins' `status::status`, in id order as before (Decision 17: nothing holds a lock across an `.await` there, and the order of the answer does not change). `status::tools`: `if plugin.manifest.tools.is_empty() { return Vec::new(); }` first, so reading the rail checks no command of a plugin without tools (the feedback plugin, the agent providers). `catalog()` is left one plugin after another.
- Leaves as built: `plugin_manager.rs` `a_command_too_old_or_without_a_readable_version_needs_setup_saying_why`, `feedback_plugin.rs` (every test: neither plugin is an agent provider, `fixed_env` is empty); `plugin_api.rs` `lists_and_gets_plugins_sorted_and_disabled` (the list's order) and `tools_lists_enabled_plugins_in_rail_order` (a plugin with tools still carries its state).

- [ ] **Step 1: Write the failing tests.** The helper `script(dir: &Path, name: &str, body: &str) -> PathBuf` (an executable `#!/bin/sh` file, as `plugin_manager.rs`'s) arrives here, with its first users:

  ```rust
  #[tokio::test]
  async fn an_unreadable_version_holds_back_any_plugin_but_an_agent_provider() {
      let bin = TempDir::new().unwrap();
      script(bin.path(), "speechless", "exit 0");     // prints no version
      let provider = agent("talker", "codex", &["TALKER_KEY"], None)
          .replace("talker-cli", "speechless");        // its command, with min_version 1.0.0
      let plain = "id = \"plain\"\nname = \"Plain\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\
                   [[commands]]\nname = \"speechless\"\nlabel = \"Speechless\"\nmin_version = \"1.0.0\"\n";
      let m = start(vec![builtin(&provider), builtin(plain)], bin.path()).await;
      assert_eq!(status(&m, "talker").await.state, PluginState::Ready);
      assert!(matches!(status(&m, "plain").await.state,
          PluginState::NeedsSetup { ref commands, .. } if commands[0].reason == "could not read its version"));
      assert_eq!(m.command_state("talker", "speechless").await.unwrap(),
                 CommandState::UnknownVersion { path: bin.path().join("speechless") });
      // Too old is still too old.
      script(bin.path(), "speechless", "echo speechless 0.9.0");
      let m = start(vec![builtin(&provider)], bin.path()).await;
      assert!(matches!(status(&m, "talker").await.state,
          PluginState::NeedsSetup { ref commands, .. } if commands[0].reason == "older than the required version 1.0.0"));
  }

  #[tokio::test]
  async fn an_agent_provider_s_command_is_checked_and_installed_with_its_fixed_env() {
      let bin = TempDir::new().unwrap();
      // `--version` writes the one variable the test names, then 1.0.0.
      let records = |name: &str| script(bin.path(), name,
          &format!("printf '%s\\n' \"${{T6_FIXED-unset}}\" > \"$(dirname \"$0\")/{name}.seen\"; echo 1.0.0"));
      records("fixed-cli");
      records("other-cli");
      let provider = agent("fixed", "codex", &["FIXED_KEY"], None)
          .replace("command = \"fixed-cli\"\n", "command = \"fixed-cli\"\nfixed_env = { T6_FIXED = \"on\" }\n")
          .replace("label = \"fixed CLI\"", "label = \"fixed CLI\"\ninstall = { mise = \"fixed-cli\" }");
      let other = "id = \"other\"\nname = \"Other\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\
                   [[commands]]\nname = \"other-cli\"\nlabel = \"Other\"\nmin_version = \"1.0.0\"\n";
      let m = start(vec![builtin(&provider), builtin(other)], bin.path()).await;
      let seen = |name: &str| std::fs::read_to_string(bin.path().join(format!("{name}.seen"))).unwrap();
      assert_eq!(status(&m, "fixed").await.state, PluginState::Ready);
      assert_eq!(seen("fixed-cli"), "on\n");
      assert_eq!(status(&m, "other").await.state, PluginState::Ready);
      assert_eq!(seen("other-cli"), "unset\n", "only the binding's command gets it");
      std::fs::remove_file(bin.path().join("fixed-cli.seen")).unwrap();
      m.command_state("fixed", "fixed-cli").await.unwrap();
      assert_eq!(seen("fixed-cli"), "on\n");
      // An install: mise gets none of it, the check after it does.
      script(bin.path(), "mise",
          "printf '%s\\n' \"${T6_FIXED-unset}\" > \"$(dirname \"$0\")/mise.seen\"; exit 0");
      std::fs::remove_file(bin.path().join("fixed-cli.seen")).unwrap();
      m.install_command("fixed", "fixed-cli").await.unwrap();
      assert_eq!(seen("mise"), "unset\n");
      assert_eq!(seen("fixed-cli"), "on\n");
  }

  const THREE: [(&str, &str); 3] = [("one", "claude_code"), ("two", "agy"), ("three", "codex")];
  fn three_providers() -> Vec<LoadedPlugin> {
      THREE.iter()
          .map(|(id, adapter)| builtin(&agent(id, adapter, &[format!("{}_KEY", id.to_uppercase()).as_str()], None)))
          .collect()
  }

  #[tokio::test]
  async fn reading_the_rail_checks_no_command_of_a_plugin_without_tools() {
      let bin = TempDir::new().unwrap();
      for (id, _) in THREE {
          script(bin.path(), &format!("{id}-cli"), "touch \"$0.ran\"; echo 1.0.0");
      }
      let ran = |id: &str| bin.path().join(format!("{id}-cli.ran")).exists();
      let m = start(three_providers(), bin.path()).await;
      assert!(m.tools().await.is_empty());
      assert!(THREE.iter().all(|(id, _)| !ran(id)), "no version was asked for");
      m.list().await;
      assert!(THREE.iter().all(|(id, _)| ran(id)), "the listing does check");
  }

  // Not a clock: each stand-in waits (up to 5 s) until all three have started,
  // and says a version too old when they did not. Checked one after another,
  // the first would wait alone and print 0.0.1.
  #[tokio::test]
  async fn listing_the_plugins_checks_their_commands_together() {
      let (bin, marks) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      let marks = marks.path().display().to_string();
      for (id, _) in THREE {
          script(bin.path(), &format!("{id}-cli"), &format!(
              "touch '{marks}/{id}'\ni=0\n\
               while [ \"$(ls '{marks}' | wc -l | tr -d ' ')\" -lt 3 ] && [ \"$i\" -lt 50 ]; do sleep 0.1; i=$((i+1)); done\n\
               if [ \"$i\" -lt 50 ]; then echo 1.0.0; else echo 0.0.1; fi"));
      }
      let m = start(three_providers(), bin.path()).await;
      let listed = m.list().await;
      for (id, _) in THREE {
          let s = listed.iter().find(|s| s.id == id).unwrap();
          assert_eq!(s.state, PluginState::Ready, "{id}: {s:?}");
      }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test agent_providers`. Expected: `talker` is `NeedsSetup`; `fixed-cli.seen` holds `unset`; the rail's read leaves `.ran` files; the listing's providers are `NeedsSetup` (`older than the required version 1.0.0`).

- [ ] **Step 3: Implement** as the Interfaces say.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test agent_providers --test plugin_manager --test plugin_api --test feedback_plugin --test secret_providers`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): an agent provider's command is checked with its fixed_env and runs without a readable version`.

---

### Task 7: The program flags, test daemons that run no real program, and the tripwire

The flags arrive before the programs' plugins (Task 8), so that from the first commit that embeds them no test can run the machine's own programs; and a flag forgotten later, by a new test or by a merge that loses a line, fails the test that forgot it.

**The rule** (it binds, whatever files the tree has when this task is built):
1. Every daemon a test starts whose plugins, tools or catalog are read (by the test, or by the app's link when it connects) is given `--claude-bin`, `--agy-bin` and `--codex-bin`, each at a stand-in or at a path in the test's own folder that nothing makes.
2. Every test home that owns a daemon's log checks, when it is dropped and after it has stopped its daemon, that the log does not contain `AGENT_COMMAND_LOOKED_UP`, and panics naming the log's path when it does. The check is skipped while `std::thread::panicking()`, and for a home whose test opted out by name (`allow_program_lookup()`, for a test that means to exercise the look-up; none does in this plan).

**Where, in the tree's two possible shapes.** The coordinator's context for this task says which one the tree has; the implementer also greps `daemon_bin()`, `CARGO_BIN_EXE_smithagentsd`, `SpawnOptions`, `LinkConfig::new`, `struct TestHome`, `struct FakeRemote` and `impl Drop for Daemon` and judges every hit by the rule, and the reviewer checks the same.

- **Shape A, the tests' helpers in `crates/{app,client}/tests/common` (as on `main` at `8b11517`):**
  - `crates/app/tests/common/mod.rs`: a new `no_agy_or_codex(dir: &Path) -> Vec<OsString>`, after `fake_claude`.
  - The flags: `crates/app/tests/link.rs` (`config_with_bin`), `crates/app/tests/feedback_link.rs` (`config`), `crates/app/tests/intent_link.rs` (`config`), `crates/app/tests/menu_and_keys.rs` (its `SpawnOptions`), `crates/app/tests/common/remote.rs` (`local_daemon`): each adds `no_agy_or_codex(<the test's home folder>)` after its `--claude-bin` pair. `crates/app/tests/common/remote.rs` (`install_daemon`'s wrapper): its `exec` line gains `--agy-bin "$(dirname "$0")/no-agy" --codex-bin "$(dirname "$0")/no-codex"` before `"$@"`. `crates/client/tests/plugins.rs`: `args` becomes `--claude-bin <fake_claude()>`, `--agy-bin <home>/no-agy`, `--codex-bin <home>/no-codex`. `crates/server/tests/plugin_e2e.rs` (`Daemon::start`): `args` becomes the three flags at `<tmp>/no-claude`, `<tmp>/no-agy` and `<tmp>/no-codex`.
  - The drop check: `crates/app/tests/common/mod.rs` `TestHome` (`<home>/run/daemon.log`), `crates/app/tests/common/remote.rs` `FakeRemote` (when it has a daemon: `daemon_home()/run/daemon.log`), `crates/client/tests/common/mod.rs` `TestHome` (`<home>/run/daemon.log`) and `FakeRemote` (each of its `homes`' `run/daemon.log`), `crates/server/tests/plugin_e2e.rs` `Daemon` (`home()/run/daemon.log`), `crates/server/tests/daemon_process.rs` `Daemon` (its `log` file). `allow_program_lookup()` on the four in `common` modules (which allow dead code); the two server `Daemon`s get it with the first test that needs it (an unused method fails clippy there).
- **Shape B, once `tools/test-support` is in the tree** (the install-over-SSH plan's machine-side part; the coordinator's decision 88 merges it first): `no_agy_or_codex` lives in `tools/test-support/src/lib.rs` beside `fake_claude` and is re-exported by each crate's `tests/common`; `wrapper()` (`tools/test-support/src/remote.rs`) gains the two pairs in its `exec` line, before `"$@"`, so its `smithagentsd.args` record does not change; `local_daemon` (`tools/test-support/src/daemon.rs`) gains `no_agy_or_codex(home.path())`; the inline sites of shape A that remain (the app's `config`s and `menu_and_keys.rs`, `crates/client/tests/plugins.rs`, `plugin_e2e.rs`) are changed where they then are; the drop check goes into test-support's `TestHome` and `FakeRemote` and the two server `Daemon`s.

Not changed, by the rule (no plugin, tool or catalog is read): every other test that starts a daemon (the rest of `daemon_process.rs`; `crates/client/tests/{ensure,e2e,intents,connect,relay,feedback,secrets}.rs`; the client's own remote wrapper in shape A). Their homes still check the log, which stays clean because nothing looks a program up.

**Files:**
- Modify: `crates/server/src/bin/smithagentsd.rs` (`USAGE`: `[--agy-bin <path>] [--codex-bin <path>]` right after `[--claude-bin <path>]`; `Options` gains `agy_bin` and `codex_bin` after `claude_bin`, defaults `agy` and `codex`; `parse_args`; `program_finder`; `start_plugins` takes the finder; its tests)
- Modify: `crates/core/src/plugin.rs` (`AGENT_COMMAND_LOOKED_UP`, after `PluginStatus`'s impl)
- Modify: `crates/server/src/plugins/manager.rs` (`Managed` gains `looked_up: AtomicBool`, false in `prepare`; `command_state` notes a look-up) and `crates/server/src/plugins/manager/commands.rs` (`note_lookup`, called by `check_now`, `command_state` and `install` before they check)
- Modify: the test sites and homes of the shape the tree has (above)
- Test: `crates/server/tests/agent_providers.rs` (`start_with`; the tripwire's line), `crates/client/tests/plugins.rs` (the drop check)

**Interfaces:**
- Consumes: Task 3's `CommandOverride::from_flag`, `CommandFinder::with_override`, `CommandFinder::overridden`; Task 6's `is_agent_command`; Tasks 4 to 6's test helpers.
- Produces:
  ```rust
  // smithagents_core::plugin
  /// What a daemon logs, once per agent provider per run, when it looks that
  /// provider's command up because no flag gives its file. Every test home
  /// that owns a daemon's log fails when it is dropped if this is there.
  pub const AGENT_COMMAND_LOOKED_UP: &str = "an agent provider's command is looked up: no flag gives its file";

  // server::plugins::manager::commands
  /// Logs AGENT_COMMAND_LOOKED_UP at `info` with `plugin = <id>` (no path, no
  /// flag's value) the first time in this run that `decl` is the plugin's
  /// agent command (`is_agent_command`) and no override names it.
  fn note_lookup(inner: &Inner, plugin: &Managed, decl: &CommandDecl);

  // crates/server/tests/agent_providers.rs (`start` becomes `start_with` over a finder of `bin`)
  async fn start_with(plugins: Vec<LoadedPlugin>, commands: CommandFinder) -> PluginManager;

  // bin/smithagentsd.rs
  struct Options { /* … */ claude_bin: PathBuf, agy_bin: PathBuf, codex_bin: PathBuf, /* … */ }
  /// `CommandFinder::default()` with the overrides the three flags make:
  /// `--claude-bin` for `claude`, `--agy-bin` for `agy`, `--codex-bin` for `codex`.
  fn program_finder(opts: &Options) -> CommandFinder;
  async fn start_plugins(paths: &Paths, store: &Store, bus: &EventBus, commands: CommandFinder)
      -> Result<(PluginManager, SecretsService), Box<dyn Error>>;   // ManagerConfig { commands, ..default }

  // crates/app/tests/common/mod.rs (shape A) or tools/test-support/src/lib.rs (shape B)
  /// `--agy-bin` and `--codex-bin` at `dir/no-agy` and `dir/no-codex`, which
  /// nothing makes: a daemon a test starts then finds neither program and
  /// runs neither, not even for its version, when the app lists its plugins.
  pub fn no_agy_or_codex(dir: &Path) -> Vec<OsString>;

  // each test home of the rule's point 2
  /// This home's test means to exercise the look-up of an agent program:
  /// its drop does not check the daemon's log for AGENT_COMMAND_LOOKED_UP.
  pub fn allow_program_lookup(&self);
  ```
- The harness still gets `opts.claude_bin` as given (`ClaudeCodeHarness { bin: opts.claude_bin }`), and the secrets service the same finder as the manager, as today (`cfg.commands.clone()`).
- Leaves as built: every test that starts a daemon with `--claude-bin` runs as before (`daemon_process.rs`, the client's and the app's link tests), and `defaults_without_flags`' other members.

- [ ] **Step 1: Write the failing tests** (in `smithagentsd.rs`'s `mod tests`): `defaults_without_flags` expects `agy_bin: "agy"`, `codex_bin: "codex"`; `all_flags` passes `--agy-bin /opt/agy/bin/agy --codex-bin codex-dev` and expects them; `bad_arguments_are_rejected` gains `(&["--agy-bin"][..], "--agy-bin needs a value")` and `(&["--codex-bin", ""][..], "--codex-bin needs a value")`; and

  ```rust
  #[test]
  fn the_program_flags_are_the_commands_overrides() {
      let opts = |args: &[&str]| match parse(args) { Ok(Invocation::Run(o)) => o, other => panic!("{other:?}") };
      let none = program_finder(&opts(&[]));
      for command in ["claude", "agy", "codex"] {
          assert_eq!(none.overridden(command), None, "{command}");
      }
      let given = program_finder(&opts(&["--claude-bin", "/bin/fake", "--agy-bin", "agy-dev"]));
      assert_eq!(given.overridden("claude").map(|o| (o.flag.as_str(), &o.to)),
                 Some(("--claude-bin", &OverrideTo::Path("/bin/fake".into()))));
      assert_eq!(given.overridden("agy").map(|o| (o.flag.as_str(), &o.to)),
                 Some(("--agy-bin", &OverrideTo::Name("agy-dev".into()))));
      assert_eq!(given.overridden("codex"), None);
      assert!(USAGE.contains("[--claude-bin <path>] [--agy-bin <path>] [--codex-bin <path>]"));
  }
  ```

  In `agent_providers.rs`:

  ```rust
  #[tokio::test]
  async fn a_look_up_of_an_agent_provider_s_command_is_logged_once_and_never_under_a_flag() {
      let logs = logs();
      let bin = TempDir::new().unwrap();
      script(bin.path(), "looked-cli", "echo 1.0.0");
      let target = script(bin.path(), "flag-target", "echo 1.0.0");
      let finder = CommandFinder::new(vec![bin.path().to_path_buf()]).with_override(
          "flagged-cli",
          CommandOverride { flag: "--flagged-bin".into(), to: OverrideTo::Path(target) },
      );
      let m = start_with(vec![builtin(&agent("looked", "codex", &["LOOKED_KEY"], None)),
                              builtin(&agent("flagged", "agy", &["FLAGGED_KEY"], None))], finder).await;
      for _ in 0..3 {
          m.list().await;
          m.command_state("looked", "looked-cli").await.unwrap();
          m.command_state("flagged", "flagged-cli").await.unwrap();
      }
      let logged = logs.text();
      let line = |id: &str| format!("{AGENT_COMMAND_LOOKED_UP} plugin={id}");
      assert_eq!(logged.matches(&line("looked")).count(), 1, "once however often: {logged}");
      assert_eq!(logged.matches(&line("flagged")).count(), 0, "never under a flag: {logged}");
      let at = bin.path().display().to_string();
      assert!(!logged.lines().any(|l| l.contains(AGENT_COMMAND_LOOKED_UP) && l.contains(&at)), "no path");
      assert_eq!(AGENT_COMMAND_LOOKED_UP, "an agent provider's command is looked up: no flag gives its file");
  }
  ```

  In `crates/client/tests/plugins.rs` (its `TestHome`, wherever the shape puts it):

  ```rust
  #[test]
  fn a_home_whose_daemon_looked_a_program_up_fails_when_dropped() {
      let planted = |home: &TestHome| {
          std::fs::create_dir_all(home.path().join("run")).unwrap();
          std::fs::write(home.path().join("run").join("daemon.log"),
              format!("INFO x: {AGENT_COMMAND_LOOKED_UP} plugin=agy\n")).unwrap();
      };
      let home = TestHome::new();
      planted(&home);
      let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(home)));
      assert!(dropped.is_err(), "the drop fails on the line");
      let home = TestHome::new();
      planted(&home);
      home.allow_program_lookup();
      drop(home);   // opted out: no panic
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --bin smithagentsd` (expected: `no field agy_bin`), `cargo test -p smithagents-server --test agent_providers` and `cargo test -p smithagents-client --test plugins` (expected: `cannot find value AGENT_COMMAND_LOOKED_UP`).

- [ ] **Step 3: Implement** the flags, `program_finder` and `start_plugins`' parameter (`run` builds the finder from `opts` before it moves `opts.claude_bin` into the harness); the constant, `looked_up` and `note_lookup`; then, in the shape the tree has, the flags at every site and the drop check in every home of the rule. No log line names an override.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --bin smithagentsd`, `cargo test -p smithagents-server --test agent_providers --test plugin_e2e --test daemon_process`, `cargo test -p smithagents-client --test plugins`, `cargo test -p smithagents-app --test link --test feedback_link --test intent_link --test menu_and_keys` (in shape B, also `cargo test -p smithagents-test-support`). Expected: PASS, and no home's drop fails.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): --agy-bin and --codex-bin beside --claude-bin, as the commands' overrides`.

---

### Task 8: Claude Code, agy and Codex, built in

**Files:**
- Create: `crates/server/src/plugins/embedded/claude-code.toml`, `agy.toml`, `codex.toml` (exactly as below)
- Modify: `crates/server/src/plugins/embedded.rs` (`CLAUDE_CODE_PLUGIN_ID`, `AGY_PLUGIN_ID`, `CODEX_PLUGIN_ID`; `EMBEDDED` becomes `[_; 4]`, `feedback` first; the module's and `embedded_plugins`' docs: "Today only `FEEDBACK_PLUGIN_ID`" becomes the four)
- Modify: `crates/server/src/plugins/mod.rs` (export the three ids)
- Modify, tests that pinned one embedded plugin: `crates/server/tests/feedback_plugin.rs` (`the_feedback_manifest_has_two_commands_and_no_resources`: the embedded ids are `["feedback", "claude-code", "agy", "codex"]` and the feedback one equals the parsed manifest; `it_is_listed_as_a_ready_built_in_plugin`: the list's ids are `["agy", "claude-code", "codex", "feedback"]` and it holds `s`; `an_embedded_id_wins_over_a_directory_plugin`: the same two id lists, with the impostor still `feedback`'s and the listed `feedback` checked by id)
- Test: `crates/server/tests/agent_providers.rs`, `crates/server/tests/plugin_discovery.rs`, `crates/server/tests/plugin_e2e.rs` (`the_real_daemon_runs_packed_native_plugins_and_survives_a_panic`), `crates/server/tests/daemon_process.rs`

**Interfaces:**
- Consumes: everything above.
- Produces: `smithagents_server::plugins::{CLAUDE_CODE_PLUGIN_ID = "claude-code", AGY_PLUGIN_ID = "agy", CODEX_PLUGIN_ID = "codex"}`; the three manifests (copied from the design; the comments may be shortened, nothing else changes):

  ```toml
  # claude-code.toml
  id = "claude-code"
  name = "Claude Code"
  version = "0.1.0"
  contract = 1
  host = "in-process"

  [[commands]]
  name = "claude"
  label = "Claude Code"
  min_version = "2.1.331"                  # the version of the committed recordings
  install_url = "https://code.claude.com/docs/en/setup"
  install = { mise = "npm:@anthropic-ai/claude-code" }

  [provides.agent]                         # the declaration: what is provided
  sign_in_variables = [                    # the 19 of the agent's environment, in its order
    "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_MANTLE", "CLAUDE_CODE_USE_ANTHROPIC_AWS", "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
    "AWS_BEARER_TOKEN_BEDROCK", "ANTHROPIC_AWS_API_KEY", "ANTHROPIC_FOUNDRY_API_KEY",
    "ANTHROPIC_FOUNDRY_AUTH_TOKEN", "ANTHROPIC_IDENTITY_TOKEN_FILE", "ANTHROPIC_PROFILE",
    "ANTHROPIC_FEDERATION_RULE_ID",
    "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS",
  ]
  sign_in_folder = "CLAUDE_CONFIG_DIR"
  plan_windows = "in_turn"                 # read from each turn's own output
                                           # no default_model: the program's own

  [provides.agent.command]                 # the binding: how it is fulfilled
  adapter = "claude_code"                  # one of the daemon's adapters
  command = "claude"                       # one of the manifest's [[commands]]
  ```

  ```toml
  # agy.toml
  id = "agy"
  name = "agy"
  version = "0.1.0"
  contract = 1
  host = "in-process"

  [[commands]]
  name = "agy"
  label = "agy"
  min_version = "1.5.18"
  install_url = "https://antigravity.google/docs/cli/install"
                                           # no install.mise: none is documented

  [provides.agent]
  sign_in_variables = ["AGY_ADC_AUTH", "GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"]
                                           # no sign_in_folder: agy keeps its login in the keyring
  default_model = "gemini-3.8-flash-medium"
  plan_windows = "own_run"

  [provides.agent.command]
  adapter = "agy"
  command = "agy"
  plan_windows_args = ["-p", "/usage"]     # the adapter adds --gemini_dir and --log-file
  fixed_env = { AGY_CLI_DISABLE_AUTO_UPDATE = "true" }
  ```

  ```toml
  # codex.toml
  id = "codex"
  name = "Codex"
  version = "0.1.0"
  contract = 1
  host = "in-process"

  [[commands]]
  name = "codex"
  label = "Codex"
  min_version = "0.151.0"                  # expected: the version of the recordings, once made
  install_url = "https://github.com/openai/codex"
  install = { mise = "npm:@openai/codex" }

  [provides.agent]
  sign_in_variables = ["CODEX_API_KEY", "OPENAI_API_KEY", "CODEX_ACCESS_TOKEN", "OPENAI_BASE_URL"]
  sign_in_folder = "CODEX_HOME"
  plan_windows = "none"

  [provides.agent.command]
  adapter = "codex"
  command = "codex"
  ```
- Leaves as built: `embedded.rs`'s `the_embedded_plugins_carry_no_icon_and_no_note`; `plugin_manager.rs`'s `the_daemon_s_own_plugins_give_their_commands_no_secret` (none of the three declares `env`); every `feedback_*` test but the three changed above; the GitHub plugin's status but for `provides: ["context"]`.

- [ ] **Step 1: Write the failing tests.** In `agent_providers.rs`:

  ```rust
  #[test]
  fn the_three_agent_providers_are_embedded_as_the_design_gives_them() {
      let plugins = embedded_plugins();
      let ids: Vec<&str> = plugins.iter().map(|p| p.manifest.id.as_ref()).collect();
      assert_eq!(ids, ["feedback", "claude-code", "agy", "codex"]);
      let get = |id: &str| plugins.iter().find(|p| p.manifest.id.as_ref() == id).unwrap();
      for (id, name, command, label, min, url, mise) in [
          (CLAUDE_CODE_PLUGIN_ID, "Claude Code", "claude", "Claude Code", "2.1.331",
           "https://code.claude.com/docs/en/setup", Some("npm:@anthropic-ai/claude-code")),
          (AGY_PLUGIN_ID, "agy", "agy", "agy", "1.5.18", "https://antigravity.google/docs/cli/install", None),
          (CODEX_PLUGIN_ID, "Codex", "codex", "Codex", "0.151.0", "https://github.com/openai/codex", Some("npm:@openai/codex")),
      ] {
          let p = get(id);
          let m = &p.manifest;
          assert_eq!(p.origin, Origin::Builtin);
          assert_eq!((m.name.as_str(), m.version.to_string().as_str(), m.contract, m.host),
                     (name, "0.1.0", 1, HostMode::InProcess));
          assert!(m.resources.is_empty() && m.tools.is_empty() && m.hosts.is_empty()
                  && m.secrets.is_empty() && m.settings.is_empty() && m.provides.secrets.is_none());
          assert_eq!(m.commands.len(), 1);
          let c = &m.commands[0];
          assert_eq!((c.name.as_str(), c.label.as_str()), (command, label));
          assert_eq!(c.min_version.as_ref().map(ToString::to_string).as_deref(), Some(min));
          assert_eq!(c.install_url.as_deref(), Some(url));
          assert_eq!(c.install.get("mise").map(String::as_str), mise);
          assert_eq!(c.install.len(), usize::from(mise.is_some()));
          assert!(c.env.is_empty());
          let b = m.provides.agent.as_ref().unwrap().command.as_ref().unwrap();
          assert_eq!(b.command, command);
      }
      let role = |id: &str| get(id).manifest.provides.agent.clone().unwrap();
      let claude = role(CLAUDE_CODE_PLUGIN_ID);
      assert_eq!(claude.sign_in_variables, CLAUDE_CODE_SIGN_IN_VARIABLES, "in its order");
      assert_eq!(claude.sign_in_folder.as_deref(), CLAUDE_CODE_SIGN_IN.folder);
      assert_eq!((claude.default_model.as_deref(), claude.windows()), (None, PlanWindows::InTurn));
      let b = claude.command.unwrap();
      assert_eq!((b.adapter.as_str(), b.plan_windows_args, b.fixed_env.len()), ("claude_code", None, 0));
      let agy = role(AGY_PLUGIN_ID);
      assert_eq!(agy.sign_in_variables, ["AGY_ADC_AUTH", "GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"]);
      assert_eq!(agy.sign_in_folder, None);
      assert_eq!((agy.default_model.as_deref(), agy.windows()), (Some("gemini-3.8-flash-medium"), PlanWindows::OwnRun));
      let b = agy.command.unwrap();
      assert_eq!(b.adapter, "agy");
      assert_eq!(b.plan_windows_args, Some(vec!["-p".to_owned(), "/usage".to_owned()]));
      assert_eq!(b.fixed_env, BTreeMap::from([("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())]));
      let codex = role(CODEX_PLUGIN_ID);
      assert_eq!(codex.sign_in_variables, ["CODEX_API_KEY", "OPENAI_API_KEY", "CODEX_ACCESS_TOKEN", "OPENAI_BASE_URL"]);
      assert_eq!(codex.sign_in_folder.as_deref(), Some("CODEX_HOME"));
      assert_eq!((codex.default_model.as_deref(), codex.windows()), (None, PlanWindows::NotRead));
      let b = codex.command.unwrap();
      assert_eq!((b.adapter.as_str(), b.plan_windows_args, b.fixed_env.len()), ("codex", None, 0));
  }

  #[test]
  fn no_variable_is_in_two_agent_providers_rules() {
      let mut seen = std::collections::BTreeSet::new();
      for p in embedded_plugins() {
          if let Some(role) = &p.manifest.provides.agent {
              for name in role.sign_in_names() {
                  assert!(seen.insert(name.to_owned()), "{name} twice");
              }
          }
      }
      assert_eq!(seen.len(), 20 + 3 + 5);
  }

  #[tokio::test]
  async fn the_daemon_honours_its_three_agent_providers() {
      let bin = TempDir::new().unwrap();      // none of the three programs is there
      let m = start(embedded_plugins(), bin.path()).await;
      let honoured: Vec<(String, String)> = m.agent_providers().iter()
          .map(|p| (p.plugin_id.clone(), p.adapter().to_owned())).collect();
      assert_eq!(honoured, [("claude-code".into(), "claude_code".into()),
                            ("agy".into(), "agy".into()), ("codex".into(), "codex".into())]);
      for id in [CLAUDE_CODE_PLUGIN_ID, AGY_PLUGIN_ID, CODEX_PLUGIN_ID] {
          let s = status(&m, id).await;
          assert!(s.builtin && s.enabled && s.not_honoured.is_empty(), "{s:?}");
          assert_eq!(s.provides, ["agent"]);
          assert!(matches!(&s.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed"));
      }
      assert_eq!(status(&m, FEEDBACK_PLUGIN_ID).await.provides, Vec::<String>::new());
  }
  ```

  In `plugin_discovery.rs`:

  ```rust
  #[test]
  fn no_plugin_folder_may_take_an_agent_provider_s_id() {
      for id in ["claude-code", "agy", "codex"] {
          let tmp = tempfile::tempdir().unwrap();
          let dir = plain_plugin(tmp.path(), id, "");
          assert_eq!(reason_for(tmp.path(), &dir), "a built-in plugin has this id", "{id}");
          let (found, rejected) = discover(Some(tmp.path()), Path::new("/nonexistent"));
          assert!(found.is_empty(), "{id}");
          assert_eq!(rejected[0].reason, "a built-in plugin has this id", "{id}");
      }
  }
  ```

  In `plugin_e2e.rs`'s `the_real_daemon_runs_packed_native_plugins_and_survives_a_panic`: the ids become `["agy", "claude-code", "codex", "feedback", "fixture-dylib", "github"]`; the host is `in-process` for the four embedded ones; the resource-less check looks up `feedback` by id; and

  ```rust
  for id in ["claude-code", "agy", "codex"] {
      let p = all.iter().find(|p| p.id == id).unwrap();
      assert_eq!(p.provides, ["agent"], "{p:?}");
      // Given a path that does not exist (Task 7): nothing on this machine was found.
      assert!(matches!(&p.state, PluginState::NeedsSetup { commands, .. } if commands[0].reason == "not installed"), "{p:?}");
  }
  assert_eq!(all.iter().find(|p| p.id == "github").unwrap().provides, ["context"]);
  ```

  In `daemon_process.rs` (its imports gain `smithagents_core::plugin::{PluginState, PluginStatus}`; `std::os::unix::fs::PermissionsExt` is imported inside the test, as the file's other tests do):

  ```rust
  #[tokio::test]
  async fn the_program_flags_give_the_agent_providers_their_files() {
      let tmp = tempfile::tempdir().unwrap();
      let home = tmp.path().join("home");
      let bin = tmp.path().join("bin");
      std::fs::create_dir(&bin).unwrap();
      // A stand-in for agy: `--version` writes the one variable its binding sets.
      let agy = bin.join("agy-stand-in");
      std::fs::write(&agy, "#!/bin/sh\nprintf '%s\\n' \"${AGY_CLI_DISABLE_AUTO_UPDATE-unset}\" > \"$(dirname \"$0\")/agy.seen\"\necho 1.5.18\n").unwrap();
      std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
      let no_codex = tmp.path().join("no-codex");
      let mut daemon = Daemon::spawn_with_env(
          tmp.path(), "daemon", &home,
          &["--agy-bin", agy.to_str().unwrap(), "--codex-bin", no_codex.to_str().unwrap()],
          None,
          &[("FAKE_CLAUDE_VERSION", Some(OsStr::new("2.1.330 (Claude Code)")))],
      );
      let client = smithagents_client::Client::new(&daemon.wait_for_lockfile(&home).await);
      let reason = |p: &PluginStatus| match &p.state {
          PluginState::NeedsSetup { commands, .. } => commands[0].reason.clone(),
          other => format!("{other:?}"),
      };
      // --claude-bin is fake-claude, saying a version older than the minimum.
      assert_eq!(reason(&client.plugin("claude-code").await.unwrap()), "older than the required version 2.1.331");
      assert_eq!(client.plugin("agy").await.unwrap().state, PluginState::Ready);
      assert_eq!(std::fs::read_to_string(bin.join("agy.seen")).unwrap(), "true\n");
      assert_eq!(reason(&client.plugin("codex").await.unwrap()), "not installed");
      for (id, command, flag) in [("claude-code", "claude", "--claude-bin"), ("codex", "codex", "--codex-bin")] {
          match client.install_plugin_command(id, command).await {
              Err(ClientError::Api { status: 409, code, message }) => {
                  assert_eq!(code, "command_overridden");
                  assert_eq!(message, format!("this daemon was started with {flag}, so it runs that file; an install would not change what runs"));
              }
              other => panic!("{other:?}"),
          }
      }
      assert_eq!(refusal(client.install_plugin_command("agy", "agy").await), (400, "no_installer".into()));
      let log = daemon.log_text();
      assert!(!log.contains("agy-stand-in") && !log.contains("no-codex"), "{log}");
      assert!(daemon.exited().is_none());
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test agent_providers --test plugin_discovery`. Expected: the embedded ids are `["feedback"]`.

- [ ] **Step 3: Embed the manifests** and change the three `feedback_plugin.rs` tests as listed under Files.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test agent_providers --test plugin_discovery --test feedback_plugin --test plugin_e2e --test daemon_process --test plugin_manager`. Expected: PASS.

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): Claude Code, agy and Codex are built-in agent providers`.

---

### Task 9: The plugin guide

**Files:**
- Modify: `docs/plugins.md` only, at the places named; nothing in "In the app" moves.

Leaves as built: every section and sentence the steps do not name, word for word (the "In the app" part, the secrets sections, the GitHub and feedback plugins). No test reads the guide: Step 7 and the reviewer are its check.

The change set, items 1 to 7 of the design's "What this changes in the plugin part (built)" and the parenthesis of item 10. Each place says what is built now and nothing of the later plans but where a sentence says "planned".

- [ ] **Step 1: The opening and the words (item 1).** A paragraph after the opening one: a plugin may also provide an agent program, or secrets; what it provides is its categories, read from what its manifest declares (no key names them), with the design's table (`Context provider`, `context`, `[[resources]]` or `[[tools]]`, GitHub; `Agent provider`, `agent`, `[provides.agent]`, Claude Code, agy and Codex; `Secrets provider`, `secrets`, `[provides.secrets]`, the Fake Vault of this guide; `Runtime provider`, `runtime`, planned for Coder, RunPod and Thunder Compute, a manifest with `[provides.runtime]` refused today as any table this build does not know is); a plugin may be in several or in none (the feedback plugin); its status says them in `provides`. The Contents line gains `[agent providers](#agent-providers)` after `[commands](#commands)`. The "Words" paragraph gains **agent provider** and **adapter** as the Global Constraints define them.

- [ ] **Step 2: The manifest (item 2).** The example's block gains, at its end, a commented provider with made-up values (`EXAMPLE_API_KEY`, `example-1.5-fast`, adapter `codex`, command `example`) under `# A built-in plugin that provides an agent program adds:`. The names table gains rows: sign-in variables, the folder variable and a `fixed_env` name (the variable rule, not reserved, at most 32 and 8, none twice, the folder and a fixed variable not among the sign-in variables); `default_model` (the model rule); `[provides.agent.command] command` (one of the `[[commands]]`, not one with `env`); `plan_windows_args` (with `own_run` only, 1 to 16 of 1 to 128 characters, no control character); a `fixed_env` value (1 to 256 characters, no control character). "Refused" gains, at the end of its list, `[provides.agent]` without its binding and each rule above, with the rule sentences of the Global Constraints. "Loaded, and reported" gains, after its icon sentence, the unknown adapter, the unknown `plan_windows` word (read as `none`), and an adapter or a sign-in variable another plugin already provides (the embedded one wins), each with its sentence.

- [ ] **Step 3: Commands (items 3 to 5).** **Lookup** gains, at its end: an agent provider's command whose path a flag gives (`--claude-bin`, `--agy-bin`, `--codex-bin`) is that file, with no lookup and no check of who owns it; a flag that gives a bare name other than the command's makes the daemon look that name up instead. **Version** gains: an agent provider's command is run with its binding's `fixed_env` (agy's `AGY_CLI_DISABLE_AUTO_UPDATE=true`); a version line that cannot be read makes the plugin `needs_setup` (`could not read its version`), except an agent provider's command, whose plugin stays `ready`, because a program's version line can change without notice and that must never stop every agent. **Installing** gains: while a flag gives the command's path, the install is refused with `command_overridden`. **Installed plugins** gains: an installed plugin that declares `[provides.agent]` does not load at all, with its sentence.

- [ ] **Step 4: A new section `## Agent providers`** after "Commands", before "Host modes and discovery": the declaration and its binding (the form of `[provides.secrets]` and its `[provides.secrets.command]`; a command is the only binding built; what each key means), Claude Code's manifest as embedded, agy's and Codex's in the design's table with the columns `Adapter` (not the design's "`AgentProgram` and adapter": no such type is built yet), plugin id, `name`, command, `min_version`, `install.mise`; only built in, and why (a provider chooses what an unattended agent runs; approving a third party's commands is not built); what stays in the daemon and why (the process, its environment, masking, the time limits, the holds and each program's parser; a plugin never starts an agent's process and never sees its environment); the three flags as the overrides and the install refusal; and, said plainly, what is built today: the three plugins declare the programs and their state says whether each command is there and new enough, while every agent still runs Claude Code from `--claude-bin` as before, and the sign-in variables of Claude Code's manifest are the 19 the agent's environment uses (see [secrets](#secrets)), held equal by a test. Two more sentences of this stage: disabling `claude-code` (or `agy` or `codex`) changes nothing yet, since every agent still runs `--claude-bin`; and an Install of `claude-code` or `codex` through the route runs `mise use --global npm:…` without first naming or installing Node.js (Node.js comes with a later plan, and the app's question before an Install with another).

- [ ] **Step 5: Host modes and discovery (items 5 and 6).** **Where plugins live**: "Embedded: compiled into the daemon (today only `feedback`)" names `feedback`, `claude-code`, `agy` and `codex`. **Discovery's trust rules**: the bullet about the ids of plugins compiled into the daemon names the four; a bullet right after "an installed plugin may not be `dylib`…": an installed plugin may not declare `[provides.agent]` (its sentence).

- [ ] **Step 6: The API (item 7, and item 10's parenthesis).** The status paragraph gains `provides` (the categories' words in the table's order, `[]` for none). The error codes gain `command_overridden` (409, a daemon flag gives the command's file; its sentence) after `mise_missing`. The `plugin_updated` paragraph's list of what it leaves out gains `provides`. "Not built yet": the approval line gains "and one that declares `[provides.agent]` does not load"; the list gains, at its end, runtime providers (Coder, RunPod and Thunder Compute: a category of its own, planned) and an agent provider fulfilled by a plugin's own code or from a third party.

- [ ] **Step 7: Check the words.** No sentence added says a Workspace runs anywhere; every new sentence names a runtime, a daemon or this computer; no path but `/path/to/...`; `grep -n "today only" docs/plugins.md` finds none left about embedded plugins.

- [ ] **Step 8: Run the full check.** Expected: clean.

- [ ] **Step 9: Commit** — `docs: agent providers in the plugin guide`.

---

## Rulings

The coordinator ruled on the plan's five open points (`.superpowers/roadmap/e1p1-preflight-rulings.md`, after the pre-flight scan); none is open:

1. **Test-started daemons:** Task 7's rule, its places in the tree's two shapes, and the tripwire (the scan's W1 and W2). The branch whose merge moves the tests' helpers is `feat/remote-runtimes` (the install-over-SSH plan), not `feat/workspace-runtimes`.
2. **The owner's own daemon:** the coordinator tells the owner, corrected: before Task 6 a connect could check each program twice and a slow one could make the app connect without its plugins; after it, a connect checks each program once and the three together (Decision 17).
3. **`crates/core` gains `PluginStatus::provides`** (and `AGENT_COMMAND_LOOKED_UP`): accepted.
4. **The guide's own section "Agent providers":** accepted.
5. **`Display` of the six refusals is their `rule()`:** accepted.

## Applied differently from the rulings

- **W2, where the line's text lives:** a constant of the core crate (`AGENT_COMMAND_LOOKED_UP`, Decision 18), so the daemon and the homes in four crates read one text rather than copies.
- **W2, when the line is logged:** also at an install's check after mise (the manager's `install`), beside `check_now` and `command_state`: an install with no flag looks the command up as well.
- **W2, the opt-out:** `allow_program_lookup()` on the homes in the `common` modules (and test-support's); the two server `Daemon`s get it with the first test that needs it, since an unused method fails clippy there (as B1).
- **W2, one test more:** `a_home_whose_daemon_looked_a_program_up_fails_when_dropped` (`crates/client/tests/plugins.rs`) proves the drop check fires, and that the opt-out silences it.
- **W1, the wrapper's paths:** `"$(dirname "$0")/no-agy"` and `"$(dirname "$0")/no-codex"`, in both shapes, because test-support's `wrapper()` knows no home.
- **S5:** a binding that names a command the manifest lacks is not honoured either (the second way only a manifest built without `parse` can be broken).
- **S7, second half: done**, in `PluginManager::list` only (`futures::future::join_all`; `catalog()` stays one after another, nothing in the app reads it). The manager allows it without any change of locking or order (Decision 17). Its test is a rendezvous of the three stand-ins, not a one-second clock, because the gate's busy-machine flakes came from clocks.
