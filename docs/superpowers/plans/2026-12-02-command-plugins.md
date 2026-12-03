# Command Plugins Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-03.** All nine tasks are built, each reviewed on its own, and the branch was reviewed whole: no Critical or Important finding. The fix wave refuses an upsert item with a member a page may not hold, stores no page read for a plugin turned off while its command ran, and corrects the guide's escaped-secret example. What differs from the tasks as written: a command plugin's `last_error` is a fixed reason in every case; a page whose `fields` keys collide once masked is refused; the workbrokr install hint asks for 0.5 or later. Outside this plan: workbrokr's own `work plugin sync` (the last section).

**Goal:** A built-in plugin can list its records by running a command: `host = "command"` and a `[resources.command]` binding per resource. The daemon runs the declared command once per page, reads one page of JSON from its standard output (at most 5 MiB), checks it as it checks any plugin's page, and stores it. The workbrokr plugin's manifest ships with SmithAgents (one tool, "Work": efforts that expand to their leases, with the `finish` and `retire` local actions) and is tested here against a stand-in command; the change in workbrokr's own repository (`work plugin sync`) is specified in this plan's last section and is not built here.

**Architecture:** The declaration is plugin-protocol's: a fifth host mode, a `ResourceCommand` binding that makes its arguments from a cursor and the settings as whole arguments, and one function that turns a command's output into a checked `SyncPage`. The plugin host gets a sibling of the action runner (`CommandFinder::run_page`: the same rules, a 5 MiB bound). The daemon's plugin manager branches in its sync loop: a command-bound resource's page comes from `run_page` instead of a runtime call, and everything after it (the no-progress rule, the declared-field check, the store, the cursor, the schedule, `needs_setup`) is the code every plugin already goes through. Discovery loads a command plugin from the built-in plugins folder with no entry file (its manifest is what it checks), and refuses one that is installed.

**Tech Stack:** Rust stable, edition 2021; serde and serde_json, thiserror, tokio (process, timeouts), the existing plugin host and manager; no new dependency.

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`, section 4.8 ("How a plugin is fulfilled": command-bound resources, `host = "command"`, the manifest that ships with SmithAgents), 4.9 ("Contract and compatibility"), 4.10, section 5 (the workbrokr reference plugin), section 7's plan 4 and 9's calls 13 and 14. Read it before any task. Context: `docs/plugins.md` (host modes, commands, sync, actions) and the plan of the actions' daemon side, `docs/superpowers/plans/2026-11-30-plugin-actions.md`, whose command runner and rules this plan reuses.

## Global Constraints

- **Words.** The host mode is spelled `command`; the binding's table is `[resources.command]` with the keys `name`, `args` and `timeout_secs`; its two placeholders are `{cursor}` and `{settings}`, each a whole argument. A plugin's command-line program is a **command**; a **tool** is an entry on the app's icon rail. The grouping of a runtime, repositories, agents, the queue and routines is a **Workspace**, never a "Space". A Workspace never "runs on" a machine; where agents run is a runtime; a daemon is never a runtime (two vocabulary tests read the app and the guides). The older name "singularity" is never used.
- **Only built-in plugins** may use `host = "command"` or a command binding. A plugin installed from elsewhere that declares one is refused at load, with its reason (task 5); a plugin handed to the manager whose origin is not built in never has a command run for it (task 4).
- **The daemon runs the declared command only**: the program a `[[commands]]` entry names, found as the plugin host finds commands today (the lookup's folders: `PATH`, mise's shims folder and the like; the trust rule), with the declared arguments and the two placeholders as WHOLE arguments, never through a shell; stdin closed, a process group of its own, no `SMITHAGENTS_*` variable, `MISE_NOT_FOUND_AUTO_INSTALL=false`, the secrets the command's `env` names as variables and no secret anywhere else.
- **What is read.** At most 5 MiB (`5 * 1024 * 1024` bytes) of standard output; more is refused with its reason and the command's process group is killed. A time limit: `timeout_secs`, 1 to 300, 60 when left out, per page. Standard error is never read, stored or logged.
- **A page is checked like any other.** `SyncPage::validate` (at most 500 upserts and 500 deletes; ids, titles, URLs, versions, `fields` within their limits; no repeated id), the declared-field check of `ResourceDecl::check_item`, the no-progress rule (a page that is not `done` and returns the cursor it was given ends the run with an error), and at most 20 pages per run. A page that fails a check is refused as a whole and nothing of it is stored, its cursor included. A command that is missing or too old makes the plugin `needs_setup` (the existing check against `min_version`), never a failed run.
- **Secrets.** A setting that is a secret reaches the command only as the existing secret rules give it: an environment variable named by the command's `env`, never an argument, never in `{settings}` (settings are the manifest's `[[settings]]`; a `[[secrets]]` key is never among them). The daemon's log never holds a secret's value or text from `secrets.toml`, a page's records (ids, titles, fields), a command's output, its arguments or its working folder. Each of the command's secrets of 8 bytes or more that it prints, as printed or JSON-escaped (`\/`, `é` forms), comes back as `[secret]`: the host masks the raw output, and `command_page` masks every string of the parsed page again (ids, titles, urls, versions, every string in `fields`, `next_cursor`), as the action runner's `message_of` does, because a JSON writer may have escaped a secret in the raw bytes.
- **What a command is given.** Its working folder is `/` (neutral: a mise shim picks its version from the folder it runs in). `{settings}` is the checked settings object as compact JSON text. `{cursor}` is the `next_cursor` of the plugin's last page for the resource, also after a `done` page, and is left out (with its group) when there is none. A cursor, or a settings text, that begins with `-` or holds a NUL or a line break (U+000A, U+000D, U+0085, U+2028, U+2029) is not given: the run is refused with a sentence naming the placeholder and never its value.
- **Limits restated from the design and the code:** `[resources.command]` arguments at most 64 counting each member of a group, each word or member 1 to 512 characters with no hidden character; a command line at most 256 KiB together (`smithagents_core::action::MAX_COMMAND_LINE_BYTES`); a cursor at most 4 KiB; a manifest file at most 256 KiB.
- **Tests.** No test runs a real `work`, `gh`, `claude`, `agy`, `codex`, `mise`, `node` or `ssh`. A command a test runs is a stand-in the test writes as a script into its own temporary folder (mode `0755`, never writable by the group), found only through a `CommandFinder::new(vec![that folder])` or the daemon's `--work-bin` flag; never on the real `PATH`. A daemon one of this plan's tests starts is given every stand-in flag (`--claude-bin`, `--agy-bin`, `--codex-bin`, `--work-bin`) and runs under both guard switches (`SMITHAGENTS_NO_PROGRAM_LOOKUP=1` and `SMITHAGENTS_NO_MISE_INSTALL=1`, which `.cargo/config.toml` sets for everything cargo runs); the existing helpers that start daemons pass three flags and load no plugin folder holding `workbrokr`, so they rely on the guard for `work`. Never the real `~/.smithagents`; no screen capture, window listing, native dialog or app launch; no wait by `sleep` in a test, except the lockfile poll the daemon-start helpers already have (`plugin_e2e.rs`), copied unchanged in task 8 (a stand-in script may sleep: that is the command being stopped).
- **No migration. `smithagents_core::PROTOCOL` stays as it is:** no route, event or wire type changes; a status's `host` reads `command`, one more value of a string that already carries `dylib`, `wasm` and `in-process`.
- **The repository is public:** made-up values that look made up (`checkout`, `alpha`, `octo/alpha`); no personal names, emails, tokens or home-directory paths in code, tests, fixtures, comments or docs.
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden. No new external crate dependency: the new `plugins/workbrokr` crate depends on nothing, and on `smithagents-plugin-protocol` alone in its tests; the server's tests take that crate as a path dependency, as they take the GitHub plugin.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, run in the foreground with the longest timeout available and judged by `cargo test exit 0` and the three other exits it prints (clippy, fmt, themegen), never by adding up pass counts. If it prints `GATE BUSY` (exit 75), another check was running: run the very same command again, as often as it says so. Three unclean runs in a row: stop and report BLOCKED. No test `smithagentsd` may be left running.
- **One commit per task**, message in the style of `git log` (`feat(protocol): …`), ending with the co-author trailer your session gives. Never push, never open a pull request.

## Review Focus

1. **A command that prints without end, or never ends** (a page over 5 MiB, a flood, a hang, a grandchild left holding the pipe): the run reads at most 5 MiB, kills the process group, fails with a sentence that says why, stores nothing, and the next run starts from the same cursor. Pinned in task 3 (the host's bound and timeout, with the paused clock) and task 4 (`a_failing_slow_or_flooding_command_fails_the_run_and_stores_nothing`).
2. **A cursor that wedges the resource.** A `next_cursor` that begins with `-` (read as an option), or holds a NUL or a line break, would be stored and given back to the command at every run, so every later run would fail. It is refused when the page arrives, so it is never stored. Pinned in task 2 (`PageError::Cursor`) and task 4 (`a_cursor_the_command_could_not_be_given_is_refused_when_the_page_arrives`).
3. **What the log learns.** A record's id or title, a command's output, a secret's value, the arguments and the working folder must not reach the daemon's log, on a success or on any failure; a failed run's log line carries the plugin, the resource and a fixed reason. A secret the command prints, as printed or JSON-escaped, is `[secret]` in what is stored. Pinned in task 4 (`nothing_a_command_prints_or_is_given_reaches_the_log_or_a_record`).
4. **A command that is not there, or too old, at the first run, and that appears later.** The plugin reads `needs_setup` with the command named and the install hint (never a failed run, never a retry storm), and recovers on the next check after the command is installed or updated, with no restart. Pinned in task 4 (`a_missing_or_too_old_command_makes_the_plugin_needs_setup_and_a_later_install_recovers_it`).
5. **Who may run a command.** A plugin installed from elsewhere with `host = "command"`, or a code plugin carrying a `[resources.command]`, must never load or run a command: refused by the manifest check (task 1), by discovery with its reason (task 5), and, should a list bypass discovery, by the manager (task 4). A manifest whose origin is forged still runs nothing.

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **A `[resources.command]` binding exists only in a plugin whose host is `command`, and there every resource and every action has a command.** The design says "a code plugin may also bind single actions to commands" (built already, by the actions plan) and that `host = "command"` is "a plugin with no code, whose every resource and action has a command binding"; it never says that a code plugin may list one resource through a command. The reading that runs less and refuses more is taken. *If wrong:* a code plugin cannot list one resource by a command; lifting the rule is one deleted manifest check and one more branch in the sync loop.
2. **A page with a record that does not fit is refused as a whole; a failing record is not "left out with its reason".** Sync today (`run.rs` `fetch`: `End::Fields`) and the design (4.3: "A value that does not fit its declared type refuses the page") refuse the whole page and store none of it, its cursor included. A page is checked like any other, so a command's page is too. *If wrong:* one bad record blocks the listing until the tool is fixed, as it does for every plugin today; leaving a record out would be a change to every plugin's sync, not to this plan's.
3. **The page has exactly the members `upserts`, `deletes`, `done`, `snapshot_complete` and, optionally, `next_cursor`; any other member refuses the page.** The design says "in the shape of the contract's `SyncPage`"; serde would drop a misspelt or extra member silently, and the design's anti-goal is "a silent fallback". *If wrong:* a tool that wants to add a member for a newer daemon cannot until the daemon knows it.
4. **A page's `next_cursor` that could not be given back (empty, beginning with `-`, or holding a NUL or a line break) is refused when the page arrives** (`PageError::Cursor`), so a cursor in the store is always one the command can be given. *If wrong:* a tool that uses such cursors must use another spelling.
5. **The command runs in `/`.** An action's command with no `cwd` runs in the daemon's home, which holds its database and token; a listing needs no folder, and a mise shim picks its version from the folder it runs in. *If wrong:* a tool that expects a project folder gets none; it must not (the registry is the machine's).
6. **Only exit status 0 is a page.** Any other exit is "the command failed (exit status N)" and its output is not read as a page; there is no "refused" exit for a listing (`refused_exit` is an action's). Standard error is discarded, so a tool's reason is not shown; its exit status is. *If wrong:* a tool cannot say why it could not list; a later plan can add an exit code that is read.
7. **`timeout_secs` is 1 to 300, 60 when left out, per page** (an action's is 1 to 1800). A listing that needs longer should page by cursor. *If wrong:* a manifest asks for more.
8. **The binding is not part of a resource's fingerprint.** Changing a resource's arguments keeps its stored cursor; the command must accept any cursor it ever printed and treat one it does not know as none (stated in the last section). *If wrong:* a tool release that changes its cursor format breaks the next listing once, until it answers a first page again.
9. **A command plugin has no entry file.** `entry` is refused for it, discovery checks the manifest file where it checks an entry for the other modes (`Discovered::entry_path()` is the manifest's canonical path, and `recheck` notices the file replaced between discovery and load), and its runtime is an inert `CommandHost` that the manager never calls: the manager runs the command itself, as the actions' runner does, with its own finder and secrets.
10a. **The install hint asks for the minimum version.** `install = { mise = "npm:@helmsmith/workbrokr@0.5" }`, so Install never installs a 0.4.x that would still read "older than the required version 0.5.0". *If wrong:* Install fails until 0.5.0 is published, with mise's own sentence.
10. **A daemon flag `--work-bin <path>` names the file or name the command `work` is**, as `--claude-bin` does, and the program guard (`SMITHAGENTS_NO_PROGRAM_LOOKUP=1`) covers `work` too (a list of its own beside `AGENT_PROGRAM_COMMANDS`, so the agent providers' list and its test stay as E1's plans have them). There is no log tripwire for `work` as there is for the agent programs: the guard keeps the lookup from finding a real `work`, and a test pins that.
11. **The workbrokr plugin's fields and actions** (the design leaves "the exact fields" to the builder): resources `effort` and `lease` (a lease's parent is its effort); fields as task 7 lists them, taken from workbrokr's registry types as its package documents them; the actions `finish` and `retire` (the design's other two, `reap` and `promote`, wait: no document fixes their arguments, and a wrong guess would be a button that fails). `parked` efforts have the status category `todo` (a guess the owner may change in the manifest). The plugin starts enabled, as every built-in does. *If wrong:* a manifest edit each.
12. **The daemon's log line for a failed run of a command plugin names the plugin, the resource and a fixed reason**; the longer sentence (which may name a record's id, as every plugin's `last_error` may) goes only into the status's `last_error`.
13. **No app change.** The Work tool is drawn by the generic tool, table, filter and action code of the plugin-tools plans; the acceptance test of the design ("no view is written for a particular plugin") holds.

The points where the owner may read the design differently are collected at the end, under "Open for the owner".

## Files

| File | What |
| --- | --- |
| `crates/plugin-protocol/src/resource_command.rs` (new) | `ResourceCommand`, its checks, `args_for`, `SyncPage::from_command_output`, `PageError` |
| `crates/plugin-protocol/src/manifest.rs` | `HostMode::Command`; `ResourceDecl::command`; the parse calls; the new `ManifestError` variants and their `rule()` sentences. **Another branch edits this file** (E1's third plan, task 10, adds `ManifestError` variants and `rule()` arms at the end of the same enum and match, and a check in `parse` after `tools::check_tools`; this plan's check runs before `views::check_views`): this plan only adds, theirs is kept; the meeting is a textual conflict to rebase, not a re-plan |
| `crates/plugin-protocol/src/actions.rs` | `check_words` extracted `pub(crate)` from `check_binding`; `breaks_line` and `is_unsafe` `pub(crate)`; `pub(crate) use max_args; pub(crate) use max_arg_chars;` after the macros. `ActionCommand`'s behaviour is unchanged (its tests are the proof); neither parallel branch edits this file |
| `crates/plugin-protocol/src/lib.rs` | the new module and its exports |
| `crates/plugin-host/src/commands.rs` | `CommandFinder::run_page`; a doc line of `ActionOutput` and of `CommandRunError::TooMuchOutput`. `secrets.rs` is **not** touched (E1's third plan makes `NO_AUTO_INSTALL` public there) |
| `crates/server/src/plugins/command_host.rs` (new) | `CommandHost`, `COMMAND_PLUGIN_PROGRAMS`, `guard_command_plugin_lookup` |
| `crates/server/src/plugins/manager/page.rs` (new) | one page by command |
| `crates/server/src/plugins/manager/run.rs`, `manager.rs`, `plugins/mod.rs`, `plugins/discovery.rs`, `plugins/agents.rs` (one line in `default_finder`) | the sync loop's branch, the load rules, the guard. `manager.rs` and `agents.rs` are edited by other plans too (the agent program, the app's side of actions): additions only, theirs kept |
| `crates/server/src/bin/smithagentsd.rs` | `--work-bin`; the guard. `GUARD_NOTICE`, its unit test and `daemon_process.rs`' assertion of it stay as they are. E1's third plan edits other parts of the daemon's tests and harness: theirs kept. `plugins/mod.rs`'s `pub use` block is also edited by E1 (adds `CommandsChecked`, drops `ADAPTERS`): a textual conflict to rebase |
| `plugins/workbrokr/` (new crate `smithagents-plugin-workbrokr`), `Cargo.lock` | `plugin.toml` and `MANIFEST`, and the example pages as fixtures |
| `tools/plugins/src/lib.rs`, `tools/plugins/tests/pack.rs` | a plugin with nothing to build |
| `crates/server/Cargo.toml` | a dev-dependency on the new crate |
| `crates/server/tests/command_plugins.rs`, `command_plugin_discovery.rs`, `command_plugin_e2e.rs`; `tests/common/work_standin.rs`, `copied_daemon.rs` (new; each declared with `#[path = "common/…"] mod …;` in the test files that use it, not in `common/mod.rs`, which every integration binary compiles) | tests |
| `crates/plugin-host/tests/commands.rs` | tests, appended |
| `docs/plugins.md` | the guide |

---

### Task 1: The declaration

A manifest can say `host = "command"` and bind each resource to a command. Nothing runs yet: the daemon still refuses to load such a plugin, and every user of `HostMode` keeps compiling.

**Files:**
- Create: `crates/plugin-protocol/src/resource_command.rs`
- Modify: `crates/plugin-protocol/src/manifest.rs` (`HostMode`, its `Display`, `ResourceDecl`, `Manifest::parse`, `ManifestError` and `ManifestError::rule`), `crates/plugin-protocol/src/actions.rs` (step 3), `crates/plugin-protocol/src/lib.rs`
- Modify, only to keep compiling: `crates/server/src/plugins/discovery.rs` (`check_dir` and `load_runtime`: the new mode joins `Process` and `InProcess` as "not supported yet"), `crates/server/src/plugins/manager/run.rs` (`stopped_by`: `HostMode::Command` never stops a plugin, as `Wasm` and `Process`)
- Test: `crates/plugin-protocol/tests/resource_command.rs` (new), and a unit test in `resource_command.rs`

**Interfaces:**
- Produces:
  ```rust
  // manifest.rs
  pub enum HostMode { Dylib, Wasm, Process, InProcess, #[serde(rename = "command")] Command }
  // Display: "command"
  pub struct ResourceDecl { /* as before, and */ #[serde(default)] pub command: Option<ResourceCommand> }

  // resource_command.rs, all re-exported from the crate root
  pub const CURSOR_PLACEHOLDER: &str = "{cursor}";
  pub const SETTINGS_PLACEHOLDER: &str = "{settings}";
  pub const PAGE_TIMEOUT_SECS: std::ops::RangeInclusive<u32> = 1..=300;
  pub const MAX_PAGE_BYTES: usize = 5 * 1024 * 1024;

  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[serde(deny_unknown_fields)]
  #[non_exhaustive]
  pub struct ResourceCommand {
      /// The `name` of one of the manifest's `[[commands]]`.
      pub name: String,
      /// As an action binding's: words and groups; after `Manifest::parse` at most 64 in all,
      /// each 1 to 512 characters with no hidden character, no group empty, and an argument
      /// holding `{` or `}` is exactly `{cursor}` (only as a member of a group) or `{settings}`.
      #[serde(default)] pub args: Vec<CommandArg>,
      /// 1 to 300, 60 when left out.
      #[serde(default = "default_timeout")] pub timeout_secs: u32,
  }
  impl ResourceCommand {
      /// A word as it is; `{cursor}` the cursor and `{settings}` the text, each ONE argument,
      /// never split, joined or read again. A group is left out whole when its `{cursor}` has no
      /// value (`None`, or an empty text).
      /// Errors (naming the placeholder, never its value): `ArgError::LeadingDash`, `ArgError::Unsafe`.
      pub fn args_for(&self, cursor: Option<&str>, settings: &str) -> Result<Vec<String>, ArgError>;
  }
  ```
  New `ManifestError` variants, each with the `Display` and the `rule()` sentence written beside it, and none quoting the file but the resource's, action's or input's id where the neighbours do:
  `CommandHostEntry` ("a plugin whose host is command has no entry file"), `CommandHostHosts` ("a plugin whose host is command makes no HTTP requests, so it declares no hosts"), `ResourceNeedsCommand { resource }` ("a plugin whose host is command lists every resource through a command: a resource has no [resources.command]"), `ResourceCommandHost { resource }` ("a [resources.command] belongs to a plugin whose host is command"), `ResourceUnknownCommand { resource }` ("a resource's [resources.command] names a command the plugin does not declare"), `BadResourceArgs { resource, why: &'static str }` ("a resource's command arguments are not valid"), `ResourceTimeout { resource, secs }` ("a resource's command timeout is outside 1 to 300 seconds"), `CommandHostAction { action }` ("an action of a plugin whose host is command must be fulfilled by a command").
  The fixed `why` sentences of `BadResourceArgs`: "there are more than 64 arguments, counting each member of a group"; "a word or a group member is empty, longer than 512 characters or holds a hidden character"; "a group is empty"; "an argument holding { or } is not exactly {cursor} or {settings}"; "{cursor} must be a member of a group: the first page has no cursor". The numbers come from `MAX_COMMAND_ARGS`, `MAX_COMMAND_ARG_CHARS` and `PAGE_TIMEOUT_SECS` through the same macro-and-test pattern `actions.rs` uses: `actions.rs` re-exports its two macros with `pub(crate) use max_args; pub(crate) use max_arg_chars;` after their definitions, `resource_command.rs` builds the sentences with `concat!` from them (never a written `64` or `512`), and a test restates the constants, so a constant changed alone fails a test.
- Check order in `Manifest::parse`, after `check_fields` and before views and tools: for host `command`: `entry` is none, `hosts` is empty, every action has a command binding; then for every resource, `(host is command, has binding)`: `(true, false)` is `ResourceNeedsCommand`, `(false, true)` is `ResourceCommandHost`, `(true, true)` has its checks (the command is one of `[[commands]]`; the arguments; the timeout).

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/resource_command.rs`. The base manifest is a constant; each case below edits its text.

  ```rust
  const BASE: &str = r#"
  id = "efforts"
  name = "Efforts"
  version = "0.1.0"
  contract = 1
  host = "command"

  [[commands]]
  name = "work"
  label = "Work"

  [[resources]]
  kind = "effort"
  label = "Efforts"
  interval_secs = 60

  [resources.command]
  name = "work"
  args = ["plugin", "sync", "effort", ["--cursor", "{cursor}"], ["--settings", "{settings}"]]
  "#;

  #[test]
  fn a_command_plugin_parses_with_its_binding() {
      let m = Manifest::parse(BASE).unwrap();
      assert_eq!(m.host, HostMode::Command);
      assert_eq!(m.host.to_string(), "command");
      assert_eq!(m.entry, None);
      let c = m.resources[0].command.as_ref().unwrap();
      assert_eq!((c.name.as_str(), c.timeout_secs), ("work", 60));
  }

  #[test]
  fn the_arguments_are_made_from_the_cursor_and_the_settings_as_whole_arguments() {
      let c = binding();
      assert_eq!(c.args_for(None, "{}").unwrap(),
                 ["plugin", "sync", "effort", "--settings", "{}"]);
      assert_eq!(c.args_for(Some(""), "{}").unwrap(), c.args_for(None, "{}").unwrap());
      assert_eq!(c.args_for(Some("p 2 $HOME"), r#"{"a":"b c"}"#).unwrap(),
                 ["plugin", "sync", "effort", "--cursor", "p 2 $HOME", "--settings", r#"{"a":"b c"}"#]);
  }

  #[test]
  fn a_cursor_or_settings_text_that_could_not_be_given_names_the_placeholder_not_the_value() {
      let c = binding();
      assert_eq!(c.args_for(Some("-x"), "{}"), Err(ArgError::LeadingDash("{cursor}".into())));
      for bad in ["a\nb", "a\rb", "a\u{85}b", "a\u{2028}b", "a\u{2029}b", "a\0b"] {
          assert_eq!(c.args_for(Some(bad), "{}"), Err(ArgError::Unsafe("{cursor}".into())), "{bad:?}");
      }
      assert_eq!(c.args_for(None, "{\"a\":\"x\u{2028}y\"}"), Err(ArgError::Unsafe("{settings}".into())));
      assert!(!c.args_for(Some("-x"), "{}").unwrap_err().to_string().contains("-x"));
  }

  #[test]
  fn a_wrong_declaration_is_refused_with_its_rule() {
      // (what to change in BASE, the rule's words)
      for (edit, rule) in [
          (add_top("entry = \"x\""), "has no entry file"),
          (add_top("hosts = [\"api.example.com\"]"), "makes no HTTP requests"),
          (drop_binding(), "has no [resources.command]"),
          (binding_in_a_wasm_plugin(), "belongs to a plugin whose host is command"),
          (rename_binding_command("nope"), "names a command the plugin does not declare"),
          (with_args(r#"["a","{cursor}"]"#), "must be a member of a group"),      // outside a group
          (with_args(r#"["a{settings}"]"#), "not exactly {cursor} or {settings}"),
          (with_args(r#"["{row.id}"]"#), "not exactly {cursor} or {settings}"),
          (with_args(r#"["a", []]"#), "a group is empty"),
          (with_args(&format!("[{}]", vec!["\"a\""; 65].join(","))), "more than 64 arguments"),
          (with_args(&format!("[\"{}\"]", "a".repeat(513))), "longer than 512 characters"),
          (with_args("[\"a\\u202eb\"]"), "hidden character"),
          (with_timeout(0), "outside 1 to 300"),
          (with_timeout(301), "outside 1 to 300"),
          (an_action_with_no_command(), "must be fulfilled by a command"),
      ] {
          let err = Manifest::parse(&edit).unwrap_err();
          assert!(err.rule().contains(rule) || err.to_string().contains(rule), "{rule}: {err}");
      }
      for secs in [1, 60, 300] { assert!(Manifest::parse(&with_timeout(secs)).is_ok()); }
      // An unknown key of the table is refused as every table's is.
      assert!(matches!(Manifest::parse(&format!("{BASE}\nretries = 3\n")), Err(ManifestError::Toml { .. })));
  }
  ```
  and, in `resource_command.rs`, `the_sentences_restate_their_constants` (as `actions.rs`'s test of that name: each `rule()` or `Display` that states a number contains the constant's).

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-plugin-protocol --test resource_command 2>&1 | head -30`. Expected: `no variant named Command`.

- [ ] **Step 3: Add the mode, the field, the type and the checks** as under Interfaces. `HostMode::Command` serialises as `command`; `ResourceCommand`'s checks share `actions.rs`'s `CommandArg`, `ArgError`, `MAX_COMMAND_ARGS` and `MAX_COMMAND_ARG_CHARS`. The word rules are inline in `check_binding` today: extract that loop into `pub(crate) fn check_words(args: &[CommandArg], placeholder: impl Fn(&str) -> Result<(), &'static str>) -> Result<(), &'static str>` (the count, the 1 to 512 characters and no hidden character, the empty group, and the placeholder callback for a word holding `{` or `}`), make `breaks_line` and `is_unsafe` `pub(crate)`, and call `check_words` from both `check_binding` and the resource check; `ActionCommand`'s behaviour is unchanged and its existing tests are the proof. `args_for` refuses a cursor or settings text by the same rules `ActionCommand::args_for` applies to a placeholder's value: leading `-`, NUL, or any line break (`breaks_line`).

- [ ] **Step 4: Keep the server compiling.** In `discovery.rs`, `HostMode::Command` is refused wherever `Process | InProcess` is, with the same sentence (`host mode command is not supported yet`); in `stopped_by`, `HostMode::Command` is `false` in both matches. (Tasks 4 and 5 replace these.)

- [ ] **Step 5: Run the protocol tests and the whole check.** `cargo test -p smithagents-plugin-protocol` passes; then `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, all four exits clean.

- [ ] **Step 6: Commit** — `git add crates/plugin-protocol crates/server/src/plugins && git commit -m "feat(protocol): host = \"command\" and a resource's command binding"` with the trailer.

---

### Task 2: The page a command prints

One function turns a command's standard output into a checked page, with a sentence for each way it can fail that quotes nothing the command printed.

**Files:**
- Modify: `crates/plugin-protocol/src/resource_command.rs`, `crates/plugin-protocol/src/lib.rs`
- Test: `crates/plugin-protocol/tests/command_page.rs` (new)

**Interfaces:**
- Consumes: `SyncPage`, `SyncPage::validate`, `ContractError` (`types.rs`), `MAX_PAGE_BYTES` (task 1).
- Produces:
  ```rust
  /// Not empty, no leading '-', no NUL or line break: what `args_for` can give.
  pub fn is_usable_cursor(cursor: &str) -> bool;

  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  #[non_exhaustive]
  pub enum PageError {
      #[error("the command printed no page")]                                  Empty,
      #[error("the command printed more than 5 MiB")]                          TooLarge,
      #[error("the command's output is not UTF-8 text")]                       NotText,
      #[error("the command's output is not JSON (line {line}, column {column})")] NotJson { line: usize, column: usize },
      #[error("the page is not a JSON object with upserts, deletes, done and snapshot_complete, an optional next_cursor, and no other member")] Shape,
      /// A fixed sentence per `ContractError`, quoting no id, count or text from the page.
      #[error("the page breaks the contract: {0}")]                            Contract(&'static str),
      #[error("the page's next_cursor could not be given back to the command")] Cursor,
  }
  impl SyncPage {
      /// Checks in this order: size (`MAX_PAGE_BYTES`), blank, UTF-8, JSON (a line and column are
      /// all a JSON error says), the five members and no other (`next_cursor` may be left out),
      /// `Shape` for any member of another type, `validate()`, then `is_usable_cursor` for a
      /// `next_cursor` that is there.
      pub fn from_command_output(stdout: &[u8]) -> Result<SyncPage, PageError>;
  }
  ```
  The words "5 MiB" and the five member names are written in the sentences as above; `PageError::Contract`'s sentence is chosen by a `match` over every `ContractError` variant a page can meet (`TooManyUpserts`, `TooManyDeletes`, `FieldsTooLarge`, `FieldsNotObject`, `TitleTooLong`, `UrlTooLong`, `BadUrl`, `VersionTooLong`, `DuplicateId`, `EmptyId`, `IdTooLong`, `CursorTooLong`), and a wildcard arm for the rest ("a limit of the contract").

- [ ] **Step 1: Write the failing tests** in `command_page.rs`:

  ```rust
  const OK: &str = r#"{"upserts":[{"id":"e1","title":"checkout","url":null,"updated_at":"2026-12-01T10:00:00Z","version":"v1","fields":{"area":"checkout"}}],"deletes":["e0"],"next_cursor":"p2","done":false,"snapshot_complete":false}"#;

  #[test]
  fn a_page_is_read_as_the_contract_shapes_it() {
      let page = SyncPage::from_command_output(OK.as_bytes()).unwrap();
      assert_eq!((page.upserts.len(), page.deletes.as_slice(), page.next_cursor.as_deref(), page.done),
                 (1, &["e0".to_string()][..], Some("p2"), false));
      // `next_cursor` may be left out; `null` is none.
      let no_cursor = OK.replace(r#""next_cursor":"p2","#, "");
      assert_eq!(SyncPage::from_command_output(no_cursor.as_bytes()).unwrap().next_cursor, None);
  }

  #[test]
  fn every_way_a_page_can_be_wrong_has_a_sentence_that_quotes_nothing_it_printed() {
      let secret = "s3cret-page-text";
      let cases: Vec<(Vec<u8>, PageError)> = vec![
          (b"".to_vec(), PageError::Empty),
          (b" \n\t".to_vec(), PageError::Empty),
          (vec![b'x'; MAX_PAGE_BYTES + 1], PageError::TooLarge),
          (vec![0xff, 0xfe], PageError::NotText),
          (format!("{secret} not json").into_bytes(), PageError::NotJson { line: 1, column: 1 }),
          (b"[]".to_vec(), PageError::Shape),
          (OK.replace("\"done\":false", "\"done\":\"no\"").into_bytes(), PageError::Shape),
          (OK.replace("\"done\":false,", "").into_bytes(), PageError::Shape),            // a member missing
          (OK.replace("\"done\":false", "\"done\":false,\"extra\":1").into_bytes(), PageError::Shape),
          (OK.replace("\"version\":\"v1\"", &format!("\"version\":\"{}\"", "v".repeat(5000))).into_bytes(),
           PageError::Contract("an item's version is longer than 4 KiB")),
          (OK.replace("\"p2\"", "\"-p2\"").into_bytes(), PageError::Cursor),
          (OK.replace("\"p2\"", "\"a\\nb\"").into_bytes(), PageError::Cursor),
          (OK.replace("\"p2\"", "\"\"").into_bytes(), PageError::Cursor),
      ];
      for (bytes, want) in cases {
          let got = SyncPage::from_command_output(&bytes).unwrap_err();
          assert_eq!(got, want);
          assert!(!got.to_string().contains(secret) && !got.to_string().contains("e1"), "{got}");
      }
  }
  ```
  plus one case per `ContractError` variant a page can meet (a title of 513 characters, a bad URL, a repeated id, 501 upserts, `fields` that is not an object, an empty id) asserting `Contract(_)` whose text contains neither the item's id nor its number; and `exactly_5_mib_is_read_and_one_byte_more_is_too_large` (a valid page padded with trailing white space to `MAX_PAGE_BYTES`, then one byte more).

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-plugin-protocol --test command_page`. Expected: `no function from_command_output`.

- [ ] **Step 3: Implement** `PageError`, `is_usable_cursor` and `SyncPage::from_command_output` in `resource_command.rs` (the checks in the order above; parse to a `serde_json::Value` first to check the members, then `from_value`; a serde error becomes `Shape` and its text is dropped). Export `PageError` and `is_usable_cursor` from the crate root. Make `ResourceCommand::args_for` use `is_usable_cursor`'s rule so the two cannot differ (one private helper).

- [ ] **Step 4: Run the protocol tests and the whole check**; then commit — `git commit -m "feat(protocol): a command's output is read as one checked page"`.

---

### Task 3: The host runs a command for its page

The plugin host gets the actions' runner's sibling: the same rules, a 5 MiB bound.

**Files:**
- Modify: `crates/plugin-host/src/commands.rs` (`CommandFinder::run_page`, a `WholePage` reading beside `WholeOutput`, the docs of `ActionOutput` and `CommandRunError::TooMuchOutput`)
- Test: `crates/plugin-host/tests/commands.rs` (append after the `run_action` tests; they own the helpers `script`, `finder`, `run_in`, `StopOnFailure`, `until_gone`, `pids_in`, `fake_work`)

**Interfaces:**
- Consumes: `MAX_PAGE_BYTES` (task 1), `run_command`, `Stdout`, `MiseInstalls`, `mask_secrets` as `run_action` uses them. `secrets.rs` is not edited.
- Produces:
  ```rust
  impl CommandFinder {
      /// As `run_action` runs a command (found as `find` finds it; stdin closed; stderr discarded; a
      /// process group of its own, killed on a timeout or past the bound; no `SMITHAGENTS_*` variable;
      /// `MISE_NOT_FOUND_AUTO_INSTALL=false`), but its output is kept up to `MAX_PAGE_BYTES` (5 MiB;
      /// one byte more is `TooMuchOutput`, whose own sentence says 64 KiB: the caller words its own)
      /// and every exit is an answer. Each of `secrets`' values of 8 bytes or more that it printed is
      /// `[secret]` in the output it answers. A page's command is what this runs.
      pub async fn run_page(&self, name: &str, run: CommandRun<'_>,
                            secrets: &[(String, Secret)]) -> Result<ActionOutput, CommandRunError>;
  }
  ```

- [ ] **Step 1: Write the failing tests** (names and assertions; scripts are written by the test):

  ```rust
  #[tokio::test]
  async fn run_page_keeps_five_mebibytes_and_the_exit_status() {
      // `exact` prints MAX_PAGE_BYTES bytes, `over` one more, `refuse` prints a line and exits 2.
      let out = f.run_page("work", run_in(&["exact".into()], work.path(), &[]), &[]).await.unwrap();
      assert_eq!((out.status, out.stdout.len()), (Some(0), MAX_PAGE_BYTES));
      assert_eq!(f.run_page("work", run_in(&["over".into()], work.path(), &[]), &[]).await,
                 Err(CommandRunError::TooMuchOutput));
      let out = f.run_page("work", run_in(&["refuse".into()], work.path(), &[]), &[]).await.unwrap();
      assert_eq!(out.status, Some(2));
  }

  #[tokio::test]
  async fn a_page_command_that_prints_without_end_is_stopped_at_the_bound_and_killed() {
      // `exec yes loud-5ecret`, as the 256 KiB test does: TooMuchOutput, and the pid is gone.
  }

  #[tokio::test(start_paused = true)]
  async fn a_page_command_past_its_time_limit_is_stopped_with_its_group() {
      // as `an_action_s_command_past_its_time_limit_is_stopped_with_its_group`, with `run_page`.
  }

  #[tokio::test]
  async fn a_page_command_is_given_its_secrets_as_variables_only_and_what_it_prints_of_them_is_masked() {
      // given ("WORK_TOKEN", "w0rk/5ecret-page-value") and a made-up `SMITHAGENTS_SECRET_...` name given in the `declared` layer and one in `CommandRun::env` (never a variable set in the test process, which would race the binary's other tests; as the existing action test with `example-cli` does):
      // the script prints `$WORK_TOKEN` and `env | grep -c '^SMITHAGENTS_'`;
      // stdout holds `[secret]` and the count is 0; a 7-byte secret is not masked (the rule's floor);
      // `MISE_NOT_FOUND_AUTO_INSTALL` is `false` in the script's environment.
  }

  #[tokio::test]
  async fn a_page_command_that_is_not_found_or_has_a_relative_folder_runs_nothing() {
      // NotFound for an absent name; NotStarted for a relative `cwd`, before anything starts.
  }
  ```

- [ ] **Step 2: Run them and see them fail to compile** — `cargo test -p smithagents-plugin-host --test commands run_page`. Expected: `no method named run_page`.

- [ ] **Step 3: Implement `run_page`** through `run_reading` with a `WholePage` reading (`MAX_BYTES = MAX_PAGE_BYTES as u64`, every exit an answer, as `WholeOutput`), then `mask_secrets` as `run_action` does. Do not build a second runner: both go through `run_reading`. Change the two doc comments to say 256 KiB for an action and 5 MiB for a page.

- [ ] **Step 4: Run the host tests and the whole check**; then commit — `git commit -m "feat(plugin-host): run a command for one page, at most 5 MiB of output"`.

---

### Task 4: The daemon lists a resource through its command

A plugin handed to the manager with `host = "command"` syncs by running its resources' commands, with every check a sync has, `needs_setup` for a command that is missing or too old, and nothing of a record, an output or a secret in the log. (A daemon finds such a plugin on disk in task 5.)

**Files:**
- Create: `crates/server/src/plugins/command_host.rs`, `crates/server/src/plugins/manager/page.rs`
- Modify: `crates/server/src/plugins/mod.rs` (the module and `pub use command_host::CommandHost`), `crates/server/src/plugins/manager.rs` (`mod page;`; in `prepare`, a plugin whose host is `command` and whose origin is not built in has `loaded = Err("an installed plugin's commands are not run")`, so it reads `load_failed` and nothing is called), `crates/server/src/plugins/manager/run.rs` (`fetch` branches; `End::Command`; `Effect::reason`; `finish`'s log line; `stopped_by` keeps task 1's arms)
- Create (tests): `crates/server/tests/command_plugins.rs`, `crates/server/tests/common/work_standin.rs` (declared in `command_plugins.rs` with `#[path = "common/work_standin.rs"] mod work_standin;`, and later in `command_plugin_e2e.rs` the same way; `common/mod.rs` is not edited)
- Order inside the task: step 1 (the stand-in and the harness) is one step with its own commit point (`git commit -m "test(server): a stand-in work and a harness for command plugins"` once the harness compiles and one trivial test passes), so a stalled implementer has a point to stop at; the task's own commit is the last.

**Interfaces:**
- Consumes: `ResourceCommand::args_for`, `SyncPage::from_command_output`, `PageError`, `is_usable_cursor` (tasks 1 and 2); `CommandFinder::run_page` (task 3); the manager's own `commands::builtin_command`, `inner.secrets.command_env` and `mask_secrets` (the pieces an action's command is run with, `manager/actions/command.rs`; its `prepare` is `pub(super)` to `manager::actions`, so `page.rs` does not call it, and makes no second runner). `command_page` calls `commands::builtin_command` (origin and declared name; `ManagerError::NotAllowed` is mapped explicitly to "an installed plugin's commands are not run"), does NOT check the command's version (`ready()` did it at the run's start; one `--version` per page, up to 20 per run, would be wasted; a command that vanished meanwhile is `NotFound` and forgets the check), and gets the secrets with `inner.secrets.command_env`.
- Produces:
  ```rust
  // plugins/command_host.rs
  /// The runtime of a plugin whose host is `command`: it has no code. The manager never calls it for
  /// a command-bound resource; a call would be a contract error.
  pub struct CommandHost;
  impl CommandHost { pub fn runtime() -> Arc<dyn PluginRuntime> }   // mode() == HostMode::Command

  // manager/page.rs
  pub(super) struct CommandFailure { pub shown: String, pub reason: &'static str }
  /// One page of `request.resource` by `binding`'s command: built-in only, the arguments made as
  /// task 1 says (the settings as compact JSON, the cursor as stored), the secrets its `env` names,
  /// run from `/`, at most `binding.timeout_secs`; the exit status judged; the output read as a
  /// page. `shown` is a clean one-line sentence for `last_error`; `reason` is fixed text for the log.
  pub(super) async fn command_page(inner: &Inner, plugin: &Managed, binding: &ResourceCommand,
                                   request: &SyncRequest) -> Result<SyncPage, CommandFailure>;
  ```
  The sentences `shown` takes (each through `clean_message`): the command's not being there, `"the command is not installed"` (and the plugin's command check is forgotten, so the next run reads `needs_setup`); `"the command could not be started"`; `"the command started, but its answer was lost"`; `"the command did not finish in time"`; `"the command printed more than 5 MiB"`; `"the command failed (exit status N)"` or `"the command failed (no exit status)"`; an `ArgError`'s sentence; `"the command's arguments are over 256 KiB together; nothing was run"`; `"the command's secret <key> did not resolve"`; `"an installed plugin's commands are not run"`; a `PageError`'s sentence. Nothing the command printed is in any of them. After a page is read, every string of it (ids, titles, urls, versions, every string in `fields` at any depth, `next_cursor`, each id of `deletes`) is masked again with `mask_secrets` against the command's secrets, with a comment saying why (a JSON writer may have escaped a secret in the bytes the host masked: `\/`, `é`), as `message_of` in `actions/command.rs` does. `reason` is one fixed phrase per kind of failure; `finish` logs, for a plugin whose host is `command`, `tracing::warn!(plugin = %id, resource = %kind, reason, "a command plugin's sync failed")` and no more (the other hosts' line is unchanged).
- A page that is not `done` and returns the cursor it was given, a record that fails `check_item`, and a store error are the existing `End` cases; for a command plugin their log reason is fixed too (`"the page made no progress"`, `"a record does not fit its declared fields"`, `"the page could not be kept"`), where today's line would carry an item id. `Effect::reason` is `&'static str`, empty for every other host; for a command plugin `End::Panicked` logs `"the sync panicked"` and nothing of the panic's text (which can quote a page), and `End::Interrupted` has its own fixed reason (`"the run was interrupted"`); every `Effect` literal in `effect()` and its `failed` closure takes a value.

- [ ] **Step 1: Write the stand-in** in `tests/common/work_standin.rs`: `StandIn` owns a `TempDir` with the folders `commands`, `pages`, `out`; `standin()` writes `commands/work` (mode `0755`) from this script with `{dir}` replaced by the folder:

  ```sh
  #!/bin/sh
  D='{dir}'
  if [ "$1" = "--version" ]; then printf 'work %s\n' "$(cat "$D/version" 2>/dev/null || echo 0.5.0)"; exit 0; fi
  echo run >> "$D/out/runs"
  printf '%s\n' "$@" > "$D/out/args"
  pwd -P > "$D/out/cwd"
  env | grep '^SMITHAGENTS_' > "$D/out/smith" || true
  printf '%s' "$WORK_TOKEN" > "$D/out/token"
  kind="$3"; cursor=first; [ "$4" = "--cursor" ] && cursor="$5"
  case "$kind" in
    fail) exit 1 ;;
    slow) sleep 5 ;;
    flood) head -c 5242881 /dev/zero | tr '\0' x ;;
    empty) ;;
    *) cat "$D/pages/$kind.$cursor.json" ;;
  esac
  ```
  Methods (task 8 only calls these): `command_path() -> PathBuf`, `with_pages(&[(kind, json)]) -> StandIn` (a stand-in whose `pages/<kind>.first.json` hold those documents), `finder() -> CommandFinder` (`CommandFinder::new(vec![commands])`), `page(kind, cursor: Option<&str>, json: &str)` (writes `pages/<kind>.<cursor or first>.json`), `set_version(&str)`, `remove_command()` and `install_command()` (so a test can make it absent and then present), `args() -> Option<Vec<String>>` (the last run's arguments, taken), `runs() -> usize`, `cwd() -> PathBuf`, `token_seen() -> String`, `smithagents_vars() -> String`. `pub const WORK_TOKEN: &str = "w0rk/5ecret-pagé-value";` (a made-up value with a `/` and an `é`, the two characters a JSON writer may escape).

- [ ] **Step 2: Write the failing tests** in `command_plugins.rs`. A harness `Efforts` (as `Work` in `plugin_actions.rs` is: read `work_limited` there) starts a `PluginManager` over an in-memory store with this manifest as a built-in `LoadedPlugin { runtime: Ok(CommandHost::runtime()), origin: Origin::Builtin, .. }`, `ManagerConfig { commands: stand_in.finder(), ..Default }` and a secret source holding `("efforts", "token") -> WORK_TOKEN`:

  ```toml
  id = "efforts"
  name = "Efforts"
  version = "0.1.0"
  contract = 1
  host = "command"

  [[secrets]]
  key = "token"
  label = "Token"

  [[settings]]
  key = "projects"
  label = "Projects"
  kind = "list"
  default = []

  [[commands]]
  name = "work"
  label = "Work"
  min_version = "0.5.0"
  install = { mise = "work" }
  env = { WORK_TOKEN = "token" }

  [[resources]]
  kind = "effort"
  label = "Efforts"
  interval_secs = 60
  [resources.command]
  name = "work"
  args = ["plugin", "sync", "effort", ["--cursor", "{cursor}"], ["--settings", "{settings}"]]
  [[resources.fields]]
  key = "area"
  label = "Area"
  type = "text"
  [[resources.fields]]
  key = "state"
  label = "State"
  type = "enum"
  filterable = true
  values = [{ value = "active", label = "Active" }, { value = "parked", label = "Parked" }]
  ```
  and one resource each, with only `args = ["plugin", "sync", "<kind>"]` and no fields, for `fail`, `slow` (`timeout_secs = 1`), `flood`, `empty` and `leak` (all `interval_secs = 60`). The tests drive a run as `Work::records` does (`sync_now`, then `run_due`), never with a sleep:

  ```rust
  #[tokio::test]
  async fn a_resource_is_listed_page_by_page_with_the_cursor_given_back() {
      // page "first" is not done and says next_cursor "p2"; page "p2" is done and snapshot_complete.
      let w = efforts().await;
      w.stand_in.page("effort", None, &page(&[item("e1", "checkout", "active")], Some("p2"), false, false));
      w.stand_in.page("effort", Some("p2"), &page(&[item("e2", "billing", "parked")], None, true, true));
      w.sync("effort").await;
      assert_eq!(w.item_count("effort").await, 2);
      // the second run's arguments: the cursor, then the settings, each ONE argument
      let args = w.stand_in.args().unwrap();
      assert_eq!(args, ["plugin", "sync", "effort", "--cursor", "p2", "--settings", r#"{"projects":[]}"#]);
      // run from `/`, no SMITHAGENTS_* variable, the secret as a variable only
      assert_eq!(w.stand_in.cwd(), PathBuf::from("/"));
      assert_eq!(w.stand_in.smithagents_vars(), "");
      assert_eq!(w.stand_in.token_seen(), WORK_TOKEN);
      assert!(!args.concat().contains(WORK_TOKEN));
  }

  #[tokio::test]
  async fn a_complete_listing_removes_what_the_next_listing_no_longer_has() { /* e1 and e2, then a done+snapshot page with e1 only: item_count 1 */ }

  #[tokio::test]
  async fn the_settings_reach_the_command_as_json_text_and_a_line_break_in_them_refuses_the_run() {
      // set_settings({"projects": ["a b", "--x"]}) -> the argument is `{"projects":["a b","--x"]}`, one argument.
      // a value holding U+2028: last_error == "{settings} holds a NUL or a line break"; the stand-in did not run.
  }

  #[tokio::test]
  async fn a_missing_or_too_old_command_makes_the_plugin_needs_setup_and_a_later_install_recovers_it() {
      // remove_command(): the state is NeedsSetup { commands: [work, reason "not installed"], message "needs Work (work): not installed" },
      // the install hint `mise = "work"` is in the command, and the stand-in ran 0 times.
      // install_command() with set_version("0.4.1"): NeedsSetup, reason "older than the required version 0.5.0".
      // set_version("0.5.0"): sync_now + run_due -> Ready, records stored; no restart, no sleep.
  }

  #[tokio::test]
  async fn a_failing_slow_or_flooding_command_fails_the_run_and_stores_nothing() {
      // (kind, last_error)
      for (kind, error) in [
          ("fail", "the command failed (exit status 1)"),
          ("slow", "the command did not finish in time"),
          ("flood", "the command printed more than 5 MiB"),
          ("empty", "the command printed no page"),
      ] { /* last_error == error, item_count 0, state Ready (a failed run is not needs_setup), a retry is scheduled */ }
      // a page that is JSON but not a page, and one that is a page with two members missing:
      // "the command's output is not JSON (line 1, column 1)" / "the page is not a JSON object with upserts, ..."
  }

  #[tokio::test]
  async fn a_cursor_the_command_could_not_be_given_is_refused_when_the_page_arrives() {
      // a page with next_cursor "-x", then one with "a\nb": last_error == "the page's next_cursor could not be given back to the command",
      // nothing stored, the stored cursor still None, so the next run asks for "first" again.
  }

  #[tokio::test]
  async fn a_record_that_does_not_fit_its_declared_field_refuses_the_whole_page() {
      // two items, the second with `"state": 7` (an enum is a string): item_count 0, the first is not stored either,
      // the cursor of the page is not stored; the daemon's log line for it holds no id.
  }

  #[tokio::test]
  async fn nothing_a_command_prints_or_is_given_reaches_the_log_or_a_record() {
      // `leak`: a page whose one item's title is WORK_TOKEN and whose id is "leak-id-7f3a": stored title is "[secret]".
      // A second page prints the secret JSON-escaped (a title holding `w0rk\/5ecret-page-value` and an id holding the
      // secret with `é` written `é` where the made-up secret has one): the stored values are `[secret]` forms and
      // neither the clear value, the escaped form nor the `\/` form is in the store or the log.
      // After every run above and this one, the test binary's whole log (`common::logs::logs().text()`) holds none of:
      // WORK_TOKEN, "leak-id-7f3a", "checkout", the garbage the `empty`/`not json` pages printed, the settings text,
      // and every failed run's line names the plugin and the resource and one fixed reason.
  }

  #[tokio::test]
  async fn a_plugin_that_is_not_built_in_never_has_a_command_run() {
      // the same manifest as `Origin::Installed`: the status is LoadFailed("an installed plugin's commands are not run"),
      // sync_now is refused, and the stand-in ran 0 times.
  }
  ```

- [ ] **Step 3: Run them and see them fail** — `cargo test -p smithagents-server --test command_plugins 2>&1 | head -30`. Expected: `unresolved import CommandHost`.

- [ ] **Step 4: Implement** `CommandHost` and `page.rs`; in `fetch` (`run.rs`), a resource whose `ResourceDecl::command` is set takes its page from `page::command_page` (the `call.loaded.services.begin_call` and the runtime call are for the other resources), and its failure is `End::Command(failure)`, whose effect is `failed(failure.shown, Next::Backoff, None)`. Everything after the page (`!page.done && page.next_cursor == cursor`, `check_item`, `store_page`, the sweep) is the code already there. Add `reason` to `Effect` and use it in `finish` for command plugins as under Interfaces.

- [ ] **Step 5: Run the new tests, then the whole check**; then commit — `git commit -m "feat(server): the manager lists a command-bound resource by running its command"`.

---

### Task 5: A command plugin on disk, built in only

The daemon finds a command plugin in the built-in plugins folder, checks its manifest where it checks an entry file for the other modes, and refuses an installed one with its reason.

**Files:**
- Modify: `crates/server/src/plugins/discovery.rs` (`check_dir`, `check_entry`'s callers and `recheck`, `load_runtime`; replaces task 1's interim arms)
- Test: `crates/server/tests/command_plugin_discovery.rs` (new; `plugin_discovery.rs` belongs to other plans)

**Interfaces:**
- Consumes: `CommandHost::runtime()` (task 4); `Manifest::parse`'s rules (task 1).
- Produces:
  ```rust
  /// discovery.rs: the reason for an installed plugin whose host is command; logged with its directory.
  const INSTALLED_COMMAND_HOST: &str = "an installed plugin cannot be fulfilled by commands";
  ```
  For a plugin whose host is `command`: `check_dir` refuses `Origin::Installed` with that reason (after the id and host checks, as `INSTALLED_COMMAND_ACTION` is); otherwise it takes no entry: `Discovered::entry_path()` is the canonical path of `plugin.toml` (already checked by `read_manifest`: a regular file, owned by this user or root, writable by nobody else) and its file id is the entry's, so `recheck` finds a manifest replaced between `discover` and `load_runtime` ("the plugin changed on disk since it was discovered"). `load_runtime` of a command plugin is `CommandHost::runtime()` after `recheck`, and refuses an origin that is not built in (`LoadError::Refused`, the same reason).

- [ ] **Step 1: Write the failing tests** (the built-in root and each plugin folder `0755`, the manifest `0644`, set explicitly; the tests call `discover(Some(&builtin), &installed)` and `load_runtime(&found, None)`, so no library is opened and no daemon runs):

  ```rust
  #[tokio::test]
  async fn a_command_plugin_in_the_built_in_folder_is_found_with_no_entry_and_loads() {
      // plugins/efforts/plugin.toml holding the task 4 manifest; found.len() == 1, origin Builtin,
      // entry_path == canonicalized plugin.toml; load_runtime(...).mode() == HostMode::Command.
  }

  #[tokio::test]
  async fn the_manifest_replaced_after_discovery_is_not_loaded() {
      // rename another file over plugin.toml; `matches!(load_runtime(..).await, Err(LoadError::Refused { message }) if message == "the plugin changed on disk since it was discovered")`
      // (`LoadError` has no `PartialEq`: never compare it with `==`).
  }

  #[tokio::test]
  async fn an_installed_plugin_that_declares_a_command_host_is_refused_with_its_reason() {
      // the same directory under `installed`: rejected, reason == "an installed plugin cannot be fulfilled by commands", and nothing found.
  }

  #[tokio::test]
  async fn a_code_plugin_with_a_resource_command_is_refused_whoever_ships_it() {
      // host = "wasm" + entry + [resources.command], built in and installed: both rejected,
      // reason contains "belongs to a plugin whose host is command" (the manifest rule).
  }

  #[tokio::test]
  async fn a_command_plugin_with_an_entry_or_hosts_is_refused() { /* the manifest's two rules, as discovery words them */ }

  #[tokio::test]
  async fn a_manifest_others_can_write_is_not_trusted_and_a_forged_origin_loads_nothing() {
      // mode 0664 on plugin.toml: rejected "plugin.toml is writable by other users";
      // `Discovered::forged_origin_for_test(Origin::Installed)` (feature test-util): load_runtime refuses it.
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test command_plugin_discovery`. Expected: the first fails with "host mode command is not supported yet".

- [ ] **Step 3: Implement** as under Interfaces. One function (`entry_of(dir, manifest, origin)`) picks between `check_entry` and the manifest file for both `check_dir` and `recheck`, so the two cannot disagree.

- [ ] **Step 4: Run the discovery tests (`command_plugin_discovery` and the existing `plugin_discovery`) and the whole check**; then commit — `git commit -m "feat(server): discovery loads a command plugin from the built-in folder and refuses an installed one"`.

---

### Task 6: The program guard covers `work`, and `--work-bin`

A daemon under the test runner never finds a real `work`, and a test points a daemon at its stand-in with a flag, as it does for `claude`, `agy` and `codex`.

**Files:**
- Modify: `crates/server/src/plugins/command_host.rs` (`COMMAND_PLUGIN_PROGRAMS`, `guard_command_plugin_lookup`), `crates/server/src/plugins/mod.rs` (exports), `crates/server/src/plugins/agents.rs` (`default_finder` calls the new guard after the existing one: one line), `crates/server/src/bin/smithagentsd.rs` (`Options::work_bin`, `parse_args`, `USAGE`, `program_finder` and the tests that name them; `GUARD_NOTICE`, its unit test and the assertion of it in `crates/server/tests/daemon_process.rs` are NOT changed: the notice is about the agent programs, and the guard for `work` is silent)
- Test: unit tests in those two files

**Interfaces:**
- Produces:
  ```rust
  /// The commands a built-in command plugin's manifest names, which the program guard keeps a test's
  /// daemon from finding: today `work`. Beside AGENT_PROGRAM_COMMANDS, not in it.
  pub const COMMAND_PLUGIN_PROGRAMS: [&str; 1] = ["work"];
  /// As `guard_program_lookup`, for `COMMAND_PLUGIN_PROGRAMS`: each that no override names is never
  /// looked up when `value`, SMITHAGENTS_NO_PROGRAM_LOOKUP's, is exactly `1`.
  pub fn guard_command_plugin_lookup(finder: CommandFinder, value: Option<&OsStr>) -> CommandFinder;
  ```
  `smithagentsd --work-bin <path>`: `CommandOverride::from_flag("--work-bin", &opts.work_bin, "work")` joins the three in `program_finder`; the default `work` overrides nothing; `USAGE` reads `... [--codex-bin <path>] [--work-bin <path>] [--git-bin <path>] ...`; E1's third plan edits other lines of this file (the harness): keep theirs.

- [ ] **Step 1: Write the failing tests**:

  ```rust
  // command_host.rs
  #[test]
  fn the_guard_keeps_work_from_being_looked_up_unless_a_flag_names_it() {
      let off = |v: Option<&str>| guard_command_plugin_lookup(CommandFinder::new(vec![]), v.map(OsStr::new));
      for v in [None, Some("0"), Some("")] { assert!(off(v).looks_up("work"), "{v:?}"); }
      assert!(!off(Some("1")).looks_up("work"));
      assert!(off(Some("1")).looks_up("gh"), "only work");
      let flagged = CommandFinder::new(vec![]).with_override("work", over("--work-bin", "/bin/stand-in"));
      assert!(guard_command_plugin_lookup(flagged, Some(OsStr::new("1"))).looks_up("work"));
  }

  #[test]
  fn this_test_process_s_default_manager_looks_no_work_up() {
      // (.cargo/config.toml sets the variable for everything cargo runs): ManagerConfig::default().commands
      // never looks `work` up; the other guards' tests in agents.rs still hold.
  }

  // smithagentsd.rs
  // plugins/command_host.rs (a server test over the packed manifests, beside AGENT_PROGRAM_COMMANDS' own)
  #[test]
  fn every_command_a_built_in_command_plugin_declares_is_guarded() {
      // every `[[commands]]` name of every `host = "command"` manifest among the built-in plugins
      // (today `smithagents_plugin_workbrokr::MANIFEST`) is in COMMAND_PLUGIN_PROGRAMS, so a second
      // command plugin cannot run its real tool in a test daemon unguarded.
  }

  #[test]
  fn work_bin_is_read_and_overrides_the_command_work_only() { /* parse(["--work-bin","/opt/work/bin/work"]); a name "work-dev" is OverrideTo::Name; the default overrides nothing; USAGE contains "[--work-bin <path>]" */ }
  #[test]
  fn under_the_guard_a_flag_s_work_is_found_and_no_other_is() { /* program_finder with the variable "1" */ }
  ```
  The existing `Options { .. }` literals in the bin's tests gain `work_bin: PathBuf::from("work")`.

- [ ] **Step 2: Run them and see them fail**, `cargo test -p smithagents-server --bin smithagentsd`; **Step 3: implement**; **Step 4: run, then the whole check**; then commit — `git commit -m "feat(server): --work-bin, and the program guard covers work"`.

---

### Task 7: The workbrokr plugin ships with SmithAgents

The manifest of the workbrokr plugin is in the repository, packed into the built-in plugins folder by `cargo plugins pack` (and so into the app's bundle), and pinned by a test against the example pages that the last section of this plan asks `work plugin sync` to print.

**Files:**
- Create: `plugins/workbrokr/Cargo.toml`, `plugins/workbrokr/plugin.toml`, `plugins/workbrokr/src/lib.rs`, `plugins/workbrokr/tests/manifest.rs`, `plugins/workbrokr/tests/fixtures/effort-page.json`, `plugins/workbrokr/tests/fixtures/lease-page.json`
- Modify: `tools/plugins/src/lib.rs` (`Spec`, `pack_specs`, `PLUGINS`), `tools/plugins/tests/pack.rs`, `Cargo.lock` (the new package)
- The Cargo workspace takes `plugins/*` as members, and a folder there with no `Cargo.toml` makes every cargo command fail, so the manifest lives in a crate that holds nothing else.

**Interfaces:**
- Produces:
  ```rust
  // plugins/workbrokr/src/lib.rs (package smithagents-plugin-workbrokr, lib smithagents_plugin_workbrokr)
  pub const MANIFEST: &str = include_str!("../plugin.toml");
  pub const PLUGIN_ID: &str = "workbrokr";
  pub const COMMAND: &str = "work";
  ```
  `tools/plugins`: a `Spec` whose `host` is `HostMode::Command` builds nothing: no `cargo build`, no entry file, no library; `cargo plugins pack` writes `<out>/workbrokr/plugin.toml` (mode `0644`, its folder not writable by others) from `include_str!("../../../plugins/workbrokr/plugin.toml")` and checks it with `Manifest::parse` as it checks the others; `pack` without `--fixtures` packs `github` and `workbrokr`, in `PLUGINS`' order.
- `plugins/workbrokr/plugin.toml`, exactly (the implementer corrects a line only if `Manifest::parse` refuses it, and keeps its meaning):

  ```toml
  id = "workbrokr"
  name = "workbrokr"
  version = "0.1.0"
  contract = 1
  host = "command"
  icon = "hammer"

  # `work` is workbrokr's command. 0.5.0 is the first release that has `work plugin sync`.
  [[commands]]
  name = "work"
  label = "workbrokr"
  min_version = "0.5.0"
  install = { mise = "npm:@helmsmith/workbrokr@0.5" }

  # An effort is one worktree of one area of a project, from start to retire.
  [[resources]]
  kind = "effort"
  label = "Efforts"
  interval_secs = 60

  [resources.command]
  name = "work"
  args = ["plugin", "sync", "effort", ["--cursor", "{cursor}"]]

  [[resources.fields]]
  key = "project"
  label = "Project"
  type = "text"
  filterable = true

  [[resources.fields]]
  key = "area"
  label = "Area"
  type = "text"
  sortable = true

  [[resources.fields]]
  key = "task"
  label = "Task"
  type = "text"

  [[resources.fields]]
  key = "branch_type"
  label = "Type"
  type = "text"

  [[resources.fields]]
  key = "mode"
  label = "Mode"
  type = "enum"
  filterable = true
  values = [
    { value = "fullstack", label = "Full stack" },
    { value = "frontend", label = "Front end" },
    { value = "backend", label = "Back end" },
  ]

  [[resources.fields]]
  key = "state"
  label = "State"
  type = "enum"
  role = "status"
  values = [
    { value = "starting", label = "Starting", tone = "info", category = "doing" },
    { value = "active", label = "Active", tone = "ok", category = "doing" },
    { value = "parked", label = "Parked", tone = "warn", category = "todo" },
    { value = "finished", label = "Finished", tone = "neutral", category = "done" },
  ]

  [[resources.fields]]
  key = "branch"
  label = "Branch"
  type = "text"
  role = "branch"

  [[resources.fields]]
  key = "worktree"
  label = "Worktree"
  type = "text"
  role = "worktree"

  [[resources.fields]]
  key = "project_root"
  label = "Project folder"
  type = "text"

  [[resources.fields]]
  key = "pull_request"
  label = "Pull request"
  type = "link"

  [[resources.fields]]
  key = "started_at"
  label = "Started"
  type = "datetime"
  role = "created_at"
  sortable = true

  # A lease is a slot, a Storybook instance or a shared area an effort holds, with the ports and
  # the services it started, until it expires or the effort finishes.
  [[resources]]
  kind = "lease"
  label = "Leases"
  interval_secs = 60

  [resources.command]
  name = "work"
  args = ["plugin", "sync", "lease", ["--cursor", "{cursor}"]]

  [[resources.fields]]
  key = "effort"
  label = "Effort"
  type = "ref"
  to = "effort"
  parent = true

  [[resources.fields]]
  key = "kind"
  label = "Kind"
  type = "enum"
  values = [
    { value = "slot", label = "Slot" },
    { value = "storybook", label = "Storybook" },
    { value = "commons", label = "Shared area" },
  ]

  [[resources.fields]]
  key = "value"
  label = "Value"
  type = "text"

  [[resources.fields]]
  key = "ports"
  label = "Ports"
  type = "tags"

  [[resources.fields]]
  key = "services"
  label = "Services"
  type = "tags"

  [[resources.fields]]
  key = "expires_at"
  label = "Expires"
  type = "datetime"
  sortable = true

  [[resources.fields]]
  key = "touched_at"
  label = "Last used"
  type = "datetime"

  [[tools]]
  id = "work"
  label = "Work"
  icon = "hammer"
  view = "efforts"

  [[views]]
  id = "efforts"
  resource = "effort"
  columns = ["title", "state", "mode", "project", "branch", "updated_at"]
  filters = ["state", "project", "mode"]
  children = { resource = "lease", columns = ["title", "ports", "services", "expires_at"] }

  # Both local: the daemon runs `work` in the effort's project folder. 2 is workbrokr's "refused".
  [[actions]]
  id = "finish"
  label = "Finish"
  effect = "local"
  applies_to = { resource = "effort", scope = "row" }

  [actions.command]
  name = "work"
  args = ["finish", "--area", "{row.area}", ["--task", "{row.task}"], "--json"]
  cwd = "{row.project_root}"
  timeout_secs = 600
  refused_exit = [2]
  output = "json"

  [[actions]]
  id = "retire"
  label = "Retire"
  effect = "local"
  applies_to = { resource = "effort", scope = "row" }

  [actions.command]
  name = "work"
  args = ["retire", "--area", "{row.area}", ["--task", "{row.task}"], "--json"]
  cwd = "{row.project_root}"
  timeout_secs = 600
  refused_exit = [2]
  output = "json"
  ```
- The two fixture files are, byte for byte, the example pages of the last section.

- [ ] **Step 1: Write the failing tests.** In `plugins/workbrokr/tests/manifest.rs`:

  ```rust
  #[test]
  fn the_manifest_parses_as_a_built_in_command_plugin_with_one_tool() {
      let m = Manifest::parse(MANIFEST).unwrap();
      assert_eq!((m.id.as_ref(), m.host, m.entry.as_deref()), (PLUGIN_ID, HostMode::Command, None));
      assert!(m.hosts.is_empty() && m.secrets.is_empty() && m.settings.is_empty());
      assert_eq!(m.commands[0].name, COMMAND);
      assert_eq!(m.commands[0].min_version, Some(smithagents_plugin_protocol::semver::Version::new(0, 5, 0)));
      assert_eq!(m.tools.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["work"]);
      assert_eq!(m.views[0].children.as_ref().unwrap().resource, "lease");
      assert_eq!(m.resource("lease").unwrap().parent_field().unwrap().to.as_deref(), Some("effort"));
      let effort = m.resource("effort").unwrap();
      assert!(effort.role_field(Role::Branch).is_some() && effort.role_field(Role::Worktree).is_some());
      assert!(m.notes.is_empty(), "{:?}", m.notes);   // every role, shape and category is one the host knows
  }

  #[test]
  fn each_resource_is_listed_by_work_plugin_sync_with_the_cursor_in_a_group() {
      let m = Manifest::parse(MANIFEST).unwrap();
      for kind in ["effort", "lease"] {
          let c = m.resource(kind).unwrap().command.as_ref().unwrap();
          assert_eq!(c.args_for(None, "{}").unwrap(), ["plugin", "sync", kind]);
          assert_eq!(c.args_for(Some("c9"), "{}").unwrap(), ["plugin", "sync", kind, "--cursor", "c9"]);
          assert_eq!(c.timeout_secs, 60);
      }
  }

  #[test]
  fn the_example_pages_are_pages_and_their_records_fit_the_declared_fields() {
      let m = Manifest::parse(MANIFEST).unwrap();
      for (kind, json) in [("effort", include_str!("fixtures/effort-page.json")), ("lease", include_str!("fixtures/lease-page.json"))] {
          let page = SyncPage::from_command_output(json.as_bytes()).unwrap();
          assert!(page.done && page.snapshot_complete && page.next_cursor.is_none());
          for item in &page.upserts { m.resource(kind).unwrap().check_item(item).unwrap(); }
      }
  }

  #[test]
  fn finish_and_retire_are_local_command_lines_in_the_effort_s_project_folder() {
      // ActionCommand::args_for with a made-up effort: ["finish","--area","checkout","--task","t-12","--json"];
      // with no task the group is left out; cwd_for == Some("/path/to/alpha"); a record with no project_root
      // is refused (NoValue), never run in the daemon's home; refused_exit == [2]; effect == Local for both.
  }
  ```
  In `tools/plugins/tests/pack.rs`, `the_fixtures_are_packed_with_valid_manifests` (about line 72) expects `[fixtures..., "github", "workbrokr"]`, `without_fixtures_only_the_real_plugins_are_packed` (about line 218) expects `["github", "workbrokr"]`, and a new `workbrokr_is_packed_with_its_manifest_and_nothing_else` finds, in `<out>/workbrokr/`, exactly `plugin.toml`, equal to the source file's text, mode `0644`, parsed with `HostMode::Command` and no `entry`, its folder not writable by others.

- [ ] **Step 2: Run and see them fail** — `cargo test -p smithagents-plugin-workbrokr` (no such package yet), then after the crate exists, with an empty manifest, the first test.

- [ ] **Step 3: Write the crate and the manifest; teach the packer** that a `Command` spec has nothing to build (its `package` and `lib` are empty strings, the `packages(host)` filters already leave it out of both builds, and the loop that reads the built artifact, writes the entry file and checks `parsed.entry` is skipped for it).

- [ ] **Step 4: Run `cargo test -p smithagents-plugin-workbrokr -p smithagents-plugins-tool`, then the whole check**; then commit — `git add plugins/workbrokr tools/plugins Cargo.lock && git commit -m "feat(plugins): the workbrokr plugin: efforts and their leases, listed by work plugin sync"`.

---

### Task 8: A real daemon, end to end

The daemon binary, started with the packed manifest and a stand-in `work`, lists the Work tool's records, and a missing `work` reads `needs_setup`.

**Files:**
- Create: `crates/server/tests/command_plugin_e2e.rs`, `crates/server/tests/common/copied_daemon.rs` (written as `plugin_e2e.rs`'s `Daemon` is; that file is not edited, a later cleanup may make them one)
- Modify: `crates/server/Cargo.toml` (`[dev-dependencies]`: `smithagents-plugin-workbrokr = { path = "../../plugins/workbrokr" }`, as the GitHub plugin is), nothing in `common/mod.rs` (the two helper modules are declared with `#[path = "common/…"] mod …;` in this test file)

**Interfaces:**
- Consumes: `smithagents_plugin_workbrokr::{MANIFEST, PLUGIN_ID}`; the fixtures of task 7 (`include_str!` of `plugins/workbrokr/tests/fixtures/*.json`); `StandIn`-style script writing (`tests/common/work_standin.rs`, task 4, with its `pages/` folder written from those fixtures); `Client::{plugin, plugin_items, sync_plugin_resource, events}`; `common::logs` is the test binary's, so the daemon's own log is read from its home (`<home>/run/daemon.log`).
- Produces: a helper `CopiedDaemon::start(plugin_manifests: &[(&str, &str)], work: Option<&Path>) -> CopiedDaemon` (copies `CARGO_BIN_EXE_smithagentsd` to a temporary folder with a `plugins` folder beside it, each plugin's folder `0755` and its `plugin.toml` `0644`; starts it with `--claude-bin`, `--agy-bin`, `--codex-bin` all naming files that do not exist and `--work-bin` naming the stand-in; stops it on drop; fails the test on drop if the log says the daemon looked an agent program up or began to install mise, as `plugin_e2e.rs` does).

- [ ] **Step 1: Write the failing test**:

  ```rust
  #[tokio::test]
  async fn a_real_daemon_lists_the_work_tool_s_records_through_a_stand_in_work() {
      let work = StandIn::with_pages(&[
          ("effort", include_str!("../../../plugins/workbrokr/tests/fixtures/effort-page.json")),
          ("lease", include_str!("../../../plugins/workbrokr/tests/fixtures/lease-page.json")),
      ]);
      let d = CopiedDaemon::start(&[(PLUGIN_ID, MANIFEST)], Some(&work.command_path())).await;
      let mut events = d.client.events(Some(0)).await.unwrap();
      // wait for the two listings by their events, with the test's patience, never a sleep
      wait_for_resource_synced(&mut events, "workbrokr", "effort").await;
      wait_for_resource_synced(&mut events, "workbrokr", "lease").await;
      let status = d.client.plugin("workbrokr").await.unwrap();
      assert_eq!(status.state, PluginState::Ready);
      assert_eq!(status.host, "command");
      assert_eq!(status.tools.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["Work"]);
      assert_eq!(status.actions.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["finish", "retire"]);
      let efforts = d.client.plugin_items("workbrokr", "effort", &PluginItemsParams::default()).await.unwrap();
      assert_eq!(efforts.items[0].id, "eff-7f3a");
      assert_eq!(efforts.items[0].fields["state"], "active");
      let leases = d.client.plugin_items("workbrokr", "lease",
          &PluginItemsParams { parent: Some("eff-7f3a".into()), ..Default::default() }).await.unwrap();
      assert_eq!(leases.items.len(), 1);
      // The daemon's log holds no record text and no page.
      let log = d.log();
      for text in ["eff-7f3a", "lease-1b2c", "checkout", "/path/to/alpha", "plugin sync"] {
          assert!(!log.contains(text), "{text}");
      }
  }

  #[tokio::test]
  async fn with_no_work_the_plugin_reads_needs_setup_and_the_daemon_runs_nothing_else() {
      // `--work-bin` names a file that does not exist: the first sync finds no command; the plugin's state is
      // NeedsSetup naming `work` (the install hint `mise = "npm:@helmsmith/workbrokr@0.5"` is in the command), seen
      // by waiting for the plugin_updated event; the packed manifest's own `min_version` check ran, so a stand-in
      // that prints `work 0.4.1` also reads NeedsSetup ("older than the required version 0.5.0").
  }
  ```

- [ ] **Step 2: Run it and see it fail to compile** — `cargo test -p smithagents-server --test command_plugin_e2e 2>&1 | head -20`.

- [ ] **Step 3: Write the helper and the stand-in's page files**; no production code changes in this task unless the test shows a defect, which is then fixed where it is (and named in the commit).

- [ ] **Step 4: Run the test, then the whole check**; then commit — `git commit -m "test(server): a real daemon lists the workbrokr plugin's records through a stand-in work"`.

---

### Task 9: The guide

`docs/plugins.md` says what a command plugin is, who may write one, what the daemon runs and reads, and what a command must print.

**Files:**
- Modify: `docs/plugins.md` (the contents line; the host modes table and "Where plugins live"; the discovery bullets; a new `## Command plugins` section after "Commands"; "Packing plugins"; "Limits"; "Not built yet"; the `host` comment in "The manifest")
- Test: the two vocabulary tests that read the guides, and any test that reads a limit from it, run in the whole check; no new test

**Interfaces:** none.

- [ ] **Step 1: Write the section `## Command plugins`**, saying, in this order and in the guide's voice: what it is (a plugin with no code that lists records through a built-in plugin's command; `host = "command"`; built-in only: an installed plugin that declares one is refused with "an installed plugin cannot be fulfilled by commands", and a code plugin may not carry `[resources.command]`); a manifest example (the `efforts` manifest of task 4, short); the binding's keys and `{cursor}` and `{settings}` (whole arguments; a group is left out without a cursor; the refusals of a value that begins with `-` or holds a NUL or a line break; the checks at load, with their sentences); what the daemon runs (the declared command only, found as every command is, from `/`, secrets as variables only, stdin closed, stderr discarded and never logged, a time limit per page of `timeout_secs`, at most 5 MiB of standard output, more is refused and the command's group is killed); **the page a command prints** (the five members, `next_cursor` optional, no other member; the item's shape is the contract's; every check a sync has, a page refused as a whole; exit status 0 only; a cursor that begins with `-` or holds a line break is refused as it arrives; the command must accept any cursor it ever printed and treat one it does not know as none); the states (a command missing or older than `min_version`: `needs_setup`; any other failure: the resource's `last_error` and a retry with a back-off); what the log holds (the plugin, the resource, a fixed reason; never a record, an output, an argument or a secret); and a short paragraph on the workbrokr plugin (its tool, its resources, its two actions, that it lists nothing until workbrokr 0.5.0 or later, which has `work plugin sync`, is installed, and that its Install asks for `@0.5` and so fails until 0.5.0 is published; how to start a test daemon with `--work-bin`). Name both refusals of an installed plugin once, so a reader is not surprised: discovery rejects the directory ("an installed plugin cannot be fulfilled by commands"), and a plugin handed to the manager another way is listed `load_failed` ("an installed plugin's commands are not run").
- [ ] **Step 2: Edit the other places.** Host modes table: a `command` row ("A plugin with no code: its resources are listed by commands. | Built-in plugins only, from the built-in folder."). Where plugins live: built-in includes `workbrokr`. Discovery bullets: an installed plugin may not use host `command`; a command plugin has no entry file, and its `plugin.toml` is checked where an entry is for the others. "The manifest": `host = "dylib"  # "dylib", "wasm" or "command"` and the sentence that only `dylib` and `wasm` plugins have an entry file. Packing: `github` and `workbrokr`; a command plugin's pack copies its manifest and builds nothing. Limits: rows for a command's page (5 MiB), a resource command's `timeout_secs` (1 to 300, 60 when left out) and arguments (64; 1 to 512 characters); and say plainly that `timeout_secs` is per page and a run reads at most 20 pages, so one command plugin's sync can hold one of the manager's four slots that long (no cap on the whole run). Not built yet: delete the command-bound resources bullet and add "`work plugin sync` itself, which is a change in workbrokr's own repository"; leave every other bullet as it is (another plan edits the app's side of actions there).
- [ ] **Step 3: Check the guide's words**: no "Space", a Workspace never "runs on" a machine, no "singularity", no home-directory path, no personal name; the whole check's vocabulary tests pass.
- [ ] **Step 4: Run the whole check**; then commit — `git commit -m "docs: the guide's command plugins"`.

---

## What `work plugin sync` must print

This section is for the owner, to have the subcommand built in workbrokr's own repository. It changes nothing in SmithAgents; the daemon in this plan needs exactly this and no more. workbrokr links nothing of SmithAgents and runs the same without it.

**Invocation.** The daemon runs `work plugin sync <resource> [--cursor <cursor>]`, with `<resource>` one of `effort` and `lease`, from the folder `/` (never a project folder: the registry is the machine's), with stdin closed and none of SmithAgents' variables in its environment. It must read the same registry every other `work` verb reads and list every effort and lease the registry holds, from any directory. It reads and changes nothing else: no lock held beyond a read, nothing started or stopped, nothing written. An unknown `<resource>` exits 1.

**Version.** `work --version` prints a first line that holds the release's semantic version (`0.5.0`). The manifest's `min_version` is `0.5.0`: the first release that has this subcommand. (SmithAgents runs `work --version` to decide whether the plugin reads `needs_setup`; an older release answers `unknown subcommand` to the sync, so it is also refused there.)

**Output.** Standard output holds one JSON document and nothing else (diagnostics go to standard error, which the daemon discards), UTF-8, at most 5 MiB. Its members are exactly `upserts`, `deletes`, `done`, `snapshot_complete` and, optionally, `next_cursor`:

| Member | Type | Meaning |
| --- | --- | --- |
| `upserts` | array of at most 500 items | The records on this page, in the shape below |
| `deletes` | array of ids | Ids no longer present; `[]` for a listing that prints the whole truth |
| `done` | bool | This is the last page of the listing |
| `snapshot_complete` | bool | With `done`: this listing was every record, so SmithAgents removes the ones no page of it returned. Print `true` on the last page of a listing that printed every record |
| `next_cursor` | string or `null`, at most 4 KiB | Given back as `--cursor` on the next call. On a page that is not `done` it must differ from the cursor it was given (a page that makes no progress fails the run). On the last page print `null` |

Paging: sort by id; a page holds at most 500 records and stays under 5 MiB; the cursor is the last id printed (or any opaque text). A `--cursor` the release does not recognise is treated as none: print the first page. A cursor must not be empty, begin with `-`, or hold a NUL or a line break (SmithAgents refuses such a page whole).

**An item**, for both resources: `id` (the registry's id, 1 to 4096 bytes), `title` (at most 512 characters), `url` (an absolute `http` or `https` address, or `null`), `updated_at` (RFC 3339, or `null`), `version` (any string that changes when the record does, or `null`) and `fields` (a JSON object of at most 64 KiB). A key of `fields` that is absent or `null` means no value. `fields` itself is always an object (`{}` for none): an item without a `fields` member, or with `"fields": null`, refuses the whole page.

**An effort** (`effort`): `id` is the effort's id; `title` is the area, then ` (<task>)` when it has a task; `url` is its pull request's address when `work pr` made one, else `null`; `updated_at` is its last activity; `version` is `<state>:<last activity>`. `fields`:

| Key | Type | Value |
| --- | --- | --- |
| `project` | text | the project's name |
| `area` | text | the area |
| `task` | text | the task slug; leave out when none |
| `branch_type` | text | the branch type (`feature`, `chore`, `fix` or the project's own) |
| `mode` | one of `fullstack`, `frontend`, `backend` | the effort's mode |
| `state` | one of `starting`, `active`, `parked`, `finished` | the effort's state |
| `branch` | text | its branch |
| `worktree` | text | the worktree's absolute path |
| `project_root` | text | the project's folder, absolute (what `finish` and `retire` run in) |
| `pull_request` | text, an absolute `http` or `https` address | leave out when none |
| `started_at` | RFC 3339 | when it started |

**A lease** (`lease`): `id` is the lease's id; `title` is `<kind> <value>`; `url` is `null`; `updated_at` is when it was last touched; `version` is its expiry. `fields`:

| Key | Type | Value |
| --- | --- | --- |
| `effort` | text | the id of the effort that holds it (an `effort` record's `id`) |
| `kind` | one of `slot`, `storybook`, `commons` | the lease's kind |
| `value` | text | the slot number, the Storybook instance id or the shared area's name, as text |
| `ports` | array of text | `<service>=<port>`, one per port; `[]` for none |
| `services` | array of text | the names of the services the lease started (those with a recorded process); `[]` for none |
| `expires_at` | RFC 3339 | when it expires |
| `touched_at` | RFC 3339 | when it was last touched |

A value of a `mode`, `state` or `kind` this list does not hold is kept and shown as its own text; a value of the wrong type refuses the whole page.

**Exit status.** `0` when it printed a page; anything else (`1` for an error, `2` for a refusal) is a failed run: SmithAgents shows `the command failed (exit status N)`, keeps its cursor and tries again with a back-off. It reads no reason from standard error.

**Examples** (`plugins/workbrokr/tests/fixtures/effort-page.json` and `lease-page.json`, which this plan's test checks against the manifest; the values are made up):

```json
{"upserts":[{"id":"eff-7f3a","title":"checkout (t-12)","url":"https://example.com/octo/alpha/pull/12","updated_at":"2026-12-01T10:30:00Z","version":"active:2026-12-01T10:30:00Z","fields":{"project":"alpha","area":"checkout","task":"t-12","branch_type":"feature","mode":"fullstack","state":"active","branch":"feature/checkout","worktree":"/path/to/alpha/.claude/worktrees/checkout","project_root":"/path/to/alpha","pull_request":"https://example.com/octo/alpha/pull/12","started_at":"2026-12-01T08:00:00Z"}}],"deletes":[],"next_cursor":null,"done":true,"snapshot_complete":true}
```

```json
{"upserts":[{"id":"lease-1b2c","title":"slot 3","url":null,"updated_at":"2026-12-01T10:30:00Z","version":"2026-12-01T22:30:00Z","fields":{"effort":"eff-7f3a","kind":"slot","value":"3","ports":["frontend=3003","backend=8446"],"services":["frontend","backend"],"expires_at":"2026-12-01T22:30:00Z","touched_at":"2026-12-01T10:30:00Z"}}],"deletes":[],"next_cursor":null,"done":true,"snapshot_complete":true}
```

**Not asked of the subcommand:** the actions. `finish` and `retire` are the existing verbs (`work finish --area <area> [--task <task>] --json`, `work retire --area <area> [--task <task>] --json`, run in the effort's `project_root`, exit 2 when refused and `{ code, message, details }` on standard output with `--json`), as the design describes them. `work reap` and `work promote` are not in the manifest yet.

## Open for the owner

These are the points where this plan's reading may differ from the owner's; each is a manifest or a one-rule change.

1. The plugin starts **enabled**, as every built-in does, so a person without workbrokr sees the Work tool marked `needs_setup` with the install hint, until `work` 0.5.0 or later (the first with `work plugin sync`; workbrokr is at 0.4.1) is installed. The hint asks mise for `npm:@helmsmith/workbrokr@0.5` (the install route takes a version in a spec: `is_valid_spec` allows `@` and digits), so Install never installs a release that would still read "older than the required version 0.5.0"; until 0.5.0 is published it fails with mise's own sentence.
2. The install hint names the package `@helmsmith/workbrokr`, as the design's section 5 does, in a public repository; and `retire`, workbrokr's one destructive verb, is declared as a local action that, in the app, asks one question before it runs.
3. `parked` efforts are in the status category `todo`; workbrokr's own registry may mean otherwise.
4. A record that fails its declared field's check refuses the whole page (decision 2 above), as it does for every plugin today.
