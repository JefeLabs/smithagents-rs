# Agent isolation: folder, worktree or container (Design)

Status: written 2026-12-03 for roadmap part B4; checked again on 2026-12-05
against `main` after the cleanup (`b426656`, merged into the branch as
`1796cb6`): see "After the cleanup of 2026-12-05". Not yet reviewed by the
coordinator or the owner. Branch `feat/agent-isolation`, cut from `main` at
`7c81503`.

Legend: **[owner]** = the owner's own words, with the date. **[my call]** =
decided here; collected at the end under "Calls made for the owner (to
verify)". Where the owner's words and a reading of them differ, both are
given.

## Intent

Every agent today works either in the folder of a repository that has no
source control (**folder**), or in a git worktree of its own on a branch of
its own (**worktree**). Both run the agent program as the owner's operating
system user, on the owner's files, with the owner's tools. An agent that
turns out to be wrong, or one led astray by text in a ticket, can read or
change anything that user can.

The owner asked for a third strategy: the daemon "runs native and launches a
docker for each agent" [owner, 2026-11-28]; "just agent in docker is a
isolation pattern for agent execution and we should have three strategies:
folder|worktree|continer" [owner, 2026-11-29]; "in continer i think should
assume source control since i assume a PR to deliver changes" [owner,
2026-11-29]. This part makes an agent's **isolation** a thing it has, offers
the choice, and builds **container**: the agent program runs inside a
container of its own, on a clone of the repository that lives in the
container, and its work leaves it as a pushed branch for a pull request.

## Goals

- An agent has an isolation, `folder`, `worktree` or `container`, fixed for
  its whole life. Existing agents are `folder` or `worktree` as they are.
- A runtime chooses how new agents on repositories with source control are
  isolated (`worktree` by default, or `container`), and one agent can be
  made with the other.
- A container agent can read and change nothing on the owner's computer: no
  folder of it, no sign-in folder, no credential but the ones it is given.
- Its work comes out as a branch pushed to the repository's remote, by an
  action of the owner's, with the push credential never inside the container
  that runs the agent program.
- Everything a person reads (the app's and the daemon's sentences) says what
  is wrong and what to do. Docker is never installed by SmithAgents.
- It is all tested with no container engine, no real program and no network.

## Non-goals

- A container as a runtime: a container that holds a DAEMON is part B2's
  runtime provider [owner, 2026-11-29]. Here the daemon stays native, outside
  every container [owner, 2026-11-28].
- Changing an agent's isolation after it was made.
- Windows.
- Filtering a container's network. It has the engine's default network,
  because the agent program must reach its model and the repository's host.
- agy and Codex in a container (see "Programs").
- Opening the pull request itself (part A3; see "Delivering").
- A container for a polish pass, for a plugin's command or for the daemon's
  own git calls.
- Starting an agent in a container from a branch that exists only on this
  computer, or from files of this computer (see "What a container is given").
- Installing, starting or upgrading a container engine.
- Podman, Colima and others as named, tested engines (anything that answers
  to the `docker` command line may work; nothing says so).

## Anti-goals

- A folder of the owner's computer mounted into a container; the engine's
  socket mounted into one; a privileged container; the host's network.
- A credential on a command line, in a file the daemon writes, in a log or
  in an error text. The daemon persists no credential [rules].
- The push credential inside the process an agent's program runs in.
- The daemon running `docker` before a container agent exists (structural,
  as the limits are off when no limit is set: a daemon with no container
  agent and no container setting never runs the engine, not at start, not to
  check).
- A silent fall back from `container` to `worktree`: a refusal says why.
- Any test that reaches a real engine, program, host or network.

## Constraints (from what is built)

- **The seam of a turn.** `Programs::run_turn` (`harness/programs.rs`) asks
  `ProgramService::runnable(program)` (`crates/server/src/programs.rs`) for a
  `ProgramRun` (the host's file, its version, the binding's fixed variables,
  default model and sign-in rules), then hands a `TurnRequest`
  (`harness/mod.rs`, whose `cwd` is a host folder and whose `env` is the
  agent's variables) to `ClaudeCodeHarness` (`harness/claude.rs`), which
  builds the command line (the free function `build_args`) and spawns the
  file with `run::command`, `run::spawn` (`harness/run.rs`);
  `run::turn_events` writes the prompt to stdin and feeds each stdout line to
  a parser, a line at most 16 MiB (`MAX_EVENT_LINE_BYTES`) and each stderr
  line at most 64 KiB (`MAX_STDERR_LINE_BYTES`). The runner kills the process
  group when a stream is dropped (`GroupKiller`, `child_env.rs`). A container
  run must be the same pipe: prompt on stdin, events on stdout, so the parser
  and the bounds are unchanged.
- **The environment** of an agent's process is built in one place,
  `child_env::agent_process_env` (the daemon's own variables but plugin
  secrets, then the given ones, then the binding's fixed ones, then the mise
  pair). A given value is exposed only there. The cleanup's allowed lists
  (`crates/plugin-host/src/secrets.rs`: `BASE_ENV_ALLOWLIST`,
  `PLATFORM_ENV_ALLOWLIST`, `GH_ENV_ALLOWLIST`, `PROVIDER_ENV_ALLOWLIST`,
  applied by `set_command_env`) govern what the plugin host runs (a plugin's
  command, a `--version`, mise, a `secrets.toml` command); an agent's own
  process still takes the daemon's environment as step 1 says, so a
  container agent's empty snapshot (below) is a real narrowing.
- **The lookup.** `CommandFinder` (`crates/plugin-host/src/commands.rs`)
  searches the daemon's `PATH`, SmithAgents' own mise shims
  (`<home>/mise/data/shims`), the user's mise shims, `/opt/homebrew/bin`,
  `/usr/local/bin` and `~/.local/bin`, and keeps a file only when every
  folder on the way to it, and on the way to where its links lead, passes
  the folder rule (`is_trusted_dir`, `is_trusted_executable`): owned by root
  or the daemon's user and writable by neither its group nor others, with
  two narrow cases: the user's private group, and, on macOS only, a folder
  writable by the group `admin` or `wheel`, whose members can act as root
  already (`is_admin_group`; decision 130, `fix/folder-rule`). So on a Mac
  `/opt/homebrew/bin`, `/usr/local/bin`, Homebrew's `Cellar` and `Caskroom`,
  and `/Applications` (all `0775` in `admin`) pass; a folder writable by
  `staff` or by others is still passed over, and files are as strict as the
  cleanup made them. A flag's file (`--claude-bin`) is an override: any
  regular executable file, links followed, whoever owns it, since the person
  who started the daemon chose it.
- **The guard.** `.cargo/config.toml` sets `SMITHAGENTS_NO_PROGRAM_LOOKUP=1`
  (and `SMITHAGENTS_NO_MISE_INSTALL=1`) for everything cargo runs; a program
  is found only by its flag (`--claude-bin`, `--agy-bin`, `--codex-bin`,
  `--work-bin`, parsed in `crates/smithagentsd/src/main.rs`; the remote
  subcommands skip them as `WRAPPER_FLAGS` in `remote_ops.rs`). The daemon
  logs `GUARD_NOTICE` once at start; the canary tests are in
  `crates/smithagentsd/tests/daemon_process.rs`. A new program the daemon
  runs needs the same pair: an environment guard and a flag.
- **Agents.** `Agent` (`crates/core/src/agent.rs`) has `worktree_path`,
  `branch: Option<String>` (stored as `''` for none), `harness_session_id`,
  `program`. `works_in_place()` is `branch.is_none()` and is what takes a
  plain folder's claim (`AgentService::reserve_turn`, `service/turn.rs`).
  `create_agent_at` (`service/agents.rs`) runs under the daemon's one
  agent-creation lock (`repo_coord::with_create_lock`), makes the worktree
  and the row, and takes the worktree back when the row cannot be saved
  (`discard_unsaved`); the route calls it through
  `create_agent_with_program`, which checks the program first. A restart
  marks `Working` and `Quiet` agents `Dead`
  (`Store::mark_stale_running_agents_dead`, `store/agents.rs`, called from
  `crates/smithagentsd/src/main.rs`), and a dead agent resumes its session on
  the next message.
- **Intents.** `IntentService::launch_agent` (`intents/execution.rs`)
  composes a brief (`brief::compose(intent, deps, in_place)`, `brief.rs`),
  makes the agent with the intent's program, then sends the first message
  with the environment it resolved once. Feedback intents start from a branch
  that exists on this computer (`base_branch`, `feedback_origin()`).
- **Agent defaults** are one JSON record in `settings`, read with serde
  defaults (`core::intent::AgentDefaults`); adding a field needs no
  migration. Routes `GET` and `PUT /v1/settings/agent-defaults`; the `PUT`
  body is `AgentDefaultsRequest` (`intents/mod.rs`), whose newer members are
  optional (absent keeps what is stored, decision 119), checked by
  `IntentService::put_agent_defaults` (`intents/lifecycle.rs`).
- **Wire.** `smithagents_core::PROTOCOL` is 9 on `main`. Wire types derive
  `schemars::JsonSchema`; `tools/contractgen` writes
  `crates/core/wire-schema.json` and `web/src/generated/wire.ts` (its
  TypeScript `Agent` is written by hand in `build_wire_ts`), and
  `WIRE_SCHEMA_HASH` is built from that schema (`crates/core/build.rs`); the
  golden agents are `crates/server/tests/fixtures/wire_golden.json`.
- **Store.** Two databases: the state, `smithagents.db`
  (`crates/server/migrations/`, `0001` to `0012` on `main`, `0011` and `0012`
  the cleanup's), and the plugin cache, `smithagents-cache.db`
  (`migrations_cache/`). The agents table is the state's. The next numbers
  are given out by decision 127: this part's is `0015`.
- **Secrets.** `AgentService::agent_env(program)` (`service/mod.rs`) gives a
  turn its variables: it asks A1's `AgentEnvSource::agent_env_except`
  (`secrets/agent_env.rs`), another program's sign-in variables left
  unresolved; a pointer is an environment variable's name, a command or a
  provider reference; nothing stores a value. `secrets.toml` holds one table
  per plugin id and `[agent_env]` (`secrets/file.rs`); any other table makes
  the whole file unusable (`[NAME] is not a plugin id`).
- **Limits** are owned by each daemon [owner, 2026-11-28]: an agent's
  container counts against its runtime's daemon (`running_agent_count`
  counts a reserved turn, whatever runs it).
- **The app** (Area 8 cut its state into parts, `crates/app/src/shell_state/`):
  the agent defaults are kept by `IntentsState`, the agents by
  `WorkspaceAgentsState`. Settings' Agent defaults section
  (`views/settings/agent_defaults.rs`) has "Agents working at once" and
  writes the whole record through `DefaultsCoordinator` (shared with the
  limits section), one write at a time. The program rows and the app's read
  of `GET /v1/programs` are E1's sixth plan, not built (the client's
  `programs()` and `check_programs()` are, `crates/client/src/api/programs.rs`).
  New agent (`views/agents/new_agent.rs`) is a button that makes the agent at
  once, or opens a repository picker when there are several; it has no form.
  The New Workspace form (`views/workspaces/form.rs`) asks `Runtime`: `This
  computer` or `Another machine, over SSH` (B3's first plan). A runtime's
  entry in `app-workspaces.json` keeps keys this version does not know.

## Words

An agent's **isolation** (its strategy). **Folder**, **worktree**,
**container**: the names in the app, the guides, the code and the wire
(`folder`, `worktree`, `container`). A **runtime** is where a daemon runs
and is never the container of one agent. "Docker" names the engine only
where a person must act on it. `crates/server/tests/vocabulary.rs` keeps the
word Workspace out of every line of the daemon's and the core's source, so
the daemon's sentences below are read by it; no test reads the guides, whose
words a review checks.

## Approaches considered

**What a container is given of the repository.**

| | Shares the owner's files | Needs network | Host sees the work | Verdict |
|---|---|---|---|---|
| A. The agent's worktree mounted in | yes, and the repository's `.git` too | no | yes | rejected |
| B. A clone the daemon makes on the host, mounted in | its own folder | no | yes | rejected |
| C. A clone made inside the container, kept in a volume | no | to clone and to push | through the engine | **chosen** |

A needs the main repository's `.git` inside the container, because a
worktree's `.git` is a file pointing to it. An agent that can write
`.git/hooks` or `.git/config` there runs code as the owner the next time the
owner runs git. B avoids that but still puts a folder of the owner's home in
reach of a bind mount (on macOS the engine shares the home folder with its
virtual machine, slowly, and file ownership has to be mapped). C shares
nothing, matches the owner's reading "the container holds its own clone and
pushes a branch" (decision 74 of the decisions record), and the cost, that
it starts from what the remote has and not from unpushed local work, is the
meaning of "deliver by pull request".

**How long a container lives.**

- Long-lived container, one `docker exec` per turn: the program's process is
  a child of the engine's daemon; killing the `docker exec` client leaves it
  running (the engine's documented behaviour), so a stopped turn could keep
  working and spending.
- **Chosen: a container per turn, a volume per agent.** `docker run --rm -i
  --name sa-<agent>` for each turn; the work (`/work`) and the program's home
  (`/home/agent`, which holds Claude Code's session) live in two named
  volumes that belong to the agent. Between turns no container runs and no
  resources are held. "A container for each agent" [owner] is read as: each
  agent has its own container identity, volumes and name, and exactly one
  container of it at a time. Giving up a turn is `docker rm -f` of that name,
  which stops the program for certain.

**Who pushes.** The agent (told to push, as a worktree agent is told to open
the pull request) or the daemon. If the agent pushes, the push credential
and the model credential sit in one process that reads untrusted ticket
text. **Chosen: the daemon pushes**, in a separate one-shot container that
holds the push credential for the length of one `git push`. The agent
commits; the owner presses Deliver.

**Where the choice is made.** Per runtime (the owner's first words put it in
a runtime's setup), per repository, or per agent. **Chosen: a runtime default
(Agent defaults) plus an optional override when one agent is made.** A
per-repository setting needs a column and a screen for what the override
already gives, and can be added later without changing the record.

## The design

### The three strategies

| Isolation | For a repository | The agent works in | Branch | Delivers by |
|---|---|---|---|---|
| `folder` | without source control | the repository's own folder, one agent at a time | none | nothing: the files are changed in place |
| `worktree` | with source control | a git worktree under the daemon's home | its own | the agent commits and opens the pull request itself, as today |
| `container` | with source control **and** an https remote | `/work` in a container's volume, a clone | its own | the owner's Deliver pushes the branch |

- Which of `folder` and `worktree` an agent gets still follows from whether
  the repository has source control; it is not a choice [my call: the
  owner's three names stand, and folder-mode's anti-goal, a git repository
  working in place, stays]. The choice is between `worktree` and `container`,
  and only for a repository with source control.
- `Isolation::default()` is `Worktree`. A repository without source control
  asked for `container` is refused `needs_source_control` (existing code).
  `folder` asked for on a repository with source control is refused
  `invalid_isolation` (400): "A folder is for a repository without source
  control."
- An agent keeps its isolation for life. Changing the runtime's default
  changes agents made afterwards only. Closing, resuming after a restart and
  the queue do not change it.
- **Exception, stated once:** an intent that starts from a branch of this
  computer (`base_branch`, or a feedback origin) is always a `worktree`
  agent, whatever the default is, because a container cannot see that
  branch or the files Submit committed to it. [my call]

### Where the choice is kept

`AgentDefaults` (`core::intent`) gains:

```rust
#[serde(default)]
pub isolation: IsolationSettings,

pub struct IsolationSettings {
    /// Isolation of a new agent on a repository with source control.
    #[serde(default)]            // Worktree
    pub default: Isolation,
    #[serde(default)]
    pub container: ContainerSettings,
}

pub struct ContainerSettings {
    /// The image a container runs; `None`: the one SmithAgents builds.
    pub image: Option<String>,
    #[serde(default = "4096")] pub memory_mb: u32,   // 512 to 65536
    #[serde(default = "2.0")]  pub cpus: f32,        // 0.5 to 64, in steps of 0.5
}
```

Each new wire type (`Isolation`, `IsolationSettings`, `ContainerSettings`,
`Delivery`, the engine's status, the Deliver answer, the close body) derives
`schemars::JsonSchema` under the `schema` feature, as `Agent` does, and is
listed in `tools/contractgen`.

On the wire (`GET /v1/settings/agent-defaults`; a stored record without
`isolation` reads as the defaults):

```json
{ "queue_limit": null, "limits": { "...": "as built" }, "program": "claude_code",
  "programs": { "...": "as built" },
  "isolation": { "default": "worktree",
                 "container": { "image": null, "memory_mb": 4096, "cpus": 2.0 } } }
```

The `PUT` body, `AgentDefaultsRequest`, gains `isolation` as decision 119
gave it `program` and `programs`: optional, absent keeps what is stored (an
app from before this part saves its queue limit without resetting the
isolation), present replaces it whole, never `null`. A `PUT` refuses (400
`invalid_isolation_settings`, "The container settings are not valid: memory
is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like
`name:tag`.") a memory or CPU outside its range and an image reference that
is longer than 255 bytes, starts with `-`, or holds a character outside
`A-Z a-z 0-9 . _ / : @ -`. The default `container` is **accepted
when set**, whatever the engine says: it is a setting, and each agent made
then is checked (`container_unavailable` says why).

`POST /v1/agents` takes an optional `isolation` (`"worktree"` or
`"container"`; absent or `null` means the runtime's default for a repository
with source control and `folder` for a plain one):

```json
{ "repo_id": "…", "base": null, "program": null, "isolation": "container" }
```

The app also asks the question at runtime setup, where the owner put it: see
"The app".

### The agent record

```json
{ "id": "…", "name": "Mercury", "repo_id": "…",
  "worktree_path": "/path/to/home/containers/<agent id>",
  "branch": "agent/mercury-1a2b3c4d", "program": "claude_code",
  "isolation": "container",
  "delivery": null,
  "…": "as built" }
```

- `isolation` is always present in what a daemon sends. In a record from a
  test or an older daemon, absent reads `worktree`; an older daemon is
  refused by `PROTOCOL` before any app reads its agents.
- `delivery` is `null` until the owner delivers, then
  `{"commit": "<40 hex>", "branch": "agent/mercury-1a2b3c4d", "remote":
  "https://github.com/octo/alpha", "at": "2026-12-03T10:00:00Z"}`. `remote`
  has no user information (`git::without_userinfo`). It is the answer of the
  last delivery; delivering again after more commits replaces it. It is
  `null` for every agent that is not a container one.
- A container agent has a `branch` (so `works_in_place()` is false and it
  takes no folder claim: several container agents of one repository work at
  once). Its `worktree_path` is a folder the daemon makes for it,
  `<home>/containers/<agent id>/`, empty, used as the working directory of
  the `docker` command and nothing else. The app never shows it for a
  container agent. [my call: no rename of the field, as folder mode did]
- `harness_session_id` works as ever: the session is in the home volume, so
  a resumed turn finds it.

**Migration `0015_agent_isolation.sql`** (the state database,
`crates/server/migrations/`; decision 127 gives this part `0015`):

```sql
ALTER TABLE agents ADD COLUMN isolation TEXT NOT NULL DEFAULT 'worktree';
UPDATE agents SET isolation = 'folder' WHERE branch = '';
ALTER TABLE agents ADD COLUMN delivery_json TEXT;
```

The store reads agents with `SELECT *` (`store/agents.rs`), so the two
columns are read where the row is mapped and written by
`insert_agent_with_append`.

`PROTOCOL` becomes `main`'s number plus one when this part's first plan
merges (other plans may take 10 first; the coordinator sets it, decision 11
of the record). The same plan regenerates the schema and the TypeScript
with `tools/contractgen` (so `WIRE_SCHEMA_HASH` changes) and adds
`isolation` and `delivery` to the golden agents.

### The container engine

The daemon drives the **`docker` command line** only [my call]. Which file,
first match wins:

1. the flag `--docker-bin PATH` (`crates/smithagentsd/src/main.rs`, and in
   `remote_ops.rs`'s `WRAPPER_FLAGS`), an override as `--claude-bin` is: for
   tests, and for an install the lookup does not reach;
2. the lookup: a `CommandFinder::new` of the daemon's `PATH` folders,
   `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin` and
   `~/.docker/bin` (where Docker Desktop's per-user install, chosen in its
   own settings, links `docker` in place of `/usr/local/bin`), with no mise
   shims folder (mise does not install Docker), under the folder rule every
   command meets.

Nothing is run through a shell. On Linux, `/usr/bin/docker` is found. On a
Mac, Docker Desktop's link in `/usr/local/bin` or `~/.docker/bin` leads into
`/Applications/Docker.app`, which the folder rule accepts since decision
130 (`/Applications` is `0775` in `admin`). A `docker` anywhere else is
reached only through the daemon's `PATH`, or by a daemon started by hand
with `--docker-bin`: the app and a remote runtime's `smithagentsd start`
give their daemons no flag.

| State | When | Sentence a person reads |
|---|---|---|
| `ready` | `docker version --format '{{.Server.Version}}'` printed a version of 20.10 or later | none |
| `not_installed` | no `docker` the lookup keeps, and no flag | `Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check.` |
| `file_unusable` | the flag's file is not a regular executable file (as the programs' `MissingWhy::FlagFile`) | `The Docker program --docker-bin gives (FILE) is not a file that can be run. Start the daemon with another --docker-bin.` |
| `not_running` | the command exists; it could not reach an engine | `Docker is installed but not running. Start it, then press Check.` |
| `too_old` | a server older than 20.10 | `Docker 19.3.0 is older than SmithAgents needs (20.10 or later).` |
| `guarded` | the guard is on and no flag | `Containers do not run here: this daemon was started with SMITHAGENTS_NO_ENGINE_LOOKUP=1 and no --docker-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_ENGINE_LOOKUP=0 to use containers.` |

- **The guard** is the environment variable `SMITHAGENTS_NO_ENGINE_LOOKUP`,
  exactly `1` guards, set to `1` in `.cargo/config.toml` beside the program
  guard, with the same daemon log line once at start, naming no path, and
  the same canary tests in `crates/smithagentsd/tests/daemon_process.rs` (a
  `docker` on `PATH` that writes a file; the file never appears while cargo
  runs the tests). Under the guard only `--docker-bin` counts.
- The check runs when a person presses Check, and before the first container
  of a daemon's run; its answer is kept for 60 seconds as a program's is
  (`USABLE_FOR`), and refused on an answer younger than 10 seconds
  (`REFUSES_FOR`). A daemon that has no container agent and whose default is
  not `container` does not run it at start.
- It is a field of the programs status: `GET /v1/programs` and `POST
  /v1/programs/check` gain `"container_engine"`, and `programs_updated`
  already tells a client to read again (no new event type; the event list
  does not change):

```json
"container_engine": { "state": "ready", "version": "27.3.1", "sentence": null,
  "path": "/path/to/docker",
  "image": { "name": "smithagents-agent:1", "state": "present", "sentence": null } }
```

  `image.state` is `present`, `missing`, `building` or `failed` (see "The
  image"). `path` is the file used (the flag's or the lookup's), as a
  program's status has one, else `null`. Without a
  container agent and with the default not `container` the field is still
  there, with state `unknown` and no `version`: reading the status runs
  nothing. The member is `#[serde(default)]` in `ProgramsStatus`, so an app
  reads an older daemon's answer.
- The daemon's own environment is not given to the engine's command whole:
  it gets the names of `ENGINE_ENV_ALLOWLIST` (`child_env.rs`), each when the
  daemon has it: `PATH`, `HOME`, `USER`, `TMPDIR`, `LANG`,
  `XDG_CONFIG_HOME`, `XDG_RUNTIME_DIR` (a rootless engine's socket),
  `DOCKER_HOST`, `DOCKER_CONTEXT`, `DOCKER_CONFIG`, `DOCKER_CERT_PATH`,
  `DOCKER_TLS_VERIFY`, `DOCKER_API_VERSION`, and the plugin host's
  `PLATFORM_ENV_ALLOWLIST` (made `pub`: on a Mac `SSH_AUTH_SOCK`,
  `__CF_USER_TEXT_ENCODING`, `SECURITYSESSIONID`, which the Keychain's
  credential helper needs when a build pulls its base image). Nothing else
  of the daemon's, and none of its `SMITHAGENTS_` names; then, for a run,
  the container's own variables (below), which `-e NAME` hands on by name.
  *Changed after the cleanup:* exact names,
  as Area 3's lists are, in place of the prefixes `DOCKER_`, `XDG_` and
  `CONTAINER_`, which would let an unknown variable (a CI's
  `DOCKER_PASSWORD`) through; Podman's `CONTAINER_*` go, as Podman is not a
  named engine.

### The image

A container runs an image that holds `git`, the agent program, a non-root user
`agent` (uid 1000), and the folders `/work` and `/home/agent` owned by it.
The volumes copy those folders' owner on first mount (the engine's
documented rule for a new volume), which is why they are made after the
image has the folders.

- **Setting `container.image`** names an image the owner already has. The
  daemon never pulls one (`--pull never`): a name that is not on this runtime
  is `container_image_missing`: `The image NAME is not on this runtime. Build
  one in Settings, or name an image that holds git and the agent program.`
- **Absent:** the image SmithAgents builds, `smithagents-agent:<n>`, where
  `<n>` is a number the daemon raises when its Dockerfile changes. It is
  built only when the owner presses **Build image** (the app confirms first:
  it downloads packages and the agent program, takes minutes, and about a
  gigabyte), through `POST /v1/container-image/build` (202; progress and
  the end through `programs_updated`; 409 `image_building` if one is running;
  409 `container_unavailable` when the engine is not `ready`). The Dockerfile
  is a text in the daemon's source, sent on the build's standard input, with
  an empty context: a Debian slim base, `git` and `ca-certificates` from its
  packages, a fixed release of mise checked against its published SHA-256,
  and the agent program through mise's own package (`claude`, native; the
  agent-programs design measured that route). The versions are constants a
  builder raises now and then.
- **A failed build** leaves `image.state: "failed"` with the last line of the
  engine's output, masked and cut to 300 characters. Never retried by
  itself.
- **A build in progress keeps the daemon up**: it counts in the idle
  monitor's sum in `crates/smithagentsd/src/main.rs`, as an install does, so
  a daemon with no app connected does not stop in the middle of one.
- This is the "install with mise when asked" rule [owner, 2026-11-29] applied
  inside an image; the daemon installs nothing on the owner's computer.

### Programs

Only **Claude Code** runs in a container in this part [my call]. A program is
given a container if its adapter exposes its command line apart from its
spawn (`harness/claude.rs`'s `build_args` is that today) and its sign-in can be
carried by variables. agy keeps its login in the system keyring, one per
operating system user, which a container has no way to use (agent-programs
design, "Where a login is kept"), so it would need a `GEMINI_API_KEY`
pointer; Codex is parked [owner, 2026-11-29]. A container agent whose
program is not Claude Code is refused `container_program_unsupported`:
`agy and Codex do not run in a container yet. Choose Claude Code, or a
worktree.` (with the program's own name from `AgentProgram::name`). Adding
one later is one more arm and the image's package.

**The program check of a container agent** asks for the program's binding,
not for the computer's file: a new `ProgramService::binding(program)` gives
the provider's fixed variables, default model and sign-in rules, and
refuses only as `TurnedOff` and `Unsupported` do (with their sentences); a
`Missing` or `TooOld` file on the computer does not refuse a container
agent, at creation or at a turn, since the program that runs is the
image's. *Changed after the cleanup:* the design had a container turn take
the host's check as every turn does; but whether this computer's `claude`
is missing, too old or in a folder the rule passes over says nothing about
the image's, so it must not refuse a container agent.

### The sign-in and the secrets of a container agent

The container's environment is **not** the daemon's. It is exactly:

1. the variables the agent environment resolved for the program
   (`AgentService::agent_env(program)`: what `secrets.toml`'s `[agent_env]`
   names, another program's sign-in left out),
2. the binding's `fixed_env`, and
3. the mise pair (`NO_MISE_INSTALL_ON_RUN`), plus `HOME=/home/agent`.

That is `child_env::agent_process_env` called with an **empty snapshot**;
nothing of the daemon's inherited environment reaches the container, so no
host `PATH`, no host `CLAUDE_CONFIG_DIR`, no other program's token.

- **How the values reach it without a command line:** the daemon builds the
  command as `docker run … -e NAME …` with **no value**, and sets each
  variable on the `docker` command's own process environment. The engine's
  command line takes the value of `-e NAME` from its own environment
  (Docker's `docker container run` reference: `--env`, "If you do not
  provide a value, the variable is passed from the environment of the client").
  So a value is in no argument, no file and no log. A test reads the fake
  engine's recorded arguments and asserts no value is in them.
- **The sign-in must be a variable.** Claude Code's own-folder login
  (`CLAUDE_CONFIG_DIR`, A2) cannot reach a container: on macOS it is in the
  Keychain keyed to the folder, and nothing of the owner's home is mounted.
  A container agent needs a token variable in the environment, the one
  `claude setup-token` prints (`CLAUDE_CODE_OAUTH_TOKEN`, a pointer in
  `[agent_env]`; sign-in design, fact 2). When the resolved environment
  holds none of the variables of the program's rule
  (`ProgramSignIn::variables`, `crates/core/src/secrets.rs`; its `folder`,
  `CLAUDE_CONFIG_DIR`, does not count, though `ProgramSignIn::assigns`
  counts it), the turn and the creation are refused
  `container_sign_in_needs_token`: `Claude Code's sign-in on this runtime is
  kept in a folder or in the machine's own login, which a container cannot
  use. Give it a token: add CLAUDE_CODE_OAUTH_TOKEN to [agent_env] in
  secrets.toml (claude setup-token prints one).` A2's assignment record, when
  built, only sharpens this sentence; B4 does not need A2.
- **A name the engine's command itself needs** (one of
  `ENGINE_ENV_ALLOWLIST`, above) cannot be given to a container this way,
  because `-e NAME` would read the daemon's value for it. Refused
  `container_env_collision`: `The variable NAME
  is one the container engine's command needs here, so an agent in a
  container cannot be given it. Use another name.` (the name is from the
  owner's own `secrets.toml`, as the existing "not set" sentences name it).
- **Masking** is unchanged: the same `Masker` is built from the same given
  environment and reads the container run's events.
- **The push credential is not in this environment.** See "Delivering".

### What a container agent does, end to end

**Creating it** (`create_agent_with_program` then `create_agent_at`,
`service/agents.rs`, isolation `container`; the program is checked by its
binding, as "Programs" says). Checked in this order, before anything is
made, each a 409 with its code and sentence:
repository has source control (`needs_source_control`); no `base` or commit
(`container_from_branch`: `A container starts from the remote's default
branch, not from a branch of this computer.`); a remote named `origin`
(`needs_remote`: `A container delivers its work as a pull request, so the
repository needs a remote. This one has none.`) whose address is https
(`remote_not_https`: `A container pushes over HTTPS with a token. This
repository's remote is not an https address; change the remote or use a
worktree.`); the program is Claude Code; the engine is `ready`
(`container_unavailable` with the state's sentence); the image is there; the
environment resolves and holds a sign-in. Then:

1. `docker volume create --label smithagents.home=<h> --label
   smithagents.agent=<id> sa-<id12>-work`, and the same for `-home`. (`<id12>`
   is the first 12 hex digits of the agent's id; `<h>` is the first 16 hex
   digits of the SHA-256 of the daemon's home path: the label never holds the
   path.)
2. One setup container, `docker run --rm --name sa-<id12>-setup --user
   1000:1000 --cap-drop ALL --security-opt no-new-privileges -v
   sa-<id12>-work:/work -w /work -e SMITHAGENTS_GIT_TOKEN -e
   SMITHAGENTS_GIT_USER <image> git -c credential.helper=<helper> clone
   --single-branch --branch <default> <remote> .` and then `git switch -c
   <agent branch>` and `git config user.name` / `user.email` from the
   daemon's own `git config` values when they exist, else
   `SmithAgents agent` / `agent@smithagents.invalid`. The helper is a fixed
   shell function that prints `username=$SMITHAGENTS_GIT_USER` and
   `password=$SMITHAGENTS_GIT_TOKEN`; it holds no secret and is an argument.
   The credential is given only when `[container_git]` is set (below) and
   only when the remote's host is the table's `host`; the helper is scoped to
   that host alone (`-c credential.helper=` to reset git's list, then
   `-c credential.https://<host>.helper=<helper>`; the key's host is always the
   table's, validated, never read from the remote), so a redirect to another
   host is given nothing. A public repository clones without it. A failed
   clone whose token was withheld for its host ends with a hint that names
   `host`. The clone is the agent's `/work`.
3. The folder `<home>/containers/<id>/`, then the row (with its
   `isolation`), then `agent_created`.

Any failure takes back what was made: `docker volume rm -f` of both volumes
and the folder, then the error. A clone that fails answers 502
`container_clone_failed`: `The clone of the repository failed: <last line of
git's output, masked, at most 200 characters>.` (the remote's address has no
user information). A daemon stopped mid-way can leave volumes: the start-up
sweep removes the ones whose label names this daemon and whose agent has no
row.

**A turn.** `send_message` (`service/turn.rs`) does what it does today
(reserve, program check, environment; the program checked by its binding
for a container agent), plus, for a container agent, before the message is
kept: the
engine is `ready`, both volumes exist (`docker volume inspect`, otherwise
409 `container_work_missing`: `The work of this agent's container is gone:
its volume was removed outside SmithAgents. Close the agent.`). Then the
runner starts:

```
docker run --rm -i --init --name sa-<id12>
  --user 1000:1000 --cap-drop ALL --security-opt no-new-privileges
  --memory <memory_mb>m --cpus <cpus> --pids-limit 512
  --label smithagents.home=<h> --label smithagents.agent=<id>
  --pull never --tmpfs /tmp
  -v sa-<id12>-work:/work -v sa-<id12>-home:/home/agent -w /work
  -e HOME=/home/agent -e NAME1 -e NAME2 …
  <image> claude <the args build_args makes>
```

- `TurnRequest` gains `place: TurnPlace`, `Host` or `Container(ContainerRun)`
  (the engine's file, the image, the names, the limits). `Programs::run_turn`
  gives the adapter the `Container` place; the adapter's `build_args`,
  `ClaudeLines` parser and stdin prompt are unchanged: the engine's command
  without `-t` hands the program's stdin and stdout through, so
  `run::turn_events` reads it as it reads `claude`. Its `word` for logs and
  failure messages is `claude` still, so the vocabulary does not change.
- A container turn is told about a program that is not on the image's `PATH`
  by the engine's exit 127 (and 126): `This version of the image has no
  claude. Build the image again in Settings, or name another.`
- **Resume** is the session in the home volume, so the second turn runs `--resume`
  with the id the first saved, as ever.
- **Failure texts** by exit status of the engine's command, added to the
  runner's `exited with` message: 125: `The container engine could not start
  the container.` (and the masked tail of its stderr, as every failure has);
  137: `The agent's container was stopped: it ran out of memory or was
  removed. Its work and its conversation are kept.`; 126 and 127 as above.
- **Giving a turn up** (the stream is dropped, the daemon stops, `Failed`
  ends it): the runner kills its `docker` process as it kills a program, and
  the container guard runs `docker rm -f sa-<id12>`, waited for at most 10
  seconds, ignored if the container is already gone. Killing the engine's
  client alone would not stop the program inside; the guard is what does.
- **Stop at the daemon's end and restart.** The daemon's stop path
  (`crates/smithagentsd/src/main.rs`, after `tasks.shutdown(SHUTDOWN_GRACE)`
  cancels the turns and before `store.close()`) runs the same removal for
  every container turn in flight. After a crash the start-up sweep (in the
  same file, after `mark_stale_running_agents_dead`;
  `docker ps -aq --filter label=smithagents.home=<h>`, then
  `docker rm -f`) removes containers this daemon's earlier process left, and
  runs only when at least one agent is a container one, so a daemon without
  such agents never runs the engine. Agents `Working` or `Quiet` are `Dead`
  as today; their volumes are untouched; the next message resumes.
- **The container dies on its own** (out of memory, the engine restarted):
  the turn ends `Dead` with the sentence above; the volumes are kept.
- **Limits.** A container turn is one turn in flight: it counts in "Agents
  working at once" and in the token usage exactly as any turn does. Its
  memory and CPU are capped by the settings above, per container, not summed
  by SmithAgents. The daemon's CPU and memory floors read the machine; on
  Linux a container's use shows in them, on Docker Desktop the container runs
  in the engine's virtual machine and does not, which the guide says.

**Closing the agent** (`POST /v1/agents/{id}/close`, which today takes no
body and answers 204, `api/repos_agents.rs`, takes an optional
`{"discard_undelivered": true}`; an empty body stays valid). For a container
agent the daemon asks the volumes (one setup-style container, `git status
--porcelain` and `git rev-parse HEAD`, 20 seconds at most) whether the
branch holds work the last delivery does not. If it does, and the body does
not say discard, the answer is 409 `undelivered_work`: `This agent's
container holds work that was not delivered. Deliver it first, or close it
and discard the work.` If the engine cannot answer, the same refusal with
`container_unavailable`'s sentence unless the body says discard. Then the
agent is closed as today and both volumes are removed (`docker volume rm`,
best effort: one that cannot be removed is logged by agent id and left to
the sweep, which removes volumes labelled for this daemon whose agent is
closed). Closing while a turn runs is refused as it is. The folder under
`containers/` is removed.

### Delivering

`POST /v1/agents/{id}/deliver` (no body) pushes the agent's branch. The
push credential is **never** given to the agent's container [my call]: the
daemon runs a one-shot container (the setup run's flags, `--name
sa-<id12>-push`) that holds the credential for one `git push --set-upstream
origin <branch>`, through the same helper and the same `-e NAME` rule, then
reads `git rev-parse HEAD` and `git rev-list --count origin/<default>..HEAD`
in it.

- The credential is a pointer in a new table of `secrets.toml`,
  `[container_git]`, with `token` (a pointer in the forms an `[agent_env]`
  entry takes), an optional `user` (a plain string; default
  `x-access-token`, which GitHub accepts for a token) and an optional `host`
  (a host name only: 1 to 253 ASCII letters, digits, dots and hyphens; default
  `github.com`). The token is offered to that one host and no other: the
  repository's `origin` is read from the host repository, which an agent
  working in a folder or a worktree shares and can change, so a token given
  to whatever host the remote names would follow the remote. (A remote's user
  and password are dropped when the daemon reads it, as everywhere.) `host` is no
  secret, is never logged and does not join the secrets overview. A1's resolver reads
  it; the secrets service lists it among the secrets it checks (a task of the
  second plan). Nothing of it goes into the agent's environment.
  `secrets/file.rs` knows it as its second table that is not a plugin's,
  beside `AGENT_ENV` (a plugin id has no `_`, so none can be named so), and
  `user` and `host` are the plain values the file holds, being no secret. A daemon
  from before this part refuses a whole `secrets.toml` that has the table
  (`[container_git] is not a plugin id`), which the guide says.
- **200**, the agent as updated (its `delivery` set, `agent_updated`
  published) plus the facts a pull request needs:

```json
{ "agent": { "…": "the Agent, with delivery set" },
  "branch": "agent/mercury-1a2b3c4d", "base": "main", "commit": "<40 hex>",
  "remote": "https://github.com/octo/alpha",
  "compare_url": "https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1",
  "uncommitted": false }
```

  `compare_url` is made only for a remote whose host is `github.com` and is
  otherwise `null`; the daemon contacts nothing to make it. The app opens it
  only if it is an `http` or `https` address (the rule for any link a daemon
  supplies). `uncommitted: true` says the clone has changes that are not in
  a commit: Deliver pushes commits only, and the app says so.
- Refusals: 409 `needs_container` (`Only an agent in a container delivers by
  a push.`) for another isolation; 409 `agent_closed`, `turn_in_progress`
  (as everywhere); 409 `container_unavailable`; 409
  `delivery_credential_missing` (`Delivering needs a token for the
  repository's host. Add [container_git] with a token to secrets.toml, and its
  host if that is not github.com.`);
  409 `nothing_to_deliver` (`This agent has no commits to deliver.`); 502
  `delivery_failed` (`The push to origin failed: <last line of git's output,
  masked, at most 200 characters>.`).
- **What waits for A3.** Opening the pull request is a plugin action (hosts
  through plugins, A3; not designed). B4 hands it three things, and none of
  them is redesigned when A3 arrives: the answer above (a pushed branch, its
  base and the remote's address, with no credential), the `delivery` record
  on the agent, and the event `agent_updated`. A3's `pull_request.create`
  takes `repo_id`, `branch`, `base`, a title and a body, and is proposed
  from an agent whose `delivery` is set; B4 does not shell out to `gh` for a
  container agent (a container agent has no `gh`, and the daemon's own `gh`
  calls move behind a plugin capability [architecture design]). Until A3,
  the owner opens the pull request from the compare page.

### The brief

`brief::compose(intent, deps, in_place)` becomes `compose(intent, deps,
place)` with `Place::{Worktree, Folder, Container}`. A container agent's
append, in place of today's worktree sentence [my call on the wording]:

> Work only in this folder, /work, a clone of the repository made for you.
> Satisfy every acceptance criterion in the intent you are given. Commit your
> work on the current branch. Do not push and do not open a pull request: you
> have no credential for either, and the owner delivers your branch when you
> are done. When you are done, say what you changed.

Its "Depends on" line, in place of the instruction to fetch and rebase:

> This folder is a clone of the repository's default branch as it was when
> you started. The work of these dependencies is here only if it was merged
> before then.

### Intents and the queue

- An intent's agent takes the runtime's default isolation unless the intent
  is one that starts from a branch of this computer (above). The queue is
  unchanged: a container agent holds no folder (`held_folders`,
  `intents/execution.rs`, concerns plain repositories only), and counts as a
  running agent for the limit.
- A container refusal is the intent's **start error** with the same sentence
  (the existing mechanism: `agent_start_error`, `intents/execution.rs`,
  shown on the intent, retried by the queue as its other start errors are;
  `launch_agent`'s program check takes the binding for a container agent as
  `send_message` does). It never starts the intent as a worktree.
- The polish pass is never in a container: it reads the repository on the
  computer, with the read-only tools it has today.

### The app

- **Settings, "Agent defaults", a group "Isolation"**
  (`views/settings/agent_defaults.rs`), placed after the program rows when
  E1's sixth plan has built them, else after "Agents working at once". The
  engine's line needs the programs status, which the app does not read yet:
  whichever of E1's sixth plan and this part's app plan comes first makes
  the app read `GET /v1/programs` (the client's `programs()`) on connect and
  on `programs_updated`, and keep it beside the agent defaults in
  `IntentsState` (`shell_state/domains.rs`):
  - A radio **Worktree** (selected first) / **Container** with the help
    `A worktree is a folder of its own under this runtime's home. A container
    runs the agent in Docker on a clone of the repository: it can touch
    nothing on this computer, starts from what the remote has (not from work
    here that is not pushed), and delivers a branch for a pull request.
    Repositories without source control always work in their folder.`
  - Beside it, one line from the engine's status, with its mark: the state's
    sentence above, or `Docker 27.3.1 is ready.`, and a **Check** button
    (`POST /v1/programs/check`, the client's `check_programs()`).
  - **Image** row: `smithagents-agent:1 is built.` / `smithagents-agent:1 is
    not built yet.` with **Build image**; the confirmation `Build the agent
    image? It downloads about a gigabyte and takes a few minutes. Nothing is
    installed on this computer.` while building: `Building smithagents-agent:1…`;
    on failure its sentence. A text field **Use my own image** (a name; empty
    means the built one) with the help `It must hold git and claude, a user
    named agent (uid 1000) and the folders /work and /home/agent.`
  - **Memory** (MB) and **CPUs** fields with `Each container gets at most
    this much.`
  - Under it: `Delivering needs a token for the repository's host in
    secrets.toml, under [container_git] (its `host`, github.com unless the table
    names another, is the one host it is given to). The agent never holds it.`
  - Saved as the section saves its other choices: the whole record through
    `DefaultsCoordinator`, one write at a time.
- **The runtime's setup question.** [owner, 2026-11-28: "when setting up a
  runtime for local, the user would have an additional question regarding
  isolation strategy, where worktree is the default, docker would be an
  option".] The New Workspace form (`views/workspaces/form.rs`) gains a row
  **Agent isolation**: Worktree (default) / Container, under its `Runtime`
  choice, for `This computer` and for `Another machine, over SSH` alike (B3's
  first plan built that choice; a daemon there runs its agents' containers
  there). A daemon does not exist while the form is filled, so the app keeps
  the choice with the runtime's object in `app-workspaces.json` as an
  optional key `isolation` (`workspaces.rs`: a key a version does not know is
  kept and written back) and sends it once, as `PUT
  /v1/settings/agent-defaults` with `isolation` alone beside the queue limit
  and limits it read, the first time it connects to that runtime's daemon,
  then removes the key. This is the last task of the app's plan and may move
  to B3's plan if the form is reworked first.
- **New agent** (`views/agents/new_agent.rs`, a button and a repository
  picker, no form): when a repository has source control and the engine is
  not `unknown` or the default is `container`, the button always opens the
  picker, and that repository has two entries: its name (the runtime's
  default isolation) and `<name> in a container` (or `<name> in a worktree`
  when the default is container), which sends `isolation`. A choice the
  engine cannot meet is still offered; the refusal's sentence is shown. A
  plain repository has its one entry, as today.
- **Agent rows and the chat header** show a mark **Container** (the mark
  **Folder** and **Worktree** are not drawn: they are what every agent had
  until now) and, for a container agent, no branch path.
- **Header button Deliver changes** for a container agent that is idle or
  done. After it: `Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.`
  and, when `compare_url` is set, **Open compare page**. When
  `uncommitted` is true: `Some changes are not committed, so they were not
  pushed.` A repeated delivery says the same.
- **Closing** a container agent says (the existing close question, one more
  sentence): `Its container's work is removed after it is closed. Deliver it
  first if you want to keep it.` and, on `undelivered_work`, offers **Close
  and discard**.
- Every refusal above is shown with its sentence, as the existing refusals
  are.

### What the guides say

A new `docs/isolation.md`: the three strategies, what a container can and
cannot touch, the token it needs, how to build or name an image, what
delivering does and the compare page, the limits (CPU and memory floors on
Docker Desktop), that `[container_git]` needs this part's daemon (an older
one refuses the file), and "Real runs needed". On finding Docker it says, in
these words: `On Linux, docker in /usr/bin is found. On a Mac, Docker
Desktop's docker is found where it links it, in /usr/local/bin or
~/.docker/bin. A docker anywhere else is found only on the daemon's PATH, or
when the daemon is started by hand with --docker-bin and its path.`
`docs/limits.md` and
`docs/workspaces.md` get one paragraph each; `docs/agent-programs.md` gets
"Claude Code alone runs in a container".

## Security notes

- The agent reads untrusted text; the container is the answer to what it can
  reach: no host folder, no socket, no capabilities, no new privileges, a
  non-root user, a process cap, a memory cap. It can still use the network
  and the model token it is given, and it can push nothing.
- The model token is in the container's environment for the turn; an agent
  can print it. A token that `claude setup-token` makes is scoped to the
  subscription, and the guide says to use one made for this purpose.
- The push credential lives for one short one-shot container, never next to
  untrusted text.
- A hostile repository's `.git/config` and hooks are inside the clone in the
  volume, and run only in the container (the setup and push containers also
  run with `--cap-drop ALL`), never on the owner's computer.
- Logs and messages: the daemon logs agent ids, state names and exit
  statuses; never an argument value, an environment value, the home path or a
  remote's user information. Failure tails go through the masker first.

## How it is tested (no engine, no program, no network)

- **`fake-docker`**, a script like `crates/server/tests/bin/fake-claude`,
  given to a daemon or a test by `--docker-bin`. It records each call to a
  file (`FAKE_DOCKER_LOG`: the argument list, one JSON line, and the
  **names** of the variables it was given, never their values), and answers:
  `version` (state by `FAKE_DOCKER_STATE`: `ready`, `not_running`,
  `too_old`), `image inspect`, `volume create|inspect|rm`, `ps`, `rm -f`,
  `build` (writes a marker, exits as `FAKE_DOCKER_BUILD` says) and `run`.
  For `run` it maps `-v name:/work` to a folder under `FAKE_DOCKER_ROOT`, runs
  the part after the image as a local command in that folder (a `claude`
  that is the existing `fake-claude`; a `git` that is the real git, with
  `https://example.test/octo/alpha.git` mapped to a local bare repository in
  a file `FAKE_DOCKER_REMOTES`, so a clone and a push use the loopback of the
  file system and no network), passes the prompt through, and exits with
  `FAKE_DOCKER_EXIT` when set (125, 126, 127, 137). It asserts that each `-e
  NAME` it was handed was in its environment, and fails loudly when an `-e`
  carries `=`.
- **Unit tests:** `Isolation` and `IsolationSettings` round trips and
  defaults; a record without them; the argument builder for a turn, the
  setup, the push and the build (exact lists, no value, no home path);
  `agent_process_env` with an empty snapshot holds only the given, fixed and
  mise variables; the collision rule; a refusal per code in "Creating it",
  in that order; the failure sentence per exit status; the sweep's filter
  holds the label and runs only with a container agent. Added after the
  cleanup: which file is Docker's (the flag, else the lookup; under the
  guard the flag only), as a function of those inputs that runs nothing; a
  flag's file that cannot run is `file_unusable`; the engine's environment
  holds the allowed names
  only (an ambient `DOCKER_PASSWORD` and `AWS_SECRET_ACCESS_KEY` never reach
  it); a container agent's program check passes with the computer's
  `claude` missing and refuses when its provider is turned off.
- **Integration tests** (the daemon through its routes, the fake engine): a
  container agent is created (volumes, clone, branch, row); a turn streams
  and saves a session, and a second turn passes `--resume`; two container
  agents of one repository work at once; a dropped turn removes its
  container; a restart marks the agent `Dead` and the next message resumes;
  an exit 137 is the sentence and keeps the volumes; Deliver pushes to the
  local bare repository and sets `delivery`, a second Deliver with no new
  commit is `nothing_to_deliver`, no token is `delivery_credential_missing`;
  close refuses undelivered work and discards when told, removing both
  volumes; the sweep removes a leftover container and a volume of a closed
  agent; an intent made from a branch is a worktree agent under a `container`
  default; a container refusal is an intent's start error.
- **No value leaks:** a test gives the environment a recognisable secret and
  asserts the fake engine's recorded arguments, the daemon's log, every
  answer and every stored message do not hold it, with the masker on.
- **The guard** (`crates/smithagentsd/tests/daemon_process.rs`, beside the
  program guard's): `SMITHAGENTS_NO_ENGINE_LOOKUP=1` under cargo; tests of
  the daemon that start one without `--docker-bin` find `guarded`; a canary
  test puts a `docker` that writes a file first on `PATH` and asserts it is
  never run; a daemon with no container agent never calls the fake engine
  at start (the recorded log is empty). Never prove the tripwire by removing
  a flag (a daemon without `--docker-bin` would run the real engine): the
  test breaks the fake's own answer instead.

Docker pages the flags come from: `docker container run`
(https://docs.docker.com/reference/cli/docker/container/run/: `--env NAME`
taken from the client's environment, `--memory`, `--cpus`, `--pids-limit`,
`--cap-drop`, `--network`), "Running containers"
(https://docs.docker.com/engine/containers/run/) and the volumes page
(https://docs.docker.com/engine/storage/volumes/: a new volume copies the
image's folder at its mount point, owner included).
- **Vocabulary:** every new sentence of the daemon is in its source, which
  `crates/server/tests/vocabulary.rs` reads for the word Workspace; the
  guide's words are a review's to check.
- **The app:** view-model tests for the Settings group, the picker's
  entries, the marks, the Deliver and close texts, with no window.
- **Wire:** `tools/contractgen`'s check and `crates/core/tests/wire_schema.rs`
  (the hash and the golden agents) pass with the new members.

### Real runs needed (each is the owner's to allow)

1. `docker version` against this computer's engine, to see the state and the
   version line, with Docker Desktop's `docker` found by the lookup through
   `/usr/local/bin`. Free, changes nothing.
2. Build the image (network, minutes, about a gigabyte), then `docker run
   --rm smithagents-agent:1 claude --version` and `git --version`.
3. One small turn of Claude Code in a container with a token made by
   `claude setup-token`: the stream-json passes through `docker run -i`
   without a terminal and the parser reads it; a second turn resumes. Spends
   a few cents of the owner's subscription.
4. A clone and a Deliver against a scratch repository the owner owns, with a
   token that may push: a branch appears on the remote; nothing else.
5. Stop the daemon during a turn and see the container removed by the next
   start's sweep; and the same by dropping a turn.
6. A container given 512 MB and a task that needs more, to see exit 137 and
   its sentence (harmless).
7. Remove a volume by hand and see `container_work_missing`.

## Compatibility

- `PROTOCOL`: `main`'s number plus one when this part's first plan merges
  (other plans may take 10 first). `Agent` gains `isolation` and `delivery`;
  `AgentDefaults` gains `isolation`;
  `ProgramsStatus` (`GET /v1/programs`) gains `container_engine`; the new
  routes are `POST /v1/agents/{id}/deliver` and `POST
  /v1/container-image/build`; `POST /v1/agents` (`CreateAgentRequest`,
  `crates/core/src/agent.rs`) and `POST /v1/agents/{id}/close` take new
  optional fields. `tools/contractgen` writes the schema and the TypeScript
  again and `WIRE_SCHEMA_HASH` changes. `EventKind` is unchanged. An older
  app against this daemon is refused by the protocol check (the client's
  `EnsureError::ProtocolMismatch`, and the remote check's); an older daemon
  is reported by the banner.
- Migration `0015`, in the state database. A daemon built from an older
  `main` refuses a database that has run it (decision 19's rule: sqlx's
  migrator refuses a migration it does not know); the guide says to copy the
  database first.
- `secrets.toml`: a file with `[container_git]` is refused whole by a daemon
  from before this part; the guide says so.
- Existing agents: `folder` where `branch = ''`, `worktree` otherwise;
  nothing for the owner to do; the default stays `worktree`, so nothing
  changes until the owner chooses.
- Error codes: `invalid_isolation`, `invalid_isolation_settings`,
  `container_unavailable`, `container_image_missing`, `container_from_branch`,
  `container_program_unsupported`, `container_sign_in_needs_token`,
  `container_env_collision`, `container_work_missing`, `container_clone_failed`
  (502), `needs_remote`, `remote_not_https`, `undelivered_work`,
  `needs_container`, `nothing_to_deliver`, `delivery_credential_missing`,
  `delivery_failed` (502), `image_building`. All 409 unless said; each has a
  case in `ServiceError::status_and_code` and `logged()` (`service/error.rs`;
  `invalid_isolation_settings` is `IntentError`'s, `intents/error.rs`, as
  the defaults' other refusals are) and a sentence above, which the
  vocabulary test reads with the rest of the daemon's source.

## After the cleanup of 2026-12-05

Checked against `main` at `b426656`. What changed in this design, and why:

- Docker is found by the lookup under the folder rule as decision 130
  leaves it (on macOS a folder writable by `admin` or `wheel` passes, so
  Docker Desktop's link in `/usr/local/bin` or `~/.docker/bin`, which leads
  into `/Applications`, is found); `~/.docker/bin` is a named lookup
  folder; `--docker-bin` is for tests and unusual installs, and its file
  that cannot run is `file_unusable`. A first refresh added a Settings path
  and a `passed_over` state for a rule that refused `/Applications`; both
  went when decision 130 changed the rule.
- The engine's environment is an exact list (`ENGINE_ENV_ALLOWLIST`, with
  the plugin host's platform list), not prefixes, as Area 3's lists are; the
  collision rule follows that list.
- A container agent's program check takes the program's binding, not the
  computer's file: the image's `claude` is what runs, so the computer's
  being missing, too old or passed over by the folder rule says nothing
  about it.
- `isolation` in the defaults' `PUT` is optional and kept when absent
  (`AgentDefaultsRequest`, decision 119), so an older app keeps it.
- Migration `0013` became `0015` (decision 127), in the state database.
- `PROTOCOL` is raised by the first plan that merges; the wire change also
  goes through `tools/contractgen`, `WIRE_SCHEMA_HASH` and the golden agents.
- Files and functions renamed by the cleanup are named where they are now
  (`service/agents.rs`, `service/turn.rs`, `intents/execution.rs`,
  `store/agents.rs`, `crates/smithagentsd/src/main.rs` and its tests,
  `AgentService::agent_env`, `ProgramSignIn::variables`).
- The app: New agent is a button and a picker, so the per-agent choice is a
  picker entry, not a select; the programs status is not read by the app
  yet, so one plan makes it read; the New form's SSH choice is built, so the
  setup row serves both kinds of runtime.
- `[container_git]` is a table an older daemon refuses the whole
  `secrets.toml` for; said in Compatibility and the guide.
- The vocabulary test reads only the daemon's and the core's source for the
  word Workspace; the design no longer says it reads the guides.
- The clone is kept out of the agent-creation lock `create_agent_at` holds
  (left to the builder how), and an image build counts as busy for the idle
  exit: the first text missed both.

## Corrections from plan 3

Found when the app was built and read whole against the daemon:

- **The app decides whether the engine is wanted from the stored default and
  its own agents list, never from the engine status it holds.** The daemon
  reports `unknown` only while nothing wants the engine, but it settles that
  only when the status is read (a Check, the build route, a program's Try
  again, the start sweep). Storing the agent defaults, and closing the last
  container agent, settle nothing and publish nothing, so a status the app
  read while the engine was wanted stays `ready` after the default goes back
  to Worktree. The rules above ("the engine is not `unknown`") therefore read
  as: the engine is wanted (the default is Container, or an agent open in the
  app is a container agent) **and** its status is not `unknown`.
  - The engine line says the engine is not in use, with no Check, whenever it
    is not wanted, whatever state the app holds.
  - The image row and **Build image** are shown only while the engine is
    wanted (the build route refuses otherwise).
  - New agent offers `<name> in a container` under a default other than
    Container only while a container agent is open and the status is not
    `unknown`; under Container it offers `<name> in a worktree`, as before.
- The daemon's side of the same fact, re-reading the status after the
  defaults are stored and after a container agent closes, so that every
  client sees the change at once, is left to a later change; the app's rule
  above does not depend on it.
- The image row is about the image the status names. After **Use my own
  image** is saved the held answer is still about the previous image until
  the next Check.
- The New Workspace form keeps only Container, and the app forgets what it
  kept for a runtime for the rest of the session once an Isolation choice is
  made in Settings there: a list save that fails never brings the key back
  to work.

## Corrections from A3 plan 4 (2026-12-09)

A3's plan 4 (`docs/superpowers/plans/2026-12-09-hosts-in-the-app.md` is its plan 4a; plan 4b follows) changes what
this design says in these places. What follows is what those plans build; their Decisions hold, and are read before
this text:

1. **The setup's clone** ("What a container agent does, end to end", step 2, the setup container's
   `git -c credential.helper=<helper> clone …` and the helper's scope; about line 596). Plan 4a makes it so:
   - **Every clone** runs with `GIT_ALLOW_PROTOCOL=https`, `-c protocol.http.allow=never` and `--origin origin`, so a
     configured default remote name cannot take it to another address.
   - **With a token:** an address holding `=` is refused, and the clone goes on only when
     `git ls-remote --get-url <remote>` prints the remote byte for byte and the configuration names no
     `remote.origin.url` and no `remote.origin.pushurl`. The command also carries `http.sslVerify=true`,
     `http.<remote>.sslVerify=true` and `core.hooksPath=/dev/null`, with `GIT_SSL_NO_VERIFY` unset.
   - **The helper's host** is `[container_git]`'s, or, when the token is the sign-in of the plugin holding the
     remote's host, that host's name (never read from the remote's text without that check).
   - **Every other git call** of the setup has the token's two variables unset.
   - **The refusal lines** (`the address holds an =, so the token is not given to it`; `git could not say which
     address it would use`; `the image's git configuration changes the address git would use, so the token is not
     given to it`; `git would clone from another address than the remote's`) end in `The clone of the repository
     failed: <line>.`.
   - **The image's whole git configuration is the person's own** (its CA and proxy, its conditional includes, a hook
     it defines by name), as their host git's is. The checks catch the common settings (an `insteadOf`, a configured
     `origin`, a default remote name, a `vcs`); a configuration that redirects in another way (a conditional include
     keyed to the clone's folder) is the person's choice in their own image. Whatever it does, git's helper gives the
     token only to the exact host it is keyed to; a hook of the image's own runs with the token in its environment, as
     anything in the person's image may. Its list of helpers is emptied and the helper is set for `https://<that
     host>` alone, so a redirect to another host is given no token. The built image holds no git configuration. A
     further configuration key found to steer the clone or the push is a fix-list item, not a change of this design, unless
     it gives the token to another host.
2. **The push** ("Delivering", its first paragraph, "one `git push --set-upstream origin <branch>`"; about line 708).
   - **Already:** B4's push is made from a fresh bare repository that fetched the branch from the work volume with no
     token.
   - **Plan 4a adds:** the address as the remote `sa-push`. The push goes on only when `git remote get-url --all
     sa-push` and `git remote get-url --push --all sa-push` each print exactly that one line, and pushes to `sa-push`
     by name, with the setup's guards. Its `mktemp` and its clean-up run without the token's variables too.
   - **Its refusal lines** (the `=` one, `git could not say which address it would use`, and `git would push to
     another address than the remote's`) end in `The push to origin failed: <line>.`.
3. **The credential** ("Delivering", the bullet "The credential is a pointer in a new table of `secrets.toml`"; about
   line 712). `[container_git]` wins for its own `host`. For a remote on a host it does not name, or with no table,
   plan 4a has the plugin that holds the remote's host give its `[provides.host] git` sign-in. That sign-in is
   resolved at the clone and at each Deliver and given to the one-shot container by name, as `[container_git]`'s is.
4. **`compare_url`** ("Delivering", the answer's bullet: "`compare_url` is made only for a remote whose host is
   `github.com`"; about line 741). Plan 4a makes it the compare page the plugin holding the remote's host declares
   (`[provides.host] compare`), filled with the remote's own path and the two branches (a branch with a part that is
   empty, `.` or `..` fills nothing), whatever that plugin's state; `null` when no plugin declares one. GitHub's
   plugin declares the same address with `?expand=1`, so what the owner sees for github.com does not change.
5. **`delivery_credential_missing`'s sentence** ("Delivering", the refusals' bullet; about line 748). Plan 4a makes it
   A3's:
   - `Delivering needs a token for <host>. Sign in to <plugin> on this runtime, or add [container_git] with a token to
     secrets.toml.`, followed by why that plugin gave none, when one holds the host, with the host hint when `[container_git]`'s
     token is for another host;
   - else `Delivering needs a token for <host>: add [container_git] with a token to secrets.toml.`, with the host hint
     when `[container_git]`'s token is for another host;
   - for a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other
     than a-z, 0-9, `.` and `-`), `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as
     git.example.com, with no port.`, with the host hint when `[container_git]`'s token is for another host.
6. **What waits for A3** ("Delivering", the bullet "What waits for A3"; about line 752). A3's operation is the host
   role's bound action. The daemon's routes `GET`/`POST /v1/agents/{id}/pull-request` take the agent's id and read
   the repository, branch and base themselves; plan 4a makes them refuse a container agent that was not delivered
   (`not_delivered`). "Until A3, the owner opens the pull request from the compare page" becomes, with plan 4b: the bar
   above the chat offers `Open pull request…` beside Deliver once the agent is delivered and the plugin holding the
   host opens pull requests.
7. **The Isolation group's delivery note** ("The app", the line "Under it: `Delivering needs a token for the
   repository's host in secrets.toml, under [container_git] …`"; about line 827) (plan 4b's). Plan 4b makes it:
   `Delivering needs a token for the repository's host: [container_git] in secrets.toml (its host, github.com unless
   the table names another, is the one host it is given to), else the sign-in of the plugin that serves that host on
   this runtime. The agent never holds it.`

## Suggested split into plans

Built in order; each at most twelve tasks. The plans' code meets the lints
rules.md lists (no `.unwrap()` or `.expect()` outside tests, `# Errors` on a
public function returning a `Result`, no function over about 100 lines) and
never raises the gate's counted warnings.

1. **The record and the engine** (about 9 tasks). `Isolation`,
   `IsolationSettings`, the agent's `isolation` and `delivery` fields, the
   migration, the protocol number, `tools/contractgen` and the golden
   agents, agent defaults and their validation (the optional `isolation` of
   `AgentDefaultsRequest`); `--docker-bin` (and its place in
   `WRAPPER_FLAGS`), the lookup, `ENGINE_ENV_ALLOWLIST`, the guard,
   `.cargo/config.toml`, the check and its states, `container_engine` in the
   programs status; `fake-docker` and its tests; the daemon's log line.
   Needs decision 130's folder rule (`fix/folder-rule`) merged into `main`,
   so the lookup finds Docker Desktop's `docker` on a Mac.
2. **The container agent in the daemon** (about 12 tasks). The argument
   builders and the `TurnPlace` seam; `ProgramService::binding` and the
   program check of a container agent; the empty-snapshot environment, the
   collision and sign-in rules; creating (volumes, clone, branch, row, take-
   back); the turn, resume and failure texts; the guard that removes a
   container, the sweep and the stop path; close and `undelivered_work`;
   `[container_git]` in A1's secrets code; Deliver; the brief's place; intents
   and the exception for branches. Needs A1's agent environment (built) and,
   for a sharper sign-in sentence only, A2's assignment (not needed).
3. **The image, the app and the guides** (about 9 tasks). The Dockerfile
   text and `POST /v1/container-image/build`; the app's read of the programs
   status (unless E1's sixth plan has merged it); Settings' Isolation group;
   New agent's picker entries; the
   marks; Deliver and close texts; the New Workspace form's row and its
   first-connect push; `docs/isolation.md` and the other guides; the rebuilt
   acceptance list. Needs plan 2.

What each needs from parts not built: **A2** nothing (a token variable is
enough); **A3** nothing to merge, and the pull request is its action; **B2**
nothing (a container as a runtime is another part; the isolation setting is
per daemon, so it applies unchanged inside one); **B3** nothing: the New
form's `Runtime` choice is built, and the row goes under it (if B3's second
plan reworks the form first, the row moves with it); **E1** nothing: its
sixth plan's program rows, when merged, come before the Isolation group.

## Left to the builder

- The first Docker version that has every flag used (20.10 is the floor
  named here and is checked against the flags' documentation pages).
- How the clone stays out of the daemon's one agent-creation lock, which
  `create_agent_at` holds from the name's choice to the row: a name and id
  held as taken while the volumes and the clone are made outside it, the row
  saved under it again, is one way. A clone of minutes must not hold every
  other New agent.
- The Dockerfile's content and versions, the SHA-256 of mise's release, the
  base image's digest.
- The shell text of the credential helper, kept to one function with no
  secret.
- How the sweep lists and filters, how long each engine call may take (the
  numbers named are limits to keep), and where the engine service lives
  (beside `ProgramService`).
- The layout and spacing of the Settings group and of the picker's entries,
  in the app's voice.
- The `--init` flag's effect on the exit status read, and whether `docker
  run` forwards a TERM to the program in time to matter (the guard makes it
  not matter).

## Calls made for the owner (to verify)

1. **Where the choice is made: a runtime default plus a per-agent override.**
   Not per repository. The owner's words put it in a runtime's setup.
2. **Folder is not a choice.** It stays what a repository without source
   control gets; worktree is what one with it gets; the choice is worktree or
   container.
3. **Worktree stays the default** [owner: "worktree is the default"]; the
   daemon never falls back silently from container to worktree.
4. **A container has its own clone, made inside it, in volumes.** Nothing of
   the owner's folders is mounted. It starts from the remote, so unpushed
   local work and local-only branches are not in it.
5. **A container per turn, volumes per agent.** One container of an agent at
   a time; none between turns. A turn is stopped with `docker rm -f`.
6. **The daemon pushes, not the agent**, with a credential that is never in
   the agent's container. The owner presses Deliver; a push is not automatic.
7. **The push credential is a `[container_git]` pointer in `secrets.toml`**
   (token, optional user, optional host, default `github.com`), over HTTPS
   only; an ssh remote is refused. The token is offered to that host alone,
   because the remote it would otherwise follow is read from a repository an
   agent may share and change (decision 177 of the roadmap).
8. **A repository with git and no remote cannot use a container**
   (`needs_remote`); it is not given a pull request it cannot deliver.
9. **The model sign-in must be a token variable** in `[agent_env]`; an
   own-folder login or a machine login cannot reach a container.
10. **Claude Code only** in a container for now; agy (keyring) and Codex
    (parked) are refused with a sentence. *Changed after the cleanup:* a
    container agent's program check asks for the program's binding only
    (`ProgramService::binding`), not for a `claude` on the computer: the
    image's `claude` is what runs, so whether the computer's is missing, too
    old or passed over by the folder rule says nothing about it. Cost if
    wrong: a container agent is made where the computer has no usable
    `claude`, which is harmless, since the image's runs. (Accepted by the
    coordinator, 2026-12-05.)
11. **The engine is the `docker` command**, found by the lookup (the
    daemon's `PATH`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`
    and `~/.docker/bin`) under the folder rule every command meets, or given
    by `--docker-bin` for tests and unusual installs; the daemon never
    installs it; the guard is `SMITHAGENTS_NO_ENGINE_LOOKUP`, under which
    only the flag counts. *Changed after the cleanup:* the rule is the one
    decision 130 leaves (`fix/folder-rule`: on macOS a folder writable by
    `admin` or `wheel` passes), so Docker Desktop's link in `/usr/local/bin`
    or `~/.docker/bin`, which leads into `/Applications`, is found with no
    setting; `~/.docker/bin` is named as a lookup folder (Docker Desktop's
    per-user install); a flag whose file cannot run is `file_unusable`. Cost
    if wrong: a `docker` outside those folders and the daemon's `PATH` needs
    a daemon started by hand with `--docker-bin`, as the app and a remote
    start give no flag.
12. **The image is built only when asked**, from a Dockerfile in the daemon,
    with mise (checked by checksum); or the owner names an image. The daemon
    never pulls one.
13. **Defaults of a container:** 4096 MB, 2 CPUs, 512 processes, the
    engine's default network (no egress filter), non-root, no capabilities.
14. **Intents from a branch of this computer** (base branch, feedback) are
    always worktree agents, whatever the default.
15. **Closing a container agent with undelivered work asks**; closing
    removes its volumes.
16. **The pull request itself waits for A3.** B4 hands the pushed branch, the
    base, the remote address and an optional GitHub compare link; it never
    runs `gh` for a container agent.
17. **`worktree_path` of a container agent is an empty folder of the daemon's**
    and is not shown; no field is renamed.
18. **The New Workspace form's isolation row** is kept in the app's list entry
    and sent at first connect, as the daemon does not exist when the form is
    filled; it may move to B3's plan. *Changed after the cleanup:* the row
    serves both `This computer` and `Another machine, over SSH`, since that
    choice is built on `main` (B3's first plan; the first text had a remote
    runtime wait for B3's form, which it had missed). Cost if wrong: one row
    hidden for the SSH choice.
19. **The daemon runs the engine only when a container agent or setting
    exists**, never at start otherwise.
20. **Docker Desktop's numbers:** the machine's memory and CPU readings do not
    see a container there; the per-container caps are what holds it.
