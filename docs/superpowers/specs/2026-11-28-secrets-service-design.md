# The secrets service and the agent's environment (Design)

Status: draft for the coordinator's approval, written 2026-11-28.
Part A1 of "Roadmap after folder mode" in the architecture design
(`2026-11-23-smithagents-architecture-design.md`, section 9). It is built
after D1 (plugin typed data and tools) merges, on a branch rebased onto
`main` as it is then.
Plan (later): `docs/superpowers/plans/2026-11-28-secrets-service.md`.

Legend: **[owner]** = stated by the owner. **[decided]** = already in the
architecture design. **[my call]** = the designer's; collected at the end
for the owner to verify.

## Intent

Secrets work today for one consumer, in one way. A plugin names a secret;
the plugin host (`crates/plugin-host`) looks in `<home>/secrets.toml`, then
in an environment variable of the daemon, then runs a command the plugin's
manifest names, and adds the value to the plugin's outgoing request. That
is all there is:

- Only a plugin's HTTP request can ask. An agent's process gets whatever
  the daemon's own environment happens to hold. Nothing says "agents get
  `GH_TOKEN`, and it comes from the vault".
- A vault such as Keeper is reachable only by writing its command line by
  hand into `secrets.toml`, with an absolute path, on the daemon's machine.
- The file is read once, when the daemon starts. A file that cannot be
  read is logged and skipped, and the plugin quietly gets its credential
  from somewhere else.
- The app shows none of it.

The owner's words:

- "i think we need a secrets service as well - that acts as a abstraction
  for plugins for providers like Keeper"
- "that would make environment variables to the agent runtime"
- "SignInsService would depend on SecretsService - at least i think"
- "so signInService and SecretsService would live on the backend service"
- "i would avoid using macOS Keychain cause then for windows and linux
  what would we use"

So the daemon gets one secrets service. Everything that needs a secret
asks it: a plugin's request, a plugin's command, an agent's process. A
vault is a role a plugin fills. The app shows where each secret points and
whether it resolves. The sign-in service (A2, the next part) is built on
top.

## Goals

- One service in the daemon answers every request for a secret. [owner]
- A secrets provider is a role a plugin can fill, declared in its
  manifest, the same whatever fulfils it. This part builds one fulfilment,
  a command; a provider fulfilled by code stays possible. [owner; the
  shape is my call]
- The owner names the environment variables an agent's process is given,
  per Workspace, each as a pointer. [owner]
- Settings shows every declared secret and every named variable: where it
  points, whether it resolves, and why not. Pointers can be set there.
- It works the same on macOS, Linux and Windows. [owner]
- A secret is resolved when it is used, and a change to a pointer counts
  without a restart.
- A2 can be built on it without changing it.

## Non-goals

- Sign-in screens, the list of sign-ins, and checking on a timer: A2.
- A plugin that talks to the real Keeper. The reference provider in tests
  and docs is a fake.
- A provider fulfilled by plugin code, and a provider that is an installed
  (third-party) plugin. Both need what this part only leaves room for.
- Writing a secret into a provider (a `store` binding). Providers only
  read here.
- Variables per repository or per agent (see "The agent's environment").
- A value of more than one line, such as a PEM key.
- An agent's process that gets only the named variables. It keeps
  inheriting the daemon's environment, as today.
- Hosts through plugins (A3).

## Anti-goals

- A secret's value in the database, in `secrets.toml`, in a log line, an
  error, an event, an API response or a `Debug` output. [decided: "the
  daemon persists no credential and none is exposed to the UI"]
- A place in the app where a secret's value can be typed.
- A quiet fallback: a pointer that fails and another source being used in
  its place, or a file that cannot be read being skipped.
- A turn that starts without a variable the owner named.
- A `SMITHAGENTS_*` variable in the environment of a command.
- A plugin's secret reaching an agent that the owner did not give it to.
- Anything that needs the operating system's keychain. [owner]

## Constraints (from what is built)

- `crates/plugin-host/src/secrets.rs` holds everything today: the
  `SecretSource` trait (`get`, `is_explicit`, `forget`), `ConfiguredSecrets`
  (the file, then `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`), `CommandSecrets`
  (a built-in plugin's `from_command`), `Secret` (its `Debug` prints
  `Secret(..)`; no `Display`, no `Serialize`), and `run_command`: no
  shell, stdin closed, stderr discarded, a process group of its own, a
  10 second limit, 64 KiB of output, the first line returned, every
  `SMITHAGENTS_*` variable removed. Errors never carry a command's output.
- The file has a table per plugin id and two pointer forms,
  `{ env = "NAME" }` and `{ command = ["program", "arg"] }`. An entry
  decides alone, also when it resolves to nothing. A file writable by
  group or others is refused. `smithagentsd.rs` (`start_plugins`) loads it
  once and, when that fails, logs and goes on without it.
- Values are remembered for five minutes and dropped when the service
  answers `Auth`, and when the plugin is enabled, given settings or synced
  by hand (`PluginManager`, `manager/run.rs`).
- `crates/plugin-host/src/services.rs` is the one place a value becomes a
  request header. It checks that the secret is declared and bound to the
  request's host before it resolves anything.
- Before each run the manager resolves every declared secret
  (`run.rs`, `missing_secrets`); a missing one makes the plugin
  `needs_auth` and the plugin is not called. `manager/commands.rs`
  (`auth_message`) writes the sentence.
- `SecretDecl.hosts` is never empty after `Manifest::parse`: a secret that
  no request carries cannot be declared.
- A command is run for built-in plugins only, found by its bare name in
  fixed directories under ownership checks (`CommandFinder`).
  `CommandFinder::run` already takes extra variables and drops any named
  `SMITHAGENTS_*`.
- An agent's process (`harness/claude.rs`, `ClaudeCodeHarness::command`)
  and git inherit the daemon's whole environment except
  `SMITHAGENTS_SECRET_*` (`child_env.rs`). `TurnRequest` and
  `StructuredRequest` carry no environment.
- `AgentService::send_message` (`service.rs`) refuses a message before it
  is kept (`folder_busy`). A turn whose process cannot start is recorded
  as "Agent process failed: ..." and the agent ends `Dead`; the message
  was kept and the session never began, so the next message arrives alone.
- `IntentService::launch_agent` (`intents.rs`) makes the agent, its
  worktree and its branch before the first message. A refused first
  message closes the agent and keeps the worktree, and a queued start is
  tried again on every pass of the queue.
- Manifest tables are strict (`deny_unknown_fields`, `#[non_exhaustive]`),
  and every `ManifestError` has a sentence in `rule()`.
- `smithagents_core::PROTOCOL` goes up when a peer relies on a route the
  other may lack. A client skips an event type it does not know
  (`crates/client/src/api.rs`, `unknown_kind`).
- The Settings pane (`crates/app/src/views/settings/`) has three sections:
  Appearance, Agent defaults, Source repositories. The app shows nothing
  of plugins yet.
- One daemon home is one Workspace [decided], so "per Workspace" here
  means "in this daemon's home".
- The project's standing rules: tests run no real tool and use no network
  beyond loopback; nothing personal in anything committed; `unsafe` stays
  forbidden.

## The design

### Words

| Word | Meaning here |
| --- | --- |
| Pointer | Where a value is found: a variable, a command, or a reference a provider resolves. Never the value. |
| Provider | A plugin that fills the secrets role: given a reference, it answers with a value. |
| Reference | Text a provider understands, such as a path in a vault. The daemon passes it on and does not read it. |
| Consumer | What needs a value: a plugin's declared secret, or a variable of the agent's environment. |
| Binding | How a declaration is fulfilled: by a command, or by the plugin's code (the plugin design's word). |

### One service

A new module, `crates/server/src/secrets/`, holds `SecretsService`. It is
made once, before the plugin manager, and is the only thing in the daemon
that reads `secrets.toml`, follows a pointer or holds a value.

| It is asked | By | It answers with |
| --- | --- | --- |
| `plugin_secret(plugin, key)` | the plugin host, for a request header | the value, or why not |
| `command_env(plugin, command)` | whatever runs a plugin's declared command | the variables that command's declaration names |
| `agent_env()` | the agent service, for a turn or a polish pass | every variable the owner named, or which could not be resolved |
| `overview()` | `GET /v1/secrets` | what is declared, where each points, its last state; runs nothing |
| `check(scope)` | `POST /v1/secrets/check`, and A2 | the same, after resolving now |
| `set_pointer`, `remove_pointer` | the routes below | the edited entry's state |
| `forget(plugin)` | the manager, as today | nothing: what is remembered for that plugin is dropped |

The plugin host keeps `SecretSource` as its seam and `Secret` as the type
of a value; the service implements the trait, so `HostServices` does not
change. `ConfiguredSecrets` and `CommandSecrets` are folded into the
service. [my call]

A consumer only ever reaches its own secrets: a plugin its declared keys
(the host's check stays), an agent the variables of `[agent_env]`.

### Pointers

On disk, in `<home>/secrets.toml`, three forms. The first two are
unchanged.

```toml
# Where SmithAgents finds secrets. Pointers only: never put a value here.

[github]                                   # a plugin's secrets, by key
token = { command = ["/opt/homebrew/bin/gh", "auth", "token"] }

[fake-vault]
config = { env = "FAKE_VAULT_CONFIG" }

[jira]
token = { provider = "fake-vault", reference = "team/jira-token" }

[agent_env]                                # what every agent's process is given
GH_TOKEN = { provider = "fake-vault", reference = "team/github-token" }
NPM_TOKEN = { env = "WORK_NPM_TOKEN" }
```

- `{ env = "NAME" }`: the daemon's own variable `NAME`, read when the
  secret is used. `NAME` matches `^[A-Za-z_][A-Za-z0-9_]{0,127}$`.
- `{ command = [...] }`: run as today; the first line it prints.
- `{ provider = "<plugin id>", reference = "<text>" }`: new. The reference
  is 1 to 1024 characters, holds no control character and does not begin
  with `-` (it becomes one argument of a command).
- `[agent_env]` is the one table that is not a plugin's. The name cannot
  be a plugin id (ids have no `_`), so nothing collides. Any other table
  that is not a plugin id is refused, as today.
- The order for a plugin's secret stays: its entry in the file, which
  decides alone; else `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`; else, for a
  built-in plugin, the manifest's `from_command`. A variable of
  `[agent_env]` has its entry and nothing else.
- **A file that is there but cannot be used resolves nothing.** [my call]
  Today it is skipped, and a plugin moves to its fallback without a word.
  Now every resolution fails with the reason until the file is fixed:
  `secrets.toml cannot be used: it is writable by group or others` or
  `... it is not valid TOML (line 3)` or `... github.token must be
  { env = ... }, { command = [...] } or { provider = ..., reference = ... }`.
  Messages name tables, keys and lines, never what a line holds, as today.
  A missing file is no entries, as today.
- **The file is read when it has changed.** Each resolution looks at the
  file's modification time and size and reads it again when they differ.
  A change drops every remembered value.
- **The daemon writes the file** when a pointer is set or removed from the
  app: the file is read again, the one entry is changed, and the whole
  file is replaced atomically with mode 0600. Comments and layout are kept
  (`toml_edit`, already in `Cargo.lock`, becomes a direct dependency of
  the server crate). A file that does not exist is created, with the
  comment line of the example above. A file that cannot be used is never
  written over: `secrets_file_unusable`.

On the wire a pointer is shown as an **origin**, which also covers the
two sources that are not entries of the file:

```json
{"kind": "none"}
{"kind": "env", "name": "WORK_NPM_TOKEN"}
{"kind": "command", "program": "/opt/homebrew/bin/gh", "args": 2}
{"kind": "provider", "provider": "fake-vault", "reference": "team/jira-token"}
{"kind": "daemon_variable", "name": "SMITHAGENTS_SECRET_GITHUB__TOKEN"}
{"kind": "plugin_command", "command": "gh", "label": "GitHub CLI"}
```

A command's arguments are counted, not sent: a person may have pasted a
token into one, and the API must not be a way to read it. [my call]

A pointer the app sets is one of two:

```json
{"kind": "env", "name": "WORK_NPM_TOKEN"}
{"kind": "provider", "provider": "fake-vault", "reference": "team/jira-token"}
```

**A command pointer is written by hand, in the file.** [my call] The app
shows one and can replace or remove it, and cannot create one. Which
programs the daemon runs is then decided on the machine itself, as it is
for plugin commands (built-in manifests only), and a provider is the
product's way to reach a vault's command.

### Providers

A role a plugin fills is a table under `[provides]`. [my call: the same
home serves the host role of A3 and the runtime role of B2] This part
defines one:

```toml
id = "fake-vault"
name = "Fake Vault"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "fake-vault"
label = "Fake Vault CLI"
env = { FAKE_VAULT_CONFIG = "config" }     # see "A plugin's commands"

[[secrets]]
key = "config"
label = "Device configuration"
help = "Set FAKE_VAULT_CONFIG where the daemon starts."

[provides.secrets]
reference_label = "Path"                   # default "Reference"; 1 to 64 characters
reference_example = "team/github-token"    # optional; at most 128 characters

[provides.secrets.command]                 # the binding
name = "fake-vault"                        # one of the manifest's [[commands]]
args = ["get", "{reference}"]
timeout_secs = 10                          # default 10; 1 to 60
not_found_exit = [3]                       # optional
signed_out_exit = [4]                      # optional
```

- The declaration (`[provides.secrets]`) says what the plugin is. The
  binding (`[provides.secrets.command]`) says how it is fulfilled, and is
  the only one built. `{reference}` appears exactly once in `args` and is
  a whole argument: no shell, no splitting.
- **The contract stays at 1.** The role and its command binding are
  declarations read by the host only; no function and no type on the wire
  is added, and version 2 stays reserved for D3's actions. A provider
  fulfilled by code needs a function in the contract (`resolve_secret`,
  given a reference, reading through the host's `http` with the plugin's
  own secrets attached) and so a later contract version. Until then a
  manifest with `[provides.secrets]` and no `command` is refused: "a
  secrets provider fulfilled by code needs a newer contract".
- Only a built-in plugin is a provider, because only a built-in plugin's
  commands run. An installed plugin that declares the role stays
  `needs_setup`, as any installed plugin with commands does today.
- **How a reference is resolved.** The provider's plugin must be loaded,
  built in, enabled and not failed; its command must be found (and new
  enough); the secrets its command needs must resolve. Then the daemon
  runs the command in the daemon's home, under every rule commands have
  today. The value is the one line it prints.

| The command | State | Sentence |
| --- | --- | --- |
| exits 0 and prints one line | `ok` | |
| exits 0 and prints nothing, or exits with a `not_found_exit` code | `empty` | `Fake Vault has nothing at its reference` |
| exits with a `signed_out_exit` code | `signed_out` | `Fake Vault is not signed in` |
| exits with any other code | `failed` | `Fake Vault failed (exit status 1)` |
| runs past `timeout_secs` | `failed` | `Fake Vault did not answer within 10 s` |
| prints a second line, or more than 64 KiB | `failed` | `Fake Vault printed more than one line` |
| prints something that is not text (not UTF-8, or holding a NUL) | `failed` | `Fake Vault printed something that is not text` |
| cannot be reached at all | `unavailable` | `Fake Vault is turned off`, `Fake Vault needs Fake Vault CLI (fake-vault): not installed`, `Fake Vault is not set up: the variable FAKE_VAULT_CONFIG is not set`, or `no plugin named fake-vault provides secrets` |

- **A provider's own secrets cannot point at a provider.** Its first
  credential comes from the machine: a variable or a command. [decided:
  "bootstrap credential from the host environment, never stored"] This
  also means a chain of pointers has one provider in it at most, and
  cannot loop.
- A second non-empty line is an error and not cut off: half a secret used
  in silence is worse than none.

### A plugin's commands

A command the daemon runs for a plugin may need a secret, as the vault's
own program does. `[[commands]]` gains `env`: variable name to one of the
manifest's `[[secrets]]` keys. [my call] D3's and D4's command bindings
get their secrets the same way when they are built.

- The daemon sets those variables whenever it runs that command for that
  plugin, except to read its version or to install it. A secret reaches a
  command only as a variable, never as an argument (arguments show in the
  process list).
- A variable name matches `^[A-Za-z_][A-Za-z0-9_]{0,127}$` and is not
  reserved (below); at most 16 per command.
- A secret that a command's `env` names may leave `hosts` out even when
  the manifest has no host or several. It then has no hosts, and the host
  refuses to put it in any request.
- A secret's `from_command` may not name a command that has `env`: the
  command that prints a secret from its own store needs none from the
  daemon, and the two would wait on each other.
- When one of those secrets does not resolve, the command is not run and
  the caller gets the reason.
- **Every command's environment is built the same way** [my call]: from
  one snapshot of the daemon's environment, without any `SMITHAGENTS_*`
  variable, then the manifest's `env`, then what the daemon's own code
  sets for that command (which wins). It is built by clearing the
  environment and setting each variable, not by removing names from the
  live one. Today's removal loop reads the environment twice, which is
  the known race in `a_command_sees_no_smithagents_variable`.

### The agent's environment

**Per Workspace, and only that.** [my call]

- Not per repository. A repository's own variables belong in the
  repository (a `.env` file, a tool-version file). And every agent on the
  machine already reads the same home folder and the daemon's environment,
  so a narrower scope would look like isolation without being it. The
  file leaves room (`[repo_env.<repository id>]`).
- Not per agent. An agent has no settings before it exists, and its name
  comes from a pool.

**What a harness process is given**, in this order, the later winning:

1. The daemon's own environment, without `SMITHAGENTS_SECRET_*`: as today.
2. Each variable of `[agent_env]`, set to its resolved value. It replaces
   an inherited variable of the same name.
3. What the daemon sets itself. Today that is nothing. The prefix
   `SMITHAGENTS_` is the daemon's: the owner cannot name a variable that
   starts with it, so the two can never clash.

- A name matches `^[A-Za-z_][A-Za-z0-9_]{0,127}$`. Reserved, and refused
  with `invalid_variable`: a name that starts with `SMITHAGENTS_`, `LD_`
  or `DYLD_`, and `PATH` and `HOME`. Those decide which code a process
  loads or where it runs; they are not secrets, and the daemon's own are
  what the agent's process is found and run with. At most 64 variables.
- There is no literal form. A value that is not a secret (`AWS_REGION`)
  is set where the daemon starts, and agents inherit it.
- **Every named variable is required.** [my call] A variable the owner
  named is one the agent needs; an agent without it fails later and less
  clearly.
- Both kinds of harness run get the variables: an agent's turn and a
  polish pass. The agent CLI's own token may be one of them.
- git, and every command the daemon runs, get none of them.

**When.** The variables are resolved for each turn, when its message
arrives, before the message is kept:

- `POST /v1/agents/{id}/messages` and `.../chat` answer 409
  `agent_env_unresolved` when a variable does not resolve. The message is
  not kept and no turn starts, as with `folder_busy`. The web chat already
  shows a refusal's sentence and keeps the draft.
- Starting an intent's agent resolves them first, before the agent, its
  worktree or its branch is made. A failure leaves nothing behind. The
  intent keeps its state, and `last_start_error` says why:
  `could not start the agent: <the sentence below>`. Send answers the
  same 409. A queued intent is tried again on later passes, as any failed
  start is.
- A polish pass resolves them before it starts. A failure fails the pass:
  `polish pass 1 could not start: <the sentence below>`. Retry runs it
  again.

The sentence, for one variable or several:

> the agent's environment could not be put together: GH_TOKEN (Fake Vault
> is not signed in); NPM_TOKEN (the variable WORK_NPM_TOKEN is not set).
> See Settings, Secrets.

**What a turn prints is masked.** [my call] An agent can print a variable
it was given, and its reply is stored and sent to the app like any text.
So every value given to a turn is replaced by its name in brackets
(`[GH_TOKEN]`) wherever it appears in that turn's assistant text, tool
lines, result and failure message, before any of it is stored, published
or logged. The same is done to every string a polish pass returns.

- Exact matches only, of values of at least 8 bytes. A value an agent
  encodes or splits is not caught; shorter values would blank ordinary
  words.
- Streamed text is held back only while its end could be the start of a
  value, so nothing is delayed in the ordinary case and a value split
  across two pieces is still caught.
- The agent itself still sees its variables. What the agent CLI writes to
  its own session files is the CLI's.

### When a secret is resolved, and how long it is held

- **At use, never at start.** The daemon resolves nothing when it starts,
  and `GET /v1/secrets` resolves nothing. A secret is resolved when a
  plugin run begins (every declared secret, as today), when a command
  that needs it is about to run, when a message for an agent arrives,
  when a polish pass starts, and when a check is asked for.
- **Held for five minutes at most** in the daemon's memory, as today, per
  pointer: two consumers with the same pointer share one resolution.
  While one resolution of a pointer runs, others wait for it.
- **A failure is remembered for 30 seconds**, so that a queue of intents
  waiting on a signed-out vault does not run its command on every pass.
  [my call; today a failure is not remembered at all]
- **Dropped early** when the file changes, when a pointer is set or
  removed, when a check is asked for, and, per plugin, when its service
  refuses the credential or the plugin is enabled, given settings or
  synced by hand (as today).
- Beyond the cache a value lives in the request being sent, and in the
  environment of the process it was given to, for as long as that process
  runs. Memory is not wiped on drop. [my call: copies made by the HTTP
  client and the process spawner could not be wiped anyway]
- **Never written, logged or sent.** A value exists only as a `Secret`.
  Its text is taken in three places: the request header
  (`services.rs`), the function that builds a child's environment, and
  the masking above. Logs name a plugin, a key the plugin declares, the
  daemon's own variable, a state and one of the fixed sentences of this
  document; never a value, a reference, anything a command printed, or
  any text of `secrets.toml`: not an entry's variable or provider, nor a
  table or a key, since a token pasted there would stay in the log after
  the file is fixed. Where the overview and the API's answers name what
  the owner wrote, the log gives the sentence's class (`its entry's
  variable is not set`; while the file cannot be used, its reason's class,
  such as `an entry has the wrong shape`).

### The state of a secret

| State | Meaning |
| --- | --- |
| `unchecked` | Not resolved since the daemon started, or since its pointer changed. |
| `ok` | It resolved to a value. |
| `not_set` | Nothing points anywhere: no entry, no variable, no command. |
| `empty` | A pointer exists and gave nothing. |
| `signed_out` | The provider, or the plugin's own command, says it is not signed in. |
| `unavailable` | The provider cannot be reached at all. |
| `failed` | A command failed, timed out or printed too much; or the file cannot be used. |

The sentence for a state, beside the provider's above: `not_set`:
`nothing is configured for it`; `empty`: `the variable NAME is not set` or
`its command printed nothing`; `failed`: `its command failed (exit status
1)`, `its command did not finish within 10 s`, or the file's sentence.
A built-in plugin's `from_command` keeps today's `GitHub CLI is not signed
in. Run: gh auth login`.

States are kept in memory only. A use or a check that changes one
publishes `secrets_updated`.

### What a failure does to a plugin run

As today: the plugin is not called, its state is `needs_auth` naming the
keys, and its scheduled runs stop until its settings change, it is
enabled again or it is synced by hand. Two things change:

- The message is made of the sentences above, joined by `; ` and each
  starting with its key: `token: Fake Vault is not signed in`.
- **A check that finds every secret of a held plugin resolving renews the
  plugin**, as enabling does: `needs_auth` is cleared and its resources
  are due now. A check also wakes the intent queue. So one press of
  "Check now" after signing in to a vault restarts everything that waited
  on it. [my call]

### Routes

All behind the daemon's token. Errors are
`{"error": "<code>", "message": "<text>"}`.

| Route | What it does |
| --- | --- |
| `GET /v1/secrets` | The overview. Runs nothing. |
| `POST /v1/secrets/check` | Body `{}` (everything), `{"plugin_id": "github"}` or `{"agent_env": true}`. Drops what is remembered for that scope, resolves it now (four at a time), and answers with the overview. A check that arrives while one runs waits for it. |
| `PUT /v1/secrets/plugins/{plugin_id}/{key}` | Body: a pointer. Writes the entry, resolves it once, answers with that secret's status. |
| `DELETE /v1/secrets/plugins/{plugin_id}/{key}` | Removes the entry; the variable or the plugin's command then applies. Answers with the status. |
| `PUT /v1/secrets/agent-env/{name}` | Body: a pointer. Adds or replaces the variable; answers with its status. |
| `DELETE /v1/secrets/agent-env/{name}` | Removes it. 204. |

`GET /v1/secrets` answers 200:

```json
{
  "file": {"state": "ok", "message": null},
  "providers": [
    {"plugin_id": "fake-vault", "name": "Fake Vault", "usable": true,
     "message": null, "reference_label": "Path",
     "reference_example": "team/github-token"}
  ],
  "plugins": [
    {"plugin_id": "github", "name": "GitHub", "secrets": [
      {"key": "token", "label": "GitHub sign-in", "help": "Run: gh auth login",
       "origin": {"kind": "plugin_command", "command": "gh", "label": "GitHub CLI"},
       "state": "ok", "message": null, "checked_at": "2026-11-28T10:15:00Z"}
    ]}
  ],
  "agent_env": [
    {"name": "GH_TOKEN",
     "origin": {"kind": "provider", "provider": "fake-vault",
                "reference": "team/github-token"},
     "state": "signed_out", "message": "Fake Vault is not signed in",
     "checked_at": "2026-11-28T10:15:00Z"}
  ],
  "unused": [{"table": "gihub", "key": "token"}]
}
```

- `file.state` is `ok`, `missing` or `unusable` (with the sentence).
- `plugins` lists every loaded plugin that declares a secret, by id,
  enabled or not. `unused` lists entries of the file that nothing
  declares: most often a misspelt plugin id.
- `checked_at` is when the state was last found by resolving, `null`
  while `unchecked`.

| Status | Code | When |
| --- | --- | --- |
| 400 | `bad_request` | The body is not JSON of the right shape. |
| 400 | `invalid_pointer` | A name or a reference breaks its rule; a command pointer ("A command pointer is written in secrets.toml on the daemon's machine."); a provider's own secret pointed at a provider. |
| 400 | `unknown_provider` | The pointer names a plugin that is not loaded as a secrets provider. |
| 400 | `invalid_variable` | A variable's name breaks the rule or is reserved, or it would be the 65th. |
| 404 | `plugin_not_found` | (existing code) |
| 404 | `secret_not_declared` | The plugin declares no secret with that key. |
| 404 | `variable_not_found` | Removing a variable that is not there. |
| 409 | `secrets_file_unusable` | The file is there and cannot be used. Nothing is written. |
| 409 | `agent_env_unresolved` | On the message, chat and Send routes: see above. |
| 500 | `io_error` | (existing code) "secrets.toml could not be written." |

A pointer that does not resolve is still accepted: the answer's state says
so. `DELETE` joins the methods the daemon's CORS answer allows.

Event on `/v1/events`: `{"type": "secrets_updated", "data": {}}`, sent
when a pointer is set or removed, when a changed file is read, and when a
state changes. The app asks for the overview again.

### The app

A new section of Settings, **Secrets**, between Agent defaults and Source
repositories, collapsible like the others. It is Workspace scope: what it
shows lives on the daemon's machine. [my call; the architecture design's
sketch had it under app scope]

- First line: `SmithAgents keeps no secret. Each row is a pointer the
  daemon follows when the secret is needed: a variable, a command, or a
  reference a provider resolves.`
- A button, `Check now`; `Checking…` while it runs. Opening the section
  asks for the overview only.
- When the file cannot be used: `secrets.toml cannot be used: <sentence>.
  Nothing resolves until it is fixed.`
- **Agent environment.** Caption: `Variables every agent's process is
  given, on top of the daemon's own environment.` One row per variable.
  With none: `No variables.` A button, `Add variable`.
- **One group per plugin**, under its name. One row per secret: its label,
  its key in muted text. With no plugin that declares one: `No plugin
  declares a secret.`
- **Providers**, when there is one: `Fake Vault: ready`, or its sentence.
- With unused entries: `secrets.toml has entries nothing uses:
  gihub.token.`
- **A row** shows where it points, its state, and the state's sentence
  under it when there is one. `Change` on every row; `Remove` on a row
  whose pointer is an entry of the file.

| Origin | Shown as |
| --- | --- |
| `none` | `Nothing` |
| `env` | `Variable WORK_NPM_TOKEN` |
| `command` | `Command /opt/homebrew/bin/gh (2 arguments)` |
| `provider` | `Fake Vault: team/jira-token` (the plugin's id when it is not loaded) |
| `daemon_variable` | `Variable SMITHAGENTS_SECRET_GITHUB__TOKEN` |
| `plugin_command` | `GitHub CLI (gh)` |

| State | Shown as | Tone |
| --- | --- | --- |
| `unchecked` | `Not checked` | neutral |
| `ok` | `Resolves` | ok |
| `not_set` | `Not set` | warn |
| `empty` | `Empty` | warn |
| `signed_out` | `Not signed in` | warn |
| `unavailable` | `Unavailable` | error |
| `failed` | `Failed` | error |

- **The form** behind `Change` and `Add variable`: `Name` (a variable
  only; placeholder `GH_TOKEN`); `Points to`, a choice of `A variable of
  the daemon` and one entry per provider by name; then one field, labelled
  `Variable name` or the provider's `reference_label` with its example as
  the placeholder; `Save` and `Cancel`. Under the choice: `A command is
  written in secrets.toml on the daemon's machine.` The daemon's sentence
  shows under the form when it refuses.
- No field anywhere takes a value. That is the point of the form's shape.
- Colours are tokens; a state is never shown by colour alone.

### What A2 needs from this part

A2 (the sign-in service and its Settings section) reads and drives the
service; it changes none of the above.

1. **A state per secret that tells signed out apart** from empty, failed
   and unavailable, with the time it was found: `overview()`.
2. **A check on request, by plugin**: `check({"plugin_id": ...})`. A1
   never checks on a timer; "how often the app checks" is A2's.
3. **A fresh sign-in counts at once**: `forget(plugin)`, and the renewal a
   successful check gives a held plugin and the queue.
4. **Changes as they happen**: `secrets_updated`, and the same signal
   inside the daemon.
5. **Providers as things to sign in to**: `providers` in the overview,
   with `usable` and the sentence. `signed_out_exit` is how a provider's
   command says so.
6. **`needs_auth` stays the one signal per plugin**, with `missing` and a
   message made of the sentences above.
7. **How to sign in is A2's to declare.** `[[secrets]]` has `help` and
   `from_command`; A2 adds what it needs beside them.
8. **Not here: somewhere to keep what a sign-in returns.** The daemon
   persists no credential, so a token an OAuth sign-in yields must go
   behind a pointer. That is a `store` binding on `[provides.secrets]`,
   which A2 designs if it needs it. No pointer form changes for it.

## Approaches considered

**Where pointers live.**

| | One place | Edited from the app | The daemon stores what it runs |
|---|---|---|---|
| A. `secrets.toml`, read on change, written by the daemon | yes | yes | no: the owner's file |
| B. The database, with the file as an override | no | yes | yes |
| C. The file, read only | yes | no | no |

Chosen: **A**. B puts pointers in two places, and puts command lines in a
database that is backed up and restored as data. C leaves a remote
Workspace editable only over SSH.

**How a vault is reached.**

- A. A role in the manifest with a binding: a command now, code later.
  **Chosen.** [owner: "an abstraction for plugins for providers like
  Keeper"]
- B. Keeper built into the daemon (`{ keeper = "..." }`). Fastest, and
  every other vault then needs daemon code.
- C. Nothing new: the owner writes the vault's command line as a
  `{ command = [...] }` pointer. This works today. It needs an absolute
  path and a hand-edited file per secret, the app cannot set one, and
  nothing knows the vault exists, so A2 has nothing to sign in to.

**When an agent's variables are resolved.**

- A. For each turn, before its message is kept. **Chosen.**
- B. Once, when the agent is made, and kept for its life. A rotated
  secret never arrives, and the daemon holds values for days.
- C. Inside the turn, recording a failure. The message is kept, the
  session never starts, and the brief of an intent is lost: today's
  behaviour when the agent CLI is missing, made common.

**What an agent's process inherits.** A clean environment holding only
the named variables is the stricter design. It breaks every setup that
works today (`PATH`, `HOME`, each tool's own variables) and is left for a
part that isolates agents. Kept: inherit, then set.

## How it is tested

No real vault, no real `gh`, no network. The fakes and seams:

- **`fake-vault`**, a script in `crates/server/tests/bin/` beside
  `fake-gh`, copied into a test's own directory, which is the only place
  the test's `CommandFinder` looks. Its control directory decides what it
  does: a `value` file to print; `not-found`, `signed-out`, `fail`,
  `hang` and `two-lines` to exit 3, exit 4, exit 1 with text on both
  streams, sleep, or print two lines. It appends its arguments to
  `calls.log` and its environment to `env.log`.
- **Pointer commands** are `sh` one-liners in a temporary home, as in
  `crates/plugin-host/tests/secrets.rs` today.
- **The file** is a temporary home's `secrets.toml`, written by the test
  with the mode it wants.
- **The harness.** `FakeHarness` records each request's variables; the
  agent service takes its source of variables as a seam, so tests that
  are not about secrets give none. `fake-claude` writes its environment
  to a file when a variable asks it to, for the tests that run the real
  daemon.
- **Time.** The five-minute and 30-second memories use tokio's clock, so
  a paused test moves through them.
- **The provider plugin** in a test is a manifest and a runtime that
  never syncs, handed to the manager as built in, as the feedback
  plugin's tests do.

**The proof that a value goes nowhere.** One test drives every path with
values that share a marker (`...-5ecret`): a variable, a pointer command,
the fake vault, a provider's own secret, a plugin's request, an agent's
turn whose scripted reply prints its variables in its text, a tool line,
its result and its failure. Then it asserts the marker is absent from:

- every response body and every event (the recorder the plugin API tests
  already have);
- the bytes of the database file and its write-ahead log;
- `secrets.toml` after the app's edits;
- the daemon's log: the stderr of a real daemon in the process-level
  test, a capturing subscriber in the others;
- the `Debug` output of every type that holds a value.

And that it is present where it must be: the request header the loopback
server received, `env.log` of the fake vault for its own variable, and the
environment the harness was given.

Worth a test, because the design implies it and it is easy to miss:

- A file with a mistake in it: every resolution fails with the line, a
  plugin with a `from_command` does not fall back to it, a message to an
  agent is refused, and fixing the file is enough (no restart).
- An entry changed by hand while the daemon runs is used at the next
  resolution, and its old value is not.
- The app's edit keeps the comments and the other entries of the file,
  and leaves it with mode 0600.
- A command's environment holds no `SMITHAGENTS_*` name while another
  thread sets one: for a pointer command, a plugin's command with `env`,
  and the provider's command.
- An agent's process holds each named variable, the daemon's own, and no
  `SMITHAGENTS_SECRET_*`.
- An intent whose variables do not resolve leaves no agent, worktree or
  branch, on a first try and on a tenth; it starts after a check passes,
  with no other event.
- A refused message is not in the transcript, and the next one starts a
  turn.
- The vault signed out, then signed in: one check clears `needs_auth` on
  every plugin that pointed at it.
- A value split across two streamed pieces is masked; a seven-byte value
  is not.
- A provider's own secret pointed at a provider is refused by the route,
  and fails with its sentence when written by hand.
- Two consumers of one pointer, asked at once, run its command once.
- A manifest with `[provides.secrets]` and no command, a `from_command`
  naming a command with `env`, a reserved variable name: each refused,
  each with its sentence in `rule()`.

## Compatibility

- **Plugin contract: stays 1.** `[provides.secrets]`, `[[commands]] env`
  and the looser rule on `hosts` are manifest declarations. Built-in
  manifests ship with the daemon, so none meets a daemon too old to read
  them.
- **`PROTOCOL`: `main`'s number plus one, taken at merge.** The app
  relies on `GET /v1/secrets`, which an older daemon lacks. An older app
  and a newer daemon, or the reverse, refuse each other with the version
  banner that exists.
- **Migrations: none.** Nothing of this part is in the database.
- **Error codes:** seven new (`invalid_pointer`, `unknown_provider`,
  `invalid_variable`, `secret_not_declared`, `variable_not_found`,
  `secrets_file_unusable`, `agent_env_unresolved`); none is in
  `status_and_code` today. Look again after the rebase onto D1.
- **Events:** `secrets_updated` is new; an older client skips a type it
  does not know.
- **`secrets.toml`:** a file today's daemon reads without a mistake means
  the same tomorrow, except an `env` entry whose name breaks the
  variable-name rule (`{ env = "my-var" }`), which makes the whole file
  unusable after this part. A file with `[agent_env]` or a provider pointer
  is refused by today's daemon, which then runs without it.
- **A stricter start.** A daemon whose `secrets.toml` has a mistake runs
  on its fallbacks today. After this part nothing resolves until the file
  is fixed; the overview's `file.message` (`GET /v1/secrets`) names the
  table, the key or the line, and the app shows it once plan 4 gives it a
  Secrets section. The daemon's log gives only the reason's class (`a
  table is not a plugin id`, `an entry has the wrong shape`, or the TOML
  reason with its line), never a table or a key. A plugin already held in
  `needs_auth` starts again only when it is synced by hand, enabled again,
  given settings, or at the daemon's next start; a check does not restart
  it until plan 2.
- `PluginStatus` and `PluginState` do not change shape; the text of
  `needs_auth.message` does.

## Suggested split into plans

In this order, one implementer in the worktree at a time.

1. **The service and the file.** The module, the three pointer forms,
   reading on change and writing, states, the two memories, the one way a
   command's environment is built, the manager wired to it, the new
   sentences, core types, the overview, check and plugin-secret routes,
   the client calls, the event, the protocol number, `docs/plugins.md`.
2. **Providers and command environments.** `[provides.secrets]` and its
   command binding, `[[commands]] env`, the `hosts` rule, the fake vault,
   provider resolution and its states, renewal after a check.
3. **The agent's environment.** `[agent_env]` and its routes, resolving
   at a message, before an intent's start and before a polish pass, the
   harness given its variables, masking, waking the queue.
4. **The app.** The Secrets section: overview, check, the form.

Plan 3 does not need plan 2 (a variable can point at a variable or a
command), but they share files, so they are built one after the other.

## Left to the builder

- How the service and the plugin manager are wired without a loop: the
  manager takes the service as its secret source, and the service runs a
  provider's command through the manager. No run may resolve a secret
  before the service can reach the manager.
- What stays in `crates/plugin-host` beside `SecretSource`, `Secret` and
  the running of a command, and how the tests in its `secrets.rs` move.
- The keys of the two memories, and how waiting resolutions share one.
- A `secrets.toml` that is a symbolic link: the file it points to is the
  one replaced.
- Where the check before an intent's start sits, with the smallest
  change to `intents.rs` (resource limits, C1, edits the same file).
- The type that carries resolved variables in `TurnRequest` and
  `StructuredRequest`: its `Debug` prints names only.
- Whether a test fails the build when a value's text is taken outside
  the three places named above.
- The layout of the Secrets section and of its form, and the wording of
  sentences not quoted here, in the app's existing voice.

## Calls made for the owner (to verify)

1. The service is a new module of the daemon and the only reader of
   `secrets.toml`; the plugin host keeps only its seam.
2. Pointers stay in `secrets.toml`, which the daemon now reads on change
   and writes for the app. Nothing of secrets is in the database.
3. A file that cannot be used stops every resolution, where today it is
   skipped.
4. The app sets variable and provider pointers. A command pointer is
   written by hand on the daemon's machine, and its arguments are never
   sent to the app.
5. A role a plugin fills is declared under `[provides]`; the secrets role
   is `[provides.secrets]` with a `command` binding. The contract stays
   at 1; a provider fulfilled by code waits for a later contract version.
6. Only built-in plugins are providers, and a provider's own secrets
   cannot come from a provider.
7. `[[commands]]` gains `env`, and a secret may be for commands only (no
   hosts). Every command's environment is built from one snapshot.
8. A value is one line. A provider's second line is an error.
9. The agent's variables are per Workspace only: not per repository, not
   per agent. Every named variable is required. No literal values.
   `SMITHAGENTS_*`, `LD_*`, `DYLD_*`, `PATH` and `HOME` cannot be named.
10. The agent's process keeps inheriting the daemon's environment; the
    named variables are set on top and win.
11. Turns and polish passes both get the variables. A message is refused,
    not kept, when one does not resolve; an intent's agent is not made.
12. What a turn prints is masked for the values it was given (exact, 8
    bytes or more). To drop this: one module and one adapter on the
    harness's stream; "never stored" then holds only for what the daemon
    itself does.
13. Values are remembered five minutes (as built), failures 30 seconds;
    memory is not wiped.
14. A check that passes renews a plugin held in `needs_auth` and wakes the
    queue. A1 never checks on a timer.
15. Secrets is a Workspace-scope section of Settings, with the texts
    quoted above.
16. The names: `[agent_env]`, `[provides.secrets]`, `reference`, the
    seven states, the seven error codes, `secrets_updated`, and the
    routes under `/v1/secrets`.
