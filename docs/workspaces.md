# Workspaces

A **Workspace** is a set of repositories with their agents, queue and routines, and the daemon that does their work. Each Workspace has its own daemon with its own home: its own database, agents, intents, chats, repositories, installed plugins, secrets and limits. The daemon runs on this computer, or on another machine the app reaches with `ssh` ([a Workspace on another machine](#a-workspace-on-another-machine)). The app opens one Workspace at a time, in its one window, and switches between them without being restarted.

The first Workspace, **Local**, is the one the app had before there were several. Its daemon home is the app home, `~/.smithagents` (or `SMITHAGENTS_HOME` when set), and nothing of it moved: an existing home opens as Local, with everything where it was. Every other Workspace keeps its daemon home and its app files in a folder of its own, `~/.smithagents/app-workspaces/<id>/`. In the other guides, `<home>` is `~/.smithagents` for Local and that folder for any other Workspace.

Contents: [the card and the start page](#the-card-and-the-start-page), [a new Workspace](#a-new-workspace), [a Workspace on another machine](#a-workspace-on-another-machine), [what a new Workspace starts without](#what-a-new-workspace-starts-without), [a sign-in per Workspace](#a-sign-in-per-workspace), [limits](#limits), [switching and quitting](#switching-and-quitting), [removing a Workspace](#removing-a-workspace), [where the files are](#where-the-files-are), [when the list cannot be read](#when-the-list-cannot-be-read), [a second app process](#a-second-app-process), [another tool's files in the app home](#another-tools-files-in-the-app-home), [not built / known gaps](#not-built--known-gaps).

## The card and the start page

**The card**, at the top of the left pane above Agents, is the open Workspace: its name, under it the line of its runtime, and a dot for its connection, in the theme's colour for connected, for connecting or reconnecting, and for failed. A local Workspace fails only when another version of the daemon runs for it, the one failure it does not get over by itself; anything else reads as connecting. In the compact pane the card is the name's initial with the dot.

**The runtime's line**, the card's second line, names the Workspace's runtime: "This computer", or for a Workspace on another machine its SSH destination and, while connected, how the app reaches its daemon: `dev@build.example · HTTPS` or `dev@build.example · SSH port-forward`. While not connected it is the destination alone, such as `dev@build.example`, and from the next connect on it says how that connect reached the daemon: the way of the last one may be gone. In the expanded card the line is a keyboard stop of its own (Tab reaches the card, then its line): its accessible name is "Runtime: \<line\>", and the line's description is what the popover says. In the compact pane there is no line: the card's own name says it ("Workspace \<name\>, Runtime: \<line\>, connected"), and the card is one keyboard stop, whose description is what the popover says. Hovering the name shows the card's tooltip, the name and "Runtime: \<line\>".

**The runtime's popover** shows when the pointer rests on the runtime's line for a moment (in the compact pane, on the card), and while the line (the compact card) has the keyboard's focus; it goes when the pointer has left the line and the popover, or with Escape. The pointer can move into it, to read its text. It never takes the focus, and it never shows over the card's menu or the start page. It says, one per line: the runtime's line (in the compact pane, after the Workspace's name); on an SSH port-forward, why; then, while connected, a held queue in the warning colour and the machine's readings, or "No readings yet." before the daemon has said them, and while it has said neither a hold nor a number ([Limits](limits.md#what-the-app-shows) has every sentence); while not connected, "connecting" or "not connected". It says what is true at each moment, also while it is open: a new reading, a hold that starts or ends, a new path or a dropped link show at once. The reasons for a port-forward:

- "Port 7443 on build.example cannot be reached from this computer." (the port refused, was closed, or did not answer, from here)
- "Port 7443 on build.example is answered by something other than this Workspace's daemon." (something answered on that port, but not with the secure connection of the daemon whose certificate was read over SSH: the token is not sent there)
- "This Workspace always uses an SSH port-forward." (the Workspace's choice). When its daemon was started with HTTPS before that choice, the popover adds under it "Its daemon still listens for HTTPS on port 7443, as it was started. Stop it on that machine to close the port." (the port is the one the daemon's lockfile there names; [a change takes effect at the daemon's next start](#a-change-takes-effect-at-the-daemons-next-start))
- "build.example is reached through another machine, so this Workspace uses an SSH port-forward." (your SSH config reaches it through a jump host or a proxy command)
- "The daemon on build box was started without HTTPS. It uses HTTPS after its next start."

**A held queue** is seen without the popover: while an intent is Queued under a limit that holds every intent, the runtime's line carries a dot in the warning colour at its end (in the compact pane, at the card's top right), and the line's and the card's names end with ", queue held".

A click on the card, its line included, opens its menu (so do Enter and Space on the card or on its line): every Workspace this version opens, by name, the open one checked, then **New Workspace…** and **Workspaces…**. Choosing a Workspace opens it; **New Workspace…** shows the start page with its New form; **Workspaces…** shows the start page. The menu lists the Workspaces as they are when it opens.

**The start page** shows with **Workspaces…** in the card's menu, **SmithAgents → Workspaces…** in the menu bar, or ⇧⌘O. It covers the window below the title bar. The open Workspace stays connected underneath, and its chat pages are hidden until the page closes. **Back to \<name\>**, at its top, or Escape returns to it.

Under the heading "Workspaces" and the sentence "A Workspace groups repositories, agents, a queue and routines. Its agents run on its runtime: this computer, or another machine.", the page has **New Workspace** and one row per Workspace: its name, its runtime's line ("Runtime: This computer", or "Runtime: " and the SSH destination), **Open** (on the open Workspace, **Back to it**, which only closes the page) and a menu.

| Row | Its menu |
| --- | --- |
| Local | **Edit…** only: Local is built in and is never removed |
| Another Workspace | **Edit…** and **Remove…** |
| The open Workspace | both disabled, under "Open another Workspace first." |
| "Needs a newer SmithAgents" | **Remove…** only, and no **Open**: a newer SmithAgents wrote an entry of a kind this version does not know. It is kept in the list as it is, never opened and never edited. |
| "This version of SmithAgents cannot read this Workspace." | **Remove…** only, and no **Open**: a Workspace on another machine with a value this version refuses (a newer SmithAgents may have written it, or a hand edit), or a blank name. It is kept in the list as it is, never opened, never edited and never handed to `ssh`. |

**Edit…** opens a form with the Workspace's name, its runtime as a line, "Runtime: This computer" or "Runtime: Another machine, over SSH" (a Workspace never moves between this computer and another machine), and, for one on another machine, its SSH fields filled in ([below](#a-workspace-on-another-machine)); **Save** stores them, **Cancel** or Escape closes the form and keeps what was there. The open Workspace cannot be edited, so Local can be renamed once there is another Workspace to open.

A name is 1 to 60 characters, stored without the spaces around it and on one line (its line breaks and tabs become spaces). Names need not be unique. What the form refuses: "Enter a name", "A name has at most 60 characters."

## A new Workspace

**New Workspace** opens a form in the page: **Name**; **Runtime**, "This computer" (chosen) or "Another machine, over SSH", which shows the SSH fields ([below](#a-workspace-on-another-machine)); **Create Workspace** and **Cancel**. Enter in any field is **Create Workspace**. Each choice of **Runtime** and **Connection** is a Tab stop; the arrow keys move to the other choice and choose it, as in Settings. Escape closes the form, and the next Escape the page. Choosing the form that is already open keeps it and what you typed (**New Workspace…** in the card's menu while the New form is open, **Edit…** on the row being edited); choosing another one takes its place (**Edit…** on a row while the New form is open, **New Workspace…** in the card's menu while an Edit form is).

**Create Workspace** makes the Workspace's folder (`~/.smithagents/app-workspaces/<id>/`, readable by you alone), adds it to the list and opens it. A Workspace on another machine has that folder too, for its app files on this computer. Nothing is half made: if the folder cannot be made, or the list cannot be saved, the new Workspace is not added, a folder made for it is removed again while it is still empty, and the form says why ("Could not create the folder /path/to/folder: …", "Could not save the list of Workspaces: …").

## A Workspace on another machine

Its daemon runs on a machine you reach with `ssh`, with its home there. The app runs the system's `ssh` with your SSH keys and agent, and never asks for a password: `ssh <destination>` must work in a terminal without asking anything. Every call is `ssh -T -o BatchMode=yes …`, so a host key you have not accepted yet, or a key that needs a passphrase the agent does not hold, fails with a sentence that says so.

<a id="before-the-first-connect"></a>**Before the first connect**, on that machine:

1. **Put the daemon there by hand.** The app does not install it in this version. Build `smithagentsd` for that machine's system and processor from the same version of SmithAgents as this app (`cargo build --release -p smithagents-server --bin smithagentsd`), and put it, executable, at `<folder>/bin/smithagentsd`, `<folder>` being the Workspace's **Folder on that machine** (`~/.smithagents/bin/smithagentsd` by default). The built-in plugins are files in a `plugins` folder beside the daemon: copy that folder to `<folder>/bin/plugins/` as well, or that daemon has none of them. Its `smithagentsd --version` line must be this app's own, version and protocol: the app's check reads it, and refuses a daemon of another one with a sentence that names what this app needs. Until it is there, opening the Workspace says "SmithAgents is not installed on \<name\>."; one that cannot run, or says no version this app reads, "The SmithAgents daemon on \<name\> cannot be used by this app."
2. **The agent program and `git` must be on your login shell's `PATH` there.** Only `PATH` is taken from that shell (the start asks `$SHELL -l` for it): variables its profile exports do not reach the daemon, which runs with the environment `ssh` gives a command on that machine. Neither do this computer's `SMITHAGENTS_SECRET_…` variables: give that daemon its secrets in its own `secrets.toml` ([below](#what-a-new-workspace-starts-without)).
3. **The port-forward signs in on a connection of its own.** The check and the start run `ssh` as your SSH configuration says, so they ride a shared connection (`ControlMaster`) when one is open; the port-forward never does (`-o ControlMaster=no -o ControlPath=none`). So a host that needs a password or a second factor, and that you reach today over a shared connection, passes the check and fails the forward. Try it by hand: `ssh -o ControlMaster=no -o ControlPath=none <destination> true` must end without asking anything.
4. **A machine that ends your processes at logout.** On Linux with systemd-logind set to `KillUserProcesses=yes` (most distributions ship it as `no`), the daemon the app starts ends with the start's SSH session, a moment after it started, and the Workspace never stays connected. `loginctl enable-linger` does not keep it by itself: it keeps your user's own service manager running after logout, while the daemon runs in the SSH session, which is ended. On such a machine your user must be left out of that rule (`KillExcludeUsers=` in `/etc/systemd/logind.conf`), or the rule turned off (`KillUserProcesses=no`), by whoever runs the machine.
5. **Your own forwards apply to the port-forward.** The check and the start set up none of the forwards written in your SSH configuration for that host (`LocalForward`, `RemoteForward`, `DynamicForward`: they run with `-o ClearAllForwardings=yes`). Those forwards do apply to the port-forward's connection, which cannot clear them without clearing its own: it holds them while the Workspace is open, and it cannot start while another session holds one of them (the banner then shows ssh's own line; for a local forward it is `Could not request local forwarding.`). Keep such forwards for another `Host` name of that machine.

**The SSH fields**, in this order:

| Field | Default | Text under it |
| --- | --- | --- |
| **SSH destination** | empty, `user@host` in grey | What you would type after "ssh": user@host, or a Host from your SSH config. SmithAgents uses your SSH keys and agent. It never asks for a password and stores none. |
| **SSH port** | blank: SSH decides (your SSH config, else 22) | |
| **Folder on that machine** | `~/.smithagents` | SmithAgents keeps the daemon, its database and agent worktrees here. |
| **Connection**: "HTTPS, with an SSH port-forward when the port cannot be reached" | chosen | The daemon listens on this port on every network address of that machine (0.0.0.0) unless you change Listen address. It answers nothing without this Workspace's token. |
| **HTTPS port**, with HTTPS only | 7443 | |
| **Connection**: "Always an SSH port-forward" | | From its next start, the daemon opens no network port. It depends on the SSH connection staying up. |
| **Advanced: Listen address**, with HTTPS only | `0.0.0.0` | |
| **Advanced: Address this computer connects to**, with HTTPS only | blank, "the SSH host" in grey: the host `ssh` reaches | |

What a field refuses, under it; nothing is created or saved while one shows:

- SSH destination: "Enter an SSH destination"; "An SSH destination is user@host or a host name, without spaces." (1 to 255 of the letters, digits and `. _ @ : % [ ] -`, not starting with `-`, with a user and a host around an `@`); "An SSH destination has at most 255 characters."
- A port: "Enter a port from 1 to 65535".
- The folder: "Enter an absolute path, or one that starts with ~/"; "Enter a path without a single quote, a backslash, an exclamation mark or a line break." (the folder travels to that machine's shell inside single quotes, which these would break for one shell or another); "Enter a path of at most 1024 characters."
- The listen address: "Enter an IP address, such as 0.0.0.0."
- The address this computer connects to: "Enter a host name or an IP address."

With "Always an SSH port-forward" the HTTPS port and the Advanced fields are hidden and not checked. A value typed in one of them before choosing the port-forward is saved when the field would take it; one it would refuse is dropped without a word, and the value saved before (for a new Workspace, the default) is kept.

**What is kept.** The list keeps the destination, the SSH port, the folder and the connection's choices: never a token, a certificate fingerprint, a password or a key. The daemon's token and its certificate's fingerprint are read over SSH each time the app connects. **Remove…** says "The daemon and everything in \<folder\> on \<destination\> stay as they are. The daemon keeps running there until you stop it.": nothing on that machine is touched, and the Workspace's folder on this computer stays, as for any Workspace.

<a id="a-change-takes-effect-at-the-daemons-next-start"></a>**A change takes effect at the daemon's next start.** The HTTPS port, the listen address and the connection's choice are what the app starts the daemon with. A daemon already running there keeps the port and the address it was started with, since it never stops by itself: after "Always an SSH port-forward" is chosen, one started with HTTPS still listens on its port. Starting it again is by hand in this version: stop it on that machine ([switching and quitting](#switching-and-quitting) says how), and the app starts it with the Workspace's choices when it next connects. Stopping the daemon is also how its token is revoked: a daemon makes a new token at each start, and the old one is refused from then on.

**Opening it** checks that machine over SSH, starts its daemon there when none runs, and connects: over HTTPS to the daemon's own port, checking that its certificate is the one read over SSH, or through an SSH port-forward when that port cannot be reached or "Always an SSH port-forward" was chosen. The card's line says which, and its popover why a port-forward ([the card](#the-card-and-the-start-page)). The banner says "Connecting to \<name\>…" meanwhile. What fails is said in the banner: a failure that needs you (no `ssh` on this computer, no SmithAgents daemon on that machine, a daemon of another version, a port already in use) stops trying until you open the Workspace again; an SSH failure, a time-out or a daemon that does not answer is tried again, waiting longer each time, up to 30 seconds. A key that is refused ("Permission denied") or a host key that is not known is tried again too, with the same sentence, but the wait starts at 30 seconds and doubles up to 10 minutes: such a failure needs you, and a machine may ban a computer that keeps trying. That slower wait is for the check and the start: when only the port-forward's own sign-in is refused (item 3 above), it is tried again every 30 seconds at most. Opening the open Workspace does nothing, so to try again, open another Workspace, then this one. The same goes for "Choose another HTTPS port for this Workspace.": **Edit…** is refused on the open Workspace, so open another one, edit this one's **HTTPS port**, then open it again.

**Its repositories** are folders on that machine. In Settings → Source repositories the path's label reads "Repository path on \<name\>", there is no **Browse…** (the folder picker shows this computer's folders), and `~` is that machine's home, as its daemon says it when the app connects: `~/src/app` is added as `/path/to/home/src/app` when the home there is `/path/to/home`. Until the app has connected, or when the daemon there knows no home, a path that starts with `~` answers "Enter an absolute path": this computer's home is never used for it. Type the full path then. A URL answers "Cloning from a URL is not supported yet. Enter a local path.", as for any Workspace.

## What a new Workspace starts without

A new Workspace's daemon starts on an empty home. Nothing is copied from another Workspace:

- **Repositories.** Add them in Settings → Source repositories.
- **Installed plugins.** They live in `<home>/plugins/`: install them again in the new Workspace. The built-in plugins beside the daemon, and Feedback, which is compiled into it, are there in every Workspace on this computer. A daemon you put on another machine by hand has the built-in plugins only when their folder was copied beside it ([above](#a-workspace-on-another-machine)).
- **`secrets.toml`.** Each daemon reads its own `<home>/secrets.toml`: copy the file into the new folder (it must not be writable by group or others) or write the entries again: a variable or a provider pointer in that Workspace's Settings, Secrets ([the app's Secrets section](plugins.md#secrets-in-the-app)), a command pointer in the file by hand. Secrets taken from `SMITHAGENTS_SECRET_…` variables reach every daemon the app starts on this computer. A daemon on another machine gets none of this computer's `SMITHAGENTS_SECRET_…` variables, nor those its login shell's profile exports there (it takes only that shell's `PATH`): give it its secrets in its own `secrets.toml`.
- **Limits** and the rest of the agent defaults (**Agents working at once** among them) start as a new daemon has them: every limit off (see [limits](#limits)).
- Agents, intents, chats, the queue, routines and the Feedback draft: none.

## A sign-in per Workspace

Each Workspace's daemon reads its own `<home>/secrets.toml`, whose `[agent_env]` names the variables that Workspace's agents are given ([the agent's environment](plugins.md#the-agents-environment) says how). So each Workspace can run its agents under a sign-in of its own, such as a Claude subscription of its own:

- **Give its `[agent_env]` a `CLAUDE_CODE_OAUTH_TOKEN` pointer** to a token `claude setup-token` made for that subscription, kept behind a command, a provider, or a variable named `SMITHAGENTS_SECRET_…`, which no agent inherits (give the name no `__`, so that it is no plugin's variable): `CLAUDE_CODE_OAUTH_TOKEN = { command = ["/path/to/acme-cli", "token", "studio"] }`, or `CLAUDE_CODE_OAUTH_TOKEN = { env = "SMITHAGENTS_SECRET_STUDIO_CLAUDE" }`. Never the token itself: the file holds pointers only. Or give it `CLAUDE_CONFIG_DIR`, a folder of that Workspace's own, which picks the login Claude Code stored when you signed in with that variable set, and holds that Workspace's Claude Code settings. There is no literal form, so the folder comes from a pointer too: `CLAUDE_CONFIG_DIR = { command = ["/usr/bin/printf", "%s", "/path/to/studio-claude"] }`.
- **Then none of the daemon's own sign-in variables reaches its agents**: for Claude Code, its provider switches, its credentials, `ANTHROPIC_BASE_URL` and `ANTHROPIC_CUSTOM_HEADERS`. Only what `[agent_env]` names is set. A Workspace whose `[agent_env]` names none of them gives its agents the sign-in its daemon inherited, as before. Which variables those are is the agent program's own rule: Claude Code's is the only one yet, and each agent program brings its own.
- **Two Workspaces point at two different variables or commands, never at one.** Every daemon the app starts on this computer gets the app's environment, the same for each, so a variable both pointed at would give both the same sign-in. An agent also inherits its daemon's environment, but for every `SMITHAGENTS_SECRET_…` variable, so any other variable that holds one Workspace's token is in the environment of the other Workspaces' agents on this computer too, under its own name: Claude Code does not read it, but an agent's tools can. A command, a provider or a `SMITHAGENTS_SECRET_…` variable keeps the token out of the environment agents inherit.
- **Workspaces on this computer are no wall between their agents.** Their agents run as one user, with the agent program's permission checks bypassed, so an agent can run the command or ask the provider that another Workspace's entry names, read another daemon's files (its `secrets.toml`, and its `run/daemon.json`, which holds its token) and read another agent's or daemon's process environment (a daemon's holds every `SMITHAGENTS_SECRET_…` variable the app was started with). A pointer only keeps a token out of the environment agents inherit. A wall needs separate runtimes: another machine, or a container, for each Workspace.
- **A Workspace whose runtime is another machine** has its daemon read the `secrets.toml` of its home on that machine. That daemon runs with the environment `ssh` gives a command there ([item 2 of before the first connect](#before-the-first-connect)): the variables you set for the app on this computer do not reach it (only what `ssh` itself is set up to send, such as your locale), nor does one your login shell's profile exports on that machine. So an `env` pointer there usually names a variable that is not set, and every message to its agents is refused. Point its sign-in at a command or a provider on that machine instead.

Settings, Secrets of each Workspace shows that Workspace's own `[agent_env]` (for a Workspace whose runtime is another machine, that runtime's daemon's), says when a variable there assigns a sign-in (`Claude Code signs in with the variables above: none of the daemon's own Claude Code sign-in variables reaches its agents.`), and shows the daemon's warning under an `env` pointer that reads a variable agents inherit ([the app's Secrets section](plugins.md#secrets-in-the-app)).

What the daemon cannot do about a sign-in (an `apiKeyHelper` in Claude Code's settings outranks the token, the settings' `env` block sets variables inside Claude Code after the daemon built the process, and nothing says which account ran a turn) is under [the agent's environment](plugins.md#the-agents-environment) too, with what masking leaves as it is: a value an agent only inherited, and whatever the agent writes itself.

## Limits

Each Workspace has its own daemon, and the limits are that daemon's ([Limits](limits.md)): it keeps them, its token counts, the plan's readings and **Agents working at once**. A new Workspace starts with every limit off. Two Workspaces can work at once, each within its own limits; nothing is shared or added up across them. Workspaces on this computer read the same machine, so the same CPU, memory or disk limit set in each holds each of their queues while the computer is busy. A token budget or **Agents working at once** counts one Workspace only: three Workspaces with a budget of 5M tokens a day can use 15M between them. The machine's readings and a held queue are the open Workspace's runtime's: its card shows them ([the runtime's popover](#the-card-and-the-start-page)), and a switch shows the other Workspace's, from its own daemon.

## Switching and quitting

Opening another Workspace closes the shell of the one you leave: its layout is saved, its chat pages close and its link to its daemon stops. Then the app builds the shell of the one you open, with its own daemon (started when it is not running): the banner says "Connecting to \<name\>…" until it is connected. Text typed and not sent in the Workspace you leave, such as an intent's draft, is not kept. A Feedback upload in progress is cut off; its draft stays, and **Submit** works again once you are back.

**A switch or a quit does not stop a daemon.** It keeps running, and keeps working through its queue, until it has been idle for ten minutes: no app connected to it, no agent working, no Feedback submission running and no intent waiting for a limit to end. Then it stops by itself. Opening its Workspace again before then connects to it as it is. So the daemons of two Workspaces can work at the same time, and a Workspace you switched away from goes on with the intents it had queued.

**A daemon on another machine never stops by itself.** The app starts it so that it does not stop when idle: it keeps running after a switch, a quit or a **Remove…**, until you stop it or that machine restarts (on a machine that ends your processes at logout, it ends with the start's SSH session: see [before the first connect](#before-the-first-connect)). With HTTPS chosen it keeps listening on its port there (7443 on `0.0.0.0` unless you chose others) all that time; it answers nothing without its Workspace's token.

To stop a daemon by hand, send it SIGTERM. It writes its process id to `<home>/run/daemon.json`. Check that the process with that id is the daemon first: a daemon that crashed, was killed with SIGKILL or went down with the computer leaves the file behind, and another program may have that process id now. The commands below show the name of that process and send the signal only when it is `smithagentsd` (or a path that ends in `/smithagentsd`, as `ps` shows it on a Mac); otherwise no daemon runs there, the file is a leftover (the next daemon of that home writes its own) and nothing is signalled:

```sh
home=~/.smithagents/app-workspaces/<id>   # ~/.smithagents for Local
p="$(jq -r .pid "$home/run/daemon.json")"
c="$(ps -p "$p" -o comm=)"; echo "process $p: ${c:-none}"
case "$c" in smithagentsd|*/smithagentsd) kill "$p" ;; *) echo "no daemon runs: nothing signalled" ;; esac
```

Never stop it by name (`pkill`, `killall`): that would stop the daemons of every Workspace, and anything else of that name.

It then stops as it does when idle: it stops answering, lets a pass of the queue in progress end, stops its plugins and removes `run/daemon.json`. No `run/daemon.json` means it is not running. Stop it only while none of its agents is working, unless you mean to cut that work off. The open Workspace's daemon is started again by the app, which reconnects to it.

A daemon on another machine is stopped the same way, there, with the same check: its process id is in `run/daemon.json` of the Workspace's folder on that machine. Log in with `ssh`, then run, in `sh` or `bash` (start `sh` first if your login shell is another). `jq` may not be there, so `sed` reads the id; the name is read from `/proc/<id>/comm` where there is one (Linux, and a BusyBox `ps` has no `-p`), else from `ps`, as the app's own check does:

```sh
ssh dev@build.example
# then, on that machine; the folder is ~/.smithagents unless you chose another
p="$(sed -n 's/.*"pid":\([0-9]*\).*/\1/p' ~/.smithagents/run/daemon.json)"
c="$(cat "/proc/$p/comm" 2>/dev/null || ps -p "$p" -o comm=)"; echo "process $p: ${c:-none}"
case "$c" in smithagentsd|*/smithagentsd) kill "$p" ;; *) echo "no daemon runs: nothing signalled" ;; esac
```

## Removing a Workspace

**Remove…** asks first: "Remove \<name\> from this app?", "Its folder, /path/to/folder, stays on disk with its intents and chats. Work it has queued keeps running until it is done." (for a Workspace on another machine, "The daemon and everything in \<folder\> on \<destination\> stay as they are. The daemon keeps running there until you stop it."). **Cancel** is the default; Enter and Escape cancel.

**Removing deletes nothing.** It takes the Workspace out of the list only: its folder, its daemon home, database, worktrees and app files stay as they are. Its daemon, if it is running, is not stopped: it works through what it has queued, unseen, and stops once idle ([switching and quitting](#switching-and-quitting) says how to stop it sooner). A daemon on another machine never stops by itself, and with HTTPS chosen it keeps listening on its port: stop it by hand, as that section says. The app has no way to add a folder back; you can, by hand.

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
| `~/.smithagents/app-workspaces.json` | The list of Workspaces, the app's. Written whole and atomically, readable by you alone, when you open, create, edit or remove a Workspace. |
| `~/.smithagents/app.lock` | An empty file. The app process that holds its lock is the one that may change the list ([a second app process](#a-second-app-process)). |
| `~/.smithagents/app-workspaces/<id>/` | The folder of a Workspace other than Local, readable by you alone: its app files, and the daemon home of one on this computer (a Workspace on another machine has its daemon home there). |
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
    { "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } },
    { "id": "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d", "name": "build box",
      "runtime": { "kind": "ssh", "destination": "dev@build.example", "port": null,
                   "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
                   "https_listen": "0.0.0.0", "https_address": null } } ] }
```

- `local` is always in the list, first when the file lacks it, named "Local".
- A runtime is `local` or `ssh`. An `ssh` runtime has the form's fields: `destination`, `port` (`null`: SSH decides), `home` (the folder on that machine), `data_path` (`auto`: HTTPS, else the port-forward; `port_forward`: always the port-forward), `https_port`, `https_listen` and `https_address` (`null`: the host `ssh` reaches). `port` and `https_address` may be left out. An older SmithAgents, which knows only `local`, lists such an entry as "Needs a newer SmithAgents" and keeps it as it is.
- An `ssh` entry with a value this version refuses (a value the form would refuse, a missing key, a third word for `data_path`), or with a blank name, is not set aside with the file: it is listed as "This version of SmithAgents cannot read this Workspace.", kept and written back as it is, and never opened. The app's log names it by its place in the list, its id and the key, never by a value.
- Every other id is a UUID in lower case with hyphens; it is the name of the Workspace's folder.
- `last_opened` is the Workspace opened at launch: when it names no Workspace this version opens, Local opens.
- Nothing in the file is a secret: no token, fingerprint, password or key.
- A key the app does not know, at the top, on an entry or inside its `runtime`, is kept, with its value and its place, whenever the app writes the file. An entry of a `kind` this version does not know is kept whole.

## When the list cannot be read

**A file the app reads and cannot understand is set aside.** That is a file that is not JSON or not an object; one whose `version` is not 1; one with no `workspaces` list; an entry with no id, or an id that is neither `local` nor a UUID in lower case, or the id of an earlier entry; an entry that is not an object; an entry with no `runtime.kind`; `local` of another kind; an entry without a name in text (one of a newer kind or of kind `ssh` too), or an entry of kind `local` whose name is blank; or a `last_opened` that is neither an id nor `null`. The app renames the file to `app-workspaces.json.unreadable`, beside it, starts with Local alone, and says "The list of Workspaces could not be read. It was set aside as app-workspaces.json.unreadable." in the status bar and, for as long as it runs, on the start page. Nothing else is touched: every Workspace's folder, daemon and data is still there. At the next launch nothing more is said, since there is no unreadable file any more.

To recover, quit SmithAgents and repair `app-workspaces.json.unreadable`: run from a terminal, the app's log says why it could not be read, naming the entry by its place in the list and its id. Then rename it back to `app-workspaces.json`, or, if the app has written a new list since (it does at the first switch or create), copy the entries you want into that one. A Workspace left out can be brought back as [above](#removing-a-workspace).

**A list the app cannot read, or cannot set aside, is held.** When the file cannot be read at all (its permissions, an error of the disk) it may well be a good list, so it is never moved; and the set-aside itself fails when something is already at `app-workspaces.json.unreadable` (an older one: it is never replaced). Either way the file stays where it is, Local opens and is the only Workspace listed, and the status bar and the start page say "The list of Workspaces could not be read or set aside (\<why\>). Changes to the list are not saved.": the app writes nothing to the list until it is opened again, so the file is never written over. **Create Workspace** fails with "Could not save the list of Workspaces: …", and nothing is made. Fix the cause (the file's permissions, or move the older `.unreadable` file away) and open the app again.

## A second app process

Only one app process per app home changes the list: the first one opened, which takes the lock of `~/.smithagents/app.lock`. A second SmithAgents opened on the same home (from another copy of the app, say) reads and shows the list, opens and switches Workspaces, and changes nothing in it: it does not remember the Workspace you opened last, and **Create Workspace**, **Save** and **Remove** say "SmithAgents is already open on this computer. Changes to the list of Workspaces are not saved in this window." So does its status bar, and its start page for as long as it runs. It never sets an unreadable list aside either.

It stays so for as long as it runs, also after the first one quits, when that sentence is no longer true: quit it and open it again to change the list there. Both processes still write the shared app files, and the same Workspace's `app-state.json` and draft when both have it open; the last to write wins, as before there were several Workspaces. Where the lock cannot be taken at all (a file system without locks), nothing guards the list, and the app logs it.

## Another tool's files in the app home

The app home may be shared with another tool that keeps a `workspaces.json` or a `workspaces/` folder there. The app never reads, renames, writes, lists or creates either: its own list is `app-workspaces.json` and its folders are under `app-workspaces/`, named like the app's other files in the home (`app-layout.json`, `app-state.json`, `app.lock`).

## Not built / known gaps

- **The daemon is put on another machine by hand.** The app checks that machine and starts the daemon there, but does not install it yet: put `smithagentsd`, built for that machine at this app's version, at `<folder>/bin/smithagentsd` there ([before the first connect](#before-the-first-connect)). Until then opening the Workspace says "SmithAgents is not installed on \<name\>." The page has no "Restart daemon…", "Reinstall daemon…" or "Show daemon log" yet.
- **No first repository in the New form.** Add repositories once the Workspace is open.
- **Nothing is carried over** from one Workspace to another: no repositories, plugins or secrets.
- **Remove does not stop the daemon**, and the app has no way to add a removed folder back or to delete a Workspace's data: both are by hand, as above.
- **A second app process stays read-only** after the first quits.
