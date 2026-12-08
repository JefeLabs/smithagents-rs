# Generic Host Pieces in the Daemon Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-08.** Written against `main` at `d1c1a1e` (`PROTOCOL` 15; sandboxes plan 1, isolation providers and the record, merged as `424d6a4`; state migrations up to `0019`). Built, reviewed whole and fixed (`22222a8`). Built on the branch `feat/hosts-through-plugins`, in the worktree `.worktrees/hosts-github-actions`. "A3 plan 2a" of the hosts design: the generic host pieces in the daemon, its client and the wire. Eight tasks. No migration. Plans 2a, 2b, 3 and 4 are built on one branch and merge into `main` together (decision 170, W6); this plan does not merge alone. `PROTOCOL` is raised once on that branch, by this plan (Task 3), to 16; its number is set at the merge (`main` plus one then). No real run is this plan's; none gates a task's build; R-H1 and R-H3 gate the joint merge, each with the owner's word first. Pre-flighted four times (BLOCKS 0 each; WRONG 4, 1, 1, 0; SMALL 10, 4, 5, 0); the coordinator's rulings on them and on the planner's Decisions 3, 8 to 11 and 17 to 20 are applied (decisions 206 and 208).

**Goal:** The daemon knows what a git host is without naming one: a plugin declares `[provides.host]` (the hosts it serves, the secret git is given, the action that opens a pull request, a compare page); the manifest's checks refuse a malformed one with a fixed sentence; the vocabulary gains the role `clone_url`; which plugin holds each host is decided once at start, built-in before installed, and a later claimant is told why in `not_honoured`; a plugin's status and its secret's status say which hosts git is given the secret for; `GET /v1/repos/hosts` says, per repository with source control, its identity and which plugin serves it and in what state; and `GET` and `POST /v1/agents/{id}/pull-request` draft and start an agent's pull request as a D3 run of the holding plugin's bound action, refused in the design's order with its sentences. A test plugin for `git.example.com` answers every test.

**Architecture:** The contract gains a declaration only, in a new module `crates/plugin-protocol/src/hosts.rs` (`HostRole`, `HostGit`, `PullRequestBinding`, the checks, `Manifest::pull_request_binding`), joined to `Provides` by one member, with six `ManifestError` variants in `manifest.rs`. The role `clone_url` joins D6's vocabulary (`vocabulary.rs`). The daemon decides who holds a host in a new `crates/server/src/plugins/hosts.rs` (`decide`, `HostClaims`, `HostHolder`), called in `PluginManager::launch` beside `agents::honour` and `isolation::honour`; the status gains the category `host` and `git_hosts`, the secrets service asks the manager's view for a secret's `git_hosts`. The wire types are core's, in a new module `crates/core/src/hosts.rs` (`RepoHost`, `RepoHostState`, `PullRequestDraft`, `ClosesIssue`, `OpenPullRequest`, the limits). The resolution and the pull request checks are free functions in a new service module `crates/server/src/hosts.rs` over `&Store`, `&PluginManager` and the sign-in rows (`host_of`, `repo_hosts`, `check_pull_request`, `start_request`), with `HostCode` and `HostRefusal` as `ServiceError::Host`; `repo_identity.rs` gains the one bounded read they share with D6 (`read_identity`). The three routes' handlers are a new `crates/server/src/api/hosts.rs`; the client's calls a new `crates/client/src/api/hosts.rs`. Nothing is stored.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite, serde, serde_json, schemars (core's `schema` feature), tracing, futures; `tools/contractgen` for the generated wire files. No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md`. Read, before any task: "Corrections from plan 1 (2026-12-06)" and "Corrections from fix-list 28 (2026-12-07)" first, then "The rule: a provider's work lives in its plugin", "The host role (H1)" with "Which plugin holds a host", "The role `clone_url` (H2)", "A repository's host (H3)", "From a pushed branch to a pull request (H4)", "Where this part meets A2, B3 and D6", "What the daemon logs", "Every sentence the daemon writes (new)", "How it is tested", "Compatibility", "Suggested split into plans" items 2a, 2b, 3 and 4, "Real runs this part needs". The rulings: `.superpowers/roadmap/drafts/a3-rulings.md` (W3, W5, W6, S3 to S6, S10, S11) and decisions 168 and 170 in `.superpowers/roadmap/decisions.md`. Plan 1 (`docs/superpowers/plans/2026-12-06-github-pull-requests-and-issues.md`) is built and merged; its Decisions hold over the design's text. Every rule below comes from the design unless "Decisions made while planning" says otherwise.

## Global Constraints

**Carried from the brief, word for word**

- A provider's work lives in its plugin (decision 170): this plan touches nothing under `plugins/`; the daemon's new files name no provider (a test checks it, as the design says).
- Tests run no real program, network, `gh`, `git` against a real host, or app; a host is answered by a test plugin for `git.example.com`; nothing captures the screen or opens a native dialog.
- The daemon's log never holds a token, a URL with user info, a path, or text a person typed.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names (the design's placeholders: `octo/alpha`, `git.example.com`).
- Every item lands in the task that first uses it (clippy denies `dead_code`); the six counted lints never rise.
- Comments and guides name no decision, plan, task, branch, R-number or fix-list item.
- Words: a Workspace (never "Space") groups runtimes; never write that a Workspace runs somewhere.

**Carried from `rules.md` and decisions**

- Never push, merge, run `gh`, or install anything (no `brew`, no global `rustup update`); never stop a process the builder did not start. Builders never load the machine on purpose.
- Local git is allowed in tests only on repositories the test makes in its own temporary folder, with a made-up `origin` that is never fetched from (as `crates/server/tests/record_links.rs` and `repo_identity.rs`' tests do); `mkfifo` makes the one read that never ends (Task 5).
- Words: `crates/server/tests/vocabulary.rs` fails on "Workspace" in any case anywhere in `crates/server/src` and `crates/core/src` (comments too). The daemon says "this runtime", "the daemon", "plugin", "host". The program is "SmithAgents" in sentences.
- `unsafe` stays forbidden.
- Lints. The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) on all new code, tests included; the branch never raises the count `main` has when the branch is cut (2936 at `cbcb2b2`; the coordinator gives the number after sandboxes plan 1). So: no `unwrap`/`expect` outside `#[test]` functions and `#[cfg(test)]` modules (a helper in a `tests/` file uses `unwrap_or_else(|e| panic!("…: {e}"))`; a poisoned lock is taken with `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning a `Result` has a `# Errors` section; no function over about 100 lines after `rustfmt` (split a test into named helpers before it grows past it; `collect_unknown_fields` gains one line, its new arm is a helper of its own); no `as` cast that can wrap. A closure counts as a function for `cognitive_complexity`: count the crate's warnings before the first edit and after the last, and report both.
- Every item lands in the task whose code or tests first use it (clippy denies `dead_code` on every target): a private struct's field no code of its own task reads fails that task's check, so `HostHolder` gains `pull_request` in Task 5, not Task 3, and the test plugin's `plan_action` lands in Task 7 and its `complete_action` in Task 8. `crates/server/tests/common/mod.rs` holds `#![allow(dead_code)]`, but its helpers still land in the task whose tests first call them.
- **Every test plugin manager's finder** is `CommandFinder::new(vec![<the test's own empty folder>])`, never `CommandFinder::default()`. The test plugin declares no `[[commands]]`, so no manager looks a program up for it.
- No test sets a variable of its own process (`std::env::set_var`) or clears its own environment.
- Every cargo command under `nice -n 10`, in the foreground, with the longest timeout (600000 ms), never in the background.

**Beside sandboxes plan 1 on `main`** (its whole-branch review, `.superpowers/roadmap/sandboxes-later-plans.md`, "For A3 plans 2a to 4")

- `PROTOCOL` is 15 on `main` (sandboxes plan 1 merged as `424d6a4`); this plan's raise is 16, with its own history line after 15's, and is renumbered at the joint merge if `main` has moved (the three generated files regenerated then).
- `wire_types!` already holds plan 1's 15 names in name order: this plan's five go in name order among them, never at the end.
- `[provides.isolation]` is a category of `Provides` and of `provides()` in `crates/server/src/plugins/manager/status.rs`; `host` goes after it (Decision 2), and every snapshot of the list changes with it (`plugin_e2e.rs`' GitHub assertion is loosened in Task 3).
- The isolation providers' refusal of installed plugins (`discovery.rs`' `check_dir` and the manager's start filter) and their adapter list (`ManagerConfig::isolation_adapters`) are not touched: the host role is neither (Decision 1).
- Every `Agent { .. }` literal carries `sandbox: None` (and `delivery: None`); this plan adds no member to `Agent`, and its new literal (`common/hosts.rs`' `agent_on`, Task 6) carries both.
- No migration. Were one needed, it would number from `0020` (`0019` is plan 1's).
- This plan matches on no `TurnPlace` (three arms since plan 1) and asks no agent whether it uses this machine's sign-in; plan 2b's clone credential reads `Agent::works_on_host()`, never `!is_container` (For later plans).
- `crates/smithagentsd/src/main.rs` is not changed: the decision of who holds a host is made in `PluginManager::launch`, and nothing new is wired beside the sandbox service.

**The wire**

- `PROTOCOL` (`crates/core/src/lib.rs`) is raised **once**, in Task 3, to **the number on `main` plus one (16: `main` is 15), which the coordinator sets again at the merge**; its history line, begun in Task 3 and extended (never raised again) by Tasks 4, 5 and 6, reads at the end of this plan: `16: hosts through plugins: the role clone_url; a plugin's category host and git_hosts in its status; git_hosts in a secret's status; a repository's host (GET /v1/repos/hosts); an agent's pull request, drafted and started (GET and POST /v1/agents/{id}/pull-request).` Plan 2b extends the same line (the design: one raise for plans 2a to 4).
- A task that changes the wire (Tasks 3, 4, 5, 6, 7) adds each new type's name to the `wire_types!` list in `tools/contractgen/src/lib.rs`, in name order, one name a line, each name once: `ClosesIssue`, `OpenPullRequest`, `PullRequestDraft`, `RepoHost`, `RepoHostState` (the design's five); runs `nice -n 10 cargo run -q -p contractgen -- generate`; sees `nice -n 10 cargo run -q -p contractgen -- check` exit 0; and commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) with the task. `WIRE_SCHEMA_HASH` follows from `crates/core/build.rs`. Never edit a generated file by hand; never run `node`.
- Every new wire type derives `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]`. A new member of an existing type is `#[serde(default)]`, so an older daemon's answer reads, and always serializes (no `skip_serializing_if`), as every other member of `PluginStatus` and `SecretStatus` does: so the JSON pinned in tests gains it (Tasks 3 and 4 name each pin). Of the new types only `OpenPullRequest` is `#[serde(deny_unknown_fields)]` (the design: "a member it does not know is refused", as `StartRunsRequest` is); the answers are not.

**Names, limits and texts (from the design, exactly)**

- The manifest's table, every key shown (GitHub's values are plan 3's; the tests use `git.example.com`):
  ```toml
  [provides.host]
  hosts = ["git.example.com"]
  git = { secret = "token", user = "x-access-token" }
  pull_request = "open"
  compare = "https://git.example.com/{path}/compare/{base}...{head}?expand=1"
  ```
- `hosts`: 1 to 8 host names, lower case, each 1 to 253 characters of `a-z`, `0-9`, `.` and `-`, holding a `.`, not starting or ending with `.` or `-`, no port, each once. `git.user`: 1 to 128 characters with no character `text::hidden` names (control characters among them), no white space and no `:`; `git.secret`: one of the manifest's `[[secrets]]` keys. `pull_request`: an `[[actions]]` id whose action is `effect = "remote"`, `applies_to = { resource = <exactly one resource, of shape repository>, scope = "row" }`, with inputs `head`, `base`, `title` (each `text`, required), `body` (`text`, `multiline = true`, declared, not required), optionally `draft` (`bool`, not required) and `closes` (`text`, not required, `options_from` a resource of shape `ticket`), and no other required input. `compare`: starts `https://<one of hosts>/`, at most 512 characters, no character `text::hidden` names and no white space, each of `{path}`, `{base}`, `{head}` at most once, no other `{` or `}`; a query is allowed. (The two rules' sentences below name the hidden and white-space characters they now refuse; the design's do not: Decision 19.)
- `ManifestError` variants and their `rule()` (each its `Display` too):
  - `HostBadHosts`: `[provides.host] hosts must hold 1 to 8 host names such as git.example.com, in lower case, each once`
  - `HostUnknownSecret`: `[provides.host] git names a secret the plugin does not declare`
  - `HostBadGitUser`: `[provides.host] git user must be 1 to 128 characters with no control, hidden or white-space character and no colon`
  - `HostUnknownAction`: `[provides.host] pull_request names an action the plugin does not declare`
  - `HostBadPullRequestAction`: `[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (multiline text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input`
  - `HostBadCompare`: `[provides.host] compare must be an https address on one of its hosts, at most 512 characters, with no control, hidden or white-space character, with {path}, {base} and {head} each at most once and no other braces`
- The role: `clone_url`, "An address `git clone` takes over HTTPS for this repository", on a `text` field, optional on the shape `repository` (its needed roles unchanged).
- `not_honoured`'s sentence: `<host> is held by <name>, which declared it first; this plugin's [provides.host] is not honoured for it.`
- `RepoHost` states and messages (`ready` has none): `plugin_off`: `<plugin> serves <host> and is turned off. Turn on <plugin> to open pull requests and clone with its sign-in.`; `unavailable`: `<plugin> cannot run now: <its status's sentence>`; `no_plugin`: `No plugin serves <host>.`; `no_remote`: `This repository has no remote named origin on a host.`, or, for an `origin` holding a character `text::hidden` names, `This repository's remote named origin holds a character that is not shown, such as a zero-width space, so its host cannot be read. Set origin to its plain address, then try again.` (Decision 20); `unreadable`: `This repository's remote could not be read in time.`
- The refusals (each 409 but `agent_not_found`'s 404 and `invalid_pull_request`'s 400):
  - `no_branch`: `This agent works in its folder, with no branch, so there is nothing to open a pull request from.`
  - `idea_pull_request`: `This agent prepared an idea. Open its pull request from its intent, with Open pull request, which pushes the idea's branch.`
  - `no_remote`, `remote_unreadable`, `no_host_plugin`, `host_plugin_off`, `host_unavailable`: the `RepoHost` message of `no_remote`, `unreadable`, `no_plugin`, `plugin_off`, `unavailable`.
  - `host_opens_no_pull_requests`: `<plugin> serves <host> but opens no pull requests.`
  - `host_signed_out`: `<plugin> is not signed in on this runtime: <the row's message>`
  - `repository_not_listed`: `<identity> is not among the repositories <plugin> lists on this runtime. Check <plugin>'s settings, then try again.`
  - `pull_request_waiting`: `A pull request for <identity> is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again.`
  - `invalid_pull_request` (400), two sentences: `A pull request needs a title of 1 to 256 characters on one line, a description of at most 64 KiB and a branch to merge into.` and `The title or the description holds a character that is not shown, such as a joiner or a variation selector in an emoji, so the request could not be shown as it would be sent. Remove it, then try again.`
- The draft: `head` the agent's branch; `base` the intent's `base_branch`, else the repository's default branch; `title` the intent's title, else `Changes from <head>`, through `text::line` at 256; `body` the intent's accepted criteria as `## Acceptance criteria`, a blank line and one `- <criterion>` line each, through `text::keep_lines`, empty when none, cut at the end of a line to fit 60 KiB (61,440 bytes); `draft` false; `closes` as Task 6 says, its title through `text::line` at 200.
- `POST` body limits: `title` 1 to 256 characters with no line break; `body` at most 65,536 bytes (absent: empty); `base` a branch name git takes, not starting with `-`, at most 1,024 bytes; `draft` and `closes` default `false`.

**The checks each task runs** (decision 136; the full check is the coordinator's):

- The tests of the files the task touches, by name (each task's steps say which: `--lib <module path>` or `--test <file>`). Each item of a step's list is a command of its own, `nice -n 10 cargo test -p <crate> --features <its test feature> <item>`; `cargo test` takes one filter before `--`, so where a step gives several filters they follow `--` (`--lib -- plugin event`).
- `nice -n 10 cargo fmt --all --check`.
- `nice -n 10 cargo clippy -p <each touched crate> --all-targets --features <the crate's test-util, where it has one> -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`, and it exits 0, with no `error` line (`-D warnings` makes any other lint an error, which stops that target's build and cuts the count short); then count the six: no new warning of the six on the lines the task wrote. Below, "CLIPPY(crates)" means this command.
- Where the wire changes: `nice -n 10 cargo run -q -p contractgen -- check` exits 0.
- Then the commit (one per task, in the style of `git log`, ending with the line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`). After it, the coordinator runs the full check, `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, judged by `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0` and the baseline count, never by pass counts.

## Decisions made while planning

1. **What this plan reuses from sandboxes plan 1, and where it must differ** (the brief's question).
   - *The `host` category reuses the provides-table shape:* a member of `Provides` (`host: Option<HostRole>`, `#[serde(default)]`), a `#[non_exhaustive]` role struct, fixed-sentence `ManifestError` variants whose `Display` is their `rule()`, one check called from `Manifest::parse`, an arm of `collect_unknown_fields`' `provides` table (its keys become `["secrets", "agent", "isolation", "host"]`), and a new test file (`crates/plugin-protocol/tests/hosts.rs`, so the shared `tests/manifest.rs` is not touched, as `tests/isolation.rs` did). It differs in four places. (a) Its types and its check live in a new module, `crates/plugin-protocol/src/hosts.rs` (as `actions.rs` holds `check_actions`), not inside `manifest.rs`: the no-provider test reads new files whole, and `manifest.rs` already names GitHub in its examples. (b) The check runs after `actions::check_actions`, since it reads the actions and the resources' shapes; the isolation check runs before it and reads only commands. (c) No contract gate, no command binding and no `[provides.host.command]`: the design makes the role a declaration only, open to installed plugins. (d) No `provides_host_mut_for_test`: no test needs a role the parse would refuse. *Cost if wrong:* a module moved.
   - *H2's role reuses nothing of sandboxes plan 1*, which adds no role: it is one more word of D6's `words!` list (`Role`), as the design says.
   - *W3's `not_honoured` reuses the honoured/refused shape:* one decision at the manager's start, in `crates/server/src/plugins/hosts.rs` beside `agents::honour` and `isolation::honour`, called in `PluginManager::launch` after them, answering sentences aligned with the load-order list that `launch` appends with `plugin.notes.extend(..)`, and a result kept in `Inner`, fixed after start. It differs in four places. (a) An installed plugin may declare the role (the design: "Any plugin may declare it, installed ones too"), so neither place that refuses an installed isolation provider changes (`discovery.rs`' `check_dir` and the manager's start filter, the `plugin rejected` warning): the host role is not a provider of agents, isolation or runtimes, and those two places stay as sandboxes plan 1 left them. Nor is it honoured through an adapter list as isolation is (`ManagerConfig::isolation_adapters`): the daemon's host code names no provider, so every declared host is served by the same code. A test keeps an installed host plugin (Task 3). (b) The walk is ordered on `origin`, built-in (embedded ones included) before installed, keeping the load order within each, while the sentences stay aligned with the load order (a test lists an installed plugin first). (c) The claim is per host, so a plugin is never "not honoured" whole: it holds the hosts no earlier plugin named. (d) The sentence is the design's own, not the agent and isolation providers' "…, so this one provides no …".
   *Cost if wrong:* none past this branch.
2. **`host` is the last category of `provides`**: `context`, `agent`, `secrets`, `isolation`, `host`. The design says "after `secrets`", written before sandboxes plan 1 put `isolation` there; appending keeps every existing status's list as it is. *Cost if wrong:* the order of a list the app reads by name.
3. **Which holder state reads which `RepoHost` state** *(Ruled: accepted.)* (the design's `unavailable` names "needs setup or settings, failed, stopped"; `PluginState` has no stopped and has `NeedsAuth` and `LoadFailed`). The table, exhaustive, on the holder's status: `enabled` false, whatever its state → `plugin_off`; `Ready` → `ready`; `NeedsAuth`, `NeedsSettings`, `NeedsSetup`, `Failed`, `LoadFailed` → `unavailable` with that state's `message`; `Disabled` with `enabled` true cannot be read (the status's `raw_state` gives `Disabled` only when not enabled) and reads `plugin_off`. So `NeedsAuth` answers `host_unavailable` before the sign-in check, and `host_signed_out` guards a holder that is `Ready` while its sign-in row reads `signed_out` or `refused`. That is the common case, not a rare one: a plugin's row reads the worst of its secrets' last check (`sign_ins/rows.rs`' `plugin_reading`), so a secret checked since the holder's last sync (someone signed out of a CLI, or unset a variable) reads `signed_out` while the plugin stays `Ready` until its next sync. The row's `refused` comes from `NeedsAuth` with nothing missing, which `host_unavailable` answers first. *Cost if wrong:* a signed-out holder is refused with `<plugin> cannot run now: <its NeedsAuth sentence>` rather than `<plugin> is not signed in on this runtime: …`; both name the plugin and what to do.
4. **The sign-in rows reach the checks as `&[SignIn]`**, read by the handler from `AppState::sign_ins` (`overview().await.sign_ins`, empty when the daemon has no sign-in service). A plugin's row is the one whose `kind` is `SignInKind::Plugin` and whose `plugin_id` is the holder. When that row reads `signed_out` or `refused` and has no `message`, the sentence ends in `signed out` or `refused`. `AppState` gains no member, so none of its many literals changes. *Cost if wrong:* a parameter.
5. **The host operations are free functions in `crates/server/src/hosts.rs`** over `&Store`, `&PluginManager` and the rows (the design leaves where to the builder). Plan 2b adds what the clone needs beside them (the secrets service for its credential). *Cost if wrong:* a small service struct later.
6. **The id rule compares in lower case on both sides.** The record is read with `PluginManager::link_keys(<holder>, <the bound action's resource>, <identity>)`, so only a record whose id is exactly the lower-case identity is found, and its `repository` value, which `link_keys` gives lower-cased, must equal the identity (the design: "both sides are lower case"). A record whose id is not lower case reads not listed (Task 5, Task 6). *Cost if wrong:* a plugin that keeps a value in mixed case under a lower-case id is listed.
7. **`unreadable` covers a git error of the read as well as a time-out**, with the design's sentence (`… could not be read in time.`); a repository whose folder vanished is the only such case, and its sentence then says less than it could. A repository with no source control reads `no_remote` without running git (only the draft can meet one; the route lists none). *Cost if wrong:* one sentence.
8. **`not_delivered` stays plan 4's** *(Ruled: accepted.)*, as the design's split puts it with B4's other tasks (W4(d) rewrites B4's tests there); B4 is on `main`, so plan 4 can build it. The checks leave its place: after `idea_pull_request`, before the host. On the branch, until plan 4, a container agent that was not delivered gets a run whose plan the plugin refuses (its branch is not on the host); `main` never sees that, since the branch merges whole. *Cost if wrong:* none outside the branch.
9. **The `POST` body, refused before anything is read** *(Ruled: accepted.)*: a body that does not read as `OpenPullRequest` (not JSON, an unknown member, a member of another type, no `title` or `base`) is 400 `invalid_pull_request` with the first sentence, never serde's text (it quotes what was sent). The order, pinned by Task 7's tests: the agent id's form (400 `invalid agent id`), the body, its bounds, its hidden characters, then the draft's checks (404 `agent_not_found` and the 409s), then `base` by git (`git::is_valid_branch_name` in the agent's repository: else the first sentence), then `closes` asked with no draft `closes` (the first sentence), then the start. *Cost if wrong:* an unknown agent with a malformed body answers 400 rather than 404.
10. **"A line break in the body" is `\n` or `\r\n`** *(Ruled: accepted.)*, no looser than D3's `shown_as_sent`; a lone `\r`, U+2028, U+2029 and a tab are refused with the second sentence (the design excepts only a line break; D3 would let a tab through, but the draft never holds one, since `keep_lines` makes it a space). The title takes no line break at all (`\n`, `\r`, U+0085, U+2028, U+2029, D3's line breaks) and is not only white space (D3 takes a blank required text as missing), both with the first sentence, then no hidden character (the second); `base` no hidden character (the second). *Cost if wrong:* a tab-indented paste is refused; the person removes it.
11. **`draft: true` for an action that does not declare `draft` is dropped** *(Ruled: accepted.)*, as the design gives an input only when declared; the plan's request shows what is sent before Approve. *Cost if wrong:* a pull request opened ready for review that was asked as a draft, seen in the sheet first.
12. **A title that `text::line` leaves empty** (an intent's title of hidden characters only) **reads `Changes from <head>`**. *Cost if wrong:* none.
13. **The routes log from the `POST` only**: a started run at `info` with the agent's id, the plugin's id and the run's id; a refusal at `info` with the agent's id, the code and, when known, the plugin's id. The `GET` changes nothing and logs nothing. Each new `ServiceError` variant is in `logged()` as `refused: <code>`. *Cost if wrong:* a line more or less.
14. **The binding is derived where it is checked**: `Manifest::pull_request_binding` (plugin-protocol) reads the bound action's resource and whether it declares `draft` and `closes`, after the parse validated them, and the daemon keeps that value in `HostHolder` at start. *Cost if wrong:* none.
15. **The role `clone_url` is the last word of `Role`**, after `closed_at`, so `Role::ALL`'s existing order (the catalog's) is unchanged. *Cost if wrong:* an order in a list.
16. **`HostHolder` carries only what 2a reads**: `plugin_id` and `git_secret` (Task 3), `pull_request` (Task 5). Plan 2b reads `git.user` and plan 4 `compare` from the holder's `HostRole`, adding a member each when they first read it. *Cost if wrong:* none.
17. **The bound action's `body` must be `multiline`** *(Ruled: accepted.)*, and `HostBadPullRequestAction`'s rule says `body (multiline text)` where the design says `body (text)`: D3 checks each text input against its own declaration, and a body is several lines. *Cost if wrong:* a manifest the design would take is refused with a sentence that says why.
18. **`host_signed_out` is pinned on `check_pull_request`, not through the route.** *(Ruled: accepted.)* The handler's reading of the rows is one line (`sign_in_rows`). A test through the route needs a `SignInService` over `DaemonSources` that is never started (as `crates/server/tests/sign_ins.rs` builds one; `overview()` derives the rows and starts no check, so nothing runs a program), and a holder that is `Ready` while its secret, checked since its last sync, reads `signed_out`: a heavy fixture for one line. So the rule is pinned by `a_signed_out_row_refuses_and_no_row_or_a_signed_in_one_goes_on` with literal rows, and the line by review. *Cost if wrong:* a handler that passed no rows would never refuse `host_signed_out`; the holder's own refusal (its run's plan refused for the sign-in) would still stop the pull request. R-H1's step with the holder signed out pins it on a real runtime (ruled: The real runs).

19. **`git.user` and `compare` refuse what cannot be shown or sent plainly** *(Ruled: accepted.)*: a character `text::hidden` names, in both, and white space in either (the user's space and the compare page's spaces alike). A refusal's sentence must be true of what it refuses, so both sentences say `no control, hidden or white-space character` where the design's say `no control character, space or colon` and nothing. *Cost if wrong:* a manifest with a no-break space in its user name is refused with a sentence that names why.

20. **An `origin` holding a hidden character reads `no_remote` with a sentence of its own** *(Ruled: accepted.)*: `IdentityRead::Hidden` (crate-private; D6's `names` takes it as no match), which `host_of` answers as the state `no_remote` with `REMOTE_HIDDEN`: `This repository's remote named origin holds a character that is not shown, such as a zero-width space, so its host cannot be read. Set origin to its plain address, then try again.` The design's `no_remote` sentence is true only of no `origin` or one that names no hosted repository; such an `origin` is neither. No wire change and no new code. Not a state of its own: that is a wire variant, a code and a case plan 4's app must handle, though the person fixes both cases the same way, by editing the remote. Not one sentence for both: that would rewrite the design's sentence for the common case to cover a rare one. *Cost if wrong:* `no_remote` carries two sentences, and an app that keys on the sentence rather than the state sees a new one.

### Where the design is wrong against the code or sandboxes plan 1

- "The status's `provides` gains the category `host`, after `secrets`": `isolation` follows `secrets` now (Decision 2).
- `unavailable`'s "(needs setup or settings, failed, stopped)": no state is "stopped", and `NeedsAuth` and `LoadFailed` are not named (Decision 3).
- 2a's folders ("`crates/plugin-protocol`, `crates/core`, `crates/server`, `crates/client`, `tools/contractgen`"): `PluginStatus` and `SecretStatus` are built by struct literals in `crates/app/tests/common/tools.rs`, `crates/app/tests/common/secrets.rs`, `crates/app/tests/secrets_log.rs` and `crates/app/tests/secrets_pane.rs`, which must gain the new member (Tasks 3 and 4). No app source changes.
- "A read that hangs (a stand-in git, guarded)": the daemon's git is the one on `PATH` (`git::exec::git_command`) and no test may change its own environment; Task 5 makes the hanging read as `repo_identity.rs`' own tests do, with an `[include]` of a FIFO nobody writes.
- "Manifest tests in `crates/plugin-protocol/tests/manifest.rs`": a new `tests/hosts.rs`, as sandboxes plan 1 did for its role (Decision 1).
- The no-provider test reads "every file the plans add or change" and finds no `github`, `gh ` or `github.com`: files 2a changes already name GitHub (`repo_identity.rs`, `core/src/plugin.rs`, `core/src/secrets.rs`, `secrets/mod.rs`, `manifest.rs`, `vocabulary.rs`), so it reads the source files 2a adds and the shared test helper `crates/server/tests/common/hosts.rs`; and the substring `gh ` is in "through " and "enough ", so it looks for the word `gh` and any word holding `github` (Task 8).
- The id rule's "its `repository` role value equals the identity": `link_keys` lower-cases the value (Decision 6).
- H4's `not_delivered` row ("plan 4, once B4 is on `main`"): B4 is on `main`; the check stays plan 4's (Decision 8).
- `HostBadPullRequestAction`'s "body (text)": D3 refuses a line break in an input that is not `multiline` (`InputDecl::check`, `InputError::LineBreak`), so a bound action whose `body` is not multiline would refuse every drafted description at the start. The check asks for `multiline = true` and the rule says `body (multiline text)` (Decision 17).
- `no_remote`'s sentence for an `origin` holding a hidden character: "no remote named origin on a host" is untrue of it, so it has its own sentence in the same state (Decision 20).
- `HostBadGitUser`'s and `HostBadCompare`'s sentences: the manifest's text checks run field by field, and neither rule refused a hidden character (nor `compare` white space); both now do, and say so (Decision 19).

### The real runs

None is this plan's: 2a writes to no host, and its tests stand in for every host. Ruled (rulings on the first pre-flight): **R-H1 (a pull request through the sheet) and R-H3 (a clone with the plugin's sign-in) gate the joint merge of plans 2a to 4**, since together they exercise every path the four plans add on a real host. **R-H1 gains a step: the holder signed out, to see `host_signed_out` on a real runtime** (Decision 18's line). R-H4 gates the joint merge only if B4's own real runs have been made by then; otherwise it is recorded as owed. R-H2 (plan 1's, merged) and R-H5 (a remote runtime: no code of 2a to 4 differs by runtime) gate nothing. None gates the build of any task. Each needs the owner's word before it is made. R-H6 is the coordinator's, for plan 2b's clone, and is not ruled here.

## Review Focus

1. **Who holds a host is decided once, by origin, whatever the enabled state, and the note lands on the right plugin.** An installed plugin listed before a built-in one never takes the built-in's host; the sentence is in the installed plugin's `not_honoured`; turning the holder off does not hand the host on (Task 3: `an_installed_plugin_listed_first_never_takes_a_built_in_s_host`, `the_holder_keeps_its_host_whatever_its_enabled_state`; Task 5: `a_turned_off_holder_reads_plugin_off_and_no_one_takes_over`).
2. **The id rule.** A record is listed only under its lower-case identity, with a `repository` value equal to it in lower case; an origin in mixed case finds it; a record whose id is not lower case reads not listed (Task 5: `the_id_rule_lists_a_record_only_by_its_lower_case_identity`; Task 6: `a_record_whose_id_is_not_lower_case_is_refused_as_not_listed`).
3. **The start sends only what the owner sees.** A hidden character in the title, the body or the base is refused before any run starts; the draft's checks run again at the start; a run in flight answers `pull_request_waiting`; a plan whose `source_version` changed between proposal and approval ends in a conflict and sends nothing (Task 7: `a_hidden_character_is_refused_and_nothing_starts`, `the_checks_run_again_at_the_start`, `a_second_start_while_one_waits_is_pull_request_waiting`; Task 8: `a_changed_source_version_is_a_conflict_and_nothing_is_sent`).
4. **The reads are bounded.** A remote that never answers reads `unreadable` within its limit, and the whole list within its overall limit, with the other repositories answered (Task 5: `a_remote_that_does_not_answer_reads_unreadable_in_its_time`, `the_reads_end_together_at_their_overall_limit`).
5. **Nothing a person typed, no path, no address and no provider.** The routes' log lines hold ids and codes only, never a title, a body, a branch, an identity, a path or a token; the new files name no provider (Task 7: `the_pull_request_route_logs_ids_and_codes_only`; Task 8: `the_host_code_names_no_provider`).

## For later plans

Read by the planners of plans 2b, 3 and 4; this plan builds none of it.

- **Plan 2b** reads `HostHolder` for the clone's credential, asks `Agent::works_on_host()` (not `!is_container`) whether an agent uses this machine's sign-in, matches all three arms of `TurnPlace` (`Sandboxed` included), and adds `git_user` (from `HostRole::git`) when it first reads it; it extends `PROTOCOL`'s history line (never raises it) and adds `git/clone.rs`, `git/credential.rs` and the clone's changes to `repo_coord.rs` to `crates/server/tests/no_provider_names.rs`' `FILES` only where they are new files.
- **Plan 3**'s manifest test reads GitHub's manifest with `parse_strict`; after Task 1 it reads `[provides.host]` with no note, and after Task 3 `plugin_e2e.rs` expects GitHub's categories to include `context` (not to equal it), so the role's `host` needs no edit there.
- **Plan 4** adds `HostCode::NotDelivered` (`not_delivered`) after `IdeaPullRequest` in `check_pull_request` (deciding, with `Agent::works_on_host()`, whether a sandboxed agent's branch needs delivering as a container agent's does), reads `HostHolder` for `compare` (adding the member), and lists its new view-model and view files in `no_provider_names.rs`. B4's seam gives the role's secret only after taking the host from the `origin` URL's own authority (https, no user, no port, the authority ending at the first of `/?#`, ASCII lower case) and finding it held, as 2b's `clone_source` does, never on `host_of`'s `ready` alone. The guides (S12) are plan 4's: `docs/plugins.md`'s role table lacks `clone_url` and the manifest reference lacks `[provides.host]` until then.

## File map

- Create: `crates/plugin-protocol/src/hosts.rs`, `crates/plugin-protocol/tests/hosts.rs` (Task 1).
- Modify: `crates/plugin-protocol/src/manifest.rs`, `crates/plugin-protocol/src/lib.rs` (Task 1); `crates/plugin-protocol/src/vocabulary.rs`, `crates/plugin-protocol/tests/fields.rs` (Task 2).
- Create: `crates/server/src/plugins/hosts.rs`, `crates/server/tests/host_plugins.rs`, `crates/server/tests/common/hosts.rs` (Task 3).
- Modify: `crates/server/src/plugins/mod.rs`, `crates/server/src/plugins/manager.rs`, `crates/server/src/plugins/manager/status.rs`, `crates/core/src/plugin.rs`, `crates/core/src/event.rs`, `crates/core/src/lib.rs`, `crates/server/src/sign_ins/mod.rs`, `crates/server/tests/common/mod.rs`, `crates/server/tests/plugin_e2e.rs`, `crates/app/tests/common/tools.rs` (Task 3); `crates/core/src/secrets.rs`, `crates/server/src/secrets/mod.rs`, `crates/server/src/sign_ins/rows.rs`, `crates/app/tests/common/secrets.rs`, `crates/app/tests/secrets_log.rs`, `crates/app/tests/secrets_pane.rs` (Task 4).
- Create: `crates/core/src/hosts.rs`, `crates/server/src/hosts.rs`, `crates/server/src/api/hosts.rs`, `crates/client/src/api/hosts.rs`, `crates/server/tests/repo_hosts.rs` (Task 5); `crates/server/tests/agent_pull_request.rs` (Task 6); `crates/server/tests/no_provider_names.rs` (Task 8).
- Modify: `crates/server/src/repo_identity.rs`, `crates/server/src/lib.rs`, `crates/server/src/api/mod.rs`, `crates/client/src/api/mod.rs`, `crates/client/tests/e2e.rs` (Tasks 5 to 7); `crates/server/src/service/error.rs` (Task 6).
- Every wire task: `tools/contractgen/src/lib.rs` and the three generated files.
- **Shared with other branches.** `crates/plugin-protocol/src/manifest.rs`, `crates/server/src/plugins/manager.rs`, `crates/server/src/plugins/manager/status.rs`, `crates/core/src/plugin.rs`, `crates/core/src/lib.rs` (`PROTOCOL`), `tools/contractgen/src/lib.rs`, the generated files and `crates/server/tests/plugin_e2e.rs` are also sandboxes plan 1's; this plan is written against its text and its hunks sit beside that plan's (after `isolation` each time), but for one: Task 3 turns `PluginManager::launch`'s two notes loops (the agent and isolation `honour` notes) into `add_notes` calls, so a sandboxes plan 2 or 3 branch that edits those loops meets it at whichever merge comes second. `crates/server/tests/common/mod.rs` gains `pub mod hosts;` between `feedback` and `logs`. `crates/client/tests/e2e.rs` gains two tests at its end (Task 7 adds to Task 6's).

---

## Tasks

### Task 1: `[provides.host]` in the manifest

**Files:**
- Create: `crates/plugin-protocol/src/hosts.rs` — the role's types, `is_host_name`, the limits, `check_host_role`, `Manifest::pull_request_binding`.
- Modify: `crates/plugin-protocol/src/manifest.rs` (shared with sandboxes plan 1: every hunk goes after its `isolation` one) — `Provides` gains `host` after `isolation`; `ManifestError` gains six variants after the `Isolation*` ones, with their `rule()` arms; `Manifest::parse` calls `crate::hosts::check_host_role(&m)?` on the line after `actions::check_actions(&m)?`; `collect_unknown_fields`' `provides` arm lists `"host"` after `"isolation"` and gains the arm `"host" => inspect_host(v, sub, out),`, with a new private `fn inspect_host(value: &toml::Value, prefix: &str, out: &mut Vec<String>)` beside `inspect_sign_in` (keys `hosts`, `git`, `pull_request`, `compare`; under `git`: `secret`, `user`).
- Modify: `crates/plugin-protocol/src/lib.rs` — `mod hosts;` and `pub use hosts::{is_host_name, HostGit, HostRole, PullRequestBinding, MAX_COMPARE_CHARS, MAX_GIT_USER_CHARS, MAX_HOSTS, MAX_HOST_CHARS};` beside the actions' re-exports.
- Create: `crates/plugin-protocol/tests/hosts.rs`.

**Interfaces:**
- Consumes: `Manifest::{provides, secrets, action, resource}`, `ActionDecl`, `Effect`, `AppliesTo` (`resources`, `scope`), `Scope::Row`, `InputDecl` (`key`, `ty`, `required`, `options_from`), `FieldType::{Text, Bool}`, `Shape::{parse, Repository, Ticket}`, `ResourceDecl::shape`.
- Produces:
  ```rust
  // crates/plugin-protocol/src/hosts.rs
  /// `[provides.host]`: the git hosts this plugin serves, and what the daemon may do for them
  /// through the plugin. A declaration only: it runs nothing.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[non_exhaustive]
  pub struct HostRole {
      #[serde(default)]
      pub hosts: Vec<String>,
      #[serde(default)]
      pub git: Option<HostGit>,
      #[serde(default)]
      pub pull_request: Option<String>,
      #[serde(default)]
      pub compare: Option<String>,
  }

  /// `[provides.host] git`: the secret git is given as the password over HTTPS, and the user name.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  #[non_exhaustive]
  pub struct HostGit {
      #[serde(default)]
      pub secret: String,
      #[serde(default)]
      pub user: String,
  }

  /// The action `[provides.host] pull_request` binds, as the daemon calls it.
  #[derive(Debug, Clone, PartialEq, Eq)]
  #[non_exhaustive]
  pub struct PullRequestBinding {
      pub action: String,
      /// The one resource the action applies to (of shape `repository`).
      pub resource: String,
      /// The action declares the input `draft`.
      pub draft: bool,
      /// The resource the input `closes` takes its options from, when the action declares it.
      pub closes: Option<String>,
  }

  pub const MAX_HOSTS: usize = 8;
  pub const MAX_HOST_CHARS: usize = 253;
  pub const MAX_GIT_USER_CHARS: usize = 128;
  pub const MAX_COMPARE_CHARS: usize = 512;

  /// 1 to 253 characters of `a-z`, `0-9`, `.` and `-`, holding a `.`, not starting or ending
  /// with `.` or `-` (so no port, no upper case).
  pub fn is_host_name(host: &str) -> bool;

  /// In this order: `hosts`, `git`'s secret, `git`'s user, `pull_request`'s action, its shape,
  /// `compare`. `Ok(())` for a manifest without the role.
  pub(crate) fn check_host_role(m: &Manifest) -> Result<(), ManifestError>;

  impl Manifest {
      /// The action `[provides.host] pull_request` binds; `None` without the role or the key.
      /// After `parse` the action exists and has the shape `check_host_role` asks for.
      pub fn pull_request_binding(&self) -> Option<PullRequestBinding>;
  }

  // crates/plugin-protocol/src/manifest.rs, in `Provides` after `isolation`:
  /// `[provides.host]`: the plugin serves git hosts.
  #[serde(default)]
  pub host: Option<HostRole>,
  // in `ManifestError`, after the isolation variants, each with its rule as its `#[error]` text:
  HostBadHosts, HostUnknownSecret, HostBadGitUser, HostUnknownAction, HostBadPullRequestAction, HostBadCompare,
  ```
  The shape check (`HostBadPullRequestAction`): `effect` is `Effect::Remote`; `applies_to` is `Some` with exactly one resource and `Scope::Row`; that resource's `shape` parses to `Shape::Repository`; inputs `head`, `base`, `title` are each present, `FieldType::Text` and `required`; `body` is present, `FieldType::Text`, `multiline` and not `required`; `draft`, when present, is `FieldType::Bool` and not `required`; `closes`, when present, is `FieldType::Text`, not `required`, with `options_from` naming a resource whose `shape` parses to `Shape::Ticket`; every other input is not `required`. The git user check: 1 to `MAX_GIT_USER_CHARS` characters, none of them `crate::text::hidden(c)`, `c.is_whitespace()` or `:`. The compare check: `compare.chars().count() <= MAX_COMPARE_CHARS`; no character is `crate::text::hidden(c)` or `c.is_whitespace()`; it starts with `format!("https://{host}/")` for a host of `hosts`; each of `{path}`, `{base}`, `{head}` occurs at most once; once those occurrences are taken out, no `{` or `}` is left.

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/hosts.rs`, over a manifest of a made-up host (no provider is named anywhere in the file):

  ```rust
  /// A contract-2 plugin of the test's own: a repository resource, a ticket resource, the
  /// action the role binds and a secret.
  const BASE: &str = r#"
  id = "git-host"
  name = "Git Host"
  version = "0.1.0"
  contract = 2
  host = "in-process"
  hosts = ["api.git.example.com"]

  [[secrets]]
  key = "token"
  label = "Token"
  hosts = ["api.git.example.com"]

  [[resources]]
  kind = "repos"
  label = "Repositories"
  interval_secs = 3600
  shape = "repository"

  [[resources.fields]]
  key = "repository"
  label = "Repository"
  type = "text"
  role = "repository"

  [[resources]]
  kind = "issues"
  label = "Issues"
  interval_secs = 300
  shape = "ticket"

  [[resources.fields]]
  key = "status"
  label = "Status"
  type = "enum"
  role = "status"
  values = [
    { value = "open", label = "Open", tone = "ok", category = "todo" },
    { value = "closed", label = "Closed", tone = "neutral", category = "done" },
  ]

  [[resources.fields]]
  key = "repository"
  label = "Repository"
  type = "text"
  role = "repository"

  [[actions]]
  id = "open"
  label = "Open pull request"
  effect = "remote"
  applies_to = { resource = "repos", scope = "row" }
  inputs = [
    { key = "head", label = "Branch", type = "text", required = true },
    { key = "base", label = "Into branch", type = "text", required = true },
    { key = "title", label = "Title", type = "text", required = true },
    { key = "body", label = "Description", type = "text", multiline = true },
    { key = "draft", label = "Draft", type = "bool" },
    { key = "closes", label = "Closes", type = "text", options_from = { resource = "issues" } },
  ]
  "#;

  const ROLE: &str = r#"
  [provides.host]
  hosts = ["git.example.com"]
  git = { secret = "token", user = "x-access-token" }
  pull_request = "open"
  compare = "https://git.example.com/{path}/compare/{base}...{head}?expand=1"
  "#;

  fn parse(base: &str, role: &str) -> Result<Manifest, ManifestError> {
      Manifest::parse(&format!("{base}{role}"))
  }

  /// The refusal of `role` over `base`, which must be `want`, with its rule as its text.
  #[track_caller]
  fn refused_on(base: &str, role: &str, want: fn(&ManifestError) -> bool, rule: &str) {
      let e = match parse(base, role) {
          Ok(_) => panic!("{role} over {base} was taken"),
          Err(e) => e,
      };
      assert!(want(&e), "{e:?} for {role} over {base}");
      assert_eq!((e.rule(), e.to_string().as_str()), (rule, rule));
  }

  #[track_caller]
  fn refused(role: &str, want: fn(&ManifestError) -> bool, rule: &str) {
      refused_on(BASE, role, want, rule);
  }

  const HOSTS_RULE: &str = "[provides.host] hosts must hold 1 to 8 host names such as git.example.com, in lower case, each once";

  #[test]
  fn the_role_reads_with_every_key_and_no_note() {
      let m = parse(BASE, ROLE).unwrap();
      let role = m.provides().host.as_ref().unwrap();
      assert_eq!(role.hosts, ["git.example.com"]);
      let git = role.git.as_ref().unwrap();
      assert_eq!((git.secret.as_str(), git.user.as_str()), ("token", "x-access-token"));
      assert_eq!(role.pull_request.as_deref(), Some("open"));
      assert_eq!(
          role.compare.as_deref(),
          Some("https://git.example.com/{path}/compare/{base}...{head}?expand=1")
      );
      assert!(m.notes().is_empty(), "{:?}", m.notes());
      assert!(Manifest::parse_strict(&format!("{BASE}{ROLE}")).is_ok());
  }

  #[test]
  fn hosts_alone_is_a_role() {
      let m = parse(BASE, "[provides.host]\nhosts = [\"git.example.com\", \"git.example.org\"]\n").unwrap();
      let role = m.provides().host.as_ref().unwrap();
      assert_eq!(role.hosts, ["git.example.com", "git.example.org"]);
      assert_eq!((role.git.is_none(), role.pull_request.is_none(), role.compare.is_none()), (true, true, true));
      assert_eq!(m.pull_request_binding(), None);
  }

  #[test]
  fn a_manifest_without_the_role_reads_as_before() {
      let m = parse(BASE, "").unwrap();
      assert!(m.provides().host.is_none());
      assert!(m.notes().is_empty(), "{:?}", m.notes());
      assert_eq!(m.pull_request_binding(), None);
  }

  #[test]
  fn the_bound_action_is_read_as_the_daemon_calls_it() {
      let b = parse(BASE, ROLE).unwrap().pull_request_binding().unwrap();
      assert_eq!(
          (b.action.as_str(), b.resource.as_str(), b.draft, b.closes.as_deref()),
          ("open", "repos", true, Some("issues"))
      );
      let lean = BASE
          .replace("  { key = \"draft\", label = \"Draft\", type = \"bool\" },\n", "")
          .replace(
              "  { key = \"closes\", label = \"Closes\", type = \"text\", options_from = { resource = \"issues\" } },\n",
              "",
          );
      let b = parse(&lean, ROLE).unwrap().pull_request_binding().unwrap();
      assert_eq!((b.draft, b.closes), (false, None));
  }

  #[test]
  fn a_misspelt_key_is_a_note_and_parse_strict_refuses_it() {
      for typo in [
          ROLE.replace("compare =", "compares ="),
          ROLE.replace("user = \"x-access-token\" }", "user = \"x-access-token\", helper = \"store\" }"),
      ] {
          let m = parse(BASE, &typo).unwrap();
          assert_eq!(m.notes().len(), 1, "{:?}", m.notes());
          assert!(Manifest::parse_strict(&format!("{BASE}{typo}")).is_err(), "{typo}");
      }
  }

  #[test]
  fn bad_hosts_are_refused() {
      let nine = (1..=9).map(|n| format!("\"h{n}.example.com\"")).collect::<Vec<_>>().join(", ");
      let long = format!("\"{}.example.com\"", "a".repeat(242)); // 254 characters
      for hosts in [
          "[]".to_owned(),
          "[\"Git.example.com\"]".into(),
          "[\"git.example.com:8443\"]".into(),
          "[\"localhost\"]".into(),
          "[\".git.example.com\"]".into(),
          "[\"git.example.com-\"]".into(),
          "[\"git_lab.example.com\"]".into(),
          "[\"git.example.com\", \"git.example.com\"]".into(),
          format!("[{nine}]"),
          format!("[{long}]"),
      ] {
          let role = ROLE.replace("hosts = [\"git.example.com\"]", &format!("hosts = {hosts}"));
          refused(&role, |e| matches!(e, ManifestError::HostBadHosts), HOSTS_RULE);
      }
      refused("[provides.host]\npull_request = \"open\"\n", |e| matches!(e, ManifestError::HostBadHosts), HOSTS_RULE);
      let eight = (1..=8).map(|n| format!("\"h{n}.example.com\"")).collect::<Vec<_>>().join(", ");
      let longest = format!("\"{}.example.com\"", "a".repeat(241)); // 253 characters
      for hosts in [format!("[{eight}]"), format!("[{longest}]")] {
          assert!(parse(BASE, &format!("[provides.host]\nhosts = {hosts}\n")).is_ok(), "{hosts}");
      }
  }

  #[test]
  fn git_names_a_declared_secret_and_a_plain_user() {
      refused(
          &ROLE.replace("secret = \"token\"", "secret = \"password\""),
          |e| matches!(e, ManifestError::HostUnknownSecret),
          "[provides.host] git names a secret the plugin does not declare",
      );
      let user_rule = "[provides.host] git user must be 1 to 128 characters with no control, hidden or white-space character and no colon";
      for user in [
          "\"\"".to_owned(),
          "\"x access\"".into(),
          "\"x:y\"".into(),
          "\"x\\u0007y\"".into(),
          "\"x\\u200by\"".into(),  // a zero-width space
          "\"x\\u00a0y\"".into(),  // a no-break space
          format!("\"{}\"", "u".repeat(129)),
      ] {
          let role = ROLE.replace("user = \"x-access-token\"", &format!("user = {user}"));
          refused(&role, |e| matches!(e, ManifestError::HostBadGitUser), user_rule);
      }
      refused(&ROLE.replace(", user = \"x-access-token\"", ""), |e| matches!(e, ManifestError::HostBadGitUser), user_rule);
      let role = ROLE.replace("user = \"x-access-token\"", &format!("user = \"{}\"", "u".repeat(128)));
      assert!(parse(BASE, &role).is_ok());
  }

  #[test]
  fn pull_request_names_a_declared_action() {
      refused(
          &ROLE.replace("pull_request = \"open\"", "pull_request = \"close\""),
          |e| matches!(e, ManifestError::HostUnknownAction),
          "[provides.host] pull_request names an action the plugin does not declare",
      );
  }

  #[test]
  fn the_bound_action_has_the_shape_a_pull_request_needs() {
      let rule = "[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (multiline text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input";
      let head = "  { key = \"head\", label = \"Branch\", type = \"text\", required = true },\n";
      let body = "  { key = \"body\", label = \"Description\", type = \"text\", multiline = true },\n";
      let draft = "  { key = \"draft\", label = \"Draft\", type = \"bool\" },\n";
      let closes = "options_from = { resource = \"issues\" }";
      for base in [
          BASE.replace("scope = \"row\"", "scope = \"selection\""),
          BASE.replace("resource = \"repos\", scope", "resource = [\"repos\", \"issues\"], scope"),
          BASE.replace("resource = \"repos\", scope", "resource = \"issues\", scope"),
          BASE.replace(head, ""),
          BASE.replace(head, &head.replace(", required = true", "")),
          BASE.replace("key = \"title\", label = \"Title\", type = \"text\"", "key = \"title\", label = \"Title\", type = \"number\""),
          BASE.replace(body, ""),
          BASE.replace(body, &body.replace(" }", ", required = true }")),
          BASE.replace(body, &body.replace(", multiline = true", "")),
          BASE.replace(draft, &draft.replace("type = \"bool\"", "type = \"text\"")),
          BASE.replace(closes, "multiline = false"),
          BASE.replace(closes, "options_from = { resource = \"repos\" }"),
          BASE.replace(head, &format!("{head}  {{ key = \"reviewer\", label = \"Reviewer\", type = \"text\", required = true }},\n")),
      ] {
          assert!(parse(&base, "").is_ok(), "the fixture reads without the role: {base}");
          refused_on(&base, ROLE, |e| matches!(e, ManifestError::HostBadPullRequestAction), rule);
      }
      // Another input that is not required is allowed.
      let extra = BASE.replace(head, &format!("{head}  {{ key = \"reviewer\", label = \"Reviewer\", type = \"text\" }},\n"));
      assert!(parse(&extra, ROLE).is_ok());
  }

  /// BASE's action made local, bound to a command the manifest declares (`check_actions` asks a
  /// local action for one before the role is read).
  fn local_base() -> String {
      format!(
          "{}\n[actions.command]\nname = \"git-host\"\nargs = [\"open\"]\n\n[[commands]]\nname = \"git-host\"\nlabel = \"Git host\"\n",
          BASE.replace("effect = \"remote\"", "effect = \"local\"")
      )
  }

  #[test]
  fn a_local_action_opens_no_pull_request() {
      let base = local_base();
      assert!(parse(&base, "").is_ok(), "the fixture reads without the role");
      refused_on(
          &base,
          ROLE,
          |e| matches!(e, ManifestError::HostBadPullRequestAction),
          "[provides.host] pull_request must name a remote action on one record of a resource of shape repository, with the inputs head, base and title (text, required), body (multiline text), and optionally draft (bool) and closes (text, options_from a resource of shape ticket), and no other required input",
      );
  }

  #[test]
  fn compare_is_an_https_address_on_a_host_of_the_role() {
      let rule = "[provides.host] compare must be an https address on one of its hosts, at most 512 characters, with no control, hidden or white-space character, with {path}, {base} and {head} each at most once and no other braces";
      let at = "compare = \"https://git.example.com/{path}/compare/{base}...{head}?expand=1\"";
      let padded = |n: usize| format!("compare = \"https://git.example.com/{}\"", "p".repeat(n - "https://git.example.com/".len()));
      for compare in [
          "compare = \"http://git.example.com/{path}\"".to_owned(),
          "compare = \"https://git.example.org/{path}\"".into(),
          "compare = \"https://git.example.com.other.example/{path}\"".into(),
          "compare = \"https://git.example.com\"".into(),
          "compare = \"https://git.example.com/{path}/{path}\"".into(),
          "compare = \"https://git.example.com/{owner}\"".into(),
          "compare = \"https://git.example.com/{path}}\"".into(),
          "compare = \"https://git.example.com/{path} x\"".into(),
          "compare = \"https://git.example.com/{path}\\u200d\"".into(),
          padded(513),
      ] {
          refused(&ROLE.replace(at, &compare), |e| matches!(e, ManifestError::HostBadCompare), rule);
      }
      for compare in ["compare = \"https://git.example.com/{path}\"".to_owned(), padded(512)] {
          assert!(parse(BASE, &ROLE.replace(at, &compare)).is_ok(), "{compare}");
      }
  }
  ```
  Each fixture first reads without the role, so a fixture that `check_actions` refuses fails as a fixture, not as the rule. `local_base`'s command binding is the smallest `actions.rs`' tests accept (`[actions.command]` with `name` and `args`, and the `[[commands]]` it names); if `check_binding` asks more of it, the builder adds what `crates/plugin-protocol/tests/actions.rs`' `FINISH` has, never a change to the rule.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-protocol --features test-util --test hosts`: FAIL (no `host` member, no variants).

- [ ] **Step 3: Implement** the module, the `Provides` member, the six variants with their `#[error]` texts and `rule()` arms, the parse call after `actions::check_actions`, `inspect_host` and its arm, and the re-exports. Doc comments name no provider; the module's first line says what it is: `//! [provides.host]: the git hosts a plugin serves, checked when its manifest is read.`

- [ ] **Step 4: Run them and see them pass** — the same command; then `--test manifest`, `--test isolation` and `--test fields` (unchanged, still passing), `nice -n 10 cargo fmt --all --check`, CLIPPY(`smithagents-plugin-protocol`) (exits 0, no `error` line; then the six counted).

- [ ] **Step 5: Commit** — `feat(plugin-protocol): [provides.host], the git hosts a plugin serves`.

### Task 2: The role `clone_url`

**Files:**
- Modify: `crates/plugin-protocol/src/vocabulary.rs` — `Role` gains `CloneUrl = "clone_url"` after `ClosedAt`, with the doc `/// An address \`git clone\` takes over HTTPS for this repository.`; `Role::types` puts `Role::CloneUrl` in the `T::Text` arm.
- Modify: `crates/plugin-protocol/tests/fields.rs` — `the_vocabulary_is_named_in_snake_case_and_round_trips` lists 14 names, `each_role_takes_the_types_of_the_spec`'s table gains `(Role::CloneUrl, &[T::Text])` (14 rows; its `assert_eq!(table.len(), Role::ALL.len())` stays).

**Interfaces:**
- Consumes: the `words!` macro, `Shape::needs` (unchanged: `Repository` needs `[Role::Repository]` only).
- Produces: `Role::CloneUrl`, named `clone_url`, accepted on `FieldType::Text` only. The catalog's vocabulary (`status.rs`' `vocabulary()`, from `Role::ALL`) lists it last with the types `["text"]`. No wire type changes (roles travel as strings), so no generated file changes and `PROTOCOL` is not raised here; Task 3's history line names the role.

- [ ] **Step 1: Write the failing tests** — in `crates/plugin-protocol/tests/fields.rs`, the two tables above, and a new test:

  ```rust
  #[test]
  fn clone_url_is_an_optional_text_role_of_a_repository() {
      assert_eq!(Role::parse("clone_url"), Some(Role::CloneUrl));
      assert_eq!(Role::CloneUrl.name(), "clone_url");
      assert!(Role::CloneUrl.accepts(FieldType::Text));
      assert!(!Role::CloneUrl.accepts(FieldType::Link));
      assert_eq!(Shape::Repository.needs(), &[Role::Repository]);
      // A repository resource with a `clone_url` text field reads with no note; on a number it is refused
      // as any role on a type it does not take is.
      let with = repository_manifest("type = \"text\"");
      let m = Manifest::parse(&with).unwrap();
      assert!(m.notes().is_empty(), "{:?}", m.notes());
      assert_eq!(m.resource("repos").unwrap().role_field(Role::CloneUrl).unwrap().key, "clone_url");
      assert!(Manifest::parse(&repository_manifest("type = \"number\"")).is_err());
  }
  ```
  with `fn repository_manifest(ty: &str) -> String` writing a contract-1 in-process manifest with one `repos` resource of shape `repository`, a `repository` text field (role `repository`) and a field `{ key = "clone_url", label = "Clone address", <ty>, role = "clone_url" }`. Before this task the role is an unknown word: the first `assert_eq!` fails.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-protocol --features test-util --test fields`: FAIL.

- [ ] **Step 3: Implement** the variant and its arm.

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test hosts` and `--test manifest`; `nice -n 10 cargo test -p smithagents-server --features test-util --lib plugins::manager` (the catalog's vocabulary is built from `Role::ALL`); `nice -n 10 cargo fmt --all --check`; CLIPPY(`smithagents-plugin-protocol`) (exits 0, no `error` line; then the six counted); `nice -n 10 cargo run -q -p contractgen -- check` exits 0 unchanged.

- [ ] **Step 5: Commit** — `feat(plugin-protocol): the role clone_url, an address git clone takes over HTTPS`.

### Task 3: Which plugin holds a host, said on its status

**Files:**
- Create: `crates/server/src/plugins/hosts.rs` — `HostHolder`, `HostClaims`, `decide`.
- Modify: `crates/server/src/plugins/mod.rs` — `mod hosts;` and `pub use hosts::HostHolder;`.
- Modify: `crates/server/src/plugins/manager.rs` (shared with sandboxes plan 1) — in `launch`, after the `isolation::honour` lines: `let (hosts, sentences) = hosts::decide(&plugins);` and `add_notes(&mut plugins, sentences);` (the helper below, which does what the existing `for (plugin, extra_notes) in plugins.iter_mut().zip(..) { plugin.notes.extend(extra_notes); }` loops do); `Inner` gains `hosts: HostClaims` after `isolation` (`/// Which plugin holds each git host; fixed after \`start\`.`); `PluginManager::host_holder`; `start`'s doc adds "and which plugin holds each git host ([`Self::host_holder`])". Nothing is filtered: an installed plugin may declare the role. `launch` is about 95 lines on the sandboxes branch as clippy counts them, so this task adds the private helper `fn add_notes(plugins: &mut [LoadedPlugin], notes: Vec<Vec<String>>)`, which appends each plugin's aligned notes, and `launch` calls it three times (agents, isolation, hosts) in place of its two loops and this task's third. The builder reports `launch`'s length before and after the task.
- Modify: `crates/server/src/plugins/manager/status.rs` (shared) — `provides()` appends `"host"` after `"isolation"` when `manifest.provides().host` is `Some`; `status()` sets `git_hosts: inner.hosts.git_hosts(&plugin.id)`.
- Modify: `crates/core/src/plugin.rs` (shared) — `PluginStatus` gains `git_hosts` after `provides`; `provides`' doc lists `host` (`[provides.host]`) after `isolation`; `for_event` empties `git_hosts` and `apply_event` keeps it from the held status, and both docs name it beside `provides`; the tests' `declared_status()` sets `git_hosts: vec!["git.example.com".into()]`.
- Modify: `crates/core/src/lib.rs` (shared) — `PROTOCOL` raised to the number on `main` plus one (16), its history line begun: `16: hosts through plugins: the role clone_url; a plugin's category host and git_hosts in its status.`
- Modify, the member only (`git_hosts: Vec::new()`), in every `PluginStatus` struct literal: `crates/core/src/event.rs` (`plugin_status`), `crates/server/src/sign_ins/mod.rs` (a test's `PluginUpdated`), `crates/app/tests/common/tools.rs` (three), and any other the compiler names.
- Modify: `crates/core/src/event.rs`' pinned `PLUGIN_JSON` (read by `every_kind_has_its_pinned_json_and_round_trips`, an equality of the serialized text) gains `"git_hosts":[]` right after `"provides":[]`. The compiler names no pinned JSON: this is the one `PluginStatus` pin.
- Modify: `crates/server/tests/plugin_e2e.rs` (shared) — the assertion `assert_eq!(all.iter().find(|p| p.id == "github").unwrap().provides, ["context"]);` becomes "includes `context`" (below), so plan 3's role needs no edit here.
- Create: `crates/server/tests/common/hosts.rs`; Modify: `crates/server/tests/common/mod.rs` (`pub mod hosts;` between `feedback` and `logs`).
- Create: `crates/server/tests/host_plugins.rs`.
- Wire: `contractgen -- generate` (the status's member and docs); no new `wire_types!` name.

**Interfaces:**
- Consumes: `LoadedPlugin` (`manifest`, `origin`), `Origin::{Builtin, Installed}`, `Manifest::{provides, name, id}`, `HostRole` (Task 1).
- Produces:
  ```rust
  // crates/server/src/plugins/hosts.rs
  //! Which plugin holds each git host: decided once, when the plugin manager starts, whatever
  //! each plugin's enabled state. Built-in plugins (the embedded ones first, as loaded) are
  //! walked before installed ones; within each, in the order loaded. The first that names a
  //! host holds it; a later one is told so, and holds only the hosts no earlier one named.

  /// The plugin that holds a host, and what its role gives the daemon for it.
  #[derive(Debug, Clone, PartialEq, Eq)]
  #[non_exhaustive]
  pub struct HostHolder {
      pub plugin_id: String,
      /// The secret `[provides.host] git` names, when the role has `git`.
      pub git_secret: Option<String>,
  }

  /// Every held host, by name.
  #[derive(Debug, Clone, Default)]
  pub(crate) struct HostClaims(BTreeMap<String, HostHolder>);

  impl HostClaims {
      pub(crate) fn holder(&self, host: &str) -> Option<&HostHolder>;
      /// The hosts `plugin` holds whose role has `git`, by name.
      pub(crate) fn git_hosts(&self, plugin: &str) -> Vec<String>;
  }

  /// The claims among `plugins`, and, aligned with `plugins` as given, the sentences of each
  /// plugin that named a host an earlier one holds: `<host> is held by <name>, which declared
  /// it first; this plugin's [provides.host] is not honoured for it.` (`<name>` the holder's
  /// manifest name), one per such host, in the order its role names them.
  pub(crate) fn decide(plugins: &[LoadedPlugin]) -> (HostClaims, Vec<Vec<String>>);

  // crates/server/src/plugins/manager.rs
  impl PluginManager {
      /// The plugin holding `host` (lower case, as a repository's identity gives it), as decided
      /// when the manager started; `None` when no plugin names it.
      pub fn host_holder(&self, host: &str) -> Option<HostHolder>;
  }

  // crates/core/src/plugin.rs, in `PluginStatus` after `provides`:
  /// The hosts it holds whose `[provides.host]` has `git`: git is given that secret for them,
  /// over HTTPS. Empty for none. Never changes while the daemon runs, so `plugin_updated`
  /// leaves it out. An older client ignores it.
  #[serde(default)]
  pub git_hosts: Vec<String>,
  ```
  `decide` walks the indices `0..plugins.len()` sorted stably by `plugins[i].origin == Origin::Installed`, so the sentences land at each plugin's own index whatever the walk's order. A plugin whose manifest has no role gets an empty list.
- Test helpers, `crates/server/tests/common/hosts.rs` (first used here; later tasks add to it):
  ```rust
  //! A git host of the test's own, `git.example.com`, served by a plugin that runs in the
  //! daemon's process: it runs no program and reaches no network.
  pub const HOST: &str = "git.example.com";
  /// A host plugin's manifest (a repository resource `repos`, a ticket resource `issues`, the
  /// action `open` and the secret `token`) as plugin `id` named `name`, followed by `role` (a
  /// `[provides.host]` table, or empty).
  pub fn host_manifest(id: &str, name: &str, role: &str) -> String;
  /// `[provides.host]` naming `hosts`, with `git = { secret = "token", user = "x-access-token" }`
  /// and `pull_request = "open"`.
  pub fn role(hosts: &[&str]) -> String;
  /// The same without `git`.
  pub fn role_without_git(hosts: &[&str]) -> String;
  /// The plugin: each resource's sync answers one empty page.
  #[derive(Default)]
  pub struct HostPlugin {}
  impl Plugin for HostPlugin { fn supports_actions(&self) -> bool { true } fn sync(..) -> Result<SyncPage, PluginError> }
  /// `manifest` loaded with `origin`, over a `LinkedRuntime` of `plugin` (10 s call timeout).
  pub fn loaded(manifest: &str, origin: Origin, plugin: &Arc<HostPlugin>) -> LoadedPlugin;
  /// A manager over `store` and `bus` with `plugins` and `StaticSecrets` holding the made-up
  /// value `test-token` for each plugin's `token` (a sync asks every declared secret first, and
  /// one that does not resolve holds the plugin in `needs_auth`): its finder searches only
  /// `scratch` (the test's own empty folder); loopback HTTP is allowed.
  pub async fn manager(store: &Store, bus: &EventBus, scratch: &Path, plugins: Vec<LoadedPlugin>) -> PluginManager;
  ```
  `manager`'s config is `ManagerConfig { http: HttpPolicy { allow_insecure_loopback: true, ..HttpPolicy::default() }, commands: CommandFinder::new(vec![scratch.to_path_buf()]), ..ManagerConfig::default() }`, as `plugin_actions.rs`' `start` builds one.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/host_plugins.rs`:

  ```rust
  //! Which plugin holds a git host, and what its status says of it. Every plugin is the test's
  //! own, in the daemon's process, for `git.example.com` and `git.example.org`.
  mod common;

  use common::hosts::{host_manifest, loaded, manager, role, role_without_git, HostPlugin, HOST};

  fn held_by(name: &str, host: &str) -> String {
      format!("{host} is held by {name}, which declared it first; this plugin's [provides.host] is not honoured for it.")
  }

  /// The not-honoured sentences of the host role in `status`.
  fn host_notes(status: &PluginStatus) -> Vec<&str> {
      status.not_honoured.iter().map(String::as_str).filter(|s| s.contains("[provides.host]")).collect()
  }

  #[tokio::test]
  async fn the_first_plugin_that_names_a_host_holds_it_and_a_later_one_is_told_why() {
      let fx = Fx::start(vec![
          ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
          ("beta", "Beta Host", role(&[HOST]), Origin::Builtin),
      ]).await;
      assert_eq!(fx.manager.host_holder(HOST).map(|h| h.plugin_id), Some("alpha".to_owned()));
      let (alpha, beta) = (fx.status("alpha").await, fx.status("beta").await);
      assert_eq!(host_notes(&alpha), Vec::<&str>::new());
      assert_eq!(host_notes(&beta), [held_by("Alpha Host", HOST)]);
      assert_eq!(alpha.provides, ["context", "host"]);
      assert_eq!(beta.provides, ["context", "host"]);
      assert_eq!(alpha.git_hosts, [HOST]);
      assert_eq!(beta.git_hosts, Vec::<String>::new());
  }

  #[tokio::test]
  async fn an_installed_plugin_listed_first_never_takes_a_built_in_s_host() {
      // Loaded first (its id sorts first), and kept: no refusal for an installed host plugin.
      let fx = Fx::start(vec![
          ("aaa-host", "Early Host", role(&[HOST]), Origin::Installed),
          ("zzz-host", "Late Host", role(&[HOST]), Origin::Builtin),
      ]).await;
      assert_eq!(fx.manager.host_holder(HOST).map(|h| h.plugin_id), Some("zzz-host".to_owned()));
      let early = fx.status("aaa-host").await;
      assert_eq!(host_notes(&early), [held_by("Late Host", HOST)]);
      assert_eq!(early.provides, ["context", "host"]);
      assert_eq!(host_notes(&fx.status("zzz-host").await), Vec::<&str>::new());
  }

  #[tokio::test]
  async fn the_holder_keeps_its_host_whatever_its_enabled_state() {
      let plugins = || vec![
          ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
          ("beta", "Beta Host", role(&[HOST]), Origin::Builtin),
      ];
      let fx = Fx::start(plugins()).await;
      fx.manager.set_enabled("alpha", false).await.unwrap();
      assert_eq!(fx.manager.host_holder(HOST).map(|h| h.plugin_id), Some("alpha".to_owned()));
      // A new start over the same store, alpha stored as turned off.
      let again = fx.restart(plugins()).await;
      assert!(!again.status("alpha").await.enabled);
      assert_eq!(again.manager.host_holder(HOST).map(|h| h.plugin_id), Some("alpha".to_owned()));
      assert_eq!(host_notes(&again.status("beta").await), [held_by("Alpha Host", HOST)]);
  }

  #[tokio::test]
  async fn a_plugin_holds_the_hosts_no_earlier_plugin_named() {
      let fx = Fx::start(vec![
          ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
          ("beta", "Beta Host", role(&[HOST, "git.example.org"]), Origin::Builtin),
      ]).await;
      assert_eq!(fx.manager.host_holder("git.example.org").map(|h| h.plugin_id), Some("beta".to_owned()));
      let beta = fx.status("beta").await;
      assert_eq!(host_notes(&beta), [held_by("Alpha Host", HOST)]);
      assert_eq!(beta.git_hosts, ["git.example.org"]);
  }

  #[tokio::test]
  async fn git_hosts_lists_only_the_hosts_whose_role_gives_git_a_secret() {
      let fx = Fx::start(vec![
          ("plain", "Plain Host", role_without_git(&[HOST]), Origin::Builtin),
          ("keyed", "Keyed Host", role(&["git.example.org"]), Origin::Builtin),
      ]).await;
      let plain = fx.status("plain").await;
      assert_eq!((plain.provides.clone(), plain.git_hosts.clone()), (vec!["context".to_owned(), "host".into()], vec![]));
      assert_eq!(fx.manager.host_holder(HOST).and_then(|h| h.git_secret), None);
      assert_eq!(fx.manager.host_holder("git.example.org").and_then(|h| h.git_secret), Some("token".to_owned()));
  }

  #[tokio::test]
  async fn a_plugin_without_the_role_holds_nothing() {
      let fx = Fx::start(vec![("records", "Records", String::new(), Origin::Builtin)]).await;
      let status = fx.status("records").await;
      assert_eq!((status.provides, status.git_hosts), (vec!["context".to_owned()], vec![]));
      assert_eq!(fx.manager.host_holder(HOST), None);
  }
  ```
  with a local `struct Fx { store, bus, scratch: TempDir, manager }`: `Fx::start(specs)` opens `Store::open_in_memory()`, loads each spec with `loaded(&host_manifest(id, name, &role), origin, &Arc::new(HostPlugin::default()))` and starts `common::hosts::manager`; `Fx::restart(&self, specs)` shuts the manager down (`shutdown().await`) and starts a new one over the same store and bus; `Fx::status(id)` is `manager.get(id).await.unwrap_or_else(|| panic!("no plugin {id}"))`.

  In `crates/core/src/plugin.rs`' tests, `an_events_status_leaves_out_what_the_plugin_declares` asserts `event.git_hosts.is_empty()`, `an_events_status_merged_into_the_full_one_gives_it_back` stays (equality, now with `git_hosts`), and the test that reads `OLDER_STATUS` asserts `status.git_hosts.is_empty()`.

  In `crates/server/tests/plugin_e2e.rs`:
  ```rust
  let listed_github = all.iter().find(|p| p.id == "github").unwrap();
  assert!(listed_github.provides.iter().any(|c| c == "context"), "{:?}", listed_github.provides);
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --test host_plugins`: FAIL (no `host_holder`, no `git_hosts`).

- [ ] **Step 3: Implement** `plugins/hosts.rs`, the manager's lines, the status's two members, core's member and docs, the literals, `PROTOCOL` and its line, the helpers; then `nice -n 10 cargo run -q -p contractgen -- generate`.

- [ ] **Step 4: Run them and see them pass** — the same command; `--test plugin_e2e`, `--test agent_providers`, `--test isolation_providers`, `--lib plugins`; `nice -n 10 cargo test -p smithagents-core --features schema --lib -- plugin event`; `nice -n 10 cargo fmt --all --check`; CLIPPY(`smithagents-core`, `smithagents-server`, `smithagents-app` with `--features test-support`) (exits 0, no `error` line; then the six counted); `nice -n 10 cargo run -q -p contractgen -- check`.

- [ ] **Step 5: Commit** — `feat(server): which plugin holds a git host, and git_hosts on its status`.

### Task 4: The hosts git is given a secret for

**Files:**
- Modify: `crates/core/src/secrets.rs` — `SecretStatus` gains `git_hosts` after `checked_at`; its test literal gains it, and the pinned `OVERVIEW_JSON` (read by `the_overview_has_its_pinned_json_and_round_trips`) gains `,"git_hosts":[]` after the plugin secret's `checked_at`.
- Modify: `crates/server/tests/secrets.rs` — the two `concat!` pins of an overview: each of their 16 secret objects gains `,"git_hosts":[]` after its `checked_at`.
- Modify: `crates/server/tests/secrets_api.rs` — the four `json!` equalities of a plugin secret (the `fixture-gh` overview entry, the checked `token`, and the `PUT` and `DELETE` answers of the pointer test) each gain `"git_hosts": []`.
- Modify: `crates/server/src/plugins/hosts.rs` — `HostClaims::git_hosts_of_secret`.
- Modify: `crates/server/src/plugins/manager.rs` — `PluginsView::git_hosts`.
- Modify: `crates/server/src/secrets/mod.rs` — `Declared::status` takes `git_hosts: Vec<String>`; each caller passes `self.git_hosts(plugin, key)` (a new private `Inner::git_hosts` asking the view; empty without one), called inline where each status is built, `Inner::overview` included, with no second pass: `PluginsView::git_hosts` takes no lock and calls nothing in the secrets service, so it is safe under `found`. `Inner::overview` calls `self.plugin_secrets(plugin, sources, &found, unusable.as_deref())` for each plugin, under its own `found` guard. `Inner::overview` is about 96 lines as clippy counts them, so this task moves its per-plugin part (the `PluginSecrets` of one plugin, its statuses with their `git_hosts`) into a private helper of `Inner`, called once per plugin. The builder reports `Inner::overview`'s length before and after the task.
- Modify, the member only (`git_hosts: Vec::new()`), in every `SecretStatus` struct literal: `crates/server/src/sign_ins/rows.rs` (the tests' `secret`, `pointing` and three more), `crates/app/tests/common/secrets.rs`, `crates/app/tests/secrets_log.rs` (two), `crates/app/tests/secrets_pane.rs`, and any other the compiler names.
- Modify: `crates/core/src/lib.rs` — the history line gains `; git_hosts in a secret's status`.
- Modify: `crates/server/tests/common/hosts.rs` — `manager_with_secrets`.
- Modify: `crates/server/tests/host_plugins.rs`.
- Wire: `contractgen -- generate`.

**Interfaces:**
- Consumes: `HostClaims` (Task 3), `SecretsService::new(paths, plugins, finder, bus, view: Option<PluginsView>)`, `PluginManager::start_with_secrets`.
- Produces:
  ```rust
  // crates/server/src/plugins/hosts.rs
  impl HostClaims {
      /// The hosts `plugin` holds whose role's `git` names the secret `key`, by name.
      pub(crate) fn git_hosts_of_secret(&self, plugin: &str, key: &str) -> Vec<String>;
  }

  // crates/server/src/plugins/manager.rs
  impl PluginsView {
      /// The hosts git is given the secret `key` of plugin `plugin` for: those the plugin
      /// holds whose `[provides.host] git` names it, by name. Empty for none, for an unknown
      /// plugin and when the manager is gone. Reads only what was fixed at start: no lock, no
      /// call into the secrets service.
      pub fn git_hosts(&self, plugin: &str, key: &str) -> Vec<String>;
  }

  // crates/server/src/secrets/mod.rs
  impl Inner {
      /// The hosts git is given the secret `key` of `plugin` for, from the manager's view;
      /// empty without one. Takes no lock.
      fn git_hosts(&self, plugin: &str, key: &str) -> Vec<String>;
      /// One plugin's secrets as the overview shows them: each declared secret's status, with
      /// what `found` holds for it and the hosts git is given it for. Called under the caller's
      /// `found` guard, with the map that guard holds; it never locks `found` (a
      /// `std::sync::Mutex`: a second lock would hang) nor any other lock. Its calls take none:
      /// `self.git_hosts`, `Found::shown`, `origin_of` and `Declared::status`.
      fn plugin_secrets(&self, plugin: &Plugin, sources: Vec<Option<Source>>, found: &HashMap<Consumer, Found>, unusable: Option<&str>) -> PluginSecrets;
  }

  // crates/core/src/secrets.rs, in `SecretStatus` after `checked_at`:
  /// The hosts git is given this secret for: those its plugin holds whose `[provides.host]
  /// git` names it. Empty for none. An older client ignores it.
  #[serde(default)]
  pub git_hosts: Vec<String>,
  ```
- Test helper (`common/hosts.rs`): `pub async fn manager_with_secrets(store: &Store, bus: &EventBus, home: &Path, scratch: &Path, plugins: Vec<LoadedPlugin>) -> (PluginManager, SecretsService)`, through `PluginManager::start_with_secrets` with the config of `manager`, its closure making `SecretsService::new(&Paths { home: home.to_path_buf() }, plugins, CommandFinder::new(vec![scratch.to_path_buf()]), bus.clone(), Some(view))` and answering `(Arc::new(service.clone()), service)`, as `crates/smithagentsd/src/main.rs`' `start_plugins` wires them (`home` the test's own scratch home, never the real one).

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/host_plugins.rs`:

  ```rust
  /// `key`'s status among plugin `plugin`'s secrets in `overview`.
  fn secret<'a>(overview: &'a SecretsOverview, plugin: &str, key: &str) -> &'a SecretStatus;

  #[tokio::test]
  async fn a_secret_says_the_hosts_git_is_given_it_for() {
      let fx = Fx::start_with_secrets(vec![
          ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
          ("beta", "Beta Host", role(&[HOST, "git.example.org"]), Origin::Builtin),
          ("plain", "Plain Host", role_without_git(&["git.example.net"]), Origin::Builtin),
      ]).await;
      let overview = fx.secrets().overview().await;
      assert_eq!(secret(&overview, "alpha", "token").git_hosts, [HOST]);
      assert_eq!(secret(&overview, "beta", "token").git_hosts, ["git.example.org"]);
      assert_eq!(secret(&overview, "plain", "token").git_hosts, Vec::<String>::new());
      // The plugin's own status says the same hosts.
      assert_eq!(fx.status("beta").await.git_hosts, ["git.example.org"]);
  }

  #[test]
  fn a_secret_s_status_from_an_older_daemon_reads_no_hosts() {
      let older = r#"{"key":"token","label":"Token","help":null,"origin":{"kind":"none"},"state":"unchecked","message":null,"checked_at":null}"#;
      let status: SecretStatus = serde_json::from_str(older).unwrap();
      assert!(status.git_hosts.is_empty());
  }
  ```
  `Fx::start_with_secrets` is `Fx::start` over `manager_with_secrets`, keeping the service (`Fx::secrets()`). In `crates/server/src/secrets/mod.rs`' tests, a service made with `view: None` answers `git_hosts` empty for every secret (one assertion in an existing overview test).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --test host_plugins`: FAIL.

- [ ] **Step 3: Implement** the member, the view's call, the claims' method, the service's lines, the literals and the history line; `contractgen -- generate`.

- [ ] **Step 4: Run them and see them pass** — the same command; `--lib secrets`, `--lib sign_ins`, `--test secrets`, `--test secrets_api`, `--test secret_providers`; `nice -n 10 cargo test -p smithagents-core --features schema --lib secrets`; `nice -n 10 cargo fmt --all --check`; CLIPPY(`smithagents-core`, `smithagents-server`, `smithagents-app`) (exits 0, no `error` line; then the six counted); `contractgen -- check`.

- [ ] **Step 5: Commit** — `feat(server): a secret's status says the hosts git is given it for`.

### Task 5: A repository's host, `GET /v1/repos/hosts`

**Files:**
- Create: `crates/core/src/hosts.rs` — `RepoHostState`, `RepoHost`. Modify: `crates/core/src/lib.rs` — `pub mod hosts;` in name order; the history line gains `; a repository's host (GET /v1/repos/hosts)`.
- Modify: `crates/server/src/repo_identity.rs` — `IdentityRead`, `read_identity`; the private `names` reads through it. Its two debug lines move into `read_identity` and say what is true for both callers, by the repository's id only: `the remote of a repository could not be read` and `the remote of a repository was not read in time` (no longer `…, so it is skipped`, since `host_of` does not skip it); the phrases its tests assert (`could not be read`, `was not read in time`, one line per repository id) are kept, its existing tests are unchanged, and it gains one (`an_origin_holding_a_hidden_character_is_read_as_hidden`, below). `read_identity` answers `Hidden` for an identity holding a character `text::hidden` names (`remote_identity` itself is unchanged); `names` treats `Hidden` as no match, as it treats `NoRemote`, so such an `origin` matches no record in D6's links either, which no test of the file has.
- Modify: `crates/server/src/plugins/hosts.rs` — `HostHolder` gains `pull_request` (from `Manifest::pull_request_binding`, at `decide`).
- Create: `crates/server/src/hosts.rs` — `host_of`, `repo_hosts`, `repo_hosts_within`, the sentences. Modify: `crates/server/src/lib.rs` — `pub mod hosts;` in name order.
- Create: `crates/server/src/api/hosts.rs` — the handler `repo_hosts`. Modify: `crates/server/src/api/mod.rs` (shared) — `mod hosts;` and `#[allow(unused_imports)] use hosts::*;` in name order among the handler modules; `.route("/v1/repos/hosts", get(repo_hosts))` after `/v1/repos/match`.
- Create: `crates/client/src/api/hosts.rs` — `Client::repo_hosts`. Modify: `crates/client/src/api/mod.rs` — `pub mod hosts;` in name order.
- Modify: `tools/contractgen/src/lib.rs` — a new line `use smithagents_core::hosts::{RepoHost, RepoHostState};` beside the other `use smithagents_core::<module>::{..}` lines (`wire_types!` lists bare names), and `RepoHost`, `RepoHostState` in `wire_types!` in name order; generate.
- Modify: `crates/server/tests/common/hosts.rs` — `Api` (with `get`), `api`, `add_repo`, `add_folder`, `repository`, `synced`; `HostPlugin` gains its records, `set_records` and `refuse_syncs`.
- Create: `crates/server/tests/repo_hosts.rs`. Modify: `crates/client/tests/e2e.rs` (one test at its end).

**Interfaces:**
- Consumes: `git::origin_url`, `remote_identity`, `READS_AT_ONCE`, `REMOTE_READ_TIMEOUT`, `ALL_REMOTES_TIMEOUT`, `PluginManager::{host_holder, get, link_keys}`, `ManagerError::UnknownRecord`, `PluginState`, `Repo::is_plain`, `Store::list_repos`.
- Produces:
  ```rust
  // crates/core/src/hosts.rs
  //! A repository's git host and the plugin that serves it; an agent's pull request.

  /// Where a repository's host stands.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(rename_all = "snake_case")]
  pub enum RepoHostState { Ready, PluginOff, Unavailable, NoPlugin, NoRemote, Unreadable }

  /// One repository with source control, as `GET /v1/repos/hosts` lists it.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct RepoHost {
      pub repo_id: RepoId,
      /// `<host>/<path>` in lower case, as `origin` names it; `None` for `no_remote` and `unreadable`.
      pub identity: Option<String>,
      /// The holder of the host, for `ready`, `plugin_off` and `unavailable`.
      pub plugin_id: Option<String>,
      pub plugin_name: Option<String>,
      pub state: RepoHostState,
      /// The state's sentence (for `no_remote`, one of two); `None` for `ready`.
      pub message: Option<String>,
      /// The holder's role binds `pull_request`. False unless `ready`.
      pub pull_requests: bool,
      /// The bound action's resource has the record the id rule finds. False unless `ready`.
      pub listed: bool,
  }

  // crates/server/src/repo_identity.rs
  /// What a repository's `origin` names.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub(crate) enum IdentityRead {
      /// `remote_identity`'s answer.
      Identity(String),
      /// No source control, no `origin`, or one that names no hosted repository.
      NoRemote,
      /// An `origin` whose identity holds a hidden character: it is not shown as it is.
      Hidden,
      /// git could not read it, or not before `until`.
      Unreadable,
  }
  /// `repo`'s `origin` read until `until`; git is not started for a repository without
  /// source control, nor once `until` has passed. An identity holding a hidden character is
  /// `Hidden`. A debug line names the repository's id only.
  pub(crate) async fn read_identity(repo: &Repo, until: Instant) -> IdentityRead;

  // crates/server/src/plugins/hosts.rs, in `HostHolder`:
  /// The action `[provides.host] pull_request` binds, when the role has one.
  pub pull_request: Option<PullRequestBinding>,

  // crates/server/src/hosts.rs
  //! A repository's git host and the plugin that serves it: one resolution, which every route
  //! that needs a repository's host calls. It names no provider.
  pub const NO_REMOTE: &str = "This repository has no remote named origin on a host.";
  pub const REMOTE_UNREADABLE: &str = "This repository's remote could not be read in time.";
  /// `no_remote`'s sentence for an `origin` holding a hidden character.
  pub const REMOTE_HIDDEN: &str = "This repository's remote named origin holds a character that is not shown, such as a zero-width space, so its host cannot be read. Set origin to its plain address, then try again.";
  /// `repo`'s host: its `origin` read for at most `REMOTE_READ_TIMEOUT`.
  pub async fn host_of(plugins: &PluginManager, repo: &Repo) -> RepoHost;
  /// Every repository with source control, in `Store::list_repos`' order, each as `host_of`
  /// reads it: at most `READS_AT_ONCE` at a time, each for at most `REMOTE_READ_TIMEOUT`, all
  /// ending `ALL_REMOTES_TIMEOUT` after the first starts.
  ///
  /// # Errors
  ///
  /// The store's, listing the repositories.
  pub async fn repo_hosts(store: &Store, plugins: &PluginManager) -> Result<Vec<RepoHost>, StoreError>;
  /// `repo_hosts` with its two limits given.
  pub(crate) async fn repo_hosts_within(store: &Store, plugins: &PluginManager, limit: Duration, overall: Duration) -> Result<Vec<RepoHost>, StoreError>;

  // crates/server/src/api/hosts.rs
  pub(super) async fn repo_hosts(State(s): State<AppState>) -> Result<Json<Vec<RepoHost>>, ApiError>;

  // crates/client/src/api/hosts.rs
  impl Client {
      /// `GET /v1/repos/hosts`: each repository with source control, its host and the plugin
      /// that serves it.
      ///
      /// # Errors
      ///
      /// The daemon's refusal, or the transport's.
      pub async fn repo_hosts(&self) -> Result<Vec<RepoHost>, ClientError>;
  }
  ```
  The resolution, in one private `host_until(plugins, repo, until) -> RepoHost`: read the identity (`Unreadable` → `unreadable`, `REMOTE_UNREADABLE`; `NoRemote` → `no_remote`, `NO_REMOTE`; `Hidden` → `no_remote`, `REMOTE_HIDDEN`; each with `identity: None`); its host is the identity up to its first `/`; no holder → `no_plugin`, `No plugin serves <host>.`; the holder's status (`get`, read once): `enabled` false → `plugin_off`, `<name> serves <host> and is turned off. Turn on <name> to open pull requests and clone with its sign-in.`; then by `state`, matched exhaustively (Decision 3): `Ready` → `ready` with `pull_requests` = the holder binds one and `listed` = `link_keys(<holder>, <binding's resource>, <identity>)` is `Ok` with `repository == Some(<identity>)` (an `Err(UnknownRecord)`, a repository the holder does not list, is not listed and logs nothing; any other `Err` is not listed, with a debug line naming the plugin's id only); `Disabled` → `plugin_off`; `NeedsAuth`, `NeedsSettings`, `NeedsSetup`, `Failed`, `LoadFailed` → `unavailable`, `<name> cannot run now: <that state's message>`. `<name>` is the status's `name`. No line logs an identity, an address or a path.

- [ ] **Step 1: Write the failing tests.** In `crates/server/tests/repo_hosts.rs`, through the router (`Api::get("/v1/repos/hosts")`):

  ```rust
  //! A repository's git host: each repository's `origin`, made by the test with `git init` in
  //! its own folder (a made-up address, never fetched from), and a plugin of the test's own.
  mod common;

  const PLUG: &str = "hostplug";

  #[tokio::test]
  async fn each_repository_with_source_control_reads_its_host_in_list_order() {
      let fx = Fx::start(vec![(PLUG, "Host Plug", role(&[HOST]), Origin::Builtin)]).await;
      fx.plugin.set_records("repos", vec![repository("git.example.com/octo/alpha", "git.example.com/octo/alpha")]);
      fx.synced(PLUG, "repos").await;
      let alpha = fx.repo("alpha", Some("https://Git.Example.com/Octo/Alpha.git")).await;
      let beta = fx.repo("beta", Some("git@git.example.com:octo/beta.git")).await;
      let gamma = fx.repo("gamma", Some("https://git.example.org/team/gamma.git")).await;
      let delta = fx.repo("delta", Some(&alpha.path.display().to_string())).await;
      let epsilon = fx.repo("epsilon", None).await;
      fx.folder("zeta").await; // no source control: not listed
      let (status, body) = fx.api.get("/v1/repos/hosts").await;
      assert_eq!(status, 200);
      let ready = |repo: &Repo, identity: &str, listed: bool| json!({
          "repo_id": repo.id.to_string(), "identity": identity, "plugin_id": PLUG,
          "plugin_name": "Host Plug", "state": "ready", "message": null,
          "pull_requests": true, "listed": listed,
      });
      let none = |repo: &Repo, identity: Option<&str>, state: &str, message: &str| json!({
          "repo_id": repo.id.to_string(), "identity": identity, "plugin_id": null,
          "plugin_name": null, "state": state, "message": message,
          "pull_requests": false, "listed": false,
      });
      assert_eq!(body, json!([
          ready(&alpha, "git.example.com/octo/alpha", true),
          ready(&beta, "git.example.com/octo/beta", false),
          none(&gamma, Some("git.example.org/team/gamma"), "no_plugin", "No plugin serves git.example.org."),
          none(&delta, None, "no_remote", "This repository has no remote named origin on a host."),
          none(&epsilon, None, "no_remote", "This repository has no remote named origin on a host."),
      ]));
      // The one function the routes share reads one repository the same.
      let one = smithagents_server::hosts::host_of(&fx.manager, &beta).await;
      assert_eq!(serde_json::to_value(one).unwrap(), body[1]);
  }

  #[tokio::test]
  async fn a_turned_off_holder_reads_plugin_off_and_no_one_takes_over() {
      let fx = Fx::start(vec![
          ("alpha", "Alpha Host", role(&[HOST]), Origin::Builtin),
          ("beta", "Beta Host", role(&[HOST]), Origin::Builtin),
      ]).await;
      fx.manager.set_enabled("alpha", false).await.unwrap();
      let repo = fx.repo("alpha", Some("https://git.example.com/octo/alpha.git")).await;
      let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
      assert_eq!(
          (host.state, host.plugin_id.as_deref(), host.message.as_deref(), host.pull_requests, host.listed),
          (RepoHostState::PluginOff, Some("alpha"),
           Some("Alpha Host serves git.example.com and is turned off. Turn on Alpha Host to open pull requests and clone with its sign-in."),
           false, false)
      );
  }

  #[tokio::test]
  async fn a_holder_that_cannot_run_reads_unavailable_with_its_sentence() {
      // A refused sign-in: the holder is held in needs_auth.
      let fx = Fx::start(vec![(PLUG, "Host Plug", role(&[HOST]), Origin::Builtin)]).await;
      fx.plugin.refuse_syncs();
      fx.synced(PLUG, "repos").await;
      let PluginState::NeedsAuth { message, .. } = fx.status(PLUG).await.state else { panic!("not held") };
      let repo = fx.repo("alpha", Some("https://git.example.com/octo/alpha.git")).await;
      let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
      assert_eq!((host.state, host.message), (RepoHostState::Unavailable, Some(format!("Host Plug cannot run now: {message}"))));
      assert_eq!((host.pull_requests, host.listed), (false, false));
      // A holder that did not load.
      let failed = Fx::start_loaded(vec![LoadedPlugin {
          backend: Err("the component could not be read".into()),
          ..loaded(&host_manifest(PLUG, "Host Plug", &role(&[HOST])), Origin::Builtin, &Arc::new(HostPlugin::default()))
      }]).await;
      let PluginState::LoadFailed { message } = failed.status(PLUG).await.state else { panic!("loaded") };
      let repo = failed.repo("alpha", Some("https://git.example.com/octo/alpha.git")).await;
      let host = smithagents_server::hosts::host_of(&failed.manager, &repo).await;
      assert_eq!(host.message, Some(format!("Host Plug cannot run now: {message}")));
  }

  #[tokio::test]
  async fn a_holder_that_binds_no_pull_request_is_ready_without_them() {
      let fx = Fx::start(vec![(PLUG, "Host Plug", "[provides.host]\nhosts = [\"git.example.com\"]\n".into(), Origin::Builtin)]).await;
      fx.plugin.set_records("repos", vec![repository("git.example.com/octo/alpha", "git.example.com/octo/alpha")]);
      fx.synced(PLUG, "repos").await;
      let repo = fx.repo("alpha", Some("https://git.example.com/octo/alpha.git")).await;
      let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
      assert_eq!((host.state, host.pull_requests, host.listed), (RepoHostState::Ready, false, false));
  }

  #[tokio::test]
  async fn the_id_rule_lists_a_record_only_by_its_lower_case_identity() {
      let fx = Fx::start(vec![(PLUG, "Host Plug", role(&[HOST]), Origin::Builtin)]).await;
      fx.plugin.set_records("repos", vec![
          repository("git.example.com/octo/alpha", "Git.Example.com/Octo/Alpha"), // value in mixed case: listed
          repository("git.example.com/Octo/Beta", "git.example.com/octo/beta"),   // id not lower case: not listed
          repository("git.example.com/octo/gamma", "git.example.com/octo/other"), // another repository: not listed
      ]);
      fx.synced(PLUG, "repos").await;
      for (name, listed) in [("alpha", true), ("beta", false), ("gamma", false)] {
          let repo = fx.repo(name, Some(&format!("https://git.example.com/octo/{name}.git"))).await;
          let host = smithagents_server::hosts::host_of(&fx.manager, &repo).await;
          assert_eq!((host.state, host.listed), (RepoHostState::Ready, listed), "{name}");
      }
  }
  ```
  with a local `Fx` over the helpers (`start`, `start_loaded`, `repo(name, origin)` = `add_repo` in the test's temporary folder with `created_at` one second after the previous repository's, `folder(name)` = `add_folder`, `synced`, `status`, and `api`), and the helpers in `common/hosts.rs`:
  ```rust
  /// A record of a `repos` resource: id `id`, its `repository` field `value`.
  pub fn repository(id: &str, value: &str) -> Item; // Item::new(id, id).with_fields(json!({"repository": value}))
  /// `run_due`, then `sync_now` (a `Busy` answer is a sync already running), then `run_due`
  /// again. The first wait ends every run already started (a resource never synced is due at
  /// once, and turning a plugin on makes every resource due), so the forced run reads what
  /// the test set before it, never an answer read earlier.
  pub async fn synced(manager: &PluginManager, plugin: &str, resource: &str);
  /// A git repository at `dir` (`common::init_repo`), its `origin` set when given, stored with
  /// source control on `main` and `created_at`.
  pub async fn add_repo(store: &Store, dir: &Path, origin: Option<&str>, created_at: DateTime<Utc>) -> Repo;
  /// A folder stored with no source control.
  pub async fn add_folder(store: &Store, dir: &Path, created_at: DateTime<Utc>) -> Repo;
  /// The daemon's routes over `manager`, behind its token, in an `AppState` built as
  /// `plugin_actions.rs`' `api_on` builds one (`sign_ins: None`); `get` answers the status
  /// and the JSON.
  pub struct Api { /* state: AppState, _home: TempDir */ }
  pub fn api(store: &Store, bus: &EventBus, manager: &PluginManager) -> Api;
  ```
  `HostPlugin` gains `records: Mutex<BTreeMap<String, Vec<Item>>>` and `set_records(&self, resource: &str, items: Vec<Item>)`: each resource's sync answers what the test set as one complete listing, `SyncPage::new(items).with_done(true).with_snapshot_complete(true)`, so a later `set_records` replaces what was stored: a sync removes a record the plugin no longer returns only when its last page is both done and a complete snapshot (`SyncPage::new` sets neither), and `a_record_whose_id_is_not_lower_case_is_refused_as_not_listed` (Task 6) needs the old record gone. `HostPlugin::refuse_syncs(&self)` makes every later sync answer `PluginError::Auth { message: "the token was rejected".into() }`.

  In `crates/server/src/hosts.rs`' `#[cfg(test)] mod tests`, over a `PluginManager` started with no plugin (its finder `CommandFinder::new(vec![<the test's own empty folder>])`), repositories made as `repo_identity.rs`' tests make them (an `[include]` of a FIFO made with `mkfifo`, which git opens and nobody writes):
  ```rust
  #[tokio::test]
  async fn a_remote_that_does_not_answer_reads_unreadable_in_its_time() {
      // `stuck` includes the FIFO; `fine` has origin https://git.example.org/team/fine.git.
      let began = std::time::Instant::now();
      let hosts = ending("the reads", repo_hosts_within(&store, &manager, Duration::from_millis(300), Duration::from_secs(5))).await.unwrap();
      assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
      assert_eq!((hosts[0].state, hosts[0].identity.as_deref(), hosts[0].message.as_deref()), (RepoHostState::Unreadable, None, Some(REMOTE_UNREADABLE)));
      assert_eq!(hosts[1].state, RepoHostState::NoPlugin);
  }

  #[tokio::test]
  async fn the_reads_end_together_at_their_overall_limit() {
      // Three repositories whose remote never answers, each with a limit of 5 s, all of 500 ms.
      let began = std::time::Instant::now();
      let hosts = ending("the reads", repo_hosts_within(&store, &manager, Duration::from_secs(5), Duration::from_millis(500))).await.unwrap();
      assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
      assert!(hosts.iter().all(|h| h.state == RepoHostState::Unreadable), "{hosts:?}");
  }

  #[tokio::test]
  async fn a_folder_without_source_control_reads_no_remote_and_runs_no_git() {
      // A plain repository row whose path does not exist: git would fail on it; host_of answers no_remote.
      let host = host_of(&manager, &plain).await;
      assert_eq!((host.state, host.message.as_deref()), (RepoHostState::NoRemote, Some(NO_REMOTE)));
  }

  #[tokio::test]
  async fn an_origin_holding_a_hidden_character_reads_no_remote_with_its_own_sentence() {
      // `joined`: a repository the test makes, its origin https://git.example.com/octo/al\u{200b}pha.git.
      let host = host_of(&manager, &joined).await;
      assert_eq!((host.state, host.identity.as_deref(), host.message.as_deref()), (RepoHostState::NoRemote, None, Some(REMOTE_HIDDEN)));
  }
  ```
  (`ending` bounds a read at 30 s, as `repo_identity.rs`' tests' does.)

  In `crates/server/src/repo_identity.rs`' tests, beside the others that make a repository with an `origin`:
  ```rust
  #[tokio::test]
  async fn an_origin_holding_a_hidden_character_is_read_as_hidden() {
      // `joined` and `plain` are repositories made as the file's other `origin` tests make one:
      // `joined`'s origin https://git.example.com/octo/al\u{200b}pha.git, `plain`'s
      // https://git.example.com/octo/alpha.git.
      let until = Instant::now() + Duration::from_secs(30);
      assert_eq!(read_identity(&joined, until).await, IdentityRead::Hidden);
      // Another, whose origin is the plain address, reads its identity.
      assert_eq!(read_identity(&plain, until).await, IdentityRead::Identity("git.example.com/octo/alpha".into()));
  }
  ```

  In `crates/client/tests/e2e.rs`, against the real daemon with its stand-ins:
  ```rust
  #[tokio::test]
  async fn a_repository_s_host_is_read_through_the_client() {
      // The daemon has no plugin for git.example.com; the address is made up and never contacted.
      let repo = /* init_repo, git remote add origin https://git.example.com/octo/alpha.git, add_repo(.., AddSourceControl::Git) */;
      assert_eq!(client.repo_hosts().await.unwrap(), vec![RepoHost {
          repo_id: repo.id, identity: Some("git.example.com/octo/alpha".into()), plugin_id: None, plugin_name: None,
          state: RepoHostState::NoPlugin, message: Some("No plugin serves git.example.com.".into()),
          pull_requests: false, listed: false,
      }]);
  }
  ```
  bounded and started as `an_agent_starts_from_a_local_branch_and_nothing_runs` is (`bounded(TEST_DEADLINE, ..)`, `FakeClaude`, `ensure`).

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --test repo_hosts`: FAIL (no route, no module).

- [ ] **Step 3: Implement** the core module, `read_identity` (with `names` through it), the holder's member, the service module, the handler and route, the client's call, the helpers; `contractgen -- generate`.

- [ ] **Step 4: Run them and see them pass** — the same command; `--lib hosts`, `--lib repo_identity`, `--test host_plugins`, `--test record_links`, `--test route_tokens`; `nice -n 10 cargo test -p smithagents-client --test e2e a_repository_s_host_is_read_through_the_client`; `nice -n 10 cargo test -p smithagents-core --features schema --lib hosts`; `nice -n 10 cargo test -p contractgen`; `nice -n 10 cargo fmt --all --check`; CLIPPY(`smithagents-core`, `smithagents-server`, `smithagents-client`, `contractgen`) (exits 0, no `error` line; then the six counted); `contractgen -- check`.

- [ ] **Step 5: Commit** — `feat(server): a repository's git host, GET /v1/repos/hosts`.

### Task 6: An agent's pull request, drafted (`GET /v1/agents/{id}/pull-request`)

**Files:**
- Modify: `crates/core/src/hosts.rs` — `ClosesIssue`, `PullRequestDraft`, `MAX_PULL_REQUEST_TITLE_CHARS`, `MAX_DRAFT_BODY_BYTES`, `MAX_CLOSES_TITLE_CHARS`. Modify: `crates/core/src/lib.rs` — the history line gains `; an agent's pull request, drafted and started (GET and POST /v1/agents/{id}/pull-request)` (Task 7 adds no words to it).
- Modify: `crates/server/src/hosts.rs` — `HostCode` (ten codes), `HostRefusal`, `PullRequestChecked`, `check_pull_request`, the private draft helpers and their unit tests.
- Modify: `crates/server/src/service/error.rs` (shared) — `ServiceError::Host(HostRefusal)` after `Container`, in `logged()` and `status_and_code()`.
- Modify: `crates/server/src/api/hosts.rs` — the handler `agent_pull_request_draft`, and the private `async fn sign_in_rows(s: &AppState) -> Vec<SignIn>` (awaited: `SignInService::overview` is async). Modify: `crates/server/src/api/mod.rs` — `.route("/v1/agents/{id}/pull-request", get(agent_pull_request_draft))` beside the other `/v1/agents/{id}/…` routes.
- Modify: `crates/client/src/api/hosts.rs` — `Client::agent_pull_request_draft`.
- Modify: `tools/contractgen/src/lib.rs` — the `use smithagents_core::hosts::{..}` line gains `ClosesIssue` and `PullRequestDraft`, and `wire_types!` gains both in name order; generate.
- Modify: `crates/server/tests/common/hosts.rs` — `agent_on`, `intent_on`, `criterion`, `issue`, `plugin_row`.
- Create: `crates/server/tests/agent_pull_request.rs`. Modify: `crates/client/tests/e2e.rs` (one test).

**Interfaces:**
- Consumes: `host_of`'s resolution (Task 5), `PluginManager::{host_holder, ticket}`, `Store::{get_agent, get_repo, get_intent}`, `Intent::{feedback_origin, content, base_branch, origin}`, `ItemStatus::Accepted`, `Repo::default_branch`, `SignIn`, `SignInKind::Plugin`, `SignInState::{SignedOut, Refused}`, `SignInService::overview`, `text::{line, keep_lines}`.
- Produces:
  ```rust
  // crates/core/src/hosts.rs
  pub const MAX_PULL_REQUEST_TITLE_CHARS: usize = 256;
  /// What the draft's description is cut to fit, at the end of a line (60 KiB).
  pub const MAX_DRAFT_BODY_BYTES: usize = 61_440;
  pub const MAX_CLOSES_TITLE_CHARS: usize = 200;

  /// The ticket a pull request closes: a record of the holding plugin.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct ClosesIssue {
      pub id: String,
      /// The record's `reference` role value, else its id.
      pub reference: String,
      pub title: String,
  }

  /// `GET /v1/agents/{id}/pull-request`: what the daemon would ask the host's plugin for.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct PullRequestDraft {
      pub agent_id: AgentId,
      /// The repository's identity, `<host>/<path>`.
      pub repository: String,
      pub plugin_id: String,
      pub plugin_name: String,
      pub head: String,
      pub base: String,
      pub title: String,
      pub body: String,
      pub draft: bool,
      pub closes: Option<ClosesIssue>,
  }

  // crates/server/src/hosts.rs
  /// Why an agent's pull request is refused: its code on the wire and its HTTP status.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum HostCode {
      NoBranch, IdeaPullRequest, NoRemote, RemoteUnreadable, NoHostPlugin, HostPluginOff,
      HostUnavailable, HostOpensNoPullRequests, HostSignedOut, RepositoryNotListed,
  }
  impl HostCode {
      pub const ALL: [HostCode; 10];
      /// `no_branch`, `idea_pull_request`, `no_remote`, `remote_unreadable`, `no_host_plugin`,
      /// `host_plugin_off`, `host_unavailable`, `host_opens_no_pull_requests`, `host_signed_out`,
      /// `repository_not_listed`.
      pub fn code(self) -> &'static str;
      /// 409 for each.
      pub fn status(self) -> StatusCode;
  }

  /// A refusal and its sentence. `Debug` prints the code only: a sentence may name a
  /// repository or a plugin's own words.
  #[derive(Clone, PartialEq, Eq)]
  pub struct HostRefusal { pub code: HostCode, pub sentence: String }
  impl HostRefusal { pub fn new(code: HostCode, sentence: impl Into<String>) -> HostRefusal; }

  /// The draft, and what the start needs of the holder.
  #[derive(Debug, Clone, PartialEq, Eq)]
  #[non_exhaustive]
  pub struct PullRequestChecked {
      pub draft: PullRequestDraft,
      pub binding: PullRequestBinding,
  }

  /// Agent `agent`'s pull request drafted, after the checks in this order: `agent_not_found`, `no_branch`, `idea_pull_request`, the
  /// repository's host (`host_of`'s states but `ready`), `host_opens_no_pull_requests`,
  /// `host_signed_out` (the holder's row in `sign_ins`, when it has one, reads `signed_out`
  /// or `refused`), `repository_not_listed`. Runs git only to read `origin`; changes nothing.
  ///
  /// # Errors
  ///
  /// `ServiceError::AgentNotFound`, `ServiceError::RepoNotFound`, `ServiceError::Host` with
  /// the first refusal, or the store's.
  pub async fn check_pull_request(store: &Store, plugins: &PluginManager, sign_ins: &[SignIn], agent: AgentId) -> Result<PullRequestChecked, ServiceError>;

  // crates/server/src/service/error.rs, after `Container`:
  /// An agent's pull request is refused: the sentence of the design, logged by its code
  /// only ([`ServiceError::logged`]) since it may name a repository or a plugin's words.
  #[error("{}", .0.sentence)]
  Host(HostRefusal),
  // logged(): Self::Host(r) => Cow::Owned(format!("refused: {}", r.code.code())),
  // status_and_code(): Self::Host(r) => (r.code.status(), r.code.code()),

  // crates/server/src/api/hosts.rs
  pub(super) async fn agent_pull_request_draft(State(s): State<AppState>, Path(raw): Path<String>) -> Result<Json<PullRequestDraft>, ApiError>;

  // crates/client/src/api/hosts.rs
  impl Client {
      /// `GET /v1/agents/{id}/pull-request`: the pull request the daemon would ask for.
      ///
      /// # Errors
      ///
      /// The daemon's refusal (`ClientError::Api` with its code), or the transport's.
      pub async fn agent_pull_request_draft(&self, agent: AgentId) -> Result<PullRequestDraft, ClientError>;
  }
  ```
  The agent's intent is `intent_id` read with `get_intent` (an id the store no longer has reads as no intent); `idea_pull_request` answers when `intent.feedback_origin()` has an `idea`. The checks map `host_of`'s states one to one, in a private `fn refusal_of(host: &RepoHost) -> Option<HostRefusal>`: `ready` → `None`; `no_remote` → `NoRemote`, `unreadable` → `RemoteUnreadable`, `no_plugin` → `NoHostPlugin`, `plugin_off` → `HostPluginOff`, `unavailable` → `HostUnavailable`, each with `RepoHost::message` (`unwrap_or_default()`; every state but `ready` has one), matched exhaustively. The host's name in `host_opens_no_pull_requests` is the identity up to its first `/`. The holder's row in `host_signed_out` is the first of `sign_ins` whose `kind` is `SignInKind::Plugin` and whose `plugin_id` is the holder's; its sentence ends with the row's `message`, else `signed out` or `refused`. A repository the store no longer has is `ServiceError::RepoNotFound`.

  The draft, by three private helpers in `crates/server/src/hosts.rs` (each unit-tested): `draft_title(intent_title: Option<&str>, head: &str) -> String` (`text::line` at `MAX_PULL_REQUEST_TITLE_CHARS`; `None` or empty after it → `Changes from <head>`, itself through `text::line` at the same bound), `draft_body(criteria: &[&str]) -> String` (empty for none; else `## Acceptance criteria\n\n` and `- <criterion>\n` each, through `text::keep_lines`, then, when over `MAX_DRAFT_BODY_BYTES`, cut after the last `\n` at or before that byte), and the closes rule: when the binding has `closes` and the intent's origin is `IntentOrigin::Record` of the holder, of that resource, `plugins.ticket(holder, resource, id)` answers `Ok` whose `repository`, lower-cased here (`ticket` gives the value as the plugin wrote it), is the identity (`ticket.repository.map(|r| r.to_lowercase()) == Some(identity)`): `ClosesIssue { id, reference: <reference, else id>, title: text::line(title, MAX_CLOSES_TITLE_CHARS) }`; else `None` (an `Err` of any kind too). `head` is the agent's branch; `base` the intent's `base_branch`, else `repo.default_branch()` (`unwrap_or_default()`: a repository without source control was refused `no_remote`); `draft` false; `plugin_name` the holder's status's `name`.

  The handler: `agent_id(&raw)?`, then `check_pull_request(&s.store, &s.plugins, &sign_in_rows(&s).await, id)`; `sign_in_rows` is `overview().await.sign_ins` of `s.sign_ins`, empty when `None`. It logs nothing.
- Test helpers (`common/hosts.rs`): `agent_on(store, repo: &Repo, worktree: &Path, branch: Option<&str>, intent: Option<IntentId>) -> Agent` (inserted; the literal of `record_links.rs`' `agent_at`, with `delivery: None` and `sandbox: None`); `intent_on(store, repo: &Repo, title: &str, criteria: Vec<Item>, base_branch: Option<&str>, origin: Option<IntentOrigin>) -> Intent` (inserted with its first version; the literal of `record_links.rs`' `intent_from`); `criterion(text: &str, status: ItemStatus) -> Item`; `issue(id: &str, reference: &str, title: &str, repository: &str) -> Item` (a record of `issues`: `status` `open`, its `repository` and `reference` fields); `plugin_row(plugin: &str, state: SignInState, message: Option<&str>) -> SignIn` (kind `Plugin`, id `plugin:<plugin>`, `plugin_id: Some(plugin.into())`, `name` the plugin's id, `state` and `message` as given, every other member empty or `None`). `HOST`'s test plugin's `issues` resource gains the field `{ key = "reference", label = "Reference", type = "text", role = "reference" }` in `host_manifest` (Task 1's BASE is unchanged; the helper's manifest is its own copy).

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/agent_pull_request.rs`:

  ```rust
  //! An agent's pull request: drafted from its intent and refused in the design's order, over
  //! a plugin of the test's own for `git.example.com` and repositories the test makes.
  mod common;

  const ALPHA: &str = "git.example.com/octo/alpha";
  const ORIGIN: &str = "https://git.example.com/octo/alpha.git";

  /// A ready holder `hostplug` ("Host Plug") whose `repos` lists `repository(ALPHA, ALPHA)` and
  /// whose `issues` lists `issue("git.example.com/octo/alpha#7", "#7", "Parser crashes on an
  /// empty file", ALPHA)`, both synced, over a repository whose origin is ORIGIN. Each test
  /// makes its own agent.
  async fn ready() -> Fx;

  #[tokio::test]
  async fn the_draft_is_made_of_the_agent_s_intent() {
      let fx = ready().await;
      let intent = fx.intent("Parser reads an empty file", vec![
          criterion("An empty file reads as no records.", ItemStatus::Accepted),
          criterion("A dropped one.", ItemStatus::Dropped),
          criterion("The error names the file.", ItemStatus::Accepted),
      ], Some("release"), Some(fx.record("issues", "git.example.com/octo/alpha#7"))).await;
      let agent = fx.agent(Some("agent/mercury-1a2b3c4d"), Some(intent.id)).await;
      let (status, body) = fx.api.get(&format!("/v1/agents/{}/pull-request", agent.id)).await;
      assert_eq!(status, 200, "{body}");
      assert_eq!(body, json!({
          "agent_id": agent.id.to_string(), "repository": ALPHA,
          "plugin_id": "hostplug", "plugin_name": "Host Plug",
          "head": "agent/mercury-1a2b3c4d", "base": "release",
          "title": "Parser reads an empty file",
          "body": "## Acceptance criteria\n\n- An empty file reads as no records.\n- The error names the file.\n",
          "draft": false,
          "closes": { "id": "git.example.com/octo/alpha#7", "reference": "#7", "title": "Parser crashes on an empty file" },
      }));
  }

  #[tokio::test]
  async fn an_agent_without_an_intent_drafts_changes_from_its_branch() {
      let fx = ready().await;
      let agent = fx.agent(Some("agent/mercury-1a2b3c4d"), None).await;
      let draft = check(&fx, agent.id).await.unwrap().draft;
      assert_eq!(
          (draft.title.as_str(), draft.body.as_str(), draft.base.as_str(), draft.closes),
          ("Changes from agent/mercury-1a2b3c4d", "", "main", None)
      );
  }

  #[tokio::test]
  async fn closes_is_given_only_for_a_ticket_of_the_holder_on_this_repository() {
      let fx = ready().await;
      fx.plugin.set_records("issues", vec![
          issue("git.example.com/octo/alpha#7", "#7", "Parser crashes on an empty file", ALPHA),
          issue("git.example.com/octo/beta#8", "#8", "Elsewhere", "git.example.com/octo/beta"),
          issue("git.example.com/octo/alpha#10", "#10", "Mixed case", "Git.Example.com/Octo/Alpha"),
      ]);
      fx.synced("hostplug", "issues").await;
      for (origin, closes) in [
          (Some(fx.record("issues", "git.example.com/octo/beta#8")), false), // another repository
          (Some(fx.record("issues", "git.example.com/octo/alpha#9")), false), // not stored
          (Some(RecordRef { plugin_id: "other".into(), resource: "issues".into(), id: "git.example.com/octo/alpha#7".into() }), false),
          (None, false),
          (Some(fx.record("issues", "git.example.com/octo/alpha#7")), true),
          (Some(fx.record("issues", "git.example.com/octo/alpha#10")), true), // its value in mixed case
      ] {
          let intent = fx.intent("Title", vec![], None, origin.clone()).await;
          let agent = fx.agent(Some("agent/b"), Some(intent.id)).await;
          let draft = check(&fx, agent.id).await.unwrap().draft;
          assert_eq!(draft.closes.is_some(), closes, "{origin:?}");
      }
  }

  #[tokio::test]
  async fn each_refusal_answers_in_its_order_with_its_sentence() {
      // Each case fails only its own check, through the router: (status, error, message).
      // `remote_unreadable` is `refusal_of`'s unit test: a read that never answers waits 5 s.
      let fx = ready().await;
      let folder = fx.agent(None, None).await;
      assert_eq!(fx.draft_refusal(folder.id).await, (409, "no_branch".into(),
          "This agent works in its folder, with no branch, so there is nothing to open a pull request from.".into()));
      let idea = fx.intent_with_idea().await;
      let agent = fx.agent(Some("agent/idea"), Some(idea.id)).await;
      assert_eq!(fx.draft_refusal(agent.id).await, (409, "idea_pull_request".into(),
          "This agent prepared an idea. Open its pull request from its intent, with Open pull request, which pushes the idea's branch.".into()));
      // `no_branch` comes first: an idea agent with no branch is refused no_branch.
      let both = fx.agent(None, Some(idea.id)).await;
      assert_eq!(fx.draft_refusal(both.id).await.1, "no_branch");
      let elsewhere = fx.agent_in(&fx.repo_with_origin("gamma", Some("https://git.example.org/team/gamma.git")).await, Some("agent/c")).await;
      assert_eq!(fx.draft_refusal(elsewhere.id).await, (409, "no_host_plugin".into(), "No plugin serves git.example.org.".into()));
      let local = fx.agent_in(&fx.repo_with_origin("delta", None).await, Some("agent/d")).await;
      assert_eq!(fx.draft_refusal(local.id).await, (409, "no_remote".into(), "This repository has no remote named origin on a host.".into()));
      let unlisted = fx.agent_in(&fx.repo_with_origin("beta", Some("https://git.example.com/octo/beta.git")).await, Some("agent/e")).await;
      assert_eq!(fx.draft_refusal(unlisted.id).await, (409, "repository_not_listed".into(),
          "git.example.com/octo/beta is not among the repositories Host Plug lists on this runtime. Check Host Plug's settings, then try again.".into()));
      let (status, body) = fx.api.get(&format!("/v1/agents/{}/pull-request", AgentId::new())).await;
      assert_eq!((status, body["error"].as_str()), (404, Some("agent_not_found")));
      let (status, body) = fx.api.get("/v1/agents/not-an-id/pull-request").await;
      assert_eq!((status, body["message"].as_str()), (400, Some("invalid agent id")));
  }

  #[tokio::test]
  async fn a_turned_off_or_unavailable_holder_is_refused_with_its_sentence() {
      let fx = ready().await;
      let agent = fx.agent(Some("agent/a"), None).await;
      fx.manager.set_enabled("hostplug", false).await.unwrap();
      assert_eq!(fx.draft_refusal(agent.id).await, (409, "host_plugin_off".into(),
          "Host Plug serves git.example.com and is turned off. Turn on Host Plug to open pull requests and clone with its sign-in.".into()));
      fx.manager.set_enabled("hostplug", true).await.unwrap();
      fx.plugin.refuse_syncs();
      fx.synced("hostplug", "repos").await;
      let PluginState::NeedsAuth { message, .. } = fx.status("hostplug").await.state else { panic!("not held") };
      assert_eq!(fx.draft_refusal(agent.id).await, (409, "host_unavailable".into(), format!("Host Plug cannot run now: {message}")));
  }

  #[tokio::test]
  async fn a_holder_that_binds_no_pull_request_is_refused() {
      let fx = Fx::ready_with_role("[provides.host]\nhosts = [\"git.example.com\"]\n").await;
      let agent = fx.agent(Some("agent/a"), None).await;
      assert_eq!(fx.draft_refusal(agent.id).await, (409, "host_opens_no_pull_requests".into(),
          "Host Plug serves git.example.com but opens no pull requests.".into()));
  }

  /// The refusal of `agent`'s pull request with the sign-in rows `rows`; `None` when drafted.
  async fn with_rows(fx: &Fx, agent: AgentId, rows: Vec<SignIn>) -> Option<(&'static str, String)> {
      match check_pull_request(&fx.store, &fx.manager, &rows, agent).await {
          Err(ServiceError::Host(r)) => Some((r.code.code(), r.sentence)),
          Err(e) => panic!("{e}"),
          Ok(_) => None,
      }
  }

  #[tokio::test]
  async fn a_signed_out_row_refuses_and_no_row_or_a_signed_in_one_goes_on() {
      let fx = ready().await;
      let agent = fx.agent(Some("agent/a"), None).await;
      let refusal = |rows: Vec<SignIn>| with_rows(&fx, agent.id, rows);
      assert_eq!(refusal(vec![plugin_row("hostplug", SignInState::SignedOut, Some("No token is set."))]).await,
          Some(("host_signed_out", "Host Plug is not signed in on this runtime: No token is set.".to_owned())));
      assert_eq!(refusal(vec![plugin_row("hostplug", SignInState::Refused, None)]).await,
          Some(("host_signed_out", "Host Plug is not signed in on this runtime: refused".to_owned())));
      assert_eq!(refusal(vec![plugin_row("hostplug", SignInState::SignedOut, None)]).await,
          Some(("host_signed_out", "Host Plug is not signed in on this runtime: signed out".to_owned())));
      assert_eq!(refusal(vec![]).await, None);
      assert_eq!(refusal(vec![plugin_row("hostplug", SignInState::SignedIn, None)]).await, None);
      assert_eq!(refusal(vec![plugin_row("other", SignInState::SignedOut, None)]).await, None);
  }

  #[tokio::test]
  async fn a_record_whose_id_is_not_lower_case_is_refused_as_not_listed() {
      let fx = ready().await;
      fx.plugin.set_records("repos", vec![repository("git.example.com/Octo/Alpha", ALPHA)]);
      fx.synced("hostplug", "repos").await;
      let agent = fx.agent(Some("agent/a"), None).await;
      assert_eq!(fx.draft_refusal(agent.id).await.1, "repository_not_listed");
  }
  ```
  (`Fx` holds `store`, `bus`, `manager`, `plugin` (the `Arc<HostPlugin>`) and `api`, over a temporary folder of its own; `fx.synced(plugin, resource)` is `synced(&fx.manager, ..)` and `fx.status(id)` is the plugin's status (`manager.get(id)`, a panic naming the id when absent), as Task 5's `Fx` in `repo_hosts.rs` has them; `fx.agent(branch, intent)` is `agent_on` over the fixture's repository and a worktree folder of its own; `fx.agent_in(repo, branch)` the same over `repo`; `fx.repo_with_origin(name, origin)` is `add_repo` in the test's folder; `Fx::ready_with_role(role)` is `ready()` over another `[provides.host]` table; `fx.intent(title, criteria, base_branch, record: Option<RecordRef>)` is `intent_on` with `record.map(IntentOrigin::Record)`; `check(&fx, id)` is `check_pull_request(&fx.store, &fx.manager, &[], id)`; `draft_refusal(id)` answers the `GET`'s status, `error` and `message`; `intent_with_idea` stores an intent whose origin is `IntentOrigin::Feedback` with an `IdeaPackage`, with the `IdeaPackage` of `crates/server/tests/brief.rs`' `idea(false, false, false)`; `fx.record(resource, id)` is a `RecordRef` of `hostplug`.)

  In `crates/server/src/hosts.rs`' tests:
  ```rust
  #[test]
  fn the_title_is_one_line_and_falls_back_to_the_branch() {
      assert_eq!(draft_title(Some("  Parser\nreads  "), "agent/a"), "Parser reads");
      assert_eq!(draft_title(Some("\u{200b}\u{fe0f}"), "agent/a"), "Changes from agent/a");
      assert_eq!(draft_title(None, "agent/a"), "Changes from agent/a");
      assert_eq!(draft_title(Some(&"t".repeat(300)), "agent/a").chars().count(), MAX_PULL_REQUEST_TITLE_CHARS);
  }

  #[test]
  fn the_body_lists_the_criteria_and_is_cut_at_a_line_s_end() {
      assert_eq!(draft_body(&[]), "");
      assert_eq!(draft_body(&["One", "Two\u{200d}"]), "## Acceptance criteria\n\n- One\n- Two \n");
      let long = "c".repeat(1_000);
      let many: Vec<&str> = std::iter::repeat(long.as_str()).take(70).collect();
      let body = draft_body(&many);
      assert!(body.len() <= MAX_DRAFT_BODY_BYTES, "{}", body.len());
      assert!(body.ends_with(&format!("- {long}\n")));
  }

  #[test]
  fn each_host_state_but_ready_is_its_refusal() {
      let host = |state: RepoHostState, message: Option<&str>| RepoHost {
          repo_id: RepoId::new(), identity: None, plugin_id: None, plugin_name: None,
          state, message: message.map(Into::into), pull_requests: false, listed: false,
      };
      assert_eq!(refusal_of(&host(RepoHostState::Ready, None)), None);
      for (state, code) in [
          (RepoHostState::NoRemote, HostCode::NoRemote),
          (RepoHostState::Unreadable, HostCode::RemoteUnreadable),
          (RepoHostState::NoPlugin, HostCode::NoHostPlugin),
          (RepoHostState::PluginOff, HostCode::HostPluginOff),
          (RepoHostState::Unavailable, HostCode::HostUnavailable),
      ] {
          assert_eq!(refusal_of(&host(state, Some("its sentence"))), Some(HostRefusal::new(code, "its sentence")), "{state:?}");
      }
  }

  #[test]
  fn each_code_is_named_and_is_a_conflict() {
      for code in HostCode::ALL {
          assert_eq!(code.status(), StatusCode::CONFLICT, "{code:?}");
      }
      assert_eq!(HostCode::ALL.map(HostCode::code), ["no_branch", "idea_pull_request", "no_remote",
          "remote_unreadable", "no_host_plugin", "host_plugin_off", "host_unavailable",
          "host_opens_no_pull_requests", "host_signed_out", "repository_not_listed"]);
      let refusal = HostRefusal::new(HostCode::NoBranch, "names git.example.com/octo/alpha");
      assert_eq!(format!("{refusal:?}"), "HostRefusal(\"no_branch\")");
      assert_eq!(ServiceError::Host(refusal).logged(), "refused: no_branch");
  }
  ```

  In `crates/client/tests/e2e.rs`:
  ```rust
  #[tokio::test]
  async fn an_agent_s_pull_request_is_refused_through_the_client_when_no_plugin_serves_its_host() {
      let bin = daemon_bin();
      let home = TestHome::new();
      bounded(TEST_DEADLINE, async {
          let fake = FakeClaude::new(home.scratch());
          let client = ensure(&home, bin, &fake.daemon_options(&[], &[])).await;
          // The remote is made up and never contacted; the agent is made from a local branch.
          let repo_dir = home.scratch().join("repo");
          init_repo(&repo_dir);
          git(&repo_dir, &["remote", "add", "origin", "https://git.example.com/octo/alpha.git"]);
          git(&repo_dir, &["branch", "feat/x"]);
          let repo = client.add_repo(&repo_dir, AddSourceControl::Git).await.unwrap();
          let agent = client.create_agent_from_branch(repo.id, "feat/x").await.unwrap();
          let err = client.agent_pull_request_draft(agent.id).await.unwrap_err();
          let ClientError::Api { status, code, message } = err else { panic!("{err}") };
          assert_eq!((status, code.as_str(), message.as_str()), (409, "no_host_plugin", "No plugin serves git.example.com."));
      })
      .await;
  }
  ```
  Bounded and started as `an_agent_starts_from_a_local_branch_and_nothing_runs` is (`bounded(TEST_DEADLINE, ..)`, `FakeClaude`, `ensure`), and its local branch made as that test makes `feat/x`; no program runs.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --test agent_pull_request`: FAIL.

- [ ] **Step 3: Implement** the core types, the codes and refusal, `check_pull_request` and its helpers, the error variant, the handler, the route, the client's call, the helpers; `contractgen -- generate`.

- [ ] **Step 4: Run them and see them pass** — the same command; `--lib hosts`, `--lib service::error`, `--test repo_hosts`, `--test route_tokens`; `nice -n 10 cargo test -p smithagents-client --test e2e pull_request`; `nice -n 10 cargo test -p smithagents-core --features schema --lib hosts`; `nice -n 10 cargo test -p contractgen`; `nice -n 10 cargo fmt --all --check`; CLIPPY(`smithagents-core`, `smithagents-server`, `smithagents-client`, `contractgen`) (exits 0, no `error` line; then the six counted); `contractgen -- check`.

- [ ] **Step 5: Commit** — `feat(server): an agent's pull request drafted, GET /v1/agents/{id}/pull-request`.

### Task 7: The pull request started (`POST /v1/agents/{id}/pull-request`)

**Files:**
- Modify: `crates/core/src/hosts.rs` — `OpenPullRequest`, `MAX_PULL_REQUEST_BODY_BYTES`.
- Modify: `crates/server/src/hosts.rs` — `HostCode` gains `PullRequestWaiting` and `InvalidPullRequest` (`ALL` of 12; `status()` 400 for `InvalidPullRequest`); `PullRequestChecked` gains `repo_root`; the sentences `INVALID_PULL_REQUEST` and `HIDDEN_IN_PULL_REQUEST`; `read_open_request`, `start_request`, `waiting`.
- Modify: `crates/server/src/api/hosts.rs` — the handler `open_agent_pull_request` and its log lines. Modify: `crates/server/src/api/mod.rs` — the route becomes `.route("/v1/agents/{id}/pull-request", get(agent_pull_request_draft).post(open_agent_pull_request))`.
- Modify: `crates/client/src/api/hosts.rs` — `Client::open_agent_pull_request`.
- Modify: `tools/contractgen/src/lib.rs` — the `use smithagents_core::hosts::{..}` line gains `OpenPullRequest`, and `wire_types!` gains it in name order; generate.
- Modify: `crates/server/tests/common/hosts.rs` — `HostPlugin`'s `plan_action` and `asked()`; `Api::post`.
- Modify: `crates/server/tests/agent_pull_request.rs`; `crates/client/tests/e2e.rs` (Task 6's test gains the start).

**Interfaces:**
- Consumes: `check_pull_request` (Task 6), `git::is_valid_branch_name(repo_root, name) -> Result<bool, GitError>`, `MAX_BRANCH_BYTES`, `text::hidden`, `PluginManager::start_runs(id, action, StartRunsRequest) -> Result<ActionBatch, ManagerError>`, `ManagerError::ActionInProgress`, `From<ManagerError> for ApiError`.
- Produces:
  ```rust
  // crates/core/src/hosts.rs
  pub const MAX_PULL_REQUEST_BODY_BYTES: usize = 65_536;

  /// `POST /v1/agents/{id}/pull-request`: the pull request as the person leaves it.
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(deny_unknown_fields)]
  pub struct OpenPullRequest {
      pub title: String,
      #[serde(default)]
      pub body: String,
      pub base: String,
      #[serde(default)]
      pub draft: bool,
      /// Close the draft's `closes` with it.
      #[serde(default)]
      pub closes: bool,
  }

  // crates/server/src/hosts.rs, in `PullRequestChecked`:
  /// The repository's folder, where git reads a branch name.
  pub repo_root: PathBuf,

  pub const INVALID_PULL_REQUEST: &str = "A pull request needs a title of 1 to 256 characters on one line, a description of at most 64 KiB and a branch to merge into.";
  pub const HIDDEN_IN_PULL_REQUEST: &str = "The title or the description holds a character that is not shown, such as a joiner or a variation selector in an emoji, so the request could not be shown as it would be sent. Remove it, then try again.";

  /// `body` read as an `OpenPullRequest`, in this order: its shape (not JSON, a member it
  /// does not know, a member of another type, no `title` or `base`), its bounds (`title` 1 to
  /// 256 characters, not only white space, with no `\n`, `\r`, U+0085, U+2028 or U+2029; `body` at most 65,536 bytes; `base`
  /// 1 to `MAX_BRANCH_BYTES` bytes, not starting with `-`), each refused with
  /// `INVALID_PULL_REQUEST`; then a character `text::hidden` names in `title` or `base`, or in
  /// `body` but a `\n` and the `\r` of a `\r\n`, refused with `HIDDEN_IN_PULL_REQUEST`. Never
  /// quotes what was sent.
  ///
  /// # Errors
  ///
  /// `invalid_pull_request` with one of the two sentences.
  pub fn read_open_request(body: &[u8]) -> Result<OpenPullRequest, HostRefusal>;

  /// What `start_runs` is asked: `resource` the binding's, `targets` `[<identity>]`, `inputs`
  /// `head` (the draft's), `base`, `title`, `body`, `draft` when the action declares it, and
  /// `closes` (the draft's `closes` id) when asked. `base` is first read by git in
  /// `repo_root`; `closes: true` with no draft `closes` is refused.
  ///
  /// # Errors
  ///
  /// `ServiceError::Host` (`invalid_pull_request`, `INVALID_PULL_REQUEST`) for a base git does
  /// not take or a `closes` there is nothing to close; `ServiceError::Git` when git cannot run.
  pub async fn start_request(checked: &PullRequestChecked, req: &OpenPullRequest) -> Result<StartRunsRequest, ServiceError>;

  /// `pull_request_waiting` for `identity`.
  pub fn waiting(identity: &str) -> HostRefusal;

  // crates/server/src/api/hosts.rs
  pub(super) async fn open_agent_pull_request(State(s): State<AppState>, Path(raw): Path<String>, body: Bytes) -> Result<Json<ActionBatch>, ApiError>;

  // crates/client/src/api/hosts.rs
  impl Client {
      /// `POST /v1/agents/{id}/pull-request`: asks the host's plugin for the pull request; the
      /// run it answers waits for a decision in Changes, or ended at once.
      ///
      /// # Errors
      ///
      /// The daemon's refusal (`ClientError::Api` with its code), or the transport's.
      pub async fn open_agent_pull_request(&self, agent: AgentId, req: &OpenPullRequest) -> Result<ActionBatch, ClientError>;
  }
  ```
  The handler, in this order (Decision 9): `agent_id(&raw)?`; `read_open_request(&body)`; `check_pull_request(.., &sign_in_rows(&s).await, id)`; `start_request(&checked, &req)`; `s.plugins.start_runs(&checked.draft.plugin_id, &checked.binding.action, request)`, its `ManagerError::ActionInProgress` answered as `ServiceError::Host(waiting(&checked.draft.repository))` and every other `ManagerError` through `ApiError::from` as it is. It logs at `info`, the agent's id, the plugin's id (once the checks know it) and the code or the run's id, and nothing else: `tracing::info!(agent = %id, plugin, run = %run.id, "an agent's pull request was asked for")` and `tracing::info!(agent = %agent, plugin, code, "an agent's pull request was refused")`; both write `plugin="<id>"`, and the refusal's names the holder once the checks know it (`refusal.plugin_id`, else the handler's own, else `-`). `PullRequestChecked::repo_root` is the repository's `path`.
- `HostPlugin` (`common/hosts.rs`): `plan_action` records the `ActionRequest` (`asked() -> Vec<ActionRequest>`) and answers `ActionPlan::new(format!("Open a pull request from {head}"), vec![HttpRequest::post(<service>/pulls).with_body(Some(<the inputs as JSON>))]).with_source_version(<version>)`, with the fixed `<service>` `http://127.0.0.1:9` and `<version>` `"1"` in this task (no run here is approved, so nothing is sent); it never contacts anything itself. `Api::post(path, body: &str)` answers the status and the JSON, as `get` does.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/agent_pull_request.rs`:

  ```rust
  const OPEN: &str = r#"{"title": "Parser reads an empty file", "body": "## Acceptance criteria\n\n- One.\n", "base": "main", "draft": true, "closes": true}"#;

  #[tokio::test]
  async fn the_start_asks_the_holder_s_action_for_the_listed_record_with_what_was_left() {
      let fx = ready().await;
      let intent = fx.intent("Title", vec![], None, Some(fx.record("issues", "git.example.com/octo/alpha#7"))).await;
      let agent = fx.agent(Some("agent/mercury-1a2b3c4d"), Some(intent.id)).await;
      let (status, body) = fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), OPEN).await;
      assert_eq!(status, 200, "{body}");
      let run = &body["runs"][0];
      assert_eq!((run["state"].as_str(), run["awaits_decision"].as_bool()), (Some("proposed"), Some(true)));
      let asked = fx.plugin.asked();
      assert_eq!(asked.len(), 1);
      assert_eq!((asked[0].action.as_str(), asked[0].resource.as_deref()), ("open", Some("repos")));
      assert_eq!(asked[0].target.as_ref().map(|t| t.id.as_str()), Some(ALPHA));
      assert_eq!(asked[0].inputs, json!({
          "head": "agent/mercury-1a2b3c4d", "base": "main", "title": "Parser reads an empty file",
          "body": "## Acceptance criteria\n\n- One.\n", "draft": true,
          "closes": "git.example.com/octo/alpha#7",
      }));
  }

  #[tokio::test]
  async fn draft_is_dropped_and_closes_left_out_for_an_action_that_does_not_declare_them() {
      let fx = Fx::ready_with_lean_action().await; // `open` without `draft` and `closes`
      let agent = fx.agent(Some("agent/a"), None).await;
      let open = r#"{"title": "T", "base": "main", "draft": true}"#;
      let (status, body) = fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), open).await;
      assert_eq!(status, 200, "{body}");
      assert_eq!(fx.plugin.asked()[0].inputs, json!({"head": "agent/a", "base": "main", "title": "T", "body": ""}));
  }

  #[tokio::test]
  async fn a_body_that_is_not_one_is_refused_with_the_first_sentence() {
      let fx = ready().await;
      let agent = fx.agent(Some("agent/a"), None).await;
      let long_title = "t".repeat(257);
      let long_body = "b".repeat(65_537);
      let long_base = "b".repeat(1_025);
      for body in [
          "not json".to_owned(),
          r#"{"title": "T", "base": "main", "labels": []}"#.into(),
          r#"{"title": 7, "base": "main"}"#.into(),
          r#"{"base": "main"}"#.into(),
          r#"{"title": "T"}"#.into(),
          r#"{"title": "", "base": "main"}"#.into(),
          r#"{"title": "   ", "base": "main"}"#.into(),
          "{\"title\": \"Two\u{85}lines\", \"base\": \"main\"}".into(),
          format!(r#"{{"title": "{long_title}", "base": "main"}}"#),
          r#"{"title": "Two\nlines", "base": "main"}"#.into(),
          r#"{"title": "Two\rlines", "base": "main"}"#.into(),
          "{\"title\": \"Two\u{2028}lines\", \"base\": \"main\"}".into(),
          format!(r#"{{"title": "T", "body": "{long_body}", "base": "main"}}"#),
          r#"{"title": "T", "base": ""}"#.into(),
          r#"{"title": "T", "base": "-main"}"#.into(),
          format!(r#"{{"title": "T", "base": "{long_base}"}}"#),
          r#"{"title": "T", "base": "two..dots"}"#.into(), // git takes no such name
          r#"{"title": "T", "base": "main", "closes": true}"#.into(), // the draft closes nothing
      ] {
          assert_eq!(fx.open_refusal(agent.id, &body).await, (400, "invalid_pull_request".into(), INVALID_PULL_REQUEST.into()), "{body}");
      }
      assert!(fx.plugin.asked().is_empty());
      // 256 characters and 65,536 bytes are taken.
      let at_most = format!(r#"{{"title": "{}", "body": "{}", "base": "main"}}"#, "t".repeat(256), "b".repeat(65_536));
      assert_eq!(fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), &at_most).await.0, 200);
  }

  #[tokio::test]
  async fn a_hidden_character_is_refused_and_nothing_starts() {
      let fx = ready().await;
      let agent = fx.agent(Some("agent/a"), None).await;
      for body in [
          "{\"title\": \"Fix \u{2764}\u{fe0f}\", \"base\": \"main\"}",
          "{\"title\": \"T\", \"body\": \"a\u{200d}b\", \"base\": \"main\"}",
          "{\"title\": \"T\", \"body\": \"a\\tb\", \"base\": \"main\"}",
          "{\"title\": \"T\", \"body\": \"a\\rb\", \"base\": \"main\"}",
          "{\"title\": \"T\", \"body\": \"a\u{2029}b\", \"base\": \"main\"}",
          "{\"title\": \"T\", \"base\": \"ma\u{200b}in\"}",
      ] {
          assert_eq!(fx.open_refusal(agent.id, body).await, (400, "invalid_pull_request".into(), HIDDEN_IN_PULL_REQUEST.into()), "{body}");
      }
      assert!(fx.plugin.asked().is_empty());
      // Line breaks in the body are kept as they are.
      let body = r#"{"title": "T", "body": "one\ntwo\r\nthree", "base": "main"}"#;
      assert_eq!(fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), body).await.0, 200);
      assert_eq!(fx.plugin.asked()[0].inputs["body"], "one\ntwo\r\nthree");
  }

  #[tokio::test]
  async fn the_body_is_read_before_the_agent_and_the_agent_s_form_before_the_body() {
      let fx = ready().await;
      let (status, body) = fx.api.post("/v1/agents/not-an-id/pull-request", "not json").await;
      assert_eq!((status, body["message"].as_str()), (400, Some("invalid agent id")));
      assert_eq!(fx.open_refusal(AgentId::new(), "not json").await.1, "invalid_pull_request");
      assert_eq!(fx.open_refusal(AgentId::new(), OPEN).await.1, "agent_not_found");
      // The draft's checks come before the base is read by git.
      let folder = fx.agent(None, None).await;
      assert_eq!(fx.open_refusal(folder.id, r#"{"title": "T", "base": "two..dots"}"#).await.1, "no_branch");
  }

  #[tokio::test]
  async fn the_checks_run_again_at_the_start() {
      let fx = ready().await;
      let agent = fx.agent(Some("agent/a"), None).await;
      assert!(check(&fx, agent.id).await.is_ok());
      fx.manager.set_enabled("hostplug", false).await.unwrap();
      assert_eq!(fx.open_refusal(agent.id, OPEN).await.1, "host_plugin_off");
      assert!(fx.plugin.asked().is_empty());
  }

  #[tokio::test]
  async fn a_second_start_while_one_waits_is_pull_request_waiting() {
      let fx = ready().await;
      let agent = fx.agent(Some("agent/a"), None).await;
      let open = r#"{"title": "T", "base": "main"}"#;
      assert_eq!(fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), open).await.0, 200);
      let other = fx.agent(Some("agent/b"), None).await; // the same repository: the same record
      assert_eq!(fx.open_refusal(other.id, open).await, (409, "pull_request_waiting".into(),
          "A pull request for git.example.com/octo/alpha is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again.".into()));
      assert_eq!(fx.plugin.asked().len(), 1);
  }

  #[tokio::test]
  async fn the_pull_request_route_logs_ids_and_codes_only() {
      let logs = common::logs::logs();
      let fx = ready().await;
      let agent = fx.agent(Some("agent/secret-branch"), None).await;
      let open = r#"{"title": "A title nobody logs", "body": "A body nobody logs", "base": "main"}"#;
      let (_, body) = fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), open).await;
      let run = body["runs"][0]["id"].as_str().unwrap().to_owned();
      let other = fx.agent(Some("agent/b"), None).await;
      fx.open_refusal(other.id, open).await;
      let agent_id = agent.id.to_string();
      let other_id = other.id.to_string();
      assert_eq!(logs.lines_with(&[agent_id.as_str(), "hostplug", run.as_str(), "was asked for"]).len(), 1);
      assert_eq!(logs.lines_with(&[other_id.as_str(), "hostplug", "pull_request_waiting", "was refused"]).len(), 1);
      let text = logs.text();
      for never in ["A title nobody logs", "A body nobody logs", "agent/secret-branch", "git.example.com/octo/alpha", fx.root().to_str().unwrap()] {
          assert!(!text.contains(never), "the log holds {never}");
      }
  }
  ```
  (`open_refusal(id, body)` answers the `POST`'s status, `error` and `message`; `Fx::ready_with_lean_action` is `ready()` over a role whose action is Task 1's lean one; `fx.root()` the test's temporary folder.) In `crates/server/src/hosts.rs`' tests, `each_code_is_named_and_is_a_conflict` grows to the twelve codes with `InvalidPullRequest`'s status 400, and:
  ```rust
  #[test]
  fn a_body_is_never_quoted_in_its_refusal() {
      let refusal = read_open_request(br#"{"title": "T", "base": "main", "secret-member": "quoted?"}"#).unwrap_err();
      assert_eq!((refusal.code, refusal.sentence.as_str()), (HostCode::InvalidPullRequest, INVALID_PULL_REQUEST));
  }
  ```
  In `crates/client/tests/e2e.rs`, at the end of `an_agent_s_pull_request_is_refused_through_the_client_when_no_plugin_serves_its_host` (its agent reused): `open_agent_pull_request(agent.id, &OpenPullRequest { title: "T".into(), body: String::new(), base: "main".into(), draft: false, closes: false })` answers `ClientError::Api` 409 `no_host_plugin`.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --test agent_pull_request`: FAIL (405 on `POST`).

- [ ] **Step 3: Implement** the type, the codes, `read_open_request`, `start_request`, `waiting`, the handler and its route, the client's call, the plugin's `plan_action`; `contractgen -- generate`.

- [ ] **Step 4: Run them and see them pass** — the same command; `--lib hosts`, `--test route_tokens`, `--test plugin_actions`; `nice -n 10 cargo test -p smithagents-client --test e2e pull_request`; `nice -n 10 cargo test -p smithagents-core --features schema --lib hosts`; `nice -n 10 cargo test -p contractgen`; `nice -n 10 cargo fmt --all --check`; CLIPPY(`smithagents-core`, `smithagents-server`, `smithagents-client`, `contractgen`) (exits 0, no `error` line; then the six counted); `contractgen -- check`.

- [ ] **Step 5: Commit** — `feat(server): an agent's pull request started, POST /v1/agents/{id}/pull-request`.

### Task 8: The whole way through, and no provider in the daemon

**Files:**
- Modify: `crates/server/tests/common/hosts.rs` — `HostPlugin::complete_action`; `HostPlugin::set_service(url)` and `set_version(v)`, which the plan reads in place of its fixed `http://127.0.0.1:9` and `"1"`; `Service` (a loopback server on `127.0.0.1` that records each request and answers `201` with `{"number": 12}`).
- Modify: `crates/server/tests/agent_pull_request.rs`.
- Create: `crates/server/tests/no_provider_names.rs`.

**Interfaces:**
- Consumes: `PluginManager::{approve_run, action_run, settle_runs}`, the `POST` (Task 7).
- Produces: no code outside tests. `HostPlugin::complete_action` answers `ActionOutcome::new(format!("Opened pull request {number}"))` from the service's answer, and `PluginError::Refused { message: "the host refused the pull request".into() }` for a status of 400 or more. `Service::start() -> Service`, `url(path) -> String`, `posts() -> Vec<(String, Vec<u8>)>` (path and body), as `plugin_actions.rs`' `Server` is made.

- [ ] **Step 1: Write the failing tests.** In `crates/server/tests/agent_pull_request.rs`:

  ```rust
  #[tokio::test]
  async fn a_pull_request_is_drafted_started_approved_and_sent_once() {
      let service = Service::start().await;
      let fx = ready().await;
      fx.plugin.set_service(&service.url(""));
      let agent = fx.agent(Some("agent/mercury-1a2b3c4d"), None).await;
      let draft = check(&fx, agent.id).await.unwrap().draft;
      let open = OpenPullRequest { title: draft.title.clone(), body: draft.body.clone(), base: draft.base.clone(), draft: false, closes: false };
      let (status, batch) = fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), &serde_json::to_string(&open).unwrap()).await;
      assert_eq!(status, 200, "{batch}");
      let run: ActionRunId = serde_json::from_value(batch["runs"][0]["id"].clone()).unwrap();
      let proposed = fx.manager.action_run(run).await.unwrap();
      assert_eq!((proposed.state, service.posts().len()), (RunState::Proposed, 0), "nothing is sent before Approve");
      fx.manager.approve_run(run, proposed.plan_digest.as_deref()).await.unwrap();
      fx.manager.settle_runs().await;
      let done = fx.manager.action_run(run).await.unwrap();
      assert_eq!(done.state, RunState::Done, "{:?}", done.error);
      let posts = service.posts();
      assert_eq!(posts.len(), 1);
      assert_eq!(posts[0].0, "/pulls");
      let sent: serde_json::Value = serde_json::from_slice(&posts[0].1).unwrap();
      assert_eq!((sent["head"].as_str(), sent["title"].as_str()), (Some("agent/mercury-1a2b3c4d"), Some("Changes from agent/mercury-1a2b3c4d")));
      // A second start once it ended is taken: nothing waits.
      assert_eq!(fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), &serde_json::to_string(&open).unwrap()).await.0, 200);
  }

  #[tokio::test]
  async fn a_changed_source_version_is_a_conflict_and_nothing_is_sent() {
      let service = Service::start().await;
      let fx = ready().await;
      fx.plugin.set_service(&service.url(""));
      let agent = fx.agent(Some("agent/a"), None).await;
      let (_, batch) = fx.api.post(&format!("/v1/agents/{}/pull-request", agent.id), r#"{"title": "T", "base": "main"}"#).await;
      let run: ActionRunId = serde_json::from_value(batch["runs"][0]["id"].clone()).unwrap();
      let proposed = fx.manager.action_run(run).await.unwrap();
      fx.plugin.set_version("2"); // the repository changed on the host since the plan was made
      fx.manager.approve_run(run, proposed.plan_digest.as_deref()).await.unwrap();
      fx.manager.settle_runs().await;
      let conflict = fx.manager.action_run(run).await.unwrap();
      assert_eq!((conflict.state, conflict.requests_sent), (RunState::Conflict, 0));
      assert!(service.posts().is_empty());
  }
  ```

  `crates/server/tests/no_provider_names.rs`:
  ```rust
  //! The daemon's host code names no provider: a provider's work lives in its plugin.

  /// The files this test reads, from the crate's folder.
  const FILES: &[&str] = &[
      "../plugin-protocol/src/hosts.rs",
      "../core/src/hosts.rs",
      "src/hosts.rs",
      "src/plugins/hosts.rs",
      "src/api/hosts.rs",
      "../client/src/api/hosts.rs",
      "tests/common/hosts.rs",
  ];

  /// The words of `text` that name a provider: split on what is not a letter or a digit,
  /// each word in lower case, `gh` or one holding `github`.
  fn provider_words(text: &str) -> Vec<String> {
      text.split(|c: char| !c.is_alphanumeric())
          .map(str::to_lowercase)
          .filter(|w| w == "gh" || w.contains("github"))
          .collect()
  }

  #[test]
  fn the_word_check_finds_what_it_must() {
      assert_eq!(provider_words("runs gh pr create"), ["gh"]);
      assert_eq!(provider_words("GitHub.com and api.github.com"), ["github", "github"]);
      assert!(provider_words("through enough high ghost").is_empty());
  }

  #[test]
  fn the_host_code_names_no_provider() {
      let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
      for file in FILES {
          let text = std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
          assert_eq!(provider_words(&text), Vec::<String>::new(), "{file}");
      }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --features test-util --test agent_pull_request a_pull_request_is_drafted`: FAIL (the plugin cannot complete: no `complete_action`); `--test no_provider_names` passes at once if every earlier task kept the rule (it is the guard, not new behaviour; if it fails, the word is removed from the file it names, never added to an exception).

- [ ] **Step 3: Implement** `complete_action` and `Service`.

- [ ] **Step 4: Run them and see them pass** — `--test agent_pull_request`, `--test no_provider_names`, `--test host_plugins`, `--test repo_hosts`; `nice -n 10 cargo fmt --all --check`; CLIPPY(`smithagents-server`) (exits 0, no `error` line; then the six counted).

- [ ] **Step 5: Commit** — `test(server): an agent's pull request the whole way, and no provider in the host code`.

---

## Self-review

- **The brief's asks, each placed:** the manifest role (Task 1), the role `clone_url` (Task 2), who holds a host and the not-honoured sentence (Task 3), `git_hosts` on the plugin's and the secret's status (Tasks 3, 4), `GET /v1/repos/hosts` and the one resolution (Task 5), the draft and its refusals (Task 6), the start, its body rules and `pull_request_waiting` (Task 7), the whole way through and the no-provider test (Task 8). `not_delivered` is plan 4's (Decision 8). The clone, `GIT_ASKPASS` and the container's credential are plan 2b's; GitHub's manifest and action are plan 3's; the app's screens are plan 4's.
- **The wire:** five new types, each named in one task's `wire_types!` hunk; two members (`PluginStatus::git_hosts`, `SecretStatus::git_hosts`) with `#[serde(default)]`; `PROTOCOL` raised once (Task 3) and its line extended by Tasks 4, 5 and 6, matching Global Constraints' final text.
- **Every item lands where it is first used:** `HostHolder::pull_request` (Task 5), `PullRequestChecked::repo_root` and the two last codes (Task 7), the test plugin's records and `set_records` (Task 5), `plan_action` (Task 7), `complete_action`, `set_service` and `set_version` (Task 8), `Api::get` (Task 5) and `Api::post` (Task 7); the limits in the task that reads them.
- **Texts:** every sentence the tests assert is quoted from Global Constraints, which quotes the design but for `HostBadPullRequestAction`'s `body (multiline text)` (Decision 17) and `HostBadGitUser`'s and `HostBadCompare`'s sentences (Decision 19), and `no_remote`'s second sentence, `REMOTE_HIDDEN` (Decision 20); no test quotes serde's or git's words.
- **Nothing real:** every repository is made by the test with a made-up `origin`; the only network is a loopback server of the test's own; every finder searches the test's empty folder; no test runs `gh`, a real agent program or the app.
