# Agent programs

An **agent program** is the command-line program that runs an agent's turns: Claude Code, agy or Codex. A **runtime** runs agents, and its daemon decides which program runs each of them, where that program is found, and whether it may run. This guide says how, for the part that is built. Each program is also an **agent provider**, a built-in plugin that declares it (see [agent providers](plugins.md#agent-providers)); the daemon's own code that runs one program is its **adapter**.

Contents: [what an agent's program is](#what-an-agents-program-is), [where a program is found](#where-a-program-is-found), [versions](#versions), [a program turned off](#a-program-turned-off), [model and effort](#model-and-effort), [each program's sign-in](#each-programs-sign-in), [under cargo](#under-cargo), [going back](#going-back), [every sentence](#every-sentence), [not built yet](#not-built-yet).

## What an agent's program is

- **This build runs Claude Code.** agy and Codex are agent providers too, with their own plugins (`agy`, `codex`), flags and version checks, but this build has no adapter that runs either: a turn or a polish pass that would run one is refused with `This daemon cannot run agy yet.` (`This daemon cannot run Codex yet.`). No turn or pass starts either; only the plugins' own version check runs `agy --version` and `codex --version`, unless the guard denies the look-up (and no flag gives a file) or a flag names a file that cannot run (see [where a program is found](#where-a-program-is-found)). A flag that names a file that can run does not stop the check: that file runs it.
- **An agent keeps its program for its whole life.** Every agent made before this build is Claude Code's, and so is every agent made now: a new agent, and the agent an intent starts, are given Claude Code.
- **The default program belongs to a runtime.** It is the `program` of that runtime's agent defaults (`GET` and `PUT /v1/settings/agent-defaults`, see [model and effort](#model-and-effort)), Claude Code until it is set. Each runtime's daemon keeps its own. The polish passes read it; nothing in the app sets it yet.
- **A program's state** is derived from its plugin and from a check of the plugin's command: the file the check found is the file a turn or a pass runs, whether it was found by the lookup or given by a flag. So what a plugin's status says of the command and what runs are the same thing.

## Where a program is found

**The lookup.** With no flag, a program's command (`claude`, `agy`, `codex`) is found by its bare name in a fixed list of absolute folders, never through a shell: each folder of the daemon's `PATH`, mise's shims folder, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`, in that order ([commands](plugins.md#commands) has the exact list). The first file that passes the trust rule is the program. Where Claude Code's own installers put it is found: `~/.local/bin/claude` (its native installer, a link to a file under `~/.local/share/claude/versions`), Homebrew's `/opt/homebrew/bin` and `/usr/local/bin`, and npm's global `bin` folder when it is on the daemon's `PATH`.

**The trust rule** keeps the daemon from running something another user could have put there. It passes over, silently:

- a relative entry of `PATH` (it would depend on the daemon's working directory);
- a folder that others can write, and a folder that its group can write unless root or the daemon's user owns it (Homebrew's `bin` folders are `0775` and the user's, and are kept);
- a file that is not a regular executable file (links are followed, and the target is what counts), that a user other than root or the daemon's user owns, that others can write, or that its group can write.

One case of a group-writable file is kept: the daemon's user owns it, that user is not root, others cannot write it, and its group is the user's own group, one whose id is the user's id (a private group, as a Linux gives: an npm that ran under a `umask` of `002` leaves its programs so). Only the ids are compared, never who is in the group. A group-writable file of root's (also for a daemon that runs as root), or in a group with another id, is refused: on macOS the group is `staff`, which every account of the Mac is in, so any of them could change the file, and an npm under a `umask` of `002` there is not found.

- **The rule holds for every command the daemon runs**, not for `claude` alone: `gh`, a secrets provider's command (which runs with secrets), `node` and a placed mise too.
- **A folder its group can write is kept** when root or the daemon's user owns it, so where the group is shared, a member of that group can replace what is in such a folder. The rule accepts that for a folder and not for a file.
- **A refusal has no sentence.** The file is passed over and a later one in the lookup's order, if any, runs instead. With none, the program reads `not installed` although its file is there, and the sentence says nothing of the rule.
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
  - a turn's start can wait for one `--version`, at most 10 seconds, whenever the last answer is 60 seconds old or more, and a `--version` that hangs costs every such start 10 seconds;
  - a program removed inside the minute is still read as usable, so the turn fails when the daemon starts it: the agent's message is `Agent process failed: failed to spawn harness process: ` and the system's error, and a pass says `polish pass N could not start Claude Code; check that it is installed, then retry`.
- **Codex's check** is given `CODEX_HOME=/dev/null/codex`, a folder nothing can make, so that asking Codex its version writes nothing under the home. It is a setting of the check alone: a run of Codex is never given it, and neither the manifest nor the binding's `fixed_env` names it.

## A program turned off

Disabling a program's plugin (`POST /v1/plugins/claude-code/disable`, and `/enable` to turn it on again) turns the program off on that runtime: its turns and its polish passes are refused, and nothing runs. A turn says `Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` and a polish pass `polish pass N could not start: Claude Code is turned off on this runtime (its plugin, claude-code, is disabled).`

A plugin that is not disabled but whose commands may not run (one that failed to load or was stopped, or a daemon that is shutting down) reads `This daemon cannot run Claude Code yet.`; the plugin's own status says why. A program whose command is simply not found is a different case and reads `not installed`. Only a disabled plugin is said to be turned off. A turned-off agy or Codex says it is turned off, not that this daemon cannot run it.

A refused turn is kept in the agent's chat as `Agent process failed: ` and the sentence, and the agent ends the turn `dead`, as for any turn that fails. Refusing a message before it is kept is not built yet.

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
- **A stored model that is not a model name is no model.** A model stored before the check existed, or a database edited by hand, can hold any text, and no such text reaches a command line: the harness leaves it out and logs, by its kind alone and never its value, `a model that is not a model name was left out of a turn's request` (`a polish pass's request`). The provider's `default_model` then applies, as when the runtime names none. A model that a request itself carries and that is not a model name is no model either, and the provider's does not replace it. The harness that builds `--model` refuses one again (`a model that is not a model name was left out of claude's command line`).
- **`--effort`'s words** are `low`, `medium`, `high`, `xhigh` and `max`. Claude Code is given `--effort WORD` after its `--model`, in a turn and in a polish pass.
- **`SMITHAGENTS_POLISH_MODEL`**, set in the daemon's environment (blank means none), wins over the model of the defaults for Claude Code's polish passes, and for Claude Code only.
- **A `PUT` keeps what it leaves out.** It replaces `queue_limit` and `limits` whole (a body without `limits` turns every limit off). `program` and `programs` each replace what is stored only when the body has them: a body without them keeps what is stored, so an older app's save, which sends the queue limit and the limits alone, keeps the default program and each program's model and effort (decision 119). A body with `programs` replaces all three entries whole, and a program it leaves out goes back to its own. The read of what is stored and the write are one step, so two saves at once never lose one's settings. `"program": null` and `"programs": null` are refused with `400`: leave the member out to keep it.
- **A default program this build cannot run, `codex` or `agy`, is stored as given.** Every polish pass of that runtime then fails with `polish pass N could not start: This daemon cannot run Codex yet.` while new agents are still Claude Code's, until that program is built. A person reaches it through the API only.

## Each program's sign-in

An agent program's sign-in is the variables that pick its account or where its requests go, and the variable that names its own folder. Each agent provider's manifest declares them (`sign_in_variables`, `sign_in_folder`), and the daemon reads its rules from the manifests alone. In the code the rule is a `ProgramSignIn`, where the sign-in design says `SignInRule`; the app keeps its own copy of Claude Code's, which a test holds equal to the manifest's list. The rules are in [the agent's environment](plugins.md#the-agents-environment).

An agent's process is given, in this order, the later winning: the daemon's environment, minus the program's own sign-in variables when `[agent_env]` assigns it a sign-in; each variable of `[agent_env]`; the binding's `fixed_env`; and `MISE_NOT_FOUND_AUTO_INSTALL=false`.

- **A variable of another program named in `[agent_env]` reaches that program's agents only.** So these eight, which were given to every agent from `[agent_env]` before, no longer reach Claude Code's agents: `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN`, `CODEX_HOME`, `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL` and `AGY_ADC_AUTH`. One that the daemon's own environment holds still reaches every agent, since an agent may run another program as a tool.
- **The binding's `fixed_env` wins over `[agent_env]`.** Today only agy's binding has one (`AGY_CLI_DISABLE_AUTO_UPDATE=true`), and agy is not run by this build.
- **`MISE_NOT_FOUND_AUTO_INSTALL=false` is on every agent's process**, wins over everything, and is the same variable the plugin host gives every command it runs. A program that is a mise shim never starts an install of a pinned version that is missing: it fails, and the version has to be installed beforehand (an Install through the route, or mise itself).

## Under cargo

The repository's `.cargo/config.toml` sets `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` for every program cargo runs: the tests, the daemons they start and `cargo run`. A daemon under it looks `claude`, `agy` and `codex` up nowhere and finds each only where its flag gives it. With no `--claude-bin` Claude Code is `missing`, nothing is looked up or run, and a turn or a pass says why:

`Claude Code does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run Claude Code.`

It never says `not installed`. The daemon logs once at its start that the variable is `1`, naming no path. Only the value `1` guards; another value leaves the lookup as it is. So the app run with `cargo run` starts a daemon whose agents do not run until the variable is `0`: cargo keeps a value that is already set, so start it with `SMITHAGENTS_NO_PROGRAM_LOOKUP=0 cargo run ...` to run agents, and add `SMITHAGENTS_NO_MISE_INSTALL=0` where an install is wanted.

## Going back

This build adds a migration, `0010_agent_programs.sql`: an `agents.program` column (every agent made before reads as `claude_code`) and an `intents.program` column (none reads as the default program). It adds and never rewrites. A daemon from before this build does not open a database this one has opened, as after the migrations before it: **copy the database first** if going back matters.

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
| a polish pass cannot start it | `polish pass N could not start PROGRAM; check that it is installed, then retry` |
| a polish pass failed in it | `polish pass N failed in PROGRAM; retry` |
| a polish pass under a program that is not usable | `polish pass N could not start: ` then the program's sentence (the polish form for turned off) |
| 400 `invalid_model` | `A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.` |
| the polish prompt's opening | `You are helping turn a rough request into a precise, reviewable work item for a coding agent. You may read the repository with read-only tools; you cannot change anything.` |

Today a message's turn and a polish pass say the sentences of their rows. The sentences of an intent's start and of New agent are written, and no route reaches them yet.

**A refusal is logged by its program and class, never its sentence:** the sentence of a flag's file names that file. A polish pass that is refused logs `Claude Code cannot run here`; a refused turn's sentence is kept in the agent's chat, and the daemon's log has no line with it.

## Not built yet

- The status routes and the event: `GET /v1/programs`, `POST /v1/programs/check` and what the app reads from them. Until they exist the sentences above say what the status will say.
- **Settings, Agent defaults, with its Install and its Check again**, which the sentences above already name. Until the app has them, install through `POST /v1/plugins/{id}/commands/{name}/install` (for example `claude-code` and `claude`) or by hand; a program installed by hand is found at the next message once its refusal is 10 seconds old. `POST /v1/programs/check` comes with the status routes.
- Refusing a message before it is kept, as now a refused turn is kept and fails.
- New agent with a program, and an intent's program: every new agent is Claude Code's.
- git's line in the program status.
- The program hold: a program that keeps refusing holding the queue.
- agy and Codex: `This daemon cannot run agy yet.`
