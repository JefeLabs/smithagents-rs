# Agent Tabs Open on a Click and on New Agent, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-10: DONE, merged into `main`** (Task 1 at `5d12f809`; full check clean: 6829 passed, 0 failed; review approved).
>
> **Written 2026-12-10.** The owner's report on the `next8` app: "On creating new agent, tab should be created; on clicking on another agent, tab should become active." Written against `main` at `545f90dc`. **Branch and merge:** `fix/agent-tabs`, in the worktree `.worktrees/agent-tabs`, cut from `main` at `545f90dc`; it merges alone, before sandboxes plan 4's Task 7 (which edits New agent and this pane's tests). No `PROTOCOL` change, no migration, nothing on the wire.

**Goal:** A pointer click on an agent in the Agents pane opens its tab, or makes its open tab the active one; New agent opens the created agent's tab.

**Architecture:** The shell model already has both actions: `Action::SelectAgent(id)` selects only, and `Action::OpenTab(id)` selects, opens the tab when it is not open (`Effect::OpenCenterTab`) or focuses it when it is (`Effect::FocusCenterTab`), and makes it the active tab (`crates/app/src/model.rs`, `apply`). Today a pointer click dispatches `SelectAgent` and only a double-click or Enter dispatches `OpenTab` (`crates/app/src/views/agents/mod.rs`, `on_item_click`); New agent dispatches `SelectAgent` once the model has the created agent (`crates/app/src/views/agents/new_agent.rs`, `select_awaited`). Both change to `OpenTab`. The model is unchanged.

**Tech Stack:** Rust, GPUI (`gpui-kit`), the app's `TestAppContext` tests.

## Global Constraints

- Only `crates/app` changes (and a guide sentence if one states the old rule). No change to `model.rs`'s `apply`, to the wire, or to the daemon.
- Keyboard behaviour stays: on the focused row or marker, Space selects only, Enter opens, Up and Down move the selection only.
- A double-click opens or focuses the tab, as a click does (its second click changes nothing more).
- New agent keeps its guard: when the person selected another agent after the create started, the created agent's tab is not opened and the selection stays.
- The center tab host in the desktop build draws nothing (`PlaceholderHost`); tests read the shell model's tabs and active tab, never a drawn page. Tests never launch the app, capture the screen, or run a real program.
- Comments and guides name no plan, task, branch, decision or review item.

## Review Focus

- Every test that pinned "a click only selects" is rewritten, not deleted; the keyboard tests still pass unchanged.
- The row and the collapsed marker share `on_item_click`, so both change; a test covers each.
- `select_awaited`'s guard is kept and tested both ways.

## Decisions made while planning

1. **A click opens the tab, not only activates an open one.** *Why:* the owner's two sentences together: a new agent gets a tab, and clicking an agent shows its tab; an agent whose tab was closed would otherwise need a double-click, a rule nothing on screen tells. *Cost:* a click on an agent opens a tab every time; closing it is one click on its ×.

### Task 1: A click and New agent open the agent's tab

**Files:**
- Modify: `crates/app/src/views/agents/mod.rs` (`on_item_click`; the module doc's sentence "In both modes a click selects and a double-click opens the agent's chat tab")
- Modify: `crates/app/src/views/agents/new_agent.rs` (`select_awaited`: dispatch `Action::OpenTab(awaited.id)`; rename to `open_awaited` with its callers, and its doc)
- Test: `crates/app/tests/agents_pane.rs` (and any other app test that pins the old rule: grep `crates/app/tests` for `a click only selects`, `double_click(agent_row_id`, `double_click(agent_marker_id`, and for the created agent's selection)
- Modify, if they state the old rule: `docs/*.md` (grep `double-click`, `opens its tab`, `selects the new agent`)

**Interfaces:**
- Consumes: `Action::{OpenTab, SelectAgent}`, `ShellModel::{tabs, active_tab, selected}`.
- Produces: no new public item.

- [x] **Step 1: Rewrite the failing tests first.**
  - `a_click_selects_a_row_and_a_double_click_opens_its_tab` becomes `a_click_opens_a_row_s_tab_and_a_click_on_another_makes_its_tab_active`: click Venus: selected Venus, tabs `[venus]`, active Venus; click Mercury: tabs `[venus, mercury]`, active Mercury; click Venus again: tabs unchanged `[venus, mercury]`, active Venus, selected Venus; then a double-click on Mercury: tabs unchanged, active Mercury.
  - `a_marker_selects_on_click_and_opens_on_double_click_or_enter` becomes `a_marker_opens_its_tab_on_click_or_enter`: the same as the row's for the collapsed marker, and Enter on a focused marker still opens.
  - The Space test (`"Space opens nothing"`) is unchanged and still passes.
  - New: `new_agent_opens_the_created_agent_s_tab`: one repository, New agent, the create answers, the model gains the agent: tabs `[created]`, active and selected the created agent.
  - New: `new_agent_leaves_the_tabs_when_another_agent_was_chosen_meanwhile`: the create is held, the person clicks Mercury (which now opens Mercury's tab), the create answers: tabs `[mercury]`, active and selected Mercury; no tab for the created agent.
  - Any other test the grep finds is changed to the new rule with a comment-free assertion.
  - Run them on the unchanged code: each new or rewritten test fails on its tab or active-tab assertion.

- [x] **Step 2: The code.** `on_item_click`: a pointer click (any `click_count`) dispatches `OpenTab(id)`; a keyboard click dispatches `OpenTab(id)` on Enter and `SelectAgent(id)` otherwise (Space). Keep the `tracing::debug!` line (agent id and whether it was the keyboard; nothing else). `select_awaited` → `open_awaited`: the same guard, then `OpenTab(awaited.id)`. Update both docs.

- [x] **Step 3: The checks.** `nice -n 10 cargo test -p smithagents-app --test agents_pane`, and each other app test file you changed; `cargo fmt --all --check`; clippy on `smithagents-app` as the rules give it.

- [x] **Step 4: Commit** `fix(app): a click on an agent, and New agent, open the agent's tab`.
