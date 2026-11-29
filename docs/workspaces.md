# Workspaces

A **Workspace** is a set of repositories with their agents, queue and routines, and the daemon that does their work. Each Workspace has its own daemon with its own home: its own database, agents, intents, chats, repositories, installed plugins, secrets and limits. The app opens one Workspace at a time, in its one window, and switches between them without being restarted.

The first Workspace, **Local**, is the one the app had before there were several. Its daemon home is the app home, `~/.smithagents` (or `SMITHAGENTS_HOME` when set), and nothing of it moved: an existing home opens as Local, with everything where it was. Every other Workspace keeps its daemon home and its app files in a folder of its own, `~/.smithagents/app-workspaces/<id>/`. In the other guides, `<home>` is `~/.smithagents` for Local and that folder for any other Workspace.

Contents: [the card and the start page](#the-card-and-the-start-page), [a new Workspace](#a-new-workspace), [what a new Workspace starts without](#what-a-new-workspace-starts-without), [limits](#limits), [switching and quitting](#switching-and-quitting), [removing a Workspace](#removing-a-workspace), [where the files are](#where-the-files-are), [when the list cannot be read](#when-the-list-cannot-be-read), [a second app process](#a-second-app-process), [another tool's files in the app home](#another-tools-files-in-the-app-home), [not built / known gaps](#not-built--known-gaps).

## The card and the start page

**The card**, at the top of the left pane above Agents, is the open Workspace: its name, where it runs ("This computer") and a dot for its connection, in the theme's colour for connected, for connecting or reconnecting, and for failed. A local Workspace fails only when another version of the daemon runs for it, the one failure it does not get over by itself; anything else reads as connecting. In the compact pane the card is the name's initial with the dot, and its tooltip says the name and where it runs.

A click on the card opens its menu: every Workspace this version opens, by name, the open one checked, then **New Workspace…** and **Workspaces…**. Choosing a Workspace opens it; **New Workspace…** shows the start page with its New form; **Workspaces…** shows the start page. The menu lists the Workspaces as they are when it opens.

**The start page** shows with **Workspaces…** in the card's menu, **SmithAgents → Workspaces…** in the menu bar, or ⇧⌘O. It covers the window below the title bar. The open Workspace stays connected underneath, and its chat pages are hidden until the page closes. **Back to \<name\>**, at its top, or Escape returns to it.

Under the heading "Workspaces" and the sentence "A Workspace groups repositories, agents, a queue and routines with the runtime they run on.", the page has **New Workspace** and one row per Workspace: its name, where it runs, **Open** (on the open Workspace, **Back to it**, which only closes the page) and a menu.

| Row | Its menu |
| --- | --- |
| Local | **Edit…** only: Local is built in and is never removed |
| Another Workspace | **Edit…** and **Remove…** |
| The open Workspace | both disabled, under "Open another Workspace first." |
| "Needs a newer SmithAgents" | **Remove…** only, and no **Open**: a newer SmithAgents wrote an entry of a kind this version does not know. It is kept in the list as it is, never opened and never edited. |

**Edit…** opens a form with the Workspace's name; **Save** stores it, **Cancel** or Escape closes the form and keeps the old name. The open Workspace cannot be renamed, so Local can be renamed once there is another Workspace to open.

A name is 1 to 60 characters, stored without the spaces around it and on one line (its line breaks and tabs become spaces). Names need not be unique. What the form refuses: "Enter a name", "A name has at most 60 characters."

## A new Workspace

**New Workspace** opens a form in the page: **Name**; **Where it runs**, "This computer", the only choice in this version; **Create Workspace** and **Cancel**. Enter in the name is **Create Workspace**. Escape closes the form, and the next Escape the page. Choosing the form that is already open keeps it and what you typed (**New Workspace…** in the card's menu while the New form is open, **Edit…** on the row being edited); choosing another one takes its place (**Edit…** on a row while the New form is open, **New Workspace…** in the card's menu while an Edit form is).

**Create Workspace** makes the Workspace's folder (`~/.smithagents/app-workspaces/<id>/`, readable by you alone), adds it to the list and opens it. Nothing is half made: if the folder cannot be made, or the list cannot be saved, the new Workspace is not added, a folder made for it is removed again while it is still empty, and the form says why ("Could not create the folder /path/to/folder: …", "Could not save the list of Workspaces: …").

## What a new Workspace starts without

A new Workspace's daemon starts on an empty home. Nothing is copied from another Workspace:

- **Repositories.** Add them in Settings → Source repositories.
- **Installed plugins.** They live in `<home>/plugins/`: install them again in the new Workspace. The built-in plugins beside the daemon, and Feedback, which is compiled into it, are there in every Workspace.
- **`secrets.toml`.** Each daemon reads its own `<home>/secrets.toml`: copy the file into the new folder (it must not be writable by group or others) or write the entries again. Secrets taken from `SMITHAGENTS_SECRET_…` variables reach every daemon the app starts.
- **Limits** and the rest of the agent defaults (**Agents working at once** among them) start as a new daemon has them: every limit off (see [limits](#limits)).
- Agents, intents, chats, the queue, routines and the Feedback draft: none.

## A sign-in per Workspace

Each Workspace's daemon reads its own `<home>/secrets.toml`, whose `[agent_env]` names the variables that Workspace's agents are given ([the agent's environment](plugins.md#the-agents-environment) says how). So each Workspace can run its agents under a sign-in of its own, such as a Claude subscription of its own:

- **Give its `[agent_env]` a `CLAUDE_CODE_OAUTH_TOKEN` pointer** to a token `claude setup-token` made for that subscription, kept behind a variable, a command or a provider: `CLAUDE_CODE_OAUTH_TOKEN = { command = ["/path/to/acme-cli", "token", "studio"] }`. Never the token itself: the file holds pointers only. Or give it `CLAUDE_CONFIG_DIR`, a folder of that Workspace's own, which picks the login Claude Code stored when you signed in with that variable set, and holds that Workspace's Claude Code settings.
- **Then none of the daemon's own sign-in variables reaches its agents**: for Claude Code, its provider switches, its credentials, `ANTHROPIC_BASE_URL` and `ANTHROPIC_CUSTOM_HEADERS`. Only what `[agent_env]` names is set. A Workspace whose `[agent_env]` names none of them gives its agents the sign-in its daemon inherited, as before. Which variables those are is the agent program's own rule: Claude Code's is the only one yet, and each agent program brings its own.
- **Two Workspaces point at two different variables or commands, never at one.** Every daemon the app starts on this computer gets the app's environment, the same for each, so a variable both pointed at would give both the same sign-in. An agent also inherits its daemon's environment, so a variable that holds one Workspace's token is in the environment of the other Workspaces' agents too, under its own name: Claude Code does not read it, but an agent's tools can. A command or a provider keeps the token out of the daemon's environment, and so out of every agent's.
- **A Workspace whose runtime is another machine** has its daemon read the `secrets.toml` of its home on that machine, and this computer's variables do not reach it: a pointer there names a variable, a command or a provider of that machine.

What the daemon cannot do about a sign-in (an `apiKeyHelper` in Claude Code's settings outranks the token, and nothing says which account ran a turn) is under [the agent's environment](plugins.md#the-agents-environment) too.

## Limits

Each Workspace has its own daemon, and the limits are that daemon's ([Limits](limits.md)): it keeps them, its token counts, the plan's readings and **Agents working at once**. A new Workspace starts with every limit off. Two Workspaces can work at once, each within its own limits; nothing is shared or added up across them. Workspaces on this computer read the same machine, so the same CPU, memory or disk limit set in each holds each of their queues while the computer is busy. A token budget or **Agents working at once** counts one Workspace only: three Workspaces with a budget of 5M tokens a day can use 15M between them.

## Switching and quitting

Opening another Workspace closes the shell of the one you leave: its layout is saved, its chat pages close and its link to its daemon stops. Then the app builds the shell of the one you open, with its own daemon (started when it is not running): the banner says "Connecting to \<name\>…" until it is connected. Text typed and not sent in the Workspace you leave, such as an intent's draft, is not kept. A Feedback upload in progress is cut off; its draft stays, and **Submit** works again once you are back.

**A switch or a quit does not stop a daemon.** It keeps running, and keeps working through its queue, until it has been idle for ten minutes: no app connected to it, no agent working, no Feedback submission running and no intent waiting for a limit to end. Then it stops by itself. Opening its Workspace again before then connects to it as it is. So the daemons of two Workspaces can work at the same time, and a Workspace you switched away from goes on with the intents it had queued.

To stop a daemon by hand, send it SIGTERM. It writes its process id to `<home>/run/daemon.json`:

```sh
home=~/.smithagents/app-workspaces/<id>   # ~/.smithagents for Local
kill "$(jq -r .pid "$home/run/daemon.json")"
```

It then stops as it does when idle: it stops answering, lets a pass of the queue in progress end, stops its plugins and removes `run/daemon.json`. No `run/daemon.json` means it is not running. Stop it only while none of its agents is working, unless you mean to cut that work off. The open Workspace's daemon is started again by the app, which reconnects to it.

## Removing a Workspace

**Remove…** asks first: "Remove \<name\> from this app?", "Its folder, /path/to/folder, stays on disk with its intents and chats. Work it has queued keeps running until it is done." **Cancel** is the default; Enter and Escape cancel.

**Removing deletes nothing.** It takes the Workspace out of the list only: its folder, its daemon home, database, worktrees and app files stay as they are. Its daemon, if it is running, is not stopped: it works through what it has queued, unseen, and stops once idle ([switching and quitting](#switching-and-quitting) says how to stop it sooner). The app has no way to add a folder back; you can, by hand.

**To bring a Workspace back**, quit SmithAgents (the app writes the whole list at every switch, and would write over your change), then add an entry to the `workspaces` list of `~/.smithagents/app-workspaces.json`, with the folder's name as its id:

```json
{ "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } }
```

The id is the folder's name exactly, in lower case with its hyphens; the name is any name of 1 to 60 characters. The folder does not record the Workspace's name, but its `worktrees/` folder names the repositories it had. Check the file before you open the app: a file it cannot understand is set aside ([below](#when-the-list-cannot-be-read)). Without a list file at all, write a whole one:

```json
{ "version": 1, "last_opened": null,
  "workspaces": [
    { "id": "local", "name": "Local", "runtime": { "kind": "local" } },
    { "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } } ] }
```

**To delete a Workspace's data**, remove it from the list first, make sure its daemon is not running (above), then delete its folder, `~/.smithagents/app-workspaces/<id>/`. Its agents' worktrees were in that folder: each repository still lists them until you run `git worktree prune` in it, and the agents' branches stay in the repositories. Local's data is the app home itself: there is nothing to delete for it but what you delete by hand.

## Where the files are

| Path | What it is |
| --- | --- |
| `~/.smithagents/app-workspaces.json` | The list of Workspaces, the app's. Written whole and atomically, readable by you alone, when you open, create, rename or remove a Workspace. |
| `~/.smithagents/app.lock` | An empty file. The app process that holds its lock is the one that may change the list ([a second app process](#a-second-app-process)). |
| `~/.smithagents/app-workspaces/<id>/` | The folder of a Workspace other than Local, readable by you alone: its daemon home and its app files. |
| `~/.smithagents/` | Local's daemon home and app files, and the app files every Workspace shares. |

| App file | Kept |
| --- | --- |
| `app-layout.json`: the panes' sizes and which are open | once, in the app home: shared by every Workspace |
| `app-window.json`: where the window is | once, shared |
| `app-settings.json`: the appearance settings | once, shared |
| `app-state.json`: the right pane open, the repository last chosen, the Settings sections closed | per Workspace, in its folder |
| `feedback/draft/`: the Feedback draft | per Workspace, in its folder |

A daemon home holds the daemon's database (`smithagents.db`), its agents' worktrees (`worktrees/`), its installed plugins (`plugins/`), `secrets.toml`, and `run/`: `daemon.json` (its port, token and process id while it runs), `daemon.log` and `daemon.lock`.

**The list's file**, for example:

```json
{ "version": 1,
  "last_opened": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
  "workspaces": [
    { "id": "local", "name": "Local", "runtime": { "kind": "local" } },
    { "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } } ] }
```

- `local` is always in the list, first when the file lacks it, named "Local".
- Every other id is a UUID in lower case with hyphens; it is the name of the Workspace's folder.
- `last_opened` is the Workspace opened at launch: when it names no Workspace this version opens, Local opens.
- Nothing in the file is a secret: no token, fingerprint, password or key.
- A key the app does not know, at the top, on an entry or inside its `runtime`, is kept, with its value and its place, whenever the app writes the file. An entry of a `kind` this version does not know is kept whole.

## When the list cannot be read

**A file the app reads and cannot understand is set aside.** That is a file that is not JSON or not an object; one whose `version` is not 1; one with no `workspaces` list; an entry with no id, or an id that is neither `local` nor a UUID in lower case, or the id of an earlier entry; an entry that is not an object; an entry with no `runtime.kind`; `local` of another kind; an entry without a name in text (one of a newer kind too), or an entry of kind `local` whose name is blank; or a `last_opened` that is neither an id nor `null`. The app renames the file to `app-workspaces.json.unreadable`, beside it, starts with Local alone, and says "The list of Workspaces could not be read. It was set aside as app-workspaces.json.unreadable." in the status bar and, for as long as it runs, on the start page. Nothing else is touched: every Workspace's folder, daemon and data is still there. At the next launch nothing more is said, since there is no unreadable file any more.

To recover, quit SmithAgents and repair `app-workspaces.json.unreadable`: run from a terminal, the app's log says why it could not be read, naming the entry by its place in the list and its id. Then rename it back to `app-workspaces.json`, or, if the app has written a new list since (it does at the first switch or create), copy the entries you want into that one. A Workspace left out can be brought back as [above](#removing-a-workspace).

**A list the app cannot read, or cannot set aside, is held.** When the file cannot be read at all (its permissions, an error of the disk) it may well be a good list, so it is never moved; and the set-aside itself fails when something is already at `app-workspaces.json.unreadable` (an older one: it is never replaced). Either way the file stays where it is, Local opens and is the only Workspace listed, and the status bar and the start page say "The list of Workspaces could not be read or set aside (\<why\>). Changes to the list are not saved.": the app writes nothing to the list until it is opened again, so the file is never written over. **Create Workspace** fails with "Could not save the list of Workspaces: …", and nothing is made. Fix the cause (the file's permissions, or move the older `.unreadable` file away) and open the app again.

## A second app process

Only one app process per app home changes the list: the first one opened, which takes the lock of `~/.smithagents/app.lock`. A second SmithAgents opened on the same home (from another copy of the app, say) reads and shows the list, opens and switches Workspaces, and changes nothing in it: it does not remember the Workspace you opened last, and **Create Workspace**, **Save** and **Remove** say "SmithAgents is already open on this computer. Changes to the list of Workspaces are not saved in this window." So does its status bar, and its start page for as long as it runs. It never sets an unreadable list aside either.

It stays so for as long as it runs, also after the first one quits, when that sentence is no longer true: quit it and open it again to change the list there. Both processes still write the shared app files, and the same Workspace's `app-state.json` and draft when both have it open; the last to write wins, as before there were several Workspaces. Where the lock cannot be taken at all (a file system without locks), nothing guards the list, and the app logs it.

## Another tool's files in the app home

The app home may be shared with another tool that keeps a `workspaces.json` or a `workspaces/` folder there. The app never reads, renames, writes, lists or creates either: its own list is `app-workspaces.json` and its folders are under `app-workspaces/`, named like the app's other files in the home (`app-layout.json`, `app-state.json`, `app.lock`).

## Not built / known gaps

- **Only this computer.** A Workspace runs its daemon on this computer; a Workspace on another machine, over SSH, is planned.
- **No first repository in the New form.** Add repositories once the Workspace is open.
- **Nothing is carried over** from one Workspace to another: no repositories, plugins or secrets.
- **Remove does not stop the daemon**, and the app has no way to add a removed folder back or to delete a Workspace's data: both are by hand, as above.
- **A second app process stays read-only** after the first quits.
