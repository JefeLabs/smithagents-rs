# The Agents List Shows What Each Agent Is Working On: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In the expanded agents list, each row shows its status dot before the name, and under the name the title
of the agent's intent, or the state's words when there is no title to show; hovering a row or a compact marker shows
a card with the intent's title and description and the agent's runtime, program, model, thinking and folder.

**Architecture:** The GPUI-free view model (`AgentRowVm`, built by `agent_rows_from` in
`crates/app/src/view_models.rs`) gains the cleaned intent title and a label that ends with it; the agents pane
(`crates/app/src/views/agents/mod.rs`) looks the title up in the intents domain and draws the row's two lines in
their new order, with the label as the row's hover text.

**Tech Stack:** Rust, GPUI through `gpui-kit = "=0.11.0"`; tests with `#[test]` and `#[gpui_kit::test]`.

**Spec:** `docs/superpowers/specs/2026-12-11-agent-row-intent-design.md` (this branch, `8c6774e6`).

## Status, numbers and neighbours

- Branch `feat/agent-row-intent`, worktree `.worktrees/agent-row-intent`, from `main` at `46dea59d`. No migration,
  no protocol change, no daemon change. `PROTOCOL` stays 17.
- Main's workspace clippy count is 2936; it stays 2936.
- Neighbours on this machine: `feat/chat-composer` and `feat/chat-cards` (other builders; neither touches the agents
  pane), `spike/tab-groups` (throwaway). A later tab-groups branch will add dragging to this list; nothing here
  prepares for it.

## Global Constraints

- The intent title is the person's own text: it is never logged, never put in a `{:?}` outside tests, and never
  printed by an assertion message except as an invented test value.
- No new sentence for a person: line 2 shows the title or today's state words (`state_label`: `idle`, `working`,
  `quiet`, `done`, `stopped unexpectedly`).
- The title is shown as one line through `one_line` (`crates/app/src/workspace_vm.rs`, the cleaning names get: lines
  and tabs joined by one space, a hidden character ending a line, blank lines left out); a title blank once cleaned
  is no title. No character limit is added; the label truncates to the row's width.
- The view model stays GPUI-free. No test launches the app, captures the screen, opens a native dialog or runs a
  real program; the pane's tests open the shell in a test window as `crates/app/tests/agents_pane.rs` does.
- The compact strip's markers keep their look; their hover shows the card (Task 3).
- The card's labels `Runtime`, `Program`, `Model`, `Thinking` and `Folder` are its only new texts. Its model and
  thinking come from the same function as the chat header's, so the two never disagree.

## Review Focus

1. **A very long title, or one without spaces,** stays on one line inside its row at the largest text size and
   never pushes the dot, the name or the marks out. Pinned in Task 2 (`text_scale.rs`).
2. **A title holding line breaks, tabs or hidden characters** (a right-to-left override, a zero-width space) is one
   clean line; nothing it holds reorders the row's text. Pinned in Task 1.
3. **The agents arrive before the intents** (or the intent is gone): line 2 shows the state's words, never a blank
   line, and the title appears once the intents load. Pinned in Task 2.
4. **A title edited in the Intents pane** shows in the row without reopening anything. Pinned in Task 2.
5. **The compact marker's hover** shows the same card, so the narrow list still tells what an agent works on.
   Pinned in Task 3.
6. **A description of thousands of characters, or one long line,** stays a card of at most 4 description lines that
   fits the window at the largest text size. Pinned in Task 3.
7. **The card never contradicts the chat header** on model or thinking. Pinned in Task 3.

---

### Task 1: The row's view model carries the intent's title

**Files:**
- Modify: `crates/app/src/view_models.rs` (`AgentRowVm`, `agent_rows`, `agent_rows_from`, `agent_label`)
- Modify: `crates/app/src/workspace_vm.rs` (`one_line` becomes `pub(crate)`; its doc unchanged)
- Modify: every caller of `agent_rows_from` (`grep -rn "agent_rows_from(" crates/app`)
- Test: `crates/app/tests/view_models.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct AgentRowVm {
      /* as today */
      /// The agent's intent's title as one clean line; `None` when the agent has no intent, the app does not
      /// have it, or its title is blank once cleaned. Line 2 shows it, else `state_label`.
      pub intent_title: Option<String>,
  }
  pub fn agent_rows_from<'a>(
      agents: impl IntoIterator<Item = &'a Agent>,
      selected: Option<AgentId>,
      tabs: &[AgentId],
      intent_title: impl Fn(IntentId) -> Option<String>,
  ) -> Vec<AgentRowVm>
  ```
  `agent_rows(model)` passes a lookup over `ShellModel`'s intents (`content.title`). `a11y_label` is
  `"<name>, <state>"`, then `", <mark>"` per mark, then `", <title>"` when `intent_title` is `Some`.

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/view_models.rs`, with the file's `agent("Mercury")`
  helper and an invented `IntentId`:
  - `a_row_s_second_line_is_its_intent_s_title`: an agent whose `intent_id` is `Some(id)`, a lookup giving
    `"Fix the login timeout"` for `id` → `intent_title == Some("Fix the login timeout")` and
    `a11y_label == format!("Mercury, {}, Fix the login timeout", row.state_label)`.
  - `a_row_without_an_intent_or_with_one_the_app_lacks_has_no_title`: `intent_id: None` → `None`; `Some(id)` with
    a lookup giving `None` → `None`; both labels are `format!("Mercury, {}", row.state_label)`.
  - `a_title_is_one_clean_line_and_a_blank_one_is_none`: `"Fix\nthe\tlogin"` → `"Fix the login"`;
    `"Fix\u{202E}it"` → `"Fix it"`; `"Fix\u{200B}it"` → `"Fix it"`; `"  \n\t "` → `None`.
  - `the_title_comes_after_the_marks_in_the_label`: a container agent with a title →
    `format!("Mercury, {}, Container, Fix it", row.state_label)`.
  - Update `agent_marks`' test (around line 1745) to pass `|_| None`.
- [ ] **Step 2: Run** `nice -n 10 cargo test -p smithagents-app --test view_models -- row` and see each new test
  fail on its assertion (add the field and parameter as stubs first so it compiles; quote the failing lines).
- [ ] **Step 3: Implement** the field, the parameter, the label and the cleaning (`one_line`, then `None` when
  empty).
- [ ] **Step 4: Run** the same command: all pass. Then `nice -n 10 cargo test -p smithagents-app --lib` and
  `--test view_models`: pass.
- [ ] **Step 5: Commit** `feat(app): an agent row carries its intent's title`.

### Task 2: The row draws the dot before the name and the title under it

**Files:**
- Modify: `crates/app/src/views/agents/mod.rs` (`expanded_row`, the `agent_rows_from` call in `render`, a new
  `pub const ROW_DETAIL_ID: &str = "detail";`, the module doc's row description)
- Test: `crates/app/tests/agents_pane.rs`, `crates/app/tests/text_scale.rs`

**Interfaces:**
- Consumes: `AgentRowVm.intent_title`, `agent_rows_from(.., intent_title)` (Task 1).
- Produces: `ROW_DETAIL_ID`, the element id of line 2.

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/agents_pane.rs` (agents from `agent_with`, intents
  from `common::intents::intent(slug, ..)` whose title is the slug as words, loaded with
  `Action::IntentsLoaded` in the model before the shell opens; the agent's `intent_id` set to the intent's id):
  - `the_status_dot_sits_left_of_the_name`: the dot's bounds end left of the name's text bounds, and the dot's
    vertical centre lies within the name's line.
  - `the_second_line_shows_the_intent_title_under_the_name`: an agent with intent `fix-zoom` → the row's texts are
    `["Mercury", "Fix zoom"]` in that order; `ROW_DETAIL_ID`'s left edge is at or right of the name's left edge
    and its top at or below the name's bottom.
  - `without_an_intent_the_second_line_shows_the_state_words`: an idle agent with no intent → `["Mars", "idle"]`.
  - `the_title_appears_when_the_intents_arrive_and_follows_an_edit`: the shell opens with the agent and no intents
    → `"working"` under the name; apply `IntentsLoaded` → `"Fix zoom"`; apply `IntentUpserted` with the title
    changed to `"Fix zoom again"` → that title, each after one frame.
  - In `text_scale.rs`'s `agent_rows_hold_their_two_lines_and_never_overlap_at_the_largest_text`, give one planet
    an intent whose title is 200 characters with no space; the two texts stay inside their row, and the assertion
    message says "name and second line".
- [ ] **Step 2: Run** `nice -n 10 cargo test -p smithagents-app --test agents_pane --test text_scale` and see the new
  tests fail on their assertions; quote the lines. Existing tests that read the dot's place may need their expected
  geometry updated: say which and why in the report.
- [ ] **Step 3: Implement.** Line 1: the status dot (`STATUS_DOT_ID`), the name, the marks. Line 2 (`ROW_DETAIL_ID`):
  `intent_title` or `state_label`, `text_xs`, muted, `truncate`, indented by the dot's width (`ROW_DOT`) plus line
  1's gap so it starts under the name. No hover text is added (Task 3's card is the hover). The `render`
  call passes `|id| intents.intent(id).map(|i| i.content.title.clone())` from `self.services.intents`.
- [ ] **Step 4: Run** the same command and `nice -n 10 cargo test -p smithagents-app`: pass. Clippy as the
  constraints say; the count stays 2936.
- [ ] **Step 5: Commit** `feat(app): the agents list shows what each agent is working on`.

### Task 3: Hovering an agent shows what it works on and how it runs

**Files:**
- Create: `crates/app/src/agent_card_vm.rs` (`AgentCardVm`, `agent_card`), declared in `crates/app/src/lib.rs`
- Modify: `crates/app/src/chat_vm.rs` (the header's program, model and thinking read becomes one shared function,
  `run_settings(agent, defaults) -> RunSettings { program: &'static str, model: Option<String>, effort: Option<&'static str> }`
  or similar; `header_detail` keeps its output and uses it)
- Modify: `crates/app/src/views/agents/mod.rs` (the card on the expanded row and on the compact marker, replacing the
  marker's text tooltip; `pub const AGENT_CARD_ID: &str = "agent-card";`)
- Test: `crates/app/tests/agent_card_vm.rs` (new), `crates/app/tests/agents_pane.rs`, `crates/app/tests/text_scale.rs`

**Interfaces:**
- Consumes: `AgentRowVm.intent_title`, `clean_line` (`workspace_vm.rs`; Task 1 called it `one_line`, renamed in Task 2's first commit); `intent_vm::body_text`; `chat_vm`'s shared read.
- Produces:
  ```rust
  pub struct AgentCardVm {
      /// The intent's title (cleaned as the row cleans it), else the agent's name.
      pub heading: String,
      /// The intent's description (`body_text`, cleaned to plain text), else the state's words.
      pub body: String,
      /// `(label, value)` in the order Runtime, Program, Model, Thinking, Folder; a row without a value is left out.
      pub details: Vec<(&'static str, String)>,
  }
  pub fn agent_card(agent: &Agent, intent: Option<&Intent>, runtime_name: &str,
      defaults: Option<&AgentDefaults>) -> AgentCardVm
  ```
  `Folder` is the isolation's word, then ` · <branch>` when the agent has a branch.

- [ ] **Step 1: Write the failing tests.**
  - `agent_card_vm.rs`: `a_card_with_an_intent_shows_its_title_and_description` (invented title and current
    behaviour; `heading`, `body`, then `details` labels exactly `["Runtime", "Program", "Model", "Thinking", "Folder"]`
    with invented defaults); `a_blank_current_behaviour_falls_back_to_the_seed_text`;
    `a_card_without_an_intent_shows_the_name_and_state`; `a_detail_without_a_value_is_left_out` (no model and no
    thinking set → labels `["Runtime", "Program", "Folder"]`); `the_card_and_the_header_agree` (for the same agent and
    defaults, the card's `Program`, `Model` and `Thinking` values are the parts of `header_detail`'s line).
  - `agents_pane.rs`: `hovering_a_row_shows_its_card` (no `AGENT_CARD_ID` before hovering; after, the card holds the
    intent's title and `Runtime`); `hovering_a_marker_shows_its_card` (compact; replaces the text expectations of
    `hovering_a_marker_shows_its_name_and_state`, which is renamed to say so).
  - `text_scale.rs`: `an_agent_card_holds_a_long_description_at_the_largest_text`: a 5000-character description and a
    200-character word stay inside the card, the body at most 4 lines tall, the card inside the window.
- [ ] **Step 2: Run** `nice -n 10 cargo test -p smithagents-app --test agent_card_vm --test agents_pane --test text_scale`
  and see each new test fail on its assertion (stubs first; quote the failing lines).
- [ ] **Step 3: Implement.** The card is the toolkit's tooltip with a custom view, shown after its usual delay and
  hidden on leave: heading (semibold, at most 2 lines then "…"), body (muted, at most 4 lines then "…"; links not
  clickable), a divider, then a two-column grid of the details. Its width is fixed (about 20 rem) so long values wrap
  or cut, never widen it. The runtime name is the one the runtime selector shows for the agent's runtime.
- [ ] **Step 4: Run** the same command and `nice -n 10 cargo test -p smithagents-app`: pass. Clippy as the
  constraints say; the count stays 2936.
- [ ] **Step 5: Commit** `feat(app): hovering an agent shows what it works on and how it runs`.
