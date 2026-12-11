# Text size from the keyboard

Owner's request (2026-12-11): keyboard shortcuts for the text size; answer to the one choice: "yes add it, 5% steps".

## What the person sees

- **⌘+** (also **⌘=**, the same key without Shift) makes the text one step larger; **⌘−** one step smaller; **⌘0**
  returns it to the default size (100%). On Windows and Linux the same keys with Ctrl.
- A step is the Settings stepper's step: 5%, from 85% to 150% (`design/tokens/base.json`'s `text_scale`). At either
  end a press does nothing. The choice is saved and comes back next time, exactly as the stepper's is.
- The **View** menu gains, after a separator: `Larger Text`, `Smaller Text`, `Actual Size`, showing their keys.
- The Settings stepper and the keys always agree: they step through the same list and save the same setting, and
  the stepper shows the new size when the keys change it.

## How it is built

- Three actions bound in `shell::init` beside the others, with no key context so they act wherever the focus is in
  the window (no text field binds these keys).
- One stepping place: the step (`text_scale_steps`, `stepped_text_scale`) and the save move out of
  `AppearanceSection::step_text_size` into the shared appearance state (or one function both call), so the stepper's
  buttons and the keys run the same code. The reset uses the theme set's default, clamped into the bounds.
- The log keeps today's line (`text size stepped`, the new value), and nothing else.

## Approaches

1. **Keys and menu items on the shared appearance state (chosen).**
2. Keys that call the Settings section: the section exists only while Settings is open; rejected.

## Non-goals

A pinch or ⌘-scroll to zoom; steps other than 5%; per-window sizes.

## Constraints

No test launches the app, captures the screen or opens a native dialog; tests press the keys in a test window.
Clippy's workspace count stays 2936.
