# GitHub as a Host (the plugin's part) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-09.** Written against the branch `feat/hosts-through-plugins` at `265dadb7` (plans 2a and 2b built and reviewed whole, plan 2b's fix round approved), in the worktree `.worktrees/hosts-github-actions`; at the branch's head on 2026-12-09, `552bffbc` (`main` taken in, and a registration fix), nothing under `plugins/`, `crates/plugin-protocol` or `crates/server/tests/plugin_e2e.rs` differs from `265dadb7`. **Built** (both tasks; Task 2 after R-H6 passed) **and merged into `main` on 2026-12-09 with plans 2a, 2b, 4a and 4b**, after the owner's R-H1 and R-H3 runs (`.superpowers/roadmap/recordings/github/R-H1-H3-FINDINGS-2026-12-09.md`). "A3 plan 3" of the hosts design: GitHub declares itself the host of `github.com`. Two tasks. No migration. `PROTOCOL` is NOT raised: plan 3 touches no wire. Plans 2a, 2b, 3 and 4 are built on one branch and merge into `main` together (decision 170, W6); this plan does not merge alone. It touches only `plugins/github` (decision 170); each task is checked by decision 171's plugin-only check, and the coordinator's full check runs after Task 2. Pre-flighted once (`.superpowers/roadmap/drafts/a3p3-preflight.md`: BLOCKS 0, WRONG 2, SMALL 5); its rulings (`.superpowers/roadmap/a3p3-rulings-1.md`, decision 240) are applied. **R-H6 gates Task 2**: no Task 2 dispatch is written until R-H6's record exists under `.superpowers/roadmap/recordings/github/` ("The real runs" below). The design's "Corrections from plan 3 (2026-12-09)", and plan 2b's three documentation leftovers (a seventh "Corrections from plan 2b" item for the take-back, Correction 4's wording, the clone plan's status), are written in `.superpowers/roadmap/drafts/a3p3-design-corrections.md` and land in the commit that adds this plan; plan 2b's fix-round minors N1, N3 and N4 (the take-back through a link, the `GIT_ALLOW_PROTOCOL` test and sentence, a test that prints the token) stay with plan 4's first commit.

**Goal:** The GitHub plugin fills the two generic host pieces plans 2a and 2b built: each repository record carries GitHub's clone address as the field `clone_url` with the role `clone_url`, kept only when it is that repository's own `https://github.com/<owner>/<name>.git`; and the manifest declares `[provides.host]` for `github.com`, giving git its `token` secret as the user `x-access-token`, binding `open_pull_request` as the action that opens a pull request, and declaring GitHub's compare page.

**Architecture:** Two changes inside `plugins/github`, each with its own tests. The repository sync (`plugins/github/src/repos.rs`) reads GitHub's `clone_url` through one private reader that keeps it only for the record's own repository, and the manifest declares the field (Task 1). The manifest then gains the `[provides.host]` table, which the daemon reads at its start: no plugin code changes for it (Task 2). The daemon's side (the table's checks, who holds a host, `git_hosts`, the clone's credential, the pull request's start) is built and is consumed exactly as it stands at `265dadb7`.

**Tech Stack:** Rust stable, edition 2021; `serde_json`; `smithagents-plugin-sdk` (the plugin), `smithagents-plugin-protocol` (its tests). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md`. Read first, before its text, its four correction sections: "Corrections from plan 1 (2026-12-06)", "Corrections from fix-list 28 (2026-12-07)", "Corrections from plan 2a (2026-12-08)" and "Corrections from plan 2b (2026-12-08)". Then "The rule: a provider's work lives in its plugin", "The host role (H1)" with "Which plugin holds a host", "The role `clone_url` (H2)", "GitHub as the first host (the plugin's part)", "How it is tested" (its first bullet), "Compatibility" ("The manifest"), "Suggested split into plans" item 3 and "Real runs this part needs". Plans 2a (`docs/superpowers/plans/2026-12-08-generic-host-pieces.md`) and 2b (`docs/superpowers/plans/2026-12-08-the-clone.md`) are this plan's contract as built: where their text and the code differ, the code holds, and "The daemon's side, as built" below names every item this plan's manifest must satisfy. Every rule below comes from the design unless "Decisions made while planning" says otherwise.

## Global Constraints

**The rule and the scope**

- A provider's work lives in its plugin (decision 170). This plan touches only `plugins/github/plugin.toml`, `plugins/github/src/` and `plugins/github/tests/` (its fixtures included). Nothing under `crates/`, `tools/`, `docs/` or `web/`, and not `plugins/github-wasm` (its five lines wrap the crate and need no change). A task that finds something it needs missing outside `plugins/github` stops and reports it; it never edits outside.
- No migration. `smithagents_core::PROTOCOL` is not raised and no wire type changes: plan 3 touches no wire. GitHub's manifest keeps `contract = 3`.
- No new crate dependency, development ones included: the root `Cargo.lock` is outside `plugins/`, and the crate must keep building for `wasm32-wasip2`.
- `unsafe` stays forbidden. Rust stable, edition 2021.

**The token's guards stay the daemon's**

- The plugin names hosts and a secret; it never runs git, never handles a token's value, and never passes on an address that holds user information, a port, a query, a fragment, plain `http` or another host: Task 1's rule leaves every such `clone_url` out.
- `[provides.host] hosts` is exact host names, never a wildcard or a suffix: GitHub's is `["github.com"]` and nothing else (the design names no other host for GitHub). The manifest test pins the list exactly and shows the manifest reader refusing a wildcard, a leading dot, a trailing dot, a port, upper case, a name with no dot and an address in its place (Task 2).
- The plugin's own requests stay where they are: the manifest's `hosts` and the `token` secret's `hosts` stay `["api.github.com"]`. git's use of the token on `github.com` is declared by the role alone, and the daemon shows it (`git_hosts`) before anything is given.

**Tests**

- Tests run no real program, never `gh`, never a network host, never the app; nothing captures the screen or opens a native dialog. The plugin's tests use the existing `Scripted` stand-in (`plugins/github/tests/common/mod.rs`), which answers only the exact addresses a test gives it and panics on any other. The plugin host's contract tests (`crates/plugin-host/tests/wasm.rs`) and the daemon's tests that link or read the plugin run unchanged.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures or comments. Tests use the fixtures' `octo-org/widgets` and `octo-org/gadgets`, the design's `octo/alpha`, and `git.example.com` beside `github.com`.
- Each builder shows each test red on its subject before its code (each task's steps say how).

**Lints** (rules.md)

- clippy denies `dead_code`: every item lands in the task that first uses it, a test's import included (an unused import is an error under `-D warnings`).
- New and changed code meets the six counted lints: no `.unwrap()` or `.expect()` outside a `#[test]` function (a helper in a `tests/` file is not a test to clippy: it fails with `unwrap_or_else(|e| panic!("…: {e:?}"))`); a `pub` function returning a `Result` has `# Errors`; no function over about 100 lines; no `as` cast that can wrap. Clippy with the lints exits 0 with no `error` line, then the six counted lints never rise: each builder records the plugin's figure before its first edit and reports it with the figure after.
- `cargo fmt` only with `--check`: the builder guard refuses one that writes, so formatting is fixed by hand.

**Words**

- Comments and sentences name no decision, plan, task, branch or review item.
- The grouping is a Workspace, never a "Space", and never "a Workspace runs" anywhere; the product is SmithAgents.

**Commands**

- Every cargo command under `nice -n 10`, in the foreground, with the Bash tool's timeout at 600000; when the tool moves one to the background at its timeout, run the very same command again in the foreground (it waits on cargo's lock). No output sent to a file, no here-document, no `git stash`, no `sed -i`.
- Never push, merge, run `gh`, install anything, amend or force anything; never stop a process the builder did not start.

**The checks of each task** (decision 171)

- `nice -n 10 cargo fmt --all --check`, exit 0.
- **The plugin's clippy** is one cargo command, `CLIPPY` below, run twice at the task's end, and its figure also once before the task's first change:
  `CLIPPY` = `nice -n 10 cargo clippy -p smithagents-plugin-github --all-targets --message-format=short -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`
  1. `CLIPPY 2>&1 | grep -E '^error'` prints nothing.
  2. `CLIPPY 2>&1 | awk -f ../../.superpowers/roadmap/clippy-count.awk` prints the six lints' figure, not above the figure it printed before the task's first change. Report both figures.
- `nice -n 10 cargo test -p smithagents-plugin-github`, exit 0.
- Every test outside `plugins/` that links or reads the GitHub plugin at `265dadb7`, each exit 0, each its own command:
  - `nice -n 10 cargo test -p smithagents-server --test plugin_e2e` (links the crate, parses the manifest, serves the plugin's fixtures);
  - `nice -n 10 cargo test -p smithagents-server --test plugin_discovery` (discovers the packed manifest as a built-in);
  - `nice -n 10 cargo test -p smithagents-server --lib plugins::manager::actions::plan` (links the crate's actions);
  - `nice -n 10 cargo test -p smithagents-plugins-tool --test pack` (compares the packed manifest with its source);
  - `nice -n 10 cargo test -p smithagents-plugin-host --test wasm` (packs and loads the component).
- Judge each by its exit, never by pass counts. Never run `gate.sh` in a task: the coordinator runs the full check after the last task ("After the last task").
- One commit per task: `git commit -m "<subject>" -m "<body: what changed and why>" -m "<the co-author trailer your session gives>"`. Subjects in the style of `git log` (`feat(github): …`).

**Names and values** (from the design, exactly; the plan's own marked *plan*)

- The field (Task 1), in the `repository` resource:
  ```toml
  [[resources.fields]]
  key = "clone_url"
  label = "Clone address"
  type = "text"
  role = "clone_url"
  ```
- The rule (Task 1): GitHub's `clone_url` is kept, as GitHub wrote it, only when it is `https://github.com/<owner>/<name>.git` for the record's own repository: *plan* (Decision 3) the exact prefix `https://github.com/`, one `.git` at the end, and between them the record's configured `owner/name` (which `valid_repo` already took), equal but for ASCII case; else the field is left out.
- The role (Task 2):
  ```toml
  [provides.host]
  hosts = ["github.com"]
  git = { secret = "token", user = "x-access-token" }
  pull_request = "open_pull_request"
  compare = "https://github.com/{path}/compare/{base}...{head}?expand=1"
  ```

## The daemon's side, as built (`265dadb7`)

What this plan's manifest must satisfy, by exact name and shape. Nothing here changes.

- **The table and its checks** (`crates/plugin-protocol/src/hosts.rs`). `HostRole { hosts: Vec<String>, git: Option<HostGit>, pull_request: Option<String>, compare: Option<String> }` and `HostGit { secret: String, user: String }`, both `#[non_exhaustive]` (a test compares them field by field), reached as `Manifest::provides().host`. `check_host_role` runs inside `Manifest::parse`, after `actions::check_actions`, in this order:
  - `check_hosts`: 1 to `MAX_HOSTS` (8) names, each `is_host_name` (1 to `MAX_HOST_CHARS` (253) characters of `a-z`, `0-9`, `.` and `-`, holding a `.`, not starting or ending with `.` or `-`), each once; else `ManifestError::HostBadHosts`.
  - `git.secret` one of the `[[secrets]]` keys, else `HostUnknownSecret`; `check_git_user`: 1 to `MAX_GIT_USER_CHARS` (128) characters, none that `text::hidden` names, no white space, no `:`; else `HostBadGitUser`.
  - `pull_request` names a declared action, else `HostUnknownAction`; `is_pull_request_action`: `effect = "remote"`; `applies_to` exactly one resource, of shape `repository`, scope `row`; `head`, `base`, `title` text and required; `body` text, `multiline`, not required; `draft` bool, not required; `closes` text, not required, `options_from` a resource of shape `ticket`; no other required input; `head`, `base`, `title` and `body` all declared; else `HostBadPullRequestAction`. GitHub's `open_pull_request` (plan 1) meets every clause as declared at `265dadb7`.
  - `check_compare`: at most `MAX_COMPARE_CHARS` (512) characters, none hidden or white space, starting `https://<one of hosts>/`, and `placeholders_fine` (scanned left to right, every `{` or `}` opens one of `{path}`, `{base}`, `{head}`, each at most once); else `HostBadCompare`.
  - `Manifest::pull_request_binding(&self) -> Option<PullRequestBinding>`, `PullRequestBinding { action: String, resource: String, draft: bool, closes: Option<String> }` (`#[non_exhaustive]`).
  - `inspect_host` (`crates/plugin-protocol/src/manifest.rs`) knows `hosts`, `git` (`secret`, `user`), `pull_request` and `compare`, so `Manifest::parse_strict` takes the table with no note.
- **The role `clone_url`** (`crates/plugin-protocol/src/vocabulary.rs`): `Role::CloneUrl`, named `"clone_url"`, accepted on `FieldType::Text` only, optional on the shape `repository`; found with `ResourceDecl::role_field(&self, role: Role) -> Option<&FieldDecl>`. **Nothing under `crates/` reads it at `265dadb7`**: the clone takes `AddRepoRequest.clone_from` (`crates/core/src/agent.rs`, at most `MAX_CLONE_SOURCE_BYTES`, 2,048 bytes) from the request, and the app that will send a record's value as `clone_from` is plan 4's.
- **Who holds a host** (`crates/server/src/plugins/hosts.rs`): `decide(plugins: &[LoadedPlugin]) -> (HostClaims, Vec<Vec<String>>)`, once at the manager's start, whatever the enabled state, built-in plugins (`Origin::Builtin`, GitHub among them) before installed ones; the first to name a host holds it. `HostHolder { plugin_id: String, git_secret: Option<String>, git_user: Option<String>, pull_request: Option<PullRequestBinding> }`: no `compare` member. `HostClaims::git_hosts(plugin)` is `PluginStatus.git_hosts`; `HostClaims::git_hosts_of_secret(plugin, key)` is `SecretStatus.git_hosts` (through `PluginsView::git_hosts(&self, plugin: &str, key: &str) -> Vec<String>`, which the secrets service asks). The status's `provides` (`plugins/manager/status.rs`) lists `host` after `isolation`; `crates/server/tests/plugin_e2e.rs` asserts only that GitHub's list includes `context`.
- **The clone's credential** (`crates/server/src/hosts/clone.rs`): `clone_source(text: &str) -> Result<CloneSource, CloneRefusal>` takes an `https://` address (scheme in lower case) of at most 2,048 bytes, with no control, white-space or hidden character, no user, password, port, query or fragment, an ASCII host `is_host_name` takes once lower-cased, and a path `remote_identity` reads as an identity on that host. `clone_credential(plugins: &PluginManager, secrets: &dyn SecretSource, source: &CloneSource) -> Option<HostSignIn>` gives git the holder's `git_secret`, resolved now, with its `git_user`, only when a plugin holds exactly that host, is on and `ready`, and the secret resolves; every git call that holds it is built by `clone_command` (`crates/server/src/git/clone.rs`), with `GIT_ALLOW_PROTOCOL=https`.
- **The pull request** (`crates/server/src/hosts.rs`): `check_pull_request` and `start_request` find the repository's record through `is_listed`, which asks `PluginManager::link_keys(<holder>, <the binding's resource>, <identity>)` and takes the record only when its `repository` value is the identity (the id rule: the record's id is the lower-case identity, which GitHub's `identity` already gives); they start the bound action with `targets` `[<identity>]` and the inputs `head`, `base`, `title`, `body`, `draft` (when the action declares it) and `closes` (the stored ticket's id, `github.com/<owner>/<name>#<n>` for GitHub, which `open_pull_request`'s plan already takes).
- **`compare` is read by nothing at `265dadb7`**: B4's `compare_url` (`crates/server/src/service/containers.rs`) still builds `github.com`'s address in the daemon; plan 4 moves it to the role ("For plan 4").

## Decisions made while planning

1. **Two tasks, not three.** The design's third item, "their tests", lands with each piece's code: every test is shown red on its subject before its code, so a task of tests alone after the code could not be. *Cost if wrong:* none; the same tests.
2. **`clone_url` first, the role last.** Each task leaves every check clean alone: Task 1's field needs nothing of the role, and the role binds an action plan 1 already declared. The role goes last because it is the commit after which GitHub holds `github.com` on this branch. Plan 2b's ruling puts R-H6 "before plan 3's Task 1"; Task 1 adds no role and does not touch the clone's path, so this plan narrows that to "before the commit that adds `[provides.host]`", Task 2's ("The real runs"). *Cost if wrong:* none; the order of two commits.
3. **The clone address is checked strictly, in the plugin, against the record's own repository.** The plugin cannot call the daemon's `remote_identity` or `clone_source` (no dependency, by the rule), and nothing in the daemon reads the role yet, so the plugin keeps only the one form GitHub writes for an https clone: the exact prefix `https://github.com/` (so no other scheme, user, port or host, `api.github.com` and `github.com.example.com` among them), one `.git` at the end (so no query, fragment or trailing `/`), and between them the record's own configured `owner/name`, equal but for ASCII case. That one comparison also refuses a third part, a `..`, a hidden or non-ASCII character: the configured name already passed `valid_repo`, so a remainder equal to it holds none, and a second `valid_repo` could never decide anything. Every address this keeps is one `clone_source` takes, and `remote_identity` reads it as the record's `repository` value (`identity` of the configured name). The value is kept as GitHub wrote it, not rebuilt from the setting: the clone's `origin`, and so the compare page's `{path}`, then take GitHub's own spelling (the design's S19), while the comparison folds case (GitHub's names ignore it, as `identity` does). *Cost if wrong:* a record whose repository GitHub answers under another name (one renamed or moved, when GitHub answers it at all) gets no clone address until the setting names it as GitHub does now; the clone typed in Settings still works.
4. **The fixtures carry `clone_url`**, as GitHub's answer always does (`repo_widgets.json`, `repo_gadgets.json`), for `repos.rs`' exact-fields test and for `crates/server/tests/plugin_e2e.rs`, which serves `repo_widgets.json` (and the same text with `widgets` made `gadgets`, whose address follows), stores each record with its own address, and pins records by id and count only, so it needs no change. They do not reach `every_record_the_plugin_makes_fits_the_manifest`: `tests/manifest.rs` syncs every fixture as `octo/alpha`'s answer, so the rule leaves their addresses out. That test therefore gains a page of its own, `octo/alpha`'s answer with `https://github.com/octo/alpha.git`, and asserts that at least one repository record carries `clone_url`, so it holds a kept address against the declaration and cannot quietly stop doing so; `edge_repository` gains a `clone_url` of the wrong kind (an object), which is left out. *Cost if wrong:* none; test data.
5. **The field goes after `pushed_at`, in the `repository` resource.** The design's sample writes it after the actions under "The repository resource gains"; in TOML a `[[resources.fields]]` there joins the last `[[resources]]`, `pull_request`. The task's test asserts the role is on `repository` and on no other resource. *Cost if wrong:* none.
6. **The role's table goes after `[sign_in.command]`**, beside the secret it gives git, with a comment that says what git is given and when. TOML takes a table header anywhere; the place is for the reader. *Cost if wrong:* none.
7. **The compare address's branch rule is plan 4's.** The design's Correction 1 (from plan 1) says plan 3's compare address takes plan 1's branch rule (no part that is empty, `.` or `..`) and `http::find`. At `265dadb7` the plugin only declares a template: nothing in the plugin fills it, and the daemon reads it nowhere (`HostHolder` has no `compare`). The rule belongs to whatever fills `{base}` and `{head}`, the daemon in plan 4; `http::find` is for reads, and the filled address is a link the app opens, not a read. The template and its exact text are pinned here. The design's "Corrections from plan 3", item 1, says so, and plan 1's Correction 1 is reworded to point at it, so plan 4's planner reads the rule in the design as well as in "For plan 4". *Cost if wrong:* none in this plan; plan 4 must carry the rule ("For plan 4").
8. **The per-task check's set, found again at `265dadb7`**, is decision 171's three tests plus two: `smithagents-server --test plugin_discovery` (it discovers the packed manifest) and the server's library test in `plugins/manager/actions/plan.rs` (it links the crate). *Cost if wrong:* two more test runs per task.
9. **A changed declaration lists repositories again once.** The new field changes the `repository` resource's declaration, so at the first start of a build with it the daemon rebuilds that resource's stored values and lists it again from the start (`docs/plugins.md`, "When a declaration changes"): one request per configured repository (at most 50), nothing lost; until then a stored record has no `clone_url`. The other three resources are untouched. *Cost if wrong:* one listing more.
10. **No full check before each task's commit.** plan-common asks for one; a task that touches only `plugins/<id>` is checked instead by the plugin-only check (decision 171, after decision 136 took the full check from builders), as plan 1, the other plugin-only plan of this design, was. The coordinator runs the full check once after Task 2, and again before the joint merge. *Cost if wrong:* a break outside the per-task set is found after Task 2 rather than at its task.
11. **The existing `manifest()` helper of `tests/manifest.rs` keeps `Manifest::parse`**; the new tests read with `Manifest::parse_strict` and assert no note, as the design asks of "the manifest test", and `the_manifest_ships_one_monitor_and_it_parses` already pins the strict read of the whole file. *Cost if wrong:* none.

### Where the design is wrong or silent against the code

Each is written, in this order, as the design's "Corrections from plan 3 (2026-12-09)" in `.superpowers/roadmap/drafts/a3p3-design-corrections.md`, which the coordinator adds to the design in the commit that adds this plan.

1. "Plan 3's compare address … takes the same rule and the plugin's `http::find`" (Corrections from plan 1, item 1): no plugin code fills the address; the rule is the filler's, plan 4's (Decision 7). Plan 1's Correction 1 is reworded to say so.
2. "`repos.rs` reads GitHub's `clone_url` and keeps it only when it is `https://github.com/<owner>/<name>.git` for the record's own repository" ("GitHub as the first host"): the exact rule, and the value kept as GitHub wrote it (Decision 3).
3. H2's "A record's value is used only when it is an address the clone takes and `remote_identity` reads it as the record's own `repository` value": no daemon or app code applies it at `265dadb7`. The plugin keeps only such values (Decision 3); the check where the value is used is plan 4's ("For plan 4").
4. The `clone_url` field's place in the design's sample (Decision 5).
5. "Compatibility" is silent on the changed declaration: the repository resource is listed again once (Decision 9).
6. "Real runs this part needs" (R-H6) is silent on which plugin holds `github.com` during the run: R-H6 runs before Task 2's commit, with the guards in "The real runs" below.

Already corrected, and kept: "The contract: unchanged; GitHub stays at contract 2" (Compatibility) is "Corrections from fix-list 28", item 3; GitHub declares contract 3, and this plan keeps it.

## Review Focus

1. **A clone address for another repository or host.** A record's `clone_url` naming another repository of GitHub, `api.github.com`, a host that only begins with `github.com` (`github.com.example.com`), a third path part or a `..` must be left out, or plan 4's "Clone <identity>" would clone something other than what it names. Pinned by Task 1's `a_clone_address_of_anything_else_is_left_out`.
2. **A clone address carrying what the token's guards refuse.** User information, a port, plain `http`, a query, a fragment, a hidden character, an ssh form: left out, so the plugin never hands the daemon an address holding a user's name or a way around the https-only clone. Pinned by the same test.
3. **GitHub's spelling against the setting's.** A repository configured in another case than GitHub writes it is still the record's own: its address is kept, as GitHub wrote it. Pinned by Task 1's `the_clone_address_is_kept_as_github_writes_it_for_the_record_s_own_repository`.
4. **A host that is not an exact name.** The role's list is exactly `github.com`; a wildcard, a leading or trailing dot, a port, upper case, a bare name or an address in its place is refused by the manifest reader, so GitHub can never claim a family of hosts. Pinned by Task 2's `the_role_takes_only_exact_host_names`.
5. **The token's own reach widened by the role.** Declaring git's host must not add `github.com` to the plugin's request hosts or to the `token` secret's: the plugin's requests still go to `api.github.com` alone. Pinned by Task 2's `github_is_the_host_of_github_com_and_gives_git_its_token`.

## Files

- Modify `plugins/github/plugin.toml`: the field `clone_url` (Task 1), the table `[provides.host]` (Task 2).
- Modify `plugins/github/src/repos.rs`: the reader of `clone_url` and its field (Task 1).
- Modify `plugins/github/src/lib.rs`: its module doc (Task 2).
- Modify `plugins/github/tests/fixtures/repo_widgets.json` and `plugins/github/tests/fixtures/repo_gadgets.json` (Task 1).
- Modify `plugins/github/tests/repos.rs` (Task 1) and `plugins/github/tests/manifest.rs` (Tasks 1 and 2).

---

### Task 1: A repository record carries its clone address

Each repository record gains the field `clone_url` with the role `clone_url`: GitHub's own clone address for that repository, or nothing.

**Files:**
- Modify: `plugins/github/src/repos.rs` (the reader, the field, the module doc), `plugins/github/plugin.toml` (the field)
- Modify: `plugins/github/tests/fixtures/repo_widgets.json`, `plugins/github/tests/fixtures/repo_gadgets.json`
- Test: `plugins/github/tests/repos.rs`, `plugins/github/tests/manifest.rs`

**Interfaces:**
- Consumes: `smithagents_plugin_protocol::{Role, FieldType}` (`Role::CloneUrl`, `"clone_url"`, text only); `ResourceDecl::role_field(&self, role: Role) -> Option<&FieldDecl>`; the crate's `opt_str(v: &Value, key: &str) -> Option<&str>` (`plugins/github/src/lib.rs`, already imported by `repos.rs`), and `repositories`' rule that each configured `owner/name` passed `valid_repo` before any sync reads it; the tests' `Scripted::ok_json(self, url: &str, body: &Value) -> Self`, `sync(host, resource, cursor, settings) -> Result<SyncPage, PluginError>` and `settings(repos: &[&str]) -> Value` (`plugins/github/tests/common/mod.rs`), and `tests/manifest.rs`' own `page_of(resource: &str, body: Vec<u8>) -> SyncPage`, which syncs `body` as `octo/alpha`'s answer.
- Produces: the `repository` resource's field `clone_url` (`text`, role `clone_url`, not sortable, not filterable), present exactly when the rule in Global Constraints keeps GitHub's value; in `repos.rs`, the private `fn clone_url(repo: &str, body: &Value) -> Option<Value>`.

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints).

- [ ] **Step 2: Write the failing tests and the fixtures.**

  `plugins/github/tests/fixtures/repo_widgets.json` gains `"clone_url":"https://github.com/octo-org/widgets.git"`, and `repo_gadgets.json` gains `"clone_url":"https://github.com/octo-org/gadgets.git"` (each one line of JSON still).

  In `plugins/github/tests/repos.rs`, `lists_one_repository_per_call_and_completes_the_snapshot_on_the_last`: the exact `fields` of gadgets gain `"clone_url": "https://github.com/octo-org/gadgets.git"`, and after the widgets assertions add `assert_eq!(item.fields["clone_url"], json!("https://github.com/octo-org/widgets.git"));`. Then:

  ```rust
  /// The record's `clone_url` when GitHub answers `value` as octo-org/widgets' `clone_url`.
  fn kept_clone_url(value: Value) -> Option<Value> {
      let body = json!({"html_url": "https://github.com/octo-org/widgets",
                        "updated_at": "2026-03-02T10:05:00Z", "clone_url": value});
      let host = Scripted::new().ok_json(WIDGETS, &body);
      let page = sync(&host, "repository", None, settings(&["octo-org/widgets"]))
          .unwrap_or_else(|e| panic!("sync: {e:?}"));
      page.upserts[0].fields.get("clone_url").cloned()
  }

  #[test]
  fn the_clone_address_is_kept_as_github_writes_it_for_the_record_s_own_repository() {
      for url in [
          "https://github.com/octo-org/widgets.git",
          // GitHub's own spelling of a repository configured in lower case.
          "https://github.com/Octo-Org/Widgets.git",
      ] {
          assert_eq!(kept_clone_url(json!(url)), Some(json!(url)), "{url}");
      }
  }

  #[test]
  fn a_clone_address_of_anything_else_is_left_out() {
      let others = [
          json!("https://github.com/octo-org/gadgets.git"),
          json!("https://github.com/octo-org/widgets"),
          json!("https://github.com/octo-org/widgets.git/"),
          json!("https://github.com/octo-org/widgets.git?ref=main"),
          json!("https://github.com/octo-org/widgets.git#main"),
          json!("https://github.com/octo-org/team/widgets.git"),
          json!("https://github.com/octo-org/../widgets.git"),
          json!("https://github.com/octo-org/wid\u{200b}gets.git"),
          json!("http://github.com/octo-org/widgets.git"),
          json!("https://octo@github.com/octo-org/widgets.git"),
          json!("https://github.com:443/octo-org/widgets.git"),
          json!("https://GitHub.com/octo-org/widgets.git"),
          json!("https://api.github.com/octo-org/widgets.git"),
          json!("https://github.com.example.com/octo-org/widgets.git"),
          json!("git@github.com:octo-org/widgets.git"),
          json!("ssh://git@github.com/octo-org/widgets.git"),
          json!(""),
          json!(null),
          json!(7),
          json!(["https://github.com/octo-org/widgets.git"]),
          json!({"href": "https://github.com/octo-org/widgets.git"}),
      ];
      for value in others {
          assert_eq!(kept_clone_url(value.clone()), None, "{value}");
      }
  }
  ```

  `repos.rs` imports `Value` with `json` (`use serde_json::{json, Value};`).

  In `plugins/github/tests/manifest.rs`, add `FieldType` and `Role` to the `smithagents_plugin_protocol` import. `edge_repository`'s JSON gains `"clone_url": {"href": "https://github.com/octo/alpha.git"}` (a value of the wrong kind; `records_at_and_past_each_limit_are_kept_cut_to_fit`'s key list `["description", "repository", "stars"]` stays as it is). `pages_from_every_fixture` gains, after the `edge_repository` page, `pages.push(("repository", page_of("repository", alpha_with_its_clone_url())));`, with this helper beside `edge_repository`:

  ```rust
  /// `octo/alpha`'s own answer, with GitHub's clone address for it.
  fn alpha_with_its_clone_url() -> Vec<u8> {
      serde_json::to_vec(&json!({
          "html_url": "https://github.com/octo/alpha",
          "updated_at": "2026-01-01T00:00:00Z",
          "clone_url": "https://github.com/octo/alpha.git",
      }))
      .unwrap_or_else(|e| panic!("octo/alpha's answer: {e}"))
  }
  ```

  `every_record_the_plugin_makes_fits_the_manifest` counts the repository records that carry `clone_url` and asserts there is one (the rest of it unchanged):

  ```rust
  #[test]
  fn every_record_the_plugin_makes_fits_the_manifest() {
      let m = manifest();
      let mut clone_urls = 0;
      for (kind, page) in pages_from_every_fixture() {
          let decl = m.resource(kind).unwrap();
          assert!(!page.upserts.is_empty(), "{kind}");
          for item in &page.upserts {
              assert_eq!(decl.check_item(item), Ok(()), "{kind} {}", item.id);
              // Every key the plugin writes is one the resource declares.
              for key in item.fields.as_object().unwrap().keys() {
                  assert!(decl.field(key).is_some(), "{kind} {}: {key}", item.id);
              }
              if kind == "repository" && item.fields.get("clone_url").is_some() {
                  clone_urls += 1;
              }
          }
      }
      // A kept clone address is among the records, so its declaration is held against one.
      assert!(clone_urls > 0, "no repository record carries clone_url");
  }

  #[test]
  fn a_repository_s_clone_address_carries_the_role_clone_url_and_nothing_else_does() {
      let m = Manifest::parse_strict(include_str!("../plugin.toml")).unwrap();
      assert_eq!(m.notes(), &[]);
      let f = m
          .resource("repository")
          .unwrap()
          .role_field(Role::CloneUrl)
          .unwrap();
      assert_eq!(
          (
              f.key.as_str(),
              f.label.as_str(),
              f.ty,
              f.sortable,
              f.filterable
          ),
          ("clone_url", "Clone address", FieldType::Text, false, false)
      );
      for other in ["branch", "issue", "pull_request"] {
          let decl = m.resource(other).unwrap();
          assert!(decl.role_field(Role::CloneUrl).is_none(), "{other}");
      }
  }
  ```

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-github --no-fail-fast --test repos --test manifest` (`--no-fail-fast`, so both test files run and report). Expected, with nothing read yet: FAIL in `repos`' `lists_one_repository_per_call_and_completes_the_snapshot_on_the_last` (gadgets' fields lack `clone_url`) and `the_clone_address_is_kept_as_github_writes_it_for_the_record_s_own_repository` (`None`); FAIL in `manifest`'s `a_repository_s_clone_address_carries_the_role_clone_url_and_nothing_else_does` (no such field) and `every_record_the_plugin_makes_fits_the_manifest` (`no repository record carries clone_url`). `a_clone_address_of_anything_else_is_left_out` and `records_at_and_past_each_limit_are_kept_cut_to_fit` pass. Report the four failing lines.

- [ ] **Step 4: Show the refusals red.** In `repos.rs`, add `("clone_url", opt_str(body, "clone_url").map(|url| json!(url)))` after `pushed_at` in `item`'s `fields` (any string kept), declare nothing yet, and run `nice -n 10 cargo test -p smithagents-plugin-github --no-fail-fast --test repos --test manifest`. Expected: `repos`' two first tests now pass; FAIL in `a_clone_address_of_anything_else_is_left_out` (its first value, another repository's address, is kept), `every_record_the_plugin_makes_fits_the_manifest` (`repository github.com/octo/alpha: clone_url`: the fixtures' addresses are kept for `octo/alpha`, and the key is not declared) and `a_repository_s_clone_address_carries_the_role_clone_url_and_nothing_else_does` (still no such field). `records_at_and_past_each_limit_are_kept_cut_to_fit` passes (an object is no string). Report the three failing lines.

- [ ] **Step 5: Implement `fn clone_url(repo: &str, body: &Value) -> Option<Value>` in `plugins/github/src/repos.rs`, and declare the field.** `item` writes `("clone_url", clone_url(repo, body))` after `pushed_at`, in place of Step 4's line. The rule is the one in Global Constraints (Decision 3):

  ```rust
  /// GitHub's `clone_url` for `repo` (a configured `owner/name`), as GitHub
  /// wrote it, when it is `https://github.com/<owner>/<name>.git` for that
  /// very repository, its name spelled in any case. Anything else (another
  /// repository or host, a user, a port, a query, plain http, an ssh form) is
  /// left out.
  fn clone_url(repo: &str, body: &Value) -> Option<Value> {
      let url = opt_str(body, "clone_url")?;
      let path = url
          .strip_prefix("https://github.com/")?
          .strip_suffix(".git")?;
      path.eq_ignore_ascii_case(repo).then(|| json!(url))
  }
  ```

  No import changes. The module doc becomes: `The \`repository\` resource: one repository per call, with GitHub's clone address when it is the repository's own.` In `plugins/github/plugin.toml`, the field block of Global Constraints goes right after the `pushed_at` field and before `# A branch's id is …`, under the comment `# GitHub's https clone address, kept only when it names this repository on github.com.` Run the same command: every test passes.

- [ ] **Step 6: Show the declaration's guard red.** Remove the `clone_url` field block from `plugins/github/plugin.toml` for a moment (the reader of Step 5 stays) and run `nice -n 10 cargo test -p smithagents-plugin-github --no-fail-fast --test repos --test manifest`. Expected: FAIL in `every_record_the_plugin_makes_fits_the_manifest` (`repository github.com/octo/alpha: clone_url`: the one kept address, `octo/alpha`'s own page, is held against a declaration that lacks it) and in `a_repository_s_clone_address_carries_the_role_clone_url_and_nothing_else_does`; nothing else. Report both lines, then put the block back exactly as it was.

- [ ] **Step 7: Run the tests and see them pass** — `nice -n 10 cargo test -p smithagents-plugin-github` (every test, the manifest's `every_record_the_plugin_makes_fits_the_manifest`, `records_at_and_past_each_limit_are_kept_cut_to_fit` and `the_manifest_ships_one_monitor_and_it_parses` among them).

- [ ] **Step 8: The task's checks** (Global Constraints). `plugin_e2e` now stores each repository record with `clone_url`, which the manifest declares; `pack` compares the packed manifest with this source; `wasm` builds the component with the new reader.

- [ ] **Step 9: Commit** — `feat(github): a repository record carries its clone address`, body: GitHub's `clone_url` becomes the field `clone_url` with the role `clone_url`, kept as GitHub writes it only when it is `https://github.com/<owner>/<name>.git` for the record's own repository, so the clone is only ever offered the address of the repository the record names, over https, with no user, port or query.

---

### Task 2: GitHub declares itself the host of `github.com`

The manifest gains `[provides.host]`. From this commit the daemon decides at its start that GitHub holds `github.com`: a repository whose `origin` is on `github.com` reads GitHub as its host, an agent's pull request starts GitHub's `open_pull_request`, a clone from `https://github.com/…` is given GitHub's sign-in when GitHub is on and ready, and GitHub's status and its `token`'s row say `git_hosts` `["github.com"]`. No plugin code changes.

**Files:**
- Modify: `plugins/github/plugin.toml` (the table), `plugins/github/src/lib.rs` (its module doc)
- Test: `plugins/github/tests/manifest.rs`

**Interfaces:**
- Consumes: `Manifest::provides(&self) -> &Provides` (`provides().host: Option<HostRole>`), `HostRole`, `HostGit`, `Manifest::pull_request_binding(&self) -> Option<PullRequestBinding>`, `ManifestError::HostBadHosts`, `Manifest::hosts(&self) -> &[String]`, `SecretDecl::hosts` ("The daemon's side, as built"). Nothing of Task 1: the role binds plan 1's `open_pull_request`, unchanged.
- Produces: GitHub's `[provides.host]`, exactly the block in Global Constraints. The daemon reads it as `HostHolder { plugin_id: "github", git_secret: Some("token"), git_user: Some("x-access-token"), pull_request: Some(PullRequestBinding { action: "open_pull_request", resource: "repository", draft: true, closes: Some("issue") }) }` for `github.com`.

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints).

- [ ] **Step 2: Write the failing tests.** In `plugins/github/tests/manifest.rs`, add `ManifestError` to the `smithagents_plugin_protocol` import, and:

  ```rust
  /// GitHub's compare page, as the role declares it.
  const COMPARE: &str = "https://github.com/{path}/compare/{base}...{head}?expand=1";

  /// The role's `hosts` line in GitHub's manifest.
  const ROLE_HOSTS: &str = "hosts = [\"github.com\"]";

  #[test]
  fn github_is_the_host_of_github_com_and_gives_git_its_token() {
      let m = Manifest::parse_strict(include_str!("../plugin.toml")).unwrap();
      assert_eq!(m.notes(), &[]);
      let role = m
          .provides()
          .host
          .as_ref()
          .expect("GitHub declares [provides.host]");
      assert_eq!(role.hosts, ["github.com"]);
      let git = role.git.as_ref().expect("the role gives git a secret");
      assert_eq!(
          (git.secret.as_str(), git.user.as_str()),
          ("token", "x-access-token")
      );
      assert_eq!(role.pull_request.as_deref(), Some("open_pull_request"));
      let compare = role
          .compare
          .as_deref()
          .expect("the role declares a compare page");
      assert_eq!(compare, COMPARE);
      // Filled with `origin`'s own spelling, as the daemon fills it.
      let filled = compare
          .replace("{path}", "Octo/Alpha")
          .replace("{base}", "main")
          .replace("{head}", "agent/mercury-1a2b3c4d");
      assert_eq!(
          filled,
          "https://github.com/Octo/Alpha/compare/main...agent/mercury-1a2b3c4d?expand=1"
      );
      // The plugin's own requests, and the token in them, still go to the API host alone.
      assert_eq!(m.hosts(), ["api.github.com"]);
      assert_eq!(m.secrets()[0].hosts, ["api.github.com"]);
  }

  #[test]
  fn the_role_binds_open_pull_request_with_its_draft_and_its_closing_issue() {
      let m = Manifest::parse_strict(include_str!("../plugin.toml")).unwrap();
      let b = m.pull_request_binding().expect("the role binds an action");
      assert_eq!(
          (
              b.action.as_str(),
              b.resource.as_str(),
              b.draft,
              b.closes.as_deref()
          ),
          ("open_pull_request", "repository", true, Some("issue"))
      );
  }

  #[test]
  fn the_role_takes_only_exact_host_names() {
      let source = include_str!("../plugin.toml");
      // The role's line is there once, so each replacement below changes it.
      assert_eq!(source.matches(ROLE_HOSTS).count(), 1);
      // Two exact names are taken: the refusals below are about the names.
      let two = source.replacen(
          ROLE_HOSTS,
          "hosts = [\"github.com\", \"gist.github.com\"]",
          1,
      );
      let parsed = Manifest::parse(&two);
      assert!(parsed.is_ok(), "{:?}", parsed.err());
      for host in [
          "*.github.com",
          ".github.com",
          "github.com.",
          "github.com:443",
          "GitHub.com",
          "github",
          "https://github.com",
      ] {
          let text = source.replacen(ROLE_HOSTS, &format!("hosts = [{host:?}]"), 1);
          assert_eq!(
              Manifest::parse(&text).err(),
              Some(ManifestError::HostBadHosts),
              "{host}"
          );
      }
  }
  ```

  The code above is as `rustfmt` lays it out (checked with `rustfmt --emit stdout` on a scratch copy); `cargo fmt --all --check` still judges it.

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-github --test manifest`. Expected: FAIL in all three. `github_is_the_host_of_github_com_and_gives_git_its_token`: no `[provides.host]`. `the_role_binds_open_pull_request_with_its_draft_and_its_closing_issue`: no binding. `the_role_takes_only_exact_host_names` is red on its count line only (the role's line found 0 times): its seven refusals are the manifest reader's (`check_hosts`, `is_host_name`), which already exist and were shown red where the reader was built; here they pin that GitHub's role can never take such a name, and the positive control shows they refuse the names, not the replacement.

- [ ] **Step 4: Declare the role.** In `plugins/github/plugin.toml`, right after the `[sign_in.command]` table and before `[[settings]]`, the block of Global Constraints, under this comment:

  ```toml
  # The git host this plugin serves. While it is on and ready, git may be given
  # the `token` secret for https://github.com, as the user x-access-token, and
  # an agent's pull request is opened with `open_pull_request`.
  ```

  `plugins/github/src/lib.rs`'s module doc gains, after its first paragraph: `Its manifest also makes it the host of \`github.com\` (\`[provides.host]\`): git may be given the \`token\` secret for that host, and an agent's pull request is opened with \`open_pull_request\`. A repository record's \`clone_url\` is its address for a clone. The plugin itself never runs git and never sees the token.`

- [ ] **Step 5: Run the tests and see them pass** — `nice -n 10 cargo test -p smithagents-plugin-github` (every test, the strict read with no note among them; `tests/actions.rs`' contract-1 refusal still names `comment`, since `Manifest::parse` checks the actions before the role).

- [ ] **Step 6: The task's checks** (Global Constraints). `plugin_e2e` now starts its manager with GitHub holding `github.com` (alone, so its `not_honoured` stays `[]`, which the test asserts) and its categories `context` and `host` (it asserts `context` is among them); `plugin_discovery` discovers the packed manifest with the role; `pack` and `wasm` as in Task 1.

- [ ] **Step 7: Commit** — `feat(github): GitHub declares itself the host of github.com`, body: `[provides.host]` with `hosts = ["github.com"]`, git given the `token` secret as `x-access-token`, `open_pull_request` bound as the action that opens a pull request, and GitHub's compare page with `?expand=1`; the plugin's own request hosts and the token's stay `api.github.com`; no plugin code changes.

---

## After the last task

- **The full check**, by the coordinator, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, clean when it prints `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0`, the clippy figure is not above the branch's, and no test daemon of the worktree is left; judged by those exits, never by pass counts. No merge: plans 2a, 2b, 3 and 4 merge into `main` together.
## The real runs

The coordinator's, never a test's or a builder's. Findings go to `.superpowers/roadmap/recordings/github/`, with no token, account or private repository name.

- **R-H6 gates Task 2** (ruled with this plan; it narrows plan 2b's "The real runs", whose other terms stand). No Task 2 dispatch is written until R-H6's record exists there.
  - *When:* on a daemon built from this branch, from a commit whose full check passed, BEFORE Task 2's commit (the one that adds `[provides.host]`): through Task 1 no plugin holds `github.com`. If it is ever run after Task 2, GitHub is turned off in the scratch home (`POST /v1/plugins/github/disable`) before the clone.
  - *Guards:* the scratch home is never given GitHub's settings or a `token` entry; `gh` is never on the daemon's `PATH` for the run (GitHub's `gh auth token` would read the owner's own login), shown by a lookup of `gh` under the run's exact environment with its exit code printed; the anonymous pre-check (plan 2b's `ls-remote --symref`, with the credential helpers emptied) runs on the same address immediately before the clone, and the run stops unless it exits 0 (a clone with no credential keeps the system's credential helper, so a 401 would ask the Keychain).
  - *Proof that no credential was given:* the record keeps the daemon's `a clone started` line with `sign_in=false` (`plugin=-` before Task 2; `plugin=github` after it, with GitHub off).
  - *Else as plan 2b ruled:* `--git-bin /usr/bin/git`, its pre-check of `init.defaultBranch`, the exact libgit2 address, a scratch `--home` and a scratch folder.
  - A run with GitHub on and configured is R-H3, on the owner's word, never R-H6.
- **R-H1** (a pull request through the sheet, with a step where GitHub's sign-in reads signed out) and **R-H3** (a clone of a private scratch repository from its record with GitHub's sign-in, then with GitHub turned off; `.git/config` holds no credential and `origin` is the record's `clone_url`) need plan 4's app and gate the joint merge, each with the owner's word first. Neither gates a task of this plan.

## For plan 4

What plan 3 needs or leaves that is missing outside `plugins/`, each with why:

1. **Nothing reads `[provides.host] compare`.** `HostHolder` has no `compare` member, and B4's `compare_url` (`crates/server/src/service/containers.rs`) still builds `github.com`'s address in the daemon (call 20). After this plan GitHub declares the template; plan 4 adds the member and fills it as H1 says. The filler must refuse a `{base}` or `{head}` with a `/`-separated part that is empty, `.` or `..` (plan 1's branch rule, which the design's Correction 1 gave to "plan 3's compare address": nothing in the plugin fills it), besides percent-encoding each but `A-Za-z0-9-._~/`.
2. **Nothing applies H2's rule to a record's `clone_url`.** `Role::CloneUrl` has no reader under `crates/`. "A record's value is used only when it is an address the clone takes and `remote_identity` reads it as the record's own `repository` value" must be checked where `Clone to <runtime>…` is offered and sent, for any host plugin's record, an installed one's included: the GitHub plugin keeps only such values after this plan, but the daemon trusts no plugin's record. `remote_identity` and `clone_source` live in `crates/server`, which the app does not link, so plan 4 decides whether the check is a daemon answer or a function in `crates/core`.
3. **An end-to-end pin of GitHub's address.** A `plugin_e2e.rs` assertion that a synced GitHub repository record's `clone_url` passes `clone_source` and that its identity is the record's `repository` value: plan 3 cannot touch `crates/`.
4. **GitHub's status through the daemon.** A `plugin_e2e.rs` assertion that GitHub's `provides` includes `host`, that its `git_hosts` and its `token`'s `SecretStatus.git_hosts` are `["github.com"]`, and that its `not_honoured` stays empty.
5. **The guides** (S12). `docs/plugins.md`: the manifest reference's `[provides.host]` and the role `clone_url` (plan 2a's "For later plans"), and the GitHub section: the `repository` row's field `clone_url`, and that GitHub serves `github.com`, gives git its `token` as `x-access-token` ("Also given to git for github.com."), binds `open_pull_request` and declares its compare page.
6. **Plan 2b's fix-round minors N1, N3 and N4** (`.superpowers/roadmap/drafts/a3p2b-fixwave-review.md`), for plan 4's first commit: the take-back leaves and warns unless the clone's own folder still resolves to itself, so a link put in place of a folder it made never sends the removal outside (N1); the test expects no `GIT_ALLOW_PROTOCOL` only on the calls `clone_command` builds, and the design's Correction 4 says "a call `clone_command` builds with no credential" (N3); `tests/clone_hosts.rs` asserts the credential without printing the token (N4). Plan 2b's N2, N5 and N6 land with this plan's commit (the status block).
