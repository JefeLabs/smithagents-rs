# The sign-in service and its place in the app (Design)

Status: draft for the coordinator's approval, written 2026-11-29.
Part A2 of "Roadmap after folder mode" in the architecture design
(`2026-11-23-smithagents-architecture-design.md`, section 9). It is built
on the secrets service (A1, `2026-11-28-secrets-service-design.md`) once
A1's four plans are built, on a branch rebased onto `main` as it is then.
Plans (later): three, listed under "Suggested split into plans".

Legend: **[owner]** = the owner's words. **[decided]** = already in the
architecture design or a recorded decision. **[my call]** = the
designer's; collected at the end for the owner to verify.

## Intent

A Workspace's daemon works through things that each need a sign-in: its
agents (Claude Code, under some subscription), the plugins that talk to a
service (GitHub today; Jira later), and the secrets providers that hold
the others' credentials (a vault). Today nothing lists them. A sign-in that
lapses shows up as a plugin in `needs_auth`, a secret that does not
resolve, or an agent's chat ending in "Agent process failed: Failed to
authenticate". Worse, a refused Claude sign-in in the middle of the queue
lets the scheduler start every queued intent in turn, each making an
agent, a worktree and a branch, each failing the same way.

The owner's words:

- "SignInsService would depend on SecretsService - at least i think"
- "so signInService and SecretsService would live on the backend service"
- "i would avoid using macOS Keychain cause then for windows and linux what
  would we use"
- "i have several instances of claude subscriptions and want isolated
  runtimes to use their own assigned signins"
- "the daemon should run on same [place] that the agents run - so limit is
  owned by each instance of a daemon"
- "for local docker setup, the daemon runs native and launches a docker for
  each agent"
- A plugin is not always a command-line integration: design the contract's
  features independent of how a plugin is fulfilled; a command is one
  binding among several.

So each daemon gets a sign-in service, on top of its secrets service. It
keeps one list of what that daemon is signed in to, checks each without
spending anything, says how to sign in where the daemon runs, lets the
owner give each Workspace's agents a subscription of their own, and holds
the queue when the agents' sign-in fails instead of burning through it.

## Goals

- One list per daemon: the agents' sign-in, every plugin that needs one,
  every secrets provider; each with a state, when it was last found, how to
  sign in and, where it means something, how to sign out. [decided]
- Checks on request, after a change, and on an interval the owner sets.
  A check never runs an agent's turn and never spends a token. [decided]
- The owner says "this Workspace's agents use this subscription", per
  daemon, with a label the card shows; two Workspaces on one computer and
  one user, and a third on another machine, each use their own, and none
  falls back to another's without a word. [owner]
- A refused agent sign-in stops the queue after the first refusal, with a
  sentence that says what to do.
- The Workspace card says "n signed out"; a popover lists the sign-ins with
  Sign in, Check now, Sign out and "checked Ns ago". [decided]
- The same on macOS, Linux and Windows: no operating-system keychain of
  SmithAgents' own. [owner]

## Non-goals

- Hosts through plugins (A3), runtime providers and the Coder connection
  (B2), containers (B2), one Workspace over several runtimes (B3), a real
  Keeper, Jira or browser plugin. The model leaves room for a sign-in the
  app holds (Coder), below.
- SmithAgents signing in for the owner: opening a browser, driving an
  OAuth flow, catching a token. (See "Approaches considered".)
- Writing into a provider (A1's `store` binding): not needed here (see
  "Signing in").
- A sign-in per agent or per container under one daemon (see "Several
  subscriptions").
- Promising which account a sign-in belongs to: nothing in the CLI's
  documented output does. The account is shown when Claude Code names it
  ("The account"), and the label stands in when it does not.

## Anti-goals

- A credential in the database, in a file SmithAgents writes, in a log, an
  event, an answer, an error or a `Debug` output. The sign-in service never
  takes a secret's text at all: it asks the secrets service and the agent
  CLI. [decided: "the daemon persists no credential"]
- Anything a check runs printing into a log, an event or an answer.
- A Workspace whose agents were assigned a subscription running a turn
  under another one because the assignment went missing.
- The queue starting intent after intent while the agents' sign-in is
  known to fail.
- A check that runs an agent turn, a model request, a sign-in or a
  sign-out.
- A command the app shows for the owner to paste that came from an
  installed (third-party) plugin.

## Constraints (from what is built, and what A1 says it will build)

Built, on this branch:

- `crates/server/src/secrets/` (`SecretsService`): the one reader of
  `secrets.toml`; `overview()` runs nothing; `check(CheckScope)` resolves a
  scope now, one check at a time, four secrets at a time, and answers the
  overview; states `unchecked`, `ok`, `not_set`, `empty`, `signed_out`,
  `unavailable`, `failed` with fixed sentences (`resolve.rs`); values kept
  five minutes, failures 30 seconds; `secrets_updated` (data `{}`) when a
  state changes. `crates/core/src/secrets.rs` holds the wire types.
- A built-in plugin's own command is "not signed in" when it fails or
  prints nothing (`resolve.rs`, `plugin_command`): GitHub's `gh auth token`.
- `PluginState::NeedsAuth { missing, message }` (`crates/core/src/plugin.rs`):
  `missing` lists the keys that did not resolve (`manager/run.rs`,
  `missing_secrets`); an empty `missing` means the service refused a
  credential it was given (`PluginError::Auth`, `run.rs`).
- The harness runs `claude -p --output-format stream-json` for a turn and
  `--output-format json` for a polish pass (`harness/claude.rs`); the
  parser (`harness/claude_parser.rs`) reads `system/init`, assistant text
  and `tool_use` lines, `result` (`is_error`, `result`) and `rate_limit_event`. A
  turn's failure is recorded as `Agent process failed: <reason>` and the
  agent ends `Dead` (`service.rs`, `record_failure`).
- The scheduler starts every startable intent in a pass; a failed start
  keeps the intent queued and the pass goes on with the next
  (`queue.rs`, `start_ready`). It wakes on `AgentUpdated` and
  `AgentClosed`. The limits gate is consulted only while a limit is on
  (`intents.rs`, `startable`; decision 21: "off is structural").
- The `settings` table holds JSON per key (`store.rs`, `get_setting`,
  `set_setting`); the agent defaults live there. No migration is needed
  to add a key.
- The daemon's own error codes include `bad_request`, `command_failed`
  (502, a command the daemon ran failed, fixed sentence),
  `turn_in_progress` (409), `io_error`.
- The app: the Workspace card is a button that opens the Workspace menu
  (`views/workspaces/card.rs`); its second line is where the Workspace
  runs (`workspace_vm.rs`, `runtime_line`: "This computer"). Settings has
  Appearance, Agent defaults, Source repositories, Limits
  (`view_models.rs`, `SettingsSection`). An intent's start error reads
  "The agent could not start: …" (`intent_vm.rs`). The left zone of the
  status bar shows "Queue held: …" for a limits hold (`limits_vm.rs`).
- `PROTOCOL` is 5 on this branch; the plugin contract is 1, with 2
  reserved for actions (D3).

Relied on and NOT built (A1's plans 2 to 4, B1's plans 2 and 3). Each is
named where it is used; this design depends on them as their plans say:

| From | What A2 uses |
| --- | --- |
| A1 plan 2 (`2026-11-28-secret-providers.md`) | `[provides.secrets]` and its overview row (`providers[].usable`, `message`); `signed_out_exit`; `[[commands]] env`; `PluginManager::run_command` giving a command its `env` secrets; `PluginsView`; renewal of a plugin held in `needs_auth` after a check; `fake-vault` |
| A1 plan 3 (`2026-11-29-the-agents-environment.md`) | `[agent_env]`; `AgentEnv`; the `AgentEnvSource` seam (`agent_env() -> Result<AgentEnv, String>`) and `AgentService::set_agent_env`; `child_env::agent_process_env` / `set_agent_env`; `SIGN_IN_VARIABLES` and `assigns_sign_in`; the 409 `agent_env_unresolved` on a message, a chat and Send, an intent's start error, a polish pass's start error, each with the source's sentence; the scheduler waking on `secrets_updated`; masking; `fake-claude`'s `FAKE_CLAUDE_ENV_*` files |
| A1 plan 4 (`2026-11-29-secrets-in-the-app.md`) | the Secrets section and `SecretCommands`; `secrets_vm`'s pointer form (`points_to_choices`, `field_label`, `pointer_of`) |
| B1 plans 2 and 3 (branch `feat/remote-runtimes`) | the `ssh` runtime (`destination`, `port`, `home`), so the app can say where to run a command on another machine |

## What the agent CLI's documentation says

Read on 2026-11-29, the pages themselves as Markdown from
code.claude.com/docs: `authentication`, `cli-reference`, `env-vars`,
`errors`, `headless`, `agent-sdk/typescript`, `settings-reference`,
`claude-directory`, `settings`, `devcontainer`, `troubleshoot-install`,
`commands`; and
`claude --help`, `claude auth --help`, `claude auth status --help`,
`claude auth login --help`, `claude auth logout --help`,
`claude setup-token --help` of the CLI on this computer (2.1.332). No
command of the CLI that signs in, signs out, checks a sign-in or runs a
prompt was run.

Confirmed by the pages:

1. **`claude auth status`** "Show[s] authentication status as JSON. Use
   `--text` for human-readable output. Exits with code 0 if logged in, 1 if
   not." The JSON has `authMethod`, one of `none`, `claude.ai`,
   `oauth_token`, `api_key`, `api_key_helper`, `third_party`;
   `configDirectory`, the configuration folder it uses (from 2.1.268); and
   `loginExpiresAt`, "a stored login's latest expected end date, or null"
   (from 2.1.318). It is a status command, not a turn: it sends no prompt,
   so it spends no token. This is the check of the agents' sign-in.
2. **`claude setup-token`** "opens the same browser authorization flow as
   `/login`" and prints "a one-year OAuth token"; "It does not save the
   token anywhere"; it is used as `CLAUDE_CODE_OAUTH_TOKEN`.
3. **`claude auth login`** works without a browser where it runs: "press
   `c` to copy the login URL", and paste the code back "at the `Paste code
   here if prompted` prompt". On macOS over SSH, when the Keychain refuses
   the write, it keeps the login in `.credentials.json` (mode 0600).
4. **`CLAUDE_CONFIG_DIR`** moves the configuration folder: "every
   `~/.claude` path … lives under that directory instead. The same applies
   to `.claude.json`, which otherwise sits at `~/.claude.json`"
   (`claude-directory`). So it moves the user's `settings.json`,
   `CLAUDE.md`, rules, skills, commands, subagents, output styles,
   workflows, plugins, `projects/` (session history and auto memory),
   keybindings and themes, and `.claude.json` ("App state, account details,
   UI toggles, personal MCP servers", and the record that first-launch
   setup was done: `devcontainer`). It moves `.credentials.json`, and on
   macOS keys the Keychain entry to the folder, "so a session with a
   different `CLAUDE_CONFIG_DIR` reads a different entry". It does not move
   what a repository keeps: its `.claude/` folder (`settings.json`,
   `settings.local.json`, `CLAUDE.md`, skills, subagents) and its
   `.mcp.json` still apply; nor managed settings, nor the Anthropic profile
   folder (`~/.config/anthropic`). Project and local settings cannot set
   `CLAUDE_CONFIG_DIR`, nor `CLAUDE_CODE_OAUTH_TOKEN`.
5. **Precedence**, highest first: cloud provider, `ANTHROPIC_AUTH_TOKEN`,
   `ANTHROPIC_API_KEY`, `apiKeyHelper`, `CLAUDE_CODE_OAUTH_TOKEN`, profile
   and federation, the stored login.
6. **A settings file's `env` block replaces the inherited value** "in most
   sessions", and `apiKeyHelper` may be set in "any file", a repository's
   `.claude/settings.json` included; in `-p` mode there is no trust prompt.
7. **A refused sign-in in `-p` and the SDK** carries "the structured error
   code `authentication_failed`" ("Failed to authenticate: OAuth token
   revoked…", "…401 OAuth token has expired…", "OAuth session expired and
   could not be refreshed"). The SDK's assistant message has `error`, one
   of `authentication_failed`, `oauth_org_not_allowed`, `account_on_hold`,
   `billing_error`, `rate_limit`, `overloaded`, `invalid_request`,
   `model_not_found`, `server_error`, `max_output_tokens`,
   `cloud_credential_error`, `unknown`. The result message has
   `api_error_status`, "the HTTP status code of the API error that
   terminated the conversation", and `credential_expires_at`.
8. **The init message has `apiKeySource`**: `ANTHROPIC_API_KEY`,
   `apiKeyHelper`, `/login managed key`, or `none` ("the session
   authenticates another way, such as a claude.ai login, a bearer token, or
   a cloud provider").

What a recorded real stream shows. `crates/server/tests/fixtures/claude_stream_hello.jsonl`
is a turn recorded from a real run of Claude Code 2.1.331 on a
subscription login (its `system/init` line says `"claude_code_version":
"2.1.331"`). Its `system/init` line carries `"apiKeySource": "none"`, and
its `result` line carries `"api_error_status": null`. Its history shows
that the `result` line also had `credential_expires_at`, removed when the
fixture was redacted of account metadata. `claude_stream_tool_use.jsonl`
carries `"apiKeySource": "none"` too. No recorded stream has an assistant
`error` (none records a failing run), and `claude_stream_rate_limited.jsonl`
and `claude_stream_rate_limit_after_result.jsonl` are hand-written: they
carry neither `apiKeySource` nor `api_error_status`. So the CLI's own
stream carries two of the three readings the hold uses; the third is the
SDK's type only.

Not confirmed, and how the design treats it:

- That the CLI's own stream carries an assistant `error` as the SDK's type
  does. The parser reads it when present; a 401 in `api_error_status`
  (seen in a real stream as a key) is the other way to see a refusal; one
  real failing run by the owner, never a test, settles it. A reading that
  is absent is "cannot tell" (see "A signal that is absent").
- Whether `auth status` contacts Anthropic, and whether it validates a
  `CLAUDE_CODE_OAUTH_TOKEN` or only sees that it is set. The design takes
  `auth status` as "what Claude Code says it would sign in with", never as
  proof that the service accepts it; only a turn proves that.
- Whether `auth status` applies a settings file's `env` block. If it does
  not, the per-turn `apiKeySource` still catches an API key that outranks
  the assignment.
- **Whether `auth status --json` names the account.** The pages promise
  `authMethod`, `configDirectory` and `loginExpiresAt` and nothing else;
  `/status` in an interactive session shows "Organization and Email rows"
  (`authentication`), and the SDK's `AccountInfo` type has `email`,
  `organization` and `subscriptionType`. The design reads those three
  names from the JSON when they are present, as optional fields (see "The
  account"), and works without them. If the CLI spells them otherwise,
  nothing is shown; one real `claude auth status --json` run by the owner
  settles the spelling.
- What a first run in a fresh configuration folder asks for. Without
  `.claude.json`, first-launch setup has not been done there; whether a
  non-interactive `-p` run with permissions bypassed trips over anything
  it would ask or record on first use is not documented (see "Risks").

## The design

### Words

| Word | Meaning here |
| --- | --- |
| Sign-in | One thing this daemon can be signed in to: its agents' Claude Code, a plugin's service, or a secrets provider. |
| Check | Finding a sign-in's state now, by running something that spends nothing. |
| Assignment | Which Claude subscription a Workspace's agents use: the machine's own sign-in, the Workspace's own sign-in folder, or sign-in variables in `[agent_env]`. |
| Own sign-in folder | `<home>/claude-config/`, a Claude Code configuration folder of this daemon's own, given to its agents as `CLAUDE_CONFIG_DIR`. |
| Hold | The agents' sign-in known to fail: no agent turn or intent start until it is fixed. |

### One service

A new module, `crates/server/src/sign_ins/`, holds `SignInService`. It is
made after the secrets service and the plugin manager, and depends on both
[owner: "SignInsService would depend on SecretsService"]; nothing it
depends on depends on it. It is the agent service's source of agent
environments: the daemon gives the agent service the sign-in service
(`set_agent_env`) where A1 plan 3 gives it the secrets service, and the
sign-in service asks the secrets service in turn. So every turn, every
intent start and every polish pass passes through it, and nothing in A1
changes shape.

| It is asked | By | It answers |
| --- | --- | --- |
| `overview()` | `GET /v1/sign-ins` | every sign-in and the settings; runs nothing |
| `check(scope)` | `POST /v1/sign-ins/check`; its own timer; changes | starts checks; answers at once |
| `agent_env()` | the agent service (A1 plan 3's `AgentEnvSource`) | the hold's sentence, or A1's environment with the own folder added |
| `note_turn(signal)` | the agent service, from a turn or a polish pass | nothing: records a refusal, a credential source, a success |
| `set_agents(..)`, `sign_agents_out()`, `set_settings(..)` | the routes below | done, or why not |

### What a sign-in is

**One per thing, not per secret.** [my call] A plugin's two secrets (an
account id and a token) are one sign-in; what the popover lists is
"GitHub", "Fake Vault", "Claude Code", as the owner's screenshot lists
Coder, Keeper, Jira and Browser.

| Kind | Id | There is one when |
| --- | --- | --- |
| `agents` | `agents` | always: one per daemon |
| `provider` | `provider:<plugin id>` | an enabled plugin fills the secrets role (A1 plan 2) |
| `plugin` | `plugin:<plugin id>` | an enabled plugin that is not a provider declares `[sign_in]`, or declares a secret with hosts (a credential sent to its service) |
| `app` | `app:<name>` | never from a daemon: reserved for a sign-in the app holds (below) |

A disabled plugin has no row: the Workspace does not use it now. A
provider's own secrets (its bootstrap, with no hosts) are not a sign-in of
their own; when they fail, the provider's row says so.

**States.**

| State | Meaning | Counts as signed out |
| --- | --- | --- |
| `signed_in` | the last check or use found it working | no |
| `signed_out` | the last check found it not signed in | yes |
| `refused` | it was there, and the service refused it | yes |
| `other_sign_in` | the agents run with another credential than the one assigned to them | yes |
| `unknown` | a check could not tell ("Cannot tell") | no |
| `unchecked` | nothing has looked since the daemon started | no |

`checking` is a flag beside the state, not a state [my call]: a row being
checked keeps its last state, so "2 signed out" does not flicker to 0 and
back while a check runs.

**From A1's states.** A plugin row is the worst of its sign-in secrets'
states, in the order `refused`, `signed_out`, `other_sign_in`, `unknown`,
`unchecked`, `signed_in`:

| A1 secret state | Sign-in state |
| --- | --- |
| `ok` | `signed_in` |
| `signed_out`, `not_set`, `empty` | `signed_out` (the fix is to sign in, or to point somewhere that has it) |
| `unavailable`, `failed` | `unknown` |
| `unchecked` | `unchecked` |

and `needs_auth` with an empty `missing` (the service refused what it was
given) is `refused`. A provider row comes from A1's `providers[]` and from
its declared check (below): `usable: false` is `unknown` with A1's
sentence; with no check declared, it is the worst state of the secrets
that point at it, or `unchecked` when none does. A row's `checked_at` is
the newest `checked_at` of the secrets it is made of, or when its own check
ended.

**On the wire** (`smithagents_core::sign_ins`), `GET /v1/sign-ins`:

```json
{
  "interval_mins": 15,
  "sign_ins": [
    {
      "id": "agents", "kind": "agents", "plugin_id": null, "name": "Claude Code",
      "state": "refused", "checking": false,
      "message": "Claude Code refused the agents' sign-in.",
      "checked_at": "2026-11-29T10:42:07Z",
      "sign_in": {"how": "run", "label": "Claude Code",
                  "run": ["claude", "auth", "login"],
                  "env": {"CLAUDE_CONFIG_DIR": "/path/to/home/claude-config"},
                  "help": null},
      "sign_out": {"label": "Claude Code", "run": ["claude", "auth", "logout"],
                   "env": {"CLAUDE_CONFIG_DIR": "/path/to/home/claude-config"},
                   "by_daemon": true},
      "agents": {
        "choice": "own_folder", "variables": [],
        "folder": "/path/to/home/claude-config",
        "label": "Max (personal)", "assigned_on": "2026-11-29",
        "auth_method": "claude.ai",
        "account": {"email": "owner@example.com", "organization": "Example Org",
                    "subscription": "max"},
        "ends_at": "2026-12-20T17:04:11Z", "ends_by": "login",
        "last_turn": {"at": "2026-11-29T10:42:07Z", "found": "refused"},
        "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z"}
      }
    },
    {
      "id": "provider:fake-vault", "kind": "provider", "plugin_id": "fake-vault",
      "name": "Fake Vault", "state": "signed_out", "checking": false,
      "message": "Fake Vault is not signed in", "checked_at": "2026-11-29T10:30:00Z",
      "sign_in": {"how": "run", "label": "Fake Vault CLI", "run": ["fake-vault", "login"], "env": {}, "help": null},
      "sign_out": {"label": "Fake Vault CLI", "run": ["fake-vault", "logout"], "env": {}, "by_daemon": false},
      "agents": null
    },
    {
      "id": "plugin:github", "kind": "plugin", "plugin_id": "github",
      "name": "GitHub", "state": "signed_in", "checking": true,
      "message": null, "checked_at": "2026-11-29T10:30:02Z",
      "sign_in": {"how": "run", "label": "GitHub CLI", "run": ["gh", "auth", "login"], "env": {}, "help": null},
      "sign_out": {"label": "GitHub CLI", "run": ["gh", "auth", "logout"], "env": {}, "by_daemon": false},
      "agents": null
    }
  ]
}
```

- Rows are in this order: `agents`, providers by name, plugins by name.
- `interval_mins` is `null` for "Only when asked".
- `sign_in.how` is one of: `run` (a command the owner runs where the
  daemon runs: `label`, the command's `[[commands]]` label; `run`; `env`;
  optional `help`); `token` (the agents' token steps:
  `{"how": "token", "variable": "CLAUDE_CODE_OAUTH_TOKEN"}`); `secrets`
  (point it in Settings, Secrets: `{"how": "secrets", "help": "<the
  secret's help>"}`). `sign_in` is `null` when nothing can be said.
- `sign_out` is `null` when there is nothing to sign out (a token, a
  plugin without a declared sign-out). `by_daemon` is true only for the
  agents' own folder (see "Signing out").
- `agents.choice` is `machine`, `own_folder` or `secrets`; `variables` the
  sign-in variables `[agent_env]` names, sorted; `folder` the own folder's
  absolute path on the daemon's machine (with `own_folder` only);
  `auth_method` the CLI's last `authMethod` as it spells it, `null` when
  unknown; `account` is `null` or the account fields the last check read
  (each optional, see "The account"); `ends_by` is `token_year` or
  `login`; `last_turn` is `null` or what the last turn showed of the
  sign-in, `found` one of `assigned`, `other`, `refused`, `not_sign_in`,
  `nothing` (see "A signal that is absent"); `hold` is `null` or
  `{"reason", "since"}` with `reason` one of `refused`, `account_on_hold`,
  `organization`, `signed_out`, `other_sign_in`, `gone`.
- No field carries a value, a reference or a command's output. Of what
  the CLI printed, only `authMethod`, `loginExpiresAt` and the account
  fields are sent, and the account fields only in this answer.

**A sign-in the app holds** (B2's Coder connection, client-side [decided]).
The daemon never lists one. The app's model keeps its own rows, of kind
`app` and id `app:<name>`, in the same type; its view model shows the
daemon's rows followed by its own, counts both for the card, and checks its
own on the daemon's `interval_mins`. B2 defines the Coder row and its
check; A2 only builds the merge.

### The manifest: `[sign_in]`

A plugin says it needs a sign-in, and how a person signs in, in a table of
its own. The declaration says what; a binding says how it is fulfilled
[owner: "a command is one binding among several"]. One binding is built,
a command, as A1 did for providers.

```toml
# The test provider's (A1 plan 2's fake-vault), every key shown:
[sign_in]                        # optional; see the default below
label = "Fake Vault"             # default: the plugin's name; 1 to 64 characters
secrets = []                     # the declared secrets it is made of; default: every secret with hosts
help = "Sign in with the Fake Vault CLI where the daemon runs."   # optional; at most 300 characters

[sign_in.command]                # the binding
command = "fake-vault"           # one of the manifest's [[commands]]
sign_in = ["login"]              # shown to the owner; never run by the daemon
sign_out = ["logout"]            # optional; shown; never run by the daemon
check = ["status"]               # optional; run by the daemon to check
signed_out_exit = [4]            # optional, with check only; 1 to 255

# The built-in GitHub plugin's (its secret's `gh auth token` is the check):
[sign_in.command]
command = "gh"
sign_in = ["auth", "login"]
sign_out = ["auth", "logout"]
```

- Without `[sign_in]`, a plugin with a secret that has hosts gets a row
  made of those secrets, labelled with its name, whose `sign_in` is
  `{"how": "secrets", "help": <the first secret's help>}`. Every plugin that
  exists today shows up with no manifest change.
- `secrets` names declared keys, each once; `[]` is allowed only with a
  `check` (a provider whose sign-in is its own login, such as a vault's).
- Each argument of `sign_in`, `sign_out` and `check` is 1 to 128
  characters with no control character; at most 16 each.
- `check` runs as `PluginManager::run_command` runs a built-in plugin's
  command (A1 plan 2: its `env` secrets set, no shell, the daemon's home as
  its folder, 10 seconds, at most 64 KiB read), and only its exit status is
  used: 0 is `signed_in`, a `signed_out_exit` code is `signed_out`,
  anything else is `unknown`. What it printed is dropped unread.
- **Only a built-in plugin's command lines are shown or run.** An installed
  plugin's `[sign_in.command]` is read and checked, its `check` is never
  run (its commands do not run, as today), and its `sign_in` and `sign_out`
  are never shown: a person would paste them into a shell. It shows its
  `help` only. [my call]
- The built-in GitHub manifest and the test provider's gain the tables
  above.
- **The contract stays at 1.** `[sign_in]` is a declaration the host reads;
  no function and no type on the wire. A sign-in fulfilled by code (a
  plugin's own check function, a device-code flow the daemon runs) needs a
  function in the contract and waits for a later version; until then the
  manifest's strict tables refuse such a binding.
- New `ManifestError` variants, each with its `rule()` sentence:

  | Variant | `rule()` |
  | --- | --- |
  | `SignInUnknownSecret` | `a sign-in names a secret the plugin does not declare` |
  | `SignInRepeatedSecret` | `a sign-in names a secret twice` |
  | `SignInNothingToCheck` | `a sign-in with no secrets needs a check command` |
  | `SignInUnknownCommand` | `a sign-in's command is not one the plugin declares` |
  | `SignInBadArgument` | `a sign-in's command has an argument that is empty, too long or holds a control character, or more than 16` |
  | `SignInExitWithoutCheck` | `a sign-in's signed_out_exit needs a check command` |
  | `SignInBadExit` | `a sign-in's exit codes must be 1 to 255` |

  `label` and `help` are checked with `check_text` (`BadText`).

### The agents' sign-in: the assignment

Three choices, one per daemon, kept by the sign-in service:

| `choice` | What the agents' processes get | Who keeps the credential |
| --- | --- | --- |
| `machine` (the default) | what A1 plan 3 gives them: the sign-in variables `[agent_env]` names, if it names any ("in Secrets, not kept"); else whatever Claude Code finds where the daemon runs: the user's default configuration folder (`~/.claude`), shared by every daemon of that user there that has no assignment, and whatever the daemon's environment holds | Claude Code, in the user's default folder; or the owner's pointer |
| `own_folder` | `CLAUDE_CONFIG_DIR=<home>/claude-config`, added by the sign-in service to the agents' environment | Claude Code, in that folder: `.credentials.json` (mode 0600) on Linux and Windows, a Keychain entry keyed to the folder on macOS |
| `secrets` | the sign-in variables `[agent_env]` names, as A1 plan 3 builds it (a `CLAUDE_CODE_OAUTH_TOKEN` from `claude setup-token` behind a pointer, or a `CLAUDE_CONFIG_DIR`, or another of `SIGN_IN_VARIABLES`), kept | wherever the owner's pointer reads it: a vault, a password manager's command, a variable |

- **`own_folder` is the recommended choice** [my call]: two steps for the
  owner, no pointer, no vault, the same on every machine; Claude Code keeps
  and renews its own login there. A token is the alternative where nobody
  can run a login (a container built without a shell), or when a login
  that lasts a year without renewal matters more.
- With either assignment, `assigns_sign_in` is true for the agents'
  environment, so none of the 19 `SIGN_IN_VARIABLES` is inherited from the
  daemon's own environment (A1 plan 3, Decision 1). With `own_folder` this
  holds because the daemon's `CLAUDE_CONFIG_DIR` is in the `AgentEnv` the
  sign-in service answers; being a given variable of 8 bytes or more, the
  folder's path is masked in what a turn prints, harmlessly.
- `own_folder`: the daemon makes the folder (mode 0700) when the choice is
  made. SmithAgents never reads, writes, copies or removes anything in it.
  It stays when the choice changes (it holds the login).
- **What agents with their own folder stop reading.** `CLAUDE_CONFIG_DIR`
  replaces `~/.claude` and `~/.claude.json` for them (the documentation's
  list is under "What the agent CLI's documentation says", item 4): the
  owner's own Claude Code settings, `CLAUDE.md`, plugins, skills, commands,
  subagents, auto memory and personal MCP servers are not read by these
  agents, who start from an empty folder. What a repository keeps in its
  own `.claude/` and `.mcp.json`, and managed settings, still apply. The
  Assign form says so before the owner chooses (texts under "The app"); the
  guide says how to copy a `settings.json` or `CLAUDE.md` into the folder.
- **Changing to or from `own_folder` moves the agents' Claude Code
  sessions**: a session made under one folder cannot be resumed under the
  other. So that change forgets every agent's CLI session id (the chats in
  SmithAgents are kept), and the next message of each agent starts a new
  session. It is refused while any turn is in flight: 409
  `turn_in_progress`. [my call]
- **The folder is in the daemon's home, and three things follow:**
  - *A copy of the home* (a backup) copies the stored login with it on
    Linux and Windows (`.credentials.json`); on macOS the login is in the
    Keychain and is not in the copy. The guide says so, and that
    `claude-config/` is the one thing in a daemon home to leave out of a
    copy that leaves the machine.
  - *Removing a Workspace* in the app deletes nothing (`docs/workspaces.md`,
    "Removing a Workspace"): its folder stays, `claude-config/` and the
    login in it stay signed in, and its daemon works through what it has
    queued with that login, then stops once idle. Deleting the folder by
    hand deletes the login on Linux and Windows; on macOS the Keychain
    entry outlives the folder. So the Remove question gains a sentence
    (texts under "The app"), and the guide's "To delete a Workspace's data"
    says to sign its agents out first.
  - *An agent can read its own daemon's sign-in folder.* Agents run
    unattended, as the same user, with permissions bypassed: an agent can
    read `<home>/claude-config/` (and on macOS ask the Keychain for its
    entry), as an agent can read the user's default `~/.claude` today, and
    as it can read another Workspace's folder of the same user. The folder
    keeps Workspaces' subscriptions apart in what Claude Code signs in
    with; it does not keep an agent from a credential, its own or another
    Workspace's. Keeping files apart takes another user or a container
    (B2).
- **The choice is kept once the owner makes it.** [my call] `secrets` and
  `own_folder` are set only through `PUT /v1/sign-ins/agents` (the Assign
  form, or **Keep it** on a row whose sign-in variables are in Secrets but
  not kept). With `machine`, sign-in variables written into `[agent_env]`
  are used exactly as A1 plan 3 uses them, and the row says they are not
  kept. With `secrets`, an assignment that disappears (the pointer removed
  in Secrets, the file edited) does not fall back: the agents' sign-in
  becomes `signed_out` with the hold `gone`, and no turn runs until the
  owner assigns one again or chooses the machine's own sign-in. A Workspace
  whose owner gave it a subscription of its own never runs on another one
  without a word.
- `PUT /v1/sign-ins/agents` refuses `own_folder` while `[agent_env]` names
  a sign-in variable (`sign_in_assigned_in_file`). `machine` is accepted
  with or without them (it means "not kept"). `secrets` while it names
  none is accepted and is the hold `gone` until a pointer is set: the
  app's token flow sends it first and the pointer second, so no step of a
  change leaves the agents on the machine's sign-in, even when the second
  call fails.
- If `[agent_env]` gains a sign-in variable by hand while the choice is
  `own_folder`, both are set; Claude Code's precedence lets a token win
  over the folder's login, and the check reports `other_sign_in` (below).

**Notes kept with the assignment.** A `label` the owner gives it
("Max (personal)"), shown on the card and in the popover, because nothing
the CLI documents promises to name the account (the account fields below
may). An `assigned_on` date: set to today
when the choice changes, editable (for a token, the day it was made).
**When it ends**: for a token, `assigned_on` plus 365 days (`ends_by:
token_year`), shown as "about"; for a login, the CLI's `loginExpiresAt`
(`ends_by: login`).

- A label is 1 to 60 characters after trimming, on one line, with no
  control character, and does not contain `sk-ant-` (a pasted token). It is
  never logged and never in an error.
- `assigned_on` is a date `YYYY-MM-DD`, not after today on the daemon's
  clock.
- A turn's `credential_expires_at` (seen in a real stream), when it parses
  as a time, also sets `ends_at` for a login.

**The account.** [my call] "Which account is this Workspace on" is the
owner's first question. When the agents' check finds, at the top of
`claude auth status --json`, a string `email` (at most 254 characters),
`organization` (at most 128) or `subscriptionType` (at most 64), each with
no control character, the agents' row carries it as `account.email`,
`account.organization`, `account.subscription`; any of them may be
missing, and a value that breaks its bound is dropped. These are optional
fields, read when present: the documentation does not promise them (see
"What the agent CLI's documentation says").

- Held in the daemon's memory only, replaced by each check, dropped when
  the assignment changes; never stored, never logged, never in an event,
  never in an error. Sent only in the answer of `GET /v1/sign-ins`, which
  only the holder of the daemon's token gets; every other sign-in route
  answers without a body. `Debug` of the type that holds them prints
  `account: Some(..)`.
- Shown in the popover and in Settings beside the label, never on the card
  (a card is on screen whenever the app is).
- Tests use made-up accounts only (`owner@example.com`, `Example Org`).

### Several subscriptions, step by step

The owner has three subscriptions. Workspace "Local" (home
`~/.smithagents`) and Workspace "Studio" (home
`~/.smithagents/app-workspaces/<id>/`) run on this computer as the same
user; Workspace "build box" runs on another machine over SSH (B1 plans 2
and 3).

1. **Local.** Sign-ins → Claude Code → **Assign…** → "This Workspace's own
   sign-in folder", label "Max (personal)", **Save**. The daemon makes
   `~/.smithagents/claude-config/`, keeps the choice, and its check says
   "This Workspace's own sign-in folder has no Claude Code login yet."
   **Sign in** shows: in a terminal on this computer, run
   `CLAUDE_CONFIG_DIR='/path/to/.smithagents/claude-config' claude auth login`
   and sign in in the browser with the first subscription's account. Then
   **Check now**: the daemon runs `claude auth status --json` with the
   agents' environment; it exits 0 with `authMethod` `claude.ai` and that
   folder as `configDirectory`: "Signed in", "The login ends by …", and,
   if Claude Code names it, the account beside the label.
2. **Studio.** The same; its folder is
   `~/.smithagents/app-workspaces/<id>/claude-config/`; the second
   subscription's account. Two daemons, two homes, two folders: Claude Code
   keys each login to its folder, so neither daemon's agents sign in with
   the other's. (Both run as the same user: see "An agent can read its own
   daemon's sign-in folder".)
3. **build box.** The same, through `ssh dev@build.example`; the folder is
   on that machine. Claude Code prints an address to open in a browser on
   this computer and asks for the code it then shows. Or a token: run
   `claude setup-token` on this computer, signing in with the third
   account; keep the token on build box where only `dev` can read it (a
   password manager's command, or a file of mode 0600); write
   `CLAUDE_CODE_OAUTH_TOKEN = { command = ["cat", "/path/to/claude-token"] }`
   under `[agent_env]` in build box's `~/.smithagents/secrets.toml` (a
   command pointer is written by hand, A1); the agents' row then reads "In
   Secrets (CLAUDE_CODE_OAUTH_TOKEN), not kept"; **Keep it** (with the label
   and the day the token was made) makes it `secrets`; **Check now**
   (`authMethod` `oauth_token`).

**What stops one Workspace's agents from using another's subscription:**

- *Inherited variables.* Every local daemon gets the app's environment.
  With an assignment, none of the 19 sign-in variables of that environment
  reaches the agents (A1 plan 3), so a token exported for one cannot reach
  another.
- *The user's default folder* (`~/.claude`, one per user). With
  `own_folder`, Claude Code never looks at it: `CLAUDE_CONFIG_DIR` replaces
  it, settings included. With a token, its stored login is outranked by the
  token, but its `settings.json` still applies: an `env` block or an
  `apiKeyHelper` there outranks the token. The check sees it (`authMethod`
  `api_key` or `api_key_helper` where `oauth_token` was expected) and so
  does each turn (`apiKeySource`); both give `other_sign_in`, which holds.
  This is why `own_folder` is recommended on a computer the owner also uses
  Claude Code on.
- *A repository's settings.* A repository's `.claude/settings.json` can set
  `apiKeyHelper` or `ANTHROPIC_API_KEY` for every agent working in it. The
  check runs in the daemon's home and cannot see it; a turn's
  `apiKeySource` can, and holds after that turn.
- *A missing assignment.* Once kept, refused, never a fallback.
- *Workspaces without an assignment* share the machine's sign-in. The card
  and the popover say "Not assigned" so this is never a surprise.

**What the app can and cannot verify.** It can show: what is assigned; that
Claude Code, run with the agents' environment, says it is signed in, with
which method and which folder; the account Claude Code names, when it names
one (an optional reading); when a stored login ends; that each turn used a
subscription and not an API key, when the turn says so; that a turn was
refused. It cannot show: which account a sign-in belongs to when Claude
Code does not name it (then the label is the owner's word only); that a
token is still accepted before a turn uses it; that
two Workspaces' pointers lead to two different tokens; a bearer token or a
cloud credential that a repository's settings set (both read as
`apiKeySource: none`).

**Per daemon only.** [my call, the coordinator's recommendation in decision
37] Every agent and every container of one daemon uses that daemon's
assignment. A sign-in per agent or per container would cost: a pool of
sign-ins per daemon and a rule for which agent takes which; the plan's
usage windows (C1 reads them from the CLI's rate-limit line) and the plan
hold kept per sign-in instead of per daemon, against "the limit is owned by
each instance of a daemon" [owner]; masking and the environment rule per
pool member; and the queue choosing a sign-in with room. B2's container per
agent (the daemon stays native [owner]) gives every container the daemon's
assignment: with `own_folder`, B2 decides how the folder reaches each
container (the dev-container page mounts it and sets `CLAUDE_CONFIG_DIR`).

### Signing in

**SmithAgents never signs in.** [my call, in line with B1's "SmithAgents
never signs in for you"] The daemon cannot open a browser where it runs
and keeps no credential, so every sign-in is done by the owner, with the
command of the program that keeps the login, where the daemon runs; then
**Check now**. The app
shows the exact command, quoted for a POSIX shell, with **Copy**, and where
to run it:

| Where the daemon runs | The line before the command |
| --- | --- |
| this computer (local; also local Docker, where the daemon stays native) | `In a terminal on this computer, run:` |
| another machine over SSH (B1 plans 2 and 3) | `In a terminal, run ssh dev@build.example, then:` (`ssh -p 2222 dev@build.example` with a port) |
| a Coder space or a pod (B2) | B2's line |

| Kind | How the owner signs in |
| --- | --- |
| a plugin with `[sign_in.command]` (built in) | its `sign_in` command, e.g. `gh auth login` |
| a plugin without it, or installed | its `help`, and the pointer in Settings, Secrets |
| a provider | its `sign_in` command, e.g. `fake-vault login` |
| the agents, `own_folder` | `CLAUDE_CONFIG_DIR='<folder>' claude auth login` |
| the agents, `machine` | `claude auth login` |
| the agents, a token | the token steps (texts below) |

**No `store` binding.** [my call] A1 left it to A2. Every sign-in above
ends with a program keeping its own login (GitHub CLI's configuration, the
vault's CLI, Claude Code's folder) or with the owner putting a token behind
a pointer; no flow hands the daemon a token to keep, so there is nothing to
store. A `store` binding belongs with a sign-in the daemon itself runs
(a device-code flow through the plugin's own HTTP), which needs a newer
contract and is later work. Nothing here closes it off.

Room left: when the center's Terminal tab exists (not built), **Sign in**
can open it on the daemon's machine with the command typed and not run.

### Checks

**What a check runs:**

| Kind | It runs |
| --- | --- |
| `plugin` | A1's `check(Plugin(id))` (its secrets resolved now; GitHub's `gh auth token`), then its declared `check`, if any; the worse of the two |
| `provider` | its declared `check`; without one, A1's `check(Plugin(p))` of each plugin whose sign-in secrets point at it |
| `agents` | `claude auth status --json` (below) |

**The agents' check:**

1. With the hold `gone`, nothing runs: the row stays as it is.
2. The agents' environment is put together as a turn's is: A1's
   `agent_env()` plus the own folder. A sign-in variable that does not
   resolve is `signed_out`, naming it; another variable that does not is
   `unknown` (Claude Code is not asked).
3. The harness's `claude` (the daemon's `--claude-bin`) runs as
   `claude auth status --json`, in the daemon's home, with that environment
   (`child_env::set_agent_env`), standard input closed, standard error
   dropped, in a process group of its own, at most 10 seconds, at most
   64 KiB read.
4. Exit 1 is `signed_out`. Exit 0 with output that parses: the
   `authMethod` is compared with what the assignment expects; with
   `own_folder`, `configDirectory`, when present, is compared with the
   folder inside the daemon and never kept or sent; `loginExpiresAt`, when
   it parses as a time, becomes `ends_at`; the account fields are read as
   "The account" says. Anything else is `unknown`.

What is in effect decides what is expected, whatever the choice (with
`machine`, sign-in variables in `[agent_env]` are in effect too):

| In effect | Expected `authMethod` | Expected `apiKeySource` of a turn |
| --- | --- | --- |
| no sign-in variable, no own folder | any | any |
| the own folder; or only `CLAUDE_CONFIG_DIR` in `[agent_env]` | `claude.ai` | `none` |
| `CLAUDE_CODE_OAUTH_TOKEN` (and no higher credential) | `oauth_token` | `none` |
| `ANTHROPIC_API_KEY` (and no `ANTHROPIC_AUTH_TOKEN`, no provider switch) | `api_key` | `ANTHROPIC_API_KEY` |
| a provider switch | `third_party` | `none` |
| other sign-in variables | any | any |

**When checks run:**

- **On request**: `POST /v1/sign-ins/check`, all rows or one. A check on
  request always runs, except that it joins a check of the same row that is
  already running.
- **After a change**: the agents' row on `secrets_updated` and on any
  change of its own choice or settings, two seconds after the last change
  and at most once every 30 seconds. Plugin and provider rows are not
  checked on a change: they are recomputed from A1's overview and the
  plugins' states on `secrets_updated` and `plugin_updated`.
- **On the interval**: every row, every `interval_mins`. Default 15; the
  choices are 5, 15, 30, 60, 240 and 1440 minutes, or `null`, "Only when
  asked". [my call] At the daemon's start the agents' row is checked at
  once, in the background (it decides whether the queue holds); the other
  rows first at one interval after the start (a plugin's first run resolves
  its secrets anyway).

**Where the interval is kept: with each daemon, in Workspace scope.**
[my call] The architecture's sketch put "Sign-ins (how often the app
checks)" under app scope. But the checks run in each daemon, also while no
app is connected (a remote daemon runs for days unseen), and each daemon
owns its own as it owns its limits [owner]; a remote with a metered vault
can be checked less often than this computer. A1 moved Secrets to
Workspace scope for the same reason.

**What stops checks from piling up or hammering a service that is down:**

- One check per row at a time; a second request joins the first.
- At most four rows checked at once.
- An interval or change check skips a row checked in the last 60 seconds.
- A row whose check ended `unknown` backs off: its next interval check
  waits twice as long as the last wait, from the interval up to 4 hours (or
  the interval, if longer). A check on request, a change, or a check that
  ends in any other state resets it.
- A1's own memory still applies under it (a value five minutes, a failure
  30 seconds).
- Checks do not keep the daemon from its idle exit.

**What a check's output may contain, and where it goes.** A secret's
command (`gh auth token`) prints a token: A1 already keeps it only as a
`Secret` and drops it. A declared `check` command and `claude auth status`
may print anything: the first is never read past its exit status; of the
second, only the exit status, the three documented fields and the three
account fields leave the code that parses it, each bounded (`authMethod`
must be one of the six spellings or it is `null`; `loginExpiresAt` must
parse as a time; the account fields as "The account" says). Neither output
is logged, kept or quoted in a sentence, and nothing of it is put in an
event or in any answer but the account fields in `GET /v1/sign-ins`; the
log says "unreadable", "exit status N" or "did not answer", never a byte of
it.

### When the agents' sign-in fails: the hold

**What a turn tells the sign-in service.** The parser gains three
readings (and ignores each when it is absent):

- `system/init`'s `apiKeySource` (`ANTHROPIC_API_KEY`, `apiKeyHelper`,
  `/login managed key`, `none`; any other value is ignored);
- an `assistant` line's `error` of `authentication_failed`,
  `account_on_hold` or `oauth_org_not_allowed`: a sign-in refusal (no other
  category is one: `billing_error` and `rate_limit` are not sign-in
  reasons, and C1's plan hold already reads the rate limit);
- a `result` line's `api_error_status` of 401: a sign-in refusal.

A polish pass's `json` result is read for `api_error_status` the same way.
The agent service passes each to `note_turn`; the turn itself is recorded
as today (its chat shows the CLI's own message after "Agent process
failed:").

**A signal that is absent is "cannot tell".** [my call] Another version of
Claude Code may print none of the three readings. The rule: the service
holds only on a reading that is there, and claims a sign-in was used only
on a reading that is there. Each turn sets the agents' `last_turn`:

| The turn | `found` | What follows |
| --- | --- | --- |
| a refusal reading (`error` of the three categories, or `api_error_status` 401) | `refused` | the hold |
| an `apiKeySource` other than the expected one | `other` | the hold `other_sign_in` |
| completed, not an error, `apiKeySource` present and as expected | `assigned` | the row becomes `signed_in`, `checked_at` the turn's end |
| failed, its `result` line has the key `api_error_status` (null, or not 401), no refusal reading | `not_sign_in` | nothing: the row stays as it was |
| anything else: completed without `apiKeySource`; failed with no `result` line, or one without `api_error_status`, and no `error` | `nothing` | nothing: the row stays as it was, and says it cannot tell |

A `nothing` turn neither holds nor counts as a use; the row's state stays
what the last check found, and the app shows the sentence for `nothing`
under it (texts under "The app"). So a CLI that stops printing these
readings makes the hold fall back to today's behaviour for that turn,
said in a sentence, never a silent claim that the sign-in was checked.

**What holds.** The agents' row holds when its state is `refused` (from a
turn), `signed_out` (from a check, or `gone`) or `other_sign_in` (from a
check or a turn). While it holds, the sign-in service's `agent_env()`
answers the hold's sentence instead of an environment, at once, resolving
nothing. Through the paths A1 plan 3 builds for "the agents' environment
cannot be put together":

- a message or a chat to any agent is refused before it is kept: 409
  `agent_env_unresolved` with the sentence;
- Send answers the same 409 and the intent stays as it was;
- a queued intent's start fails before anything is made (no agent, no
  worktree, no branch), its `last_start_error` is
  `could not start the agent: <sentence>`, the app reads "The agent could
  not start: <sentence>", and it is tried again at later passes, each
  failing at once;
- a polish pass fails to start: `polish pass N could not start: <sentence>`.

So at most the intents whose turns were already running when the refusal
came (the queue limit's worth) fail; the rest wait, untouched. [my call:
this is A1's start failure, not a limits hold; see "Approaches
considered"] `unknown` and `unchecked` never hold: nothing says the
sign-in fails. A hold does not keep the daemon from its idle exit (it is
kept across a restart, below).

**When it lifts.**

| Held because | It lifts when |
| --- | --- |
| `signed_out` from a check | a check finds the agents signed in |
| `other_sign_in` from a check | a check finds the expected method (and folder) |
| `refused`, `account_on_hold`, `organization`, `other_sign_in` from a turn | a check asked for by a person (Check now, Check all) finds the agents signed in with the expected method; or the assignment changes and the check that follows does |
| `gone` | an assignment comes back, or the owner chooses the machine's own sign-in |

An interval check never lifts a turn's refusal: `auth status` cannot tell a
revoked token from a good one, and lifting on it would spend one queued
intent per interval. A person's check can be wrong the same way; then one
intent fails and the hold is back, which is what that person asked for.

- **The hold is kept**, in the sign-in record, with its reason, when it
  began, and a digest of what was assigned (the choice and the sign-in
  variables' origins as A1's overview shows them; SHA-256, hex; pointers,
  never a value). It survives a restart. "The assignment changes" means
  that digest differs.
- A lifted hold publishes `sign_ins_updated`, which wakes the scheduler
  (beside A1 plan 3's `secrets_updated`): the queue starts again with no
  other step.
- The hold's beginning is logged at `warn` with its reason, its end at
  `info`, refusals while it holds at `debug`.
- Known gap: an intent whose turn hit the refusal stays `Sent` with its
  agent `Dead`; after the fix, a message to that agent resumes it.

### Signing out

The daemon holds no credential, so "sign out" means signing out the
program that holds it. **The daemon runs a sign-out only for the agents'
own folder**, which belongs to this Workspace alone; everywhere else a
program's sign-out signs every program of that user out on that machine,
so the app shows the command and says so. [my call]

| Kind | Sign out |
| --- | --- |
| agents, `own_folder` | after the app asks, `POST /v1/sign-ins/agents/sign-out` runs `claude auth logout` with the agents' environment (10 seconds); the row is checked again, `signed_out`, and the queue holds |
| agents, `machine` | shows `claude auth logout` and that it signs the user's own Claude Code and every unassigned Workspace there out |
| agents, a token | none: a token is not signed out from SmithAgents; **Change…** assigns another, and removing a kept pointer leaves the hold `gone` |
| plugin or provider with `sign_out` | shows the command and its scope |
| plugin or provider without | none |

### Routes and events

All behind the daemon's token. Errors are
`{"error": "<code>", "message": "<text>"}`; no refusal repeats what the
client sent.

| Route | Body | Answer |
| --- | --- | --- |
| `GET /v1/sign-ins` | | 200, the overview; runs nothing; the only answer that carries the account fields |
| `POST /v1/sign-ins/check` | `{}` or `{"id": "agents"}` | 202, no body; the rows read `checking: true` until their results arrive, each change announced by `sign_ins_updated` |
| `PUT /v1/sign-ins/settings` | `{"interval_mins": 15}` or `{"interval_mins": null}` | 204 |
| `PUT /v1/sign-ins/agents` | `{"choice": "own_folder", "label": "Max (personal)", "assigned_on": null}` | 204; the agents' row is checked again |
| `POST /v1/sign-ins/agents/sign-out` | `{}` | 204, once `claude auth logout` ended; the agents' row is checked again |

The client reads `GET /v1/sign-ins` after each of the others, as A1 plan
4's link reads the secrets overview after each command.

The agents' body has all three members: `choice` (`machine`,
`own_folder`, `secrets`); `label`, a string or `null` (no label);
`assigned_on`, a date or `null`, which keeps the date, or sets today when
the choice changes. Every body is `deny_unknown_fields`.

| Status | Code | Message |
| --- | --- | --- |
| 400 | `bad_request` | check: `the body must be {} or {"id": "<sign-in id>"}`; the others: the existing sentence for a body of the wrong shape |
| 404 | `sign_in_not_found` | `no sign-in by that id` |
| 400 | `invalid_interval` | `The interval is 5, 15, 30, 60, 240 or 1440 minutes, or null for only when asked.` |
| 400 | `invalid_label` | `A label is 1 to 60 characters on one line.` / `That looks like a token. A label is a name for the subscription, such as "Max (personal)".` |
| 400 | `invalid_date` | `The date is YYYY-MM-DD and not after today.` |
| 409 | `sign_in_assigned_in_file` | `The agents' sign-in is assigned in secrets.toml (NAME). Remove it in Settings, Secrets first.` (NAME is one of `SIGN_IN_VARIABLES`, a fixed list) |
| 409 | `not_own_folder` | `Only this Workspace's own sign-in folder can be signed out from here.` |
| 409 | `turn_in_progress` | (existing code) `An agent's turn is running. Change the agents' sign-in folder when no turn is running.` |
| 502 | `command_failed` | (existing code) `Claude Code could not sign out (exit status N).` / `Claude Code did not sign out within 10 s.` |
| 500 | `io_error` | (existing code) `This Workspace's sign-in folder could not be made.` / `The sign-in settings could not be saved.` |

Event on `/v1/events`: `{"type": "sign_ins_updated", "data": {}}`, sent
when the overview a client would read has changed (a state, `checking`, a
sentence, a time, the settings, the hold), never for nothing. The app reads
the overview again.

### What is stored

Nothing that is a credential.

| What | Where |
| --- | --- |
| the interval, the agents' choice, label, `assigned_on`, the hold | the `settings` table, key `sign_ins`; no migration |
| states, messages, `checked_at`, `checking`, back-off, `last_turn`, what the CLI last said (the account fields among it) | the daemon's memory |
| the agents' own folder | `<home>/claude-config/`, made by the daemon, filled only by Claude Code |

```json
{"version": 1, "interval_mins": 15,
 "agents": {"choice": "own_folder", "label": "Max (personal)", "assigned_on": "2026-11-29"},
 "hold": {"reason": "refused", "since": "2026-11-29T10:42:07Z", "under": "<sha256 hex>"}}
```

A missing record is the default: 15 minutes, `machine`, no hold.

### The app

**The Workspace card.** Under its button, in the card's frame, a small
button of its own (the card's button keeps opening the Workspace menu):

| When | It reads | Tone |
| --- | --- | --- |
| one or more rows count as signed out | `1 signed out`, `2 signed out` | warn |
| every row `signed_in` | `Signed in` | muted |
| otherwise | `Sign-ins` | muted |
| not connected, or no overview yet | nothing is shown | |

Its accessible label: `Sign-ins: 2 signed out`, `Sign-ins: all signed in`,
`Sign-ins`. With an agents' label, the card's second line reads
`This computer · Max (personal)`. In the compact pane there is no button;
the tooltip and the accessible label end with `, 2 signed out`. A click
opens the popover.

**The popover**, titled `Sign-ins`:

- When the agents hold the queue, first: `The queue is held until the
  agents' sign-in is fixed.` (warn).
- One row per sign-in, the daemon's then the app's own: its name (the
  agents': `Claude Code · Max (personal)` with a label), for the agents
  the account line and the assignment line, the state's word, the time,
  the message under it, for the agents the last turn's line, and buttons:
  **Sign in** (any state but `signed_in`, when `sign_in` is not null),
  **Check now**, **Sign out** (when `sign_out` is not null).
- The account line, when Claude Code named any of it: `Account:` and the
  fields present joined by ` · `, as `Account: owner@example.com · Example
  Org · max`. Without any: no line.
- At its foot: **Check all** and **Settings…** (opens Settings, Sign-ins).
- Without an overview, connected: `The daemon has not said what it is
  signed in to yet.`; not connected: `Not connected to the daemon`.

| State | Word | Tone |
| --- | --- | --- |
| `signed_in` | `Signed in` | ok |
| `signed_out` | `Signed out` | warn |
| `refused` | `Refused` | error |
| `other_sign_in` | `Another sign-in` | error |
| `unknown` | `Cannot tell` | neutral |
| `unchecked` | `Not checked` | neutral |
| `checking` (flag) | `Checking…` in place of the word | neutral |

Time: `checked 12 s ago`, `checked 4 min ago`, `checked 3 h ago`,
`checked 2 days ago`; `never checked`. A state is never shown by colour
alone; colours are tokens.

**Assignment lines** (agents):

| Assignment | Line |
| --- | --- |
| `own_folder` | `Assigned: this Workspace's own sign-in folder` |
| `secrets` with `CLAUDE_CODE_OAUTH_TOKEN` | `Assigned: a token in Secrets (CLAUDE_CODE_OAUTH_TOKEN)` |
| `secrets` with `CLAUDE_CONFIG_DIR` only | `Assigned: a configuration folder in Secrets (CLAUDE_CONFIG_DIR)` |
| `secrets` with `ANTHROPIC_API_KEY` | `Assigned: an API key in Secrets (ANTHROPIC_API_KEY)` |
| `secrets`, others | `Assigned: sign-in variables in Secrets (NAME, NAME)` |
| `secrets`, none left (`gone`) | `Assigned, but gone from Secrets` |
| `machine`, no sign-in variable | `Not assigned: the machine's own sign-in` |
| `machine`, sign-in variables in `[agent_env]` | `In Secrets (CLAUDE_CODE_OAUTH_TOKEN), not kept: if it is removed there, the agents use the machine's own sign-in.` and a **Keep it** button |

| `last_turn.found` | Line (`<time>` as C1's time texts) |
| --- | --- |
| `assigned` | `The last turn, <time>, used the assigned sign-in.` (with `machine` and nothing in effect: `The last turn, <time>, signed in.`) |
| `other` | none: the state's message says it |
| `refused` | none: the state's message says it |
| `not_sign_in` | `The last turn, <time>, failed for another reason than the sign-in. Its chat shows Claude Code's message.` |
| `nothing` | `The last turn, <time>, did not say which sign-in it used or why it failed, so the daemon cannot tell whether it used the assigned one. This Claude Code version may not print it.` |

| When it ends | Line |
| --- | --- |
| a token, more than 30 days left | `Token made on 29 Nov 2026; it ends about 29 Nov 2027.` |
| a token, 30 days or fewer | `The token ends about 29 Nov 2027. Renew it before then.` |
| a token, past the year | `The token was made over a year ago and has likely ended. Renew it.` |
| a token, no date | `When the token was made is not known. Renew… lets you say.` |
| a login | `The login ends by 20 Dec 2026, perhaps up to three days earlier.` and, within 10 days, ` Sign in again before then.` |

**Sign in**, opened under its row:

- The where line (table under "Signing in"), the command on a line of its
  own in a monospace face, **Copy**, then `Then Check now.`
- For the agents' folder, first: `Sign in with the account of the
  subscription this Workspace's agents should use. If no browser opens
  there, copy the address it shows into a browser here, and paste back the
  code it gives you.`
- For `help`: the help text, then `Then Check now.`; for `secrets`: `Set
  where it points in Settings, Secrets.` and the help.
- For a token, four lines:
  1. `On a computer with a browser, run claude setup-token and sign in with the account of the subscription these agents should use. It prints a token that lasts a year.`
  2. `Keep the token where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself.`
  3. `Point CLAUDE_CODE_OAUTH_TOKEN at it: in Settings, Secrets for a variable or a provider, or by hand in secrets.toml under [agent_env] for a command.`
  4. `Then Check now.`

**Sign out**, opened under its row:

- The agents' own folder: a question, `Sign <Workspace name>'s agents
  out?`, `Claude Code forgets the login kept in this Workspace's own
  folder. Queued intents wait until you sign in again.`, **Sign out**
  (destructive) and **Cancel** (the default).
- A command: `To sign <label> out, run on this computer:` (or the SSH
  line; `<label>` is the command's label, such as `GitHub CLI`), the
  command, **Copy**, `That signs out every program of yours that uses
  <label> there, not only SmithAgents. Then Check now.`; for the agents'
  `machine`: `That signs out your own Claude Code there, and every
  Workspace there without a sign-in of its own. Then Check now.`

**Settings → Sign-ins**, a Workspace-scope section placed before Secrets:
Appearance, Agent defaults, Sign-ins, Secrets, Source repositories, Limits
(persisted spelling `sign_ins`). [my call]

- First line: `What this Workspace's daemon is signed in to. SmithAgents
  keeps no credential: each sign-in is kept by the program it was made
  with, or found through a pointer in Secrets.`
- `Check every`, a menu: `5 minutes`, `15 minutes`, `30 minutes`,
  `1 hour`, `4 hours`, `24 hours`, `Only when asked`. Under it: `Checks
  spend nothing: the daemon never runs an agent's turn to check.`
- **Check all**.
- Group `Agents`: the agents' row as in the popover, with **Assign…** (for
  `machine`) or **Change…**, **Renew…** (a token), **Sign in**,
  **Sign out** (own folder), **Check now**.
- Group `Plugins and providers`: their rows; with none: `No plugin needs a
  sign-in.`

**The Assign form** (under the agents' row; **Change…** opens it filled):

- Caption `Assign a Claude subscription`; first line `This Workspace's
  agents use the subscription you sign in with here. Other Workspaces are
  not changed.`
- `How`, a choice:
  - `This Workspace's own sign-in folder`: `You sign in once with claude
    auth login. Claude Code keeps the login in <folder> and renews it.`
    (`<folder>` as `<home>/claude-config` before the daemon has made it).
    Under it, always, these two sentences:
    `Agents with this Workspace's own sign-in folder do not use your own
    Claude Code settings, plugins, skills, memory or connected (MCP)
    servers: those stay in ~/.claude and ~/.claude.json, and these agents
    start from an empty folder. What a repository keeps in its own .claude
    folder and .mcp.json still applies.`
    `Each agent's next message starts a new Claude Code session: what the
    agents remember of earlier turns stays with the folder they used
    before. Their chats are kept.`
  - `A token from claude setup-token`: `It lasts a year, and is found
    through a pointer: a variable of the daemon or a provider.` With this
    choice, A1 plan 4's pointer fields (`Points to`, the field) for
    `CLAUDE_CODE_OAUTH_TOKEN`, and A1's note `A command is written in
    secrets.toml on the daemon's machine.`
  - `The machine's own sign-in`: `Shared with every Workspace on that
    machine that has no sign-in of its own.`
- `Label`, placeholder `Max (personal)`: `A name for the subscription,
  shown on the card. Claude Code may also name the account once it is
  checked; when it does not, the label is all there is.`
- `Made on` (a token only), placeholder today's date as `YYYY-MM-DD`.
- Leaving the own folder for a token or the machine shows the second of
  the two sentences above too.
- **Save**, **Cancel**. The token choice sends `PUT /v1/sign-ins/agents`
  with `secrets` first (the agents hold as `gone` from then), then A1's
  `PUT /v1/secrets/agent-env/CLAUDE_CODE_OAUTH_TOKEN`. Leaving sign-in
  variables for the folder or the machine sends `PUT … secrets` first when
  they are not kept, then A1's `DELETE` of each, then
  `PUT /v1/sign-ins/agents`. So a change that stops half way leaves the
  agents held, never on another sign-in. A refusal of any call shows its
  sentence under the form and keeps what was typed. Nothing is
  optimistic: rows change when the overview the link reads after the
  answer arrives.
- **Keep it** sends `PUT /v1/sign-ins/agents` with `secrets`, the label
  and the date, from a small form of those two fields.

**Renew…** (a token): the four token lines, `Made on` (today), **Save**
(sends the date), **Cancel**.

**The status bar's left zone** (C1's "Queue held: …"): while the agents
hold the queue and an intent is queued, before any limits hold:
`Queue held: the agents' sign-in was refused` (`refused`,
`account_on_hold`, `organization`), `Queue held: the agents are not signed
in` (`signed_out`, `gone`), `Queue held: the agents use another sign-in`
(`other_sign_in`).

**After a switch** of Workspace the new shell starts with no overview, as
for secrets and limits: nothing of the Workspace left is shown.

**The Remove question** (`docs/workspaces.md`, "Removing a Workspace";
`workspace_vm.rs`, `remove_local_text`, and B1 plan 2's `remove_ssh_text`)
gains one sentence. The Workspace being removed is never the open one, so
the app has no overview of it:

- A Workspace on this computer whose folder holds `claude-config/` (the
  app looks whether it is there and never reads inside it): `Its agents'
  own Claude Code sign-in, in claude-config in that folder, stays signed
  in. To end it, open the Workspace and sign its agents out in Sign-ins
  first.` On macOS, then: `Deleting the folder later does not end it: the
  login is kept in the Keychain.`
- A Workspace on another machine (the app cannot look there): `If its
  agents have a sign-in folder of their own on <destination>, it stays
  signed in there.`

### Every sentence the daemon writes

The agents' row (`message`; the app adds times and the fixes above):

| Case | State | Message |
| --- | --- | --- |
| nothing in effect (`machine`, no sign-in variable), signed in | `signed_in` | `Not assigned: the agents use the Claude Code sign-in of the machine the daemon runs on, which every Workspace there without a sign-in of its own shares.` |
| nothing in effect, exit 1 | `signed_out` | `Claude Code is not signed in on the machine the daemon runs on.` |
| `own_folder`, exit 1 | `signed_out` | `This Workspace's own sign-in folder has no Claude Code login yet.` |
| sign-in variables in effect (`secrets`, or `machine` with them), exit 1 | `signed_out` | `Claude Code does not sign in with the variables assigned in Secrets.` |
| a sign-in variable does not resolve | `signed_out` | `The assigned sign-in cannot be read: NAME (SENTENCE).` (A1's sentence; several joined by `; `) |
| another variable does not | `unknown` | `The agents' environment cannot be put together, so Claude Code was not asked. See Settings, Secrets.` |
| `gone` | `signed_out` | `The sign-in assigned to the agents is gone from Secrets. Assign one again, or choose the machine's own sign-in.` |
| check, another method | `other_sign_in` | `Claude Code, run as the agents, signs in with METHOD, not with the sign-in assigned to them.` |
| check, another folder | `other_sign_in` | `Claude Code, run as the agents, uses another configuration folder than this Workspace's own.` |
| turn, another source | `other_sign_in` | `The agents' last turn used SOURCE, not the sign-in assigned to them.` |
| turn, refused | `refused` | `Claude Code refused the agents' sign-in.` |
| turn, `account_on_hold` | `refused` | `Claude Code refused the agents' sign-in: the account is on hold.` |
| turn, `oauth_org_not_allowed` | `refused` | `Claude Code refused the agents' sign-in: its organization does not allow it.` |
| not found | `unknown` | `Claude Code was not found on the machine the daemon runs on.` |
| 10 s passed | `unknown` | `Claude Code did not answer within 10 s.` |
| output unreadable | `unknown` | `Claude Code's sign-in status could not be read.` |
| another exit | `unknown` | `Claude Code's sign-in status failed (exit status N).` |

METHOD: `an API key (ANTHROPIC_API_KEY)`, `an API key from apiKeyHelper`,
`a Claude login`, `a token (CLAUDE_CODE_OAUTH_TOKEN)`, `a cloud provider`,
`nothing`. SOURCE: `an API key (ANTHROPIC_API_KEY)`, `an API key from
apiKeyHelper`, `an API key saved by a Console login`.

The hold's sentence (what `agent_env()` answers; lower case first, as A1's
sentences are, since it follows `could not start the agent: `):

| Reason | Sentence |
| --- | --- |
| `refused` | `the agents' Claude Code sign-in was refused. Sign in again, then Check now in Sign-ins.` |
| `account_on_hold` | `the agents' Claude Code account is on hold. When it is restored, Check now in Sign-ins.` |
| `organization` | `the agents' Claude Code sign-in is not allowed by its organization. Assign another in Sign-ins.` |
| `signed_out` | `the agents' Claude Code is signed out. Sign in (Sign-ins shows how), then Check now.` |
| `other_sign_in` | `the agents' Claude Code runs with another sign-in than the one assigned to them. Sign-ins says which; fix it, then Check now.` |
| `gone` | `the sign-in assigned to the agents is gone from Secrets. Assign one again in Sign-ins, or choose the machine's own sign-in there.` |

Plugin and provider rows: A1's sentences as they are (one secret: its
sentence; several: `KEY: SENTENCE; KEY: SENTENCE`), and:

| Case | Message |
| --- | --- |
| the service refused it | `NAME refused the sign-in: MESSAGE` (the plugin's `needs_auth` message) |
| a check exits with a `signed_out_exit` code | `NAME is not signed in` |
| a check exits otherwise | `NAME's check failed (exit status N)` |
| a check runs 10 s | `NAME's check did not answer within 10 s` |
| a check's command is missing, or its secrets do not resolve | A1 plan 2's `NAME needs LABEL (COMMAND): REASON` / `NAME is not set up: SENTENCE` |
| a provider nothing points at, with no check | `Nothing points at NAME yet.` |

## Approaches considered

**Where the agents' subscription comes from.**

- A. Only A1 plan 3's `[agent_env]` (a token behind a pointer, or a
  `CLAUDE_CONFIG_DIR` behind one). No new mechanism. But on this computer,
  with no vault plugin yet, each Workspace needs a hand-written command
  pointer or a variable in the app's environment, and a folder's path has
  to be a pointer too (A1 has no literal form).
- B. **Chosen**: A, plus a folder of the daemon's own that it sets itself,
  recommended. The owner signs in with Claude Code's own login; the daemon
  holds nothing. Costs: Claude Code's login lives in the daemon's home (a
  file on Linux and Windows), the agents stop reading the user's own
  `~/.claude`, and changing the folder starts new CLI sessions.
- C. SmithAgents runs `claude setup-token` or the login in a terminal of its
  own and catches the token. The daemon would hold a credential, and drive
  a browser flow it cannot see.

**How a refused sign-in stops the queue.**

- A. **Chosen**: the agent environment's refusal (A1 plan 3): nothing is
  made, Send, messages and polish all refuse with the sentence, the queue
  retries and wakes on an event, all in A1 plan 3. Costs: a direct message
  is refused too while the hold stands, and the intent shows a start error
  rather than "Waiting:".
- B. A new `Hold::SignIn` in the limits. The app's "Waiting:" texts come
  for free, but the limits code is not consulted while every limit is off
  (decision 21), `LimitsStatus` changes on the wire, and the limits monitor
  would depend on the sign-in service. A sign-in is not a limit.
- C. A gate of its own in `startable`. The queue waits, but a direct
  message still fails and a polish pass still runs into the refusal.

**Who checks, on what interval.**

- A. **Chosen**: each daemon, on its own interval, also with no app
  connected.
- B. The app checks the open Workspace on an app-scope interval. Nothing is
  checked while the app is closed or on another Workspace; a remote
  daemon's queue would depend on an app being open.
- C. No interval, only on request and on use. The card goes stale between
  uses.

## How it is tested

No real `claude`, `gh`, vault or browser; no network beyond loopback; no
test spends anything or signs anything in or out.

- **`fake-claude`** gains: `FAKE_CLAUDE_AUTH_STATUS_FILE` (printed for
  `auth status --json`, such as `{"authMethod":"claude.ai"}`),
  `FAKE_CLAUDE_AUTH_STATUS_EXIT` (default 0), and `FAKE_CLAUDE_AUTH_LOG`
  (each `auth …` run appends its arguments and the value of
  `CLAUDE_CONFIG_DIR`). A1 plan 3's `FAKE_CLAUDE_ENV_NAMES_FILE` shows the
  environment a check ran with. It answers `auth …` first and exits,
  writing none of a turn's files (arguments, standard input, pid), so the
  daemon's check at its start cannot overwrite what an existing test reads
  after a turn; without `FAKE_CLAUDE_AUTH_STATUS_FILE` it prints nothing
  and the check ends `unknown`, which holds nothing.
- **Stream fixtures**: `claude_stream_auth_failed.jsonl` (an `assistant`
  line with `"error": "authentication_failed"`, a `result` with
  `"is_error": true, "api_error_status": 401`), one each for
  `account_on_hold` and `oauth_org_not_allowed`, and
  `claude_stream_api_key_helper.jsonl` (`system/init` with
  `"apiKeySource": "apiKeyHelper"`), each made from the recorded
  `claude_stream_hello.jsonl` with only those fields changed. The
  hand-written `claude_stream_rate_limited.jsonl`, which has neither
  `apiKeySource` nor `api_error_status`, is the stream of a version that
  prints neither.
- **`fake-vault`** (A1 plan 2) answers `status` by its control files
  already (`signed-out` exits 4).
- **A fixture plugin** with `[sign_in.command]` and a `check` script in the
  test's own command directory.
- **Time**: the timers on tokio's clock (paused tests walk the interval and
  the back-off); dates through C1's `WallClock`.
- **The app**: headless GPUI tests with a fake `SignInCommands`, as A1
  plan 4's `FakeSecrets`; every text in a GPUI-free view model.

**The proof that nothing leaks.** One test makes every check print a
marker: `auth status` answers JSON with `"token": "LEAK-5ecret"`,
`"email": "owner@example.com"`, `"organization": "Example Org"` and
`"subscriptionType": "max"`, and writes the marker to standard error; the
fixture check command prints it on both streams. The marker is absent from
every answer, every event, the database bytes and its write-ahead log, the
daemon's log, and `Debug` of every type. The three account values are in
the answer of `GET /v1/sign-ins` and nowhere else: not in another route's
answer, an event, the database, the log or a `Debug` print. With an
`email` of 300 characters, or one holding a line break, there is no email
and the rest still shows.

**The proof that the daemon never signs in.** Every route is driven, then:
`FAKE_CLAUDE_AUTH_LOG` holds only `auth status --json` and, after the
sign-out route alone, `auth logout`; never `auth login` or `setup-token`;
`fake-vault`'s `calls.log` never holds `login` or `logout`; `fake-gh` never
`auth login` or `auth logout`.

Worth a test, because the design implies it and it is easy to miss:

- Two real daemons, two homes, both `own_folder`: each check and each
  turn ran with its own folder as `CLAUDE_CONFIG_DIR` and never the other's,
  and with the daemons started with `ANTHROPIC_API_KEY` and
  `CLAUDE_CODE_OAUTH_TOKEN`, neither reached either.
- Five queued intents, a queue limit of one, the first turn refused: the
  other four stay `Queued` with the hold's start error, and nothing was
  made for them (no agent, worktree or branch); a direct message is refused
  with 409 and the sentence; after **Check now** (`auth status` exits 0),
  the next starts with no other step.
- An interval check does not lift a turn's refusal; a person's check does;
  a changed assignment and its check do. The hold survives a restart of a
  real daemon.
- `apiKeySource: apiKeyHelper` under `own_folder` holds as `other_sign_in`;
  `auth status` answering `api_key_helper` does too, and lifts when it
  answers `claude.ai`.
- The token pointer removed through A1's route: the next message is
  refused with the `gone` sentence, no turn runs under the machine's
  sign-in; `PUT … {"choice": "machine"}` lets it run.
- `own_folder` refused while `[agent_env]` names `CLAUDE_CODE_OAUTH_TOKEN`;
  the folder made with mode 0700; changing it forgets every agent's CLI
  session id and is refused while a turn runs.
- Two Check now at once run `auth status` once; seven rows check four at a
  time; with the interval at 15 minutes, a row that keeps ending `unknown`
  waits 15, then 30, 60, 120 and 240 minutes, then 240 each time, and 15
  again after a person's check.
- A turn refused while the choice is `secrets` with no variable yet (the
  token flow half done) never runs: the hold `gone` came first.
- **An absent signal is "cannot tell".** With `own_folder` and the row
  `signed_out` from a check, then `unknown`: a turn whose stream is
  `claude_stream_rate_limited.jsonl` (no `apiKeySource`, no
  `api_error_status`) ends failed and holds nothing, the row's state does
  not change, and `last_turn.found` is `nothing`; a turn whose stream is
  `claude_stream_hello.jsonl` with its `apiKeySource` line removed
  completes, does not make the row `signed_in`, and is `nothing` too; the
  recorded stream as it is makes it `assigned`.
- At the upgrade: a home with a `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]`
  and no `sign_ins` record is `machine`, its agents get exactly the
  environment A1 plan 3 gives them, and removing the variable gives them
  the machine's sign-in as before; after **Keep it**, removing it is `gone`.
- The Remove question has its sentence when `claude-config/` is in the
  Workspace's folder and not when it is absent; the app never opens
  anything inside it.
- A label of 61 characters, with a line break, or holding `sk-ant-` is
  refused, and the refusal does not repeat it.
- Each `[sign_in]` refusal of the manifest, each with its `rule()`; the
  GitHub manifest parses; an installed plugin's sign-in command is never
  shown and its check never run.
- The app: the card's three texts and none while not connected; the
  popover's rows, words and times; the section's order; the Assign form's
  two calls for a token; a refusal kept under the form; a switch drops the
  old Workspace's sign-ins.

## Compatibility

- **`PROTOCOL`: raised**, to `main`'s number plus one when this part
  merges, set by the coordinator after the rebase (decision 11): the app
  relies on `GET /v1/sign-ins` and its event, which an older daemon lacks.
  An older app and a newer daemon, or the reverse, meet the version banner
  that exists.
- **Plugin contract: stays 1.** `[sign_in]` is a declaration; built-in
  manifests ship with the daemon. An installed plugin with `[sign_in]` is
  refused by an older daemon's strict tables, as A1's providers are.
- **Migrations: none.** One key in the `settings` table.
- **Error codes:** six new (`sign_in_not_found`, `invalid_interval`,
  `invalid_label`, `invalid_date`, `sign_in_assigned_in_file`,
  `not_own_folder`); `bad_request`,
  `command_failed`, `turn_in_progress`, `io_error` and A1 plan 3's
  `agent_env_unresolved` reused with their meanings. Look again after the
  rebase.
- **Events:** `sign_ins_updated` is new; an older client skips it.
- **The agent CLI:** an older CLI without `configDirectory`,
  `loginExpiresAt`, the account fields, `apiKeySource`, `error` or
  `api_error_status` gives fewer readings, never wrong ones: an absent
  reading is "cannot tell" and holds nothing, so a refused turn of such a
  CLI burns the queue as it does today, and the row says it cannot tell.
- **Existing Workspaces: nothing changes at the upgrade.** Every existing
  Workspace is `machine` (not assigned) after the upgrade, and its agents
  get exactly the environment they got before, sign-in variables of
  `[agent_env]` included, until its owner assigns something in Sign-ins.
  What is new for every Workspace, assigned or not: the daemon runs
  `claude auth status` to check the agents' sign-in (at its start and on
  the interval), and a turn that Claude Code says was refused holds the
  queue instead of letting it start intent after intent.

## Suggested split into plans

In this order, one implementer in the worktree at a time, after A1's plans
2 to 4 are built.

1. **The sign-in service in the daemon.** The wire types, `[sign_in]` in
   the manifest and GitHub's manifest, rows from A1's overview and the
   plugins' states, the agents' check through `claude auth status`, the
   checks (on request, after a change, the interval, single flight,
   back-off), the settings record, `GET` and `POST /check` and
   `PUT /settings`, the event, the client calls, `PROTOCOL`, the guide's
   first part (`docs/sign-ins.md`).
2. **The agents' assignment and the hold.** The parser's three readings
   and `note_turn`, the own folder, the kept choice, the service as the
   agent service's `AgentEnvSource`, the hold, its sentences, its record
   and its lifting, `PUT /agents` and the sign-out route, forgetting CLI
   sessions, the scheduler waking on `sign_ins_updated`, the two-daemon
   proof, the guides (`docs/sign-ins.md`, `docs/workspaces.md`'s "A
   sign-in per Workspace").
3. **Sign-ins in the app.** The model, the link and `SignInCommands`, the
   view model of every text, the card's button and label, the popover, the
   Settings section, the Assign, Renew and Sign-out flows, the status bar
   line, the guide's app part.

Plan 2 needs plan 1's service; plan 3 needs both wires (they can be pinned
from this document, but the plans share the worktree).

## What this part needs from plans not built yet

What A2 relies on that those plans do not already promise in their own
text, each with the task that should carry it. What they do promise (the
`AgentEnvSource` seam, `assigns_sign_in`, the 409 and start-error texts,
the secrets overview's `agent_env` and `providers`, `SecretCommands`,
`Destination::as_str`, `SshRuntime`'s public `destination` and `port`) is
not repeated. The hold's record is A2's own: nothing in those plans needs
to survive a restart for it.

| Plan, task | Wanted |
| --- | --- |
| A1 plan 2, Task 3 (`run_command`) | A run that reports only how a built-in plugin's command ended and never reads its output: `pub async fn run_command_status(&self, id: &str, command: &str, run: CommandRun<'_>) -> Result<(), ManagerError>`, with `run_command`'s refusals and `env` secrets; a non-zero exit is `ManagerError::Command(CommandRunError::Failed { status })`, a timeout `ManagerError::Command(CommandRunError::Timeout)`; standard output and standard error are not read. For `[sign_in.command] check`. Without it, A2 reads the first line through `run_command` and drops it. |
| A1 plan 2, Task 1 (the manifest's checks) | The rule "a secret's `from_command` may not name a command that has `env`" stays about `from_command` only: a `[sign_in.command]` may name a command that has `env` (the vault's `status` needs its device configuration). |
| A1 plan 3, Task 2 (`AgentEnv`) | `pub fn with(self, name: impl Into<String>, value: Secret) -> AgentEnv`: adds `name`, or replaces it, keeping the names sorted. The sign-in service adds `CLAUDE_CONFIG_DIR` this way, so the own folder is a given variable like the others (masked, and counted by `assigns_sign_in`). The plan's third layer, "what the daemon sets itself", stays empty, and its Global Constraints say so: a source of agent environments may add variables to what it answers; nothing else adds any. |
| A1 plan 3, Task 6 (`set_agent_env`, `send_message`) | The agent service asks only the `Arc<dyn AgentEnvSource>` it was given, never the secrets service directly, and asks it again for each message, start and polish pass. A source's `Err(sentence)` is shown unchanged (the 409's message; after `could not start the agent: `; after `polish pass N could not start: `), and the agent and intent services log it at `warn` the first time only and at `debug` after (the source logs its own). |
| A1 plan 3, Task 5 (`masked_events`) | Every `HarnessEvent` it does not mask passes through unchanged and in its place: A2 adds two events without text (`apiKeySource`, a refusal reading). |
| A1 plan 3, Task 4 (`child_env`, `fake-claude`) | `child_env::set_agent_env` usable for a process that is not a turn (`claude auth status`, `claude auth logout`) from `crate::sign_ins`. `fake-claude` writes `FAKE_CLAUDE_ENV_NAMES_FILE` before any other branch of the script, so A2's `auth` branch, which comes next and exits, still records the names. |
| A1 plan 4, Task 4 (the form) | The `Points to` choice, its note and its one field as a part of their own that a second form can hold: a state type (`PointerFields`: the choice and the field's input) with a constructor from an origin, the providers and `providers_allowed`, a render function, and `fn pointer(&self, cx: &App) -> PointerInput` (Task 2's `pointer_of`). The Assign form uses it for `CLAUDE_CODE_OAUTH_TOKEN`. |
| B1 plan 3, Task 4 (the install's note) | The note after a first install, `SmithAgents does not check that Claude Code is signed in. To sign in: ssh <destination>, then run claude.`, is one function in `workspace_vm` (`install_sign_in_note(destination)`), because A2 makes its first sentence untrue and replaces it with: `Claude Code there needs a sign-in: Sign-ins, on the Workspace card, says how and checks it.` |
| B1 plan 2, Task 8 (`remove_ssh_text`) | It stays one function returning the question's text, so A2 can add its sentence for an SSH Workspace after it. |

## Risks

- **A first run in a fresh folder.** An own folder starts without
  `.claude.json`, so Claude Code's first-launch setup has not been done
  there. Whether a non-interactive `-p` turn with permissions bypassed
  stops at anything Claude Code asks or records on first use (setup, a
  notice about bypassed permissions, a trust question) is not documented,
  and only one real run by the owner can settle it. What a person sees if
  that first turn fails for a reason that is not the sign-in: the agent's
  chat shows "Agent process failed:" and Claude Code's own message; the
  queue is not held (the turn is `not_sign_in` or `nothing`), so the next
  queued intent may fail the same way; the agents' row says
  `The last turn, <time>, failed for another reason than the sign-in. Its
  chat shows Claude Code's message.` The guide says what to try: run
  `CLAUDE_CONFIG_DIR='<folder>' claude` once in a terminal where the daemon
  runs, finish what it asks, and quit.
- **Readings the CLI does not promise.** The account fields and an
  assistant `error` are the SDK's types, not promised by the CLI; a
  version that drops `apiKeySource` or `api_error_status` makes every turn
  `nothing` and the hold falls back to today's behaviour, said in a
  sentence.
- **`auth status` is Claude Code's word.** A revoked token reads as signed
  in until a turn is refused; a person's Check now can then lift a hold
  that is still right, and one intent fails again.
- **The CLI's login in the daemon's home**, with what follows for copies,
  removal and agents reading it (above).
- **A direct message is refused while the hold stands**, and the intents
  whose turns were already running when the refusal came still fail.
- **Most of what A2 stands on is not built yet** (A1 plans 2 to 4, B1
  plans 2 and 3); the section above lists what it needs from them.

## Left to the builder

- How `SignInService` reaches the secrets service, the manager and the
  harness's `claude` path, and how the agent service reports turn in
  flight and forgets session ids, without a loop (the routes hold both
  services; the sign-in service needs no handle on the agent service).
- Where in `TurnRecorder` the three readings are passed on, and how a
  polish pass's `api_error_status` reaches `note_turn`.
- How a check's output is dropped: a run that never reads standard output
  where the plugin host can, else read and dropped.
- The layout of the card's button, the popover and the section, and the
  wording of sentences not quoted here, in the app's voice.
- How the app quotes a command for a POSIX shell (single quotes around an
  argument that holds anything but letters, digits and `_./:@%+=,-`).
- Reusing C1's time texts for dates and A1 plan 4's pointer form inside
  the Assign form.

## Calls made for the owner (to verify)

1. A sign-in is per thing (one row for the agents, one per provider, one
   per plugin), not per secret. Disabled plugins have no row.
2. Six states; `checking` is a flag beside the state. "n signed out" counts
   `signed_out`, `refused` and `other_sign_in`.
3. `[sign_in]` in the manifest with a `command` binding (sign in, sign out,
   check); the contract stays 1; only built-in plugins' command lines are
   shown or run.
4. SmithAgents never signs in: it shows the exact command and where to run
   it, and the owner presses Check now. No `store` binding in this part.
5. The agents' own sign-in folder, `<home>/claude-config/`, given to the
   agents as `CLAUDE_CONFIG_DIR`, is the recommended assignment; Claude
   Code keeps its login there (a file on Linux and Windows, the Keychain on
   macOS), never read by SmithAgents. A token in `[agent_env]` is the
   alternative.
6. One assignment per daemon, not per agent or container.
7. The assignment is kept once the owner makes it in Sign-ins (Assign…,
   Keep it): a removed one then refuses turns instead of falling back to
   the machine's sign-in. A sign-in variable written into `[agent_env]` by
   hand is used as A1 plan 3 uses it and shown as "not kept" until Keep it;
   so every existing Workspace is `machine` after the upgrade and its
   agents get exactly what they got before.
8. The agents' check is `claude auth status --json` with the agents'
   environment, taken as Claude Code's word, not as proof; each turn's
   `apiKeySource` is checked against the assignment.
9. A refused, signed-out or other sign-in holds every turn, intent start
   and polish pass through A1's agent-environment refusal, not a limits
   hold; the hold is kept across restarts; an interval check never lifts a
   turn's refusal.
10. The interval is per daemon, in a Workspace-scope Settings section
    placed before Secrets, unlike the architecture's app-scope sketch.
    Default 15 minutes; 5 minutes to 24 hours, or only when asked; the
    agents checked at the daemon's start.
11. Pile-up and back-off: one check per row, four rows at once, 60 seconds
    between interval checks of a row, back-off doubling to 4 hours.
12. The daemon runs a sign-out only for the agents' own folder; every other
    sign-out is a command it shows.
13. Changing to or from the own folder forgets every agent's Claude Code
    session (not its chat), and is refused while a turn runs.
14. A label of 1 to 60 characters, refused when it holds `sk-ant-`; a
    token's end is "about" a year after the date the owner gives.
15. The label on the card's second line.
16. **The account.** `email`, `organization` and `subscriptionType` are
    read from `claude auth status --json` when present (optional: the
    documentation does not promise them), held in memory only, sent only
    in `GET /v1/sign-ins`, never stored, logged or put in an event, and
    shown in the popover and Settings beside the label, not on the card.
    The SDK's `accountInfo()` is still not used: it needs the SDK's
    control protocol.
17. **An absent signal is "cannot tell".** A turn that does not carry a
    reading neither holds nor counts as a use; the row keeps its state and
    says it cannot tell.
18. The Remove question says that a Workspace's own sign-in folder stays
    signed in, and on macOS that deleting the folder does not end it; the
    guide says to leave `claude-config/` out of a copy of a home that
    leaves the machine.
19. The sign-in routes other than `GET` answer without a body, so the
    account fields travel in one answer only.
20. A change of assignment goes through a held state (the token flow
    sets the choice before the pointer; leaving a token removes the
    pointer first), so a change that stops half way never runs a turn
    under another sign-in.
21. The names: `/v1/sign-ins`, `sign_ins_updated`, `[sign_in]`, the six
    states, the six error codes, the `sign_ins` settings key,
    `claude-config`.
