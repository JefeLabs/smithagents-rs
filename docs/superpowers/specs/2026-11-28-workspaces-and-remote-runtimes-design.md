# Several Workspaces and remote runtimes (Design)

Status: draft for the coordinator's approval, 2026-11-28.
Part B1 of "Roadmap after folder mode (2026-11-28)" in
`2026-11-23-smithagents-architecture-design.md`.
Plans: three, listed under "Suggested split into plans".

Legend: **[decided]** = stated by the owner, or already decided in the
architecture design (4.3 and section 9). **[my call]** = decided by the
designer; collected at the end for the owner to verify.

## Intent

The reason for the rewrite is a control plane that runs where the work runs
and keeps going when the laptop sleeps. Today the app talks to exactly one
daemon: the one on this computer, with the home `~/.smithagents`. Nothing can
run anywhere else, and there is no second Workspace.

This part makes the app know several Workspaces and switch between them, and
lets a Workspace's runtime be another machine the owner already reaches by
SSH. SSH puts the daemon there, starts it, upgrades it and brings it back.
Everything else travels over HTTPS and WebSockets to the daemon's own
certificate. [decided]

## Goals

- The app keeps a list of Workspaces, opens one at a time, and switches
  without being restarted.
- A new Workspace runs on this computer, or on a machine reached by SSH. A
  VPS and a machine on the local network are the same thing here: an SSH
  destination. [decided: "VPS / remotes need ssh access"]
- Over SSH the app installs the daemon, starts it, upgrades it, restarts it
  and reads its log. [decided]
- Data goes over HTTPS and WebSockets, to a certificate the daemon makes
  itself and the client pins. [decided] When the HTTPS port cannot be
  reached, an SSH port-forward carries the same traffic. [decided, 4.3]
- The app stores no credential: no token, no fingerprint, no password, no
  key. SSH is the root of trust. [decided]
- A remote daemon keeps working with every app closed and through a dropped
  connection; the app reconnects and catches up. [decided, anti-goal 1 of the
  architecture]
- Choosing and creating a Workspace, and the progress of an install, are a
  page inside the main window. [decided]
- Repositories are added on a remote Workspace with folder mode's three
  choices.
- Someone who only uses this computer sees no change beyond a Workspace card
  in the left pane.

## Non-goals

- Creating machines: Coder spaces, RunPod pods and Thunder Compute instances
  (B2). One Workspace across several runtimes (B3). Clone from a provider and host sign-in (A3). The
  secrets and sign-in services (A1, A2).
- Building, cross-compiling or downloading the daemon. See "Where the daemon
  comes from".
- Signing in to Claude Code on the remote, or checking that it is signed in.
- Keeping the daemon running across a restart of the remote machine without
  the app (a service of that machine).
- Live status of Workspaces that are not open; two Workspaces open at once;
  one window per Workspace.
- Stopping or upgrading a local daemon of another version: that stays as it
  is ("Quit it to continue").
- A remote without a POSIX `sh` (Windows), or whose login shell is `csh`.
- Giving remote agents more of the owner's environment than `PATH`. Named
  variables are A1.
- Opening an existing folder as a local Workspace, moving a Workspace to
  another runtime, deleting a Workspace's data.
- An SSH client inside the app, and any password or passphrase prompt.

## Anti-goals

- The token or the fingerprint on the app's disk, in a URL, on a command
  line, or in a log.
- The token sent over a connection whose certificate was not checked against
  the fingerprint read over SSH.
- A prompt that asks the owner to trust a certificate.
- An upgrade or a restart that cuts off working agents without the owner
  saying so, and the app replacing a newer daemon with its own older one.
- A remote daemon that exits because nobody is connected.
- A test that runs a real `ssh` or leaves the loopback interface.

## Constraints (what is built)

- **One daemon, found by a lockfile.** `crates/client/src/ensure.rs` finds or
  starts the daemon of one home; `crates/core/src/daemon.rs` defines the
  lockfile `run/daemon.json` (`pid`, `port`, `token`, `version`), written
  0600 by `crates/server/src/lifecycle.rs`. The token is 32 random bytes,
  made at every start.
- **Loopback and plain HTTP everywhere.** `smithagentsd` binds
  `127.0.0.1:0` (`crates/server/src/bin/smithagentsd.rs`). `Client`
  (`crates/client/src/api.rs`) holds a port and a token and builds
  `http://127.0.0.1:<port>`; `reqwest` is compiled without TLS (`Cargo.toml`).
  A chat page boots with `http://127.0.0.1:<port>`
  (`crates/center-host/src/lib.rs`, `page_boot`), and its
  Content-Security-Policy allows `connect-src http://127.0.0.1:*
  http://localhost:*` only (`web/vite.config.ts`).
- **The daemon exits when idle** for 600 s with no client and no running
  agent, and stops on SIGTERM, SIGINT and SIGHUP, dropping turns in flight.
- **Every route sits behind the bearer token**, `/v1/health` included
  (`crates/server/src/api.rs`, `authenticate`). Health decodes across
  versions: absent fields default.
- **The app has one link, one model, one shell.** `crates/app/src/lib.rs`
  builds every store from the link's home and one `Shell`
  (`crates/app/src/shell.rs`), which starts one `DaemonLink`
  (`crates/app/src/link.rs`) and owns the web engine for the window's whole
  life. The engine is still `PlaceholderHost`. A `TabId` is never reused in
  a session (`crates/app/src/tabs.rs`).
- **Texts and checks assume this computer.** The banner says "the local
  daemon" (`crates/app/src/view_models.rs`); the repository path field
  expands `~` to this computer's home and offers the native folder picker
  (`validate_repo_path_input`, `views/settings/repositories.rs`).
- **The daemon is more than one file.** Built-in plugins load from
  `plugins/` beside the executable (`plugins/discovery.rs`), filled by
  `cargo plugins pack`.
- **There is no release pipeline and no cross-compiler** on this machine. The
  app is macOS on Apple silicon; a VPS is usually Linux.
- **Tests use fake programs**: shell scripts in `crates/server/tests/bin`
  (`fake-claude`, `fake-gh`), passed in by path as `--claude-bin` and
  `--git-bin` are; the client tests build the real `smithagentsd`
  (`crates/client/tests/common/mod.rs`).

## The design

### Words

- **App home**: where the app keeps its own files, `SMITHAGENTS_HOME` or
  `~/.smithagents` on this computer. Unchanged.
- **Daemon home**: the state root of one daemon. A daemon's folder is one
  runtime of one Workspace. [decided]
- **Runtime**: where a Workspace's daemon runs: `local` (this computer) or
  `ssh` (a machine reached by SSH).
- **Destination**: what the owner types after `ssh`: `user@host`, or a Host
  of their SSH configuration.
- **Bundle**: a folder holding the `smithagentsd` executable and, when there
  is one, the `plugins/` folder beside it, for one kind of machine.
- **Relay**: a listener the app opens on `127.0.0.1` that carries each
  connection to a remote daemon over pinned TLS.

### The Workspaces the app knows

`<app home>/app-workspaces.json`, written atomically with mode 0600: [my call]

```json
{
  "version": 1,
  "last_opened": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
  "workspaces": [
    { "id": "local", "name": "Local", "runtime": { "kind": "local" } },
    {
      "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
      "name": "build box",
      "runtime": {
        "kind": "ssh",
        "destination": "dev@build.example",
        "port": null,
        "home": "~/.smithagents",
        "data_path": "auto",
        "https_port": 7443,
        "https_listen": "0.0.0.0",
        "https_address": null
      }
    }
  ]
}
```

- The entry `local` always exists and cannot be removed. It is today's
  Workspace: its daemon home is the app home, and every file stays where it
  is. A file without it gets it back, first, named "Local".
- Every other Workspace has an id (a UUID) and a folder on this computer,
  `<app home>/app-workspaces/<id>/`. The app's per-Workspace files live there
  (`app-state.json`, the feedback draft). For a `local` runtime that folder
  is also the daemon home. The layout, the window place and the appearance
  settings stay in the app home, shared by all.
- The file and the folder are named `app-…`, as the app's other files in
  the app home are (`app-layout.json`, `app-state.json`, `app.lock`). An
  app home may be shared with another tool that keeps a `workspaces.json`
  or a `workspaces/` folder there: the app never reads, renames, writes,
  lists or creates either.
- `data_path` is `auto` (HTTPS, else the port-forward) or `port_forward`
  (always the port-forward; the daemon opens no network port).
- Limits: a name is 1 to 60 characters after trimming. A destination is 1 to
  255 characters of `A-Z a-z 0-9 . _ @ : % [ ] -` and does not start with
  `-`, so it can never be read as an option of `ssh`; with an `@`, neither
  the user nor the host is empty, and the host does not start with `-`. A
  remote home is absolute or starts with `~/`, at most 1024 characters,
  with no single quote, no backslash, no `!` and no line break. Ports are 1 to
  65535.
- An entry of a `kind` this version does not know is kept in the file as it
  is and listed as "Needs a newer SmithAgents". A key this version does not
  know, at the top, on an entry or inside its `runtime`, is kept and written
  back in its place.
- A file that was read and cannot be understood is set aside as
  `app-workspaces.json.unreadable`, the list starts over with `local`, and
  the status bar says: "The list of Workspaces could not be read. It was set
  aside as app-workspaces.json.unreadable." The start page says it too, for
  as long as the app runs.
- **A held list.** A file that cannot be read at all (its permissions, an
  I/O error) may be a good list, so it is never moved; and a set-aside can
  fail (something is already at `app-workspaces.json.unreadable`, which is
  never replaced). Either way the file stays where it is, the list starts
  over with `local`, and nothing is saved to it for the rest of the run, so
  it is never written over: the status bar and the start page say "The list
  of Workspaces could not be read or set aside (<error>). Changes to the list
  are not saved.", and a create is refused before anything is made.
- Nothing in this file is a secret, and no code path can put one there: the
  types that hold the token and the fingerprint are not serializable into
  it.

### One Workspace open at a time

The window's root becomes a small view, `AppRoot`, above the shell. It owns
the list of Workspaces, the web engine, the start page, and at most one
`Shell`, built for the open Workspace. [my call]

- **Opening a Workspace builds a new `Shell`** with that Workspace's link
  and stores; switching drops the old one first. Its link thread stops, its
  layout is saved, its chat tabs close. The daemon it was connected to keeps
  running. Rebuilding, rather than resetting every pane in place, means no
  view can show the previous Workspace's agents, intents, drafts or commands
  in flight.
- **The web engine outlives every shell.** `AppRoot` creates it once,
  attaches it to the window once, and shuts it down once, when the window
  closes or the app quits. A shell gets an adapter that forwards its tab
  calls, closes that shell's own tabs when the shell goes, and hands out tab
  ids from one counter, so an id is never reused across shells.
- **At launch** the app opens `last_opened`, or `local` when that entry is
  gone. A first launch therefore opens `local`, as today, and starts no SSH.
- **One app process per app home changes the list.** Every open, switch and
  create saves the whole list, so two app processes would write over each
  other's changes. The app takes the lock of `<app home>/app.lock` (an empty
  file) before it reads the list and holds it until it quits. A second
  process on the same home reads and shows the list and switches
  Workspaces, but saves nothing, creates, renames and removes nothing, and
  never sets a file aside; its status bar and start page say "SmithAgents is
  already open on this computer. Changes to the list of Workspaces are not
  saved in this window." [my call] The cost: it stays so for as long as it
  runs, also after the first process quits, when that sentence is no longer
  true; opening it again ends it. Where the lock cannot be taken at all (a
  file system without locks), nothing guards the list, as before there was
  a lock.
- Opening a remote Workspace shows the shell at once with the banner
  "Connecting to build box…", as opening the local one does today.
- A feedback upload in flight when the owner switches is cut off; its draft
  stays, and Submit works again after switching back.

### The Workspace card

At the top of the left pane, above "Agents" [decided: the left pane has the
Workspace switcher, 4.1]:

- Expanded: the Workspace's name; under it "This computer", or
  `dev@build.example · HTTPS`, or `dev@build.example · SSH port-forward`
  (only the destination while not connected); a status dot: connected,
  connecting or reconnecting, or failed.
- Compact: a marker with the name's initial and the dot; the tooltip carries
  both lines.
- A click opens a menu: every Workspace (the open one checked), then "New
  Workspace…" and "Workspaces…". Choosing a Workspace opens it. Both
  commands show the start page. The app menu gets "Workspaces…" (⇧⌘O).
- On an SSH port-forward the tooltip says why, with one of: "Port 7443 on
  build.example cannot be reached from this computer.", "Port 7443 on
  build.example is answered by something other than this Workspace's
  daemon.", "This Workspace always uses an SSH port-forward."

### The start page

A page that covers the window below the title bar. While it is up, the open
Workspace stays connected underneath and its chat pages are hidden. Escape,
or "Back to build box", returns to it. [decided: a page in the main window]

Heading "Workspaces", and under it: "A Workspace groups repositories,
agents, a queue and routines with the runtime they run on."

**The list.** One row per Workspace: the name, the runtime line of the card,
and "Open" (the open one says "Back to it"). A row's menu has "Edit…" and
"Remove…", and for an SSH runtime "Restart daemon…", "Reinstall daemon…" and
"Show daemon log". Edit and Remove are disabled on the open Workspace with
"Open another Workspace first." `local` has no "Remove…". An entry of a kind
this version does not know has no "Open" and no "Edit…", only "Remove…",
whose question says "Nothing on disk is deleted."

**"New Workspace"** opens a form in the page [the choices and their order are
decided; the labels are my call]:

| Field | Shown for | Default | Text under it |
|---|---|---|---|
| Name | all | empty | |
| Where it runs: "This computer" or "Another machine, over SSH" | all | This computer | |
| SSH destination | SSH | empty, placeholder `user@host` | What you would type after "ssh": user@host, or a Host from your SSH config. SmithAgents uses your SSH keys and agent. It never asks for a password and stores none. |
| SSH port | SSH | blank (SSH decides) | |
| Folder on that machine | SSH | `~/.smithagents` | SmithAgents keeps the daemon, its database and agent worktrees here. |
| Connection: "HTTPS, with an SSH port-forward when the port cannot be reached" | SSH | selected | The daemon listens on this port of that machine. It answers nothing without this Workspace's token. |
| HTTPS port | that choice | 7443 | |
| Connection: "Always an SSH port-forward" | SSH | | The daemon opens no network port. It depends on the SSH connection staying up. |
| Advanced: Listen address | SSH, HTTPS | `0.0.0.0` | |
| Advanced: Address this computer connects to | SSH, HTTPS | blank, placeholder "the SSH host" | |
| First repository: source control (folder mode's three choices) and path | all | no source control, blank path | You can add repositories later in Settings. |

Buttons: "Create Workspace" and "Cancel". What a field refuses: "Enter a
name", "Enter an SSH destination", "An SSH destination is user@host or a
host name, without spaces.", "Enter a port from 1 to 65535", "Enter an
absolute path, or one that starts with ~/".

"Create Workspace" makes the Workspace's folder on this computer, then saves
the entry. When either fails nothing is left of it (no entry, and no folder
that the create made) and the form says why. A local Workspace then opens.
An SSH Workspace, once saved, runs the steps of "Install, upgrade, restart"
in the page, so a step that fails can be retried from the row, then opens. A first
repository is added once the shell is connected; if the daemon refuses it,
the Workspace stays, Settings shows "Source repositories", and the status
bar has the daemon's sentence.

**Removing.** "Remove build box from this app?" with "The daemon and
everything in ~/.smithagents on dev@build.example stay as they are.", or for
a local one "Its folder, /path/to/folder, stays on disk with its intents and
chats. Work it has queued keeps running until it is done." Buttons "Remove"
and "Cancel"; Cancel is the default.

### The daemon: three flags and a second listener

`smithagentsd` gains [my call on names and values]:

| Flag | Effect |
|---|---|
| `--version` | prints `smithagentsd <version> protocol <n>` and exits 0 |
| `--no-idle-exit` | the daemon never exits for being idle |
| `--listen <ip>:<port>` | also serves the same API over HTTPS on that address |

- The loopback listener stays as it is: plain HTTP on `127.0.0.1`, a random
  port. The port-forward and anything on the remote machine itself use it.
- `--listen` adds a TLS listener: TLS 1.3 only, ALPN `http/1.1`, the same
  router, the same token check. A handshake gets 10 seconds; at most 128
  TLS connections are open at once and further ones are closed. When the
  address cannot be bound the daemon exits with the new code 4 and
  `smithagentsd: could not listen on <ip>:<port>: <reason>`; when the address
  is in use, the reason starts with `address in use: ` before the system's
  sentence, a word of the daemon's own that the app reads to say "port in
  use" (any other exit 4 is "did not start") [ruled at Task 2's review, done
  in Task 5].
- Anyone who can reach that port can open a connection, so one without the
  token is kept short [ruled at Task 2's review]:
  - each request head (its request line and headers) must arrive within
    10 seconds: the first after the handshake, and each later one on a
    connection kept alive. The events WebSocket, once open, is not cut by
    it;
  - every request that does not carry the valid token is answered with
    `Connection: close`, whatever the answer, and its connection is closed:
    it is decided from the request, by the same check the routes use. A
    request with the token keeps its connection;
  - the same CORS as the loopback port [ruled at Task 3's review,
    reversing Task 2's]: the app's pages are browsers behind the relay, and
    a browser's preflight carries no token, so it is answered as on
    loopback and then its connection is closed, as every request without
    the token is; the page's real request comes on a new connection. The
    loopback port keeps its CORS and its answers exactly;
  - one peer holds at most 32 of the 128 connections, counted by its IPv4
    address or by its IPv6 /64 (an IPv4 address written as IPv6 counts as
    the IPv4 address), so it takes four of them to fill the listener; when
    either limit refuses a connection the daemon logs one warning, naming
    no peer, at most once a minute;
  - HTTP/1.1 only: no HTTP/2 is spoken on that port;
  - a connection's read buffer holds at most 64 KiB (hyper's default is
    about 400 KB): a request head longer than that is refused with 431 and
    its connection closed; a body streams through it;
  - no session tickets and no resumption: every connection is a full
    handshake, so a client checks the certificate's fingerprint each time,
    and no stranger's session is kept.
  Without these a peer without the token could finish 128 handshakes and
  then hold every connection for as long as it liked. With them a
  connection without the token lives at most its handshake and one request
  head, 20 seconds. Four IPv4 addresses, or four IPv6 /64 networks, can
  still fill the 128 connections by reconnecting all the time, and one
  IPv6 customer's /56 holds 256 /64s. What survives that is what is
  already open: requests in flight and the events socket (a pooled
  connection left idle is closed at 10 seconds anyway). The later tasks
  must make two things true: a TLS connection closed at accept counts as
  "HTTPS cannot be reached" when the path is chosen at connect, so the
  link takes the SSH port-forward; and a link already on HTTPS whose new
  connections are refused falls back to the SSH port-forward at its next
  reconnect. The cost: an honest but very slow client is cut when a
  request head takes more than 10 seconds.
- On both listeners, the daemon pings each events socket every 20 seconds
  and closes one from which no frame of any kind (a pong, a ping, a
  message) has come for 45 seconds [ruled at Task 2's review]: a client
  that vanished without closing (a laptop asleep, a changed network) then
  stops holding the idle exit, its address's share and, on the HTTPS
  port, a slot. The app's client reads its events stream all the time, and
  so answers the pings.
- **The certificate** is made at every start and kept in memory only: an
  ECDSA P-256 key and a self-signed certificate. Nothing is written to disk,
  so "the daemon persists no credential" holds without an exception. Its
  **fingerprint** is `sha256:` and the 64 lowercase hex digits of the
  SHA-256 of the certificate's DER bytes. [my call]
- The lockfile gains `tls` when `--listen` was given, with the port really
  bound:

```json
{"pid":4123,"port":41873,"token":"<64 hex digits>","version":"0.1.0",
 "tls":{"port":7443,"fingerprint":"sha256:<64 hex digits>"}}
```

- `GET /v1/health` (200, unchanged otherwise) gains `host`, so a client
  knows what machine it is talking to:

```json
{ "host": { "os": "linux", "arch": "x86_64", "user_home": "/path/to/home" } }
```

  `os` and `arch` are Rust's names (`macos`, `linux`; `x86_64`, `aarch64`);
  `user_home` is `null` when unknown. An older client ignores the field.
- No new route and no new error code.

### Talking to a remote daemon: the relay

```
 this computer                                     the remote machine
 ┌──────────────────────────────┐                 ┌───────────────────────────┐
 │ panes ──┐                    │  TLS 1.3,       │ smithagentsd              │
 │         ├▶ 127.0.0.1:R relay ══ pinned ═══════▶│  0.0.0.0:7443   HTTPS     │
 │ chat ───┘   (plain HTTP)  │  │                 │  127.0.0.1:P    HTTP      │
 │ pages                     └──┼▶ ssh -L ═══════▶│        (fallback)         │
 │ ssh: check, copy, start ─────┼────────────────▶│ sh, tar, run/daemon.json  │
 └──────────────────────────────┘                 └───────────────────────────┘
```

For a remote Workspace the link opens a relay on `127.0.0.1`, on a random
port, for as long as that Workspace is open. Each connection it accepts is
carried to the daemon one of two ways:

- **HTTPS**: a TCP connection to the machine's HTTPS port (5 s to connect),
  then a TLS handshake (10 s) in which the certificate's SHA-256 must equal
  the fingerprint and the handshake's signature must verify against that
  certificate. Names, dates and the system's root certificates play no part.
  Bytes are copied only after that. A certificate that does not match closes
  the connection before one byte of the request is sent.
- **Port-forward**: a plain connection to the local end of `ssh -N -L
  <socket>:127.0.0.1:<P>`, which the link runs and owns. The local end is a
  Unix-domain socket in a fresh folder that only this user can enter, so no
  other program on this computer can stand in for it and receive the token
  (a loopback port could be taken while `ssh` signs in). The forward never
  uses the owner's shared SSH connection (`ControlMaster=no`,
  `ControlPath=none`): a shared master would keep the forward after the
  link let it go. It therefore signs in on a connection of its own. The SSH
  paths are Unix only.

The native client and the chat pages therefore reach a remote daemon exactly
as they reach a local one: `http://127.0.0.1:<R>` and the token in the
`Authorization` header. `Client`, `page_boot`, the page's
Content-Security-Policy and the tabs' "re-open when the port or token
changes" stay as they are. On the network there is only HTTPS (and
WebSockets inside it) to the daemon, or SSH. [my call; see "Approaches"]

The relay keeps its port across reconnects, so an open chat page keeps its
address while the link is away.

### SSH: what runs, and how

The app runs the system's `ssh` program, at a path it is given (`ssh` by
default), with the owner's own configuration, keys, agent and known hosts.
[my call]

- Every call: `ssh -T -o BatchMode=yes -o ConnectTimeout=10
  -o ServerAliveInterval=15 -o ServerAliveCountMax=3 [-p <port>] --
  <destination> <command>`. `BatchMode` means `ssh` never asks anything: a
  key that needs a passphrase must be in the agent. Host-key checking is
  left as the owner configured it; the app never weakens it. A command (the
  check, the start) adds `-o ClearAllForwardings=yes`, so the owner's
  `LocalForward`, `RemoteForward` and `DynamicForward` are not set up for
  it; the port-forward does not (it would clear its own `-L`), so those
  apply to its connection. [as built, B1 plan 2's wave]
- A remote command is `sh -c '<script>' <arguments>`. The scripts are
  constants in the client crate, written for POSIX `sh`, one line each. One
  function quotes every argument and refuses a value with a single quote, a
  backslash, a `!` or a line break: without them, POSIX shells, `csh`,
  `tcsh` and `fish` (the owner's login shell reads the command line first;
  `csh` and `tcsh` read `!` as a history event even inside single quotes)
  read the same words. The scripts hold none of these either. No secret is ever an argument: the token only travels from the
  remote to the app, on standard output, and that output is never logged.
- The operations, each one `ssh` call:

| Operation | What it does on the remote | Limit |
|---|---|---|
| check | reports the machine, the installed daemon, Claude Code, and the lockfile of a running daemon | 20 s |
| start | starts the daemon in the background and waits up to 10 s for its lockfile | 20 s |
| stop | SIGTERM to the daemon, waits 15 s, then SIGKILL | 25 s |
| copy | unpacks a tar stream from standard input into `<home>/bin.new` and runs its `--version` | none; fails after 60 s without progress |
| activate | stops a running daemon, moves `bin.new` to `bin`, starts the daemon | 45 s |
| log | the last 200 lines of `run/daemon.log` | 20 s |
| forward | `-N -o ExitOnForwardFailure=yes -o StreamLocalBindMask=0177 -o ControlMaster=no -o ControlPath=none -L <socket>:127.0.0.1:<port>`, held open | lives with the link |

- **check** prints one `key=value` per line; lines before
  `smithagents_check=1` are ignored, so a login script that prints
  something does no harm:

```
smithagents_check=1
os=Linux
arch=x86_64
user_home=/path/to/home
home=/path/to/home/.smithagents
tar=1
claude=/path/to/claude
claude_version=<first line of `claude --version`>
daemon=smithagentsd 0.1.0 protocol 2
running=1
lock=<the lockfile's one line of JSON>
```

  `daemon` is empty when `<home>/bin/smithagentsd` is missing and `unusable`
  when it is there but `--version` fails. `running` is 1 only when the
  lockfile's pid is alive and that process is named `smithagentsd`, so a
  reused pid is never taken for the daemon, nor signalled. `lock` comes only
  with `running=1`.
- **start** runs `<home>/bin/smithagentsd --home <home> --no-idle-exit`,
  with `--listen <https_listen>:<https_port>` unless the Workspace always
  uses the port-forward. Output goes to `run/daemon.log` (moved to
  `daemon.log.1` first when over 10 MB), input comes from `/dev/null`, and
  the process is put in the background so it outlives the SSH session (it
  gets no SIGHUP because `ssh -T` gives the session no terminal; `nohup`
  does not protect it, the daemon handling SIGHUP itself). A daemon of the
  home that already runs is answered at once, and nothing is started. It
  gets the `PATH` of the owner's login shell (`$SHELL -lc`), which is the
  `PATH` the check used to look for `claude`. It prints `started=1` and
  `lock=…`, or `started=0`, the exit code of what ended (the daemon, or the
  command that could not make `run/`) and the log's last 20 lines; no exit
  code means a daemon still starting after 10 s. Starting is always safe: a second daemon for a home exits
  with code 3, and the script then reads the first one's lockfile.

### Connecting, every time

What is kept, and what is read:

| What | Where | For how long |
|---|---|---|
| name, destination, SSH port, folder, connection choice, HTTPS port and addresses | `app-workspaces.json` on this computer | until the Workspace is removed |
| pid, loopback port, token, HTTPS port, fingerprint | the daemon's lockfile on the remote, read over SSH at each connect | in the link's memory, until that connection ends |
| SSH keys, agent, known hosts | the owner's SSH setup | never read by the app |

The sequence the link runs for an SSH runtime:

1. **Again, if possible.** If this link was connected before over HTTPS,
   ask `/v1/health` through the relay as it stands (5 s). The same pid
   answering means the daemon is still there (the certificate proves it):
   go to step 6 with no SSH. Over a port-forward nothing proves who answers
   the remote's port: when the daemon is gone, any process on that machine
   can take its port and answer as it did. So the link checks first (one
   SSH call), carrying nothing meanwhile, and keeps the forward only when
   the lockfile names the same pid at the same port; else it goes on from
   step 4 with that lockfile.
2. **Check** over SSH.
3. **Decide** from the check:
   - no daemon, or `unusable`: stop with "not installed" (the link does not
     install);
   - another version or protocol: stop with "older" or "newer" (see
     "Another protocol number");
   - the right daemon, not running: **start** it;
   - running: use its lockfile.
4. **Find the address** for HTTPS: `https_address` when set, else the
   `hostname` that `ssh -G <destination>` prints (it resolves the owner's
   Host aliases and makes no connection). When that output names a
   `proxyjump` or `proxycommand`, the machine is behind another one: skip
   HTTPS.
5. **Open the path.** With `auto` and a `tls` entry in the lockfile, make one
   pinned connection to `<address>:<tls.port>`. If it succeeds, the relay
   uses HTTPS. If the port cannot be reached, or the certificate does not
   match, start the port-forward and point the relay at it. With
   `port_forward`, or no `tls` in the lockfile, go straight to the
   port-forward. The port is the one the running daemon reports, so a
   changed setting takes effect when the daemon next starts.
6. **Health** through the relay: the pid must be the lockfile's, and the
   version and protocol this app's. On HTTPS, a failure tries the
   port-forward. When that fails too with an answer or a closed connection
   (a daemon that restarted after the check has a new token and new ports),
   the lockfile is read again once, from step 2. Then the snapshot and the
   event subscription, as today.

**When the fingerprint changes.** It changes with every start of the
daemon, like the token, and that is the normal case: step 1 fails, and step
2 reads both again. The client never asks the owner to accept a
fingerprint, because it never has an old one to compare with: the only
fingerprint it trusts is the one it just read over SSH. If the certificate
at the HTTPS port still differs from that one, something else is answering
there. The token is not sent to it; the session uses the port-forward, and
the card says so.

Each SSH operation is its own SSH connection, about a second each: a
connect costs one (check) or two (check and start), plus the forward when
it is used. A reconnect costs none over HTTPS, and one (the check) on a
forward that is kept.

### Where the daemon comes from

The honest position: this project has no release pipeline, and this
computer has no cross-compiler, so the app cannot produce a Linux daemon. It
does not try. **The install copies a bundle that already exists; it never
builds and never downloads.** [my call]

The bundle for a machine of `<os>-<arch>` (`linux-x86_64`, `linux-aarch64`,
`macos-aarch64`, `macos-x86_64`, from the check's `uname` answers) is the
first of:

1. **Already there.** `<home>/bin/smithagentsd --version` on the remote
   prints this app's version and protocol: nothing is copied. This is also
   how an owner who built the daemon on that machine uses it.
2. **The app's own**, when the remote is the same `<os>-<arch>` as the app:
   the folder of the daemon the app starts locally, with `plugins/` beside
   it. A Mac on the local network needs nothing else.
3. **`<app home>/daemons/<os>-<arch>/`** on this computer
   (`SMITHAGENTS_DAEMONS_DIR` replaces `<app home>/daemons`). The owner
   puts a daemon there today; a release pipeline, when there is one, fills
   the same shape inside the app bundle, searched before this folder.

With none of them the install stops: "There is no SmithAgents daemon for
Linux x86_64 on this computer. Put smithagentsd for that kind of machine in
/path/to/daemons/linux-x86_64, then try again."

What the owner must supply for a Linux machine, until releases exist: a
`smithagentsd` built for it. Two ways, both written up in
`docs/remote-runtimes.md` by the plan: build on a Linux machine (the remote
itself will do, if it has Rust, a C compiler and a few gigabytes of memory)
with `cargo build --release -p smithagents-server` and `cargo plugins pack
--release`, then leave the result in `<home>/bin/` there or copy it into
the folder above; or cross-compile on this computer with a tool the owner
installs. The app installs neither.

The copy: the app writes a tar stream itself (`smithagentsd` 0700, files
under `plugins/` 0600, folders 0700; a link or special file in the bundle is
refused) into `ssh`, with compression on; the remote unpacks it with `tar`
into `<home>/bin.new` and runs `bin.new/smithagentsd --version`. The answer
must be exactly this app's version and protocol. A bundle built for another
machine, or from other code, is removed there and reported, so a stale
folder cannot be installed.

Needed on the remote: an SSH server, `sh` with the usual POSIX commands, and
`tar`. The check reports a missing `tar`. `/bin/sh` may be bash, dash,
ksh93, zsh or busybox's (Alpine), and the login shell any of those, `fish`,
`csh` or `tcsh`. A running daemon is known by its name: the line of
`/proc/<pid>/comm` where that can be read (Linux, busybox's whose `ps` has
no `-p`), else `ps -p <pid> -o comm=` (macOS). Where `/bin/sh` is zsh, the
start cannot watch the daemon it launched (its `jobs -p` prints a job line,
not a pid): a daemon that ends at once is then "still starting" for its
10 s, not "did not start" with its exit code.

### Install, upgrade, restart

Run from the start page, shown as steps, each pending, running, done or
failed with its sentence and "Try again":

| Step | Says when done |
|---|---|
| Connect over SSH | |
| Check the machine | `Linux x86_64 · <claude_version>` |
| Copy the daemon | `48 MB`, or "Already installed"; while running "31 of 48 MB" |
| Start the daemon | |
| Connect | "HTTPS, port 7443", or "SSH port-forward: port 7443 cannot be reached from this computer" |
| Add the repository (only when one was given) | |

- **Install** is these steps on a machine without a usable daemon.
- **Upgrade** is the same on a machine with an older one. The new daemon is
  copied and checked before the old one is stopped, so a failed copy
  changes nothing. It asks first: "Upgrade the daemon on build box?" with
  "The daemon there stops while it is replaced. Agents working on build box
  are cut off mid-turn and show as dead until they get their next message."
  Buttons "Upgrade" and "Cancel"; Cancel is the default. There is no
  automatic way back: the new daemon may have migrated the database. A
  daemon that then fails to start is reported with its log.
- **Restart daemon** stops and starts; it asks the same way ("Restart the
  daemon on build box?").
- **Reinstall daemon** copies again even when the version matches.
- **Show daemon log** shows the last 200 lines in the page.
- The link itself only ever **starts** a stopped daemon. It never installs,
  upgrades, stops or kills one.

Recovery, then, by what is wrong:

| What is wrong | What happens |
|---|---|
| The daemon is not running (it crashed, or the machine restarted) | the next connect starts it; nothing is asked |
| The daemon runs but does not answer | the banner says so; the row offers "Restart daemon…" and "Show daemon log" |
| The daemon does not start | the step fails with its exit and the log's last lines |
| The executable is gone or cannot run | "Install…" or "Reinstall daemon…" |
| The HTTPS port cannot be reached | the port-forward, automatically |

### Claude Code on the remote machine

The daemon runs `claude` there, as that machine's user. The check looks for
it with the login shell's `PATH` and runs `claude --version`, which costs
nothing. That is all it checks. [my call]

- Found: the step shows its version line.
- Not found: a warning, and the install goes on. "Claude Code is not
  installed on build box, so agents cannot run there yet. Install it on
  that machine and sign in there. SmithAgents never signs in for you."
- After a first install, once: "SmithAgents does not check that Claude Code
  is signed in. To sign in: ssh dev@build.example, then run claude."

SmithAgents never signs in, never copies a credential to the machine, and
never reads Claude Code's own files there. A turn on a machine where it is
not signed in fails with the CLI's own message in the chat, as on this
computer.

### Repositories on a remote Workspace

Settings, "Source repositories", is the same section talking to the same
routes. Two things follow the runtime: [my call]

- The path is a path on the daemon's machine. `~` expands to the `user_home`
  of the health answer, on every Workspace. For an SSH runtime the label is
  "Repository path on build box" and "Browse…" is not shown: the native
  picker shows this computer's folders.
- A URL still answers "Cloning from a URL is not supported yet." Clone
  arrives with A3.

A Workspace has one or more repositories and one of them is its META
repository. [decided] Nothing about META changes here.

### When the connection drops

| | What happens |
|---|---|
| The daemon | keeps working: turns run, the queue advances, messages are stored. It never learns the app is gone except by its client count. |
| The link | the event stream ends; it reports "Reconnecting" and runs "Connecting, every time" with a delay that doubles from 0.5 s to 30 s (after a refused key or an unknown host key, from 30 s to 10 minutes) |
| The banner and the status bar | "Reconnecting to build box…", with the last failure on a second line, such as "SSH to dev@build.example failed: Connection timed out" |
| The panes | keep the last lists; the card's dot shows reconnecting; a command answers "Not connected to the daemon" |
| A chat page | shows its own lost-connection state and asks again at the same address |
| After it is back | a fresh snapshot and the events since it, as after any reconnect today; a turn that ended meanwhile shows as ended |
| If the daemon restarted meanwhile | the token is new, so the chat tabs re-open, as they do today for a new local daemon; a turn that was running then shows as dead |

A laptop that slept comes back the same way.

### Another protocol number

The check knows the remote daemon's version and protocol before anything is
sent to it. Equal version and protocol: connect. Otherwise the link stops
retrying on a timer, and the banner, as an error, says which way it is:

- **Older** (a lower protocol; or the same protocol and a lower version):
  "build box runs an older SmithAgents daemon (0.1.0, protocol 2; this app
  needs 0.1.0, protocol 3)." with the button "Upgrade…", which shows the
  start page on that confirmation.
- **Newer**: "build box runs a newer SmithAgents daemon (0.1.0, protocol 4;
  this app has 0.1.0, protocol 3). Update this app to open it." The app
  offers nothing else: installing its own daemon over a newer one would put
  an older program on a migrated database.

An upgrade is never automatic. [my call]

### Failures and their sentences

`build box` is the Workspace's name, `dev@build.example` its destination.

| When | Sentence | Then |
|---|---|---|
| `ssh` is not found | The ssh program was not found on this computer. | no retry |
| `ssh` is there but cannot be started (not executable, too many open files) | SSH to dev@build.example failed: ssh could not be started: `<the system's reason>` | retried by the link |
| `ssh` exits 255 | SSH to dev@build.example failed: `<the last line ssh printed>` | retried by the link |
| …and that line is a host-key failure | adds: Run "ssh dev@build.example" once in a terminal to accept that machine's host key. | retried, the wait doubling from 30 s to 10 minutes (as built, B1 plan 2's wave: a machine may ban a computer that keeps trying) |
| …or a permission failure | adds: SmithAgents uses your SSH keys and agent and never asks for a password. Check that "ssh dev@build.example" works in a terminal without asking anything. | retried, the wait doubling from 30 s to 10 minutes (as built, the same) |
| no answer within the limit | SSH to dev@build.example did not answer in time. | retried |
| no `smithagents_check=1` in the answer | dev@build.example answered, but SmithAgents could not run its check there. It needs a POSIX sh on that machine. | no retry |
| no daemon there | SmithAgents is not installed on build box. | "Install…" |
| the daemon there cannot run, or is too old to say its version | The SmithAgents daemon on build box cannot be used by this app. | "Install…" |
| no bundle | (see "Where the daemon comes from") | |
| no `tar` | tar is not installed on build box. SmithAgents needs it to copy the daemon. | |
| the copy fails | Copying the daemon to build box failed: `<last line>` | "Try again" |
| the copied daemon is the wrong one | The daemon in /path/to/daemons/linux-x86_64 is `<what it printed, or "not a program that machine can run">`; this app needs smithagentsd 0.1.0 protocol 3. | |
| the daemon does not start | The daemon did not start on build box. | log shown |
| …with exit code 4 | Port 7443 is already in use on build box. Choose another HTTPS port for this Workspace. | "Edit…" |
| the daemon does not stop | The daemon on build box did not stop. | |
| it runs but health fails on both paths, three times | The daemon on build box is not answering. | "Workspaces…" |
| the port-forward fails | The SSH port-forward to dev@build.example failed: `<last line>` | retried |

One known limit is not a failure the app can see: on a machine set to end a
user's processes when their last session closes, the daemon stops with the
SSH session. The next connect starts it again; work does not continue in
between. Making the daemon a service of the machine is the fix, and is a
non-goal here.

## Approaches considered

**The data path.**

| | Client and pages | Fits what is built | Cost |
|---|---|---|---|
| A. Everyone speaks HTTPS to the machine | `reqwest` and the WebSocket client gain TLS and a pin; every chat page calls `https://host:port` and the web engine must pin for it | no: pages are held to loopback by their policy, and whether an embedded Chromium lets a page's own requests through to a self-signed server is not something to bet on before the engine exists | two pin implementations, one of them in an engine we do not have |
| B. Everything through an SSH port-forward | unchanged | yes | the owner ruled it out on 2026-11-27; kept as the fallback |
| C. A loopback relay that makes the pinned TLS connection | unchanged | yes: the same address shape as a local daemon | one small forwarder; a loopback port on this computer that leads to the remote daemon, guarded by the token as the local daemon's port is |

**Chosen: C.** The network carries HTTPS and WebSockets, as decided; one
piece of code holds the pin; nothing above the client crate knows the
daemon is remote.

**The certificate and what to trust.**

| | Stored | When it changes |
|---|---|---|
| A. A key the daemon keeps; the client remembers the fingerprint from first use | a key on the remote, a fingerprint on this computer | a prompt to trust the new one, which trains people to click through |
| B. A certificate from a public authority | a key and a certificate on the remote | needs a domain name and renewals |
| C. A key and certificate made at each start, in memory; the fingerprint read over SSH with the token | nothing | every start, silently |

**Chosen: C.** The client already reads the token over SSH at each connect;
the fingerprint rides with it. SSH stays the one root of trust.

**Getting the daemon there.**

| | Needs | Without it |
|---|---|---|
| A. Build on the remote | Rust, a C compiler and memory on the remote; the source there | minutes of build, and fails on a small VPS |
| B. Cross-compile here | a cross-compiler the owner installs | nothing to copy |
| C. Download a release | a release pipeline, and the network on one side | there is none |
| D. Copy a bundle that exists | a bundle for that kind of machine | the install says which folder to fill |

**Chosen: D**, because it is the step every other way ends in. A and B are
how the owner makes a bundle today; C fills the same folder later.

**SSH.** A library inside the app would need its own handling of keys,
agents, configuration and known hosts, and would be a second SSH identity
to keep correct. The system's `ssh` already is the owner's SSH, and a fake
one is a program on a path.

**Switching.** Resetting every pane in place needs each view to forget the
right things, now and in every later part. Several live shells is what "two
Workspaces at once" needs, which is not asked for. Rebuilding the one shell
is the smallest thing that cannot leak one Workspace into another.

## How it is tested

No test runs a real `ssh`, reaches a real machine, or leaves loopback.

- **`fake-ssh`**, a small test-only program (a new Cargo workspace member,
  `tools/fake-ssh`; the tests build it the way they build `smithagentsd`).
  It is passed in as the `ssh` path, as `--git-bin` is for git. It records
  each call's arguments in `$FAKE_SSH_DIR/calls.log`, answers `-G` from a
  file, runs a remote command with the local `sh`, forwards a port for
  `-N -L`, and fails on request (an exit code and a last line). The "remote
  machine" is a temporary folder.
- **The real daemon over loopback TLS.** `smithagentsd --listen
  127.0.0.1:0` with `fake-claude`, in the client crate's tests: check,
  copy from a bundle folder, start, connect through the relay, create an
  agent, send a message.
- **The seams**, each replaceable: the `ssh` program path; the bundle roots
  (a list of folders); the relay's upstream; the remote operations behind
  one trait, which the start page and the link take, so the app's headless
  tests use a scripted fake; the list's store on a temporary app home.
- **Pure parts with unit tests**: the check's parser, the argument quoting,
  the fingerprint type, the version comparison, the tar writer, the start
  page's view model, the banner's sentences.

Worth a test, because easy to miss:

- The token appears in no call recorded by `fake-ssh`, in no log line, and
  nowhere in `app-workspaces.json`.
- A relay given the wrong fingerprint forwards no byte; the daemon's request
  count stays at zero.
- A daemon restarted behind an open link: the link reads the new token and
  fingerprint over SSH and reconnects; the chat tabs re-open.
- The HTTPS port closed: the link uses the port-forward and says why. The
  port answered by another TLS server: the same, and the token never
  reaches that server.
- A destination that starts with `-` (or whose host does), and a home with
  a single quote, a backslash or a `!`, are refused in the form and again in
  the client crate.
- A check answer with lines of noise before the marker parses; one without
  the marker is "could not run its check".
- A lockfile whose pid is alive but belongs to another program reads as not
  running, and stop signals nothing.
- A bundle for another kind of machine, or of another protocol, is removed
  from the remote and reported; the running daemon was not touched.
- Upgrade with a copy that fails halfway: the old daemon still runs.
- A newer daemon on the remote: no install is offered and nothing is copied.
- Switching Workspaces: no tab id is reused, the first Workspace's tabs are
  closed on the engine, and the engine is shut down exactly once at quit.
- `app-workspaces.json` that is corrupt, lacks `local`, or has an unknown kind.
- `smithagentsd --listen` on a busy port exits 4; without `--listen` the
  lockfile has no `tls` and an older client still reads it.
- `--no-idle-exit`: the daemon is still there after the idle timeout with
  no client.

## Compatibility

- **`PROTOCOL` does not change** (it is `main`'s: 4 when this was written,
  5 when the remote daemon merged). The lockfile's `tls` and
  health's `host` are fields an older peer ignores or defaults. No route
  changes.
- **No database migration.** A Workspace's name and how to reach it are the
  app's; nothing about them is stored by the daemon.
- An existing home is the Workspace `local` with nothing to move. Without
  `app-workspaces.json` the app lists only `local`.
- A daemon from before this part, on this computer, works with the new app:
  `host` is absent and `~` falls back to this computer's home, which is
  right for a local daemon. On a remote it has no `--version`, so it reads
  as "cannot be used by this app" and is replaced by an install.
- An app from before this part ignores `app-workspaces.json` and the folders
  under `app-workspaces/`.
- The banner's sentences change from "the local daemon" to the Workspace's
  name; `LinkConfig` and `smithagents_app::run` change shape, with
  `host-desktop` updated in the same task.
- New dependencies, all on versions in the lockfile already unless marked:
  `rustls` and `tokio-rustls` (with the `ring` provider, named explicitly)
  in the client and server crates; `rcgen` (new) in the server; `tar` (new)
  in the client; a SHA-256 from a crate already in the lockfile.

## Suggested split into plans

Three plans, in this order. Each leaves working software.

1. **Several Workspaces** (the app, local runtimes only). The list and its
   store; `AppRoot`, the engine lifted above the shell, the tab adapter;
   per-Workspace app files; the Workspace card and its menu; the start page
   with the list, Open, New (this computer), Edit, Remove; the banner by
   Workspace name. After it: several local Workspaces, each with its own
   daemon, switchable.
2. **A remote daemon** (daemon, client, link, then the app). The three
   flags, the TLS listener, the lockfile's `tls`, health's `host`; the
   fingerprint and the relay; the `ssh` runner and `fake-ssh`; check and
   start; the connect sequence with the port-forward; the link for an SSH
   runtime and its failures; the SSH fields of the form; the card's path
   line; repositories on a remote. After it: a remote Workspace works end
   to end on a machine where the daemon was put by hand; a machine without
   one says "SmithAgents is not installed on build box."
3. **Install, upgrade and recovery over SSH.** Bundles and the tar stream;
   copy and activate; stop, restart, log; the Claude Code check; the steps
   in the start page; "Install…" and "Upgrade…" from the banner; the newer
   daemon case; the first repository of the form;
   `docs/remote-runtimes.md`.

## Left to the builder

- The text of the remote scripts, within the contract here: POSIX `sh`,
  arguments quoted by one function, the outputs as written.
- How the TLS listener is put under the router (a listener type for
  `axum::serve`, or an accept loop), within the limits given; the calls of
  `rustls` and `rcgen` at their pinned versions.
- The relay's internals, and how the link learns which path is in use.
- The tab adapter, and how the engine's views are hidden under the start
  page (bounds of size zero are within the host contract today).
- The layout of the start page, the form and the card, and the wording of
  sentences not quoted here, in the app's voice.
- Where `host` is kept in the model and how the repository pane reads it.
- Whether check and start share one SSH connection, and whether SSH
  connections are shared at all; only if every platform's `ssh` allows it.
- How versions are compared, kept in one function.
- The files and names of the tests.

## Calls made for the owner (to verify)

1. One Workspace is open at a time; switching rebuilds the shell. The others
   show no live status.
2. `local` is built in, is today's home, cannot be removed, and opens at a
   first launch. Other local Workspaces live in
   `<app home>/app-workspaces/<id>/`.
3. A Workspace's name and how to reach it are kept by the app, in
   `app-workspaces.json`, not by the daemon. No migration, no protocol change.
4. The data path is a loopback relay in the app that makes the pinned TLS
   connection, so the client and the chat pages are unchanged.
5. The certificate is made at each start and never written; the fingerprint
   is read over SSH with the token at each connect. The owner is never asked
   to trust a certificate.
6. The daemon keeps its plain loopback port and adds an HTTPS listener,
   `0.0.0.0:7443` by default, both per Workspace and changeable. "Always an
   SSH port-forward" opens no port.
7. A certificate that does not match is treated as "something else is on
   that port": the token is not sent, and the port-forward is used.
8. The app runs the system `ssh` in batch mode with the owner's own setup,
   and never changes host-key checking.
9. The install copies a bundle and never builds or downloads. Until
   releases exist the owner supplies the daemon for Linux; a remote of the
   app's own kind needs nothing.
10. The remote needs `sh` and `tar` (see "Where the daemon comes from" for
    the shells). Windows is not supported.
11. A remote daemon never exits when idle. It is not a service: after the
    machine restarts, the next connect starts it.
12. The link starts a stopped daemon by itself, and never installs,
    upgrades, restarts or stops one. Those ask first.
13. An older remote daemon is upgraded only when the owner says so; a newer
    one is never replaced. There is no rollback.
14. The install checks that `claude` is there and runs, warns when it is
    not, and goes on. It does not check sign-in and never signs in.
15. A remote daemon gets the login shell's `PATH` and nothing else of the
    owner's environment.
16. The creation form asks for a first repository, and it may be left
    empty.
17. On a remote Workspace the path field has no "Browse…", and `~` is the
    remote user's home.
18. The start page is reached from the card and the app menu; it is not
    shown at launch.
19. Removing a Workspace removes it from the app only. Nothing on disk, here
    or there, is deleted.
20. The flags `--version`, `--no-idle-exit` and `--listen`, exit code 4, the
    port 7443, the limits (128 TLS connections, 10 s handshake, the SSH
    limits), and every sentence quoted above.
