# Workspaces

A **Workspace** is the grouping you make in this app: a name and its runtimes, and with them their repositories, agents, intents, queues and routines. It lives in this app, in its list of Workspaces. A **runtime** is a destination where a daemon runs and manages its agents: this computer, or another machine the app reaches with `ssh` ([a runtime on another machine](#a-runtime-on-another-machine)). Each runtime has its own daemon, with its own folder: its own database, agents, intents, chats, repositories, installed plugins, secrets and limits. A daemon knows nothing of a Workspace: the app is what puts a Workspace's runtimes together. The app opens one Workspace at a time, in its one window, and switches between them without being restarted.

This version uses a Workspace's first runtime only. The list may hold more, written by a newer SmithAgents or by hand: this version lists them under their Workspace with "Not used: this version of SmithAgents uses a Workspace's first runtime only.", keeps them as they are and never connects to them ([the list's file](#the-lists-file)).

**The built-in Workspace** is always there and is never removed. Its runtime is this computer, whose daemon keeps its folder in the app home, `~/.smithagents` (or `SMITHAGENTS_HOME` when set): it is the Workspace the app had before there were several, and nothing of it moved. A new home names it "Main", and so does a list that starts over or lacks it. A name the list already holds is never changed: a home whose list an older SmithAgents wrote keeps the name that one gave it, "Local". Every other Workspace keeps its app files in a folder of its own, `~/.smithagents/app-workspaces/<id>/`, and when its runtime is this computer, that runtime's daemon keeps its folder there too. In the other guides, `<home>` is a runtime's daemon folder: `~/.smithagents` for the built-in Workspace's runtime, and that folder for the runtime on this computer of any other Workspace.

Contents: [the card and the start page](#the-card-and-the-start-page), [a runtime's name](#a-runtimes-name), [a new Workspace](#a-new-workspace), [a runtime on another machine](#a-runtime-on-another-machine), [check the machine](#check-the-machine), [where the daemon comes from](#where-the-daemon-comes-from), [the daemon's folder there](#the-daemons-folder-there-is-smithagents-own), [install, upgrade, reinstall and restart](#install-upgrade-reinstall-and-restart), [show daemon log](#show-daemon-log), [what a new runtime's daemon starts without](#what-a-new-runtimes-daemon-starts-without), [a sign-in per runtime](#a-sign-in-per-runtime), [limits](#limits), [switching and quitting](#switching-and-quitting), [removing a Workspace](#removing-a-workspace), [where the files are](#where-the-files-are), [the list's file](#the-lists-file), [when the list cannot be read](#when-the-list-cannot-be-read), [a second app process](#a-second-app-process), [another tool's files in the app home](#another-tools-files-in-the-app-home), [not built / known gaps](#not-built--known-gaps).

## The card and the start page

**The card**, at the top of the left pane above Agents, is the open Workspace, in two elements. The first is the Workspace's button: a dot for the connection, in the theme's colour for connected, for connecting or reconnecting, and for failed, then the Workspace's name. With a runtime on this computer the dot shows failed only when a daemon of another version runs for its folder, the one failure the app does not get over by itself ("A different SmithAgents daemon version is running (\<version\>; this app needs \<version\>). Quit it to continue."); anything else reads as connecting. Under the button, outside it, is **the runtime's line**: "Runtime: \<shown name\>", the runtime's shown name ([a runtime's name](#a-runtimes-name)), such as "Runtime: This computer" or "Runtime: dev@build.example". It is one line, cut with an ellipsis when it is too long for the card. It does not say how another machine is reached: its popover does. Hovering the Workspace's name shows the card's tooltip, the name and "Runtime: \<shown name\>", each whole.

Tab reaches the Workspace's button, then the runtime's line, a keyboard stop of its own. A click on the button, or Enter or Space on it, opens the Workspace's menu; a click, Enter or Space on the runtime's line opens nothing. For assistive technology the button is named "Workspace \<name\>, \<state\>", \<state\> being "connected", "connecting" or "not connected", and the runtime's line "Runtime: \<shown name\>, \<state\>", described by what its popover says after its first line. In the compact pane the card is the name's initial with the dot, and there is no line: the card is one keyboard stop, named "Workspace \<name\>, Runtime: \<shown name\>, \<state\>" and described by what its popover says after the Workspace's name; Enter and Space on it open the menu.

**The runtime's popover** shows when the pointer rests on the runtime's line for a moment (in the compact pane, on the card), and while the line (the compact card) has the keyboard's focus; it goes when the pointer has left the line and the popover, or with Escape. The pointer can move into it, to read its text. It never takes the focus, and it never shows over the card's menu or the start page. It says, top to bottom (in the compact pane, after the Workspace's name):

1. "Runtime: \<shown name\>"; for a runtime you named, its default under it, such as `dev@build.example` or "This computer".
2. While connected, "Connected", or, for a runtime on another machine once the link knows how it reached the daemon, "Connected over HTTPS, port 7443", or "Connected through an SSH port-forward" and, under it, why (below). While not connected, "Connecting…" or "Reconnecting…", and under it the banner's failure when it has one; or, while a daemon of another version runs for its folder or after a failure that is not tried again ([the table](#a-runtime-on-another-machine) says which), "Not connected" and the banner's sentence.
3. While connected, the daemon's version and protocol, "Daemon \<version\>, protocol \<number\>", which are this app's own: the app connects to no other.
4. While connected, a held queue in the warning colour and the machine's readings, or "No readings yet." before the daemon has said them, and while it has said neither a hold nor a number ([Limits](limits.md#what-the-app-shows) has every sentence).

Each line is said to assistive technology as it is drawn, ended with a full stop when it ends with neither a full stop nor an ellipsis. The popover says what is true at each moment, also while it is open: a new reading, a hold that starts or ends, a new path or a dropped link show at once. The reasons for a port-forward:

- "Port 7443 on build.example cannot be reached from this computer." (the port refused, was closed, or did not answer, from here)
- "Port 7443 on build.example is answered by something other than this runtime's daemon." (something answered on that port, but not with the secure connection of the daemon whose certificate was read over SSH: the token is not sent there)
- "This runtime always uses an SSH port-forward." (the runtime's **Connection**). When its daemon was started with HTTPS before that choice, the popover adds under it "Its daemon still listens for HTTPS on port 7443, as it was started. Stop it on that machine to close the port." (the port is the one the daemon's lockfile there names; [a change takes effect at the daemon's next start](#a-change-takes-effect-at-the-daemons-next-start))
- "build.example is reached through another machine, so this runtime uses an SSH port-forward." (your SSH config reaches it through a jump host or a proxy command)
- "The daemon on build box was started without HTTPS. It uses HTTPS after its next start." (`build box` being the runtime's name as its connection started with it)

**A held queue** is seen without the popover: while an intent is Queued under a limit that holds every intent, the runtime's line carries a dot in the warning colour at its end (in the compact pane, the card carries it at its top right), and the names of the runtime's line and of the compact card end with ", queue held".

**The card's menu** lists every Workspace this version opens, by name, the open one checked, then **New Workspace…** and **Workspaces…**. Choosing a Workspace opens it; **New Workspace…** shows the start page with its New form; **Workspaces…** shows the start page. The menu lists the Workspaces as they are when it opens.

**The start page** shows with **Workspaces…** in the card's menu, **SmithAgents → Workspaces…** in the menu bar, or ⇧⌘O. It covers the window below the title bar. The open Workspace stays connected underneath, and its chat pages are hidden until the page closes. **Back to \<name\>**, at its top, or Escape returns to it.

Under the heading "Workspaces" and the sentence "A Workspace groups repositories, agents, a queue and routines in this app. Its agents run on its runtime: this computer, or another machine.", the page has **New Workspace** and a card per Workspace: its name, **Open** (on the open Workspace, **Back to it**, which only closes the page) and its menu, and under them one row per runtime, in the list's order.

- **One runtime**: its row reads "Runtime: \<shown name\>", and for a runtime you named, its default after it: "Runtime: build box · dev@build.example".
- **Two or more** stand under the caption "Runtimes", each row its shown name (and a named one's default). The first is the one this version uses; under every other the row says "Not used: this version of SmithAgents uses a Workspace's first runtime only."
- **A runtime this version cannot use** says why, as its row's line when it is the Workspace's only runtime, else under its shown name (its own name, or "Runtime 3", its place among the Workspace's runtimes): "Needs a newer SmithAgents" (a runtime of a kind this version does not know), or "This version of SmithAgents cannot read this runtime." (a value this version refuses, or an id it cannot use: a newer SmithAgents may have written it, or a hand edit; [the list's file](#the-lists-file) has every case). It is kept in the list as it is, never connected, never edited and never handed to `ssh`. A Workspace whose first runtime this version cannot use has no **Open** and is not in the card's menu; it can still be renamed and removed.

Each card has two menus, the Workspace's beside **Open** and the runtime's at the end of its row:

| Menu | Its items |
| --- | --- |
| The Workspace's | **Rename…**, on every Workspace, the open one too. **Remove…**, on every Workspace but the built-in one, which is never removed; on the open Workspace it is disabled, under "Open another Workspace first." |
| A runtime's, on the row of the runtime this version uses only | **Edit…**, on the open Workspace too. No other row has a menu in this version. |

Tab goes through a card from **Open** to the Workspace's menu button, then the runtime's. The menu buttons are named "\<name\> menu" and "\<runtime\> menu, a runtime of \<name\>".

**Rename…** opens a form, "Rename \<name\>", with **Name** filled in. **Save** stores the name, **Cancel** or Escape closes the form and keeps what was there. It changes the Workspace's name only: its runtimes are written back as they were read, also one this version cannot use.

**Edit…** opens a form, "Edit \<shown name\>", for that runtime: **Runtime name**, filled in with its name (empty when it has none, its default in grey); its kind as a line, "Runtime: This computer" or "Runtime: Another machine, over SSH" (a runtime never moves between this computer and another machine); for another machine its SSH fields, filled in ([below](#a-runtime-on-another-machine)); **Save** and **Cancel**. It changes that runtime only: the Workspace's name, its other runtimes and every other Workspace stay as they are.

**On the open Workspace** a name is a label, so **Rename…** and the **Runtime name** of **Edit…** both work there, and a new name shows at once wherever it is a label: the card's name, its tooltip, the runtime's line and the popover's first lines, the names said to assistive technology, the page's card and its **Back to \<name\>**. Nothing else of the open Workspace changes: its connection goes on as it was, and no daemon is started or stopped. What stays as it is while a Workspace is open: it cannot be removed, and its runtime's SSH fields and **Connection** are drawn disabled in **Edit…**, under "Open another Workspace first.", since how the runtime the app is connected to is reached does not change while it is open. To change them, open another Workspace first.

One form is open at a time. Choosing the form that is already open keeps it and what you typed (**New Workspace…** in the card's menu while the New form is open, **Rename…** of the Workspace being renamed, **Edit…** of the runtime being edited); choosing another one takes its place. A Rename or Edit form whose Workspace or runtime has left the list closes.

A Workspace's name is 1 to 60 characters, stored without the spaces around it and on one line (its line breaks and tabs become spaces). Names need not be unique. What the form refuses: "Enter a name", "A name has at most 60 characters." A save that fails says why under the form's buttons ("Could not save the list of Workspaces: …", "That Workspace is no longer in the list.", "That runtime is no longer in the list.") and changes nothing.

## A runtime's name

A runtime has a name only when you give it one, in **Runtime name** of the New form or of its **Edit…**. Until then it is shown by its default: "This computer" for this computer (inside a sentence, "this computer"), and for another machine its SSH destination, such as `dev@build.example`. That shown name is what the card's line, the page's rows and every sentence about its connection say. The app never makes a name up: a Workspace named after the machine its runtime is on, such as "build box", shows its runtime as `dev@build.example` until you name the runtime too.

A name is 1 to 60 characters on one line, as a Workspace's is ("A name has at most 60 characters."); a blank one is no name. In grey, the field shows the default the runtime would have with what the form holds now: "This computer", or the SSH destination as typed, and nothing while that is blank. The runtimes of one Workspace are shown by names that differ, whatever their letter case: **Edit…** refuses, under the name, "Another runtime of this Workspace is shown as build box. Give this one another name." A Workspace has other runtimes only when the list holds more (from a newer SmithAgents, or a hand edit); one this version cannot use counts by its name, or as "Runtime 3".

**Where a new name shows.** A runtime's new name, like a Workspace's, shows at once where it is a label: the card's line, its tooltip, the popover's first lines, the page's rows. A sentence about a connection keeps the name the connection started with, until the Workspace is opened again: the banner and the status bar, a failure, the reasons for a port-forward, the question **Start an agent from this branch…** asks in the plugin tools ([plugins](plugins.md)), and "Repository path on \<runtime\>" in Settings. So after you name the open Workspace's runtime "build box", the card reads "Runtime: build box" while the banner may still say "Reconnecting to the daemon on dev@build.example…".

## A new Workspace

**New Workspace** opens a form in the page: **Name**; then its runtime, **Runtime name** (optional, [above](#a-runtimes-name)) and **Runtime**, "This computer" (chosen) or "Another machine, over SSH", which shows the SSH fields ([below](#a-runtime-on-another-machine)); **Create Workspace** and **Cancel**. Enter in any field is **Create Workspace**. Each choice of **Runtime** and **Connection** is a Tab stop; the arrow keys move to the other choice and choose it, as in Settings. Escape closes the form, and the next Escape the page. A name or a runtime name the form refuses is said under its field, and nothing is created.

**Create Workspace** makes the Workspace's folder (`~/.smithagents/app-workspaces/<id>/`, readable by you alone), adds it to the list and opens it. A Workspace whose runtime is another machine has that folder too, for its app files on this computer. Nothing is half made: if the folder cannot be made, or the list cannot be saved, the new Workspace is not added, a folder made for it is removed again while it is still empty, and the form says why ("Could not create the folder /path/to/folder: …", "Could not save the list of Workspaces: …").

## A runtime on another machine

Its daemon runs on a machine you reach with `ssh`, with its folder there. The app runs the system's `ssh` with your SSH keys and agent, and never asks for a password: `ssh <destination>` must work in a terminal without asking anything. Every call is `ssh -T -o BatchMode=yes …`, so a host key you have not accepted yet, or a key that needs a passphrase the agent does not hold, fails with a sentence that says so.

<a id="before-the-first-connect"></a>**What that machine needs.** SmithAgents puts its daemon there itself ([where it comes from](#where-the-daemon-comes-from), [how it is installed](#install-upgrade-reinstall-and-restart)), so the daemon is not on this list: these five are what only you can give the machine. [Check the machine](#check-the-machine) reads each of them there, and changes nothing.

1. **An SSH server you reach without a prompt, on a connection of its own too.** The check and the start run `ssh` as your SSH configuration says, so they ride a shared connection (`ControlMaster`) when one is open; the port-forward never does (`-o ControlMaster=no -o ControlPath=none`). So a host that needs a password or a second factor, and that you reach today over a shared connection, passes the first calls and fails the forward. "Check the machine" signs in a second time on a connection of its own, as the port-forward does, and says whether that worked. Try it by hand: `ssh -o ControlMaster=no -o ControlPath=none <destination> true` must end without asking anything.
2. **A POSIX `sh`, `tar` and free space.** A Windows machine has no `sh`, so it cannot be a runtime. The check runs its scripts with `sh` there; an install copies the daemon through `tar`, into a folder that can be written, and needs the daemon's size and 100 MB more free where that folder is. Without `tar`, or room, or a folder that can be written, an install stops before anything is copied.
3. **An agent program and `git`, installed and signed in there by you.** The agent programs are Claude Code, agy and Codex. SmithAgents never signs in for you and does not check that a program is signed in: the check says "sign-in not checked" beside each it finds. The check looks for each program where the daemon there will: the folders of your login shell's `PATH` (the start asks `$SHELL -l` for it), then mise's shims folder, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`, in that order, taking the first program the daemon would trust (one in a folder that others can write, or that another user owns or its group can write, is passed over). `git` is looked up on the login shell's `PATH` alone. Each program is asked its version, set so that mise, Codex and agy neither write on that machine nor call out when asked; a program that does not end within 5 seconds is cut off where the machine can do it (`timeout` or `perl`), and the call as a whole has 45 seconds. Only `PATH` is taken from the login shell: variables its profile exports do not reach the daemon, which runs with the environment `ssh` gives a command on that machine. Neither do this computer's `SMITHAGENTS_SECRET_…` variables: give that daemon its secrets in its own `secrets.toml` ([below](#what-a-new-runtimes-daemon-starts-without)).
4. **A machine that ends your processes at logout.** On Linux with systemd-logind set to `KillUserProcesses=yes` (most distributions ship it as `no`), a daemon started inside the SSH session ends with it. The check reads that setting, whether your user lingers (`loginctl enable-linger`) and whether your user's own service manager answers over SSH, and says no more than it read: where the setting is `no`, the daemon keeps running, unless that machine names your user in a list of users to end (`KillOnlyUsers=`); where it is `yes` and your user lingers with a manager that answers, SmithAgents starts the daemon outside the SSH session with `systemd-run --user`, and it keeps running; where it is `yes` and either is missing, the daemon may stop when the SSH session that started it closes, and the next connect starts it again. To keep it running there, run `loginctl enable-linger` once on that machine as your user (on most machines it needs no administrator); SmithAgents never runs it and never changes the setting. SmithAgents does not read whether logind leaves your user out (`KillExcludeUsers=`, `KillOnlyUsers=`): the line says so. A Linux machine with no `timeout` that takes `-k` is not asked at all: the check says so, and the daemon is started inside the SSH session.
5. **Your own forwards apply to the port-forward.** The check and the start set up none of the forwards written in your SSH configuration for that host (`LocalForward`, `RemoteForward`, `DynamicForward`: they run with `-o ClearAllForwardings=yes`). Those forwards do apply to the port-forward's connection, which cannot clear them without clearing its own: it holds them while the Workspace is open, and it cannot start while another session holds one of them (the banner then shows ssh's own line; for a local forward it is `Could not request local forwarding.`). Keep such forwards for another `Host` name of that machine.

**The SSH fields**, in the New form and in the runtime's **Edit…**, in this order:

| Field | Default | Text under it |
| --- | --- | --- |
| **SSH destination** | empty, `user@host` in grey | What you would type after "ssh": user@host, or a Host from your SSH config. SmithAgents uses your SSH keys and agent. It never asks for a password and stores none. |
| **SSH port** | blank: SSH decides (your SSH config, else 22) | |
| **Folder on that machine** | `~/.smithagents` | SmithAgents keeps the daemon, its database and agent worktrees here. |
| **Connection**: "HTTPS, with an SSH port-forward when the port cannot be reached" | chosen | The daemon listens on this port on every network address of that machine (0.0.0.0) unless you change Listen address. It answers nothing without its daemon's token. |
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

With "Always an SSH port-forward" the HTTPS port and the Advanced fields are hidden and not checked. A value typed in one of them before choosing the port-forward is saved when the field would take it; one it would refuse is dropped without a word, and the value saved before (for a new runtime, the default) is kept.

**What is kept.** The list keeps the destination, the SSH port, the folder and the connection's choices: never a token, a certificate fingerprint, a password or a key. The daemon's token and its certificate's fingerprint are read over SSH each time the app connects. **Remove…** says "The daemon and everything in \<folder\> on \<destination\> stay as they are. The daemon keeps running there until you stop it.": nothing on that machine is touched, and the Workspace's folder on this computer stays, as for any Workspace.

<a id="a-change-takes-effect-at-the-daemons-next-start"></a>**A change takes effect at the daemon's next start.** The HTTPS port, the listen address and the connection's choice are what the app starts the daemon with. A daemon already running there keeps the port and the address it was started with, since it never stops by itself: after "Always an SSH port-forward" is chosen, one started with HTTPS still listens on its port. **Restart daemon…** on the runtime's row stops it and starts it again with the runtime's choices ([below](#install-upgrade-reinstall-and-restart)); or stop it by hand on that machine ([switching and quitting](#switching-and-quitting) says how), and the app starts it with the runtime's choices when it next connects. Stopping the daemon is also how its token is revoked: a daemon makes a new token at each start, and the old one is refused from then on.

**Opening a Workspace whose runtime is another machine** checks that machine over SSH, starts its daemon there when none runs, and connects: over HTTPS to the daemon's own port, checking that its certificate is the one read over SSH, or through an SSH port-forward when that port cannot be reached or "Always an SSH port-forward" was chosen. The runtime's popover says which, and why a port-forward ([the card](#the-card-and-the-start-page)). The banner says "Connecting to the daemon on \<runtime\>…" meanwhile, \<runtime\> being the runtime's shown name as the connection started with it. What fails is said in the banner, in these sentences (here for a runtime named "build box" on `dev@build.example`; one that is not named is said by its destination in both places):

| What failed | The banner says | Tried again |
| --- | --- | --- |
| No `ssh` on this computer | "The ssh program was not found on this computer." | no |
| `ssh` failed | "SSH to dev@build.example failed: \<ssh's last line\>", followed, for a host key not accepted yet, by "Run "ssh dev@build.example" once in a terminal to accept that machine's host key.", and for a key refused by "SmithAgents uses your SSH keys and agent and never asks for a password. Check that "ssh dev@build.example" works in a terminal without asking anything." | yes |
| `ssh` did not answer | "SSH to dev@build.example did not answer in time." | yes |
| The check could not run | "dev@build.example answered, but SmithAgents could not run its check there. It needs a POSIX sh on that machine." | no |
| No daemon there | "SmithAgents is not installed on build box." | no |
| A daemon this app cannot use | "The SmithAgents daemon on build box cannot be used by this app." | no |
| An older daemon | "build box runs an older SmithAgents daemon (\<version\>, protocol \<n\>; this app needs \<version\>, protocol \<n\>)." | no |
| A newer daemon | "build box runs a newer SmithAgents daemon (\<version\>, protocol \<n\>; this app has \<version\>, protocol \<n\>). Update this app to use it." | no |
| The daemon did not start | "The daemon did not start on build box.", or when it could not listen on its HTTPS port "The daemon on build box could not listen on port 7443. Choose another HTTPS port for this runtime.", each with the last line of its log under it when there is one | no |
| The HTTPS port is taken there | "Port 7443 is already in use on build box. Choose another HTTPS port for this runtime." | no |
| The daemon does not answer, three times in a row | "The daemon on build box is not answering." (before the third, the banner's first line alone) | yes |
| The port-forward failed | "The SSH port-forward to dev@build.example failed: \<ssh's last line\>", followed, for a host key not accepted yet, by "Run "ssh dev@build.example" once in a terminal to accept that machine's host key.", and for a sign-in refused by "The port-forward signs in on a connection of its own: check that "ssh -o ControlMaster=no -o ControlPath=none dev@build.example true" works in a terminal without asking anything." | yes |
| An answer the app cannot read | "dev@build.example answered, but SmithAgents could not read the answer: \<what\>" | yes |

A failure that is tried again is tried again waiting longer each time, up to 30 seconds. A key that is refused ("Permission denied") or a host key that is not known is tried again too, with the same sentence, but the wait starts at 30 seconds and doubles up to 10 minutes: such a failure needs you, and a machine may ban a computer that keeps trying. The same slower wait applies when only the port-forward's own sign-in is refused (item 1 above). A failure that is not tried again stops trying until you open the Workspace again, and the card's dot shows it as failed. Opening the open Workspace does nothing, so to try again, open another Workspace, then this one. The same goes for "Choose another HTTPS port for this runtime.": the open Workspace's runtime keeps its SSH fields, so open another Workspace, change **HTTPS port** in this runtime's **Edit…**, then open this Workspace again.

**Its repositories** are folders on that machine. In Settings → Source repositories the path's label reads "Repository path on \<runtime\>" (`Repository path on dev@build.example`), there is no **Browse…** (the folder picker shows this computer's folders), and `~` is that machine's home, as its daemon says it when the app connects: `~/src/app` is added as `/path/to/home/src/app` when the home there is `/path/to/home`. Until the app has connected, or when the daemon there knows no home, a path that starts with `~` answers "Enter an absolute path": this computer's home is never used for it. Type the full path then. A URL answers "Cloning from a URL is not supported yet. Enter a local path.", as on this computer.

## Check the machine

**Check the machine** asks the machine what it has, and changes nothing there: nothing is saved, made, copied, started or stopped. It is in two places. In the New form it sits under the SSH fields, for a runtime you have not created yet: it checks the fields as **Create Workspace** does, then checks that machine, and the list shows under the SSH fields until a field changes. On a runtime's row on the Workspaces page, it is an item of the runtime's menu, after a separator below **Edit…** and above **Upgrade…**, **Restart daemon…**, **Reinstall daemon…** and **Show daemon log**, and its list shows in a panel above the cards, titled "Check the machine: \<shown name\>", with **Check again** and, once it has ended, **Close**. Only the runtime this version uses, on another machine, has these items ([the table](#the-card-and-the-start-page)).

While it runs, one line says what it does and the time passed: "Connect over SSH · 12 s", then "Check the machine · 12 s" once the machine has answered. It makes three calls: the machine's (30 seconds at most), the tools' (45) and a third on a connection of its own (20), as the port-forward makes it. So it signs in twice: over `ssh` as your SSH configuration says, and again as the port-forward does ([item 1 of what that machine needs](#before-the-first-connect)). A runtime's check works in a second app process too ([a second app process](#a-second-app-process)).

It lists its lines in four sections, each line named by its state, "Fine: ", "Warning: " or "Blocker: ", and drawn with an icon of its own shape, so no state is told by colour alone:

- **SSH.** That the machine answers and your key is accepted without a prompt, and whether a connection of its own signs in too. When SSH itself fails, this is the only section, with the sentence the banner would say ([the table](#a-runtime-on-another-machine)) and that nothing else could be checked.
- **The machine.** Its kind (such as "Linux x86_64"), and whether this app has a daemon for it ([where it comes from](#where-the-daemon-comes-from)); that a POSIX `sh` runs there, and your login shell; whether the daemon's folder can be written, or does not exist yet and can be made; whether its `bin` is SmithAgents' own ([below](#the-daemons-folder-there-is-smithagents-own)); the free space; that `tar` is there; and what the machine does at logout (item 4 above).
- **Tools.** `git`, mise, Claude Code, agy and Codex, each with its version. Only mise reads "mise: not found." on a line of its own; agent programs read "sign-in not checked", and those missing are one combined line ("Not found on build box: …") or, with none there, the Warning below. A missing `git` has its own Warning, "git is not installed on build box, so agents there can work only in plain folders until it is installed."; with no agent program at all, a Warning says agents cannot run there yet. A tools' call that failed is one Warning; the other sections stand.
- **SmithAgents there.** What is in the daemon's folder: no daemon yet; this app's daemon (with its version and protocol, and whether it runs); an older one; a newer one; one that cannot be used; or a daemon that runs beside a program file that is missing or cannot be used. With HTTPS, whether the daemon's port is free there, is this runtime's daemon's, or is in use.

**A Blocker is a line whose problem stops an install**: SSH's own failure; no `tar`, a folder that cannot be written, or whose `bin` is not SmithAgents' own; too little room; no daemon for that kind of machine on this computer; a newer daemon there, and an older one (an install never replaces it: **Upgrade…** does, and the line says so); a daemon that runs beside a program file that is missing or cannot be used; and, with "Always an SSH port-forward" chosen, a connection of its own that does not sign in (with HTTPS chosen it is a Warning, since HTTPS may still reach the daemon). What only a copy needs (`tar`, room, the folder) is a Warning where no copy is needed, because this app's daemon or a newer one is there already. A line that says something could not be checked is a Warning.

The check stops nothing from being created: **Create Workspace** saves the Workspace and opens it whatever the check said, then asks Install's question ([below](#install-upgrade-reinstall-and-restart)); an install that meets a Blocker stops at the same sentence, before it changes anything.

## Where the daemon comes from

An install puts this app's own daemon in `<folder>/bin/` on the machine, unless this app's is there already: then "Copy the daemon" says "Already installed" and nothing is copied. **SmithAgents builds and downloads nothing**: it copies a daemon that is on this computer already, chosen by the machine's kind (`uname`'s words, read as Rust names them: `arm64` is `aarch64`, `amd64` is `x86_64`):

1. For a machine of this computer's own kind, the `smithagentsd` beside this app's own program, with its `plugins` folder when it has one.
2. Else `<app home>/daemons/<os>-<arch>/`, `<app home>` being `~/.smithagents` (or `SMITHAGENTS_HOME` when set). When `SMITHAGENTS_DAEMONS_DIR` is set and not empty, it replaces `<app home>/daemons`. The folders are named by kind: `linux-x86_64`, `linux-aarch64`, `macos-aarch64`, `macos-x86_64`.

With neither, the install stops before it copies anything: "There is no SmithAgents daemon for Linux x86_64 on this computer. Put smithagentsd for that kind of machine in /path/to/daemons/linux-x86_64, then try again." A kind whose words cannot name a folder (anything but lower-case letters, digits and underscores, at most 32 of them) says "There is no SmithAgents daemon for \<kind\>, a kind of machine SmithAgents does not know."

**What a bundle holds**: `smithagentsd`, a plain file, and `plugins/`, the built-in plugins as a folder, which may be left out. Nothing else in the folder is taken, and a link, a pipe, a socket or a device in it, or a name that is not plain text, is refused. Its `smithagentsd --version` line must be this app's own, version and protocol: the copy refuses another with "The daemon in \<folder\> is \<what it says\>; this app needs smithagentsd \<version\> protocol \<n\>."

**Making one for Linux.** Build on a Linux machine of that kind, in a checkout of this app's version: `cargo build --release -p smithagents-server --bin smithagentsd` makes `target/release/smithagentsd`, and `cargo plugins pack --release` makes `target/release/plugins` ([packing plugins](plugins.md#packing-plugins)). Copy both into `<app home>/daemons/linux-x86_64/` (or `linux-aarch64`) on this computer, so that the folder holds `smithagentsd` and `plugins/`; the install copies them from there. Or put them on that machine yourself, as `<folder>/bin/smithagentsd` (executable) and `<folder>/bin/plugins/`: a daemon of this app's version already there is not copied, and a Workspace whose runtime has one opens as it always did. Until a daemon is there, opening the Workspace says "SmithAgents is not installed on \<runtime\>."; one that cannot run, or says no version this app reads, "The SmithAgents daemon on \<runtime\> cannot be used by this app."

## The daemon's folder there is SmithAgents' own

An install, an upgrade and a reinstall replace the `bin` folder of the daemon's folder on that machine, so they touch a `bin` only when it is SmithAgents' own: it holds the daemon's program, a plain file and not a link, and a `plugins` folder, a folder and not a link, and nothing else, and nothing is mounted at it or below it. A folder that holds anything else, a hidden file such as `.DS_Store` included, is never touched, and nothing in it is ever removed for you:

- **It holds the daemon's program and other entries.** The run stops before anything is copied, and says which: "The daemon's bin folder on build box also holds ".DS_Store", which is not SmithAgents' own. Remove it there, then try again." With several, the names are quoted and joined ("a" and "b"; at most five, then "and 2 more"); a name that cannot be shown is counted ("2 entries"). Remove them on that machine, by hand, and try again. A folder that holds your own programs (such as `~/.local`, whose `bin` holds other tools) is not the daemon's own: choose another folder with Edit… rather than removing them.
- **It holds other things, and not the daemon's program** (the `bin` of `~/.local` or `/usr/local`, a mounted folder, a link, a file): "The daemon's folder on build box has a bin folder that is not SmithAgents' own, so the daemon cannot be put there. Choose another folder with Edit…." The runtime's **Folder on that machine** is the way out. For the open Workspace's runtime, its SSH fields change once another Workspace is open, and the sentence says so.
- **Nothing can tell what is mounted there**: "SmithAgents cannot tell what is mounted in the daemon's folder on build box, so it does not put a daemon there."

A `bin.new` or a `bin.old` that another run left there, and that is not SmithAgents' own, is refused the same way by the copy or the activation, which shows its own sentence word for word: "Copying the daemon to build box failed: the folder bin.new there is not a SmithAgents daemon's, and was left as it is". It is left as it is.

The check says each before **Create Workspace**, as a Blocker line in "The machine", and a run stops at "Copy the daemon" with the same sentence, before any byte is copied.

## Install, upgrade, reinstall and restart

**Where they are.** **Create Workspace**, with another machine chosen, saves the Workspace and opens it as always, then asks Install's question; **Cancel** leaves the Workspace saved and open, and installs nothing (a daemon put there by hand keeps working with no run). On a runtime's row, **Upgrade…**, **Restart daemon…** and **Reinstall daemon…** ask theirs. What each does:

| Run | What it does |
| --- | --- |
| Install | Puts this app's daemon there, where none is or one cannot be used, and starts it. It never stops a daemon that runs, and it stops at an older one: **Upgrade…** goes through it. |
| **Upgrade…** | As Install, and replaces an older daemon too. Where none is installed, it installs. Where this app's daemon is there already, it copies nothing and stops nothing; but when this app's program file is there while an older daemon still runs, it stops that daemon and starts it. |
| **Reinstall daemon…** | Copies this app's daemon there whatever is there but a newer one, and replaces it. |
| **Restart daemon…** | Stops this app's daemon there and starts it again, copying nothing. It needs a daemon there, and refuses an older one. It starts the daemon with the runtime's choices as they are now (the HTTPS port, the listen address and the connection), which is how [a change takes effect](#a-change-takes-effect-at-the-daemons-next-start). |

An upgrade is never automatic, and **Upgrade…** is on the row, not in a banner. Until the banner has buttons of its own, the banner of a link that stopped for a daemon that is not installed, cannot be used or is older says under its text where to go: "Upgrade… on this runtime's row, on the Workspaces page, puts this app's daemon there, after asking." or, for an older one, "…replaces it, after asking."

**Each asks first.** Nothing is changed on a machine before you say yes to a question that names what will be changed and where. **Cancel** has the focus and Enter cancels; only the question's own button goes ahead. \<name\> is the runtime's shown name, \<folder\> and \<destination\> what you typed:

| Question | Its text |
| --- | --- |
| "Install the daemon on \<name\>?" | "SmithAgents puts its daemon in \<folder\> on \<destination\>, unless this app's is there already, and starts it there." |
| "Upgrade the daemon on \<name\>?" or "Reinstall the daemon on \<name\>?" | "The daemon there stops while it is replaced. Agents working on \<name\> are cut off mid-turn and show as dead until they get their next message." |
| "Restart the daemon on \<name\>?" | "The daemon there stops and starts again. Agents working on \<name\> are cut off mid-turn and show as dead until they get their next message." |

Each ends with what every start does: with HTTPS, " The daemon listens on port 7443 on every address there and keeps running after this app quits." (with a listen address other than `0.0.0.0` or `::`, "…on port 7443 at \<address\> there…"); with "Always an SSH port-forward", " The daemon keeps running after this app quits." When the last check of that runtime found no daemon there, an Upgrade asks Install's text, and a Reinstall "SmithAgents puts its daemon in \<folder\> on \<destination\>, in place of any that is there, and starts it there."; the run is then asked as one that stops nothing, so if a daemon runs there after all, it stops at the check, says "A SmithAgents daemon is running on \<name\> now.", and asks again with a question that says the daemon stops. A run that will hold the open Workspace's link ends its question with " This window's chat tabs of \<Workspace\> close, and this app connects to the daemon there again when the steps end." (the Workspace's name, here and in no other sentence of these screens). The confirm buttons are **Install**, **Upgrade**, **Reinstall** and **Restart**.

**The steps.** The panel above the cards is titled "Installing on \<name\>", "Upgrading the daemon on \<name\>", "Reinstalling the daemon on \<name\>" or "Restarting the daemon on \<name\>". Its rows are "Connect over SSH", "Check the machine", "Copy the daemon" (a restart has none), "Start the daemon" and, when the run holds the open Workspace's link, "Connect". Each row is named "pending", "running", "done" or "failed", with an icon of its own shape, and says what it did: the check, "Linux x86_64 · git 2.43.0 · Claude Code 2.1.332"; the copy, "48 MB" or "Already installed", and while it runs "31 of 48 MB"; "Connect", "Connected", "HTTPS, port 7443", "SSH port-forward: port 7443 cannot be reached from this computer", "SSH port-forward", or "Not followed: another Workspace was opened." A running row shows the time passed, drawn each second: "31 of 48 MB · 12 s", "1 min 5 s". The check's Warning lines show under the rows. After a first install that went well, once, when Claude Code was found: "SmithAgents does not check that Claude Code is signed in. To sign in: ssh dev@build.example, then run claude." Every wait has a limit, and a step that passes it fails with its sentence. **Try again** (after a failure) asks the question again; **Close** takes the panel away once the run has ended.

**Cancel** is offered on the "Copy the daemon" row while the copy runs and has said how far it is, and at no other time: a start is never cut short. It ends the copy, and the run asks that machine nothing more. The row reads "Cancelled." and the panel says "The copy was cancelled. Nothing was stopped or replaced on build box. The copy, or a part of it, may be left in the daemon's folder there; the next copy tries to remove it first."

**What each ending leaves** is said under the rows, and no more than is known:

- At "Connect over SSH" or "Check the machine", or a stop before the copy (no `tar`, a folder that cannot be written, a `bin` that is not SmithAgents' own, no daemon for that kind of machine, a bundle that cannot be copied, no room): "Nothing was changed on build box."
- Any other failure of the copy: "Nothing was stopped or replaced on build box. A part of the copy may be left in the daemon's folder there; the next copy tries to remove it first."
- At "Start the daemon": the daemon did not stop, "Nothing was replaced on build box: the daemon there did not stop, and still runs." (its row adds how to stop it by hand: [switching and quitting](#switching-and-quitting)); the new daemon could not be put in place, "The new daemon could not be put in place on build box. The daemon that ran there may have been stopped, and whether it runs now is not known. Check the machine, on this runtime's row, says what is there." when a daemon ran there at the check, and "What runs on build box now is not known. Check the machine, on this runtime's row, says what is there." when none did; it did not start, or its port is in use, "The new daemon is in place on build box, and is not running." after a copy, and "The daemon on build box was stopped and did not start again." after a restart, and after an Upgrade that copied nothing and restarted an older daemon that answered; any other failure, SSH's own and an answer that could not be read among them, "What runs on build box now is not known. Check the machine, on this runtime's row, says what is there." Only a start that copied nothing, and did not stop a daemon that answered, adds no ending: its own sentence stands alone.
- A failed "Start the daemon" row offers **Show daemon log**.

**A daemon newer than this app is never stopped or replaced**, by any run, even when its program file there is missing, cannot be used or is older: the run asks the daemon that runs there what it is (over a path of its own: one health request takes 5 seconds, and the whole question about 50 seconds at most, counting a route of 10 seconds, then a pinned connection of 5 with a handshake of 10, or a port-forward ready within 15) before anything could stop it, and stops at "Check the machine" with "build box runs a newer SmithAgents daemon (…). Update this app to use it." **A daemon that does not answer** is stopped only after a second question: the run stops at the check with "The daemon on build box did not answer, so its version is not known.", and the question that follows begins with that sentence and then says what the kind does; its yes runs the same kind, and the steps warn that the daemon was running and did not answer. **An install never stops a daemon that runs**: beside a program file that is missing or cannot be used it says "A SmithAgents daemon is running on build box, but its program there is missing or cannot be used. Reinstall daemon… replaces it, after asking."; beside an older one, "Upgrade… on this runtime's row replaces it, after asking." An Upgrade that finds this app's program file there while an older daemon still runs stops that daemon and starts it, and "Copy the daemon" says "Already installed".

**While a run works on the open Workspace's runtime**, this app does not connect to that daemon: from before its first call until it has ended, the open Workspace's link is held off, so that no link of this window starts or reaches a daemon there in the middle of a run. This is so when its runtime may reach the same machine, SSH port and folder, matched loosely and on the safe side (a destination with no user matches any user, the host's letter case and a trailing dot, and the folder's trailing slash, are ignored, no port reads as 22), whichever Workspace the run is for; **Open** is disabled on every such Workspace's card meanwhile, and the banner reads "\<the steps' title\>: this app connects to the daemon there again when the steps end." When the steps end, whatever the ending, the Workspace is opened again, which closes this window's chat tabs as a switch does, and "Connect" follows that link. The match is loose over what was typed: it does not read your SSH configuration, so a `Host` name and the machine it stands for do not match, and `~/.smithagents` does not match the same folder written as an absolute path. So if another Workspace reaches the same machine by another name (an SSH alias, or `~/.smithagents` written as its full path), close it before an upgrade, reinstall or restart: the hold matches only the spellings it can tell are the same.

**One at a time.** The page runs one operation at a time, for every machine: a check, a run or a log's read. While one runs, the other items, **Check again**, **Try again**, the New form's **Check the machine** and **Create Workspace** with another machine chosen are disabled under "Wait for the steps under way to end." The page's way back, Escape or a switch of Workspace leaves a run going; the steps show again with the page, and "Connect" reads "Not followed" when another Workspace was opened. Quitting the app ends the run's `ssh`: what the machine then holds is what the next connect reads (during the check nothing changed; during the copy, a part of the copy that the next copy tries to remove first; during an activation or a restart, the old daemon running, or stopped, or the new one in place and stopped, which the next connect starts).

**A second app process runs none.** An app process that does not hold the app home's lock ([a second app process](#a-second-app-process)) has the three items disabled under "SmithAgents is already open on this computer. Install, upgrade, reinstall and restart in the window opened first." Where the lock could not be taken at all: "This window could not lock SmithAgents' folder on this computer, so it does not install, upgrade, reinstall or restart: another window could be changing the same daemon." Its check and its log still work.

**There is no automatic way back after an upgrade.** The new program takes the old one's place, and the old one is removed once the new is in place; nothing keeps it. SmithAgents never replaces a newer daemon with an older one.

## Show daemon log

**Show daemon log**, the last item of the runtime's menu (and a button on the "Start the daemon" row after a failed start), reads the end of `run/daemon.log` in the runtime's folder on that machine: at most its last 200 lines, taken from the last 256 KiB, blank lines dropped, each cut at 1000 characters, with every run of 64 or more hexadecimal digits replaced by `[hidden]`. The panel is titled "Daemon log of \<shown name\>" and says "The last 200 lines of run/daemon.log, which holds 34 MB in all." or "The log is empty." Its lines are a list in a monospaced font that opens at the newest line; Tab reaches it, the arrow keys, Page Up, Page Down, Home and End move through it, and **Close** takes it away.

It promises what it does, and no more: the daemon writes the value of a secret it knows as `[secret]`, with the limits [the plugins guide](plugins.md#the-agents-environment) lists under what masking cannot do, and its log can name a secret's variable or command. So the panel says, under its caption: "The daemon writes a secret's value it knows as [secret], except as the plugins guide's "What masking cannot do" says, and its log can name a secret's variable or command. This view also hides runs of 64 or more hex digits, and SmithAgents keeps none of these lines." The lines are held while the panel shows them, and are never saved, copied or logged. Reading changes nothing, so no question is asked, and it works in a second app process; it is an operation like the others, one at a time. The app's own log never holds a variable's name, a reference, a runtime's or Workspace's name, a destination, a folder, a failure's sentence or anything you typed.

## What a new runtime's daemon starts without

A daemon on a new folder starts empty. Nothing is copied from another runtime:

- **Repositories.** Add them in Settings → Source repositories.
- **Installed plugins.** They live in `<home>/plugins/`: install them again with the new Workspace open. The built-in plugins beside the daemon, and Feedback, which is compiled into it, are there for every daemon on this computer. An install copies the built-in plugins with the daemon, from the bundle's `plugins` folder ([where the daemon comes from](#where-the-daemon-comes-from)); a daemon you put on another machine by hand has them only when their folder was copied beside it.
- **`secrets.toml`.** Each daemon reads its own `<home>/secrets.toml`: copy the file into the new folder (it must not be writable by group or others) or write the entries again: a variable or a provider pointer in Settings → Secrets with that Workspace open ([the app's Secrets section](plugins.md#secrets-in-the-app)), a command pointer in the file by hand. Secrets taken from `SMITHAGENTS_SECRET_…` variables reach every daemon the app starts on this computer. A daemon on another machine gets none of this computer's `SMITHAGENTS_SECRET_…` variables, nor those its login shell's profile exports there (it takes only that shell's `PATH`): give it its secrets in its own `secrets.toml`.
- **Limits** and the rest of the agent defaults (**Agents working at once** among them) start as a new daemon has them: every limit off (see [limits](#limits)).
- Agents, intents, chats, the queue, routines and the Feedback draft: none.

## A sign-in per runtime

Each runtime's daemon reads its own `<home>/secrets.toml`, whose `[agent_env]` names the variables that daemon's agents are given ([the agent's environment](plugins.md#the-agents-environment) says how). So each runtime can run its agents under a sign-in of its own, such as a Claude subscription of its own:

- **Give its `[agent_env]` a `CLAUDE_CODE_OAUTH_TOKEN` pointer** to a token `claude setup-token` made for that subscription, kept behind a command, a provider, or a variable named `SMITHAGENTS_SECRET_…`, which no agent inherits (give the name no `__`, so that it is no plugin's variable): `CLAUDE_CODE_OAUTH_TOKEN = { command = ["/path/to/acme-cli", "token", "studio"] }`, or `CLAUDE_CODE_OAUTH_TOKEN = { env = "SMITHAGENTS_SECRET_STUDIO_CLAUDE" }`. Never the token itself: the file holds pointers only. Or give it `CLAUDE_CONFIG_DIR`, a folder of that runtime's own, which picks the login Claude Code stored when you signed in with that variable set, and holds that runtime's Claude Code settings. There is no literal form, so the folder comes from a pointer too: `CLAUDE_CONFIG_DIR = { command = ["/usr/bin/printf", "%s", "/path/to/studio-claude"] }`.
- **Then none of the daemon's own sign-in variables reaches its agents**: for Claude Code, its provider switches, its credentials, `ANTHROPIC_BASE_URL` and `ANTHROPIC_CUSTOM_HEADERS`. Only what `[agent_env]` names is set. A daemon whose `[agent_env]` names none of them gives its agents the sign-in it inherited, as before. Which variables those are is the agent program's own rule: Claude Code's is the only one yet, and each agent program brings its own.
- **Two runtimes point at two different variables or commands, never at one.** Every daemon the app starts on this computer gets the app's environment, the same for each, so a variable both pointed at would give both the same sign-in. An agent also inherits its daemon's environment, but for every `SMITHAGENTS_SECRET_…` variable, so any other variable that holds one runtime's token is in the environment of every other daemon's agents on this computer too, under its own name: Claude Code does not read it, but an agent's tools can. A command, a provider or a `SMITHAGENTS_SECRET_…` variable keeps the token out of the environment agents inherit.
- **Daemons on one computer are no wall between their agents.** Settings → Secrets says so too. Their agents run as one user, with the agent program's permission checks bypassed, so an agent can run the command or ask the provider that another daemon's entry names, read another daemon's files (its `secrets.toml`, and its `run/daemon.json`, which holds its token) and read another agent's or daemon's process environment (a daemon's holds every `SMITHAGENTS_SECRET_…` variable the app was started with). A pointer only keeps a token out of the environment agents inherit. Two runtimes on one computer share its files unless their daemons run as different users, and every daemon the app starts on this computer runs as you. A wall needs a machine of its own, or a container, for each runtime.
- **A runtime on another machine** has its daemon read the `secrets.toml` of its folder on that machine. That daemon runs with the environment `ssh` gives a command there ([item 3 of what that machine needs](#before-the-first-connect)): the variables you set for the app on this computer do not reach it (only what `ssh` itself is set up to send, such as your locale), nor does one your login shell's profile exports on that machine. So an `env` pointer there usually names a variable that is not set, and every message to its agents is refused. Point its sign-in at a command or a provider on that machine instead.

Settings → Secrets shows the `[agent_env]` of the daemon on the open Workspace's runtime, says when a variable there assigns a sign-in (`Claude Code signs in with the variables above: none of the daemon's own Claude Code sign-in variables reaches its agents.`), and shows the daemon's warning under an `env` pointer that reads a variable agents inherit ([the app's Secrets section](plugins.md#secrets-in-the-app)).

What the daemon cannot do about a sign-in (an `apiKeyHelper` in Claude Code's settings outranks the token, the settings' `env` block sets variables inside Claude Code after the daemon built the process, and nothing says which account ran a turn) is under [the agent's environment](plugins.md#the-agents-environment) too, with what masking leaves as it is: a value an agent only inherited, and whatever the agent writes itself.

## Limits

Each runtime has its own daemon, and the limits are that daemon's ([Limits](limits.md)): it keeps them, its token counts, the plan's readings and **Agents working at once**. A new runtime's daemon starts with every limit off. Two runtimes can work at once, each within its own limits; nothing is shared or added up across them. Two runtimes on this computer read the same machine, so the same CPU, memory or disk limit set in each holds each of their queues while the computer is busy. A token budget or **Agents working at once** counts one daemon only: three runtimes with a budget of 5M tokens a day can use 15M between them. The machine's readings and a held queue are the open Workspace's runtime's: the card shows them ([the runtime's popover](#the-card-and-the-start-page)), and a switch shows those of the other Workspace's runtime, from its own daemon.

## Switching and quitting

Opening another Workspace closes the shell of the one you leave: its layout is saved, its chat pages close and its link to the daemon on its runtime stops. Then the app builds the shell of the one you open, with the daemon on its runtime (started when it is not running): the banner says "Connecting to the daemon on \<runtime\>…", such as "Connecting to the daemon on this computer…", until it is connected. Text typed and not sent in the Workspace you leave, such as an intent's draft, is not kept. A Feedback upload in progress is cut off; its draft stays, and **Submit** works again once you are back.

**A switch or a quit does not stop a daemon.** It keeps running, and keeps working through its queue, until it has been idle for ten minutes: no app connected to it, no agent working, no Feedback submission running and no intent waiting for a limit to end. Then it stops by itself. Opening its Workspace again before then connects to it as it is. So the daemons of two Workspaces' runtimes can work at the same time, and the daemon on the runtime of a Workspace you switched away from goes on with the intents it had queued.

**A daemon on another machine never stops by itself.** The app starts it so that it does not stop when idle: it keeps running after a switch, a quit or a **Remove…**, until you stop it or that machine restarts (on a machine that ends your processes at logout, it may end with the start's SSH session: see item 4 of [what that machine needs](#before-the-first-connect)). With HTTPS chosen it keeps listening on its port there (7443 on `0.0.0.0` unless you chose others) all that time; it answers nothing without its token.

To stop a daemon by hand, send it SIGTERM. It writes its process id to `<home>/run/daemon.json`. Check that the process with that id is the daemon first: a daemon that crashed, was killed with SIGKILL or went down with the computer leaves the file behind, and another program may have that process id now. The commands below show the name of that process and send the signal only when it is `smithagentsd` (or a path that ends in `/smithagentsd`, as `ps` shows it on a Mac); otherwise no daemon runs there, the file is a leftover (the next daemon of that folder writes its own) and nothing is signalled:

```sh
home=~/.smithagents/app-workspaces/<id>   # ~/.smithagents for the built-in Workspace
p="$(jq -r .pid "$home/run/daemon.json")"
c="$(ps -p "$p" -o comm=)"; echo "process $p: ${c:-none}"
case "$c" in smithagentsd|*/smithagentsd) kill "$p" ;; *) echo "no daemon runs: nothing signalled" ;; esac
```

Never stop it by name (`pkill`, `killall`): that would stop every daemon on this computer, and anything else of that name.

It then stops as it does when idle: it stops answering, lets a pass of the queue in progress end, stops its plugins and removes `run/daemon.json`. No `run/daemon.json` means it is not running. Stop it only while none of its agents is working, unless you mean to cut that work off. The daemon on the open Workspace's runtime is started again by the app, which reconnects to it.

A daemon on another machine is stopped the same way, there, with the same check: its process id is in `run/daemon.json` of the runtime's folder on that machine. Log in with `ssh`, then run, in `sh` or `bash` (start `sh` first if your login shell is another). `jq` may not be there, so `sed` reads the id; the name is read from `/proc/<id>/comm` where there is one (Linux, and a BusyBox `ps` has no `-p`), else from `ps`, as the app's own check does:

```sh
ssh dev@build.example
# then, on that machine; the folder is ~/.smithagents unless you chose another
p="$(sed -n 's/.*"pid":\([0-9]*\).*/\1/p' ~/.smithagents/run/daemon.json)"
c="$(cat "/proc/$p/comm" 2>/dev/null || ps -p "$p" -o comm=)"; echo "process $p: ${c:-none}"
case "$c" in smithagentsd|*/smithagentsd) kill "$p" ;; *) echo "no daemon runs: nothing signalled" ;; esac
```

## Removing a Workspace

**Remove…** asks first: "Remove \<name\> from this app?", with what stays of its runtime. For this computer, "Its folder, /path/to/folder, stays on disk with its intents and chats. Work it has queued keeps running until it is done."; for another machine, "The daemon and everything in \<folder\> on \<destination\> stay as they are. The daemon keeps running there until you stop it."; for a runtime this version cannot use, "Nothing on disk is deleted." With several runtimes it says one line per runtime, each beginning with its shown name: "Laptop: Its folder, /path/to/folder, stays on disk …", then "build box: The daemon and everything in ~/.smithagents on dev@build.example stay as they are. …". **Cancel** is the default; Enter and Escape cancel.

**Removing deletes nothing.** It takes the Workspace, with all its runtimes, out of the list only: its folder on this computer stays as it is, with its app files and, when its runtime is this computer, that daemon's database and worktrees. A daemon on this computer that is running is not stopped: it works through what it has queued, unseen, and stops once idle ([switching and quitting](#switching-and-quitting) says how to stop it sooner). A daemon on another machine never stops by itself, and with HTTPS chosen it keeps listening on its port: stop it by hand, as that section says. The app has no way to add a folder back; you can, by hand.

**To bring a Workspace back**, quit SmithAgents (the app writes the whole list at every switch, and would write over your change), then add an entry to the `workspaces` list of `~/.smithagents/app-workspaces.json`, with the folder's name as its id:

```json
{ "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } }
```

The id is the folder's name exactly, in lower case with its hyphens; the name is any name of 1 to 60 characters. The folder does not record the Workspace's name, but its `worktrees/` folder names the repositories it had. Check the file before you open the app: a file it cannot understand is set aside ([below](#when-the-list-cannot-be-read)). Without a list file at all, write a whole one:

```json
{ "version": 1, "last_opened": null,
  "workspaces": [
    { "id": "local", "name": "Main", "runtime": { "kind": "local" } },
    { "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } } ] }
```

**To delete a Workspace's data**, remove it from the list first, make sure the daemon on its runtime is not running (above), then delete its folder, `~/.smithagents/app-workspaces/<id>/`. Its agents' worktrees were in that folder: each repository still lists them until you run `git worktree prune` in it, and the agents' branches stay in the repositories. The built-in Workspace's data is the app home itself: there is nothing to delete for it but what you delete by hand.

## Where the files are

| Path | What it is |
| --- | --- |
| `~/.smithagents/app-workspaces.json` | The list of Workspaces, the app's ([the list's file](#the-lists-file)). Written whole and atomically, readable by you alone, when you open, create, rename, edit or remove a Workspace. |
| `~/.smithagents/app.lock` | An empty file. The app process that holds its lock is the one that may change the list ([a second app process](#a-second-app-process)). |
| `~/.smithagents/app-workspaces/<id>/` | The folder of a Workspace other than the built-in one, readable by you alone: its app files, and the folder of its runtime's daemon when that runtime is this computer (a runtime on another machine has its daemon's folder on that machine). |
| `~/.smithagents/` | The built-in Workspace's app files and the folder of its runtime's daemon, and the app files every Workspace shares. |

| App file | Kept |
| --- | --- |
| `app-layout.json`: the panes' sizes and which are open | once, in the app home: shared by every Workspace |
| `app-window.json`: where the window is | once, shared |
| `app-settings.json`: the appearance settings | once, shared |
| `app-state.json`: the right pane open, the repository last chosen, the Settings sections closed | per Workspace, in its folder |
| `feedback/draft/`: the Feedback draft | per Workspace, in its folder |

A daemon's folder holds its database (`smithagents.db`), its agents' worktrees (`worktrees/`), its installed plugins (`plugins/`), `secrets.toml`, and `run/`: `daemon.json` (its port, token and process id while it runs), `daemon.log` and `daemon.lock`.

## The list's file

`~/.smithagents/app-workspaces.json`, for example:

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

- `local`, the built-in Workspace, is always in the list, first when the file lacks it, named "Main". Its runtime is always this computer.
- An entry's `runtime` is its Workspace's first runtime, the one this version uses. `more_runtimes` holds the others, in their order, and is left out when there are none: here this version uses Studio's "Laptop" and lists "build box" and `dev@gpu.example` as not used.
- A runtime is a `kind`, `local` (this computer) or `ssh` (another machine), with that kind's keys, and three keys of every kind:
  - `id`: a UUID in lower case with hyphens, unique across the whole file. A first runtime without one has its Workspace's id, so `runtime` carries an `id` only when it differs from its Workspace's; every item of `more_runtimes` has its own. The id is the app's key for what it keeps of that runtime: it is never a folder's name and is never sent to a daemon.
  - `name`: its name ([a runtime's name](#a-runtimes-name)), left out when it has none.
  - `connect`: left out when true. `false` is read and written back; nothing in this version acts on it.
- An `ssh` runtime has the form's fields: `destination`, `port` (`null`: SSH decides), `home` (the folder on that machine), `data_path` (`auto`: HTTPS, else the port-forward; `port_forward`: always the port-forward), `https_port`, `https_listen` and `https_address` (`null`: the host `ssh` reaches). `port` and `https_address` may be left out.
- **What is kept as read.** A runtime this version cannot use is kept exactly as read and written back so, in its place: one of a kind it does not know ("Needs a newer SmithAgents"), and one it cannot read ("This version of SmithAgents cannot read this runtime."): an item of `more_runtimes` that is not a JSON object or has no `kind` in text, an `ssh` value it refuses (a value the form would refuse, a missing key, a third word for `data_path`), an item of `more_runtimes` with no `id`, an `id` that is not such a UUID, or is a Workspace's id (but in its own Workspace's `runtime`), or was taken by a runtime earlier in the file (the first in the file's order keeps it), a `name` that is neither a text nor `null`, a `connect` that is neither `true` nor `false`, or, for a first runtime on another machine, a Workspace whose name is blank (**Rename…** repairs the file, and since the list is read once, the runtime is used from the next launch: until then its row still says it cannot be read). Why: a newer SmithAgents, or a hand edit, may write what this version does not know, and the Workspace's other runtimes, and the other Workspaces, must not be lost for it. The built-in Workspace's runtime can always be used: its `id` is not read, and a `name` or a `connect` of another shape there is read as absent and kept. Nothing about a runtime sets the file aside. The app's log names a runtime it keeps by its entry's place in the list and id and its own place (`runtime`, `more_runtimes[1]`), never by a value.
- `last_opened` is the Workspace opened at launch: when it names no Workspace this version opens, the built-in Workspace opens.
- Every other Workspace id is a UUID in lower case with hyphens; it is the name of the Workspace's folder.
- Nothing in the file is a secret: no token, fingerprint, password or key.
- A key the app does not know, at the top, on an entry or inside a runtime, is kept, with its value and its place, whenever the app writes the file. So is a `more_runtimes` that is not a list of at least one runtime.
- **Launching writes nothing.** The app writes the list when you open, create, rename, edit or remove a Workspace, and a list in which no runtime was added, named or removed is written as an older SmithAgents writes it.
- **What an older SmithAgents does with the file.** It opens each Workspace with its first runtime and keeps the rest: `more_runtimes`, and a runtime's `id`, `name` and `connect`, are keys it does not know, which it writes back as they are. Its Edit changes the first runtime's own keys, which this version reads back; its Remove takes a Workspace out of the list with all its runtimes, and deletes nothing. A first runtime of a kind it does not know reads "Needs a newer SmithAgents" there and is kept whole; one that knows only `local` lists an `ssh` entry so.

## When the list cannot be read

**A file the app reads and cannot understand is set aside.** That is a file that is not JSON or not an object; one whose `version` is not 1; one with no `workspaces` list; an entry with no id, or an id that is neither `local` nor a UUID in lower case, or the id of an earlier entry; an entry that is not an object; an entry with no `runtime.kind`; `local` with a `runtime` of another kind; an entry without a name in text (one whose `runtime` is of a newer kind or of kind `ssh` too), or one whose `runtime` is of kind `local` and whose name is blank; or a `last_opened` that is neither an id nor `null`. Nothing in `more_runtimes`, and nothing else of a runtime, sets the file aside. The app renames the file to `app-workspaces.json.unreadable`, beside it, starts with the built-in Workspace alone, named "Main", and says "The list of Workspaces could not be read. It was set aside as app-workspaces.json.unreadable." in the status bar and, for as long as it runs, on the start page. Nothing else is touched: every Workspace's folder, daemon and data is still there. At the next launch nothing more is said, since there is no unreadable file any more.

To recover, quit SmithAgents and repair `app-workspaces.json.unreadable`: run from a terminal, the app's log says why it could not be read, naming the entry by its place in the list and its id. Then rename it back to `app-workspaces.json`, or, if the app has written a new list since (it does at the first switch or create), copy the entries you want into that one. A Workspace left out can be brought back as [above](#removing-a-workspace).

**A list the app cannot read, or cannot set aside, is held.** When the file cannot be read at all (its permissions, an error of the disk) it may well be a good list, so it is never moved; and the set-aside itself fails when something is already at `app-workspaces.json.unreadable` (an older one: it is never replaced). Either way the file stays where it is, the built-in Workspace opens, named "Main", and is the only Workspace listed, and the status bar and the start page say "The list of Workspaces could not be read or set aside (\<why\>). Changes to the list are not saved.": the app writes nothing to the list until it is opened again, so the file is never written over. **Create Workspace**, **Save** and **Remove** fail with "Could not save the list of Workspaces: …", and nothing is made or changed. Fix the cause (the file's permissions, or move the older `.unreadable` file away) and open the app again.

## A second app process

Only one app process per app home changes the list: the first one opened, which takes the lock of `~/.smithagents/app.lock`. A second SmithAgents opened on the same home (from another copy of the app, say) reads and shows the list, opens and switches Workspaces, and changes nothing in it: it does not remember the Workspace you opened last, and **Create Workspace**, **Save** and **Remove** say "SmithAgents is already open on this computer. Changes to the list of Workspaces are not saved in this window." So does its status bar, and its start page for as long as it runs. It never sets an unreadable list aside either.

It stays so for as long as it runs, also after the first one quits, when that sentence is no longer true: quit it and open it again to change the list there. Both processes still write the shared app files, and the same Workspace's `app-state.json` and draft when both have it open; the last to write wins, as before there were several Workspaces. Where the lock cannot be taken at all (a file system without locks), nothing guards the list, and the app logs it.

## Another tool's files in the app home

The app home may be shared with another tool that keeps a `workspaces.json` or a `workspaces/` folder there. The app never reads, renames, writes, lists or creates either: its own list is `app-workspaces.json` and its folders are under `app-workspaces/`, named like the app's other files in the home (`app-layout.json`, `app-state.json`, `app.lock`).

## Not built / known gaps

- **Several runtimes in use.** This version uses a Workspace's first runtime only. It lists and keeps the others the list holds, as not used, but cannot add, connect to, edit or remove one; a runtime it cannot use goes only with its Workspace.
- **No Windows machine** can be a runtime: the check and the install need a POSIX `sh` and `tar` there.
- **The daemon is copied from this computer.** SmithAgents builds and downloads none: for a kind of machine other than this computer's, a daemon built for it goes in `<app home>/daemons/<os>-<arch>/` first ([where the daemon comes from](#where-the-daemon-comes-from)).
- **The banner offers no button yet.** For a link that stopped on a daemon that is not installed, cannot be used or is older, it says where **Upgrade…** is; the buttons of its own come in the next plan.
- **No automatic way back after an upgrade.** The old program is removed once the new one is in place, and an upgrade is never automatic.
- **Whether an agent program is signed in is not checked.** SmithAgents never signs in for you.
- **The logout limit.** The check says what logind and lingering read as, and not whether logind leaves your user out (`KillExcludeUsers=`, `KillOnlyUsers=`); a daemon on a machine that ends your processes at logout may still stop with the SSH session that started it ([what that machine needs](#before-the-first-connect), item 4).
- **Apps are not kept apart on one machine and folder.** The apps of two computers that run steps on the same machine and folder are not told apart (nothing on that machine is a lock). In one computer, a second app process's own link can start or reach the daemon while the first process's run works there; an older program left running that way is recovered by the next upgrade, which stops it and starts it. The match that holds a link off is loose over what was typed ([while a run works](#install-upgrade-reinstall-and-restart)): a `Host` name from your SSH configuration, and a folder written two ways, are not told to be one.
- **A stale lock file** whose process number another folder's daemon took, after that machine restarted, can make a stop signal that other daemon: only after the question that says the daemon did not answer.
- **The open Workspace's runtime keeps how it is reached.** Its SSH fields change only once another Workspace is open.
- **A new name reaches a connection's sentences** only when the Workspace is opened again.
- **No first repository in the New form.** Add repositories once the Workspace is open.
- **Nothing is carried over** from one runtime to another: no repositories, plugins or secrets.
- **Remove does not stop the daemon**, and the app has no way to add a removed folder back or to delete a Workspace's data: both are by hand, as above.
- **A second app process stays read-only** after the first quits.
