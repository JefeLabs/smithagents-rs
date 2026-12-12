# Sign-ins

A **sign-in** is one thing a runtime's daemon is signed in to, or uses a sign-in for: the agents of one agent program, one secrets provider, or one plugin that sends a credential to its service. The daemon of each runtime keeps its own list of them, says where each stands, and looks again on a schedule. This guide says how, for the part that is built: the daemon's side, which includes giving each program's agents the sign-in of their own, holding a program whose sign-in fails, and signing out; and the app's, which shows each runtime's sign-ins, signs in and out, assigns, and says when a program is held ([in the app](#in-the-app)).

Contents: [what a sign-in is](#what-a-sign-in-is), [the rows](#the-rows), [the assignment](#the-assignment), [several subscriptions, step by step](#several-subscriptions-step-by-step), [in the app](#in-the-app), [Claude Code's check](#claude-codes-check), [a plugin's or provider's check](#a-plugins-or-providers-check), [agy and Codex](#agy-and-codex), [when checks run](#when-checks-run), [when a program's sign-in fails](#when-a-programs-sign-in-fails), [signing in](#signing-in), [signing out](#signing-out), [the folder is in the daemon's home](#the-folder-is-in-the-daemons-home), [what is kept and what never is](#what-is-kept-and-what-never-is), [routes, the event and the client](#routes-the-event-and-the-client), [going back](#going-back), [under cargo](#under-cargo), [every sentence](#every-sentence), [not built yet](#not-built-yet).

## What a sign-in is

- **One row per thing, not per secret.** A row is one of: **agents**, the agents of one agent program ([agent programs](agent-programs.md)); **provider**, a plugin that fills the secrets role (a vault, say; see [providers](plugins.md#secrets)); **plugin**, a plugin that is not a provider and sends a credential to its service. A fourth kind, `app`, is for a sign-in the app itself holds; a daemon never sends one.
- **The id says which.** `agents:claude_code`, `agents:agy`, `agents:codex`, `provider:PLUGIN_ID`, `plugin:PLUGIN_ID`.
- **A sign-in is a pointer, never a credential.** The daemon keeps no token, key or login. A sign-in is an environment variable's name, a command, a provider's reference, or a program's own login kept where the program keeps it. What the daemon holds of a sign-in is a state and a sentence, in memory.
- **Each runtime's daemon has its own.** The daemon of a runtime lists and checks the sign-ins of that runtime's machine and its own settings. Nothing is shared or added up across runtimes.
- **The six states.** `state` is one of these, and the worst comes first:

| State | Meaning |
| --- | --- |
| `refused` | The service refused it. For a plugin: it needs a sign-in and names nothing missing, so the service said no. For an agents row: a turn of the program was refused, and the program is held for it ([when a program's sign-in fails](#when-a-programs-sign-in-fails)). |
| `signed_out` | The last check found it not signed in, or the program is held for that, or the sign-in assigned to it cannot be found in Secrets. |
| `other_sign_in` | The agents run with another credential than the one assigned to them: a check or a turn found it. |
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
- A host plugin's row (GitHub's, for one) is also the sign-in git is given for the hosts it holds: a clone from Settings or a repository's record, and a container agent's clone and Deliver changes when [container_git] has no token for that host ([where the sign-in goes](hosts.md#where-the-sign-in-goes-and-does-not)).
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

- **What `agents` holds.**
  - `choice` is `machine`, `own_folder` or `secrets` ([the assignment](#the-assignment)).
  - `variables` are the sign-in variables `[agent_env]` names for that program (sorted).
  - `folder` is the daemon's own sign-in folder, an absolute path on the daemon's machine, with `own_folder` only; `null` otherwise. A folder behind an `[agent_env]` pointer is a resolved value and is never shown.
  - `label` and `assigned_on` are what the person kept, `null` when none.
  - `auth_method`, `account`, `ends_at` and `ends_by` are what Claude Code's last check read, and `null` for agy and Codex. `ends_by` is `login` (Claude Code's `loginExpiresAt`, or the end a turn reported) or `token_year` (see [the label, the date and when it ends](#the-label-the-date-and-when-it-ends)).
  - `last_turn` is what the program's last turn showed of its sign-in, `{"at": TIME, "found": WORD}`, with `found` one of `assigned`, `ran`, `other`, `refused`, `not_sign_in` and `nothing` ([when a program's sign-in fails](#when-a-programs-sign-in-fails)). It is kept in the daemon's memory only: `null` after a restart, and until a turn of the program ended.
  - `hold` is `{"reason": WORD, "since": TIME}` while [the program hold](agent-programs.md#when-a-program-keeps-refusing) holds the program, whatever the reason (`limit` and `failing` too), and `null` while it does not. A reason this build does not know reads `unrecognised`, never `null`.
  - **The row's state is the worse of its last check and its hold.** A hold of `refused`, `account_on_hold` or `organization` reads `refused`; `signed_out` and `gone` read `signed_out`; `other_sign_in` reads `other_sign_in`; `limit`, `failing` and a reason this build does not know change nothing. So an interval check that finds `signed_in` while a turn's refusal stands leaves the row `refused`. A program this daemon cannot run keeps saying so on its row, whatever hold it has.
- **Every member is always sent**, `null` when empty, except a sign-out's `help`, which is left out when there is none. A reader that does not know a member ignores it.

## The assignment

Each runtime's daemon keeps one assignment for each agent program: which sign-in that program's agents use. Nothing is shared or added up across runtimes: another runtime's daemon has its own. A Workspace groups runtimes, so what a Workspace "has" is each of its runtimes' assignments, one per daemon. An assignment is one of three choices:

| `choice` | What the agents' processes get | Who keeps the credential |
| --- | --- | --- |
| `machine` (the default) | The sign-in variables `[agent_env]` names, if it names any (the row lists them in `variables` and the choice stays `machine`: they are used, and are not an assignment the daemon keeps); else whatever the program finds where the daemon runs, the user's default folder and login, which every daemon of that user on that machine without a sign-in of its own shares | The program, in the user's default folder; or whatever the pointer reads |
| `own_folder` | The daemon adds the program's own folder to the agents' environment: `CLAUDE_CONFIG_DIR=<home>/claude-config` for Claude Code, `CODEX_HOME=<home>/codex-home` for Codex | The program, in that folder |
| `secrets` | The sign-in variables `[agent_env]` names, such as a `CLAUDE_CODE_OAUTH_TOKEN` that `claude setup-token` made, behind a pointer; the daemon adds nothing | Wherever the pointer reads it: a command, a provider, a variable |

- **agy has no folder of its own to give.** It keeps its login for the whole user, so `own_folder` for agy is refused with 409 `own_folder_not_offered`; a Gemini API key (`GEMINI_API_KEY` in `[agent_env]`, assigned as `secrets`) is the way to give two runtimes of one user different agy sign-ins. This build runs Claude Code only: an assignment for Codex or agy is kept, its folder made, its row shown, and nothing of theirs runs ([agy and Codex](#agy-and-codex)).
- **The recommended choice for Claude Code is `own_folder`.** It takes two steps, needs no pointer or vault, is the same on every machine, and Claude Code keeps and renews its own login in that folder. A token (`secrets`) is for where nobody can run a login, or when a login that lasts a year without renewal matters more.
- **With either assignment, none of the program's own sign-in variables that the daemon's environment holds reaches its agents** ([the agent's environment](plugins.md#the-agents-environment)): with `own_folder` because the folder variable is in the environment the daemon gives them, with `secrets` because `[agent_env]` names one.
- **The own folder is made by the daemon and left alone.** `<home>/claude-config/` or `<home>/codex-home/`, mode 0700, made each time the choice `own_folder` is sent. The daemon never reads, writes, copies or removes anything inside it: the program writes its login there. It stays when the choice changes. A path that exists and is not a folder, or is a link, is not used: the answer is 500 `io_error` with `This daemon's sign-in folder could not be made.` and nothing is kept.
- **What agents with their own folder stop reading.** As Claude Code's documentation says, `CLAUDE_CONFIG_DIR` replaces `~/.claude` and `~/.claude.json` for them. So the user's own Claude Code settings, `CLAUDE.md`, plugins, skills, commands, subagents, auto memory and personal MCP servers are not read by these agents, who start from an empty folder. What a repository keeps in its own `.claude/` and `.mcp.json`, and managed settings, still apply. To give them a `settings.json` or a `CLAUDE.md`, copy it into the folder yourself; the daemon copies nothing. Codex's own folder likewise holds `config.toml`, sessions and skills, so its agents would start from an empty folder too.
- **Changing to or from `own_folder` moves that program's sessions.** A session made under one folder cannot be resumed under the other (Claude Code keeps its `projects/` in the folder, Codex its `sessions/`). So the change forgets the program's CLI session id for every open agent that runs on the host and not in a sandbox (their chats in SmithAgents are kept), and the next message of each starts a new session. It is refused with 409 `turn_in_progress` while a turn, a start, a polish pass or the close of one of that program's agents is under way, and then nothing changes and nothing is forgotten. While the change is made, a message to one of those agents is refused with `turn_in_progress` (send it again once the change is done), and an intent's start and a polish pass wait, then go on. The record and the forgotten sessions are one step: a failed save forgets nothing. A change of the label or the date alone, and a change between `machine` and `secrets`, forgets nothing and is never refused for a turn that is running.
- **A container agent or a sandboxed agent is left alone by it.** A container agent's session lives in its own volume, which a change of this machine's sign-in folder never touches, so the change neither waits for it nor forgets its session. A sandboxed agent keeps its sessions in its sandbox and signs in with a variable the sandbox carries, never with this machine's sign-in folder or login, so the change neither waits for it nor forgets its session either. A container agent is given none of the daemon's own environment and never the program's own folder (the folder variable names a path of the daemon's machine): only the variables `[agent_env]` names for its program, so a container agent whose program's sign-in is the machine's own or `own_folder`, and which `[agent_env]` gives no token, is refused with `container_sign_in_needs_token`, whatever the daemon's own environment holds. Its turns are never told to the sign-in service ([when a program's sign-in fails](#when-a-programs-sign-in-fails)).
- **The choice is kept once it is made.** `own_folder` and `secrets` are set only by `PUT /v1/sign-ins/agents/{program}` ([the routes](#routes-the-event-and-the-client)). With `machine`, sign-in variables written into `[agent_env]` are used as they always were, and the row lists them in `variables`. With `secrets`, an assignment that disappears (the pointer removed in Secrets, or the file edited) does not fall back to the machine's sign-in: the row reads `signed_out`, the program is held with the reason `gone`, and no turn of that program runs until a sign-in is assigned again or the machine's own is chosen. A runtime whose owner gave a program an account of its own never runs that program on another one without a word.
- **`PUT` refuses `own_folder` while `[agent_env]` names one of the program's sign-in variables** (409 `sign_in_assigned_in_file`, naming the variable), when the choice moves to it. `machine` is accepted either way. `secrets` while the file names none is accepted and holds the program as `gone` until a pointer is set, so no step of a change leaves the agents on the machine's sign-in. If `[agent_env]` gains a sign-in variable by hand while the choice is `own_folder`, both are in effect and the program's own precedence lets the variable win over the folder's login: Claude Code's check then reads `other_sign_in`.

### The label, the date and when it ends

- **A label** is a name the person gives the assignment ("Max (personal)"), because nothing a program documents promises to name the account. It is 1 to 60 characters after trimming, on one line, with no control character, and holds none of `sk-ant-`, `sk-proj-`, `sk-svcacct-` and no word starting `AIza` (a pasted token or key). It is never logged, never in an error and never printed by the daemon's types.
- **The date** `assigned_on` is `YYYY-MM-DD`, not after today on the daemon's clock. A body that sends `null` for it keeps the stored date when the choice stays the same (a change of the label alone keeps it), and records today when the choice changes; a date that is sent is kept as sent. A `null` label is no label: it clears the one that was kept.
- **When it ends** (Claude Code only). A login ends at Claude Code's `loginExpiresAt` (or the end a turn reported): `ends_by` is `login`. A token assigned as `CLAUDE_CODE_OAUTH_TOKEN` that the check reads as `oauth_token` ends 365 days after `assigned_on` (when one is kept): `ends_by` is `token_year`, an "about" for the app to show, and only when the check read no login end. Codex's and agy's rows say nothing of an end.
- **The account** (Claude Code only) is what the check read under `email`, `orgName` and `subscriptionType` ([Claude Code's check](#claude-codes-check)). It is held in memory, replaced by each check and dropped when the assignment changes, and sent only by `GET /v1/sign-ins`.

## Several subscriptions, step by step

The same steps for every runtime, since each runtime's daemon keeps its own assignment: two runtimes on this computer (each has a home of its own, so `<home>/claude-config/` is not shared), and a runtime on another machine over SSH. Each step says what to press in Sign-ins first ([in the app](#in-the-app)), then the route it sends, which is what a client calls (`assign_agents`, `check_sign_ins` and `sign_agents_out`, [the client](#routes-the-event-and-the-client)). Sign-ins is about the runtime the app shows: to work on another runtime's, show that runtime first (the Runtime selector under the Workspace's button).

1. **A runtime on this computer, with its own folder.** In Settings, Sign-ins, on Claude Code's row, press **Assign…**, choose *This runtime's own sign-in folder*, give the label `Max (personal)` and press **Save**. The app sends `PUT /v1/sign-ins/agents/claude_code` with `{"choice": "own_folder", "label": "Max (personal)", "assigned_on": null}`. The daemon makes `<home>/claude-config/`, keeps the choice and checks the row at once. The row reads `Signed out` with `This daemon's own Claude Code folder has no login yet.`; its `sign_in` says what to run: `claude auth login` with `env` `{"CLAUDE_CONFIG_DIR": "/path/to/home/claude-config"}`. Press **Sign in**: the row shows `In a terminal on this computer, run:` and the line `CLAUDE_CONFIG_DIR=/path/to/home/claude-config claude auth login`, with **Copy**. Run it in a terminal on this computer and sign in, in the browser, with that subscription's account. Then press **Check now** (`POST /v1/sign-ins/check` with `{"id": "agents:claude_code"}`): the daemon runs `claude auth status --json` with the agents' environment, and the row reads `Signed in` (`signed_in`, with `auth_method` `claude.ai`, `ends_at` and, when Claude Code names it, the account beside the label).
2. **A second runtime on this computer.** The same, in its own home: show that runtime, and press the same buttons. It is another daemon with another folder. Claude Code keys each login to its folder, so neither daemon's agents sign in with the other's. Both daemons run as the same user, so see [the folder is in the daemon's home](#the-folder-is-in-the-daemons-home).
3. **A runtime on another machine over SSH.** Show that runtime. The same, in a terminal on that machine: **Sign in** says `In a terminal, run ssh dev@build.example, then:` (with a port, `In a terminal, run ssh -p 2222 dev@build.example, then:`) and the line to run there; the folder is on that machine. Where there is no browser, Claude Code's login prints an address to open on another computer and asks for the code it then shows. Or a token: run `claude setup-token` on a computer with a browser, signed in with that account; keep the token on that machine where only its user can read it (a password manager's command, or a file of mode 0600). Press **Assign…**, choose *A token from claude setup-token*, give the label `Max (work)`, the day the token was made in **Made on** (`2026-12-01`), and a **Points to** (a variable of that daemon or a provider; a command pointer is written by hand, such as `CLAUDE_CODE_OAUTH_TOKEN = { command = ["cat", "/path/to/claude-token"] }` under `[agent_env]` in that runtime's `secrets.toml`). **Save** sends `PUT` with `{"choice": "secrets", "label": "Max (work)", "assigned_on": "2026-12-01"}` first, then writes the pointer in Secrets ([assigning](#assigning-changing-keeping-and-renewing) says the order). Before it is kept, a pointer written by hand shows on the row as in use and not kept (`variables` lists `CLAUDE_CODE_OAUTH_TOKEN` with the choice `machine`): **Keep it** sends the `PUT`. Then press **Check now**: `auth_method` is `oauth_token`.
4. **Codex, on each runtime.** The same steps on Codex's row: its `sign_in` is `codex login -c cli_auth_credentials_store=file` with `env` `{"CODEX_HOME": "/path/to/home/codex-home"}`, shown by **Sign in** as `CODEX_HOME=/path/to/home/codex-home codex login -c cli_auth_credentials_store=file`. This build cannot run Codex, so its row stays `This daemon cannot run Codex yet.` and no check is made ([agy and Codex](#agy-and-codex)).
5. **agy, on each runtime.** agy's login is one per user of the machine, in the system's keyring, so two runtimes of one user cannot use two Google accounts through it. Give each runtime its own `GEMINI_API_KEY` in Secrets and assign it (**Assign…**, *A Gemini API key (GEMINI_API_KEY)*, which sends `secrets`), or run one of them as another user, on another machine or in a container.

**What stops one runtime's agents from using another's subscription.**

- *Inherited variables.* Every daemon the app starts on this computer gets the app's environment. With an assignment, none of that program's sign-in variables of that environment reaches its agents, so a token exported for one cannot reach another.
- *The user's default folder* (`~/.claude`, one per user). With `own_folder`, Claude Code never looks at it. With a token, its stored login is outranked by the token, but the folder's `settings.json` still applies: an `env` block or an `apiKeyHelper` there outranks the token. The check sees it (`authMethod` `api_key` or `api_key_helper` where `oauth_token` was expected) and so does each turn (`apiKeySource`); both read `other_sign_in`, which holds the program. That is why `own_folder` is the recommended choice on a computer where Claude Code is also used by hand.
- *A repository's settings.* A repository's `.claude/settings.json` can set `apiKeyHelper` or `ANTHROPIC_API_KEY` for every agent working in it. The check runs in the daemon's home and cannot see it; a turn's `apiKeySource` can, and holds the program after that turn.
- *A missing assignment is never a fallback* (above).
- *A runtime without an assignment shares the machine's sign-in.* The row says `Not assigned` so this is never a surprise.

**What the daemon can and cannot show.** It can show what is assigned; that Claude Code, run with the agents' environment, says it is signed in, with which method and, with `own_folder`, which folder; the account Claude Code names, when it names one; when a stored login ends; that a turn used a subscription and not an API key, when the turn says so; and that a turn was refused. It cannot show which account a sign-in belongs to when Claude Code does not name it (the label is then the person's word only), that a token is still accepted before a turn uses it, that two runtimes' pointers lead to two different tokens, or a bearer token or a cloud credential that a repository's settings set (both read as `apiKeySource: none`).

Every agent of one daemon uses that daemon's assignment for its program: there is no sign-in per agent.

## In the app

The app shows the sign-ins of the runtime it shows, and of no other: a sign-in belongs to that runtime's daemon, so every sentence says "this runtime". The second line of the popover and the first of the Settings section say which, as `Runtime: This computer` or `Runtime: dev@build.example`. A switch of Workspace or of runtime drops what was shown, and the sign-ins of the runtime then shown are read when its link connects. A program held on a runtime that is not the shown one shows nothing until that runtime is shown again; the app reads one runtime's overview at a time.

**Nothing changes before the daemon says so.** A press sends a request; the rows change when the overview the app reads after the daemon's answer arrives, never before. The daemon's own sentences (a row's message, its help, an account's fields, a label) are shown as they come, on one line and cut when very long; the app adds only the words below. A command that outlasts the app's command timeout says `The daemon is still working on it: the row changes when it is done.` under its row (Check now, Sign out and Try again); after Check all or a form's Save, whether the Save sent one request or several, the line is `The daemon is still working on it: the rows change when it is done.`: the daemon goes on, and the rows change when it is done. A change of Check every that outlasts the timeout says `The daemon did not answer` under Check all instead.

**While the app is not connected**, the card has no Sign-ins button, the popover and the section say `Not connected to the daemon` and draw no row, and every control that asks the daemon is disabled (the popover's **Settings…**, which only goes to Settings, stays). Before the daemon has said anything the popover and the section say `The daemon has not said what it is signed in to yet.` in place of the rows.

### The card

- **The Sign-ins button** sits after the runtime's line (or after the Runtime selector), in the card's frame, and is a sibling of the runtime's line, outside it: resting the pointer on it opens neither popover, and opening its popover closes the runtime's. It reads `2 signed out` in the warning tone while any row counts as signed out ([the six states](#what-a-sign-in-is): `refused`, `signed_out` and `other_sign_in`), `Signed in` while every row is signed in, and `Sign-ins` otherwise (a row that cannot tell or is not checked, or no row). Its accessible names are `Sign-ins: 2 signed out`, `Sign-ins: all signed in` and `Sign-ins`. It is not drawn while the app is not connected or before the daemon has said anything.
- **The compact card has no button.** While any row counts as signed out, the count ends the name of the marker that carries the runtime and its popover, as `Workspace Studio, Runtime: This computer, connected, 2 signed out`; with two runtimes, the runtime's own marker is named `Runtime: This computer, connected, 2 signed out`. The expanded card's names carry no count, since the button says it.
- **The label on the runtime's line.** While the default program's agents row has a label, the card's runtime line reads `Runtime: This computer · Max (personal)`. The runtime's info popover keeps its first line plain, `Runtime: This computer`.
- **A held program.** While a program is held by its sign-in and an intent of that program is Queued, the runtime's line carries the held mark, as for a limits hold, and its names end `, queue held` ([the runtime's popover](limits.md#what-the-app-shows) says which line shows).

### The popover

The button opens a popover, which a press outside closes (except on the button, which closes it itself) and Escape closes too; while a Sign out question is open in it, Escape closes the question first. Top to bottom it holds `Sign-ins`, the runtime's line, one **held line** for each program held by its sign-in, the rows, **Check all** and **Settings…** (which closes the popover and shows Settings, Sign-ins).

- **A held line** has the held mark in the warning tone and reads `Claude Code's agents wait until its sign-in is fixed.` (agy's, Codex's likewise). It shows for the six reasons a sign-in sets (`refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in`, `gone`), never for `limit`, `failing` or a reason this build does not know.
- **A row** has its name (`Claude Code · Max (personal)` when the program has a label; else the row's own name, such as `GitHub`), then its state with a mark in the state's tone and how long ago it was checked, then the lines that apply, each as the daemon or the app says it, then its buttons. The state words and tones: `Signed in` (ok), `Signed out` (warning), `Refused` and `Another sign-in` (error), `Cannot tell` and `Not checked` (neutral), and `Checking…` (neutral) in place of the word while a check runs. The time reads `checked 12 s ago`, `checked 4 min ago`, `checked 3 h ago`, `checked 1 day ago`, `checked 2 days ago` and `never checked`.
- **The lines of a row**, in this order, each only when it applies:

| Line | Text |
| --- | --- |
| the daemon's sentence | as it comes ([every sentence](#every-sentence)) |
| the account (Claude Code, once a check read one) | `Account: owner@example.com · Example Org · max`, the fields present, in that order |
| the assignment | `Assigned: this runtime's own Claude Code folder`; `Assigned: a token in Secrets (CLAUDE_CODE_OAUTH_TOKEN)` (the kind is named only when exactly one sign-in variable is, as `a token`, `an OpenAI API key`, `a Gemini API key`, `an API key`; two or more read `Assigned: sign-in variables in Secrets (NAME, NAME)`); `Assigned, but gone from Secrets`; `Not assigned: the machine's own sign-in`; and for variables in use and not kept, `In Secrets (CLAUDE_CODE_OAUTH_TOKEN), not kept: if it is removed there, Claude Code uses the machine's own sign-in.` |
| when it ends | for a token, `Token made on 1 Dec 2026; it ends about 1 Dec 2027.` (or `The token ends about 1 Dec 2027.` with no date kept), then `The token ends about 1 Dec 2027. Renew it before then.` in the last 30 days and `The token was made over a year ago and has likely ended. Renew it.` after; for a login, `The login ends by 20 Dec 2026, perhaps up to three days earlier.` with ` Sign in again before then.` in the last 10 days; for a token with no date, `When the token was made is not known. Renew… lets you say.` |
| the last turn | `The last turn, Dec 7 at 9:12 AM, signed in.` (the machine's own sign-in, no variable), `The last turn, Dec 7 at 9:12 AM, used the assigned sign-in.`, `The last turn, Dec 7 at 9:12 AM, ran, so Claude Code is signed in. It does not say with which account.`, `The last turn, Dec 7 at 9:12 AM, failed for another reason than the sign-in. Its chat shows Claude Code's message.` and `The last turn, Dec 7 at 9:12 AM, did not say which sign-in it used or why it failed, so the daemon cannot tell whether it used the assigned one. This version of Claude Code may not print it.` A turn that found another sign-in or a refusal is told by the state and the held line, not here |
| agy's row | `Google's Antigravity FAQ says that running agy inside another application is not supported on consumer plans. A Gemini API key (GEMINI_API_KEY in Secrets) keeps within it.` |
| a program being tried again | `Claude Code is being tried again with one intent.`, after Try again, until the row's hold or its last turn changes |

- **A row's buttons**: **Check now** (`Checking…` while it runs) on every row; **Sign in** while the row is not `Signed in` and has a way to sign in; **Sign out** where the row has one; **Try again** on the program's row while its hold is `refused`, `account_on_hold` or `organization`. In Settings a program's row also has **Assign…** or **Change…**, **Keep it** and **Renew…** ([assigning](#assigning-changing-keeping-and-renewing)); the popover shows the assignment line and its **Settings…** button.

### Settings, Sign-ins

A section of Settings of its own, between Agent defaults and Secrets. It holds, top to bottom: `Runtime: This computer`; `What this runtime's daemon is signed in to. SmithAgents keeps no credential: each sign-in is kept by the program it was made with, or found through a pointer in Secrets.`; **Check every**, a menu of `5 minutes`, `15 minutes`, `30 minutes`, `1 hour`, `4 hours`, `24 hours` and `Only when asked`, the daemon's own choice (shown as `Unavailable` while the daemon has not said), with the note `Checks spend nothing: the daemon never runs an agent's turn to check.`; **Check all** (`Checking…` while it runs; a refusal of it or of the interval shows under it, as the daemon says it); then the held lines, then the rows in two groups, `Agents` and `Plugins and providers`, which says `No plugin needs a sign-in.` when there is none. Each row is drawn as in the popover. The section reads the overview again each time it comes into view while connected: one in view from the start asks nothing, the connect having read it.

### Sign in

**Sign in** opens a panel under the row (a second press closes it); the app never signs in, so it shows what to do.

- **A command.** The sentence above it says where to run it: `In a terminal on this computer, run:`; for a runtime over SSH, `In a terminal, run ssh dev@build.example, then:` and, with a port, `In a terminal, run ssh -p 2222 dev@build.example, then:`. Under it, the command as a person types it, in the monospace face: each `env` entry as `NAME=value`, then the arguments, each quoted for a POSIX shell (as it is when it holds only letters, digits and `_./:@%+=,-`, else in single quotes), such as `CLAUDE_CONFIG_DIR=/path/to/home/claude-config claude auth login`, and with a space in the folder `CLAUDE_CONFIG_DIR='/path/to/my home/claude-config' claude auth login`, so a copy never signs in the machine's own folder. **Copy** puts that line on the clipboard. A command whose variable name is not a shell variable's is not shown. Then the daemon's help, if it has any, and `Then Check now.`
- **Above the command**, for Claude Code or Codex on the runtime's own folder, `Sign in with the account of the subscription this runtime's agents should use. If no browser opens there, copy the address it shows into a browser here, and paste back the code it gives you.`; for agy, `Run agy once in that terminal and sign in with Google when it asks, then quit it. agy has no login command.`
- **A token or a key** (`how` is `token`) has no command. Claude Code's token says `On a computer with a browser, run claude setup-token and sign in with the account of the subscription these agents should use. It prints a token that lasts a year.`, `Keep the token where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself.`, `Point CLAUDE_CODE_OAUTH_TOKEN at it: in Settings, Secrets for a variable or a provider, or by hand in secrets.toml under [agent_env] for a command.` and `Then Check now.`; Codex's key and agy's key say the same with `Create an API key for these agents in your OpenAI account's API settings. It is billed at API prices, not by your ChatGPT plan.` and `Create a Gemini API key for these agents in Google AI Studio. It is billed by AI Studio, not by your Google AI plan.`, and end with `Then send a message: codex login status does not check a key, and the first turn says whether it works.` and `Then send a message: agy's check does not see a key, and the first turn says whether it works.` **Open Settings, Secrets** is under them. Claude Code's other token variables (`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`) say `Set where it points in Settings, Secrets.`, as a row whose `how` is `secrets` does.

### Sign out

- **A runtime's own folder** (the one sign-out the daemon runs): **Sign out** opens a question under the row, never a window of its own: `Sign this runtime's Claude Code agents out?` and `Claude Code forgets the login kept in this runtime's own folder. Its queued intents wait until you sign in again.`, with **Sign out** and **Cancel**. Cancel has the focus when it opens, Enter on it cancels, Escape cancels, and Enter on **Sign out** does nothing; however the question closes, the focus goes back to the row's **Sign out**. The row then reads `Signed out` once the daemon says so, and the program is held `signed_out` while something is assigned.
- **Every other sign-out is a command shown, never run** (`by_daemon` is false): `To sign Claude Code out, run on this computer:` (over SSH, `To sign Claude Code out, in a terminal, run ssh dev@build.example, then:`), the command, and `That signs out your own Claude Code there, and every runtime there without a sign-in of its own. Then Check now.` A plugin's reads `That signs out every program of yours that uses GitHub CLI there, not only SmithAgents. Then Check now.`; a command with its own folder in `env` ends with `Then Check now.`; agy has no command and says `To sign agy out, run agy there, then type /logout. That signs out agy for your whole user there, every runtime that uses its stored sign-in, and Antigravity's own app.` A token or a key has no sign-out.

### Try again

**Try again** shows on a program's row only for the holds it can lift: `refused`, `account_on_hold` and `organization`. It never shows for `signed_out`, `other_sign_in` or `gone` ([when a program's sign-in fails](#when-a-programs-sign-in-fails) says why), nor for `limit` and `failing`. It sends `POST /v1/programs/{program}/try-again`, and the row then says `Claude Code is being tried again with one intent.` until its hold or its last turn changes.

**Until Settings, Agent defaults, has Try again, Try again for `refused` is in Sign-ins, on the program's row**, also when the program's own sentence names Agent defaults. A `refused` that the program hold set alone reaches the row as `refused` and has Try again there too.

### Assigning, changing, keeping and renewing

These are in Settings, Sign-ins only, on a program's row, where the forms live.

- **Assign…** (the program is on the machine's own sign-in) and **Change…** (it has an assignment) open a form under the row: `Assign a Claude Code sign-in`, `This runtime's Claude Code agents use the account you sign in with here. Other runtimes and programs are not changed.`, then **How**, a **Label** (placeholder `Max (personal)`), and **Save** and **Cancel**. The choices of How:

| Program | Choices |
| --- | --- |
| Claude Code | `This runtime's own sign-in folder`, `A token from claude setup-token`, `The machine's own sign-in` |
| Codex | `This runtime's own Codex folder`, `An OpenAI API key (CODEX_API_KEY)`, `The machine's own sign-in` |
| agy | `A Gemini API key (GEMINI_API_KEY)`, `The machine's own sign-in` |

  The form starts on the row's own choice, else the program's first, with the row's label (and a token's date). Under the chosen choice it says what it means: for the machine's, `Shared with every runtime on that machine that has no sign-in of its own.` (and agy's FAQ sentence); for an own folder, where the login is kept (`claude-config in the daemon's home folder` until the daemon has made the folder, then its path), that these agents do not use your own settings, plugins, skills, memory or connected servers, and that `Each agent's next message starts a new Claude Code session: what the agents remember of earlier turns stays with the folder they used before. Their chats are kept.` (also when the row leaves its own folder); for a token or a key, **Points to** and its field, with the Secrets section's notes (a command is written in secrets.toml on the daemon's machine, and over SSH the variables set for the app do not reach that daemon). **Made on** is Claude Code's token's only. A form never takes a secret's value: it sends a choice and a pointer.
- **The order of the calls.** The form makes one or more requests, in an order that never leaves the program on another sign-in than one that exists. A token or a key sends the choice `secrets` first, with the label and the date, then writes the variable. Leaving sign-in variables sends `secrets` first when they are not kept, then removes each variable from Secrets, then sends the new choice; under the form, `Save removes CLAUDE_CODE_OAUTH_TOKEN from Secrets.` says which. A removal answered `variable_not_found` counts as done. Every request resends the label and the date the row has, unless the form changes them: a label left empty clears it.
- **A change that stops part way** (a refusal on the second request, or one of several removals) says `Part of the change was made, not all of it. Save again to finish it.` under the daemon's sentence and keeps what was typed. **Save** again works the calls out from the overviews as they are then, so it finishes the change. **A switch of Workspace or of runtime can stop a change between two calls**: the program is then waiting, never on another sign-in, and its row says so when the runtime is shown again (`Assigned, but gone from Secrets`, or one variable fewer, with the held line); **Change…** and **Save** finish it. **A link lost while Save waits** does the same, and the form says `The daemon did not answer` (or why its request failed) until the next **Save**: look at the row, which says what was made, and save again. After a timeout the form says `The daemon is still working on it: the rows change when it is done.` While that line stands **Save** stays enabled: pressing it again sends the change again, worked out from the rows as they are then, and a change the daemon has already made changes nothing. That line goes when the rows next change (an overview that reads the same as the one shown changes nothing), and the row then shows what was made; when the daemon made nothing, it can stand until **Save** or **Cancel**.
- **Keep it**, on a program using a variable in Secrets that is not kept, opens a small form of **Label** (and **Made on**, for Claude Code's token) (`Keep it: if it is removed from Secrets, the agents then wait instead of using the machine's own sign-in.`); **Save** sends `secrets` with them. **Renew…**, on Claude Code's token, opens `Renew the token` with the four lines of how to make a new token (those of Sign in's token steps) and **Made on**; **Save** sends `secrets` again with the date asked for and the row's label.

## Claude Code's check

The check runs `claude auth status --json`, and nothing else of Claude Code: never `auth login`, and no turn. It reads a state and never changes one: the daemon runs nothing that signs in, and the only thing it signs out is a program's own folder, when a person asks ([signing out](#signing-out)); it refreshes no token.

**What it runs.**

- **The file** is the one a turn runs (`claude` found as [where a program is found](agent-programs.md#where-a-program-is-found) says, or the `--claude-bin` file). A program that cannot run is not asked: the row says why ([every sentence](#every-sentence)).
- **The environment** is what a turn of Claude Code gets, not a narrower one: the daemon's environment minus every `SMITHAGENTS_SECRET_*` variable, minus Claude Code's own sign-in variables when `[agent_env]` assigns it a sign-in or the choice is `own_folder`, then the variables of `[agent_env]` for Claude Code (another program's are left out and never resolved; one the daemon's own environment holds is kept), `CLAUDE_CONFIG_DIR` set to the daemon's own folder with `own_folder` (the daemon makes the folder first), the binding's `fixed_env`, and `MISE_NOT_FOUND_AUTO_INSTALL=false` ([each program's sign-in](agent-programs.md#each-programs-sign-in)). So the check sees what a turn sees, no more and no less: an assigned variable reaches it, and a `SMITHAGENTS_SECRET_*` variable does not.
- **What it costs.** Each check resolves the whole of Claude Code's `[agent_env]`, as a turn does, with no agent working: a variable that points at a command or a provider that asks its owner to unlock is run again at each check (at the start, at every interval and after the secrets change), no more often than a provider's command runs for one reference ([secrets](plugins.md#secrets): a value is remembered for five minutes). With the default interval, 15 minutes, that is every 15 minutes. "Only when asked", or a longer interval, asks it less often.
- **The place** is the daemon's home folder, with no standard input. Its standard error is dropped, never read.
- **The limits.** At most 10 seconds, and at most 64 KiB of the answer read; a process that is still running then, or when the daemon stops, is ended with its process group.

**What it reads.** The answer must be one JSON object. Five things are read:

- `loggedIn`: when it is `false`, the answer reads as `authMethod: none` does (signed out, at any exit status). When it is `true`, or not a boolean, nothing changes: the exit status and `authMethod` say the rest.
- `authMethod`: one of six spellings, `none`, `claude.ai`, `oauth_token`, `api_key`, `api_key_helper`, `third_party`. Any other spelling is no method.
- `loginExpiresAt`: an RFC 3339 text or an integer of milliseconds since the epoch; anything else is no time. A time read becomes the row's `ends_at`, and `ends_by` is `login`.
- the account: `email` (at most 254 characters), `orgName` (the organization, at most 128) and `subscriptionType` (at most 64), each a text with no control character. A member that breaks its bound is dropped, and so is an empty one; the other members are kept. A member named `organization` is not read.
- `configDirectory`, with `own_folder` only: the folder Claude Code read its login from. Both it and the daemon's own folder are resolved to their canonical paths (so a link or a trailing slash is the same folder) and compared, and the path is then dropped, never kept or logged. A folder that resolves to another folder reads `other_sign_in` (`Claude Code, run as the agents, uses another configuration folder than this daemon's own.`) and holds the program. A path that does not resolve, or that cannot be read, is a failed read and not another folder: it reads `unknown` (`This daemon could not match the configuration folder Claude Code reported with its own, so it cannot say which login it read.`). An answer with no `configDirectory` is not compared. This comparison and the turn's `apiKeySource` rule below are two switches of the service's options, both on; no flag or setting turns either off.

**What is never kept.** Nothing else of the answer is kept: not its paths, not its token members (a token Claude Code prints is never kept), not the answer itself. The answer goes to no log, no event, no answer of the daemon and no database. The account is held in memory and appears only in the answer of `GET /v1/sign-ins`. Standard error is never read. The daemon's own types print the account as `Some(..)` and a run's answer as its length.

**How an end is read.** The first line that applies:

| The check ended with | State | Sentence |
| --- | --- | --- |
| an answer whose `authMethod` is `none` or whose `loggedIn` is `false`, at any exit status | `signed_out` | with `own_folder`, `This daemon's own Claude Code folder has no login yet.`; else `Claude Code is not signed in on the machine the daemon runs on.`; with a sign-in variable in effect, `Claude Code does not sign in with the variables assigned in Secrets.` |
| exit status 1 | `signed_out` | the same three |
| exit status 0 and an answer that reads | the table below | the table below |
| exit status 0 and an answer that is not one JSON object | `unknown` | `Claude Code's sign-in status could not be read.` |
| any other exit status N | `unknown` | `Claude Code's sign-in status failed (exit status N).` |
| no exit status (a signal), too much output, or a process that could not be started or read | `unknown` | `Claude Code's sign-in status could not be read.` |
| a file that was not there | `unknown` | `Claude Code was not found on the machine the daemon runs on.` |
| no end within 10 seconds | `unknown` | `Claude Code did not answer within 10 s.` |

**The expected method.** What the choice and the sign-in variables in effect (Claude Code's names that `[agent_env]` assigns, and that resolved) make Claude Code sign in with is the first that applies:

| In effect | Expected `authMethod` |
| --- | --- |
| the choice `own_folder`, whatever else is in effect (so a token added by hand reads `other_sign_in`) | `claude.ai` |
| one of `CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`, `CLAUDE_CODE_USE_FOUNDRY`, `CLAUDE_CODE_USE_MANTLE`, `CLAUDE_CODE_USE_ANTHROPIC_AWS`, `CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD` (a cloud provider's switch outranks every token below, `ANTHROPIC_AUTH_TOKEN` too) | `third_party` |
| `ANTHROPIC_AUTH_TOKEN` | any |
| `ANTHROPIC_API_KEY` | `api_key` |
| `CLAUDE_CODE_OAUTH_TOKEN` | `oauth_token` |
| `ANTHROPIC_PROFILE`, `ANTHROPIC_FEDERATION_RULE_ID`, `ANTHROPIC_IDENTITY_TOKEN_FILE` or `CLAUDE_CODE_OAUTH_REFRESH_TOKEN` (credentials Claude Code resolves with its own flow, ranked above its stored login) | any |
| `CLAUDE_CONFIG_DIR` alone (named in `[agent_env]`) | `claude.ai` |
| nothing, or anything else | any |

With exit status 0, and an answer that reads:

- **Any method expected:** `signed_in`. With no variable in effect its sentence is the `Not assigned` sentence; with one, none.
- **The method expected is the one read:** `signed_in`, no sentence.
- **Another method read:** `other_sign_in` with `Claude Code, run as the agents, signs in with METHOD, not with the sign-in assigned to them.` METHOD is `nothing`, `a Claude login`, `a token (CLAUDE_CODE_OAUTH_TOKEN)`, `an API key (ANTHROPIC_API_KEY)`, `an API key from apiKeyHelper` or `a cloud provider`.
- **A method expected and none read** (an `authMethod` outside the six): `unknown`, `Claude Code's sign-in status could not be read.`

**When the environment cannot be put together.** A sign-in variable of Claude Code's that does not resolve is `signed_out`, naming it and the sentence of Secrets' own for it: `The assigned sign-in cannot be read: NAME (SENTENCE); NAME (SENTENCE).` Any other failure (an unusable `secrets.toml`, another variable that does not resolve) is `unknown` with `The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.` and Claude Code is not run. A choice of `secrets` whose pointer cannot be found in Secrets (removed, or `secrets.toml` cannot be read) is not asked either: the row reads `signed_out` with the `gone` sentence ([when a program's sign-in fails](#when-a-programs-sign-in-fails)). A choice of `own_folder` whose folder cannot be made reads `unknown` with `This daemon's sign-in folder could not be made.`, and Claude Code is not run.

**What `signed_in` says, and does not.** `claude auth status --json` does not ask the server: an invented key or token reads `loggedIn: true`. So `signed_in` on an agents row means **a sign-in is set**, never that it works. A sign-in the service refuses is caught at a turn, and the program is held for it ([when a program's sign-in fails](#when-a-programs-sign-in-fails)); the row reads the worse of its check and that hold, so a refused program does not read `signed_in` for as long as the hold stands.

## A plugin's or provider's check

A plugin or provider row has two checks, one after the other.

1. **The secrets check of its secrets** ([secrets](plugins.md#secrets)): each secret the row is made of is resolved again, as Settings, Secrets does it, and its state kept. A plugin row checks its own secrets. A provider row without a declared check checks the secrets of every plugin that points at it (and the `[agent_env]` variables that point at it are read as they are held). Each secret's state is shown as a sign-in's: `ok` is `signed_in`; `signed_out`, `not_set` and `empty` are `signed_out`; `unavailable` and `failed` are `unknown`; `unchecked` stays `unchecked`.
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

- **A plugin row** is the worse of what its secrets say and what its check said, with the worse one's sentence (its secrets' on a tie) and the newer time. Its secrets' sentence is the secrets service's: one secret that is not `ok` and has a sentence, that sentence; several, `KEY: SENTENCE; KEY: SENTENCE` in the manifest's order; none, no sentence. A plugin whose state is `needs_auth` with nothing missing, which the plugin's service refused, is `refused` with `NAME refused the sign-in: MESSAGE` (its message cleaned to one line of at most 1 KiB).
- **A provider row with a declared check** reads the check alone. **Without one** it is the worst state of what points at it, with the sentence of the first pointer in that state; with nothing pointing at it, `unchecked` with `Nothing points at NAME yet.`
- A secret that nothing has looked at says nothing: a row reads `unchecked` until a check of its secrets, the secrets service's or this service's, found a state.

## agy and Codex

A program in use that this daemon cannot run has a row, and the row runs nothing. Its state is `unknown` and its sentence is `This daemon cannot run agy yet.` or `This daemon cannot run Codex yet.`, the same as [agent programs](agent-programs.md#what-an-agents-program-is) says, whatever it is assigned and whatever holds it. The row still carries the assignment as data: the choice, the variables, the folder, the label and the date, a `sign_in` and a `sign_out` ([signing in](#signing-in)) and the hold. Assigning one is accepted (it only keeps the record and makes the folder, for Codex), and a pointer that is gone holds the program as `gone`, though the row's check never runs. The checks of the two programs and their readings of a turn are not built ([not built yet](#not-built-yet)).

## When checks run

A row with a check is checked in these ways. A run of Claude Code's `auth status` or of a plugin's declared command ends within 10 seconds:

- **When asked**, by `POST /v1/sign-ins/check` ([routes](#routes-the-event-and-the-client)): every row, or one by its id.
- **At the start.** The agents rows (Claude Code's) are checked once when the daemon starts. The start never waits for it. A plugin or provider row is first checked one interval after the start; until then its state is what its secrets say.
- **After a change.** When the daemon's secrets change (`secrets_updated`) the agents rows with a check are checked again 2 seconds after the last change, and at most once every 30 seconds. A first agent of another program that appears, with a check of its own, counts as a change, and so does a change of the programs (`programs_updated`, which a hold publishes too) and of an agent provider's plugin (`plugin_updated`). A hold this service sets re-checks the row once, and the check finds the same and sets nothing, so there is no loop. The rows are derived again whenever the secrets, a plugin, the programs, an agent or an intent change (once per wake, however many events came). Of these, only the changes named above start a check, so a row can keep an older sentence until its next check (the interval, a change, or Check now).
- **On the interval.** The default is 15 minutes. The choices are 5, 15, 30, 60, 240 and 1440 minutes, or no interval ("Only when asked"). The interval is the daemon's own, one for all its rows, and is kept across a restart ([what is kept](#what-is-kept-and-what-never-is)).

**The limits that keep checks from piling up.**

- **One check per row at a time.** A second request for a row that is being checked joins the first: two Check now at once run `auth status` once.
- **At most four rows at once.** A fifth waits for a place.
- **A minute's rest.** An interval check or a change check waits until 60 seconds after the row's last check ended; a change within that minute is deferred to its end, not dropped. A person's request never waits.
- **The back-off.** A row whose interval check ended `unknown` waits twice its last wait before the next interval check, from the interval up to 4 hours (an interval longer than 4 hours is waited as it is). With the default interval the waits are 15, 30, 60, 120, 240 and then 240 minutes. A person's request, a change, the start, an end in another state and a new interval each put the wait back to one interval. A service that is down is not asked at every interval. A plugin or provider row that only the secrets check looks at (no declared `check`, GitHub's, say) is read again from the secrets after that check, so its end counts: an `unknown` one backs off the same way, and a known one puts the wait back.
- **The idle exit.** A daemon that exits when it has no work does not stay for a check: the service's tasks are not counted as work, and a check still running when the daemon stops is ended, its process group with it, and records nothing.

## When a program's sign-in fails

**One hold per program, the program hold's.** The daemon of each runtime holds a program whose agents keep failing ([when a program keeps refusing](agent-programs.md#when-a-program-keeps-refusing)): its queued intents stay Queued and are not tried, so nothing is made and they read "Waiting:"; Send queues; a message or a chat to one of its agents is refused before it is kept (409 `program_held`, with the hold's sentence); a polish pass under it does not start (`polish pass N could not start: ` and the sentence); the other programs' agents and intents go on. The sign-in service keeps no hold of its own: it sets and lifts that hold, with reasons of its own beside the program hold's `limit`, `refused` and `failing`. The hold is per program and per daemon, so another runtime's is another one. A held program refuses a container agent's message and start exactly as it does a host agent's: the message is refused with `program_held` and kept nowhere, and the start waits Queued with no start error and makes nothing.

**What the app says of a hold.** Where an intent of the held program is Queued, the runtime's popover says one of three lines, before any line of a limits hold: `Queue held: Claude Code's sign-in was refused` (for `refused`, `account_on_hold` and `organization`), `Queue held: Claude Code is not signed in` (for `signed_out` and `gone`) or `Queue held: Claude Code uses another sign-in` (for `other_sign_in`), and the card carries the held mark ([limits](limits.md#what-the-app-shows)). The queued intent says `Waiting: Claude Code's sign-in was refused. Sign it in again, then Check now in Sign-ins.`, `Waiting: Claude Code is not signed in. Sign-ins says how.` or `Waiting: Claude Code uses another sign-in than the one assigned. Sign-ins says which.` Sign-ins shows the held line (`Claude Code's agents wait until its sign-in is fixed.`), the row's state and the daemon's sentence of the hold ([in the app](#in-the-app)). The other programs' holds show nothing there, and a program held on a runtime that is not the shown one shows when that runtime is shown. **Until Settings, Agent defaults, has Try again, Try again for `refused` is in Sign-ins, on the program's row**, also when the program's own sentence names Agent defaults ([every sentence](#every-sentence)): that is the way out for `refused`, `account_on_hold` and `organization`, and for no other reason.

**What each reason is, who sets it and who lifts it.**

| Reason | Set by | What it says |
| --- | --- | --- |
| `refused` | a turn (or the program hold itself, with no digest) | The program refused the agents' sign-in: a key or token it refused, a 401, or no sign-in at all |
| `account_on_hold` | a turn | The account is on hold |
| `organization` | a turn | The account's organization does not allow the sign-in |
| `signed_out` | a check | The program is not signed in |
| `other_sign_in` | a check or a turn | The agents run with another credential than the one assigned |
| `gone` | Secrets changing, an assignment, or a start or message that asks for the environment | The assigned `secrets` sign-in cannot be found in Secrets: no variable of the program is named any more (removed, or `secrets.toml` cannot be read) |
| `limit`, `failing` | the program hold | Its usage limit, or two runs in a row that failed before they began: never set, read as a sign-in or lifted by the sign-in service |

A reason this build does not know (a newer daemon's) reads `unrecognised`. The sign-in service never writes one, and a reading it knows replaces one.

**What a turn tells the sign-in service.** Each turn of a host agent, and each polish pass, ends by telling it what it read; the turn is recorded as it always was. Nothing a turn reads is kept but a word and a time (`last_turn`), and a reading that is absent is "cannot tell": the service holds only on a reading that is there and claims a sign-in was used only on a reading that is there. An Ask or Plan turn whose only refusal is no sign-in at all (an `api_error` of `no_credential`) is not told to it, and the program hold does not count it: those modes leave out the person's own Claude Code settings, so a key or key helper set there reaches Agent turns only ([not counted](agent-programs.md#when-a-program-keeps-refusing)). A sandboxed agent's turns are not told to it either: what one reads is the sandbox's own sign-in, so it holds nothing as another sign-in. The program hold reads only some of its runs: its answers and a usage limit count as a host agent's do, but a refused sign-in, whenever it comes, or a run that failed before it began holds nothing, since the sandbox itself may have caused it. A container agent's turns are never told to it: they come from another copy of Claude Code, signed in with the token inside the container, so they set no `account_on_hold`, `organization` or `other_sign_in`, change no `last_turn`, and hold nothing as another sign-in. The program hold still reads a container turn's usage limit, a refusal and runs that fail before they began, as it does any run (the statuses 125, 126 and 127 that a container engine gives when the program could not be started are not counted against the program): a refusal there (but for an Ask or Plan turn's no sign-in at all, above) holds the program as a plain `refused`, with no digest.

| Program | Readings |
| --- | --- |
| Claude Code | `system/init`'s `apiKeySource` (`ANTHROPIC_API_KEY`, `apiKeyHelper`, `/login managed key` or `none`; any other value is ignored); an `assistant` line's `error` of `authentication_failed` (`refused`), `account_on_hold` or `oauth_org_not_allowed` (`organization`), an `api_error` of `no_credential`, and a `result` line's `api_error_status` of 401 (`refused`); a `result` line that carries an `api_error_status` member at all. A polish pass has no stream: it shows a refusal on its result, or a completion, and no key source. |
| agy, Codex | Neither runs in this build: their turns, and the readings of them, are not built ([not built yet](#not-built-yet)) |

| The turn | `last_turn.found` | What follows |
| --- | --- | --- |
| a refusal reading | `refused` | the hold `refused`, `account_on_hold` or `organization`, the more specific winning |
| Claude Code, an `apiKeySource` other than the expected one | `other` | the hold `other_sign_in` |
| Claude Code completed, an `apiKeySource` present and as expected | `assigned` | the row reads `signed_in` at the turn's end when nothing worse stands, and a login end the turn reported becomes `ends_at` |
| Claude Code failed, its result carries `api_error_status` and no refusal | `not_sign_in` | nothing |
| anything else | `nothing` | nothing: the row stays as it was, and the program hold's own count of runs that fail before they began still applies |

What a turn expects of `apiKeySource` follows the expected method ([Claude Code's check](#claude-codes-check)): a login, a token and a cloud provider all print `none`, `ANTHROPIC_API_KEY` prints that name, and nothing in effect (or `ANTHROPIC_AUTH_TOKEN`, or a credential Claude Code resolves itself) expects no one source. Under `own_folder` a subscription login prints `none`, so another source there means another credential was used, and holds `other_sign_in`.

**What holds.** A check holds a program only where something is **assigned**: the choice is `own_folder` or `secrets`, or the choice is `machine` and a sign-in variable of the program is in effect in `[agent_env]`. An unassigned `machine` row that reads `signed_out` (the user's own login) says so and holds nothing, because a false `signed_out` (a locked keychain, a way of signing in that the check cannot see) would otherwise hold a working runtime with a reason that Try again never lifts. **The one deliberate difference, and its cost:** such a runtime is held at its first refused turn instead, an Agent turn's or a start's, as the program hold reads `no_credential` as a refusal there, so it spends one refused turn per start that is in flight (with a queue limit of N, up to N intents may pass before the first refusal ends); an Ask or Plan turn without a sign-in fails alone, with its sentence, and holds nothing. `unknown` and `unchecked` never hold: nothing says the sign-in fails.

**The pointer that went.** With the choice `secrets` and none of the program's sign-in variables left in `[agent_env]`, the program is held `gone`. There is no window: a message or a start that asks for the program's environment finds the pointer gone itself, sets the hold and is refused with the `gone` sentence (409 `program_held`) before any check, so no turn runs under the machine's sign-in; the hold is also set when Secrets change and after each assignment, for every agents row. It keeps a `limit` or `failing` hold that stands. Claude Code is not asked while the pointer cannot be found. The same hold and sentence stand when `secrets.toml` cannot be read, because then no program has a variable: nothing can run, and the sentence asks first to check that the file can be read.

**After an assignment, `gone` waits for a reading.** When a program that is held `gone` is assigned again, its hold is not lifted before a check has read the new assignment, so the queue is not woken to start under it unchecked: the check that follows every assignment (a person's) lifts it when it finds the program signed in or cannot tell, and replaces it when it finds the program signed out or on another sign-in. A choice that assigns nothing (the machine's own, with no sign-in variable in `[agent_env]`) lifts it at once, and so does an assignment of a program that no check reads (agy and Codex, whose checks are not built). A check made under the old assignment, and still running when the assignment is made, says nothing of the new one: the check that follows it does.

**When it lifts.**

| Held because | It lifts when |
| --- | --- |
| `signed_out` or `other_sign_in`, from a check | a check, of any kind, finds the program signed in; or nothing is assigned any more (a hold a check made does not outlive the assignment). A check that finds the other of the two replaces it |
| `refused`, `account_on_hold`, `organization` or `other_sign_in`, from a turn | a check that a person asked for (Check now) finds the program signed in; or the assignment changed (the digest below differs) and the check that follows reads a known answer: signed in lifts it, and so does an answer that holds nothing now (a signed-out or other-sign-in answer with nothing assigned); for `other_sign_in`, also a check a person asked for after the assignment changed that cannot tell (a check begun before the change read the old assignment and does not end it: the person's check that follows the change decides). A person's check that finds the program signed out or on another sign-in replaces it with that reason (a reading of the reason it already has leaves the turn's hold as it is); a check no person asked for (the interval's, a start's or a change check) that finds the same under the same assignment leaves it |
| `refused`, `account_on_hold`, `organization` | also a person pressing Try again ([agent programs](agent-programs.md#when-a-program-keeps-refusing)) |
| `gone` | the pointer is back, or the choice is not `secrets`: lifted when Secrets change; after an assignment at once when nothing is assigned any more, else by the check that reads the new assignment: signed in or a check that cannot tell lifts it, signed out or on another sign-in replaces it |
| `limit`, `failing` | never by the sign-in service: the program hold's own time, and Try again |
| `unrecognised` | never lifted by it; a known reason set over it replaces it |

- **A check no person asked for (the interval's, a start's or a change check) never lifts a turn's refusal**, nor one the program hold set alone, with no digest: `auth status` cannot tell a revoked credential from a good one, and lifting on it would spend one queued intent per interval. A person's check or Try again can be wrong the same way: then one intent fails and the hold is back, which is what that person asked for. Nor does such a check replace one under the same assignment: reading `signed_out` or `other_sign_in` over it changes nothing, and only a person's check does. A check that cannot tell (`unknown`) sets and lifts nothing, but for ending a hold a check made when nothing is assigned any more, for `gone`, which any reading ends or replaces, and for an `other_sign_in` after the assignment changed, when a person asked for the check (the hold spoke of the old assignment, and Try again never lifts it). That check must have read the assignment as it is now: one begun before the change says nothing of the new assignment, so it keeps the hold, and the person's check that follows the change decides. The queue is never woken unheld in between.
- **Try again never lifts `signed_out`, `other_sign_in` or `gone`**: it could run a turn under another sign-in than the assigned one. `auth status` saying `signed_in` never lifts a `limit` or `failing`.
- **A later refusal does not replace a more specific reason.** The program hold's own reaction to a run that ends refused leaves `account_on_hold`, `organization`, `signed_out`, `other_sign_in`, `gone` and an untimed `refused` as they are, and changes `limit`, `failing`, a timed `refused` and a reason this build does not know to an untimed `refused`. The sign-in service's reading of the same turn comes after it, so the more specific word is the last: it never replaces an `account_on_hold`, an `organization`, a `signed_out`, an `other_sign_in` or a `gone` of the same assignment by a plain `refused` (after a sign-out, a turn that ends refused leaves `signed_out`; a refusal that ends while `other_sign_in` stands leaves it, so Try again cannot lift it).
- **The hold is kept with where it came from.** The program hold's row keeps, in `under`, `<origin>:<digest>`: `check:` or `turn:`, then the SHA-256 (hex) of the choice and, for each of the program's assigned sign-in variables sorted by name, its name and where it points: an environment variable's name, a file, a command's program **and its number of arguments, never their text**, a provider's reference. Never a value. "The assignment changes" means the digest differs, so editing a command pointer's arguments (the same count) leaves a turn's hold until Check now. A hold the program hold set alone has no `under` and never counts as a changed assignment. The hold survives a restart; `last_turn` does not.
- **Setting and lifting do not loop.** The sign-in service sets and lifts holds only if the hold is still the one it read, under one lock, and setting the same hold again changes nothing (a probing hold stays probing). A hold it sets publishes `programs_updated` and re-checks the row once; that check finds the same and sets nothing.
- **What is published.** Every change of a hold publishes `programs_updated`, which wakes the queue, and the overview changes (`sign_ins_updated`) as a hold, a state or a sentence does. A turn's end marks the rows stale and wakes nothing: the agent's release does, so the publish comes after it.
- **The row.** A turn that answered after the check makes the row `signed_in`, unless a hold or a gone pointer says worse; another source than the assigned one is named in the row's sentence while the `other_sign_in` hold stands (`The agents' last turn used an API key (ANTHROPIC_API_KEY), not the sign-in assigned to them.`; the others say `an API key from apiKeyHelper` or `an API key saved by a Console login`). A row made from the hold alone (after a restart, `last_turn` being memory only) reads the hold's own sentence ([every sentence](#every-sentence)). The `gone` sentence wins over a check that reads the same state, so the owner is told to assign a sign-in again, not to sign in.

A start asks the hold twice, as [the program hold](agent-programs.md#when-a-program-keeps-refusing) says: when it begins and again just before its worktree or its container is made. A hold made while that is being made (a container's clone can take minutes) does not stop that start, which goes on as a running turn does.

## Signing in

**SmithAgents never signs in.** The daemon cannot open a browser on its machine and keeps no credential. So the owner signs in with the command of the program that keeps the login, **on the machine where the daemon runs** (that is, in a terminal there: for a runtime on another machine, over a connection to that machine), and then asks for a check. Each row says what to run in `sign_in`; the daemon only shows it, never runs it. The one thing it runs that signs something out is a program's own sign-in folder, when a person asks ([signing out](#signing-out)); every other row's `sign_out` is shown and never run (`by_daemon` is false).

| Row | `sign_in` | `sign_out` |
| --- | --- | --- |
| a built-in plugin with `[sign_in.command]` | `how: run`: its `sign_in` line, such as `gh auth login` for GitHub; `label` is the command's label | its `sign_out` line, such as `gh auth logout`, when declared; none otherwise |
| a plugin without it, and every installed plugin | `how: secrets`: its `help` (`[sign_in]`'s, else its first secret's) and the pointer in Settings, Secrets | none |
| a provider with the command | `how: run`: its `sign_in` line, such as `fake-vault login` | its `sign_out` line, if declared |
| Claude Code, with the choice `own_folder` (whatever else `[agent_env]` names: the daemon's own folder is the sign-in assigned) | `how: run`: `claude auth login`, with `env` the daemon's own folder | `claude auth logout`, with the same `env`; the one the daemon runs (`by_daemon` is true, [signing out](#signing-out)) |
| Claude Code otherwise, with no provider switch, none of the three tokens and none of `ANTHROPIC_PROFILE`, `ANTHROPIC_FEDERATION_RULE_ID`, `ANTHROPIC_IDENTITY_TOKEN_FILE` and `CLAUDE_CODE_OAUTH_REFRESH_TOKEN` in `[agent_env]` (nothing, `CLAUDE_CONFIG_DIR` alone, a routing variable such as `ANTHROPIC_BASE_URL`, or a cloud name such as `AWS_BEARER_TOKEN_BEDROCK` that does nothing without a switch) | `how: run`: `claude auth login` | `claude auth logout`, shown and never run |
| Claude Code, with a cloud provider's switch in `[agent_env]` (one of the six switches under [the expected method](#claude-codes-check)), or one of those four credentials Claude Code resolves with its own flow | `how: secrets`, `help` `null`: the credentials are secrets in `[agent_env]` | none |
| Claude Code, with `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]` and no switch | `how: token`: the first of the three that is named, in that order | none: a token is not signed out |
| Codex | `how: run`: `codex login`; with `own_folder`, `codex login -c cli_auth_credentials_store=file` and `env` `CODEX_HOME`; with `CODEX_API_KEY` in `[agent_env]` and not `own_folder`, `how: token` naming it | `codex logout`, shown and never run (`by_daemon` is false); none with the token |
| agy | `how: run`: `agy`, run once in a terminal; with `GEMINI_API_KEY` in `[agent_env]`, `how: token` naming it | no command line: `run` is `null` and `help` is `Run agy, then type /logout.`; none with the token |

A folder, a switch or a routing variable is never a token's variable, and a Claude Code row's `how` follows the same list the check's expected method reads, so the two agree. With `CLAUDE_CONFIG_DIR` assigned, a bare `claude auth login` signs in to the default folder, not the agents' one: run it with the agents' `CLAUDE_CONFIG_DIR` set. With `own_folder` the `run` lines' `env` carries the daemon's own folder (`{"CLAUDE_CONFIG_DIR": "/path/to/home/claude-config"}`, and Codex's `CODEX_HOME`), the path the daemon made. A folder variable behind an `[agent_env]` pointer is a resolved value and never goes on the wire: with `secrets` the lines carry no `env`.

The first word of a line is the program's command name. A token is set by pointing the variable at a source in Settings, Secrets, never by typing it into a sign-in.

## Signing out

The daemon holds no credential, so "sign out" means signing out the program that holds it. **The daemon runs a sign-out only for a program's own folder**, which belongs to its runtime alone: everywhere else a program's sign-out signs every runtime of that user out on that machine, so the daemon shows the command and says so, and never runs it.

| Kind | Sign out |
| --- | --- |
| Claude Code, `own_folder` | `POST /v1/sign-ins/agents/claude_code/sign-out` with `{}` runs `claude auth logout` with exactly the environment `claude auth status` gets, the daemon's own folder always in it (it never runs without the folder variable naming that folder, so the machine's own login can never be the one signed out), for at most 10 seconds. The answer is 204 once it ended; the row is then checked again as a person's check, reads `signed_out`, and the program is held `signed_out` while something is assigned |
| Claude Code, `machine` or `secrets` | `POST …/sign-out` is refused with 409 `not_own_folder`. The row shows `claude auth logout` and does not run it; it would sign the user's own Claude Code out on that machine, and every runtime there without a sign-in of its own |
| Codex, agy | the route is refused with 409 `program_unavailable`, `This daemon cannot run Codex yet.` (`agy`), whatever the choice: the daemon runs no sign-out of either. The row shows `codex logout`, or for agy `Run agy, then type /logout.` and its scope |
| a token or key | none: it is not signed out from here; assign another, and removing a kept pointer holds the program as `gone` |
| a plugin or provider with `sign_out` | shows the command and its scope; none without |

- **No quiet window.** A sign-out changes neither the record's choice nor the folder, so it waits for nothing: a turn of the program that runs meanwhile goes on, its login ends under it, and it ends as the program says. A sign-out and an assignment are one at a time (they take the same lock of the service), and a sign-out never waits for a turn.
- **A turn that ends refused after a sign-out never replaces `signed_out`** with a plain `refused` ([when a program's sign-in fails](#when-a-programs-sign-in-fails)).
- **What it says, and never says.** The daemon's log says `a program's own folder was signed out` with the program's name. An answer or a line never holds what `claude auth logout` printed: it prints a line, which the daemon does not read. A failure answers a fixed sentence: 502 `command_failed` with `PROGRAM could not sign out (exit status N).`, `PROGRAM could not sign out.` (no exit status), `PROGRAM did not sign out within 10 s.` or `PROGRAM was not found on the machine the daemon runs on.`; 409 `program_unavailable` when Claude Code cannot run here (its own sentence); 409 `agent_env_unresolved` when the agents' environment cannot be put together (Secrets' own sentence); 500 `io_error` with `This daemon's sign-in folder could not be made.`.
- **The idle exit.** A sign-out is awaited inside its request, which the daemon counts as work while it lasts.

## The folder is in the daemon's home

Each runtime's daemon keeps its own sign-in folders in its own home ([where the files are](workspaces.md#where-the-files-are)): `claude-config/` and `codex-home/`. Three things follow.

- **A copy of the home** (a backup) copies the stored login with it where the program keeps it in the folder: on Linux and Windows Claude Code's login is a file there (`.credentials.json`), while on macOS it is in the Keychain, keyed to the folder, and is not in the copy; Codex's `codex-home/auth.json` is in the copy on every system. So leave `claude-config/` and `codex-home/` out of a copy that leaves the machine.
- **Removing a runtime or a Workspace in the app deletes nothing** ([removing a runtime](workspaces.md#removing-a-runtime)): its folder stays, `claude-config/` and the login in it stay signed in, and its daemon works through what it has queued with that login, then stops once idle. Deleting the folder by hand deletes the login on Linux and Windows (and Codex's on every system); on macOS Claude Code's Keychain entry outlives the folder. **To delete a runtime's data, sign its agents out first** (`POST /v1/sign-ins/agents/claude_code/sign-out`).
- **An agent can read its own daemon's sign-in folder.** Agents run unattended, as the same user, with the program's permission checks bypassed: an agent can read `<home>/claude-config/` or `<home>/codex-home/` (and on macOS ask the Keychain for an entry), as it can read the user's default `~/.claude`, and another runtime's folder of the same user. The folder keeps runtimes' subscriptions apart in what Claude Code signs in with; it does not keep an agent from a credential, its own or another runtime's. Keeping files apart takes another user or a container.

## What is kept and what never is

- **The record** is one value of the daemon's `settings` table, under the key `sign_ins`. It holds the interval and, for each program that was assigned, its `choice`, `label` and `assigned_on`; no migration is its own. A program with no entry is `machine`, and so is an entry this build cannot read (it stays in the record). It holds no credential, token or path (the example is after this list). A choice is saved with the sessions it forgets in one step, so a failed save forgets nothing. The record keeps what it does not know: a member a later build wrote is held and written back, so going back to this build drops nothing. A missing interval reads as 15, a `null` one as "Only when asked", and an interval that is not a choice reads as 15. A record that cannot be read reads as the defaults, and the daemon logs one warning that names the key and nothing of what is stored.
- **The hold** is the program hold's own row for the program (`program_holds`, its migration), with its reason and when it began, and in `under` the text `<origin>:<digest>` ([when a program's sign-in fails](#when-a-programs-sign-in-fails)): pointers' names and origins, never a value, and a command's arguments do not count in the digest. It survives a restart.
- **The memory** holds each row's state, sentence, time, readings, the account, `last_turn`, `checking` and the schedule. After a restart every row starts again, and agents rows are checked at once.
- **Never a credential.** No token, key, value of `secrets.toml` or answer of a program is stored. The account is never stored. The folder holds a program's login, which the program wrote and the daemon never reads.
- **The log's words.** The daemon's log never holds a secret's value, text from `secrets.toml`, an account's email, organization, subscription or name, or text a program printed. Of a check it says the row's id and one word, in a line `a sign-in was checked`: `checked` for an end with nothing wrong, else one of `unreadable`, `exit status N`, `did not answer`, `not found` or `not run`; `crashed` for a check that panicked. Claude Code's check ends `not run` when the program cannot run or the environment cannot be put together; a declared check ends `not run` when it was not started, lost its answer, printed too much, is not allowed, its plugin is off or an `env` secret of its command does not resolve (one ended by a signal is `unreadable`). A row that only the secrets check looks at is logged too: `checked`, `unreadable` when it reads `unknown`, or `not run` when the check left nothing. Never a sentence of the row, which can name a variable. A hold's change is the program hold's own lines, `a program is held` and `a program is no longer held`, with the program's name and the reason's word ([when a program's sign-in fails](#when-a-programs-sign-in-fails)); this service adds, at `debug`, the program's name with one fixed sentence (`a turn held a program`, `a program's hold was reconciled`, and the like), and at `warn` `a program's hold could not be kept` when the store cannot keep one, and never an assignment's text, a label, a folder, a digest or an account. An end that differs from the row's last is logged at `info` for `checked` and at `warn` for a failure word; an end that is the same as the last, at `debug`. The daemon's log is kept at `INFO`. A reader that fails says a fixed sentence, never the program's or the parser's text. A secrets check that fails is logged by the plugin's id and one kind (`unknown plugin`, `not declared`, `invalid pointer`, `unknown provider`, `file unusable`, `io`, `invalid variable`, `variable not found`).

The record, as an assignment leaves it:

```json
{"version": 2, "interval_mins": 15,
 "agents": {
   "claude_code": {"choice": "own_folder", "label": "Max (personal)", "assigned_on": "2026-12-01"},
   "codex": {"choice": "secrets", "label": "API (work)", "assigned_on": "2026-12-01"}}}
```

## Routes, the event and the client

All five need the daemon's token, as every route does. An error is `{"error": CODE, "message": SENTENCE}`; no refusal repeats what the client sent. Every body refuses an unknown member.

| Route | Body | Answer |
| --- | --- | --- |
| `GET /v1/sign-ins` | none | 200, the overview (`interval_mins` and `sign_ins`). It runs no check. It is the only answer that holds the account fields. |
| `POST /v1/sign-ins/check` | `{}` for every row, or `{"id": "agents:claude_code"}` for one | 202, no body. The rows read `checking: true` until their checks end, and each change is announced by the event. The checks run on their own: the answer does not wait for them. |
| `PUT /v1/sign-ins/settings` | `{"interval_mins": 15}`, or `{"interval_mins": null}` for only when asked | 204. The member is required. |
| `PUT /v1/sign-ins/agents/{program}` | `{"choice": "own_folder", "label": "Max (personal)", "assigned_on": null}`: every member present; `choice` is `machine`, `own_folder` or `secrets`, `label` a text or `null`, `assigned_on` `YYYY-MM-DD` or `null` | 204, once the choice, label and date are kept (and, for `own_folder`, the folder made); the program's row is then checked again at once, as a person's check, and not waited for. |
| `POST /v1/sign-ins/agents/{program}/sign-out` | `{}` | 204 once `claude auth logout` ended; the row is then checked again the same way ([signing out](#signing-out)). |

`{program}` is `claude_code`, `agy` or `codex`; another word is 400 `unknown_program` with `The program is claude_code, agy or codex.`. An assignment is taken one at a time with an interval change and a sign-out. In the order it is taken: the label and the date are checked; an `own_folder` for agy is refused, and so is a move to `own_folder` while `[agent_env]` names one of the program's sign-in variables; a change to or from `own_folder` asks for the quiet window ([the assignment](#the-assignment)); the folder is made; then the record is saved with the sessions it forgets, and the window is given back. A refusal before the save changes nothing: a folder that was made stays (it holds nothing).

| Status | Code | Message |
| --- | --- | --- |
| 400 | `bad_request` | `the body must be {} or {"id": "<sign-in id>"}` (the check, also for `{"id": null}`), `the body must be {"interval_mins": <minutes or null>}` (the settings, also for `{}`), `the body must be {"choice": "machine", "own_folder" or "secrets", "label": <text or null>, "assigned_on": <YYYY-MM-DD or null>}` (an assignment) and `the body must be {}` (a sign-out) |
| 404 | `sign_in_not_found` | `no sign-in by that id` |
| 400 | `unknown_program` | `The program is claude_code, agy or codex.` |
| 400 | `invalid_interval` | `The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.` |
| 400 | `invalid_label` | `A label is 1 to 60 characters on one line.` or `That looks like a token. A label is a name for the subscription, such as "Max (personal)".` |
| 400 | `invalid_date` | `The date is YYYY-MM-DD and not after today.` |
| 409 | `sign_in_assigned_in_file` | `PROGRAM's sign-in is assigned in secrets.toml (NAME). Remove it in Settings, Secrets first.` (`NAME` is one of that program's sign-in variables) |
| 409 | `own_folder_not_offered` | `agy keeps its login for the whole user, so a daemon cannot have an agy sign-in folder of its own. Give it a Gemini API key (GEMINI_API_KEY) instead.` |
| 409 | `not_own_folder` | `Only this daemon's own sign-in folder can be signed out from here.` |
| 409 | `turn_in_progress` | `A turn of a PROGRAM agent is running. Change PROGRAM's sign-in folder when none is running.` (also while a start or a polish pass of the program is under way) |
| 409 | `program_unavailable` | the program's own sentence, for a sign-out of a program the daemon cannot run (`This daemon cannot run Codex yet.`) |
| 409 | `agent_env_unresolved` | Secrets' own sentence, for a sign-out whose environment cannot be put together |
| 409 | `program_held` | the hold's sentence ([every sentence](#every-sentence)), for a message to an agent of a held program (the program hold's code, not this route's) |
| 502 | `command_failed` | `PROGRAM could not sign out (exit status N).`, `PROGRAM could not sign out.`, `PROGRAM did not sign out within 10 s.` or `PROGRAM was not found on the machine the daemon runs on.` |
| 500 | `io_error` | `The sign-in settings could not be saved.` or `This daemon's sign-in folder could not be made.` |
| 503 | `sign_ins_unavailable` | `the sign-in service is not connected` (a router built with no service, which only a test builds) |

**The event.** `{"type": "sign_ins_updated", "data": {}}` carries nothing: a client that hears it reads `GET /v1/sign-ins`. It is published only when the overview a client would read changed: a state, `checking`, a sentence, a time, the settings, an assignment or a hold. A check that finds what was found before publishes nothing of its own: only the `checking` flag going on and off is a change. A daemon of an older build has none of the assignment's routes, the new fields of an agents row or the hold's new reasons, and the app does not use a daemon whose protocol is not its own ([going back](#going-back) says what an older daemon does with this build's database and with a copy).

**The client.** The `smithagents-client` crate's `Client` has five calls:

- `sign_ins()` is `GET /v1/sign-ins`.
- `check_sign_ins(id)` is `POST /v1/sign-ins/check` (`None` is every row). It answers once the daemon has accepted it, not when the checks end: read the overview after the event.
- `set_sign_in_interval(interval_mins)` is `PUT /v1/sign-ins/settings` (`None` is only when asked).
- `assign_agents(program, choice, label, assigned_on)` is `PUT /v1/sign-ins/agents/{program}`. It fails with the daemon's code and sentence (`invalid_label`, `invalid_date`, `sign_in_assigned_in_file`, `own_folder_not_offered`, `turn_in_progress`, `io_error`).
- `sign_agents_out(program)` is `POST /v1/sign-ins/agents/{program}/sign-out`: it returns once `claude auth logout` ended. It fails with `not_own_folder`, `program_unavailable`, `agent_env_unresolved`, `command_failed` or `io_error`.

## Going back

A daemon from before this build does not open a database this one has opened: each build that adds a migration is one-way, as after the migrations before it. **Copy the database first** if going back matters.

A daemon from before the sign-in assignment that opens the copy (a copy taken before this build opened the database) takes two costs, and the record is safe in both:

- **It honours no assignment.** The record keeps what a daemon does not know, so the `agents` entries stay, but an older daemon reads none of them: a program that was assigned `own_folder` runs its agents on the machine's own login, which is another subscription, and every stored session made in that folder fails once, because it cannot be resumed under the other folder.
- **A hold with a reason it does not know reads `unrecognised`.** The reasons of the sign-in service are such to an older daemon, and Try again never lifts an `unrecognised` hold. An untimed one with no run and nothing set over it stays until the newer daemon runs again; what ends one is its own time (a timed one probes, and a probe's answer lifts it), a known reason set over it, the newer daemon, or deleting the row.

## Under cargo

Tests never run a real `claude`, `agy`, `codex`, `gh` or vault: a real run spends money or signs a person in. A test daemon is given `--claude-bin` with the tree's `fake-claude` (and `no_agy_or_codex` for the other two programs), or no `--claude-bin` and the guard of [under cargo](agent-programs.md#under-cargo), under which no `claude` runs and the Claude Code row says why. The check's stand-in answers `auth` before it records anything of a turn, so a check never overwrites what a test reads after one. Its settings, read from the environment of the test:

- `FAKE_CLAUDE_AUTH_LOG`: each `auth` run appends its arguments, one line.
- `FAKE_CLAUDE_AUTH_ENV_NAMES_FILE`: overwritten with the names (never the values) of the check's environment, sorted.
- `FAKE_CLAUDE_AUTH_STATUS_FILE`: printed on standard output; nothing when unset.
- `FAKE_CLAUDE_AUTH_STATUS_EXIT`: its exit code, 0 by default.
- `FAKE_CLAUDE_AUTH_SLEEP`, `FAKE_CLAUDE_AUTH_CHILD_PID_FILE` and `FAKE_CLAUDE_AUTH_HOLD_FILE`: wait first, so a test can see a check under way, or ended with its process group. Only `auth status` waits for the hold file, never `auth logout`; a run that is the Nth line of the auth log also waits while `<file>.N` exists.
- `FAKE_CLAUDE_AUTH_LOGOUT_EXIT`: the exit code of `auth logout`, 0 by default. A successful logout writes a signed-out answer into `FAKE_CLAUDE_AUTH_STATUS_FILE` when that is set, so the next `auth status` reads signed out.
- `FAKE_CLAUDE_AUTH_FOLDER_LOG`: each `auth` run appends one line, the value of `CLAUDE_CONFIG_DIR` it ran with, or `-` when it was not set.

It always writes a marker on standard error, which the daemon never reads. A plugin's check is tested with `fake-vault` and `fake-gh`, whose call logs never hold `login` or `logout`. Tests use made-up accounts only (`owner@example.com`, `Example Org`, `max`).

## Every sentence

`PROGRAM` is the program's name, `NAME` a row's name, `METHOD` one of the six words of [Claude Code's check](#claude-codes-check), `N` an exit status, `KEY` a secret's key, `SENTENCE` the sentence of the thing named, `MESSAGE` a plugin's own text.

| Case | Text |
| --- | --- |
| agents, set for the machine, no variable assigned (`signed_in`) | `Not assigned: the agents use the PROGRAM sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.` |
| agents, `signed_out`, no variable assigned | `Claude Code is not signed in on the machine the daemon runs on.` |
| agents, `signed_out`, a variable assigned | `Claude Code does not sign in with the variables assigned in Secrets.` |
| agents, `signed_out`, the daemon's own folder | `This daemon's own Claude Code folder has no login yet.` |
| agents, `other_sign_in` | `Claude Code, run as the agents, signs in with METHOD, not with the sign-in assigned to them.` |
| agents, `other_sign_in`, another folder than the daemon's own | `Claude Code, run as the agents, uses another configuration folder than this daemon's own.` |
| agents, `unknown`, the folder Claude Code printed cannot be matched | `This daemon could not match the configuration folder Claude Code reported with its own, so it cannot say which login it read.` |
| agents, `unknown`, the daemon's own folder cannot be made | `This daemon's sign-in folder could not be made.` |
| agents, `other_sign_in` from a turn, with the source it used | `The agents' last turn used an API key (ANTHROPIC_API_KEY), not the sign-in assigned to them.` (the others: `an API key from apiKeyHelper`, `an API key saved by a Console login`) |
| agents, `refused` (a hold's reason `refused`, `account_on_hold` or `organization`, worse than the check) | `PROGRAM refused the agents' sign-in.`, `PROGRAM refused the agents' sign-in: the account is on hold.` or `PROGRAM refused the agents' sign-in: its organization does not allow it.` |
| a hold, `refused` set by the sign-in service | `PROGRAM refused the agents' sign-in, so its agents wait. Sign it in again, then Check now in Sign-ins.` |
| a hold, `refused` set by the program hold alone | `PROGRAM refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults.` |
| a hold, `account_on_hold` | `the agents' PROGRAM account is on hold, so its agents wait. When it is restored, Check now in Sign-ins.` |
| a hold, `organization` | `the agents' PROGRAM sign-in is not allowed by its organization, so its agents wait. Assign another in Sign-ins.` |
| a hold, `signed_out` | `PROGRAM is signed out, so its agents wait. Sign in (Sign-ins shows how), then Check now.` |
| a hold, `other_sign_in` | `PROGRAM runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now.` |
| a hold, `gone` | `the sign-in assigned to PROGRAM cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.` |
| a hold, `limit` | `PROGRAM's usage limit is reached, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| a hold, `failing` | `PROGRAM's last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| a hold, a reason this build does not know | `PROGRAM is held, so its agents wait.` |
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
| 400 `bad_request` (an assignment) | `the body must be {"choice": "machine", "own_folder" or "secrets", "label": <text or null>, "assigned_on": <YYYY-MM-DD or null>}` |
| 400 `bad_request` (a sign-out) | `the body must be {}` |
| 400 `unknown_program` | `The program is claude_code, agy or codex.` |
| 400 `invalid_interval` | `The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.` |
| 400 `invalid_label` | `A label is 1 to 60 characters on one line.` / `That looks like a token. A label is a name for the subscription, such as "Max (personal)".` |
| 400 `invalid_date` | `The date is YYYY-MM-DD and not after today.` |
| 409 `sign_in_assigned_in_file` | `PROGRAM's sign-in is assigned in secrets.toml (NAME). Remove it in Settings, Secrets first.` |
| 409 `own_folder_not_offered` | `agy keeps its login for the whole user, so a daemon cannot have an agy sign-in folder of its own. Give it a Gemini API key (GEMINI_API_KEY) instead.` |
| 409 `not_own_folder` | `Only this daemon's own sign-in folder can be signed out from here.` |
| 409 `turn_in_progress` | `A turn of a PROGRAM agent is running. Change PROGRAM's sign-in folder when none is running.` |
| 502 `command_failed` | `PROGRAM could not sign out (exit status N).` / `PROGRAM could not sign out.` / `PROGRAM did not sign out within 10 s.` / `PROGRAM was not found on the machine the daemon runs on.` |
| 500 `io_error` | `The sign-in settings could not be saved.` / `This daemon's sign-in folder could not be made.` |
| 503 `sign_ins_unavailable` | `the sign-in service is not connected` |
| the daemon's log, for each check | `a sign-in was checked`, with the row's id and one word |
| the daemon's log, for a sign-out | `a program's own folder was signed out`, with the program's name |

A row's `signed_in` says a sign-in is set. None of these sentences says a sign-in was verified with a service, and none can: the check asks the program (or the command), never the service.

## Not built yet

- **The Codex and agy checks and readings.** Codex's `codex login status` and agy's `/usage`, what a turn of either prints of its sign-in, and the sign-out of Codex (`codex logout` with the folder and `-c cli_auth_credentials_store=file`) are not built: their rows say `This daemon cannot run Codex yet.` and `This daemon cannot run agy yet.`, run nothing, and a sign-out of either is refused with `program_unavailable`. A turn of either never tells the sign-in service anything.
- **A refused subscription login.** A real run has not shown what Claude Code prints when the server refuses a stored subscription login (expired or revoked); the refusal readings are those of a key, a token and no sign-in at all ([when a program's sign-in fails](#when-a-programs-sign-in-fails)).
- **agy's own folders.** This build runs no agy, so the folders agy would keep in a daemon's home (its conversations and its logs, which hold the agy account) are not made, and [the folder is in the daemon's home](#the-folder-is-in-the-daemons-home) does not list them.
- **agy's sentence that its stored Google sign-in is shared.** What agy's row says of who shares its login depends on whether other runtimes on this computer use it; the app shows Google's FAQ sentence on agy's row and under its machine choice and not that sentence yet.
- **Try again for `limit` and `failing`, and their lines.** Settings, Agent defaults, with Try again and the held lines of those two reasons, is not built. Until it is, Try again for `refused`, `account_on_hold` and `organization` is in Sign-ins, on the program's row ([in the app](#in-the-app)), and for `limit` and `failing` a client calls `POST /v1/programs/{program}/try-again`. The app reads `GET /v1/programs` for its Isolation group only, and shows no line of these holds.
- **The app's own sign-ins.** A sign-in the app itself holds (a Coder connection, say) has no row yet: the app counts and shows the daemon's rows only.
