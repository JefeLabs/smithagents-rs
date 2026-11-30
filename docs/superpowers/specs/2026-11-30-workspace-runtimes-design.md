# A Workspace and its runtimes (Design)

Status: draft for the coordinator's approval, 2026-11-30.
Part B3 of "Roadmap after folder mode (2026-11-28)" in
`2026-11-23-smithagents-architecture-design.md`, moved ahead of the other
undesigned parts on 2026-11-30.
Plans: four, listed under "The plans".

Legend: **[owner]** = the owner's own words, with their date. **[direction]**
= asked by the owner as a question, recommended by the coordinator, not
confirmed by the owner. **[built]** = as the code on `main` has it (commit
d741a90). **[designer]** = the designer's decision, not the owner's words:
each one is numbered (D1, D2, …), has its reason and its cost if wrong, and
is listed again at the end for the owner to verify. **[ruling]** = the
coordinator's ruling after the builder check: on 2026-11-30 a builder read
this design to plan from it and named six things it would have had to
guess; the coordinator ruled on each (D46 to D51).

## Intent

The owner ran the app built from `main`, looked at the Workspaces page and
said the Workspace is misrepresented. What is built treats a Workspace as a
thing that runs in one place: the New form asks "Where it runs", every
Workspace shows "This computer" under its name, and the guide has a chapter
called "A Workspace on another machine".

The glossary says otherwise, in the owner's words. A Workspace is the
grouping the owner makes in the app, and it lives where the app is
installed. Where work runs is a **runtime**: a destination where a daemon
runs and manages its agents, which is this computer or a machine that was
added. A Workspace has one or more of them.

This design makes the product say that and then do it. First the words, the
app's model and the file's shape, with one runtime per Workspace, so that
nothing the app says is false. Then several runtimes in one Workspace: a
Runtime selector under the Workspace selector, every runtime connected at
once, and the lists of the whole Workspace with each row marked by its
runtime.

It is written now because two parts would otherwise be built on the wrong
frame: the screens of the install over SSH (B1's third plan), which are
really "add a runtime on another machine", and the runtime providers (B2),
each of which creates a runtime.

## The owner's words

These bind the design. Where a line below is a reading, it says so.

- 2026-11-27: "Workspace is the logical name for the grouping of" its
  runtime, "dashboards, repos, agents, agents queued, routines etc."
- 2026-11-29: a Workspace is "the logical grouping" of its runtimes "(local
  runtime and/or remote runtimes) and their agents". Asked which word the
  app shows, the same day: "i like runtime". So the word is **runtime**
  everywhere, and the grouping is always a Workspace. (Both sentences are
  quoted around the owner's earlier word for a runtime, which that answer
  replaced.)
- 2026-11-29: "the workspace definition lives in client", and the daemons
  live on the runtimes.
- 2026-11-29: "Under Workspace Selector(dropdown) on the top left; i expect
  Runtime Selector of configured runtimes(if workspace has two or more
  active runtimes they should be shown."
- 2026-11-29, on whether each runtime groups its own Agents and Queued
  lists: "should i just keep those int their root level list and just denote
  them to associate each agent to a runtime". Asked as a question. The
  coordinator recommended yes. Not confirmed: **[direction]**.
- 2026-11-29: "Also the resource display on footer should be listed in
  runtime info area not on app shell".
- 2026-11-29: "we can display info about each rntime as a onHover pop over".
- 2026-11-29, on sign-ins: "deamon is limited to one per type of each";
  "each deamon can have one sign-in of claude, agy and codex".
- 2026-11-30, at the Workspaces page: "i think workspace might be
  misrepresented. Thou workspace infomation is stored at runtime, the
  workspace is logically oriented where the client app is installed. and
  runtime are are defined on this(where client is install) or runtime times
  are added running on different locations".
- 2026-11-30, later, in answer to two sentences the coordinator put to the
  owner as guesses: "both guesses are right, continue". The two sentences:
  creating a Workspace asks for a name and its first runtime, with this
  computer as the default; and a Workspace's card lists its runtimes,
  instead of showing one place. Both are the owner's decisions from then on
  (D32 and D45).
- 2026-11-30, after reading a summary of this design: "THer should be
  workspace selector where only one is shown at a time; and for a workspace
  there can be one or more runtimes which are destinations where deamon runs
  and manages n amount agents". Two things are the owner's by it. The shell
  shows one Workspace at a time, chosen with the Workspace selector: as
  built, and nothing in this design shows the contents of two Workspaces at
  once. And the definition of a runtime: a destination where a daemon runs
  and manages its agents, of which a Workspace has one or more (section 1).

Rules the owner set earlier that bind it too: each daemon owns its limits,
never shared or summed across runtimes; an agent's isolation has three
strategies (a folder, a worktree, a container), an agent in a container is
never a runtime, and a container that holds a daemon is a runtime of its
own; runtime providers are planned (a container on this computer, Coder,
RunPod, Thunder Compute), each its own plan; three agent programs (Claude
Code, agy, Codex); the owner has several subscriptions and wants isolated
runtimes to use their own assigned sign-ins.

## Goals

- Every sentence the app, the guides and the code's comments say of a
  Workspace or of a runtime is true under the glossary. None says that a
  Workspace runs on, is on or moves to a machine.
- The app's list holds, for each Workspace, an ordered list of one or more
  runtimes. Today's list is read with no loss and without being rewritten.
  A file the new app wrote is never set aside by an older app, and an older
  app that saves it drops nothing.
- The first plan already fixes what the owner saw, with one runtime per
  Workspace.
- After it: the owner adds runtimes to a Workspace and removes them; a
  Runtime selector sits under the Workspace selector; every active runtime
  of the open Workspace is connected at once; the Agents and Intents lists
  are the Workspace's, each row marked with its runtime **[direction]**; a
  runtime's readings, holds, connection and version show in a popover
  **[owner]**.
- Each runtime keeps its own limits, sign-ins, secrets, queue and settings.
  Nothing the owner said is per daemon is shared or added up.
- No change to what a daemon does, to the wire or to the database. The
  first plan rewords a few of the daemon's sentences (D49), and nothing else
  of it changes.
- The install over SSH, the runtime providers, the sign-in service and the
  agent programs each have a stated place to plug in.

## Non-goals

- Anything that spans runtimes inside a daemon: one queue for a Workspace,
  work placed on "any runtime", work spread by the product, a dependency
  between intents of two runtimes, anything moved from one runtime to
  another.
- "The same repository" as one thing on several runtimes, and cloning (A3).
- A Workspace's definition shared with another client. Another computer's
  app has its own list.
- Two Workspaces shown at once **[owner, 2026-11-30: "only one is shown at
  a time"]**, and live status of a Workspace that is not open (B1's
  non-goal stands).
- Two daemons of one Workspace started natively on this computer.
- Copying limits, secrets, plugins or repositories from one runtime to
  another: a new runtime's daemon starts empty, as a new Workspace's does
  today.
- Creating machines (B2), and a container per agent (B4).
- Stopping or deleting anything on a machine when its runtime is removed.
- Upgrading several runtimes' daemons in one step.

## Anti-goals

- A sentence that says a Workspace runs on, is on or moves to a machine.
- A number added up across runtimes that the owner said is per daemon: a
  limit, a budget, a token count, a machine's reading, a plan's window, a
  count of sign-ins.
- Work that waits in the app. A queue kept by the app would stop when the
  app closes, which is the failure the rewrite exists to end.
- A command that reaches another runtime than the one its row names.
- The list written so that an older app sets it aside, or loses a runtime
  when it saves.
- One runtime that cannot be reached hiding, stalling or greying out the
  work of the others.
- A token or a fingerprint on the app's disk (B1's anti-goal stands).
- A test that runs a real `ssh`, agent program, `gh` or `mise`, launches the
  app, or leaves the loopback interface.

## Constraints (what is built)

- **One runtime per entry of the list.** `crates/app/src/workspaces.rs`
  reads `<app home>/app-workspaces.json`: `version` 1, `last_opened`, and
  `workspaces`, each `{ "id", "name", "runtime": { "kind": "local" | "ssh",
  … } }`. `Workspace` has one `runtime: Runtime` (`Local` or
  `Ssh(SshRuntime)`).
- **What an older app does with a file it does not expect** (`parse_list`,
  `parse_entry`). It sets the whole file aside, as
  `app-workspaces.json.unreadable`, and starts over with the built-in entry
  alone, when: `version` is not 1; an entry has no `runtime.kind`; or the
  entry `local` is of another kind than `local`. It keeps an entry whole,
  lists it as "Needs a newer SmithAgents" and never opens it, when its
  `runtime.kind` is one it does not know. It keeps, in its place and with
  its value, every key it does not know: at the top of the file, on an entry
  and inside its `runtime`. Launching writes nothing.
- **The built-in entry.** `local` always exists, is never removed, and its
  folder and daemon home is the app home itself. Every other Workspace has
  the folder `<app home>/app-workspaces/<id>/`, which holds its app files
  (`app-state.json`, the Feedback draft) and, for a runtime on this
  computer, is the daemon's home too.
- **One Workspace open, one shell, one link, one model.**
  `crates/app/src/app_root.rs` builds one `Shell` for the open Workspace
  from a factory given `(&Workspace, &Path)`; `shell_state.rs` holds one
  `ShellModel` (`model.rs`), one `DaemonLink` (`link.rs`), the Workspace's
  name (`workspace_name`) and `workspace_is_remote`. Switching Workspaces
  drops the shell and builds the next.
- **The link names the Workspace.** `DaemonPlace::Remote { remote,
  workspace }` carries the Workspace's name "for the sentences";
  `connection_banner` says "Connecting to <workspace>…";
  `remote_failure_text` says "SmithAgents is not installed on <workspace>."
- **The texts** are constants and small functions in
  `crates/app/src/workspace_vm.rs`: `PAGE_INTRO`, `WHERE_LABEL` ("Where it
  runs"), `THIS_COMPUTER`, `ANOTHER_MACHINE`, `forward_reason_text` ("This
  Workspace always uses an SSH port-forward."), `repo_path_label`
  ("Repository path on <workspace>"), the Remove question's texts.
- **A small fix is being made beside this design** (branch
  `fix/workspace-wording`): the page's sentence, the New form's label
  ("Runtime" in place of "Where it runs") and a Workspace's line ("Runtime:
  This computer"). This design keeps its words where it says so and
  replaces them where it says so.
- **The runtime's line and its popover exist.** The Workspace card
  (`views/workspaces/card.rs`) has, under the Workspace's name, a line of its
  own, a keyboard stop, whose popover shows on hover and on focus and says
  the machine's readings and a held queue (`limits_vm.rs`,
  `RuntimeInfoVm`). The status bar (`views/status_bar.rs`) holds only the
  app's own: one message and the version.
- **A daemon knows nothing of a Workspace.** `Repo` is `{ id, path,
  source_control }`: a folder on the daemon's machine, with no name and no
  address of a host. An `Intent` belongs to a `Repo` of its daemon. The
  feedback target (`FeedbackSettings::meta_repo_id`), the agent defaults
  with the limits, the plugins with their records, `secrets.toml` and the
  queue are each one daemon's. Ids are random UUIDs made by each daemon
  (`crates/core/src/ids.rs`).
- **New work already names a repository.** The New agent button
  (`new_agent_plan`) creates in the only repository, or asks which; an
  intent is made for a repository. The app remembers the repository chosen
  last in the Workspace's `app-state.json` (`last_repo_id`), with the tool of
  the bottom pane (`bottom_tool`), both of them one daemon's.
- **A link is a thread.** `DaemonLink::start` runs its own tokio runtime on
  an OS thread, with its own backoff; a remote link owns a relay on a
  loopback port and, when used, an `ssh` port-forward.
- **The wire's number** is `smithagents_core::PROTOCOL`, 6 on `main`.

## Approaches considered

### What a Workspace with several runtimes is

| | What it is | Gives | Costs |
|---|---|---|---|
| A. Peers, put together in the app | Each runtime's daemon is whole and knows only itself: its repositories, agents, queue, intents, limits, sign-ins. The app keeps the list of a Workspace's runtimes, connects to each, shows their lists as one, and sends each command to the runtime of its row. | Everything the owner asked for on 2026-11-29 and -30. No change to what a daemon does or to the wire. Every runtime keeps working with the app closed. | Nothing spans runtimes: no Workspace-wide queue, no "any runtime", no dependency across runtimes. The owner chooses where work goes. Another client has its own grouping. |
| B. A home runtime and workers | One daemon owns the Workspace's intents, dependencies and routines and hands work to worker daemons that only run agents. | One queue for the Workspace; work spread without the owner choosing. | A protocol between daemons; a daemon that holds or is handed another daemon's token (the daemon persists no credential today); a daemon that knows the grouping; the same repository identified on several machines, which needs a host (A3); the Workspace stops handing out work when the home cannot be reached. |
| C. One runtime shown at a time | The selector switches the one shell between runtimes, as the card switches Workspaces today. One link. | Small: the model and the file, and a second level of switching. | No list of the whole Workspace; a runtime that is not shown has no live state; rows cannot be marked with a runtime because only one is ever on screen. |

**Chosen: A.** It is what the owner's later words describe: the definition
"lives in client", daemons live on the runtimes, runtimes are "defined on
this" computer or "added running on different locations", and the lists are
root-level with each row marked. B is the pick recorded on 2026-11-28
("one home runtime and worker runtimes"), made before those words; it needs
every one of the things the owner has since said a daemon does not have.
This design replaces it (D5). C is not the design, but it is the second
plan: a whole and honest step on the way to A.

### The file

| | Shape | An older app | Cost |
|---|---|---|---|
| 1. Raise `version` to 2 and store `runtimes: [...]` | clean | sets the file aside and shows the built-in Workspace alone | the owner's list vanishes from an older build |
| 2. A second file beside the first | clean | reads the old file, which goes stale | two lists that drift apart without a word |
| 3. Keep `runtime` as a copy of the first of `runtimes: [...]` | one list | opens each Workspace with its first runtime; an edit there changes the copy only | two places say the same thing, with a rule for which wins |
| 4. Keep `runtime` as the first runtime itself; put the others in a new key | two keys for one list | opens each Workspace with its first runtime; keeps the new key; can still edit the first runtime | the list is in two keys; the built-in Workspace keeps this computer first |

**Chosen: 4** (D8). Today's file is already a file of the new shape, byte for
byte, so nothing is migrated and nothing is written at launch.

### The shell

| | How | Cost |
|---|---|---|
| S1. A shell per runtime, one drawn | each runtime keeps the state it has today | no list of the Workspace; chat tabs and selection are per shell |
| S2. One shell, one model and one link per runtime, the lists put together when they are drawn | a `ShellModel` per runtime, unchanged, under a thin layer that merges for the views and routes commands | every id the shell holds becomes a pair: the runtime's and the daemon's |
| S3. One model fed by several links | each agent, intent and repository tagged inside one rewritten model | rewrites the tested model; per-runtime state (connection, limits, plugins, the machine) has to be bolted back on |

**Chosen: S2** (D22). The per-daemon model stays as it is, and what is one
daemon's by nature (its connection, limits, plugins, machine) stays with it.

## The design

### 1. The words

**D1 [designer]. One vocabulary, for the app, the guides and the code.**

| | A Workspace | A runtime |
|---|---|---|
| What it is | the grouping the owner makes in this app: a name and its runtimes, and with them their repositories, agents, intents, queues and routines | a destination where a daemon runs and manages its agents; a Workspace has one or more **[owner, 2026-11-30]**. It is this computer, or another machine reached over SSH; later a container or a machine a provider made |
| Where it lives | in this app, on the computer the app is installed on | on a machine or in a container, with a daemon and that daemon's folder there |
| May be said of it | has, groups, shows; is made, opened, renamed, removed from this app | runs agents; is on a machine; is reached, connected, added, removed; has limits, sign-ins, secrets, repositories, a queue |
| Never said of it | runs on, is on, is at, moves to; "local", "remote", "SSH"; "its daemon", "its token", "its machine" | any word but "runtime" (the glossary retired the earlier one); a daemon is never called a runtime |

The **daemon** is the program on a runtime, and is named through it: "the
daemon on build box". It manages that runtime's agents **[owner,
2026-11-30]**, and nothing else does (the coordinator's reading of the same
sentence, which this design follows): the app is a client of each daemon,
and holds and decides nothing of an agent's work (D16, D37, D38). A
Workspace's runtime is one machine or container as
that Workspace uses it, with a daemon and a folder of its own there. The
same machine can be a runtime of two Workspaces: each has its own daemon and
folder there, and its own limits, as two Workspaces that both use this
computer have today **[owner, 2026-11-28: the limit "is owned by each
instance of a daemon"]**.

A phrase that describes a Workspace through its runtime is fine: "a
Workspace whose runtime is this computer", "a Workspace with a runtime on
another machine".

The owner's word "destination" defines a runtime in the glossary and the
guides. In the app it stays the name of one field, "SSH destination" (what
is typed after `ssh`), and is not a label for a runtime **[designer]**: a
form that asked for a "destination" and, under it, an "SSH destination"
would use one word for two things. The labels stay "Runtime" and "Runtime
name". Cost if wrong: two labels.

Why: one table a builder and a reviewer can hold a sentence against. Cost if
wrong: words; each lives in one constant or one function.

**D2 [designer]. What a runtime is called.** A runtime has an optional
`name` the owner gives it. Its **shown name** is that name, or by default
"This computer" for the daemon the app starts on this computer, and the SSH
destination (`dev@build.example`) for another machine. Inside a sentence the
default of this computer reads "this computer". A name is 1 to 60 characters
on one line, as a Workspace's is. Among the runtimes of one Workspace the
shown names differ: the form refuses, under the name, "Another runtime of
this Workspace is shown as build box. Give this one another name." Where a
row has room (the Workspaces page), a named runtime also shows its default:
"build box · dev@build.example".

Why: every row of every list will carry this name, so it must be short and
the owner's to choose; the default must be true without anyone typing. Cost
if wrong: an existing Workspace called "build box" with one runtime on
`dev@build.example` now reads "SmithAgents is not installed on
dev@build.example." where it read "…on build box." until the owner names the
runtime. The app never guesses a name and never writes one at launch.

**D3 [designer]. Anything that is on a machine is said of the runtime,
never of the Workspace.** The texts that change (each is one constant or one
function today):

| Today | From the first plan on |
|---|---|
| page: "A Workspace groups repositories, agents, a queue and routines with the runtime they run on." | "A Workspace groups repositories, agents, a queue and routines in this app. Its agents run on its runtime: this computer, or another machine." From the second plan: "A Workspace groups repositories, agents, queues and routines in this app. Its agents run on its runtimes: this computer, and other machines you add." |
| New form: "Where it runs" | "Runtime" (the small fix's word). From the second plan the group is captioned "First runtime", with under it "You can add more runtimes later." |
| a Workspace's row and card: "This computer" under its name | "Runtime: This computer": the runtime's own line, with its own menu on the page (see 4 and 5) |
| guide: "A Workspace on another machine" | "A runtime on another machine" |
| banner: "Connecting to <Workspace>…", "Reconnecting to <Workspace>…" | "Connecting to the daemon on <runtime>…", "Reconnecting to the daemon on <runtime>…" ("…the daemon on this computer…") |
| "SmithAgents is not installed on <Workspace>." and the other sentences of `remote_failure_text` that name the Workspace | the same sentences with the runtime's shown name |
| "… Choose another HTTPS port for this Workspace." (twice) | "… Choose another HTTPS port for this runtime." |
| "<name> runs a newer SmithAgents daemon (…). Update this app to open it." | "… Update this app to use it." |
| "This Workspace always uses an SSH port-forward." | "This runtime always uses an SSH port-forward." |
| "<host> is reached through another machine, so this Workspace uses an SSH port-forward." | "… so this runtime uses an SSH port-forward." |
| "Port <n> on <host> is answered by something other than this Workspace's daemon." | "… other than this runtime's daemon." |
| "The daemon on <Workspace> was started without HTTPS. …" | "The daemon on <runtime> was started without HTTPS. …" |
| form help: "… It answers nothing without this Workspace's token." | "… It answers nothing without its daemon's token." |
| "Repository path on <Workspace>" | "Repository path on <runtime>" |
| Edit form's refusal: "Where a Workspace runs cannot be changed." | "A runtime cannot be changed from this computer to another machine, or back." |
| "This version of SmithAgents cannot read this Workspace." | "This version of SmithAgents cannot read this runtime." |
| card's name for assistive technology: "Workspace <name>, <line>, connected" | "Workspace <name>, connected"; the runtime's line keeps its own: "Runtime: <shown name>, connected" |
| a refused repository: "That folder overlaps another repository of this Workspace, or SmithAgents' own folder." | "That folder overlaps another repository of this runtime, or SmithAgents' own folder." (the daemon's own sentence for it is in D49) |

The install over SSH adds sentences on its own branch, which the first plan
cannot reword because they are not on `main`. Those known today, each
**reworded when the install plan meets `main`** (D47):

| On the install plan's branch | When it meets `main` |
|---|---|
| "Copying the daemon to <name> failed: <last line>"; "The daemon on <name> did not stop."; "tar is not installed on <name>. SmithAgents needs it to copy the daemon."; "Only <size> free on <name>; the daemon needs <size>." | the same sentences; `<name>` is the runtime's shown name |
| "The folder of this Workspace on <name> cannot be written, so the daemon cannot be put there. Choose another folder with Edit…, or make it writable there." | "The daemon's folder on <runtime> cannot be written, so the daemon cannot be put there. Choose another folder with Edit…, or make it writable there." |
| the check's lines "Port <port> is this Workspace's daemon's." and "… Upgrade… on the Workspace's banner replaces it, after asking." | "Port <port> is this runtime's daemon's."; "… Upgrade… on this runtime's row replaces it, after asking." |
| every title and question built on `<name>` ("Installing on <name>", "Upgrade the daemon on <name>?", "Daemon log of <name>") | the same, with the runtime's shown name |

Unchanged: "Workspaces", "New Workspace", "Create Workspace", "Open", "Back
to it", "Open another Workspace first.", "This computer", "Another machine,
over SSH", the SSH fields' labels and refusals, "Needs a newer SmithAgents"
(now a runtime's line), "This Workspace is built in and cannot be removed.",
the three sentences about the list's file.

A test keeps the vocabulary. It reads every file under `crates/app/src` and
`crates/client/src` and every guide in `docs/*.md` (not `docs/superpowers/`,
which is history) and fails on any of these, whatever the case: "Where it
runs", "Workspace on another machine", "Workspace on this computer",
"Workspaces on this computer", "Workspace runs", "Workspace is on", "remote
Workspace", "local Workspace", "SSH Workspace", "Workspace's daemon",
"Workspace's token", "Workspace's machine", and, for the install's
sentences (D47), "this Workspace on" and "Workspace's banner". It reads the
daemon's own code too, by a stricter rule (D49).

Why: the owner saw three places; a sweep by hand finds the next three, a
test finds the one after. Cost if wrong: a phrase on the list that is true
somewhere has to be reworded there.

**D49 [ruling]. The daemon's own sentences count, and a daemon speaks of
itself.** A daemon knows nothing of a Workspace, so no sentence it writes
may name one. The first plan rewords them: the text only, no behaviour, no
code of an error, nothing on the wire. The rewordings and the test's rule
are **[designer]**:

| The daemon says today | From the first plan on |
|---|---|
| "A Workspace's agents are given at most 64 variables." (`secrets/agent_env.rs`) | "This daemon's agents are given at most 64 variables." |
| "Agents of every Workspace started from the same environment can read the variable this points at. Point at a variable named SMITHAGENTS_SECRET_…, a command or a provider." (`secrets/agent_env.rs`, and the test that pins it in `secrets/mod.rs`) | "Agents of every daemon started from the same environment can read the variable this points at. …" |
| "the folder overlaps another repository of this Workspace, or the daemon's home" (`service.rs`) | "the folder overlaps another repository of this daemon, or the daemon's home" |

- Two comments in `crates/server/src` name a Workspace too (`service.rs`,
  `bin/smithagentsd.rs`); they are reworded with the sentences, and the
  guide's quotations of the three (`docs/plugins.md`) follow them.
- The vocabulary test reads `crates/server/src` and `crates/core/src` and
  fails there on the word "Workspace" itself, in any case, other than in
  "Cargo workspace". Today that is the six lines above; `crates/core/src`
  has none.
- `PROTOCOL` does not change: a sentence is not something the other side
  relies on, and the app shows its own text for an error's code where it has
  one.

Why the stricter rule: in the daemon no use of the word can be true. Cost
if wrong (the coordinator's): a wider diff in the first plan, in files two
unmerged branches also touch. And (the designer's): a branch that adds a
sentence to the daemon naming a Workspace fails the full check when it
meets `main`, and rewords it then; the sign-in design's sentences ("This
Workspace's own sign-in folder …") are among them.

**D4 [designer]. The built-in Workspace of a new home is named "Main", and
the open Workspace can be renamed.** Today a list that starts over names the
built-in entry "Local", which reads as a place, and stops being true the day
a runtime on another machine is added to it. A name the file already holds is the
owner's and is never changed by the app. Today the open Workspace cannot be
edited, so an owner with one Workspace cannot rename it; a name is a label,
so "Rename…" works on the open Workspace too, and the new name shows at once
wherever the name is a label (the card, the page). A sentence about a
connection keeps the name its link was started with until that link is
started again (D48).

Why: without both, the one Workspace most owners have keeps a name that
contradicts the page it is listed on. Cost if wrong: one constant, and one
path that passes a new name into the open shell.

### 2. The model and the file

**D5 [designer]. Approach A, which replaces the "home runtime and workers"
pick of 2026-11-28.** See "Approaches considered". Cost if wrong: if the
owner wants one queue for a Workspace that spreads work by itself, that is a
later part built on this one (the list, the selector and the marked rows
stay), with a protocol between daemons; nothing built here is thrown away,
but "where new work goes" (section 6) changes.

**D6 [designer]. A Workspace has an ordered list of one or more runtimes,
never none.** The order is the order they were added in. Why: the glossary
says "one or more"; the owner confirmed that a Workspace is created with
its first runtime (D32); and an entry without a `runtime` makes an older app
set the whole file aside. Cost if wrong: a Workspace cannot be kept as an
empty shell to fill later, and its last runtime cannot be removed (D35).

**D7 [designer]. A runtime has an id of its own.** A UUID in lower case with
hyphens, made when the runtime is added, unique across the whole file. A
first runtime that carries no id has its Workspace's id (`local` for the
built-in one). The id keys the app's own state for that runtime and the rows
of the lists; it is never a folder's name and never sent to a daemon. What
the reader does with an id that repeats or cannot be used is D50.

Why: today's entries have no such id, and giving them one must not need a
write at launch; the Workspace's id is already unique and already theirs.
Cost if wrong: none seen; the rule is one function.

**D8 [designer]. The file keeps `version` 1 and each entry's `runtime`,
which is the Workspace's first runtime; the others are in `more_runtimes`.**

```json
{
  "version": 1,
  "last_opened": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
  "workspaces": [
    { "id": "local", "name": "Main", "runtime": { "kind": "local" } },
    {
      "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
      "name": "Studio",
      "runtime": { "kind": "local", "name": "Laptop" },
      "more_runtimes": [
        {
          "id": "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d",
          "name": "build box",
          "kind": "ssh",
          "destination": "dev@build.example",
          "port": null,
          "home": "~/.smithagents",
          "data_path": "auto",
          "https_port": 7443,
          "https_listen": "0.0.0.0",
          "https_address": null
        },
        {
          "id": "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e",
          "kind": "ssh",
          "destination": "dev@gpu.example",
          "port": null,
          "home": "~/.smithagents",
          "data_path": "port_forward",
          "https_port": 7443,
          "https_listen": "0.0.0.0",
          "https_address": null,
          "connect": false
        }
      ]
    }
  ]
}
```

- A **runtime object** is today's `runtime` object (`kind`, and for `ssh`
  its eight keys, unchanged) with three more keys, which no kind may use for
  anything else: `id` (D7; optional in `runtime`, required in an item of
  `more_runtimes`), `name` (D2; left out when the owner gave none) and
  `connect` (D29; left out when true).
- `more_runtimes` is left out when a Workspace has one runtime. The app
  writes `id` inside `runtime` only when it differs from the Workspace's id.
  So a list in which no runtime was added, named or removed is written
  exactly as today's app writes it.
- **How today's entries are read:** each is a Workspace with one runtime,
  whose id is the Workspace's and whose shown name is the default. Nothing
  is lost and nothing is written until the owner changes the list.
- **What the app always writes** (the three things an older app sets a file
  aside for, and the two it relies on): `version` is 1; every entry has a
  `runtime` object with a `kind` in text; the entry `local` has
  `runtime.kind` `local`; every key the app does not know is written back in
  its place; launching writes nothing.
- **What an older app does with it.** It opens each Workspace with its first
  runtime, which is true as far as it goes. It keeps `more_runtimes`, `id`,
  `name` and `connect` when it saves, as it keeps every key it does not know
  **[built]**. Its Edit changes the first runtime's own keys, which the new
  app reads back: there is no second copy to disagree with. Its Remove takes
  the entry, with all its runtimes, out of the list, and deletes nothing. A
  first runtime of a kind it does not know reads "Needs a newer
  SmithAgents" and is kept whole.
- `last_opened` stays a Workspace's id. Which runtime the shell showed last
  is not in this file (D20).

Why: see "The file" under the approaches. Cost if wrong: the list is in two
keys for as long as version 1 lasts; a later version of the file may fold
them into one when no older app is left to protect.

**D9 [designer]. The built-in Workspace's first runtime is always this
computer, with the app home as its daemon's folder.** It is never removed
and never leaves the first place: the item "Remove…" is not in its menu.
Why: an older app sets the whole file aside when the entry `local` is of
another kind; and that folder is the app's own home, which nothing else can
be given. Cost if wrong: the built-in Workspace cannot be made of other
machines only; the owner makes another Workspace for that. (From the third
plan the app can stop connecting to it, D29.)

**D10 [designer]. What this version cannot read is kept per runtime, and
nothing about runtimes sets the file aside.** A runtime whose `kind` this
version does not know is kept exactly as read, listed under its Workspace as
"Needs a newer SmithAgents", never connected and never edited; one of a kind
it knows with a value it refuses, or with an id it cannot use (D50), reads
"This version of SmithAgents cannot read this runtime." The Workspace still
opens with its other runtimes. A Workspace none of whose runtimes this
version can use has no "Open". A `more_runtimes` that is not a list is kept
as read and not used. The file is set aside only for the reasons it is set
aside today.

Why: a newer build, or a provider's plugin (B2), will write kinds this
build does not know, and the owner's other runtimes must not be lost for
it. Cost if wrong: a file damaged by hand shows odd rows instead of being
set aside whole; the log names each by its Workspace's id and its place,
never by a value.

**D50 [ruling]. A runtime id is unique across the whole file; an item whose
id repeats or cannot be used is kept exactly as read and never used; and
nothing about a runtime sets the file aside.** The coordinator's
constraints: the id keys the per-runtime state, so it is unique in the
whole file; an item whose id repeats, equals a Workspace's id that is not
its own, is `local`, or cannot be read is kept as read, listed with one
fixed sentence, never connected, and never loses a byte when the file is
written; and the type that holds such an item does not need a usable id.
The rules inside them are **[designer]**. They are the first task of the
first plan, and what the frozen older reader's tests cover.

The file's own rules run first, unchanged: only they set a file aside, and
they still require every entry's `runtime` to have a `kind` in text. Then,
for each Workspace in the file's order, its `runtime` first and then the
items of `more_runtimes` in their order:

1. **Every Workspace's id is reserved** for that Workspace's own first
   runtime, wherever its entry stands in the file. The app gives it to no
   other: a runtime added later, or one that takes the first place when the
   first is removed, has a UUID of its own, so once the runtime that had the
   Workspace's id is gone, no runtime has it again.
2. **The built-in Workspace's first runtime has the id `local`** and can
   always be used. Its `runtime.id` is not read, and a `name` or a `connect`
   there that is not of rule 5's shapes is read as absent; each such key is
   kept and written back like any key the app does not know. So no edit of
   the file by hand can leave the app with nothing to open at launch.
3. **Another Workspace's first runtime.** No `id`, or `null`: its
   Workspace's id. A text equal to its own Workspace's id: that id. A text
   that is a UUID in lower case with hyphens, not reserved by rule 1 and not
   taken by an earlier runtime: that id. Anything else cannot be used.
4. **An item of `more_runtimes`** must be an object whose `id` is a text
   that is a UUID in lower case with hyphens, not reserved by rule 1 (so not
   its own Workspace's id either) and not taken by an earlier runtime.
   Anything else cannot be used: no `id`, one that is not text, another
   spelling of a UUID, `local`, any Workspace's id, an id seen earlier.
5. **`name` and `connect`.** `name` is absent, `null` or a text; a text is
   shown cleaned as a Workspace's name is (one line, 60 characters), and
   when nothing of it is left the default shows. `connect` is absent,
   `true` or `false`. Any other value: the item cannot be used.
6. **Then the kind**, as D10 says: one this version does not know is kept
   ("Needs a newer SmithAgents"); a known one with a value it refuses is
   kept (the fixed sentence).
7. **What takes an id.** A runtime that passes rules 2 to 5 takes its id,
   also when rule 6 then keeps it for its kind, so that a newer app finds
   its state where it left it. An item that fails rules 3 to 5 takes none.

An item that cannot be used is kept exactly as read and written back so, in
its place. It is listed under its Workspace as "This version of SmithAgents
cannot read this runtime.", by its `name` when that is a text and else as
"Runtime 2" (its place, counted from 1). It is never connected, never
edited, never handed to `ssh`; "Remove…" takes it out, found by its place.
The limit of D14 is a limit on adding: a file that holds more is read whole.

Why these rules: an id used twice would give two runtimes one state and one
row key, so one of them must lose it; the first in the file's order keeps
it, so that the answer depends on the file alone. A first runtime with a bad
id does not fall back to its Workspace's id, because that id's state belongs
to the runtime that had it (D51). Cost if wrong (the coordinator's): a
runtime a
hand edit broke is shown and not used, where a lenient reader would have
used it. And (the designer's): rule 2 means the built-in Workspace's first
runtime can never be given another id, which D9 already implies.

**D11 [designer]. A daemon belongs to one Workspace.** The app refuses to
add a runtime that names the same place and folder as a runtime anywhere in
its list: for another machine, the same destination, SSH port and folder as
typed. Under the folder: "~/.smithagents on dev@build.example is already the
runtime build box of Studio. A daemon belongs to one Workspace: choose
another folder on that machine." Two Workspaces may each have a runtime on
one machine, in two folders, as two Workspaces have on this computer today.

Why: a daemon knows nothing of a Workspace **[owner]**, so one daemon in two
Workspaces would show the same agents in both, and neither could say whose
they are. Cost if wrong: the app compares what was typed, so two spellings
of one machine (a Host of the SSH configuration and its address) are not
caught here; D40 catches them when they connect.

**D12 [designer]. Within a Workspace, a machine is one runtime.** A
Workspace has at most one runtime that is this computer ("This computer is
already a runtime of this Workspace."), and another machine once per
destination and SSH port as typed ("dev@build.example is already a runtime
of this Workspace."). A container on this computer that holds a daemon (B2)
is a runtime of its own **[owner]** and may stand beside "This computer".

Why: the glossary's runtime is "the machine or container where a daemon runs
agents" (in the owner's sentence of 2026-11-30, a destination where a daemon
runs), and the roadmap's board adds that it is "never a word for a daemon";
two daemons started natively by one user are also no wall between their
agents (the guide says so today), and agy keeps one login per user, so they
could not each have "one sign-in of each" program **[owner]**. Cost if
wrong: an owner who wants two subscriptions of one program in one Workspace
on this computer, without a container, cannot have them; today's way (two
Workspaces) still works. To lift it later a runtime on this computer needs a
`folder` key of its own, which the file's shape leaves room for.

**D13 [designer]. The runtime that is this computer keeps its daemon's
folder where it is: the Workspace's folder.** That is the app home for the
built-in Workspace and `<app home>/app-workspaces/<id>/` for any other
**[built]**, which also holds the Workspace's app files whatever its
runtimes are. Removing "This computer" from a Workspace leaves the folder;
adding it again uses that folder again, with everything in it.

Why: no file moves, so nothing is lost; and it gives the app a way back that
it lacks today. Cost if wrong: an owner who removes it to start clean gets
the old agents back on adding it; the Remove question says so.

**D14 [designer]. At most 16 runtimes in a Workspace.** "A Workspace has at
most 16 runtimes." Why: each connected runtime is a thread, and for another
machine a relay and sometimes an `ssh` process; the selector is a menu.
Cost if wrong: a constant.

**The types**, as the app holds them (names are the builder's):

```rust
pub struct Workspace { pub id: WorkspaceId, pub name: String,
                       pub runtimes: Vec<RuntimeEntry> }   // never empty, in the file's order
pub enum RuntimeEntry {
    Known(Runtime),
    /// Kept exactly as read and written back so (D10, D50). It needs no usable id: it is
    /// found by its place. `id` is the one it took by D50's rule 7, if any.
    Kept { why: Kept, id: Option<RuntimeId>, name: Option<String>, raw: Value },
}
pub enum Kept { NewerKind, Unreadable }                      // which of the two lines it shows
pub struct Runtime { pub id: RuntimeId, pub name: Option<String>,
                     pub connect: bool, pub place: Place }
pub enum Place { ThisComputer, Ssh(SshRuntime) }             // today's `Runtime`, renamed
```

`SshRuntime`, its checks and `remote_config` stay as built. The link's
`DaemonPlace::Remote { remote, workspace }` carries the runtime's shown name
in place of the Workspace's.

### 3. What belongs to a Workspace and what to a runtime

The data lives in each runtime's daemon. The app stores only the grouping.
"Workspace-wide" below always means put together in the app, from the
runtimes connected at that moment, and never stored.

| Thing | Stored | Shown Workspace-wide | Stays per runtime |
|---|---|---|---|
| The Workspace's name; its runtimes, their names and how each is reached | the app: `app-workspaces.json` | the Workspaces page, the card, the selector | |
| Which runtime the shell shows; the right pane; closed Settings sections | the app: the Workspace's `app-state.json` (D20) | | the repository chosen last and the bottom pane's tool, keyed by runtime |
| Repositories | each daemon: a folder on its machine | one list where work is started, each entry with its runtime | adding one, its source control, its path (D15) |
| Agents and their chats | each daemon | the Agents list, each row marked (section 4) | an agent's worktree, branch, session; its chat page is served by its runtime's daemon |
| Intents, their versions and dependencies | each daemon | the Intents list, each row marked | polish, dependencies, the editor (D16) |
| The queue | each daemon has its own | Queued intents listed together, each marked | the order, "Agents working at once", every hold (D16) |
| Routines (not built) | each daemon | listed together, each marked | when and where one runs |
| The feedback target (META) | each daemon | | Feedback goes through one runtime (D17) |
| The Feedback draft | the app: the Workspace's folder | one draft per Workspace | |
| Plugins, their settings, records and tools | each daemon | a tool appears once on the rail | its records are one runtime's at a time (D18) |
| `secrets.toml` and the agent's environment | each daemon's folder | | all of it (D19) |
| Sign-ins, one of each program per daemon **[owner]** | each daemon | | all of it (D19) |
| Limits, token counts, the plan's readings, the machine's readings **[owner]** | each daemon | | all of it; never added up (D19) |
| Agent defaults, with the default program and model | each daemon | | all of it (D19) |
| Appearance, the window, the panes' sizes | the app, once | every Workspace | |

**D15 [designer]. A repository is a runtime's: a folder on its machine.
"The same repository" on two runtimes is two repositories.** Each is added
on its own runtime, has its own source control, worktrees and branches
there, and its own row wherever repositories are listed, with its runtime's
name.

Why: a daemon keeps a path and nothing that says two folders are one
project: no host, no address. Cost if wrong: an owner with one project
cloned on three machines adds it three times and sees three entries. A3
gives a repository a host and a name there; the app can then show "the same
repository on 3 runtimes" without anything here changing.

**D16 [designer]. Intents, their dependencies, the queue and routines are
each runtime's; nothing spans runtimes.** An intent is made in the daemon
of its repository's runtime and stays there. A dependency names an intent
of the same runtime: the editor offers that runtime's intents only. Each
daemon advances its own queue under its own limits, also with the app
closed.

Why: approach A. Cost if wrong: work on one runtime cannot wait for work on
another; the owner sequences it by hand.

**D17 [designer]. Each runtime's daemon keeps its own feedback target.**
The glossary's "exactly one META repository" per Workspace holds for a
Workspace with one runtime. With several, Feedback's Submit goes to the
target of the runtime the Feedback pane shows (D25), and its button says
where: the repository's name and "on build box".

Why: the choice is stored by a daemon and points at one of its repositories.
Cost if wrong: one Workspace's feedback can land in two repositories. The
fix, if the owner wants one, is a "feedback runtime" kept by the app; small.

**D18 [designer]. Plugins, their records and their tools are a runtime's,
and are never merged.** A tool that two runtimes both have shows once on the
rail; its view shows one runtime's records at a time (D25).

Why: two daemons that both follow the same service hold the same records
twice; telling which are the same is the plugin's knowledge, not the
app's. Cost if wrong: an owner who wants one table of every runtime's
records switches the pane's runtime instead.

**D19 [designer]. Secrets, the agent's environment, sign-ins, limits and
agent defaults are shown for one runtime at a time, and the app adds up
nothing of them.** Settings shows one runtime's sections (D25); the
selector's popover shows each runtime's own numbers. The only numbers the
app makes itself are counts of rows it lists ("3 agents · 2 queued"), and of
runtimes ("2 of 3 connected").

Why: the owner's rule. Cost if wrong: none seen; a total the owner asks for
later is an addition.

**D20 [designer]. The app's small state stays per Workspace and gains what
is per runtime.** `app-state.json` in the Workspace's folder gains
`shown_runtime` (a runtime's id, or `"all"`) and `runtimes`, an object keyed
by runtime id holding `last_repo_id` and `bottom_tool`. Whose the two
top-level values of today's file are is D51; each field still loads on its
own, as built.

Why: both values name things of one daemon. Cost if wrong: a remembered
choice is lost once.

**D51 [ruling]. The values `app-state.json` holds today belong to the
runtime whose id is its Workspace's id**, not to "the first runtime", which
changes when the first is removed: the runtime that takes its place has an
id of its own (D35), and must not inherit a repository's id and a tool
remembered for another daemon. It is the one place where D7's default id
decides something. Whether the new app keeps writing those keys was left to
the designer **[designer]**: it does.

- The top-level `last_repo_id` and `bottom_tool` **are** that runtime's
  values and stay so: the new app reads them and writes them there, and
  nowhere else. `runtimes` holds the values of every other runtime, keyed by
  its id. So each value has one place, as each runtime has in the list
  (D8), and an older app and a new one use the same two keys for the same
  runtime.
- When no runtime of the Workspace has the Workspace's id any more, the two
  top-level keys are read for nobody and written back as they are.
- **What an older app does.** It reads the top-level keys for the runtime
  it opens, the one in `runtime`: the right runtime unless the first was
  removed, and then at worst a repository's id that names nothing there and
  is ignored, as built. But its save writes only the keys it knows
  (`AppStateStore::save` serialises its own fields), so **an older app that
  saves this file drops `shown_runtime` and `runtimes`**: which runtime was
  shown last, and what was remembered for the other runtimes, are forgotten.
  Nothing else is lost, and the list of runtimes is not in this file.
- From the second plan the new app's store keeps every key it does not
  know when it saves, so that the next addition survives the builds from
  then on.

Why keep writing them: an older app goes on working with the values of the
runtime it most likely opens, and there is no copy that can disagree. Cost
if wrong (the coordinator's): none seen. And (the designer's): the
per-runtime values sit in two shapes, two keys at the top for one runtime
and an object for the rest, for as long as an older app may open the file.

### 4. The shell

One Workspace is shown at a time, in the one window, chosen with the
Workspace selector **[owner, 2026-11-30; as built]**. Every list, pane, tab
and count below is of the open Workspace alone.

```
 one active runtime                 two or more active runtimes
┌────────────────────────────┐     ┌────────────────────────────┐
│ ● Studio                 ▾ │     │ ● Studio                 ▾ │  the Workspace selector
│   Runtime: This computer   │     │   All runtimes         ⚠ ▾ │  the Runtime selector
├────────────────────────────┤     ├────────────────────────────┤
│ Agents                 [+] │     │ Agents                 [+] │
│ ▌Mercury     ● Working     │     │ ▌Mercury   ● Working  Lapt…│  each row marked
│ ▌Venus       ○ Idle        │     │ ▌Mercury   ○ Idle  build b…│
└────────────────────────────┘     └────────────────────────────┘

 the Runtime selector's menu
   ✓ All runtimes                  5 agents · 3 queued
     ● Laptop                      2 agents · 1 queued
     ● build box              ⚠    3 agents · 2 queued
     ◐ gpu box                     connecting
     ─────────────
     Add runtime…
     Runtimes…
```

**D21 [designer]. Every active runtime of the open Workspace is connected
at once, with a link each.** Each link is today's link, unchanged: its own
thread, its own backoff, its own relay and port-forward. Opening a Workspace
starts them all; switching Workspaces or quitting stops them all, and stops
no daemon.

Why: a row can only be marked with its runtime if several runtimes are on
screen, and the selector can only show a runtime's state if something is
connected to it. Cost if wrong: an app with eight runtimes holds eight
threads and up to eight `ssh` processes; D14 bounds it and D29 lets the
owner drop one.

**D22 [designer]. One model per runtime, as built, and every row keyed by
the runtime's id with the daemon's id.** The shell's state holds, per active
runtime, a session: its `ShellModel`, its `DaemonLink`, its last failure.
What the shell holds across runtimes (the selected agent, the open tabs, the
tab in front, a command in flight) names an agent, an intent or a
repository by the pair. The view models take the sessions the selector
shows and return one list.

Why: ids are random and made by each daemon, so two are equal only by a
copied folder; but a folder copied to a second machine is exactly how an
owner would "move" a runtime, and then every id is equal. A pair cannot be
sent to the wrong daemon. Cost if wrong: the pair runs through the shell's
state, the tabs and the views; a map from id to runtime would be a smaller
change and would send a command to the wrong machine in that one case.

**D23. The Runtime selector** is an element of its own under the Workspace
selector **[owner]**. The rest is **[designer]**:

- **With one active runtime it is a line, not a button:** "Runtime: This
  computer". It is a keyboard stop, as built, and carries the popover (D28).
  It no longer carries how another machine is reached ("· HTTPS", "· SSH
  port-forward"): the popover says that. A press on it no longer opens the
  Workspace's menu.
- **With two or more active runtimes it is a menu button** **[owner: "if
  workspace has two or more active runtimes they should be shown"]**. Closed,
  it shows the choice: "All runtimes", or the chosen runtime's dot and shown
  name. Open, it lists "All runtimes" (from the fourth plan), then the
  Workspace's active runtimes in their order, then its other runtimes, then
  "Add runtime…" and "Runtimes…" (the Workspaces page, at this Workspace).
  With one active runtime those two are reached through "Workspaces…" in
  the Workspace's menu, as today.
- **A runtime's row:** its dot (connected, connecting or reconnecting,
  failed: the card's tokens and shapes), its shown name, a mark in the
  warning colour while its queue is held, and its counts, "3 agents · 2
  queued" (a part that is zero is left out). While it is not connected the
  counts give way to the word: "connecting" or "not connected". A runtime
  the app does not connect to (D29) or cannot read (D10) is dimmed and not
  choosable, with "not connected by this app" or its line.
- **Names for assistive technology:** the button, "Runtime: All runtimes, 2
  of 3 connected" or "Runtime: build box, connected, queue held"; a row,
  "build box, connected, 3 agents, 2 queued, queue held".
- **In the compact left pane** the selector is a second marker under the
  Workspace's: the chosen runtime's initial, or an "all" glyph, with its
  dot; it opens the same menu and carries the same popover. With one active
  runtime there is none, and the Workspace's marker carries the runtime's
  popover as built.
- **The Workspace selector's dot** is the worst of its active runtimes'
  states: failed if any stopped on something that needs the owner, else
  connecting if any is not connected, else connected. Its name says
  "Workspace Studio, 2 of 3 runtimes connected" (with one runtime,
  "Workspace Studio, connected").

Why the details: the owner's sentence fixes the place and the condition;
decision 57 of the roadmap's record read it as a plain line for one and a
menu for several. Cost if wrong: layout.

**D24 [designer]. Choosing a runtime filters what the shell lists, makes it
where new work goes, and makes it the runtime whose settings and tools the
panes show. "All runtimes" lists everything.** The choice is kept per
Workspace (D20). With two or more active runtimes it starts at "All
runtimes"; a remembered runtime that is gone or no longer active falls back
to it. In the second and third plans, before the lists of the whole
Workspace exist, the choice is always one runtime and starts at the first.

Why: the coordinator's default, which also keeps a Workspace with one
runtime exactly as today. Cost if wrong: if the owner wants the lists always
whole and the selector only to say where new work goes, the filter is one
condition in the view models.

**D25 [designer]. Under "All runtimes", a pane that is one daemon's says
which runtime it shows, and lets the owner change it there.** Those panes
are Settings' sections of a runtime (Agent defaults, Source repositories,
Limits, and Secrets and Sign-ins when they are built), a plugin tool's view,
its record, and Feedback. Whenever the Workspace has two or more active
runtimes each begins with a line "Runtime: build box". With one runtime
chosen in the selector it is that runtime and a plain line. Under "All
runtimes" the line is a menu of the connected runtimes, and its choice is
one value shared by all such panes, kept for the session, starting at the
first active runtime. Settings puts its own sections (Appearance) under the
caption "This app".

Why: a limit or a secret changed on the wrong machine is the mistake to
design out, so a pane must never leave its runtime to be guessed. Cost if
wrong: under "All runtimes" there are two choices on screen (the selector's
and the pane's); the alternative, no "All runtimes" at all, gives up the
list the owner asked about.

**D26 [direction, with the designer's details]. Agents and Intents stay
root-level lists, and each row is marked with its runtime.** There is no
group and no heading per runtime.

- The mark is the runtime's shown name, as text in the muted tone at the
  row's end, cut with an ellipsis; the full name is in the row's tooltip and
  in its accessible name: "Mercury, Working, on build box" ("on this
  computer"). In the compact pane the tooltip and the name carry it. It is
  never a colour: colours are the agents'.
- The mark shows only while the Workspace has two or more active runtimes.
  With one, the lists are exactly today's.
- **Agents:** every open agent of the runtimes the selector shows, oldest
  first by the daemon's `created_at` (then by runtime order, then id). Two
  machines' clocks can differ, so the order across runtimes is close, not
  exact.
- **Intents:** every intent of those runtimes, most recently changed first,
  under today's filter. An intent's detail says its runtime beside its
  repository: "alpha on build box". A queued intent's "Waiting: …" is read
  from its own runtime's holds.
- **A Queue list in the left pane**, when the architecture's layout gets
  one, follows the same rule: one list, each row marked.
- **Two agents can share a name.** Each daemon gives names from the same
  pool, so two runtimes can each have a Mercury, in the same colour. The
  mark tells them apart. Giving each runtime another pool is a later, small
  addition.

Why the details: a name is the one mark that needs no legend. Cost if
wrong: if the owner, asked again, wants a group per runtime after all, the
rows and their keys stay and only the list's drawing changes.

**D27 [designer]. The selector never closes a chat tab.** Tabs the owner
opened stay, whichever runtime is chosen. A tab belongs to its agent's
runtime: its page is given that runtime's address and token, and is opened
again when that runtime's daemon restarts, as built per link. A tab's
tooltip names its runtime under the same condition as a row's mark. When a
runtime is removed from the open Workspace, or the app stops connecting to
it, its tabs close.

Why: closing pages because a filter changed loses the owner's place. Cost
if wrong: a tab of a runtime that the lists do not show is on screen.

**D28. A runtime's info is a popover** on hover **[owner]**, and with the
keyboard **[built: the coordinator's addition of 2026-11-29, since a hover
cannot be reached without a pointer]**: it shows while the pointer rests on
the selector
(the line, the button, the compact marker) or on a runtime's row of the open
menu, and while one of them has the keyboard's focus or is the menu's
highlighted row; Escape closes it. It takes no focus and holds no button
**[built]**. What it says, top to bottom **[designer]**:

1. The runtime's shown name; for a named runtime its default under it
   ("dev@build.example").
2. The connection. "Connected"; for another machine "Connected over HTTPS,
   port 7443" or "Connected through an SSH port-forward", with why and the
   "still listens" line as built. Not connected: "Connecting…",
   "Reconnecting…" or "Not connected", then the sentence of its last
   failure, as the banner has it.
3. While connected, "Daemon 0.1.0, protocol 6": the app's own version and
   protocol, since a link accepts no other.
4. A held queue, in the warning colour, as built, and each held agent
   program's line once E1 is built.
5. The machine's readings as built ("CPU 42%", "Memory 6.1 GB free", "Disk
   120 GB free"), or "No readings yet."
6. Once A2 is built, one line per agent program's sign-in: "Claude Code ·
   Max (personal): Signed in".

On the closed selector under "All runtimes" the popover has one block per
active runtime, items 1, 2 and 4 only, at most six blocks and then "and 2
more: see Runtimes…". Each block is that runtime's own; nothing is totalled.
The same text is the element's accessible description, as built.

Why no button: a popover that opens on hover and takes no focus cannot be
used with the keyboard. What a person does about a runtime is on its row of
the Workspaces page, on the banner when the banner is about that one
runtime, and in Settings. Cost if wrong: "Try again" and "Sign in" are one
step further away than in the sign-in and agent-program designs, which each
drew a button in a popover.

**D29 [designer]. "Active" means the app connects to it, and the owner can
stop that.** Every runtime is active when it is added. Its menu on the
Workspaces page has "Stop connecting" and, after it, "Connect again". A
runtime the app does not connect to has `"connect": false` in the file,
reads "Not connected by this app. Its daemon keeps working." on its row,
takes no part in the lists, the counts or the selector's condition, and no
`ssh` is run for it. A Workspace connects to at least one runtime: on the
last active one the item is disabled under "A Workspace connects to at least
one runtime." This arrives with the third plan; before it every runtime is
active.

Why: the owner's condition for showing the selector is "two or more active
runtimes", so "active" has to be something the app can state. Deriving it
from the connection would make a runtime that fails vanish from the
selector, which hides exactly what the owner needs to see; and a machine
that is switched off for a week should not be tried every 30 seconds for a
week. It is also where a provider's stopped machine fits (B2). Cost if
wrong: one key, two menu items and a line. If the owner meant "connected
right now", the selector's condition is one function.

**D30. The status bar stays the app's own** **[owner: the readings belong
"in runtime info area not on app shell"; built]**: one message and the
version, no readings. The designer's part **[designer]**: a message about
something of a runtime names it while the Workspace has two or more active
runtimes, "Agent Mercury created on build box". Cost if wrong: a text.

**D31 [designer]. The banner speaks of the runtimes the selector shows.**

- One runtime shown and not connected: today's banner, naming the runtime
  (D3), with the buttons the install over SSH gives it.
- Several shown, none connected: "None of this Workspace's runtimes is
  connected.", then up to three lines "<runtime>: <the first line of its own
  banner>" and "and 2 more."; an error when every one stopped on something
  that needs the owner, else a warning.
- Several shown, some connected: a warning, "Not connected: build box, gpu
  box." (after three names, "and 2 more").
- With several shown the banner's one button is "Runtimes…".

A runtime the selector does not show never raises the banner; its row in the
selector, and the mark on the closed selector, say it.

Why: a banner over the whole center must not say "not connected" while the
owner is working on a runtime that is. Cost if wrong: texts.

### 5. Making and changing

**D45. A Workspace's card lists its runtimes, instead of showing one
place** **[owner, 2026-11-30]**. That holds wherever a Workspace is shown as
a card: on the Workspaces page, here, and at the top of the left pane,
where the Runtime selector is that list (D23). Taking the sentence to cover
both cards is the designer's reading, confirmed by the coordinator on
2026-11-30 and not narrowed by the owner; it is not the owner's words. The
details on the page are
**[designer]**: a Workspace's card has its name, "Open" (or "Back to it")
and its menu, and under them its runtimes, one row each, in their order. A
row shows the runtime's shown name (and its default, D2) and has a menu of
its own. With one runtime the row reads "Runtime: This computer"; with
several they stand under the caption "Runtimes". What a person does to the
Workspace and what to one of its runtimes are therefore two menus:

| Menu | Items |
|---|---|
| A Workspace | "Rename…"; "Add runtime…" (second plan); "Remove…", disabled on the open Workspace under "Open another Workspace first."; the built-in one has no "Remove…" |
| A runtime | "Edit…"; "Remove…" (second plan; never for the built-in Workspace's this computer, D9; disabled on a Workspace's last runtime, D35); "Stop connecting" or "Connect again" (third plan); for another machine, the install over SSH's items: "Check the machine", "Restart daemon…", "Reinstall daemon…", "Show daemon log" |
| A runtime this version cannot use (D10) | "Remove…" only |

Why the details: a runtime that has a row of its own can be edited, checked
and removed by itself, which the later plans and the install over SSH need.
Cost if wrong: a layout; the two menus can be folded into one with
sub-items.

**D32. Creating a Workspace asks for a name and its first runtime, with
this computer as the default** **[owner, 2026-11-30]**. The form's details
are **[designer]**: it is today's New form, "Name", then the runtime's
fields as one group, which "Add runtime…" uses too: "Runtime name"
(optional; in grey, the default it would have), the choice "This computer"
or "Another machine, over SSH", and for the second the SSH fields exactly as
built (and, from the install over SSH, "Check the machine" and "First
repository"). "Create Workspace" makes the Workspace's folder, saves the
entry and opens it, as built.

Why the details: one group of fields, so that a runtime is described the
same way wherever it is made. Cost if wrong: a layout.

**D33 [designer]. Adding a runtime never disturbs the others, and is
allowed on the open Workspace.** "Add runtime…" opens "Add a runtime to
Studio" with the same group; "This computer" is offered only when the
Workspace has none (else disabled under D12's sentence). "Add runtime" saves
it; for another machine the install's steps then run for that runtime. In
the second plan the new runtime is listed and can be chosen in the selector;
from the third its link starts at once. What it refuses: D11, D12, D14 and
D2's sentences, and a field's own refusals as built.

Why: today's rule ("Open another Workspace first.") exists because an edit
changes what the shell is connected to; an added runtime changes nothing
that is connected. Cost if wrong: one condition.

**D34 [designer]. Renaming is always allowed; a change to how a runtime is
reached reconnects that runtime alone; a runtime never changes kind.**

- "Rename…" (a Workspace) and the "Runtime name" of "Edit…" work on the open
  Workspace and on a connected runtime: a name is a label. Where the new
  name shows, and when, is D48.
- "Edit…" of a runtime shows its kind as a line ("Runtime: Another machine,
  over SSH") and the SSH fields. From the third plan, saving a changed field
  stops and starts that runtime's link and nothing else. Before it, the SSH
  fields of the runtime the shell is connected to cannot be changed (D46). A
  runtime the shell does not show is edited freely.
- A change of destination or folder points the entry at another daemon: the
  rows shown are then that daemon's. Nothing is carried over, as today.

Why: each rule is the narrowest that keeps the screen true to what is
connected. Cost if wrong: an edit that should have asked first restarts a
link; no daemon and no agent is touched by it.

**D46 [ruling]. In the first plan the SSH fields of the open Workspace's
runtime stay disabled, under "Open another Workspace first.", as built.**
An earlier text of D34 said they could be changed once that runtime's link
had stopped, "as the install over SSH already allows". Nothing on `main`
allows it: `edit_workspace` refuses the open Workspace, `open_workspace`
returns at once for it, and a stopped link waits until its Workspace is
opened again, so nothing could start the link after such an edit. The
exception (edit while the link has stopped) and the restart in place come
with the install plan's Tasks 9 and 10, which are built after the first
plan, and with the third plan, which restarts one link by itself. In the
second plan the sentence for the runtime the shell shows is "Show another
runtime of this Workspace first, or open another Workspace."; the exception
applies there once the install plan has brought it.

Cost if wrong: until then a runtime on another machine whose link has
stopped is edited by opening another Workspace first, as today.

**D48 [ruling]. A rename reaches a sentence when that runtime's link is
next started.** The first plan gives a link its runtime's shown name when
the link starts, and makes every sentence about that connection with that
name: the banner's headline, the link's failures (they are made on the
link's thread and kept as text), the popover's reasons for a port-forward,
"Repository path on <runtime>". None of them is made again from the current
name. A rename shows at once only where the name is a label: the
Workspace's name on its card, the runtime's line, the rows of the page. The
third plan, where the shell holds each runtime's entry beside its link, is
where a rename reaches a running link.

Cost if wrong: an old name can show in a banner or a failure until the
Workspace is next opened.

**D35 [designer]. Removing a runtime takes it out of this app's list and
does nothing else; the last runtime cannot be removed.** It asks first:
"Remove build box from Studio?", buttons "Remove" and "Cancel", Cancel the
default.

| The runtime | The question's text |
|---|---|
| this computer | "Its folder, /path/to/folder, stays on disk with its intents and chats. Work it has queued keeps running until it is done. Adding This computer to this Workspace again uses that folder again." |
| another machine | "The daemon and everything in ~/.smithagents on dev@build.example stay as they are. The daemon keeps running there until you stop it. Adding that machine and folder again brings its agents and intents back." |
| one this version cannot use | "Nothing on disk is deleted." |

- **What it leaves on the machine: everything.** The daemon, running, and
  with HTTPS chosen still listening on its port; its folder, database,
  worktrees, plugins, `secrets.toml` and sign-in folders. The app deletes
  nothing and stops nothing, here or there, as removing a Workspace does
  today.
- The last runtime's "Remove…" is disabled under "A Workspace has at least
  one runtime. Add another runtime first, or remove the Workspace."
- When the first runtime is removed, the next one takes its place in the
  file.
- A runtime of the open Workspace can be removed: its rows and tabs go, its
  link stops; if the selector had it, the selector falls back (D24).

Why: it is what Remove does today, and the app has no way to stop a daemon
on another machine until the install over SSH adds one. Cost if wrong: see
the fifth question for the owner.

**D36 [designer]. Removing a Workspace is as built**, and its question says
one line per runtime, each beginning with the runtime's shown name when
there are several. Why: the owner must read what stays, per machine. Cost
if wrong: as D35's.

**A Workspace with no runtime that can be reached** opens all the same: the
shell shows, the lists are empty or hold what this session last had, the
banner says why (D31), and every runtime's row offers what fixes it. Nothing
is created meanwhile: a command answers that it is not connected (D39).

### 6. Where new work goes

**D37 [designer]. New work goes where its repository is, so choosing the
repository chooses the runtime.** A new agent and a new intent both begin
with a repository, and a repository is on exactly one runtime (D15).

- With one runtime chosen in the selector, the repositories offered are that
  runtime's: today's flow, unchanged.
- Under "All runtimes" the repositories of every connected runtime are
  offered together, each with its runtime's name beside its folder's ("alpha
  · build box"); the one chosen last in this Workspace is first and checked.
  With exactly one repository in all, the agent is created at once, as
  today. With none, Settings opens on Source repositories.
- An intent made from a chat, from feedback or from a plugin's record is
  made on the runtime that holds that chat, target or record.
- A queued intent is already an intent of one daemon: it waits in that
  daemon's queue, under that daemon's limits.

So the owner chooses, every time, and the app never chooses for them. Why:
no new question is needed; the one the app already asks carries the answer.
Cost if wrong: nothing balances load; an owner with three runtimes picks
each time.

**D38 [designer]. There is no "any runtime", and nothing moves between
runtimes.** An intent placed on "any runtime" would be an intent no daemon
holds yet. Something would have to hold it until a runtime has room: the
app, which stops when it closes (the anti-goal), or a daemon that hands work
to others (approach B). It would also need the same repository known on
several runtimes (A3), and a rule for whose limits count. None of that is
here, and the selector never offers it. No agent, intent, queued item,
repository, chat, record, secret or sign-in is moved or copied from one
runtime to another; to do the same work elsewhere the owner makes the intent
again there.

Cost if wrong: the roadmap's record floated "any runtime" and "the first
runtime with room" for this design; an owner who expected them does not get
them in this version (the first question for the owner).

### 7. Partial states

**D39 [designer]. Each runtime fails and recovers by itself.**

| | What shows |
|---|---|
| One runtime cannot be reached while others work | its row in the selector has the connecting or failed dot and its word; the closed selector carries a mark; its popover says the failure; the banner follows D31 |
| Its rows in the lists | the rows this session last had stay, dimmed, with their mark; a runtime never connected in this session has none |
| A command on one of its rows, or a message in its chat | "Not connected to the daemon on build box." (with one runtime, today's "Not connected to the daemon"); the chat page shows its own lost-connection state, as built |
| New work | only connected runtimes' repositories are offered |
| Reconnects | each link retries by its own delays, as built (0.5 s to 10 s on this computer, to 30 s for another machine, 30 s to 10 minutes after a refused key or an unknown host key); one runtime's wait never delays another |
| After it is back | a fresh snapshot of that runtime, as built; the others were never touched |
| Quitting, or opening another Workspace | every link of the Workspace stops; no daemon does; a daemon on this computer exits when idle, one on another machine never, as built |

Why: the anti-goal; each link already is its own thread with its own
delays. Cost if wrong: dimmed rows of a runtime that has been away for long
may be stale; they say so by being dimmed, and a reconnect replaces them.

**D40 [designer]. Two entries that reach one daemon are caught when they
connect.** When a runtime's link connects to a daemon that another connected
runtime of this Workspace already reaches (the same token, compared in
memory and never shown), the second stops, as a failure that needs the
owner: "gpu box reaches the same daemon as build box. Remove one of them."

Why: D11 and D12 compare what was typed; two names for one machine pass
them, and every row would then show twice. Cost if wrong: none seen.

**D41 [designer]. The version rule stays per runtime, as built.** A link
accepts a daemon of the app's own version and protocol only. A runtime whose
daemon is of another one is failed alone, with today's sentence in its row,
its popover and (D31) the banner, while the others work: on this computer,
"A different SmithAgents daemon version is running (…). Quit it to
continue."; on another machine, the "older" sentence with "Upgrade…" on its
row, or the "newer" sentence, which offers nothing.

Cost if wrong: after an update of the app, every runtime on another machine
reads "older" until the owner upgrades it, one at a time, each after a
question, because an upgrade cuts off working agents.

### 8. How the other parts plug in

**D42 [designer]. The install over SSH becomes "add a runtime on another
machine".** Its machine side (the plan's Tasks 1 to 7: the test helpers, the
link's pace, bundles, the start outside the session, copy, activate, stop
and the log, the machine check, the steps) works on a machine, a `Remote`
and an `SshRuntime`, and what it does is built unchanged. Its sentences are
not all free of the wrong frame, as an earlier text of this decision
claimed: Tasks 5 and 7 add eight sentences to `remote_failure_text`, five of
them built on the name the link is given, and one of the five says "this
Workspace on <name>" (D47 and section 1's second table). Its screens change
frame:

- **Task 8, "Check the machine".** The thing checked is a runtime.
  `CheckTarget::Listed(WorkspaceId)` names a Workspace and one of its
  runtimes. `CheckTarget::New { name, runtime }` stays; its `name` is the
  runtime's shown name (the name typed, else the destination), never the
  Workspace's. The item "Check the machine" is in a runtime's menu
  (`RowMenuVm::check` moves to the runtime's row). Two lines change: "Port
  <port> is this Workspace's daemon's." becomes "Port <port> is this
  runtime's daemon's.", and "… Upgrade… on the Workspace's banner replaces
  it, after asking." becomes "… Upgrade… on this runtime's row replaces it,
  after asking." Unchanged: `RemoteRunner`, `RemoteFactory`, `check_vm`'s
  sections and severities, one operation at a time, "Create is never
  stopped by a check".
- **Task 9, the steps, the questions, the log.** `run_steps`,
  `PageEvent::Steps` and `PageEvent::ShowLog` name a Workspace and a
  runtime. Every `<name>` in a title, a question or a sentence is the
  runtime's shown name ("Installing on build box", "Upgrade the daemon on
  build box?", "Daemon log of build box"). "Restart daemon…", "Reinstall
  daemon…" and "Show daemon log" are in the runtime's menu. "Create
  Workspace" with a first runtime on another machine runs the steps for that
  runtime; "Add runtime" does the same. After the steps the app reconnects
  that runtime (today, with one runtime, that is reopening the Workspace;
  write it as a call that takes the runtime, so that from the third plan it
  restarts one link). Unchanged: `install_vm`, the steps and their texts,
  `confirm.rs`, the log's view.
- **Task 10, the banner's buttons.** A button acts on the one runtime the
  banner is about: `ShellEvent::BannerAction` carries, or the root resolves,
  that runtime. "Edit…" opens that runtime's Edit form; the plan's one
  exception to "the open Workspace cannot be edited" (a runtime whose link
  has stopped) is that task's to bring, with the restart after it (D46). The
  two "port" sentences end "for this runtime." Unchanged:
  `LinkErrorKind::PortInUse` and `NotAnswering`, which failure offers which
  button.
- **Task 11, the first repository.** It is the first repository of a
  runtime: the field is part of the runtime's group, so "Add runtime…" has
  it too; it is kept by Workspace and runtime until that runtime is
  connected. Its label and help stay.
- **Task 12, the guide.** The chapter is "A runtime on another machine";
  section 1's table is its vocabulary.

Why: what the machine side does never depends on a Workspace, so only its
sentences and the screens carry the wrong frame. Cost if wrong: Tasks 8 to
11 are touched once more; on the machine side, sentences only.

**D47 [ruling]. The order of the branches, and who rewords the install's
sentences.**

- **The first plan starts from `main`** once the small fix
  (`fix/workspace-wording`) and the plugin tools' second plan have merged.
- **The install plan goes on building its machine-side tasks (5 to 7) on its
  own branch**, with the sentences its plan gives them, the wrong ones
  included: the first plan cannot reword what is not on `main`.
- **Its Tasks 8 to 12 are planned again after the first plan has merged and
  `main` has been merged into the install plan's branch.** That merge
  resolves `workspace_vm.rs` and `link.rs` (both plans change
  `remote_failure_text` and the name a link is given) with section 1's two
  tables: the first for what is on `main`, the second for the install's own
  sentences. The screens are then built on a Workspace that has `runtimes`,
  as this decision's list above says.
- **So that nothing slips:** the vocabulary test of the first plan holds the
  phrases those sentences use ("this Workspace on", "Workspace's banner",
  and "Workspace's daemon" from before), so the install plan's branch fails
  the full check after that merge until each is reworded; and section 1's
  second table has a row for each install sentence known today.

Cost if wrong: the install plan's branch carries sentences known to be
wrong until it meets `main`. If it merged first after all, the first plan
would reword them from the same table.

**D43 [designer]. A runtime provider creates a runtime.** What a provider
makes ends as an SSH destination (the roadmap's rule), so it lands as one
more item of a Workspace's runtimes, through "Add runtime…", which gains the
provider's choices. This design leaves B2 three things: a key the app does
not know inside a runtime is kept by every version, so B2 can record which
provider and which machine without a new version of the file; a kind an
older app does not know is listed and kept (D10); and a machine the
provider stopped is a runtime the app does not connect to (D29). **A
container on this computer** is the first provider: a runtime of its own
kind, beside "This computer" (D12), reached over a port as another machine
is. B2 decides which daemon runs a provider's plugin; it must not assume
that a Workspace has a runtime on this computer.

Why: B2 is not designed, and the list is the one thing of this part it
builds on. Cost if wrong: B2 needs something of a runtime's entry that is
not here; it adds a key, which every version keeps.

**D44 [designer]. What is one daemon's shows per runtime, in two places.**
Read-only, in the runtime's popover (D28): the sign-ins of A2, the held
programs of E1. With its controls, in Settings for the runtime the pane
shows (D25): Sign-ins, Secrets (A1's fourth plan), Limits, Agent defaults
with E1's programs. The sign-in design's small button on the card ("2 signed
out") and its popover belong to the runtime the selector shows, never a sum
over runtimes; under "All runtimes" its popover has one part per runtime.
Each of those plans applies this when it is written; none is rewritten here.
**Agent isolation (B4)** is a setting of a runtime's daemon: an agent in a
container carries its runtime's mark like any other.

Why: one rule for every part that draws something of a daemon, so that five
plans do not each invent a place. Cost if wrong: the sign-in and
agent-program designs each drew parts on the card that move under this
rule; neither has a plan yet, so nothing built changes.

## How it is tested

No test runs a real `ssh`, agent program, `gh` or `mise`, leaves loopback,
launches the app or opens the real app home.

- **The list**, on a temporary app home: pure tests of reading and writing.
- **An older app's reader, kept as a fixture.** The first plan copies
  today's `parse_list` and `list_file` into the test tree, frozen. For a
  table of lists (several runtimes, a named first runtime, a runtime of an
  unknown kind, a removed first runtime, a runtime the app does not connect
  to, and each case of D50: an id twice in one Workspace, an item with its
  own Workspace's id, with another Workspace's id, with `local`, without an
  id, with an id that is not text, a `name` or a `connect` of another
  shape) the tests assert: the frozen reader accepts what the new store
  wrote and sets nothing aside; after the frozen writer saves it, with a
  Workspace renamed and a first runtime edited, the new reader finds every
  runtime, name and id; and every item that cannot be used is in the file
  after each of those writes exactly as it was read.
- **Several daemons.** The client's tests already build the real
  `smithagentsd` with the stand-in agent program; a test starts two or
  three, each in a temporary home, as the runtimes of one Workspace. For
  another machine: `fake-ssh` and a scripted `Remote`, as built.
- **The shell**, headless (`#[gpui_kit::test]`), with the seams it has:
  injected commands, connection info and link failures, now per runtime.
- **The words**: the vocabulary test of D3, with the daemon's rule (D49).

Worth a test, because easy to miss:

- Today's file, read and saved with nothing changed, is what today's app
  writes, byte for byte.
- The built-in Workspace opens whatever its `runtime` holds for `id`, `name`
  and `connect`.
- Two runtimes never end with one id, whichever order their Workspaces
  stand in.
- After a first runtime is removed, the runtime that takes its place is not
  given the repository and the tool remembered at the top of
  `app-state.json` (D51).
- A runtime renamed while its link has stopped on a failure: its line shows
  the new name, and the failure's sentence the name the link was started
  with (D48).
- Launching writes nothing, also when the file has runtimes without ids.
- The entry `local` written by the app always has `runtime.kind` `local`,
  and no menu offers to remove its first runtime.
- A runtime of an unknown kind inside `more_runtimes` survives a save, and
  its Workspace still opens.
- A command on a row of runtime B is received by B's daemon and never by
  A's, when both daemons hold an agent with the same id (a copied folder).
- One runtime stopped: the others' rows are live and not dimmed, and a new
  agent on a connected runtime is created.
- Two entries that reach one daemon: the second stops with its sentence and
  no row shows twice.
- Removing a runtime of the open Workspace closes its tabs and stops its
  link, and stops no process that is a daemon.
- No reading, count of tokens, budget or limit of two runtimes is ever added
  in a view model: the "All runtimes" popover's blocks are each one
  runtime's.
- A setting changed in Settings under "All runtimes" reaches the runtime its
  line names.
- The token of no runtime is in `app-workspaces.json`, `app-state.json`, a
  log line, or the sentence of D40.

## Compatibility

- **`PROTOCOL` does not change** and there is no database migration. Of a
  daemon the four plans change three sentences and two comments, in the
  first plan (D49), and nothing it does.
- **The list's file** keeps `version` 1. A file from today's app is read as
  it is and written back unchanged until the owner changes the list. An
  older app opens each Workspace with its first runtime and keeps the rest
  (D8).
- **`app-state.json`** gains keys from the second plan. A new app reads and
  writes the old ones where they are; an older app does not read the new
  ones and drops them when it saves the file, which loses the runtime shown
  last and what was remembered for the other runtimes, and nothing else
  (D20, D51).
- **Nothing on disk moves.** Every daemon's folder stays where it is (D13).
- **Names.** A stored name is never changed; a list that starts over names
  the built-in Workspace "Main" (D4). A runtime on another machine is shown
  by its destination until it is named (D2).
- **Sentences change** for every owner, with one runtime too: the banner
  and the failures name the runtime (D3).
- **The roadmap's record:** this design replaces its decision 6 (home and
  workers) and settles its 57 to 60 as D23 to D28.

## The plans

Four, in this order. Each leaves working software.

1. **The words, the model and the file** (about 10 tasks). The app says the
   truth, with one runtime per Workspace. It starts from `main` once the
   small fix and the plugin tools' second plan have merged (D47). Its first
   task is the list's model and file with the reader's rules (D6 to D10,
   D50; `more_runtimes` is read, kept and listed, with "Not used: this
   version of SmithAgents uses a Workspace's first runtime only."; the
   frozen older reader). Then: runtime names and the built-in name (D2, D4);
   the link is given its runtime's shown name when it starts, and the
   banner and every failure are made with it (D3, D48); the daemon's three
   sentences (D49); the page's cards with a runtime's own row and menu
   (D45); the forms (New with the runtime's group, Rename, a runtime's Edit,
   whose SSH fields stay disabled on the open Workspace, D46); renaming the
   open Workspace; the card's two elements and the popover's connection and
   version lines; the remaining texts and the vocabulary test over the
   app, the client, the daemon and the guides; the guides
   (`docs/workspaces.md` rewritten in section 1's words, the mentions in
   `docs/limits.md` and `docs/plugins.md`, the glossary's sentence that a
   Workspace has exactly one runtime "until" this part). After it: nothing
   on screen or in the guides says a Workspace runs somewhere.
2. **Several runtimes in a Workspace, one shown at a time** (about 8 tasks).
   The list's operations and their rules (D11 to D14, D33 to D35); "Add
   runtime…" and a runtime's "Remove…"; the root opens a Workspace at a
   runtime; the Runtime selector as a line or a menu, without live rows,
   which switches the shown runtime by building the shell again, as a
   switch of Workspaces does (so chat tabs close on it, in this plan only);
   the choice and the per-runtime values in `app-state.json`, with whose
   the older values are and what is written for an older app (D20, D51); the
   guide. After it: one Workspace can use this computer and other machines,
   each with its own limits and sign-ins, one at a time.
3. **Every active runtime connected at once** (about 10 tasks). A session
   per runtime in the shell's state (D21, D22 for the state's own keys); the
   selector's live rows, counts and marks, and the Workspace's dot (D23);
   the popover per runtime (D28); adding, editing and removing a runtime of
   the open Workspace start, restart and stop one link; "Stop connecting"
   (D29); two entries on one daemon (D40); the per-runtime failures (D39,
   D41); quitting and switching; the guide. The lists still show the one
   runtime the selector has, now without building the shell again. After
   it: the selector shows every runtime's state, and switching is instant
   and closes nothing.
4. **The lists of the whole Workspace** (about 10 tasks). The pair as the
   key of agents, intents and repositories through the views and the tabs
   (D22); the Agents and Intents lists put together and marked (D26); "All
   runtimes" and its default (D24); where new work goes (D37); tabs of
   several runtimes (D27); the panes that are one daemon's (D25, D17, D18);
   the banner for several (D31); the dimmed rows and the refusals (D39); the
   guide. After it: the design is built.

The install over SSH's screens (its Tasks 8 to 12) are planned again and
built after the first plan has merged and `main` has been merged into that
plan's branch (D42, D47). The plans of A2, E1, A1's fourth and D2's second that draw in
the shell follow D25 and D44 when they are written.

## Left to the builder

- The names of the types and functions, and where the sessions live between
  `AppRoot`, `Shell` and `ShellState`.
- The layout of a Workspace's card and a runtime's row on the page, of the
  selector, its rows and its compact marker, and of the mark on a row,
  within the texts given.
- Whether the kit's menu can show a popover beside its highlighted row. If
  it cannot, the popover on the closed selector (D28) meets the owner's
  requirement by itself, and each row keeps its word and its mark.
- Which item takes the first place when a first runtime is removed and the
  next one is of a kind this version does not know: the app must still
  write a `runtime` with a `kind` in text (D8), and refuses the remove when
  it cannot.
- Whether "Add runtime…" offers the next free HTTPS port when another
  runtime of the list is on the same destination (two daemons on one machine
  cannot both listen on 7443; today the second says "Port 7443 is already
  in use").
- How the frozen older reader is kept out of the shipped crate.
- The wording of sentences not quoted here, in the app's voice and inside
  section 1's table.
- The files and names of the tests.

## Changes other documents need

Made by the first plan unless said:

- `2026-11-23-smithagents-architecture-design.md`: the glossary's "Until one
  Workspace can span several … a Workspace has exactly one"; the roadmap's
  heading "where a Workspace runs" for chain B; the open question about
  several runtimes, which this design answers.
- `2026-11-28-workspaces-and-remote-runtimes-design.md`: "One daemon home is
  one Workspace" (a daemon's folder is one runtime of one Workspace); its
  start page and card, which this design redraws.
- `2026-11-29-sign-in-service-design.md`, when its plans are written: "this
  Workspace's own sign-in folder" and the like are a runtime's; its card
  button and popover follow D44.
- `docs/workspaces.md`, `docs/limits.md`, `docs/plugins.md`: section 1.
- `docs/superpowers/plans/2026-11-28-install-over-ssh.md` (on its branch):
  D42 and D47, when its Tasks 8 to 12 are planned again.
- `docs/plugins.md`: its quotations of the daemon's three sentences (D49).

## Decisions that are the designer's, not the owner's words (to verify)

1. D1: one vocabulary; what may and may not be said of a Workspace and of a
   runtime (the runtime's definition is the owner's); "destination" is not a
   label for a runtime in the app.
2. D2: a runtime's shown name is its own name, else "This computer" or the
   SSH destination; shown names differ within a Workspace.
3. D3: everything on a machine is said of the runtime; the table of texts;
   a test keeps the vocabulary.
4. D4: a new home's built-in Workspace is "Main"; the open Workspace can be
   renamed.
5. D5: runtimes are peers put together in the app; the home-and-workers
   pick of 2026-11-28 is replaced.
6. D6: a Workspace has one or more runtimes, in the order added; never
   none.
7. D7: a runtime has its own id; a first runtime without one has its
   Workspace's.
8. D8: the file keeps version 1 and `runtime` (the first runtime), with the
   others in `more_runtimes`; nothing is rewritten at launch.
9. D9: the built-in Workspace's first runtime is always this computer.
10. D10: what cannot be read is kept per runtime; runtimes never set the
    file aside.
11. D11: a daemon belongs to one Workspace.
12. D12: within a Workspace a machine is one runtime; at most one "This
    computer".
13. D13: this computer's daemon keeps the Workspace's folder; adding it
    again uses it again.
14. D14: at most 16 runtimes in a Workspace.
15. D15: a repository is a runtime's; the same one on two runtimes is two.
16. D16: intents, dependencies, the queue and routines are each runtime's.
17. D17: each runtime keeps its own feedback target.
18. D18: plugins, records and tools are a runtime's, never merged.
19. D19: secrets, sign-ins, limits and agent defaults show for one runtime
    at a time; only counts of rows are added up.
20. D20: `app-state.json` stays per Workspace and gains per-runtime values.
21. D21: every active runtime is connected at once, a link each.
22. D22: a model per runtime; every row keyed by the runtime's id and the
    daemon's.
23. D23 (its details): a line for one runtime, a menu for several; what a
    row shows; the Workspace's dot.
24. D24: choosing a runtime filters, directs new work and sets the panes;
    "All runtimes" lists everything and is the default.
25. D25: under "All runtimes" a pane that is one daemon's names its runtime
    and lets it be changed there.
26. D26 (its details): the mark is the runtime's name in text; the order of
    the merged lists.
27. D27: the selector never closes a chat tab.
28. D28 (its details): what the popover says and in what order, on a row of
    the menu as on the selector; it holds no button.
29. D29: "active" means the app connects to it; "Stop connecting"; at least
    one stays.
30. D30 (its detail): a status message names its runtime.
31. D31: the banner speaks of the runtimes the selector shows.
32. D32 (its details; that a new Workspace is a name and a first runtime,
    this computer by default, is the owner's): the runtime's fields are one
    group, shared with "Add runtime…", with an optional runtime name.
33. D33: adding a runtime is allowed on the open Workspace.
34. D34: renaming always; an edit reconnects one runtime; a runtime never
    changes kind.
35. D35: removing a runtime deletes and stops nothing; the last one stays.
36. D36: removing a Workspace is as built.
37. D37: new work goes where its repository is.
38. D38: no "any runtime"; nothing moves between runtimes.
39. D39: each runtime fails and recovers by itself; what shows.
40. D40: two entries on one daemon are caught at connect.
41. D41: the version rule stays per runtime.
42. D42: how the install over SSH's screens change frame, and the order.
43. D43: a provider's machine is a runtime's entry; what this leaves B2.
44. D44: what is one daemon's shows in the popover and in Settings, per
    runtime.
45. D45 (its details; that a Workspace's card lists its runtimes is the
    owner's): one row per runtime on the Workspaces page, each with a menu
    of its own beside the Workspace's.
46. D49 (its details; that the daemon's sentences count is the
    coordinator's ruling): the three rewordings; in the daemon's code the
    word "Workspace" is never used at all; the vocabulary test also reads
    the client's code.
47. D50 (its rules; the constraints are the coordinator's ruling): which
    runtime keeps an id that repeats; the built-in Workspace's first runtime
    is always usable; the shapes of `name` and `connect`; a kept item is
    shown by its name or its place.
48. D51 (its write rule; whose the older values are is the coordinator's
    ruling): the new app keeps writing the two top-level keys, as the values
    of the runtime whose id is the Workspace's; from the second plan its
    store keeps keys it does not know.
49. The split into four plans.

## The coordinator's rulings after the builder check

On 2026-11-30 a builder read this design to plan from it and named six
things it would have had to guess. None was the owner's to answer; the
coordinator ruled on each, and each is a numbered decision above, with its
cost if wrong.

1. D46: in the first plan the SSH fields of the open Workspace's runtime
   stay disabled, as built; the exception and the restart in place come with
   the install plan's Tasks 9 and 10 and with the third plan.
2. D47: the first plan starts from `main` after the small fix and the plugin
   tools' second plan; the install plan builds its machine side on its own
   branch, and its sentences are reworded when its Tasks 8 to 12 are planned
   again after it meets `main`; the vocabulary test and a table of texts
   make sure none slips.
3. D48: a rename reaches a sentence when that runtime's link is next
   started; the third plan is where it reaches a running link.
4. D49: the daemon's own sentences count; a daemon speaks of itself; three
   sentences are reworded in the first plan, text only.
5. D50: a runtime id is unique across the whole file; an item whose id
   repeats or cannot be used is kept exactly as read and never used; nothing
   about a runtime sets the file aside.
6. D51: the values `app-state.json` holds today belong to the runtime whose
   id is its Workspace's id.

## Questions for the owner

Each has the decision taken meanwhile. They are the five whose answer would
change the most.

1. **Does anything need to span runtimes?** Decided meanwhile: no (D5, D16,
   D38). Each runtime has its own queue, intents and repositories; you pick
   the runtime by picking the repository; there is no "any runtime" and the
   product never spreads work. If you want one queue for a Workspace that
   hands work to whichever runtime has room, that is a later part on top of
   this one, with a protocol between daemons.
2. **Are the Agents and Intents lists one list each, with every row marked
   by its runtime, and does choosing a runtime both filter them and say
   where new work goes?** Decided meanwhile: yes to both, with "All
   runtimes" as the default when a Workspace has two or more (D24, D26).
   You asked the first half as a question on 2026-11-29 and have not
   confirmed it.
3. **What makes a runtime "active"?** Decided meanwhile: the app connects to
   it; you can stop connecting to one; the selector appears when two or more
   are active, and a runtime that fails stays in it with its failure (D29).
   If you meant "connected right now", a failing runtime would leave the
   selector instead.
4. **May one Workspace have two runtimes on this computer?** Decided
   meanwhile: no, natively; a container that holds a daemon is the second
   (D12). You have several subscriptions: two daemons started as you on this
   computer are no wall between their agents and share one agy login, which
   is why a second native one is refused. If you want it anyway, it is one
   more key in the file and a folder of its own.
5. **Should removing a runtime, or a Workspace, stop its daemon?** Decided
   meanwhile: no (D35, D36); nothing is stopped or deleted, and the question
   says what keeps running. A daemon on another machine then runs, and with
   HTTPS listens, until you stop it by hand. Once the install over SSH can
   stop a daemon, Remove could offer it. This was first asked on 2026-11-28
   and is still open.
