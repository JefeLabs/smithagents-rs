# Secrets in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Settings gains a Secrets section, Workspace scope and per daemon, that shows where every declared secret and every variable of the agent environment points, whether it resolves, why not and what the daemon warns of, checks them on request, and sets, changes and removes a pointer, never a value; and the places that refuse for the agent's environment send the owner to it.

**Architecture:** The model keeps the open Workspace's overview (`GET /v1/secrets`) as it keeps the limits status and the plugins: the link reads it at connect with the other reads the connect does not need, again after every `secrets_updated` event and after every secrets command, and a switch of Workspace, which builds a new shell, starts from none. A `SecretCommands` seam in `crates/app/src/link/secrets.rs`, beside `ToolCommands`, carries the reads, Check now and the pointer edits; a GPUI-free view model (`secrets_vm`) holds every text and row, each text of the daemon cleaned; the section in `crates/app/src/views/settings/secrets.rs` draws the rows and the one inline form. The wire does not change.

**Tech Stack:** Rust stable (edition 2021), GPUI through `gpui-kit` (pinned `=0.11.0`), tokio for the link; no new dependency.

**Spec:** `docs/superpowers/specs/2026-11-28-secrets-service-design.md` ("The app", "Routes"). The fourth and last plan of the secrets part; plans 1 to 3 (`2026-11-28-secrets-service.md`, `2026-11-28-secret-providers.md`, `2026-11-29-the-agents-environment.md`) are built and merged into `main` (8544529), with `main`'s several Workspaces, a Workspace's daemon on another machine and plugin tools in the app. This plan was refreshed at 8544529 against the code as built, and takes decisions 78 and 79 of the roadmap's decision log.

## What this plan builds on, as built at 8544529

Consumed as it is: no task changes a file under `crates/core`, `crates/client` or `crates/server`.

- **The wire types**, `crates/core/src/secrets.rs`: `SecretState` (`unchecked`, `ok`, `not_set`, `empty`, `signed_out`, `unavailable`, `failed`; :16), `SecretOrigin` (`None`, `Env { name }`, `Command { program, args: usize }`, `Provider { provider, reference }`, `DaemonVariable { name }`, `PluginCommand { command, label }`; :51), `PointerInput` (`Env { name }`, `Provider { provider, reference }`, no command form; :71), `FileState` (`Ok`, `Missing`, `Unusable`; :79), `FileStatus { state, message }` (:90), `ProviderInfo { plugin_id, name, usable, message, reference_label, reference_example }` (:97), `SecretStatus { key, label, help, origin, state, message, checked_at }` (:110), `PluginSecrets { plugin_id, name, secrets }` (:126), `AgentVariable { name, origin, state, message, checked_at, warning: Option<String> }` (:135, `warning` at :148, always on the wire), `UnusedEntry { table, key }` (:153), `SecretsOverview { file, providers, plugins, agent_env, unused }` (:160; `agent_env` sorted by name and required), `SignInRule { variables, folder }` (:192), `CLAUDE_CODE_SIGN_IN` (:244), `assigns_sign_in(rule: &SignInRule, name: &str) -> bool` (:252).
- **What the daemon puts in the overview** (`crates/server/src/secrets/mod.rs:1030-1106`): while the file cannot be used, `file.state` is `unusable` with the file's sentence as `message`, `agent_env` and `unused` are EMPTY, and each plugin's secret is shown with the origin it would have if the file had no entries (the daemon's variable, the plugin's own command, or `none`), `failed` with the file's sentence when it was resolved under that file, else `unchecked`. A variable's `warning` (`secrets/agent_env.rs:40`, `pointer_warning`) is set only for an `env` pointer whose variable does not start with `SMITHAGENTS_SECRET_` and is not the variable the entry sets; its text is the daemon's fixed sentence `Agents of every Workspace started from the same environment can read the variable this points at. Point at a variable named SMITHAGENTS_SECRET_…, a command or a provider.` (`INHERITED_POINTER`, :27). The overview carries no value.
- **The client calls**, `crates/client/src/api.rs`: `secrets()` (:770), `check_secrets(plugin_id: Option<&str>)` (:777; `None` checks everything), `set_plugin_secret(plugin_id, key, pointer: &PointerInput) -> SecretStatus` (:795), `remove_plugin_secret(plugin_id, key) -> SecretStatus` (:810), `set_agent_variable(name, pointer: &PointerInput) -> AgentVariable` (:840), `remove_agent_variable(name) -> ()` (:854). `check_agent_env()` (:822) is not used by this plan. A refusal is `ClientError::Api { status, code, message }` (:107); a client-side refusal of an empty, `.` or `..` name is `404 not_found` (`no variable of that name`).
- **The routes and codes**, `crates/server/src/api.rs:179-188` and `:448-466`, as `docs/plugins.md` ("The routes") lists them: `bad_request` (fixed sentences), `invalid_variable`, `invalid_pointer`, `unknown_provider`, `plugin_not_found`, `secret_not_declared`, `variable_not_found`, `secrets_file_unusable` (the file's sentence), `io_error`; a refusal never repeats what the client sent. The event `secrets_updated` (`EventKind::SecretsUpdated {}`, `crates/core/src/event.rs:58`) is sent when the daemon writes the file, reads a changed one, or finds a state or sentence changed; `crates/app/src/model.rs:387` ignores it today.
- **The refusal elsewhere**: since plan 3 a message to an agent, an intent's start (Send and the queue) and a polish pass are refused with `409 agent_env_unresolved` and a sentence `the agent's environment could not be put together: … See Settings, Secrets.`; an intent's `last_start_error` is `could not start the agent: ` and the sentence, and a failed pass's `Phase::Failed { message }` is `polish pass N could not start: ` and the sentence (`crates/server/src/intents.rs:2040`, `:2173`).
- **The app as it is on `main`**: `LinkError` (`crates/app/src/link.rs:235`), `Commander::run` (:945), `connect_and_forward` (:1335; the reads the connect does not need run at once through `tools::optional_reads_at_connect`, `link/tools.rs:106`, each bounded by `LIMITS_READ_TIMEOUT`, 3 s, :59), `forward` (:1500), `send_reread` (:1549); `ToolCommands` (`link/tools.rs:33`) as the model of a seam in a module of its own; `ShellOptions` (`shell.rs:255`) and `ShellState::tool_commands` / `set_tool_commands` (`shell_state.rs:439-449`) as the model of an injected seam; `ShellState::command_timeout()` (:488, 60 s by default), `request_settings_focus(section, cx)` (:549), `settings_section_expanded` (:520), `right_view()` (:583); `answered` (`views/mod.rs:32`); `SettingsSection` (`view_models.rs:534`, `ALL` at :549), `NOT_CONNECTED_TEXT` (:489), `DAEMON_SILENT_TEXT` (:492), `DAEMON_UNREACHABLE_TEXT` (:789); the cleaner `smithagents_core::text::line` (`crates/core/src/lib.rs:30`, from `crates/plugin-protocol/src/text.rs:65`) and the app's `tools_vm::shown_text(text, max)` (`tools_vm.rs:215`, `pub(crate)`) with `MAX_SHOWN_LABEL_CHARS` 128 and `MAX_SHOWN_MESSAGE_CHARS` 1024 (:28, :31).
- **The protocol number is 6** (`crates/core/src/lib.rs:14`), on `main` and on this branch. This plan does not change it.

## Scope

In this plan: the model's overview and its actions; the link's reads and the commands seam; the view model of every text; the Secrets section with its rows, the daemon's warning, Check now, the form, Change, Add variable and Remove; the start error, Send's refusal, the polish failure and a tool waiting for a secret sending the owner to the section; the app's log of these; the guides' word on the app.

Not in this plan: a sign-in screen, a list of sign-ins, checking on a timer (the sign-in service); a place to type a value (never); a plugin settings screen; a code on the wire for the agent's environment's refusal (the wire does not change); the web chat's refusal line (`web/src/Chat.tsx`, outside the Rust crates); a section per runtime (a Workspace has one daemon today). Nothing here may close them off: the section is per daemon, drawn from one shell's model and link.

## Global Constraints

- **The anti-goal.** No field anywhere takes a value: the form asks for a variable's name or a provider's reference, never a secret. Nothing of a secret's value reaches the app: the overview carries none, and no task adds a route, a call or a member that could. The app shows a variable's NAME, its pointer's origin, its state, its sentence and the daemon's warning.
- **The app's log never holds text from `secrets.toml`**, as the daemon's never does: no variable's name (a key of `[agent_env]`), no origin's variable, program, provider or reference, no state's sentence, no warning, no file's message, no refusal's message. A failure is logged by `LinkError::logged()` (Task 1): its kind, and a daemon's answer by its status and code alone; never `{e}` of a `LinkError` or a `ClientError` (their `Display` holds the daemon's message, and a transport error's holds the request's address, which holds a variable's name). A log line may name a secrets command's kind and, for a plugin's secret, the plugin's id and the key its manifest declares.
- **Per daemon.** The section shows the open Workspace's daemon's secrets, read and changed through that Workspace's link; for a Workspace on another machine that is that machine's daemon, through the same link and the same seam. The section calls the place `the daemon's machine`; it never says `this computer` of the daemon (false for a Workspace on another machine). `this computer` may be said only of the app's own computer (Task 4's note for a Workspace on another machine). After a switch nothing of the Workspace left behind is shown (the new shell's model starts with no overview).
- **Every text of the daemon the app shows goes through the cleaner** (`tools_vm::shown_text`, the plugin contract's `text::line`) at a bound: a name, a label, a key, a provider's name and sentence, a reference label and example, a program, a reference, a state's sentence, the warning, the file's message, an unused entry, a refusal. Names and labels at `MAX_SHOWN_LABEL_CHARS` (128); a program, a reference and a sentence at `MAX_SHOWN_MESSAGE_CHARS` (1024); a refusal at 301 (300 characters, then `…`), as a start error is. What is sent back to the daemon (a row's target, a prefilled pointer) is the daemon's text as it came. A daemon on another machine is another machine.
- **The wire does not change.** No route, member, code or event; `smithagents_core::PROTOCOL` stays 6.
- **Words.** SmithAgents; a Workspace, never a "Space"; the machine or container where agents run is a runtime; the made-up provider in tests and docs is `fake-vault` ("Fake Vault"). Nothing new assumes Claude Code is the only agent program: a sign-in rule is named by its program (Task 2's `SIGN_IN_RULES`).
- **Examples model the pointer the daemon does not warn about**: a variable named `SMITHAGENTS_SECRET_…`, a command or a provider; never an ordinary variable for a token. The one warned pointer in a test is a gateway's address (`GATEWAY_URL = { env = "A1_GATEWAY_URL" }`), there to show the warning.
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names anywhere committed.
- **Tests** never launch the app, capture the screen, open a native dialog, read the real `~/.smithagents` or use the network beyond loopback, and never run a real `claude`, `agy`, `codex`, `gh`, `mise`, `ssh`, a vault or a password manager. The app's view tests are headless (`#[gpui_kit::test]`) with a fake `SecretCommands`; a link test runs the real daemon from `common::daemon_bin()` with `fake-claude`, never asks for a check of everything (a built-in GitHub plugin beside the daemon binary would run the machine's `gh`), and gives the daemon only variables named `SMITHAGENTS_SECRET_A1_…` with made-up values holding `5ecret`. A log test that drives the views is a test binary of its own with one test (`tracing` keeps one record per log line of whether anyone listens, shared by every thread); a unit test of one log line listens in every test that reaches that line, as `link/tools.rs`'s do.
- **`unsafe_code` is forbidden.** No new crate dependency. Colours are tokens (`status-ok`, `status-warn`, `status-error`, `muted-foreground`, `destructive`); a state is never shown by colour alone: its word is always there.
- **Another branch** (the plugin tools' second plan, `feat/plugin-tools-app`) changes `crates/app/src/views/intents/actions.rs`, `intent_vm.rs`, `link/tools.rs`, `views/mod.rs` and `lib.rs`: leave `link/tools.rs` untouched, and keep every edit of the others as small as the step needs.
- **Texts** (exact, from the design, completed where it leaves a text to the builder; quotes from the guides are word for word):

  | Where | Text |
  | --- | --- |
  | section title | `Secrets` |
  | first line | `SmithAgents keeps no secret. Each row is a pointer the daemon follows when the secret is needed: a variable, a command, or a reference a provider resolves.` |
  | button | `Check now`; `Checking…` while it runs |
  | a check past the command timeout | `The daemon is still checking: each row changes as its state is found.` |
  | file cannot be used | the daemon's `file.message` (`secrets.toml cannot be used: REASON`), then `. Nothing resolves until it is fixed.` |
  | under it, while the file cannot be used | `A mistake in a plugin's table stops every agent's messages, starts and polish passes until it is fixed.` (`docs/plugins.md`, the agent's environment: "While `secrets.toml` cannot be used, … whether or not the file has `[agent_env]`: a mistake in a plugin's table …", its first letter made a capital) |
  | no overview, connected | `The daemon has not said where its secrets point yet.` |
  | no overview, not connected | `Not connected to the daemon` (`NOT_CONNECTED_TEXT`) |
  | agent environment caption | `Agent environment` |
  | its help line | `Variables every agent's process is given, on top of the daemon's own environment.` |
  | under the help line, always | `A value an agent only inherited is not masked.` and `Workspaces on one computer are no wall between their agents.` (`docs/plugins.md`, the agent's environment) |
  | no variable | `No variables.` |
  | no variable while the file cannot be used | `The variables cannot be listed while secrets.toml cannot be used.` |
  | a sign-in is assigned, one line per agent program whose rule a variable assigns | `PROGRAM signs in with the variables above: none of the daemon's own PROGRAM sign-in variables reaches its agents.` (today PROGRAM is `Claude Code`) |
  | a variable's warning | its `warning` as the daemon gives it, under the row's sentence, after a `status-warn` mark; none when `null` |
  | button | `Add variable` |
  | no plugin declares a secret | `No plugin declares a secret.` |
  | providers caption | `Providers` |
  | a provider | `NAME: ready` when usable, else its `message` |
  | unused entries | `secrets.toml has entries nothing uses: TABLE.KEY, TABLE.KEY.` |
  | row buttons | `Change`; `Remove` (only when the origin is `env`, `command` or `provider`) |
  | form | `Name` (placeholder `GH_TOKEN`; a new variable only), `Points to`, `A variable of the daemon`, one choice per provider by `name`, the field `Variable name` (placeholder `SMITHAGENTS_SECRET_WORK_NPM`) or the provider's `reference_label` (placeholder its `reference_example`), `Save`, `Cancel`, and under the choice `A command is written in secrets.toml on the daemon's machine.` |
  | under that note, a Workspace on another machine, the variable chosen | `This daemon runs on another machine: the variables you set for the app on this computer do not reach it.` |
  | beside a refusal for the agent's environment, and a plugin waiting for a secret | `Open Settings, Secrets` |

  | Origin | Shown as |
  | --- | --- |
  | `none` | `Nothing` |
  | `env` | `Variable SMITHAGENTS_SECRET_WORK_NPM` |
  | `command` | `Command /opt/homebrew/bin/gh (2 arguments)` (`1 argument`; `no arguments`) |
  | `provider` | `Fake Vault: team/jira-token` (the provider's id when no provider of that id is listed) |
  | `daemon_variable` | `Variable SMITHAGENTS_SECRET_GITHUB__TOKEN` |
  | `plugin_command` | `GitHub CLI (gh)` |

  | State | Shown as | Token of its mark |
  | --- | --- | --- |
  | `unchecked` | `Not checked` | `muted-foreground` |
  | `ok` | `Resolves` | `status-ok` |
  | `not_set` | `Not set` | `status-warn` |
  | `empty` | `Empty` | `status-warn` |
  | `signed_out` | `Not signed in` | `status-warn` |
  | `unavailable` | `Unavailable` | `status-error` |
  | `failed` | `Failed` | `status-error` |
- **The full check**, the last step before each task's commit, from the worktree's root: run only `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` means: run the same command again at once. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. A failing test is a real failure until shown otherwise; never load the machine on purpose. `cargo themegen check` is part of it: a token the section paints with must exist. Known flakes are the ones `rules.md` names: if only one of them fails, run the whole check again and record both verdicts.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the session's co-author trailer. Never push, merge, amend, force, `git reset --hard` or bare `git stash`.

## Decisions made while planning

1. **The overview is read like the limits status and the plugins**: at connect, at once with the other reads the connect does not need and under the same 3 s limit (a read that fails or does not answer logs its class and sends `SecretsUnknown`, which drops what the model had, as `LimitsUnknown` does); after every `secrets_updated` event, one read at a time, the events waiting for it, as the plugins' reread after `plugin_updated` (a failure logs its class at debug and sends nothing); after every secrets command, from the link's runtime; and once when the section comes into view (decision 2). No timer. Why: the daemon publishes the event for every real change and the overview runs nothing. Cost if wrong: a check that changes many states makes as many small reads, while the events wait behind them.
2. **The section asks for the overview when it comes into view**: when its header expands it, and when the right dock turns to Settings while it is expanded, if connected; not at the pane's creation and not on a reconnect (the connect reads it). Why: the daemon reads a `secrets.toml` edited by hand only when something asks, and "opening the section asks for the overview only" (the design). Cost if wrong: one extra read per opening.
3. **Section order:** Appearance, Agent defaults, **Secrets**, Source repositories, Limits (the design put it between Agent defaults and Source repositories; Limits came later, at the end). Persisted spelling `secrets`; collapsed or not is remembered in `app-state.json` like the others.
4. **A file that cannot be used.** The file line is the daemon's sentence and the design's tail (the daemon's message already begins `secrets.toml cannot be used:`), then the guide's sentence that every agent stops. Since the daemon then sends no variable, the agent environment says `The variables cannot be listed while secrets.toml cannot be used.`, never `No variables.`; and `Add variable`, `Change` and `Remove` are disabled (the daemon would refuse each with `secrets_file_unusable`). The plugins' rows are drawn as the daemon shows them then; Check now stays. Cost if wrong: an owner cannot try an edit the daemon would refuse anyway.
5. **A provider's line** is `NAME: ready`, or the provider's own message, which already names it (`Fake Vault is turned off`).
6. **One form open at a time, inline**, under the row it changes (or under `Add variable`); opening another closes it and drops what was typed. `Change` starts from the row's pointer: `env` chooses the variable and fills its name; `provider` chooses that provider when it is listed and offered, and fills the reference; any other origin starts on the variable, empty; a text the cleaner would change is not filled in. A provider plugin's own secret is offered the variable only (the daemon refuses a provider there). The field and the Name are sent trimmed of white space at both ends, and `Save` is disabled while one it needs is empty; every other rule is the daemon's, whose sentence shows. The choices are the overview's at each frame: a chosen provider no longer listed falls back to the variable, keeping the field's text. Cost if wrong: a reference meant to begin or end with a space cannot be set from the app.
7. **Nothing is optimistic.** One secrets command runs at a time in the section: while it runs its control shows loading and every other control of the section is disabled; the rows change when the overview reaches the model. Check now is disabled while not connected. A refusal shows under the control that sent it (under the form; in the row for Remove; under Check now). No answer within the shell's command timeout: a check says `The daemon is still checking: each row changes as its state is found.` (the daemon's check is bounded by its providers, up to about 16 minutes, and each state it finds arrives as an event); an edit says `The daemon did not answer`. A dropped connection gives the command up with `The daemon did not answer`. Cost if wrong: a check that really hangs reads as still running.
8. **Remove asks nothing**: it removes a pointer, never a value, and `Change` puts one back.
9. **A refusal's text** is the daemon's message, cleaned, at 300 characters then `…`, as the daemon writes it (the secrets routes' sentences are written to be shown; the file's sentence begins with the file's name, which keeps its case); an answer that was not the daemon's JSON (`http_<status>`) shows `The daemon could not do that.`; a transport failure shows the shell's sentences.
10. **The sign-in line is per agent program**: `SIGN_IN_RULES` in the view model lists each program's name with its rule, today `("Claude Code", CLAUDE_CODE_SIGN_IN)`, and one line shows for each program whose rule a variable assigns (`assigns_sign_in`, plan 3's one rule), so the app and the daemon never disagree about which names count. Each agent program adds its rule there with its plugin. Cost if wrong: one list to keep beside the daemon's.
11. **The daemon's warning** shows under the row's sentence, after a small `status-warn` mark, in the daemon's words, as a warning and never as an error: the row's state is its own, Save is never stopped, and the form shows no warning of its own (the daemon decides; the app does not copy its rule). The form's placeholder models the pointer that is not warned about (`SMITHAGENTS_SECRET_WORK_NPM`, a deferred item of plan 3).
12. **A state is its word after a mark**: a 6 px dot painted with its tone's token, then the word, so a headless test can check the colour (`painted_at`, as the card's runtime mark is checked) and the word is always there.
13. **The three things said plainly** are quoted from `docs/plugins.md` as built: the file's sentence under the file line while the file cannot be used; the inherited value and the missing wall under the agent environment's help line, always. Why there: the file's consequence matters while it holds; the other two hold for every variable. Cost if wrong: two muted lines more in the section.
14. **A Workspace on another machine** gets one note more under the variable choice, quoting `docs/workspaces.md` (an `env` pointer there usually names a variable that is not set): `This daemon runs on another machine: the variables you set for the app on this computer do not reach it.` Nothing else of the section changes for it.
15. **A refusal elsewhere sends the owner to the section.** Where the app shows the agent's environment's refusal today: an intent's start error (`last_start_error`, `views/intents/actions.rs:483`, also what a refused Send leaves), Send's own failure line (`intent_error_text`), and a failed polish pass (`Phase::Failed`, `views/intents/detail.rs:364`, drawn raw today). Each now shows the daemon's sentence through the cleaner (the start error and Send's line at their 300 characters as today; the polish failure at 300 too, unbounded today), and the start error and the polish failure gain a small `Open Settings, Secrets` button when the daemon's raw text ends with `See Settings, Secrets.` (the wire has no code for a start error or a pass; the sentence's last words are the daemon's fixed text, documented in the guide). A tool whose plugin waits for a secret (`needs_auth` naming a key) gets the same button (decision 67 of the roadmap promised it with this section). The button calls `request_settings_focus(SettingsSection::Secrets)`. The web chat (`web/src/Chat.tsx`) is left as it is: it renders the sentence as text, outside the Rust crates and the full check. Cost if wrong: if the daemon's closing words change, the buttons stop showing and the sentence still says where to look.
16. **The app's log**: a secrets command, a read of the overview and an intent command (today `views/intents/mod.rs:416` logs `{e}`, which since plan 3 can be the agent's environment's sentence naming variables) log a failure by `LinkError::logged()` only.
17. **The deferred items of plan 3** (the end of its ledger): the form's placeholder (`WORK_NPM_TOKEN` modelled the warned form) is TAKEN (decision 11; Task 2 pins it). LEFT, as the daemon's or the plugin part's and none cheap from the app: no test that the daemon installs its panic hook; the start-order test's reliance on timing; no test pinning exactly one secrets service or the protocol number; a model that writes a name-holding variable's name in brackets being logged with the non-secret part of it; the warning's same-name exemption also silencing `CLAUDE_CODE_OAUTH_TOKEN = { env = "CLAUDE_CODE_OAUTH_TOKEN" }` (the app shows the daemon's warning and copies no rule); `plugins/manager/run.rs:88` and `schedule.rs:118` keeping or logging a plugin panic's message; `limits/monitor.rs` logging a sampler panic's message.

## Review Focus

1. **Another Workspace's secrets after a switch**, or a row of the old daemon while the new one's first read has not come: nothing is shown but the "not said yet" line. (Task 3)
2. **A name typed into the form:** no field accepts a value, the form's fields are exactly the Name (for a new variable) and the one pointer field, the daemon's refusal of a bad name shows its sentence with the typed text kept, and the typed name is in no log line. (Tasks 4 and 3's log test)
3. **A row that lies:** an origin shown with the wrong provider name, a command's arguments shown (they are counted), a state shown by colour alone, the daemon's warning missing or shown as an error, a stale row after Check now or after a change made elsewhere (an event), a variable list claimed empty while the file cannot be used. (Tasks 2, 3)
4. **The app's log** holds a variable's name, a reference or a sentence of the daemon: through a refused secrets command, a timed-out check, a failed read of the overview, or a refused Send. (Tasks 1, 3, 4, 5)
5. **A command that never answers or a connection that drops** while Check now, Save or Remove waits: the control comes back with its sentence, and a late overview still updates the rows. (Tasks 3, 4)

---

### Task 1: The overview in the model, the link's reads, and the commands seam

**Files:**
- Modify: `crates/app/src/model.rs` (`Action::SecretsLoaded`, `Action::SecretsUnknown`, `ShellModel::secrets`; the module doc and `revision`'s doc), `crates/app/src/link.rs` (`mod secrets;` and its `pub use`; `LinkError::logged`, `logged_client_error`; the overview read at connect beside `tools::optional_reads_at_connect`; `forward` gains the reread after `secrets_updated`; `LIMITS_READ_TIMEOUT`'s and `DaemonLink::start`'s docs; the unit tests that call `forward`), `crates/app/src/shell_state.rs` (`secret_commands`, `set_secret_commands`), `crates/app/src/shell.rs` (`ShellOptions::secret_commands`, its destructuring and its wiring beside `tool_commands`)
- Create: `crates/app/src/link/secrets.rs` (`SecretCommands`, `SecretAnswer`, its `DaemonLink` implementation, `overview_at_connect`, `reread_overview`, unit tests)
- Test: `crates/app/tests/model.rs`, `crates/app/tests/link.rs` (the new tests; `Loads`, `loads_then_connected`, `loads_then_connected_on`, the HTTPS connect's list of kinds and its indices, `kind_of`), `crates/app/tests/intent_link.rs` (its connect sequence)

**Interfaces:**
- Consumes: the client calls and wire types above (as built).
- Produces:
  ```rust
  // crates/app/src/model.rs
  Action::SecretsLoaded(SecretsOverview)   // replaces the overview; a different one counts in `revision`
  Action::SecretsUnknown                   // the read at connect failed: drops the overview
  impl ShellModel { pub fn secrets(&self) -> Option<&SecretsOverview>; }

  // crates/app/src/link.rs
  impl LinkError {
      /// The failure as the app's log gives it: "not connected", "the link has stopped",
      /// or `logged_client_error`'s line. Never a daemon's message or a request's address.
      pub fn logged(&self) -> String;
  }
  /// "daemon answered STATUS CODE" (the code cleaned, at most 64 characters) for an answer;
  /// "the request timed out", "the connection could not be made" or "the request failed" for
  /// a transport failure; "the event stream failed"; "a file could not be opened".
  pub(crate) fn logged_client_error(error: &ClientError) -> String;
  pub use secrets::{SecretAnswer, SecretCommands};

  // crates/app/src/link/secrets.rs
  /// The answer of a secrets command. The model learns of the overview through
  /// `Action::SecretsLoaded`, which the link sends itself (a fake leaves that to the test).
  pub type SecretAnswer<T> = LocalBoxFuture<'static, Result<T, LinkError>>;
  pub trait SecretCommands {
      /// Reads the overview again (the section came into view).
      fn refresh_secrets(&self) -> SecretAnswer<SecretsOverview>;
      /// Check now: everything (`check_secrets(None)`).
      fn check_secrets(&self) -> SecretAnswer<SecretsOverview>;
      fn set_plugin_secret(&self, plugin_id: &str, key: &str, pointer: PointerInput) -> SecretAnswer<SecretStatus>;
      fn remove_plugin_secret(&self, plugin_id: &str, key: &str) -> SecretAnswer<SecretStatus>;
      fn set_agent_variable(&self, name: &str, pointer: PointerInput) -> SecretAnswer<AgentVariable>;
      fn remove_agent_variable(&self, name: &str) -> SecretAnswer<()>;
  }
  impl SecretCommands for DaemonLink;
  /// `SecretsLoaded`, or `SecretsUnknown` with one warning by `logged_client_error` when the
  /// read fails or does not answer within `limit`.
  pub(super) async fn overview_at_connect(limit: Duration, read: impl Future<Output = Result<SecretsOverview, ClientError>>) -> Action;
  /// `Some(SecretsLoaded)`, or `None` with a debug line by `logged_client_error`.
  pub(super) async fn reread_overview(client: Client) -> Option<Action>;

  // crates/app/src/shell_state.rs, crates/app/src/shell.rs
  pub fn secret_commands(&self) -> Option<&dyn SecretCommands>;   // injected, else the link; None offline
  pub(crate) fn set_secret_commands(&mut self, commands: Rc<dyn SecretCommands>);
  pub secret_commands: Option<Rc<dyn SecretCommands>>,            // ShellOptions
  ```
- At connect: `connect_and_forward` joins `tools::optional_reads_at_connect(…)` and `secrets::overview_at_connect(LIMITS_READ_TIMEOUT, client.secrets())` with `tokio::join!` (so the four reads still add one limit to the connect) and sends the overview's action right after the plugins' (`PluginsLoaded`/`PluginsUnknown`), before `DaemonHostLoaded`. Its failure never fails the connect.
- While connected: `forward` gains a parameter `reread_secrets: S` (`S: FnMut() -> SFut`, `SFut: Future<Output = Option<Action>>`); after it sends a `secrets_updated` event to the UI it sends what `reread_secrets()` answers within `LIMITS_READ_TIMEOUT`, one read at a time, the events waiting (a timeout logs at debug and sends nothing). The four existing call sites in `link.rs`'s tests pass `|| async { None }`.
- After a command: each `DaemonLink` method runs through `self.cmd.clone().run(...)` and sends from the link's runtime, so it is not lost when the caller drops the future: `refresh_secrets` and `check_secrets` send `SecretsLoaded` with their answer; an edit that succeeded reads `c.secrets()` and sends `SecretsLoaded` (that read's failure is logged at debug by `logged_client_error`; the edit's answer stands). An edit that failed reads nothing.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/model.rs (it does not include `common`: a local `overview_with(plugin_id)`,
  // a `serde_json::json!` overview with one plugin of one secret, `agent_env` and `unused` empty)
  #[test]
  fn the_overview_is_replaced_and_dropped_and_counts_as_a_change() {
      let mut m = ShellModel::new();
      assert!(m.secrets().is_none());
      let r0 = m.revision();
      m.apply(Action::SecretsLoaded(overview_with("plain-plug")));
      assert_eq!(m.secrets().unwrap().plugins[0].plugin_id, "plain-plug");
      assert!(m.revision() > r0);
      let r1 = m.revision();
      m.apply(Action::SecretsLoaded(overview_with("plain-plug")));
      assert_eq!(m.revision(), r1, "the same overview changes nothing");
      m.apply(Action::SecretsUnknown);
      assert!(m.secrets().is_none());
      assert!(m.revision() > r1);
      let r2 = m.revision();
      m.apply(Action::SecretsUnknown);
      assert_eq!(m.revision(), r2, "nothing to drop");
  }

  // crates/app/tests/link.rs, against the real daemon. Its home is made 0700 and its
  // secrets.toml written 0600 before the start, as crates/server/tests/daemon_process.rs:899-906
  // does: [agent_env] A1_LINK_ONE = { env = "SMITHAGENTS_SECRET_A1_LINK_ONE" }; the daemon is given
  // SMITHAGENTS_SECRET_A1_LINK_ONE=a1-link-fake-5ecret through `SpawnOptions::env`.
  #[tokio::test]
  async fn the_overview_arrives_at_connect_and_again_after_a_change() {
      // `loads_then_connected` returns the overview: agent_env == [A1_LINK_ONE], origin
      //   Env { name: "SMITHAGENTS_SECRET_A1_LINK_ONE" }, state Unchecked, warning None
      // link.set_agent_variable("A1_LINK_TWO", PointerInput::Env { name: "SMITHAGENTS_SECRET_A1_LINK_ONE".into() })
      //   answers Ok with state Ok and warning None; a SecretsLoaded listing A1_LINK_TWO arrives
      // the test removes A1_LINK_TWO through its own Client (`client_for(&home)`), not the link:
      //   the event brings a SecretsLoaded without it
      // refresh_secrets answers the overview and a SecretsLoaded arrives
      // no action received in the whole test, formatted with {:?}, holds "5ecret"
      // check_secrets is never called here (Global Constraints)
  }

  #[tokio::test]
  async fn a_link_error_is_logged_by_its_kind_and_code_only() {
      let answer = LinkError::Client(ClientError::Api {
          status: 409,
          code: "secrets_file_unusable".into(),
          message: "secrets.toml cannot be used: agent_env.A1_PASTED_5ecret: the name is reserved".into(),
      });
      assert_eq!(answer.logged(), "daemon answered 409 secrets_file_unusable");
      assert_eq!(LinkError::NotConnected.logged(), "not connected");
      assert_eq!(LinkError::Stopped.logged(), "the link has stopped");
      // a request to a closed loopback port at /v1/secrets/agent-env/A1_PASTED_5ecret (as
      // `only_a_lost_connection_is_told_and_only_to_a_remote_link` makes one): its Display holds
      // the address; logged() is "the connection could not be made" and holds no "5ecret"
      // a code with a line break and 100 characters: one line, at most 64 characters
  }
  ```

  ```rust
  // crates/app/src/link/secrets.rs, unit tests, each capturing its thread's log as link/tools.rs's do
  #[tokio::test]
  async fn a_read_that_fails_at_connect_drops_the_overview_with_one_warning_by_its_code() {
      // a read answering Api { 500, "internal", "A1_PASTED_5ecret" }: SecretsUnknown; one WARN line holding
      //   "daemon answered 500 internal" and no "5ecret"
      // a read that never answers, limit 20 ms: SecretsUnknown within the test's bound
      // a read that answers: SecretsLoaded with that overview, no warning
  }

  // crates/app/src/link.rs, unit tests (the `forwarded_actions` helper gains the new argument)
  #[tokio::test]
  async fn a_secrets_event_is_followed_by_the_overview_the_reread_answers() {
      // events [secrets_updated 1, agent_closed 2, secrets_updated 3], a reread answering
      //   SecretsLoaded the first time and None the second: the UI sees
      //   ["event 1", "secrets", "event 2", "event 3"]; the reread was called twice
      // a reread that never answers: given up on after LIMITS_READ_TIMEOUT, the next event passes
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test model overview 2>&1 | head -20`.

- [ ] **Step 3: Write it** as under Interfaces. Update the connect sequences the tests pin: `loads_then_connected` (`crates/app/tests/link.rs:117`) expects `SecretsLoaded` after the plugins and returns it as a seventh member of `Loads` (`snapshot_then_connected`, :170, which binds every member, names the seventh); `loads_then_connected_on` (:1026) reads one more ("secrets overview"); the HTTPS connect's list (:1385) gains `"SecretsLoaded"` after `"PluginsLoaded"`, and its `actions[from + 6]` and `[from + 7]` become `+ 7` and `+ 8`; `kind_of` (:1704) names `SecretsLoaded` and `SecretsUnknown`; `crates/app/tests/intent_link.rs:212-215` is followed by a `SecretsLoaded`. In `link.rs`'s own tests, `short` names `Action::SecretsLoaded(_)` as `"secrets"`.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test model --test link --test intent_link` and `cargo test -p smithagents-app --lib link::`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): the daemon's secrets overview in the model, and the secrets commands`.

---

### Task 2: The view model of the Secrets section

**Files:**
- Create: `crates/app/src/secrets_vm.rs`, `crates/app/tests/secrets_vm.rs`, `crates/app/tests/common/secrets.rs` (the overview fixtures)
- Modify: `crates/app/src/lib.rs` (`pub mod secrets_vm;`), `crates/app/tests/common/mod.rs` (`pub mod secrets;` and its module doc)
- Test: `crates/app/tests/secrets_vm.rs`

**Interfaces:**
- Consumes: the wire types; `assigns_sign_in`, `SignInRule`, `CLAUDE_CODE_SIGN_IN`; `tools_vm::shown_text`, `MAX_SHOWN_LABEL_CHARS`, `MAX_SHOWN_MESSAGE_CHARS`; `LinkError`; `NOT_CONNECTED_TEXT`, `DAEMON_UNREACHABLE_TEXT`.
- Produces: every text of Global Constraints as a `pub const` (`SECRETS_INTRO`, `CHECK_NOW_LABEL`, `CHECKING_LABEL`, `CHECK_GOES_ON_TEXT`, `FILE_UNUSABLE_TAIL` (`. Nothing resolves until it is fixed.`), `FILE_STOPS_AGENTS`, `NOT_SAID_YET_TEXT`, `AGENT_ENV_CAPTION`, `AGENT_ENV_HELP`, `INHERITED_NOT_MASKED`, `NO_WALL`, `NO_VARIABLES_TEXT`, `VARIABLES_UNREADABLE_TEXT`, `ADD_VARIABLE_LABEL`, `NO_PLUGIN_SECRETS_TEXT`, `PROVIDERS_CAPTION`, `CHANGE_LABEL`, `REMOVE_LABEL`, `NAME_LABEL`, `NAME_PLACEHOLDER`, `POINTS_TO_LABEL`, `VARIABLE_CHOICE_LABEL`, `VARIABLE_NAME_LABEL`, `VARIABLE_NAME_PLACEHOLDER`, `COMMAND_BY_HAND_NOTE`, `REMOTE_VARIABLE_NOTE`, `SAVE_LABEL`, `CANCEL_LABEL`), and:
  ```rust
  /// Each agent program's name and sign-in rule. Today Claude Code's alone; each agent
  /// program adds its own here.
  pub const SIGN_IN_RULES: [(&str, SignInRule); 1] = [("Claude Code", CLAUDE_CODE_SIGN_IN)];
  pub fn sign_in_line(program: &str) -> String;

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum StateTone { Neutral, Ok, Warn, Error }
  impl StateTone { pub fn token(self) -> &'static str }       // muted-foreground, status-ok, status-warn, status-error

  pub fn state_label(state: SecretState) -> &'static str;
  pub fn state_tone(state: SecretState) -> StateTone;
  /// The origin as a row shows it, each part cleaned; a provider by its name in `providers`, else its id.
  pub fn origin_text(origin: &SecretOrigin, providers: &[ProviderInfo]) -> String;

  /// What a row is about, in the daemon's text as it came (it is sent back).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum RowTarget { Plugin { plugin_id: String, key: String }, Variable { name: String } }

  #[derive(Debug, Clone, PartialEq)]
  pub struct SecretRowVm {
      pub target: RowTarget,
      /// A plugin secret's label, or a variable's name (cleaned).
      pub title: String,
      /// A plugin secret's key, shown muted; `None` for a variable.
      pub key: Option<String>,
      pub origin: String,
      pub state: &'static str,
      pub tone: StateTone,
      /// The state's sentence, under the row (cleaned).
      pub message: Option<String>,
      /// The daemon's warning, under the sentence (cleaned); `None` for a plugin's secret.
      pub warning: Option<String>,
      /// The origin is an entry of the file: `env`, `command` or `provider`.
      pub removable: bool,
      /// The pointer the form starts from (decision 6): `env` and `provider` origins whose
      /// texts the cleaner leaves unchanged; else `None`.
      pub prefill: Option<PointerInput>,
      /// The form may offer providers: false for a provider plugin's own secret.
      pub providers_allowed: bool,
  }

  #[derive(Debug, Clone, PartialEq)]
  pub struct PluginGroupVm { pub plugin_id: String, pub name: String, pub rows: Vec<SecretRowVm> }

  #[derive(Debug, Clone, PartialEq)]
  pub struct SecretsVm {
      /// The file's line, with FILE_UNUSABLE_TAIL, while it cannot be used.
      pub file_line: Option<String>,
      /// The file cannot be used: FILE_STOPS_AGENTS shows, the edits are disabled.
      pub file_unusable: bool,
      pub variables: Vec<SecretRowVm>,
      /// NO_VARIABLES_TEXT, or VARIABLES_UNREADABLE_TEXT while the file cannot be used; None with rows.
      pub variables_empty_text: Option<&'static str>,
      /// One sign_in_line per program of SIGN_IN_RULES whose rule a variable assigns.
      pub sign_in_lines: Vec<String>,
      /// One line per provider.
      pub providers: Vec<String>,
      pub plugins: Vec<PluginGroupVm>,
      pub unused_line: Option<String>,
  }
  pub fn secrets_vm(overview: &SecretsOverview) -> SecretsVm;

  /// A choice of the form's "Points to": the daemon's variable, or a provider.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum PointsTo { Variable, Provider { plugin_id: String } }
  /// The choices, in order: the variable, then each provider by its name (cleaned).
  pub fn points_to_choices(overview: &SecretsOverview, providers_allowed: bool) -> Vec<(PointsTo, String)>;
  /// The field's label and placeholder for `choice` (cleaned); a provider no longer listed reads as the variable.
  pub fn field_label(choice: &PointsTo, overview: &SecretsOverview) -> (String, Option<String>);
  /// Where the form starts: the choice and the field's text, from a row's `prefill`.
  pub fn form_start(prefill: Option<&PointerInput>, overview: &SecretsOverview, providers_allowed: bool) -> (PointsTo, String);
  /// The pointer the form sends: the field trimmed; `None` while it is empty.
  pub fn pointer_of(choice: &PointsTo, field: &str) -> Option<PointerInput>;
  /// A new variable's name: trimmed; `None` while it is empty.
  pub fn new_variable_name(text: &str) -> Option<String>;

  /// A secrets command's failure (decision 9).
  pub fn secret_error_text(error: &LinkError) -> String;
  ```
- `tests/common/secrets.rs` produces, for Tasks 2 to 5: `env(name)`, `command(program, args)`, `prov(provider, reference)`, `daemon_variable(name)`, `plugin_command(command, label)` (`SecretOrigin`s); `variable(name, origin) -> AgentVariable` (unchecked, no warning); `api_error(status, code, message) -> LinkError`; `DAEMON_WARNING` (the daemon's sentence, as `INHERITED_POINTER` has it); `FILE_SENTENCE` (`secrets.toml cannot be used: it is writable by group or others`); and three overviews as the daemon builds them:
  - `design_overview()`: file `ok`; providers `fake-vault` "Fake Vault", usable, `reference_label` "Path", `reference_example` "team/github-token"; plugins `fake-vault` ("Fake Vault": `config`, "Device configuration", origin `daemon_variable("SMITHAGENTS_SECRET_FAKE_VAULT__CONFIG")`, ok), `github` ("GitHub": `token`, "GitHub sign-in", `plugin_command("gh", "GitHub CLI")`, ok), `jira` ("Jira": `token`, "Jira sign-in", `prov("fake-vault", "team/jira-token")`, signed_out, "Fake Vault is not signed in"); agent_env `GH_TOKEN` (`prov("fake-vault", "team/github-token")`, signed_out, "Fake Vault is not signed in", no warning) and `NPM_TOKEN` (`env("SMITHAGENTS_SECRET_WORK_NPM")`, ok, no warning); unused `gihub.token`.
  - `warned_overview()`: `design_overview()` with `GATEWAY_URL` (`env("A1_GATEWAY_URL")`, ok, warning `DAEMON_WARNING`) among the variables, sorted by name.
  - `unusable_overview()`: file `unusable`, message `FILE_SENTENCE`; the same providers; plugins as if the file had no entries: fake-vault's `config` (`daemon_variable`, failed, `FILE_SENTENCE`), GitHub's `token` (`plugin_command`, failed, `FILE_SENTENCE`), Jira's `token` (`none`, unchecked); agent_env and unused empty.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/secrets_vm.rs`, with `mod common;`)

  ```rust
  #[test]
  fn every_origin_and_state_reads_as_the_design_says() {
      let providers = design_overview().providers;
      for (origin, text) in [
          (SecretOrigin::None, "Nothing"),
          (env("SMITHAGENTS_SECRET_WORK_NPM"), "Variable SMITHAGENTS_SECRET_WORK_NPM"),
          (command("/opt/homebrew/bin/gh", 2), "Command /opt/homebrew/bin/gh (2 arguments)"),
          (command("/bin/x", 1), "Command /bin/x (1 argument)"),
          (command("/bin/x", 0), "Command /bin/x (no arguments)"),
          (prov("fake-vault", "team/jira-token"), "Fake Vault: team/jira-token"),
          (prov("gone-vault", "team/x"), "gone-vault: team/x"),
          (daemon_variable("SMITHAGENTS_SECRET_GITHUB__TOKEN"), "Variable SMITHAGENTS_SECRET_GITHUB__TOKEN"),
          (plugin_command("gh", "GitHub CLI"), "GitHub CLI (gh)"),
          // What the daemon says is cleaned: a hidden character is a space.
          (prov("fake-vault", "team/\u{202e}x"), "Fake Vault: team/ x"),
      ] {
          assert_eq!(origin_text(&origin, &providers), text, "{origin:?}");
      }
      use SecretState::*;
      for (state, label, token) in [
          (Unchecked, "Not checked", "muted-foreground"), (Ok, "Resolves", "status-ok"),
          (NotSet, "Not set", "status-warn"), (Empty, "Empty", "status-warn"),
          (SignedOut, "Not signed in", "status-warn"), (Unavailable, "Unavailable", "status-error"),
          (Failed, "Failed", "status-error"),
      ] {
          assert_eq!((state_label(state), state_tone(state).token()), (label, token));
      }
  }

  #[test]
  fn the_section_s_rows_and_lines_come_from_the_overview() {
      let vm = secrets_vm(&design_overview());
      assert_eq!((vm.file_line.as_deref(), vm.file_unusable), (None, false));
      assert_eq!(vm.unused_line.as_deref(), Some("secrets.toml has entries nothing uses: gihub.token."));
      assert_eq!(vm.providers, ["Fake Vault: ready"]);
      let gh = &vm.variables[0];
      assert_eq!(
          (gh.title.as_str(), gh.origin.as_str(), gh.state, gh.tone),
          ("GH_TOKEN", "Fake Vault: team/github-token", "Not signed in", StateTone::Warn)
      );
      assert_eq!(gh.message.as_deref(), Some("Fake Vault is not signed in"));
      assert_eq!((gh.warning.as_deref(), gh.removable), (None, true));
      assert_eq!(gh.prefill, Some(PointerInput::Provider { provider: "fake-vault".into(), reference: "team/github-token".into() }));
      let npm = &vm.variables[1];
      assert_eq!((npm.origin.as_str(), npm.state), ("Variable SMITHAGENTS_SECRET_WORK_NPM", "Resolves"));
      assert_eq!(npm.prefill, Some(PointerInput::Env { name: "SMITHAGENTS_SECRET_WORK_NPM".into() }));
      assert_eq!(vm.variables_empty_text, None);
      assert!(vm.sign_in_lines.is_empty(), "GH_TOKEN and NPM_TOKEN assign no sign-in");
      let names: Vec<&str> = vm.plugins.iter().map(|g| g.name.as_str()).collect();
      assert_eq!(names, ["Fake Vault", "GitHub", "Jira"]);
      let config = &vm.plugins[0].rows[0];
      assert_eq!(
          (config.title.as_str(), config.key.as_deref(), config.removable, config.providers_allowed),
          ("Device configuration", Some("config"), false, false)
      );
      let github = &vm.plugins[1].rows[0];
      assert_eq!((github.origin.as_str(), github.removable, github.prefill.clone()), ("GitHub CLI (gh)", false, None));
      assert!(github.providers_allowed);
      assert!(vm.plugins[2].rows[0].removable, "Jira's provider entry");
      // an overview with no plugin and no variable: empty lists, NO_VARIABLES_TEXT
  }

  #[test]
  fn the_daemon_s_warning_is_shown_as_it_says_it_and_is_not_a_state() {
      let vm = secrets_vm(&warned_overview());
      let gateway = vm.variables.iter().find(|row| row.title == "GATEWAY_URL").unwrap();
      assert_eq!(gateway.warning.as_deref(), Some(DAEMON_WARNING));
      assert_eq!((gateway.state, gateway.tone), ("Resolves", StateTone::Ok));
      assert!(vm.variables.iter().filter(|row| row.title != "GATEWAY_URL").all(|row| row.warning.is_none()));
  }

  #[test]
  fn a_file_that_cannot_be_used_is_said_and_no_variable_is_claimed() {
      let vm = secrets_vm(&unusable_overview());
      assert_eq!(
          vm.file_line.as_deref(),
          Some("secrets.toml cannot be used: it is writable by group or others. Nothing resolves until it is fixed.")
      );
      assert!(vm.file_unusable);
      assert!(vm.variables.is_empty());
      assert_eq!(vm.variables_empty_text, Some(VARIABLES_UNREADABLE_TEXT));
      assert_eq!(vm.unused_line, None);
      assert_eq!(vm.plugins[1].rows[0].message.as_deref(), Some(FILE_SENTENCE));
      assert_eq!(vm.plugins[2].rows[0].state, "Not checked");
      // a missing file: file_line None, NO_VARIABLES_TEXT
  }

  #[test]
  fn a_sign_in_line_shows_for_each_agent_program_a_variable_assigns() {
      assert_eq!(SIGN_IN_RULES.map(|(program, _)| program), ["Claude Code"]);
      let mut o = design_overview();
      o.agent_env.push(variable("CLAUDE_CODE_OAUTH_TOKEN", prov("fake-vault", "team/claude")));
      assert_eq!(
          secrets_vm(&o).sign_in_lines,
          ["Claude Code signs in with the variables above: none of the daemon's own Claude Code sign-in variables reaches its agents."]
      );
      // CLAUDE_CONFIG_DIR assigns too; claude_code_oauth_token (lower case) does not
  }

  #[test]
  fn the_form_offers_what_the_daemon_accepts() {
      let o = design_overview();
      let vault = PointsTo::Provider { plugin_id: "fake-vault".into() };
      assert_eq!(points_to_choices(&o, true), [
          (PointsTo::Variable, "A variable of the daemon".to_owned()),
          (vault.clone(), "Fake Vault".to_owned()),
      ]);
      assert_eq!(points_to_choices(&o, false), [(PointsTo::Variable, "A variable of the daemon".to_owned())]);
      assert_eq!(field_label(&PointsTo::Variable, &o), ("Variable name".to_owned(), Some("SMITHAGENTS_SECRET_WORK_NPM".to_owned())));
      assert_eq!(field_label(&vault, &o), ("Path".to_owned(), Some("team/github-token".to_owned())));
      let gh = secrets_vm(&o).variables[0].clone();
      assert_eq!(form_start(gh.prefill.as_ref(), &o, true), (vault.clone(), "team/github-token".to_owned()));
      assert_eq!(form_start(gh.prefill.as_ref(), &o, false), (PointsTo::Variable, String::new()));
      assert_eq!(form_start(None, &o, true), (PointsTo::Variable, String::new()));
      assert_eq!(
          pointer_of(&PointsTo::Variable, "  SMITHAGENTS_SECRET_A1_X \n"),
          Some(PointerInput::Env { name: "SMITHAGENTS_SECRET_A1_X".into() })
      );
      assert_eq!(pointer_of(&vault, "team/a1"), Some(PointerInput::Provider { provider: "fake-vault".into(), reference: "team/a1".into() }));
      assert_eq!(pointer_of(&PointsTo::Variable, "   "), None);
      assert_eq!((new_variable_name(" GH_TOKEN "), new_variable_name("")), (Some("GH_TOKEN".to_owned()), None));
      // a provider origin whose reference holds U+202E prefills nothing
  }

  #[test]
  fn a_refusal_shows_the_daemon_s_own_sentence_on_one_clean_line() {
      let said = "A variable's name is a letter or _, then up to 127 letters, digits or _.";
      assert_eq!(secret_error_text(&api_error(400, "invalid_variable", said)), said);
      assert_eq!(secret_error_text(&api_error(409, "secrets_file_unusable", FILE_SENTENCE)), FILE_SENTENCE);
      let long = format!("one\ntwo {}", "é".repeat(400));
      let text = secret_error_text(&api_error(409, "secrets_file_unusable", &long));
      assert!(!text.contains('\n') && text.ends_with('…'));
      assert_eq!(text.chars().count(), 301);
      assert_eq!(secret_error_text(&api_error(400, "invalid_pointer", "a\u{202e}b")), "a b");
      assert_eq!(secret_error_text(&api_error(502, "http_502", "<html>a proxy</html>")), "The daemon could not do that.");
      assert_eq!(secret_error_text(&LinkError::NotConnected), "Not connected to the daemon");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test secrets_vm 2>&1 | head -20`.

- [ ] **Step 3: Write `secrets_vm.rs`** as under Interfaces, with the texts of Global Constraints as `pub const`s, and `tests/common/secrets.rs`'s fixtures.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test secrets_vm`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): the texts and rows of the Secrets section`.

---

### Task 3: The Secrets section: rows, the warning and Check now

**Files:**
- Create: `crates/app/src/views/settings/secrets.rs`, `crates/app/tests/secrets_pane.rs`, `crates/app/tests/secrets_log.rs`
- Modify: `crates/app/src/view_models.rs` (`SettingsSection::Secrets`: third of `ALL`, title `Secrets`, spelled `secrets`; `ALL` becomes `[SettingsSection; 5]`), `crates/app/src/views/settings/mod.rs` (`mod secrets;` and the `pub use` of its ids; the section's content arm; the pane's fields for the command in flight, its error lines and whether the section is in view; `on_state_changed` gives the command up on a drop and asks for the overview when the section comes into view; the module doc's list of sections), `crates/app/tests/common/secrets.rs` (`FakeSecrets`), `crates/app/tests/app_root.rs` (the switch test), `crates/app/tests/view_models.rs` (`settings_sections_round_trip_their_persisted_names` pins `ALL`)
- Test: `crates/app/tests/secrets_pane.rs`, `crates/app/tests/secrets_log.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/view_models.rs`; `crates/app/tests/settings_pane.rs` and `crates/app/tests/agent_defaults.rs` must still pass unchanged (they iterate `ALL`, collapse Limits, and scroll to Source repositories)

**Interfaces:**
- Consumes: Task 1's `ShellModel::secrets`, `ShellState::secret_commands`, `SecretCommands`, `LinkError::logged`; Task 2's view model and fixtures.
- Produces:
  - Element ids, each a `pub const` or `pub fn` in `secrets.rs`, re-exported from `views::settings`: `SECRETS_INTRO_ID`, `SECRETS_CHECK_ID` (the button), `SECRETS_CHECK_ERROR_ID`, `SECRETS_FILE_ID`, `SECRETS_FILE_NOTE_ID`, `SECRETS_UNKNOWN_ID` (the "not said yet" or not-connected line), `AGENT_ENV_GROUP_ID` (a group named `Agent environment`), `AGENT_ENV_HELP_ID`, `AGENT_ENV_INHERITED_ID`, `AGENT_ENV_NO_WALL_ID`, `AGENT_ENV_EMPTY_ID`, `ADD_VARIABLE_ID`, `PROVIDERS_GROUP_ID`, `NO_PLUGIN_SECRETS_ID`, `UNUSED_LINE_ID`; `sign_in_line_id(ix: usize)`, `provider_line_id(ix: usize)`, `plugin_group_id(plugin_id: &str)`, and per row `secret_row_id`, `secret_origin_id`, `secret_state_id`, `secret_state_mark_id`, `secret_message_id`, `secret_warning_id`, `secret_warning_mark_id`, `secret_change_id`, `secret_remove_id`, `secret_row_error_id`, each `fn(&RowTarget) -> ElementId`. A row's id names its target with a separator no id or name holds: `secrets-var-<name>` and `secrets-plugin-<plugin id>/<key>`, suffixed per part.
  - `tests/common/secrets.rs` gains `FakeSecrets`, as `FakeIntents` (`tests/common/intents.rs:52`): each call is recorded in `pub calls: RefCell<Vec<SecretCall>>`, then takes the next queued reply or waits for `answer`:
    ```rust
    #[derive(Debug, Clone, PartialEq)]
    pub enum SecretCall {
        Refresh, Check,
        SetPlugin { plugin_id: String, key: String, pointer: PointerInput },
        RemovePlugin { plugin_id: String, key: String },
        SetVariable { name: String, pointer: PointerInput },
        RemoveVariable { name: String },
    }
    pub enum SecretReply { Overview(SecretsOverview), Status(SecretStatus), Variable(AgentVariable), Removed, Failed(LinkError) }
    impl FakeSecrets {
        pub fn queue(&self, reply: SecretReply);
        /// Answers the oldest call still waiting (a reply of another call's kind panics, naming the call).
        pub fn answer(&self, reply: SecretReply);
    }
    impl SecretCommands for FakeSecrets;
    ```
- The section draws, top to bottom: the first line; `Check now`, and under it its error line; the file line and its note (while the file cannot be used); the agent environment (its caption naming the group; the help line; `A value an agent only inherited is not masked.`; `Workspaces on one computer are no wall between their agents.`; its rows, or `variables_empty_text`; the sign-in lines; `Add variable`); `Providers` (when there is one); one labeled group per plugin under its name, or `No plugin declares a secret.`; the unused line. A row: its title (and key, muted), its origin, its state's mark (6 px, its tone's token) and word, its sentence under it, the daemon's warning under that (a `status-warn` mark, then the text, `status-warn`), `Change`, and `Remove` when removable. Without an overview only the first line, `Check now` and the unknown line show. In the voice and layout of the Limits and Source repositories sections: labeled groups, `Label`s with ids, small outline buttons.
- `SettingsPane` gains: `secrets_busy: Option<(SecretsBusy, Task<()>)>`, the one secrets command in flight (dropping the task gives it up), with `pub(super) enum SecretsBusy { Check }` (Task 4 adds `Save` and `Remove(RowTarget)`); `secrets_check_error: Option<String>`; `secret_row_error: Option<(RowTarget, String)>` (Task 4 fills it); `secrets_refresh: Option<Task<()>>` (a refresh blocks nothing); `secrets_in_view: bool`.
- Check now sends `check_secrets` through `answered` with the shell's command timeout. While it runs it reads `Checking…` with loading and is disabled, as is every other control of the section; the answer reaches the rows through the model (the link sends it). No answer in time: `CHECK_GOES_ON_TEXT`; a refusal: `secret_error_text`; a dropped connection: `DAEMON_SILENT_TEXT`. Check now is disabled while not connected. While the file cannot be used, `Add variable` and every row's `Change` and `Remove` are disabled (their wiring is Task 4's; here they draw disabled). The pane logs a check as `checking the secrets` (debug) and its failure by `LinkError::logged()` (warn).
- In view (decision 2): the pane keeps whether `right_view()` is `RightView::Entry(RailEntry::Settings)` and the section is expanded; on that turning true while connected it sends `refresh_secrets` once (a failure is logged at debug by `logged()` and shown nowhere).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/secrets_pane.rs: `open_shell_options` with a model that is connected and holds
  // `design_overview()` (SecretsLoaded), a FakeSecrets as `secret_commands`, a command timeout of
  // 200 ms; Settings is the right dock's view.
  #[gpui_kit::test]
  fn the_section_sits_between_agent_defaults_and_source_repositories_and_shows_each_row(cx: &mut TestAppContext) {
      // SettingsSection::ALL == [Appearance, AgentDefaults, Secrets, Repositories, Limits]
      // the group "Secrets" holds, in order: SECRETS_INTRO_ID (SECRETS_INTRO), SECRETS_CHECK_ID ("Check now",
      //   enabled), AGENT_ENV_GROUP_ID named "Agent environment" with AGENT_ENV_HELP_ID, AGENT_ENV_INHERITED_ID,
      //   AGENT_ENV_NO_WALL_ID (their exact texts), the rows GH_TOKEN then NPM_TOKEN, ADD_VARIABLE_ID;
      //   PROVIDERS_GROUP_ID with provider_line_id(0) "Fake Vault: ready"; plugin_group_id("fake-vault"),
      //   ("github"), ("jira"); UNUSED_LINE_ID
      // GH_TOKEN: origin "Fake Vault: team/github-token", state "Not signed in", message "Fake Vault is not
      //   signed in", Change and Remove drawn, no secret_warning_id
      // GitHub's token: "GitHub sign-in", key "token", "GitHub CLI (gh)", "Resolves", Change, no Remove
      // GH_TOKEN's secret_state_mark_id is 6 px and painted with status-warn (painted_at, token_background),
      //   NPM_TOKEN's with status-ok
      // no label of the section (no form open) holds "this computer"
  }

  #[gpui_kit::test]
  fn the_daemon_s_warning_shows_beside_its_variable_as_a_warning(cx: &mut TestAppContext) {
      // warned_overview(): GATEWAY_URL's secret_warning_id reads DAEMON_WARNING exactly; its
      //   secret_warning_mark_id is painted with status-warn; its state still reads "Resolves", its mark status-ok
  }

  #[gpui_kit::test]
  fn check_now_reads_checking_until_the_answer_and_a_late_overview_still_lands(cx: &mut TestAppContext) {
      // click SECRETS_CHECK_ID: fake.calls == [SecretCall::Check]; the button reads "Checking…" and is
      //   disabled, as are every secret_change_id and ADD_VARIABLE_ID; a second click sends nothing
      // fake.answer(Overview(resolved)), then the test dispatches SecretsLoaded(resolved) with GH_TOKEN ok:
      //   "Check now" again; GH_TOKEN's state reads "Resolves" and its message is gone
      // a check not answered: after the timeout the button is back and SECRETS_CHECK_ERROR_ID reads
      //   CHECK_GOES_ON_TEXT; a SecretsLoaded dispatched after that still updates the rows
      // a refusal (Failed(api_error(409, "secrets_file_unusable", FILE_SENTENCE))): FILE_SENTENCE under the button
      // a check waiting when ConnectionChanged(Reconnecting) arrives: "The daemon did not answer"
      // not connected: Check now disabled
  }

  #[gpui_kit::test]
  fn a_file_that_cannot_be_used_is_said_and_the_edits_wait_for_it(cx: &mut TestAppContext) {
      // unusable_overview(): SECRETS_FILE_ID reads the file line, SECRETS_FILE_NOTE_ID FILE_STOPS_AGENTS;
      //   AGENT_ENV_EMPTY_ID reads VARIABLES_UNREADABLE_TEXT, and no label reads "No variables."; ADD_VARIABLE_ID
      //   and every row's Change disabled; the plugins' rows drawn; Check now enabled and sends a check
  }

  #[gpui_kit::test]
  fn without_an_overview_only_the_first_line_and_check_now_show(cx: &mut TestAppContext) {
      // connected, no overview: SECRETS_UNKNOWN_ID "The daemon has not said where its secrets point yet.",
      //   no AGENT_ENV_GROUP_ID; offline: "Not connected to the daemon", Check now disabled
  }

  #[gpui_kit::test]
  fn the_section_asks_for_the_overview_when_it_comes_into_view(cx: &mut TestAppContext) {
      // at open, Settings shown and Secrets expanded: no call
      // collapse, then expand the section: exactly one SecretCall::Refresh
      // reveal Intents, then Settings: one more; with the section collapsed meanwhile: none
      // not connected: none
  }

  #[gpui_kit::test]
  fn a_workspace_on_another_machine_shows_its_daemon_s_section_the_same_way(cx: &mut TestAppContext) {
      // `workspace_is_remote: true`, design_overview(): the same rows and lines; no label (no form open)
      //   holds "this computer"
  }

  // crates/app/tests/app_root.rs. Review Focus 1, beside a_switch_drops_the_plugins_of_the_workspace_it_leaves.
  #[gpui_kit::test]
  fn a_switch_drops_the_secrets_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
      // Local's shell is given SecretsLoaded(design_overview()); with Settings shown in the right dock
      //   (revealed first if it is not), its Secrets section draws GH_TOKEN's row
      // open_workspace(studio): the section shows "The daemon has not said where its secrets point yet." and
      //   no secret_row_id; the shell state's model has no overview
  }

  // crates/app/tests/secrets_log.rs: a test binary of its own, with one test; Tasks 4 and 5 add to it.
  // The global subscriber at TRACE captures everything into a buffer.
  #[gpui_kit::test]
  fn the_secrets_section_logs_no_name_no_reference_and_no_sentence(cx: &mut TestAppContext) {
      // the model holds design_overview() with one more variable A1_PASTED_5ecret_NAME pointing at
      //   prov("fake-vault", "team/5ecret-ref")
      // Check now refused: Failed(api_error(409, "secrets_file_unusable",
      //   "secrets.toml cannot be used: agent_env.A1_PASTED_5ecret_NAME: the name is reserved"))
      // Check now not answered (timeout); a refresh refused the same way
      // the log holds "daemon answered 409 secrets_file_unusable" (the capture works) and no "5ecret"
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test secrets_pane 2>&1 | head -20`.

- [ ] **Step 3: Write the section** as under Interfaces. Update `tests/view_models.rs`'s pin of `ALL` and of the spellings and titles (`secrets`, `Secrets`).

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test secrets_pane --test secrets_log --test app_root --test view_models --test settings_pane --test agent_defaults`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): a Secrets section in Settings, with Check now`.

---

### Task 4: Change, Add variable and Remove

**Files:**
- Modify: `crates/app/src/views/settings/secrets.rs` (the form; Change, Add variable, Remove), `crates/app/src/views/settings/appearance.rs` (`Choice::PointsTo`: its id and label, its focus handles in `sync_radio_focus` sized to the open form's choices, `choose`, and `choice_disabled` while a Save runs), `crates/app/src/views/settings/mod.rs` (the form's state and its inputs' subscriptions; the form's ids in the `pub use`)
- Test: `crates/app/tests/secrets_pane.rs`, `crates/app/tests/secrets_log.rs`

**Interfaces:**
- Consumes: Tasks 1 to 3 (`SecretCommands`, `RowTarget`, `SecretRowVm::prefill`, `form_start`, `points_to_choices`, `field_label`, `pointer_of`, `new_variable_name`, `secret_error_text`, `ShellState::workspace_is_remote()`).
- Produces: element ids `SECRET_FORM_ID` (a labeled group), `SECRET_NAME_INPUT_ID`, `POINTS_TO_ID` (the radio group, named `Points to`), `SECRET_FIELD_INPUT_ID`, `SECRET_FORM_NOTE_ID`, `SECRET_REMOTE_NOTE_ID`, `SECRET_SAVE_ID`, `SECRET_CANCEL_ID`, `SECRET_FORM_ERROR_ID`.
- The form is a labeled group under its row (or under `Add variable`): the `Name` field for a new variable only, the `Points to` radio group (the pane's `radio_group` with `Choice::PointsTo`), the note line under it, `REMOTE_VARIABLE_NOTE` under that while the variable is chosen on a Workspace on another machine, the one field labelled as `field_label` says, `Save` and `Cancel`. Its inputs are `InputState`s made when the form opens, and the field made again with its new placeholder when the choice changes, keeping its text (`InputState::placeholder` is a builder, as `views/workspaces/form.rs:263` makes a field). Enter in a field saves; Escape in a field (the input's `Escape` action, caught as `views/filter_bar.rs:834` does) and `Cancel` close the form. Typing clears the form's error line.
- `Save` (`SecretsBusy::Save`) sends `set_plugin_secret` or `set_agent_variable` with `pointer_of`, through `answered` with the command timeout; it is disabled while a field it needs is empty; while it runs the form is disabled and `Save` shows loading; the answer closes the form (the row changes when the overview arrives); a refusal (`secret_error_text`) or no answer (`DAEMON_SILENT_TEXT`) shows under the form and keeps what was typed. `Remove` (`SecretsBusy::Remove(target)`) sends `remove_plugin_secret` or `remove_agent_variable`; its failure shows in the row's error line (`secret_row_error`). One command at a time in the section (Task 3). The log names the command's kind (and a plugin's id and declared key), never a variable's name or what was typed; a failure by `LinkError::logged()`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/secrets_pane.rs. Review Focus 2.
  #[gpui_kit::test]
  fn change_opens_the_form_from_the_row_and_save_sends_its_pointer(cx: &mut TestAppContext) {
      // Change on GH_TOKEN: SECRET_FORM_ID open under its row; POINTS_TO_ID has "Fake Vault" checked; the field
      //   labelled "Path" holds "team/github-token"; no SECRET_NAME_INPUT_ID; the form holds exactly one text
      //   input; SECRET_FORM_NOTE_ID reads "A command is written in secrets.toml on the daemon's machine."
      // choose "A variable of the daemon": the field is "Variable name", placeholder "SMITHAGENTS_SECRET_WORK_NPM"
      // type "SMITHAGENTS_SECRET_A1_PANE", Save: fake.calls ends with
      //   SecretCall::SetVariable { name: "GH_TOKEN".into(), pointer: PointerInput::Env { name: "SMITHAGENTS_SECRET_A1_PANE".into() } };
      //   the form is disabled and Save loading until the answer; closed after it
      // Change on GitHub's token: Points to offers the variable and Fake Vault; on fake-vault's own `config`,
      //   the variable only
      // Change on NPM_TOKEN while GH_TOKEN's form is open: one form, NPM_TOKEN's; what was typed is gone
  }

  #[gpui_kit::test]
  fn the_daemon_s_warning_never_stops_a_save(cx: &mut TestAppContext) {
      // warned_overview(): Change on GATEWAY_URL; the form shows no warning of its own; type "A1_OTHER_GATEWAY",
      //   Save: SetVariable { name: "GATEWAY_URL", pointer: Env { name: "A1_OTHER_GATEWAY" } } sent
  }

  #[gpui_kit::test]
  fn add_variable_asks_for_a_name_and_a_refusal_keeps_what_was_typed(cx: &mut TestAppContext) {
      // Add variable: the form under ADD_VARIABLE_ID with Name (placeholder "GH_TOKEN") and the field: two inputs;
      //   Save disabled until both hold text
      // Name "PATH", field "SMITHAGENTS_SECRET_A1_X", Save: the fake answers Failed(api_error(400, "invalid_variable",
      //   "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the daemon's: an agent's variable cannot have one."))
      //   : SECRET_FORM_ERROR_ID shows it; the inputs still hold "PATH" and "SMITHAGENTS_SECRET_A1_X"; typing clears it
      // a Save not answered: "The daemon did not answer" under the form after the timeout; the form stays
      // Enter in the field saves; Escape closes the form; Cancel closes it with nothing more sent
  }

  #[gpui_kit::test]
  fn remove_is_offered_for_entries_of_the_file_only_and_sends_its_target(cx: &mut TestAppContext) {
      // GH_TOKEN's Remove: SecretCall::RemoveVariable { name: "GH_TOKEN".into() }
      // GitHub's token (plugin_command) and fake-vault's config (daemon_variable): no Remove
      // Jira's token (provider): Remove sends SecretCall::RemovePlugin { plugin_id: "jira".into(), key: "token".into() };
      //   a refusal shows in secret_row_error_id of that row
  }

  #[gpui_kit::test]
  fn on_another_machine_the_variable_choice_says_where_its_variables_come_from(cx: &mut TestAppContext) {
      // workspace_is_remote: Add variable, the variable chosen: SECRET_REMOTE_NOTE_ID reads REMOTE_VARIABLE_NOTE;
      //   Fake Vault chosen: gone; a local Workspace: never drawn
  }

  // crates/app/tests/secrets_log.rs: the one test gains, after Task 3's steps:
  //   Add variable, Name "A1_PASTED_5ecret_NAME", field "SMITHAGENTS_SECRET_A1_X", Save refused
  //   Failed(api_error(400, "invalid_variable", "…")); a Save not answered; a Remove of the 5ecret variable refused
  //   (404 variable_not_found): the log holds "daemon answered 400 invalid_variable" and still no "5ecret"
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test secrets_pane change_opens 2>&1 | head -20`.

- [ ] **Step 3: Write the form, Change, Add variable and Remove** as under Interfaces.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test secrets_pane --test secrets_log --test settings_pane`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): set, change and remove a secret's pointer from Settings`.

---

### Task 5: A refusal for the agent's environment sends the owner to Settings, Secrets

**Files:**
- Modify: `crates/app/src/secrets_vm.rs` (`SEE_SECRETS`, `OPEN_SECRETS_LABEL`, `sends_to_secrets`), `crates/app/src/intent_vm.rs` (`start_error_text` and `daemon_text` clean with the plugin contract's `text::line` in place of `one_line`, their cuts unchanged; `polish_failed_text`), `crates/app/src/views/intents/actions.rs` (`start_error_line` gains the button; it takes the pane's context), `crates/app/src/views/intents/detail.rs` (the polish failure's text through `polish_failed_text`, and the button beside Try again), `crates/app/src/views/intents/mod.rs` (`:416`, an intent command's failure logged by `e.logged()`), `crates/app/src/tools_vm.rs` (`waits_for_a_secret`), `crates/app/src/views/tool_view.rs` (the button under the plugin's state line), `crates/app/src/views/settings/mod.rs` (the module doc: Secrets is asked for too; `focus_section` scrolls to it and focuses nothing)
- Test: `crates/app/tests/intent_vm.rs`, `crates/app/tests/intent_actions.rs`, `crates/app/tests/intent_detail.rs`, `crates/app/tests/tools_pane.rs`, `crates/app/tests/secrets_log.rs`

**Interfaces:**
- Consumes: Task 1's `LinkError::logged`; Task 3's `SettingsSection::Secrets`; `ShellState::request_settings_focus` (`shell_state.rs:549`).
- Produces:
  ```rust
  // crates/app/src/secrets_vm.rs
  /// How the daemon's sentence for the agent's environment ends (docs/plugins.md, the agent's environment).
  pub const SEE_SECRETS: &str = "See Settings, Secrets.";
  pub const OPEN_SECRETS_LABEL: &str = "Open Settings, Secrets";
  /// Whether the daemon's raw `message` ends with SEE_SECRETS (white space at its end aside).
  pub fn sends_to_secrets(message: &str) -> bool;

  // crates/app/src/intent_vm.rs
  /// "Polish failed: <message>", the message cleaned and cut at 300 characters, then "…".
  pub fn polish_failed_text(message: &str) -> String;

  // crates/app/src/tools_vm.rs
  /// The plugin waits for a secret: `needs_auth` naming a key (`missing` not empty).
  pub fn waits_for_a_secret(state: &PluginState) -> bool;
  ```
  Element ids: `START_ERROR_SECRETS_ID` (`views/intents/actions.rs`), `POLISH_SECRETS_ID` (`views/intents/detail.rs`), `TOOL_SECRETS_ID` (`views/tool_view.rs`), each a small outline button `Open Settings, Secrets` that calls `request_settings_focus(SettingsSection::Secrets, cx)`: shown beside the start error when `sends_to_secrets(last_start_error)`, beside a polish failure when `sends_to_secrets(message)`, and under a tool's state line when `waits_for_a_secret(&tool.state)`.
- Send's own failure line keeps its text (`intent_error_text`, now cleaned); the detail already leaves it out when the start error repeats it (`error_line_repeats_start_error`), so its button is the start error's.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/intent_vm.rs
  #[test]
  fn a_refusal_for_the_agent_s_environment_is_cleaned_and_sends_to_secrets() {
      let sentence = "the agent's environment could not be put together: GH_TOKEN (Fake Vault is not signed in). See Settings, Secrets.";
      let start = format!("could not start the agent: {sentence}");
      assert_eq!(start_error_text(&start), format!("The agent could not start: {sentence}"));
      assert!(sends_to_secrets(&start));
      assert!(sends_to_secrets(&format!("polish pass 1 could not start: {sentence}\n")));
      assert!(!sends_to_secrets("polish pass 1 timed out; retry"));
      assert_eq!(start_error_text("could not start the agent: a\u{202e}b\u{1b}c"), "The agent could not start: a b c");
      assert_eq!(
          polish_failed_text(&format!("polish pass 1 could not start: {sentence}")),
          format!("Polish failed: polish pass 1 could not start: {sentence}")
      );
      let long = polish_failed_text(&"é".repeat(400));
      assert_eq!(long.strip_prefix("Polish failed: ").unwrap().chars().count(), 301);
      assert_eq!(intent_error_text(&api_error("agent_env_unresolved", "x\u{200b}y")), "X y");
      // the existing tests of start_error_text and intent_error_text pass unchanged
  }

  // crates/app/tests/intent_actions.rs
  #[gpui_kit::test]
  fn a_start_refused_for_the_agent_s_environment_opens_settings_secrets(cx: &mut TestAppContext) {
      // an intent whose last_start_error is the sentence above: START_ERROR_ID reads it; START_ERROR_SECRETS_ID
      //   "Open Settings, Secrets"; click: right_view() == RightView::Entry(RailEntry::Settings) and Secrets expanded
      // Send refused 409 agent_env_unresolved with that start error's text, and the intent upserted with it as
      //   its last_start_error (as the daemon records it): one line, the start error's, with the button
      // a start error "could not start the agent: no directory at /moved/repo": no button
  }

  // crates/app/tests/intent_detail.rs
  #[gpui_kit::test]
  fn a_pass_refused_for_the_agent_s_environment_opens_settings_secrets(cx: &mut TestAppContext) {
      // Phase::Failed { message: "polish pass 1 could not start: <sentence>" }: POLISH_FAILED_ID reads
      //   polish_failed_text(message); POLISH_SECRETS_ID beside Try again opens Settings, Secrets
      // Phase::Failed "polish pass 1 timed out; retry": no button; a message with U+202E reads it as a space
  }

  // crates/app/tests/tools_pane.rs
  #[gpui_kit::test]
  fn a_tool_waiting_for_a_secret_opens_settings_secrets(cx: &mut TestAppContext) {
      // GitHub's plugin with_state(github_status(), needs_auth()) (missing ["token"]) and its tool's `state` the
      //   same (the view reads the tool's): TOOL_SECRETS_ID shown; click opens Settings, Secrets
      // auth_rejected() (missing empty) and Ready: no button
  }

  // crates/app/tests/secrets_log.rs: the one test gains: an intent's Send refused with
  //   FakeIntents::api_error(409, "agent_env_unresolved", "could not start the agent: the agent's environment
  //   could not be put together: A1_PASTED_5ecret_NAME (Fake Vault is not signed in). See Settings, Secrets.")
  //   : the log holds "intent command failed: daemon answered 409 agent_env_unresolved" and still no "5ecret"
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test intent_vm a_refusal_for 2>&1 | head -20`.

- [ ] **Step 3: Write it** as under Interfaces: the smallest edit in `intent_vm.rs` and `views/intents/actions.rs` (another branch changes both).

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test intent_vm --test intent_actions --test intent_detail --test tools_pane --test secrets_log`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): a refusal for the agent's environment opens Settings, Secrets`.

---

### Task 6: The guides

**Files:**
- Modify: `docs/plugins.md` (the Secrets section's "Not here yet" and its upgrade note; "In the app"; "Not built yet"), `docs/workspaces.md` ("What a new Workspace starts without", "A sign-in per Workspace")
- Test: none beyond the full check; each sentence is checked against the code it states

**Interfaces:**
- Consumes: Tasks 1 to 5 as built.
- Produces: the guides' word on the app.

- [ ] **Step 1: `docs/plugins.md`.** In the Secrets section, replace **Not here yet** (`docs/plugins.md:1708-1710`) with a paragraph **In the app**: Settings, Secrets shows the open Workspace's daemon's secrets and agent variables (for a Workspace on another machine, that machine's daemon's, through the same connection), each with its origin, its state, its sentence and the daemon's warning; nothing of a value reaches the app. Check now checks everything (as `{}` does, with its renewals and the queue's wake). The form sets a variable or a provider pointer and never takes a value; a command pointer is written in the file by hand; Remove removes an entry. While the file cannot be used the section says so and the edits wait. It says, as this guide does, that a mistake in a plugin's table stops every agent's messages, starts and polish passes, that a value an agent only inherited is not masked, and that Workspaces on one computer are no wall between their agents. In the upgrade note (`:1418-1420`), `See Settings, Secrets.` names the app's section, which shows the file's sentence, in place of "a section the app does not have yet". In "In the app" (`:603`), one sentence: a tool whose plugin waits for a secret offers `Open Settings, Secrets`, as an intent's start error and a polish pass refused for the agent's environment do. In "Not built yet" (`:2409-2411`), the first bullet no longer counts the secrets among what the app has no screen for.

- [ ] **Step 2: `docs/workspaces.md`.** In "What a new Workspace starts without", the `secrets.toml` bullet (`:98`) adds that its entries can be set again in that Workspace's Settings, Secrets. In "A sign-in per Workspace" (`:102-112`), one sentence: Settings, Secrets of each Workspace shows its own `[agent_env]` (for a Workspace on another machine, that machine's), says when a sign-in is assigned, and shows the daemon's warning about an `env` pointer to a variable agents inherit. Keep "on this computer" only where a sentence is about the app's own computer.

- [ ] **Step 3: Check every new sentence against the code** it states (the section's texts in `crates/app/src/secrets_vm.rs`, the link's reads in `crates/app/src/link/secrets.rs`), and the public-repository rule.

- [ ] **Step 4: Run the full check**, then commit — `docs: the Secrets section of Settings, in the guides`.

---

## After the last task

- The whole-branch review reads the app's diff against the design's "The app" section, the Global Constraints and the Review Focus; checks that no field, log line or test fixture of the app holds a value, and no log line a name, a reference or a sentence of the daemon; that every text of the daemon the app shows passes the cleaner; that the section shows nothing of a Workspace after a switch away from it; and that the wire, `crates/core`, `crates/client` and `crates/server` are unchanged.
- Nothing is pushed or merged; the coordinator merges into the local `main`.
