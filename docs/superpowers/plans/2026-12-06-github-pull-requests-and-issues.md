# GitHub's Pull Requests and Issues (the plugin's part) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-06.** Written against `main` at `0c7962c`. **Built and merged into `main` alone** (`16fc5d66`). Plan 1 of the A3 design "hosts through plugins" (its "Suggested split into plans", item 1): the plugin-only plan. **It merges into `main` alone** (decision 168, W6), independent of plans 2a, 2b, 3 and 4, which share one branch and merge together later. It needs only D3 (merged). Each task is checked by decision 171's plugin-only check; the full check runs once, after the last task, before the merge. Rulings behind it: `.superpowers/roadmap/drafts/a3-rulings.md` (decision 168) and the pre-flight's S16, S19 and S22 (`drafts/a3-preflight.md`); this plan's own pre-flight is ruled in `drafts/a3p1-rulings.md` and applied here (Decisions 4, 6 and 14 depart from the design's text).

**Goal:** The GitHub plugin gains two remote actions, `open_pull_request` on a repository's record and `create_issue` on the issue resource, each planned by the plugin, approved by the owner exactly as shown, and sent by the daemon, so that "Open pull request" is offered on a row of the Repositories tool and "New issue" in the Issues tool's toolbar by D3's app as built.

**Architecture:** Both actions are fulfilled by the plugin's code (contract 2), as `comment` and `set_state` are. `open_pull_request` checks its record and inputs, reads the head branch and the base branch through a reader of its own that keeps a 404 (`http::find`), reads the open pull requests from the head into the base, and plans one `POST …/pulls` whose `source_version` is the head's commit; `create_issue` reads nothing and plans one `POST …/issues`. Each action is a module under `plugins/github/src/actions/`, reached from `actions::plan` and `actions::complete`; `actions.rs` keeps what the four actions share (the status mapping of GitHub's answer, the readers of its message and link). The reader and the tests' shared helpers come first (Task 1). The manifest declares the two actions only once their plan and outcome are whole (Task 6); the guide's GitHub section follows (Task 7).

**Tech Stack:** Rust stable, edition 2021; `serde_json`; `smithagents-plugin-sdk` (the plugin), `smithagents-plugin-protocol` (its tests). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md` (committed on `feat/hosts-github-actions`, `b72279b`; read it there with `git show b72279b:docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md` until it is on `main`). Read "The rule: a provider's work lives in its plugin", "GitHub as the first host (the plugin's part)", "Issues", "How it is tested" (its first bullet) and "Real runs this part needs" (R-H1, R-H2) before any task. Every rule below comes from them unless "Decisions made while planning" says otherwise. The pattern to follow is the plugin's own `comment` and `set_state` (`plugins/github/src/actions.rs`, `plugins/github/tests/actions.rs`).

## Global Constraints

**The rule and the scope**

- A provider's work lives in its plugin (decision 170). This plan touches only `plugins/github/plugin.toml`, `plugins/github/src/` and `plugins/github/tests/`, and in Task 7 only, `docs/plugins.md`'s GitHub section. Nothing under `crates/`, `tools/`, `web/`, and not `plugins/github-wasm` (its five lines wrap the crate and need no change). No role, no `[provides.host]`, no `clone_url` field, no compare address: those are plans 2a and 3.
- No migration; `smithagents_core::PROTOCOL` unchanged; no wire type; GitHub's manifest stays `contract = 2`.
- No new crate dependency, development ones included: the root `Cargo.lock` is outside `plugins/`, and the crate must keep building for `wasm32-wasip2`.
- `unsafe` stays forbidden. Rust stable, edition 2021.

**Tests**

- Tests run no real program, no network, no `gh` and no app. GitHub is answered by `Scripted` (`plugins/github/tests/common/mod.rs`), which answers only the exact addresses a test gives it and panics on any other, so a read the plan should not make fails the test; `assert_standard` checks a read's method, headers and credential. Nothing captures the screen or opens a native dialog.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Tests use `octo/alpha` (and `octo/beta` for another repository), the branch `agent/mercury-1a2b3c4d`, and the commits `5d4a7e3c9f1b6a8c0e2f4b5d7c9a1e3f6b8d0a2c` and `6e5b8f4d0a2c7b9d1f3a5c6e8d0b2f4a7c9e1b3d`.
- A request body is compared byte for byte with `serde_json::to_vec` of a `json!` value whose members are listed in the order the plugin inserts them (`title`, `head`, `base`, `body`, `draft`; `title`, `body`, `labels`), so the bytes agree whatever map `serde_json` is built with: sorted by name in the plugin's own build and the shipped component, in the order inserted when a whole-workspace build turns on the app's `preserve_order` (Decision 4).
- Every test that gets a plan (`Ok`) also asserts `plan.validate()` is `Ok`: the contract's caps (a summary and each detail at most 4 KiB, at most 20 details) hold for every plan the plugin makes.

**The log and the errors**

- The plugin's log and its errors never hold a token, a record's text a person typed (a title, a description, a label) or a path. The plugin logs nothing new. A refusal names only what the design's sentences name: a repository, a branch, an issue's number, a pull request's number and link, and GitHub's own `message` and the first entry of its `errors` (Decision 7).
- The text a plan sends holds no hidden character (`smithagents_plugin_sdk::text::hidden`) the plugin added: the app cannot approve a plan whose shown text is not what is sent (decision 118). The plugin neither strips nor refuses one the owner typed (Decision 9).

**Words**

- The grouping is a Workspace, never a "Space", and never "a Workspace runs" anywhere; the product is SmithAgents. The plugin's sentences say "GitHub", "pull request", "issue", "branch".

**Lints** (rules.md, decision 129)

- New and changed code meets the six counted lints: no `.unwrap()` or `.expect()` outside a `#[test]` function or a `#[cfg(test)]` module (a helper in a `tests/` file is not a test to clippy: it returns a `Result` or fails with `unwrap_or_else(|e| panic!("…: {e}"))`, or `unwrap_or_else(|| panic!("…"))` for an `Option`); a `pub` function returning a `Result` has `# Errors`; no function over about 100 lines, test functions included (split a long test in two); no `as` cast that can wrap (`usize::from(byte >> 4)`, not `as usize`).
- `cargo fmt` only with `--check`: the builder guard refuses a `cargo fmt` that writes, so formatting is fixed by hand.

**Names, addresses and texts** (from the design; the plan's own additions are marked *plan*)

- Action ids, labels and inputs exactly as the design's manifest writes them (Task 6 quotes it).
- A target or a `repository` input is a repository's identity, `github.com/<owner>/<name>`, each part as `valid_repo` checks a configured repository (`plugins/github/src/lib.rs`); otherwise refused `this record names no repository`.
- `head` and `base`: 1 to 1,024 bytes, no control character (`char::is_control`), and *plan:* no `/`-separated part that is empty, `.` or `..` (Decision 2); otherwise refused (`PluginError::Refused`, *plan*, Decision 3, ruled) `<name> is not a branch name GitHub can take: it must be 1 to 1,024 bytes, with no control character and no part that is empty, "." or "..".` `<name>` is the value's first 200 characters written as `{:?}` writes a string (quoted, a control character escaped); never a token. Absent or not a string: `input "<key>" is missing` (the existing `no_input`), unchanged.
- In an address, `head` and `base` are percent-encoded: every byte but `A-Za-z0-9-._~/` as `%` and two upper-case hex digits (`agent/mercury-1a2b3c4d` keeps its `/`; `+`, `&`, `=`, `#`, `?`, `%`, a space and every non-ASCII byte are escaped). In a request body they are written as given, by the JSON encoder.
- The reads, in this order, each a `GET` with the plugin's three headers and the `token` named by key:
  1. `https://api.github.com/repos/<owner>/<name>/branches/<head>` through `http::find`: 404 refused `<head> is not on GitHub in <owner>/<name>: push or deliver it first.`; 200 gives `commit.sha`, which must be 40 hex digits.
  2. `https://api.github.com/repos/<owner>/<name>/branches/<base>` through `http::find`: 404 refused `<base> is not a branch of <owner>/<name> on GitHub.`
  3. `https://api.github.com/repos/<owner>/<name>/pulls?state=open&head=<owner>:<head>&base=<base>&per_page=1` through `http::get`, which must answer an array. *Plan* (Decision 6): an entry refuses only when it is an object whose `head.ref` is `head` and whose `base.ref` is `base` (strings, equal byte for byte); any other entry matches nothing, and the plan goes on, GitHub's own 422 at the send being the backstop. The first matching entry is refused `Pull request #<n> from <head> into <base> is open already: <link>.`, or `… is open already.` when its `html_url` is not a link the plugin keeps; `A pull request from <head> into <base> is open already: <link>.` (or `… already.`) when it has no `number`.
  Any other answer of a read is as `http::get` answers a sync's (401 `GitHub rejected the token`, a rate limit, 301 `<owner>/<name>: repository moved`, another status `GitHub returned status <n>`); an answer of an unexpected shape is `PluginError::Other` `<owner>/<name>: GitHub sent an unexpected answer` (Decision 8).
- `closes`, when given: exactly `github.com/<owner>/<name>#<n>` of the run's own repository, `<n>` ASCII digits making a whole number of 1 or more; otherwise refused `The issue to close is not in <owner>/<name>.`
- `open_pull_request`'s plan: summary `Open a pull request in <owner>/<name>: <head> into <base>`; details, in this order:
  1. `<head> is at <first 7 characters of the commit> on GitHub now.`
  2. `Opened as the account of the GitHub sign-in.`
  3. *plan* (Decision 4): `Titled "<title>".`, the whole detail cut to 512 characters with `truncate_title`'s rule (a long title loses its end and the closing `".`).
  4. `As a draft.`, when `draft` is `true`.
  5. When `closes` is given, *plan* (Decision 14), by the record's `default_branch` (a string that is not empty; else the record has none): `It closes #<n> when it merges.` when `base` is it; `GitHub closes #<n> only when a pull request merges into <default_branch>.` when `base` is another, the whole detail cut to 512 characters with `truncate_title`'s rule (a long default branch loses its end and the full stop); `GitHub closes #<n> only if this pull request merges into the repository's default branch.` when the record has none.

  One `POST https://api.github.com/repos/<owner>/<name>/pulls` (`http::write`) of `{"title", "head", "base", "body", "draft"}`, the members as the JSON encoder writes them (sorted by name in the shipped component; Decision 4): `body` the `body` input (empty when absent or null) followed, when `closes` is given, by `\n\nCloses #<n>` whatever the base; `draft` the `draft` input (`false` when absent or null). `source_version` the head's commit.
- `create_issue`'s plan: summary `Open an issue in <owner>/<name>: <title>` (*plan:* the title cut to 512 characters there, Decision 10); details `Opened as the account of the GitHub sign-in.` and, *plan* (Decision 4), when there are labels, `Labelled <a>, <b>.` (the strings sent, in the input's order, joined by `, `), the whole detail cut to 512 characters with `truncate_title`'s rule. One `POST https://api.github.com/repos/<owner>/<name>/issues` of `{"title", "body", "labels"}`, the members as the JSON encoder writes them: `body` empty when absent or null, `labels` the strings of the `labels` input, left out when there are none. No read; no `source_version`.
- GitHub's answer to either write, the mapping `comment` has: any 2xx is done (so nobody repeats a write that landed); 401 `PluginError::Auth` `GitHub rejected the token`; 403, 404, 410 and 422 refused `GitHub refused: <reason>` or, with no reason, `GitHub returned status <n>`; 409 and 412 `PluginError::Conflict` `GitHub returned status <n>`; anything else `PluginError::Http` `GitHub returned status <n>`. For these two actions `<reason>` is the answer's string `message` followed, when its `errors` array's first entry has a string `message` that shows something, by `: ` and that, the two cut to 200 characters together (Decision 7).
- Done, 200 or 201: `Opened pull request #<number>` (`Opened a pull request` when the answer has no `number`), sync `["pull_request"]`; `Opened issue #<number>` (`Opened an issue`), sync `["issue"]`; the link is the answer's `html_url` only when `link()` keeps it (`https` on `github.com`). Done, any other 2xx (*plan*, Decision 5): `GitHub accepted the request to open a pull request (status <n>)` or `GitHub accepted the request to open an issue (status <n>)`, no link, the same sync.
- D3's claim, not the plugin, keeps runs apart (the pre-flight's S1): `claim_key` (`crates/server/src/plugins/manager/actions.rs`) is the plugin, the action, the resource and the record, so one `open_pull_request` run is open at a time per repository whatever its head, and one `create_issue` run at a time across all repositories (it has no record). While a run is open (waiting for a decision or being sent), the daemon refuses a second start (`action_in_progress`); the plugin's read of the open pull requests catches only one opened after the first was sent, by an agent or by hand. No code and no test in this plan: the claim is D3's. D3's tests pin it on a record (`one_run_at_a_time_per_action_and_record`, `crates/server/tests/plugin_actions.rs`); the claim of an action with no record, `create_issue`'s, rests on `claim_key`'s code alone, which no test pins (a follow-up for D3, not this plan's).

**The checks of each task** (decision 171), every cargo command under `nice -n 10`, in the foreground:

- `nice -n 10 cargo fmt --all --check`, exit 0.
- **The plugin's clippy** is one cargo command, `CLIPPY` below, run twice at the task's end, and its figure also once before the task's first change:
  `CLIPPY` = `nice -n 10 cargo clippy -p smithagents-plugin-github --all-targets --message-format=short -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`
  1. `CLIPPY 2>&1 | grep -E '^error'` prints nothing (`-D warnings` makes every other lint, an unused import among them, an error).
  2. `CLIPPY 2>&1 | awk -f ../../.superpowers/roadmap/clippy-count.awk` prints the six lints' figure, unique by place and message in either output format (cargo replays cached warnings in the format they were first printed in, decision 154): not above the figure it printed before the task's first change. Report both figures.
- `nice -n 10 cargo test -p smithagents-plugin-github` (Tasks 1 to 6), exit 0.
- The tests outside `plugins/` that link or read the GitHub plugin (Tasks 1 to 6), each exit 0: `nice -n 10 cargo test -p smithagents-server --test plugin_e2e`, `nice -n 10 cargo test -p smithagents-plugins-tool --test pack`, `nice -n 10 cargo test -p smithagents-plugin-host --test wasm` (it packs the GitHub component for wasm).
- Task 7 instead: `nice -n 10 cargo test -p smithagents-plugin-protocol --test manifest --test monitors` (both parse `docs/plugins.md`), exit 0. Decision 171 adds these for a task that touches `docs/plugins.md`; Task 7 runs them in place of the plugin's set because it changes only that file, which neither the plugin's tests nor `plugin_e2e`, `pack` or `wasm` read (the pre-flight's S9).
- Judge each by its exit, never by pass counts. Never run `gate.sh` in a task: the full check runs once after the last task ("After the last task").
- One commit per task: `git commit -m "<subject>" -m "<body: what changed and why>" -m "<the co-author trailer your session gives>"`, never a here-document. Subjects in the style of `git log` (`feat(github): …`, `docs(plugins): …`).

## Decisions made while planning

1. **Every input is checked before the first read** (the design lists `closes` as step 5, after the three reads). The record, `head`, `base`, `title` and `closes` are read and checked first, so a refused input reads nothing (pinned by `Scripted` with no address). When an input is refused and a branch is also missing, the input's refusal answers. *Cost if wrong:* none; the same refusals, in another precedence.
2. **A branch name with an empty, `.` or `..` part is not a branch name.** The design's encoding keeps `.` and `/`, and the host parses every address with `Url::parse` (`crates/plugin-host/src/http.rs`, `check_url`), which resolves dot segments: `head = "../../../../user"` would make the plan's first read a `GET https://api.github.com/user` with the token (`../../../user` reaches `https://api.github.com/repos/user`; the pre-flight's S3). git refuses such names (`check-ref-format`), so no real branch is refused. *Cost if wrong:* none for a branch git can make.
3. **A malformed branch name is refused** (ruled by the coordinator, 2026-12-06, replacing the planner's "fails the run"). The design says "the plugin's input error" without a sentence. The owner typed the name, so it is `PluginError::Refused`, the SDK's kind for "a reason a person can act on", which ends the run with nothing sent: `<name> is not a branch name GitHub can take: it must be 1 to 1,024 bytes, with no control character and no part that is empty, "." or "..".` `<name>` is the value's first 200 characters, written as `{:?}` writes a string (quoted, so an empty name shows as `""`, and a tab as `\t`). A missing input keeps the existing `no_input` (`PluginError::Other`, `input "head" is missing`). A valid name of hundreds of bytes may lose a sentence's tail to the daemon's caps (a run's message cut to 1,024 bytes, each summary and detail shown cut to 200 characters): `push or deliver it first`, an open pull request's link, `into <base>` from the shown summary, or the commit from the first detail. Accepted (the pre-flight's S4, ruled): an agent's branch is short (`agent/<name>-<8 hex>`). *Cost if wrong:* wording; the kind is one line.
4. **The request's members are always the same, and the two the sheet may hide are said** (corrected by the pre-flight's W2, ruled 2026-12-06, option (b); the design names neither detail). `open_pull_request` always sends `title`, `head`, `base`, `body` (`""` when absent) and `draft` (`false` when absent); `create_issue` always `title` and `body`, and `labels` only when there are some. The plugin fills its `serde_json::Map` in that order, and the tests' `json!` lists them the same way, so the bytes agree in either build; what is sent is the members as the JSON encoder writes them: sorted by name in the shipped component, whose `serde_json` has no `preserve_order` (`cargo plugins pack` builds the wasm crate alone; only `crates/app` turns it on), so `base`, `body`, `draft`, `head`, `title` and `body`, `labels`, `title`. D3's sheet shows a body's first 8 KiB (`MAX_SHOWN_BODY_BYTES`), so past a long description the pull request's `title` and an issue's `labels` fall where the owner does not see them before approving. Each plan therefore gains one detail: `Titled "<title>".` for a pull request (after `Opened as …`), and `Labelled <a>, <b>.` for an issue with labels (after `Opened as …`; the strings sent, in the input's order, joined by `, `). Each whole detail is cut to 512 characters with `truncate_title`'s rule: a `tags` input holds up to 50 labels of 128 characters, which would pass `validate`'s 4 KiB otherwise. The sheet then shows each detail's first 200 characters, so a long title's detail shows the title's start. `draft` needs nothing: `As a draft.` is a detail already. The body with `closes` and no description is `\n\nCloses #<n>`, as the design's rule writes it (GitHub shows `Closes #7`). *Cost if wrong:* one more line on each sheet; without it, a description past about 8 KiB hides the pull request's title, or the issue's labels, from the owner who approves it.
5. **Any 2xx is done, for the two new writes too.** The design says "200 or 201 is done … anything else a failure naming the status, as `comment` does", but `comment` makes every 2xx done, so that a write that landed is never repeated (`plugins/github/src/actions.rs`'s module rule). Kept, with `GitHub accepted the request to open a pull request (status <n>)` and `GitHub accepted the request to open an issue (status <n>)`, no link, and the same sync. *Cost if wrong:* wording.
6. **An open pull request refuses by its own entry, not by the list's filter** (changed by the pre-flight's S5, ruled 2026-12-06; the design refuses on any entry of the filtered list, and this decision said so before). The read asks for `head=<owner>:<head>&base=<base>`, with the owner as the record's lower-case identity; whether GitHub matches it in that case is not settled by any test (R-H1 records it). An entry therefore refuses only when it is an object whose `head.ref` is `head` and whose `base.ref` is `base` (strings, equal byte for byte); an entry without them, with another value in either, or not an object matches nothing, and the plan goes on, GitHub's own 422 at the send (`A pull request already exists…`, read from `errors`, Decision 7) being the backstop. The first matching entry names the refusal; one with no `number` (a whole number of 1 or more) is refused `A pull request from <head> into <base> is open already.` (with `: <link>` before the full stop when its link is kept). *Cost if wrong:* if GitHub honours the filter, none; if it ever ignored it, a fork's pull request from a branch of the same name into `base` would still refuse the plan (the entry's `head.repo` is not read), and every other one no longer would.
7. **GitHub's `errors` are read for the two new actions only.** `comment` and `set_state` keep reading `message` alone, so their tests (`only_a_string_message_of_an_object_is_read_and_cut_at_200_characters` keeps `{"errors": [{"message": "hidden"}]}` as `GitHub returned status 422`) and their guide stay as they are. An answer with `errors` but no `message` is still `GitHub returned status <n>`. *Cost if wrong:* a comment's 422 says less than it could; one line extends it.
8. **An unexpected answer reads `<owner>/<name>: GitHub sent an unexpected answer`**, the design's sentence with the repository the plugin's `set_state` and syncs already prefix. *Cost if wrong:* wording.
9. **A hidden character the owner typed is passed on.** The plugin adds none (Task 3 pins it), and neither strips nor refuses one: as for a comment today, D3's sheet then shows no Approve and says why (decision 118). The daemon's route of plan 2a refuses one before the sheet (S4); the Repositories tool's form has no such route. *Cost if wrong:* an emoji with a variation selector typed into the form leads to a sheet the owner must cancel and retype.
10. **`create_issue`'s summary cuts the title to 512 characters** (`truncate_title`). A `text` input may hold 65,536 bytes, and `ActionPlan::validate` refuses a summary over 4 KiB (`MAX_PLAN_TEXT_BYTES`); the request carries the whole title. The daemon shows any summary cut to 200 characters anyway. *Cost if wrong:* none seen; without the cut, a title over about 4 KiB fails the run with the contract's error.
11. **The test helpers move into `tests/common/mod.rs`** (Task 1, with `http::find`, so that Task 2 stays one sitting: the pre-flight's S11). `header`, `assert_write`, `body_of` and `refused` leave `plugins/github/tests/actions.rs` for the shared module, written without `unwrap`, so the two new test files use them. *Cost if wrong:* none; test code.
12. **Two modules, `src/actions/open_pull_request.rs` and `src/actions/create_issue.rs`.** `actions.rs` (366 lines) would pass 700 otherwise; the status mapping, the readers of an answer and the repository check stay in `actions.rs`, which its child modules reach as `super::…`. A second percent-encoder is written there rather than reusing `branches.rs`'s `push_encoded_segment`, which keeps `+`, `&` and `=` (fine in a path, wrong in a query). *Cost if wrong:* none; where the code sits.
13. **The guide task edits the whole `### GitHub's actions` subsection, the section's first sentence and its "HTTP status mapping" bullet**, not only the table rows (S22): the prose says "two actions" twice and its bullets describe only `comment` and `set_state`; the mapping bullet says a 404 is a settings error, which after this plan holds for a sync's reads only (the pre-flight's S7). *Cost if wrong:* if S22 meant the rows alone, the section's prose says "two actions" beside four rows until plan 4.
14. **What `closes` is said to do depends on the base** (the pre-flight's W1, ruled 2026-12-06, option (a) amended; the design says `It closes #<n> when it merges.` for any base). GitHub reads a closing keyword only in a pull request into the repository's default branch (GitHub Docs, "Linking a pull request to an issue", checked by the coordinator 2026-12-06); into any other base it is ignored and merging closes nothing. The plan takes the default from its record's `default_branch` field, which the repository sync writes from GitHub's (`plugins/github/src/repos.rs`, at most 1,024 bytes); the record has none when the field is absent, null, not a string, or empty. Nothing is read for it. The last detail is `It closes #<n> when it merges.` when `base` is that default (equal byte for byte); `GitHub closes #<n> only when a pull request merges into <default_branch>.` when `base` is another, the whole detail cut to 512 characters with `truncate_title`'s rule as `Titled` and `Labelled` are (the pre-flight's S2-2: the stored default is at most 1,024 bytes today, but nothing else holds the detail under `validate`'s 4 KiB); `GitHub closes #<n> only if this pull request merges into the repository's default branch.` when the record has none. The body carries `\n\nCloses #<n>` in every case (harmless where GitHub ignores it), and nothing is refused. *Cost if wrong:* the record's default is as fresh as its last sync, so a default branch changed on GitHub since then gives the wrong one of the first two sentences until the next sync; the request sent is the same either way. A record synced between the proposal and the approval changes only the detail, which stops nothing: D3's `carry` sends the approved plan whenever the plan asked for again sends the same (`sends_the_same` compares the requests and `source_version`, not the details).

## Review Focus

1. **A branch name the address would read as something else.** `agent/mercury-1a2b3c4d` must keep its `/`; `#`, `?`, `%`, `+`, `&`, `=`, a space and non-ASCII must be escaped in both the path and the query; a `..` part must never reach an address, nor a backslash or a `%2e` the parser could read as one; the body must carry the name as typed. Pinned by Task 2's `a_branch_name_is_encoded_in_each_address_and_sent_as_typed` and `a_name_git_would_refuse_reaches_no_address`.
2. **The head not pushed yet.** The owner presses before Deliver or a push: a 404 on the head must be a refusal that says to push or deliver, not `http::get`'s settings error (which reads as the plugin's settings being wrong). Pinned by Task 2's `a_branch_github_does_not_have_is_refused_with_nothing_planned`.
3. **A pull request that is already open** (the worktree agent opened its own, one was opened by hand, or a press came after the first run was sent; while the first run waits, D3's claim refuses a second start): refused with its number and link, at the proposal and again at the approval, but only by an entry whose `head.ref` and `base.ref` are the run's (Decision 6). Pinned by Task 2's `an_open_pull_request_from_the_head_into_the_base_refuses_the_plan` and `an_open_pull_request_of_another_branch_refuses_nothing`.
4. **A push between the proposal and the approval.** The same answers must give a plan that sends the same (so an approval goes through), and a new head commit a plan that does not, naming the new commit. Pinned by Task 2's `the_same_answers_plan_the_same_and_a_new_commit_plans_another`.
5. **GitHub's reason hidden in `errors`.** A 422 for a branch with no new commit reads `Validation Failed` alone unless `errors` is read. Pinned by Task 4's `githubs_refusal_names_its_first_error`.
6. **A closing word GitHub will ignore.** Into any base but the default branch the sheet must not promise a close (Decision 14). Pinned by Task 3's `closing_into_another_base_says_github_closes_nothing_then` and `closing_on_a_record_without_a_default_branch_says_so`.
7. **What a long description hides.** The title and the labels must be on the sheet as details, cut so the plan still passes `validate` (Decision 4). Pinned by Task 2's `a_long_title_is_cut_in_its_detail_and_sent_whole` and Task 5's `fifty_long_labels_are_cut_in_their_detail_and_sent_whole`.

## Files

- Modify `plugins/github/src/http.rs`: `find`, the reader that keeps a 404; `get` becomes `find` with its 404 turned into today's settings error.
- Modify `plugins/github/src/actions.rs`: the dispatch of `plan` and `complete`, the shared repository check, sentences, status mapping and readers of an answer.
- Create `plugins/github/src/actions/open_pull_request.rs` and `plugins/github/src/actions/create_issue.rs`.
- Modify `plugins/github/src/lib.rs` (its module doc), `plugins/github/plugin.toml` (two `[[actions]]`).
- Modify `plugins/github/tests/common/mod.rs` (four helpers), `plugins/github/tests/actions.rs` (helpers moved out; its manifest test lists four actions).
- Create `plugins/github/tests/open_pull_request.rs` and `plugins/github/tests/create_issue.rs`.
- Modify `docs/plugins.md` (the GitHub section).

---

### Task 1: The tests' helpers shared, and a read that keeps a 404

Two changes no test sees, made first so that Task 2 stays one sitting (the pre-flight's S11): the four helpers of `tests/actions.rs` move to `tests/common/mod.rs` for the two new test files, and `http::get` becomes `http::find` with its 404 turned into today's settings error, so that Task 2's branch reads can keep a 404 (S16). Every existing test passes unchanged.

**Files:**
- Modify: `plugins/github/src/http.rs`
- Modify: `plugins/github/tests/common/mod.rs`, `plugins/github/tests/actions.rs` (the four helpers removed, two names dropped from its import, nothing else)

**Interfaces:**
- Produces:
  ```rust
  // plugins/github/src/http.rs
  /// GET `url` as JSON, as `get` does, but a 404 is `Ok(None)`: a read where
  /// "not there" is an answer (a branch). Every other status as `get`.
  pub fn find(host: &dyn HostApi, url: &str, repo: &str) -> Result<Option<Fetched>, PluginError>;
  // `get` keeps its signature and every answer it gives today:
  // `find(..)?.ok_or_else(|| PluginError::Settings { "<repo>: not found or not visible to this token" })`

  // plugins/github/tests/common/mod.rs (moved from tests/actions.rs, no unwrap)
  pub fn header<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str>;
  pub fn assert_write(req: &HttpRequest);   // three headers, Content-Type: application/json, Bearer "token", 4 headers
  pub fn body_of(req: &HttpRequest) -> Value;
  pub fn refused(message: &str) -> PluginError;
  ```
- Used by Task 2: `find` (its two branch reads) and the four helpers (both new test files).

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints, item 2 of the plugin's clippy).

- [ ] **Step 2: Move the four helpers.** Cut `header`, `assert_write`, `body_of` and `refused` from `plugins/github/tests/actions.rs` into `plugins/github/tests/common/mod.rs` as `pub fn`, `body_of` failing with `unwrap_or_else(|| panic!("a write has a body"))` and `unwrap_or_else(|e| panic!("the body is not JSON: {e}"))`. `tests/actions.rs` reaches them through its `use common::*;`, drops `Auth` and `HttpRequest` from its `smithagents_plugin_protocol` import (only the moved helpers used them; an unused import fails the plugin's clippy) and is otherwise unchanged. `common/mod.rs` keeps its `#![allow(dead_code)]`, so a test file that uses none of them warns of nothing.

- [ ] **Step 3: Write `http::find`** as under Interfaces: the body of today's `get` with its `404` arm answering `Ok(None)`; `get` calls it, so 401, 403/429, 301 and every other status cannot drift between the two. `find` is not dead code: `get` calls it.

- [ ] **Step 4: Run the crate's tests and see them pass unchanged** — `nice -n 10 cargo test -p smithagents-plugin-github`. No test is written first: `http` is a private module, so no test file reaches `find`, and nothing reads its `Ok(None)` before Task 2, whose `a_branch_github_does_not_have_is_refused_with_nothing_planned` pins it. What this task must not change is pinned already: `tests/errors.rs` (`not_found_and_moved_are_settings_errors_naming_the_repository`, `unauthorised_is_an_auth_error`, the rate-limit tests, all through `get`) and `tests/actions.rs` (every test of `comment` and `set_state`, now through the moved helpers).

- [ ] **Step 5: The task's checks** (Global Constraints): fmt, the plugin's clippy (its figure against Step 1's), the three tests outside `plugins/`.

- [ ] **Step 6: Commit** — `refactor(github): share the action tests' helpers and let a read keep a 404`, body: the four helpers moved for the new test files, `http::find` keeping a 404 for the branch reads of the next task (S16), `get` unchanged in every answer.

---

### Task 2: `open_pull_request`'s plan

The plan of a pull request from a branch already on GitHub: the record and inputs checked, the two branch reads through `http::find`, the open pull requests read, and one `POST` whose `source_version` is the head's commit. Not declared in the manifest yet (Task 6), so the daemon cannot start it; the tests call `GitHub.plan_action` directly.

**Files:**
- Modify: `plugins/github/src/actions.rs`
- Create: `plugins/github/src/actions/open_pull_request.rs`
- Test: create `plugins/github/tests/open_pull_request.rs`

**Interfaces:**
- Consumes: Task 1's `http::find` and the tests' `header`, `assert_write`, `body_of`, `refused`.
- Produces:
  ```rust
  // plugins/github/src/actions.rs
  mod open_pull_request;   // src/actions/open_pull_request.rs
  /// A record (or input) that names no repository.
  const NO_REPOSITORY_ID: &str = "this record names no repository";
  /// The detail of every plan that opens something on GitHub.
  const OPENED_AS: &str = "Opened as the account of the GitHub sign-in.";
  /// `(owner, name)` of `github.com/<owner>/<name>`, each part as `valid_repo` checks it.
  fn repository_of(id: &str) -> Option<(&str, &str)>;
  /// `raw` when it is a plain `https` address on `github.com` itself: the rule `link` has
  /// today, which `link` now calls (`an_outcomes_link_is_kept_only_on_github_over_https` pins it).
  fn github_link(raw: &str) -> Option<String>;
  // plan(): "open_pull_request" => open_pull_request::plan(host, req)

  // plugins/github/src/actions/open_pull_request.rs
  pub(super) fn plan(host: &dyn HostApi, req: &ActionRequest) -> Result<ActionPlan, PluginError>;
  const MAX_BRANCH_BYTES: usize = 1024;
  /// The refusal of a `head` or `base` that is no branch name (Decision 3): `name`'s first
  /// 200 characters as `{:?}`, then the rule.
  fn not_a_branch(name: &str) -> PluginError;
  /// What a run asks for, read from its record and inputs and checked before any read.
  struct Asked<'a> { owner: &'a str, name: &'a str, head: &'a str, base: &'a str,
                     title: &'a str, body: &'a str, draft: bool }
  /// `text` with every byte but `A-Za-z0-9-._~/` written `%XX`, upper-case hex.
  fn encoded(text: &str) -> String;
  /// The first entry of GitHub's list that is an open pull request from `head`
  /// into `base` by its own `head.ref` and `base.ref` (Decision 6).
  fn same_branches<'v>(list: &'v [Value], head: &str, base: &str) -> Option<&'v Value>;
  ```
- Used by Task 3: `Asked` (gains `closes` and `default_branch`), the order in which `plan` checks inputs, the details' order, and the test helpers `alpha`, `open`, `inputs`, `github`, `github_with` and `between` of `tests/open_pull_request.rs` (below). By Task 4: the test helpers `open`, `inputs` and `github`.

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints, item 2 of the plugin's clippy).

- [ ] **Step 2: Write the failing tests** in `plugins/github/tests/open_pull_request.rs`:

  ```rust
  //! `open_pull_request` against `Scripted`: the reads it makes (each a GET on
  //! api.github.com with the plugin's headers), the one POST it plans, and every
  //! refusal, with nothing read that a refusal makes needless.

  mod common;
  use common::*;
  use serde_json::{json, Value};
  use smithagents_plugin_github::GitHub;
  use smithagents_plugin_protocol::{ActionRequest, HttpMethod, Item, Plugin, PluginError};

  const REPO: &str = "https://api.github.com/repos/octo/alpha";
  const HEAD: &str = "agent/mercury-1a2b3c4d";
  const SHA: &str = "5d4a7e3c9f1b6a8c0e2f4b5d7c9a1e3f6b8d0a2c";
  const NEW_SHA: &str = "6e5b8f4d0a2c7b9d1f3a5c6e8d0b2f4a7c9e1b3d";
  const BODY: &str = "## Acceptance criteria\n\n- An empty file reads as no records.\n";

  /// `octo/alpha`'s record, as the plugin's sync stores it.
  fn alpha() -> Item { /* id "github.com/octo/alpha", title "octo/alpha",
      fields {"repository": "github.com/octo/alpha", "default_branch": "main"} */ }
  /// `open_pull_request` on `alpha()` with `inputs`, resource `repository`.
  fn open(inputs: Value) -> ActionRequest { /* settings(&["octo/alpha"]) */ }
  /// head HEAD, base "main", title "Parser reads an empty file", body BODY.
  fn inputs() -> Value { /* … */ }
  fn branch_url(encoded: &str) -> String { format!("{REPO}/branches/{encoded}") }
  fn pulls_url(head: &str, base: &str) -> String {
      format!("{REPO}/pulls?state=open&head=octo:{head}&base={base}&per_page=1")
  }
  /// GitHub with HEAD at `sha`, `main`, and `open` as the open pull requests.
  fn github(sha: &str, open: &Value) -> Scripted {
      Scripted::new()
          .ok_json(&branch_url(HEAD), &json!({"name": HEAD, "commit": {"sha": sha}}))
          .ok_json(&branch_url("main"), &json!({"name": "main", "commit": {"sha": NEW_SHA}}))
          .ok_json(&pulls_url(HEAD, "main"), open)
  }
  /// GitHub with a head at SHA and a base, each at its address as `encoded` writes
  /// it (`head` and `base` here are already encoded), and no open pull request.
  fn github_with(head: &str, base: &str) -> Scripted {
      Scripted::new()
          .ok_json(&branch_url(head), &json!({"commit": {"sha": SHA}}))
          .ok_json(&branch_url(base), &json!({"commit": {"sha": NEW_SHA}}))
          .ok_json(&pulls_url(head, base), &json!([]))
  }
  /// `inputs()` with `head` and `base` as typed.
  fn between(head: &str, base: &str) -> ActionRequest {
      let mut inputs = inputs();
      inputs["head"] = json!(head);
      inputs["base"] = json!(base);
      open(inputs)
  }

  #[test]
  fn a_pull_request_is_one_post_planned_after_three_reads() {
      let host = github(SHA, &json!([]));
      let plan = GitHub.plan_action(&host, open(inputs())).unwrap();
      plan.validate().unwrap();
      assert_eq!(plan.summary, "Open a pull request in octo/alpha: agent/mercury-1a2b3c4d into main");
      assert_eq!(plan.details, ["agent/mercury-1a2b3c4d is at 5d4a7e3 on GitHub now.",
                                "Opened as the account of the GitHub sign-in.",
                                "Titled \"Parser reads an empty file\"."]);
      assert_eq!(plan.source_version.as_deref(), Some(SHA));
      assert_eq!(plan.requests.len(), 1);
      let r = &plan.requests[0];
      assert_eq!((r.method, r.url.as_str()), (HttpMethod::Post, "https://api.github.com/repos/octo/alpha/pulls"));
      assert_write(r);
      assert_eq!(r.body.as_deref().unwrap(), serde_json::to_vec(&json!({
          "title": "Parser reads an empty file", "head": HEAD, "base": "main",
          "body": BODY, "draft": false })).unwrap());
      assert_eq!(host.urls(), [branch_url(HEAD), branch_url("main"), pulls_url(HEAD, "main")]);
      assert_all_standard(&host);
  }

  #[test]
  fn a_draft_is_said_and_sent_and_no_body_is_an_empty_one() {
      // draft true: the details are the head's, OPENED_AS, the title's, "As a draft.",
      // and the body has "draft": true;
      // draft false, null or absent: no such detail, "draft": false;
      // body absent or null: "body": "". Each plan.validate() is Ok.
  }

  #[test]
  fn a_long_title_is_cut_in_its_detail_and_sent_whole() {
      let title = "t".repeat(65_536);
      let mut inputs = inputs();
      inputs["title"] = json!(title);
      let plan = GitHub.plan_action(&github(SHA, &json!([])), open(inputs)).unwrap();
      plan.validate().unwrap();
      // The whole detail is cut to 512 characters: `Titled "` is 8, so 504 t's
      // follow and the closing `".` is cut off.
      assert_eq!(plan.details[2], format!("Titled \"{}", "t".repeat(504)));
      assert_eq!(plan.details[2].chars().count(), 512);
      assert_eq!(body_of(&plan.requests[0])["title"], json!(title));
  }

  #[test]
  fn a_branch_name_is_encoded_in_each_address_and_sent_as_typed() {
      for (head, enc) in [
          ("feat/a b#c?d%e+f&g=h/é~_.-", "feat/a%20b%23c%3Fd%25e%2Bf%26g%3Dh/%C3%A9~_.-"),
          ("a\\..\\..\\user", "a%5C..%5C..%5Cuser"),
          ("%2e%2e/%2E%2e/user", "%252e%252e/%252E%252e/user"),
      ] {
          let host = github_with(enc, "release/1.0");
          let plan = GitHub.plan_action(&host, between(head, "release/1.0")).unwrap();
          plan.validate().unwrap();
          assert_eq!(plan.summary, format!("Open a pull request in octo/alpha: {head} into release/1.0"));
          assert_eq!(plan.details[0], format!("{head} is at 5d4a7e3 on GitHub now."));
          let body = body_of(&plan.requests[0]);
          assert_eq!((&body["head"], &body["base"]), (&json!(head), &json!("release/1.0")));
          assert_eq!(host.urls(), [branch_url(enc), branch_url("release/1.0"),
                                   pulls_url(enc, "release/1.0")]);
          assert_all_standard(&host);
      }
  }

  #[test]
  fn a_name_of_1024_bytes_is_planned() {
      let head = format!("agent/{}", "x".repeat(1018));
      assert_eq!(head.len(), 1024);
      let host = github_with(&head, "main");
      let plan = GitHub.plan_action(&host, between(&head, "main")).unwrap();
      plan.validate().unwrap();
      assert_eq!(host.urls(), [branch_url(&head), branch_url("main"), pulls_url(&head, "main")]);
  }

  #[test]
  fn a_name_git_would_refuse_reaches_no_address() {
      let not_a_name = ["", &"x".repeat(1025), "agent/\tx", "agent/\u{7f}x", "a/../b", "..",
                        "../../../user", "../../../../user", "./x", "a/./b", "a//b", "/a", "a/"];
      // For each, as head and then as base, with `shown` its first 200 characters:
      // Err(refused(&format!("{shown:?} is not a branch name GitHub can take: it must be
      //   1 to 1,024 bytes, with no control character and no part that is empty, \".\" or \"..\".")))
      // (so "" reads `""`, "agent/\tx" reads `"agent/\tx"`, the 1,025-byte name reads 200
      // quoted x's), and `Scripted::new()` saw no request.
      // head or base absent, null or 7: Err(Other `input "head" is missing`);
      // title absent: Err(Other `input "title" is missing`); no request.
  }

  #[test]
  fn a_record_that_names_no_repository_is_refused_with_nothing_read() {
      // ids "evil.example/octo/alpha", "GITHUB.COM/octo/alpha", "github.com/octo/alpha/x",
      // "github.com/octo", "github.com/../alpha", "github.com/octo/alpha#7",
      // "github.com/octo/al pha", "https://github.com/octo/alpha", "": each
      // Err(refused("this record names no repository")); so is a run with no target.
      // Resource "issue": Err(refused("the action does not apply to that resource")).
      // Scripted::new() saw no request.
  }

  #[test]
  fn a_branch_github_does_not_have_is_refused_with_nothing_planned() {
      let host = Scripted::new().on(&branch_url(HEAD), 404, &[], br#"{"message":"Branch not found"}"#.to_vec());
      assert_eq!(GitHub.plan_action(&host, open(inputs())),
                 Err(refused("agent/mercury-1a2b3c4d is not on GitHub in octo/alpha: push or deliver it first.")));
      assert_eq!(host.urls(), [branch_url(HEAD)]);
      // The head there, the base answered 404:
      // Err(refused("main is not a branch of octo/alpha on GitHub.")), two reads.
      // A head read answered 401: Err(PluginError::Auth { "GitHub rejected the token" });
      // 301: a PluginError::Settings whose message holds "moved"; one read each.
  }

  #[test]
  fn an_open_pull_request_from_the_head_into_the_base_refuses_the_plan() {
      let link = "https://github.com/octo/alpha/pull/12";
      let (head, base) = (json!({"ref": HEAD}), json!({"ref": "main"}));
      for (entry, sentence) in [
          (json!({"number": 12, "html_url": link, "head": head, "base": base}),
           format!("Pull request #12 from {HEAD} into main is open already: {link}.")),
          (json!({"number": 12, "html_url": "https://evil.example/octo/alpha/pull/12",
                  "head": head, "base": base}),
           format!("Pull request #12 from {HEAD} into main is open already.")),
          (json!({"html_url": link, "head": head, "base": base}),
           format!("A pull request from {HEAD} into main is open already: {link}.")),
          (json!({"head": head, "base": base}),
           format!("A pull request from {HEAD} into main is open already.")),
      ] {
          assert_eq!(GitHub.plan_action(&github(SHA, &json!([entry])), open(inputs())),
                     Err(refused(&sentence)));
      }
      // One from another branch first, then #12 from HEAD into main: refused by #12.
      let other = json!({"number": 9, "head": {"ref": "agent/venus-5e6f7a8b"}, "base": base});
      let twelve = json!({"number": 12, "html_url": link, "head": head, "base": base});
      assert_eq!(GitHub.plan_action(&github(SHA, &json!([other, twelve])), open(inputs())),
                 Err(refused(&format!("Pull request #12 from {HEAD} into main is open already: {link}."))));
  }

  #[test]
  fn an_open_pull_request_of_another_branch_refuses_nothing() {
      // Each list below as the open pull requests: the plan is Ok, as in
      // a_pull_request_is_one_post_planned_after_three_reads (validate Ok, the same request):
      // [{"number": 9, "head": {"ref": "agent/venus-5e6f7a8b"}, "base": {"ref": "main"}}],
      // [{"number": 9, "head": {"ref": HEAD}, "base": {"ref": "release/1.0"}}],
      // [{"number": 9, "head": {"ref": "AGENT/MERCURY-1A2B3C4D"}, "base": {"ref": "main"}}]
      //   (refs are compared byte for byte),
      // [{"number": 9}], [{}], [{"number": 9, "head": {"ref": 7}, "base": {"ref": "main"}}],
      // [{"number": 9, "head": HEAD, "base": "main"}] (strings, not objects),
      // [{"number": 9, "head": {"ref": HEAD}}] (no base), ["x"], [null], [7].
  }

  #[test]
  fn an_answer_of_another_shape_plans_nothing() {
      // The head answered [], {}, {"commit": null}, {"commit": {"sha": 7}}, a sha of 39
      // or 41 hex digits, or of 40 "g"s; or the open pull requests answered {}, "none" or null:
      // each Err(PluginError::Other { "octo/alpha: GitHub sent an unexpected answer" }).
  }

  #[test]
  fn the_same_answers_plan_the_same_and_a_new_commit_plans_another() {
      let plan = |sha| GitHub.plan_action(&github(sha, &json!([])), open(inputs())).unwrap();
      assert!(plan(SHA).sends_the_same(&plan(SHA)));
      let pushed = plan(NEW_SHA);
      pushed.validate().unwrap();
      assert!(!plan(SHA).sends_the_same(&pushed));
      assert_eq!(pushed.requests, plan(SHA).requests);
      assert_eq!(pushed.source_version.as_deref(), Some(NEW_SHA));
      assert_eq!(pushed.details[0], "agent/mercury-1a2b3c4d is at 6e5b8f4 on GitHub now.");
  }
  ```

  The helpers `alpha`, `open`, `inputs`, `github`, `github_with` and `between` are not tests to clippy: none unwraps (one that must fails with `unwrap_or_else(|e| panic!(…))`). Write every test whose body is a comment above in full, with the assertions its comment states.

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-github --test open_pull_request`. Expected: FAIL, each plan `Err(Other { message: "unknown action \"open_pull_request\"" })`.

- [ ] **Step 4: Write `open_pull_request::plan`** in `plugins/github/src/actions/open_pull_request.rs`, with a module doc that states what it reads and plans (Global Constraints, "Names, addresses and texts"), in this order and split into functions so none passes about 100 lines:
  1. `req.resource` must be `Some("repository")`, else refused `the action does not apply to that resource` (the sentence `Target::of` uses); the target's `id` through `repository_of`, else refused `NO_REPOSITORY_ID`.
  2. `head`, `base` (the branch rules; a value that breaks them refused through `not_a_branch`), `title` (a string, else `no_input`), `body` (a string, else `""`), `draft` (`Some(Value::Bool(true))` only is true), into `Asked`. No read before this point.
  3. The head through `http::find` on `branch_url`; `commit.sha` of 40 ASCII hex digits, else the unexpected answer.
  4. The base through `http::find`.
  5. The open pull requests through `http::get`; an array, else the unexpected answer; `same_branches` finds the first entry that is an object whose `head.ref` is `head` and whose `base.ref` is `base` (Decision 6), and that entry refuses (its `number` when a whole number of 1 or more, its `html_url` through `github_link`); no such entry, no refusal.
  6. The plan: the summary; the details in the order of Global Constraints (the head's commit, `OPENED_AS`, `crate::truncate_title(&format!("Titled \"{title}\"."))`, `As a draft.`); one `http::write(HttpMethod::Post, …)` of a `serde_json::Map` filled with `title`, `head`, `base`, `body`, `draft` (the order the tests' `json!` lists them, so their bytes agree in either build; what is sent is the members as the JSON encoder writes them, sorted by name in the shipped component, Decision 4); and `with_source_version(Some(<sha>))`.

  `repository_of` and `github_link` go in `actions.rs` (`link` calls `github_link`); `plan`'s `match` gains `"open_pull_request"`. `encoded` writes `%` and two digits from `b"0123456789ABCDEF"` indexed with `usize::from`.

- [ ] **Step 5: Run the tests and see them pass** — `nice -n 10 cargo test -p smithagents-plugin-github --test open_pull_request`, then the whole crate, `nice -n 10 cargo test -p smithagents-plugin-github` (the existing `actions`, `errors` and sync tests unchanged).

- [ ] **Step 6: The task's checks** (Global Constraints): fmt, the plugin's clippy (its figure against Step 1's), the three tests outside `plugins/`.

- [ ] **Step 7: Commit** — `feat(github): plan a pull request from a branch already on GitHub`, body: the plan's reads and request, the branch reads through `http::find` (S16), dot segments refused before any address, an open pull request refusing by its own branches (Decision 6), the title said as a detail (Decision 4), not declared until its outcome is written.

---

### Task 3: A pull request that closes an issue

`closes` names a stored issue of the same repository; the plan says what GitHub will make of it, by the base and the record's default branch (Decision 14), and the body ends with GitHub's closing word. Checked with the other inputs, before any read.

**Files:**
- Modify: `plugins/github/src/actions/open_pull_request.rs`
- Test: `plugins/github/tests/open_pull_request.rs`

**Interfaces:**
- Consumes: Task 2's `Asked`, `open_pull_request::plan`, and the tests' `alpha`, `open`, `inputs`, `github`, `github_with`, `between`.
- Produces: `Asked` gains `closes: Option<u64>` and `default_branch: Option<&'a str>` (the target's `fields["default_branch"]` when a string that is not empty); `fn closes(req: &ActionRequest, owner: &str, name: &str) -> Result<Option<u64>, PluginError>` (absent or null: `None`; else the rule below); `fn closes_detail(n: u64, base: &str, default_branch: Option<&str>) -> String` (Decision 14's three sentences, each through `crate::truncate_title`, which only the "another base" one can reach).

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints).

- [ ] **Step 2: Write the failing tests** in `plugins/github/tests/open_pull_request.rs` (no import is added: every name below is in Task 2's):

  ```rust
  fn closing(closes: Value) -> ActionRequest {
      let mut inputs = inputs();
      inputs["closes"] = closes;
      open(inputs)
  }

  #[test]
  fn closing_an_issue_is_said_and_adds_githubs_word_to_the_body() {
      let plan = GitHub.plan_action(&github(SHA, &json!([])), closing(json!("github.com/octo/alpha#7"))).unwrap();
      plan.validate().unwrap();
      assert_eq!(plan.details, ["agent/mercury-1a2b3c4d is at 5d4a7e3 on GitHub now.",
                                "Opened as the account of the GitHub sign-in.",
                                "Titled \"Parser reads an empty file\".",
                                "It closes #7 when it merges."]);
      assert_eq!(body_of(&plan.requests[0])["body"], json!(format!("{BODY}\n\nCloses #7")));
      // With "draft": true as well: the details are the head's, OPENED_AS, the title's,
      // "As a draft.", "It closes #7 when it merges.", in that order, and the request's body
      // is, byte for byte, serde_json::to_vec(&json!({"title": "Parser reads an empty file",
      // "head": HEAD, "base": "main", "body": format!("{BODY}\n\nCloses #7"), "draft": true})).
      // With no "body" input: the body is "\n\nCloses #7".
      // "github.com/octo/alpha#18446744073709551615" closes #18446744073709551615.
      // "closes": null is no closing: the three details of Task 2's first test, the body BODY.
  }

  #[test]
  fn closing_into_another_base_says_github_closes_nothing_then() {
      let mut req = between(HEAD, "release/1.0");
      req.inputs["closes"] = json!("github.com/octo/alpha#7");
      let plan = GitHub.plan_action(&github_with(HEAD, "release/1.0"), req).unwrap();
      plan.validate().unwrap();
      assert_eq!(plan.details[3], "GitHub closes #7 only when a pull request merges into main.");
      assert_eq!(body_of(&plan.requests[0])["body"], json!(format!("{BODY}\n\nCloses #7")));

      // A default branch of 1,024 bytes, the most the repository sync stores: the whole
      // detail is cut to 512 characters, so after the 54 characters of
      // "GitHub closes #7 only when a pull request merges into " come 458 of the name, and no ".".
      let long = format!("release/{}", "r".repeat(1016));
      assert_eq!(long.len(), 1024);
      let mut req = between(HEAD, "release/1.0");
      req.inputs["closes"] = json!("github.com/octo/alpha#7");
      let mut record = alpha();
      record.fields["default_branch"] = json!(long);
      req.target = Some(record);
      let plan = GitHub.plan_action(&github_with(HEAD, "release/1.0"), req).unwrap();
      plan.validate().unwrap();
      assert_eq!(plan.details[3],
                 format!("GitHub closes #7 only when a pull request merges into {}", &long[..458]));
      assert_eq!(plan.details[3].chars().count(), 512);
  }

  #[test]
  fn closing_on_a_record_without_a_default_branch_says_so() {
      for fields in [json!({"repository": "github.com/octo/alpha"}),
                     json!({"repository": "github.com/octo/alpha", "default_branch": null}),
                     json!({"repository": "github.com/octo/alpha", "default_branch": 7}),
                     json!({"repository": "github.com/octo/alpha", "default_branch": ""})] {
          let mut req = closing(json!("github.com/octo/alpha#7"));
          let mut record = alpha();
          record.fields = fields.clone();
          req.target = Some(record);
          let plan = GitHub.plan_action(&github(SHA, &json!([])), req).unwrap();
          plan.validate().unwrap();
          assert_eq!(plan.details[3], "GitHub closes #7 only if this pull request merges into \
                                       the repository's default branch.", "{fields}");
          assert_eq!(body_of(&plan.requests[0])["body"], json!(format!("{BODY}\n\nCloses #7")));
      }
  }

  #[test]
  fn an_issue_of_another_repository_is_refused_before_anything_is_read() {
      for closes in [json!("github.com/octo/beta#7"), json!("github.com/octo/alpha"),
                     json!("github.com/octo/alpha#"), json!("github.com/octo/alpha#0"),
                     json!("github.com/octo/alpha#+7"), json!("github.com/octo/alpha#-7"),
                     json!("github.com/octo/alpha#7a"), json!("github.com/octo/alpha#7#8"),
                     json!("github.com/octo/alpha#18446744073709551616"),
                     json!("github.com/octo/alpha/#7"), json!("github.com/Octo/Alpha#7"),
                     json!("#7"), json!("7"), json!(""), json!(7)] {
          let host = Scripted::new();
          assert_eq!(GitHub.plan_action(&host, closing(closes.clone())),
                     Err(refused("The issue to close is not in octo/alpha.")), "{closes}");
          assert!(host.requests().is_empty(), "{closes}");
      }
  }

  #[test]
  fn the_plan_adds_no_hidden_character() {
      let mut inputs = inputs();
      inputs["closes"] = json!("github.com/octo/alpha#7");
      inputs["draft"] = json!(true);
      let plan = GitHub.plan_action(&github(SHA, &json!([])), open(inputs)).unwrap();
      plan.validate().unwrap();
      let sent = String::from_utf8(plan.requests[0].body.clone().unwrap()).unwrap();
      for text in std::iter::once(&plan.summary).chain(&plan.details).chain([&sent]) {
          assert!(!text.chars().any(smithagents_plugin_protocol::text::hidden), "{text:?}");
      }
  }
  ```

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-github --test open_pull_request`. Expected: FAIL for the first four (`closes` ignored: no closing detail, no `Closes #7`, no refusal); `the_plan_adds_no_hidden_character` already passes, since Task 2's texts add none, and stays the guard of what Step 4 adds.

- [ ] **Step 4: Write `closes`** and use it in `plan`, after `draft` and before the first read: the value must be a string that starts with exactly `github.com/<owner>/<name>#` (the run's own repository as `repository_of` read it), followed by one or more ASCII digits only, parsing as a `u64` of 1 or more; anything else is refused `The issue to close is not in <owner>/<name>.` Read `default_branch` from the target's fields into `Asked` (no read of GitHub). With `closes`: the detail `closes_detail(n, base, default_branch)` after `As a draft.` (Global Constraints, detail 5; Decision 14), and the body `format!("{body}\n\nCloses #{n}")` whatever the base.

- [ ] **Step 5: Run the tests and see them pass** — `nice -n 10 cargo test -p smithagents-plugin-github --test open_pull_request`.

- [ ] **Step 6: The task's checks** (Global Constraints).

- [ ] **Step 7: Commit** — `feat(github): a pull request may close an issue of its repository`, body: `closes` checked against the run's repository before any read, the detail by the base and the record's default branch (GitHub closes from the default branch only, Decision 14), `Closes #<n>` written by the plugin, and no hidden character added (decision 118).

---

### Task 4: `open_pull_request`'s outcome

What GitHub's answer to the `POST` makes, with GitHub's reason read from `errors`; `comment` and `set_state` unchanged.

**Files:**
- Modify: `plugins/github/src/actions.rs` (`complete` split: its status mapping becomes `accepted`), `plugins/github/src/actions/open_pull_request.rs`
- Test: `plugins/github/tests/open_pull_request.rs`

**Interfaces:**
- Consumes: Task 2's tests' `open`, `inputs`, `github`; `actions::github_link`.
- Produces:
  ```rust
  // plugins/github/src/actions.rs
  /// GitHub's answer to a write, by its status: Ok for any 2xx; 401 Auth "GitHub rejected
  /// the token"; 403, 404, 410 and 422 Refused "GitHub refused: <reason(body)>", or
  /// "GitHub returned status <n>" when `reason` gives none; 409 and 412 Conflict
  /// "GitHub returned status <n>"; anything else Http "GitHub returned status <n>".
  fn accepted(answer: &HttpResponse, reason: fn(&[u8]) -> Option<String>) -> Result<(), PluginError>;
  /// `message` as `message` reads it, then ": " and the first `errors` entry's string
  /// `message` when it shows something, cut to 200 characters together.
  fn message_and_errors(body: &[u8]) -> Option<String>;
  /// The answer's `number`, a whole number of 1 or more.
  fn number(body: &[u8]) -> Option<u64>;
  // complete(): the last answer, then "open_pull_request" => open_pull_request::complete(answer),
  // before the `comment` and `set_state` path, which calls `accepted(answer, message)`.

  // plugins/github/src/actions/open_pull_request.rs
  pub(super) fn complete(answer: &HttpResponse) -> Result<ActionOutcome, PluginError>;
  ```
- Used by Task 5: `accepted`, `message_and_errors`, `number`, `github_link` via `link`.

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints).

- [ ] **Step 2: Write the failing tests** in `plugins/github/tests/open_pull_request.rs`, adding `ActionOutcome` and `HttpResponse` to its `smithagents_plugin_protocol` import (first used here; an unused import fails the plugin's clippy, so neither is added earlier):

  ```rust
  /// What the plugin makes of GitHub answering `status` with `body` to the planned POST.
  /// Completing reads nothing: the host given knows no address.
  fn answered(status: u16, body: &[u8]) -> Result<ActionOutcome, PluginError> {
      let plan = GitHub.plan_action(&github(SHA, &json!([])), open(inputs()))
          .unwrap_or_else(|e| panic!("the plan: {e:?}"));
      plan.validate().unwrap_or_else(|e| panic!("the plan breaks the contract: {e:?}"));
      let answer = HttpResponse::new(status,
          vec![("Content-Type".to_owned(), "application/json".to_owned())], body.to_vec());
      GitHub.complete_action(&Scripted::new(), open(inputs()), plan, vec![answer])
  }

  #[test]
  fn an_opened_pull_request_is_done_with_its_number_and_link() {
      let link = "https://github.com/octo/alpha/pull/12";
      for status in [200, 201] {
          assert_eq!(answered(status, &serde_json::to_vec(&json!({"number": 12, "html_url": link})).unwrap()),
                     Ok(ActionOutcome::new("Opened pull request #12").with_url(Some(link.into()))
                         .with_sync(vec!["pull_request".into()])));
      }
      // {"html_url": link}, {"number": 0, …}, {"number": "12", …}: "Opened a pull request", the link kept.
      // An html_url off github.com, or none: no link. A body that is no JSON: "Opened a pull request".
      // 202, 204 and 299: Ok(ActionOutcome::new("GitHub accepted the request to open a pull
      // request (status <n>)").with_sync(vec!["pull_request".into()])), no link.
  }

  #[test]
  fn githubs_refusal_names_its_first_error() {
      let no_commits = json!({"message": "Validation Failed", "errors": [{"resource": "PullRequest",
          "code": "custom", "message": "No commits between main and agent/mercury-1a2b3c4d"}]});
      for status in [403, 404, 410, 422] {
          assert_eq!(answered(status, &serde_json::to_vec(&no_commits).unwrap()),
                     Err(refused("GitHub refused: Validation Failed: No commits between main and agent/mercury-1a2b3c4d")));
      }
      // With "message": "Validation Failed" and "errors" one of [], [{"code": "invalid"}],
      // [{"message": 7}], [{"message": " \u{200b} "}], or the object {"message": "x"} (not an
      // array): "GitHub refused: Validation Failed".
      // {"errors": [{"message": "hidden"}]} with no message: "GitHub returned status 422".
      // message "m" × 150 and an error "e" × 100: "GitHub refused: " + "m" × 150 + ": " + "e" × 48.
  }

  #[test]
  fn the_other_answers_are_read_as_a_comments() {
      // 401: Err(Auth "GitHub rejected the token"); 409 and 412: Err(Conflict
      // "GitHub returned status <n>"); 400, 429, 500: Err(Http "GitHub returned status <n>").
  }
  ```

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-github --test open_pull_request`. Expected: FAIL for the first two (`unknown action "open_pull_request"` after a 2xx; `GitHub refused: Validation Failed` without the error's message); `the_other_answers_are_read_as_a_comments` already passes, since today's `complete` maps a status before it looks at the action, and stays the guard of the split.

- [ ] **Step 4: Split `complete`** as under Interfaces: `accepted` is today's status match, taking the reader of the refusal's reason; the `comment` and `set_state` path calls `accepted(answer, message)` and is otherwise as it is. Write `message_and_errors` (the `message` read as `message` reads it, then the first entry of an `errors` array when it is an object with a string `message` that holds a character neither white space nor `hidden`; the whole cut to `MAX_MESSAGE_CHARS`), `number`, and `open_pull_request::complete` (Global Constraints: "Done, 200 or 201" and "any other 2xx").

- [ ] **Step 5: Run the tests and see them pass** — `nice -n 10 cargo test -p smithagents-plugin-github` (the `actions` tests of `comment` and `set_state` unchanged, `{"errors": [{"message": "hidden"}]}` still `GitHub returned status 422` for a comment).

- [ ] **Step 6: The task's checks** (Global Constraints).

- [ ] **Step 7: Commit** — `feat(github): read GitHub's answer to a new pull request`, body: the outcome, `errors` read for the new action only (Decision 7), any 2xx done (Decision 5), the status mapping shared.

---

### Task 5: `create_issue`, plan and outcome

A new issue in one of the listed repositories, from the Issues tool's toolbar: no read, one `POST`.

**Files:**
- Modify: `plugins/github/src/actions.rs` (`mod create_issue;`, the two dispatches)
- Create: `plugins/github/src/actions/create_issue.rs`
- Test: create `plugins/github/tests/create_issue.rs`

**Interfaces:**
- Consumes: `repository_of`, `NO_REPOSITORY_ID`, `OPENED_AS` (Task 2), `accepted`, `message_and_errors`, `number`, `link` (Task 4), `no_input`, `refused` (`actions.rs`); `crate::truncate_title`; the tests' `header`, `assert_write`, `body_of`, `refused` (`tests/common/mod.rs`, Task 1).
- Produces:
  ```rust
  // plugins/github/src/actions/create_issue.rs
  pub(super) fn plan(req: &ActionRequest) -> Result<ActionPlan, PluginError>;
  pub(super) fn complete(answer: &HttpResponse) -> Result<ActionOutcome, PluginError>;
  ```

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints).

- [ ] **Step 2: Write the failing tests** in `plugins/github/tests/create_issue.rs`, with these imports and no others (each is used below; Task 6 adds the manifest's):

  ```rust
  //! `create_issue` against `Scripted`: it reads nothing, plans one POST, and
  //! makes an outcome of GitHub's answer as `open_pull_request` does.

  mod common;
  use common::*;
  use serde_json::{json, Value};
  use smithagents_plugin_github::GitHub;
  use smithagents_plugin_protocol::{
      ActionOutcome, ActionRequest, HttpMethod, HttpResponse, Plugin, PluginError,
  };

  /// `create_issue` on the resource `issue`, with `inputs`; no target.
  fn new_issue(inputs: Value) -> ActionRequest { /* settings(&["octo/alpha"]) */ }
  /// repository "github.com/octo/alpha", title "Parser crashes on an empty file",
  /// body "Open an empty file.\nThe parser stops.", labels ["bug", "parser"].
  fn issue_inputs() -> Value { /* … */ }
  /// What the plugin makes of GitHub answering `status` with `body` to the planned
  /// POST: as `answered` in `tests/open_pull_request.rs`, planned from `issue_inputs()`.
  fn answered(status: u16, body: &[u8]) -> Result<ActionOutcome, PluginError> { /* … */ }

  #[test]
  fn an_issue_is_one_post_of_its_inputs_and_reads_nothing() {
      let host = Scripted::new();
      let plan = GitHub.plan_action(&host, new_issue(issue_inputs())).unwrap();
      plan.validate().unwrap();
      assert_eq!(plan.summary, "Open an issue in octo/alpha: Parser crashes on an empty file");
      assert_eq!(plan.details, ["Opened as the account of the GitHub sign-in.",
                                "Labelled bug, parser."]);
      assert_eq!(plan.source_version, None);
      let r = &plan.requests[0];
      assert_eq!((r.method, r.url.as_str()), (HttpMethod::Post, "https://api.github.com/repos/octo/alpha/issues"));
      assert_write(r);
      assert_eq!(r.body.as_deref().unwrap(), serde_json::to_vec(&json!({
          "title": "Parser crashes on an empty file",
          "body": "Open an empty file.\nThe parser stops.",
          "labels": ["bug", "parser"] })).unwrap());
      assert!(host.requests().is_empty());
      // labels [] or absent: no "labels" member and the one detail OPENED_AS;
      // labels ["parser", "bug"]: the detail "Labelled parser, bug." (the input's order);
      // body absent or null: "body": "". Each plan.validate() is Ok.
  }

  #[test]
  fn a_long_title_is_cut_in_the_summary_and_sent_whole() {
      // title "t" × 65,536: plan.validate() is Ok, the summary is
      // "Open an issue in octo/alpha: " + "t" × 512, the body's "title" the whole title.
  }

  #[test]
  fn fifty_long_labels_are_cut_in_their_detail_and_sent_whole() {
      let labels: Vec<String> = (0..50).map(|i| format!("{i:02}-{}", "l".repeat(125))).collect();
      let mut inputs = issue_inputs();
      inputs["labels"] = json!(labels);
      let plan = GitHub.plan_action(&Scripted::new(), new_issue(inputs)).unwrap();
      plan.validate().unwrap();
      // The whole detail is cut to 512 characters: "Labelled " is 9, each label 128 and
      // each ", " 2, so three labels whole (9 + 3 × 130 = 399) and 113 of the fourth.
      assert_eq!(plan.details[1], format!("Labelled {}, {}, {}, {}",
                                          labels[0], labels[1], labels[2], &labels[3][..113]));
      assert_eq!(plan.details[1].chars().count(), 512);
      assert_eq!(body_of(&plan.requests[0])["labels"], json!(labels));
  }

  #[test]
  fn an_issue_needs_a_repository_and_a_title() {
      // repository "github.com/octo", "octo/alpha", "GITHUB.COM/octo/alpha",
      // "github.com/octo/alpha#7": Err(refused("this record names no repository"));
      // repository absent: Err(Other `input "repository" is missing`); title absent:
      // Err(Other `input "title" is missing`); resource "repository":
      // Err(refused("the action does not apply to that resource")). Nothing read.
  }

  #[test]
  fn an_opened_issue_is_done_with_its_number_and_link() {
      // 201 {"number": 7, "html_url": "https://github.com/octo/alpha/issues/7"}:
      // Ok(ActionOutcome::new("Opened issue #7").with_url(Some(…)).with_sync(vec!["issue".into()]));
      // no number: "Opened an issue"; 202: "GitHub accepted the request to open an issue
      // (status 202)", no link; 422 with GitHub's errors: "GitHub refused: Validation Failed:
      // <the first error's message>"; 401: Auth; 409: Conflict; 500: Http.
  }
  ```

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-github --test create_issue`. Expected: FAIL, `unknown action "create_issue"`.

- [ ] **Step 4: Write `create_issue::plan` and `complete`** (Global Constraints, `create_issue`'s plan and the outcomes): `req.resource` must be `Some("issue")`; the `repository` input a string (else `no_input("repository")`) read by `repository_of` (else refused `NO_REPOSITORY_ID`); `title` a string (else `no_input("title")`); `body` a string or `""`; `labels` the strings of its array, the member left out when there are none; the map filled with `title`, `body`, `labels` (the order the tests' `json!` lists them, so their bytes agree in either build; what is sent is the members as the JSON encoder writes them, sorted by name in the shipped component, Decision 4); the summary's title through `truncate_title`; the details `OPENED_AS` and, when there are labels, `crate::truncate_title(&format!("Labelled {}.", labels.join(", ")))`. `complete`: `accepted(answer, message_and_errors)?`, then the outcome. `actions::plan` and `actions::complete` gain `"create_issue"`.

- [ ] **Step 5: Run the tests and see them pass** — `nice -n 10 cargo test -p smithagents-plugin-github`.

- [ ] **Step 6: The task's checks** (Global Constraints).

- [ ] **Step 7: Commit** — `feat(github): plan and complete a new issue`, body: no read, one POST, the title cut only in the summary (Decision 10), the labels said as a detail cut to 512 characters (Decision 4), not declared until Task 6.

---

### Task 6: The two actions declared

The manifest declares `open_pull_request` and `create_issue` exactly as the design writes them; from this commit D3's app offers "Open pull request" on a repository's row and "New issue" in the Issues tool's toolbar, with no change outside the plugin.

**Files:**
- Modify: `plugins/github/plugin.toml`, `plugins/github/src/lib.rs` and `plugins/github/src/actions.rs` (their module docs: four actions)
- Test: `plugins/github/tests/actions.rs` (its manifest test), `plugins/github/tests/open_pull_request.rs`, `plugins/github/tests/create_issue.rs`

**Interfaces:**
- Consumes: Tasks 2 to 5 (the plugin's code for both actions).
- Produces: the manifest's actions, in order: `comment`, `set_state`, `open_pull_request`, `create_issue`.

- [ ] **Step 1: Take the plugin's clippy figure before any change** (Global Constraints).

- [ ] **Step 2: Write the failing tests.** In `plugins/github/tests/actions.rs`, rename `the_manifest_declares_the_two_actions_under_contract_2` to `the_manifest_declares_its_actions_under_contract_2` and make its list `["comment", "set_state", "open_pull_request", "create_issue"]` (the rest of it, the contract-1 refusal naming `comment` included, unchanged; no import added). To the `smithagents_plugin_protocol` import of both `plugins/github/tests/open_pull_request.rs` and `plugins/github/tests/create_issue.rs`, add `Effect`, `FieldType`, `InputError`, `Manifest` and `Scope` (first used here). In `plugins/github/tests/open_pull_request.rs`:

  ```rust
  #[test]
  fn the_manifest_declares_open_pull_request_as_the_design_writes_it() {
      let source = include_str!("../plugin.toml");
      let strict = Manifest::parse_strict(source).unwrap();
      assert_eq!(strict.notes(), &[]);
      let a = strict.action("open_pull_request").unwrap();
      assert_eq!((a.label.as_str(), a.effect, a.command.is_none()), ("Open pull request", Effect::Remote, true));
      let to = a.applies_to.as_ref().unwrap();
      assert_eq!((to.resources.as_slice(), to.scope), (&["repository".to_owned()][..], Scope::Row));
      let shape: Vec<_> = a.inputs.iter().map(|i| (i.key.as_str(), i.label.as_str(), i.ty,
          i.required, i.multiline, i.options_from.as_ref().map(|o| o.resource.as_str()))).collect();
      assert_eq!(shape, [
          ("head", "Branch", FieldType::Text, true, false, None),
          ("base", "Into branch", FieldType::Text, true, false, None),
          ("title", "Title", FieldType::Text, true, false, None),
          ("body", "Description", FieldType::Text, false, true, None),
          ("draft", "Open as a draft", FieldType::Bool, false, false, None),
          ("closes", "Closes issue", FieldType::Text, false, false, Some("issue")),
      ]);
      assert!(a.check_inputs(&json!({"head": HEAD, "base": "main", "title": "T"})).is_ok());
      assert_eq!(a.check_inputs(&json!({"base": "main", "title": "T"})),
                 Err(InputError::Missing("head".into())));
  }
  ```

  In `plugins/github/tests/create_issue.rs`, `the_manifest_declares_create_issue_as_the_design_writes_it`, the same way: label `New issue`, `Effect::Remote`, no command, `applies_to` `(["issue"], Scope::Resource)`, inputs `("repository", "Repository", Text, true, false, Some("repository"))`, `("title", "Title", Text, true, false, None)`, `("body", "Description", Text, false, true, None)`, `("labels", "Labels", Tags, false, false, None)`; `check_inputs` takes `{"repository": "github.com/octo/alpha", "title": "T", "labels": ["bug"]}` and refuses one without `title` (`InputError::Missing("title")`).

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-plugin-github --test actions --test open_pull_request --test create_issue`. Expected: FAIL, the actions are not declared.

- [ ] **Step 4: Declare them** in `plugins/github/plugin.toml` after `set_state`, exactly as the design writes them, and make the comment above the actions say all four are remote:

  ```toml
  [[actions]]
  id = "open_pull_request"
  label = "Open pull request"
  effect = "remote"
  applies_to = { resource = "repository", scope = "row" }
  inputs = [
    { key = "head", label = "Branch", type = "text", required = true },
    { key = "base", label = "Into branch", type = "text", required = true },
    { key = "title", label = "Title", type = "text", required = true },
    { key = "body", label = "Description", type = "text", multiline = true },
    { key = "draft", label = "Open as a draft", type = "bool" },
    { key = "closes", label = "Closes issue", type = "text", options_from = { resource = "issue" } },
  ]

  [[actions]]
  id = "create_issue"
  label = "New issue"
  effect = "remote"
  applies_to = { resource = "issue", scope = "resource" }
  inputs = [
    { key = "repository", label = "Repository", type = "text", required = true, options_from = { resource = "repository" } },
    { key = "title", label = "Title", type = "text", required = true },
    { key = "body", label = "Description", type = "text", multiline = true },
    { key = "labels", label = "Labels", type = "tags" },
  ]
  ```

  The module docs of `lib.rs` and `actions.rs` name the four actions (`comment`, `set_state`, `open_pull_request` on a repository, `create_issue` on the issue resource) and keep the rule that the plugin plans each write and the daemon sends it once approved.

- [ ] **Step 5: Run the tests and see them pass** — `nice -n 10 cargo test -p smithagents-plugin-github` (the existing `manifest.rs` tests, `parse_strict` with no note among them, still pass).

- [ ] **Step 6: The task's checks** (Global Constraints). These three outside `plugins/` read this manifest: `plugin_e2e` parses it, `pack` compares the packed manifest with its source, `wasm` loads the component with its actions.

- [ ] **Step 7: Commit** — `feat(github): declare open_pull_request and create_issue`, body: the two actions as the design writes them, usable at once from the Repositories and Issues tools through D3's form and approval sheet; contract 2 unchanged.

---

### Task 7: The guide's GitHub section

`docs/plugins.md`'s `## The GitHub plugin` says what Tasks 1 to 6 built (S22), so the guide does not lag until plan 4. Only that section changes; no `toml` block is added.

**Files:**
- Modify: `docs/plugins.md` (`## The GitHub plugin`: its first paragraph, its "HTTP status mapping" bullet and its `### GitHub's actions` subsection)

- [ ] **Step 1: Edit the section's first paragraph.** Its first sentence, which the file wraps as `lists, and has two actions, which write only once the owner has approved` / `them ([below](#githubs-actions)).`, says `has four actions` for `has two actions` (search for `has two actions`, which is on one line).

- [ ] **Step 2: Qualify the "HTTP status mapping" bullet** (the pre-flight's S7). Its end, wrapped as `(kept between one minute and one hour); 404 and a moved repository are` / `settings errors naming the repository.`, becomes: `404 and a moved repository, in a sync's reads, are settings errors naming the repository; an action's branch read refuses a 404 instead ([GitHub's actions](#githubs-actions)).`

- [ ] **Step 3: Edit `### GitHub's actions`.** Its first sentence: `Four actions, all `remote` and fulfilled by the plugin's code, so its manifest is of contract 2. A run of any of them is a plan that waits, …` (the rest of the paragraph as it is). Add two rows to the table, after `github:set_state`:

  ```markdown
  | `github:open_pull_request` (Open pull request) | One `repository`. | `head` (Branch) and `base` (Into branch), branch names, required; `title` (Title), required; `body` (Description), a multiline text; `draft` (Open as a draft), a bool; `closes` (Closes issue), the id of a stored `issue`. | Reads the two branches and the open pull requests from `head` into `base` (three `GET`s, while planning), then plans one `POST https://api.github.com/repos/<owner>/<name>/pulls` of `{"title", "head", "base", "body", "draft"}`; summary `Open a pull request in <owner>/<name>: <head> into <base>`, and the details below. |
  | `github:create_issue` (New issue) | The `issue` resource, no record (the Issues tool's toolbar). | `repository` (Repository), the id of a stored `repository`, required; `title` (Title), required; `body` (Description), a multiline text; `labels` (Labels), tags. | One `POST https://api.github.com/repos/<owner>/<name>/issues` of `{"title", "body", "labels"}` (`labels` left out when there are none); summary `Open an issue in <owner>/<name>: <title>` (the title cut to 512 characters there), details `Opened as the account of the GitHub sign-in.` and, when there are labels, `Labelled <a>, <b>.` (below). It reads nothing first. |
  ```

- [ ] **Step 4: Edit the bullets under the table.** "What a plan is made of" says it is `comment`'s and `set_state`'s, and adds: `open_pull_request` takes its record's id and `create_issue` its `repository` input, each `github.com/<owner>/<name>` with both parts checked the same way, else `this record names no repository`. Then add these bullets, in this order, before "What GitHub's answer makes":
  - **`open_pull_request` reads before it plans.** `head` and `base` are 1 to 1,024 bytes with no control character and no part that is empty, `.` or `..` (git makes no such branch), else it is refused, `"<the name>" is not a branch name GitHub can take: it must be 1 to 1,024 bytes, with no control character and no part that is empty, "." or "..".`, with nothing sent. In an address each is percent-encoded but for `A-Za-z0-9-._~/`, so `agent/mercury-1a2b3c4d` keeps its `/`; in the body it is sent as written. Every input, `closes` included, is checked before the first read. Then: `GET …/branches/<head>`, where a 404 is refused `<head> is not on GitHub in <owner>/<name>: push or deliver it first.`; `GET …/branches/<base>`, where a 404 is refused `<base> is not a branch of <owner>/<name> on GitHub.`; and `GET …/pulls?state=open&head=<owner>:<head>&base=<base>&per_page=1`, where an open pull request whose own `head.ref` and `base.ref` are `head` and `base` is refused `Pull request #<n> from <head> into <base> is open already: <its link>.` (`A pull request from <head> into <base> is open already: <its link>.` when GitHub gives no number; either sentence ends `is open already.` when its link is not an `https` address on `github.com`). An open pull request of other branches is no reason to refuse; GitHub's own refusal at the send is the backstop. A read answered in another shape fails the run, `<owner>/<name>: GitHub sent an unexpected answer`. The details, in order: `<head> is at <the first 7 characters of its commit> on GitHub now.`, `Opened as the account of the GitHub sign-in.`, `Titled "<title>".`, `As a draft.` when `draft`, and, when `closes`, the detail of "Closing an issue".
  - **What the sheet might not show.** The approval sheet shows a request's body up to its first 8 KiB, so past a long description a pull request's title, or an issue's labels, could be out of sight: each is said as a detail, `Titled "<title>".` and `Labelled <a>, <b>.` (the labels in the input's order). Each whole detail is cut to 512 characters, of which the sheet shows the first 200, so a long title's detail shows its start; the request carries the whole.
  - **Closing an issue.** `closes` must name an issue of the same repository (`github.com/<owner>/<name>#<n>`), else it is refused, `The issue to close is not in <owner>/<name>.`, before anything is read. The description is then followed by `\n\nCloses #<n>`, GitHub's word, whatever the base. GitHub acts on it only in a pull request into the repository's default branch, so the detail says what will happen, by the repository record's `default_branch` (as last synced): `It closes #<n> when it merges.` when `base` is the default branch; `GitHub closes #<n> only when a pull request merges into <default_branch>.` when `base` is another (cut to 512 characters, as `Titled …` is); `GitHub closes #<n> only if this pull request merges into the repository's default branch.` when the record names none. Nothing is refused for it.
  - **One at a time, and a push before the approval.** The daemon holds one open `open_pull_request` run per repository, whatever its head, and one `create_issue` run at a time across all repositories: while one is open (waiting for a decision or being sent), a second start is refused (`action_in_progress`). The plan's `source_version` is the head's commit: a push to the branch between the proposal and the approval makes the plan asked for again differ, so the run becomes a `conflict` holding the new plan, which names the new commit, and nothing is sent. A pull request opened meanwhile (by an agent, by hand) refuses the plan asked for again, and nothing is sent.

- [ ] **Step 5: Edit "What GitHub's answer makes"**, adding after its `comment` and `set_state` sentences: `open_pull_request` and `create_issue` are read the same way, but done, 200 or 201, says `Opened pull request #<number>` or `Opened issue #<number>` (`Opened a pull request`, `Opened an issue` when the answer has no number) and syncs `pull_request` or `issue`; any other 2xx says `GitHub accepted the request to open a pull request (status <n>)` (`… to open an issue …`); and a refusal adds GitHub's reason from its `errors`: `GitHub refused: <message>: <the first error's message>`, the two cut to 200 characters together, as in `GitHub refused: Validation Failed: No commits between main and agent/mercury-1a2b3c4d`. Then one bullet: **In the app.** `Open pull request` is offered on a repository's row in the Repositories tool and `New issue` in the Issues tool's toolbar, with the form and approval sheet of every action ([in the app](#in-the-app)).

- [ ] **Step 6: The task's checks** — `nice -n 10 cargo fmt --all --check` and `nice -n 10 cargo test -p smithagents-plugin-protocol --test manifest --test monitors`, each exit 0. These two in place of the plugin's set (Global Constraints, the pre-flight's S9): this task changes only `docs/plugins.md`, which neither the plugin's tests nor `plugin_e2e`, `pack` or `wasm` read; the two protocol tests parse it. Read the section once more against the code of Tasks 2 to 6: every sentence quoted is the code's, and every text of the two actions is there: the refusals (the branch rule's, the head's and the base's 404, both open-already sentences, the issue to close, `this record names no repository`), the unexpected answer, the details (the head's, `Opened as …`, `Titled …`, `As a draft.`, the three closing sentences, `Labelled …`), and the outcomes (`Opened pull request #<number>`, `Opened a pull request`, `Opened issue #<number>`, `Opened an issue`, both `GitHub accepted …`, `GitHub refused: <message>: <the first error's message>`). None says "Workspace" (the app's vocabulary test reads every `docs/*.md` in the full check).

- [ ] **Step 7: Commit** — `docs(plugins): GitHub's pull request and issue actions`, body: the guide's GitHub section names the two new actions, their reads, refusals, details and outcomes, what `closes` does by the base, and a sync's 404 told from a branch read's (S22, S7).

---

## After the last task

- **The full check, once**, by the coordinator (decision 171), from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, clean when it prints `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0`, the clippy figure is not above `main`'s, and no test daemon of the worktree is left; judged by those exits, never by pass counts. Then the merge into `main`, alone (W6), after the advisor.
- **Real runs R-H1 and R-H2** (the design's "Real runs this part needs") are the coordinator's, never a test's or a builder's, each with the owner's word, on a scratch repository the owner owns, with GitHub's plugin signed in through the owner's own `gh`: R-H1 from a branch named `agent/…` pushed by hand (S16: the path keeps the `/`), first with no new commit (record GitHub's `errors` shape), then with a commit and `closes` a scratch issue into the default branch, and once more with `closes` into a branch other than the default (Decision 14: the sheet says GitHub closes nothing then; record whether the issue stays open when that pull request merges); R-H2 `create_issue` on the same repository, with labels; the owner closes what they open. Record also what only a real run settles: whether `head=<owner>:` finds an open pull request when the owner is written in another case than the lower-case identity (Decision 6 no longer depends on it); what a branch read answers for a renamed branch (a 301 reads `<owner>/<name>: repository moved` today); what GitHub answers a description at the form's limit (65,536 bytes) with `closes` added, past GitHub's own cap (its 422, read from `errors`); and that a 404 on the head because the sign-in can no longer see the repository reads `push or deliver it first` (the design's sentence). Findings go to `.superpowers/roadmap/recordings/github/`, with no token, account or private repository name.
