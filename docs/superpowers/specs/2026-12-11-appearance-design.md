# Appearance: a theme gallery, your own themes, text size presets and side pane text

The owner's requests and answers are decision 309 in `.superpowers/roadmap/decisions.md`. In the owner's words: "i
would also like to add a Apprence setting" (with a photo of another app's Appearance settings); asked which, the
owner picked all three: side pane text, text size presets and the theme gallery; then "with build custom" (with a
photo of that app's theme editor); then "yes to the appearance plan, go ahead".

## Why

The owner wants to make the app look the way they like: pick a theme from pictures rather than names, build their
own theme from the colours of the parts of the window they see, size text in a few clear steps, and quiet the side
panes so the chat stands out. The two photos are the reference for the look; this design fits them to this app.

## What the person sees

### The Appearance section

```
Theme
 ┌────────┐ ┌────────┐ ┌────────┐ ┌────────┐
 │ ▤▥▥ ▮ │ │ ▤▥▥ ▮ │ │ ◐      │ │ ▤▥▥ ▮ │      ← a small picture of each theme's window
 └System─⋮┘ └Smith Light⋮┘ └Smith Dark⋮┘ └Dark copy⋮┘
 System follows macOS between Light and Dark.
 [+ New theme]  [Import…]

Text size       [Small] [Default] [Large] [Larger]   105%
Font            [Geist] [System]                      (unchanged)
Side pane text  [Same as main] [Soft] [Muted] [Faint]
```

**The theme gallery** replaces today's list of theme names.
- One card per theme: a small picture of the window drawn in that theme's colours (title bar, side pane, chat, rail,
  an accent mark and one message bubble), its name under it, and a `⋮` menu. The chosen card is outlined in the
  accent colour. Order: System, Smith Light, Smith Dark, then the person's own themes by name.
- **System** draws half the light picture and half the dark one. Under the gallery, one line:
  `System follows macOS between Light and Dark.` (`System follows your computer between Light and Dark.` on other
  systems).
- **A card's `⋮` menu:** for a built-in theme or System, `Make a copy`; for an own theme, `Edit`, `Make a copy`,
  `Export…` and `Delete…`.
- **`+ New theme`** makes a copy of the chosen theme (of the light or dark one System shows now, when System is
  chosen), named `<name> copy` (`<name> copy 2` and so on when taken), chooses it, and opens its editor.
- **`Import…`** opens the system's open dialog for a theme file (`.json`). A good file becomes an own theme (its name
  gets ` 2` and so on when taken) and is chosen; a bad one leaves everything as it was and shows
  `This file is not a theme this app can read.` under the buttons.

**Text size** becomes four presets: `Small` 90%, `Default` 100%, `Large` 115%, `Larger` 130%, replacing the − / +
stepper. The size as it is now shows beside them (`105%`); a preset is outlined only when the size is exactly its
value. ⌘+ / ⌘− keep moving in 5% steps and ⌘0 returns to 100% (decision 308); the bounds stay 85% to 150%.

**Side pane text** (`Same as main`, `Soft`, `Muted`, `Faint`) sets how strong the text is in the side panes: the agents
list on the left, the right dock's panes and the bottom pane (Changes, Alerts), but never the Settings pane (see "The
Settings pane" below). It never touches the chat, the title bar, the rail or the status bar.
`Same as main` is today's look and the default. Each step is weaker; every step keeps the pane's text readable
(Soft and Muted at least 4.5:1 against the pane, Faint at least 3:1). It is the person's setting, not the theme's,
so it holds for every theme.

### The Settings pane

The Settings pane (where the gallery and the editor live) always paints from the chosen theme's base (Smith Light or
Smith Dark) at full text strength: an own theme's Sidebar colours and the side pane text setting never reach it. So a
theme whose text cannot be read can always be repaired from Settings. (Coordinator's call after the builder check.)

### The theme editor

Opened by `+ New theme`, `Make a copy` or `Edit`; it takes the Appearance section's place in the Settings pane, under
a path line `Settings › Appearance › <name>` whose `Appearance` goes back. Opening the editor chooses the theme it
opens (New theme and Make a copy choose the new copy; Edit chooses the theme edited), so every change is seen at once.

```
Settings › Appearance › Dark copy
Name           [Dark copy                ]
Base           [Light | Dark]   Editors, terminals and controls follow it.
Corners        [Sharp | Rounded]
Chat           [Raised | Flat]  Raised, it's a panel on the frame; flat, it fills its column.
Title bar      Background ■ #0a0a0b      Text ■ #d1d2d6
Sidebar        Background ■  Text ■  Muted text ■  Selected row ■
Tool rail      Background ■  Icon ■  Selected tile ■
Frame          Background ■  Text ■  Muted text ■  Border ■
Chat           Background ■  Text ■
Accent         Accent ■  Text on accent ■
Your messages  Background ■  Text ■
[Export…]  [Delete…]
```

- **Every change applies at once** to the whole window and is saved as it is made (after a short pause in typing).
  There is no Save button.
- **A colour** is a swatch and its hex value. Clicking the swatch opens a colour picker; the hex field takes
  `#rgb` or `#rrggbb` (a `#` is added if missing); a value that is not a colour is not applied and the field shows
  `Not a colour` until it is fixed or left (when it goes back to the last good value).
- **A pair that is hard to read** (a text or icon colour against its own background, below 4.5:1, or 3:1 for muted
  text, icons and the border) shows a small warning mark beside the text colour, with the hover text
  `Hard to read: {ratio} against its background ({needed} or more is easier).` It never stops a change.
- **Name:** any text up to 60 characters; a blank name is not applied (the field shows `A theme needs a name`).
- **Base** decides everything the editor does not show (inputs, menus, focus rings, status colours, agents' colours,
  selection, and later the terminal): they are the base theme's (Smith Light or Smith Dark). Changing the base keeps
  all 19 colours as they are, so a dark copy switched to Light keeps its dark title bar, panes and chat while menus,
  inputs and controls turn light: this is what the photo's note says ("Editors, terminals and controls follow it").
- **Corners:** `Rounded` is today's radius; `Sharp` makes every radius 0.
- **Chat:** `Flat` is today's look: the chat fills its column. `Raised`: each group of center tabs is a panel with
  rounded corners (when Corners is Rounded) and a small margin, standing on the frame's background.
- **`Delete…`** asks `Delete the theme "{name}"? This can't be undone.` with `Delete` and `Cancel`; deleting the
  chosen theme chooses System.
- **`Export…`** opens the system's save dialog, named `<name>.json`.

### Which part of the window each colour paints

| Editor field | Paints |
|---|---|
| Title bar: Background, Text | the title bar and the status bar (the window's top and bottom edges) |
| Sidebar: Background, Text, Muted text, Selected row | the left pane, the right dock's panes (not Settings) and the bottom pane; a selected row there (today the agents list's selected row paints with the theme token named `accent`) |
| Tool rail: Background, Icon, Selected tile | the icon rail; its shown entry's tile |
| Frame: Background, Text, Muted text, Border | the window's ground: the tab strips, around raised panels, dividers and borders |
| Chat: Background, Text | the chat (the center's tabs' content and each group's shown tab) |
| Accent: Accent, Text on accent | what paints with the theme token `primary` today: primary buttons, the chosen radio and other chosen items, links and the update chip. Focus rings keep the base's `ring` colour. |
| Your messages: Background, Text | the person's own message bubbles in the chat |

A copy of a built-in theme starts with exactly the colours that theme paints those parts with, so a fresh copy looks
the same as its source. Note the names: the editor's Accent is today's `primary`, not the token called `accent`
(which is the Sidebar's Selected row).

## How it is built

- **An own theme stores only what the editor shows,** on top of its base: name, base (`smith-light` or `smith-dark`),
  corners, chat, and all 19 colours as hex (every one, not only those changed). Everything else comes from the base,
  so an own theme can never lack a colour, and a change to a built-in theme's other colours reaches the own themes
  built on it. A part missing from an imported file takes the base's colour for that part.
- **The region mapping gains its own colours.** Today the title bar, rail, tab strip and status bar share one
  surface (`card-2`) and both side panes share `card` (`region_tokens` in `crates/app/src/theme_adapter.rs`). The
  editor's parts become region colours of their own (title bar, side panes, rail, frame, chat, your messages, accent),
  each defaulting to today's token, so the built-in themes look exactly as they do now. Everything that paints a
  region reads it through the one mapping.
- **Files.** Own themes are saved one per file in the app's home folder, `themes/<id>.json`, where `<id>` is made from
  the name and never changes after the theme is made. The file's shape (also the export's):
  `{ "format": 1, "name", "base", "corners": "rounded" | "sharp", "chat": "flat" | "raised", "colors": { "<part>": "#rrggbb", … } }`.
  An unknown key is ignored, so a newer app's export still imports. The chosen theme stays saved as today
  (`theme: <id>`); if its file is gone or unreadable, the app shows System and logs a code.
- **Checks.** The built-in themes keep today's strict validator. An own theme is checked only for its shape (a known
  base, colours that parse); contrast is a warning in the editor, never a refusal, so a file never fails to load
  for its colours.
- **Dialogs** (open, save, the delete question's system alert if one is used) go through a seam the tests replace;
  no test opens a native dialog.
- **The previews** are drawn by the app from each theme's region colours, small and static: no screenshot.
- **Side pane text** is a field of the appearance settings (`side_pane_text`), saved with the theme choice, text size
  and font; the side panes read it when they choose their text colour.

## Texts

| Where | Text |
|---|---|
| Under the gallery | `System follows macOS between Light and Dark.` / `System follows your computer between Light and Dark.` |
| Gallery buttons | `+ New theme`, `Import…` |
| A card's menu | `Edit`, `Make a copy`, `Export…`, `Delete…` |
| A bad import | `This file is not a theme this app can read.` |
| Text size presets | `Small`, `Default`, `Large`, `Larger` |
| Side pane text | `Side pane text`; `Same as main`, `Soft`, `Muted`, `Faint` |
| Editor path | `Settings › Appearance › {name}` |
| Editor labels | `Name`, `Base`, `Light`, `Dark`, `Corners`, `Sharp`, `Rounded`, `Chat`, `Raised`, `Flat`, `Title bar`, `Sidebar`, `Tool rail`, `Frame`, `Accent`, `Your messages`, `Background`, `Text`, `Muted text`, `Selected row`, `Icon`, `Selected tile`, `Border`, `Text on accent` |
| Editor notes | `Editors, terminals and controls follow it.`; `Raised, it's a panel on the frame; flat, it fills its column.` |
| A bad colour | `Not a colour` |
| A blank name | `A theme needs a name` |
| A hard-to-read pair (hover) | `Hard to read: {ratio} against its background ({needed} or more is easier).` |
| Delete question | `Delete the theme "{name}"? This can't be undone.`; `Delete`, `Cancel` |
| A new theme's name | `{name} copy`, `{name} copy 2`, … |

## Approaches

1. **Own themes as a base plus the parts the person sees (chosen).** Nineteen colours a person recognises, and an
   own theme can never break the parts they cannot see.
2. Every one of the theme's 40-odd tokens editable: most mean nothing to a person (`card-2`, `ring`), and a theme
   could easily break; rejected.
3. Themes edited as files outside the app: not the in-app builder the owner showed; rejected.

## Non-goals

Ready-made coloured variants like the photo's "Corporate Blue" themes (later, as built-in themes); a font or text size
per theme; a theme per Workspace; sharing themes through a service; images or gradients; editing the agents'
colours or the status colours.

## Constraints

- No test opens a native dialog, captures the screen or launches the app; all tests draw in test windows.
- The app's log holds counts and codes only: never a theme's name, a file's path or a colour.
- The built-in themes' look does not change: with the default settings, every region paints exactly today's colours
  (a test compares them).
- Clippy's workspace count stays 2936.

## Order and plans

`Chat: Raised` draws each group of center tabs as a panel, so it is built after the tab groups (decision 304). Plan 1
starts once `feat/text-size-keys` is merged (its keys keep their 5% steps; the presets replace its stepper, and the
shared stepping function stays). Plan 1 does not wait for the tab groups: every tab strip paints through the region
mapping, so whichever of the two merges second points the strip at the Frame colours. Two plans:
- **Plan 1:** the region colours (defaulting to today's), the gallery with pictures and the System line, the text
  size presets, side pane text.
- **Plan 2 (after tab groups):** own themes: files, the editor, New / copy / Import / Export / Delete, Corners, Chat.

## Risks

- Some parts are painted by the toolkit from its own colour keys (`COLOR_KEY_MAP` in `theme_adapter.rs`), not through
  the region mapping; each must follow its region, or the title bar's buttons, say, keep the old colour.
- A raised chat changes the center's geometry, which the web engine's rectangle and the tab-groups tests read.

## Left to the builder

The pictures' exact drawing; the colour picker's form (the toolkit's own if it has one); the side pane text blends
within the stated floors; the pause before an edit is saved; the files' id rule; icons.

## Starting colours settled by the builder check

For the built-in themes' copies (and the region defaults): the rail's Selected tile is today's tile colour (the
toolkit's `secondary` darkened, held as one opaque value); Your messages starts as today's muted bubble (`muted` and
`foreground`); Frame Background starts as `card-2`, which the tab strips paint today.
