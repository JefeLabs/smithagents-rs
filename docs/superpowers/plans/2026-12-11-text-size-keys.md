# Text Size Keys Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ⌘+/⌘=, ⌘− and ⌘0 (Ctrl elsewhere) change the text size by the Settings stepper's 5% steps, with View menu
items, sharing one stepping function with the stepper.

**Architecture:** three `gpui_kit::actions!` in `crates/app/src/shell.rs`, bound in `shell::init` (`shell.rs:204`)
and listed in `app_menus` (`shell.rs:259`) under View; their handlers call one stepping function on the shared
appearance state (`crates/app/src/appearance.rs`, `AppearanceState`), which `AppearanceSection::step_text_size`
(`crates/app/src/views/settings/appearance.rs:137`) also calls.

**Tech Stack:** Rust; GPUI through `gpui-kit` =0.11.0.

**Spec:** `docs/superpowers/specs/2026-12-11-text-size-keys-design.md`

## Global Constraints

- No test launches the app, captures the screen, opens a native dialog or posts a notification; tests draw in test
  windows. No test runs a real claude, agy, codex, gh, mise, docker, sbx, box, ssh or work.
- Clippy's workspace warning count stays 2936 (the full check's clippy line); run clippy before every commit.
- TDD: each new test is seen failing on its subject (an assertion, not a missing name) before the code.
- Texts exactly: `Larger Text`, `Smaller Text`, `Actual Size`. Comments name no decision, plan, task or branch.
- The app's log: today's `text size stepped` debug line with the value, nothing more.
- Cargo under `nice -n 10`.

## Review Focus

1. ⌘= and ⌘+ both step up (⌘+ is ⌘⇧= on a US keyboard); a test presses each.
2. At 150% ⌘+ and at 85% ⌘− change nothing and save nothing.
3. ⌘0 at a non-default size returns to the theme set's default; at the default it saves nothing.
4. The stepper and the keys agree: a size set by the keys is what the stepper shows, and the stepper's buttons still
   work and are disabled at the ends as today.
5. The keys act while the focus is in a text field (the composer) too.

---

### Task 1: The text size from the keyboard

**Files:**
- Modify: `crates/app/src/shell.rs` (actions, bindings in `init`, `app_menus`)
- Modify: `crates/app/src/appearance.rs` (the shared step and reset)
- Modify: `crates/app/src/views/settings/appearance.rs` (`step_text_size` calls the shared step)
- Test: a new `crates/app/tests/text_size_keys.rs` (or the existing appearance or menu tests' file, whichever already
  opens a shell with its appearance state in a test window)

**Interfaces:**
- Produces: actions `LargerText`, `SmallerText`, `ActualTextSize`; on the appearance state (or a free function both
  callers use) `step_text_scale(up: bool) -> Option<f64>` and `reset_text_scale() -> Option<f64>`, each `None` when
  nothing changed; both apply and save the setting the way the stepper does today.

- [ ] **Step 1: Write the failing tests**
  - `cmd_plus_and_cmd_equals_step_the_text_size_up`: from 100%, ⌘= gives 1.05, then ⌘+ gives 1.10 (saved value).
  - `cmd_minus_steps_the_text_size_down`: from 100%, ⌘− gives 0.95.
  - `the_keys_do_nothing_at_either_end`: at 1.50 ⌘+ leaves 1.50 and writes no save; at 0.85 ⌘− likewise.
  - `cmd_zero_returns_to_the_default`: from 1.25, ⌘0 gives the theme set's default (1.0); again at 1.0 writes no save.
  - `the_keys_work_from_the_composer`: with the focus in a text input, ⌘= still steps up.
  - `the_stepper_and_the_keys_share_one_step`: after ⌘= the Settings stepper's label reads `105%`; the stepper's
    up button then gives 1.10.
  - `the_view_menu_lists_the_text_size_items`: `app_menus()`'s View menu holds `Larger Text`, `Smaller Text` and
    `Actual Size` bound to the three actions, after a separator.
  Use the Ctrl forms where the test target is not macOS, as `shell::init` does.
- [ ] **Step 2: Run them and see each fail on its assertion** (stub the actions if needed to compile).
- [ ] **Step 3: Implement**: the shared step and reset, `step_text_size` calling the shared step, the three actions,
  their bindings (`cmd-=`, `cmd-+`, `cmd--`, `cmd-0`; `ctrl-` elsewhere; no key context) and handlers, the View menu
  items after a separator.
- [ ] **Step 4: Run the new tests and the existing appearance, settings, menu and text-scale tests**; all pass.
- [ ] **Step 5: Clippy and fmt**, then commit: `feat(app): the text size from the keyboard`.
