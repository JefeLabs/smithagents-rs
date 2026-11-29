# Plugin Tools in the App: Host Actions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A record's detail offers the product's own actions on it: open its address in the browser; create an intent from a ticket, whose origin records the plugin, resource and record; start an agent on a new branch cut from a record's local branch.

**Architecture:** The detail's actions are a pure function of the record, its resource's shape and its fields' roles (`record_actions_vm.rs`). An intent's origin becomes one of two kinds (`IntentOrigin::Feedback` or `IntentOrigin::Record`), stored in the same column, which a migration rewrites. The daemon does the rest from what it stores: it reads the ticket by its id and composes the seed from the fields' roles, finds the source repository whose `origin` remote names the record's repository, and cuts an agent's branch from a local branch without fetching.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite (bundled, with JSON functions), serde; real `git` in the daemon's tests as today; GPUI and gpui-component through `gpui-kit` 0.11 in the app.

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`, sections 4.5 (what the vocabulary is for) and 4.6 ("Host actions"), plan 2 of section 7 (second half). It builds on `docs/superpowers/plans/2026-11-29-plugin-tools-in-the-app.md`, whose eight tasks are done first on the same branch: its record detail (Task 8), `ToolCommands`, `FakeTools` and fixture (Task 2) are used here.

## Scope

In this plan: the three host actions of the design's plan 2 (open a record's `url`; create an intent from a `ticket`; start an agent from a record with `repository` and `branch`) and the new kind of intent origin.

Not in this plan: "Open agent" and "Open intent" on a linked record, and links from records to agents and intents (design plan 6); "attach to an intent" and "add as a source repository" (the design defers both); prompt-based operations (plan 7); plugin actions (plan 3).

## Global Constraints

**Words and the repository**
- The product is SmithAgents. The grouping is a **Workspace**, never a "Space". A plugin's command-line program is a **command**; a **tool** is an entry on the icon rail.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments, docs or commit messages. Test repositories are `octo/alpha`-style placeholders; paths in docs are `/path/to/...`.
- `unsafe` stays forbidden. Plain English in comments and docs, in the voice of the code around them.

**Hard rules**
- Work only in `.worktrees/plugin-tools-app` on `feat/plugin-tools-app`. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`. Never install anything. No new crate dependency. Never stop or signal a process you did not start.
- Files several parts edit (`crates/app/src/shell.rs`, `shell_state.rs`, `model.rs`, `link.rs`, `view_models.rs`): this plan leaves `shell.rs`, `model.rs`, `link.rs` and `view_models.rs` alone; the app's new commands go in `crates/app/src/link/tools.rs`.

**Tests**
- App view tests are pure, or headless with `#[gpui_kit::test]`, `open_shell_options` and `crates/app/tests/common/tools.rs` (`FakeTools` and the fixture of the first plan). The daemon's tests use the API fixture of `crates/server/tests/api.rs`, the loopback `FakeGitHub` of `crates/server/tests/plugin_e2e.rs`, and real `git` on repositories the test makes (`common::init_repo`, `common::git`), as the existing tests do; a remote URL a test sets is never fetched from.
- No test runs a real `claude` (the daemon's tests use `FakeHarness`; starting an agent sends it nothing), `gh`, `mise` or `agent-browser`, uses the network beyond loopback, captures the screen, opens a native dialog or a real browser (the GPUI test platform records the URL `open_url` is given: `TestAppContext::opened_url`), or launches the app.

**The full check**
- From the worktree's root, last before each task's commit, in the foreground with the longest timeout available: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It takes its turn by itself: `GATE BUSY` (exit 75) means run the very same command again at once. Judge it by `cargo test` exit 0 and the clippy, fmt and themegen exits, never by pass counts. There are no known flaky tests: a failing test is a real failure until shown otherwise.
- One commit per task, in the style of `git log` (`feat(core): …`, `feat(server): …`, `feat(app): …`), with a body saying what changed and why, ending with the co-author trailer your session gives.

**Numbers**
- Migration: `crates/server/migrations/0008_intent_origin_kind.sql`. `0008` is the next free number on `main` today; the coordinator confirms it at the rebase (another branch may have taken it first, and then this file is renamed).
- `smithagents_core::PROTOCOL`: the number on `main` plus one, which the coordinator sets again after the rebase (Task 2 raises it).
- A seed is at most `polish::MAX_SEED_BYTES` (200 KiB). A `repository` query value is at most 4096 bytes, a `branch` 1024.

**What the first plan gives**
- `ShellState::selected_record() -> Option<&SelectedRecord { tool_id, plugin_id, resource, item }>`; the record pane (`views/record_pane.rs`) draws `record_detail`; `ShellModel::plugins()` (`resource(plugin, kind)` gives `shape` and `fields`); `ToolCommands` and its `DaemonLink` implementation in `crates/app/src/link/tools.rs`; `FakeTools`, `github_status()` (an `issue` of shape `ticket` with roles `reference`, `body` and a parent `repository` ref; a `pull_request` of shape `change` with roles `branch` and `repository`; a `branch` of shape `branch` with roles `branch` and `repository`), `item(..)`.
- The design's roles: `repository` is a repository's identity, `<host>/<owner>/<name>` in lower case with no scheme and no `.git` (the GitHub plugin's repository ids and parent refs are in that form: `github.com/octo/alpha`); `branch` a branch name; `reference` what people call the record (`#7`); `body` the long description.

**Texts a person reads** (the design names the actions; the labels are this plan's)
- Buttons, in this order: `Open in browser`, `Create an intent from this`, `Start an agent from this branch`.
- A failed create: a notification `Could not create the intent` with `intent_error_text` of the error, or `Could not create the agent` with `command_error_text`; a command that is not answered in the shell's command timeout says `The daemon did not answer` (`DAEMON_SILENT_TEXT`).
- An agent created: the status `Agent <name> created`, as "New agent" says it.
- The daemon's refusals (code, status, message):

  | Code | Status | Message |
  |---|---|---|
  | `not_a_ticket` | 409 | `only a ticket's record can become an intent` |
  | `record_not_found` | 404 | `the plugin has no stored record with that id` |
  | `invalid` | 400 | `a repository is required: the record's repository is not a source repository of this Workspace` |
  | `invalid_branch` | 400 | `that is not a valid branch name` |
  | `branch_not_found` | 409 | `the repository has no local branch of that name` |

- A ticket's seed, each part only when the record has it, parts separated by one blank line: `<reference>: <title>` (or the title alone), then the body, then the URL. For the GitHub fixture's issue 1:

  ```
  #1: Widget does not spin

  The widget stops after one turn.

  https://github.com/octo-org/widgets/issues/1
  ```

## Review Focus

1. **A feedback intent after the migration.** Every feedback flow (the brief's feedback paragraph, the idea actions, the refusal to move a feedback intent to another repository or to start it on a plain folder, the hold on turning source control off) still treats it as feedback, and an intent made from a record is never taken for one (Task 2, `a_database_from_0007_keeps_its_feedback_origins`, `an_intent_from_a_record_is_not_a_feedback_intent`).
2. **An address from outside.** Only an absolute `http` or `https` address with a host opens; `javascript:`, `file:`, the app's own scheme, `mailto:`, a relative path or nothing are never handed to the system (Task 1, `only_a_web_address_opens`, `open_in_browser_hands_the_address_to_the_system`).
3. **A remote of any spelling.** `git@host:owner/name.git`, `ssh://user@host:22/…`, `https://user:token@host/…`, upper case, a trailing slash or `.git` all name the same repository as the record's id, and a password in a remote never reaches an answer or a log (Task 3, `a_remote_names_its_repository_the_way_records_do`).
4. **A branch that is not here.** A record whose repository is not a source repository of this Workspace, or whose branch is not local, offers no agent, and the daemon fetches nothing and refuses a start from it (Task 5, `an_agent_starts_on_a_new_branch_cut_from_a_local_one`; Task 6, `a_branch_record_offers_an_agent_only_where_the_branch_is_local`).
5. **A stranger's ticket.** The seed is cut to its limit on a character boundary, the record's text is read by the daemon from what the plugin stored, and the intent goes through polish and the user's review: nothing starts an agent (Task 3, `a_long_ticket_is_cut_on_a_character_boundary`).

## Decisions made while planning

1. **An intent's origin is one of two kinds on the member it has today**: `"origin": {"feedback": {…}}` or `"origin": {"record": {"plugin_id", "resource", "id"}}`. The migration wraps every stored feedback origin (`json_object('feedback', json(origin_json))`), so an older daemon refuses the database (sqlx reports the migration it lacks) rather than failing on a record origin it cannot read. This changes the wire incompatibly, so `PROTOCOL` goes up; the same number also covers the routes and members below that an older daemon would ignore or refuse (`POST /v1/agents` with `base` would otherwise start an agent off the default branch, silently). Every place that reads `origin` to mean "made by Feedback" asks `feedback_origin()`; the list is in Task 2. Cost if wrong: the shape of one member.
2. **The daemon composes a ticket's seed from the record it stores**, by the fields' roles (`reference`, `body`) and the item's `title` and `url`; the app sends only the record's address (`RecordRef`), so what becomes the seed is what the plugin stored, never text the app holds. A resource whose shape is not `ticket` (or not known) is refused.
3. **The repository of an intent from a ticket**: the source repository whose `origin` names the record's `repository` value, when one does; else the one the app sends (the create screen's default: the last used, else the oldest, `intent_vm::default_repo`); else the request is refused. The intent can be moved to another repository in its detail while it is a draft, as any intent that is not a feedback intent.
4. **A repository's identity is read from its `origin` remote** (`git config`, as Feedback reads it): the host and the path, in lower case, without the scheme, the user and password, the port, `.git` and a trailing slash; every path part is kept (`gitlab.example.com/group/sub/name`), at least two. A local path or `file:` remote has none. The oldest repository with source control that matches is used. Cost if wrong: which repository a record maps to when two share a remote.
5. **"Start an agent from this branch" is offered after a check, and asks nothing more.** When a record with `repository` and `branch` is shown, the app asks `GET /v1/repos/match`; the button shows only when a source repository matches and has that local branch. Pressing it creates an idle agent on a new branch (`agent/<name>-<id>`, as "New agent" names it) cut from `refs/heads/<branch>`, never the branch itself, and opens its chat; nothing is fetched and no message is sent, so no paid run starts. The design asks no approval beyond the click for host actions, so there is no confirmation.
6. **"Open in browser" opens only the record's `url`**, and only an absolute `http` or `https` address with a host, the rule an intent's body links have (`intent_vm::body_link_opens`), though the daemon already checks `url` when it stores it: the app does not rely on that. `link` fields are not offered (the design names only the record's `url`).
7. **The create buttons are disabled while their command is in flight**, one command per detail at a time; a refusal or a timeout is a notification, and the detail stays.
8. **The texts under Global Constraints are this plan's.** The button labels follow the design's own phrases ("open its `url`", "Create an intent from it", "Start an agent from this branch"); the design gives no refusal sentences and no seed layout.

---

### Task 1: Open a record's address

**Files:**
- Create: `crates/app/src/record_actions_vm.rs`
- Modify: `crates/app/src/views/record_pane.rs` (an actions row under the fields), `crates/app/src/lib.rs`
- Test: `crates/app/tests/record_actions_vm.rs`, `crates/app/tests/record_pane.rs`

**Interfaces:**
- Consumes: the first plan's `SelectedRecord` and record pane; `intent_vm::body_link_opens`.
- Produces:
  ```rust
  // smithagents_app::record_actions_vm
  pub const OPEN_IN_BROWSER_LABEL: &str = "Open in browser";
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum HostAction { OpenUrl(String) }
  /// The rule of `body_link_opens`: an absolute http or https URL, in any case, with a host.
  pub fn opens_in_browser(url: &str) -> bool;
  /// The host actions that apply to `item`, in the order the pane draws them.
  pub fn host_actions(item: &ResourceItem, shape: Option<&str>, fields: &[FieldInfo]) -> Vec<HostAction>;
  /// "record-open-url" (later: "record-create-intent", "record-start-agent").
  pub fn host_action_id(action: &HostAction) -> ElementId;

  // smithagents_app::views::record_pane
  pub const RECORD_ACTIONS_ID: &str = "record-actions";
  ```
- The actions row is drawn under the fields and `Other fields` only when `host_actions` gives something; `Open in browser` calls `cx.open_url(url)`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/record_actions_vm.rs
  #[test]
  fn only_a_web_address_opens() {
      for url in ["https://github.com/octo/alpha/issues/7", "HTTP://example.com/x", "https://example.com"] {
          assert!(opens_in_browser(url), "{url}");
      }
      for url in ["javascript:alert(1)", "file:///path/to/file", "smithagents://open", "mailto:someone@example.com",
                  "/relative/path", "https://", "", "ftp://example.com/x", "data:text/html,x"] {
          assert!(!opens_in_browser(url), "{url}");
      }
  }

  #[test]
  fn a_record_with_a_web_address_offers_to_open_it() {
      // no shape, so this stays true when Tasks 4 and 6 add the other actions
      let fields = issue_fields();
      let url = "https://github.com/octo/alpha/issues/7";
      assert_eq!(host_actions(&with_url(issue7(), url), None, &fields), [HostAction::OpenUrl(url.into())]);
      assert_eq!(host_actions(&issue7(), None, &fields), []);          // no url
      assert_eq!(host_actions(&with_url(issue7(), "javascript:alert(1)"), None, &fields), []);
  }

  // crates/app/tests/record_pane.rs
  #[gpui_kit::test]
  fn open_in_browser_hands_the_address_to_the_system(cx: &mut TestAppContext) {
      // github:issues answered with #7 (url https://github.com/octo/alpha/issues/7); row 0 clicked
      // RECORD_ACTIONS_ID holds a button labelled "Open in browser"; clicking it:
      assert_eq!(cx.opened_url().as_deref(), Some("https://github.com/octo/alpha/issues/7"));
      // a record stored with url "javascript:alert(1)": no RECORD_ACTIONS_ID, and opened_url
      // is still the first one
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test record_actions_vm 2>&1 | tail -20`. Expected: unresolved import `smithagents_app::record_actions_vm`.

- [ ] **Step 3: Write the view model and the actions row** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): open a record's address in the browser`.

---

### Task 2: An intent's origin: a feedback submission or a plugin record

The types change shape, every user keeps compiling, and no behaviour changes for feedback intents.

**Files:**
- Modify: `crates/core/src/plugin.rs` (`RecordRef`), `crates/core/src/intent.rs` (`IntentOrigin`, `Intent::origin`, its three readers), `crates/core/src/lib.rs` (`PROTOCOL`)
- Create: `crates/server/migrations/0008_intent_origin_kind.sql`
- Modify, each place that reads an origin as a feedback origin, to `feedback_origin()` / `feedback_origin_mut()`: `crates/server/src/intents.rs` (`CreateExtras::origin` becomes `Option<IntentOrigin>`; the refusal to move a feedback intent to another repository, about line 684; the refusal to start one on a plain folder, about line 1264; the idea package's update, about line 1425), `crates/server/src/brief.rs` (about lines 91, 166, 173), `crates/server/src/polish.rs` (about line 140), `crates/server/src/service.rs` (the hold on turning source control off, about line 476), `crates/server/src/feedback/mod.rs` (about lines 1197 and 1241), `crates/server/src/feedback/idea.rs` (about lines 153, 419, 576, 722, 740, 762), `crates/app/src/intent_vm.rs` (`idea_actions_shown`, about line 700)
- Modify, to keep compiling: the tests and test helpers that build or read an origin: `crates/core/src/event.rs`, `crates/server/src/{service,queue,store}.rs` (unit tests), `crates/server/tests/{brief,polish,intents,feedback_store,feedback_idea,queue,daemon_process}.rs`, `crates/client/tests/{feedback_form,feedback,event_stream}.rs`, `crates/app/tests/common/{feedback_submit,intents}.rs` and the app tests that read `origin` (`Some(origin)` becomes `Some(origin.into())` where an origin is built; a reader asks `feedback_origin()`)
- Test: `crates/core/src/intent.rs`, `crates/server/tests/feedback_store.rs`, `crates/server/tests/intents.rs`, `crates/server/tests/brief.rs`, `crates/server/src/service.rs`

**Interfaces:**
- Produces:
  ```rust
  // core::plugin
  /// A record of a plugin, by its address.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct RecordRef { pub plugin_id: String, pub resource: String, pub id: String }

  // core::intent
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum IntentOrigin { Feedback(FeedbackOrigin), Record(RecordRef) }
  impl From<FeedbackOrigin> for IntentOrigin;
  pub struct Intent { /* … */ pub origin: Option<IntentOrigin> }   // still skipped when None
  impl Intent {
      pub fn feedback_origin(&self) -> Option<&FeedbackOrigin>;
      pub fn feedback_origin_mut(&mut self) -> Option<&mut FeedbackOrigin>;
      pub fn record_origin(&self) -> Option<&RecordRef>;
  }

  // core
  pub const PROTOCOL: u32;   // the number on main plus one; the coordinator sets it again after the rebase

  // server::intents
  pub struct CreateExtras { /* … */ pub origin: Option<IntentOrigin> }
  ```
- The migration, exactly:
  ```sql
  UPDATE intents SET origin_json = json_object('feedback', json(origin_json))
  WHERE origin_json IS NOT NULL;
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/core/src/intent.rs
  #[test]
  fn an_origin_says_its_kind_on_the_wire() {
      let feedback = FeedbackOrigin { folder: "feedback/x".into(), branch: "feedback/x".into(),
                                      commit: "0123abcd".into(), idea: None };
      let record = RecordRef { plugin_id: "github".into(), resource: "issue".into(),
                               id: "github.com/octo/alpha#7".into() };
      let mut from_feedback = intent(Phase::Review, content());
      from_feedback.origin = Some(feedback.clone().into());
      let mut from_record = intent(Phase::Review, content());
      from_record.origin = Some(IntentOrigin::Record(record.clone()));
      assert_eq!(serde_json::to_value(&from_feedback).unwrap()["origin"],
          json!({"feedback": {"folder": "feedback/x", "branch": "feedback/x", "commit": "0123abcd"}}));
      assert_eq!(serde_json::to_value(&from_record).unwrap()["origin"],
          json!({"record": {"plugin_id": "github", "resource": "issue", "id": "github.com/octo/alpha#7"}}));
      assert_eq!((from_feedback.feedback_origin(), from_feedback.record_origin()), (Some(&feedback), None));
      assert_eq!((from_record.feedback_origin(), from_record.record_origin()), (None, Some(&record)));
      // each reads back equal to itself
  }

  // crates/server/tests/feedback_store.rs, in the style of a_database_from_0004_migrates_its_repositories_to_git
  #[tokio::test]
  async fn a_database_from_0007_keeps_its_feedback_origins() {
      // a database at 0007 with an intent whose origin_json is a feedback origin with an idea
      // package, and one with none; after opening it:
      assert_eq!(with_origin.feedback_origin().unwrap().idea, Some(package));
      assert_eq!(without.origin, None);
      // an intent saved with a Record origin reads back with it
  }

  // crates/server/tests/intents.rs
  #[tokio::test]
  async fn an_intent_from_a_record_is_not_a_feedback_intent() {
      // a draft created with CreateExtras { origin: Some(IntentOrigin::Record(..)), .. }:
      // a Patch moving it to another repository succeeds (a feedback intent's is refused, as
      // today), and on a plain repository it starts in place (a feedback intent's fails with
      // NeedsSourceControl, as today)
  }

  // crates/server/tests/brief.rs: an intent whose origin is a Record composes byte for byte
  // as one with no origin

  // crates/server/src/service.rs (unit tests), beside
  // source_control_stays_on_while_a_feedback_intent_is_unresolved
  #[tokio::test]
  async fn an_intent_from_a_record_does_not_hold_source_control_on() {
      // a Complete intent of fx.repo whose origin is a Record: set_source_control(false) succeeds
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core intent 2>&1 | tail -20`. Expected: cannot find type `IntentOrigin`.

- [ ] **Step 3: The types, the migration and the readers** as under Interfaces and Files. Every listed place that read `intent.origin` as feedback reads `feedback_origin()`; nothing else about it changes. `PROTOCOL` goes from `main`'s number to that number plus one.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(core): an intent's origin is a feedback submission or a plugin record`.

---

### Task 3: The daemon makes an intent from a ticket

**Files:**
- Create: `crates/server/src/repo_identity.rs`, `crates/server/src/record_intent.rs`
- Modify: `crates/server/src/store.rs` (`get_item`), `crates/server/src/plugins/manager.rs` (`Ticket`, `ticket`, two errors), `crates/server/src/api.rs` (the route and the errors' mapping), `crates/server/src/lib.rs`, `crates/core/src/intent.rs` (`RecordIntentRequest`), `crates/client/src/api.rs` (`create_intent_from_record`), `docs/plugins.md` (the API table)
- Test: `crates/server/src/repo_identity.rs` and `crates/server/src/record_intent.rs` (unit tests), `crates/server/tests/plugin_e2e.rs` (it gains `mod common;` for `common::init_repo` and `common::git`), `crates/server/tests/api.rs` (`intent_routes_require_a_token` lists the route), the client's tests

**Interfaces:**
- Consumes: Task 2's `RecordRef`, `IntentOrigin::Record`, `CreateExtras::origin`; `git::origin_url`; `IntentService::create_with`; `polish::MAX_SEED_BYTES`.
- Produces:
  ```rust
  // core::intent
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct RecordIntentRequest {
      pub record: RecordRef,
      /// Used when no source repository is the record's own.
      #[serde(default)]
      pub repo_id: Option<RepoId>,
  }

  // server::store
  pub async fn get_item(&self, id: &str, resource: &str, item_id: &str)
      -> Result<Option<ResourceItem>, StoreError>;

  // server::plugins
  /// What a ticket gives an intent, read by its fields' roles; a role field whose value is
  /// not a non-empty string is None.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Ticket { pub title: String, pub reference: Option<String>, pub body: Option<String>,
                      pub url: Option<String>, pub repository: Option<String> }
  impl PluginManager {
      /// UnknownPlugin, UnknownResource, NotATicket (its shape is not `ticket`), UnknownRecord.
      pub async fn ticket(&self, id: &str, resource: &str, item: &str) -> Result<Ticket, ManagerError>;
  }
  ManagerError::NotATicket      // 409 not_a_ticket
  ManagerError::UnknownRecord   // 404 record_not_found

  // server::repo_identity
  /// Decision 4; None for a local path, `file:` or fewer than two path parts.
  pub fn remote_identity(url: &str) -> Option<String>;
  /// The oldest repository with source control whose `origin` names `identity`. A repository
  /// whose remote cannot be read is skipped (a debug log naming its id only).
  pub async fn source_repo_for(store: &Store, identity: &str) -> Result<Option<Repo>, StoreError>;

  // server::record_intent
  /// The seed under Global Constraints, at most MAX_SEED_BYTES: the body is cut first, on a
  /// character boundary.
  pub fn ticket_seed(ticket: &Ticket) -> String;

  // client
  pub async fn create_intent_from_record(&self, req: &RecordIntentRequest) -> Result<Intent, ClientError>;
  ```
- Route `POST /v1/intents/from-record`, body `RecordIntentRequest`, answer `201` and the `Intent`: the ticket (`ticket`), its repository (Decision 3; neither → `IntentError::Invalid` with the message under Global Constraints), then `create_with(CreateIntentRequest { repo_id: Some(repo), kind: None, seed: SeedInput::Text(ticket_seed(..)) }, CreateExtras { origin: Some(IntentOrigin::Record(record)), ..Default::default() })`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/src/repo_identity.rs
  #[test]
  fn a_remote_names_its_repository_the_way_records_do() {
      for (url, id) in [
          ("https://github.com/Octo/Alpha.git", "github.com/octo/alpha"),
          ("https://user:not-a-real-token@github.com/octo/alpha", "github.com/octo/alpha"),
          ("git@github.com:octo/alpha.git", "github.com/octo/alpha"),
          ("ssh://git@github.com:22/octo/alpha.git", "github.com/octo/alpha"),
          ("http://gitlab.example.com/group/sub/name/", "gitlab.example.com/group/sub/name"),
          ("git://example.com/octo/alpha", "example.com/octo/alpha"),
      ] {
          assert_eq!(remote_identity(url).as_deref(), Some(id), "{url}");
      }
      for url in ["/path/to/alpha", "file:///path/to/alpha", "../alpha", "https://github.com/alpha",
                  "https://github.com/", ""] {
          assert_eq!(remote_identity(url), None, "{url}");
      }
  }

  // crates/server/src/record_intent.rs
  #[test]
  fn a_ticket_seed_is_its_reference_title_body_and_address() {
      // the Global Constraints example, exactly; with no reference the first line is the
      // title; with no body and no url, the title line alone
  }

  #[test]
  fn a_long_ticket_is_cut_on_a_character_boundary() {
      // a body of "é" repeated past MAX_SEED_BYTES: the seed is at most MAX_SEED_BYTES, valid
      // UTF-8, still starts with "#1: Widget does not spin" and still ends with the URL
  }

  // crates/server/tests/plugin_e2e.rs (the fixtures synced, as the first GitHub test does)
  #[tokio::test]
  async fn a_ticket_becomes_an_intent_in_its_own_source_repository() {
      // a repository `other` (common::init_repo, no remote) is added with git
      let req = |repo: Option<RepoId>| json!({"record": {"plugin_id": "github", "resource": "issue",
          "id": format!("{REPO_ID}#1")}, "repo_id": repo});
      let (status, intent) = gh.call(Method::POST, "/v1/intents/from-record", Some(req(Some(other.id)))).await;
      assert_eq!(status, StatusCode::CREATED, "{intent}");
      assert_eq!(intent["repo_id"], json!(other.id), "no source repository is the record's own");
      assert_eq!(intent["seed"]["text"], "#1: Widget does not spin\n\nThe widget stops after one turn.\n\nhttps://github.com/octo-org/widgets/issues/1");
      assert_eq!(intent["origin"], json!({"record": {"plugin_id": "github", "resource": "issue", "id": format!("{REPO_ID}#1")}}));
      // a repository `widgets` whose origin is git@github.com:Octo-Org/Widgets.git is added:
      // the same request now makes an intent in `widgets`
      // with no repo_id and no matching repository: 400 invalid
      // a pull request (shape change): 409 not_a_ticket; "github.com/octo-org/widgets#99":
      // 404 record_not_found; plugin "nope": 404 plugin_not_found
  }
  ```

  The client's tests: one call of `create_intent_from_record` against the crate's test server.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib repo_identity 2>&1 | tail -20`. Expected: unresolved module `repo_identity`.

- [ ] **Step 3: The store read, the manager's ticket, the identity and the seed** as under Interfaces. `remote_identity` takes what `git::origin_url` gives (already without user and password) and also anything else a test passes: it strips a user, a password and a port itself.

- [ ] **Step 4: The route, its errors, the client and the guide's API table** (`POST /v1/intents/from-record`, with its codes).

- [ ] **Step 5: Run the full check.** Expected: clean.

- [ ] **Step 6: Commit** — `feat(server): an intent from a ticket record`.

---

### Task 4: "Create an intent from this"

**Files:**
- Modify: `crates/app/src/record_actions_vm.rs` (`HostAction::CreateIntent`), `crates/app/src/views/record_pane.rs` (the button; the command; opening the intent), `crates/app/src/link/tools.rs` (`ToolCommands::record_intent` and the link's), `crates/app/tests/common/tools.rs` (`FakeTools` records and answers it)
- Test: `crates/app/tests/record_actions_vm.rs`, `crates/app/tests/record_pane.rs`

**Interfaces:**
- Consumes: Task 3's `RecordIntentRequest` and `Client::create_intent_from_record`; `intent_vm::{default_repo, intent_error_text}`; `ShellState::{open_intent, last_repo_id, command_timeout}`; `views::answered`.
- Produces:
  ```rust
  // record_actions_vm
  pub const CREATE_INTENT_LABEL: &str = "Create an intent from this";
  pub enum HostAction { OpenUrl(String), CreateIntent }   // CreateIntent after OpenUrl, for shape "ticket"

  // link::tools
  pub trait ToolCommands { /* … */
      /// The link upserts the answer into the model, as for every intent command.
      fn record_intent(&self, request: RecordIntentRequest) -> IntentAnswer;
  }
  // FakeTools: ToolCall::RecordIntent(RecordIntentRequest); answer_intent(Result<Intent, LinkError>)
  ```
- Pressing sends `RecordIntentRequest { record: RecordRef { plugin_id, resource, id }, repo_id: default_repo(model.repos(), state.last_repo_id()) }` and waits at most the command timeout, the button disabled meanwhile. An answer opens the Intents pane on its detail (`ShellState::open_intent`); a refusal or no answer is a notification (Global Constraints).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/record_actions_vm.rs
  #[test]
  fn a_ticket_offers_an_intent() {
      let url = "https://github.com/octo/alpha/issues/7";
      assert_eq!(host_actions(&with_url(issue7(), url), Some("ticket"), &issue_fields()),
                 [HostAction::OpenUrl(url.into()), HostAction::CreateIntent]);
      assert!(!host_actions(&pull7(), Some("change"), &pull_fields()).contains(&HostAction::CreateIntent));
      assert_eq!(host_actions(&issue7(), None, &issue_fields()), [], "a shape the daemon does not know");
  }

  // crates/app/tests/record_pane.rs (a model with one repository `alpha`)
  #[gpui_kit::test]
  fn a_ticket_becomes_an_intent_and_its_detail_opens(cx: &mut TestAppContext) {
      // #7 selected; press host_action_id(&CreateIntent):
      assert_eq!(tools.last_call(), ToolCall::RecordIntent(RecordIntentRequest {
          record: RecordRef { plugin_id: "github".into(), resource: "issue".into(),
                              id: "github.com/octo/alpha#7".into() },
          repo_id: Some(alpha.id) }));
      // the button is disabled until the answer; answered Ok(intent) (the test dispatches
      // IntentUpserted, as the link would): the right dock shows Intents on its detail
      // (INTENTS detail heading present)
      // a refusal FakeIntents::api_error(409, "not_a_ticket", "only a ticket's record can become an intent"):
      // a notification "Could not create the intent", and the detail stays
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test record_actions_vm ticket 2>&1 | tail -20`. Expected: no variant `CreateIntent`.

- [ ] **Step 3: The action, the command and the button** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): create an intent from a ticket`.

---

### Task 5: The daemon starts an agent from a local branch

**Files:**
- Modify: `crates/core/src/agent.rs` (`RepoMatch`), `crates/server/src/service.rs` (`create_agent_from_branch`, two errors), `crates/server/src/api.rs` (`CreateAgentBody::base`, `GET /v1/repos/match`), `crates/client/src/api.rs` (`create_agent_from_branch`, `repo_match`)
- Test: `crates/server/tests/api.rs`, the client's tests

**Interfaces:**
- Consumes: Task 3's `source_repo_for`; `git::{is_valid_branch_name, branch_exists}`; `AgentService::create_agent_with` and `CreateAgentOptions::base`.
- Produces:
  ```rust
  // core::agent
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct RepoMatch {
      /// The source repository whose `origin` names the identity (Decision 4).
      pub repo_id: Option<RepoId>,
      /// It has `refs/heads/<branch>`, a valid branch name.
      pub branch_exists: bool,
  }

  // server::service
  ServiceError::InvalidBranch    // 400 invalid_branch
  ServiceError::BranchNotFound   // 409 branch_not_found
  impl AgentService {
      /// An idle agent on a new branch cut from the local `refs/heads/<base>`; nothing is
      /// fetched. RepoNotFound, NeedsSourceControl (a plain folder), InvalidBranch, BranchNotFound.
      pub async fn create_agent_from_branch(&self, repo_id: RepoId, base: &str) -> Result<Agent, ServiceError>;
  }

  // client
  pub async fn create_agent_from_branch(&self, repo_id: RepoId, base: &str) -> Result<Agent, ClientError>;
  pub async fn repo_match(&self, repository: &str, branch: &str) -> Result<RepoMatch, ClientError>;
  ```
- Routes: `POST /v1/agents` body `{ "repo_id", "base"? }` (with `base`: `create_agent_from_branch`; without: as today); `GET /v1/repos/match?repository=<identity>&branch=<name>` answering `RepoMatch` (`repository` and `branch` both required, else `400 bad_request`; over 4096 or 1024 bytes, `400 bad_request`). `intent_routes_require_a_token` lists the match route.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/server/tests/api.rs
  #[tokio::test]
  async fn a_repository_is_matched_by_its_origin_and_a_local_branch() {
      // fx.repo_dir() with `git remote add origin git@github.com:Octo-Org/Widgets.git` and
      // `git branch feat/x`; added with git
      let m = |q: &str| fx.call(Method::GET, &format!("/v1/repos/match?{q}"), None);
      assert_eq!(m("repository=github.com/octo-org/widgets&branch=feat/x").await,
                 (StatusCode::OK, json!({"repo_id": repo.id, "branch_exists": true})));
      assert_eq!(m("repository=github.com/octo-org/widgets&branch=gone").await.1["branch_exists"], false);
      assert_eq!(m("repository=github.com/octo-org/widgets&branch=..bad").await.1["branch_exists"], false);
      assert_eq!(m("repository=github.com/octo/other&branch=feat/x").await.1,
                 json!({"repo_id": null, "branch_exists": false}));
      // a plain folder with the same origin is not a source repository: still repo.id only
      assert_eq!(m("repository=github.com/octo-org/widgets").await.0, StatusCode::BAD_REQUEST);
  }

  #[tokio::test]
  async fn an_agent_starts_on_a_new_branch_cut_from_a_local_one() {
      // the repository above; feat/x has one commit of its own
      let (status, agent) = fx.call(Method::POST, "/v1/agents",
          Some(json!({"repo_id": repo.id, "base": "feat/x"}))).await;
      assert_eq!(status, StatusCode::OK, "{agent}");
      let branch = agent["branch"].as_str().unwrap();
      assert!(branch.starts_with("agent/") && branch != "feat/x");
      // `git rev-parse <branch>` equals `git rev-parse feat/x`, and feat/x did not move
      assert!(fx.harness.requests().is_empty(), "no turn ran");
      // base "gone": 409 branch_not_found; base "..bad": 400 invalid_branch; a plain repository:
      // 409 needs_source_control. The origin points at no reachable host, and nothing failed:
      // nothing was fetched
  }
  ```

  The client's tests: one call of each new method against the crate's test server.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test api matched_by_its_origin 2>&1 | tail -20`. Expected: 404 for `/v1/repos/match`.

- [ ] **Step 3: The service, the routes and the client** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(server): an agent from a repository's local branch`.

---

### Task 6: "Start an agent from this branch", and the guide

**Files:**
- Modify: `crates/app/src/record_actions_vm.rs` (`HostAction::StartAgent`), `crates/app/src/views/record_pane.rs` (the match on showing a record; the button; creating; opening the chat), `crates/app/src/link/tools.rs` (`repo_match`, `create_agent_from_branch` and the link's), `crates/app/tests/common/tools.rs` (`FakeTools`), `docs/plugins.md`
- Test: `crates/app/tests/record_actions_vm.rs`, `crates/app/tests/record_pane.rs`

**Interfaces:**
- Consumes: Task 5's `RepoMatch` and client methods; `view_models::command_error_text`; `ShellState::set_status`; `Action::OpenTab`.
- Produces:
  ```rust
  // record_actions_vm
  pub const START_AGENT_LABEL: &str = "Start an agent from this branch";
  pub enum HostAction { OpenUrl(String), CreateIntent,
                        /// From the fields with the roles `repository` and `branch`, both non-empty strings.
                        StartAgent { repository: String, branch: String } }   // last

  // link::tools
  pub trait ToolCommands { /* … */
      fn repo_match(&self, repository: &str, branch: &str) -> LocalBoxFuture<'static, Result<RepoMatch, LinkError>>;
      fn create_agent_from_branch(&self, repo_id: RepoId, base: &str) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
  }
  // FakeTools: ToolCall::RepoMatch { repository, branch }, ToolCall::AgentFromBranch { repo_id, base };
  // answer_match(Result<RepoMatch, LinkError>), answer_agent(Result<Agent, LinkError>)
  ```
- When the pane shows a record whose actions hold `StartAgent`, it asks `repo_match` once for that record; the button is drawn only after an answer with a `repo_id` and `branch_exists`. Pressing creates the agent (the button disabled meanwhile); an answer sets the status `Agent <name> created` and, as soon as the model has the agent (its event may come before or after the answer), dispatches `Action::OpenTab(agent.id)`; a refusal or no answer is a notification.
- `docs/plugins.md`: a section "Host actions" (what each of the three does and when it is offered; the seed, the repository rule and the record origin `{"record": …}`; that starting an agent sends it nothing), the API table's `GET /v1/repos/match` and `POST /v1/agents`'s `base`, and "Not built yet" without the host actions on records of a shape (links to agents and intents stay there).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/record_actions_vm.rs
  #[test]
  fn a_record_with_a_repository_and_a_branch_offers_an_agent() {
      let start = HostAction::StartAgent { repository: "github.com/octo/alpha".into(), branch: "feat/x".into() };
      assert_eq!(host_actions(&branch_item("github.com/octo/alpha", "feat/x"), Some("branch"), &branch_fields()), [start.clone()]);
      assert_eq!(host_actions(&pull_on("feat/x"), Some("change"), &pull_fields()), [start]);
      assert_eq!(host_actions(&branch_item("github.com/octo/alpha", ""), Some("branch"), &branch_fields()), []);
      assert_eq!(host_actions(&issue7(), Some("ticket"), &issue_fields()), [HostAction::CreateIntent]);
  }

  // crates/app/tests/record_pane.rs
  #[gpui_kit::test]
  fn a_branch_record_offers_an_agent_only_where_the_branch_is_local(cx: &mut TestAppContext) {
      // github:repos, alpha expanded, its branch feat/x clicked: one RepoMatch call
      // ("github.com/octo/alpha", "feat/x") and no button yet
      // answered { repo_id: Some(r), branch_exists: true }: "Start an agent from this branch"
      // the same record with { repo_id: None, .. }, with { branch_exists: false }, or a failure: no button
      // an issue's detail asks no match
  }

  #[gpui_kit::test]
  fn starting_an_agent_creates_it_on_the_branch_and_opens_its_chat(cx: &mut TestAppContext) {
      // pressed: ToolCall::AgentFromBranch { repo_id: r, base: "feat/x" }; disabled until answered
      // answered Ok(Mercury): the status reads "Agent Mercury created"; the test dispatches
      // AgentCreated(Mercury): its chat tab opens (the recording host saw its open) and it is selected
      // a refusal (409 branch_not_found): a notification "Could not create the agent"
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-app --test record_actions_vm agent 2>&1 | tail -20`. Expected: no variant `StartAgent`.

- [ ] **Step 3: The action, the commands, the button and the guide** as under Interfaces.

- [ ] **Step 4: Run the full check.** Expected: clean.

- [ ] **Step 5: Commit** — `feat(app): start an agent from a record's branch`.

---

## After the last task

- The whole-branch review reads the diff of both plans against the design's sections 4.2, 4.4, 4.5, 4.6 ("Host actions") and 4.11, D1's carried-over findings, and both plans' Review Focus.
- At the rebase onto `main`, the coordinator confirms the migration's number (`0008`) and sets `PROTOCOL` to `main`'s number plus one.
- Nothing is pushed and no pull request is opened until the owner asks.
