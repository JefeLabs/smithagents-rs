# Open Pull Request Beside Deliver Changes, and the Guides: A3 Plan 4b, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-09.** **Built** (Tasks 11b, 11c, 12 and 13; reviewed whole, its fix round approved) **and merged into `main` on 2026-12-09 with plans 2a, 2b, 3 and 4a**; R-H1 ran as "Real runs" below now says. "A3 plan 4b", the second half of the hosts design's plan 4: what plan 4a's last section, "What plan 4b carries", lists. Written against the branch `feat/hosts-through-plugins` at `fac7a832`, and amended after its first pre-flight (`.superpowers/roadmap/drafts/a3p4b-preflight.md`: BLOCKS 2, WRONG 2, SMALL 8; ruled in `.superpowers/roadmap/a3p4b-rulings-1.md`) at `31887fb0`, then after plan 4a's whole-plan review (`.superpowers/roadmap/drafts/a3p4a-final-review.md`, "What plan 4b needs", M1, M2 and M4; ruled in `.superpowers/roadmap/a3p4a-final-rulings.md`), which read this draft against the code at `232b4601`. **Plan 4a is built** (all twelve tasks; its fix wave, M1 and M3 to M8, follows on the branch before this plan's tasks); B4 plan 3 on the branch since `eaa805e3`; `PROTOCOL` 17. Committed only after its second pre-flight, which reads plan 4a as built; that commit also makes the amendments of "The commit that adds this plan" (below). Built on that branch, in the worktree `.worktrees/hosts-github-actions`, after plan 4a's fix wave. **Four tasks, numbered after plan 4a's: 11b, 11c, 12 and 13.** No migration, no wire change: `PROTOCOL` stays 17. Plans 2a, 2b, 3, 4a and 4b merge into `main` together (decision 170, W6).

**Goal:** The bar above an agent's chat offers `Open pull request…` left of `Deliver changes` for every agent whose branch can become a pull request (a container agent once delivered), and opens plan 4a's form, which says that a container agent's pull request opens from what was last delivered; the bar's refusals show a plugin's or a row's words on one line and never in the log; Settings' delivery note and push token's help name the host plugin's sign-in; and `docs/hosts.md`, `docs/plugins.md`, `docs/sign-ins.md` and `docs/isolation.md` say what A3 built.

**Architecture:** App and guides only, but for one daemon test. B4's `AgentBar` (`crates/app/src/views/agent_bar.rs`) is drawn for the active tab's agent when it has a mark or plan 4a's `pull_request_offered` holds for it, reading `HostsState::host_of` and the agent's intent; it reads the draft through `HostCommands::agent_pull_request_draft` in a `CommandSlot` of its own and opens `pull_request_form::open`. The form's first line gains a note for an agent with a stored delivery (`pull_request_vm::first_line_for`). The bar's two refusals go through a new `views::agents::notify_link_error_in_one_line`. B4's two constants change words. The guides are written from the code's constants at build time.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` and its headless `test-support` harness; tokio for the one daemon test. No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md`. Read, before any task: every "Corrections from …" section (plan 1, fix-list 28, plan 2a, plan 2b, plan 3, plan 4: item 10 is this plan's button), then "The app (H9)", "From a pushed branch to a pull request (H4)", "Where this part meets B4 (H7)", "Clone from a provider (H5, H6)", "Calls made for the owner" and "Real runs this part needs". Also `docs/superpowers/specs/2026-12-03-agent-isolation-design.md`, "Corrections from A3 plan 4 (2026-12-09)" (items 6 and 7 are this plan's; item 5 is plan 4a's, quoted here). Plan 4a (`docs/superpowers/plans/2026-12-09-hosts-in-the-app.md`) is this plan's contract, as built: where its text and the code differ, the code holds. The coordinator's rulings this plan carries: `.superpowers/roadmap/a3-take-main-2-rulings.md` and `.superpowers/roadmap/drafts/a3-take-main-2-review.md` ("For plan 4b's planner").

---

## Global Constraints

**Carried from the brief, word for word**

- A provider's work lives in its plugin; the daemon's and the app's files name no provider (the no-provider test's list grows with any new file). Guides may name GitHub where the design does.
- Tests run no real program but `git` against local folders under the test's own folder (every git command with `GIT_CONFIG_NOSYSTEM=1`), never a network host, `gh`, `docker` or the app's window; nothing captures the screen or opens a native dialog.
- No token, URL with user info, path or typed text in any log line, error, event or `Debug`.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names; paths in guides are `/path/to/...`.
- Each builder records the clippy count before its first edit and shows each test red on its subject before its code.
- A Workspace never "Space" and never runs on a machine; where agents run is a runtime; a container or a sandbox is never a runtime. Comments and guides name no decision, plan, task, branch or review item.

**Carried rulings**

- The button is named by its label `Deliver changes` and its id (`DELIVER_ID`, `deliver-changes`), never "Deliver", in this plan's app texts, comments and guides. The daemon's own sentences may keep the verb (`Deliver this agent's work first: …`).
- The pull request is opened from what was last delivered, and the form's first line says so for a delivered agent (Decision 5). The draft's title and body come from the agent's intent, never from a commit (Decision 6).
- `the_bar_shows_for_a_container_agent_only` (`crates/app/tests/agent_bar.rs`) stays true for what it asserts: its fixture has no host commands, so no host is known and no pull request is offered (Decision 7).
- A test window that draws Settings' Source repositories and types into or reads anything there opens at least 2600 high (B4's Isolation group, and this plan's longer texts above it, push Source repositories down).

**Carried from `rules.md` and plan 4a**

- Work only in the worktree and on the branch given. Never push, merge, run `gh`, amend, force, `git reset --hard` or bare `git stash`; install nothing; never stop or signal a process the builder did not start (a desktop app and its own daemon run on this machine). Never run `node` or `docker`. Builders never load the machine on purpose.
- No test sets or clears its own process's environment. No stand-in program is written by this plan.
- Words: `crates/app/tests/vocabulary.rs` reads the app's sources and every `docs/*.md` for a Workspace that runs somewhere; `crates/server/tests/vocabulary.rs` fails on "Workspace" anywhere in `crates/server/src` and `crates/core/src`.
- Lints: no `unwrap`/`expect` outside `#[test]` functions and `#[cfg(test)]` modules (a helper in a `tests/` file returns a `Result` or uses `unwrap_or_else(|e| panic!("…: {e}"))`); every `pub fn` returning a `Result` has `# Errors`; no function, tests included, over about 100 lines after `rustfmt`; no `as` cast that can wrap; no `allow` of the six counted lints. `unsafe_code` stays forbidden.
- `Debug`: a type that holds a token, a path, an address, a sentence from a plugin or a row, or typed text has a hand-written `Debug` that prints none of them (this plan adds no such type).
- Test data: repositories are `octo/alpha`-style; made-up hosts are `git.example.com`, `git.example.org`, `example.invalid`; the made-up plugin is plan 4a's `hostplug` (`Host Plug`).
- **The no-provider test** (`crates/server/tests/no_provider_names.rs`, `FILES`) reads plan 4a's new files, among them `../app/src/pull_request_vm.rs`, `../app/src/views/pull_request_form.rs`, `../app/tests/pull_request_vm.rs`, `../app/tests/hosts_log.rs` and `../app/tests/common/hosts.rs`, which this plan changes: what this plan writes in them names no provider (`gh`, `glab`, any word holding `github`, `gitlab`, `bitbucket` or `gitea`). This plan creates no file under `crates/` (Decision 14).
- **Sentences.** Every sentence a person reads is quoted from the design, from the code as it is at build time (the constant or function named), or from this plan's Decision 12. A daemon sentence that may hold a plugin's or a row's words is shown through `shown_text` at `MAX_SHOWN_MESSAGE_CHARS`.
- **The app's log** holds counts, codes and ids, never an identity, an address, a path, a branch, a title or a sentence (plan 4a's Task 11a made `views::agents::notify` log a notice's title and kind only).
- **Waits.** The bar's draft read waits the shell's command timeout; `Deliver changes` keeps `CONTAINER_COMMAND_TIMEOUT.max(command timeout)`.

**The wire and the numbers**

- No wire type changes; `PROTOCOL` stays 17; the generated wire files are not touched. No migration (the next free state migration, `0020`, stays free). No new crate.

**Plan 4a's names.** Plan 4a is built; its whole-plan review checked every name this plan uses against the code at `232b4601` ("What plan 4b needs"), and Decision 13 gives them as built. Its fix wave may still move a line. Before its first edit, each task checks every plan 4a name its Interfaces list (`git grep` at the branch's HEAD) and every B4 name; a name built differently is used as the code has it, and the task's report says so. Decision 13 lists what this plan rests on.

**The checks of every task.** Every cargo command under `nice -n 10`, in the foreground, with the longest timeout (600000 ms). Before the first edit, the clippy count of each crate the task touches: `nice -n 10 cargo clippy -p <crate> --all-targets -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap` (its `warning:` lines counted). Each step "run them; they fail" runs only the named tests and shows each failing on its subject; a test that only adds coverage of code that already exists is shown failing against the change named beside it, then that change is put back. At the end: the touched crates' `--lib` and each named integration target whole, `nice -n 10 cargo fmt --all --check`, and the same clippy exiting 0 with no `error` line and its count not above the first. Then one commit, in the style of `git log`, with a body that says what changed and why, ending with the session's co-author trailer. **The full check is the coordinator's** (`bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root), judged by `cargo test exit 0` and the three other exits, and `clippy baseline warnings` not above the count of the `main` the branch last took.

## Decisions made while planning

1. **Four tasks, numbered after plan 4a's.** 11b (the bar's button, with W6's Deliver half in `hosts_log.rs`), 11c (what was last delivered), 12 (`docs/hosts.md`, `docs/plugins.md`, `docs/sign-ins.md`) and 13 (B4's two app texts and `docs/isolation.md`). Plan 4a's last section put `docs/isolation.md` under the guides; it moves to Task 13 because its lines say what `DELIVERY_NOTE` and `CONTAINER_GIT_HELP` say (where Deliver's token comes from), so one reviewer reads them together, and it links into `docs/hosts.md`, which Task 12 makes first. *Cost if wrong:* none.
2. **The bar's rule** (plan 4a's last section; the design's correction 10). The bar is drawn for the active tab's agent when it has a mark or `pull_request_offered(agent, hosts.host_of(agent.repo_id), intent, intents_loaded)`, where `intent` is `agent.intent_id` read through `IntentsState::intent` and `intents_loaded` is `IntentsState::intents_loaded()`.
   - `Open pull request…` (`OPEN_PULL_REQUEST_ID`, `open-pull-request`) is drawn when offered, left of `Deliver changes`: one button, both the design's header button and its after-delivery offer.
   - `Deliver changes` is drawn for `isolation == Container` only. Today that is the same set as "has a mark"; a later mark (a sandbox's) would otherwise draw a `Deliver changes` that can never be pressed.
   - The offer reads the model's agent. After a Deliver, its `delivery` arrives with the daemon's `agent_updated`, published when the delivery is stored, not from the bar's kept answer.
   - The offer starts and ends with a hosts read or the intents load, with no change of the agents. So the bar observes `services.hosts` and `services.intents`, as it observes `services.agents`. `CenterPanel` (which lays the web page's rectangle out under the bar, and already observes `services.agents`) observes them too, but notifies only when the shown agent's offer changes: it keeps the offer it last drew (`bar_agent`'s agent id and offer) and compares, so a change of the limits, the programs or the settings, which `IntentsState` also holds, does not lay the center out again. The headless harness cannot pin an observe (every frame it draws refreshes every view); the tests pin that the page moves when the offer comes and goes.
   - *Cost if wrong:* the button may appear a moment after `Delivered …`, when the event comes after the answer.
3. **The press.** The draft is read in a `CommandSlot<AgentId>` of its own (`drafting`), waiting the shell's command timeout (the daemon answers within 15 s).
   - The button is disabled while any draft is read, or while a `Deliver changes` of that agent runs (so the delivery the form names is not about to change). The offer and the agent are checked again at the press, as `deliver` checks `can_deliver`. No test reaches that check: the harness draws a frame before it delivers a press, so a change and a press never land between two frames there (B4's own check at the press says the same); a comment at the check says so.
   - **The other way round, `Deliver changes` is held while a draft of that agent is read** (`drafting.key() == Some(&agent.id)`): disabled in `top_row`, and refused again at the press in `deliver`, so no push lands after the form has named the delivery. The hold ends with every end of the draft (answered, refused, dropped, timed out), so a draft that never answers never blocks delivering beyond the command timeout.
   - An answer: `pull_request_form::open` for it, also when the active tab changed meanwhile (the form's first line names its branch and repository). For an agent no longer open, nothing opens.
   - Each failure is a notification titled `PULL_REQUEST_FAILED`: a refusal with the daemon's sentence (Decision 4); no answer, or a dropped connection, `DAEMON_SILENT_TEXT`; no host commands, `NOT_CONNECTED_TEXT`.
   - *Cost if wrong:* none.
4. **The bar's refusals on one line.** The draft's refusal can hold a row's words (`host_signed_out`), and so can the refusal of `Deliver changes` after plan 4a's Task 6 (`<plugin>'s sign-in on this runtime: <its row's message>`). Both are shown through `shown_text` at `MAX_SHOWN_MESSAGE_CHARS` by a new `views::agents::notify_link_error_in_one_line`. `notify_link_error` and every other agents notice keep their text. *Cost if wrong:* a refusal over 1,024 characters ends in an ellipsis.
5. **What was last delivered is said in the form's first line** (ruling Minor 2). When the form opens, it looks up `draft.agent_id` in `services.agents`. For an agent with a stored delivery, the first line is the design's, then a space and `It opens from what was last delivered, <first 7 characters of its commit>, not from commits made since.` (`pull_request_vm::first_line_for`). It is not said in the bar, which already reads `Delivered 1a2b3c4 to origin as <branch>.`: the form is where the person decides. `form_first_line` and `open`'s signature do not change, so plan 4a's assertions (made for an agent the model does not hold) stay true. *Cost if wrong:* the commit named is the app's stored delivery. The plugin's plan reads the branch on the host, which someone else may have pushed to since. The approval sheet then shows the host's commit (GitHub's plan: `<head> is at <7> on GitHub now.`), and that commit is the one sent.
6. **The draft never reads a commit** (the brief's check: "the draft's title and body come from the delivered commit, not the container's tip"). That premise does not hold. `check_pull_request` (`crates/server/src/hosts.rs`) takes:
   - the title from the agent's intent (else `Changes from <head>`), and the body from the intent's accepted criteria;
   - `head` from `agent.branch`, which for a container agent is the branch `Deliver changes` pushed (`deliver` in `crates/server/src/service/containers.rs` records `agent.branch` as the delivery's branch).
   It reads the store and `origin`, and nothing of the container or its engine. What the pull request carries is the branch on the host, whose commit the plugin's plan reads and pins (`source_version`). So a `Deliver changes` between the proposal and the approval is a conflict that sends nothing (plan 4a's Task 4 pins this for GitHub). No daemon change. Task 11c pins the true half in `agent_pull_request.rs`: a delivered container agent's draft is its intent's, on its delivered branch, and names no commit. *Cost if wrong:* none.
7. **B4's `the_bar_shows_for_a_container_agent_only` keeps its name and its assertions.** Its shell has no host commands, so no host is known and nothing is offered. Task 11b adds a comment and an assertion that its hosts are not known, so a later change of its fixture cannot keep it passing for another reason. New tests carry the new rule. *Cost if wrong:* none.
8. **W6's Deliver half** (`crates/app/tests/hosts_log.rs`, plan 4a's Task 11a). That file's one test is near 100 lines, so its new steps are a helper.
   - Its agent commands fake answered Deliver with a panic; it now refuses with a row's words, and is renamed `Refusing`.
   - Its `ShellOptions` gain `connection_info: Some(fake_connection())`, so tabs open.
   - The container agent arrives by an `AgentCreated` event after Task 11a's Settings steps. A container agent makes the Isolation group "wanted", which would move Source repositories while those steps type there.
   - Task 11a's close is already refused with `MARK`, so `notify`'s old debug line put back turns the test red whatever the bar does. So the helper asserts that both calls were made (`HostCall::Draft(mercury.id)` in `fake.sent()`, and a count of 1 on `Refusing`'s deliveries), and its reds are the bar's own lines: `finish_draft`'s warn line, then `finish_deliver`'s, logging `error = %e` in place of `%e.logged()`, each alone (`ClientError::Api`'s `Display` holds the message).
   - *Cost if wrong:* none.
9. **`FakeHosts::release_draft`** (`crates/app/tests/common/hosts.rs`): plan 4a gives the draft only `answer_draft`, and a late answer needs a held one. *Cost if wrong:* none.
10. **B4's two app texts.** `DELIVERY_NOTE` is the isolation design's correction 7, word for word. `CONTAINER_GIT_HELP` is this plan's (Decision 12): the design asks only that it name the plugin's sign-in as the other source, and it does not name the button. `crates/app/tests/agent_defaults.rs` compares `DELIVERY_NOTE` with itself, so Task 13 adds a literal pin that can be shown red; `the_push_token_s_texts_are_the_design_s` already pins `CONTAINER_GIT_HELP`'s literal. *Cost if wrong:* wording.
11. **The guides quote the code.** Every sentence a guide quotes is copied, at build time, from the constant or function its step names, never retyped from this plan or the design. `docs/hosts.md`'s boundary paragraph is plan 4a's Decision 11 in its words, as amended (Decision 16). Task 5's refusal lines and guards are quoted from the code at HEAD (`31887fb0` added `--` before the push's address and `2>/dev/null` on the three address questions after `05566c79`; the five lines did not change). GitHub is named where the design names it. `docs/hosts.md` joins `crates/app/tests/monitors_guide.rs`' `GUIDES`, so its headings and its own links are checked; links between guides are read by the reviewer. *Cost if wrong:* none.
12. **Texts this plan writes** (the design gives none):
    - The form's note: `It opens from what was last delivered, <first 7 characters of its commit>, not from commits made since.`
    - `CONTAINER_GIT_HELP`: `The token used to deliver a container agent's changes, from [container_git] in secrets.toml, given only to its host. A repository on another host is delivered with the sign-in of the plugin that serves that host on this runtime. No agent is given either. Edit secrets.toml to change it.`
    - The guides' own prose (every sentence they quote is the code's).
13. **What this plan rests on in plan 4a**, each a detail a builder of plan 4a could change. Each task's Step 1 checks its own list at HEAD and uses the code's names:
    - **Task 5:** the five refusal lines of `SETUP_SCRIPT` and `PUSH_SCRIPT` and their guards (`GIT_ALLOW_PROTOCOL=https` on the credentialed command, `protocol.http.allow=never`, `http.sslVerify`, `core.hooksPath=/dev/null`, `GIT_SSL_NO_VERIFY` unset, `--origin origin`, `ls-remote --get-url`, the configured-origin check, the `sa-push` remote and its two address questions, the other calls without the token's variables), quoted in `docs/hosts.md` section 7 from the code at HEAD.
    - **Task 6:** `delivery_needs_token(host: &str, held: &HeldGit, withheld: bool) -> String`, re-exported from `service`; `DELIVERY_HOST_NOT_PLAIN` (`crates/server/src/service/containers.rs`), the refusal for a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other than a-z, 0-9, `.` and `-`) when `[container_git]` gives no token for it, whose words are the code's: `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` (and, from plan 4a's fix wave, followed by `HOST_HINT` when a `[container_git]` token for another host was withheld); `HOST_HINT`, `pub` in `service/containers.rs` but not re-exported from `service`, so a guide names the file. A plugin's sign-in is asked only for a full host name. Only quoted: in the fake answers of Task 11b's tests and in the guides (Task 13 quotes `DELIVERY_HOST_NOT_PLAIN` from the code).
    - **Task 7:** `crate::hosts::fill_compare(template, remote, base, head) -> Option<String>` (`hosts/compare.rs`) and `DeliverAnswer`'s doc (quoted in the guides).
    - **Task 8a:**
      - the code: `ShellServices::hosts` (`Entity<HostsState>`); `HostsState::repo_hosts`; `ConnectionState::host_commands()`; `ShellOptions::host_commands`; `Action::{RepoHostsLoaded, RepoHostsUnknown}`; `HostsWatch`'s read at connect; `HostsWatch` keeping the hosts across a dropped connection (`give_up` drops no host: `a_draft_is_read_once_at_a_time_…` relies on it after `Reconnecting`);
      - what `docs/hosts.md` section 4 says of it: the reads' triggers (a connect, a repository added or its source control switched, a plugins load, a `plugin_updated` of a plugin that provides `host`) and one read at a time;
      - the tests: `common::hosts::{FakeHosts, HostCall, ready_host}` with `FakeHosts::{api_error, answer_hosts, release_hosts, answer_draft, sent}` (`release_open` exists too; `release_draft` does not, Decision 9); `ready_host`'s `listed` and `pull_requests` are true; `common::steps::frame`.
    - **Task 8b:** `repo_host_line`, `git_hosts_line` (quoted in the guides).
    - **Task 9:** in `hosts_vm`, `CLONE_CHOICE_LABEL`, `ADDRESS_LABEL`, `ADDRESS_PLACEHOLDER`, `ADDRESS_HELP`, `CLONE_LABEL`, `cloning_text`, `clone_error_text`, `clone_wait(timeout)` and the 30-minute wait (`CLONE_WAIT`, the client's `LONG_OP_TOTAL_TIMEOUT`, re-exported), quoted in `docs/hosts.md` section 6; `common::steps::{click, type_into}`, which `hosts_log.rs`' new steps call.
    - **Task 10:** in `record_actions_vm`, `clone_label`, `clone_title`, `clone_folder_label`, `CLONE_FOLDER_HELP`, `cloned_text`, `CLONE_FAILED_TITLE` (quoted in the guides); `common::steps::label_of`. Task 11a's first commit added the record's clone dialog's two sentences, in `hosts_vm`: `CLONE_RECORD_CHANGED_TEXT` (from plan 4a's fix wave: `Nothing was cloned: this record no longer offers the same clone. Close this and try again once it does.`) and `CLONE_ADDRESS_IN_FOLDER_TEXT`; `docs/hosts.md` section 6 quotes both from the code.
    - **Task 11a:**
      - the code: `HostCommands::agent_pull_request_draft`; `HostsState::host_of`; `pull_request_vm::{pull_request_offered, form_first_line, OPEN_PULL_REQUEST_LABEL, PULL_REQUEST_FAILED}`, with `pull_request_offered(agent, host, None, false)` true for an agent with no `intent_id` (its doc implies it; Task 11b pins it); `pull_request_form::{open, PULL_REQUEST_FORM_ID, PULL_REQUEST_FIRST_LINE_ID, PULL_REQUEST_CANCEL_ID}`, and the one place the form makes its first line, `PullRequestForm::new` (`first_line: form_first_line(draft).into()`), which holds `services` for Task 11c's lookup; once its request is sent the form cannot be closed until the answer, the timeout or a dropped connection (`Cancel` off, Escape inert): this plan's tests cancel only a form whose request is not sent; `views::agents::notify` logging the title and the kind only;
      - the form is a modal dialog whose exit transition runs on the test clock: a test that cancels it and asserts it gone sets reduced motion (Decision 15). Plan 4a's `form_on` sets it too, as built (`crates/app/tests/pull_request_form.rs`), and so does `hosts_log.rs`;
      - what `docs/hosts.md` section 5 quotes: `FORM_TITLE`, `form_fields`' labels, `closes_label`, `REVIEW_PLAN_LABEL`, `START_SILENT_TEXT`, and a refusal of the start said in the form (`PULL_REQUEST_SAID_ID`);
      - the tests: `common::hosts::pull_request_draft`, `FakeHosts::answer_draft` and its `Replies` for drafts, `HostCall::Draft`; `common::steps::drawn`; `hosts_log.rs` as built: one test, `the_hosts_paths_log_no_identity_no_address_and_no_sentence`; `MARK`; the `refused` closure; `fake`; `mercury` (`agent("Mercury")`, a worktree agent on `agent/Mercury`); the agent commands fake `RefusingClose`, whose `deliver_agent` panics; the window 1200 by 2600; reduced motion; two helpers already (`alpha_record`, and `cancel_attempts_while_a_request_waits`, which consumes a held start), so this plan's steps are a third helper; the snapshot's `latest_seq` is 1 and the test dispatches no event, so `seq: 2` holds.
14. **No new source file.** This plan creates no file under `crates/`; Task 12 creates `docs/hosts.md`. So the no-provider test's list does not grow. *Cost if wrong:* none.
15. **The bar's tests run with reduced motion.** gpui-component keeps a closing dialog drawn through its exit transition, which reads the test clock, so a cancelled form stays over the window until the clock moves. `open_bar` (B4's helper in `crates/app/tests/agent_bar.rs`) starts with `cx.update(|cx| cx.set_reduce_motion(true));` and the comment `A dialog closes at once: no frame of its exit follows`, as `action_form.rs` and `input_form.rs` do. B4's tests assert nothing about motion. *Cost if wrong:* none.
16. **The boundary sentence says what is true** (ruling S7; decision 243 stands, amended in its words only, decision 248). A hook the image's configuration defines by name runs inside the credentialed git call, which keeps `SMITHAGENTS_GIT_TOKEN` in its environment, so "the token goes only to the exact host the helper is keyed to" overstated it. Its words become: `Whatever it does, git's helper gives the token only to the exact host it is keyed to; a hook of the image's own runs with the token in its environment, as anything in the person's image may.` `docs/hosts.md` says it (Task 12). The commit that adds this plan amends every other copy in the documents ("The commit that adds this plan", below): plan 4a's Decisions 10 and 11, its Review Focus 1 and its "What plan 4b carries" item 3; the hosts design's "Corrections from plan 4", item 1; and the isolation design's "Corrections from A3 plan 4", item 1. The two scripts' doc comments (`SETUP_SCRIPT`'s and `PUSH_SCRIPT`'s, `crates/server/src/engine/container.rs`) are code: plan 4a's fix wave drops their ", and the token still goes only to the host the helper is keyed to", so each says only these words. *Cost if wrong:* none.

## Review Focus

1. **A bar that comes and goes with no change of the agents.** A worktree agent's bar appears when the hosts read lands (or its intent loads) and goes when the hosts are dropped. If the web page's rectangle does not follow, the page draws over the bar. The headless harness cannot pin the observes that make it follow (every frame it draws refreshes every view); what Task 11b's `the_page_moves_under_a_worktree_agent_s_bar_as_its_offer_comes_and_goes` pins is that the page moves when the offer comes and goes.
2. **A pull request believed to hold commits made after the last delivery.** A container agent that was delivered and then committed more is offered a pull request, and its form must say that it opens from what was last delivered; and no `Deliver changes` may land while its draft is read. Pinned by Task 11c's `a_delivered_container_agent_s_form_says_it_opens_from_what_was_last_delivered` and `a_delivered_container_agent_s_draft_is_its_intent_s_on_its_delivered_branch`, and Task 11b's `a_draft_being_read_holds_deliver_changes_until_it_ends`.
3. **A pull request offered when it must not be, or a press that outlives the offer.** Each of these must offer nothing or send nothing:
   - no host known;
   - an intent not loaded yet;
   - a container agent not yet delivered;
   - a draft answered after its agent closed.
   Pinned by Task 11b's `a_worktree_agent_offered_a_pull_request_has_the_bar_with_its_button_only`, `an_agent_whose_intent_is_not_loaded_yet_gets_no_bar_until_it_is`, `a_container_agent_is_offered_one_once_delivered` and `a_late_draft_opens_its_form_only_while_its_agent_is_open`. The hosts dropped between a frame and the press is checked again at the press, which no test reaches (Decision 3).
4. **A plugin's or a row's words shown raw, or logged.** The draft's or Deliver's refusal holding a line break or 2,000 characters, shown as it came in the bar's notification, or written to the log. Pinned by Task 11b's `a_refused_draft_is_a_notification_on_one_line`, `a_deliver_refused_with_a_row_s_words_shows_them_on_one_line` and `hosts_log.rs`.
5. **A press that never ends.** A second press reading a second draft; a draft that never answers leaving the button busy, or holding `Deliver changes` for ever; a dropped connection leaving it busy. Pinned by Task 11b's `a_draft_is_read_once_at_a_time_and_given_up_when_the_daemon_is_silent` and `a_draft_being_read_holds_deliver_changes_until_it_ends`.

## Files shared with other branches

None now: at the time of writing, `feat/docker-sandboxes`, `feat/runtime-providers` and `fix/isolation-list-save` change none of this plan's files. B4 plan 3's files are on this branch (`eaa805e3`), and plan 4a's are made on it before this plan. A branch that touches `agent_bar.rs`, `view_models.rs`' `agent_marks`, `isolation_vm.rs`, `secrets_vm.rs` or the four guides before the joint merge meets this plan hunk by hunk.

## The commit that adds this plan

Made by the coordinator, with this plan's file, after its second pre-flight (Decision 16). No builder makes it.

- [x] **Amend the boundary sentence in its six other copies**, each replaced whole and nothing else of its paragraph changed (re-wrapped as the file wraps its lines). The two doc comments of `SETUP_SCRIPT` and `PUSH_SCRIPT` (`crates/server/src/engine/container.rs`) said the same and are code: plan 4a's fix wave amends them (Decision 16), not this commit.
  - `docs/superpowers/plans/2026-12-09-hosts-in-the-app.md`, Decision 10, its bullet "The class (decision 243)". Old: ``The token still goes only to the exact host `$7` (or `$4`) names: git's helper list is emptied and the daemon's helper is keyed to `https://<that host>`, so a redirect to another host is given no token (plan 2b's tests show it on both gits).`` New: ``Whatever it does, git's helper gives the token only to the exact host `$7` (or `$4`) names; a hook of the image's own runs with the token in its environment, as anything in the person's image may. Its list of helpers is emptied and the daemon's helper is keyed to `https://<that host>`, so a redirect to another host is given no token (plan 2b's tests show it on both gits).``
  - The same file, Review Focus 1, its paragraph after the list. Old: `and the token still goes only to the exact host the helper is keyed to.` New: `and git's helper gives the token only to the exact host it is keyed to, while a hook of the image's own runs with the token in its environment, as anything in the person's image may.`
  - The same file, Decision 11. Old: `Whatever it does, the token goes only to the exact host the helper is keyed to.` New: `Whatever it does, git's helper gives the token only to the exact host it is keyed to; a hook of the image's own runs with the token in its environment, as anything in the person's image may.`
  - The same file, "What plan 4b carries", the `docs/hosts.md` item 3. Old: `the token goes only to the exact host the helper is keyed to;` New: `git's helper gives the token only to the exact host it is keyed to, and a hook of the image's own runs with the token in its environment, as anything in the person's image may;`
  - `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md`, "Corrections from plan 4 (2026-12-09)", item 1, its bullet "The boundary, and the class". Old: ``The token still goes only to the exact host the helper is keyed to: git's helper list is emptied and the helper is set for `https://<that host>` alone, so a redirect to another host is given no token.`` New: ``Whatever it does, git's helper gives the token only to the exact host it is keyed to; a hook of the image's own runs with the token in its environment, as anything in the person's image may. Its list of helpers is emptied and the helper is set for `https://<that host>` alone, so a redirect to another host is given no token.``
  - `docs/superpowers/specs/2026-12-03-agent-isolation-design.md`, "Corrections from A3 plan 4 (2026-12-09)", item 1, its bullet "The image's whole git configuration is the person's own". The same old words and the same new words as the hosts design's bullet above.
- [x] **Give `DELIVERY_HOST_NOT_PLAIN`'s words and scope to its five document copies** (plan 4a's review, M2; the code's words, `crates/server/src/service/containers.rs`). Each is replaced whole, nothing else changed, re-wrapped as the file wraps. Where a copy said "alone", it now names the host hint, which plan 4a's fix wave appends when a `[container_git]` token for another host was withheld (M3):
  - `docs/superpowers/plans/2026-12-09-hosts-in-the-app.md`, Decision 15. Old: ``A remote whose host `is_host_name` refuses (a port) is refused with `Delivering needs a token, and a token is given only to a host named with no port.`, alone.`` New: ``A remote whose host `is_host_name` refuses (a host that is not a full host name: a port, no dot, or a character other than a-z, 0-9, `.` and `-`) is refused with `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` (`DELIVERY_HOST_NOT_PLAIN`), followed by `HOST_HINT` when `[container_git]`'s token is for another host and no sign-in was given.``
  - The same file, Decision 26, its bullet "Deliver's refusal". Old: ``- **Deliver's refusal:** `Delivering needs a token, and a token is given only to a host named with no port.` (Decision 15).`` New: ``- **Deliver's refusal:** `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` (`DELIVERY_HOST_NOT_PLAIN`, Decision 15).``
  - The same file, Task 6's Step 2, the bullet `a_remote_with_a_port_never_gets_the_token`. Old: ``Deliver's sentence is exactly `Delivering needs a token, and a token is given only to a host named with no port.` `` New: ``Deliver's sentence is exactly `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` (`DELIVERY_HOST_NOT_PLAIN`)``
  - `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md`, "Corrections from plan 4 (2026-12-09)", item 3, its last bullet. Old: ``**For a remote whose host is not a host name (a port):** `Delivering needs a token, and a token is given only to a host named with no port.`, alone.`` New: ``**For a remote whose host is not a full host name (a port, no dot, or a character other than a-z, 0-9, `.` and `-`):** `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.`, followed by B4's host hint when `[container_git]`'s token is for another host.``
  - `docs/superpowers/specs/2026-12-03-agent-isolation-design.md`, "Corrections from A3 plan 4 (2026-12-09)", item 5, its last bullet. Old: ``for a remote with a port, `Delivering needs a token, and a token is given only to a host named with no port.` `` New: ``for a remote whose host is not a full host name (a port, no dot, or a character other than a-z, 0-9, `.` and `-`), `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.`, with the host hint when `[container_git]`'s token is for another host.``
- [x] **Add the record's clone dialog's two sentences to plan 4a's Decision 26** (plan 4a's review, M4; Task 11a's first commit wrote them, and the Global Constraints say Decision 26 lists every new sentence). In `docs/superpowers/plans/2026-12-09-hosts-in-the-app.md`, Decision 26's bullet "App", after ``; `Could not clone the repository` (a notification's title)`` and before its full stop, add: ``; `Nothing was cloned: this record no longer offers the same clone. Close this and try again once it does.` (`CLONE_RECORD_CHANGED_TEXT`: the record's clone dialog, when Clone is pressed after the record or the hosts stopped offering the same clone); `This box takes a folder on the runtime; the address comes from the record.` (`CLONE_ADDRESS_IN_FOLDER_TEXT`: the record's clone dialog, for an address typed in its folder box)``. `CLONE_RECORD_CHANGED_TEXT`'s new words are plan 4a's fix wave's, in place of `This record changed since the dialog opened, so nothing was cloned. Close this and choose Clone again.`

---

## Tasks

### Task 11b: `Open pull request…` in the bar above an agent's chat

The bar is drawn for an agent offered a pull request, with its button left of `Deliver changes`. The press reads the draft and opens plan 4a's form. The bar's two refusals show on one line and never reach the log.

**Files:**
- Modify: `crates/app/src/views/agent_bar.rs`:
  - the module doc;
  - `OPEN_PULL_REQUEST_ID`;
  - `AgentBar.drafting`;
  - the observes of `services.hosts` and `services.intents`;
  - `marked_agent` becomes `shown_agent`, over a new `bar_agent`;
  - `top_row`, the press and `finish_draft`;
  - `deliver` and `Deliver changes`' `disabled` (held while a draft of that agent is read);
  - `finish_deliver`'s refusal arm.
- Modify: `crates/app/src/views/agents/mod.rs` (`notify_link_error_in_one_line`)
- Modify: `crates/app/src/views/center.rs` (`CenterPanel` keeps the offer it last drew, `drawn_offer`; `CenterPanel::new` observes `services.hosts` and `services.intents` and notifies only when the shown agent's offer changed; the `agent_bar` field's doc)
- Modify: `crates/app/tests/common/hosts.rs` (`FakeHosts::release_draft`)
- Test: `crates/app/tests/agent_bar.rs` (its module doc; `open_bar` sets reduced motion; the helpers and tests below; `the_bar_shows_for_a_container_agent_only`'s comment and assertion), `crates/app/tests/hosts_log.rs`, `crates/app/tests/pull_request_vm.rs` (one assertion)

**Interfaces:**
- Consumes:
  - **B4, at HEAD:** `AgentBar { services, slot, answers, _subscriptions }`, `marked_agent`, `deliver`, `finish_deliver`, `top_row`, `delivery_lines`, `AGENT_BAR_ID`, `DELIVER_ID`, `agent_bar_mark_id`; `deliver_vm::{can_deliver, DELIVER_LABEL, DELIVER_FAILED}`; `view_models::{agent_marks, CONTAINER_COMMAND_TIMEOUT, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT}`; `views::agents::{notify_link_error, notify_unreachable}` and the private `notify_failure`; `command_error_text`; `tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS}`; `CommandSlot::{new, is_busy, key, give_up, spawn_in}`, `CommandOutcome`.
  - **B4's test helpers in `crates/app/tests/agent_bar.rs`:** `FakeDeliveries` (and its `queue`), `container_agent`, `connected`, `with_commands`, `open_bar`, `open_tab`, `agent_event`, `click`, `label_of`, `disabled`, `notice`, `status`, `center_top`.
  - **Plan 4a** (Decision 13): `ShellServices::hosts`; `HostsState::{repo_hosts, host_of}`; `ConnectionState::host_commands()`; `ShellOptions::host_commands`; `HostCommands::agent_pull_request_draft(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<PullRequestDraft, LinkError>>`; `pull_request_offered(agent: &Agent, host: Option<&RepoHost>, intent: Option<&Intent>, intents_loaded: bool) -> bool`; `OPEN_PULL_REQUEST_LABEL`, `PULL_REQUEST_FAILED`, `form_first_line`; `pull_request_form::open(services: ShellServices, draft: PullRequestDraft, window: &mut Window, cx: &mut App)` and its ids.
  - **Plan 4a's test helpers:** `FakeHosts::{api_error, answer_hosts, release_hosts, answer_draft, sent}`, `HostCall::Draft(AgentId)`, `ready_host(repo: RepoId, identity: &str) -> RepoHost`, `pull_request_draft(agent: AgentId, offers_draft: bool, closes: Option<ClosesIssue>) -> PullRequestDraft`, `common::steps::{drawn, label_of, click, frame}`.
  - **The intents:** `IntentsState::{intent, intents_loaded}`, `Action::IntentsLoaded`, and `common::intents::intent(slug, IntentState, Phase)`.
- Produces:
  ```rust
  // crates/app/src/views/agent_bar.rs
  /// Element id of `Open pull request…`.
  pub const OPEN_PULL_REQUEST_ID: &str = "open-pull-request";
  // AgentBar gains `drafting: CommandSlot<AgentId>` (the draft being read, keyed by its agent).
  /// The active tab's agent when the bar is drawn for it (it has a mark, or a pull request is
  /// offered), with whether one is offered. The bar and the center read it.
  pub(crate) fn bar_agent(services: &ShellServices, cx: &App) -> Option<(Agent, bool)>;
  // `marked_agent` becomes `shown_agent(&self, cx: &App) -> Option<(Agent, bool)>`, which is
  // `bar_agent(&self.services, cx)`.
  // crates/app/src/views/center.rs: CenterPanel gains
  /// The bar's agent and offer as the panel last drew them, to tell whether a hosts or
  /// intents change moves the bar.
  drawn_offer: Option<(AgentId, bool)>,
  // crates/app/src/views/agents/mod.rs
  /// As [`notify_link_error`], with the daemon's sentence on one line of at most
  /// `MAX_SHOWN_MESSAGE_CHARS` ([`shown_text`]): for a sentence that may hold a plugin's or a
  /// sign-in row's words.
  pub(crate) fn notify_link_error_in_one_line(chrome: &Entity<ChromeState>, title: &'static str, error: &LinkError, window: &mut Window, cx: &mut App);
  // crates/app/tests/common/hosts.rs, FakeHosts gains
  /// Answers the oldest draft read that is held.
  pub fn release_draft(&self, answer: Result<PullRequestDraft, LinkError>);
  ```

- [ ] **Step 1: Check the names above at HEAD** (`git grep`), plan 4a's and B4's; use the code's where they differ and say so in the report. **Record the clippy count of `smithagents-app`.**
- [ ] **Step 2: Make the new tests compile.** Add `OPEN_PULL_REQUEST_ID`, `notify_link_error_in_one_line` (calling `notify_link_error` as it is) and `FakeHosts::release_draft` (as `release_hosts` is), so that each test below fails on its subject, not by not compiling.
- [ ] **Step 3: Write the failing tests** in `crates/app/tests/agent_bar.rs`. Its module doc says the bar's `Open pull request…` too. `label_of`, `click`, `disabled` and `notice` are the file's own (`disabled` answers `Option<bool>`, and `None` when the id is not drawn, so each "free" assertion is made after `drawn`); `drawn` is `common::steps::drawn`. The form's first line is read with `common::steps::label_of`, written in full, so a wrapped line is read whole. B4's `open_bar` starts with (Decision 15):
  ```rust
  // A dialog closes at once: no frame of its exit follows.
  cx.update(|cx| cx.set_reduce_motion(true));
  ```
  The helpers:
  ```rust
  const ALPHA: &str = "git.example.com/octo/alpha";

  /// `agent` with a stored delivery of commit `1a2b3c4d…` on `agent/mercury-1a2b3c4d`.
  fn delivered(agent: &Agent) -> Agent {
      let at = "2026-11-24T09:30:00Z".parse().unwrap_or_else(|e| panic!("a time: {e}"));
      Agent {
          delivery: Some(Delivery {
              commit: "1a2b3c4d".repeat(5),
              branch: "agent/mercury-1a2b3c4d".into(),
              remote: "https://git.example.com/octo/alpha".into(),
              at,
          }),
          ..agent.clone()
      }
  }

  /// Host commands whose connect read finds each of `agents`' repositories ready on Host Plug.
  fn hosts_ready_for(agents: &[&Agent]) -> Rc<FakeHosts> {
      let hosts = Rc::new(FakeHosts::default());
      hosts.answer_hosts(Ok(agents.iter().map(|a| ready_host(a.repo_id, ALPHA)).collect()));
      hosts
  }

  /// `with_commands`, with `hosts` as the host commands.
  fn with_hosts(agents: Vec<Agent>, fake: &Rc<FakeDeliveries>, hosts: &Rc<FakeHosts>) -> ShellOptions {
      ShellOptions { host_commands: Some(hosts.clone()), ..with_commands(agents, fake) }
  }

  /// How many drafts were asked for.
  fn drafts(hosts: &FakeHosts) -> usize {
      hosts.sent().iter().filter(|call| matches!(call, HostCall::Draft(_))).count()
  }

  fn dispatch(cx: &mut TestAppContext, state: &Entity<ShellState>, action: Action) {
      state.update(cx, |state, cx| state.dispatch(action, cx));
      cx.run_until_parked();
  }
  ```
  The tests:
  ```rust
  #[gpui_kit::test]
  fn a_worktree_agent_offered_a_pull_request_has_the_bar_with_its_button_only(cx: &mut TestAppContext) {
      let venus = agent("Venus");
      let fake = Rc::new(FakeDeliveries::default());
      let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts_ready_for(&[&venus])));
      open_tab(cx, &state, venus.id);
      assert_eq!(label_of(cx, window, OPEN_PULL_REQUEST_ID).as_deref(), Some(OPEN_PULL_REQUEST_LABEL));
      assert_ne!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true));
      assert_eq!(label_of(cx, window, DELIVER_ID), None, "Deliver changes is a container agent's");
      assert_eq!(label_of(cx, window, agent_bar_mark_id(AgentMark::Container)), None);
      dispatch(cx, &state, Action::RepoHostsUnknown);
      assert!(!drawn(cx, window, AGENT_BAR_ID), "no host known, no offer, no bar");
  }

  #[gpui_kit::test]
  fn a_container_agent_is_offered_one_once_delivered(cx: &mut TestAppContext) {
      let mercury = container_agent("Mercury", AgentState::Idle);
      let fake = Rc::new(FakeDeliveries::default());
      let (window, state) = open_bar(cx, with_hosts(vec![mercury.clone()], &fake, &hosts_ready_for(&[&mercury])));
      open_tab(cx, &state, mercury.id);
      assert_eq!(label_of(cx, window, DELIVER_ID).as_deref(), Some(DELIVER_LABEL));
      assert!(!drawn(cx, window, OPEN_PULL_REQUEST_ID), "not delivered yet");
      agent_event(cx, &state, EventKind::AgentUpdated(delivered(&mercury)), 2);
      cx.update_window(window.into(), |_, window, cx| {
          window.render_frame(cx);
          let (button, deliver) = (window.find(OPEN_PULL_REQUEST_ID).bounds(), window.find(DELIVER_ID).bounds());
          assert!(button.right() <= deliver.left(), "{button:?} is left of {deliver:?}");
      })
      .unwrap_or_else(|e| panic!("the window: {e}"));
      // No answer is queued: the delivery stays in flight and holds the pull request back.
      click(cx, window, DELIVER_ID);
      assert_eq!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true));
  }

  #[gpui_kit::test]
  fn the_press_reads_the_draft_and_opens_the_form(cx: &mut TestAppContext) {
      let venus = agent("Venus");
      let (fake, hosts) = (Rc::new(FakeDeliveries::default()), hosts_ready_for(&[&venus]));
      let draft = pull_request_draft(venus.id, true, None);
      hosts.answer_draft(Ok(draft.clone()));
      let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts));
      open_tab(cx, &state, venus.id);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      assert_eq!(hosts.sent().last(), Some(&HostCall::Draft(venus.id)));
      assert!(drawn(cx, window, PULL_REQUEST_FORM_ID));
      assert_eq!(common::steps::label_of(cx, window, PULL_REQUEST_FIRST_LINE_ID), Some(form_first_line(&draft)));
  }

  #[gpui_kit::test]
  fn a_refused_draft_is_a_notification_on_one_line(cx: &mut TestAppContext) {
      let venus = agent("Venus");
      let (fake, hosts) = (Rc::new(FakeDeliveries::default()), hosts_ready_for(&[&venus]));
      hosts.answer_draft(Err(FakeHosts::api_error(409, "host_signed_out",
          "Host Plug is not signed in on this runtime: No login\non this computer.")));
      let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts));
      open_tab(cx, &state, venus.id);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      let said = "Host Plug is not signed in on this runtime: No login on this computer.";
      assert_eq!(notice(cx, window).as_deref(), Some(said));
      assert_eq!(status(cx, &state), Some((StatusKind::Error, format!("{PULL_REQUEST_FAILED}: {said}"))));
      assert!(!drawn(cx, window, PULL_REQUEST_FORM_ID));
      assert!(drawn(cx, window, OPEN_PULL_REQUEST_ID));
      assert_ne!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true), "free again");
  }

  #[gpui_kit::test]
  fn a_deliver_refused_with_a_row_s_words_shows_them_on_one_line(cx: &mut TestAppContext) {
      let mercury = container_agent("Mercury", AgentState::Idle);
      let fake = Rc::new(FakeDeliveries::default());
      fake.queue(Err(FakeHosts::api_error(409, "delivery_credential_missing",
          "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: No login\non this computer.")));
      let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
      open_tab(cx, &state, mercury.id);
      click(cx, window, DELIVER_ID);
      assert_eq!(notice(cx, window).as_deref(), Some(
          "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: No login on this computer."));
  }

  #[gpui_kit::test]
  fn a_draft_is_read_once_at_a_time_and_given_up_when_the_daemon_is_silent(cx: &mut TestAppContext) {
      let venus = agent("Venus");
      // No draft is queued: each read is held.
      let (fake, hosts) = (Rc::new(FakeDeliveries::default()), hosts_ready_for(&[&venus]));
      let (window, state) = open_bar(cx, ShellOptions {
          command_timeout: Some(Duration::from_secs(5)),
          ..with_hosts(vec![venus.clone()], &fake, &hosts)
      });
      open_tab(cx, &state, venus.id);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      assert_eq!(drafts(&hosts), 1, "one read at a time");
      assert_eq!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true));
      cx.executor().advance_clock(Duration::from_secs(6));
      cx.run_until_parked();
      assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
      assert!(drawn(cx, window, OPEN_PULL_REQUEST_ID));
      assert_ne!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true), "free after the command timeout");
      click(cx, window, OPEN_PULL_REQUEST_ID);
      assert_eq!(drafts(&hosts), 2);
      dispatch(cx, &state, Action::ConnectionChanged(Connection::Reconnecting));
      // The hosts are kept across a dropped connection, so the bar and its button stay.
      assert!(drawn(cx, window, OPEN_PULL_REQUEST_ID));
      assert_ne!(disabled(cx, window, OPEN_PULL_REQUEST_ID), Some(true), "a dropped connection gives the read up");
  }

  #[gpui_kit::test]
  fn a_draft_being_read_holds_deliver_changes_until_it_ends(cx: &mut TestAppContext) {
      let mercury = delivered(&container_agent("Mercury", AgentState::Idle));
      // No draft is queued: the read is held until the command timeout.
      let (fake, hosts) = (Rc::new(FakeDeliveries::default()), hosts_ready_for(&[&mercury]));
      let (window, state) = open_bar(cx, ShellOptions {
          command_timeout: Some(Duration::from_secs(5)),
          ..with_hosts(vec![mercury.clone()], &fake, &hosts)
      });
      open_tab(cx, &state, mercury.id);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      assert!(drawn(cx, window, DELIVER_ID));
      assert_eq!(disabled(cx, window, DELIVER_ID), Some(true), "no push while the form may name the delivery");
      cx.executor().advance_clock(Duration::from_secs(6));
      cx.run_until_parked();
      assert!(drawn(cx, window, DELIVER_ID));
      assert_ne!(disabled(cx, window, DELIVER_ID), Some(true), "a draft that never answers never blocks delivering");
      click(cx, window, DELIVER_ID);
      assert_eq!(*fake.delivers.borrow(), [mercury.id]);
  }

  #[gpui_kit::test]
  fn a_late_draft_opens_its_form_only_while_its_agent_is_open(cx: &mut TestAppContext) {
      let (venus, mars) = (agent("Venus"), agent("Mars"));
      let (fake, hosts) = (Rc::new(FakeDeliveries::default()), hosts_ready_for(&[&venus, &mars]));
      let (window, state) = open_bar(cx, with_hosts(vec![venus.clone(), mars.clone()], &fake, &hosts));
      open_tab(cx, &state, venus.id);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      open_tab(cx, &state, mars.id);
      hosts.release_draft(Ok(pull_request_draft(venus.id, true, None)));
      cx.run_until_parked();
      assert!(drawn(cx, window, PULL_REQUEST_FORM_ID), "the form opens for the agent pressed, whatever tab shows");
      click(cx, window, PULL_REQUEST_CANCEL_ID);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      agent_event(cx, &state, EventKind::AgentClosed { agent_id: mars.id }, 2);
      hosts.release_draft(Ok(pull_request_draft(mars.id, true, None)));
      cx.run_until_parked();
      assert!(!drawn(cx, window, PULL_REQUEST_FORM_ID), "its agent closed: no form");
  }

  #[gpui_kit::test]
  fn an_agent_whose_intent_is_not_loaded_yet_gets_no_bar_until_it_is(cx: &mut TestAppContext) {
      let parser = intent("parser-reads-an-empty-file", IntentState::Sent, Phase::Review);
      let venus = Agent { intent_id: Some(parser.id), ..agent("Venus") };
      let fake = Rc::new(FakeDeliveries::default());
      let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts_ready_for(&[&venus])));
      open_tab(cx, &state, venus.id);
      assert!(!drawn(cx, window, AGENT_BAR_ID), "its intent may be an idea's");
      dispatch(cx, &state, Action::IntentsLoaded(vec![parser]));
      assert_eq!(label_of(cx, window, OPEN_PULL_REQUEST_ID).as_deref(), Some(OPEN_PULL_REQUEST_LABEL));
  }

  #[gpui_kit::test]
  fn the_page_moves_under_a_worktree_agent_s_bar_as_its_offer_comes_and_goes(cx: &mut TestAppContext) {
      let venus = agent("Venus");
      // The connect read is held: no host is known yet.
      let (fake, hosts) = (Rc::new(FakeDeliveries::default()), Rc::new(FakeHosts::default()));
      let (window, state) = open_bar(cx, with_hosts(vec![venus.clone()], &fake, &hosts));
      open_tab(cx, &state, venus.id);
      let without = center_top(cx, window, &state);
      hosts.release_hosts(Ok(vec![ready_host(venus.repo_id, ALPHA)]));
      cx.run_until_parked();
      let with_bar = center_top(cx, window, &state);
      assert!(with_bar > without, "the page starts under the bar: {with_bar} against {without}");
      dispatch(cx, &state, Action::RepoHostsUnknown);
      assert!((center_top(cx, window, &state) - without).abs() < 0.5, "the page takes its room back");
  }
  ```
  In `crates/app/tests/pull_request_vm.rs`' `pull_request_offered_follows_the_design_s_rule` (plan 4a's), one more assertion: every bar fixture above has an agent with no intent while the intents are not loaded, which plan 4a's doc implies is offered but its test does not pin:
  ```rust
  assert!(pull_request_offered(&worktree, Some(&ready), None, false), "an agent with no intent waits for no intents");
  ```
  In B4's `the_bar_shows_for_a_container_agent_only`, after the shell opens:
  ```rust
  // This shell has no host commands: no host is known and no agent is offered a pull request,
  // so only a container agent's mark draws the bar.
  assert!(state.read_with(cx, |state, cx| state.services().hosts.read(cx).repo_hosts().is_none()));
  ```
  `crates/app/tests/hosts_log.rs` (Decision 8):
  - Its agent commands fake becomes `Refusing` ("Agent commands whose close and delivery are refused with `MARK` in their sentence; nothing else is asked"), `#[derive(Default)]` with `delivers: Cell<usize>`, the deliveries asked for. The test keeps an `Rc<Refusing>` and hands a clone to `ShellOptions::commands`. Its `deliver_agent` counts the ask, then answers:
    ```rust
    self.delivers.set(self.delivers.get() + 1);
    async { Err(FakeHosts::api_error(409, "delivery_credential_missing", &format!(
        "Delivering needs a token for git.example.com. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: {MARK} /path/to/alpha Parser reads."))) }
        .boxed_local()
    ```
  - `fake.answer_draft(Err(refused("host_signed_out")));` joins the queued answers (the bar's draft).
  - Its `ShellOptions` gain `connection_info: Some(fake_connection())`.
  - After the close's steps and the two helpers it already has (`alpha_record`, `cancel_attempts_while_a_request_waits`), before the log is read, the test calls a third helper:
  ```rust
  /// The bar's two refusals: `mercury`'s pull request, its repository's host made ready, then
  /// the delivery of a container agent that arrives after the Settings steps. Both are asked.
  fn the_bar_s_refusals(
      cx: &mut TestAppContext,
      window: WindowHandle<Root>,
      state: &Entity<ShellState>,
      (fake, refusing): (&FakeHosts, &Refusing),
      mercury: &Agent,
  ) {
      let jupiter = Agent { isolation: Isolation::Container, ..agent("Jupiter") };
      let at = "2026-11-24T10:00:00Z".parse().unwrap_or_else(|e| panic!("a time: {e}"));
      state.update(cx, |state, cx| {
          state.dispatch(Action::RepoHostsLoaded(vec![ready_host(mercury.repo_id, "git.example.com/octo/alpha")]), cx);
          state.dispatch(Action::Event(Event { seq: 2, at, kind: EventKind::AgentCreated(jupiter.clone()) }), cx);
          state.dispatch(Action::OpenTab(mercury.id), cx);
      });
      frame(cx, window);
      click(cx, window, OPEN_PULL_REQUEST_ID);
      assert!(fake.sent().contains(&HostCall::Draft(mercury.id)), "the bar's draft was not asked for");
      state.update(cx, |state, cx| state.dispatch(Action::OpenTab(jupiter.id), cx));
      frame(cx, window);
      click(cx, window, DELIVER_ID);
      assert_eq!(refusing.delivers.get(), 1, "the bar's delivery was not asked for");
  }
  ```
  (`seq: 2` is the first after the snapshot's `latest_seq: 1`; if Task 11a's test dispatched events of its own, take the next number.)
- [ ] **Step 4: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test agent_bar --test pull_request_vm`.
  - `a_worktree_agent_offered_…` (its button), `a_container_agent_is_offered_one_once_delivered` (its offer), `the_press_reads_the_draft_…`, `an_agent_whose_intent_is_not_loaded_…` (its second half) and `the_page_moves_…` fail on the bar: no button, or no bar, for an offered agent, and the page does not move.
  - `a_deliver_refused_with_a_row_s_words_…` fails on the line break kept (Step 2's `notify_link_error_in_one_line` still calls `notify_link_error`).
  - The tests that press `Open pull request…` (`a_refused_draft_…`, `a_draft_is_read_once_at_a_time_…`, `a_late_draft_…`, `a_draft_being_read_holds_deliver_changes_…`) fail here on the button that is not drawn; each is shown red on its subject in Step 6.
  - `the_bar_shows_for_a_container_agent_only` passes (it holds under both rules), and so does the new assertion in `pull_request_vm.rs` (it pins plan 4a's code).
- [ ] **Step 5: Implement.**
  - **The bar's rule (Decision 2).** `bar_agent(services, cx)` reads the active tab's agent, the host through `services.hosts.read(cx).host_of(agent.repo_id)`, and the intent and `intents_loaded()` from `services.intents`; `shown_agent` is `bar_agent(&self.services, cx)`. `AgentBar::new` observes `services.hosts` and `services.intents`. `Render` uses `shown_agent`. `top_row(agent, offered, cx)` draws the marks, then, at the right, `Open pull request…` when offered (`Button::new(OPEN_PULL_REQUEST_ID)`, label `OPEN_PULL_REQUEST_LABEL`, `.outline().small()`, loading while its own draft is read) left of `Deliver changes`, which is drawn only when `agent.isolation == Isolation::Container`. Keep `top_row` under 100 lines with a helper for the new button.
  - **The press (Decision 3).** `open_pull_request(id, window, cx)`:
    1. With `drafting` busy, a debug line and nothing more.
    2. Unless the agent is still open and offered, and no delivery of it is in flight (the `slot` key), a debug line (`an agent not offered a pull request was pressed`) and nothing more. Its comment says why it is there and that no test reaches it: "The offer can end between the last frame and a press; the harness draws a frame before it delivers a press, so no test reaches this."
    3. With no `host_commands()`, `notify_unreachable(PULL_REQUEST_FAILED, NOT_CONNECTED_TEXT, …)`.
    4. Else `tracing::debug!(agent = %id, "reading an agent's pull request draft")`, and `drafting.spawn_in` with `conn.command_timeout()`.

    `finish_draft(id, outcome, window, cx)`:
    - `Answered(draft)`: `pull_request_form::open(self.services.clone(), draft, window, cx)` while `services.agents` holds the agent; else a debug line.
    - `Error(e)`: `tracing::warn!(agent = %id, error = %e.logged(), "cannot draft an agent's pull request")` and `notify_link_error_in_one_line(&self.services.chrome, PULL_REQUEST_FAILED, &e, …)`.
    - `TimedOut | Disconnected`: a warn line and `notify_unreachable(PULL_REQUEST_FAILED, DAEMON_SILENT_TEXT, …)`.

    The connection's `Dropped` gives up `drafting` too.
  - **`Deliver changes` held while a draft is read (Decision 3).** Its `disabled` gains `|| self.drafting.key() == Some(&agent.id)`, and `deliver` refuses the press again on the same test, with a debug line (`a deliver was pressed while the agent's draft is read`) and the same comment as the press's check. The hold is the slot's key alone, so it ends with every end of the draft.
  - **One line (Decision 4).** `notify_link_error_in_one_line` reads the text as `notify_link_error` does, then `shown_text(&text, MAX_SHOWN_MESSAGE_CHARS)`, and sends `NotConnected` and `Stopped` to `notify_unreachable`, anything else to `notify_failure`. `finish_deliver`'s `Error` arm calls it in place of `notify_link_error`.
  - **The center (Decision 2).** `CenterPanel` keeps `drawn_offer`, set in `render` to `bar_agent(&self.services, cx).map(|(agent, offered)| (agent.id, offered))`. `CenterPanel::new` observes `services.hosts` and `services.intents` with one callback that computes the same pair and calls `cx.notify()` only when it differs from `drawn_offer`.
  - **The docs.** The module doc says: the bar above an agent's chat, with its marks; `Open pull request…` when a pull request is offered; `Deliver changes` for a container agent; what the last delivery said; drawn only for the active tab's agent when it has a mark or is offered a pull request. `CenterPanel`'s `agent_bar` field's doc says the bar draws nothing for an agent with no mark and no pull request offered.
  - **The log** holds the agent's id and codes only.
- [ ] **Step 6: The reds on their subjects, now that the button is drawn.** Each test below is run against the change named, which is put back after; none is shown red on a button that is not drawn:
  - `a_worktree_agent_offered_…` (`label_of(DELIVER_ID) == None`): `Deliver changes` drawn whatever the isolation.
  - `a_refused_draft_is_a_notification_on_one_line`: `finish_draft`'s `Error` arm calling `notify_link_error`.
  - `a_late_draft_opens_its_form_only_while_its_agent_is_open` (its closed half): `finish_draft`'s check that `services.agents` holds the agent removed.
  - `a_draft_is_read_once_at_a_time_…` (`drafts == 1`): the press's `drafting.is_busy()` guard and the button's `disabled` on it removed; (its last assertion) the bar's `Dropped` arm not giving up `drafting`.
  - `a_container_agent_is_offered_one_once_delivered` (its last assertion): the button's `disabled` on a delivery of that agent in flight removed.
  - `a_draft_being_read_holds_deliver_changes_until_it_ends` (its first half): the new `drafting.key()` term of `Deliver changes`' `disabled` removed. Its second half, the hold's end, holds with the term, since the hold is the slot's key alone.
  - `an_agent_whose_intent_is_not_loaded_…` (its first half): `bar_agent` passing `true` for `intents_loaded`.
  - `hosts_log.rs`, each alone: `finish_draft`'s warn line logging `error = %e` in place of `%e.logged()`; then `finish_deliver`'s.
  - The new `pull_request_vm.rs` assertion: `pull_request_offered` answering `false` whenever `intents_loaded` is `false`.
- [ ] **Step 7: Run the task's checks:** `smithagents-app --lib`; `--test agent_bar --test hosts_log --test pull_request_form --test pull_request_vm --test deliver_vm --test agents_pane --test shell_ui --test tabs_ui --test architecture_remed --test vocabulary`; `smithagents-server --test no_provider_names`; fmt; clippy.
- [ ] **Step 8: Commit:** `feat(app): the bar above an agent's chat offers Open pull request… left of Deliver changes`.

---

### Task 11c: The pull request opens from what was last delivered

The form's first line says so for an agent with a stored delivery. A daemon test pins that a delivered container agent's draft is made of its intent, on its delivered branch.

**Files:**
- Modify: `crates/app/src/pull_request_vm.rs` (`delivered_note`, `first_line_for`)
- Modify: `crates/app/src/views/pull_request_form.rs` (its first line through `first_line_for`)
- Modify: `crates/server/src/service/containers.rs` (`DELIVERY_HOST_NOT_PLAIN`'s doc only)
- Test: `crates/app/tests/pull_request_vm.rs`, `crates/app/tests/agent_bar.rs`, `crates/server/tests/agent_pull_request.rs`

**Interfaces:**
- Consumes:
  - **Plan 4a's Task 11a:** `form_first_line`, `PullRequestForm::new` (the one place the form makes its first line), `PULL_REQUEST_FIRST_LINE_ID`, `common::hosts::pull_request_draft`.
  - **Task 11b:** `OPEN_PULL_REQUEST_ID` and `agent_bar.rs`' helpers `delivered`, `hosts_ready_for`, `with_hosts`.
  - `Delivery { commit, branch, remote, at }`.
  - **`agent_pull_request.rs`:** `ready()`, `Fx::{intent, agent, store}`, `check`, `criterion`.
- Produces:
  ```rust
  // crates/app/src/pull_request_vm.rs
  /// `It opens from what was last delivered, <first 7 characters of its commit>, not from
  /// commits made since.`
  pub fn delivered_note(delivery: &Delivery) -> String;
  /// The form's first line: `form_first_line(draft)`, then, for an agent that was delivered, a
  /// space and `delivered_note(delivery)`. Only a container agent has a stored delivery (only
  /// Deliver changes writes one); a worktree agent's pull request opens from its branch as it
  /// is on the host.
  pub fn first_line_for(draft: &PullRequestDraft, delivered: Option<&Delivery>) -> String;
  ```

- [ ] **Step 1: Check the names above at HEAD. Record the clippy counts of `smithagents-app` and `smithagents-server`** (the server gains a test only).
- [ ] **Step 2: Make the new tests compile:** `first_line_for` answering `form_first_line(draft)` and `delivered_note` answering an empty string, for now.
- [ ] **Step 3: Write the failing tests.**
  - `crates/app/tests/pull_request_vm.rs`:
    ```rust
    #[test]
    fn a_delivered_agent_s_first_line_says_it_opens_from_what_was_last_delivered() {
        let draft = pull_request_draft(AgentId::new(), true, None);
        assert_eq!(first_line_for(&draft, None), form_first_line(&draft));
        let delivery = Delivery {
            commit: "1a2b3c4d".repeat(5),
            branch: "agent/mercury-1a2b3c4d".into(),
            remote: "https://git.example.com/octo/alpha".into(),
            at: Utc::now(),
        };
        assert_eq!(delivered_note(&delivery),
            "It opens from what was last delivered, 1a2b3c4, not from commits made since.");
        assert_eq!(first_line_for(&draft, Some(&delivery)),
            format!("{} {}", form_first_line(&draft), delivered_note(&delivery)));
    }
    ```
  - `crates/app/tests/agent_bar.rs`:
    ```rust
    #[gpui_kit::test]
    fn a_delivered_container_agent_s_form_says_it_opens_from_what_was_last_delivered(cx: &mut TestAppContext) {
        let mercury = delivered(&container_agent("Mercury", AgentState::Idle));
        let (fake, hosts) = (Rc::new(FakeDeliveries::default()), hosts_ready_for(&[&mercury]));
        let draft = pull_request_draft(mercury.id, true, None);
        hosts.answer_draft(Ok(draft.clone()));
        let (window, state) = open_bar(cx, with_hosts(vec![mercury.clone()], &fake, &hosts));
        open_tab(cx, &state, mercury.id);
        click(cx, window, OPEN_PULL_REQUEST_ID);
        assert_eq!(common::steps::label_of(cx, window, PULL_REQUEST_FIRST_LINE_ID), Some(format!(
            "{} It opens from what was last delivered, 1a2b3c4, not from commits made since.",
            form_first_line(&draft))));
    }
    ```
  - `crates/server/tests/agent_pull_request.rs` (Decision 6):
    ```rust
    #[tokio::test]
    async fn a_delivered_container_agent_s_draft_is_its_intent_s_on_its_delivered_branch() {
        let fx = ready().await;
        let intent = fx
            .intent("Parser reads an empty file",
                vec![criterion("An empty file reads as no records.", ItemStatus::Accepted)], None, None)
            .await;
        let base = fx.agent(Some("agent/mercury-1a2b3c4d"), Some(intent.id)).await;
        let delivered = Agent {
            id: AgentId::new(),
            isolation: Isolation::Container,
            delivery: Some(Delivery {
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                branch: "agent/mercury-1a2b3c4d".into(),
                remote: ORIGIN.into(),
                at: Utc::now(),
            }),
            ..base
        };
        fx.store.insert_agent(&delivered).await
            .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
        let draft = check(&fx, delivered.id).await.unwrap_or_else(|e| panic!("refused: {e}")).draft;
        assert_eq!((draft.head.as_str(), draft.title.as_str(), draft.body.as_str()), (
            "agent/mercury-1a2b3c4d",
            "Parser reads an empty file",
            "## Acceptance criteria\n\n- An empty file reads as no records.\n",
        ));
        let text = serde_json::to_string(&draft).unwrap_or_else(|e| panic!("the draft: {e}"));
        assert!(!text.contains("0123456"), "the draft names no commit: the host's branch holds what was delivered");
    }
    ```
- [ ] **Step 4: Run them; they fail:**
  - `nice -n 10 cargo test -p smithagents-app --test pull_request_vm --test agent_bar`. Both fail on the note, which is empty or missing.
  - The daemon test covers code that exists. It is shown failing against `check_pull_request`'s `not_delivered` condition losing `&& agent.delivery.is_none()` (every container agent refused), then the condition is put back: `nice -n 10 cargo test -p smithagents-server --test agent_pull_request`.
- [ ] **Step 5: Implement.**
  - `delivered_note` takes the commit's first 7 characters, as `deliver_vm::delivered_text` does.
  - `first_line_for` is `form_first_line(draft)`, then, with a delivery, a space and the note.
  - In `pull_request_form.rs`, `PullRequestForm::new` (where the first line is made, `first_line: form_first_line(draft).into()`, and which holds `services`) makes it `first_line_for(&draft, delivery)`, with `delivery` the stored `delivery` of the agent `services.agents` holds for `draft.agent_id` when the form opens (`None` when it holds none).
  - `open`'s signature does not change. The new code names no provider.
  - In the same commit, a doc line of the daemon's: `DELIVERY_HOST_NOT_PLAIN`'s doc (`crates/server/src/service/containers.rs`) gains "or a `.` or `-` at either end" in its list of cases, after "no dot", so it lists them as the guides do (`is_host_name` refuses those too). The constant's words and every test are unchanged.
- [ ] **Step 6: Run the task's checks:** `smithagents-app --lib`; `--test pull_request_vm --test pull_request_form --test agent_bar --test hosts_log --test vocabulary`; `smithagents-server --lib --test agent_pull_request --test containers --test no_provider_names`; fmt; clippy on both crates.
- [ ] **Step 7: Commit:** `feat(app): a delivered agent's pull request form says it opens from what was last delivered`.

---

### Task 12: The hosts guide, and `docs/plugins.md` and `docs/sign-ins.md`

**Files:**
- Create: `docs/hosts.md`
- Modify: `docs/plugins.md`, `docs/sign-ins.md`
- Modify: `crates/app/tests/monitors_guide.rs` (`GUIDES` gains `hosts.md`; its module doc names the three guides it checks for headings and links)

Every sentence a guide quotes is copied from the code at HEAD, from the constant or function named (Decision 11). No decision, plan, task, branch, R-number or review item is named. Paths are `/path/to/...`. Repositories are `octo/alpha`-style.

- [ ] **Step 1: Check, at HEAD, each constant and function this task quotes** (listed in Steps 3 to 5); the container scripts' guards and five lines at HEAD. A name that differs is quoted as the code has it. **Record the clippy count of `smithagents-app`** (Step 2 changes one of its tests).
- [ ] **Step 2: The red.** `crates/app/tests/monitors_guide.rs`' `GUIDES` becomes `["plugins.md", "workspaces.md", "hosts.md"]`. Run `nice -n 10 cargo test -p smithagents-app --test monitors_guide`: it fails, since `docs/hosts.md` is not there.
- [ ] **Step 3: Write `docs/hosts.md`**, in the voice of `docs/isolation.md`: a first paragraph, a "Contents" line, then these sections. Their headings are exactly these, because other guides link to their anchors.
  1. **`## What a host is`**
     - A host is a service that keeps git repositories and their pull requests. A plugin that declares `[provides.host]` serves it; its work lives in its plugin.
     - The daemon and the app read only what plugins declare, and name no service.
     - GitHub's built-in plugin is the host of `github.com`.
  2. **`## What a host plugin declares`**
     - The `[provides.host]` sample with GitHub's values: `plugins/github/plugin.toml`'s table, quoted.
     - Each key's rule, and each refusal: the six `[provides.host] …` sentences of `ManifestError` in `crates/plugin-protocol/src/manifest.rs`.
     - The role `clone_url`.
     - The id rule: a host's repository records have the lower-case identity as their id, and their `repository` value is that identity. No manifest check can see it.
     - An older daemon loads an installed plugin's `[provides.host]` with a note and without the role, and a `clone_url` field as a role it does not know (the note sentences as `docs/plugins.md` quotes them).
  3. **`## Which plugin holds a host`**
     - Decided once, when the daemon starts, whatever each plugin's enabled state: the embedded plugins, then the built-in ones by id, then the installed ones by id. The first claim keeps the host.
     - A later claim's sentence: `crates/server/src/plugins/hosts.rs`.
     - The case written out: GitHub turned off while an installed plugin names `github.com` (the design's H1 paragraph, in the guide's words). Repositories on `github.com` then read `plugin_off` with its sentence.
     - `Also given to git for <hosts>.` on the secret's row in Settings → Secrets (`git_hosts_line`).
  4. **`## A repository's host`**
     - The line under each repository with source control in Settings → Source repositories (`repo_host_line`): `<plugin name> · <identity>` when ready, else the identity, ` · ` and the message.
     - Each state and its sentence. `plugin_off`'s and `unavailable`'s sentences are built in `crates/server/src/hosts.rs`; `no_plugin`'s too; `NO_REMOTE`, `REMOTE_UNREADABLE` and `REMOTE_HIDDEN` are constants there.
     - When the app reads the hosts: at connect; after a repository is added or its source control switched; at a plugins load; at an update of a plugin that provides `host`. One read at a time.
  5. **`## Opening a pull request`**
     - `Open pull request…` (`OPEN_PULL_REQUEST_LABEL`) in the bar above the agent's chat, left of `Deliver changes`. When it is offered: the design's rule, as `pull_request_offered`'s doc says it. An agent whose intent is not loaded yet is not offered one.
     - The press reads the draft; a refusal is a notification titled `PULL_REQUEST_FAILED`.
     - The draft: what each member is made of, from the intent, never from the agent's chat or a commit.
     - Its checks in order, with each code and sentence: `crates/server/src/hosts.rs`' constants and functions, `not_delivered` for container agents only.
     - What the pull request opens from: a container agent's, from what was last delivered (the form's first line says so); a worktree agent's, in these words: `A worktree agent's pull request opens from its branch as it is on the host: push it first; commits not pushed are not in it.`
     - The form: `FORM_TITLE`; `form_first_line`'s sentence; for a delivered agent, `delivered_note`'s; the fields and their labels as `form_fields` makes them; `Open as a draft` only when the host's action declares it; `Close <reference> when it merges: <title>`; `Cancel` and `Review plan…`, which Enter never presses; a refusal said in the form. Once `Review plan…` has sent the request, the form cannot be closed until the answer, the timeout (`START_SILENT_TEXT`) or a dropped connection: `Cancel` is off and Escape does nothing.
     - What is approved: `Review plan…` opens the request the plugin plans in Changes' approval sheet. The plan reads the branch on the host and names its commit (GitHub: `<head> is at <7> on GitHub now.`). A push to the branch between the proposal and the approval is a conflict and sends nothing.
     - One pull request per repository waits for a decision at a time (`pull_request_waiting`'s sentence).
     - The start's two `invalid_pull_request` sentences (`INVALID_PULL_REQUEST`, `HIDDEN_IN_PULL_REQUEST`).
     - The repository must be one the plugin lists (GitHub's `repositories` setting).
  6. **`## Cloning a hosted repository`**
     - **From Settings:** the fourth choice, `A clone of a hosted repository` (`CLONE_CHOICE_LABEL`); the `Address` field, its placeholder and help (`ADDRESS_HELP`); the button `Clone`; `cloning_text`'s words while it runs. The app waits up to 30 minutes.
     - **From a repository's record:** `clone_label`'s `Clone to <runtime>…`, offered when the record's clone address is for its own repository and no repository of this runtime has its identity; the dialog (`clone_title`, `clone_folder_label`, `CLONE_FOLDER_HELP`, `Cancel`, `Clone`); the outcome, `cloned_text` or `CLONE_FAILED_TITLE`; the dialog's own two sentences, `CLONE_RECORD_CHANGED_TEXT` (Clone pressed after the record or the hosts stopped offering the same clone) and `CLONE_ADDRESS_IN_FOLDER_TEXT` (an address typed in its folder box), from `hosts_vm`.
     - **The address:** `CLONE_NOT_HTTPS`, `INVALID_CLONE_SOURCE`.
     - **The folder:** missing or empty; `repo_exists`, `repo_overlaps` (the daemon's own home too), `CLONE_IN_PROGRESS`.
     - **The steps, in order:** `init` with an empty template; the hooks check inside the new repository; `ls-remote --symref`; the fetch; the default branch, with `HEAD` last; the checkout; the registration.
     - `CLONE_HOOKS_WOULD_RUN`.
     - **The take-back:** it removes only what the clone made and never a stored repository's folder.
     - **The refusals:** `clone_refused`'s two forms and `clone_failed`'s, with the four lines of `crates/server/src/hosts/clone.rs` (`ADDRESS_CHANGED`, `ADDRESS_HOLDS_EQUALS`, `ADDRESS_NOT_READ`, `CERTIFICATE_NOT_CHECKED`).
     - A daemon stopped during a clone leaves the folder, which then answers `folder_not_empty`.
  7. **`## Where the sign-in goes, and does not`**
     - **Where it goes:** a held host's role `git` secret, resolved at each use, is given to git only for `https://<host>` of a host that plugin holds. The person's own credential helpers are emptied for that command. It is never written to a file or `.git/config`.
     - **When it is withheld:** it is used only when git names the address itself and the address holds no `=`; https alone; the host's certificate always checked; hooks off.
     - `Also given to git for <hosts>.`.
     - **The residuals:** another program of the same user can read a running git's environment; a hook defined only through a `gitdir:` include can run in `init`, which holds no credential.
     - **Then the container's clone and push,** as `crates/server/src/engine/container.rs`' `SETUP_SCRIPT` and `PUSH_SCRIPT` are at HEAD (Decision 11). The guards, in the guide's words:
       - every clone and the push run with https alone (`GIT_ALLOW_PROTOCOL=https` on that one command, `protocol.http.allow=never`), and both clones name their remote `origin` themselves;
       - with a token: the host's certificate checked (`GIT_SSL_NO_VERIFY` unset, `http.sslVerify=true`), no hook of the image's own hook folder (`core.hooksPath=/dev/null`), and an address holding `=` refused;
       - with a token, the clone goes on only when `git ls-remote --get-url` names the address byte for byte and the configuration names no `remote.origin.url` or `remote.origin.pushurl` (a clone with no token, of a public repository, makes neither check);
       - the push adds the address as a remote of its own, `sa-push`, and goes on only when git names that one address for its fetch and for its push;
       - every other call runs without the token's variables.

       The five refusal lines, quoted as the scripts print them, each inside `The clone of the repository failed: <line>.` or `The push to origin failed: <line>.`: `the address holds an =, so the token is not given to it`; `git could not say which address it would use`; `the image's git configuration changes the address git would use, so the token is not given to it`; `git would clone from another address than the remote's`; `git would push to another address than the remote's`.
     - **Then plan 4a's Decision 11's boundary, in these words** (as amended, Decision 16): "The image's whole git configuration is the person's own (its CA and proxy, its conditional includes, a hook it defines by name, any setting that redirects the clone or the push past the checks), as they own their host git's. A hook defined by name there still runs on git 2.54 and later, past core.hooksPath. Whatever it does, git's helper gives the token only to the exact host it is keyed to; a hook of the image's own runs with the token in its environment, as anything in the person's image may. The built image holds no git configuration."
  8. **`## Delivering a container agent`**
     - `[container_git]` wins for its own `host`; else, for a remote whose host is a full host name, the sign-in of the plugin that holds it, given to the one-shot container by name. The same source serves the container's clone when the agent is made.
     - The refusals of `Deliver changes`: `delivery_needs_token`'s forms, the one naming `Sign in to <plugin>` only when the plugin that holds the host is turned on and gives git its sign-in, followed, when that plugin says, by why it gave none; `DELIVERY_HOST_NOT_PLAIN`, for a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other than a-z, 0-9, `.` and `-`) when `[container_git]` gives no token for it (a `[container_git]` whose `host` names that very host, `gitserver` say, gives its token there; a remote with a port is always refused, since `[container_git]` cannot name a port); and `HOST_HINT`, which follows either when a `[container_git]` token for another host was withheld. All three are in `crates/server/src/service/containers.rs` (`HOST_HINT` is not re-exported from `service`: the guide names the file).
     - A container agent made with no token whose clone fails (a private repository): `The clone of the repository failed: <git's line>.`, followed, as the refusal of `Deliver changes` is, by how to give a token (` Sign in to <plugin> on this runtime, or add [container_git] with a token to secrets.toml.` and, when the plugin says, why it gave none, when the plugin that holds the host is turned on and gives git its sign-in) and by `HOST_HINT` when a `[container_git]` token for another host was withheld; quoted from `clone_refused` and `sign_in_clause` in the same file.
     - The compare page: the one the holder's role declares, filled in (`fill_compare`), whatever that plugin's state; `Open compare page` only when there is one.
     - `Open pull request…` once delivered, opening from what was last delivered.
     - Link `isolation.md#delivering`.
  9. **`## Routes`**
     - `GET /v1/repos/hosts`, `GET /v1/agents/{id}/pull-request` and `POST /v1/agents/{id}/pull-request`, each with what it answers and its refusals.
     - `POST /v1/repos` with `"source_control": "clone"` and `clone_from`.
     - The JSON shapes as the design's H3 and H4 show them, with `offers_draft` in the draft.
  10. **`## Going back to an older version`**
      - Nothing new is stored, so there is no migration.
      - An older daemon loads an installed plugin's `[provides.host]` with a note.
      - A repository cloned stays a plain git repository.
  11. **`## Not built yet`**
      - pushing a worktree agent's branch from the app;
      - Feedback's issues and its idea's pull request through the host role (Feedback still uses `gh`);
      - a pull request from a fork or into another repository;
      - merging, reviewing or labelling a pull request;
      - a clone over SSH or from a host with a port;
      - choosing a repository's host by hand;
      - GitHub Enterprise.
  12. **`## Manual check before release (for testers)`**
      No automated test reaches a host. After a build, with `SMITHAGENTS_HOME` set to a scratch directory (`/path/to/scratch`) and a scratch repository of your own on github.com listed in GitHub's `repositories`, numbered checks, each what to do and what to see:
      1. **A pull request from a worktree agent.** Push its branch by hand.
         - The host line reads `GitHub · github.com/<you>/<repository>`.
         - `Open pull request…` opens the form. `Review plan…` shows the plan with the branch's commit. Approve, and the pull request on GitHub has the title, description, draft flag and `Closes #<n>` the sheet showed.
         - On a branch with no new commit, GitHub's refusal is shown.
         - With GitHub signed out, the press shows `Could not open a pull request` with `GitHub is not signed in on this runtime: …`.
      2. **A new issue** from the Issues tool.
      3. **A clone of the repository, made private**, from its record (`Clone to <runtime>…`) into `/path/to/scratch/alpha`.
         - `Cloned … into ….`
         - `.git/config` holds no credential, and `origin` is the record's clone address.
         - Then again with GitHub turned off: refused, failed, or made by this machine's own git setup. Say which.
      4. **A container agent** on the private repository, with no `[container_git]` and GitHub signed in.
         - It is made, `Deliver changes` delivers, and `Open compare page` opens GitHub's compare page.
         - `Open pull request…` opens the form, whose first line ends with the last-delivered note.
         - Once more with `[container_git]`.
      5. **A remote runtime** with its own GitHub sign-in: a clone and a pull request there go through that runtime's daemon.
- [ ] **Step 4: `docs/plugins.md`**:
  - **The introduction's** `A plugin may also provide an agent program, or secrets.` becomes `A plugin may also provide an agent program, or secrets, or a git host.`
  - **Categories:** the table gains `| Host provider | host | [provides.host] | [GitHub](#the-github-plugin), for github.com ([hosts](hosts.md)) |` after the secrets provider. The runtime provider's row ends, in place of `today a manifest with [provides.runtime] is refused, as any table this build does not know is` (with its backticks), `today a manifest with [provides.runtime] is loaded with a note and provides nothing; the packer refuses it` (`[provides.runtime]` in backticks), which is what the code does (`crates/plugin-protocol/tests/manifest.rs` shows the note, and "Loaded, and reported" says it), so the guide does not say both.
  - **The manifest's commented sample** gains, after the agent provider's lines, `# A plugin that serves a git host may add (see hosts.md):`, then `[provides.host]` with its four keys and GitHub's values, each as a comment line with what it is.
  - **The rules table** gains one row per key of `[provides.host]` (`hosts`, `git`, `pull_request`, `compare`), each its `ManifestError` sentence.
  - **The "Refused" paragraph** gains the six sentences, as the agent provider's are given there.
  - **The "Loaded, and reported" paragraph** gains:
    - the held-host sentence of `crates/server/src/plugins/hosts.rs`, and that which plugin holds a host is decided once, at the start;
    - that an older daemon loads `[provides.host]` with the unknown-field note and without the role.
  - **The roles table:** `clone_url`, type `text`, "An address `git clone` takes over HTTPS for this repository; used only for the record's own repository ([cloning](hosts.md#cloning-a-hosted-repository))". The shapes table's `repository` row says `clone_url` is optional there.
  - **The API table** gains `GET /v1/repos/hosts`, `GET /v1/agents/{id}/pull-request` and `POST /v1/agents/{id}/pull-request`, each one line pointing to [routes](hosts.md#routes).
  - **GitHub's section:**
    - The `repository` row gains the field `clone_url` (role `clone_url`), kept only when it is GitHub's https address of that repository (`https://github.com/` and its `owner/name`, equal but for ASCII case, then one `.git`).
    - A paragraph says GitHub serves `github.com` as a host. It gives git its `token` as `x-access-token`; the token's row in Settings → Secrets then reads `Also given to git for github.com.`. It binds `open_pull_request`, and declares the compare page `https://github.com/{path}/compare/{base}...{head}?expand=1`. Link [hosts](hosts.md).
  - **`## Not built yet`** gains Step 3's section 11 items not already there (GitHub Enterprise is), each one line, with a link to hosts.md. Its existing items stay word for word: `monitors_guide.rs` reads two of them.
  - The "Contents:" paragraph gains `[hosts](hosts.md)` after the GitHub plugin's link. No new `toml` block holds `host = "command"`: `crates/plugin-protocol/tests/manifest.rs` reads the one block that does.
- [ ] **Step 5: `docs/sign-ins.md`**, in "The rows", after the plugin rows' item, one sentence: `A host plugin's row (GitHub's, for one) is also the sign-in git is given for the hosts it holds: a clone from Settings or a repository's record, and a container agent's clone and Deliver changes when [container_git] has no token for that host ([where the sign-in goes](hosts.md#where-the-sign-in-goes-and-does-not)).`
- [ ] **Step 6: Read the three guides once for the vocabulary** (Workspace, never "Space"; runtime; no personal data; no decision, plan, task, branch or R-number; `Deliver changes`, not "Deliver", for the button). Then run:
  - `nice -n 10 cargo test -p smithagents-app --test monitors_guide --test vocabulary` (both pass);
  - `nice -n 10 cargo test -p smithagents-plugin-protocol --test manifest --test monitors` (both read `docs/plugins.md`);
  - `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app` (count not above the first).
- [ ] **Step 7: Commit:** `docs: hosts, a clone from a provider and a pull request from an agent`.

---

### Task 13: Deliver's token, said in Settings and in the isolation guide

`DELIVERY_NOTE` and `CONTAINER_GIT_HELP` name the host plugin's sign-in as the other source. `docs/isolation.md` says it too, with `Open pull request…` and the compare page from the plugin.

**Files:**
- Modify: `crates/app/src/isolation_vm.rs` (`DELIVERY_NOTE`), `crates/app/src/secrets_vm.rs` (`CONTAINER_GIT_HELP`)
- Modify: `docs/isolation.md` ("Delivering" and the manual check's step 4)
- Test: `crates/app/tests/isolation_vm.rs` (a new test), `crates/app/tests/secrets_vm.rs` (`the_push_token_s_texts_are_the_design_s`)

- [ ] **Step 1: Record the clippy count of `smithagents-app`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/app/tests/isolation_vm.rs`:
    ```rust
    #[test]
    fn the_delivery_note_names_both_sources_of_the_token() {
        assert_eq!(DELIVERY_NOTE, "Delivering needs a token for the repository's host: [container_git] in secrets.toml (its host, github.com unless the table names another, is the one host it is given to), else the sign-in of the plugin that serves that host on this runtime. The agent never holds it.");
    }
    ```
  - `crates/app/tests/secrets_vm.rs`, `the_push_token_s_texts_are_the_design_s`: its `CONTAINER_GIT_HELP` literal becomes Decision 12's.
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test isolation_vm --test secrets_vm`.
- [ ] **Step 4: Change the two constants** to those words (their doc comments stay true).
- [ ] **Step 5: `docs/isolation.md`**, "Delivering". Each sentence named is replaced whole; every sentence quoted is the code's (`delivery_needs_token`, `DELIVERY_HOST_NOT_PLAIN`, `HOST_HINT`, `delivered_note`), copied from the code at HEAD.
  - **The first paragraph's** `…, with a token from secrets.toml:` becomes `…, with the token of [container_git] in secrets.toml for its host, else the sign-in of the plugin that serves the remote's host on this runtime ([hosts](hosts.md#delivering-a-container-agent)):`, the file's and the table's names in backticks, as the guide writes them.
  - **In the push's item,** `For a remote on github.com the bar then offers **Open compare page**, where you open the pull request yourself. SmithAgents does not open one.` becomes:
    > When the plugin that serves the remote's host declares a compare page (GitHub's does, for github.com), the bar then offers **Open compare page**. Once the agent is delivered, **Open pull request…**, left of **Deliver changes**, opens a pull request through that plugin when it opens pull requests: from what was last delivered, once you approve the request it plans ([opening a pull request](hosts.md#opening-a-pull-request)).
  - **In the remote's item,** `Deliver also needs the token, and the token is given only to its host: a remote on a host other than github.com needs host set to that host in [container_git].` (with its backticks) becomes:
    > Deliver changes also needs a token for the remote's host: `[container_git]`'s, which is given only to its `host` (a token there that does not resolve is refused, and no plugin is asked), else, for a host that is a full host name, the sign-in of the plugin that serves it. With neither, it says `Delivering needs a token for <host>: add [container_git] with a token to secrets.toml.`, or, when the plugin that holds that host is turned on and gives git its sign-in, `Delivering needs a token for <host>. Sign in to <plugin> on this runtime, or add [container_git] with a token to secrets.toml.`, followed, when the plugin says, by why it gave none. With no `[container_git]` token for it, a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other than a-z, 0-9, `.` and `-`) gets no plugin's sign-in, and is refused with `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.`; a remote with a port is always refused, since `[container_git]` cannot name a port. When a `[container_git]` token for another host was withheld, the refusal ends with ` [container_git]'s token is given only to its host (github.com unless the table names another).` The same token clones a private repository when the agent is made, and the clone and the push go on only when git names the remote's address itself ([where the sign-in goes](hosts.md#where-the-sign-in-goes-and-does-not)); a clone that fails for want of one says `The clone of the repository failed: <git's line>.`, then how to give a token, as Deliver changes does.
  - **The manual check's step 4** gains, after its last sentence:
    > Then, with GitHub's plugin signed in and listing that repository, Open pull request… beside Deliver changes opens the form, whose first line ends `It opens from what was last delivered, <7 hex>, not from commits made since.`; Review plan… shows the request, and Approve opens the pull request. Once more with no `[container_git]` and GitHub's plugin signed in: the agent is made, delivers with that sign-in, and its pull request opens.
- [ ] **Step 6: Run the task's checks:**
  - `smithagents-app --lib`; `--test isolation_vm --test secrets_vm --test agent_defaults --test secrets_pane --test secrets_log --test settings_pane --test settings_clone --test hosts_log --test vocabulary`. The longer texts sit above Source repositories, whose 2600-high windows must still draw what they type into. A window that no longer does is raised, and the report says by how much.
  - fmt; clippy.
- [ ] **Step 7: Commit:** `fix(app): the delivery note, the push token's help and the isolation guide name the host plugin's sign-in`.

---

## Real runs

The coordinator's, each with the owner's word first where it writes to a real host or uses the owner's sign-in (as `.superpowers/roadmap/a3p2a-rulings-1.md` rules and plan 4a's "Real runs" table keeps). None gates a task's build. Findings go to `.superpowers/roadmap/recordings/github/`, with no token, account or private repository name kept.

- **R-H1** (gates the joint merge) **after Task 11b**, through the app's bar:
  - From a branch named `agent/…`, pushed by hand to a scratch repository: `Open pull request…` on a branch with no new commit (GitHub refuses; its `errors` shape is recorded).
  - Then on one with a commit and `closes` a scratch issue. The pull request's title, body, `Closes #n` and draft flag are what the sheet showed.
  - Its added step: the holder signed out, to see `host_signed_out` as the bar's notification, on one line.
  - **As run (2026-12-09, by the owner, with the coordinator's script; not as written above).** Through the daemon's routes, not the app's bar, on a private scratch repository: step 1 through the agent's route (the one the bar's sheet sends), which GitHub refused (`Validation Failed: No commits between …`; `errors[0]` is `{resource: PullRequest, code: custom, message}`, no `field`); step 2 through the action-run route (the Repositories tool's `Open pull request`), since no agent there holds an intent whose issue `closes` could name, and the agent's route refuses `closes: true` without one (400 `invalid_pull_request`, as built). Step 2's pull request has the sheet's title, body, `Closes #n` and draft flag, and GitHub links the issue. The signed-out step is waived: it would sign the owner's own `gh` out. Owed after the joint merge, with R-H4's app step and B4's clone and Deliver: the bar's sheet opening a pull request on a real repository. Findings: `.superpowers/roadmap/recordings/github/R-H1-H3-FINDINGS-2026-12-09.md`.
- **R-H4's app step** (gates the joint merge only if B4's own real runs exist by then; else owed), **after the joint merge**: `Open pull request…` on a container agent delivered with GitHub's sign-in and no `[container_git]`. Its form's first line names the last delivered commit. The pull request appears; the compare link is GitHub's as before.
