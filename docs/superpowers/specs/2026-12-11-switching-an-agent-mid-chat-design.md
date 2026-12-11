# Switching an agent's program, runtime or isolation mid-chat (design, 2026-12-11)

Status: approved by the owner (2026-12-11, at `90a7a8be`; decision 289), in the order 4a (program and isolation),
then 4b (runtime). Written against `main` `46dea59d`. A builder check read it and asked five questions. Three were
settled in sections 7 and 8, from the code's own rules, and two went to the owner.
Changed after the approval, for the owner's answers (decision 289; the owner's requirements item 9):
- a container's work is pushed by the switch after a confirm (section 7);
- the person chooses how much chat the new session gets, with a setting for the default (section 6);
- the program dropdown lists program and sign-in pairs, from the agent's runtime alone. A runtime may hold several
  sign-ins of one program, and a switch between two of them is a switch like a program's (decision 295, which
  withdraws 292; sections 7 and 9). The sign-in switch waits for the limits and usage design's plan (section 13);
- an intent's agent may switch its program or isolation, never its runtime; the switch rewrites its brief, and the
  intent's program follows (decision 291; sections 7 and 15).
Inputs: decision 287 and the owner's requirements item 8 (`.superpowers/roadmap/`), the native chat design
(`2026-12-10-native-chat-design.md`, sections 5 and 9), the response cards design (`2026-12-10-chat-response-cards-design.md`,
on `feat/chat-cards`), the Workspace runtimes design (`2026-11-30-workspace-runtimes-design.md`: D15, D16, D19, D21, D22,
D37, D38), the agent isolation, sandboxes, sign-in and agent programs designs, and the code named below.
Legend: **[decided]** the owner's, or the coordinator's for the owner (its decision number given); **[my call]**
proposed by the designer. The owner's answers are in section 15.

## 0. What the owner asked, and why

- Decision 287, answer 1: "Program, runtime and isolation change any time, on the same agent. The next message after
  a change starts a fresh session on the new program, runtime or isolation, handed the chat so far." [decided]
- The owner's words while trying `next10`: "Manner to change provider or agent, model, thinking level", then "maybe
  swtiching runtime for agent and isolation should be there too?"
- Why, as far as it was said or can be read: the owner has several subscriptions, each runtime with its own sign-ins
  and limits. A chat that has built up context should not be lost because its program is held, its runtime is busy
  or its work needs a stronger wall. [my reading, not the owner's words]

## 1. What is true today

- **An agent never changes.** `Agent` (`crates/core/src/agent.rs:89-131`) holds `program`, `isolation` and
  `sandbox`, documented as fixed "for its whole life" and "never changes". The isolation and programs designs list
  changing them as non-goals. There is no `PATCH /v1/agents/{id}` (`crates/server/src/api/mod.rs:154-171`).
- **An agent has no runtime.** It lives in one daemon's store (`<home>/smithagents.db`), and its `AgentId` is a
  random UUID v4. No daemon knows a runtime or a Workspace: `RuntimeId` is the app's alone and is never sent to a
  daemon (`crates/app/src/workspaces.rs:254-258`).
- **The app shows one runtime at a time.** Choosing another runtime rebuilds the shell and its one link
  (`crates/app/src/app_root.rs:2170-2186`). The design for every active runtime connected at once, with the lists of
  the whole Workspace (D21, D22; B3 plans 3 and 4), is not built.
- **The app keys agents by `AgentId` alone**: the agents list, the tabs, the drafts and the chat sessions
  (`crates/app/src/shell_state/chats.rs`). An `agent_closed` event closes the agent's tab (`remove_agent`,
  `crates/app/src/shell_state/domains.rs:1426`).
- **A turn's prompt is the message's text** (`crates/server/src/service/turn.rs:449`). The turn resumes
  `harness_session_id` with `--resume` and saves a new session's id.
- **One precedent for "same chat, fresh session"**: changing a program's sign-in folder clears the session ids of
  that program's open host agents and keeps their chats (`forget_in`, `crates/server/src/store/agents.rs:78-102`). The
  next message starts a new session, handed nothing.
- **Places.** A worktree is kept when its agent closes. A container's two volumes are removed when it closes, after
  close asks them whether work was not delivered (`undelivered_work`, `close_agent_with`,
  `crates/server/src/service/agents.rs`). A sandbox is removed through its tool after the same check. A container
  clones the repository's remote, never the host's folder, and its work leaves it as a pushed branch (Deliver,
  `Slot::Delivering`).
- **Programs.** Only Claude Code has an adapter on `main` (`has_adapter`, `crates/server/src/harness/programs.rs`). agy
  is on `feat/agy`, unmerged; Codex is parked, and is now a target the owner wants (decision 291); Copilot is
  planned. A container and both sandboxes run Claude Code only (`wraps = ["claude_code"]`). So on `main` a program
  switch has no second program to switch to yet.
- **Reservations.** An agent takes one `Slot` at a time (`Turn`, `Closing`, `SignInChange`, `Delivering`, `Cleaning`;
  `crates/server/src/service/mod.rs:91`). A message to an agent that holds one is refused with `turn_in_progress`.

## 2. Goals, non-goals and anti-goals

**Goals**
- From the composer's bottom row, the person changes the agent's program, sign-in, isolation (with its sandbox) or
  runtime at any time no turn runs. The agent keeps its name, colour, tab and chat.
- The next message starts a fresh session on the new program, sign-in, runtime or isolation, handed the chat so far. Every
  later message resumes that session.
- The transcript shows where each switch happened.
- Each switch says plainly what it refuses and why, before anything changes.
- Every rule the owner set per runtime still holds: sign-ins, limits, holds and the queue are each daemon's own, and
  nothing is added up.

**Non-goals**
- Resuming an earlier session after switching back. Every switch starts a fresh session [decided, decision 287].
- Moving an intent, its queue entry or its dependencies to another runtime (D16 stands).
- Matching "the same repository" across runtimes automatically (D15 stands until A3 gives a repository a host and
  a name).
- A switch made by the daemon on its own, for example when a program is held.
- Switching an agent that is closed.

**Anti-goals**
- A daemon that drives another daemon, or knows of one. Only the app knows a Workspace.
- A turn that runs under a program, place or sign-in other than the one the agent's record names.
- Work lost by a switch: a place is never removed while it holds work the new place cannot get.
- A commit the person did not ask for. The daemon never commits on the agent's behalf.
- A handover written into the repository's tracked tree, where it could be committed and pushed.
- Two live copies of one agent, on two runtimes, that both take messages.

## 3. What this supersedes

- The native chat design's "an agent keeps its program for life" and "the program's name, a label and not a dropdown"
  (already changed in its section 5).
- The isolation design's non-goal "Changing an agent's isolation after it was made", the programs design's
  "Changing an agent's program after it was made", and `Agent`'s doc comments. They remain true of everything but
  an explicit switch.
- The Workspace runtimes design's D38, "nothing moves between runtimes", **for an agent and its chat only**. D38 was a
  designer's call, put to the owner as its question 1 ("Does anything need to span runtimes?"), and not answered.
  Decision 287 answers it for agents. What still never moves: intents, the queue, repositories, records, secrets,
  sign-ins, limits, usage counts, sandbox records and plugin data.
- The native chat design's section 3 sentence "a switch of runtime replaces the whole shell" still holds for the
  runtime selector. A moved agent's tab is a different case (section 8).

## 4. Approaches

The question that separates the approaches is what "the same agent" is when its record lives in one daemon and the
new runtime is another. A program or isolation switch stays in one store, and all three approaches treat it the same
way: the record changes in place. They differ on a runtime switch.

**A. Change in place; move the record between runtimes (recommended).**
- On one runtime, one daemon route changes the agent's program, isolation or sandbox, clears its session, stores a
  divider and marks a handover as owed.
- To another runtime, the app moves the agent:
  - the new runtime's daemon takes it in under the same `AgentId`, with its whole transcript (same `seq`s);
  - the old runtime's daemon closes its copy as moved, and keeps it.
- For: one identity, so the app's tab, draft and chat session (keyed by `AgentId`) follow with no rekeying. The
  Agents list shows the agent once. Each daemon's store is whole for its own readers: polish, Create intent's
  drafts, the React page and the cards. Nothing spans daemons while a turn runs. Sign-ins, limits and usage stay per
  daemon.
- Against: new daemon routes (the switch, and taking in an agent). The transcript is copied from one machine to
  another. A move has two sides, so it needs a recovery rule. It needs the app connected to both runtimes at once,
  which B3 designs and has not built.

**B. A new agent at each switch, linked by the app.**
- Every switch creates a new agent through today's create route (which already takes the program, isolation and
  sandbox), with a handover. The app records the chain in the Workspace's `app-state.json` and draws one tab from
  the chain's transcripts, with dividers between them.
- For: almost no daemon change, and no record ever moves.
- Against:
  - The identity lives in one app's file: it is lost with the app's home, and another client sees several agents.
  - Each id change rekeys tabs, drafts, chat sessions and events.
  - The history shows only while every runtime in the chain is connected.
  - Polish and Create intent on a daemon see only that daemon's part of the chat.
  - The Agents list shows retired agents unless the app hides them.

**C. A home daemon that keeps the record and runs turns elsewhere.**
- The agent stays in its first daemon. A runtime switch makes that daemon drive turns on another daemon.
- For: the identity never moves.
- Against:
  - It breaks the rule that a daemon runs where its agents run and owns their limits and sign-ins.
  - Daemons would have to reach and trust each other, and only the app knows a Workspace.
  - A home runtime that is down stops an agent whose turns run elsewhere.
- Rejected.

**Recommendation: A.** It is the only approach in which the agent stays one thing for every reader, with no daemon
knowing another. Its cost is in the move, which is the rarest switch. Program and isolation switches, the common
case, need only the in-place route.

## 5. The same agent

[my call, with approach A]
- **The agent is its id, name, colour and chat.** Program, isolation, sandbox, place, session, model and effort are
  what it currently runs with.
- **On one runtime**, a switch changes the same row.
- **Across runtimes**, the row moves:
  - The new daemon holds it under the same `AgentId`, with the same messages (ids and `seq`s kept).
  - The old daemon keeps a closed copy, marked as moved. That copy keeps its transcript, its usage rows and its
    sandbox records, readable there as they are today.
  - The agent is live in exactly one daemon at any time.
- **The name and colour** go with it, unless an open agent on the new daemon already has them. The new daemon then
  picks free ones as it does for a new agent, and the divider names the new name.
- **What the person sees.** The app shows the agent once, on the runtime where it is live. Its tab, its draft and its
  chat view stay open across the move, and the composer's runtime dropdown shows where it now works.

## 6. The handover

**What it must do.**
- Give the new session what the chat so far said, without changing the stored user message (the chat matches a
  pending message by its text), and without adding a `user` or `assistant` row (`seed_from_transcript` would take
  it into intents).
- Never need the old program. A hold or a limit on the old program is a likely reason to switch.
- Survive a daemon restart and a first turn that fails before a session exists.

**The options.**
1. **A summary** made by a structured pass. It is short, but it loses detail, can be wrong, costs a model call, and
   needs a program that is usable now, which may be the reason for the switch. Rejected as the base.
2. **The transcript inline** in the first turn's prompt, before the person's message. It is exact, needs no file in
   any place and works in every isolation and mode. A long chat must be cut.
3. **The transcript as a file** the agent reads. It is whole, but the file must sit outside the tracked tree, which
   for a container or sandbox is the same hard part as attach. The new session also sees nothing until it chooses
   to read the file.

**The person chooses between 2 and 3** [decided, decision 289, answer 2: "can this be configurable - or asked when
atempting"].
- A chat that fits the bound (128 KiB) is handed over whole and inline, and nothing is asked.
- When it is longer, the switch's confirm asks how much the new session gets:
  - "The last 128 KiB, in its first message";
  - "The whole chat, as a file it reads".
- **A setting holds the default**: "When a long chat is handed to a new session", with the values Ask each time
  (the default), The last 128 KiB, and The whole chat as a file. With either of the last two, the confirm does not
  ask. It is an app setting, kept once for the app [my call]: it is the person's preference about a question the app
  asks.
- **The app measures the chat** from the rows it holds, with the same line form the daemon builds (one function in
  the core crate), so the confirm can ask before anything is sent. A transcript the chat gave up reading whole
  (section 3 of the native chat design) counts as long.
- **4a builds inline only.** The file needs the placement outside the tracked tree that attach needs, in every
  isolation, so it is built once attach's placement exists. Until then a long chat's confirm says "The last 128 KiB
  of this chat will be handed to the new session." and asks nothing, and the setting shows only its inline value.
- **The file, when it exists** [my call, for that plan to confirm]: the whole chat in the same line form, written
  where attach puts files. The prompt names the file and still carries the chat's last 16 KiB inline, so the new
  session starts with the latest messages before it reads the rest.

**The marker.** A new nullable column, `agents.handover`: `inline` or `file` while a handover is owed, null when none
is. It says only that a handover is owed, and in which form. What the handover holds is decided when it is built
(below), not when the marker is set.
- A switch sets it, and a move's take-in sets it, to the form the person chose.
- The next turn that starts a session builds its prompt from the handover and the person's message. The marker is
  cleared in the same write that saves the new session's id. So a restart, or a first turn that fails before a
  session exists, leaves it owed.
- A retry after such a failure hands over the failed attempt too (its message and its failure line), because the
  handover is built from every row before the message being sent.
- A null session id alone is not the marker: a new agent has one too.
- The sign-in folder reset (`forget_in`) sets it to `inline` in the same statement, so those agents get the handover
  too [my call]. It adds no divider: that change already has its own sentence in Settings.

**The prompt** (built by the daemon; never stored; never logged):
```
This conversation continues from an earlier session. You are now running as {program}, in {place}.
{Earlier work: branch {branch}, kept in {where}. | Earlier work stays in {the folder}.}
The conversation so far follows. Lines are "User:", "Assistant:" or a tool line.
[N earlier lines omitted]
User: …
Assistant: …
Tool: Edit: src/lib.rs
[Switched here from Claude Code in a worktree.]
User: …
---
{the person's message}
```
- **Its rows:** every row before the message being sent, in `seq` order, as a line each:
  - user and assistant text as stored;
  - a tool row as its plain line;
  - with the response cards, a non-text row as its plain line, but no thought;
  - an earlier switch's divider as a bracketed line.
- **Its bound,** inline: 128 KiB in all [my call], cut at its start on a line boundary, with the omitted-lines marker, as
  `seed_from_transcript` cuts. The rows were already masked when stored.
- **The person's message** follows the last `---` unchanged, and is stored as typed.

## 7. A switch on the same runtime (program, sign-in, isolation, sandbox)

**The route** [my call]: `POST /v1/agents/{id}/switch`, with
`{ "program"?: AgentProgram, "sign_in"?: …, "isolation"?: Isolation, "sandbox"?: AgentSandbox | null, "handover"?: "inline" | "file" }`.
It answers with the updated `Agent`, and publishes `agent_updated` and the divider's `message_appended`.
- A field left out keeps its value. A body that changes nothing answers the agent unchanged and stores no divider.
- `sign_in` names one of this runtime's sign-ins of the agent's (new) program, by the id the limits and usage design
  gives a sign-in. On a program change with no `sign_in`, the agent takes that program's default sign-in. A sign-in
  of another program is refused (400 `sign_in_not_for_program`). The field exists once that design's plan has given
  agents a recorded sign-in (section 13).
- `handover` is the form the person chose (section 6), and `inline` when left out. A daemon that cannot place a file
  yet refuses `file` with 400 `handover_file_unavailable`.
- It is bounded like a create (the long-operation total), because a container's or sandbox's place can take
  minutes.
- The app makes a change at once, when a dropdown changes [my call]. That matches plan 3's model and thinking, which
  also write the agent when changed. The dropdown always shows the agent's record.

**What is checked** before anything changes, in this order:
1. The agent exists and is open.
2. It takes a new reservation, `Slot::Switching`, for the whole switch. A turn, a close, a delivery, a clean-up or a
   sign-in change already running refuses it with `turn_in_progress`. While the switch runs, a message is refused the
   same way.
3. The target combination (program, isolation, sandbox, on this agent's repository) is checked **by the same
   functions a create uses**, with no second copy:
   - the isolation fits the repository (`new_agent_isolation`): a repository with git is never a folder agent's, and
     a plain folder is never a worktree's or a container's;
   - the program is usable (`Unusable::for_message`);
   - a container needs Claude Code, source control, a remote, a ready engine and a sign-in given as a variable;
   - a sandbox's `guards` must hold the isolation and its `wraps` the program, and its sign-in must be a variable;
   - a sandbox cannot wrap a container (`sandbox_not_for_container`).
   Each refusal answers with the code and sentence a create would give. So the isolation dropdown offers, for a
   repository with git: Worktree, Container, and a worktree in either sandbox. For a plain folder it offers Folder,
   and a folder in either sandbox.
4. **An agent working on an intent switches like any agent** [decided, decision 291]. Its brief and its intent's
   program are rewritten with the switch (step 2), because:
   - its brief was written for its place: a container's says the owner delivers its branch, and a worktree's says it
     opens its own pull request;
   - the queue's holds and a retry read the intent's program, not the agent's.
   It never moves to another runtime (section 8).
5. The old place's work is checked (below). Work the new place cannot get refuses the switch with
   `undelivered_work`, close's code.

**The work.** What the new place starts from [my call]:

| From → to | The new place starts from | The old place |
|---|---|---|
| Program change only | the same place | unchanged |
| Worktree → worktree in Strands Box | the same worktree (Strands Box works in place). Strands Box grants only a branch with a folder of its own (`agent/<hex8>/<name>`), and an ordinary worktree agent's is `agent/<name>-<hex8>`. So entering, the daemon makes the boxed form at the same commit and switches the worktree to it; the old branch is left as it is | unchanged |
| Worktree in Strands Box → worktree | the same worktree, on its boxed branch | unchanged |
| Worktree → worktree in Docker Sandboxes | a sandbox cloned from the agent's branch on this computer (its own copy) | the worktree, once clean, is removed and its branch stays: the sandbox's work is copied back to the branch only while no worktree has it checked out |
| Worktree in Docker Sandboxes → worktree | a worktree on the agent's existing branch, to which the sandbox copied its work back after each turn | the sandbox is removed |
| Worktree → container | a clone of the remote, on the agent's branch | the worktree, once clean, is removed; its branch stays |
| Container → worktree | a worktree on the agent's existing branch, fetched from the remote after the switch's push | the volumes are removed |
| Folder ↔ folder in either sandbox | the same folder (Strands Box works in place; Docker Sandboxes mounts it) | unchanged; a sandbox left is removed |
| A change of sandbox | leaving the one, then entering the other, as above | as above |

Folder against worktree or container is never offered (step 3). A worktree made on the way back is added on the
agent's existing branch, not a new one, which `create_worktree_with` refuses today (`BranchExists`); the plan adds
that form.

- **Uncommitted changes** in a worktree, a container or a sandbox that the new place would not see refuse the switch:
  "This agent has changes it has not committed. Ask it to commit them, then switch." The daemon never commits for
  the agent.
- **Work leaving a container** (for a worktree, or for another runtime) is pushed by the switch, with Deliver's own
  push: the container's scoped token, to its host, no pull request. It runs only after the person confirms the
  switch (section 9) [decided, decision 289, answer 1]. A push that fails refuses the switch with the push's
  sentence.
- **Work leaving this computer's worktree** (for a container, or for another runtime) must already be on the remote.
  The daemon does not push with the person's own git setup: a worktree agent can rewrite `origin` in the shared
  repository configuration (decision 177). The daemon fetches the branch and compares it. A branch with commits the
  remote lacks refuses the switch: "This agent's branch has commits that are not pushed. Ask it to push them, then
  switch."
- A folder agent's changes are never checked: the folder is the person's own, and the agent's changes cannot be told
  apart from theirs. A folder agent's place never changes, so nothing of its work is left behind.
- **Keeping the branch's name** across a switch means a pull request already opened from it stays the agent's.
  Entering Strands Box is the one case that changes the name. The divider then names both branches, and a pull
  request opened from the old name stays on the old name [my call]. Nothing on the agent records an open pull
  request today (`delivery` is a container's last push), so nothing can refuse it.

**The steps**, once everything is checked:
1. Prepare the new place, with the code that makes a new agent's place (`place_new_agent`, `create_container_agent`,
   `make_sandboxed_agent`), from the start point in the table.
2. In one transaction:
   - write the agent's new program, sign-in, isolation, sandbox, worktree path and branch;
   - clear `harness_session_id`;
   - on a program change, clear the agent's model and effort (plan 3) to "Default";
   - store the divider row;
   - set `handover` to the form the person chose (`inline` in 4a);
   - for an agent working on an intent:
     - write its brief again, composed by `brief::compose` for the new place (and for the new program, should the
       brief ever name one), with `set_agent_system_prompt_append`;
     - write the intent's `program` to the agent's new program, so a retry and the queue's checks (its program
       holds) use the new program [decided, decision 291].
   The next turn's `--append-system-prompt` carries the new brief, beside the handover in its prompt.
3. Release the old place as close releases it, where the table says so. This is best effort and logged by agent id.
   A failure is left to the sweeps that already clear a failed create's or a closed agent's place.
4. Publish `agent_updated` and the divider's `message_appended`.

A place prepared in step 1 that step 2 never recorded (the daemon stopped between them) is removed by the same
sweep that removes a failed create's place.

**What else happens.**
- **The old session** is never resumed again. Its id is kept in the divider's part. Its files stay where the program
  keeps them (the sign-in folder, or the machine's own), except a container's home volume, which goes with the
  container.
- **Sign-ins** [decided, decision 295]: the agent uses the sign-in the person picked in the program dropdown (a
  program and sign-in pair), else its program's default sign-in on this runtime. The switch makes and changes no
  sign-in: they are added and labelled in Settings, per runtime.
- **A sign-in switch** (same program, another of its sign-ins) is a switch like a program's: a fresh session, handed
  the chat so far. The program's session is kept under its sign-in (Claude Code's in that sign-in's own folder), so
  the old session cannot be resumed under the new one anyway. The place, model and effort stay. Its first use is
  moving off a subscription that hit its usage window.
- **Limits:** this daemon's. The usage rows already recorded stay as they are. Limits, usage and holds are kept per
  sign-in as the limits and usage design makes them, so the new sign-in's own hold applies.
- **Mode** (plan 2): if the new program or sandbox does not offer the composer's mode (agy offers Agent only; Strands
  Box refuses Ask and Plan), the composer moves to Agent and says so under the box [my call].
- **Model and effort** (plan 3): reset to "Default" by a program switch, because each program has its own list. An
  isolation switch keeps them.
- **Attachments** (plan 6) stay where they were put. The handover keeps their names, and the person attaches again if
  the new place needs them.
- **Artifacts** (the cards' resource links) point into the place where they were made. Once that place is released,
  opening one says the file is no longer there (the document tabs plan) [my call].
- **The to-do card** is keyed by session, so the new session starts its own list.

## 8. A move to another runtime

**It needs the app connected to both runtimes at once**, and the Agents list of the whole Workspace (B3 plans 3 and
4: D21, D22). Until those are built, the runtime dropdown is not offered. Plan 4b comes after them (section 13).

**Before it starts**, the app checks, and greys out what fails with its reason:
- The new runtime is connected.
- The agent works on no intent. An agent working on an intent may switch program and isolation (section 7, step 4),
  but it never moves to another runtime: its intent stays on its own runtime (D16, decision 291).
- **The repository.** The person picks one of the new runtime's repositories (D15: the same project on two runtimes
  is two repositories). The app lists that runtime's repositories, and a runtime with none is greyed out: "Add this
  repository on build box first."
- The program and isolation the agent will have there pass that daemon's checks. The person may change them in the
  same step: "Move to build box" offers the program and isolation that runtime has, with the agent's current ones
  preselected where offered.

**The steps**, driven by the app, with routes of my own naming [my call; the plan may rename]:
1. **Old runtime, `POST /v1/agents/{id}/move-out`.**
   - It reserves the agent (`Slot::Switching`) and runs section 7's work checks for the agent's place. Here the work
     must reach the new runtime through the remote:
     - a container's work is pushed with Deliver's push, after the person confirms (decision 289);
     - a worktree's branch must already be on the remote;
     - uncommitted work refuses the move;
     - a plain folder's work stays in that folder, since a folder has no remote.
   - It sets a new persisted column, `moving_out_at`. While that is set the agent refuses messages, switches and
     closes, other than the move's own, with 409 `agent_moving` ("This agent is moving to another runtime.").
   - It answers with the record to carry: name, colour, program, isolation, sandbox, branch, delivery, model and
     effort.
2. **The app reads the transcript** from the old runtime with the routes it already has, as whole rows.
3. **New runtime, take-in.**
   - `POST /v1/agents/move-in` carries the id, the record, the chosen repository, the target program, isolation and
     sandbox, the handover's form, and the two runtimes' names for the divider. The daemon makes the place from the agent's branch
     fetched from its repository's remote (a plain folder: the folder as it is). It stores the agent in a new state,
     `arriving`, which refuses messages.
   - `POST /v1/agents/{id}/move-in/rows` takes the rows in batches of at most 4 MiB. Each row keeps its id and `seq`,
     and a row the daemon already holds by id is skipped.
   - `POST /v1/agents/{id}/move-in/finish` stores the divider, sets `handover` to the chosen form, makes the agent live and
     publishes `agent_created`.
4. **Old runtime, `POST /v1/agents/{id}/close` with `{ "moved": true }`.** It closes the agent as moved, releases its
   place as close does (after step 1's checks, nothing undelivered is left) and clears `moving_out_at`. The
   `agent_closed` event carries `moved: true`.

**In the app**, during and after a move:
- `agent_closed` with `moved: true` does not close the tab.
- The tab and its chat session move to the new runtime's link. The `seq`s are the same, so the chat's
  `whole_through` mark stays true, and its next read asks the new daemon after it.
- Section 3 of the native chat design assumed one daemon per tab. A move is the one change of daemon a tab sees, and
  it keeps every `seq`.

**Recovery.**
- Before step 1, the app writes the pending move (the agent, both runtimes, the repository chosen) to the
  Workspace's `app-state.json`, and it removes the entry after step 4.
- On every `Connected` of both runtimes, a pending move is finished or undone:
  - The new daemon holds the agent live: do step 4.
  - It holds the agent `arriving`: resume step 3 from its last `seq`.
  - It does not hold the agent: cancel with `POST /v1/agents/{id}/move-out/cancel` on the old daemon, which clears
    `moving_out_at` and the reservation.
- If the app's file was lost, the old runtime's agent shows "Moving to another runtime" with **Cancel the move**, and
  an `arriving` agent shows **Remove** [my call].

**Moving back** to a daemon that still holds the agent closed as moved reopens that row. The record is rewritten, the
rows it holds (by id) are kept, the newer ones are added, and the name and colour are checked as in section 5. If
the id is open there, the move is refused (`agent_exists`); that is not reachable without a bug.

**What stays behind**, never moved or added up:
- the old daemon's usage rows and token counts for this agent, and its sandbox records;
- the old runtime's sign-ins, limits and holds.

The new runtime counts the agent from its take-in on.

## 9. What the transcript and the composer show

**The divider.** A stored row: `role: tool` with its plain line, `kind: switch` and a part (the cards' columns,
decision 278).
- The part holds what changed, before and after:
  - the program;
  - the sign-in's label (never an email);
  - the isolation, with its sandbox;
  - the runtime's name, given by the app on a move;
  - the old session's id.
- It is drawn as a full-width hairline with centered, muted text. The text says only what changed, with what it was
  before, in that order, then the session line:
  - "Switched to agy (was Claude Code)."
  - "Switched to Claude Code · Max (work) (was Max (personal))."
  - "Moved into a container (was a worktree)."
  - "Moved to build box (was This computer)."
  - Then "A new session starts here, handed the chat above."
- `role: tool` keeps the divider out of intents' seeds, the React page and polish.
- **It depends on the cards' columns.** `feat/chat-composer` has no `kind` or `part` columns until cards plan 1 is in
  `main`. Plan 4a takes `main` after cards plan 1 merges [my call]. If cards plan 1 has not merged by then, plan 4a
  waits for it rather than adding a second `kind` column.

**The bottom row** [my call for the layout]:
- In order: mode, program, model, thinking, runtime, isolation, send.
- The runtime dropdown shows only when the Workspace has two or more runtimes, as the runtime selector does.
- When the row is too narrow, runtime and isolation fold into one dropdown, "build box · Container ▾", with two
  groups.
- **Program: program and sign-in pairs, from the agent's runtime alone** [decided, decisions 289 and 295: "each
  runrime has their own list of availble programs/suscriptions"; "yes allow several subscriptions per program per
  runtime"]. Never another runtime's.
  - **One entry per sign-in**: a runtime may hold several sign-ins of one program, subscriptions and API keys alike.
    So the list has an entry for each, for example "Claude Code · Max (personal)", "Claude Code · Max (work)" and
    "agy · Google". The entries are read from that runtime's daemon (`GET /v1/programs` and its sign-ins, as the
    limits and usage design shapes them). A program with one sign-in has one entry.
  - **The label** is the one the owner gave the sign-in. With none, it is the account's plan as the last check read
    it ("Max"). The account's email is never shown (the coordinator's ruling). With neither label nor plan, it says
    how the program signs in ("this computer's sign-in") [my call].
  - **Choosing an entry of the same program** switches the sign-in: a fresh session, handed the chat (section 7).
    Its first use is moving off a subscription that hit its usage window. **Choosing another program's entry**
    switches program and sign-in at once.
  - **The model behind it** is designed in `.superpowers/roadmap/drafts/2026-12-11-limits-and-usage-design.md`
    (decision 294, being written). Each agent records its sign-in. Each program has one default sign-in per runtime,
    used for a new agent and an intent. Limits and usage are kept per sign-in. Until that design's plan is built,
    a runtime holds one sign-in per program, as today, and the list has one entry per program (section 13).
  - **A runtime switch (4b) lists the new runtime's pairs.** Its sign-ins never move, and the agent takes one of the
    new runtime's sign-ins.
  - **Greyed out, with the sentence as the tooltip:**
    - a program that is not usable (missing, too old, signed out, turned off, no adapter);
    - a sign-in that is signed out;
    - for a container or sandbox agent, a sign-in that is not given as a variable (create's check).
  - **A held sign-in stays choosable** and shows its hold, for example "Claude Code · Max (personal), paused until
    3:00 PM". The hold belongs to that runtime and sign-in, and it is temporary. The next message's refusal says when
    it lifts [my call, kept after the owner's answers]. Its neighbour in the list, "Claude Code · Max (work)", is the
    way off it.
- **Isolation:** Folder, Worktree, Container and the sandboxes, with the words and rules of the New agent choice
  (`isolation-in-the-app`). One not offered for this agent's repository, program or runtime is greyed out with its
  reason.
- **Runtime:** the Workspace's runtimes with their states. One that is not connected is greyed out ("not
  connected").
- **Disabled together**, with the reason as a tooltip, while:
  - a turn runs, or a send is pending (section 3 of the native chat design);
  - the transcript's first read has not answered;
  - the app is not connected;
  - a switch is running.
  While a switch runs, its dropdown says "Switching…", and Send is off.
- **The confirm.** A switch that pushes or removes a place asks first [decided for the push, decision 289; my call
  for the rest]. So does a switch of a chat longer than 128 KiB, while the handover setting is "Ask each time"
  (section 6). A small confirm under the dropdown says what the switch will do, for example "Switching to a
  worktree pushes this agent's branch and removes its container.". When asked, it adds the handover choice. It has
  **Switch** and **Cancel**. Any other switch, such as a program change or a sandbox added in place, applies at once.
- **A refusal** shows its sentence under the composer, as a send's refusal does, and the dropdown goes back to the
  agent's value.

**The header**: the program's name follows the switch. With two or more runtimes in the Workspace, the dim line also
names the runtime [my call].

## 10. What is refused

| Case | Where | Answer |
|---|---|---|
| A turn, close, delivery, clean-up, sign-in change or another switch is running | daemon | 409 `turn_in_progress` (the app greys the row first) |
| The agent is closed | daemon | 409 `agent_closed` |
| The agent is moving | daemon | 409 `agent_moving` |
| The program is not usable here (missing, too old, signed out, turned off, no adapter) | daemon; greyed out in the app | 409 `program_unavailable`, the program's sentence |
| A sign-in of another program, or one this runtime does not hold | daemon | 400 `sign_in_not_for_program` |
| A sign-in that is signed out | daemon; greyed out in the app | 409, the sign-in's sentence (the code the limits and usage design gives it) |
| The handover as a file, before its placement exists | daemon; not offered in the app | 400 `handover_file_unavailable` |
| The isolation or sandbox cannot run this program, or this repository cannot have it | daemon (create's checks); greyed out in the app | create's codes: `container_unavailable`, `sandbox_unavailable`, `sandbox_program_unsupported`, `sandbox_not_for_container`, and the rest |
| A container or sandbox, with no sign-in given as a variable | daemon | `container_sign_in_needs_token`, `sandbox_sign_in_needs_variable` |
| Uncommitted work the new place would not see; a worktree's commits not on the remote; a container's push that fails | daemon | 409 `undelivered_work`, with its sentence |
| A runtime that is not connected | app | greyed out, "not connected" |
| The new runtime has no repository, or the agent's branch is not on its remote | app; daemon at take-in | greyed out; 409 `branch_not_on_remote` |
| An agent working on an intent, to another runtime (its program and isolation may switch) | app and daemon | 409 `agent_has_intent` |
| A daemon too old for the route | app | 404, reported as for plan 3's route |

A held program (`program_held`) can be chosen, as section 9 says. A signed-out one cannot: it is greyed out in the
app, and the daemon refuses it with `program_unavailable`, as a turn would be refused.

## 11. Every daemon and wire change, together

| Plan | Change | Wire |
|---|---|---|
| 4a, program and isolation | `POST /v1/agents/{id}/switch`; `Slot::Switching`; `agents.handover` (a migration; `inline` only in 4a, `file` once attach's placement exists); the handover prompt in the turn; `forget_in` sets the marker; `sign_in` in the route, once the limits and usage design's plan records an agent's sign-in; the `switch` row kind and its part; a worktree added on an existing branch; the Strands Box branch rename; the branch compared with the remote; Deliver's push run by a switch; for an intent's agent, its brief composed again and the intent's `program` written | new route: 404 on an older daemon; the new kind's part in the contract |
| 4b, runtime | `move-out`, `move-out/cancel`, `move-in`, `move-in/rows`, `move-in/finish`; `agents.moving_out_at` and a closed-as-moved mark (a migration); the `arriving` state; `close` with `moved`; `agent_closed.moved` | new routes; `PROTOCOL` +1, because an older app would close a moved agent's tab |

- The migration numbers are the next free ones when each plan is written (decision 287 hands out `0022` and
  `PROTOCOL` 20 to the composer's first daemon change).
- Each wire change regenerates the contract with `cargo contractgen`.

## 12. How it is tested

Every test uses the fake harness, a fake engine and fake sandbox tools. None runs a real program, `git` push, engine
or second machine.
- **The handover:**
  - built from rows of every kind, in order, with the thought left out;
  - cut at the start at the bound, on a line boundary, with the marker;
  - the person's message last and unchanged, and stored as typed;
  - never written to a log line.
- **The marker:**
  - cleared only with the new session's id;
  - kept across a daemon restart, and after a first turn that fails before a session; the retry's handover holds
    the failed attempt's rows;
  - set by `forget_in`.
- **The switch:**
  - each refusal in section 10, with nothing changed after it;
  - each row of section 7's table, against a fake engine and fake sandboxes, including a round trip (worktree to
    container and back) and the Strands Box rename;
  - a worktree whose branch has commits the remote lacks is refused, with nothing changed;
  - a no-op body stores no divider;
  - `handover: "file"` refused with `handover_file_unavailable` until the file form is built;
  - model and effort are reset by a program switch only;
  - a message during a switch is refused.
- **The move** (two in-memory daemons and the app's headless shell):
  - the whole sequence;
  - the app stopped after each step, and recovery on the next `Connected`;
  - a move back that reopens the row;
  - a name taken on the new daemon;
  - an agent with an intent refused.
- **An agent working on an intent** (fake harness):
  - a program or isolation switch is allowed;
  - its stored brief becomes the one `brief::compose` gives for the new place, in the same transaction;
  - the intent's `program` follows, and the queue's program-hold check and a retry read the new program;
  - a switch to a program with no adapter (Codex today) is refused, with nothing changed.
- **A sign-in switch** (fake harness, with that plan's recorded sign-ins):
  - another sign-in of the same program: the session cleared, the handover owed, the divider naming both labels;
    the place, model and effort kept;
  - the next turn runs under the new sign-in's environment;
  - a program change with no `sign_in` takes the program's default sign-in;
  - a sign-in of another program refused with `sign_in_not_for_program`.
- **The app:**
  - the row's greyed states and tooltips;
  - the program entries built from a runtime's programs and sign-ins: one entry per sign-in (two of one program
    shown as two); the label, plan and choice fallbacks; a signed-out sign-in greyed out; a held one choosable with
    its hold; no email shown;
  - the confirm: asked for a push or a removed place; for a long chat only while the setting is "Ask each time";
    the app's measure of the chat equal to the daemon's line form for the same rows;
  - the divider drawn;
  - a refusal's sentence, with the dropdown going back;
  - the tab, draft and chat surviving a move, with the next read asking after `whole_through`.

## 13. The plans, in order

The order is the owner's (decision 289): 4a, then 4b.

1. **4a: program and isolation** (sections 5 to 7 and 9), after native chat plan 3 (model and thinking), and after
   cards plan 1 is in `main`.
   - With only Claude Code usable on `main`, its program switch is built and tested with the fake harness. It does
     its real work once agy merges, then Codex's adapter (which the owner wants as a target, decision 291) or
     Copilot's.
   - Isolation switching works from the start.
   - **The sign-in switch depends on the limits and usage design's plan** (decision 294,
     `.superpowers/roadmap/drafts/2026-12-11-limits-and-usage-design.md`): an agent's recorded sign-in, a default
     sign-in per program, and limits and usage per sign-in. Program and isolation switching do not wait for it.
     Until it is built, the dropdown has one entry per program (that runtime's one sign-in), and `sign_in` is not
     yet in the route. If 4a is built first, the sign-in switch is its last task, done once that plan merges.
   - The handover is inline only. Its setting and confirm offer the file once attach's placement exists (section 6).
2. **4b: runtime** (section 8), after B3 plans 3 and 4 (every active runtime connected at once, and the Workspace's
   lists).
3. **The handover as a file**, after native chat plan 6 (attach) gives it a placement in every isolation. It adds the
   file form, the setting's third value, and the confirm's choice.

## 14. Calls the designer made (to check while reading)

- Approach A: the agent's record moves, keeping its id. The old daemon keeps a closed copy.
- No summary as the handover. Inline, cut to 128 KiB. The file keeps the last 16 KiB inline as well.
- The handover setting is the app's, kept once, with "Ask each time" as its default. The app measures the chat
  itself.
- A switch applies when the dropdown changes, not at the next send. A switch that removes a place asks first, as one
  that pushes does by the owner's answer.
- The work table in section 7:
  - the daemon never commits;
  - a clean worktree is removed when its work moves into a container or Docker Sandboxes, and its branch stays;
  - entering Strands Box renames the branch into its boxed form.
- Work leaving this computer must already be pushed. The daemon never pushes with the person's own git setup.
- An agent working on an intent never moves to another runtime (the owner's rule, D16, decision 291). Its brief is
  composed again for the new place in the switch's own transaction.
- The sign-in folder reset gets the handover marker too.
- A held sign-in can be chosen. A signed-out one cannot.
- With neither a label nor a plan, a sign-in is named by how it signs in.
- A program change with no sign-in chosen takes the program's default sign-in.
- The bottom row's order and its folding; the header naming the runtime.
- The routes' names and the 4 MiB take-in batches.
- On a lost app file, Cancel the move and Remove.

## 15. The owner's answers (decisions 289, 291 and 295)

1. **A container's work is pushed by the switch**, with Deliver's push and no pull request, after the person
   confirms. A worktree's branch must already be pushed (the daemon never pushes with the person's own git setup),
   uncommitted changes refuse the switch, and the daemon never commits (section 7).
2. **How much chat the new session gets is the person's choice:** "can this be configurable - or asked when
   atempting". When the chat is longer than 128 KiB, the confirm asks between the last 128 KiB inline and the whole
   chat as a file, and a setting holds the default. The file comes once attach's placement exists; 4a is inline only
   (section 6).
3. **"each runrime has their own list of availble programs/suscriptions"**: the program dropdown lists the agent's
   runtime's own program and sign-in pairs, and never another runtime's (section 9; item 6 below).
4. **Order:** program and isolation switching first (4a), runtime switching after B3 plans 3 and 4 (4b) (section
   13).
5. **An agent working on an intent may switch its program or isolation, like any agent** (decision 291, amending
   289 item 4). The owner's words: "yes program can change - so i may want to change from claude opus to codex".
   - The switch rewrites the agent's brief for the new program and place.
   - The intent's program follows, so a retry and the queue's checks use the new program. The coordinator chose
     this between the two variants and told the owner.
   - It never moves to another runtime (D16): 409 `agent_has_intent`.
   - **Codex** is a target the owner wants. It has no adapter yet, so a switch to it is refused (`program_unavailable`,
     "no adapter") until its adapter exists. That adapter joins the roadmap after agy's, and no real Codex run
     happens without the owner's word (section 7, step 3; section 13).

6. **Several sign-ins per program per runtime** (decision 295, reversing 62; decision 292's reading withdrawn). The
   owner's words: "yes allow several subscriptions per program per runtime".
   - Subscriptions and API keys alike. Each sign-in has its own label, limits and usage.
   - Each agent records its sign-in, and one sign-in of each program is its default for a new agent and an intent.
   - The dropdown lists program and sign-in pairs, for example "Claude Code · Max (personal)" and "Claude Code · Max
     (work)". A switch between two sign-ins of one program is a switch like a program's: a fresh session, handed
     the chat (sections 7 and 9).
   - The model is designed in the limits and usage design (decision 294), and 4a's sign-in switch waits for its plan
     (section 13).
