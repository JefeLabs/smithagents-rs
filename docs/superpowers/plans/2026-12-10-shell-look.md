# The Shell's Look: Black Chrome, a Gray Center, No Borders, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-10.** The owner's words while testing the app: "i also prefer no borders with left right and bottom pans to be black and chat or center area to be the lighter dark gray"; "or near black"; "i want the app title bar to be black the activity rail black and the bottom status/version bar to be black". Written against `main` at `545f90dc`. **Branch and merge:** `fix/shell-look`, in the worktree `.worktrees/shell-look`, cut from `main` at `545f90dc`; it merges alone. No `PROTOCOL` change, no migration, nothing on the wire. **Merged into `main` on 2026-12-10** at
> `7a8c3d64`: the full check at `663171f5` passed all but one test (6832 passed), the theme test that still pinned
> the old dark background; `7a8c3d64` pins the new one, and themegen's tests, clippy and fmt pass on it.

**Goal:** In the dark theme, the title bar, the tab strip, the left pane, the right pane (and everything painted in it: tools, intents, alerts, the record pane), the activity rail and the bottom status bar are near black; the center (the agent's tab) is a lighter dark gray; no line is drawn between any two of these regions, in either theme.

**Architecture:** Every shell region paints from one token through `region_tokens` (`crates/app/src/theme_adapter.rs`): the center from `center-pane`, the left and right panes from `card`, the title bar, rail, tab strip and status bar from `card-2`; gpui-component's own bars and lists follow `COLOR_KEY_MAP` (`tab_bar.background`, `title_bar.background`, `status_bar.background`, `sidebar.background`, `list.background` and `tab.active.background`). The theme's values live in `design/tokens/themes/smith-dark.json` and `smith-light.json`, embedded and validated by `crates/theme/build.rs`, and written for the web pages by `cargo themegen` into `design/generated/theme.css` (the full check runs `cargo themegen check`). So the look changes by the dark theme's values, and the borders by the two places that draw a divider and any framework bar border the mapping leaves visible.

**Tech Stack:** Rust, GPUI (`gpui-kit` 0.11), the theme crate and themegen, OKLCH token values.

## Global Constraints

- **Dark theme values** (`design/tokens/themes/smith-dark.json`), OKLCH:
  - `card` becomes `{ "l": 0.15, "c": 0.006, "h": 260 }`, near black (the left and right panes, their lists, the sidebar, the bottom pane);
  - `card-2` becomes `{ "l": 0.12, "c": 0.005, "h": 260 }`, a shade darker (the title bar, the rail, the tab strip, the status bar). The two are not the same value because the theme's validation refuses two identical surfaces (`IndistinctSurfaces`);
  - `center-pane` becomes `{ "l": 0.22, "c": 0.012, "h": 260 }`, the lighter dark gray (the value `card` has today);
  - `background` becomes the same as `center-pane`, so the framework's base color (inputs, the window) matches the center.
  - Every other token stays. The theme's own validation (`crates/theme/src/validate.rs`, contrast) must still pass. If it refuses a pair, raise the foreground's lightness, never lower the surfaces', and say so.
- **The light theme's values do not change.**
- **No borders between regions, in either theme:**
  - the left pane's right border (`crates/app/src/shell.rs`, about line 1956);
  - the rail's left border (`crates/app/src/views/rail.rs`, about line 293);
  - any line gpui-component draws under the title bar, under or between the tab strip and the center, or above the status bar.
  - Remove the call where it is ours; where it is the framework's, map its border key to the region's own surface token in `COLOR_KEY_MAP`.
  - Borders inside a region (an input's, a table's rows, a popover's, a card's) stay.
- The active tab keeps `center-pane` (`tab.active.background`), so it joins the gray center beneath it; the strip around it is near black.
- `design/generated/theme.css` is generated (`cargo themegen` as the gate's check expects), never edited by hand.
- Tests never launch the app, capture the screen, or run a real program. Comments and guides name no plan, task, branch, decision or review item.

## Review Focus

- The values are the Global Constraints' exactly, and validation still passes in both themes.
- Every region divider is gone; no border inside a region was removed.
- The tests that pin token values, `COLOR_KEY_MAP` or the generated CSS are updated to the new values, not loosened.

## Decisions made while planning

1. **The tab strip is near black too, with the active tab gray.** *Why:* the owner named the title bar, the rail, the panes and the status bar; the strip sits in that chrome, and a gray active tab shows which tab the gray center belongs to. *Cost:* if the owner wanted the strip gray, it is one token row (`tab_bar.background` and the `TabStrip` region) to change.
2. **Values, not new tokens.** *Why:* every surface that paints a pane or a bar already reads `card` or `card-2`, and the right pane's tools, intents and alerts follow `card` too; changing the dark values moves them together and adds nothing to the token set the web pages read. *Cost:* any other dark surface that reads `card` (a card in a sheet) turns near black with them; the builder lists each such use found.
3. **Borders go in both themes.** *Why:* the owner said "no borders" without naming a theme; in the light theme the panes (`card`, white) and the center (`center-pane`, 0.985) still differ. *Cost:* the light theme's separation is fainter; one call per divider brings it back.

### Task 1: Black chrome, a gray center, no borders

**Files:**
- Modify: `design/tokens/themes/smith-dark.json` (the four values above)
- Modify: `design/generated/theme.css` (generated)
- Modify: `crates/app/src/shell.rs` (the left pane's divider), `crates/app/src/views/rail.rs` (the rail's divider), `crates/app/src/theme_adapter.rs` (`COLOR_KEY_MAP` rows for any framework bar border; its doc, and `region_tokens`' doc if it states which regions are lighter)
- Test: the theme crate's tests and the app's theme tests that pin these values or rows (grep `crates/theme/tests`, `crates/app/tests` and `crates/app/src` for `0.18`, `0.22`, `0.26`, `card-2`, `center-pane`, `border_r_1`, `border_l_1`); a new app test `the_shell_regions_draw_no_divider` if the views' tests can read an element's border (otherwise a test of `COLOR_KEY_MAP`'s border rows and of `region_tokens`).

- [ ] **Step 1: The failing tests.** A test in the theme crate: in `smith-dark`, `card` and `card-2` are near black (`l` at most 0.15) and `center-pane` is lighter than both by at least 0.06 in `l`; `smith-light`'s `card`, `card-2` and `center-pane` keep today's values. A test that no shell region draws a divider (as the views' tests allow; say how). Run them on the unchanged tree and see them fail on their values.
- [ ] **Step 2: The values, the dividers and the mapping**, as the Global Constraints say. Then `cargo themegen` to write `design/generated/theme.css`, and `cargo themegen check` (exit 0).
- [ ] **Step 3: The checks.** `nice -n 10 cargo test -p smithagents-theme`; the app's theme and shell tests you changed, by name (`nice -n 10 cargo test -p smithagents-app --test <file>`); `cargo fmt --all --check`; clippy on `smithagents-theme` and `smithagents-app` as the rules give it.
- [ ] **Step 4: Commit** `fix(app): black chrome around a gray center, and no borders between regions`. The report lists every other place that reads `card` or `card-2` in the dark theme (what turns near black with the panes).
