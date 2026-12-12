# Appearance, Part 1: Region Colours, the Theme Gallery, Text Size Presets and Side Pane Text, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each part of the window the theme editor will name becomes a colour of its own that defaults to today's token, so the built-in themes look exactly as today; Settings' Appearance section shows a gallery of theme pictures with the System line, four text size presets in place of the stepper, and a Side pane text choice that quiets the side panes but never the Settings pane.

**Architecture:** The theme crate gains `regions.rs`: a `Part` per editor colour (19) and `RegionColors`, filled from today's tokens when `ThemeSet::native` builds a `NativeTheme` (new field `regions`). The app's mapping (`crates/app/src/theme_adapter.rs`) reads each `Region` from its two parts (the Settings pane from the base tokens), maps a token that has a part (`muted-foreground`, `border`, `primary`, `primary-foreground`, `accent`) to the region's part through `region_token_paint`, and fills the toolkit keys that must follow a part from the part. Side pane text is a field of `AppearanceSettings`; the shell's appearance state bakes it into the `NativeTheme` the views paint with (`NativeTheme::with_side_pane_text`), so every side pane picks it up through the mapping and the Settings pane, which reads the base tokens, never does. The gallery is a radio group of cards drawn from each theme's `RegionColors`.

**Tech Stack:** Rust; gpui-kit `=0.11.0` (gpui-component 0.11.0); serde; the app's test windows (`gpui_kit::test`).

**Spec:** `docs/superpowers/specs/2026-12-11-appearance-design.md`. Read it whole, including "Starting colours settled by the builder check". The owner's requests and the coordinator's calls are decisions 308 and 309 (with its "Added to 309" paragraph) in `.superpowers/roadmap/decisions.md` of the main checkout; the builder check's questions are `.superpowers/roadmap/appearance-builder-check.md`.

**Branch:** `feat/appearance`, worktree `.worktrees/appearance`, cut from `main`. Task 1 begins by merging `main`, which then holds `feat/text-size-keys` (the ⌘+ / ⌘− / ⌘0 keys and their shared stepping functions). This plan does not wait for `feat/tab-groups`; see "Merging with tab groups".

**Not in this plan (plan 2, after tab groups):** own themes and their files, the theme editor, `+ New theme`, `Import…`, the cards' `⋮` menus (`Make a copy`, `Edit`, `Export…`, `Delete…`), Corners, Chat Raised / Flat. Plan 1's gallery shows System, Smith Light and Smith Dark only.

## Global Constraints

- No test opens a native dialog, captures the screen, launches the app or posts a notification; tests draw in test windows. No test runs a real claude, agy, codex, gh, mise, docker, sbx, box, ssh or work.
- The app's log holds counts and codes only: never a theme's name, a path or a colour. This plan's new lines: `theme chosen` with the card's position and kind, `text size chosen` with the scale, `side pane text chosen` with the level's code. The rewritten gallery handler no longer logs `?choice`.
- With the default settings every region paints exactly today's colours. Tests pin today's token names literally (never through the mapping under test).
- No new token: `design/tokens`, `COLOR_TOKENS`, `crates/theme/src/validate.rs` and `design/generated/theme.css` stay untouched; the built-in themes keep today's strict validator.
- Saved settings gain `side_pane_text` with a default. An older settings file without it still loads, and an unknown value of it never resets the other choices.
- Texts word for word from the spec's Texts table: `System follows macOS between Light and Dark.` (macOS) / `System follows your computer between Light and Dark.` (elsewhere); `Small`, `Default`, `Large`, `Larger`; `Side pane text`; `Same as main`, `Soft`, `Muted`, `Faint`. Today's `Theme`, `Text size`, `Font` and `System` stay.
- Comments and guides name no decision, plan, task, branch or review item (rewriting `region_paint`'s doc drops its "Task 15's"). Names stay smithagents. No home path, personal name or email in anything committed.
- gpui-kit stays `=0.11.0`; no new dependency. Cargo runs under `nice -n 10`, in the foreground, with the Bash timeout at 600000.
- TDD: each new test is seen failing on its subject (an assertion, not a missing name) before the code.
- Clippy counts `unwrap`/`expect` in an integration test file's helpers; only `#[test]` / `#[gpui_kit::test]` bodies are exempt. New helpers fail with `let … else { panic!("…") }` or `unwrap_or_else(|e| panic!("…: {e}"))`. Every function, tests included, stays under 100 lines.
- Clippy's workspace count stays **2936**: run before the first edit of Task 1 and before each commit, from the worktree's root, over the whole workspace (unique `file:line`):
  `nice -n 10 cargo clippy --workspace --all-targets --message-format=short -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap 2>&1 | awk -f ../../.superpowers/roadmap/clippy-count.awk`
  Every "Clippy" step below means this command. A builder runs `cargo fmt --all --check`, clippy and the tests of the crates it touched, then commits (one commit per task, `git log` style, ending with the session's co-author trailer); the coordinator runs the full check on the commit.

## Review Focus

1. **A settings file with an unknown `side_pane_text`** (a newer app's level, or a number). Expected: it reads as `Same as main` and the theme, size and font keep their saved values. Test in Task 5: `an_unknown_side_pane_text_keeps_the_other_choices`.
2. **A saved size that is no preset** (105% from the keys, a hand-edited 1.149, a NaN). Expected: the value shows (`105%`, `115%`, `100%`), only an exact match at two decimals checks a preset (1.149 checks Large), and the keys move on from it in 5% steps. Tests in Task 4: `only_an_exact_size_checks_a_preset`, `the_presets_and_the_keys_share_one_size`.
3. **A stale theme id in the settings** (a theme no longer there). Expected: the System card is the chosen one and the window shows System. Test in Task 6: `a_stale_saved_theme_chooses_the_system_card`.
4. **The gallery at the largest text (150%).** Expected: each card holds its name and picture, no two cards overlap, and the cards wrap inside the Settings pane. Test in Task 6: `the_theme_cards_hold_their_names_at_the_largest_text`.
5. **The OS flipping between light and dark under System while side pane text is Faint.** Expected: the side panes stay Faint in the new theme, Settings stays at full strength. Test in Task 5: `side_pane_text_holds_across_themes_os_flips_and_restarts`.

## The 19 parts and where they paint

Today's token is each part's default (the theme crate's `Part::default_token`). "Our sites" are after Task 3; "toolkit keys" are the `COLOR_KEY_MAP` rows that read the part (Task 2).

| `Part::` | `key()` | Today's token | Our sites | Toolkit keys |
|---|---|---|---|---|
| `TitleBarBackground` | `title-bar.background` | `card-2` | title bar, status bar, the annotator's bar | `title_bar.background`, `title_bar.border`, `status_bar.background`, `status_bar.border` |
| `TitleBarText` | `title-bar.text` | `card-2-foreground` | their text | — |
| `SidebarBackground` | `sidebar.background` | `card` | left pane (agents list, Workspace card), right dock panes but Settings, bottom pane (Changes, Alerts), the dock skin's right surface | `sidebar.background`, `list.background` |
| `SidebarText` | `sidebar.text` | `card-foreground` | those panes' text | `sidebar.foreground` |
| `SidebarMutedText` | `sidebar.muted-text` | `muted-foreground` | those panes' `muted-foreground` reads | — |
| `SidebarSelectedRow` | `sidebar.selected-row` | `accent` | the agents list's selected row | — (`accent.background` stays the token) |
| `RailBackground` | `rail.background` | `card-2` | the rail | — |
| `RailIcon` | `rail.icon` | `card-2-foreground` | the rail's icons; the feedback hold icon | — |
| `RailSelectedTile` | `rail.selected-tile` | `secondary`, HSL lightness × 0.8 (dark) or × 0.9 (light): the toolkit's selected ghost button, held as one 8-bit value | each selected rail button's tile | — (`secondary.active` stays the toolkit's) |
| `FrameBackground` | `frame.background` | `card-2` | the tab strip | `tab_bar.background` |
| `FrameText` | `frame.text` | `card-2-foreground` | the strip's toggle and inactive close icons | — |
| `FrameMutedText` | `frame.muted-text` | `muted-foreground` | the strip's `muted-foreground` reads | `tab.foreground` (inactive titles) |
| `FrameBorder` | `frame.border` | `border` | every `"border"` read in our views | `border` (the rail's divider reads it) |
| `ChatBackground` | `chat.background` | `center-pane` | the center, the chat | `tab.active.background` |
| `ChatText` | `chat.text` | `center-pane-foreground` | the chat's text, the shown tab's icon | `tab.active.foreground` |
| `Accent` | `accent.color` | `primary` | the chosen radio, the chosen card's and preset's outline, every `"primary"` read | `primary.background` (primary buttons, the update chip's fill, links by the toolkit's fallback) |
| `AccentText` | `accent.text` | `primary-foreground` | the chip's label, the chosen radio's dot | `primary.foreground` |
| `MessageBackground` | `your-messages.background` | `muted` | the person's bubbles (`Row::Mine`, `Row::Pending`) | — |
| `MessageText` | `your-messages.text` | `foreground` | the bubbles' text | — |

Not parts (they stay tokens, the base's): `accent-foreground` (the selected row's text), `muted` (hovers, the composer card, which shares today's bubble colours but not the part), `ring` (focus rings), `selection`, `background`, `input`, `popover`, `secondary`, `destructive`, the status colours.

| `Region` | `region_parts` | Notes |
|---|---|---|
| `Center` | `(ChatBackground, ChatText)` | |
| `LeftPane`, `RightPane` | `(SidebarBackground, SidebarText)` | side pane text reaches these |
| `Settings` (new) | `None`: the tokens `card`, `card-foreground` | the base's, never side pane text |
| `TitleBar`, `BottomBar` | `(TitleBarBackground, TitleBarText)` | |
| `Rail` | `(RailBackground, RailIcon)` | |
| `TabStrip` | `(FrameBackground, FrameText)` | |

`region_token_part(region, token) -> Option<Part>`, the one place a token read becomes a part:

| token | `LeftPane`, `RightPane` | `TabStrip` | every other region |
|---|---|---|---|
| `muted-foreground` | `SidebarMutedText` | `FrameMutedText` | `None` (the token) |
| `border` | `FrameBorder` | `FrameBorder` | `FrameBorder` |
| `primary` / `primary-foreground` | `Accent` / `AccentText` | same | same |
| `accent` | `SidebarSelectedRow` | `None` | `None` |
| anything else | `None` | `None` | `None` |

**The rule for any paint site, new ones included:** a view that paints inside a region reads its surface and text with `region_paint(native, region, cx)`, and reads `muted-foreground`, `border`, `primary`, `primary-foreground` and `accent` with `region_token_paint(native, region, token, cx)`, never with `token_paint`; no view names `card`, `card-2`, `center-pane` or their foregrounds. The scan test (Task 3, `views_read_colours_through_their_region`) checks every file under `src/views`, and `shell.rs`: each reads its colours through its region's mapping, unless the file is drawn in no region and named, with its reason, in `OUTSIDE_REGIONS`, or a read past the mapping is allowed, with its count and reason, in `READS_OUTSIDE_REGIONS`. Sheets and popovers are in no region and keep `token_paint`.

## Decisions made while planning

1. **The Settings pane's Accent.** Settings reads the Sidebar colours from the base and never takes side pane text, but its chosen radio, chosen card and chosen preset use the theme's Accent, as the spec's table says Accent paints "the chosen radio and other chosen items". *Cost if wrong:* in plan 2 one row of `region_token_part` (Settings' `primary`) returns the token instead.
2. **Side pane text weakens both the Text and the Muted text** of the side panes, each mixed toward the pane's background only as far as a contrast target (never strengthened): Soft 10:1 and 6:1, Muted 7:1 and 4.5:1, Faint 4.5:1 and 3:1 (Text, Muted text). Each target meets the spec's floors, and the Text target is above the Muted text target at every level, so text stays stronger than muted text for any theme whose text starts stronger. The agents list's selected row draws its second line in muted text, so Muted text also stops at the level's floor on the Selected row (4.5:1 at Soft and Muted, 3:1 at Faint). *Cost if wrong:* a few constants.
3. **The text size presets and side pane text are radio groups drawn as a row of segments**, and the gallery a radio group of cards: keyboard arrows, accessible names and the existing `choose` / `checked` test helpers come with the radio machinery. At a size between presets no preset is checked.
4. **Gallery order:** System, Smith Light, Smith Dark (the spec's), not the set's file order (Smith Dark first).
5. **The rail's selected tile is painted by our rail buttons** from `RailSelectedTile`, not by mapping the toolkit's `secondary.active`, so switches and secondary buttons keep the base's colour when plan 2 changes the tile.
6. **The toolkit's `border` follows Frame Border; its `background` stays the token** (Frame Background starts as `card-2`, which `background` is not).
7. **Side pane text stays out of `ThemeState`**: a change of it repaints the window and pushes nothing to web tabs.
8. **`Part::key()` names are fixed now** (plan 2's file format uses them).
9. **Side pane text reaches the text our views colour, not the toolkit's own text** (button labels, inputs, table cells, menus keep the toolkit's `foreground`). A kit `Label` with no `.text_color` takes the toolkit's `foreground`, so Task 3 gives every such label in a side pane its region's text. "Exactly today's" holds at 8 bits for the rail's tile, which is now painted from one 8-bit value rather than the toolkit's `f32` darkening.
10. **Existing debug lines that log a theme id** (`appearance settings`, `starting theme`, `theme changed` in `shell_state/domains.rs`; `pushing the theme to the tabs` in `tabs.rs`; `theme {} is not registered` in `theme_adapter.rs`) are left alone: today they log a built-in id. Plan 2 must turn them into codes before own themes exist.

## Merging with tab groups

The tab strip paints through the mapping: its surface and text are `Region::TabStrip` (Frame Background, Frame Text; default `card-2`, today's), an inactive tab's title is Frame Muted text (`region_token_paint(native, Region::TabStrip, "muted-foreground", cx)`, the toolkit's `tab.foreground`), the shown tab is `Region::Center` (Chat Background, Chat Text; the toolkit's `tab.active.*`), and a divider is `Part::FrameBorder`. Plan 1 does not edit `views/tabs.rs`: its colours already come from `Region::TabStrip`, `Region::Center` and the toolkit keys above. Whichever of the two branches merges second points `views/tab_strip.rs` (tab groups' new strip) at these: its surface `region_paint(native, Region::TabStrip, cx).0`, never the center's surface; the scan checks `views/tab_strip.rs` as it does every view, so the strip reads through the mapping (or is named in `OUTSIDE_REGIONS` with its reason). **Open:** the tab-groups plan's Task 2 "Paint" line says the strip paints the center's surface; the coordinator settles which one holds.

---

### Task 1: Merge main; the parts' colours in the theme crate

**Files:**
- Create: `crates/theme/src/regions.rs` (and `pub mod regions;` in `crates/theme/src/lib.rs`)
- Modify: `crates/theme/src/color.rs` (`darken_hsl`, `mix`), `crates/theme/src/native.rs` (`regions` field)
- Test: `crates/theme/tests/regions.rs` (new), `crates/theme/tests/color.rs`, `crates/app/tests/region_colors.rs` (new; one test now, Tasks 2 and 3 add to it)

**Interfaces:**
- Produces:
```rust
// regions.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part { TitleBarBackground, TitleBarText, SidebarBackground, SidebarText, SidebarMutedText,
    SidebarSelectedRow, RailBackground, RailIcon, RailSelectedTile, FrameBackground, FrameText,
    FrameMutedText, FrameBorder, ChatBackground, ChatText, Accent, AccentText, MessageBackground, MessageText }
impl Part {
    pub const ALL: [Part; 19];                         // the editor's order, as above
    pub fn key(self) -> &'static str;                  // the table's `key()` column
    pub fn default_token(self) -> Option<&'static str>; // None only for RailSelectedTile
}
/// HSL lightness factor of the toolkit's selected ghost button: (dark, light).
pub const RAIL_TILE_DARKEN: (f64, f64) = (0.2, 0.1);
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegionColors(/* BTreeMap<Part, Srgb> */);
impl RegionColors {
    /// Each part from its default token; the tile from `secondary`. A part whose token is missing is left out.
    pub fn from_tokens(colors: &BTreeMap<String, Srgb>, appearance: Appearance) -> RegionColors;
    pub fn get(&self, part: Part) -> Option<Srgb>;
    pub fn set(&mut self, part: Part, color: Srgb);
}
// color.rs
impl Srgb {
    /// HSL lightness times `1 - amount` (clamped 0..=1), as gpui-component's `Colorize::darken`.
    pub fn darken_hsl(self, amount: f64) -> Srgb;
    /// Each channel `self + (other - self) * t`, rounded (`t` clamped 0..=1).
    pub fn mix(self, other: Srgb, t: f64) -> Srgb;
}
// native.rs
pub struct NativeTheme { /* …today's fields… */ pub regions: RegionColors }
```
`ThemeSet::native` fills `regions` with `RegionColors::from_tokens(&colors, theme.appearance)`.

- [ ] **Step 1: Merge main.** `git merge main` (main then holds `feat/text-size-keys`). Check that `crates/app/src/appearance.rs` defines `pub fn step_text_scale` and `pub fn reset_text_scale`; if not, stop and report. After the merge these stepper tests exist, and Task 4 replaces them: `settings_pane.rs` `the_text_size_steps_change_the_theme_state_and_the_saved_settings`, and the stepper clicks in `reopening_with_the_same_home_restores_every_choice` and `the_theme_state_follows_every_change_with_one_notification_each`; `text_size_keys.rs` `the_stepper_and_the_keys_share_one_step`, the `TEXT_SIZE_UP_ID` / `TEXT_SIZE_DOWN_ID` assertions in `the_keys_do_nothing_at_either_end`, and its `stepper_value` helper.
- [ ] **Step 2: Clippy** before the first edit: 2936. If not, stop and report the count.
- [ ] **Step 3: Write the failing tests.**
```rust
// crates/theme/tests/regions.rs
const TODAY: [(Part, &str); 18] = [(Part::TitleBarBackground, "card-2"), (Part::TitleBarText, "card-2-foreground"),
    (Part::SidebarBackground, "card"), (Part::SidebarText, "card-foreground"), (Part::SidebarMutedText, "muted-foreground"),
    (Part::SidebarSelectedRow, "accent"), (Part::RailBackground, "card-2"), (Part::RailIcon, "card-2-foreground"),
    (Part::FrameBackground, "card-2"), (Part::FrameText, "card-2-foreground"), (Part::FrameMutedText, "muted-foreground"),
    (Part::FrameBorder, "border"), (Part::ChatBackground, "center-pane"), (Part::ChatText, "center-pane-foreground"),
    (Part::Accent, "primary"), (Part::AccentText, "primary-foreground"), (Part::MessageBackground, "muted"),
    (Part::MessageText, "foreground")];
#[test] fn every_part_starts_as_todays_token_in_both_themes()
// for smith-dark and smith-light: native.regions.get(part) == Some(native.colors[token]) for each TODAY row;
// Part::ALL.len() == 19 and every part but RailSelectedTile is in TODAY.
#[test] fn the_rail_tile_is_secondary_darkened_as_the_toolkit_does()
// dark: regions.get(RailSelectedTile) == Some(colors["secondary"].darken_hsl(0.2)); light: darken_hsl(0.1).
#[test] fn the_keys_are_the_editor_s_and_distinct()
// Part::ALL.map(key) == ["title-bar.background", "title-bar.text", "sidebar.background", "sidebar.text",
//   "sidebar.muted-text", "sidebar.selected-row", "rail.background", "rail.icon", "rail.selected-tile",
//   "frame.background", "frame.text", "frame.muted-text", "frame.border", "chat.background", "chat.text",
//   "accent.color", "accent.text", "your-messages.background", "your-messages.text"]
#[test] fn a_missing_token_leaves_its_part_out()
// colors without "card": get(SidebarBackground) == None, get(ChatBackground) is Some.
// crates/theme/tests/color.rs
#[test] fn darken_hsl_scales_the_lightness()
// Srgb{200,100,50}.darken_hsl(0.2) == Srgb{160,80,40}; .darken_hsl(0.1) == Srgb{180,90,45};
// darken_hsl(0.0) is the colour itself; black stays black.
#[test] fn mix_moves_each_channel()
// black.mix(white, 0.5) == Srgb{128,128,128}; a.mix(b, 0.0) == a; a.mix(b, 1.0) == b; t = 2.0 acts as 1.0.
// crates/app/tests/region_colors.rs
#[gpui_kit::test] fn the_rail_tile_part_is_the_toolkits_selected_tile(cx)
// open the shell under System with the fake OS appearance dark, then flip it to light; in each, the 8-bit sRGB of
// cx.theme().secondary_active (`(v * 255.0).round() as u8` per channel of `to_rgb()`)
// == the applied native's regions.get(RailSelectedTile).
```
- [ ] **Step 4: Run them and see them fail** on their assertions (stub the names first if needed): `nice -n 10 cargo test -p smithagents-theme --test regions --test color` and `nice -n 10 cargo test -p smithagents-app --test region_colors`.
- [ ] **Step 5: Implement** as the Interfaces say. `darken_hsl` converts through HSL in `f64`; if the app's tile test finds a channel one off the toolkit's, follow the toolkit's arithmetic (`f32` HSL, then `(v * 255).round()`).
- [ ] **Step 6: Run** `nice -n 10 cargo test -p smithagents-theme` and the app's `theme_adapter` and `region_colors`: all pass. Fmt, clippy (2936).
- [ ] **Step 7: Commit** `feat(theme): a colour for each part of the window, starting as today's`.

### Task 2: The mapping reads the parts

**Files:**
- Modify: `crates/app/src/theme_adapter.rs`
- Modify (tests): `crates/app/tests/theme_adapter.rs`, `crates/app/tests/common/ui.rs`, `crates/app/tests/region_colors.rs`, and every test that calls `region_tokens` (`shell_ui.rs`, `status_bar.rs`, `settings_pane.rs`, `agents_pane.rs`; grep after Task 1's merge)

**Interfaces:**
- Consumes: `Part`, `RegionColors`, `NativeTheme::regions` (Task 1).
- Produces:
```rust
pub enum Region { Center, LeftPane, RightPane, Settings, TitleBar, Rail, TabStrip, BottomBar }
pub fn region_parts(region: Region) -> Option<(Part, Part)>;          // the Region table; None for Settings
pub fn region_colors(native: &NativeTheme, region: Region) -> Option<(Hsla, Hsla)>; // Settings: tokens card, card-foreground
// region_paint keeps its signature and fallback.
pub fn part_color(native: &NativeTheme, part: Part) -> Option<Hsla>;
pub fn part_paint(native: Option<&NativeTheme>, part: Part, cx: &App) -> Hsla; // fallback as token_paint's
pub fn region_token_part(region: Region, token: &str) -> Option<Part>;   // the token table
pub fn region_token_paint(native: Option<&NativeTheme>, region: Region, token: &str, cx: &App) -> Hsla;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColorSource { Token(&'static str), Part(Part) }
pub const COLOR_KEY_MAP: &[(&str, ColorSource)];  // Part for the "Toolkit keys" column above; Token for every other row, as today
```
`region_tokens` is removed. `theme_set_json` reads a `Part` row from `native.regions`.

- [ ] **Step 1: Write the failing tests.**
  - In `tests/common/ui.rs`: `pub fn todays_surface(native: &NativeTheme, region: Region) -> Background`, today's token named literally: `Center` → `center-pane`; `LeftPane`, `RightPane`, `Settings` → `card`; `TitleBar`, `Rail`, `TabStrip`, `BottomBar` → `card-2`. Every `token_background(&native, region_tokens(r).0)` in the tests becomes `todays_surface(&native, r)`.
  - In `tests/theme_adapter.rs`: `PINNED` keeps today's key → token pairs as `TODAY_KEYS`. `every_mapped_key_is_present_per_theme_and_values_match_native` becomes `every_toolkit_key_keeps_todays_colour` (the generated value of each key equals `native.colors[today's token].hex()`, both themes); `mapping_table_is_the_pinned_list` pins the `ColorSource` of every row (the 14 `Part` rows of the parts table, `Token` as today for the rest); `region_mapping_is_pinned` pins `region_parts` (the Region table, `Settings` → `None`); `gpui_rows_agree_with_the_region_mapping` checks `title_bar.background`, `status_bar.background` → `region_parts(TitleBar).0`, `tab_bar.background` → `region_parts(TabStrip).0`, `sidebar.background` → `region_parts(LeftPane).0`, `tab.active.*` → `region_parts(Center)`; `region_colors_come_from_the_theme_tokens` becomes `region_colors_follow_the_parts`.
```rust
// crates/app/tests/region_colors.rs
#[test] fn every_region_paints_todays_colours_in_both_themes()
// region_colors(&native, r) == (srgb_to_hsla(colors[s]), srgb_to_hsla(colors[t])) for the literal pairs:
// Center (center-pane, center-pane-foreground); LeftPane, RightPane, Settings (card, card-foreground);
// TitleBar, Rail, TabStrip, BottomBar (card-2, card-2-foreground).
#[test] fn region_colors_follow_the_parts()
// native.regions.set(each part, a distinct colour): region_colors(LeftPane) == the new Sidebar pair, likewise
// every region with parts; region_colors(Settings) is still (card, card-foreground).
#[test] fn a_token_with_a_part_reads_the_part_in_its_region()
// region_token_part pinned for every cell of the token table, over all 8 regions and the 5 tokens plus "ring".
```
- [ ] **Step 2: Run them and see them fail**: `nice -n 10 cargo test -p smithagents-app --test region_colors --test theme_adapter`.
- [ ] **Step 3: Implement** the Interfaces. Rewrite the docs of `COLOR_KEY_MAP`, `Region` and `region_paint` for the parts (no "Task 15's").
- [ ] **Step 4: Run** `region_colors`, `theme_adapter`, `shell_ui`, `status_bar`, `settings_pane`, `agents_pane`: all pass. Fmt, clippy (2936).
- [ ] **Step 5: Commit** `feat(app): every region and toolkit key reads its part`.

### Task 3: Every view paints through the mapping

**Files:**
- Modify (views): `views/agents/mod.rs`, `views/workspaces/card.rs`, `views/feedback/mod.rs`, `views/feedback/annotator.rs`, `views/intents/mod.rs`, `views/record_pane.rs`, `views/tool_view.rs`, `views/tool_table.rs`, `views/filter_bar.rs`, `views/changes.rs`, `views/alerts.rs`, `views/title_bar.rs`, `views/rail.rs`, `views/status_bar.rs`, `views/chat/mod.rs`, `views/chat/transcript.rs`, `views/settings/radio_group.rs` (all under `crates/app/src/`)
- Test: `crates/app/tests/region_colors.rs`, `shell_ui.rs`, `status_bar.rs`, `chat_ui.rs`, `agents_pane.rs`

**Interfaces:**
- Consumes: Task 2's mapping.
- Produces: `views::title_bar::UPDATE_CHIP_PARTS: (Part, Part) = (Part::Accent, Part::AccentText)`, replacing `UPDATE_CHIP_TOKENS`. `rail_button` (and the rail's tool, Changes and Alerts buttons) take the tile colour and set `.bg(tile)` only when selected (an instance `bg` on the kit's `Button` is replayed in every state). The transcript's `RowParts` gains `bubble: Hsla` and `bubble_text: Hsla`; `mine` draws its bubble's surface with them (`Bubble::content(BubbleContent::new().bg(..).text_color(..))`). The Settings `Paint` reads `Region::Settings`, and its `primary` / `primary_foreground` / `border` through `region_token_paint(native, Region::Settings, ..)`.

- [ ] **Step 1: Re-run the call-site greps** on the merged tree: `grep -rn "region_paint\|token_paint\|token_color" crates/app/src/views crates/app/src/shell.rs`. Apply the paint-site rule to every site in a region, the ones listed above and any new one, and list new files in the report (the scan checks every view; a file drawn in no region goes in `OUTSIDE_REGIONS` with its reason). Then grep the side-pane files for `Label::new(` (and other text) with no `.text_color(` of its own: a kit `Label` takes the toolkit's `foreground`, which side pane text never reaches. Give each its region's text (or muted text, if it is a secondary line) and list them in the report. If the bubble's `TextView` does not take the bubble's text colour, say so in the report.
- [ ] **Step 2: Write the failing tests.**
```rust
// region_colors.rs: the scan covers every view and names only the exceptions, each with its reason.
const OUTSIDE_REGIONS: &[(&str, &str)] = &[/* (file, why it is drawn in no region) */];
const READS_OUTSIDE_REGIONS: &[(&str, &str, usize, &str)] = &[/* (file, read, times, why) */];
#[test] fn views_read_colours_through_their_region()
// every file under src/views, and shell.rs, outside OUTSIDE_REGIONS: each read past the regions' mapping is
// one READS_OUTSIDE_REGIONS allows, as many times as it says; no file under src/views contains "\"card\"", "\"card-foreground\"", "\"card-2\"", "\"card-2-foreground\"",
// "\"center-pane\"" or "\"center-pane-foreground\"".
// shell_ui.rs
#[gpui_kit::test] fn the_selected_rail_tile_paints_its_part(cx)
// the Settings entry, selected while its pane shows (click it first if the default layout does not show it):
// painted_at(its button's centre; icons are not quads)
// == srgb_to_hsla(dark_native().regions.get(RailSelectedTile)); after choosing Smith Light, the light tile.
// chat_ui.rs
#[gpui_kit::test] fn the_persons_message_paints_your_messages_colours(cx)
// a sent message's row: painted_at(a point inside its bubble) == srgb_to_hsla(regions.get(MessageBackground)),
// which is today's `muted`.
```
  `every_region_paints_its_token_color` and `switching_the_theme_repaints_the_regions` (`shell_ui.rs`) keep comparing with `todays_surface`; the right pane they sample is the Settings pane, so they use `Region::Settings`. `status_bar.rs`'s chip test compares the chip's fill with `UPDATE_CHIP_PARTS.0`'s colour and keeps its `token_background(&native, "primary")` check.
- [ ] **Step 3: Run them and see them fail** (`views_read_colours_through_their_region` on today's bare `token_paint` calls).
- [ ] **Step 4: Implement**, by the rule and the tables. The side panes' `token` closures become `region_token_paint(native, Region::LeftPane | Region::RightPane, name, cx)`; the agents list's selected row reads `"accent"` that way; the rail's divider stays `cx.theme().border`.
- [ ] **Step 5: Run** the app's tests of every file touched (`region_colors`, `shell_ui`, `status_bar`, `chat_ui`, `agents_pane`, `settings_pane`, `rail`, `changes_pane`, `alerts_pane`, `intents_pane`, `tools_pane`, `feedback_pane`, `record_pane`, `text_scale`): all pass. Fmt, clippy (2936).
- [ ] **Step 6: Commit** `feat(app): every view paints its region's colours through the mapping`.

### Task 4: Text size presets replace the stepper

**Files:**
- Modify: `crates/app/src/view_models.rs` (presets; reword the docs of `text_scale_steps`, `stepped_text_scale`, `text_scale_label` from "the stepper" to the keys and the shown value), `crates/app/src/appearance.rs` (`choose_text_scale`; reword `step_text_scale`'s doc), `crates/app/src/views/settings/radio_group.rs` (`segment_group`), `crates/app/src/views/settings/appearance.rs`, `crates/app/src/views/settings/mod.rs` (exports)
- Test: `crates/app/tests/view_models.rs`, `settings_pane.rs`, `text_size_keys.rs`

**Interfaces:**
- Consumes: `step_text_scale`, `reset_text_scale` (merged from main); `Paint.primary` = Accent (Task 3).
- Produces:
```rust
// view_models.rs
pub const TEXT_SIZE_PRESETS: [(&str, f64); 4] = [("Small", 0.90), ("Default", 1.00), ("Large", 1.15), ("Larger", 1.30)];
pub struct TextSizePresetVm { pub label: &'static str, pub scale: f64, pub selected: bool }
/// Selected only when `current` equals the preset at two decimals; none for a non-finite `current`.
pub fn text_size_presets(current: f64) -> Vec<TextSizePresetVm>;
// appearance.rs: applied and saved as `step_text_scale` is; None (nothing saved) when already at `scale`.
pub fn choose_text_scale(appearance: &mut AppearanceState, scale: f64, cx: &mut Context<AppearanceState>) -> Option<f64>;
// radio_group.rs: a radio group drawn as a row of bordered labels; the chosen one's border is `paint.primary`.
pub(super) fn segment_group<V: 'static>(/* radio_group's parameters */) -> impl IntoElement;
```
  `radio_group` and `segment_group` share one function for the group (role, label, key context, arrow actions) and one for an option (focus, checked, accessible label, position, choose). `TEXT_SIZE_ID` becomes the presets' radio group (label `Text size`); `TEXT_SIZE_VALUE_ID` stays the value beside it; `TEXT_SIZE_UP_ID`, `TEXT_SIZE_DOWN_ID`, `Smaller text`, `Larger text` and `AppearanceSection::step_text_size` go.

- [ ] **Step 1: Write the failing tests.**
```rust
// view_models.rs (settings_pane module)
#[test] fn the_presets_are_four_sizes_on_the_keys_steps()
// labels Small, Default, Large, Larger; scales 0.90, 1.00, 1.15, 1.30; each within the set's 0.85..=1.5 and a whole
// number of 0.05 steps, so the keys move on from a preset in 5% steps.
#[test] fn only_an_exact_size_checks_a_preset()
// 1.0 → only Default; 1.05 → none; 1.149 → only Large; 1.3 → only Larger; NaN → none.
// settings_pane.rs, replacing the_text_size_steps_change_the_theme_state_and_the_saved_settings
#[gpui_kit::test] fn the_text_size_presets_set_the_size_and_show_it(cx)
// TEXT_SIZE_ID: role RadioGroup, label "Text size", 4 radios labelled as above; at start only Default checked,
// value "100%"; choose "Large" → theme_state().text_scale 1.15, saved 1.15, value "115%", only Large checked,
// cx.theme().font_size 16 * 1.15; choose "Small" → 0.9; no "text-size-up" or "text-size-down" element.
#[gpui_kit::test] fn the_preset_in_effect_is_outlined_in_the_accent(cx)
// quad_at(1 px inside the checked segment's left edge, its mid height): border_color == the applied Accent part and
// border_widths.left > 0 (read a border as agents_pane.rs's idle_is_a_hollow_ring_and_working_a_filled_dot does);
// an unchecked segment's border_color is not the Accent;
// at 1.05 (set through set_appearance) no radio is checked and the value reads "105%".
#[gpui_kit::test] fn choosing_the_preset_in_effect_saves_nothing(cx)
// at 1.0, remove the settings file, choose "Default": no file written, no ShellEvent::ThemeChanged.
// text_size_keys.rs, replacing the_stepper_and_the_keys_share_one_step
#[gpui_kit::test] fn the_presets_and_the_keys_share_one_size(cx)
// cmd-= → value "105%", no preset checked; choose "Large" → 1.15; cmd-= → 1.2; cmd-0 → 1.0, Default checked.
```
  Also: `reopening_with_the_same_home_restores_every_choice` and `the_theme_state_follows_every_change_with_one_notification_each` choose `Large` where they clicked up (value `115%`, `latest.text_scale` 1.15); `the_pane_paints_card_and_shows_both_sections_expanded_with_labeled_controls` adds `(TEXT_SIZE_ID, TEXT_SIZE_LABEL, 4)`; `the_keys_do_nothing_at_either_end` drops its two `disabled()` assertions and asserts no preset is checked at 150% and at 85%; `stepper_value` becomes `shown_size`, and the file's module doc says "the Settings presets' value" for "the stepper".
- [ ] **Step 2: Run them and see them fail**: `nice -n 10 cargo test -p smithagents-app --test view_models --test settings_pane --test text_size_keys`.
- [ ] **Step 3: Implement.** The row under the `Text size` caption: the four segments, then the value label (`TEXT_SIZE_VALUE_ID`). A choice calls `choose_text_scale` and logs `text size chosen` with the scale; the keys keep `text size stepped`.
- [ ] **Step 4: Run** `view_models`, `settings_pane`, `text_size_keys`, `menu_and_keys`, `text_scale`: all pass. Fmt, clippy (2936).
- [ ] **Step 5: Commit** `feat(app): four text size presets in place of the stepper`.

### Task 5: Side pane text

**Files:**
- Modify: `crates/theme/src/state.rs` (`SidePaneText`, the settings field), `crates/theme/src/regions.rs` (targets, `soften`, `with_side_pane_text`), `crates/theme/src/native.rs`
- Modify: `crates/app/src/theme_adapter.rs` (`apply_framework_theme`), `crates/app/src/shell_state/domains.rs` (`AppearanceState`), `crates/app/src/shell_state/facade.rs` (`set_appearance`), `crates/app/src/view_models.rs`, `crates/app/src/views/settings/appearance.rs`, `crates/app/src/views/settings/mod.rs`
- Test: `crates/theme/tests/regions.rs`, `crates/theme/tests/state.rs`, `crates/app/tests/settings.rs`, `settings_pane.rs`, `tabs_ui.rs`

**Interfaces:**
- Consumes: Tasks 1 to 4.
- Produces:
```rust
// state.rs
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidePaneText { #[default] SameAsMain, Soft, Muted, Faint }
impl SidePaneText { pub const ALL: [SidePaneText; 4]; }
pub struct AppearanceSettings { /* …, */ #[serde(deserialize_with = "lenient_side_pane_text")] pub side_pane_text: SidePaneText }
// regions.rs
/// Contrast targets: Text and Muted text on the pane, and Muted text's floor on the Selected row.
pub struct SidePaneTargets { pub text: f64, pub muted: f64, pub selected_row: f64 }
/// Soft {10.0, 6.0, 4.5}, Muted {7.0, 4.5, 4.5}, Faint {4.5, 3.0, 3.0}; None for SameAsMain.
pub fn side_pane_targets(level: SidePaneText) -> Option<SidePaneTargets>;
/// `text` mixed toward `toward` in steps of 0.01, stopping before the first step at which its contrast on any
/// `(surface, ratio)` floor falls under that ratio; `text` itself when a floor fails at the start (never strengthened).
pub fn soften(text: Srgb, toward: Srgb, floors: &[(Srgb, f64)]) -> Srgb;
impl RegionColors {
    /// SidebarText: soften(text, pane, [(pane, t.text)]); SidebarMutedText:
    /// soften(muted, pane, [(pane, t.muted), (SidebarSelectedRow, t.selected_row)]). Nothing else changes.
    pub fn with_side_pane_text(&self, level: SidePaneText) -> RegionColors;
}
// native.rs
impl NativeTheme { pub fn with_side_pane_text(self, level: SidePaneText) -> NativeTheme; }
// theme_adapter.rs: the native views paint with, side pane text baked in.
pub(crate) fn apply_framework_theme(set: &ThemeSet, state: &ThemeState, side_pane_text: SidePaneText, cx: &mut App) -> Option<NativeTheme>;
// view_models.rs
pub const SIDE_PANE_TEXT_OPTIONS: [(SidePaneText, &str); 4]; // "Same as main", "Soft", "Muted", "Faint"
// views/settings/appearance.rs
pub const SIDE_PANE_TEXT_ID: &str = "side-pane-text";
pub const SIDE_PANE_TEXT_LABEL: &str = "Side pane text";
```
  `ThemeState` does not change. `AppearanceState` keeps the painted native: at start and in `apply_theme_state` it bakes the settings' level in; when `set_appearance` changes only `side_pane_text`, it rebuilds the native from `native_theme_for` (no toolkit re-apply), emits `AppearanceEvent::ThemeChanged` once and syncs the facade with `emit = true`. The facade's `set_appearance` emits `ShellEvent::ThemeChanged` when the theme state or the shared native changed (`Rc::ptr_eq`). Settings shows `Side pane text` after `Font`, a `segment_group`.

- [ ] **Step 1: Write the failing tests.**
```rust
// crates/theme/tests/regions.rs
#[test] fn same_as_main_changes_nothing()
#[test] fn each_level_is_weaker_and_stays_readable_in_both_themes()
// on SidebarBackground, both built-ins: Text's contrast falls strictly at each step Same → Soft → Muted → Faint and
// is at least 10, 7, 4.5 at Soft, Muted, Faint; Muted text's never rises and is at least its start or 6, 4.5, 3
// (whichever is lower); Muted text on SidebarSelectedRow stays at least 4.5 at Soft and Muted and 3 at Faint, or its
// start if lower; Text ≥ Muted text at every level; every part other than the two is unchanged.
#[test] fn soften_stops_at_its_floors_and_never_strengthens()
// let s = soften(white, black, &[(black, 7.0)]): contrast ≥ 7.0 and < 7.3; soften(grey, black, &[(black, 21.0)]) == grey;
// a second floor that is reached first stops it there: soften(white, black, &[(black, 3.0), (grey, 4.5)]) keeps ≥ 4.5 on grey.
// crates/theme/tests/state.rs
#[test] fn side_pane_text_is_saved_by_its_code()
// Faint serializes as "faint"; default is SameAsMain.
// crates/app/tests/settings.rs
#[test] fn an_older_settings_file_without_side_pane_text_loads()
// {"theme":"smith-light","text_scale":1.1,"font":"mono"} → those three kept, SameAsMain.
#[test] fn an_unknown_side_pane_text_keeps_the_other_choices()
// {"theme":"smith-light","text_scale":1.1,"side_pane_text":"loud"} and the same with 3 → theme and scale kept, SameAsMain.
// round_trip includes Faint.
// settings_pane.rs
#[gpui_kit::test] fn side_pane_text_quiets_the_side_panes_and_never_settings(cx)
// SIDE_PANE_TEXT_ID: RadioGroup "Side pane text", 4 radios labelled as above, "Same as main" checked; choose "Faint":
// with n = state.native_theme(), d = dark_native():
// region_colors(n, LeftPane).1 == region_colors(n, RightPane).1 == srgb_to_hsla(soften(d card-foreground, d card, &[(d card, 4.5)]));
// part_color(n, SidebarMutedText) == srgb_to_hsla(d.regions.with_side_pane_text(Faint).get(SidebarMutedText)) and differs from d's;
// region_colors(n, Settings) == (card, card-foreground); Center, TitleBar, Rail, TabStrip, BottomBar equal d's;
// the theme state is unchanged; saved "side_pane_text": "faint"; one ShellEvent::ThemeChanged.
#[gpui_kit::test] fn side_pane_text_holds_across_themes_os_flips_and_restarts(cx)
// Faint, then the OS flips to light under System → LeftPane text == the light regions' with_side_pane_text(Faint) Text
// and Settings == light (card, card-foreground); choose "Smith Dark" → the dark Faint values;
// reopen with the same home → "Faint" checked and still applied.
// tabs_ui.rs
#[gpui_kit::test] fn a_side_pane_text_change_pushes_nothing_to_the_tabs(cx)
// with a tab open: set Faint through set_appearance → calls_since(before) holds no HostCall::PushTheme.
```
  Literal `AppearanceSettings { … }` that list every field gain `side_pane_text` (the compiler names them).
- [ ] **Step 2: Run them and see them fail**: `nice -n 10 cargo test -p smithagents-theme` and `nice -n 10 cargo test -p smithagents-app --test settings --test settings_pane --test tabs_ui`.
- [ ] **Step 3: Implement.** A choice logs `side pane text chosen` with the level's code.
- [ ] **Step 4: Run** the theme crate's tests and the app's `settings`, `settings_pane`, `tabs_ui`, `shell_ui`, `region_colors`, `theme_adapter`, `text_size_keys`: all pass. Fmt, clippy (2936).
- [ ] **Step 5: Commit** `feat(app): side pane text quiets the side panes, never Settings`.

### Task 6: The theme gallery

**Files:**
- Create: `crates/app/src/views/settings/theme_gallery.rs` (cards and pictures; `mod theme_gallery;` in `views/settings/mod.rs`)
- Modify: `crates/app/src/view_models.rs` (gallery view model; `theme_options` and `ThemeOptionVm` go), `crates/app/src/views/settings/radio_group.rs` (`card_group`), `crates/app/src/views/settings/appearance.rs`, `crates/app/src/views/settings/mod.rs` (exports)
- Test: `crates/app/tests/view_models.rs`, `settings_pane.rs`, `text_scale.rs`

**Interfaces:**
- Consumes: `RegionColors` (Task 1), `Paint.primary` = Accent (Task 3), the shared radio functions (Task 4).
- Produces:
```rust
// view_models.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind { System, BuiltIn, Own }      // plan 2 adds the ⋮ menu by kind, and passes Own themes in
pub struct GalleryTheme { pub id: String, pub name: String, pub kind: CardKind, pub appearance: Appearance, pub regions: RegionColors }
pub enum PictureVm { Whole(RegionColors), Halves { light: RegionColors, dark: RegionColors } }
pub struct ThemeCardVm { pub choice: ThemeChoice, pub label: String, pub kind: CardKind, pub selected: bool, pub picture: PictureVm }
/// The set's themes as BuiltIn, each with its native's regions, in the set's order.
pub fn built_in_themes(set: &ThemeSet) -> Vec<GalleryTheme>;
/// System (Halves of the pair's light and dark entries in `themes`), then BuiltIn with the light ones first
/// (set order within), then Own by name, case ignored. `current` naming no theme in `themes` selects System.
pub fn theme_gallery(pair: &SystemPair, themes: &[GalleryTheme], current: &ThemeChoice) -> Vec<ThemeCardVm>;
// (all four types derive Debug, Clone, PartialEq; SYSTEM_THEME_LABEL stays "System")
// radio_group.rs: one radio per card, its content given; the cards wrap.
pub(super) fn card_group<V: 'static>(id: impl Into<ElementId>, label: &'static str, cards: Vec<(OptionVm, AnyElement)>,
    handles: &[FocusHandle], paint: &Paint, on_choose: fn(&mut V, usize, &mut Window, &mut Context<V>),
    on_step: fn(&mut V, bool, &mut Window, &mut Context<V>), cx: &Context<V>) -> impl IntoElement;
// theme_gallery.rs
pub enum PicturePart { TitleBar, SidePane, Chat, Rail, Accent, Bubble } // ALL; part(): TitleBarBackground,
                                                                         // SidebarBackground, ChatBackground, RailBackground, Accent, MessageBackground
pub fn theme_card_id(ix: usize) -> ElementId;          // ("theme-card", ix): the card's radio
pub fn picture_part_id(part: PicturePart) -> &'static str; // "picture-title-bar", …, inside a card
pub fn picture_half_id(appearance: Appearance) -> &'static str; // "picture-light" / "picture-dark", System's halves
// views/settings/appearance.rs
pub const SYSTEM_LINE: &str; // the Texts table's line for this platform (cfg!(target_os = "macos"))
pub const THEME_SYSTEM_LINE_ID: &str = "theme-system-line";
```
  `THEME_OPTIONS_ID` stays the gallery's radio group (label `Theme`); each card is a radio labelled by the theme's name, holding its picture and its name under it. A card's picture is a pure function of `PictureVm`, sized in rems: title bar across the top, side pane at the left, rail at the right, chat between them, an accent mark and one bubble inside; the top-left 2 px of each part's visible area stays uncovered (the tests sample there). System draws the light picture on its left half and the dark one on its right. The chosen card's 2 px border is `paint.primary`, the others' `paint.border`; focus shows `paint.ring`. `SYSTEM_LINE` sits under the gallery. `AppearanceSection` computes `built_in_themes` once (the set never changes); a choice logs `theme chosen` with the card's position and kind.

- [ ] **Step 1: Write the failing tests.**
```rust
// view_models.rs, replacing theme_options_list_system_first_then_each_theme_by_name and a_stale_saved_theme_selects_system
#[test] fn the_gallery_lists_system_then_light_then_dark()
// labels ["System", "Smith Light", "Smith Dark"]; kinds System, BuiltIn, BuiltIn; System selected; choices System,
// Id("smith-light"), Id("smith-dark"); Smith Light's picture == Whole(set.native("smith-light").regions).
#[test] fn the_system_card_pictures_both_halves()
// Halves { light: smith-light's regions, dark: smith-dark's regions }.
#[test] fn a_stale_saved_theme_chooses_the_system_card()
// current Id("retired-theme") → exactly one selected, System.
#[test] fn own_themes_follow_the_built_ins_by_name()
// themes = built-ins + Own "Zeta" and Own "alpha" → [System, Smith Light, Smith Dark, alpha, Zeta]; Id("zeta") selects Zeta.
// settings_pane.rs
#[gpui_kit::test] fn the_gallery_shows_system_and_the_two_themes_with_their_pictures(cx)
// THEME_OPTIONS_ID: RadioGroup "Theme", 3 radios in reading order System, Smith Light, Smith Dark; System checked;
// THEME_SYSTEM_LINE_ID's text == SYSTEM_LINE (on macOS "System follows macOS between Light and Dark."), below the gallery.
#[gpui_kit::test] fn each_picture_paints_its_themes_parts(cx)
// in the dark window: within theme_card_id(1) (Smith Light, not the applied theme), each picture_part_id(p):
// painted_at(2 px inside its bounds' top-left) == srgb_to_hsla(light regions.get(p.part())); Smith Dark's card likewise;
// System's card: within picture_half_id(Light) the light colours, within picture_half_id(Dark) the dark ones,
// each sampled 2 px inside the top-left of the part's bounds intersected with its half's.
#[gpui_kit::test] fn the_chosen_card_is_outlined_in_the_accent(cx)
// quad_at(1 px inside the chosen card's left edge, mid height): border_color == the applied Accent, width > 0;
// choose "Smith Light": the Smith Light card's border_color == light Accent and the System card's is not.
#[gpui_kit::test] fn arrow_keys_move_between_the_cards_and_choose(cx)
// focus the System card, press "right" → "Smith Light" checked and theme_state().theme == "smith-light".
// text_scale.rs
#[gpui_kit::test] fn the_theme_cards_hold_their_names_at_the_largest_text(cx)
// at 1.5: each card's name text lies inside its card; no two cards overlap; each card lies inside SETTINGS_PANEL.
```
  The existing `choose(…, THEME_OPTIONS_ID, "Smith Light")` and `checked(…)` calls keep working unchanged.
- [ ] **Step 2: Run them and see them fail**: `nice -n 10 cargo test -p smithagents-app --test view_models --test settings_pane --test text_scale`.
- [ ] **Step 3: Implement.** `card_group` shares Task 4's group and option functions; its cards wrap (`flex_wrap`).
- [ ] **Step 4: Run** `view_models`, `settings_pane`, `text_scale`, `shell_ui`, `region_colors`, `text_size_keys`: all pass. Fmt, clippy (2936).
- [ ] **Step 5: Commit** `feat(app): a theme gallery with a picture of each theme`.

## Manual checks (for the merge's description)

Only a person can see these in the running app (a test window records no text colour): at Faint, the agents list, a right-dock pane (Intents) and the bottom pane (Changes) fade while Settings, the chat, the title bar, the rail and the status bar do not; text the toolkit draws itself in those panes (button labels, inputs) stays as it was; the selected agent row's second line stays readable; the change shows at once and holds after a restart; the person's message bubbles read in Your messages' text colour; the gallery's pictures read as small windows of their themes; the System card's halves; the card names whole under Monospace and System, at 100% and 150%; the size at the end of the Text size caption's line, above the presets; ⌘+ from Large to 120%.
