# The Composer's Bottom Row: Mode, Model and Thinking Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-11: DRAFT for the coordinator, revised after its pre-flight.** Written against `main` at
> `46dea59d` (clippy count 2936) and the designs on `feat/chat-composer` at `e2d00e85`:
> - the native chat design, as `a8f1a1a3` updated it for decision 287. Its sections 8 and 9, on the modes and on
>   model and thinking, are unchanged in substance. It renumbers model and thinking as the design's plan 3, and makes
>   program, runtime and isolation plan 4;
> - `docs/superpowers/specs/2026-12-11-switching-an-agent-mid-chat-design.md`, which is plan 4's and approved
>   (decision 289). It orders the row as mode, program, model, thinking (Task 13 follows that order). A program switch
>   resets the agent's model and effort to "Default", and a mode the new program does not offer falls back to Agent.
>   `ChatsState::mode` already falls back when the chosen mode is not offered. Its later commits (an intent's agent
>   may switch its program; several sign-ins per program) change no task here.
>
> The pre-flight is `drafts/composer-row-preflight.md`: 2 BLOCKS, 3 WRONG, 16 SMALL. Decision 297 rules on it and
> every ruling is folded into the task text below. Decisions 269 to 297 are the rulings this plan follows. Nothing
> was built or run.

## Status, numbers and neighbours

- **The parts.** The work is 15 tasks, in this one file. Each part can be built and merged on its own.
  - **Part 1, the mode** (the design's plan 2): Tasks 1 to 8 and Task 15, built in the order 1, 2, 3, 4, 5, 6, 7,
    15, 8. Task 15 (`go_ahead`) keeps its number so that decisions 290 and 297 still name it. It uses nothing of the
    cards, so it is ungated.
  - **Part 2, model and thinking** (the design's plan 3): Tasks 9 to 13. It is built on this branch once part 1 is
    built, and merged after part 1 (decision 297, S13).
  - **Task 14, the mode in the cards' turn**, is gated. It waits until the cards' plan 1 (`feat/chat-cards`, both
    its parts, Tasks 1 to 17) is in `main` and this branch has taken `main`. It is outside both parts' merges, so the
    gate never holds part 1 or part 2 back. It is built after whichever part is being built when the gate opens,
    never in the middle of a part.
- **The branch** is `feat/chat-composer`, from `main` at `46dea59d`, with one plan built at a time (decision 287).
  The coordinator commits this plan there as `docs/superpowers/plans/2026-12-11-composer-row.md`.
- **`PROTOCOL`.**
  - Part 1: it becomes `18`, main's next (`main` has 17; decision 318), raised in Task 1 and renumbered by the
    pre-merge fix wave, and nowhere else. D7 on `feat/prompt-operations` and the cards on `feat/chat-cards` renumber
    at their take-mains.
  - Part 2: Task 9 raises it to main's next at its merge (decision 318), with its history line (decision 290, item
    6). Task 9's regeneration carries the number into `wire.ts`.
  - Task 14 does not raise it.
  - Each part's take-main checks the number (`crates/core/src/lib.rs`: "the number is one more than the higher of
    theirs").
- **The migrations.**
  - Part 1: `crates/server/migrations/0020_message_mode.sql` (main's next; built as another number and renamed by
    the pre-merge fix wave, decision 318).
  - Part 2 adds a migration only if D7 is not yet in `main` when part 2 starts (Decision 20, decision 297 B2). Its
    number is then main's next at its merge (decision 318).
  - D7 and the cards renumber what is not yet in `main` at their take-mains.
- **The wire schema's hash** moves in Tasks 1, 9, 10 and 11. Each runs `cargo run -q -p contractgen -- generate` and
  commits `crates/core/wire-schema.json`, `web/src/generated/wire.ts` and
  `crates/server/tests/fixtures/wire_golden.json`.
- **Files shared with other open branches** (each a likely conflict at a take-main):
  - **`feat/chat-cards`:**
    - `crates/core/src/agent.rs` (`ChatMessage` gains five fields there) and `crates/core/src/lib.rs` (`PROTOCOL`);
    - the three generated wire files, and `tools/contractgen/src/lib.rs` (the `ChatMessage` interface);
    - `crates/server/src/store/messages.rs`: its `columns!()`, `RowToStore`, `insert_row`, `message_from_row` and
      `insert_message`;
    - `crates/server/src/store/mod.rs` (its migration tests);
    - `crates/server/src/service/turn.rs` (`drive_turn`, `start_turn`);
    - `crates/server/src/harness/mod.rs` (`TurnRequest`, `HarnessEvent`);
    - `crates/server/src/harness/claude.rs`, where the cards' Task 16 builds the host turn from
      `turn_line(&req, options)` around `build_args`, and `crates/server/src/harness/claude_cards.rs` (`TurnFacts`,
      Task 14);
    - `crates/server/src/secrets/mask.rs`;
    - every `ChatMessage` literal (`grep -rn "ChatMessage {" crates tools`: 22 today), among them
      `crates/app/tests/common/chat.rs` (`message`).
  - **`feat/prompt-operations` (D7):**
    - `crates/core/src/lib.rs`, the three generated wire files and `tools/contractgen/src/lib.rs`;
    - `crates/server/src/store/mod.rs`;
    - `crates/server/migrations/0020_prompt_operations.sql`, whose lines 61-63 add `agents.model` and
      `agents.effort`;
    - `crates/server/src/store/agents.rs` (`AgentTurnSettings`, `set_agent_turn_settings`, `agent_turn_settings`);
    - `crates/server/src/service/turn.rs` (its Task 7 reads the agent's own model and effort in `drive_turn`);
    - `crates/server/src/service/agents.rs`;
    - `crates/plugin-protocol/src/manifest.rs` (Tasks 3 and 9 add agent keys there);
    - `crates/app/src/shell_state/domains.rs`.
    Decision 20 says how the agents' columns meet.
  - **`feat/agy`:**
    - `crates/server/src/harness/mod.rs` (it adds `HarnessEvent::Stopped`, beside Task 4's `OptionRefused`);
    - `crates/server/src/program_hold.rs` (`RunWatch` reads `Stopped`, beside `OptionRefused`);
    - `crates/server/src/harness/run.rs` (this plan does not touch it: Decision 7);
    - `crates/server/src/programs.rs`, `crates/server/src/secrets/mask.rs` and `crates/server/src/service/turn.rs`;
    - `crates/server/src/plugins/embedded/agy.toml:17` (`default_model`, which Task 9 moves), and
      `crates/server/tests/agy_harness.rs:27` (`const MODEL`), which should follow it.
    Its adapter is not in `Programs::run_turn`'s dispatch yet. Task 4's guard sits before the dispatch, so agy's
    adapter is covered when it is wired.
  - **`feat/sandboxes-in-the-app`:** the three generated wire files and `tools/contractgen/src/lib.rs`.
- **Owed recordings** (decisions 296 and 297):
  - **(b) still holds part 1's merge:** the runtime's assigned `CLAUDE_CODE_OAUTH_TOKEN` under Ask's line. It needs
    a token only the owner can make, and the hold lifts if the owner waives it.
  - (a), (c), (d), (e) and (f) are recorded (`recordings/composer/FINDINGS.md`).
  - **Owed, but they do not block the merge:**
    - Ask and Plan in a container and in Docker Sandboxes. Their options pass through untouched, and an option they
      lack is refused with its own sentence (Task 4).
    - Ask's line with the cards' `--thinking-display summarized`.
    - A sign-in whose variables come from the `env` of the person's own Claude Code settings. Task 5's key-source
      notice shows it to the person.
  - Part 1 is built on fakes only. A finding that changes a line changes Task 4's constants and their test.

## What each program does in each mode

From the repository and the recordings only; no program was run for this plan.

| Program | Ask | Plan | Agent | Evidence |
|---|---|---|---|---|
| Claude Code | `--tools Read,Grep,Glob --permission-mode dontAsk --permission-prompts none --strict-mcp-config --setting-sources project,local` (C5a's, decision 277) | `--permission-mode plan --permission-prompts none --strict-mcp-config --setting-sources project,local` (C4's, decision 290) | today's line, `--dangerously-skip-permissions` | `recordings/cards/FINDINGS.md` sections 5 and 6 (C4, C5a, C5c); `recordings/composer/FINDINGS.md` (M1 to M6, V331) |
| agy | refused, 400 `mode_unsupported` | refused, 400 `mode_unsupported` | its recorded turn line (`feat/agy`) | `recordings/agy/FINDINGS.md`. The turn line always has `--dangerously-skip-permissions`. The A4/A4b deny settings (`toolPermission: request-review`; writes, commands, MCP and URLs denied) refused tools at once and the run went on, but only on a structured `--json-schema` run, never on a resumed `--conversation` turn. They are the lead for an Ask line, after a recording. No recording shows agy with a plan mode. |
| Codex | refused | refused | the daemon's line, when an adapter exists | parked and never run (`recordings/agent-output-formats-2026-12-10.md`); no adapter on `main` |
| Copilot | none | none | none | Not an `AgentProgram`, and no manifest. Its ACP server (`copilot --acp`) and its session log's `session.mode_changed` are the lead. Its own plan declares `modes` in its manifest, and this plan's rule (a mode is offered only when the manifest declares it) then applies unchanged. |

A Claude Code agent in a Strands Box is refused Ask and Plan (409 `mode_unavailable`). In a container or Docker
Sandboxes it gets each mode's line as it is: the container's `turn_args` and Docker Sandboxes' `exec_args` pass the
daemon's options to `claude` untouched.

## The take-main (a named step)

When `main` moves (the cards, D7 or another branch merged), this branch takes `main`: before Task 1 if Task 1 has not
started, else between two tasks, never in the middle of one, and always before a part's merge.

- [ ] **Merge `main`** into `feat/chat-composer` (`GIT_CONFIG_NOSYSTEM=1 git merge --no-ff main`; no rebase of built
  tasks).
- [ ] **Sweep every `ChatMessage` literal** (`grep -rn "ChatMessage {" crates tools`). Each has `mode` (Task 1) and,
  once the cards are in, `kind: None, part: None, open: false, rev: 0, updated_at: None`.
- [ ] **Sweep every `TurnRequest` literal** (`grep -rn "TurnRequest {" crates`: 20 in 10 files today). Each has
  `mode` (Task 4).
- [ ] **Sweep every exhaustive `HarnessEvent` match** (`grep -rn "HarnessEvent::SignIn(" crates/server/src`). Each
  has `OptionRefused` (Task 4) and, once `feat/agy` is in, `Stopped`. `RunWatch::failed` reads both as `NotCounted`.
- [ ] **The store, once the cards are in.** Every message read and `insert_row`'s `RETURNING` list their columns
  through `columns!()` (the cards' `crates/server/src/store/messages.rs:26-30`). `mode` joins:
  - `columns!()`;
  - `RowToStore`;
  - `insert_row`'s `INSERT`;
  - the cards' `message_from_row`, by the same rule: a word this build does not know reads as `None`.
  Otherwise `try_get("mode")` fails every read. `append_message_as` (Task 2) writes `mode` beside the cards'
  columns.
- [ ] **Claude Code's host turn, once the cards' Task 16 is in.**
  - The command is the cards' `self.command(turn_line(&req, options), …)`, and Task 4's refusal mapping reads that
    line's arguments.
  - `turn_line` wraps `build_args` unchanged, so each mode's line keeps its switches.
  - `TURN_OPTIONS` gains the cards' `--thinking-display`, and its length moves with it.
- [ ] **D7's agent columns** (Decision 20). Whichever of the two branches merges second deletes its duplicate at its
  take-main: the two `ALTER TABLE agents` lines, and its copy of `AgentTurnSettings`, `set_agent_turn_settings`,
  `agent_turn_settings` and `drive_turn`'s read of them.
- [ ] **`feat/agy`, if it is in `main`.** Keep Task 9's `default_model = "gemini-4-carbon-medium"` in `agy.toml`, and
  move `crates/server/tests/agy_harness.rs`' `const MODEL` to it.
- [ ] **Check the numbers against `main`:**
  - `PROTOCOL` and its history line in `crates/core/src/lib.rs`: part 1's 18, and part 2's main's next at its merge
    (decision 318).
  - Each migration's number: renumber this branch's file, and its migration test's literal, to the next free number
    above `main`'s highest when `main` has reached it.
  Renumber only what is not yet in `main`.
- [ ] **Regenerate the wire files** (`cargo run -q -p contractgen -- generate`) and run the full check:
  `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.
- [ ] **Commit** the merge as `Merge branch 'main' into feat/chat-composer: <what merged>`.

---

**Goal:** The composer's bottom row gets a mode dropdown (Ask, Plan, Agent). Each message carries its mode to the
daemon, which runs Claude Code with the recorded line for that mode. "Go ahead" switches to Agent and sends. Then
come model and thinking dropdowns, kept per agent.

**Architecture:**
- **Core:**
  - Part 1: `TurnMode { Ask, Plan, Agent }` on `SendMessageRequest`, `ChatMessage` and `ProgramStatus`.
  - Part 2: `ModelOption`, `AgentPatch`, and `Agent.model` and `Agent.effort` (D7's columns, put on the wire).
- **Manifests** declare each agent provider's modes (part 1) and its models and effort words (part 2).
  `GET /v1/programs` reports them.
- **The daemon:**
  - It refuses a mode the agent cannot run before it keeps anything.
  - It stores the mode on the person's message and carries it in `TurnRequest.mode`.
  - Claude Code's `build_args` writes the mode's permission line.
  - A turn refused for one of its options fails with the daemon's own sentence, and the program's hold never counts
    it.
  - An Ask or Plan turn that signed in another way than the agent's Agent turns tells the person so in the chat.
  - Part 2 adds `PATCH /v1/agents/{id}`, and a turn uses the agent's model and effort before the runtime's.
- **The app:**
  - `Client::chat` and `ChatCommands::chat` take the mode.
  - `chat_vm` decides which modes are offered and which one the composer opens on.
  - `ChatsState` keeps the person's choice and gives `go_ahead`.
  - The composer draws the dropdowns.

**Tech Stack:** Rust stable, edition 2021; axum and sqlx (SQLite) in the daemon; GPUI through `gpui-kit` as pinned
(`gpui-component` / `gpui-base` 0.11.0: `Button`, `PopupMenu`, `PopupMenuItem` through
`crate::views::overlay::dropdown_menu`); serde; schemars through `contractgen`. **No new crate dependency.**

**Spec:**
- `docs/superpowers/specs/2026-12-10-native-chat-design.md` on `feat/chat-composer` (`e2d00e85`), sections 5, 8, 9
  and 10.
- Decisions 276, 277, 282, 287 and 289 to 297.
- `.superpowers/roadmap/recordings/cards/FINDINGS.md` sections 5 and 6, and
  `.superpowers/roadmap/recordings/composer/FINDINGS.md`.

The design's section 8 still says Ask's line is "not chosen here": decision 277 chose it, and decision 290 chose
Plan's.

## Global Constraints

**Words and sentences.**
- A **Workspace** groups runtimes and is never a "Space". A **runtime** is where a daemon runs. The product is
  smithagents, never its older name.
- Comments and guides name no decision, plan, task, branch or review item.
- Every sentence a person reads is one in the Texts table below, or the daemon's own drawn as the app draws a
  refusal today (`ChatNotice::Daemon`). A task invents no other.

**No real program runs; no real home is opened.**
- No test runs `claude`, `agy`, `codex`, `copilot`, `gh`, `mise`, `ssh`, `docker`, `sbx` or `box`, not even
  `--version`.
- The daemon's tests use:
  - `fake-claude` (`FAKE_CLAUDE_ARGS_FILE`, `FAKE_CLAUDE_STDERR`, `FAKE_CLAUDE_EXIT`, `FAKE_CLAUDE_FIXTURE`,
    `FAKE_CLAUDE_CONTROL_DIR`);
  - `FakeHarness`, `fake-box` and `fake-sbx`.
  A test daemon passes `--agy-bin` and `--codex-bin` (as `common::no_agy_or_codex` does), never leaving either out.
- The app's tests use `FakeChat`, `common::programs` and the headless windows. Nothing shows a window, captures the
  screen or launches the app. No test opens the real `~/.smithagents`.

**The log holds kinds and codes only.**
- Never a message's text, a draft, a model's value, a path, a token or a daemon's sentence.
- A mode may be logged as its word (`TurnMode::word`), a refusal by its code, a key source by its fixed word.
- No `{:?}` of `ChatMessage`, `Event`, `EventKind`, `TurnDelta` or `DeltaItem` outside tests (decision 283).
  `ProgramStatus` keeps its own `Debug`, which gives no model's label or note (Task 9).

**Model output is drawn with the app's rules for it** (`crate::views::model_text`: `.image_source(no_image)`,
`.on_link_click(open_body_link)`).

**The view rules.** As the first native chat's:
- headless tests with the app's patterns;
- kit names imported one by one;
- `render` pure;
- every colour a token (the mode mark uses the `muted` tier).

**The wire.**
- Each task that changes a wire type or a route runs `cargo run -q -p contractgen -- generate` and commits the three
  generated files in the same commit.
- A migration, once committed on this branch, is never edited. It may only be renumbered, or deleted as a duplicate
  (Decision 20), at a take-main before it reaches `main`.

**The guides.**
- A task that changes what `docs/plugins.md` or `docs/agent-programs.md` says updates it in the same commit, in the
  guide's own style. Tasks 3, 5, 9 and 11 name theirs.
- No guide names a decision, plan, task or branch.

**Public repository.** Made-up values that look made up: agent names from the palette ("Earth", "Mercury"),
`feat/x`, `https://example.invalid/…`. No personal names, emails, tokens, home-directory paths or private repository
names.

**Agents never install system software.** `unsafe` stays forbidden.

**The lints.**
- The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`,
  `cognitive_complexity`) are never raised. The count is 2936 at `main@46dea59d`.
- Each builder records the count before its first edit and gives it before and after.
- No `.unwrap()` or `.expect()` outside tests.
- Every public function returning a `Result` has `# Errors`.
- `clippy::too_many_arguments` is allowed only where the function already allows it, or as Task 5 says for
  `start_turn`.

**Test first.** Each "Write the failing tests" step is followed by a run that shows each new test red on its subject.

**The full check,** last before each commit, from the worktree's root:
`bash ../../.superpowers/roadmap/gate.sh "$PWD"`, foreground, with the longest timeout.
- It is judged by `cargo test exit 0` and the clippy, fmt, themegen and contractgen exit lines it prints (grep every
  `exit` line).
- `GATE BUSY` (exit 75): run it again. Three unclean runs: BLOCKED.
- Where the coordinator's dispatch says so, the builder runs fmt, clippy and the touched crates' tests, and the
  coordinator runs the gate.

**One commit per task,** in the style of `git log` (`feat(core): …`, `feat(server): …`, `feat(app): …`), ending with
the co-author trailer the session gives. Never push, open a pull request, run `gh`, force, amend,
`git reset --hard` or a bare `git stash`. The only merges are the take-main's.

### Texts

| Where (element id or constant) | Text |
|---|---|
| Mode dropdown (`COMPOSER_MODE_ID`), its label | `Ask`, `Plan` or `Agent` |
| Mode menu, Ask's item | `Ask`, second line `Answers without changing files` |
| Mode menu, Plan's item | `Plan`, second line `Writes a plan without changing files` |
| Mode menu, Agent's item | `Agent`, second line `Works in this agent's folder` |
| Under the person's Ask or Plan message (`mode_mark_id(seq)`) | `Ask` or `Plan` |
| 400 `mode_unsupported` (`smithagents_core::agent::MODE_UNSUPPORTED`) | `Claude Code is the only program with Ask and Plan.` |
| 409 `mode_unavailable` (`smithagents_core::agent::MODE_UNAVAILABLE`) | `Ask and Plan are not available for an agent in a Strands Box yet.` |
| A turn whose program refused one of its options | the existing `HarnessError::ProgramTooOld` / `ProgramLacksOption` sentences |
| The daemon's line after an Ask or Plan turn that signed in another way (`smithagents_core::agent::KEY_SOURCE_NOTICE`) | `This turn signed in another way than this agent's Agent turns. Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.` |
| What "Go ahead" sends (`GO_AHEAD_TEXT`) | `Go ahead with the plan.` |
| Model dropdown (`COMPOSER_MODEL_ID`), first item | `Default ({label})`; `Default ({id})` when the runtime's model is not in the list; `Default` when the runtime names no model |
| A model item | `{label}`, or `{label} · {note}` |
| A stored model outside the list | its id, as it is |
| Thinking dropdown (`COMPOSER_EFFORT_ID`), items | `Low thinking`, `Medium thinking`, `High thinking`, `Extra high thinking`, `Max thinking` |
| Thinking dropdown, first item | `Default ({item})`, e.g. `Default (High thinking)`, or `Default thinking` |
| 400 `effort_unsupported` (`smithagents_core::agent::EFFORT_UNSUPPORTED`) | `This agent's program has no thinking levels.` |
| 400 `invalid_model` | the existing `INVALID_MODEL` |
| A manifest whose `[provides.agent] modes` breaks the rule (`ManifestError::AgentModes`, its `Display` and `rule()`) | `an agent provider's modes must be 1 to 8 words, name agent, and name each of ask, plan and agent at most once` |
| A manifest note for a mode word this build does not know (`ManifestNote::UnknownAgentMode`) | `[provides.agent] modes holds "{word}", which this build does not know, so it is ignored`; `{word}` is one line of at most 32 characters, the last an ellipsis when cut |

Each dropdown's button reads as its chosen item. The header's detail keeps its form,
`{program} · {model} · thinking {effort}`.

## Review Focus

1. **An agent that cannot run Ask or Plan is never offered them, and never runs them as Agent.** This covers an agy or
   Codex agent, a Claude Code agent in a Strands Box, and a daemon whose status lists no modes. Pinned in:
   - Task 4: `no_program_but_claude_code_runs_ask_or_plan`, `ask_and_plan_never_run_in_a_strands_box`,
     `programs_refuses_a_mode_before_it_looks_for_the_program`;
   - Task 5: `a_mode_the_program_does_not_declare_is_refused_and_nothing_is_kept`,
     `ask_and_plan_are_refused_for_a_strands_box_agent`;
   - Task 7: `the_offered_modes_follow_the_program_and_the_sandbox`.
2. **An older Claude Code refuses one of a mode's options.** The turn fails with the daemon's sentence, never the
   program's text or sbx's, and is never retried as Agent. The program's hold never counts it, so the runtime's Agent
   messages still run. Pinned on the host and in Docker Sandboxes. A container's turn goes through the same mapping
   in `run_turn`, and `a_container_turn_carries_the_mode_s_line` pins its line; its recording is owed. Pinned in:
   - Task 4: `a_refused_option_of_a_mode_fails_the_turn_with_the_daemon_s_sentence`,
     `an_unknown_option_the_turn_did_not_give_is_left_as_it_was`, `an_option_refused_run_is_not_counted`,
     `docker_sandboxes_leaves_a_refused_option_to_the_program`;
   - Task 5: `two_refused_ask_turns_never_hold_claude_code`.
3. **The mode sent is the mode shown,** whatever arrives in between: the first read answering after the composer
   opened, the program's status arriving late, a choice made during a running turn. Pinned in:
   - Task 7: `the_mode_sent_is_the_one_the_composer_shows`, `a_choice_is_never_replaced_by_the_opening_mode`;
   - Task 8: `the_mode_dropdown_opens_on_ask_and_sends_the_chosen_mode`.
4. **A stored word this build does not know** (a mode or an effort written by a newer build) never fails a read of
   the transcript or of the agent. Pinned in:
   - Task 2: `a_mode_word_this_build_does_not_know_reads_as_none`;
   - Task 10: `an_effort_word_this_build_does_not_know_reads_as_none`.
5. **"Default" and an absent key are not the same.** `{"model": null}` returns the agent to the runtime's model.
   `{}` changes nothing. A model outside the list still shows and runs. Pinned in:
   - Task 11: `a_patch_keeps_what_it_leaves_out_and_null_returns_to_the_runtime_s`;
   - Task 13: `a_stored_model_outside_the_list_shows_as_itself`.

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **Two parts and one gated task.**
   - Part 1 (Tasks 1 to 8 and 15) needs nothing of the cards. Its merge is held only by recording (b).
   - Part 2 is built after part 1 on this branch, and merged after it.
   - Task 14 waits for the cards.
   - *Cost if wrong:* none to the code.
2. **Plan's line is C4's** (decision 290):
   - `--permission-mode plan --permission-prompts none --strict-mcp-config --setting-sources project,local`, in
     place of `--dangerously-skip-permissions`.
   - It is the only Plan line seen working (`recordings/cards/claude-cards.sh`, its `BASE` at :13, and C4 at :42),
     and M2, M5 and M6 ran it again.
   - User settings and MCP servers are left out, as in Ask.
   - A project's `plansDirectory` can put the plan inside the working tree (M5). The cards' rule, amended by decision
     297 item 9, takes a Plan turn's `.md` `Write` as the plan wherever it lands. Task 14 pins that for a stream
     without an init line.
   - *Cost if wrong:* two words in `PLAN_LINE` and its test.
3. **Ask's line is decision 277's:**
   - `--tools Read,Grep,Glob --permission-mode dontAsk --permission-prompts none --strict-mcp-config
     --setting-sources project,local`, never `--restricted`.
   - 2.1.331, the manifest's floor, accepts every option of both lines (V331).
   - A refused tool ends the turn normally (M1), and a tool outside the three comes back as a failed call (M4).
     Neither needs handling.
   - *Cost if wrong:* a Claude Code that lacks one option fails each Ask turn with the "lacks this option" sentence
     (Review Focus 2).
4. **The mode's switches live inside `build_args`.**
   - The container's `turn_args` and Docker Sandboxes' `exec_args` pass the program's arguments through, so they get
     the line as it is, and the cards' `turn_line` wraps it unchanged.
   - Agent's line stays byte for byte what it is: `a_turn_s_command_line_is_what_it_was` is not edited.
   - *Cost if wrong:* none known. A place that rewrites arguments would need its own check, as Strands Box has.
5. **A mode is refused right after `reserve_turn`,** before `usable_for_message`, `admit`, `agent_env` and
   `turn_place` (which begins a sandbox). So a refusal keeps nothing and starts nothing. *Cost if wrong:* a refused
   mode hides a second refusal (an unavailable program) until the person sends again.
6. **The design's sentence `Claude Code is the only program with Ask and Plan.` is kept.**
   - A test pins that only Claude Code's manifest declares Ask or Plan (`only_claude_code_declares_ask_or_plan`).
   - The harness guard (`mode_refusal`) uses the same rule.
   - *Cost if wrong:* none now. When a second program gains a mode, that test fails by design, and the sentence, the
     guard and the manifest change together.
7. **The turn's refusal is read in `claude.rs`.**
   - It maps the turn stream's last `HarnessEvent::Failed` whose stderr tail (after `STDERR_TAIL`) has a line
     beginning with `UNKNOWN_OPTION` for one of the turn's own options.
   - `run.rs`, which `feat/agy` changes, is not touched.
   - "Too old" is said when the program's version is known and below `MIN_STRUCTURED_VERSION`, else "lacks this
     option", through the one function `run_structured` already uses (no second `expect`).
   - Just before the mapped `Failed`, the harness gives an internal `HarnessEvent::OptionRefused`, which is never
     stored or published. `RunWatch` reads it as `RunEnd::NotCounted`, so a refused option never counts toward the
     program's hold (decision 297, W1).
   - In Docker Sandboxes, `SbxSorter::line` keeps a line beginning `error: unknown option '--` as the program's, so
     it reaches the tail (W2 (a)).
   - *Cost if wrong:* the floor (2.1.331) is above 2.1.259, so a known version is never "too old".
8. **`send_message(id, text)` keeps meaning Agent,** and `send_message_as(id, text, mode)` is new (about 170 callers,
   about 100 of them tests).
   - The same in the app: `ChatsState::send` stays Agent, and `send_as` is new.
   - *Cost if wrong:* a new caller that forgets the mode sends Agent. Only the composer and `go_ahead` send, and
     their tests pin the mode.
9. **Every message of the person's is stored with its mode, Agent included** (`"agent"`, never `NULL`).
   - A row stored before this plan (`NULL`) is read as `None` and counted as Agent.
   - A word this build does not know reads as `None`, never as a failed read.
   - *Cost if wrong:* none known.
10. **The mark is under the person's message** (decision 290, item 4), where the mode is stored. *Cost if wrong:* one
    row function moves the label.
11. **The person's choice lives in `ChatsState`, by agent, for the app's life** (as drafts do).
    - It is dropped with an agent the agents domain no longer holds, as drafts are.
    - The opening mode is computed, never stored: from the transcript, the agent and the program's status, each time
      it is asked. A late read or a late status changes what is shown only until the person chooses.
    - *Cost if wrong:* a choice made and not sent is lost when the app restarts; the next opening is the last sent
      mode.
12. **The dropdowns are `overlay::dropdown_menu` over a `Button` with a caret.**
    - Their two-line items are drawn as `views/agents/new_agent.rs`' `picker_menu` draws them; the app has no
      `Select`.
    - With one mode offered, the mode dropdown is shown disabled on `Agent`, so the row keeps its shape.
    - *Cost if wrong:* a swap of the widget in one function each.
13. **Manifest keys follow `plan_windows`' rule.**
    - `modes`, `efforts` and `[[provides.agent.models]]` are optional keys of `[provides.agent]`.
    - A word this build does not know is noted (`Manifest::notes`) and skipped.
    - A word named twice, a `modes` list without `agent`, or a list past its bound is refused.
    - No contract version changes, as with `default_model`.
    - *Cost if wrong:* a third-party manifest with a newer word loses that word on this build, with a note.
14. **`go_ahead` alone, in part 1** (decision 297, B1 (d)).
    - `ChatsState::go_ahead` sets Agent and sends `GO_AHEAD_TEXT` as Agent. It does nothing with the pin.
    - The plan card, its "Go ahead" button, which plan card shows it (`go_ahead_at`) and the pin above the composer
      are the cards' app plan's, which calls `go_ahead`.
    - M2 shows that an Agent turn resuming a Plan session keeps the plan in context.
    - *Cost if wrong:* none to the cards; one function moves.
15. **Part 2's numbers** (decisions 290 and 297):
    - `PROTOCOL` is raised in Task 9, to main's next at its merge (decision 318), with its history line.
    - A migration only as Decision 20 says.
    - *Cost if wrong:* one number and one history line.
16. **`AgentPatch { model, effort }` is the route's body,** each an `Option<Option<_>>`: absent keeps, `null` returns
    to the runtime's, a value sets it.
    - The name leaves room for the switching design's fields.
    - It is sent through `ChatCommands::choose`, since only the chat sends it and `FakeChat` already stands in.
    - *Cost if wrong:* a rename.
17. **An effort for a program that lists no effort words is refused** (400 `effort_unsupported`; decision 290,
    item 7), so an agy agent never shows a thinking level its program ignores. *Cost if wrong:* a caller that sets one
    gets a refusal where it could have been ignored.
18. **"Default (…)" names the runtime's choice only** (`AgentDefaults.programs.{program}.{model,effort}`).
    - It never names the manifest's `default_model`, which `ProgramStatus` does not report.
    - A runtime model that is not in the list shows as its id.
    - *Cost if wrong:* an agy agent with no runtime model reads "Default" where the program will use the manifest's
      model.
19. **The lists.**
    - Claude Code's models:
      - `opus` "Claude Opus", `sonnet` "Claude Sonnet", `haiku` "Claude Haiku";
      - `opus[1m]` "Claude Opus" and `sonnet[1m]` "Claude Sonnet", each with the note "1M context".
      The aliases name no version, so the labels do not.
    - Claude Code's efforts: `low`, `medium`, `high`, `xhigh`, `max`.
    - agy's models:
      - those of `recordings/agy/models.out` (agy 1.5.18, 2026-11-29), labelled with agy's own names;
      - without `gemini-3.8-flash-*`, which agy 1.5.25 no longer offers (cards FINDINGS, 2026-12-10).
      agy lists no efforts.
    - agy's `default_model` moves to `gemini-4-carbon-medium` (decision 290, item 5). It is in `models.out` and was
      the 1.5.25 run's model.
    - Codex lists nothing (never run).
    - *Cost if wrong:* a list edit in a manifest; the owner confirms the lists (decision 287).
20. **Part 2 builds on D7's agent columns** (decision 297, B2).
    - D7's `0020` adds `agents.model` and `agents.effort`, with `AgentTurnSettings`, `set_agent_turn_settings` and
      `agent_turn_settings` (`feat/prompt-operations@006424b1:crates/server/src/store/agents.rs:72-123`).
    - D7's planned Task 7 reads them in `drive_turn`, the agent's own over the program's defaults.
    - **If D7 is in `main` when part 2 starts:** part 2 adds no migration and no store function. It reads D7's
      columns into `Agent` and writes through `set_agent_turn_settings`. Task 11 only pins `drive_turn`'s read.
    - **If D7 is not:** Task 10 writes the two `ALTER`s, and copies the three items and `drive_turn`'s read exactly
      as D7 has or plans them (names, signatures, the rule that an effort word this build does not know reads as
      none).
    - Either way, whichever branch merges second deletes its duplicate at its take-main, and the first one into
      `main` keeps the `ALTER`s.
    - Part 2 puts `model` and `effort` on the wire. That changes D7's "not on the wire", because the owner's
      dropdowns need them.
    - *Cost if wrong:* a take-main that keeps both `ALTER`s fails with "duplicate column name" at the first start.
      The take-main step names it.
21. **The key-source notice (decision 297, W4) on `main`.** Ask and Plan leave user settings out. So a key set in the
    `env` of the person's own Claude Code settings, or an `apiKeyHelper` there, reaches Agent turns only.
    - The daemon keeps, in memory and by agent, the key source (the init line's `apiKeySource`, read as
      `SignInReading::KeySource`) of the agent's last Agent turn.
    - An Ask or Plan turn whose source differs stores, at its end, one assistant message of the daemon's own,
      `KEY_SOURCE_NOTICE`. This is the form a failure's line takes today (`record_failure`), so the app draws it with
      no change.
    - Once Task 14 is in, the same notice is a cards `notice` part instead.
    - Fix-list 105 (whether Agent turns load the person's whole setup) may later make the three lines one.
    - *Cost if wrong:* after a daemon restart, the first Ask or Plan turn before any Agent turn says nothing. The
      notice is a reply-shaped row until Task 14.
22. **One runtime's status** (S15). `offered_modes` reads the one connected daemon's status
    (`IntentsState::programs`). Once every runtime is connected at once (switching plan 4b, after B3 plans 3 and 4),
    it must read the agent's own runtime's status. *Cost if wrong:* one argument changes then.

## Rulings (decisions 290, 296 and 297)

1. Plan's line is C4's, with `--strict-mcp-config --setting-sources project,local`. Ask's is C5a's with the same two
   options. (290.1)
2. **The owed recordings** (290.2, 296, 297.4, 297.7, 297.8):
   - (a), (c), (d), (e) and (f) are recorded.
   - **(b) holds part 1's merge** unless the owner waives it.
   - Owed, not blocking:
     - Ask and Plan in a container and in Docker Sandboxes;
     - Ask with `--thinking-display summarized`;
     - a sign-in from the `env` of the person's own settings (Task 5 shows it).
3. Task 15 keeps `go_ahead` only and moves into part 1, ungated. `go_ahead_at`, the button and the pin are the cards'
   app plan's. (290.3, 297.1)
4. The mode's mark goes under the person's message. (290.4)
5. Task 9 moves agy's `default_model` to `gemini-4-carbon-medium` and pins it in `agent_providers.rs`. (290.5, 297.1)
6. Part 2 raises `PROTOCOL` in Task 9 (main's next at its merge (decision 318)). Its migration is per Decision 20.
   (290.6, 297.1, 297.2, 318)
7. An effort for agy is refused (400). (290.7)
8. If part 1 merges before the cards, an Ask turn gets the to-do switch until Task 14. This is harmless, since Ask's
   tools leave out the to-do tools. (290.8)
9. W1, W2 (a), W3 and W4 are in Tasks 3, 4, 5, 9 and 11. S1 to S16 are in the task text. (297.3 to 297.7)
10. Decision 281 is amended (297.9): in a Plan turn, a successful `.md` `Write` is the plan wherever it lands. The
    cards plan's rule carries that; Task 14's test uses the plan inside the agent's folder (M5's shape) too.

## Rulings on the revised plan (decision 300)

These bind the tasks they name, over the task text where the two differ.

1. **The key-source notice (Decision 21, Task 5) is said once per change, never every turn.**
   - The kept source is the agent's, in memory. It is cleared when the agent's program or sign-in changes, and when
     the agent is removed. After a clear, the next Agent turn sets it again.
   - Once an Ask or Plan turn has said the notice for a pair (kept source, other source), a later Ask or Plan turn
     with the same pair says nothing. A new Agent turn that keeps a source starts again.
   - The notice is not a reply. It raises no "replied" notification of its own and never stands for the agent's
     last reply. Before committing, the builder lists every reader of an agent's last assistant message on the branch
     (notifications, a nudge, a handover, the agents list's last line) and shows each skips the notice, with a test
     for each that exists.
   - Kept limit, written in the module doc: after a daemon restart, an Ask or Plan turn before any Agent turn says
     nothing.
   - Tests: a second Ask turn under the same other source stores no second notice; a program change clears the
     kept source (an Ask turn after it says nothing).
2. **`Action::AgentAnswered` (Task 13) never undoes a newer event.** It sets only the fields the request changed
   (`model` and `effort`) on the agent the app holds. Every other field comes from the agents' events, whose
   `AgentUpdated` for the same change follows. Test: an `AgentUpdated` with a newer state arrives before the answer,
   and the answer keeps that state. The shared function in `domains.rs` keeps the name the plan gives. `feat/prompt-
   operations` keeps the arm inline, so the second branch to merge keeps one copy, as Decision 20's rule does for the
   `ALTER`s.
3. **The owed recording of a sign-in from the person's settings' `env`** gates part 1's merge into `main`, beside
   (b). No task's assertion rests on it: the notice follows the `apiKeySource` that each turn reports. It is made
   without a model call (a key that is not real, the API on a closed port).

---

# Part 1: The mode

### Task 1: The mode on the wire

**Files:**
- Modify: `crates/core/src/agent.rs` (`TurnMode`, `SendMessageRequest.mode`, `ChatMessage.mode`, the two sentences;
  `TurnMode` is `smithagents_core::agent::TurnMode`, beside `Effort`, with no re-export)
- Modify: `crates/core/src/program.rs` (`ProgramStatus.modes` and its hand-written `Debug`)
- Modify: `crates/core/src/lib.rs` (`PROTOCOL` 18 and its history line)
- Modify: `tools/contractgen/src/lib.rs` (`WIRE_TS_TEMPLATE`: `TurnMode`, `ChatMessage.mode`; `collect_schemas` if
  `TurnMode` is not reached)
- Modify, the literals and patterns:
  - each `ChatMessage` literal gains `mode: None` (`grep -rn "ChatMessage {" crates tools`);
  - each `ProgramStatus` literal gains `modes: Vec::new()` (`grep -rn "ProgramStatus {" crates`);
  - each `SendMessageRequest` literal gains `mode: None`, and each pattern `mode: _`
    (`grep -rn "SendMessageRequest {" crates tools`). Among them are `message_text` in
    `crates/server/src/api/repos_agents.rs`, and `Client::chat` and `Client::send_message` in `crates/client`.
- Regenerate: `crates/core/wire-schema.json`, `web/src/generated/wire.ts`,
  `crates/server/tests/fixtures/wire_golden.json`
- Test: `crates/core/src/agent.rs` (tests module), `tools/contractgen/src/lib.rs` (tests)

**Interfaces:**
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(rename_all = "snake_case")]
  pub enum TurnMode { Ask, Plan, #[default] Agent }
  impl TurnMode {
      pub const ALL: [TurnMode; 3];                     // [Ask, Plan, Agent]: the dropdown's order
      pub fn word(self) -> &'static str;                // "ask", "plan", "agent"
      pub fn from_word(word: &str) -> Option<TurnMode>;
  }
  pub struct SendMessageRequest {
      pub text: String,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub mode: Option<TurnMode>,                       // absent: agent
  }
  // ChatMessage gains, last:
  #[serde(default)] pub mode: Option<TurnMode>,         // the person's messages only
  // ProgramStatus gains:
  #[serde(default)] pub modes: Vec<TurnMode>,           // empty from an older daemon
  pub const MODE_UNSUPPORTED: &str = "Claude Code is the only program with Ask and Plan.";
  pub const MODE_UNAVAILABLE: &str = "Ask and Plan are not available for an agent in a Strands Box yet.";
  pub const PROTOCOL: u32 = 18;
  ```
- TypeScript: `export type TurnMode = "ask" | "plan" | "agent";` and `ChatMessage` gains `mode?: TurnMode | null;`.

- [ ] **Step 1: Record the clippy count** (2936 expected at the branch's start).

- [ ] **Step 2: Write the failing tests:**
  - `a_turn_mode_is_its_word_on_the_wire`:
    - each of `TurnMode::ALL` serializes to `"ask"`, `"plan"`, `"agent"` and reads back;
    - `TurnMode::default() == TurnMode::Agent`;
    - `from_word("review") == None`.
  - `a_message_body_without_a_mode_is_agent_s`:
    - `{"text":"hi"}` reads with `mode == None`;
    - `{"text":"hi","mode":"plan"}` reads with `Some(Plan)`;
    - `{"text":"hi","mode":"review"}` does not read;
    - a body with `mode: None` serializes as `{"text":"hi"}`.
  - `a_message_and_a_program_status_read_without_the_new_fields`:
    - a `ChatMessage` JSON as `main` writes it today reads with `mode == None`;
    - a `ProgramStatus` JSON without `modes` reads with `modes` empty.
  - In contractgen, `the_wire_ts_names_the_turn_modes_and_a_message_s_mode`: the TS holds
    `export type TurnMode = "ask" | "plan" | "agent";`, and `ChatMessage`'s last member is
    `  mode?: TurnMode | null;\n}`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** Then:
  - sweep the literals;
  - raise `PROTOCOL` with its history line ("18: a message carries its mode; an older daemon would run Ask and Plan
    as Agent"; the fix wave names `modes` and the two refusals too);
  - run `cargo run -q -p contractgen -- generate`.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(core): a message carries its mode` with the generated files.

### Task 2: The store keeps a message's mode

**Files:**
- Create: `crates/server/migrations/0020_message_mode.sql`, holding `ALTER TABLE messages ADD COLUMN mode TEXT;`
  alone. It has no `CHECK`, so a newer build's word still stores.
- Modify: `crates/server/src/store/messages.rs` (`append_message_as`; every read names `mode` and reads it with
  `TurnMode::from_word`)
- Test: `crates/server/src/store/messages.rs` (tests), `crates/server/src/store/mod.rs` (migration test)

**Interfaces:**
- Consumes: `TurnMode`, `ChatMessage.mode` (Task 1).
- Produces:
  ```rust
  /// As `append_message`, with the person's mode; `append_message` is this with `None`.
  pub async fn append_message_as(&self, agent_id: AgentId, role: Role, text: &str, mode: Option<TurnMode>)
      -> Result<ChatMessage, StoreError>;
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `a_message_keeps_its_mode`:
    - `append_message_as(a, User, "hi", Some(Plan))` returns, and reads back with `mode == Some(Plan)`, through
      `messages`, the tail read and the read after a seq;
    - `append_message(a, Assistant, "hello")` reads back with `None`.
  - `a_mode_word_this_build_does_not_know_reads_as_none`: after `UPDATE messages SET mode = 'review'` on a row, every
    read gives that row with `mode == None` and its text, seq and role as stored. No read fails.
  - `a_database_from_before_0020_gains_the_mode_and_loses_nothing`, in `store/mod.rs`, as
    `a_database_from_before_0014_gains_the_tables_and_loses_nothing` does, with the filter `x.version < 20`. A
    message inserted as the build before wrote it reads back whole, with `mode == None`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** The word is written with `TurnMode::word`; nothing logs it.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): the store keeps a message's mode`.

### Task 3: Each agent provider declares its modes

**Files:**
- Modify: `crates/plugin-protocol/src/manifest.rs`:
  - `AgentRole.modes` and `AgentRole::mode_words`;
  - `ManifestError::AgentModes` and its rule;
  - `check_agent_role`;
  - the known keys of `[provides.agent]` in `inspect_table` (about line 3036), and the note for an unknown word.
- Modify: `crates/server/src/plugins/embedded/claude-code.toml` (`modes = ["ask", "plan", "agent"]`), and `agy.toml`
  and `codex.toml` (`modes = ["agent"]`)
- Modify: `crates/server/src/plugins/agents.rs` (`AgentProvider::modes`), `crates/server/src/programs.rs`
  (`program_status` fills `modes`; `ProgramService::modes_of`)
- Modify, the guides:
  - `docs/plugins.md`:
    - the `claude-code.toml` listing (about :4327-4345) shows `modes`;
    - the sentence after the adapters' table says agy's and Codex's modes;
    - `[provides.agent]`'s refusals (about :452-501) gain `AgentModes`' sentence and the note for a mode word this
      build does not know.
  - `docs/agent-programs.md`: the `GET /v1/programs` body (about :103-125) shows `modes`, with one line on what a
    program's modes mean.
- Test: `crates/plugin-protocol/tests/manifest.rs`, `crates/server/tests/programs.rs`

**Interfaces:**
- Produces:
  ```rust
  // AgentRole, beside default_model:
  #[serde(default)] pub modes: Option<Vec<String>>,
  impl AgentRole {
      /// The words this build knows, in the manifest's order; `["agent"]` when `modes` is left out.
      pub fn mode_words(&self) -> Vec<&str>;
  }
  ManifestError::AgentModes  // "an agent provider's modes must be 1 to 8 words, name agent, and name each of ask, plan and agent at most once"
  impl AgentProvider { pub fn modes(&self) -> Vec<TurnMode>; }       // in TurnMode::ALL's order
  impl ProgramService { pub fn modes_of(&self, program: AgentProgram) -> Vec<TurnMode>; } // [Agent] with no provider
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `an_agent_provider_declares_its_modes`:
    - `AGENT` with `modes = ["ask", "plan", "agent"]` gives those words;
    - without the key, `["agent"]`;
    - with `["agent", "review"]`, `["agent"]` and one note. The note names the key and never more than 32
      characters of the word.
  - `a_modes_list_without_agent_or_with_a_word_twice_is_refused`:
    - `["ask"]`, `["agent", "agent"]`, `[]` and nine words each give `ManifestError::AgentModes`, whose `Display` is
      its rule;
    - `parse_strict` refuses no manifest for the key itself.
  - `only_claude_code_declares_ask_or_plan` (`crates/server/tests/programs.rs`): over every embedded manifest's agent
    role, the ids whose words hold `ask` or `plan` are exactly `["claude-code"]`.
  - `each_program_s_status_lists_its_modes`: the programs' status gives Claude Code `[Ask, Plan, Agent]`, and agy
    and Codex `[Agent]`, whatever each program's state (installed or not).

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement,** and update the two guides.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): each agent provider declares its modes`.

### Task 4: Claude Code's line for each mode, and a refused option said by the daemon

**Files:**
- Modify: `crates/server/src/harness/mod.rs`:
  - `TurnRequest.mode`;
  - `HarnessEvent::OptionRefused`, internal: never stored or published;
  - `HarnessError::ModeRefused { sentence: &'static str }`, whose `Display` is the sentence.
- Modify: `crates/server/src/harness/claude.rs`:
  - `build_args` by mode, `ASK_LINE`, `PLAN_LINE`, `TURN_OPTIONS`, `refused_turn_option`;
  - the refusal mapping on all three places of `run_turn`;
  - one function for "too old or lacks", shared with `run_structured`, so that its `expect` stays the only one.
- Modify: `crates/server/src/harness/programs.rs` (`mode_refusal`, called first in `Programs::run_turn`)
- Modify: `crates/server/src/program_hold.rs` (`RunWatch::see` reads `OptionRefused`; `failed()` gives
  `RunEnd::NotCounted` for it, as `feat/agy`'s `Stopped` does)
- Modify: `crates/server/src/sandbox/docker_sandboxes/turn.rs` (`SbxSorter::line` keeps a line beginning
  `error: unknown option '--` as `StderrLine::Program`, before its `error: ` rule)
- Modify: every exhaustive `HarnessEvent` match gains `OptionRefused`, as `SignIn` is handled in each
  (`grep -rn "HarnessEvent::SignIn(" crates/server/src`). Among them:
  - `crates/server/src/secrets/mask.rs`, which passes it through;
  - `crates/server/src/service/turn.rs`, whose loops ignore it as "the watch read it".
  Every exhaustive `HarnessError` match gains `ModeRefused` (`grep -rn "HarnessError::ProgramLacksOption" crates`).
- Modify (each `TurnRequest` literal gains `mode: TurnMode::Agent`): `grep -rn "TurnRequest {" crates`
- Test:
  - `crates/server/src/harness/claude.rs` (tests);
  - `crates/server/src/harness/programs.rs` (tests);
  - `crates/server/src/program_hold.rs` (tests);
  - `crates/server/src/sandbox/docker_sandboxes/turn.rs` (tests);
  - `crates/server/tests/claude_harness.rs`, `crates/server/tests/programs.rs`, `crates/server/tests/docker_sandbox.rs`.

**Interfaces:**
- Consumes: `TurnMode`, `MODE_UNSUPPORTED`, `MODE_UNAVAILABLE` (Task 1).
- Produces:
  ```rust
  pub struct TurnRequest { /* as today */ pub mode: TurnMode }
  // claude.rs
  const ASK_LINE: [&str; 9] = ["--tools", "Read,Grep,Glob", "--permission-mode", "dontAsk",
      "--permission-prompts", "none", "--strict-mcp-config", "--setting-sources", "project,local"];
  const PLAN_LINE: [&str; 7] = ["--permission-mode", "plan", "--permission-prompts", "none",
      "--strict-mcp-config", "--setting-sources", "project,local"];
  /// Every long option a turn's line may hold: the daemon's own names.
  const TURN_OPTIONS: [&str; 13] = ["--output-format", "--verbose", "--include-partial-messages",
      "--dangerously-skip-permissions", "--permission-mode", "--permission-prompts", "--tools",
      "--strict-mcp-config", "--setting-sources", "--resume", "--model", "--effort", "--append-system-prompt"];
  /// As `refused_option`, against `TURN_OPTIONS`, read from a failure's message after `STDERR_TAIL`.
  fn refused_turn_option(failure: &str, args: &[String]) -> Option<&'static str>;
  // programs.rs
  /// The sentence a turn is refused with before anything runs: a program with no line for the mode
  /// (any but Claude Code, for Ask and Plan), then Ask or Plan in a Strands Box.
  fn mode_refusal(program: AgentProgram, mode: TurnMode, sandbox: Option<SandboxKind>) -> Option<&'static str>;
  ```
- **`build_args`:** the first four arguments as today, then by mode:
  - Agent: `--dangerously-skip-permissions`;
  - Plan: `PLAN_LINE`;
  - Ask: `ASK_LINE`;
  then `--resume`, `--model`, `--effort` and `--append-system-prompt` as today.
- **A refused turn.** The stream's `Failed { message }` may hold, after `STDERR_TAIL`, a line `UNKNOWN_OPTION` gives
  for one of this turn's options. Then the stream gives `OptionRefused`, then `Failed` whose message is the shared
  function's error, `.to_string()`:
  - `HarnessError::ProgramTooOld { program: "Claude Code", needs: MIN_STRUCTURED_VERSION, option }` when the
    version is known and older than that;
  - else `ProgramLacksOption`.
  Any other failure passes as it was. Nothing runs again.
- **`Programs::run_turn`** answers `Err(HarnessError::ModeRefused { sentence })` when `mode_refusal` gives one,
  before any stream and before the program is looked for. A turn that never streamed is `NotCounted`.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `each_mode_s_command_line_is_what_it_was` (claude.rs):
    - for `Plan`, the whole vector is `-p --output-format stream-json --verbose --include-partial-messages
      --permission-mode plan --permission-prompts none --strict-mcp-config --setting-sources project,local`, then
      the request's `--resume`/`--model`/`--effort`;
    - for `Ask`, the same with `ASK_LINE`;
    - neither holds `--dangerously-skip-permissions`;
    - `a_turn_s_command_line_is_what_it_was` passes unedited for `Agent`.
  - `a_container_turn_carries_the_mode_s_line` (claude.rs): `container_command_from` for a `Plan` request holds
    `--permission-mode plan` and no `--dangerously-skip-permissions`.
  - `only_a_turn_s_own_option_refused_as_unknown_is_read` (claude.rs):
    - `refused_turn_option` of `"claude exited with exit status: 1; stderr: error: unknown option '--tools'"`, with
      Ask's args, is `Some("--tools")`;
    - with Agent's args (no `--tools`), `None`;
    - `"error: unknown option '--frobnicate'"` gives `None`;
    - a message without `STDERR_TAIL` gives `None`.
  - `a_refused_option_of_a_mode_fails_the_turn_with_the_daemon_s_sentence` (claude_harness.rs). `fake-claude` runs
    with `FAKE_CLAUDE_STDERR="error: unknown option '--tools'"` and `FAKE_CLAUDE_EXIT=1`, for an Ask request.
    - The last two events are `OptionRefused`, then `Failed` whose message equals
      `ProgramLacksOption { program: "Claude Code", option: "--tools" }.to_string()`.
    - The args file holds `--tools` and no `--dangerously-skip-permissions`.
  - `an_unknown_option_the_turn_did_not_give_is_left_as_it_was` (claude_harness.rs): the same with
    `'--frobnicate'`. No `OptionRefused` comes, and the message starts with `claude exited with` and holds the
    stderr tail, as today.
  - `an_option_refused_run_is_not_counted` (program_hold.rs): a streaming watch that sees `OptionRefused` then
    `Failed` gives `failed() == RunEnd::NotCounted`; without `OptionRefused`, `RunEnd::BeforeBegan`, as today.
  - `no_program_but_claude_code_runs_ask_or_plan` (programs.rs):
    - `mode_refusal(Agy, Ask, None)` and `(Codex, Plan, None)` are `Some(MODE_UNSUPPORTED)`;
    - `(Agy, Agent, None)` and `(ClaudeCode, Ask, None)` are `None`.
  - `ask_and_plan_never_run_in_a_strands_box` (programs.rs):
    - `(ClaudeCode, Plan, Some(StrandsBox))` is `Some(MODE_UNAVAILABLE)`;
    - `(ClaudeCode, Agent, Some(StrandsBox))` and `(ClaudeCode, Ask, Some(DockerSandboxes))` are `None`.
  - `programs_refuses_a_mode_before_it_looks_for_the_program` (`crates/server/tests/programs.rs`, with `Programs`
    over the embedded plugins, built as `crates/server/tests/containers.rs` builds it):
    - an agy request in Ask on `TurnPlace::Host` gives
      `Err(HarnessError::ModeRefused { sentence: MODE_UNSUPPORTED })`, not the "no adapter" refusal agy gets today;
    - the fake programs' call files stay unwritten.
  - `the_sorter_keeps_the_program_s_refused_option` (docker_sandboxes/turn.rs):
    - `SbxSorter::line("error: unknown option '--tools'")` is `StderrLine::Program`, and the sorter's sentence stays
      `None`;
    - `"error: something sbx says"` is still `ToolError`.
  - `docker_sandboxes_leaves_a_refused_option_to_the_program` (docker_sandbox.rs). `fake-sbx` gives the program
    only PATH, HOME and the `-e` variables, so `FAKE_CLAUDE_*` set by the test do not reach it. The program is a
    stand-in script made with the file's `shell_script`, as `claude_inside` (about :4101) makes its wrapper, and
    handed over with `FakeSbx::with_claude` (`tools/test-support/src/fake_sbx.rs:188`). It prints
    `error: unknown option '--tools'` on stderr and exits 1.
    - An Ask turn fails with `ProgramLacksOption`'s sentence (the kit's version is `None`).
    - No "Docker Sandboxes could not run the agent" is said.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** `refused_option` and its tests stay. It and `refused_turn_option` read through one
  private function given the list of options.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): Claude Code runs each mode's line`.

### Task 5: A message's mode reaches the turn, or is refused before anything is kept

**Files:**
- Modify: `crates/server/src/service/turn.rs`:
  - `send_message_as`, which `send_message` calls with `Agent`;
  - `start_turn` (gains `#[allow(clippy::too_many_arguments)]`, as `run_turn` and `drive_turn` have), `run_turn`
    and `drive_turn` carry the mode;
  - `send_message_with` gives `Agent`;
  - `AgentService::append` (about :242-253) stores the person's message with its mode: `append_as`, which `append`
    calls with `None`;
  - `drive_turn`'s loop reads `SignInReading::KeySource` for the notice.
- Modify: `crates/core/src/agent.rs` (`KEY_SOURCE_NOTICE`, beside `MODE_UNSUPPORTED`, so the integration tests read
  it)
- Modify: `crates/server/src/service/mod.rs` (the per-agent key source of the last Agent turn, in `Inner`, about
  :108)
- Modify: `crates/server/src/service/error.rs` (`ModeUnsupported` and `ModeUnavailable`, in `logged()`'s fixed-text
  arm and in `status_and_code()`)
- Modify: `crates/server/src/api/repos_agents.rs` (`message_text` becomes `message_body`, used by both
  `send_message` and `chat`)
- Modify: every exhaustive list of `ServiceError` variants in tests (`grep -rn "ServiceError::AgentClosed" crates`)
- Modify, the guide: `docs/agent-programs.md`, at the message routes (about :181):
  - the body's `mode`, with its default;
  - 400 `mode_unsupported` and 409 `mode_unavailable`, with their sentences;
  - one line: Ask and Plan leave out the person's own Claude Code settings, and the chat says so when a turn signed
    in another way.
- Create: `crates/server/tests/turn_modes.rs`: a service over the embedded plugins, `ProgramService` and `Programs`
  with `fake-claude`, built as `crates/server/tests/containers.rs` builds its own. An agy agent is stored directly,
  since the service refuses to make one while agy cannot run.
- Test: `crates/server/src/service/tests.rs`, `crates/server/tests/api.rs`, `crates/server/tests/turn_modes.rs`

**Interfaces:**
- Consumes: Tasks 1 to 4.
- Produces:
  ```rust
  impl AgentService {
      /// As `send_message`, with the person's mode.
      pub async fn send_message_as(&self, id: AgentId, text: String, mode: TurnMode)
          -> Result<ChatMessage, ServiceError>;
  }
  ServiceError::ModeUnsupported  // 400 "mode_unsupported", Display MODE_UNSUPPORTED
  ServiceError::ModeUnavailable  // 409 "mode_unavailable", Display MODE_UNAVAILABLE
  fn message_body(body: &[u8]) -> Result<(String, TurnMode), ApiError>;  // mode absent: Agent
  pub const KEY_SOURCE_NOTICE: &str;          // smithagents_core::agent; the Texts table's sentence
  ```
- **The order in `send_message_as`:**
  1. `reserve_turn`;
  2. the mode: one not in `modes_of(program)` is `ModeUnsupported` (with no programs service, every mode passes);
  3. Ask or Plan for an agent whose `sandbox` is Strands Box is `ModeUnavailable`;
  4. then today's checks.
  The person's message is stored with `Some(mode)`.
- **The key-source notice** (Decision 21):
  - An Agent turn that reads a key source keeps it as the agent's.
  - An Ask or Plan turn that reads one different from the kept one appends, at its end (completed or failed, after
    its reply), one assistant message, `KEY_SOURCE_NOTICE`.
  - No kept source, or no reading, says nothing.
  - The source is logged by its word at most, never with a message's text.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `a_turn_carries_its_mode_to_the_program` (service tests). `send_message_as(id, "hi", Plan)` gives:
    - `harness.requests()[0].mode == Plan`;
    - `mode == Some(Plan)` on the returned and the stored message, and on the `message_appended` event's message.
    `send_message(id, "hi")` gives `Agent` and `Some(Agent)`.
  - `an_intent_s_turns_stay_agent` (service tests): the intent start's request has `mode == Agent`.
  - `ask_and_plan_are_refused_for_a_strands_box_agent` (service tests, an agent stored with
    `sandbox: Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: None })`). Plan gives `ModeUnavailable`
    with `status_and_code() == (409, "mode_unavailable")`, and then:
    - no request reaches the harness;
    - no message is stored;
    - a following message is not refused with `turn_in_progress` (the reservation was released).
  - `a_mode_the_program_does_not_declare_is_refused_and_nothing_is_kept` (turn_modes.rs, the agy agent stored
    directly). Ask gives `ModeUnsupported` with `(400, "mode_unsupported")`; no message is stored and `fake-claude`
    does not run.
  - `an_ask_message_runs_ask_s_line` (turn_modes.rs): for a Claude Code agent, `send_message_as(.., Ask)` leaves
    `--tools` and `Read,Grep,Glob` in the args file, and the stored message has `Some(Ask)`.
  - `two_refused_ask_turns_never_hold_claude_code` (turn_modes.rs). Two Ask turns are refused for `--tools`
    (`FAKE_CLAUDE_STDERR`, `FAKE_CLAUDE_EXIT=1`). Then:
    - Claude Code's status has `hold == None`;
    - an Agent message runs: the args file holds `--dangerously-skip-permissions`.
  - `an_ask_turn_under_another_key_source_says_so` (service tests, `FakeHarness` scripted with
    `HarnessEvent::SignIn(SignInReading::KeySource(_))` as the init line gives it):
    - an Agent turn reads `ApiKeyHelper`;
    - an Ask turn that reads `None` stores its reply, then one assistant message `KEY_SOURCE_NOTICE`;
    - an Ask turn that reads `ApiKeyHelper` stores none;
    - on another agent, a Plan turn with no Agent turn before it stores none;
    - an Agent turn that reads another source stores none, and its source becomes the kept one.
  - `the_key_source_notice_from_fake_init_lines` (turn_modes.rs):
    - the Agent turn's fixture is `claude_stream_api_key_helper.jsonl`;
    - then, through `FAKE_CLAUDE_CONTROL_DIR`'s `fixture`, the Ask turn's is `claude_stream_hello.jsonl`
      (`apiKeySource: none`);
    - the notice is stored after the Ask turn's reply.
  - `a_message_body_carries_its_mode` (api.rs):
    - `POST /v1/agents/{id}/messages` with `{"text":"hi","mode":"plan"}` stores `"mode":"plan"`;
    - `{"text":"hi"}` stores `"mode":"agent"`;
    - `{"text":"hi","mode":"review"}` is 400, with the code a body that does not read gets today;
    - `POST /v1/agents/{id}/chat` with `{"text":"hi","mode":"ask"}` stores `"mode":"ask"`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement,** and update the guide.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): a message's mode reaches its turn`.

### Task 6: The client and the link send the mode

**Files:**
- Modify: `crates/client/src/api/chat.rs` (`Client::chat` takes the mode), `crates/client/src/api/agents.rs`
  (`send_message_as`)
- Modify: `crates/app/src/link/chat.rs` (`ChatCommands::chat` and `DaemonLink`'s), `crates/app/tests/common/chat.rs`
  (`FakeChat` records the mode; `message` gives `mode: None`; `message_as`)
- Modify, the callers of `Client::chat` and `ChatCommands::chat`:
  - `crates/app/src/link/chat.rs:86`;
  - `crates/app/src/shell_state/chats.rs:281`;
  - the four in `crates/app/tests/chat_link.rs`;
  - `crates/app/tests/chat_link_log.rs:155`;
  - `crates/client/tests/e2e.rs:359`.
  `center_panel().chat(agent)` is another function and is not changed.
- Test: `crates/client/tests/e2e.rs`, `crates/app/tests/chat_link.rs`

**Interfaces:**
- Produces:
  ```rust
  impl Client {
      pub async fn chat(&self, id: AgentId, text: &str, mode: TurnMode) -> Result<ReplyStream, ClientError>;
      pub async fn send_message_as(&self, id: AgentId, text: &str, mode: TurnMode) -> Result<ChatMessage, ClientError>;
  }
  trait ChatCommands {
      fn chat(&self, agent: AgentId, text: String, mode: TurnMode)
          -> LocalBoxFuture<'static, Result<ReplyChunks, LinkError>>;
  }
  impl FakeChat {
      pub fn sent_modes(&self) -> Vec<TurnMode>;   // in send order, beside `sent()`, which is unchanged
  }
  pub fn message_as(agent: AgentId, seq: u64, text: &str, mode: TurnMode) -> ChatMessage; // a user message
  ```
- The body always carries the mode (`Some(mode)`).

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `a_chat_carries_its_mode` (client e2e, the test daemon with `FakeClaude`):
    - `chat(id, "hi", Plan)` leaves `--permission-mode` and `plan` in the args file, and the stored user message
      has `mode == Some(Plan)`;
    - `send_message_as(id, "hi", Ask)` stores `Some(Ask)`.
  - `the_link_s_chat_sends_the_mode` (`chat_link.rs`, the test daemon with `fake-claude`): `chat(agent, "hi", Ask)`
    stores `Some(Ask)`.
  - The fake: `chat(a, "x", Plan)` gives `sent_modes() == [Plan]` and `sent() == [(a, "x")]`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.**

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(client): a chat sends its mode`.

### Task 7: Which modes are offered, which one opens, and the person's choice

**Files:**
- Modify: `crates/app/src/chat_vm.rs` (`offered_modes`, `opening_mode`, `mode_label`, `mode_meaning`,
  `Transcript::last_user_mode`, `Transcript::mode_of`)
- Modify: `crates/app/src/shell_state/chats.rs`:
  - `set_mode`, `mode`, `send_as`;
  - the chosen modes are dropped beside `drafts.retain` (about :355) for an agent the agents domain no longer holds.
- Test: `crates/app/tests/chat_vm.rs`, `crates/app/tests/chats_state.rs`

**Interfaces:**
- Consumes: `ProgramsStatus` (`IntentsState::programs`, the one connected daemon's: Decision 22), `Agent.intent_id`,
  `Agent.sandbox`, `FakeChat::sent_modes`.
- Produces:
  ```rust
  /// The program's listed modes in `TurnMode::ALL`'s order; `[Agent]` with no status, no entry or an empty list;
  /// Agent only for an agent in a Strands Box.
  pub fn offered_modes(agent: &Agent, programs: Option<&ProgramsStatus>) -> Vec<TurnMode>;
  /// `last_used` when offered; else Ask for an agent with no intent, Agent for one with an intent, when offered;
  /// else Agent.
  pub fn opening_mode(agent: &Agent, last_used: Option<TurnMode>, offered: &[TurnMode]) -> TurnMode;
  pub fn mode_label(mode: TurnMode) -> &'static str;    // "Ask", "Plan", "Agent"
  pub fn mode_meaning(mode: TurnMode) -> &'static str;  // the Texts table's second lines
  impl Transcript {
      /// The mode of the last stored message of the person's (`None` read as Agent); `None` when there is none.
      pub fn last_user_mode(&self) -> Option<TurnMode>;
      /// The stored mode of message `seq`.
      pub fn mode_of(&self, seq: u64) -> Option<TurnMode>;
  }
  impl ChatsState {
      pub fn set_mode(&mut self, agent: AgentId, mode: TurnMode, cx: &mut Context<Self>);
      /// The chosen mode when it is offered, else `opening_mode` over the chat's transcript.
      pub fn mode(&self, agent: &Agent, offered: &[TurnMode]) -> TurnMode;
      /// As `send`, with `mode`; `send` is this with Agent.
      pub fn send_as(&mut self, agent: AgentId, text: String, mode: TurnMode, cx: &mut Context<Self>) -> bool;
  }
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `the_offered_modes_follow_the_program_and_the_sandbox` (chat_vm). With a status whose Claude Code entry lists the
    three:
    - a Claude Code agent gets `[Ask, Plan, Agent]`;
    - an agy agent gets `[Agent]`;
    - no status gives `[Agent]`;
    - a Claude Code entry with `modes` empty (an older daemon) gives `[Agent]`;
    - a Claude Code agent in a Strands Box gets `[Agent]`, and one in Docker Sandboxes the three.
  - `the_opening_mode_is_the_last_used_else_ask_for_new_agent_else_agent_for_an_intent` (chat_vm):
    - last used `Some(Plan)` gives Plan;
    - none, with no intent, gives Ask;
    - none, with an intent, gives Agent;
    - `Some(Plan)` with `[Agent]` offered gives Agent;
    - none, no intent, `[Agent]` offered gives Agent.
  - `the_last_user_mode_reads_the_person_s_last_stored_message` (chat_vm):
    - user 1 `Plan`, assistant 2, user 3 with `mode: None` gives `Some(Agent)`, and `mode_of(1) == Some(Plan)`;
    - a transcript of replies only gives `None`.
  - `the_mode_sent_is_the_one_the_composer_shows` (chats_state):
    - with the first read paused, `mode(earth, all)` is Ask;
    - the read answers with a user message in Plan, and `mode` is Plan;
    - `send_as(.., mode(..), ..)` gives `sent_modes() == [Plan]`.
  - `a_choice_is_never_replaced_by_the_opening_mode` (chats_state):
    - `set_mode(Agent)` before the first read answers, and the read brings a Plan message: `mode` is still Agent;
    - a choice not offered (Plan, with `[Agent]`) gives the opening.
  - `a_choice_outlives_the_tab` (chats_state): `set_mode(Plan)`, then the tab closed and opened again: `mode` is
    Plan.
  - `a_closed_agent_s_choice_is_dropped` (chats_state): `set_mode(Plan)`, then the agent leaves the agents domain
    and comes back with the same id: `mode` is the opening one.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** `send_as` passes the mode to `ChatCommands::chat`; nothing else of `send` changes.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the chat keeps the person's mode`.

### Task 15: "Go ahead" (built after Task 7, before Task 8)

**Files:**
- Modify: `crates/app/src/chat_vm.rs` (`GO_AHEAD_TEXT`)
- Modify: `crates/app/src/shell_state/chats.rs` (`go_ahead`)
- Test: `crates/app/tests/chats_state.rs`

**Interfaces:**
- Consumes: Task 7's `send_as` and `set_mode`.
- Produces:
  ```rust
  pub const GO_AHEAD_TEXT: &str = "Go ahead with the plan.";
  impl ChatsState {
      /// Sets Agent and sends `GO_AHEAD_TEXT` as Agent; the box's text is left as it is.
      pub fn go_ahead(&mut self, agent: AgentId, cx: &mut Context<Self>) -> bool;
  }
  ```
- `go_ahead` does nothing with the pin. The plan card, its button, which card shows it, and the pin are the cards'
  app plan's, which calls `go_ahead`. In this plan, only its test calls it.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing test** `go_ahead_sends_its_sentence_as_agent` (chats_state). With the chosen mode
  Plan and a draft in the box, `go_ahead(earth)` gives:
  - `true`;
  - `sent() == [(earth, GO_AHEAD_TEXT)]` and `sent_modes() == [Agent]`;
  - `mode(..) == Agent`;
  - the draft still in the box.
  While a send of the chat is busy, it gives `false` and sends nothing.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.**

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): go ahead with a plan`.

### Task 8: The mode dropdown and the mark

**Files:**
- Modify: `crates/app/src/views/chat/composer.rs` (`card` takes a `BottomRow`; the mode dropdown goes before the
  program's label)
- Modify: `crates/app/src/views/chat/mod.rs`:
  - `COMPOSER_MODE_ID` and `mode_mark_id`;
  - the view computes `offered_modes` from `services.intents`, and sends with `send_as(.., chats.mode(..), ..)`.
- Modify: `crates/app/src/views/chat/transcript.rs` (`mine` draws the mark under an Ask or Plan message)
- Modify: `crates/app/tests/common/programs.rs`: a helper that gives a `ProgramsStatus` with a Claude Code entry and
  its `modes` (and an agy entry with `[Agent]`). The tests hand it to the shell with `Action::ProgramsLoaded`.
  `programs_status` and `FakePrograms::queue` stay as they are.
- Test: `crates/app/tests/chat_composer.rs`, `crates/app/tests/chat_ui.rs`

**Interfaces:**
- Consumes: Task 7.
- Produces:
  ```rust
  pub const COMPOSER_MODE_ID: &str = "chat-composer-mode";
  pub fn mode_mark_id(seq: u64) -> ElementId;            // ("chat-mode-mark", seq)
  pub(super) struct BottomRow { pub program: &'static str, pub mode: TurnMode, pub modes: Vec<TurnMode> }
  pub fn programs_with_modes() -> ProgramsStatus;        // crates/app/tests/common/programs.rs
  ```
- **The dropdown:** `overlay::dropdown_menu(Button::new(COMPOSER_MODE_ID).label(mode_label(mode)).dropdown_caret(true),
  …)`.
  - It has one two-line item per offered mode: `mode_label`, then `mode_meaning` in the muted foreground.
  - The current item is `.checked(true)`, and each item's `aria_label` is its label.
  - The dropdown is disabled when one mode is offered.
  - A choice calls `ChatsState::set_mode`.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests.** The chat's tests hand `programs_with_modes()` over with
  `Action::ProgramsLoaded`.
  - `the_mode_dropdown_opens_on_ask_and_sends_the_chosen_mode` (chat_composer). Earth was made with New agent, and
    its transcript is empty:
    - `label_of(COMPOSER_MODE_ID) == "Ask"`;
    - `steps::click(COMPOSER_MODE_ID)` shows the three items with their meanings;
    - after `page::choose_in_menu(.., "Plan")`, the label is `Plan`;
    - Enter sends, and `sent_modes() == [Plan]`.
  - `an_intent_s_agent_opens_on_agent`: an agent with an `intent_id` shows the label `Agent`.
  - `an_agy_agent_s_mode_is_agent_and_cannot_change`: the label is `Agent`, and `disabled(COMPOSER_MODE_ID)`.
  - `a_strands_box_agent_offers_agent_only`: the same for a Claude Code agent in a Strands Box.
  - `the_person_s_ask_and_plan_messages_are_marked` (chat_ui). With user 1 Ask, user 3 Agent and user 5 Plan:
    - `label_of(mode_mark_id(1)) == "Ask"`;
    - `mode_mark_id(5)` reads `Plan`;
    - `mode_mark_id(3)` does not exist.
  - `a_refused_mode_says_the_daemon_s_sentence`: after `refuse` with a 409 `mode_unavailable` whose message is
    `MODE_UNAVAILABLE`, `label_of(CHAT_NOTICE_LINE_ID)` is that sentence, and the box gets the text back, as any
    refusal does.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.**

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the composer's mode dropdown`.

## After Task 8: the end of part 1

- [ ] The take-main, if `main` moved.
- [ ] Recording (b) is in, or the owner waived it (Rulings, item 2). Any line a recording changed is in Task 4's
  constants.
- [ ] The coordinator's review of the whole part, the advisor, and the merge into `main` (`--no-ff`) when the owner's
  goal authorises it.
- [ ] **What merges is the commit that ends part 1,** not the branch's head: Task 8's commit, or a take-main merge
  made on it before any part 2 commit. Part 2 is built on the branch meanwhile, and merges after part 1.

---

# Part 2: Model and thinking

### Task 9: Each agent provider lists its models and effort words

**Files:**
- Modify: `crates/plugin-protocol/src/manifest.rs`:
  - `AgentRole.models: Vec<ModelDecl>` and `AgentRole.efforts: Option<Vec<String>>`;
  - `ManifestError::AgentModels` and `AgentEfforts`;
  - `check_agent_role`, and the known keys.
- Modify: `crates/core/src/program.rs`: `ModelOption`; `ProgramStatus.models` and `ProgramStatus.efforts`; its
  `Debug`, which gives the count of models and the effort words only.
- Modify: `crates/core/src/lib.rs` (`PROTOCOL` main's next at its merge (decision 318), and its history line)
- Modify: `crates/server/src/plugins/embedded/claude-code.toml` (models and efforts), and `agy.toml` (its models,
  and `default_model = "gemini-4-carbon-medium"`)
- Modify: `crates/server/src/plugins/agents.rs`, and `crates/server/src/programs.rs` (`program_status` fills both;
  `ProgramService::efforts_of`)
- Modify: `crates/server/tests/agent_providers.rs:1102`, which pins agy's `default_model` and follows to the new one.
  The other mentions of `gemini-3.8-flash-medium` are examples of a model name and stay:
  - `crates/plugin-protocol/tests/manifest.rs:1903`;
  - `crates/server/tests/api.rs:2467-2475`;
  - `crates/core/src/intent.rs:1117-1122`;
  - `crates/core/src/agent.rs:871`.
- Modify: each `ProgramStatus` literal; regenerate the wire files.
- Modify, the guides:
  - `docs/plugins.md`:
    - the `claude-code.toml` listing shows `efforts` and one `[[provides.agent.models]]`;
    - the sentence after the adapters' table (about :4356) names agy's new default model and says that agy lists
      its models and no efforts;
    - `[provides.agent]`'s refusals gain `AgentModels`' and `AgentEfforts`' sentences, and the note for an effort
      word this build does not know.
  - `docs/agent-programs.md`:
    - agy's default model (about :83);
    - the `GET /v1/programs` body (about :103-125) shows `models` and `efforts`.
- Test: `crates/plugin-protocol/tests/manifest.rs`, `crates/server/tests/programs.rs`,
  `crates/server/tests/agent_providers.rs`

**Interfaces:**
- Produces:
  ```rust
  // plugin-protocol: [[provides.agent.models]]
  pub struct ModelDecl { pub id: String, pub label: String, #[serde(default)] pub note: Option<String> }
  ManifestError::AgentModels   // "an agent provider's models must be at most 32, each a model name with a label of 1 to 60 characters and a note of at most 30, each named once"
  ManifestError::AgentEfforts  // "an agent provider's efforts must name each of low, medium, high, xhigh and max at most once"
  // core
  pub struct ModelOption { pub id: String, pub label: String, #[serde(default)] pub note: Option<String> }
  // ProgramStatus gains:
  #[serde(default)] pub models: Vec<ModelOption>,
  #[serde(default)] pub efforts: Vec<Effort>,
  impl ProgramService { pub fn efforts_of(&self, program: AgentProgram) -> Vec<Effort>; }
  ```
- A label or note is plain text, with no control character. An effort word this build does not know is noted and
  skipped.
- The history line, its number main's next at its merge (decision 318): "N: a program's models and thinking levels
  in its status; an agent's model and effort; `PATCH /v1/agents/{id}`".

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `an_agent_provider_lists_its_models_and_efforts`:
    - `AGENT` with two `[[provides.agent.models]]` and `efforts = ["low", "high"]` gives both, in order;
    - without either key, both lists are empty.
  - `a_model_list_or_effort_list_out_of_bounds_is_refused`:
    - each of these gives `AgentModels`: an id that is not a model name, an id twice, an empty label, a label of 61
      characters, a note of 31, 33 models;
    - an effort named twice gives `AgentEfforts`;
    - the limits themselves pass.
  - `each_program_s_status_lists_its_models_and_efforts` (programs.rs):
    - Claude Code's ids are `["opus", "sonnet", "haiku", "opus[1m]", "sonnet[1m]"]`, with the notes of Decision 19,
      and its efforts are the five;
    - agy's list holds `gemini-4-carbon-medium` and no `gemini-3.8-flash-*`, and its efforts are empty;
    - Codex's lists are both empty.
  - In `agent_providers.rs`, agy's `default_model` is `Some("gemini-4-carbon-medium")`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** Raise `PROTOCOL`, update the guides, then run `cargo run -q -p contractgen -- generate`.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): each agent provider lists its models and thinking
  levels` with the generated files.

### Task 10: An agent's own model and thinking, on the wire

**Files.** By Decision 20, the files depend on where D7 is when part 2 starts.
- **D7 in `main`:**
  - no migration and no new store function;
  - `crates/server/src/store/agents.rs`: the agent's reads (`agent_from_row` and the lists) read D7's `model` and
    `effort` into `Agent`, by D7's rule (an effort word this build does not know reads as none).
- **D7 not in `main`:**
  - Create the migration numbered main's next at its merge (decision 318),
    `crates/server/migrations/NNNN_agent_turn_settings.sql`. It holds D7's
    comment and its two lines exactly: `ALTER TABLE agents ADD COLUMN model TEXT;` and
    `ALTER TABLE agents ADD COLUMN effort TEXT;`.
  - Add to `crates/server/src/store/agents.rs` D7's `AgentTurnSettings`, `Store::set_agent_turn_settings` and
    `Store::agent_turn_settings`, exactly as `feat/prompt-operations@006424b1:crates/server/src/store/agents.rs:72-123`
    has them, with D7's store test of them.
  - The agent's reads as above.
  - Whichever branch merges second deletes its duplicate at its take-main.
- Modify: `crates/core/src/agent.rs` (`Agent.model` and `Agent.effort`, last, `#[serde(default)]`)
- Modify: `tools/contractgen/src/lib.rs` (the `Agent` interface, and the test
  `the_wire_ts_names_every_isolation_and_the_agent_s_later_members`); regenerate the wire files
- Modify (each `Agent` literal gains `model: None, effort: None`): `grep -rnE "(^|[^A-Za-z_])Agent \{" crates tools`
  (about 90 lines in about 50 files; a few name other types)
- Test: the store's agent tests, and `crates/server/src/store/mod.rs` (a migration test only with a migration)

**Interfaces:**
- Consumes, from D7 (or this task's copy of them):
  ```rust
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct AgentTurnSettings { pub model: Option<String>, pub effort: Option<Effort> }
  impl Store {
      pub async fn set_agent_turn_settings(&self, id: AgentId, settings: &AgentTurnSettings) -> Result<(), StoreError>;
      pub async fn agent_turn_settings(&self, id: AgentId) -> Result<AgentTurnSettings, StoreError>;
  }
  ```
- Produces:
  ```rust
  // Agent gains:
  #[serde(default)] pub model: Option<String>,
  #[serde(default)] pub effort: Option<Effort>,
  ```
- TypeScript: `Agent` ends `  sandbox?: AgentSandbox | null;\n  model?: string | null;\n  effort?: "low" | "medium" |
  "high" | "xhigh" | "max" | null;\n}`.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `an_agent_reads_with_its_own_model_and_effort`:
    - after `set_agent_turn_settings(a, &AgentTurnSettings { model: Some("sonnet".into()), effort: Some(High) })`,
      `get_agent` and the list give both on `Agent`;
    - the default settings clear both.
  - `an_effort_word_this_build_does_not_know_reads_as_none`: after `UPDATE agents SET effort = 'ultra'`, the agent
    reads with `effort == None` and every other field as stored.
  - Only with a migration: `a_database_from_before_NNNN_gains_the_columns_and_loses_nothing`, with the filter
    `x.version < NNNN`, NNNN the migration's number, main's next at its merge (decision 318).
  - The contractgen test's `Agent` string, as above.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement,** then `cargo run -q -p contractgen -- generate`.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): an agent's own model and thinking are on the wire`.

### Task 11: `PATCH /v1/agents/{id}`, and a turn that uses the agent's choice

**Files:**
- Modify: `crates/core/src/agent.rs` (`AgentPatch`, `EFFORT_UNSUPPORTED`)
- Modify: `crates/server/src/api/mod.rs` (`/v1/agents/{id}`: `get(get_agent).patch(patch_agent)`), and
  `crates/server/src/api/repos_agents.rs` (`patch_agent`)
- Modify: `crates/server/src/service/agents.rs` (`update_agent`)
- Modify: `crates/server/src/service/error.rs` (`InvalidModel`, 400 `invalid_model`; `EffortUnsupported`, 400
  `effort_unsupported`)
- Modify: `crates/server/src/service/turn.rs` (`drive_turn`, in D7's form, only if D7's Task 7 is not in `main`)
- Modify: `tools/contractgen/src/lib.rs` (`collect_schemas` gains `AgentPatch`); regenerate the wire files
- Modify, the guide: `docs/agent-programs.md`:
  - near "Per program and per runtime" (about :81-84): an agent may have its own model and effort, which its turns
    use over the runtime's, and `null` returns it to the runtime's;
  - `PATCH /v1/agents/{id}`, its body and its three refusals.
- Test: `crates/server/src/service/tests.rs`, `crates/server/tests/api.rs`, `crates/server/tests/turn_modes.rs`

**Interfaces:**
- Consumes: Task 10.
- Produces:
  ```rust
  #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
  pub struct AgentPatch {
      #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
      pub model: Option<Option<String>>,     // absent: keep; null: the runtime's; a value: set
      #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
      pub effort: Option<Option<Effort>>,
  }
  /// `Some` of whatever the key holds, `null` included.
  fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error>;
  pub const EFFORT_UNSUPPORTED: &str = "This agent's program has no thinking levels.";
  impl AgentService { pub async fn update_agent(&self, id: AgentId, patch: AgentPatch) -> Result<Agent, ServiceError>; }
  ```
- **`update_agent`** refuses, in this order:
  - no such agent: 404 `agent_not_found`;
  - a closed agent: 409 `agent_closed`;
  - a model that is not a model name (`is_model_name`): 400 `invalid_model`;
  - an effort when `efforts_of(program)` is empty: 400 `effort_unsupported` (with no programs service, every
    effort passes).
  Then it writes `set_agent_turn_settings(id, &AgentTurnSettings { .. })`, made from the stored agent's values and
  the patch. It reads the agent back and publishes `EventKind::AgentUpdated`. A running turn is not refused: the
  next turn uses the choice.
- **`drive_turn`, in D7's form:** `let own = store.agent_turn_settings(id)`, then
  `model: read_model(own.model.or_else(|| settings.model.clone()), "a turn", …)` and
  `effort: own.effort.or(settings.effort)`. With D7's Task 7 in `main`, this task writes nothing there, and its test
  pins D7's code.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `a_patch_keeps_what_it_leaves_out_and_null_returns_to_the_runtime_s` (service tests). The runtime's defaults are
    `opus` and `High`.
    - `{model: Some(Some("sonnet"))}`: the agent has `sonnet`, and the next request's model is `sonnet` and its
      effort `High`;
    - `{effort: Some(Some(Low))}` keeps `sonnet`;
    - `{model: Some(None)}`: the next request's model is `opus`;
    - `AgentPatch::default()` changes nothing.
  - `a_patch_is_said_with_agent_updated` (service tests): one `agent_updated` event, with the new agent.
  - `a_bad_model_or_a_closed_agent_is_refused_and_nothing_changes`:
    - `"-x"` gives `(400, "invalid_model")`;
    - a closed agent gives `(409, "agent_closed")`;
    - the stored agent is unchanged.
  - `an_effort_for_a_program_without_levels_is_refused` (turn_modes.rs, the agy agent stored directly):
    `{effort: High}` gives `(400, "effort_unsupported")` and the sentence `EFFORT_UNSUPPORTED`.
  - `the_patch_route_reads_absent_and_null_apart` (api.rs):
    - `PATCH` with `{}` keeps both;
    - `{"model":null}` clears the model;
    - `{"model":"haiku","effort":"max"}` sets both;
    - the answer is the agent.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** Update the guide, then run `cargo run -q -p contractgen -- generate`. No log line holds
  the model's value.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): an agent's model and thinking are set by PATCH`.

### Task 12: The client and the link set the choice

**Files:**
- Modify: `crates/client/src/api/agents.rs` (`Client::patch_agent`)
- Modify: `crates/app/src/link/chat.rs` (`ChatCommands::choose`), and `crates/app/tests/common/chat.rs`: `FakeChat`
  records the choice and answers with the agent changed, or refuses as `refuse_choice` says.
- Test: `crates/client/tests/e2e.rs`, `crates/app/tests/chat_link.rs`

**Interfaces:**
- Produces:
  ```rust
  impl Client { pub async fn patch_agent(&self, id: AgentId, patch: &AgentPatch) -> Result<Agent, ClientError>; }
  trait ChatCommands {
      fn choose(&self, agent: AgentId, patch: AgentPatch) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
  }
  impl FakeChat {
      pub fn chosen(&self) -> Vec<(AgentId, AgentPatch)>;
      pub fn refuse_choice(&self, error: LinkError);
  }
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `a_patch_sets_the_agent_s_model` (client e2e): `patch_agent(id, {model: "sonnet"})` answers the agent with
    `model == Some("sonnet")`, and the next chat's args file holds `--model` `sonnet`.
  - `the_link_s_choose_answers_the_agent` (`chat_link.rs`): the same through `ChatCommands::choose`. A bad model's
    refusal is a `LinkError` whose code is `invalid_model`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.**

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(client): set an agent's model and thinking`.

### Task 13: The model and thinking dropdowns, and the header that follows

**Files:**
- Modify: `crates/app/src/chat_vm.rs` (`Menu`, `model_menu`, `effort_menu`, `effort_label`; `header_detail` prefers
  the agent's own)
- Modify: `crates/app/src/shell_state/chats.rs` (`choose`)
- Modify: `crates/app/src/model.rs` (`Action::AgentAnswered(Agent)`, handled in the compat reducer as
  `EventKind::AgentUpdated` is, about :554)
- Modify: `crates/app/src/shell_state/domains.rs` (shared with D7):
  - `WorkspaceAgentsState`'s `EventKind::AgentUpdated` arm (about :1286) becomes one function, which
    `Action::AgentAnswered` calls too;
  - `ShellDispatcher` routes `AgentAnswered` to the agents domain, as its lists (about :2636 and :2738) route the
    agents' events.
- Modify: `crates/app/src/views/chat/composer.rs` (`BottomRow` gains `model` and `effort`; the row's order is mode,
  program, model, thinking, send), and `crates/app/src/views/chat/mod.rs` (`COMPOSER_MODEL_ID`,
  `COMPOSER_EFFORT_ID`; it calls `choose` with an `answered` that runs
  `ShellDispatcher::dispatch(&services, Action::AgentAnswered(agent), cx)`, as `monitor_sheet.rs:292` dispatches an
  answer)
- Test: `crates/app/tests/chat_vm.rs`, `crates/app/tests/chat_composer.rs`, `crates/app/tests/chat_ui.rs`

**Interfaces:**
- Consumes: Tasks 9 to 12; `AgentDefaults` (`IntentsState::agent_defaults`).
- Produces:
  ```rust
  pub struct Menu<T> {
      pub shown: String,                       // the button's text: the chosen item's
      pub items: Vec<(Option<T>, String)>,     // `None` is "Default (…)", first
      pub chosen: Option<T>,
  }
  /// "Default (…)" then the program's list; a stored model outside the list is added after it, as its id.
  pub fn model_menu(agent: &Agent, status: Option<&ProgramStatus>, defaults: Option<&AgentDefaults>) -> Option<Menu<String>>;
  /// `None` (hidden) when the program lists no effort words.
  pub fn effort_menu(agent: &Agent, status: Option<&ProgramStatus>, defaults: Option<&AgentDefaults>) -> Option<Menu<Effort>>;
  pub fn effort_label(effort: Effort) -> &'static str;  // "Low", "Medium", "High", "Extra high", "Max"
  pub fn header_detail(agent: &Agent, defaults: Option<&AgentDefaults>) -> String;   // agent's own first
  impl ChatsState {
      /// Sends the patch and gives the answered agent to `answered`, so the row follows even when the event is
      /// late; a refusal is said as the chat's notice (`ChatNotice::Daemon`).
      pub fn choose(&mut self, agent: AgentId, patch: AgentPatch,
          answered: impl FnOnce(Agent, &mut App) + 'static, cx: &mut Context<Self>);
  }
  // model.rs: an agent the daemon answered with, applied as an `agent_updated` event's agent is (no seq).
  Action::AgentAnswered(Agent)
  // domains.rs, extracted from the `EventKind::AgentUpdated` arm:
  fn agent_updated(&mut self, agent: Agent, effects: &mut Vec<Effect>) -> bool;   // WorkspaceAgentsState; changed
  pub const COMPOSER_MODEL_ID: &str = "chat-composer-model";
  pub const COMPOSER_EFFORT_ID: &str = "chat-composer-effort";
  ```
- `model_menu` is `None` (hidden) when the program lists no model and the agent stores none.
- The first item is `Default ({label})` when the runtime's model is in the list, `Default ({id})` when it is not, and
  `Default` when the runtime names none.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `the_model_menu_starts_with_the_runtime_s_default` (chat_vm):
    - with defaults `opus`, the items are `["Default (Claude Opus)", "Claude Opus", "Claude Sonnet", "Claude Haiku",
      "Claude Opus · 1M context", "Claude Sonnet · 1M context"]`, and `shown == "Default (Claude Opus)"`;
    - with defaults `claude-opus-5-5`, the first is `Default (claude-opus-5-5)`;
    - with no runtime model, the first is `Default`.
  - `a_stored_model_outside_the_list_shows_as_itself` (chat_vm): with `agent.model == Some("claude-opus-5-5")`,
    `shown == "claude-opus-5-5"`, and it is the last item, chosen.
  - `the_thinking_menu_is_hidden_for_a_program_without_levels` (chat_vm):
    - agy gives `None`;
    - Claude Code with defaults `High` gives the first item `Default (High thinking)`, then the five;
    - with none in the defaults, the first item is `Default thinking`.
  - `the_header_follows_the_agent_s_own_choice` (chat_vm): with defaults `opus`/`High` and the agent `sonnet`/none,
    the detail is `"Claude Code · sonnet · thinking high"`.
  - `choosing_a_model_sends_the_patch_and_the_row_follows_the_answer` (chat_composer). After
    `steps::click(COMPOSER_MODEL_ID)` and `page::choose_in_menu(.., "Claude Sonnet")`:
    - `chosen() == [(earth, {model: Some(Some("sonnet"))})]`;
    - once the fake's answer comes, with no event, `label_of(COMPOSER_MODEL_ID) == "Claude Sonnet"` and
      `label_of(CHAT_DETAIL_ID)` holds `sonnet`;
    - choosing "Default (Claude Opus)" sends `{model: Some(None)}`.
  - `a_late_agent_updated_keeps_the_row_in_step` (chat_ui): an `EventKind::AgentUpdated` with `model:
    Some("haiku")`, brought by the test's `event` and `act`, as `set_state` brings one, makes the label
    `Claude Haiku`.
  - `an_agy_agent_has_no_thinking_dropdown` (chat_composer): `COMPOSER_EFFORT_ID` does not exist.
  - `a_refused_choice_says_the_daemon_s_sentence` (chat_composer): after `refuse_choice` with `INVALID_MODEL`, the
    notice line shows it, and the row keeps the agent's stored choice.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.**

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the composer's model and thinking dropdowns`.

## After Task 13: the end of part 2

- [ ] The take-main, if `main` moved. Check `PROTOCOL` (main's next at its merge, decision 318), the migration if
  any, and D7's duplicate (Decision 20).
- [ ] After part 1's merge: the coordinator's review, the advisor, and the merge into `main` (`--no-ff`) when the
  owner's goal authorises it.

---

# Last: the mode in the cards' turn (gated)

**The gate:** the cards' plan 1 (`feat/chat-cards`, both its parts, Tasks 1 to 17) is in `main`, and this branch has
taken `main` (the take-main above). Until then Task 14 is not started. It is built after the part being built when
the gate opens, never in the middle of a part.

### Task 14: The cards' turn knows its mode

**Files:**
- Modify: `crates/server/src/harness/claude_cards.rs`:
  - `TurnFacts` gains `mode`;
  - the plan rule also takes a turn whose `facts.mode` is Plan, so a stream without an init line still makes its
    plan file a `plan` part.
- Modify: `crates/server/src/harness/claude.rs`:
  - `mode` is set from `TurnRequest.mode` in all three `ClaudeLines::new` calls. The cards give the container's and
    the sandbox's readers `TurnFacts::default()` and set only the host's `config_dir`; `mode` is set in all three.
  - The cards' `turn_options` takes the mode: the to-do switch for Agent and Plan turns only.
- Modify: `crates/server/src/service/turn.rs`: the key-source notice (Task 5) is written as a cards `notice` part
  row, as the cards' Task 10 writes a sandbox's sentence: the cards' `Notice { title: KEY_SOURCE_NOTICE, severity:
  NoticeSeverity::Warning, meta: NoticeMeta { source: "sign_in", more: false } }` (`crates/core/src/parts.rs` on
  `feat/chat-cards`; `sign_in` is a new source word beside `sandbox`). It is no longer an assistant message.
- Test: the cards' tests of the plan rule and of `turn_options`; `crates/server/src/service/tests.rs`

**Interfaces:**
- Consumes: the cards' `TurnFacts { config_dir }`, `turn_options`, `TurnOptions { thinking_display, todo_tools }`,
  `Part::Notice`; Task 4's `TurnRequest.mode`; Task 5's notice.
- Produces:
  ```rust
  pub struct TurnFacts { /* the cards' */ pub mode: TurnMode }
  fn turn_options(&self, place: &TurnPlace, mode: TurnMode) -> TurnOptions;   // todo_tools false for Ask
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests:**
  - `a_plan_turn_s_file_is_its_plan_without_an_init_line`. A stream with no init line and the facts' mode Plan:
    - a `Write` into `<config>/plans/x.md` gives one `plan` part;
    - so does a `Write` into the agent's own folder (`<agent folder>/plans-here/x.md`, M5's shape);
    - the same stream with the facts' mode Agent gives none.
  - `every_place_s_reader_knows_the_mode`: the host's, the container's and the sandbox's `ClaudeLines` have
    `facts.mode == Plan` for a Plan request.
  - `an_ask_turn_gets_no_to_do_switch`:
    - `turn_options(&TurnPlace::Host, Ask).todo_tools == false`;
    - Agent and Plan keep what the cards' tests pin;
    - the host command of an Ask turn has no `CLAUDE_CODE_ENABLE_TODO_TOOLS`.
  - `the_key_source_notice_is_a_notice_part` (service tests): Task 5's case stores one `tool` row whose `kind` is
    `notice`, and no assistant message of it.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.**

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(server): the cards' turn knows its mode`.
