# The agents list shows what each agent is working on

A short design for a small change. The owner approved it as played back on 2026-12-11.

## Why

The owner wants to see, in the agents list, what each agent is working on, without opening its chat. The intent an
agent was started for says that, in the person's own words.

## What changes

The expanded agents list's row, today:

```
▌Mercury  [marks]
▌● Working
```

becomes:

```
▌● Mercury  [marks]
▌  Fix the login timeout on slow networks…
```

- **Line 1:** the status dot, then the name, then the marks, as today. The dot keeps its shapes (a hollow ring for
  idle, the working dot dimmed for quiet), so the color is never the only cue.
- **Line 2:** the title of the agent's intent, in the muted text color, on one line, cut with an ellipsis when it
  does not fit. Line 2 is indented to start under the name, not under the dot.
- **No intent, or no title to show:** line 2 shows the state's words, as today ("Working", "Idle", "Quiet"). This
  covers an agent with no intent, an intent the app has not loaded yet or no longer has, and a title that is blank
  once cleaned. Every row keeps the same height, so the list does not jump when an agent gets an intent.
- **The state's words** move into the row's hover text and its accessibility label when line 2 shows a title.
- **The hover text** of an expanded row is its accessibility label (below), so the full title can be read when it is
  cut.
- **The compact strip** (one marker per agent) is unchanged.

The owner's words: "can we place the status icon on the left of agent name, the second line will be for title of
intent agent is working on". The no-intent line, the state words' new place, the hover text and the indent are the
coordinator's proposals, which the owner accepted ("yes").

## Where the title comes from

`Agent.intent_id` (`crates/core/src/agent.rs`, "the intent this agent was started for") names the intent; the
intents domain (`IntentsState::intent`, `crates/app/src/shell_state/domains.rs`) gives it; its title is
`content.title`. The agents pane already draws again when the intents store notifies, so a title edited in the
Intents pane shows in the row without more wiring. The title is the person's own text: it is shown as one line
through the app's existing one-line cleaning (the one `crates/app/src/workspace_vm.rs` uses for names: lines and
tabs joined by a space, hidden characters ending a line), then cut by the label's own truncation. No limit of
characters is added: the row's width cuts it.

## The accessibility label

Today: "<name>, <state>" then ", <mark>" for each mark (`agent_label`, `crates/app/src/view_models.rs`). With a
title to show it becomes "<name>, <state>, <marks…>, <title>": the cleaned title, whole, last. Without one it is
unchanged. The compact marker's tooltip, which is this label, gains the title the same way.

## Approaches

1. **Two lines: dot and name, then the title (chosen by the owner).** The title gets a whole line, and the state
   stays visible as the dot.
2. The title after the name on one line: too little room in a list a few hundred pixels wide; rejected.
3. The title only in the hover text: hides what the owner wants to see at a glance; rejected.

## Non-goals

- Reordering the agents list by dragging (decision 304's tab-groups work).
- Choosing or changing an agent's intent from the row.
- Showing anything about the intent beyond its title (its kind, its progress).

## Constraints

- No new sentence for a person beyond the title itself; the state's words are today's.
- The view model stays GPUI-free and is tested as such; the row's element order (the dot before the name, the title
  under the name) is tested in a GPUI test against a drawn frame, as the pane's tests do today.
- No test launches the app, captures the screen or runs a real program.

## Left to the builder

The exact field on `AgentRowVm` for line 2 (for example `detail: String` with `detail_is_title: bool`, or an enum),
how the intents are passed into `agent_rows_from`, and the indent's width (the dot's width plus the gap).
