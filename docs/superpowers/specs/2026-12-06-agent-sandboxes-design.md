# Agent sandboxes: Strands Box and Docker Sandboxes (Design)

Status: written 2026-12-06 for roadmap part B4, which decision 142 of the
decisions record widens with sandboxes. It extends the B4 design
(`2026-12-03-agent-isolation-design.md`, "the B4 design" below), which
stays as written: its three strategies, its record, its seam and its plans
are what this part builds on. Not yet reviewed by the coordinator or the
owner. Branch `feat/agent-isolation`.

Legend: **[owner]** = the owner's own words, with the date. **[decision
142]** = a call the coordinator made for the owner on 2026-12-05. **[my
call]** = decided here; collected at the end under "Calls made for the
owner (to verify)", each with what it costs if wrong. **[seen]** = shown by
the real runs on this computer on 2026-12-05 (Strands Box 0.3.3, Docker
Sandboxes `sbx` 0.55.0, Claude Code 2.1.337;
`.superpowers/roadmap/recordings/box/FINDINGS.md` and
`recordings/sbx/FINDINGS.md`). **[documented]** = said by the tool's public
documentation as read on 2026-12-06, from its main branch, and NOT seen
with the installed version: each has a row in "Real runs needed". Where the
documentation and the runs disagree, the runs win.

## Intent

B4 gives every agent an isolation: **folder**, **worktree** or
**container**. The owner then asked for more: "for B4 i would like to
explore adding support for sandboxing using docker sandbox and AWS box"
[owner, 2026-12-05]; "just additional options for users who want more
security and/or auditing" [owner, 2026-12-05]; "box supports auditing and
credential injection" [owner, 2026-12-05].

So this part adds a **sandbox**: an optional guard around an agent's
program, chosen beside its isolation, from one of two tools the person
installs: **Strands Box** (`box`) and **Docker Sandboxes** (`sbx`). A
sandboxed agent's program reaches less, holds no credential (it sees
stand-ins, and the tool puts the real value in as a request leaves), and
leaves a record of what it did, which the app shows per turn. Nothing
changes for anyone who does not choose one [decision 142].

## Goals

- A runtime can choose a sandbox for its new agents: none (the default),
  Strands Box or Docker Sandboxes; one agent can be made with another
  choice. An agent keeps its sandbox for life.
- A sandbox is a built-in plugin of a new category, **isolation provider**,
  in the same "declaration plus binding" form as the agent providers
  [decision 142, call 1]. A later sandbox plugs in the same way.
- A sandboxed agent's secrets reach it through the tool's injection, from
  SmithAgents' own secrets: the agent sees stand-ins [decision 142, call 4].
- After each turn the daemon reads the tool's record, keeps it per agent and
  turn, masked, and the app shows a summary that opens to the full list. The
  app says what each tool records and no more [decision 142, call 3].
- A sandboxed agent whose sandbox cannot run does not start, and says why.
  It never runs unsandboxed.
- SmithAgents never installs `box` or `sbx` [decision 142, call 5], and
  never changes either tool's settings that apply beyond its own agents.
- It is all tested with no `box`, `sbx`, `docker`, `claude`, `agy` or
  network.

## Non-goals

- A sandbox as a runtime. A sandbox holds one agent's program, never a
  daemon; a container that holds a daemon is part B2's runtime provider
  [owner, 2026-11-29]. The daemon stays outside every sandbox.
- A sandbox around a `container` agent: the container already holds it
  apart.
- agy and Codex in a sandbox (see "Programs").
- An export of the record (later [decision 142]).
- A sandboxed agent that pushes or opens a pull request itself (see "The
  way the work comes back").
- Docker Sandboxes' cloud sandboxes, `sbx move`, kits of our own, and
  Box Core's own `box.toml` deployments (EKS, AgentCore).
- Changing an agent's sandbox after it was made.
- Windows (neither the daemon nor this part supports it).

## Anti-goals

- Running a sandboxed agent without its sandbox, for any reason.
- A credential on a command line, in a file the daemon writes, in a log or
  in an error text. The daemon persists no credential [rules]: a profile
  the daemon writes names a variable, never its value.
- SmithAgents running `sbx policy init`, `sbx policy reset`, `sbx login`,
  `sbx settings set`, `sbx secret set` without `--sandbox`, `box telemetry`
  or any other command that changes the person's own setup of a tool.
- The daemon running `box` or `sbx` before a sandboxed agent exists or a
  sandbox is the runtime's default (as for the engine in the B4 design: a
  daemon with neither never runs them, not at start, not to check).
- A record that says more than the tool gave.
- A record entry, a tool's stderr or a host path in the daemon's or the
  app's log.
- Any test that reaches a real tool, program, host or network.

## What was seen, and what is only documented

**Strands Box 0.3.3** [seen]: `box profile create probe --with
claude,anthropic --policy scoped --tools git --option claude.host=anthropic
--option agent.skip-permissions=true --option
claude.import-{skills,settings,app-state,memory,env}=false` asks nothing
without a terminal and exits 0, and finds Claude Code through `PATH`. `echo
"<prompt>" | box run probe --no-banner -- -p --output-format stream-json
--verbose --include-partial-messages`: the piped prompt reached Claude
Code; stdout held only the program's stream-json lines; every line of box's
own went to stderr (the run's box ID on the first `box:` line, then notes
naming host paths and grants); the exit status was Claude Code's. An
invented `ANTHROPIC_API_KEY` was injected by box's gateway (the agent saw a
stand-in) and refused upstream. TERM to `box` ended the program inside
within 4 seconds; `box` exited 143. `box runs history <id> --format json`
gave one object per decision (`time`, `result`, `enforced`, `action`,
`resource`, `rule`, `reason`). A project under `/private/tmp` was refused
(`H0401`: the grant "holds a credential"), then `B0119`; one under
`/private/var/tmp` worked. `BOX_HOME` kept every file out of the user's box
folder; `BOX_TELEMETRY=0 DO_NOT_TRACK=1` turned telemetry off for the run.

**Strands Box** [documented]: macOS 15 or later on Apple silicon, and Linux
on arm64 and x86-64. Each `box run` gets a new box with its own ID, kept
with its records until `box profile clean`. A profile's storage (the
agent's settings, sessions and memory) is shared by every project that runs
it: "Think of a profile as one zone of trust." `@box/claude-subscription`
takes a `claude setup-token` token as `CLAUDE_CODE_OAUTH_TOKEN`. File rules
decide only the box's shell and Python, never the agent's own file tools,
and the run history does not show what those touch. The records are "a
plain file on your machine, not a tamper-proof audit log". The box has no
`ssh` and never reads `gh`'s own login. A program in a box cannot listen on
a port. `claude.path` names the `claude` file to run; box passes over a
script. Sources: github.com/strands-agents/box (`README.md`,
`docs/cli/cli.md`, `docs/cli/how-box-works.md`, `docs/cli/limitations.md`,
`docs/cli/profiles.md`, `resources/packs/claude/README.md`,
`resources/packs/claude-subscription/README.md`,
`resources/packs/git/README.md`, `resources/policies/{open,scoped,locked}`).

**Docker Sandboxes, `sbx` 0.55.0** [seen]: `sbx --no-input create --name
<n> --clone claude <repo>` took 17 s the first time (it pulled the Claude
kit's image). The repository is mounted read-only at `/run/sandbox/source`;
the agent works on a private clone at the same path as on the host. The
host repository's `.git/config` gains a remote `sandbox-<n>` (url
`/sandbox/<n>`, two fetch specs, and an `uploadpack` command that talks to
sbx's own socket). `echo <key> | sbx secret set anthropic --sandbox <n>`
reads the value from stdin; the secret is removed with the sandbox. `echo
"<prompt>" | sbx exec -i <n> -- claude -p --output-format stream-json …`:
the prompt reached Claude Code, stdout held only its stream-json lines,
stderr was empty, the exit status was Claude Code's; but the program saw no
key until `-e ANTHROPIC_API_KEY=<stand-in>` was passed. TERM to the `sbx
exec` client ended the program inside within 4 seconds. `sbx policy log
--json` is the network only, added up per host (`count`, `first_seen`,
`last_seen`, `host`, `proxy_type`, `sandbox_id`; a blocked one adds
`reason` and `rule`). A commit in the sandbox, then `git fetch sandbox-<n>`
on the host, brought the commit as `sandbox-<n>/master` and left the host's
working tree alone. It needed `sbx login` and `sbx policy init balanced`
first, both done by the owner.

**Docker Sandboxes** [documented]: macOS 14 or later on Apple silicon;
Ubuntu 24.04 or later with KVM and the user in the `kvm` group. `sbx exec`
answers 125 when sbx itself fails and 127 for a missing command. A sandbox
made by `sbx create` stops by itself when no session holds it; `sbx stop`
makes the `sandbox-<n>` remote unusable ("fetching doesn't start it
automatically"); `sbx rm` removes the sandbox and its remote entry. A
mounted host worktree gives the agent no git. Without a preset, headless
commands fail until `sbx policy init`. Under the Balanced and Locked Down
presets a request no rule matches is denied at once and leaves an approval
request. `sbx secret set` keeps the value in the OS keychain (macOS
Keychain; on Linux the Secret Service, else a file); a global secret
reaches every sandbox, and a sandbox-scoped one takes precedence. A Claude
subscription signs in only by `/login` inside Claude Code. SSH agent
forwarding is on by default and uses the `SSH_AUTH_SOCK` each client
supplies. Sources: docs.docker.com/ai/sandboxes (`install`, `usage`,
`workflows/git`, `workflows/automation`, `configuration/credentials`,
`configuration/settings`, `security/defaults`, `agents/claude-code`) and
docs.docker.com/ai/governance/local (`_index`, `network-rules`,
`approvals`, `test-monitor`).

## Constraints (from what is built, and from the B4 design)

- **The B4 design comes first.** Its record (`isolation` on the agent, the
  defaults' `isolation` settings, the protocol number, the guard pattern),
  its seam (`TurnRequest.place: TurnPlace`, `ProgramService::binding`) and
  its close body (`discard_undelivered`, `undelivered_work`) are what this
  part extends. Its plans 1 and 2 merge before this part's first plan.
- **Agent providers are built** (`crates/plugin-protocol/src/manifest.rs`:
  `Provides { secrets, agent }`, `AgentRole`, `AgentCommand`;
  `crates/server/src/plugins/agents.rs`; embedded manifests in
  `crates/server/src/plugins/embedded/`). Only a built-in plugin may
  provide an agent program; an adapter is a word of the daemon's own list;
  a plugin is data and never starts an agent's process.
- **The shared runner** (`harness/run.rs`): a process group, the prompt on
  stdin, each stdout line to the program's parser (at most 16 MiB), each
  stderr line at most 64 KiB, a tail of 20 lines and 4 KiB for failures,
  the drain after exit, `GroupKiller`, TERM then KILL after `STOP_GRACE`
  (2 s, `child_env.rs`).
- **The environment** of an agent's process is built by
  `child_env::agent_process_env`; the plugin host's allowed lists
  (`crates/plugin-host/src/secrets.rs`) govern what it runs.
- **Masking** (`secrets/mask.rs`): every value of a turn's given
  environment of 8 bytes or more is replaced by `[NAME]` in what the turn
  prints, before it is stored, published or logged.
- **The store**: the state database's next free migration is given to a
  plan when it is planned (decision 127); this design takes no number.
  Messages have an `id` and a `seq` per agent; a turn starts with one
  message.
- **The lookup and the folder rule** (decision 130) as the B4 design
  describes them; a new program the daemon runs needs a flag and an
  environment guard.
- **Stand-ins** are guarded `#!` scripts, warmed only through the shared
  `warm` (rules.md, from `main` `67186ff`).

## Words

| Word | Meaning here |
| --- | --- |
| Sandbox | A guard around one agent's program, made by a tool the person installed: what the program can read, write, run and reach, and a record of it. Never a runtime. |
| Isolation provider | A plugin of that category: it declares `[provides.isolation]` and provides one sandbox. The category's word in a plugin's `provides` is `isolation`. |
| Strands Box | The tool `box` (Apache-2.0, by the Strands Agents project). Its run is a **box**, named by a **box ID**; its setup for one agent is a **profile**. |
| Docker Sandboxes | The tool `sbx`. Its run is a **sandbox** (a microVM). "Docker Sandboxes" names the tool where a person must act on it. The folder sbx mounts is called "the folder", never by sbx's own word for it. |
| Route | How one secret reaches a sandboxed agent: the tool puts the value in as a request leaves for named hosts; the agent sees a stand-in. |
| Stand-in | What the agent sees in place of a secret's value. |
| Record | What the tool kept of one turn: decisions it made (Strands Box) or hosts the sandbox reached (Docker Sandboxes). |
| Isolation, folder, worktree, container, runtime | As in the B4 design. |

The adapters' words on the wire are `strands_box` and `docker_sandboxes`.
`crates/server/tests/vocabulary.rs` reads every daemon sentence below; none
says Workspace.

## Approaches considered

**The shape.**

| | Strands Box | Docker Sandboxes | What the person chooses | Verdict |
|---|---|---|---|---|
| A. A guard beside the isolation | wraps the folder or worktree in place | mounts a folder agent's folder in place; keeps its own clone for a worktree agent | isolation, then a sandbox | **chosen** |
| B. A fourth isolation, `sandbox` | cannot guard a worktree | its own clone | one of four | rejected |
| C. Per provider: box a guard, sbx a strategy | a guard | a fourth isolation | two kinds of choice | rejected |

The runs show that both tools are a wall around a program, not a place for
work: box runs the host's own `claude` on the host's own folder [seen];
sbx mounts a folder at its own path [documented], and only for a worktree
agent does it need a copy, because a mounted host worktree has no git
[documented]. B would throw away the owner's three strategies [owner,
2026-11-29] and forbid box around a worktree, its most useful case. C
gives the app two shapes of choice for one idea. A keeps "how the work is
kept apart from other agents' work" (the isolation) apart from "what the
program can reach and what is recorded" (the sandbox), as decision 142's
working direction has it.

**One Strands Box profile per daemon, or per agent.** A profile's storage
holds Claude Code's sessions, memory, settings and instructions for every
project it runs [documented]. One per daemon would let an agent led astray
in one repository write instructions that every other agent loads.
**Chosen: one profile per agent.** It costs one `box profile create` when
the agent is made (it asks nothing without a terminal [seen]) and one `box profile
delete` when it is closed.

**Where a Docker Sandboxes agent works.** Direct mount of the agent's host
worktree: no git [documented]. Mountless, cloning from the remote: needs a
push credential inside and loses unpushed work, which B4's container
already offers. **Chosen: `--clone` of the host repository** for a
worktree agent (its own copy, read-only source, its branch fetched back
[seen]); **direct mount** for a folder agent, which works in place as its
isolation means, with or without a `.git` folder inside (nothing to fetch;
the folder claim keeps one agent in it; call 28).

**How long a Docker Sandboxes sandbox runs.** Left running between turns:
a VM held for nothing. Started by `sbx exec` alone: it stops when no
session holds it [documented], which may be before the daemon can fetch
the branch, and a fetch does not start it. **Chosen: one sandbox per agent,
running only while a turn and its after-steps run**: started detached
before the turn, stopped after the fetch.

**How a sandboxed agent's work leaves.** The agent pushes (a route for
`github.com` with a token): the push credential sits next to untrusted
text, which B4's container refuses for the same reason. **Chosen: the work
comes back to this computer as the agent's branch, and nothing is pushed
from inside a sandbox.** A Strands Box agent's branch is already in its
host worktree; a Docker Sandboxes agent's is fetched after every turn.
Pushing it is the host's ordinary step (the owner, or A3's pull-request
action, which takes a branch on this computer).

## The design

### The shape: a sandbox beside the isolation

An agent has its isolation (B4) and, optionally, a sandbox. A sandbox
guards a `folder` or a `worktree` agent, and the runtime's default sandbox
applies to those only (call 24). With `container` as the default
isolation, a new container agent takes no sandbox: its container already
holds it apart, which is not "unsandboxed". That is no error at creation
and no start error for an intent. Only a request that names a sandbox for
a container agent is refused, 400 `sandbox_not_for_container`, before
anything is made or queued: `A container already keeps the agent apart; a
sandbox guards a folder or a worktree.`

Every rule the B4 design keys on the isolation, for a sandboxed agent:

| B4 rule | Strands Box | Docker Sandboxes, folder | Docker Sandboxes, worktree |
|---|---|---|---|
| Takes the folder claim | as its isolation | yes (as folder) | no: its work is in its own clone, so it may work beside a folder agent of the repository, as B4's worktree agents may (call 29) |
| `worktree_path` | as its isolation (the folder or the host worktree) | the folder, mounted at its own path | an empty folder of the daemon's, `<home>/sandboxes/<agent id>/`, where the host's `sbx exec` runs; the agent works at the repository's path in its sandbox (`-w`, call 23) |
| Starts from a branch of this computer | yes (worktree) | n/a | yes: its branch is made here at creation (call 27), and the clone is of the host repository |
| Needs a remote, an https one | no | no | no |
| Where the work lives | in place | in place | the sandbox's clone; the branch fetched to this computer after each turn |
| Program check | the computer's `claude` (box runs it) | the binding only (the kit's `claude` runs) | the binding only |
| Sign-in | must be a variable ("Secrets") | must be a variable | must be a variable |
| Closing with work not on this computer | nothing to ask | nothing to ask | `undelivered_work` when the clone has uncommitted changes, or commits this computer's branch lacks |
| Deliver (B4's push) | no (`needs_container`) | no | no |
| The brief's text | its isolation's, plus the sandbox sentence | folder's, plus the sandbox sentence | its own (see "The brief") |

A Docker Sandboxes worktree agent keeps `isolation: "worktree"` [my
call]: it has its own branch and its own working copy, as the word means;
the working copy is the sandbox's clone. A Docker Sandboxes folder agent
works in the folder itself, mounted (call 28).
The daemon decides every "where is the work" question with one predicate,
`Agent::works_on_host()`: false for a `container` agent and for a Docker
Sandboxes `worktree` agent, true for every other, every folder agent
included. The B4 rules that test "is it a container" for the work's place
test this predicate instead.

### Where the choice is kept

`IsolationSettings` (B4, in `AgentDefaults`) gains:

```rust
#[serde(default)]
pub sandbox: SandboxSettings,

pub struct SandboxSettings {
    /// The sandbox of a new folder or worktree agent; `None`: no sandbox.
    #[serde(default)]
    pub default: Option<SandboxKind>,
    #[serde(default)]
    pub strands_box: BoxSettings,
    /// How each `[agent_env]` variable reaches a sandboxed agent.
    #[serde(default)]
    pub routes: Vec<SecretRoute>,
}

#[serde(rename_all = "snake_case")]
pub enum SandboxKind { StrandsBox, DockerSandboxes }

pub struct BoxSettings {
    #[serde(default)]                    // Scoped
    pub policy: BoxPolicy,               // open | scoped | locked
    #[serde(default = "git only")]
    pub tools: Vec<String>,              // box's tool packs, 1 to 16
}

pub struct SecretRoute {
    pub variable: String,                // a name [agent_env] holds
    pub kind: RouteKind,                 // inject | plain
    pub hosts: Vec<String>,              // inject: 1 to 8 host names
    pub header: Option<RouteHeader>,     // inject: bearer | token | basic_auth | {name}
}
```

On the wire, inside B4's `isolation` (a stored record without `sandbox`
reads as the defaults):

```json
"sandbox": { "default": null,
             "strands_box": { "policy": "scoped", "tools": ["git"] },
             "routes": [
               { "variable": "GH_TOKEN", "kind": "inject",
                 "hosts": ["api.github.com"], "header": "token" },
               { "variable": "LOG_LEVEL", "kind": "plain" } ] }
```

- A route holds a variable's name and hosts, never a value, so it lives in
  the daemon's settings, not in `secrets.toml` (whose tables an older
  daemon refuses whole).
- `PUT /v1/settings/agent-defaults` takes `isolation` whole as B4 says; a
  `sandbox` member absent from it keeps what is stored (decision 119's
  rule, one level down, so an app of B4's first plans does not reset it).
  It refuses (400 `invalid_sandbox_settings`, `The sandbox settings are not
  valid: RULE.`) a tool name outside `^[a-z][a-z0-9-]{0,31}$` or more than
  16; a route whose variable is not a variable's name, is named twice, or
  is one of a program's sign-in variables; an `inject` route with no host,
  more than 8, a host that is not a plain DNS name, or no header; a
  `plain` route with hosts. The default is **accepted when set**, whatever
  the tool's state, as B4 accepts `container`.
- `POST /v1/agents` takes an optional `sandbox`: `"strands_box"`,
  `"docker_sandboxes"` or `"none"`; absent or `null` is the runtime's
  default, which a container agent does not take. A named sandbox for a
  container agent is the 400 above.

**The agent record** gains `sandbox`, `null` for none:

```json
{ "id": "…", "name": "Mercury", "isolation": "worktree",
  "sandbox": { "provider": "strands_box", "policy": "scoped" },
  "…": "as built and as B4 adds" }
```

`policy` is the Strands Box policy the agent's profile was made with, and
`null` for Docker Sandboxes, whose network preset is the person's own. It
is fixed for the agent's life. A record without `sandbox` reads `null`.

**The store**, in the next free state migration (its plan takes the
number):

```sql
ALTER TABLE agents ADD COLUMN sandbox_json TEXT;
CREATE TABLE sandbox_records (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL REFERENCES agents(id),
    message_id TEXT NOT NULL,      -- the message that started the turn
    provider TEXT NOT NULL,        -- strands_box | docker_sandboxes
    started_at TEXT NOT NULL,
    ended_at TEXT NOT NULL,
    state TEXT NOT NULL,           -- read | unreadable
    summary_json TEXT NOT NULL,
    entries_json TEXT NOT NULL,    -- masked, at most 5,000 entries
    totals_json TEXT               -- Docker Sandboxes: its running totals after the turn
);
CREATE INDEX sandbox_records_agent ON sandbox_records (agent_id, id);
CREATE INDEX sandbox_records_ended_at ON sandbox_records (ended_at);
```

Each new wire type derives `schemars::JsonSchema` under the `schema`
feature and is listed in `tools/contractgen`. `PROTOCOL` becomes `main`'s
number plus one when this part's first plan merges.

### Isolation providers: a category of plugin

[decision 142, call 1] The categories table of the agent-programs design
gains a row:

| Category | Its word | A plugin is in it when its manifest declares | Example |
| --- | --- | --- | --- |
| Isolation provider | `isolation` | `[provides.isolation]` (this part) | Strands Box, Docker Sandboxes |

**The declaration and its binding.** `[provides.isolation]` says what is
provided, in words the app shows; `[provides.isolation.command]` says how:
one of the plugin's `[[commands]]`, run by one of the daemon's compiled-in
adapters. Strands Box's manifest, embedded in the daemon:

```toml
id = "strands-box"
name = "Strands Box"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "box"
label = "Strands Box"
min_version = "0.3.3"                    # the version of the real runs
install_url = "https://github.com/strands-agents/box"
                                         # no install table: SmithAgents never installs it

[provides.isolation]                     # the declaration: what is provided
guards = ["folder", "worktree"]          # the isolations it can guard
wraps = ["claude_code"]                  # the agent adapters it can wrap
worktree_work = "in_place"               # where a worktree agent's work lives
records = ["commands", "command_files", "network_requests", "mcp_calls"]
secrets = "injected"                     # how a secret reaches the agent

[provides.isolation.command]             # the binding: how it is fulfilled
adapter = "strands_box"                  # one of the daemon's adapters
command = "box"
fixed_env = { BOX_TELEMETRY = "0", DO_NOT_TRACK = "1" }
```

Docker Sandboxes', past the same first five lines (`id =
"docker-sandboxes"`, `name = "Docker Sandboxes"`):

```toml
[[commands]]
name = "sbx"
label = "Docker Sandboxes"
min_version = "0.55.0"
install_url = "https://docs.docker.com/ai/sandboxes/install/"

[provides.isolation]
guards = ["folder", "worktree"]
wraps = ["claude_code"]
worktree_work = "own_copy"
records = ["network_hosts"]
secrets = "injected"

[provides.isolation.command]
adapter = "docker_sandboxes"
command = "sbx"
fixed_env = { SBX_NO_TELEMETRY = "1" }
```

- **The words.** `guards`: `folder`, `worktree`. `wraps`: agent adapters
  (`claude_code`, `agy`, `codex`). `worktree_work`: `in_place`, `own_copy`.
  `records`: `commands` (shell commands run), `command_files` (the files
  those commands touch), `network_requests` (each connection and request),
  `network_hosts` (hosts, counted), `mcp_calls`. `secrets`: `injected`.
  The app's sentence about a record is built from `records` alone, so it
  can say no more than the tool gives.
- **The rules**, each a `ManifestError` and its `rule()` sentence, a
  manifest breaking one refused as `[provides.agent]`'s are:
  `[provides.isolation]` without its binding (`an isolation provider
  fulfilled by code needs a newer contract`); `guards`, `wraps` and
  `records` each 1 to 8 plain words, each once; `worktree_work` present
  exactly when `guards` holds `worktree`; the binding's `command` one of
  the manifest's `[[commands]]` and not one with `env`; `fixed_env` at most
  8, by the agent binding's rule.
- **What depends on the daemon** is loaded and reported in `not_honoured`,
  one sentence each: an `adapter` this daemon does not have; one another
  loaded plugin already provides (the embedded one wins); a word of
  `guards`, `wraps`, `records`, `worktree_work` or `secrets` it does not
  know (the word is dropped; with no `guards` or `wraps` left, the plugin
  provides no sandbox). The daemon also keeps an adapter to what it has
  checked: `wraps` is read as the words both the manifest and the adapter
  hold.
- **Only built in**, as agent providers: an installed plugin that declares
  `[provides.isolation]` is refused at load (`plugin.toml is not valid
  here: an installed plugin cannot provide sandboxes until approving a
  third party's commands is built`). The two are embedded, `builtin: true`,
  enabled at the start, their ids reserved. Their plugin state is `ready`,
  `needs_setup` (the command is missing or too old) or `disabled`.
- The contract stays 1: a category is a declaration the host reads.

**What stays in the daemon, and why.** The plugin is data. The daemon
starts the tool's process with the shared runner (its group, the prompt on
stdin, stdout to the program's own parser with the same bounds), stops it,
builds its environment, masks the program's output, the tool's stderr and
the record, counts the turn in the limits and the queue, and keeps the
record. For the same reasons as for agent programs: a plugin that started
the process would hold every credential and reach every repository, and
masking, limits and the queue must be the same for every sandbox.

**The adapter**, the daemon's code for one tool (`crate::sandbox`):

```rust
pub(crate) trait SandboxAdapter: Send + Sync {
    /// Reads the tool's state: version, machine, sign-in, preset.
    async fn check(&self, file: &Path) -> SandboxStatus;
    /// When the agent is made: its profile, or its sandbox.
    async fn prepare(&self, agent: &SandboxedAgent) -> Result<(), SandboxRefusal>;
    /// Before a turn: what must hold or be running first.
    async fn before_turn(&self, run: &SandboxRun) -> Result<(), SandboxRefusal>;
    /// The file, arguments, environment and folder of the turn's process,
    /// around the program's own arguments, which its adapter built.
    fn turn_command(&self, run: &SandboxRun, program_args: Vec<OsString>) -> Spawn;
    /// A stderr line: the program's, the tool's to drop, or the tool's error.
    fn stderr_line(&self, line: &str) -> StderrLine;
    /// How long a stop waits between TERM and KILL, and the stop after it.
    fn stop(&self) -> SandboxStop;
    /// After the turn, however it ended: the record, the work's way back,
    /// clearing up.
    async fn after_turn(&self, run: &SandboxRun, turn: &TurnEnd) -> AfterTurn;
    /// When the agent is closed.
    async fn remove(&self, agent: &SandboxedAgent, discard: bool) -> Result<(), SandboxRefusal>;
}
```

The B4 design's `TurnPlace` gains a third member, `Sandboxed(SandboxRun)`
(the adapter, the tool's file, the agent's sandbox, the routes, the work's
folder). `Programs::run_turn` hands the program adapter's `build_args` to
the sandbox adapter's `turn_command` and spawns what it returns; the
parser, the event bounds and the events are unchanged, since both tools
pass the program's stdout through untouched [seen].

**A later sandbox plugs in the same way.** A hosted sandbox reached over
an API would add a binding beside the command, say
`[provides.isolation.http]` naming an adapter of its own and its hosts;
its adapter would open the run over HTTPS, send the prompt, read the
program's stream from the answer and stop it with a request. Box Core
embedded would be `[provides.isolation.library]`, naming an adapter that
calls the Box Core crate in the daemon's process, with no command. In both,
`[provides.isolation]` would not change, and the daemon would still pipe,
stop, mask, limit and keep the record. Neither is built here.

### Finding each tool, and its states

Each tool is found as Docker is in the B4 design: first the flag
(`--box-bin PATH`, `--sbx-bin PATH`, in `crates/smithagentsd/src/main.rs`
and in `remote_ops.rs`'s `WRAPPER_FLAGS`), an override for tests and
unusual installs; else the lookup (`CommandFinder::new` of the daemon's
`PATH`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`; no mise
shims folder) under the folder rule. Homebrew's cask and formula links
lead into `Caskroom` and `Cellar`, which decision 130 passes.

**The guard** is `SMITHAGENTS_NO_SANDBOX_LOOKUP`, exactly `1` guards, set
in `.cargo/config.toml` beside the program and engine guards, logged once
at start (naming no path), with canary tests in
`crates/smithagentsd/tests/daemon_process.rs`. Under it only the flags
count.

**The tools' environments** are exact lists, never the daemon's whole
environment:

- `box`: `BOX_ENV_ALLOWLIST` = `PATH`, `USER`, `LOGNAME`, `TMPDIR`,
  `LANG`, and `HOMEBREW_PREFIX` (box's git pack reads it [documented]);
  `HOME` is a folder of the daemon's own, `<home>/box/home`, never the
  person's, as in the runs, which used a scratch home [seen]: no
  `~/.claude` of the person's is in box's reach even if an import switch
  were wrong. Whether box's tool packs other than `git` find their
  toolchains under it (rustup's `cargo` reads `~/.rustup` [documented]) is
  R-B7's; a tool that needs the person's home is not offered until then.
  Then `BOX_HOME=<home>/box`, the binding's `fixed_env`, `NO_COLOR=1`;
  then, for a turn, the values its routes read (below). Box gives the agent
  none of its own environment [documented], so these never reach the
  program.
- `sbx`: `SBX_ENV_ALLOWLIST` = `PATH`, `HOME` (the person's: sbx keeps its
  sign-in there), `USER`, `LOGNAME`, `TMPDIR`, `LANG`, the six of its runs
  [seen]; on Linux also
  `XDG_CONFIG_HOME`, `XDG_RUNTIME_DIR` and `DBUS_SESSION_BUS_ADDRESS` (the
  Secret Service [documented]); then the binding's `fixed_env`. Never
  `SSH_AUTH_SOCK`: sbx forwards the SSH agent of the socket a client
  supplies [documented], so a client given none forwards none. Never a
  `DOCKER_SANDBOXES_*` variable of the daemon's.

**States**, one per tool, read by `GET /v1/programs` and `POST
/v1/programs/check` in a new member `sandboxes` (`#[serde(default)]`, so an
app reads an older daemon), told by `programs_updated` (no new event):

```json
"sandboxes": [
  { "provider": "strands_box", "state": "ready", "version": "0.3.3",
    "path": "/path/to/box", "sentence": null, "warnings": [] },
  { "provider": "docker_sandboxes", "state": "needs_policy", "version": "0.55.0",
    "path": "/path/to/sbx", "sentence": "…", "warnings": [] } ]
```

| State | When | Sentence a person reads |
|---|---|---|
| `ready` | the version is the minimum or later, the machine is one the tool runs on, and (sbx) signed in with a preset | none |
| `unknown` | not checked yet (no sandboxed agent, no sandbox default) | none; reading the status runs nothing |
| `not_installed` | no file the lookup keeps, and no flag | `Strands Box is not installed. SmithAgents does not install it: in a terminal, run brew install --cask strands-agents/tap/box (on Linux, see its install page), then press Check.` / `Docker Sandboxes is not installed. SmithAgents does not install it: in a terminal, run brew trust docker/tap, then brew install docker/tap/sbx (on Ubuntu, see its install page), then press Check.` |
| `file_unusable` | the flag's file is not a regular executable file | `The Strands Box program --box-bin gives (FILE) is not a file that can be run. Start the daemon with another --box-bin.` (and `--sbx-bin` alike) |
| `too_old` | older than the minimum | `Strands Box 0.3.1 is older than SmithAgents needs (0.3.3 or later). Upgrade it in a terminal, then press Check.` |
| `unsupported_machine` | the machine is not one the tool runs on | `Strands Box runs on Apple silicon Macs with macOS 15 or later, and on Linux. This runtime is MACHINE.` / `Docker Sandboxes runs on Apple silicon Macs with macOS 14 or later, and on Ubuntu 24.04 or later with KVM turned on and this user in the kvm group. This runtime is MACHINE.` |
| `not_signed_in` | sbx: no Docker sign-in | `Docker Sandboxes needs you signed in to Docker. In a terminal, run sbx login, then press Check.` |
| `needs_policy` | sbx: no network preset | `Docker Sandboxes needs a network preset before it runs without a terminal. SmithAgents does not set it, because it applies to all your sandboxes: in a terminal, run sbx policy init balanced (or allow-all, or deny-all), then press Check.` |
| `guarded` | the guard is on and no flag | `Sandboxes do not run here: this daemon was started with SMITHAGENTS_NO_SANDBOX_LOOKUP=1 and no --box-bin or --sbx-bin (the repository sets that variable for everything cargo runs).` |

- The install commands in these sentences are each tool's documented ones,
  as text: the daemon never runs them. `install_url` is the link the app
  opens.
- The machine is read without running a program: the build's target
  (`aarch64` or `x86_64`), the macOS version from the system's version file,
  Ubuntu's from `/etc/os-release`, and for sbx whether `/dev/kvm` exists
  and this user may open it. MACHINE is said plainly (`macOS 14.6 on Apple
  silicon`, `an Intel Mac`, `Debian 12`).
- **Warnings** (shown, never refusing): sbx holds a global secret of the
  person's for a service (read from `sbx secret ls`, its scope and service
  columns only; the rest of its output, which shows part of each value, is
  dropped unread): `Docker Sandboxes holds a secret of yours for every
  sandbox: SERVICE. An agent's sandbox here can use it.` This warning
  ships off: until R-S6 shows `sbx secret ls`'s shape, the daemon runs
  no `sbx secret ls` and shows no such warning (call 25); sbx's
  `ssh.agentSocketPath` is set (then every sandbox may reach that SSH
  agent): `Docker Sandboxes gives every sandbox the SSH agent at a fixed
  path you set. An agent's sandbox here can ask it to sign.`
- The check runs when a person presses Check, before the first sandboxed
  turn of a daemon's run, and before an agent is made with a sandbox; its
  answer is kept 60 seconds and refused on one younger than 10 seconds, as
  a program's is. How each tool is asked (box's version line; sbx's
  version, `sbx diagnose --format json` by its stable check ids, `sbx
  policy ls`) is read from a real run (R-S5).

### Programs

Only **Claude Code** runs in a sandbox in this part [my call]. Both tools
ship Claude Code support; neither ships agy's (box's agent packs: Claude
Code, Codex, Kiro, pi; sbx's agents: Claude Code, Codex and others, no agy
[documented]). Codex is parked [owner, 2026-11-29]; it is one `wraps` word
and one arm when its plan comes. agy keeps its login in the system keyring
and has no pack or kit. A sandboxed agent whose program the provider does
not wrap is refused `sandbox_program_unsupported`: `PROVIDER does not run
PROGRAM here yet. Choose Claude Code, or no sandbox.`

- **Strands Box runs the computer's `claude`**, so the program check is
  the one every host turn has. Box needs a native file: it passes over a
  script [documented]. The daemon gives box the file its program status
  found, as `claude.path`; a mise shim is followed to the program it
  starts (the lookup already resolves links; a shim that is a script is
  resolved through mise's own install folder, left to the builder). A file
  box cannot start is `sandbox_program_unusable`: `Strands Box cannot run
  this runtime's claude (FILE): it needs Claude Code's native program, not
  a script.`
- **Docker Sandboxes runs the kit's `claude`**, inside its VM. Its check
  is the binding's only (`ProgramService::binding`, B4's call 10): the
  computer's `claude` being missing or old says nothing about it.

### Strands Box

**Its profile.** When a Strands Box agent is made (outside the daemon's
agent-creation lock, as B4's clone is), the daemon runs, with box's
environment:

```
box profile create sa-<id12> --with claude,<model pack> --policy <policy>
    --tools <tools> --option claude.host=anthropic
    --option agent.skip-permissions=true --option claude.path=<the claude file>
    --option claude.import-skills=false --option claude.import-settings=false
    --option claude.import-app-state=false --option claude.import-memory=false
    --option claude.import-env=false --option claude.import-mcp=false
    --option claude.import-hooks=false
```

- `<id12>`: the agent id's first 12 hex digits. Profiles live in
  `<home>/box/profiles/` (`BOX_HOME`), not in the person's own box folder
  [seen].
- Every import is off, so no instruction, skill, setting, memory, MCP
  server or hook of the person's reaches an agent, and the agent starts from
  an empty Claude Code folder in its profile's storage [seen for five,
  documented for MCP and hooks].
- `<model pack>` follows the agent's sign-in ("Secrets"): `anthropic` for
  `ANTHROPIC_API_KEY` [seen], `claude-subscription` for
  `CLAUDE_CODE_OAUTH_TOKEN` [documented].
- `<policy>` is the runtime's `strands_box.policy`, fixed for the agent:

| Policy | What the agent can do [documented] | The app's help |
|---|---|---|
| `open` | any shell command; any host except this machine's and link-local ones | `Runs any command and reaches any host on the internet.` |
| `scoped` (the default) | any shell command; only the hosts of its packs and routes (the model, its tools' registries) | `Runs any command; reaches only the model, its tools' package registries and the hosts you give secrets to.` |
| `locked` | reads the project, changes nothing; Claude Code's Bash runs no command, not even git | `Reads the project and changes nothing; runs no command, not even git. For agents that review or report.` |

- `<tools>` is the runtime's `strands_box.tools`, `git` by default. Each
  tool runs project code with more reach than the agent [documented], so
  none is added unasked.
- After `create`, the daemon owns three parts of the profile's
  `profile.toml` and rewrites them before every turn: the model pack in
  `packs`; one `[egress.sa-<n>]` table per inject route (its
  `destinations`, `secret.ref = "env://NAME"` and its placement); and one
  `[agent.env]` entry per plain route (`NAME = { from = "env:NAME" }`
  [documented]). The file holds a variable's name and never a value.
  Nothing else of the file is touched. So a change of the runtime's
  sign-in or routes applies at the agent's next turn.
- A profile that cannot be made answers 502 `sandbox_setup_failed`: `Strands
  Box could not set up this agent: LINE.` (box's error line, masked, at
  most 200 characters).

**Where the project folder must be.** Box refuses its project when it is
the home folder [documented] or under `/tmp` (`H0401` [seen]). The daemon
refuses both before box runs, `sandbox_folder_refused`: `Strands Box cannot
guard a folder under /tmp or the home folder itself. Move the repository,
or choose no sandbox.` A worktree lives under the daemon's home, which is
neither.

**A worktree's git folder.** A worktree's `.git` is a file pointing into
the repository's own git folder, outside the project. To commit, git in
the box must write that folder's `objects`, `refs` and `logs` and its own
`worktrees/<name>`. The profile grants exactly those (an
`[agent.filesystem]` write grant and the tool's own), and keeps the folder's
`hooks`, `config` and every other worktree's entry unwritable by any process
in the box (`[filesystem] deny_write` [documented]). The B4 design refused
this folder inside a container (its approach A) because an agent that can
write `hooks` or `config` runs code as the owner later; here those two stay
closed, and the agent could already write them today without a sandbox.
This has not been run (R-B1): if it cannot be done this narrowly, Strands
Box guards folder agents only until it can, and the app says so.

**A turn.** `TurnPlace::Sandboxed`, working folder the agent's folder:

```
box run sa-<id12> --no-banner -- <the program's args>
```

- The program's arguments are `build_args`'s without
  `--dangerously-skip-permissions`: the profile's `agent.skip-permissions`
  gives it [seen].
- The prompt goes on stdin; stdout holds only the program's stream-json;
  the exit status is the program's [seen].
- **stderr**: a line beginning `box:` or `strands-box:` is box's. The first
  `box:` line names the run's box ID, which the adapter keeps. A line of
  box's with the severity `error` (`box: error:`, `strands-box:
  error[CODE]`) becomes the failure's sentence, masked, a path under the
  user's home shown as `~/…`, cut to 300 characters. Every other line of
  box's (grant notes naming host paths) is dropped: never kept, published
  or logged. The program's own lines go to the tail as today.
- **Stopping a turn**: TERM to the group, KILL after 10 seconds
  (`SANDBOX_STOP_GRACE`), not the runner's 2: box took up to 4 seconds to
  end the program inside [seen].

**After the turn**: `box runs history <box ID> --format json` (at most 20
seconds; the ID from stderr, else the newest of `box runs list sa-<id12>
--format json`, since one agent runs one turn at a time), kept as the
turn's record ("The record"), then `box profile clean sa-<id12> --box-id
<box ID> --no-ask`, so box's own copy does not pile up [documented]. A
record that cannot be read is kept as `unreadable` with its sentence and
the box is left for the sweep; the turn's outcome does not change.

**Resume, restart, close.** Claude Code's sessions are in the profile's
storage, so a second turn's `--resume` finds the first's (R-B2). A restart
marks the agent `Dead` as today, and its next message resumes. Closing the
agent runs `box profile delete sa-<id12> --no-ask` (its boxes and storage
[documented]); one that fails is logged by agent id and left to the sweep.
**The start-up sweep** (only when a Strands Box agent exists) deletes
profiles under `<home>/box/profiles/` whose agent is closed or has no row,
and cleans boxes of live agents whose records were kept.

**What Strands Box does not cover** (the guide and the app say these):

- The agent's own file tools (read, edit, write) reach every file the
  profile grants, and box's file rules do not decide them; the record does
  not show them. A refusal by the operating system's sandbox is not in the
  record either [documented].
- The agent can write files in its folder that run later outside the box:
  `.envrc`, `.vscode/`, package scripts, build files, the repository's
  `.claude/settings.json` [documented]. Read a sandboxed agent's changes
  before running anything in them.
- A server the agent starts cannot listen, even on `127.0.0.1`
  [documented]: tests that start a server fail inside a box.
- Its record is a plain file, not tamper-proof [documented].

### Docker Sandboxes

**Its sandbox.** One per agent, named `sa-<h6>-<id12>` (`<h6>`: the first
6 hex digits of the SHA-256 of the daemon's home path, so two daemons of
one user never sweep each other's). Made when the agent is made, outside
the agent-creation lock:

```
sbx --no-input create --name sa-<h6>-<id12> --skills=off --clone claude <repo folder>   (worktree)
sbx --no-input create --name sa-<h6>-<id12> --skills=off claude <the folder>           (folder)
```

- `--skills=off` leaves out sbx's skills store shared by sandboxes
  [documented].
- **worktree**: no host worktree is made; `worktree_path` is the empty
  `<home>/sandboxes/<agent id>/`, the folder the host's `sbx exec` runs
  in. The daemon resolves the agent's base to a commit on this computer
  and makes the agent's branch `agent/<name>` here, at that commit, with
  B4's rule for a branch name already taken (call 27). The agent's
  `sandbox_json` records that commit as the first "last fetch", so the
  first turn's move ("The way the work comes back") is a move like any
  other. Then (with the sandbox started, below) the clone switches to the
  same branch at the same commit: `sbx exec -w <the repository's path> <n>
  -- git switch -c <branch> <commit>`, after `git fetch /run/sandbox/source
  <commit>` there if the clone lacks it. Which branches `--clone` brings is
  not documented (R-S8); this way needs none of them.
- **folder**: it works in place, as its isolation means (call 28). sbx
  mounts the folder at its own path, read-write, also when it is a git
  repository whose `.git` is a folder inside it: git then works in the
  mount, and R-S11 confirms that a commit made inside shows on this
  computer. A folder whose `.git` is a file (a linked worktree, whose git
  folder is outside the mount) is refused at creation,
  `sandbox_folder_refused`: `Docker Sandboxes cannot guard this folder: it
  is a linked worktree, whose git folder is outside it. Choose the
  worktree isolation for this repository.` The folder claim keeps the
  folder to one agent at a time.
- The first create pulls the kit's image (about 380 MB, 17 s [seen]); the
  app says the first agent takes longer.
- A create that fails answers 502 `sandbox_setup_failed` with sbx's last
  error line (its stderr carries progress [seen]), masked, at most 200
  characters; whatever was made is removed (`sbx rm --force`). When the
  create or the clone's switch fails, the branch made here at creation is
  deleted too, under the repository's lock: it holds only the base commit
  (call 27).

**The network preset** is the person's [anti-goal]: `needs_policy` says
how to set it. The guide explains the three presets (Open: every host;
Balanced: a default deny with AI providers, package managers, code hosts
and registries allowed; Locked Down: only what kits allow [documented]) and
recommends Balanced. A host that no rule allows under Balanced is refused at
once and leaves an approval request [documented]; the agent reads
`Approval required for HOST`, the turn's record shows the host as blocked,
and the app's record view says: `Blocked: no rule allows it. To allow it
for this agent, run in a terminal: sbx policy allow network --sandbox NAME
HOST.` Answering it from the app is a later step.

**A turn** (`TurnPlace::Sandboxed`):

1. *Before*: the sandbox is started and kept running (`sbx run -d --name
   <n>` [documented]: it starts the sandbox, returns, and keeps it running
   until stopped); the model's key is set for this sandbox (`sbx secret set
   anthropic --sandbox <n>`, the value on stdin [seen]). A start or a key
   that fails refuses the turn with its sentence; no turn runs on the
   person's own global secret. Each inject route's custom secret is set
   likewise (`set-custom`, "Secrets") only once R-S10 is made (call 26);
   until then, and whenever sbx refuses `set-custom` or lacks it, the
   route's variable is held back and shown as call 9 says, and the turn
   runs without it: never a refused turn.
2. *The turn*. The host's `sbx exec` runs in `worktree_path`; inside, the
   agent works at the repository's path (worktree: the clone sits at the
   repository's host path in the VM [seen]) or at the folder (folder: it
   is mounted at its own path), given with `-w` (sbx's `--workdir`
   [documented]; without it an exec starts in the primary workspace
   [documented]; R-S8 and R-S1 run it) to every `sbx exec` (each turn,
   and the git commands at creation and close), so the next turn's
   `--resume` finds the session by the same folder (call 23):
   ```
   sbx exec -i -w <the repository's path or the folder> -e ANTHROPIC_API_KEY=<stand-in> [-e NAME …] <n> -- claude <the program's args>
   ```
   `<stand-in>` is a constant of the daemon shaped like a key, never a
   secret [seen: without it the program saw no key]. Each `plain` route is
   `-e NAME` with no value, which sbx copies from its own environment
   [documented for `run` and `create`; R-S1 for `exec`]. An inject route
   in use adds `-e NAME=<its stand-in>` only if R-S10 shows that sbx does
   not give the name a stand-in itself. The prompt goes on
   stdin; stdout is the program's stream-json; the exit status is the
   program's [seen]. 125: `Docker Sandboxes could not run the agent: LINE.`
   (sbx's stderr, masked); 127: `This agent's sandbox has no claude. Close
   the agent and make a new one.` [documented].
3. *After*, however the turn ended: for a worktree agent, the branch is
   fetched ("The way the work comes back"); the record is read (`sbx policy
   log <n> --json --limit 0`); the secrets set in step 1 are removed (`sbx
   secret rm … --sandbox <n>`); the sandbox is stopped (`sbx stop <n>`).
   The turn's slot in the limits is released only then.

- **Stopping a turn**: TERM to the `sbx exec` client's group, KILL after
  10 seconds (`SANDBOX_STOP_GRACE`; the program ended within 4 [seen]),
  then the after-steps, whose `sbx stop` stops the VM for certain. When the
  daemon itself is stopping, `sbx stop` runs at once and the fetch waits
  for the agent's next turn.
- **Concurrency**: one agent per sandbox, one turn at a time per agent, so
  never two execs in one sandbox. Two agents of one repository have two
  sandboxes, each with its remote in the one `.git/config`. A Docker
  Sandboxes worktree agent takes no folder claim, so it may also work
  beside a folder agent of the same repository, as B4's worktree agents
  may (call 29). **One lock per repository** covers every writer of the
  repository's `.git/config` and refs: B4's worktree creation and removal,
  and sbx's create, start (sbx rewrites that file when a sandbox starts
  [documented]), fetch, branch move and rm, the branch made at creation
  included. Plan 3 adds it, keyed by the repository's own git folder, and
  B4's worktree creation and removal take it: `repo_coord` today has one
  lock for every repository's changes (`with_repo_lock`) and the
  agent-creation lock, and holding either across a VM's start would make
  every other repository wait.
- **Resume and restart**: Claude Code's session is in the sandbox's VM,
  kept across stops [documented], so the next turn's `--resume` finds it
  (R-S1). A restart marks the agent `Dead` as today.
- **The start-up sweep** (only when a Docker Sandboxes agent exists): `sbx
  ls --json`, then for each sandbox with this daemon's prefix: `sbx rm
  --force` when its agent is closed or has no row, `sbx stop` when it is
  running; and secrets scoped to this daemon's sandboxes are removed. Until
  R-S6 the sweep reads no `sbx secret ls` (call 25): it runs `sbx secret
  rm … --sandbox <n>` for each secret a turn of that sandbox sets, and a
  refusal because nothing was there (a removal of nothing fails
  [documented]) is no error.

**Closing the agent.** For a worktree agent the daemon starts the sandbox,
fetches the branch one last time ("The way the work comes back"), and asks
the clone `git status --porcelain` and `git rev-parse HEAD` (20 seconds at
most). Two things answer 409 `undelivered_work` (B4's code), unless the
close body says `discard_undelivered`:

- changes that are not committed: `This agent's sandbox holds changes that
  are not committed, and they are lost when it is closed. Send it a message
  to commit them, or close it and discard them.`;
- a clone whose branch head is not where this computer's branch now points
  (the last fetch failed or was refused): `This agent's sandbox holds
  commits that are not on this computer's agent/mercury-1a2b3c4d. They are
  under sandbox-NAME/agent/mercury-1a2b3c4d until the sandbox is removed.
  Close it and discard them only if you do not need them.`

Then it runs `sbx rm --force <n>`, which removes the VM, its scoped secrets
[seen] and its remote from the repository's `.git/config` [documented]. The
agent's branch stays on this computer. A folder agent's sandbox is removed
with nothing to ask.

### The way the work comes back

- **Strands Box**: the work is in the agent's folder or host worktree, as
  without a sandbox. Its branch is a branch of this computer.
- **Docker Sandboxes, folder**: the work is in the folder itself, mounted,
  so nothing comes back: a commit made inside is a commit of this
  computer's repository (R-S11 confirms it; call 28).
- **Docker Sandboxes, worktree**: after every turn the daemon runs, in the
  host repository, `git fetch sandbox-<n>`, which brings the sandbox's
  branches under `sandbox-<n>/` (the remote's own fetch specs [seen]), and
  then moves this computer's branch `agent/<name>` (made here at creation,
  at the base commit), which no host worktree checks out, to the
  sandbox's. The fetch and the move hold the repository's lock
  ("Concurrency"):
  - when this computer's branch is still where the daemon's last fetch left
    it (that commit is kept in the agent's `sandbox_json`, not sent on the
    wire; before the first turn, the base commit) and no folder here has it
    checked out (`git worktree list`), it
    is moved to the sandbox's head **even when that is not a
    fast-forward**: the agent amended or rebased its own commits, and
    nobody else moved the branch. git's reflog of the branch keeps the old
    head;
  - when this computer's branch has moved since (someone committed on it
    here), or a folder here has it checked out, nothing is changed, and the
    agent says so: `This computer's agent/mercury-1a2b3c4d has changed or
    is checked out, so the sandbox's commits were not put on it. They are
    under sandbox-NAME/agent/mercury-1a2b3c4d.`;
  - a fetch that fails is said the same way, with git's last line, masked,
    and is tried again after the next turn and at close.

  So an agent may amend and rebase, and its brief does not forbid it.
  (R-S8 shows the moves, a rebased head included.)
- What `.git/config` gains is sbx's, not the daemon's: one `sandbox-<n>`
  remote per sandbox, with a command git runs to fetch from it [seen],
  gone when the sandbox is removed [documented]. While a sandbox is
  stopped, a `git fetch --all` of the person's in that repository fails on
  its remote [documented]; the guide says so.
- **Nothing is pushed from a sandbox** [my call]. The brief tells a
  sandboxed agent to commit and not to push. The branch is pushed as any
  branch of this computer is: by the owner, or by A3's pull-request
  action. B4's Deliver stays a container's (`needs_container`).

### Secrets and the sign-in of a sandboxed agent

[decision 142, call 4] For a sandboxed agent, every variable
`AgentService::agent_env(program)` resolves is one of four:

| The variable | How it reaches the agent | Strands Box | Docker Sandboxes |
|---|---|---|---|
| The program's sign-in (`ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`) | the tool's model route; the agent sees a stand-in | the model pack's route reads it from box's environment (`env://`) | `sbx secret set anthropic --sandbox <n>`, value on stdin; `-e ANTHROPIC_API_KEY=<stand-in>` |
| A variable with an `inject` route | the tool puts it in a request to the route's hosts; the agent sees a stand-in | an `[egress.sa-<n>]` table, `secret.ref = "env://NAME"`, the value in box's environment | `sbx secret set-custom --sandbox <n> --host H … --env NAME --header X --value-stdin` [documented, experimental in sbx], used only once R-S10 is made and while sbx takes it; otherwise held back and shown, never a refused turn (call 26) |
| A variable with a `plain` route | the agent is given the value, and can read it | `[agent.env] NAME = { from = "env:NAME" }` [documented] | `-e NAME`, no value on the command line |
| Any other | **held back**: not given | | |

- **Held back is never silent.** The agent's status and each turn's record
  list the names held back (`Not given to this sandboxed agent: NAME,
  NAME. Give each a route in Settings to pass it.`). A held-back sign-in
  variable of another program is not listed: it never reached this program
  anyway.
- **Values never touch an argument or a file.** Box reads them from its
  own process environment; sbx from its stdin. A test reads the stand-ins'
  recorded arguments and files and asserts no value is in them.
- **A header box or sbx cannot place** is refused for that tool, at the
  route's save and at a turn: sbx replaces its stand-in only where it
  stands in a named header [documented], so a `basic_auth` route (the
  stand-in is inside base64) is held back from a Docker Sandboxes agent and
  says so.
- **sbx keeps the value in the OS keychain while a turn runs** [my call]:
  it is set before the turn and removed after it, always scoped to the
  agent's sandbox, and removed with the sandbox in any case. This is the
  tool's store, not SmithAgents': the daemon still persists no credential,
  and the architecture's "no operating-system keychain" is about
  SmithAgents' own secrets service. With no scoped secret, sbx would fall
  back to the person's global secret or OAuth login [documented], which
  would break "each runtime uses its own assigned sign-in": so a turn whose
  set fails does not run.
- **Masking** is unchanged: the masker is built from the same resolved
  environment, so a value that a program prints anyway (it cannot, holding
  a stand-in) is masked, and the stand-ins are not secrets.

**The sign-in.** Neither tool reaches A2's `own_folder` or the machine's
own login: box gives Claude Code a folder of its own in the profile's
storage; sbx runs Claude Code in a VM. So a sandboxed agent's sign-in must
be a variable, as a container agent's is. Without one, creation and every
turn are refused `sandbox_sign_in_needs_variable`: `Claude Code's sign-in on
this runtime is kept in a folder or in the machine's own login, which a
sandbox cannot use. Add ANTHROPIC_API_KEY to [agent_env] in secrets.toml
(or, for Strands Box, CLAUDE_CODE_OAUTH_TOKEN, which claude setup-token
prints).`

| Sign-in | Strands Box | Docker Sandboxes |
|---|---|---|
| An API key (`ANTHROPIC_API_KEY`) | **first**: `@box/anthropic` [seen with an invented key] | **first**: the `anthropic` service [seen with an invented key; a real key's success is R-S1] |
| A subscription token (`CLAUDE_CODE_OAUTH_TOKEN`, from `claude setup-token`) | `@box/claude-subscription` [documented]; offered with plan 2, said "not yet tried with a real key" until R-B3 shows it on the installed box (call 25). The pack adds the token to every request to `api.anthropic.com` from any program in the box [documented]: the guide says so. | not offered: sbx's subscription sign-in is `/login` inside Claude Code, by hand [documented]. A custom secret on `CLAUDE_CODE_OAUTH_TOKEN` might stand in (R-S7); until then `sandbox_sign_in_needs_variable` names the API key only. |
| Bedrock, Vertex and the rest | later (box has `@box/bedrock`) | later |

A runtime's sign-in is its own [owner, 2026-11-28]: a sandboxed agent
uses its daemon's assignment for Claude Code, carried by the tool. A2's
assignment, when built, sharpens the sentence above; this part does not
need A2.

### The record of a turn

[decision 142, call 3] After each sandboxed turn, however it ended, the
daemon reads the tool's record and keeps one row of `sandbox_records`.

**What is read.**

- Strands Box: the turn's box, whole (`box runs history <box ID> --format
  json`): one entry per decision with `time`, `result`, `enforced`,
  `action`, `resource`, `rule`, `reason` [seen]. The words seen: results
  `installed` and `permit`, actions `policy`, `net:connect` and
  `http:request`; documented: the result `deny` and the actions
  `shell:exec`, `fs:read` and `fs:write`. The word for an MCP call is not
  documented (R-B2). The daemon keeps every entry whatever its words, and
  counts an action word it does not know under its own name.
- Docker Sandboxes: `sbx policy log <n> --json --limit 0` gives totals per
  host since the sandbox was made [seen]. The turn's entries are the
  differences from the totals kept after the agent's previous turn
  (`totals_json`): each host whose count rose, with the rise as this turn's
  count, `allowed` or `blocked`, `proxy_type`, `rule`, `reason`. The first
  turn's previous totals are none. If a total went down (the tool's log was
  reset), the turn's entries are the totals themselves and the summary
  says `Counted since this sandbox was made, not for this turn alone.`

**How it is kept.**

- `summary_json`: the counts of the whole read, by result and by action
  (Strands Box) or hosts allowed and blocked (Docker Sandboxes); the names
  held back; `truncated`.
- `entries_json`: the entries, every denied or blocked one first, then the
  rest in time order, at most 5,000; the summary's counts always cover all
  of them. The tool's JSON is read up to 16 MiB in 20 seconds; more, or
  slower, is `unreadable` with its sentence.
- **Masking**: every string of every entry goes through the turn's masker
  (as program output does), and a path under the user's home is written
  `~/…`. Nothing of a record reaches the daemon's log or the app's: the
  log line is the agent id, the provider, the state and the counts.
- **Retention**: 90 days after the turn ends [my call], pruned when the
  daemon starts and once a day; kept after the agent is closed (a record
  matters most then). Export is later [decision 142].
- **Routes**: `GET /v1/agents/{id}/sandbox-records?before=<id>&limit=<n>`
  (newest first, at most 100: each row's id, `message_id`, provider, times,
  state and summary) and `GET /v1/agents/{id}/sandbox-records/{record}`
  (that row with its entries). The row is written before the turn's end is
  published, so a client reads it with the turn; no new event.

**What each tool records, and does not** (the app's words, built from the
manifest's `records`):

- Strands Box: `Strands Box recorded the commands the agent ran, the files
  those commands touched, the hosts it reached and its MCP tool calls. It
  does not record the agent's own file reads and edits. Its record is a
  plain file on this computer, not tamper-proof.`
- Docker Sandboxes: `Docker Sandboxes recorded the hosts the agent's sandbox
  reached, counted per host. It does not record commands, files, or the
  paths of requests.`

### When a sandbox cannot run

- **At creation**: first, a sandbox named for a container agent is the
  400 `sandbox_not_for_container`, never queued (a container agent that
  only the default would have sandboxed takes none, with no error). Then
  the provider must be `ready` (`sandbox_unavailable`, with its state's
  sentence), honoured and enabled (`Strands Box is turned off in
  Plugins.`), guard the agent's isolation (its `guards`), wrap its
  program, and the sign-in must be a
  variable; then each tool's folder rule (Strands Box: `/tmp` and the home
  folder; Docker Sandboxes: a folder whose `.git` is a file), then the
  profile or the sandbox is made. Each of these is a 409 with its code and
  sentence, checked in that order, before anything is made.
- **At a turn**: the same checks, then `before_turn`. A refused turn keeps
  the message as every refused turn does and starts nothing.
- **Never unsandboxed.** No path from a sandboxed agent to a host turn
  exists: `TurnPlace` is chosen from the agent's record, and the record's
  `sandbox` never changes.
- **An intent** whose agent would be sandboxed and cannot be made has a
  start error with the same sentence (B4's mechanism), retried by the queue
  as its other start errors are. It is never started without its sandbox.
- **The default changed, or a tool removed**: agents keep their sandbox;
  their turns are refused until the tool is back. Closing such an agent
  still works: a removal the tool cannot answer is logged by agent id and
  left to the sweep.
- **A remote runtime** checks its own machine: Strands Box runs on Linux;
  Docker Sandboxes needs Ubuntu 24.04 and KVM, which a cloud machine without
  nested virtualisation lacks, and says so.

### The brief

`brief::compose`'s place (B4: `Folder`, `Worktree`, `Container`) gains the
sandbox. A sandboxed agent's append keeps its isolation's sentence, without
"open the pull request", and adds:

> You run in a sandbox: some commands and hosts are refused. When one is,
> say so and go on another way; do not retry it. Commit your work on the
> current branch. Do not push and do not open a pull request: the owner
> does that from their computer.

A Docker Sandboxes worktree agent's first sentence, in place of the
worktree's, names the repository's path, where the clone sits in the
sandbox and where `-w` starts each turn (call 23):

> Work only in this folder, /path/to/alpha (in its sandbox), a copy of the
> repository made for you. Your branch is copied back to the owner's
> computer after each turn.

**The "Depends on" line.** Today's (`REBASE_ON_DEPENDENCIES`, `brief.rs`)
tells a worktree agent to fetch the remote and rebase onto its default
branch. A sandbox holds no credential for the remote (a box has no `ssh`
and no token for `github.com` unless a route gives one; a Docker Sandboxes
clone's `origin` is the host's remote, with none), so a sandboxed worktree
agent gets this in its place:

> Do not fetch or pull: this sandbox has no credential for the remote.
> Your branch started from the repository as it was on the owner's
> computer when you were made, so the work of these dependencies is here
> only if it was there then. If it is not, say so.

A sandboxed folder agent keeps `DEPENDENCIES_IN_PLACE` as it is.

### Intents and the queue

- An intent's agent takes the runtime's default sandbox, beside its
  default isolation, when that isolation is a folder or a worktree (B4's
  exception, an intent from a branch of this computer, stays a worktree,
  and may be sandboxed). With `container` as the default isolation, an
  intent's agent is a container agent without a sandbox, and that is no
  start error (call 24).
- A sandboxed turn is one turn in flight for "Agents working at once" and
  the token usage, read from the same stream-json. Its slot is held until
  the after-steps end.
- The polish pass is never sandboxed [my call]: it reads the repository
  with read-only tools, as in the B4 design.
- Limits stay each daemon's. A Strands Box turn is a process of this
  computer, so the machine's readings see it. Whether they see a Docker
  Sandboxes VM's use is R-S2's to say; the guide says what it finds.

### The app

- **Settings, "Agent defaults", the Isolation group** (B4's plan 3) gains
  **Sandbox**, saved with the rest of the record through
  `DefaultsCoordinator`:
  - A radio **None** (selected first) / **Strands Box** / **Docker
    Sandboxes**, with the help `A sandbox limits what an agent's program
    can reach, keeps its secrets out of its hands, and records what it
    did. The agent still works in its folder or worktree. An agent in a
    container takes no sandbox: its container keeps it apart.`
  - When a sandbox and `container` are both defaults, a note under the
    radio (call 24): `This sandbox applies to folder and worktree agents
    only. New agents here are made in a container, which keeps them apart
    already.`
  - For each tool: its state's sentence with its mark and **Check**, its
    warnings, a link to `install_url`, and what its record holds (the
    sentence above). Until the tool's owner's-word runs are made (R-B2 and
    R-B3; R-S1 and R-S7), beside its sign-in: `Not yet tried with a real
    key.` (call 25). The text goes with the change that records the run.
  - For Strands Box: **Policy** Open / Scoped / Locked with the help texts
    above, and **Tools** (checkboxes of box's tool packs, `git` first).
  - For Docker Sandboxes: `The first agent downloads its image (about 380
    MB). Its network preset is yours, set in a terminal.`
  - **Secrets for sandboxed agents**: each `[agent_env]` name with its way
    in (`Sign-in, through the tool`, `Sent to HOSTS`, `Given as it is`,
    `Held back`) and an editor for its route (hosts, header; or "give it
    as it is", with `The agent can read this value.`).
- **New agent**'s picker (B4's entries) gains, for a repository when a
  sandbox tool is not `unknown` or is the default: `<name> in Strands Box`,
  `<name> in Docker Sandboxes`, and `<name> without a sandbox` when the
  default has one, each with the runtime's default isolation. A choice the
  tool cannot meet is still offered; its refusal is shown. When the default
  isolation is `container`, these entries are not shown: a container agent
  takes no sandbox, and naming one is the 400 (call 24).
- **Agent rows and the chat header**: a mark **Strands Box** or **Docker
  Sandboxes**. A Docker Sandboxes worktree agent shows its branch and the
  repository's path with "(in its sandbox)" (call 23).
- **Each turn of a sandboxed agent** ends with one line: `Strands Box: 31
  allowed, 2 denied.` or `Docker Sandboxes: 3 hosts, 1 blocked.`, or `The
  sandbox's record of this turn could not be read: SENTENCE`. It opens the
  full list: time, result, action, what (`resource` or host), rule,
  reason; a filter **Denied only**; above it the tool's sentence of what it
  records, the names held back, and `truncated`'s note. For Docker
  Sandboxes a blocked host carries the terminal command above.
- **After a Docker Sandboxes worktree turn**: `Its branch agent/mercury-1a2b3c4d
  is on this computer.` or the fetch's sentence.
- **Closing** a sandboxed agent adds: `Its Strands Box profile is removed;
  SmithAgents keeps the records.` or `Its sandbox is removed, with any change
  it did not commit. Its branch stays on this computer.` and, on
  `undelivered_work`, **Close and discard**.
- **The New Workspace form** asks nothing of sandboxes [my call]: the tools
  are often not installed when a runtime is set up, and the choice sits
  with their states in Settings.

### What the guides say

A new `docs/sandboxes.md`: what a sandbox adds to an isolation; each tool's
machines, install steps (as text) and setup (Docker sign-in, the preset);
the sign-ins each supports, which are not yet tried with a real key (call
25), and why A2's own folder cannot reach them; the routes and what "held
back" means, Docker Sandboxes' inject routes included (held back until
R-S10, call 26); that a Docker Sandboxes folder agent works in the folder
itself and a linked worktree's folder is refused (call 28); the record,
each tool's sentence of what
it holds and does not, retention; "What Strands Box does not cover"; the
`sandbox-<n>` remotes and `git fetch --all`; that nothing is pushed from a
sandbox; and "Real runs needed". `docs/isolation.md` (B4) gets a paragraph
and a link; `docs/agent-programs.md` gets "Claude Code alone runs in a
sandbox".

## Security notes

- A sandbox narrows what a program led astray can do; it is not a reason
  to trust its work. Its changes are read before anything in them runs.
- Strands Box: the program reaches its folder, its profile's storage and,
  for a worktree, the narrow git grant; hosts as its policy says. Docker
  Sandboxes: the program has root in its own VM, reaches its own clone (or
  the mounted folder) and the hosts the person's preset allows; never the
  host's Docker or other folders [documented]. A Docker Sandboxes folder
  agent can write its repository's `.git`, `hooks` and `config` included,
  as a folder agent without a sandbox can (call 28); the worktree
  isolation keeps them out of its reach.
- No credential is in either sandbox: the program holds stand-ins
  (secrets of `plain` routes excepted, by the person's choice, said where
  it is made).
- The push credential is never given to a sandbox (nothing is pushed from
  one), and no host SSH agent is forwarded (sbx's client gets no
  `SSH_AUTH_SOCK`; a fixed socket set by the person is a warning).
- The tools' telemetry is off for every run the daemon starts
  (`BOX_TELEMETRY=0 DO_NOT_TRACK=1` [seen], `SBX_NO_TELEMETRY=1`
  [documented]); sbx's own background service keeps the person's setting,
  which the guide says how to change.
- Logs and messages: agent ids, provider words, states, exit statuses and
  counts; never an argument value, an environment value, a record entry, a
  tool's stderr, a home path or a profile's text.

## How it is tested (no tool, no program, no network)

- **`fake-box` and `fake-sbx`**, stand-ins given by `--box-bin` and
  `--sbx-bin`, written by `smithagents_test_support::shell_script` or
  copied from committed doubles that carry the guard line (a `#!` first
  line, and within the first five lines one line holding both
  `STAND_IN_WARM_UP` and `exit`, as `stand_in_text` writes it), and warmed
  only through the shared `warm`: never a private warm-up, never a
  `Command::new` of a stand-in with `STAND_IN_WARM_UP` set, never
  `env_clear` around one.
  - Each records its calls to a file (the argument list as one JSON line,
    the **names** of its environment's variables, and whether stdin held
    anything, never a value), answers its version by a variable, and
    exits as told (`FAKE_BOX_EXIT`, `FAKE_SBX_EXIT`: 1, 2, 125, 127, 143).
  - `fake-box`: `profile create|delete|clean`, `runs list`, `runs history`
    (prints a fixture array made from the real run's shapes, sanitised:
    placeholder paths, invented box IDs), and `run`, which prints `box:
    running profile … box ID b-0000000000000001` and a few `strands-box:
    note[…]` lines naming `/path/to/…` on stderr, then runs the existing
    `fake-claude` in the folder, passing stdin and stdout through.
  - `fake-sbx`: `create` (with `--clone`: makes a folder under
    `FAKE_SBX_ROOT` for the clone, a real `git clone` of the local
    repository, and writes the `sandbox-<n>` remote into the repository's
    `.git/config` as a file path, so the daemon's real `git fetch` stays on
    this computer; without it: records the folder, which `exec` then uses
    in place), `run -d`, `stop`, `rm` (removes the remote), `exec -i`
    (records its `-w` and runs `fake-claude` or `git` in the clone, or in
    the folder for a folder sandbox; fails loudly when `-w` is missing or
    an `-e` holds a value other than a stand-in), `secret set|set-custom|rm`
    (reads stdin, records only that a value came; `set-custom` and what it
    gives `exec` follow R-S10's shape, and `FAKE_SBX_NO_SET_CUSTOM` makes it
    an unknown command), `policy log --json` (fixtures in the shape seen,
    with counts that rise between turns), `diagnose --format json`, `ls
    --json`. Until R-S6, a test asserts `secret ls` is never run.
- **Unit tests**: the manifest's `[provides.isolation]` and every rule and
  `not_honoured` sentence; the embedded manifests load and say
  `provides: ["isolation"]`; `SandboxSettings` and the agent's `sandbox`
  round trips and defaults; the settings' refusals; the argument builders
  (exact lists: box's create, run, history, clean, delete; sbx's create,
  run -d, exec, secret, policy log, stop, rm), with no value and no home
  path; `BOX_ENV_ALLOWLIST` and `SBX_ENV_ALLOWLIST` (an ambient
  `SSH_AUTH_SOCK`, `DOCKER_PASSWORD` or `AWS_SECRET_ACCESS_KEY` never
  reaches a tool); the route table's four outcomes per tool; the stderr
  sorter (box's lines dropped, its error kept, masked); the record's
  readers, the 5,000 cap, denied first, and sbx's differences (rise, first
  turn, reset); the machine reading as a function of its inputs; each state
  and sentence; `works_on_host()` for every isolation and sandbox; the
  refusals at creation in their order; the default sandbox taken by a
  folder or worktree agent and not by a container agent; the Settings
  note and the "not yet tried" text as view models.
- **Integration tests** (the daemon through its routes, with the
  stand-ins): a Strands Box folder agent and worktree agent are made
  (profile created with the exact options), a turn streams, saves a
  session and keeps a record, a second turn resumes, closing deletes the
  profile; a Docker Sandboxes worktree agent is made (its branch made here
  at the base commit, a taken name following B4's rule; create; the same
  branch in the clone), each exec has the repository's path as `-w`, it
  works beside a folder agent of the same repository, two agents' creates
  and fetches on one repository wait for its lock, a turn's commit reaches
  this computer's branch, an amended head
  replaces it, a branch moved here (or checked out here) is left alone and
  said, the record's second turn holds only the rise, closing with
  uncommitted changes or with commits this computer lacks is
  `undelivered_work` and discards when told; a stopped turn sends TERM then
  the after-steps (`sbx stop`
  last); a restart marks the agent `Dead` and the next message resumes; the
  sweeps remove what a closed agent left; an unavailable tool refuses
  creation, a turn and an intent's start, and nothing runs on the host; a
  container agent asked for a sandbox is refused 400 and nothing is made
  or queued, while with `container` and a sandbox both defaults a new
  agent and an intent's agent are containers without a sandbox and no
  error; a Docker Sandboxes folder agent on a repository whose `.git` is a
  folder commits in place, and one on a linked worktree is refused
  `sandbox_folder_refused`; an inject route on Docker Sandboxes with
  `set-custom` unknown is held back and shown, and the turn runs.
- **No value leaks**: a test gives the environment a recognisable secret,
  as a sign-in, an inject route and a plain route, and asserts that the
  stand-ins' recorded arguments, the profile file, the daemon's log, every
  answer, every stored message and every record hold it nowhere but where
  a plain route was asked for (the program's own environment), with the
  masker on.
- **The guard** (beside the program and engine guards): under cargo
  `SMITHAGENTS_NO_SANDBOX_LOOKUP=1`; a daemon started without the flags
  finds `guarded`; a canary `box` and `sbx` first on `PATH`, each writing a
  file when run, are never run; a daemon with no sandboxed agent and no
  sandbox default calls neither stand-in at start (their logs stay empty).
  The tripwire is never proved by removing a flag (a daemon without
  `--box-bin` or `--sbx-bin` would look for the real tools, which are
  installed on this computer): a test breaks the stand-in's own answer
  instead.
- **Vocabulary, wire and app**: the daemon's new sentences are read by
  `vocabulary.rs`; `tools/contractgen`'s check and the wire schema test
  pass with the new members; view-model tests cover the Settings part,
  the picker's entries, the marks, the turn's record line and list, and
  the close texts, with no window.

## Real runs needed

Each is the owner's to allow. "Coordinator" means the coordinator may make
it under decision 141 (a scratch folder, its own configuration folders,
`env -i`, an invented key, nothing spent), as the runs of 2026-12-05 were;
"owner's word" means it needs the owner's own yes (a real key or token,
money spent, or a new token made on the owner's account).

| Run | Tool | What it settles | Who |
|---|---|---|---|
| R-B1 | box | A worktree as the project: the narrowest grant that lets git commit in a worktree whose git folder is outside it, with `hooks` and `config` kept unwritable; `git` itself is the box's agent (a profile's `[agent] command`), so no model runs; a local commit only | coordinator |
| R-B2 | box | Two turns of one profile: the second's `--resume` finds the first's session; a denied command's and a denied host's record entries | owner's word (a real key; cents) |
| R-B3 | box | `@box/claude-subscription` on the installed box: a turn on a `claude setup-token` token, and its warnings in `box.log` | owner's word (a new long-lived token) |
| R-B4 | box | Stopping: TERM to the group, then KILL after 10 s, leaves no process; `box profile clean --box-id` refuses a running box | coordinator |
| R-B5 | box | `claude.path` given the product's own mise-installed Claude Code (the program, not the shim) | coordinator |
| R-B6 | box | The daemon's rewrite of `packs`, `[egress.*]` and `[agent.env]` in `profile.toml` is read by the next run; an inject route with each header kind | coordinator |
| R-B7 | box | Box with a `HOME` of the daemon's own: the `cargo` and `npm` tool packs find their toolchains, or which need the person's home | coordinator |
| R-S1 | sbx | A real key: the proxy puts the stored key in place of the stand-in, a turn completes, a second resumes, each with `-w` the repository's path; `exec -e NAME` copies a value from sbx's own environment | owner's word (a real key; cents) |
| R-S2 | sbx | `run -d` before, `stop` after: the time each takes, a fetch while running, the machine readings during a turn | coordinator |
| R-S3 | sbx | A stopped turn: TERM to the client, then `sbx stop`, leaves nothing running in the VM | coordinator |
| R-S4 | sbx | Two sandboxes of one repository at once: both remotes, fetches and starts | coordinator |
| R-S5 | sbx | What a signed-out machine and one with no preset answer, without a terminal, to the version, `diagnose --format json` and `policy ls` (a scratch home stands in for a fresh install) | coordinator |
| R-S6 | sbx | The shape of `sbx secret ls` (a JSON form, or its columns) so only scope and service are read; until it is made, the warning of a global secret is off and no `secret ls` runs | owner's word (the list shows part of each of the owner's own stored secrets) |
| R-S7 | sbx | A subscription token as a custom secret on `CLAUDE_CODE_OAUTH_TOKEN` | owner's word (a new long-lived token) |
| R-S8 | sbx | Which branches `--clone` brings, the base commit's switch (an exec with `-w` the repository's path); the branch moved after a fast-forward and after an amended or rebased head; left alone when it moved here or is checked out | coordinator |
| R-S9 | sbx | `--skills=off`; no SSH agent inside when the client has no `SSH_AUTH_SOCK` | coordinator |
| R-S10 | sbx | Custom secrets: an invented value set with `sbx secret set-custom … --value-stdin`, scoped to a scratch sandbox: what the agent sees, and whether sbx exports the name with its own stand-in or the daemon must pass `-e NAME=<stand-in>`; `fake-sbx` follows its shape | coordinator |
| R-S11 | sbx | A folder sandbox on a git repository whose `.git` is a folder inside it: a commit made inside shows on this computer | coordinator |

**What each run gates** (call 25). Plans 2 and 3 start after their
coordinator runs, as "Suggested split into plans" lists them. R-S6 gates
no plan: the warning of a global secret ships off and reads nothing until
R-S6 shows `sbx secret ls`'s shape. The owner's-word runs (R-B2, R-B3,
R-S1, R-S7) gate acceptance, not merging: a tool's plan merges on its
stand-ins and the coordinator runs, and until its owner's-word runs are
made, the guide and Settings say the tool's sign-in is "not yet tried
with a real key". Nothing else changes, and nothing changes for anyone
who does not choose a sandbox.

## Compatibility

- `PROTOCOL`: `main`'s number plus one when this part's first plan merges.
  `Agent` gains `sandbox`; B4's `IsolationSettings` gains `sandbox`;
  `ProgramsStatus` gains `sandboxes`; `CreateAgentRequest` takes an
  optional `sandbox`; the new routes are the two record reads.
  `tools/contractgen` writes the schema and the TypeScript again and
  `WIRE_SCHEMA_HASH` changes; the golden agents gain `sandbox`. `EventKind`
  is unchanged.
- One state migration (the plan takes the next free number). A daemon
  from before it refuses a database that ran it (decision 19's rule).
- The plugin listing's `provides` may say `isolation`; an older client
  ignores a word it does not know. The two manifests are embedded, so no
  older daemon reads them.
- `secrets.toml` is unchanged: routes are settings.
- Existing agents read `sandbox: null`; the default is none; nothing
  changes until the person chooses.
- Error codes: `sandbox_unavailable`, `sandbox_not_for_container` (400,
  never queued), `sandbox_program_unsupported`, `sandbox_program_unusable`,
  `sandbox_sign_in_needs_variable`, `sandbox_folder_refused` (one code,
  each tool's sentence), `sandbox_setup_failed` (502),
  `invalid_sandbox_settings` (400, the
  defaults' `IntentError` as B4's settings refusal), and B4's
  `undelivered_work` for a Docker Sandboxes agent. All 409 unless said;
  each has a case in `ServiceError::status_and_code` and `logged()`.

## Suggested split into plans

Built in order, each at most twelve tasks, each after the B4 plans it
names. The plans' code meets the lints rules.md lists and never raises the
gate's counted warnings.

1. **Isolation providers and the record** (about 9 tasks, no tool yet).
   `[provides.isolation]` in `plugin-protocol` with its rules and notes;
   the category word and the providers' honouring beside the agent
   providers'; the guard `SMITHAGENTS_NO_SANDBOX_LOOKUP`, the machine
   reading, and the `sandboxes` member of the programs status;
   `SandboxSettings` with its routes and refusals, the agent's `sandbox`,
   the migration, the protocol number, `tools/contractgen` and the golden
   agents; the `SandboxAdapter` seam and `TurnPlace::Sandboxed`; the route
   table and the held-back names; the record's store (cap, mask, retention)
   and its two routes; the creation and turn refusals (a named sandbox for
   a container agent the 400; the default not taken by one), intents'
   start errors, the brief's sandbox sentences. A test adapter stands in
   for a tool. Needs B4 plans 1 and 2 merged.
2. **Strands Box** (about 10 tasks). Its embedded manifest; `--box-bin`,
   `BOX_ENV_ALLOWLIST` and its own `HOME`, the check and its states; the
   profile (create, the three parts rewritten before a turn, delete); the
   folder refusal and the worktree's git grant (as R-B1 finds it); the
   turn, the stderr sorter and the stop grace; reading the record and
   cleaning the box; close and the sweep; `fake-box` and the tests. Needs
   plan 1, and starts after the coordinator runs R-B1, R-B4, R-B5, R-B6
   and R-B7. It merges on its stand-ins; R-B2 and R-B3 gate its
   acceptance, not its merge (call 25).
3. **Docker Sandboxes** (about 11 tasks). Its embedded manifest;
   `--sbx-bin`, `SBX_ENV_ALLOWLIST`, the check (version, machine, sign-in,
   preset, warnings, the global-secret one off); the sandbox (create both
   ways, the branch made here and in the clone, the linked-worktree
   refusal); `works_on_host()` and the rules that read it; the
   per-repository lock, which B4's worktree creation and removal take too;
   the turn (start, secrets in, exec with `-w`, the after-steps, stop); the
   branch's way back; the record's differences; close and
   `undelivered_work`; the sweep; `fake-sbx` and the tests. Needs plan 1
   (not plan 2), and starts after the coordinator runs R-S2, R-S3, R-S5,
   R-S8, R-S10 and R-S11. R-S6 blocks nothing; R-S1 and R-S7 gate its
   acceptance, not its merge (call 25).
4. **The record in the app, Settings and the guides** (about 9 tasks).
   Settings' Sandbox part (states, Check, warnings, the container note,
   "not yet tried with a real key"; Strands Box's policy and tools; the
   routes' editor); New agent's entries; the marks; the turn's
   record line and its full list (Strands Box's view; Docker Sandboxes'
   view); the close texts; `docs/sandboxes.md` and the other guides. Needs
   plan 1, the tool plans whose views it builds (2, 3, or both), and B4's
   plan 3 (its Isolation group and the app's read of the programs status).

For an estimate, one line each: **the provider contract and the record**
(plan 1: about 9 tasks); **Strands Box** (plan 2: about 10 tasks);
**Docker Sandboxes** (plan 3: about 11 tasks); **the app's views and the
guides** (plan 4: about 9 tasks, of which Strands Box's view and Docker
Sandboxes' view are about two each). Plans 2 and 3 can be built side by
side after plan 1, each in its own worktree. Decision 142 counted about
three plans; this is four, since one plan of the contract, a tool and the
record would be well over twelve tasks.

What each needs from parts not built: **A2** nothing (a variable sign-in is
enough; its assignment sharpens one sentence); **A3** nothing to merge, and
its pull-request action takes the branch a sandboxed agent leaves on this
computer; **B2** nothing (a sandbox is per agent, inside whatever runtime);
**B3** nothing (the setting is per daemon); **C1** nothing; **E1** nothing
(agy stays unsupported in a sandbox).

## Left to the builder

- How each tool is asked its version and state (from R-S5 and the version
  line of `box`), and that a `box` found by the lookup is Strands Box's.
- Following a mise shim to the program box can start.
- The exact `profile.toml` keys for a route's placement (box's profile
  reference) and the narrow git grant (from R-B1).
- How the profile and the sandbox are made outside the agent-creation lock
  (as B4 leaves the clone).
- The stand-in constant for sbx's `ANTHROPIC_API_KEY`.
- Time limits of each tool call (the numbers named are limits to keep) and
  where the sandbox service lives (beside `ProgramService` and B4's engine
  service).
- The record list's layout and filter, in the app's voice.

## Calls made for the owner (to verify)

1. **A sandbox is a guard beside the isolation**, a second field
   `sandbox` on the agent; not a fourth isolation, not one shape per tool;
   no sandbox around a `container` agent. Cost if wrong: if the owner
   wants a sandbox as a strategy of its own, the record's field moves into
   `isolation` and the app's two choices become one; the adapters stay.
2. **A Docker Sandboxes agent on a repository with source control is
   `isolation: "worktree"`, its working copy in the sandbox**, told apart
   by `works_on_host()`. Cost if wrong: if "worktree" must mean a folder on
   this computer, it becomes a fourth value or `container`, and every rule
   in the shape table is read again.
3. **Docker Sandboxes clones the host repository** (`--clone`) for a git
   repository and mounts a plain folder directly. Cost if wrong: a
   mountless sandbox cloning from the remote would need a push credential
   inside and lose unpushed work.
4. **Strands Box wraps a worktree in place with a narrow grant on the
   repository's git folder** (`hooks` and `config` closed). Cost if wrong
   (R-B1 finds no narrow grant): Strands Box guards folder agents only
   until one is found.
5. **One Strands Box profile per agent**, in the daemon's own `BOX_HOME`,
   every import off, the policy fixed at creation (Scoped by default),
   tools `git` unless chosen. Cost if wrong: one profile per daemon would
   share sessions, memory and instructions between agents.
6. **A box per turn, cleaned after its record is read.** Cost if wrong:
   rules that count over time (box's `--box-id`) restart at each turn.
7. **A Docker Sandboxes sandbox per agent, running only during a turn and
   its after-steps.** Cost if wrong: a few seconds to start a VM before
   each turn (R-S2 measures it); kept running instead, it holds memory
   between turns.
8. **Nothing is pushed from a sandbox**; a sandboxed agent's branch is on
   this computer, and B4's Deliver stays a container's. For Docker
   Sandboxes the branch is moved to the sandbox's head after each turn,
   even when the agent amended or rebased, unless it moved here or is
   checked out here; closing refuses while the sandbox holds commits this
   computer lacks. Sandboxed agents are told not to fetch (no credential
   for the remote). Cost if wrong: until A3, the owner pushes a sandboxed
   agent's branch by hand; letting agents push means a route for
   `github.com` with a token beside untrusted text.
9. **Every resolved variable is a sign-in, an inject route, a plain route
   or held back, and held-back names are always shown**; routes are
   settings (names and hosts only). Cost if wrong: refusing an agent with
   an unrouted variable instead would stop agents that never needed it.
10. **sbx keeps a key in the OS keychain during a turn**, set before and
    removed after, always scoped to the agent's sandbox. Cost if wrong:
    the architecture's "no operating-system keychain" read as covering
    third-party tools would rule Docker Sandboxes out for keys.
11. **Sign-ins supported first: an API key in both tools**; a subscription
    token in Strands Box once R-B3 shows it; none of A2's own-folder or
    machine logins. Cost if wrong: an owner who signs in only with the
    subscription cannot use Docker Sandboxes until R-S7 succeeds.
12. **SmithAgents never runs `sbx policy init`, `sbx login`, `sbx
    settings`, a global `sbx secret` or `box telemetry`**; the app says
    what to run. Cost if wrong: one more step for the person, once per
    machine.
13. **Records are kept 90 days, at most 5,000 entries per turn (denied
    first), masked, never logged; Docker Sandboxes' per-turn rows are
    differences of its running totals.** Cost if wrong: a longer
    retention is a number; an exact per-turn network log for Docker
    Sandboxes does not exist in the tool.
14. **Claude Code only in a sandbox**; agy and Codex refused with a
    sentence. Cost if wrong: none now (neither tool supports agy; Codex is
    parked).
15. **An agent keeps its sandbox for life.** Cost if wrong: a change would
    have to move a session into or out of a profile or a VM.
16. **The polish pass is never sandboxed.** Cost if wrong: a polish pass
    reads the repository on the host with read-only tools, as today.
17. **The person's global sbx secrets and a fixed SSH agent socket are
    warned of, not refused.** Cost if wrong: a sandboxed agent could use a
    GitHub token the person stored for their own sandboxes.
18. **No sandbox question in the New Workspace form.** Cost if wrong: one
    row added to the form.
19. **Each tool's minimum is the version of the real runs** (Strands Box
    0.3.3, `sbx` 0.55.0). Cost if wrong: an older tool that works is
    refused as too old.
20. **A folder under `/tmp`, or the home folder, is refused before Strands
    Box runs.** Cost if wrong: none: box refuses them itself [seen and
    documented], less clearly.
21. **Box runs with a `HOME` of the daemon's own**, as in the runs, so
    nothing of the person's home is in its reach. Cost if wrong (R-B7):
    tool packs such as `cargo` that read the person's home are not offered
    until a way is found, or box gets the real home with every import off.
22. **Four plans, not three**: the contract and the record, Strands Box,
    Docker Sandboxes, the app. Cost if wrong: none in work; one more plan
    to review than decision 142 counted.

The coordinator ruled calls 23 to 29 on 2026-12-06, after a builder's
check of this design.

23. **A Docker Sandboxes worktree turn runs `sbx exec -w <the repository's
    path>`**, where the clone sits in the VM [seen], so `--resume` finds
    the session by the same folder each turn; the host's client runs in
    `<home>/sandboxes/<agent id>/`; the brief and the app show the
    repository's path with "(in its sandbox)". A folder agent's exec takes
    `-w <the folder>` likewise, and so does every other exec in a sandbox
    [my call, beside the ruling]. Cost if wrong: if sbx starts an exec
    somewhere else, or keys sessions by something other than the folder,
    every turn starts a new session, which R-S1's second turn shows.
24. **A default sandbox applies only to folder and worktree agents.** With
    `container` as the default isolation, a new container agent and an
    intent's agent take no sandbox, with no error; only a request naming a
    sandbox for a container agent is refused, 400
    `sandbox_not_for_container`, never queued; Settings shows a note when
    both defaults are set, and New agent offers no sandbox entries then.
    Cost if wrong: if the owner wants a container default to refuse
    instead, a person with both defaults gets no agents until one is
    changed.
25. **Coordinator runs gate a plan's start; owner's-word runs gate its
    acceptance.** Plans 2 and 3
    start after their coordinator runs (R-S10 and R-S11 join plan 3's);
    R-S6 blocks nothing, and until it is made the global-secret warning is
    off and no `sbx secret ls` runs, the sweep included; the owner's-word
    runs (R-B2, R-B3, R-S1, R-S7) gate acceptance, not merging, and until
    each is made the guide and Settings say "not yet tried with a real
    key". So Strands Box's subscription sign-in ships with plan 2 under
    that text, not after R-B3 (this changes call 11); Docker Sandboxes'
    stays not offered, since R-S7 is to find out whether it works at all.
    Cost if wrong: a person may choose a sign-in that fails at its first
    turn, and a global sbx secret is not warned of until R-S6.
26. **Docker Sandboxes inject routes wait for R-S10**: until it is made,
    and whenever `set-custom` is refused or missing, an inject route's
    variable is held back and shown (call 9's rule), never a refused turn;
    `-e NAME=<stand-in>` is passed only if R-S10 shows sbx does not give
    one; `fake-sbx` follows R-S10's shape. Cost if wrong: an agent that
    needs a token for a host gets none on Docker Sandboxes and says so;
    nothing leaks.
27. **A Docker Sandboxes worktree agent's branch is made on this computer
    at creation**, at the base commit, with B4's rule for a taken name;
    `sandbox_json` records that commit as the first "last fetch", so the
    first turn's move is a move like any other; the clone switches to the
    same branch at the same commit. Cost if wrong: none in safety; the
    branch shows on this computer before the agent's first commit.
28. **A Docker Sandboxes folder agent works in place**: its folder is
    mounted, also when its `.git` is a folder inside it (R-S11 confirms a
    commit shows here); a folder whose `.git` is a file (a linked
    worktree) is refused `sandbox_folder_refused`, pointing to the worktree
    isolation; `works_on_host()` is true for every folder agent. This
    widens call 3's "mounts a plain folder" to any folder agent. Cost if
    wrong: such an agent can write the repository's `hooks` and `config`,
    which run as the owner later, as a folder agent without a sandbox can;
    and if R-S11 finds git does not work in the mount, Docker Sandboxes
    guards a git repository only as a worktree agent, and a folder agent
    with a `.git` folder is refused too.
29. **A Docker Sandboxes worktree agent takes no folder claim**, so it may
    work beside a host folder agent of the same repository, and **one lock
    per repository** covers every writer of its `.git/config` and refs:
    B4's worktree creation and removal, and sbx's create, start, fetch,
    branch move and rm (start added, since sbx rewrites the file then).
    Cost if wrong: a VM's start holds that repository's other writers for
    seconds; none in safety.
