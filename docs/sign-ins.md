# Sign-ins

A **sign-in** is one thing a runtime's daemon is signed in to, or uses a sign-in for: the agents of one agent program, one secrets provider, or one plugin that sends a credential to its service. The daemon of each runtime keeps its own list of them, says where each stands, and looks again on a schedule. This guide says how, for the part that is built: the daemon's side. The app's screens, the assignment of a sign-in to a program's agents and the sign-out route are not built yet ([not built yet](#not-built-yet)).

Contents: [what a sign-in is](#what-a-sign-in-is), [the rows](#the-rows), [Claude Code's check](#claude-codes-check), [a plugin's or provider's check](#a-plugins-or-providers-check), [agy and Codex](#agy-and-codex), [when checks run](#when-checks-run), [signing in](#signing-in), [what is kept and what never is](#what-is-kept-and-what-never-is), [routes, the event and the client](#routes-the-event-and-the-client), [under cargo](#under-cargo), [every sentence](#every-sentence), [not built yet](#not-built-yet).

## What a sign-in is

- **One row per thing, not per secret.** A row is one of: **agents**, the agents of one agent program ([agent programs](agent-programs.md)); **provider**, a plugin that fills the secrets role (a vault, say; see [providers](plugins.md#secrets)); **plugin**, a plugin that is not a provider and sends a credential to its service. A fourth kind, `app`, is for a sign-in the app itself holds; a daemon never sends one.
- **The id says which.** `agents:claude_code`, `agents:agy`, `agents:codex`, `provider:PLUGIN_ID`, `plugin:PLUGIN_ID`.
- **A sign-in is a pointer, never a credential.** The daemon keeps no token, key or login. A sign-in is an environment variable's name, a command, a provider's reference, or a program's own login kept where the program keeps it. What the daemon holds of a sign-in is a state and a sentence, in memory.
- **Each runtime's daemon has its own.** The daemon of a runtime lists and checks the sign-ins of that runtime's machine and its own settings. Nothing is shared or added up across runtimes.
- **The six states.** `state` is one of these, and the worst comes first:

| State | Meaning |
| --- | --- |
| `refused` | The service refused it. For a plugin: it needs a sign-in and names nothing missing, so the service said no. In this build only a plugin's row reads `refused`: a turn's refusal of an agents row is not read yet. |
| `signed_out` | The last check found it not signed in. |
| `other_sign_in` | The agents run with another credential than the one assigned to them. |
| `unknown` | A check could not tell. |
| `unchecked` | Nothing has looked since the daemon started. |
| `signed_in` | A sign-in is **set** for it. The check found one; it did not ask the service whether the service accepts it ([Claude Code's check](#claude-codes-check)). |

- **Which count as signed out.** `refused`, `signed_out` and `other_sign_in` count as signed out. `unknown` and `unchecked` do not: nothing says the sign-in fails. A row made of several states reads the worst of them.
- **`checking`** is a flag beside the state, not a state. A row being checked keeps its last state, so a count of signed-out rows does not flicker while a check runs.

## The rows

`GET /v1/sign-ins` derives the rows from what the daemon already reads, and runs nothing: no check, no command, no process. It reads each plugin's manifest and its state as held (never a command's `--version`).

- **The order.** The agents rows in program order (Claude Code, agy, Codex), then the providers by name, then the plugins by name (case ignored).
- **The agents rows** are the programs **in use**: the runtime's default program ([the default program](agent-programs.md#what-an-agents-program-is)), the program of each open agent, and the program of each intent that is not resolved (an intent with no program is the default's). So every daemon has `agents:claude_code` from its first start. A program's spelling this build does not know is skipped. If the store cannot be read, the daemon logs it and takes Claude Code alone.
- **The provider rows** are the enabled plugins that declare `[provides.secrets]` (see [providers](plugins.md#secrets)). A provider that is not usable (an installed plugin that declares the role is never a working provider) reads `unknown` with the plugin's own sentence, cleaned to one line.
- **The plugin rows** are the enabled plugins that are not providers and either declare `[sign_in]` ([the manifest](plugins.md#sign-in-in-the-manifest)) or have a secret with hosts. The row's secrets are the keys `[sign_in]` names in `secrets`, else every secret with hosts. A plugin that declares no `[sign_in]` still gets its row, made of its secrets with hosts, with no change to its manifest. GitHub's `[sign_in]` names no `secrets`, so its row is made of every secret with hosts: its one `token` secret.
- **A disabled plugin has no row.** Turning it on again brings the row back.
- **An installed plugin's row** is read and never run: its `[sign_in.command]` is checked when its manifest is read and shown nowhere; its row says what to do through its `help` and the pointer in Secrets (`how` is `secrets`). Only a built-in plugin's command lines are shown or run, because only a built-in plugin's commands run.
- **What a row says.** Each row has `id`, `kind`, `program` (agents only), `plugin_id` (provider and plugin), `name` (what a person reads: `Claude Code`, `GitHub`, or `[sign_in].label`), `state`, `checking`, `message` (the state's sentence), `checked_at` (when the state was found), `sign_in` and `sign_out` (how a person signs in and out, see [signing in](#signing-in)) and `agents`, which only an agents row has:

```json
{
  "interval_mins": 15,
  "sign_ins": [
    {
      "id": "agents:claude_code", "kind": "agents", "program": "claude_code", "plugin_id": null,
      "name": "Claude Code", "state": "signed_in", "checking": false,
      "message": "Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.",
      "checked_at": "2026-12-06T10:00:00Z",
      "sign_in": { "how": "run", "label": "Claude Code", "run": ["claude", "auth", "login"], "env": {}, "help": null },
      "sign_out": { "label": "Claude Code", "run": ["claude", "auth", "logout"], "env": {}, "by_daemon": false },
      "agents": {
        "choice": "machine", "variables": [], "folder": null, "label": null, "assigned_on": null,
        "auth_method": "claude.ai",
        "account": { "email": "owner@example.com", "organization": "Example Org", "subscription": "max" },
        "ends_at": "2026-12-20T17:04:11Z", "ends_by": "login", "last_turn": null, "hold": null
      }
    }
  ]
}
```

- **What `agents` holds in this build.** `choice` is always `machine`; `variables` are the sign-in variables `[agent_env]` names for that program (sorted); `folder`, `label`, `assigned_on`, `last_turn` and `hold` are always `null` (their part is not built, [not built yet](#not-built-yet)); `hold` is `null` even while [the program hold](agent-programs.md#when-a-program-keeps-refusing) holds the program, because this build does not read that hold, and `last_turn` because it reads no turn; `auth_method`, `account`, `ends_at` and `ends_by` are what Claude Code's last check read, and `null` for agy and Codex.
- **Every member is always sent**, `null` when empty, except a sign-out's `help`, which is left out when there is none. A reader that does not know a member ignores it.

## Claude Code's check

The check runs `claude auth status --json`, and nothing else of Claude Code: never `auth login` or `auth logout`, and no turn. It reads a state and never changes one: the daemon runs nothing that signs in, signs out or refreshes a token.

**What it runs.**

- **The file** is the one a turn runs (`claude` found as [where a program is found](agent-programs.md#where-a-program-is-found) says, or the `--claude-bin` file). A program that cannot run is not asked: the row says why ([every sentence](#every-sentence)).
- **The environment** is what a turn of Claude Code gets, not a narrower one: the daemon's environment minus every `SMITHAGENTS_SECRET_*` variable, minus Claude Code's own sign-in variables when `[agent_env]` assigns it a sign-in, then the variables of `[agent_env]` for Claude Code (another program's are left out and never resolved; one the daemon's own environment holds is kept), the binding's `fixed_env`, and `MISE_NOT_FOUND_AUTO_INSTALL=false` ([each program's sign-in](agent-programs.md#each-programs-sign-in)). So the check sees what a turn sees, no more and no less: an assigned variable reaches it, and a `SMITHAGENTS_SECRET_*` variable does not.
- **What it costs.** Each check resolves the whole of Claude Code's `[agent_env]`, as a turn does, with no agent working: a variable that points at a command or a provider that asks its owner to unlock is run again at each check (at the start, at every interval and after the secrets change), no more often than a provider's command runs for one reference ([secrets](plugins.md#secrets): a value is remembered for five minutes). With the default interval, 15 minutes, that is every 15 minutes. "Only when asked", or a longer interval, asks it less often.
- **The place** is the daemon's home folder, with no standard input. Its standard error is dropped, never read.
- **The limits.** At most 10 seconds, and at most 64 KiB of the answer read; a process that is still running then, or when the daemon stops, is ended with its process group.

**What it reads.** The answer must be one JSON object. Four members are read, and the account:

- `loggedIn`: when it is `false`, the answer reads as `authMethod: none` does (signed out, at any exit status). When it is `true`, or not a boolean, nothing changes: the exit status and `authMethod` say the rest.
- `authMethod`: one of six spellings, `none`, `claude.ai`, `oauth_token`, `api_key`, `api_key_helper`, `third_party`. Any other spelling is no method.
- `loginExpiresAt`: an RFC 3339 text or an integer of milliseconds since the epoch; anything else is no time. A time read becomes the row's `ends_at`, and `ends_by` is `login`.
- the account: `email` (at most 254 characters), `organization` (at most 128) and `subscriptionType` (at most 64), each a text with no control character. A member that breaks its bound is dropped, and so is an empty one; the other members are kept.

**What is never kept.** Nothing else of the answer is kept: not its paths, not its token members (a token Claude Code prints is never kept), not the answer itself. The answer goes to no log, no event, no answer of the daemon and no database. The account is held in memory and appears only in the answer of `GET /v1/sign-ins`. Standard error is never read. The daemon's own types print the account as `Some(..)` and a run's answer as its length.

**How an end is read.** The first line that applies:

| The check ended with | State | Sentence |
| --- | --- | --- |
| an answer whose `authMethod` is `none` or whose `loggedIn` is `false`, at any exit status | `signed_out` | `Claude Code is not signed in on the machine the daemon runs on.`; with a sign-in variable in effect, `Claude Code does not sign in with the variables assigned in Secrets.` |
| exit status 1 | `signed_out` | the same two |
| exit status 0 and an answer that reads | the table below | the table below |
| exit status 0 and an answer that is not one JSON object | `unknown` | `Claude Code's sign-in status could not be read.` |
| any other exit status N | `unknown` | `Claude Code's sign-in status failed (exit status N).` |
| no exit status (a signal), too much output, or a process that could not be started or read | `unknown` | `Claude Code's sign-in status could not be read.` |
| a file that was not there | `unknown` | `Claude Code was not found on the machine the daemon runs on.` |
| no end within 10 seconds | `unknown` | `Claude Code did not answer within 10 s.` |

**The expected method.** What the sign-in variables in effect (Claude Code's names that `[agent_env]` assigns, and that resolved) make Claude Code sign in with is the first that applies:

| In effect | Expected `authMethod` |
| --- | --- |
| one of `CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`, `CLAUDE_CODE_USE_FOUNDRY`, `CLAUDE_CODE_USE_MANTLE`, `CLAUDE_CODE_USE_ANTHROPIC_AWS`, `CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD` (a cloud provider's switch outranks every token below, `ANTHROPIC_AUTH_TOKEN` too) | `third_party` |
| `ANTHROPIC_AUTH_TOKEN` | any |
| `ANTHROPIC_API_KEY` | `api_key` |
| `CLAUDE_CODE_OAUTH_TOKEN` | `oauth_token` |
| `CLAUDE_CONFIG_DIR` alone | `claude.ai` |
| nothing, or anything else | any |

With exit status 0, and an answer that reads:

- **Any method expected:** `signed_in`. With no variable in effect its sentence is the `Not assigned` sentence; with one, none.
- **The method expected is the one read:** `signed_in`, no sentence.
- **Another method read:** `other_sign_in` with `Claude Code, run as the agents, signs in with METHOD, not with the sign-in assigned to them.` METHOD is `nothing`, `a Claude login`, `a token (CLAUDE_CODE_OAUTH_TOKEN)`, `an API key (ANTHROPIC_API_KEY)`, `an API key from apiKeyHelper` or `a cloud provider`.
- **A method expected and none read** (an `authMethod` outside the six): `unknown`, `Claude Code's sign-in status could not be read.`

**When the environment cannot be put together.** A sign-in variable of Claude Code's that does not resolve is `signed_out`, naming it and the sentence of Secrets' own for it: `The assigned sign-in cannot be read: NAME (SENTENCE); NAME (SENTENCE).` Any other failure (an unusable `secrets.toml`, another variable that does not resolve) is `unknown` with `The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.` and Claude Code is not run.

**What `signed_in` says, and does not.** `claude auth status --json` does not ask the server: an invented key or token reads `loggedIn: true`. So `signed_in` on an agents row means **a sign-in is set**, never that it works. A sign-in the service refuses is caught at a turn, by the program hold, which is built ([when a program keeps refusing](agent-programs.md#when-a-program-keeps-refusing)): a `refused` hold makes `GET /v1/programs` read that program `signed_out` with a Try again. This service does not read that hold, so a row here can read `signed_in` while the program is held as refused; the status of the program is the one to read for that. Put another way: a program the program hold holds `refused` can still read `signed_in` here, because the check reads only that a sign-in is set.

## A plugin's or provider's check

A plugin or provider row has two checks, one after the other.

1. **A1's check of its secrets** ([secrets](plugins.md#secrets)): each secret the row is made of is resolved again, as Settings, Secrets does it, and its state kept. A plugin row checks its own secrets. A provider row without a declared check checks the secrets of every plugin that points at it (and the `[agent_env]` variables that point at it are read as they are held). Each secret's state is shown as a sign-in's: `ok` is `signed_in`; `signed_out`, `not_set` and `empty` are `signed_out`; `unavailable` and `failed` are `unknown`; `unchecked` stays `unchecked`.
2. **The declared `check`**, only for a built-in plugin whose `[sign_in.command]` has one. The daemon runs that one command with the arguments of `check`, in the daemon's home folder, with the plugin host's own environment rules and the command's `env` secrets (the same as any command of a plugin, [commands](plugins.md#commands)), at most 10 seconds. **Only its exit status is read**; nothing it prints is read, kept, logged or put in a sentence. Its `sign_in` and `sign_out` lines are never run.

**How a declared check ends** (`NAME` is the row's name, `LABEL` the command's label, `COMMAND` its name):

| Ended | State | Sentence |
| --- | --- | --- |
| exit status 0 | `signed_in` | none |
| an exit status listed in `signed_out_exit` | `signed_out` | `NAME is not signed in` |
| any other exit status N | `unknown` | `NAME's check failed (exit status N)` |
| no end within 10 seconds | `unknown` | `NAME's check did not answer within 10 s` |
| the file was not found | `unknown` | `NAME needs LABEL (COMMAND): not installed` |
| a secret of the command's `env` that does not resolve | `unknown` | `NAME is not set up: SENTENCE` (the secret's own) |
| not started, answer lost, a signal, too much output, or the plugin is off | `unknown` | none (the log says which kind) |

Exit status 0 means the command said it is signed in; it does not mean a service accepted the sign-in.

**What the row says.**

- **A plugin row** is the worse of what its secrets say and what its check said, with the worse one's sentence (its secrets' on a tie) and the newer time. Its secrets' sentence is A1's: one secret that is not `ok` and has a sentence, that sentence; several, `KEY: SENTENCE; KEY: SENTENCE` in the manifest's order; none, no sentence. A plugin whose state is `needs_auth` with nothing missing, which the plugin's service refused, is `refused` with `NAME refused the sign-in: MESSAGE` (its message cleaned to one line of at most 1 KiB).
- **A provider row with a declared check** reads the check alone. **Without one** it is the worst state of what points at it, with the sentence of the first pointer in that state; with nothing pointing at it, `unchecked` with `Nothing points at NAME yet.`
- A secret that nothing has looked at says nothing: a row reads `unchecked` until a check of its secrets, A1's or this service's, found a state.

## agy and Codex

A program in use that this daemon cannot run has a row, and the row runs nothing. Its state is `unknown` and its sentence is `This daemon cannot run agy yet.` or `This daemon cannot run Codex yet.`, the same as [agent programs](agent-programs.md#what-an-agents-program-is) says. The row's `sign_in` and `sign_out` are shown ([signing in](#signing-in)). The checks of the two programs are built with their adapters ([not built yet](#not-built-yet)).

## When checks run

A row with a check is checked in these ways. A run of Claude Code's `auth status` or of a plugin's declared command ends within 10 seconds:

- **When asked**, by `POST /v1/sign-ins/check` ([routes](#routes-the-event-and-the-client)): every row, or one by its id.
- **At the start.** The agents rows (Claude Code's) are checked once when the daemon starts. The start never waits for it. A plugin or provider row is first checked one interval after the start; until then its state is what its secrets say.
- **After a change.** When the daemon's secrets change (`secrets_updated`) the agents rows with a check are checked again 2 seconds after the last change, and at most once every 30 seconds. A first agent of another program that appears, with a check of its own, counts as a change. The rows are derived again whenever the secrets, a plugin, the programs, an agent or an intent change (once per wake, however many events came). Of these, only a change of the secrets (and a first agent of another program, above) starts a check, so a row can keep an older sentence until its next check (the interval, a change of the secrets, or Check now): a Claude Code that was not found and is installed later keeps its `was not found` sentence until then, though `GET /v1/programs` already reads it `ok`.
- **On the interval.** The default is 15 minutes. The choices are 5, 15, 30, 60, 240 and 1440 minutes, or no interval ("Only when asked"). The interval is the daemon's own, one for all its rows, and is kept across a restart ([what is kept](#what-is-kept-and-what-never-is)).

**The limits that keep checks from piling up.**

- **One check per row at a time.** A second request for a row that is being checked joins the first: two Check now at once run `auth status` once.
- **At most four rows at once.** A fifth waits for a place.
- **A minute's rest.** An interval check or a change check waits until 60 seconds after the row's last check ended; a change within that minute is deferred to its end, not dropped. A person's request never waits.
- **The back-off.** A row whose interval check ended `unknown` waits twice its last wait before the next interval check, from the interval up to 4 hours (an interval longer than 4 hours is waited as it is). With the default interval the waits are 15, 30, 60, 120, 240 and then 240 minutes. A person's request, a change, the start, an end in another state and a new interval each put the wait back to one interval. A service that is down is not asked at every interval. This applies to Claude Code's check and a declared check only: a plugin or provider row that only A1's check of its secrets looks at (no declared `check`, GitHub's, say) has no back-off and no log line, and is checked at every interval.
- **The idle exit.** A daemon that exits when it has no work does not stay for a check: the service's tasks are not counted as work, and a check still running when the daemon stops is ended, its process group with it, and records nothing.

## Signing in

**SmithAgents never signs in or out.** The daemon cannot open a browser on its machine and keeps no credential. So the owner signs in with the command of the program that keeps the login, **on the machine where the daemon runs** (that is, in a terminal there: for a runtime on another machine, over a connection to that machine), and then asks for a check. Each row says what to run in `sign_in`; the daemon only shows it, never runs it. A row's `sign_out` is shown and never run by the daemon (`by_daemon` is false).

| Row | `sign_in` | `sign_out` |
| --- | --- | --- |
| a built-in plugin with `[sign_in.command]` | `how: run`: its `sign_in` line, such as `gh auth login` for GitHub; `label` is the command's label | its `sign_out` line, such as `gh auth logout`, when declared; none otherwise |
| a plugin without it, and every installed plugin | `how: secrets`: its `help` (`[sign_in]`'s, else its first secret's) and the pointer in Settings, Secrets | none |
| a provider with the command | `how: run`: its `sign_in` line, such as `fake-vault login` | its `sign_out` line, if declared |
| Claude Code, with no provider switch and none of the three tokens in `[agent_env]` (nothing, `CLAUDE_CONFIG_DIR` alone, a routing variable such as `ANTHROPIC_BASE_URL`, or another of Claude Code's names, which also reads `run`) | `how: run`: `claude auth login` | `claude auth logout` |
| Claude Code, with a cloud provider's switch in `[agent_env]` (one of the six switches under [the expected method](#claude-codes-check)) | `how: secrets`, `help` `null`: the provider's credentials are secrets in `[agent_env]` | none |
| Claude Code, with `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]` and no switch | `how: token`: the first of the three that is named, in that order | none: a token is not signed out |
| Codex | `how: run`: `codex login`; with `CODEX_API_KEY` in `[agent_env]`, `how: token` naming it | `codex logout`; none with the token |
| agy | `how: run`: `agy`, run once in a terminal; with `GEMINI_API_KEY` in `[agent_env]`, `how: token` naming it | no command line: `run` is `null` and `help` is `Run agy, then type /logout.`; none with the token |

A folder, a switch or a routing variable is never a token's variable, and a Claude Code row's `how` follows the same list the check's expected method reads, so the two agree. With `CLAUDE_CONFIG_DIR` assigned, a bare `claude auth login` signs in to the default folder, not the agents' one: run it with the agents' `CLAUDE_CONFIG_DIR` set. The `run` line's `env` does not carry the folder yet; the assignment of a sign-in, which makes the folders, is [not built yet](#not-built-yet).

The first word of a line is the program's command name. A token is set by pointing the variable at a source in Settings, Secrets, never by typing it into a sign-in.

## What is kept and what never is

- **The record** is one value of the daemon's `settings` table, under the key `sign_ins`. It holds the interval. This build adds no migration. The record keeps what it does not know: a member a later build wrote is held and written back, so going back to this build drops nothing. A missing interval reads as 15, a `null` one as "Only when asked", and an interval that is not a choice reads as 15. A record that cannot be read reads as the defaults, and the daemon logs one warning that names the key and nothing of what is stored.
- **The memory** holds each row's state, sentence, time, readings, the account, `checking` and the schedule. After a restart every row starts again, and agents rows are checked at once.
- **Never a credential.** No token, key, value of `secrets.toml` or answer of a program is stored. The account is never stored.
- **The log's words.** The daemon's log never holds a secret's value, text from `secrets.toml`, an account's email, organization, subscription or name, or text a program printed. Of a check it says the row's id and one word, in a line `a sign-in was checked`: `checked` for an end with nothing wrong, else one of `unreadable`, `exit status N`, `did not answer`, `not found` or `not run`; `crashed` for a check that panicked. Claude Code's check ends `not run` when the program cannot run or the environment cannot be put together; a declared check ends `not run` when it was not started, lost its answer, printed too much, is not allowed, its plugin is off or an `env` secret of its command does not resolve (one ended by a signal is `unreadable`). Only Claude Code's checks and declared checks are logged: a row that only A1's check of its secrets looks at logs nothing. Never a sentence of the row, which can name a variable. An end that differs from the row's last is logged at `info` for `checked` and at `warn` for a failure word; an end that is the same as the last, at `debug`. The daemon's log is kept at `INFO`. A reader that fails says a fixed sentence, never the program's or the parser's text. A secrets check that fails is logged by the plugin's id and one kind (`unknown plugin`, `not declared`, `invalid pointer`, `unknown provider`, `file unusable`, `io`, `invalid variable`, `variable not found`).

## Routes, the event and the client

All three need the daemon's token, as every route does. An error is `{"error": CODE, "message": SENTENCE}`; no refusal repeats what the client sent. Every body refuses an unknown member.

| Route | Body | Answer |
| --- | --- | --- |
| `GET /v1/sign-ins` | none | 200, the overview (`interval_mins` and `sign_ins`). It runs no check. It is the only answer that holds the account fields. |
| `POST /v1/sign-ins/check` | `{}` for every row, or `{"id": "agents:claude_code"}` for one | 202, no body. The rows read `checking: true` until their checks end, and each change is announced by the event. The checks run on their own: the answer does not wait for them. |
| `PUT /v1/sign-ins/settings` | `{"interval_mins": 15}`, or `{"interval_mins": null}` for only when asked | 204. The member is required. |

| Status | Code | Message |
| --- | --- | --- |
| 400 | `bad_request` | `the body must be {} or {"id": "<sign-in id>"}` (the check, also for `{"id": null}`) and `the body must be {"interval_mins": <minutes or null>}` (the settings, also for `{}`) |
| 404 | `sign_in_not_found` | `no sign-in by that id` |
| 400 | `invalid_interval` | `The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.` |
| 500 | `io_error` | `The sign-in settings could not be saved.` |
| 503 | `sign_ins_unavailable` | `the sign-in service is not connected` (a router built with no service, which only a test builds) |

**The event.** `{"type": "sign_ins_updated", "data": {}}` carries nothing: a client that hears it reads `GET /v1/sign-ins`. It is published only when the overview a client would read changed: a state, `checking`, a sentence, a time or the settings. A check that finds what was found before publishes nothing of its own: only the `checking` flag going on and off is a change. This build raises `PROTOCOL` to 11 for it.

**The client.** The `smithagents-client` crate's `Client` has three calls:

- `sign_ins()` is `GET /v1/sign-ins`.
- `check_sign_ins(id)` is `POST /v1/sign-ins/check` (`None` is every row). It answers once the daemon has accepted it, not when the checks end: read the overview after the event.
- `set_sign_in_interval(interval_mins)` is `PUT /v1/sign-ins/settings` (`None` is only when asked).

## Under cargo

Tests never run a real `claude`, `agy`, `codex`, `gh` or vault: a real run spends money or signs a person in. A test daemon is given `--claude-bin` with the tree's `fake-claude` (and `no_agy_or_codex` for the other two programs), or no `--claude-bin` and the guard of [under cargo](agent-programs.md#under-cargo), under which no `claude` runs and the Claude Code row says why. The check's stand-in answers `auth` before it records anything of a turn, so a check never overwrites what a test reads after one. Its settings, read from the environment of the test:

- `FAKE_CLAUDE_AUTH_LOG`: each `auth` run appends its arguments, one line.
- `FAKE_CLAUDE_AUTH_ENV_NAMES_FILE`: overwritten with the names (never the values) of the check's environment, sorted.
- `FAKE_CLAUDE_AUTH_STATUS_FILE`: printed on standard output; nothing when unset.
- `FAKE_CLAUDE_AUTH_STATUS_EXIT`: its exit code, 0 by default.
- `FAKE_CLAUDE_AUTH_SLEEP`, `FAKE_CLAUDE_AUTH_CHILD_PID_FILE` and `FAKE_CLAUDE_AUTH_HOLD_FILE`: wait first, so a test can see a check under way, or ended with its process group.

It always writes a marker on standard error, which the daemon never reads. A plugin's check is tested with `fake-vault` and `fake-gh`, whose call logs never hold `login` or `logout`. Tests use made-up accounts only (`owner@example.com`, `Example Org`, `max`).

## Every sentence

`PROGRAM` is the program's name, `NAME` a row's name, `METHOD` one of the six words of [Claude Code's check](#claude-codes-check), `N` an exit status, `KEY` a secret's key, `SENTENCE` the sentence of the thing named, `MESSAGE` a plugin's own text.

| Case | Text |
| --- | --- |
| agents, set for the machine, no variable assigned (`signed_in`) | `Not assigned: the agents use the PROGRAM sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.` |
| agents, `signed_out`, no variable assigned | `Claude Code is not signed in on the machine the daemon runs on.` |
| agents, `signed_out`, a variable assigned | `Claude Code does not sign in with the variables assigned in Secrets.` |
| agents, `other_sign_in` | `Claude Code, run as the agents, signs in with METHOD, not with the sign-in assigned to them.` |
| agents, an answer not read, a signal, too much output | `Claude Code's sign-in status could not be read.` |
| agents, another exit status | `Claude Code's sign-in status failed (exit status N).` |
| agents, no answer in time | `Claude Code did not answer within 10 s.` |
| agents, the file not found | `Claude Code was not found on the machine the daemon runs on.` |
| agents, a variable of Claude Code's does not resolve | `The assigned sign-in cannot be read: NAME (SENTENCE); NAME (SENTENCE).` |
| agents, the environment cannot be put together | `The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.` |
| agents, Claude Code turned off | `Claude Code is turned off on this runtime (its plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is turned on again.` |
| agents, Claude Code cannot run (not found by flag, too old, unsupported, or the guard) | the sentence of [every sentence](agent-programs.md#every-sentence) for that state; a file not found is the `was not found` sentence above |
| agents, a program this daemon cannot run | `This daemon cannot run agy yet.` / `This daemon cannot run Codex yet.` |
| plugin, the service refused it | `NAME refused the sign-in: MESSAGE` |
| plugin, several secrets not `ok` | `KEY: SENTENCE; KEY: SENTENCE` |
| provider, nothing points at it | `Nothing points at NAME yet.` |
| declared check, `signed_out_exit` | `NAME is not signed in` |
| declared check, another exit status | `NAME's check failed (exit status N)` |
| declared check, no answer in time | `NAME's check did not answer within 10 s` |
| declared check, the file not found | `NAME needs LABEL (COMMAND): not installed` |
| declared check, an `env` secret that does not resolve | `NAME is not set up: SENTENCE` |
| 400 `bad_request` (the check) | `the body must be {} or {"id": "<sign-in id>"}` |
| 400 `bad_request` (the settings) | `the body must be {"interval_mins": <minutes or null>}` |
| 404 `sign_in_not_found` | `no sign-in by that id` |
| 400 `invalid_interval` | `The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.` |
| 500 `io_error` | `The sign-in settings could not be saved.` |
| 503 `sign_ins_unavailable` | `the sign-in service is not connected` |
| the daemon's log, for each check | `a sign-in was checked`, with the row's id and one word |

A row's `signed_in` says a sign-in is set. None of these sentences says a sign-in was verified with a service, and none can: the check asks the program (or the command), never the service.

## Not built yet

- **The assignment of a sign-in to a program's agents:** a program's own sign-in folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`) and a token or key kept in Secrets and picked as the program's sign-in, with its label and date. Until then `choice` is `machine`, and `folder`, `label` and `assigned_on` are `null`. A variable in `[agent_env]` still reaches the agents and the check, as [each program's sign-in](agent-programs.md#each-programs-sign-in) says.
- **The hold of an assigned sign-in** (the later plan's): the checks and turns of an ASSIGNED sign-in set and lift [the program hold](agent-programs.md#when-a-program-keeps-refusing) (built; it holds a program after a refusal at a turn and is shown by `GET /v1/programs`) with reasons of their own, and fill `hold` from it, and set `last_turn` from each turn's reading. In this build the service neither sets nor reads the program hold: `hold` is `null` even while the program is held, `last_turn` is `null` because no turn is read, and filling them is that plan's first step.
- **The sign-out route.** A person signs out with the row's `sign_out`, in a terminal on the daemon's machine.
- **The Codex and agy checks.** Codex's `codex login status` and agy's `/usage` are built with their adapters; their rows say `This daemon cannot run Codex yet.` and `This daemon cannot run agy yet.` until then.
- **The app's screens.** The app does not read the sign-ins, the event or the interval yet. Until it does, read `GET /v1/sign-ins` and call `POST /v1/sign-ins/check` and `PUT /v1/sign-ins/settings` (or the client's three calls).
