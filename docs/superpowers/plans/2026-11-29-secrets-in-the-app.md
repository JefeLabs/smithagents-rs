# Secrets in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Settings gains a Secrets section, Workspace scope, that shows where every declared secret and every variable of the agent environment points, whether it resolves and why not, checks them on request, and sets, changes and removes a pointer, never a value, for the open Workspace's daemon only.

**Architecture:** The model keeps the open Workspace's overview (`GET /v1/secrets`) as it keeps the limits status: the link reads it at connect, again after every `secrets_updated` event and after every secrets command, and a switch of Workspace, which builds a new shell, starts from none. A `SecretCommands` seam, like the intent and feedback commands, carries Check now and the pointer edits; a GPUI-free view model (`secrets_vm`) holds every text and table; the section in `crates/app/src/views/settings/secrets.rs` draws rows and the one inline form.

**Tech Stack:** Rust stable (edition 2021), GPUI through `gpui-kit` (pinned), tokio for the link; nothing new.

**Spec:** `docs/superpowers/specs/2026-11-28-secrets-service-design.md` ("The app", "Routes"). Built after plans 1 to 3 of the secrets service (`docs/superpowers/plans/2026-11-28-secrets-service.md`, `2026-11-28-secret-providers.md`, `2026-11-29-the-agents-environment.md`), whose client calls and wire types it uses as they define them, on the branch rebased onto `main` with several Workspaces merged (`AppRoot`, one shell per open Workspace, Settings ending with Limits; `docs/workspaces.md`).

## Scope

In this plan: the model's overview and its actions; the link's reads and the commands seam; the view model of every text; the Secrets section with its rows, Check now, the form, Change, Add variable and Remove; the guide's word on the app.

Not in this plan: a sign-in screen, a list of sign-ins, checking on a timer (the sign-in service); a place to type a value (never); a plugin settings screen. Nothing here may close them off.

## Global Constraints

- **The anti-goal.** No field anywhere takes a value: the form asks for a variable's name or a provider's reference, never a secret. The app holds no value (the overview carries none) and logs no reference and no text from `secrets.toml`: a log line names a plugin, a key its manifest declares and a state; never a variable of `[agent_env]` (a key of the file), an origin's variable, provider or reference, nor the file's message (`file.message`). The app shows a variable's NAME, its pointer's origin and its state.
- **Words.** SmithAgents; a Workspace, never a "Space"; the made-up provider in tests and docs is `fake-vault` ("Fake Vault"); the owner's own command-line tools are never named.
- **Public repository.** No personal names, emails, tokens, home-directory paths or private repository names anywhere committed.
- **Tests** never launch the app, capture the screen, open a native dialog or use the network beyond loopback. GPUI tests are headless (`#[gpui_kit::test]`) with a fake `SecretCommands`; a link test runs the real daemon from `common::daemon_bin()` with `fake-claude`, never asks for a check of everything (a built-in GitHub plugin beside the daemon binary would run the machine's `gh`), and gives the daemon only variables named `A1_…` with fake values.
- **`unsafe_code` is forbidden.** No new crate dependency. Colours are tokens (`status-ok`, `status-warn`, `status-error`, `muted-foreground`, `destructive`); a state is never shown by colour alone: its word is always there.
- **One Workspace at a time.** The section reads the open Workspace's daemon only; after a switch nothing of the Workspace left behind is shown (the new shell's model starts with no overview).
- **Texts** (exact, from the design, completed where it leaves a text to the builder):

  | Where | Text |
  | --- | --- |
  | section title | `Secrets` |
  | first line | `SmithAgents keeps no secret. Each row is a pointer the daemon follows when the secret is needed: a variable, a command, or a reference a provider resolves.` |
  | button | `Check now`; `Checking…` while it runs |
  | file cannot be used | the daemon's `file.message` (`secrets.toml cannot be used: REASON`), then `. Nothing resolves until it is fixed.` |
  | no overview, connected | `The daemon has not said where its secrets point yet.` |
  | no overview, not connected | `Not connected to the daemon` (the existing `NOT_CONNECTED_TEXT`) |
  | agent environment caption | `Agent environment` |
  | its help line | `Variables every agent's process is given, on top of the daemon's own environment.` |
  | no variable | `No variables.` |
  | a sign-in is assigned | `Agents sign in with the variables above: the daemon's own sign-in variables are not passed on to them.` |
  | a variable's warning | its `warning` as the daemon gives it (a fixed sentence, for an `env` pointer whose variable every agent inherits), under the row's sentence; none when `null` |
  | button | `Add variable` |
  | no plugin declares a secret | `No plugin declares a secret.` |
  | providers caption | `Providers` |
  | a provider | `NAME: ready` when usable, else its `message` |
  | unused entries | `secrets.toml has entries nothing uses: TABLE.KEY, TABLE.KEY.` |
  | row buttons | `Change`; `Remove` (only when the origin is `env`, `command` or `provider`) |
  | form | `Name` (placeholder `GH_TOKEN`; a new variable only), `Points to`, `A variable of the daemon`, one choice per provider by `name`, the field `Variable name` (placeholder `WORK_NPM_TOKEN`) or the provider's `reference_label` (placeholder its `reference_example`), `Save`, `Cancel`, and under the choice `A command is written in secrets.toml on the daemon's machine.` |

  | Origin | Shown as |
  | --- | --- |
  | `none` | `Nothing` |
  | `env` | `Variable WORK_NPM_TOKEN` |
  | `command` | `Command /opt/homebrew/bin/gh (2 arguments)` (`1 argument`; `no arguments`) |
  | `provider` | `Fake Vault: team/jira-token` (the provider's id when no provider of that id is listed) |
  | `daemon_variable` | `Variable SMITHAGENTS_SECRET_GITHUB__TOKEN` |
  | `plugin_command` | `GitHub CLI (gh)` |

  | State | Shown as | Token |
  | --- | --- | --- |
  | `unchecked` | `Not checked` | `muted-foreground` |
  | `ok` | `Resolves` | `status-ok` |
  | `not_set` | `Not set` | `status-warn` |
  | `empty` | `Empty` | `status-warn` |
  | `signed_out` | `Not signed in` | `status-warn` |
  | `unavailable` | `Unavailable` | `status-error` |
  | `failed` | `Failed` | `status-error` |
- **The full check**, the last step before each task's commit, from the worktree's root: run only `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. `GATE BUSY` means: run the same command again at once. Judge it by `cargo test`'s exit and the three other exits, never by pass counts. A failing test is a real failure until shown otherwise; never load the machine on purpose. `cargo themegen check` is part of it: a token the section paints with must exist.
- **Commits:** one per task, in the style of `git log`, with a body that says what changed and why, ending with the session's co-author trailer. Never push, merge, amend, force, `git reset --hard` or bare `git stash`.

## Decisions made while planning

1. **The overview is loaded like the limits status**: at connect (a read that fails sends `SecretsUnknown`, which drops what the model had), again after every `secrets_updated` event (the daemon sends one for every real change, and the overview is small), and after every secrets command the link sends. No timer. Expanding the section also asks for it once, so a hand edit of `secrets.toml` shows when the owner looks (the daemon reads a changed file on that read).
2. **Section order:** Appearance, Agent defaults, **Secrets**, Source repositories, Limits (the design put it between Agent defaults and Source repositories; Limits came later, at the end). Its persisted spelling is `secrets`; collapsed or not is remembered in `app-state.json` like the others.
3. **The file line is the daemon's sentence and the design's tail**: the daemon's message already begins `secrets.toml cannot be used:`, so the app adds only `. Nothing resolves until it is fixed.`
4. **A provider's line** is `NAME: ready`, or the provider's own message, which already names it (`Fake Vault is turned off`).
5. **One form open at a time, inline**, under the row it changes (or under Add variable); opening another closes it and drops what was typed. `Change` pre-fills it from the row's origin: `env` chooses the variable and fills its name; `provider` chooses that provider (when it is listed) and fills the reference; any other origin starts on the variable, empty. For a provider plugin's own secret the form offers the variable only (the daemon refuses a provider there).
6. **Nothing is optimistic.** While a command is in flight its control shows loading and the section's other commands are disabled; the row changes when the overview the link reads after the answer reaches the model. A refusal shows the daemon's message under the form (or under the row, for Remove; under Check now for a check); no answer within the shell's command timeout, or a dropped connection, shows `The daemon did not answer`.
7. **Remove asks nothing**: it removes a pointer, never a value, and `Change` puts one back.
8. **A daemon's refusal shows its own message**, put on one line and cut to 300 characters (as a start error is): the secrets routes' messages are written to be shown. A transport failure shows the shell's existing sentences.
9. **The sign-in line** shows when a variable of the agent environment `assigns_sign_in` (plan 3's one rule, from `smithagents_core::secrets`), so the app and the daemon never disagree about which names count.
10. **A refusal elsewhere needs nothing new**: Send's and a chat message's `agent_env_unresolved` already show the daemon's message (`intent_error_text` falls back to it; the web chat shows a refusal's sentence), which ends `See Settings, Secrets.`

## Review Focus

1. **Another Workspace's secrets after a switch**, or a row of the old daemon while the new one's first read has not come: nothing is shown but the "not said yet" line. (Task 3)
2. **A value typed into the form:** no field accepts a secret, the form's fields are exactly the name (for a new variable) and the one pointer field, and the daemon's refusal of a command pointer or a bad name shows its sentence with the typed text kept. (Task 4)
3. **A row that lies:** an origin shown with the wrong provider name, a command's arguments shown (they are counted), a state shown by colour alone, a stale row after Check now or after a change made elsewhere (an event). (Tasks 2, 3)
4. **A command that never answers or a connection that drops** while Check now, Save or Remove waits: the control comes back with `The daemon did not answer`, and a late overview still updates the rows. (Tasks 3, 4)
5. **The daemon cannot read `secrets.toml`:** the section says so in the daemon's words, keeps every row with its last state, and Check now still works. (Task 3)

---

### Task 1: The overview in the model, the link's reads, and the commands seam

**Files:**
- Modify: `crates/app/src/model.rs` (`Action::SecretsLoaded`, `Action::SecretsUnknown`, `ShellModel::secrets`), `crates/app/src/link.rs` (the read at connect, the reads after `secrets_updated` and after each command, `SecretCommands` and its `DaemonLink` implementation), `crates/app/src/shell_state.rs` (`secret_commands`, `set_secret_commands`), `crates/app/src/shell.rs` (`ShellOptions::secret_commands`)
- Create: `crates/app/tests/common/secrets.rs` (`FakeSecrets`), and `pub mod secrets;` in `crates/app/tests/common/mod.rs`
- Test: `crates/app/tests/model.rs`, `crates/app/tests/link.rs`

**Interfaces:**
- Consumes: plans 1 to 3's client calls (`secrets`, `check_secrets`, `check_agent_env`, `set_plugin_secret`, `remove_plugin_secret`, `set_agent_variable`, `remove_agent_variable`) and wire types.
- Produces:
  ```rust
  // model
  Action::SecretsLoaded(SecretsOverview)   // replaces the overview; a change counts in `revision`
  Action::SecretsUnknown                   // the read at connect failed: drops the overview
  impl ShellModel { pub fn secrets(&self) -> Option<&SecretsOverview>; }

  // link
  /// The answer of a secrets command; the model learns of the overview through
  /// `Action::SecretsLoaded`, which the link sends itself after it (a fake leaves
  /// that to the test).
  pub type SecretAnswer<T> = LocalBoxFuture<'static, Result<T, LinkError>>;
  pub trait SecretCommands {
      /// Reads the overview again (opening the section).
      fn refresh_secrets(&self) -> SecretAnswer<SecretsOverview>;
      /// Check now: everything.
      fn check_secrets(&self) -> SecretAnswer<SecretsOverview>;
      fn set_plugin_secret(&self, plugin_id: &str, key: &str, pointer: PointerInput) -> SecretAnswer<SecretStatus>;
      fn remove_plugin_secret(&self, plugin_id: &str, key: &str) -> SecretAnswer<SecretStatus>;
      fn set_agent_variable(&self, name: &str, pointer: PointerInput) -> SecretAnswer<AgentVariable>;
      fn remove_agent_variable(&self, name: &str) -> SecretAnswer<()>;
  }
  impl SecretCommands for DaemonLink;

  // shell_state / shell
  pub fn secret_commands(&self) -> Option<&dyn SecretCommands>;   // injected, else the link
  pub secret_commands: Option<Rc<dyn SecretCommands>>,            // ShellOptions
  ```
- The link reads the overview at connect after the limits status (its failure does not stop the connect), and in `forward`, after it has sent a `secrets_updated` event to the UI, reads it again (bounded like the limits read, at most one read at a time; a failure is logged at debug and sends nothing). Each command sends `SecretsLoaded` with its own answer (a check) or with an overview it reads after the answer (an edit), from the link's runtime, so it is not lost when the caller drops the future.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/model.rs
  #[test]
  fn the_overview_is_replaced_and_dropped_and_counts_as_a_change() {
      let mut m = ShellModel::new();
      let r0 = m.revision();
      m.apply(Action::SecretsLoaded(overview_with("plain-plug")));
      assert_eq!(m.secrets().unwrap().plugins[0].plugin_id, "plain-plug");
      assert!(m.revision() > r0);
      let r1 = m.revision();
      m.apply(Action::SecretsLoaded(overview_with("plain-plug")));
      assert_eq!(m.revision(), r1, "the same overview changes nothing");
      m.apply(Action::SecretsUnknown);
      assert!(m.secrets().is_none());
  }

  // crates/app/tests/link.rs, against the real daemon (its home's secrets.toml written by the test,
  // mode 0600, with [agent_env] A1_LINK_ONE = { env = "A1_LINK_ONE_VALUE" }; A1_LINK_ONE_VALUE set for the daemon)
  #[tokio::test]
  async fn the_overview_arrives_at_connect_and_again_after_a_change() {
      // the actions before ConnectionChanged(Connected) include SecretsLoaded with agent_env [A1_LINK_ONE unchecked]
      // link.set_agent_variable("A1_LINK_TWO", PointerInput::Env { name: "A1_LINK_ONE_VALUE" }) answers Ok, and an
      //   overview listing A1_LINK_TWO arrives as SecretsLoaded
      // the test then removes A1_LINK_TWO through its own Client (not the link): the event brings an overview without it
      // check_secrets is not called here (Global Constraints); refresh_secrets answers the overview
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test model overview 2>&1 | head -20`.

- [ ] **Step 3: Write it** as under Interfaces; `FakeSecrets` records each call and answers what the test scripts, as `FakeIntents` does.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test model --test link`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): the daemon's secrets overview in the model, and the secrets commands`.

---

### Task 2: The view model of the Secrets section

**Files:**
- Create: `crates/app/src/secrets_vm.rs`, `crates/app/tests/secrets_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod secrets_vm;`)

**Interfaces:**
- Consumes: the wire types; plan 3's `assigns_sign_in`.
- Produces (every text of Global Constraints as a `pub const`, and):
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum StateTone { Neutral, Ok, Warn, Error }
  impl StateTone { pub fn token(self) -> &'static str }       // muted-foreground, status-ok, status-warn, status-error

  pub fn state_label(state: SecretState) -> &'static str;
  pub fn state_tone(state: SecretState) -> StateTone;
  /// The origin as a row shows it; a provider by its name in `providers`, else its id.
  pub fn origin_text(origin: &SecretOrigin, providers: &[ProviderInfo]) -> String;

  /// What a row is about.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum RowTarget { Plugin { plugin_id: String, key: String }, Variable { name: String } }

  #[derive(Debug, Clone, PartialEq)]
  pub struct SecretRowVm {
      pub target: RowTarget,
      /// A plugin secret's label, or a variable's name.
      pub title: String,
      /// A plugin secret's key, shown muted; `None` for a variable.
      pub key: Option<String>,
      pub origin: String,
      pub state: &'static str,
      pub tone: StateTone,
      /// The state's sentence, under the row.
      pub message: Option<String>,
      pub removable: bool,
      /// The pointer the form starts from (Decision 5).
      pub pointer: Option<PointerInput>,
      /// The form may offer providers (not for a provider plugin's own secret).
      pub providers_allowed: bool,
  }

  #[derive(Debug, Clone, PartialEq)]
  pub struct PluginGroupVm { pub plugin_id: String, pub name: String, pub rows: Vec<SecretRowVm> }

  #[derive(Debug, Clone, PartialEq)]
  pub struct SecretsVm {
      /// The file's line when it cannot be used.
      pub file_line: Option<String>,
      pub variables: Vec<SecretRowVm>,
      /// The sign-in line shows.
      pub sign_in_assigned: bool,
      pub providers: Vec<String>,           // one line each
      pub plugins: Vec<PluginGroupVm>,
      pub unused_line: Option<String>,
  }
  pub fn secrets_vm(overview: &SecretsOverview) -> SecretsVm;

  /// A choice of the form's "Points to": the daemon's variable, or a provider.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum PointsTo { Variable, Provider { plugin_id: String } }
  /// The choices, in order: the variable, then each provider by name.
  pub fn points_to_choices(overview: &SecretsOverview, providers_allowed: bool) -> Vec<(PointsTo, String)>;
  /// The field's label and placeholder for `choice`.
  pub fn field_label(choice: &PointsTo, overview: &SecretsOverview) -> (String, Option<String>);
  /// The pointer the form sends.
  pub fn pointer_of(choice: &PointsTo, field: &str) -> PointerInput;

  /// A secrets command's failure: the daemon's own message (one line, at most
  /// 300 characters), or the shell's sentence for a transport failure.
  pub fn secret_error_text(error: &LinkError) -> String;
  ```

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/secrets_vm.rs`)

  ```rust
  #[test]
  fn every_origin_and_state_reads_as_the_design_says() {
      let vault = provider("fake-vault", "Fake Vault");
      for (origin, text) in [
          (SecretOrigin::None, "Nothing"),
          (env("WORK_NPM_TOKEN"), "Variable WORK_NPM_TOKEN"),
          (command("/opt/homebrew/bin/gh", 2), "Command /opt/homebrew/bin/gh (2 arguments)"),
          (command("/bin/x", 1), "Command /bin/x (1 argument)"),
          (command("/bin/x", 0), "Command /bin/x (no arguments)"),
          (prov("fake-vault", "team/jira-token"), "Fake Vault: team/jira-token"),
          (prov("gone-vault", "team/x"), "gone-vault: team/x"),
          (daemon_variable("SMITHAGENTS_SECRET_GITHUB__TOKEN"), "Variable SMITHAGENTS_SECRET_GITHUB__TOKEN"),
          (plugin_command("gh", "GitHub CLI"), "GitHub CLI (gh)"),
      ] { assert_eq!(origin_text(&origin, &[vault.clone()]), text); }
      for (state, label, token) in [
          (Unchecked, "Not checked", "muted-foreground"), (Ok, "Resolves", "status-ok"),
          (NotSet, "Not set", "status-warn"), (Empty, "Empty", "status-warn"),
          (SignedOut, "Not signed in", "status-warn"), (Unavailable, "Unavailable", "status-error"),
          (Failed, "Failed", "status-error"),
      ] { assert_eq!((state_label(state), state_tone(state).token()), (label, token)); }
  }

  #[test]
  fn the_section_s_lines_come_from_the_overview() {
      let vm = secrets_vm(&design_overview());     // the design's example, with a file that cannot be used
      assert_eq!(vm.file_line.as_deref(), Some("secrets.toml cannot be used: it is writable by group or others. Nothing resolves until it is fixed."));
      assert_eq!(vm.unused_line.as_deref(), Some("secrets.toml has entries nothing uses: gihub.token."));
      assert_eq!(vm.providers, ["Fake Vault: ready"]);
      assert_eq!(vm.variables[0].title, "GH_TOKEN");
      assert_eq!(vm.variables[0].origin, "Fake Vault: team/github-token");
      assert_eq!(vm.variables[0].message.as_deref(), Some("Fake Vault is not signed in"));
      assert!(vm.variables[0].removable);
      let gh = &vm.plugins[0].rows[0];
      assert_eq!((gh.title.as_str(), gh.key.as_deref(), gh.removable), ("GitHub sign-in", Some("token"), false));
      // a provider that is not usable: its message alone; a sign-in variable (CLAUDE_CODE_OAUTH_TOKEN) sets
      // sign_in_assigned, GH_TOKEN alone does not; an overview with no plugin and no variable gives empty lists
  }

  #[test]
  fn the_form_offers_what_the_daemon_accepts() {
      let o = design_overview();
      assert_eq!(points_to_choices(&o, true), [(PointsTo::Variable, "A variable of the daemon".into()),
          (PointsTo::Provider { plugin_id: "fake-vault".into() }, "Fake Vault".into())]);
      assert_eq!(points_to_choices(&o, false), [(PointsTo::Variable, "A variable of the daemon".into())]);
      assert_eq!(field_label(&PointsTo::Variable, &o), ("Variable name".into(), Some("WORK_NPM_TOKEN".into())));
      assert_eq!(field_label(&PointsTo::Provider { plugin_id: "fake-vault".into() }, &o), ("Path".into(), Some("team/github-token".into())));
      assert_eq!(pointer_of(&PointsTo::Variable, "GH"), PointerInput::Env { name: "GH".into() });
      // the fake-vault plugin's own `config` row has providers_allowed false; a row whose origin is a provider
      // pre-fills PointerInput::Provider; a command origin pre-fills nothing
  }

  #[test]
  fn a_refusal_shows_the_daemon_s_own_sentence() {
      assert_eq!(secret_error_text(&api(400, "invalid_pointer", "A command pointer is written in secrets.toml on the daemon's machine.")),
                 "A command pointer is written in secrets.toml on the daemon's machine.");
      // a message of 400 characters with a newline: one line, 300 characters and "…"
      // LinkError::NotConnected: "Not connected to the daemon"
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test secrets_vm 2>&1 | head -20`.

- [ ] **Step 3: Write `secrets_vm.rs`** as under Interfaces, with the texts of Global Constraints as `pub const`s.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test secrets_vm`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): the texts and rows of the Secrets section`.

---

### Task 3: The Secrets section: rows and Check now

**Files:**
- Create: `crates/app/src/views/settings/secrets.rs`, `crates/app/tests/secrets_pane.rs`
- Modify: `crates/app/src/view_models.rs` (`SettingsSection::Secrets`, third of `ALL`, spelled `secrets`), `crates/app/src/views/settings/mod.rs` (the section's content arm, the pane's fields for a check in flight and its error, the module doc's list of sections, asking for the overview when the section is expanded), `crates/app/tests/app_root.rs` (the switch test)
- Test: `crates/app/tests/secrets_pane.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/settings_pane.rs` (where it counts sections)

**Interfaces:**
- Consumes: Task 1's model and `SecretCommands`, Task 2's view model.
- Produces (element ids the tests find; each a `pub const` or `pub fn` in `secrets.rs`): `SECRETS_INTRO_ID`, `SECRETS_CHECK_ID` (the button), `SECRETS_CHECK_ERROR_ID`, `SECRETS_FILE_ID`, `SECRETS_UNKNOWN_ID` (the "not said yet" or not-connected line), `AGENT_ENV_GROUP_ID`, `AGENT_ENV_EMPTY_ID`, `SIGN_IN_LINE_ID`, `ADD_VARIABLE_ID`, `PROVIDERS_GROUP_ID`, `NO_PLUGIN_SECRETS_ID`, `UNUSED_LINE_ID`, `plugin_group_id(plugin_id)`, `secret_row_id(&RowTarget)`, `secret_state_id(&RowTarget)`, `secret_message_id(&RowTarget)`, `secret_change_id(&RowTarget)`, `secret_remove_id(&RowTarget)`, `secret_row_error_id(&RowTarget)`.
- The section draws, in order: the first line; `Check now`; the file line; the agent environment (its caption as a labeled group, the help line, its rows or `No variables.`, the sign-in line, `Add variable`); `Providers` (when there is one); one labeled group per plugin under its name, or `No plugin declares a secret.`; the unused line. A row: its title (and key, muted), its origin, its state's word painted with its tone's token, its sentence under it, `Change`, and `Remove` when removable. Without an overview only the first line, `Check now` and the unknown line show.
- `Check now` sends `check_secrets`; while it runs it reads `Checking…` and is disabled, as are the rows' buttons; the answer reaches the rows through the model.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/secrets_pane.rs (open_shell_options with a connected model holding the design's
  // overview and FakeSecrets as secret_commands)
  #[gpui_kit::test]
  fn the_section_sits_between_agent_defaults_and_source_repositories_and_shows_each_row(cx: &mut TestAppContext) {
      // SettingsSection::ALL == [Appearance, AgentDefaults, Secrets, Repositories, Limits]
      // the group "Secrets" holds, in order: the first line (exact text), "Check now", the agent environment
      //   group with GH_TOKEN: "Fake Vault: team/github-token", "Not signed in", "Fake Vault is not signed in",
      //   Change and Remove; "Providers" with "Fake Vault: ready"; the group "GitHub" with "GitHub sign-in",
      //   "token", "GitHub CLI (gh)", "Resolves", Change and no Remove; the unused line
      // the state's label has the status-warn token's colour, and its text is there (not colour alone)
      // no text anywhere in the section holds "5ecret" (the overview has none; the test's fake values neither)
  }

  #[gpui_kit::test]
  fn check_now_reads_checking_until_the_answer_and_a_late_overview_still_lands(cx: &mut TestAppContext) {
      // click Check now: FakeSecrets saw one check_secrets; the button reads "Checking…", disabled, and the
      //   rows' Change buttons are disabled; a second click sends nothing
      // the fake answers; the test dispatches SecretsLoaded with GH_TOKEN Resolves: the row reads "Resolves"
      // a check that never answers: after the command timeout the button is back and the line under it reads
      //   "The daemon did not answer"; an overview dispatched after that still updates the rows
      // a refusal: its message under the button
  }

  #[gpui_kit::test]
  fn a_file_that_cannot_be_used_is_said_and_the_rows_stay(cx: &mut TestAppContext) {
      // file unusable: the file line (exact text); every row still drawn with its last state; Check now enabled
  }

  #[gpui_kit::test]
  fn without_an_overview_only_the_first_line_and_check_now_show(cx: &mut TestAppContext) {
      // connected, no overview: "The daemon has not said where its secrets point yet."; offline: "Not connected to the daemon"
      // expanding the section (collapse, then expand) calls refresh_secrets once
  }

  // crates/app/tests/app_root.rs. Review Focus 1.
  #[gpui_kit::test]
  fn a_switch_drops_the_secrets_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
      // Local's shell is given SecretsLoaded with a row GH_TOKEN; the Secrets section shows it
      // open_workspace(studio): the Secrets section shows "The daemon has not said where its secrets point yet."
      //   (or "Not connected to the daemon") and no row; the shell state's model has no overview
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test secrets_pane 2>&1 | head -20`.

- [ ] **Step 3: Write the section** as under Interfaces, in the voice and layout of the Limits and Source repositories sections (labeled groups, `Label`s with ids, small outline buttons, `answered` with the shell's command timeout, a dropped connection gives the command up). Update the existing tests that count or order the sections.

- [ ] **Step 4: Run them** — `cargo test -p smithagents-app --test secrets_pane --test app_root --test settings_pane`. Expected: PASS.

- [ ] **Step 5: Run the full check**, then commit — `feat(app): a Secrets section in Settings, with Check now`.

---

### Task 4: Change, Add variable and Remove, and the guide

**Files:**
- Modify: `crates/app/src/views/settings/secrets.rs` (the form; Change, Add variable, Remove), `crates/app/src/views/settings/appearance.rs` (`Choice::PointsTo` for the radio group, if the form uses the pane's radio groups), `crates/app/src/views/settings/mod.rs` (the form's state), `docs/plugins.md` (the Secrets section: the app's part; "Not built yet"), `docs/workspaces.md` (the "A sign-in per Workspace" section says where Settings shows it)
- Test: `crates/app/tests/secrets_pane.rs`

**Interfaces:**
- Consumes: Tasks 1 to 3.
- Produces: element ids `SECRET_FORM_ID` (a labeled group), `SECRET_NAME_INPUT_ID`, `POINTS_TO_ID` (the radio group), `SECRET_FIELD_INPUT_ID`, `SECRET_FORM_NOTE_ID`, `SECRET_SAVE_ID`, `SECRET_CANCEL_ID`, `SECRET_FORM_ERROR_ID`.
- The form is a labeled group under its row (or under `Add variable`): the `Name` field for a new variable only, the `Points to` radio group, the note line under it, the one field labelled as Task 2's `field_label` says, `Save` and `Cancel`. Enter in a field saves. `Save` sends `set_plugin_secret` or `set_agent_variable` with `pointer_of`; while in flight the form is disabled and `Save` shows loading; the answer closes the form (the row changes when the overview arrives); a refusal or no answer shows under the form and keeps what was typed. `Cancel` and Escape close it. `Remove` sends `remove_plugin_secret` or `remove_agent_variable`; its failure shows in the row.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // Review Focus 2.
  #[gpui_kit::test]
  fn change_opens_the_form_from_the_row_and_save_sends_its_pointer(cx: &mut TestAppContext) {
      // Change on GH_TOKEN: the form is open under it, "Fake Vault" checked, the field "Path" holds "team/github-token",
      //   no Name field; the form's text inputs are exactly one (the field); the note line reads
      //   "A command is written in secrets.toml on the daemon's machine."
      // choose "A variable of the daemon": the field is "Variable name", placeholder "WORK_NPM_TOKEN", empty
      // type "A1_PANE_VAR", Save: FakeSecrets saw set_agent_variable("GH_TOKEN", Env { name: "A1_PANE_VAR" }); the
      //   form is disabled until the answer, and closed after it
      // Change on GitHub's token: Points to offers the variable and Fake Vault; on fake-vault's own `config`, the variable only
  }

  #[gpui_kit::test]
  fn add_variable_asks_for_a_name_and_a_refusal_keeps_what_was_typed(cx: &mut TestAppContext) {
      // Add variable: the form has Name (placeholder "GH_TOKEN") and the field: two inputs
      // Name "PATH", field "X", Save: the fake refuses with 400 invalid_variable and the daemon's sentence:
      //   it shows under the form; Name and field still hold "PATH" and "X"; Cancel closes it with nothing sent
      // a Save that never answers: "The daemon did not answer" under the form after the timeout
  }

  #[gpui_kit::test]
  fn remove_is_offered_for_entries_of_the_file_only_and_sends_its_target(cx: &mut TestAppContext) {
      // GH_TOKEN's Remove: remove_agent_variable("GH_TOKEN"); GitHub's token row (plugin_command) has no Remove;
      // a plugin row whose origin is env: Remove sends remove_plugin_secret(plugin_id, key); a refusal shows in its row
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test secrets_pane form 2>&1 | head -20`.

- [ ] **Step 3: Write the form, Change, Add variable and Remove** as under Interfaces.

- [ ] **Step 4: Write the guides.** In the Secrets section of `docs/plugins.md`, a paragraph "In the app": Settings, Secrets shows the open Workspace's daemon's secrets and agent variables with their origins and states, Check now, and the form, which sets a variable or provider pointer and never takes a value; a command pointer is written in the file by hand. In "Not built yet", the bullet on the app no longer counts the secrets among what Settings does not show. In `docs/workspaces.md`'s "A sign-in per Workspace", one sentence: Settings, Secrets of each Workspace shows its own `[agent_env]` and says when a sign-in is assigned.

- [ ] **Step 5: Run them** — `cargo test -p smithagents-app --test secrets_pane`. Expected: PASS.

- [ ] **Step 6: Run the full check**, then commit — `feat(app): set, change and remove a secret's pointer from Settings`.

---

## After the last task

- The whole-branch review reads the app's diff against the design's "The app" section and the Review Focus, checks that no field, log line or test fixture of the app holds a value or a reference in a log, and that the section shows nothing of a Workspace after a switch away from it.
- Nothing is pushed or merged; the coordinator merges into the local `main`.
