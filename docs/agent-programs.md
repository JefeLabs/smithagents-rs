# Agent programs

An **agent program** is the command-line program that runs an agent's turns: Claude Code, agy or Codex. A **runtime** runs agents, and its daemon decides which program runs each of them, where that program is found, and whether it may run. This guide says how, for the part that is built. Each program is also an **agent provider**, a built-in plugin that declares it (see [agent providers](plugins.md#agent-providers)); the daemon's own code that runs one program is its **adapter**.

Contents: [what an agent's program is](#what-an-agents-program-is), [where a program is found](#where-a-program-is-found), [versions](#versions), [a program turned off](#a-program-turned-off), [model and effort](#model-and-effort), [each program's sign-in](#each-programs-sign-in), [the status of each program](#the-status-of-each-program), [git](#git), [the event](#the-event), [what is refused](#what-is-refused), [an intent's program](#an-intents-program), [when a program keeps refusing](#when-a-program-keeps-refusing), [under cargo](#under-cargo), [the client](#the-client), [going back](#going-back), [every sentence](#every-sentence), [Claude Code alone runs in a container](#claude-code-alone-runs-in-a-container), [not built yet](#not-built-yet).

## What an agent's program is

- **This build runs Claude Code.** agy and Codex are agent providers too, with their own plugins (`agy`, `codex`), flags and version checks, but this build has no adapter that runs either: a turn or a polish pass that would run one is refused with `This daemon cannot run agy yet.` (`This daemon cannot run Codex yet.`). No turn or pass starts either; only the plugins' own version check runs `agy --version` and `codex --version`, unless the guard denies the look-up (and no flag gives a file) or a flag names a file that cannot run (see [where a program is found](#where-a-program-is-found)). A flag that names a file that can run does not stop the check: that file runs it.
- **An agent keeps its program for its whole life.** Every agent made before this build is Claude Code's. A new agent may name its program (`program` on `POST /v1/agents`), and so may an intent ([an intent's program](#an-intents-program)); with none named, the agent is given the runtime's default program. A program this build cannot run is refused ([what is refused](#what-is-refused)), so every agent this build makes is Claude Code's.
- **The default program belongs to a runtime.** It is the `program` of that runtime's agent defaults (`GET` and `PUT /v1/settings/agent-defaults`, see [model and effort](#model-and-effort)), Claude Code until it is set. Each runtime's daemon keeps its own. The polish passes, a new agent that names no program and an intent that names none read it; nothing in the app sets it yet.
- **A program's state** is derived from its plugin and from a check of the plugin's command: the file the check found is the file a turn or a pass runs, whether it was found by the lookup or given by a flag. So what a plugin's status says of the command and what runs are the same thing.

## Where a program is found

**The lookup.** With no flag, a program's command (`claude`, `agy`, `codex`) is found by its bare name in a fixed list of absolute folders, never through a shell: each folder of the daemon's `PATH`, mise's shims folder, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`, in that order ([commands](plugins.md#commands) has the exact list). The first file that passes the trust rule is the program. Where Claude Code's own installers put it is found: `~/.local/bin/claude` (its native installer, a link to a file under `~/.local/share/claude/versions`), Homebrew's `/opt/homebrew/bin` and `/usr/local/bin`, and npm's global `bin` folder when it is on the daemon's `PATH`.

**The trust rule** keeps the daemon from running something another user could have put there. It passes over, silently:

- a relative entry of `PATH` (it would depend on the daemon's working directory);
- a folder that others can write, a folder that its group can write, a folder that a user other than root or the daemon's user owns, and a folder below any such folder on its way from `/` (a link on the way is followed, and its target's folders must pass too). Two cases of a group-writable folder are kept: the daemon's user, who is not root, owns it and its group is that user's private group (as for a file below); and, on macOS, root or the daemon's user owns it and its group is `admin` or `wheel`, whose members can already run anything as root, so that group's write changes nothing. Homebrew's folders (`/opt/homebrew/bin`, `/usr/local/bin`, its `Cellar` and `Caskroom`) and `/Applications` are `0775` in `admin`, and are kept;
- a file that is not a regular executable file (links are followed, and the target is what counts), that a user other than root or the daemon's user owns, that others can write, or that its group can write.

One case of a group-writable file is kept: the daemon's user owns it, that user is not root, others cannot write it, and its group is the user's own group, one whose id is the user's id (a private group, as a Linux gives: an npm that ran under a `umask` of `002` leaves its programs so). Only the ids are compared, never who is in the group. A group-writable file of root's (also for a daemon that runs as root), or in a group with another id, is refused: on macOS the group is `staff`, which every account of the Mac is in, so any of them could change the file, and an npm under a `umask` of `002` there is not found.

- **The rule holds for every command the daemon runs**, not for `claude` alone: `gh`, a secrets provider's command (which runs with secrets), `node` and a placed mise too.
- **The narrow case above is the daemon's.** The remote "Check the machine" runs its own script, which still refuses every group-writable file, so it can say a program is not found that the daemon there would run.
- **A folder its group can write is refused** as a file is, also when root or the daemon's user owns it, unless it is one of the two kept cases above: where the group is shared (macOS's `staff`), any member of it could replace what is in the folder.
- **A refusal has no sentence on screen.** The file is passed over and a later one in the lookup's order, if any, runs instead. With none, the program reads `not installed` although its file is there, and the sentence says nothing of the rule. The daemon's log has one line when a program was passed over because its folder's group can write it: `found in a group-writable directory; tighten permissions with chmod g-w`, with the program's name and the folder.
- **Not found at all:** a `claude` that is a shell alias or function, or that is only in the `PATH` a login shell builds. A daemon that the app starts has the app's environment, whose `PATH` may lack what a login shell adds. It finds `claude` in mise's shims folder, in `/opt/homebrew/bin`, in `/usr/local/bin` or in `~/.local/bin` whatever its `PATH` is, so put or link the program in one of them (with the modes above), or start the daemon with a flag.

**The flags.** `--claude-bin`, `--agy-bin` and `--codex-bin` give a program's command to the daemon instead of the lookup.

- A value that holds a `/` is a file, made absolute against the daemon's working directory when the daemon starts. That file is the program, with no lookup and no check of who owns it or who can write it, when it is a regular file (links followed) with an execute bit. Otherwise the program is `not installed`: the folders are never searched in its place.
- Any other value, but the command's own name, is a name that is looked up as the command is, trust rule included. A flag's default is the command's own name, which changes nothing.
- While a flag gives a command, an install of it is refused with `command_overridden`.
- A turn and a polish pass run the file the check found, a flag's or the lookup's.

**mise.** A version is read from `/` (as every check is), so a mise shim answers with mise's global version of the program, whatever a repository pins. A repository that pins another version can therefore be refused as too old although the version it pins would run there, or run although its own pin is too old. A mise shim that is run is told never to install (see [each program's sign-in](#each-programs-sign-in)).

**How this differs from before.** Before, `claude` was the first `claude` on the daemon's `PATH`, whatever it was, and a relative `--claude-bin` was resolved from each agent's folder. Now:

- It is found in more places: a daemon whose `PATH` lacks `claude`, one the app started without the login shell's `PATH`, finds one in the folders above.
- The trust rule can refuse a file that used to run: one in a folder others can write, or owned by another user, or writable by its group or by others, as above. `--claude-bin` still runs any file as given, so such a daemon can be started with it.
- A relative flag is made absolute at the daemon's start, and a bare name is looked up as a command is.
- A `claude` older than its minimum no longer runs (see [versions](#versions)). Nothing else that ran stops.
- The command lines, the output and the events of Claude Code are what they were.

## Versions

- **When the check runs:** for a program whose plugin may run, a check runs `<command> --version` on the file the lookup finds or a flag names. It does not run when the guard (`SMITHAGENTS_NO_PROGRAM_LOOKUP=1`) denies the look-up and no flag gives the program, and not for a flag whose file cannot run (the program reads `not installed`). A flag that names a file that can run does not stop it.
- **The minimum is its manifest's:** the `min_version` of the program's command, `2.1.331` for Claude Code (`0.151.0` for Codex, `1.5.18` for agy). The first version in the first line of `<command> --version` is compared with it. An older one does not run: a turn or a pass says `Claude Code 2.1.200 is older than 2.1.331, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.` (the versions are the found one's and the minimum). A `claude` older than 2.1.331 ran before this build and does not now.
- **A version that cannot be read** (no version in the first line, a check that takes more than 10 seconds, or one that prints more than 64 KiB) still runs, and the daemon logs once per run, at `warn`, `Claude Code did not say its version; SmithAgents runs it anyway.`, naming the program and its plugin and no path. A program's version line can change without notice, and that must never stop every agent.
- **An answer is used for 60 seconds.** A program that is usable is used on an answer less than 60 seconds old. One is refused as missing or too old only on an answer less than 10 seconds old, and else it is checked again first, so a program installed by hand runs at the next message once the refusal is 10 seconds old, with no Check again. The consequences:
  - a turn's start can wait for one `--version`, at most 10 seconds, whenever the last answer is 60 seconds old or more, and a `--version` that hangs costs one such start 10 seconds: the check that timed out is held as a version that cannot be read, which runs, so the next starts are not made to wait for 60 seconds;
  - a program removed inside the minute is still read as usable, so the turn fails when the daemon starts it: the agent's message is `Agent process failed: failed to spawn harness process: ` and the system's error, and a pass says `polish pass N could not start Claude Code; check that it is installed, then retry`.
- **Codex's check** is given `CODEX_HOME=/dev/null/codex`, a folder nothing can make, so that asking Codex its version writes nothing under the home. It is a setting of the check alone: a run of Codex is never given it, and neither the manifest nor the binding's `fixed_env` names it.

## A program turned off

Disabling a program's plugin (`POST /v1/plugins/claude-code/disable`, and `/enable` to turn it on again) turns the program off on that runtime: its turns and its polish passes are refused, and nothing runs. A turn says `Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` and a polish pass `polish pass N could not start: Claude Code is turned off on this runtime (its plugin, claude-code, is disabled).`

A plugin that is not disabled but whose commands may not run (one that failed to load or was stopped, or a daemon that is shutting down) reads `This daemon cannot run Claude Code yet.`; the plugin's own status says why. A program whose command is simply not found is a different case and reads `not installed`. Only a disabled plugin is said to be turned off. A turned-off agy or Codex says it is turned off, not that this daemon cannot run it.

A message to an agent whose program is turned off is refused before it is kept ([what is refused](#what-is-refused)). A turn that is refused after its message was accepted, because the program was turned off in the moment between the message's question and the turn's own, is kept in the agent's chat as `Agent process failed: ` and the sentence, and the agent ends the turn `dead`, as for any turn that fails.

## Model and effort

The model and the effort of each program are part of a runtime's agent defaults, in the `programs` member beside `program` (and beside the queue limit and the limits, which are not shown):

```json
{
  "program": "claude_code",
  "programs": {
    "claude_code": { "model": "example-model", "effort": "high" },
    "agy": { "model": null, "effort": null },
    "codex": { "model": null, "effort": null }
  }
}
```

- **Per program and per runtime**, and read at the start of each turn and each polish pass: a change reaches the next one and never changes one that is running.
- **None is the program's own.** A model left out is the provider's `default_model` when its manifest has one (agy's is `gemini-3.8-flash-medium`; Claude Code and Codex have none), else the program's own model, and no `--model` is given. An effort left out gives no `--effort`.
- **A model is a model name:** 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, and not starting with `-`. A `PUT` with a model that is not one, in any of the three programs, is refused with `400 invalid_model` (`A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.`), and nothing is stored.
- **A stored model that is not a model name is no model.** A model stored before the check existed, or a database edited by hand, can hold any text, and no such text reaches a command line: the harness leaves it out and logs, by its kind alone and never its value, `a model that is not a model name was left out of a turn's request` (`a polish pass's request`). The log line is a `warn` the first time that text is seen and a `debug` after, until the stored value changes. `GET /v1/settings/agent-defaults` reports such a model as absent, so the app's whole-record save writes it away instead of being refused with `400`. The provider's `default_model` then applies, as when the runtime names none. A model that a request itself carries and that is not a model name is no model either, and the provider's does not replace it. The harness that builds `--model` refuses one again (`a model that is not a model name was left out of claude's command line`).
- **`--effort`'s words** are `low`, `medium`, `high`, `xhigh` and `max`. Claude Code is given `--effort WORD` after its `--model`, in a turn and in a polish pass.
- **`SMITHAGENTS_POLISH_MODEL`**, set in the daemon's environment (blank means none), wins over the model of the defaults for Claude Code's polish passes, and for Claude Code only.
- **A `PUT` keeps what it leaves out.** It replaces `queue_limit` and `limits` whole (a body without `limits` turns every limit off). `program` and `programs` each replace what is stored only when the body has them: a body without them keeps what is stored, so an older app's save, which sends the queue limit and the limits alone, keeps the default program and each program's model and effort (decision 119). A body with `programs` replaces all three entries whole, and a program it leaves out goes back to its own. The read of what is stored and the write are one step, so two saves at once never lose one's settings. `"program": null` and `"programs": null` are refused with `400`: leave the member out to keep it.
- **A default program this build cannot run, `codex` or `agy`, is stored as given.** Every polish pass of that runtime then fails with `polish pass N could not start: This daemon cannot run Codex yet.` and a New agent that names no program and an intent's start that names none are refused too, with 409 `program_unavailable` and `This daemon cannot run Codex yet.`. Agents already made keep running Claude Code. A person reaches it through the API only.

## Each program's sign-in

An agent program's sign-in is the variables that pick its account or where its requests go, and the variable that names its own folder. Each agent provider's manifest declares them (`sign_in_variables`, `sign_in_folder`), and the daemon reads its rules from the manifests alone. In the code the rule is a `ProgramSignIn`, where the sign-in design says `SignInRule`; the app keeps its own copy of Claude Code's, which a test holds equal to the manifest's list. The rules are in [the agent's environment](plugins.md#the-agents-environment). Whether a program is signed in, the check that asks Claude Code, and which sign-in a program's agents use (the machine's own, a folder of the daemon's own, or what `[agent_env]` names) are in [sign-ins](sign-ins.md#the-assignment); that check says a sign-in is set, never that it works, and a sign-in the service refuses is caught at a turn by [the program hold](#when-a-program-keeps-refusing).

An agent's process is given, in this order, the later winning: the daemon's environment, minus the program's own sign-in variables when `[agent_env]` assigns it a sign-in or its choice is `own_folder`; each variable of `[agent_env]`, and with `own_folder` the program's own folder variable, which the daemon adds; the binding's `fixed_env`; and `MISE_NOT_FOUND_AUTO_INSTALL=false`. A container agent is given none of the daemon's own environment: only the variables `[agent_env]` names for its program, the binding's `fixed_env` and `MISE_NOT_FOUND_AUTO_INSTALL=false`, and never the folder variable, which names a path of the runtime's machine.

- **A variable of another program named in `[agent_env]` reaches that program's agents only.** So these eight, which were given to every agent from `[agent_env]` before, no longer reach Claude Code's agents: `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN`, `CODEX_HOME`, `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL` and `AGY_ADC_AUTH`. Such a variable is not resolved for another program's agent at all: its command or reference never runs for it, and one that cannot resolve refuses nothing there. One that the daemon's own environment holds still reaches every agent, since an agent may run another program as a tool.
- **The binding's `fixed_env` wins over `[agent_env]`.** Today only agy's binding has one (`AGY_CLI_DISABLE_AUTO_UPDATE=true`), and agy is not run by this build.
- **`MISE_NOT_FOUND_AUTO_INSTALL=false` is on every agent's process**, wins over everything, and is the same variable the plugin host gives every command it runs. A program that is a mise shim never starts an install of a pinned version that is missing: it fails, and the version has to be installed beforehand (an Install through the route, or mise itself).

## The status of each program

A runtime's daemon says what each program is and whether it runs there, in two routes (both need the daemon's token, as every route does; they are part of `PROTOCOL` 9):

- **`GET /v1/programs`** answers from the answers the daemon already holds. It runs nothing and waits for nothing, so it answers at once.
- **`POST /v1/programs/check`** (the client sends `{}`, which the daemon ignores) is "Check again". It checks every program whose plugin may run and that is looked up (agy and Codex too, as listing the plugins does), and git ([git](#git)), all at once. A program whose plugin already has a check running joins that check; else it starts one that takes no held answer. It answers after all of them, each at most 10 seconds, with the same body as the `GET`. A client that gives up does not end the checks: their answers are kept.

Both answer a `ProgramsStatus`: every program in the order Claude Code, agy, Codex, and `git`:

```json
{
  "programs": [
    { "program": "claude_code", "plugin_id": "claude-code", "name": "Claude Code", "command": "claude",
      "state": "ok", "path": "/path/to/claude", "version": "2.1.332", "minimum": "2.1.331",
      "installable": true, "install_url": "https://example.invalid/setup",
      "message": null, "checked_at": "2026-11-29T10:00:00Z", "hold": null,
      "modes": ["ask", "plan", "agent"] },
    { "program": "agy", "plugin_id": "agy", "name": "agy", "command": "agy",
      "state": "unsupported", "path": "/path/to/agy", "version": "1.5.18", "minimum": "1.5.18",
      "installable": true, "install_url": null,
      "message": "This daemon cannot run agy yet.", "checked_at": "2026-11-29T10:00:00Z",
      "hold": null, "modes": ["agent"] },
    { "program": "codex", "plugin_id": null, "name": "Codex", "command": null,
      "state": "unsupported", "path": null, "version": null, "minimum": null,
      "installable": false, "install_url": null,
      "message": "This daemon cannot run Codex yet.", "checked_at": null, "hold": null,
      "modes": ["agent"] }
  ],
  "git": { "state": "ok", "path": "/path/to/git", "version": "2.47.1", "message": null,
           "checked_at": "2026-11-29T10:00:00Z" }
}
```

- **`plugin_id` and `command`** are `null` for a program with no agent provider among the plugins the daemon honours (that program reads `unsupported`).
- **`path`** is a file on the runtime's machine: shown to the holder of the token, never logged. `version` and `minimum` are the version found and the command's `min_version`. `install_url` is the command's own, if it has one.
- **`message`** is the state's sentence ([every sentence](#every-sentence)); `ok` and `unchecked` have none.
- **`checked_at`** is when the last check of the program's plugin ended. It is `null` while the program is `unchecked`, and for a program the guard denies the look-up of (nothing was checked).
- **`hold`** is `null` while the program is not held on this runtime, and its hold while it is ([when a program keeps refusing](#when-a-program-keeps-refusing)). A reader that does not know the member ignores it, and a reading without it is not held.
- **`modes`** are the modes the program's turns can run in: the modes its agent provider's manifest names (`modes` in [agent providers](plugins.md#agent-providers)), in the order `ask`, `plan`, `agent`, whatever its state: all three for Claude Code, and `agent` alone for agy, Codex and a program with no agent provider. A reading without it, from an older daemon, lists none.

**The states, and when each is set.** One derivation gives them, and it is the one a message, New agent and an intent's start ask, so the status never says `ok` for a program they refuse. It reads these in order, and the first that applies is the state:

1. `unsupported`: the program has no agent provider, or its plugin cannot run its commands although it is not disabled (it failed to load or was stopped, or the daemon is shutting down).
2. `turned_off`: its plugin is disabled.
3. `unsupported`: this build has no adapter that runs it (agy and Codex). They read so before any check, and show a `path` and a `version` once a check has found them.
4. `missing`: the guard denies the look-up and no flag gives the program (`checked_at` is `null`); or a check found no file; or the file a flag gave cannot run.
5. `unchecked`: it is looked up and may run, and no check of its plugin has ended.
6. `too_old`: the file found says a version older than `minimum` (`version` is the found one).
7. `unknown_version`: the file runs but its first line holds no version, so it runs anyway; its `message` is `PROGRAM did not say its version; SmithAgents runs it anyway.`
8. `ok`: it runs and its version is known.

`signed_out` is set by one thing in this build, a program's hold whose reason is a sign-in's (`refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` or `gone`), and only while the hold stands (not while it probes) and only where the state would otherwise be `ok` or `unknown_version`. A program that is `missing`, `too_old`, `turned_off` or `unsupported` keeps that state: it cannot run at all, which is worse and more useful to say ([the status of a hold](#the-status-of-a-hold)).

- **`unchecked` until a check ends.** `GET` never starts a check, so a program looked up and not yet checked reads `unchecked`, Claude Code among them while the check at the start runs.
- **`installable`** is true when the command has a mise package the install route can use, no flag gives the command, and the look-up is not denied: so it is false under a flag and under the guard. The install route's own refusals are as they were.
- **The ages.** The status reads whatever answer is held, of any age. A message uses a program that is usable on an answer less than 60 seconds old, and refuses a program as missing or too old only on one less than 10 seconds old, else it checks first ([versions](#versions)).
- **The check at the start.** The daemon checks, in the background and once, each program this build can run (Claude Code). The start never waits for it, and git is not part of it. A message, a New agent or an intent's start that comes while it runs waits for it, joined, at most its 10 seconds: so on a machine where `claude --version` is slow, the first reply after a start begins that much later.
- **The app's connect.** The app reads this status at connect, beside the secrets and sign-ins overviews, and again at each `programs_updated`; Settings' Isolation group draws the container engine's part of it. Its connect also reads the plugin list, which joins the start's check of Claude Code while that check is still running, and runs agy's and Codex's `--version` itself, at once, at most 10 seconds each, as it did. Reading this status did not change the plugin list's read, which still waits for them.
- **503 `programs_unavailable`.** A router built with no program status (only a router a test builds by hand) answers both routes `503 programs_unavailable` with `the program status is not connected`. A daemon connects one before it serves.

## git

git's line of the status is `state` (`ok`, `missing` or `unchecked`), `path`, `version`, `message` and `checked_at`.

- **git is checked when a person asks**, by `POST /v1/programs/check`, and by nothing else: not by `GET`, and not at the daemon's start. Where git is not installed, running it can open the system's dialog offering to install it, and a daemon whose repositories are all plain folders needs none; a check a person asks for may open that dialog, a start may not. git reads `unchecked` until the first check.
- **It is found as the daemon runs it.** A `--git-bin` value that holds a `/` is that file, made absolute against the daemon's working directory; any other value (`git`, by default) is looked up as the first file with an execute bit of that name in an absolute folder of the daemon's `PATH` (a relative entry is skipped). The file is run as every check runs a program: `<file> --version` from `/`, mise never allowed to install, at most 10 seconds. The daemon's own runs of git are unchanged.
- **`missing`** when no file is found, or its `--version` fails or prints nothing. Its `path` and `version` are `null`, and its `message` is `git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.`
- **`ok`** when `--version` printed a line. Its `version` is the first version in that line, and `null` when the line holds none: git is `ok` with no version.
- **git refuses nothing.** A message, New agent and an intent's start never ask it; the status only tells a person that agents on this runtime cannot work on a repository that has source control.

## The event

`programs_updated` (`{"type":"programs_updated","data":{}}`) carries nothing: a client that hears it reads `GET /v1/programs`.

- **It is published when the status changes**: a program's or git's `state`, `version`, `path`, `installable` or `message`. `checked_at` is set aside, so a check that finds what was found before publishes nothing.
- **Whoever's check found the change.** `POST /v1/programs/check`; the check at the start; a message's own check, so a program installed by hand and found when a message asks (once its refusal is 10 seconds old) is announced; a turn that was started on a file that is not there (the answer is forgotten, the program is checked again in the background, and the turn fails at once as before); a read of `GET /v1/programs` that finds a change in the answers held; and a program's plugin turned on or off, installed or given settings. Listing the plugins runs a check that publishes nothing of its own: the change is published by the next of those.
- **At a daemon's start.** The status the start compares with is derived before the start's check begins. A daemon given a flag publishes one event at its start (its program's line goes from `unchecked` to what the check found), and one under the guard with no flag checks nothing and publishes nothing.
- **Who listens.** The queue's scheduler runs a pass on it ([what is refused](#what-is-refused)). The app reads the status again on it.

## What is refused

A program that is not usable (`turned_off`, `unsupported`, `missing` or `too_old`) is refused where a person would otherwise start work under it. Every refusal is **409 `program_unavailable`**, its body `{"error": "program_unavailable", "message": SENTENCE}`, and **before anything is kept or made**.

- **A message or chat** (`POST /v1/agents/{id}/messages`, `POST /v1/agents/{id}/chat`) asks the agent's own program once the agent is claimed, and the sentence is the message's ([every sentence](#every-sentence)). Nothing is kept: no message, no turn, and the agent's state is left as it was (an agent that was `dead` is still `dead`). A refusal can take up to 10 seconds (a stale refusal is checked first), and the agent is claimed meanwhile: a second message to it in that time is `turn_in_progress`.
- **New agent** (`POST /v1/agents`) asks the program it names, else the runtime's default one, and the sentence is New agent's. No agent, branch or worktree is made. It is refused also for a `--claude-bin` whose file is gone, a `claude` older than 2.1.331, and a `claude` that is only a shell alias or function (found by neither lookup, as always). A program word the daemon does not know is `400 bad_request`, as any body that does not read.
- **An intent's start**, by the scheduler or by Send, asks the intent's program, else the default one, after the plain-folder check and before the agent's environment is resolved and before git runs. No agent, branch or worktree is made. Its stored start error is `could not start the agent: ` and the sentence of an intent's start, which a person reads in the intent.
- **Send** (`POST /v1/intents/{id}/send`) on a **Complete** intent that would start now is refused 409 `program_unavailable` with that sentence, and writes the start error; **the intent stays Complete**, and nothing starts it later: a person sends it again. A Send that queues the intent (it waits for a dependency, the queue limit, a hold or a folder) asks no program yet.
- **A held program** ([when a program keeps refusing](#when-a-program-keeps-refusing)) refuses a message or chat with **409 `program_held`**, before anything is kept, and a polish pass with `polish pass N could not start: ` and the hold's sentence. An intent's start does not fail for it: the intent stays Queued, with no start error and nothing made. Send on a Complete intent of a held program queues it. The hold's sentences are in [every sentence](#every-sentence).
- **A Queued intent waits and starts on its own** at a later pass, once the program is usable. Its start error is said once while it repeats. **No timer tries it again.** A pass runs on an agent's update or closing, an intent's resolve, a limit's sample while a limit keeps an intent waiting, a change of the secrets, a change of the queue limit, an intent's program being set, and `programs_updated`: a program turned back on, or installed by hand and found by a check, wakes it with nobody touching the intent. The end of a program's timed hold is a `programs_updated` too, so it starts the waiting intent the same way.
- **Feedback.** A feedback Submit, and an idea's "Create implementation intent", make an intent and never start its agent (the intent is sent as any other), so they are not refused: Send on that intent is.
- **A file that is gone after the answer.** A program that was found, and whose file is gone when the turn starts, is not refused: the message is accepted and the turn fails as before ([versions](#versions)).
- **A `claude` that is a mise shim** whose pinned version is not installed is not refused: its `--version` fails under the check's settings, so it is `unknown_version`, which runs; the turn fails and nothing is installed ([each program's sign-in](#each-programs-sign-in)).
- **"Not installed" for a file that is there.** A program whose file the look-up's trust rule refuses reads `not installed`, and the sentence says nothing of the rule; [where a program is found](#where-a-program-is-found) lists those files.
- **One race stays open.** A program turned off after an intent's start asked and before its agent's first message leaves an agent that was made, whose first turn fails: the agent is `dead`, the intent `Sent`, and the agent can be messaged again.
- **The log.** The daemon's log says `the program cannot run here` for every refusal above, and never the sentence, which can name the file a flag gave.

### A message's mode

A message or chat body may carry `mode`: `ask`, `plan` or `agent`. A body without it is `agent`, and a word that is none of them is `400 bad_request`, as any body that does not read. The person's message is kept with its mode, and its turn runs in that mode. An intent's turns run in `agent`. Once the agent is claimed, and before its program or anything else is asked, a mode is refused **before anything is kept** (no message, no turn, no process, and the agent's state left as it was):

- **400 `mode_unsupported`**, `Claude Code is the only program with Ask and Plan.`: a mode the program's agent provider does not name (`modes` in [the status](#the-status-of-each-program)), so Ask or Plan to an agent of agy or Codex. A daemon with no program status connected refuses no mode.
- **409 `mode_unavailable`**, `Ask and Plan are not available for an agent in a Strands Box yet.`: Ask or Plan to an agent in a Strands Box.
- **The log** says the code and the mode's word, at `debug`, never the sentence.

Ask and Plan leave out the person's own Claude Code settings, so a key or key helper set there reaches Agent turns only. When an Ask or Plan turn signed in another way than the agent's Agent turns, the chat says so after the turn's reply, in a line of the daemon's own: `This turn signed in another way than this agent's Agent turns. Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.` It is an assistant message with no mode and never a reply: the chat's stream never carries it. It is said once for each pair of the Agent turns' way and another, until an Agent turn signs in another way; it is forgotten when the agent is closed or its program or sign-in (which of its sign-in variables the turn is given) changes, and is not kept across a daemon restart, so an Ask or Plan turn before the agent's next Agent turn says nothing. An Ask or Plan turn that found no sign-in at all says nothing either: it did not sign in, and its failure in the chat says why. An agent in a container or a sandbox is never told: its turns sign in with what the container or sandbox carries.

## An intent's program

`PUT /v1/intents/{id}/program` with `{"program": "claude_code"}` names the program the intent's agent runs under; `{"program": null}` gives back the runtime's default. The member must be there: a body without `program` (`{}`) is `400 bad_request`, since a missing member would otherwise clear it by mistake.

- **Until it is Sent.** A draft that is not being polished, a Complete intent and a Queued one accept it; a draft being polished is `409 polishing`, and a Sent or Resolved intent `409 invalid_state`. Setting it publishes the intent and wakes the scheduler, so a Queued intent that waited on a program is tried at once.
- **An intent names no program** by default: it follows the runtime's default program (`program` of the agent defaults) when it starts.
- **A polish pass is not the intent's.** It runs under the runtime's default program, whatever the intent names.

## When a program keeps refusing

Without a hold, a queue of intents would start one after another into a usage limit or a refused sign-in, each making an agent, a worktree and a branch that fails at once. The **program hold** stops that: when a program keeps refusing, the daemon holds it, and the program's new work waits until the hold ends. It is always on. It is not a limit anyone sets (it is not one of [the limits](limits.md)), it works with every limit off and with no limits monitor connected, and nothing turns it off.

**A hold is one program's on one runtime.** Each runtime's daemon keeps its own holds, as it keeps its own limits: a hold on one runtime says nothing of the same program on another, and nothing is shared or added up across runtimes.

**Who holds.** Two things hold a program. The program hold's own reading of a run counts the readings below (`limit`, `refused`, `failing`). The sign-in service, which knows which sign-in each program's agents were assigned ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails)), sets and lifts the hold too, with reasons of its own: `account_on_hold` and `organization` (a turn found the account on hold, or that its organization does not allow the sign-in), `signed_out` (a check found the program not signed in), `other_sign_in` (a check or a turn found another credential than the one assigned) and `gone` (the sign-in assigned in Secrets was removed). It sets `refused` too, with the sign-in's own sentence. [Sign-ins](sign-ins.md#when-a-programs-sign-in-fails) says who sets and lifts each, and in which cases a check holds nothing.

**What counts.** A run of a program (a turn of any of its agents, or a polish pass under it) that ends failed is read as one of these:

| Reading | Claude Code | agy and Codex | Holds after |
| --- | --- | --- | --- |
| `limit` | a `rate_limit_event` whose status is `rejected` during the run | none: this build runs neither | one run |
| `refused` | an `assistant` line whose `error` is `authentication_failed`, `account_on_hold` or `oauth_org_not_allowed`, an `assistant` or `result` line whose `api_error` is `no_credential` (no sign-in at all; not counted in an Ask or Plan turn, below), or a `result` whose `is_error` is true and whose `api_error_status` is 401 | none: this build runs neither | one run |
| cannot tell (`failing`) | a failed run with neither reading that printed no assistant text and used no tool: it never began its work, unless it refused one of the turn's own options (not counted, below) | none: this build runs neither | two runs in a row |

- **A reading outranks the rest.** A refusal comes first, then a `rejected` plan reading, then the text: a run that used tools and then hit the usage limit holds the program for the limit.
- **A run that did its work and then failed answered.** A run that completed, or that printed assistant text or used a tool before it failed, shows the program itself works: it holds nothing and sets the count of runs that failed before they began back to 0. A run whose turn completed (a `result` that is not an error) and that then exits badly counts as answered too, whatever refusal or plan reading it showed earlier. A `result` line's 401 is read only when its `is_error` is true; a 401 on a result that is not an error is no refusal. The count is per program on one daemon, across all its agents and polish passes.
- **Not counted, and the count stays as it is:** a run the daemon stopped, a polish pass that timed out, a folder that is gone, a program that could not be started (that program is `missing`), and a turn whose Claude Code refused one of the turn's own options as unknown before it printed assistant text or used a tool, in any mode, Agent included: the turn fails with the daemon's sentence that names the option, and the runtime's other turns still run. A turn that printed text or used a tool before such a refusal answered, as above. Not counted either: an Ask or Plan turn whose only refusal is no sign-in at all (an `api_error` of `no_credential`). Ask and Plan leave out the person's own Claude Code settings ([a message's mode](#a-messages-mode)), so a key or key helper set there reaches Agent turns only, and such a turn says nothing of the sign-in the Agent turns use: it fails with Claude Code's own words in its chat, the sign-in service is not told of it, and the program's Agent turns and queued intents still run. The same refusal in an Agent turn, or beside a refusal of another kind, holds as above.
- **A polish pass has no stream.** It shows only a 401 or an `api_error` of `no_credential` on an error result (`refused`), a completion (answered) or nothing, so every other failure of a pass counts nothing: a program whose turns work and whose passes only fail is not held by them.
- **A reset time** in the reading that the plan's own rule believes ([the plan's windows](limits.md#the-plans-windows): after the reading, and within 8 days of it) ends a `limit` hold at that time; with none believed the back-off below applies.

**What is held, on this runtime and for that program only.**

- Its **queued intents** stay Queued: the queue does not try them, so they get no start error and nothing is made. An intent counts as the program's by its own program, else the runtime's default program. The other programs' intents start as usual.
- A **message or chat** to one of its agents is refused before it is kept, with 409 `program_held`; the agent keeps its state.
- A **polish pass** under it does not start: `polish pass N could not start: ` and the hold's sentence.
- **Send** on a Complete intent of the program queues it (200, Queued).

A start asks the hold twice: when it begins, and again just before its worktree is made. A hold made while its environment resolves therefore stops it, and nothing is made: the intent stays Queued, with no start error. A hold made while the worktree is being made does not stop that start, which goes on as a running turn does; when its run ends, only a refusal changes the hold (it becomes `refused`).

**What is never held.** A turn that is running finishes as it would have. The hold never stops, closes or edits an agent, and starts nothing by itself. **New agent** still works, since it sends nothing. The other programs' agents, messages and passes go on.

**How long.**

| Reason | The hold ends |
| --- | --- |
| `limit` with a believed reset time | at that time |
| `limit` with none, and `failing` | after the back-off: 15 minutes the first time, twice the last each time a probe fails again, at most 4 hours (15, 30, 60, 120, 240 minutes, then 240 again) |
| `refused`, `account_on_hold`, `organization` | when a person presses Try again, or a check lifts it ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails)), and never by time |
| `signed_out`, `other_sign_in`, `gone` | when the sign-in service lifts it ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails)): never by time and never by Try again |

A timed hold ends at its time, or within a minute of the computer waking if it slept past it: the daemon's timer wakes at least once a minute and reads the clock again.

**Probing.** When a timed hold ends, the program is **probing**: the queue starts at most one intent of it until that run ends, and a person's message or a polish pass is let through and is a probe too. The first counted ending of a run of the program decides:

- it answered (completed, or failed after text or a tool): the hold is gone, and the next hold starts at 15 minutes again;
- it hit a `limit`, was `refused`, or failed before it began (one such run is enough while probing): the program is held again, until a believed reset time, else for the next back-off, and for a refusal until a person clears it. The hold's `since` is kept, since the program was not well in between;
- it was not counted (a stop, a timeout): it decides nothing.

The one start of a probe is claimed until the agent it makes ends its run, and a start that fails before its first turn gives the claim back. Another run of the program that ends without counting never frees a second start.

**Try again.** `POST /v1/programs/{program}/try-again` (no body; `{program}` is `claude_code`, `agy` or `codex`) ends the hold at once and the program is probing, then answers the status of every program ([the status of each program](#the-status-of-each-program)). It is **the person's**: nothing calls it by itself. The hold stays as a row marked probing, and the back-off is kept, so a probe that fails again doubles it. For a program that is not held it answers the same status and changes nothing, and so for a hold whose reason Try again does not lift: `signed_out`, `other_sign_in` and `gone`, which it never lifts because the program could then run a turn under another sign-in than the assigned one, and a reason this build does not know. It lifts `limit`, `refused`, `failing`, `account_on_hold` and `organization`. An unknown program is `400 unknown_program` with `The program is claude_code, agy or codex.`, which never repeats what was sent. **For a refused program, sign it in first:** Try again probes at once, and a program that is still signed out is refused again, at the cost of one run.

**What a restart keeps.** A row per held program is kept in the database (`program_holds`): its reason, when it began, its end, its back-off and whether it is probing. A restarted daemon holds the same programs:

- a timed hold whose end passed while the daemon was down loads probing, not held;
- a `refused` hold stays until a person clears it;
- the count of runs that failed before they began starts at 0 again.

**The idle exit.** A daemon that exits when it has no work does not exit while queued intents wait for a timed hold, and the hold's end wakes the queue with nobody touching the intent. A `refused` hold counts nothing, since a person must act: the daemon may exit, and the row brings the hold back when it starts.

**The log** says `a program is held` at `warn` when a hold begins, with the program's name and the reason's word, and `a program is no longer held` at `info` when it ends. A refusal for a hold is logged by its class, `the program is held`, never with the sentence or the program's own words.

### The status of a hold

A program's line of `GET /v1/programs` has a `hold` member, `null` when it is not held:

```json
"hold": { "reason": "failing", "since": "2026-11-29T14:10:00Z",
          "until": "2026-11-29T14:25:00Z", "probing": false }
```

- `reason` is `limit`, `refused`, `failing`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` or `gone`; a word this build does not know reads `unrecognised` and never fails a read. The hold's `under` (where it came from, [sign-ins](sign-ins.md#what-is-kept-and-what-never-is)) is kept in the database and is not in this status.
- `until` is `null` for a hold a person must clear. `probing` is true from `until` on, until the probe's run ends (for a timed hold), and after Try again.
- **`signed_out`.** While a hold's reason is a sign-in's (`refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` or `gone`) and the hold stands, the program's `state` is `signed_out` and its `message` is the hold's sentence. This is narrower than the hold itself: it is so only while the hold is not probing, and only where the state would otherwise be `ok` or `unknown_version`. A probing hold keeps the program's own state, and so does a program that is `missing`, `too_old`, `turned_off` or `unsupported`.
- Every change of a hold publishes `programs_updated` ([the event](#the-event)).
- **What the app shows of it.** The app shows a program held by its sign-in (the six sign-in reasons: `refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` and `gone`) in the runtime's info, on the program's queued intents and in Sign-ins ([sign-ins](sign-ins.md#in-the-app)), with Try again there for `refused`, `account_on_hold` and `organization`. It reads the hold from the sign-ins overview; its read of `GET /v1/programs` serves the Isolation group. The `limit` and `failing` lines and their Try again, in Settings, Agent defaults, are still to come; the route stays the way for a client. Until Settings, Agent defaults, has Try again, Try again for `refused` is in Sign-ins, on the program's row.

**For developers: the refusal's shape.** The fixture `claude_stream_auth_failed.jsonl`, which the tests read the refusal from, and `claude_stream_not_signed_in.jsonl`, `claude_polish_refused_401.json` and `claude_polish_not_signed_in.json` were made from the lines of the design's run R1 (a real run of Claude Code on 2026-12-05, nothing spent), with paths and ids replaced by made-up values. A refused key or sign-in token ended with the assistant line's `error` of `authentication_failed` and the result's `api_error_status` of 401; a run with no sign-in at all answered `api_error` `no_credential` with an `api_error_status` of `null`; both end as a failed run, with `is_error` true. A subscription sign-in that the server refuses (expired or revoked) was not recorded: if a real run shows another spelling, the parser's one function and its tests change.

## Under cargo

The repository's `.cargo/config.toml` sets `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` for every program cargo runs: the tests, the daemons they start and `cargo run`. A daemon under it looks `claude`, `agy` and `codex` up nowhere and finds each only where its flag gives it. With no `--claude-bin` Claude Code is `missing`, nothing is looked up or run, and New agent, a message, an intent's start and a polish pass are each refused, with a sentence that says why (the first three as 409 `program_unavailable`, see [what is refused](#what-is-refused)):

`Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run Claude Code.`

It never says `not installed`. The daemon logs once at its start that the variable is `1`, naming no path. Only the value `1` guards; another value leaves the lookup as it is. So the app run with `cargo run` makes no agent, and starts none for an intent, until the variable is `0`: cargo keeps a value that is already set, so start it with `SMITHAGENTS_NO_PROGRAM_LOOKUP=0 cargo run ...` to run agents, and add `SMITHAGENTS_NO_MISE_INSTALL=0` where an install is wanted.

## The client

The `smithagents-client` crate's `Client` has five calls for this:

- `programs()` is `GET /v1/programs`: the status as held; it runs nothing.
- `check_programs()` is `POST /v1/programs/check`: every program and git are checked, each at most 10 seconds, then the status is answered.
- `create_agent_with_program(repo_id, program)` is `POST /v1/agents` with a `program`. It fails with code `program_unavailable` (409, the program's own sentence as the message) when that program cannot run, and nothing is made then.
- `set_intent_program(id, program)` is `PUT /v1/intents/{id}/program` (`None` is the default program). It fails with `invalid_state` (409) once the intent is Sent or Resolved.
- `try_again(program)` is `POST /v1/programs/{program}/try-again`: the program's hold ends and it is probing, then the status is answered ([when a program keeps refusing](#when-a-program-keeps-refusing)). A program that is not held, or whose hold Try again does not lift, is no error: the status comes back unchanged. A message to an agent of a held program fails with code `program_held` (409), and the hold's sentence as the message.

## Going back

This build adds a migration, `0010_agent_programs.sql`: an `agents.program` column (every agent made before reads as `claude_code`) and an `intents.program` column (none reads as the default program). It adds and never rewrites. A daemon from before this build does not open a database this one has opened, as after the migrations before it: **copy the database first** if going back matters.

The program hold adds migration `0013_program_holds.sql`: a `program_holds` table (no row is a program that is not held), a `program` column on `run_usage` (every run recorded before reads as `claude_code`), and `plan_windows` keyed by the program and the window (every reading kept so far is Claude Code's). The old `plan_windows` table is copied into the new one and dropped, so `0013` rewrites that table, unlike `0010`. A daemon from before this build refuses a database this one has opened: **copy the database first** if going back matters.

**A hold's reason an older build does not know.** A database that a newer build wrote may hold a reason this build has no word for. This build holds the program with the plain sentence (`PROGRAM is held, so its agents wait.`) and never writes that row again: the row keeps the newer build's word and its times, whatever a run's end that counts nothing or a timer does. Only a newer build, or the row's removal, clears an untimed one (Try again does not lift it). A timed one probes at its time as any hold does, and a probe that answers removes the row. A reason this build knows, set for the program (a refusal, a limit, or a probe that fails again), replaces the row.

A database edited by hand with a program word that no program has, in an agent's row or an intent's, stops every list of agents (or of intents): the row cannot be read, and the daemon does not guess.

## Every sentence

The sentences the daemon says of a program. `PROGRAM` is its name (`Claude Code`, `agy`, `Codex`), `COMMAND` the command looked up, `FLAG` the flag as typed, `PATH` the file a flag gave, `PLUGIN_ID` the provider's plugin id, `N` the pass.

| Case | Text |
| --- | --- |
| missing, looked up by name, installable | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.` |
| missing, looked up by name, no mise package | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it there by hand (INSTALL_URL), then Check again in Settings, Agent defaults.` (without the parenthesis when the command has no `install_url`) |
| missing, a path given | `PROGRAM is not installed on this runtime: nothing can run at PATH, which the daemon was given with FLAG. Install it there, then Check again in Settings, Agent defaults.` |
| missing, never looked up (the guard) | `PROGRAM does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no FLAG (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run PROGRAM.` |
| version unreadable (it runs; logged once at `warn`) | `PROGRAM did not say its version; SmithAgents runs it anyway.` |
| too old | `PROGRAM VERSION is older than MINIMUM, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.` |
| unsupported | `This daemon cannot run PROGRAM yet.` |
| turned off: a message (a turn) | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` |
| turned off: an intent's start | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled). The intent starts once the plugin is turned on.` |
| turned off: a polish pass | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled).` |
| turned off: New agent | `PROGRAM is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.` |
| a message or chat refused (409 `program_unavailable`) | the program's sentence: for a program that is turned off, the turn's row; for each other state that is not usable, that state's row |
| an intent's start refused: the intent's stored start error | `could not start the agent: ` then the program's sentence, in the intent's start form when turned off (the other states' rows otherwise) |
| Send refused (409 `program_unavailable`) | the same sentence, without `could not start the agent: ` |
| New agent refused (409 `program_unavailable`) | the program's sentence, in New agent's form when turned off (the other states' rows otherwise) |
| git missing (`GET` and `POST /v1/programs/check` only; refuses nothing) | `git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.` |
| 503 `programs_unavailable` (a router built with no program status) | `the program status is not connected` |
| the daemon's log, for a refusal of a message, New agent or an intent's start | `the program cannot run here` |
| a polish pass cannot start it | `polish pass N could not start PROGRAM; check that it is installed, then retry` |
| a polish pass failed in it | `polish pass N failed in PROGRAM; retry` |
| a polish pass under a program that is not usable | `polish pass N could not start: ` then the program's sentence (the polish form for turned off) |
| held, `limit` | `PROGRAM's usage limit is reached, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| held, `refused` | `PROGRAM refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults.` |
| held, `failing` | `PROGRAM's last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| held, a reason this build does not know (a database a newer daemon wrote) | `PROGRAM is held, so its agents wait.` |
| a message or chat to an agent of a held program (409 `program_held`) | the hold's sentence above |
| a polish pass under a held program | `polish pass N could not start: ` then the hold's sentence |
| 400 `unknown_program` (Try again) | `The program is claude_code, agy or codex.` |
| the daemon's log, for a refusal for a hold | `the program is held` |
| the daemon's log, when a hold begins (`warn`, with the program's name and the reason's word) and ends (`info`, with the name) | `a program is held`, `a program is no longer held` |
| 400 `invalid_model` | `A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.` |
| 400 `mode_unsupported` (a message or chat in a mode its program does not offer) | `Claude Code is the only program with Ask and Plan.` |
| 409 `mode_unavailable` (Ask or Plan to an agent in a Strands Box) | `Ask and Plan are not available for an agent in a Strands Box yet.` |
| the daemon's line in the chat after an Ask or Plan turn that signed in another way | `This turn signed in another way than this agent's Agent turns. Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.` |
| the polish prompt's opening | `You are helping turn a rough request into a precise, reviewable work item for a coding agent. You may read the repository with read-only tools; you cannot change anything.` |

A message, New agent, an intent's start and a polish pass each say the sentences of their rows.

**A refusal is logged by its class, never its sentence:** the sentence of a flag's file names that file. A refused message, New agent or intent's start logs `the program cannot run here` (a message's at `warn` for the first since an environment last resolved, else at `debug`; an intent's start at `warn` unless the intent already holds that start error, then `debug`; New agent at `debug`). A polish pass that is refused logs `Claude Code cannot run here`; a turn refused after its message was accepted keeps its sentence in the agent's chat, and the daemon's log has no line with it.

## Claude Code alone runs in a container

An agent in a container ([isolation](isolation.md)) runs the `claude` that is in the image, so the image holds Claude Code only. agy keeps its login in the system keyring, which a container cannot use, and Codex is not supported yet. A container agent of either is refused with `agy does not run in a container yet. Choose Claude Code, or a worktree.` (`Codex does not run in a container yet. Choose Claude Code, or a worktree.`). A container agent's program is checked by its plugin's state only: the file the daemon found on its own machine is not the one that runs, since the image's `claude` is.

## Not built yet

- **Settings, Agent defaults, with its Install and its Check again**, which the sentences above and git's already name. The app does not have them (it reads the status and the event, and its Isolation group's Check, shown while Docker is wanted, runs the same check as `POST /v1/programs/check`). Until it does, install through `POST /v1/plugins/{id}/commands/{name}/install` (for example `claude-code` and `claude`) or by hand, and "Check again" is `POST /v1/programs/check`; a program installed by hand is also found at the next message once its refusal is 10 seconds old.
- The app's connect waiting for agy's and Codex's checks through the plugin list: it reads `GET /v1/programs` too, but the plugin list's read was not changed to use it.
- The rest of the app's part of the program hold: the app shows a program held by its sign-in and has Try again for `refused`, `account_on_hold` and `organization` in Sign-ins, on the program's row ([the status of a hold](#the-status-of-a-hold)), and reads `GET /v1/programs` for its Isolation group, but the lines of the `limit` and `failing` holds and their Try again, in Settings, Agent defaults, are not built. Until they are, read `GET /v1/programs` and call `POST /v1/programs/{program}/try-again` for those two, and for `refused` press Try again in Sign-ins, on the program's row, also where the program's own sentence names Agent defaults.
- The sign-in checks of agy and Codex: Codex's `codex login status` and agy's `/usage` are built with their adapters. Until then their rows in [sign-ins](sign-ins.md) say `This daemon cannot run agy yet.` (`This daemon cannot run Codex yet.`) and run nothing.
- agy and Codex: they are agent providers this build cannot run yet, so each reads `unsupported`, and a message, a New agent or an intent's start under one is refused with `This daemon cannot run agy yet.` (`This daemon cannot run Codex yet.`).
