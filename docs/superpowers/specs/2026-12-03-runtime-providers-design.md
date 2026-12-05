# Runtime providers: machines that SmithAgents makes for a runtime (Design)

Status: draft for the coordinator's approval, 2026-12-03; refreshed 2026-12-05.
Part B2 of "Roadmap after folder mode (2026-11-28)" in
`2026-11-23-smithagents-architecture-design.md`.
Written against `main` at commit 7c81503; checked again against `main` at `b426656`, after
the cleanup of 2026-12-04/05 (`PROTOCOL` 9, state migrations 0001 to 0012, plugin contract
3). What changed is listed under "After the cleanup of 2026-12-05".
Plans: six, listed under "The plans".

Legend: **[owner]** = the owner's own words, with their date. **[direction]** = asked
by the owner as a question, answered yes by the coordinator, not confirmed.
**[built]** = as the code on `main` has it. **[my call]** = the designer's decision,
not the owner's words; each is numbered (C1, C2, …) at the end, "Calls made for the
owner (to verify)".

**What this document could not do.** The designer had WebSearch only, no page
fetch. Every fact about Coder, RunPod and Thunder Compute below comes from search
summaries of their public pages, whose addresses are given where the fact is used.
No page was opened whole, no program or API of any provider was run or called, no
account made. Where a provider's own field name, path or limit matters and was not
seen, the text says "to confirm" and the provider's plan has a first task that reads
the page again and records what it says (the same discipline as the agy recordings).
Docker's command line is described from the designer's knowledge of it, to confirm
in the same way.

## Intent

The owner wants a runtime to be more than "this computer" or "a machine I already
have": SmithAgents should make the machine, too. A **runtime provider** is a plugin
that creates, starts, stops and deletes a kind of machine and tells SmithAgents how
to reach it; the machine becomes a runtime of a Workspace, and everything built in B1
(install the daemon, recover, the data path) and B3 (several runtimes, the
selector, per-runtime limits and sign-ins) then applies to it.

Four providers are named: **a container on this computer**, **Coder**, **RunPod**,
**Thunder Compute**. Three of them cost money, one is free, all four are reached
differently, and a mistake with any of them is paid for in money or in lost work. So
the design is mostly about the contract between the product and a provider, and
about three things a person must never lose to a slip: the question before anything
is created, a record that survives a crash so that no paid machine is forgotten, and
the plain statement of what stays and what is lost when a machine is stopped or
deleted.

## The owner's words

- 2026-11-28: "the daemon can [run] locally or remote as well or in some container."
- 2026-11-28: "the daemon should run [in the] same [place] that the agents run - so
  [the] limit is owned by each instance of a daemon." Limits per daemon, never
  summed or shared.
- 2026-11-29: "should we also have remote runtime providers to expand the offeriing
  beyond coder, runpod" (a question; the coordinator answered yes: a plugin
  CATEGORY, beside "context providers and agent providers" which the owner named:
  "we can have categories for like context providers and agent providers").
- 2026-11-29: "add Thunder Compute as another planed remote runtime."
- 2026-11-29, on "a container on this computer", asked whether they meant agents in
  containers under a native daemon or a daemon inside a container: "plan both". The
  first is B4 (designed apart). The second is this part's: a container on this
  computer is a KIND OF RUNTIME, its daemon inside it, made by a runtime provider
  beside Coder, RunPod and Thunder Compute.
- 2026-11-29: "I have several instances of Claude subscriptions and want isolated
  runtimes to use their own assigned sign-ins."
- 2026-11-29: "Coder, Runpod, THunder Compute should be their own estimates": each
  provider is its own section here, its own plan, its own line in every list.
- Earlier rules that bind: a Workspace is the grouping made in the app and never
  "runs on", "is on" or "moves to" a machine; its runtimes are where daemons run;
  "a runtime is a destination where a daemon runs and manages its agents" (2026-11-30);
  plugins are not all command-line integrations; the product installs tools with
  mise when asked (2026-11-29); creating or deleting a machine spends the owner's
  money and always asks first.

What the owner did NOT say, decided here and listed at the end: which daemon hosts a
provider; the credential; what the app shows while a machine is made; stopping a
machine that holds working agents; the price before creating; the container engine
and image; and which provider is built first.

## Goals

- One contract, `[provides.runtime]`, in the declaration-plus-binding form of
  `[provides.agent]`; four built-in providers behind it; a fifth is a plugin and a
  daemon adapter, no change to the app.
- A person picks a provider in the form that adds a runtime, reads one question that
  names the provider, the machine, the cost if it is known and where the credential
  comes from, and nothing is made before they say yes.
- No machine is ever forgotten: a record is written before the provider is asked, and
  every machine SmithAgents made is listed with its state and a Delete, whether or
  not it became a runtime.
- Stop, Start and Delete of a machine are each asked, each says what stays and what is
  lost, and never happen by themselves (no auto-stop, no auto-wake).
- The runtime a provider makes is a B3 runtime like any other, with its own daemon,
  limits, sign-ins and secrets.
- Everything is tested with fakes on loopback; no test touches a real container
  engine, a provider, an account or the network.

## Non-goals

- Anything that decides to create, stop or delete a machine on its own: autoscaling,
  an idle timer, waking a machine before a connect, "the cheapest machine". A person
  presses each.
- A price table kept inside SmithAgents. A price is shown only when the provider says
  it (or the container, which is free).
- A third party's runtime provider: built-in only, as for agent providers, until
  approving a third party's commands is built.
- Building a Linux daemon or a release pipeline: the install copies the daemon the
  owner supplies, as B1 decided (decision 8's last line).
- Cloning a repository into a machine (A3). A repository on a machine is added by its
  path there, as B1 has it; the container may mount a folder of this computer, by the
  owner's choice.
- Agent isolation (B4): an agent in a container under a native daemon is not a runtime.
- Podman, Kubernetes, remote Docker hosts: left to a later provider.

## Anti-goals

- A machine that costs money and was never asked about. A create that is repeated by
  itself after an answer that may have reached the provider.
- A provider's token written anywhere by value: in the app's list, the daemon's
  database, a log, an event, an answer, a command line, an ssh configuration, a
  record's `options`.
- A change to the owner's own files: their `~/.ssh/config`, their `known_hosts`, their
  Coder or Docker configuration. What SmithAgents writes goes under the daemon's own
  folder on this computer.
- A daemon on a paid machine that listens on a public port (see C9).
- A sentence that says a Workspace runs on, is on or moves to a machine; a Coder space
  called a "Space" by itself; the older product name.
- A test that runs a real `docker`, `coder`, `ssh`, `mise`, any agent program, or
  reaches any host but loopback.

## Constraints (what is built)

- **The plugin manifest and its roles** [built]: `crates/plugin-protocol/src/manifest.rs`.
  `Provides { secrets, agent }` (`#[non_exhaustive]`), `AgentRole` (declaration) with
  `AgentCommand` (binding: `adapter`, `command`, `plan_windows_args`, `fixed_env`),
  `CommandDecl` (`name`, `label`, `min_version`, `install_url`, `install` (mise), `env`:
  variable to one of the manifest's secret keys), `SecretDecl` (`key`, `label`, `help`,
  `hosts`, `from_command`), `SettingDecl` (`kind` `text`, `list` or `bool`), `hosts`.
  Manifests are forward-compatible since the cleanup (its Area 2): `Manifest::parse` loads
  a manifest with a key it does not know and adds `ManifestNote::UnknownField { path }`
  ("manifest field "provides.runtime" is not known to this build, so it is ignored");
  `Manifest::parse_strict` refuses it (authoring, CI, packing). So on `main` a manifest
  with `[provides.runtime]` loads and provides nothing; it is not refused. The plugin
  contract is `CONTRACT_VERSION` 3 (`crates/plugin-sdk/src/lib.rs`, loading 1 to 3);
  plugins are WASM or commands, and embedded ones `in-process` (no `dylib`). A plugin's
  status (`GET /v1/plugins`) lists `provides` (`context`, `agent`, `secrets`;
  `crates/server/src/plugins/manager/status.rs`), and the agent-programs design reserves
  the word `runtime` there.
- **Built-in plugins are embedded** (`crates/server/src/plugins/embedded.rs`, its
  `EMBEDDED` list of four, and `agents.rs`): host `in-process`, `PluginBackend::ManifestOnly`,
  enabled at the start, `builtin: true`, ids reserved from every plugin folder; discovery
  refuses an installed plugin that declares an agent role with `INSTALLED_AGENT_PROVIDER`
  (`crates/server/src/plugins/discovery.rs`).
- **The daemon runs commands, never the plugin** (`plugins/command_host.rs`,
  `crates/plugin-host/src/commands.rs`, `CommandFinder`): a command is looked up in
  `PATH`, SmithAgents' own mise shims (`<home>/mise/data/shims`, first), the person's
  mise shims, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`; version-checked
  with `MISE_NOT_FOUND_AUTO_INSTALL=false`. **The folder rule** (the cleanup's Area 3,
  kept strict by decision 123): every folder on the way to the file, links followed, must
  be the person's or root's and writable by neither its group nor others (a group that is
  the person's private group excepted), and the file likewise. On a Mac,
  `/opt/homebrew/bin` and `/usr/local/bin` (`0775`, group `admin`) are refused until
  `chmod g-w`; Docker Desktop's `docker` is a link from `/usr/local/bin` (or
  `~/.docker/bin`) into `/Applications/Docker.app/…`, and `/Applications` is `0775`, group
  `admin`, so it is refused even after that. A file a daemon flag gives
  (`OverrideTo::Path`) is run as given, whoever can write it. **Variables**: a command
  gets only an allowed list from the daemon's environment (`set_command_env` in
  `crates/plugin-host/src/secrets.rs`: `BASE_ENV_ALLOWLIST` with `PATH`, `HOME`, `USER`,
  `SHELL`, locale, XDG, TLS and proxy variables; the platform's, such as `SSH_AUTH_SOCK`;
  a per-program extra list such as `GH_ENV_ALLOWLIST`), then the secrets its manifest's
  `env` names, then what the daemon's code sets; never a `SMITHAGENTS_*` one. Flags in
  `crates/smithagentsd/src/main.rs` (`--claude-bin`, `--agy-bin`, `--codex-bin`,
  `--work-bin`, `--git-bin`; `program_finder`, `GUARD_NOTICE`); the guards
  `SMITHAGENTS_NO_PROGRAM_LOOKUP` (exactly `1`; `crates/server/src/plugins/agents.rs`)
  and `SMITHAGENTS_NO_MISE_INSTALL`, both set by `.cargo/config.toml` for everything
  cargo starts (decisions 100 to 102).
- **The plugin host's HTTP service and actions** (`HostServices` in
  `crates/plugin-host/src/services.rs`, its client in `http.rs`; decisions 93, 106, 108):
  requests only to a manifest's declared `hosts`, names resolved to public addresses only,
  no redirect, no proxy, no decompression (`Accept-Encoding: identity`), a secret put in a
  header by the host, every answer of an action's send masked. `HttpPolicy`
  (`allow_insecure_loopback`, "tests only", built in code) lets `http://127.0.0.1:<port>`
  through.
- **Secrets** (A1, `crates/core/src/secrets.rs`, `crates/server/src/secrets/`): a secret
  is a pointer (variable, provider, command) in the daemon's `secrets.toml`; states
  `ok / not_set / empty / signed_out / unavailable / failed`; origins are shown, values
  never. A plugin's missing secret holds it as `needs_setup`.
- **The remote link** (B1, `crates/client/src/remote/`, rebuilt by the cleanup's Area 7):
  the trait `Remote` (`config`, `check`, `start`, `route`, `forward`, `copy`, `activate`,
  `stop`, `log`, `check_machine`, `ask_running`; `ops.rs`) with one implementation,
  `SshRemote`. What runs on the other machine is no longer a script language: each
  operation streams one `.sh` file of `crates/client/src/remote/scripts/` (`check.sh`,
  `start.sh`, `activate.sh`, `legacy_stop.sh`, `legacy_log.sh`, `machine.sh`,
  `tools_bootstrap.sh`, `own_connection.sh`; the constants `CHECK_SCRIPT` … keep their
  names) on standard input to `sh -s -- <nonce> <arguments>` (`Ssh::run_stdin_script`), its
  answer framed between `BEGIN <nonce>` and `END <nonce>`; the copy is the one-line
  `copy_unpack_command()` (`sh -c '…' smithagents <arguments>`) with the tar stream on
  standard input (`Ssh::run_with_input_command`). Once a daemon is installed there, the
  `.sh` files hand over to its own subcommands, `smithagentsd status | stop | log | tools |
  start | activate | verify-copy` (`crates/smithagentsd/src/remote_ops.rs`), which hold
  `<home>/run/control.lock` and print one JSON line; `smithagentsd start` launches the
  daemon with `--no-idle-exit` (under `systemd-run --user --scope` when the user's manager
  lingers, else in a process group of its own). Every `ssh` gets the options of
  `crates/ssh-options` (`BatchMode=yes`, `ControlMaster=no`, `ControlPersist=no`, …), which
  `tools/fake-ssh` shares and which refuses any other option; a host-key or sign-in
  failure is not retried. `RemoteConfig { ssh_program, destination, ssh_port, home, https,
  https_address }` has no credential: the daemon's token and certificate fingerprint are
  read over the channel at each connect. `Connector` (`connect.rs`) points a `Relay`
  (which the app's `Client` reaches over a `0600` Unix-domain socket, the cleanup's Area 6)
  at HTTPS pinned to the fingerprint (`Upstream::Tls`), at the lockfile's `tls.port` on
  `https_address` (else the host `ssh -G` names), or at an SSH port-forward's socket
  (`Upstream::Plain`); `run_install` (steps `Ssh`, `Check`, `Copy`, `Start`) copies a
  daemon the owner supplies (`<app home>/daemons/<os>-<arch>/`), never builds or
  downloads one. Tests fake the channel (`FakeSsh`, `FakeRemote`, `ScriptedRemote` in
  `tools/test-support/src/remote.rs`, the binary `tools/fake-ssh`); the scripts' own tests
  are `crates/client/tests/remote_scripts.rs`, under each shell of its `shells()`.
- **The app's list** (B3, `crates/app/src/workspaces.rs`): B3's FIRST plan is on `main`:
  `Workspace { id, name, runtimes }` (`runtime`, then `more_runtimes`, of which "this
  version uses the first only"), `Runtime { id, name, connect, place }`, `Place::{
  ThisComputer, Ssh(SshRuntime) }`, `RuntimeEntry::Kept { why: Kept::NewerKind |
  Kept::Unreadable, raw }` (a kind this build does not know is listed and kept whole),
  keys the app does not know are kept by every version; `connect` is "written only when
  false" and "nothing acts on it yet". B3's SECOND plan (several runtimes, "Add
  runtime…", the Runtime selector, the rules D11 (a daemon belongs to one Workspace), D12
  (a machine is one runtime of a Workspace), D14 (16 runtimes)) is built on
  `feat/several-runtimes` and merges first after the cleanup (decision 128); its THIRD
  plan ("Stop connecting", D29, which acts on `connect`) is not written. B3's D43 says: "a
  machine the provider stopped is a runtime the app does not connect to"; B2 "must not
  assume that a Workspace has a runtime on this computer".
- **The built-in Workspace** `local` always exists, its first runtime is this computer
  with the app home as its daemon's folder (D9); the app starts that daemon natively
  (`ensure_daemon_with` in `crates/client/src/ensure.rs`: it probes `run/daemon.lock`,
  checks the pid, asks `GET /v1/identify?nonce=…` before it sends the token, then
  health), and it exits when idle (`IdleMonitor` in `crates/server/src/lifecycle.rs`: no
  WebSocket client and no agent with a turn in flight for the whole timeout; the count of
  running agents is a closure given in `crates/smithagentsd/src/main.rs`).
- **The forms and questions** (`crates/app/src/views/workspaces/form.rs`, `steps.rs`,
  `check.rs`, `remove.rs`; `views::question::ask`: Cancel is the default and Enter is
  Cancel; one operation at a time, run by the root on its `RemoteRunner`
  (`crates/app/src/remote_runner.rs`, `app_root/runs.rs`); steps with "Try again", Cancel
  only while the copy runs). `workspace_vm.rs` holds the page's sentences as constants or
  small functions, `install_vm.rs` the steps' ("Connect over SSH", "Check the machine",
  "Copy the daemon", "Start the daemon"). The shell's state is seven domain entities
  (`crates/app/src/shell_state/domains.rs`, the cleanup's Area 8); the Workspaces page is
  the root's. The app has no editor of a plugin's settings yet (`PUT
  /v1/plugins/{id}/settings` and the client's `set_plugin_settings` exist; `form_vm.rs`
  is written to serve one). `crates/app/tests/vocabulary.rs` reads `crates/app/src`,
  `crates/client/src`, `crates/host-desktop/src` and the guides and fails on phrases that
  call a Workspace a place; `crates/server/tests/vocabulary.rs` reads `crates/server/src`
  and `crates/core/src` (D49), not `crates/smithagentsd/src`.
- **The wire**: `smithagents_core::PROTOCOL` is 9 (`crates/core/src/lib.rs`);
  `EventKind::TYPES` has 13 types (`crates/core/src/event.rs`) and a client that meets
  another skips it; an error is `{ "error": <code>, "message": <text> }` (`ApiError` in
  `crates/server/src/api/error.rs`, `ErrorBody` in core); the routes are modules of
  `crates/server/src/api/`. `WIRE_SCHEMA_HASH` is computed by `crates/core/build.rs` from
  `crates/core/wire-schema.json`, which `tools/contractgen` writes, with
  `web/src/generated/wire.ts`, from its own list of wire types (each deriving
  `schemars::JsonSchema` under core's `schema` feature). A link accepts a daemon of the
  app's own version and protocol only.
- **The store**: two databases since the cleanup, `smithagents.db` (state,
  `crates/server/migrations/`, newest `0012_drop_legacy_plugin_cache.sql`) and the plugin
  cache `smithagents-cache.db` (`crates/server/migrations_cache/`), behind read and write
  pools (`crates/server/src/store/`, a folder of modules). `0013` to `0015` are given to
  plans not built (decision 127); this part takes **`0016`**, in the state database.
- **The code's lints**: the Cargo workspace's clippy lints include `unwrap_used`,
  `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines` and
  `cognitive_complexity`; the plans' new and changed code meets all six (rules.md).

## Approaches considered

### Which daemon hosts a runtime provider

| | What it is | Gives | Costs |
|---|---|---|---|
| A. This computer's daemon, the one the app starts natively (the app home's) | The provider plugins run in the daemon of the built-in Workspace's this-computer runtime; the app keeps a small client to it | The new machine has no daemon yet, and this one always exists (D9). The account's token lives where the owner already keeps secrets (`secrets.toml` of that daemon, A1). One credential serves every Workspace. The commands (`docker`, `coder`) run on the computer that has them. Plugin machinery (secrets, commands, hosts, masking) is reused whole. | It is one more thing the app's own daemon does; it must not exit while a machine operation runs. |
| B. The app itself, as a library | Client code calls each provider | No daemon needed | A second plugin system with its own secrets, commands and masking; the daemon "persists no credential" rule has nothing to apply to; against "a provider is a plugin" [direction]. |
| C. The daemon on the machine it creates | | None: it does not exist yet | Impossible for the first step. |

**Chosen: A** (C1). The provider daemon is the app home's daemon, whichever Workspace is
open, and it is the same process as the built-in Workspace's runtime. The app reaches it
with a client of its own (`ensure` is idempotent: it finds the running one or starts
it). Cost if wrong: a provider's work stops when the app's own daemon is stopped by hand;
an operation in flight keeps it alive (below).

### The binding of a provider

| | Gives | Costs |
|---|---|---|
| Command only | One form for all four; the product already finds, version-checks and installs commands | RunPod's and Thunder Compute's programs are thin wrappers of their APIs; whether each program reads its token from the environment (and not only from a file it wrote) is not known; a file the program wrote is a credential the product did not place |
| HTTP only | No program to install; JSON from a loopback fake is the easiest test; price and state come in the API's own words | Coder's creation is a long build only its program drives well; Docker's API is a socket |
| **Both, by provider** | The contract is independent of how a provider is reached (the owner's rule), and the two bindings are real, not imagined | Two bindings to build and test |

**Chosen: both** (C2). `[provides.runtime.command]` for the container (`docker`) and Coder
(`coder`); `[provides.runtime.http]` for RunPod and Thunder Compute (their REST APIs, which
their own programs wrap). Same declaration for all four.

### How a container on this computer is reached

| | What it is | Gives | Costs |
|---|---|---|---|
| 1. sshd in the container | The image runs an SSH server; a port is published; the app uses `ssh` | "Whatever a provider creates ends as an SSH destination" holds for all four; B1 works unchanged | A host key, a key pair and a published SSH port for a thing on the same computer; the image must carry sshd and a key; the owner's `known_hosts` or a file of ours must hold a key that changes with every container |
| **2. The engine's exec as the channel** | The app streams the same `.sh` files through `docker exec -i … sh -s --`, copies the daemon with `tar` through the standard input of the same one-line command, and reaches the daemon's HTTPS port on a port published on `127.0.0.1` | No key, no host key, no SSH server, nothing exposed beyond this computer; the scripts, the daemon's subcommands and every parser are reused | A second implementation of the transport under `SshRemote` |
| 3. Published port and token by `docker cp` | | | The token is read by another route than the scripts: a fork of the connect logic |

**Chosen: 2** (C3). The built transport is exactly the seam: `SshRemote` streams B1's `.sh`
files and the copy's command through `Ssh`; a container's remote streams the same ones
through the engine's exec. The
rule the coordinator proposed ("whatever a provider creates ends as an SSH destination")
is restated: **whatever a provider creates ends as a channel that runs B1's scripts**:
an SSH destination for Coder, RunPod and Thunder Compute, the engine's exec for a
container. B1's install, recovery and data path apply to both.

## The design

### Words

| Word | Meaning here |
|---|---|
| Runtime provider | A built-in plugin that declares `[provides.runtime]`: it makes machines for runtimes. Category word `runtime`. |
| Machine | What a provider makes: a container, a Coder space, a RunPod pod, a Thunder Compute instance. Each provider's `machine_label` says its own word. "A machine" in a sentence of the product is the neutral word. |
| Coder space | Coder's own word for its machine, always said in full. The grouping is never a "Space". |
| Provider daemon | The daemon of the app home (C1). Not a word the app shows. |
| Machine record | The row of `runtime_machines` that the provider daemon keeps for a machine it made. |
| Runtime of kind `machine` | The app's list entry for a runtime on a provider's machine (below). |

### The category: `[provides.runtime]`

A plugin is a runtime provider when its manifest declares `[provides.runtime]`. Its
status (`GET /v1/plugins`) lists `"provides": ["runtime"]` (the member and the word
reserved by the agent-programs design; `runtime` comes after `secrets` in the list's order).
The plugin contract does not change: `CONTRACT_VERSION` stays 3, and the four manifests say
`contract = 1`, as the embedded agent providers' do (a role is not a contract change).

**The declaration** says what is provided; **the binding** says how it is fulfilled,
as for `[provides.agent]` and `[provides.agent.command]`:

```toml
# Coder, embedded in the daemon
id = "runtime-coder"
name = "Coder"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "coder"
label = "Coder"
min_version = "2.0.0"                      # set by the provider's plan from its recording
install_url = "https://coder.com/docs/install"
# install = { mise = "..." }               # only where mise's registry has it (measured, as decision 97)
env = { CODER_SESSION_TOKEN = "token" }    # the secret reaches the command by environment only

[[secrets]]
key = "token"
label = "Coder session token"
help = "Made in Coder under Account, Tokens. Point this at a variable, a command or a provider."

[[settings]]
key = "url"
label = "Coder address"
kind = "text"                              # a https address, checked

[provides.runtime]                         # the declaration
machine_label = "Coder space"
reach = "ssh"                              # "ssh" or "exec": the channel B1's scripts run through
price = "none"                             # "api", "none" or "free"
keeps_disk_when_stopped = true             # says what a Stop leaves (a sentence is chosen from it)
[[provides.runtime.options]]               # what the create form asks, in order
key = "template"
label = "Template"
kind = "choice"                            # "text", "number" or "choice"
required = true
dynamic = true                             # choices come from the adapter's `choices` operation

[provides.runtime.command]                 # the binding: how it is fulfilled
adapter = "coder"                          # one of the daemon's compiled-in adapters
command = "coder"                          # one of the manifest's [[commands]]
```

A provider reached over HTTP (RunPod; Thunder Compute alike) has the same declaration and
a different binding:

```toml
id = "runtime-runpod"
name = "RunPod"
version = "0.1.0"
contract = 1
host = "in-process"
hosts = ["api.runpod.io"]                  # to confirm against the live API reference

[[secrets]]
key = "api-key"
label = "RunPod API key"
help = "Made in RunPod under Settings, API Keys. Point this at a variable, a command or a provider."
hosts = ["api.runpod.io"]

[provides.runtime]
machine_label = "RunPod pod"
reach = "ssh"
price = "api"
keeps_disk_when_stopped = true
# [[provides.runtime.options]] gpu, image, disk_gb, ssh_public_key: see the RunPod section

[provides.runtime.http]                    # the binding
adapter = "runpod"
host = "api.runpod.io"                     # one of the manifest's hosts
secret = "api-key"                         # one of the manifest's secrets, sent as the bearer token
```

**Rules**, each with a `ManifestError` and its `rule()` sentence; a manifest that breaks
one is refused:

| Rule | `rule()` |
|---|---|
| `[provides.runtime]` needs exactly one of `.command` and `.http` | `a runtime provider needs one binding: [provides.runtime.command] or [provides.runtime.http]` |
| `machine_label`: 1 to 24 characters, one line, no control character | `a runtime provider's machine_label is not a short plain word` |
| `reach`: `ssh` or `exec`; `price`: `api`, `none` or `free` | `a runtime provider's reach or price is not one the contract knows` |
| `[[provides.runtime.options]]`: at most 12; each `key` `^[a-z][a-z0-9_]{0,31}$` and unique, `label` 1 to 60 characters, `kind` `text`, `number` or `choice`; `choices` (static, at most 32 `{value,label}`) or `dynamic = true` only with `choice`; `default` optional, by its kind | `a runtime provider's options are not valid` |
| `.command`: `command` is one of the manifest's `[[commands]]`; `.http`: `host` is one of `hosts`, `secret` one of `secrets` that lists that host | `[provides.runtime] names a command, host or secret the manifest does not declare` |
| A secret that a command's `env` names, in `.command`, is allowed (an agent provider's is not): the runtime provider is the one thing that holds its account's credential | none: not a rule |
| The same adapter word twice among loaded plugins: the embedded one wins | `not_honoured`: `[provides.runtime.…] names the adapter "NAME", which another plugin provides, so this one provides no machines` |

What depends on the daemon rather than the file goes to `not_honoured`, one sentence each,
as for agents: an `adapter` this daemon does not have (`…which this daemon does not have,
so it is unsupported here and provides no machines`).

**Tested against a third binding, in the head.** A provider reached through a Kubernetes
API or a cloud SDK would add `[provides.runtime.<something>]` and change nothing in
`[provides.runtime]`: `machine_label`, `reach`, `price`, `keeps_disk_when_stopped` and the
options say nothing about a process, a header or a path. The declaration is therefore
independent of how a provider is reached, as the owner asked.

**What stays in the daemon.** The plugin is data. The daemon runs the command or makes the
request, parses the answer (each adapter is compiled-in code: `container`, `coder`, `runpod`,
`thunder`), keeps the record, applies the time limits, masks, and refuses. A plugin never
runs a process or sees a credential.

**Only built in.** An installed plugin (under `<home>/plugins/`) that declares
`[provides.runtime]` is refused at load by discovery, beside `INSTALLED_AGENT_PROVIDER`, with
the fixed form of every refused folder: `plugin.toml is not valid here: an installed plugin
cannot provide runtime machines until approving a third party's commands is built`. (On
`main` today such a folder loads with the unknown-field note and provides nothing; the
refusal is this part's code.) The four are embedded (the `EMBEDDED` list grows from four
to eight), `builtin: true`, enabled at the start; ids `runtime-container`,
`runtime-coder`, `runtime-runpod`, `runtime-thunder` are reserved from plugin folders.

**The state of a provider** (a member of its status in `GET /v1/runtime-providers`, below)
is `ready`, `needs_setup` (a secret or a setting is missing, the program is missing or too
old, the engine is not running), `disabled` (turned off like any plugin) or `unsupported`
(no such adapter). Each has the sentence of the plugin machinery already built, plus the
provider's own for a stopped engine.

### Where a provider runs

The provider daemon is the daemon of the app home (C1). The app holds a `ProviderClient`
to it (`ensure_daemon_with` on the app home and the app's `daemon_bin`, with the identity
probe before the token, then a `Client`), made when a screen that needs it opens and kept
while an operation runs or a screen is open. Its calls run on the root's `RemoteRunner`,
as the page's operations over SSH do; the Machines section's state is the root's, not one
of the shell's domains, since a machine is no Workspace's. When the open Workspace is the
built-in one, its shell and the client share the same daemon, not the same connection.

**Idle exit.** The daemon exits when idle. A machine operation (`busy` on any record, or a
`plan` made in the last 10 minutes) counts as activity: the closure that counts running
agents for `IdleMonitor` (`crates/smithagentsd/src/main.rs`) adds the provider service's
count, so the daemon never exits in the middle of a create. If the daemon is stopped by
hand meanwhile, see "Crash safety".

**What it is not.** It is not a parent of the machine's daemon: once the machine runs, its
daemon is reached by the runtime's own link as any runtime's. The provider daemon only
creates, starts, stops, deletes, reads state and says how to reach.

### The record and the rule that no machine is forgotten

Migration `0016_runtime_machines.sql` in `crates/server/migrations/` (the state database,
`smithagents.db`; the number decision 127 gives this part), read and written by a new
`crates/server/src/store/runtime_machines.rs` through the store's write pool:

```sql
CREATE TABLE runtime_machines (
  id             TEXT PRIMARY KEY,          -- uuid, made by the daemon
  provider       TEXT NOT NULL,             -- the plugin id
  name           TEXT NOT NULL,             -- what the person typed, as the person sees it
  provider_name  TEXT NOT NULL,             -- what the provider is asked to call it (see below)
  provider_ref   TEXT,                      -- the provider's own id, once it answered
  state          TEXT NOT NULL,             -- creating | running | stopped | deleted | failed | unknown
  busy           TEXT,                      -- creating | starting | stopping | deleting | refreshing
  options        TEXT NOT NULL,             -- JSON: what was asked; never a secret
  price          TEXT,                      -- JSON of the Price shown when it was approved
  error          TEXT,                      -- one sentence, masked
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL,
  state_at       TEXT                       -- when the state was last read from the provider
);
CREATE UNIQUE INDEX runtime_machines_name ON runtime_machines(provider, name) WHERE state <> 'deleted';
```

No credential, no address and no token is stored: an address is read from the provider each
time (it changes for RunPod and Thunder Compute); a secret is only a pointer in
`secrets.toml`.

**Journal before spending.** A create writes the record (`state = creating`, `busy =
creating`) and its `provider_name` BEFORE the provider is asked. `provider_name` carries the
record's id so that a machine at the provider can be matched to its record by name:
`smithagents-<first 8 of the id>-<name>` cut to the provider's name limit (a Coder space
keeps the typed `name`, which Coder requires to be unique for the account, and a container's
is `smithagents-<id8>`). An answer that did not come (a timeout, a closed connection) after
the request was sent leaves `state = unknown`, `busy = null`, with the sentence "The request
may have reached <provider>. Nothing was tried again. Refresh to look for <name> there."
`refresh` lists the provider's machines and adopts one whose `provider_name` matches. **No
create or delete is ever repeated by the daemon**; a person presses Create again, and the
second plan says so if an `unknown` record of the same name exists.

**Crash safety.** At the daemon's start every record with `busy` set gets `busy = null`,
`state = unknown` and the sentence "SmithAgents stopped while this was running. Refresh to
read its state." Nothing is resumed.

**A cap**, against a loop that spends: at most 4 machines per provider not in state
`deleted` (a constant, `MAX_LIVE_MACHINES_PER_PROVIDER`); a fifth is refused (409
`too_many_machines`: "There are already 4 machines made with Coder. Delete one first.").

**Kept after deletion.** A `deleted` record is shown dimmed and removed 24 hours later (at
the daemon's start and once a day), or at once by Forget.

### The wire

All new types live in `smithagents_core::runtime` (a new module), `serde` with
`rename_all = "snake_case"`, each deriving `schemars::JsonSchema` under core's `schema`
feature and added to `tools/contractgen`'s list, so `crates/core/wire-schema.json`,
`web/src/generated/wire.ts` and `WIRE_SCHEMA_HASH` change with them (their own tests say
when they are stale).

```rust
pub enum MachineState { Creating, Running, Stopped, Deleted, Failed, Unknown }
pub enum Busy { Creating, Starting, Stopping, Deleting, Refreshing }
pub enum ProviderState { Ready, NeedsSetup, Disabled, Unsupported }
pub enum Spends { No, Maybe, Yes }          // a container: no; Coder: maybe; RunPod, Thunder: yes

pub struct Price {                           // decimal strings: no float is ever shown
    pub amount: String,                      // "0.35"
    pub currency: String,                    // "USD"
    pub per: String,                         // "hour"
    pub what: String,                        // "1 RTX A6000, 8 vCPUs, 100 GB disk"
    pub while_stopped: Option<String>,       // one sentence the adapter chose, or null
}

pub struct RuntimeProvider {
    pub plugin_id: String,                   // "runtime-coder"
    pub name: String,                        // "Coder"
    pub machine_label: String,               // "Coder space"
    pub state: ProviderState,
    pub message: Option<String>,             // the state's sentence
    pub needs: Vec<Need>,                    // what to set up, each with its label
    pub spends: Spends,
    pub price_page: Option<String>,          // an https page that says what it costs, when it has no price in its API
    pub options: Vec<OptionDecl>,            // as declared
    pub live: u32, pub cap: u32,             // machines not deleted, and the cap
}
pub struct Need { pub kind: String /* "secret" | "setting" | "program" | "engine" */, pub key: String, pub label: String }

pub struct RuntimeMachine {
    pub id: String, pub provider: String, pub name: String, pub machine_label: String,
    pub state: MachineState, pub busy: Option<Busy>,
    pub price: Option<Price>,                // as approved
    pub options: serde_json::Map<String, serde_json::Value>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>, pub updated_at: DateTime<Utc>, pub state_at: Option<DateTime<Utc>>,
}
```

A plan, which creates nothing:

```json
{
  "fingerprint": "sha256:<64 hex>",
  "provider": "runtime-coder",
  "machine_label": "Coder space",
  "name": "build-box",
  "lines": ["Template dev-linux", "…"],            // each a sentence the app shows as is
  "spends": "maybe",
  "price": null,
  "price_note": "Coder does not tell SmithAgents what this costs. Your Coder deployment decides.",
  "price_page": null,
  "credential": { "key": "token", "label": "Coder session token", "origin": "the variable CODER_TOKEN" },
  "endpoint": "https://coder.example"              // where the request goes, never a credential
}
```

The fingerprint is the SHA-256 of the canonical JSON of every other member, as the action
plan's is (decision 93a): creating with a fingerprint the plan no longer has (a price that
changed, a different origin of the credential) is refused and nothing is made.

A reach (`GET /v1/runtime-machines/{id}/reach`, only when `state = running`):

```json
{ "kind": "ssh", "destination": "smithagents-3f2a9c1e", "ssh_port": null,
  "ssh_config": "/path/to/home/runtime-machines/3f2a9c1e-…/ssh_config", "home": "~/.smithagents" }
{ "kind": "container", "engine": "docker", "program": "/path/to/docker",
  "container": "smithagents-3f2a9c1e", "https_port": 49213,
  "home": "/home/smithagents/.smithagents" }
```

A container's reach names the `program` the provider daemon itself runs for the engine (the
file its lookup or the person's setting chose, C21), so the app runs that same file for
`docker exec`; the app checks it is an absolute path to a regular, executable file before
it runs it. `https_port` is the one port number the container's daemon listens on inside
and the engine publishes on `127.0.0.1` outside (see the container's section).

An `ssh` reach names an ssh configuration file that the adapter wrote under the daemon's
home (mode 0600). It holds only what the provider told it to (a `Host`, `HostName`, `Port`,
`User`, a `ProxyCommand` for Coder, `UserKnownHostsFile` of its own, `IdentityFile`), then
`Include ~/.ssh/config` so that the owner's keys and agent still apply, after our stanza
(ssh takes the first value, so ours wins where it sets one). The app validates the path
before it passes it to `ssh -F`: inside `<daemon home>/runtime-machines/<id>/`, a regular
file, not a link, mode 0600 and the user's own. `Ssh` then puts `-F <file>` before every
call's other options (each command, `ssh -G`, the forward); `-F` joins the options of
`crates/ssh-options`, which `tools/fake-ssh` accepts (it refuses any option it does not
know today). The options every call already has (`BatchMode=yes`, `ControlMaster=no`,
`ControlPersist=no`, …) are given on the command line and so win over the file's.

### Routes, events and errors

| Route | Body | Answer |
|---|---|---|
| `GET /v1/runtime-providers` | | 200 `[RuntimeProvider]` (order of the plugins' ids) |
| `GET /v1/runtime-providers/{id}/choices?option=<key>` | | 200 `{ "choices": [{ "value", "label" }] }` for a `dynamic` option (Coder's templates, RunPod's GPU types); asks the provider, 10 s, never creates |
| `POST /v1/runtime-machines/plan` | `{ "provider", "name", "options" }` | 200 the plan above; creates nothing; does read the provider's price where the API gives it |
| `POST /v1/runtime-machines` | `{ "provider", "name", "options", "plan_fingerprint" }` | 202 `RuntimeMachine` (`state creating`, `busy creating`); work goes on in the daemon |
| `GET /v1/runtime-machines` | | 200 `[RuntimeMachine]` |
| `GET /v1/runtime-machines/{id}` | | 200 `RuntimeMachine` |
| `GET /v1/runtime-machines/{id}/reach` | | 200 a reach; 409 `machine_state` unless running |
| `POST /v1/runtime-machines/{id}/start` | | 202 (busy `starting`) |
| `POST /v1/runtime-machines/{id}/stop` | | 202 (busy `stopping`) |
| `POST /v1/runtime-machines/{id}/delete` | `{ "confirm_name": "<its name>" }` | 202 (busy `deleting`); 400 `confirm_mismatch` unless the name is exact |
| `POST /v1/runtime-machines/{id}/refresh` | | 202 (busy `refreshing`): reads the state; for `unknown` also searches by `provider_name` |
| `POST /v1/runtime-machines/{id}/forget` | | 204: removes the record, touches nothing at the provider; 409 `machine_busy` while busy |

A plan is read-only, so it needs no approval; every route that spends or destroys is a
separate route that names what it does. Only `plan` then `create` can start spending.

**Events** (two new types, `runtime_machine_updated` carrying a `RuntimeMachine`, and
`runtime_providers_updated {}` after a provider's state or a secret changed; a client that
does not know them skips them, and `EventKind::TYPES` gains two: 13 on `main` today, more if
another plan adds its own first; `tools/contractgen` regenerates the event list of
`wire.ts`). No event carries a secret, an address or a provider's raw answer.

**Errors** (`{ "error", "message" }`, made as `ApiError` in `crates/server/src/api/error.rs`;
the routes are a new module `crates/server/src/api/runtime_machines.rs`; every message is
written by the daemon from fixed text and the provider's name; nothing the client sent is
repeated):

| Status | `error` | `message` |
|---|---|---|
| 400 | `bad_request` | a field's own sentence |
| 400 | `bad_option` | `<label>: <why>` (a required option left out, a number out of range, a choice not offered) |
| 400 | `confirm_mismatch` | `The name does not match, so nothing was deleted.` |
| 404 | `no_such_provider` | `No runtime provider by that name.` |
| 404 | `no_such_machine` | `No such machine.` |
| 409 | `provider_not_ready` | the provider's own sentence (below) |
| 409 | `plan_changed` | `What this would create changed since you were asked, so nothing was created. Read it again.` |
| 409 | `name_taken` | `A machine named <name> was already made with <provider>.` |
| 409 | `too_many_machines` | `There are already <cap> machines made with <provider>. Delete one first.` |
| 409 | `machine_busy` | `<name> is being <creating, started, …>. Wait until it is done.` |
| 409 | `machine_state` | `<name> is <state>, so this cannot be done now.` |
| 502 | `provider_failed` | `<provider> answered: <its sentence, cut to 300 characters, masked>` |
| 504 | `provider_timeout` | `<provider> did not answer in time. The request may have reached it. Nothing was tried again.` |
| 503 | `provider_network_off` | `This daemon was started with SMITHAGENTS_NO_PROVIDER_NETWORK set to 1, so it talks to no provider unless an address is given by its flag. Set it to 0 to turn this off.` |

A provider's own sentence, masked: the credential's whole value and the value without its
scheme word are replaced by `[secret]` in everything the adapter reads (decisions 106 and
108), and every run of 64 or more hex digits by `[hidden]`.

### The runtime entry in the app's list

A runtime made by a provider is a new kind of entry, `kind: "machine"`:

```json
{ "id": "0d3f8a52-…", "name": "build box", "kind": "machine",
  "provider": "runtime-coder", "machine": "3f2a9c1e-…",
  "home": "~/.smithagents", "connect": false }
```

- `provider` and `machine` name the provider and the record in the provider daemon (an
  id, never an address or a token). `home` is optional (the adapter's default is used).
  `connect` is the B3 key, written only when false.
- `Place` gains `Machine(MachineRuntime { provider, machine, home })` next to
  `ThisComputer` and `Ssh` (and `Place::same_kind` a third pair). D11 and D12, which B3's
  second plan builds, gain: a machine id is one runtime of one Workspace across the whole
  list ("build box is already a runtime of Studio. A machine belongs to one Workspace.").
- **Why not `kind: "ssh"` with an extra key** (which B3's D43 allowed): the address of a
  RunPod or Thunder Compute machine changes at each start, so what the entry would hold
  goes stale, and an older app would try the stale value as a plain SSH destination and
  fail with a message that blames SSH. As a kind it does not know, an older app lists it
  "Needs a newer SmithAgents" and keeps it whole (D10). The file's `version` stays 1.

**Connecting a runtime of this kind.** Before each connect attempt the link asks the
provider daemon for the machine (`GET /v1/runtime-machines/{id}`), then:

| Machine | The link |
|---|---|
| `running`, not busy | reads its reach (`GET …/reach`) and connects through the channel it names; B1's check, start and path steps follow, exactly as for any runtime |
| `stopped` | does not connect and does not retry on a timer; the row says "build box is stopped at Coder. Start it from its row." The app also writes `connect: false`; on `main` nothing acts on `connect` yet (B3's third plan will), so this rule does not depend on it: the link reads the machine's state before every attempt |
| `creating`, `unknown`, busy | waits; the row says what the machine is doing |
| `deleted` | stops: "build box was deleted at Coder." |
| the provider daemon cannot be reached | retried by the link's own delays |

Nothing wakes a stopped machine by itself, and nothing stops an idle one (decision 70's
two open questions, both answered "no" in C6).

**The reach for each kind of channel.**
- `ssh`: the app runs `Ssh` with `-F <ssh_config>` and the reach's destination and port;
  `RemoteConfig` gains `ssh_config: Option<PathBuf>`. The data path of every provider machine
  is **always an SSH port-forward** (C9): the daemon is started without `--listen`, so no
  port of a paid, public machine is opened; the form shows "Connection: SSH port-forward
  only" and offers no choice.
- `exec`: the container's remote (below) runs B1's scripts with the engine's `exec`.

### The credential

A provider's account credential is a **secret pointer in the provider daemon's
`secrets.toml`** (A1), declared by the manifest (`[[secrets]]`), never stored by value, never
asked for by the app as a value. A command-bound provider receives it as an environment
variable through the command's `env` (the plugin machinery built for GitHub's `gh`), over
only the allowed variables of `set_command_env`: no `CODER_*` or `DOCKER_*` variable of the
daemon's own environment reaches the program, so an account named in the owner's shell is
never used by accident; an HTTP-bound one has it put in the `Authorization` header by
`HostServices`. The app's setup is the
Secrets section already built: a provider whose secret is not set is `needs_setup` with the
`Need` naming the secret, and the form says so: "Coder needs its session token. Set it in
Settings, Secrets." The provider's own stored login (`coder login`, `tnr login`, a RunPod
configuration file) is **not used**: with the secret unset nothing runs, so an owner with
several accounts never has a machine made under an account they did not name (the owner's
rule for sign-ins: an assignment never falls back to the machine's own). The question before
a create names where the credential comes from: `origin` is the secret's origin sentence (the
variable's name, "a command", "a provider"), never the value.

### The price

The plan carries `price` only when the provider says it: the container's is none (`spends:
no`, "It runs on this computer and costs only its CPU, memory and disk."); RunPod's and
Thunder Compute's APIs are asked for the chosen type's price before creating (to confirm: where
each API gives it); Coder has none. When the provider has no price in its API, the plan says so
(`price_note`) and gives a `price_page`, an https address the app opens only when the person
presses a link in the question. SmithAgents never keeps a table of prices: it would be wrong
by the time it was read. A price is "about": the question says "about 0.35 USD per hour while
it runs", and, where the adapter knows it, what is charged while stopped.

### How a machine is made, step by step, in the app

1. The person fills the form and presses "Create machine…". The app calls `plan`; the
   question opens (its sentences below). **Nothing is made yet.**
2. "Create <label>" calls `create` with the plan's fingerprint. If the answer is
   `plan_changed` the question is shown again with the new plan and nothing is made.
3. The steps (B1's component) show: "Ask <provider> to create <name>" (done when the
   provider answered; Cancel is offered only until the request is sent); "Wait until it is
   running"; "Find how to reach it"; then the runtime entry is saved and B1's steps follow
   (`install_vm.rs`: "Connect over SSH", or for a container "Reach the container", then
   "Check the machine", "Copy the daemon", "Start the daemon"), and the link connects.
   **Cancel** is
   offered while "Ask" has not been sent (nothing is made) and while it waits (the wait
   stops; the machine stays, and the steps say what it left: "Cancelled. build-box was made
   and is still running at Coder. It is listed under Machines; delete it there if you do
   not want it."). It is not offered during the install's copy of the daemon after that,
   except as B1 offers it.
4. A failure at any step names the step, says what the machine is (still there, at what
   state) and offers "Try again" for the steps after the create, never for the create.

### Stopping, starting and deleting a machine

Each is a question, each says what stays and what is lost, none is automatic.

- **Stop** asks first. The app learns how many agents work on that runtime from the live
  link (`working agents`); if the daemon cannot be reached the question says it does not
  know. **Asked, not refused** (C7): refusing would trap an owner whose daemon is wedged
  and who is paying; the question is the safeguard. After "Stop machine" the app sets the
  runtime's `connect` to false and stops its link.
- **Start** asks first (charges resume) and then waits for `running`, reads the reach again
  (the address may have changed), sets `connect` to true and lets the link connect and start the
  daemon there (B1's connect starts a stopped daemon).
- **Delete** asks first and requires the exact name in the daemon's route. It does not remove
  the runtime from the Workspace; its row then reads "build box was deleted at Coder." and
  offers Remove….
- **Remove…** of the runtime, as B3 defines it, still does nothing to the machine. For a
  machine runtime its question adds: "The machine build-box is not stopped or deleted. It
  keeps running, and keeps charging if it costs money, until you stop or delete it under
  Machines."

### The app: where a person sees all this

**The Runtime choice** of the New Workspace form and of "Add runtime…" (B3) gains a third
group. Choices: "This computer" · "Another machine, over SSH" · "A new machine, made by a
provider". The third shows a "Provider" choice listing every provider with its state, and the
fields of the provider's options. A provider whose `needs` include a setting (Coder's address,
the container's Docker file) shows that setting's field here too, built from the manifest's
`[[settings]]` by `form_vm.rs` and saved with `PUT /v1/plugins/{id}/settings` before the plan
is asked for: the app has no other place to edit a plugin's settings. "Add runtime…" is B3's
second plan's form, so this group is built after that plan has merged. "A machine you
already made with SmithAgents" lists
Machines that are not yet a runtime (an orphan, or one whose runtime was removed): choosing
one adds it as a runtime without creating anything.

Texts (each is a constant in `workspace_vm.rs`; `<…>` is filled):

| Where | Text |
|---|---|
| choice | `A new machine, made by a provider` |
| group caption | `Provider` |
| a provider not ready | `<Coder> is not ready. <its sentence>`; for a missing secret, a button `Set up…` that opens Settings, Secrets; for a missing setting, its field below |
| name field | label `Machine name`, help `1 to 32 letters, digits and hyphens, starting with a letter. The provider is given smithagents-<id>-<name> where it needs a unique name.` (Coder: the name as typed) |
| name refusals | `A machine name has 2 to 32 letters, digits and hyphens, starting with a letter.` · `A machine named <name> was already made with <provider>.` |
| connection line | `Connection: SSH port-forward only` (never a choice for a provider machine) |
| the button | `Create machine…` (not "Create": the question comes next) |
| spend notice under the button, when `spends` is not `no` | `Creating this machine may cost money. You will be asked first.` |
| the daemon not available | `SmithAgents could not start its own daemon on this computer, which makes machines. <reason>` |

**The question before creating** (`views::question::ask`: Cancel is the default; Enter is
Cancel; only the button's own click creates). Title `Create the <label> <name>?` and lines, in
this order, each only when it applies:

1. `SmithAgents will ask <Provider> to create a <label> named <name>.` (the container: `SmithAgents
   will ask Docker on this computer to create a container named smithagents-<id8>.`)
2. the plan's `lines` (what it is made from: template, GPU, image, disk, mounts).
3. Cost: with a price, `<Provider> charges about <amount> <currency> per <per> while it runs
   (<what>). <while_stopped>` and `It keeps charging until you stop or delete it. SmithAgents never stops it for you.`;
   without, `<price_note>` and, if there is a page, a link `See what it costs`; for the
   container, `It runs on this computer and costs only its CPU, memory and disk.`
4. `The request uses <credential.label> (<origin>) and goes to <endpoint>.` (not for the container)
5. What follows: `Then SmithAgents copies its daemon there, starts it and connects. A Linux daemon for that machine must be in <folder of daemons>.` (when none: the build's existing sentence of B1)
6. If an `unknown` record of that name exists: `A machine named <name> may already exist at <Provider>; look under Machines before creating another.`

Buttons `Create <label>` and `Cancel`. Provider questions and sentences are in each section.

**Machines**, a section of the Workspaces page under the list of Workspaces, shown when a
provider is ready or any record exists. Heading `Machines`, line `Made by SmithAgents with a provider. Some cost money while they run.` One row per record: provider's machine label and name, its state (`Creating…`, `Running`, `Starting…`,
`Stopping…`, `Stopped`, `Deleting…`, `Deleted`, `Failed`, `Unknown`), `last read <time>`, the
runtime that uses it (`Runtime of Studio`) or `Not a runtime`, its price line, and a menu:
`Start machine…`, `Stop machine…`, `Delete machine…`, `Refresh`, `Use as a runtime…` (when it is
not one), `Forget` (only for `failed`, `deleted` or `unknown`; says `Removes the record only. The machine, if it exists, stays at <Provider>.`).
The page refreshes each visible machine when it opens, at most once a minute per machine.

**A runtime's row** for a machine runtime shows, after its name, `<Coder space> · <state>`
(`Coder space · running`); its menu has what B3 and B1 give a runtime on another machine, plus
`Stop machine…`, `Start machine…`, `Delete machine…`, `Refresh state`. "Edit…" shows its
provider and machine, not editable.

Questions (each with `Cancel` the default; the machine's word is the provider's):

| | Title | Body |
|---|---|---|
| Stop | `Stop <name>?` | `<agents line> <what stays> Nothing starts it again by itself.` where the agents line is `No agent is working on <name>.` or `<n> agents are working on <name>. They are cut off mid-turn and show as dead until they get their next message.` or `SmithAgents cannot reach the daemon on <name>, so it does not know whether agents are working.`; `what stays` is the provider's sentence (each section) |
| Start | `Start <name>?` | `<Provider> starts the <label>. <price line when known: Charges resume: about … per hour.> Then SmithAgents connects and starts the daemon there.` |
| Delete | `Delete <name>?` | `This deletes the <label> at <Provider> for good, with everything in it: the daemon, its database, intents, chats and worktrees. SmithAgents cannot get it back. <name> stays in your Workspace's list of runtimes until you remove it.` (container adds `and its volume`) |

Buttons: `Stop machine`, `Start machine`, `Delete machine`, `Cancel`.

The runtime's state sentences (the row's second line when something is wrong):
`<name> is stopped at <Provider>. Start it from its row.` · `<name> was deleted at <Provider>.` ·
`<name> is being created.` / `…started.` / `…stopped.` / `…deleted.` · `SmithAgents does not know what
<name> is doing at <Provider>. Refresh its state.`

### Guards and flags

Under cargo no test may reach a real program or a real provider (the rules, decisions 100 to
102 and the incident behind them).

- `SMITHAGENTS_NO_PROGRAM_LOOKUP` (exactly `1`, set by `.cargo/config.toml`) extends from the
  agent programs to **`docker` and `coder`**: found only where a flag gives them, `--docker-bin
  <path>` and `--coder-bin <path>` (new flags of `crates/smithagentsd/src/main.rs`, folded
  into `program_finder` as `--work-bin` is); otherwise the provider is `needs_setup` with the
  program's sentence and the guard's, and nothing is run. Under the guard the container's
  setting `docker_file` (C21) is not read either: only the flag counts. `GUARD_NOTICE`, the
  line the daemon logs at its start, names the two new programs. `SMITHAGENTS_NO_MISE_INSTALL`
  (also set by `.cargo/config.toml`) keeps an Install of `coder` from running mise, as for
  every command.
- **`SMITHAGENTS_NO_PROVIDER_NETWORK`** (exactly `1`, set by `.cargo/config.toml`): an
  HTTP-bound provider talks only to the address its flag gives (`--runpod-api <url>`,
  `--thunder-api <url>`), and that address must be a loopback address (then, and only then,
  its `HostServices` is built with `HttpPolicy { allow_insecure_loopback: true, … }`);
  otherwise `provider_network_off`. Off by default for a daemon the app starts (the bundle
  is not started by cargo).
- The test harness carries the new variable wherever it builds an environment of its own:
  the fake machine's login profile in `tools/test-support/src/remote.rs` exports
  `SMITHAGENTS_NO_PROVIDER_NETWORK=1` beside the two guards it exports today, and
  `tools/test-support/src/lib.rs`, which starts no test daemon
  unless `SMITHAGENTS_NO_MISE_INSTALL` is `1`, checks `SMITHAGENTS_NO_PROVIDER_NETWORK` the
  same way (decision 105).
- A tripwire proof breaks something that cannot reach a real program: a `--docker-bin` that
  names a file that does not exist, never removing a flag.

### Every sentence the daemon writes

The daemon's sentences name a provider and a machine and never a Workspace. The daemon's
vocabulary test, `crates/server/tests/vocabulary.rs`, reads `crates/server/src` and
`crates/core/src` (D49) and fails there on "Workspace"; the first plan adds
`crates/smithagentsd/src`, where the new flags and the guard's notice are written.

## The four providers

Each section stands alone and is the base of its own plan.

### A container on this computer (`runtime-container`, adapter `container`, command `docker`)

**What it is.** A Linux container on this computer, made by the Docker engine's command line,
that holds a daemon and its agents: a runtime of its own (the owner, 2026-11-29: "plan both"),
beside "This computer". Free: it uses this computer's CPU, memory and disk.

**How it is reached.** Binding `.command`, command `docker` (`install_url`
`https://docs.docker.com/get-started/get-docker/`; no mise hint: the daemon never installs an
engine). The channel is the engine's **exec**, not SSH (C3): the app streams each of B1's `.sh`
files as the standard input of `docker exec -i <container> sh -s -- <nonce> <arguments…>`, and
the copy as `docker exec -i <container> sh -c '<copy_unpack_command()>' smithagents
<arguments…>` with the tar stream as standard input. No login shell reads that command line,
so each argument is one word of `docker exec`'s own, never quoted; the answers are framed by
the nonce and parsed by the parsers `SshRemote` uses; once the daemon is there, the `.sh` files
hand over to its subcommands as over SSH. The daemon is reached over HTTPS on one port, `P`,
published on `127.0.0.1` only: the adapter picks `P` once, at create, as a port free on this
computer's loopback (49152 to 65535), runs the container with `-p 127.0.0.1:P:P`, and the
runtime's start gives the daemon `--listen 0.0.0.0:P` (inside the container's own network;
`smithagentsd start` adds `--no-idle-exit` itself). Inside and outside are the same number
because the built `Connector` connects to the port the daemon's lockfile names
(`tls.port`), on `https_address` `127.0.0.1`; Docker keeps the binding across `docker stop`
and `docker start`. There is no port-forward fallback and no SSH server: `forward` answers
`ForwardFailed` with `A container is reached on its published port only.` The reach is
`{kind: "container", engine, program, container, https_port, home}`.

**The seam.** `SshRemote`'s operations use five calls of `Ssh`: `run_stdin_script`,
`run_stdin_script_on_own_connection`, `run_with_input_command`, `route` and `forward`. The
plan's first task makes those five a trait `Channel` with `Ssh` its first implementation and
`DockerExec` its second (a call "on its own connection" is one more `docker exec`), so the one
`Remote` implementation serves both, with the scripts, the subcommands and the parsers
untouched; `RemoteConfig`'s SSH members (`ssh_program`, `destination`, `ssh_port`) move into the
`Ssh` channel's own configuration, and `RemoteConfig` keeps `home`, `https` and
`https_address`. The app runs the engine as it runs `ssh`, but not by a name of its own: it
runs the reach's `program`, the file the provider daemon chose (an app started from the
Finder has no `/usr/local/bin` on its `PATH`, and the folder rule and C21 decide in one place).
It runs it with `DOCKER_HOST` and `DOCKER_CONTEXT` removed from its environment, as the
daemon's allowed list leaves them out, so both use Docker's own current context.

**Finding `docker`.** The lookup's folder rule (decision 123) refuses Docker Desktop's `docker`
on a Mac: the link in `/usr/local/bin` (or `~/.docker/bin`) points into
`/Applications/Docker.app/Contents/Resources/bin/`, and `/Applications` is `0775`, group
`admin`. A `docker` installed by Homebrew is refused while `/opt/homebrew/bin` and the folders
its link passes through are group-writable. So the plugin declares one setting, `docker_file`
(`kind = "text"`, label `Docker program`): a file the person names, run as given, as a
`--docker-bin` flag's file is (C21), through the finder's `OverrideTo::Path`. When neither the
lookup nor the setting gives a `docker`, the provider is `needs_setup` and its `needs` name the
setting, so the form shows the field (the sentence is in the table below).

**The credential.** None: the engine is the user's own, reached by its socket. `docker` runs
with the allowed variables only (no `DOCKER_*`), so Docker's current context in its own
configuration (`~/.docker/config.json`, read through `HOME`) decides the engine. The plan
lists no secret. "Needs setup" is a missing or refused `docker`, or "Docker is not running",
never a missing secret.

**Create, start, stop, delete** (`docker` subcommands, to confirm against Docker's reference):

| Operation | What runs |
|---|---|
| create | (0) `docker context inspect` (the current context's endpoint must be this computer's: a `unix://` socket); (1) `docker image inspect smithagents-runtime:1`; if missing, with a second question line, `docker build -t smithagents-runtime:1 -` from a Dockerfile held in the daemon (`FROM docker.io/library/buildpack-deps:stable-scm`, a user `smithagents` of uid 1000 with its home in `/etc/passwd`, so `docker exec` sets `HOME` and the scripts' guard against an empty `HOME` passes, `ENV SHELL=/bin/bash`, so the scripts read the user's login `PATH` as over SSH, `USER smithagents`, `WORKDIR /home/smithagents`) (15 minutes); (2) `docker volume create smithagents-<id8>-home`; (3) `docker run -d --init --name smithagents-<id8> --label smithagents.machine=<id> -p 127.0.0.1:P:P -v smithagents-<id8>-home:/home/smithagents [--cpus N] [--memory M] [-v <host folder>:<path> …] smithagents-runtime:1 tail -f /dev/null`; `P` is kept in the record's `options` as `https_port` (a number, no secret) |
| start | `docker start smithagents-<id8>` |
| stop | `docker stop -t 30 smithagents-<id8>` (the daemon inside is stopped first, when the app asks it to, by B1's stop: `legacy_stop.sh`, which hands over to `smithagentsd stop`; Stop here is the engine's) |
| delete | `docker rm -f smithagents-<id8>` then `docker volume rm smithagents-<id8>-home` |
| state | `docker inspect --format '{{.State.Status}}' …` (`running`, `exited`, none → `deleted`) |
| price | none (`spends: no`) |

**Options** (declared): `image` (text, default `smithagents-runtime:1`), `cpus` (number, 0 for none),
`memory` (text such as `8g`, empty for none), `mounts` (text list of host folders, at most 4, each
mounted at `/work/<its name>` read-write; default none). Mounts say plainly: `Agents in the container
can change the files of <folder> on this computer.`

**What B1's install needs there.** Linux, `sh`, `tar`, `git`, a **non-root user**, network for mise.
`docker exec` runs as the image's user: the default image's. The check reports `id -u` 0 as a blocker,
`Agents cannot run as root. Choose an image whose user is not root.`: the daemon runs agents with
permissions bypassed and Claude Code refuses that mode as root (to confirm with the free run listed
below). The container's architecture is the engine's (an Apple-silicon Mac's engine is `linux-aarch64`):
the owner supplies `smithagentsd` for it in `<app home>/daemons/linux-aarch64/`, as B1 says.

**Price.** None. The question says `It runs on this computer and costs only its CPU, memory and disk.`

**What stays on Stop and Delete.** Stop: `The container's volume stays, so the daemon's folder, intents and worktrees are still there. A mounted folder is not touched.` Delete: `The container and its volume are removed. A mounted folder on this computer is not touched.`

**What fails, and the sentence for each:**

| Failure | Sentence |
|---|---|
| `docker` not found (none, or only where the folder rule refuses it: the lookup does not tell the two apart) | `SmithAgents did not find docker in a folder it runs programs from. If Docker is installed, name its program under Docker program; otherwise install it from <page> (SmithAgents never installs it).` |
| the setting names no executable file | `Docker program does not name a program file.` |
| engine not running (`docker info` fails) | `Docker is installed but not running. Start it, then try again.` |
| the current context is another machine's | `Docker's current context is another machine's. A container on this computer needs this computer's engine.` |
| `P` taken at a start (`docker start` fails on the port) | `Another program now uses the port of <name> on this computer. Stop it, then start <name> again.` |
| `docker` older than the minimum | `Docker <found> is older than <min>, which SmithAgents needs.` |
| image not found and a pull fails | `Docker could not get the image <image>: <its last line>.` |
| build fails | `Docker could not build smithagents-runtime:1: <last line>.` |
| `run` fails | `Docker could not start the container: <last line>.` |
| the container exits at once | `The container stopped as soon as it started. Its last output: <last line>.` |
| port not published | `Docker did not publish the daemon's port on this computer.` |
| mount refused | `Docker could not mount <folder>: <last line>.` |
| root user | `Agents cannot run as root. Choose an image whose user is not root.` |
| out of disk | the engine's own last line |

**Tested with a fake.** `tools/fake-docker`, a small binary like `tools/fake-ssh`, on a path
the test passes with `--docker-bin`, keeping a state file of images, volumes, containers and
their published ports and answering the subcommands above; its `exec` runs the given `sh -s`
or `sh -c` locally, in a scratch folder given as `HOME`, as `fake-ssh` runs a command, so the
app's `DockerExec` channel runs the real `.sh` files, under each shell of `shells()` as
`crates/client/tests/remote_scripts.rs` does; `tools/test-support` gets a `FakeDocker` beside
`FakeSsh`, and `ScriptedRemote` serves the screens. The arguments the client and the adapter
build are checked by the fake as `fake-ssh` checks its options (one shared list). The folder
rule's refusal is tested on a scratch folder made group-writable, never on `/Applications`.
No real engine, no network.

**Real runs needed** (each the owner's to allow): (1) `docker version` and `docker info` recorded
(free, reads only); (2) one `docker build` of `smithagents-runtime:1` and one `docker run`, `docker exec` of the scripts, `docker stop`,
`docker start`, `docker rm` and `docker volume rm` (free; downloads about 400 MB; creates and removes
one container and one volume named `smithagents-…`); (3) one install of a Linux daemon into it with B1's code (free); (4) whether Claude Code
refuses its permission-bypass mode as root and accepts it as `smithagents`: the first may show without a model run, otherwise it is one tiny paid
run (a few cents); (5) none costs money otherwise.

### Coder (`runtime-coder`, adapter `coder`, command `coder`)

**What it is.** Coder runs development environments ("Coder spaces", Coder's word) from
templates on a deployment the owner has an account on (self-hosted or hosted). SmithAgents asks
Coder's command-line program to make one, and the Coder space becomes a runtime.

**How it is reached.** Binding `.command`, command `coder` (`install_url`
`https://coder.com/docs/install`; a mise hint only where mise's registry has it, measured as decision 97 was).
The folder rule refuses a `coder` that Homebrew or Coder's install script put in `/opt/homebrew/bin` or
`/usr/local/bin` until `chmod g-w` (decision 123); an Install through mise puts it in SmithAgents' own mise
folder (`<home>/mise/data/shims`, looked in first), which passes.
The deployment's address is the plugin's setting `url` (https), passed as `--url`; the session token is the secret
`token`, given by `CODER_SESSION_TOKEN` (the CLI's reference documents `--token`/`--url` and their
environment variables; for security the environment variable is preferred), `https://coder.com/docs/reference/cli`.
Every `coder` the adapter runs also gets `--global-config <daemon home>/runtime-machines/coder-config/` (a folder
of ours, empty but for what `coder` writes itself; the flag to confirm), so the owner's own stored login and
configuration are neither read nor written (C4).
Channel: SSH through Coder's own tunnel. The adapter runs `coder config-ssh --ssh-config-file
<daemon home>/runtime-machines/<id>/ssh_config --yes` (the CLI documents `--ssh-config-file`,
`https://coder.com/docs/reference/cli/config-ssh`), which writes Coder's `Host` stanza (a `ProxyCommand` that
runs `coder ssh --stdio`) to a file **of ours**, never to the owner's `~/.ssh/config`; the adapter reads the `Host`
name from that file instead of assuming one, because Coder's host-name pattern changed between versions
(`<name>.coder` in newer docs, `coder.<name>` in older ones). Coder's tunnel authenticates the connection itself,
so the stanza's own host-key settings are kept as Coder wrote them. The rule "ends as an SSH destination" holds;
the data path is the SSH port-forward only (C9).

**The tunnel's own sign-in** (found when this design was checked against `main`; C22, for the coordinator to
rule). The stanza's `ProxyCommand` runs `coder ssh --stdio` inside the app's `ssh`, and that `coder` must sign in
to the deployment; the app holds no secret, and C4 forbids the owner's own stored login. The design's answer:
the adapter replaces the stanza's `ProxyCommand` with `"<the daemon's own program>" coder-stdio --home "<daemon
home>" --coder "<the coder file the adapter runs>" --machine <id> %h` (so the guard's `--coder-bin` fake is the
file a test's tunnel runs too), a subcommand of `smithagentsd` as the cleanup's remote subcommands are, which resolves
the same secret pointer with the daemon's own secrets code and runs `coder --global-config … ssh --stdio …` with
`CODER_SESSION_TOKEN` in that one process's environment (and the allowed variables, nothing else), never in a
file, an argument or a log. The other way, the owner's own `coder login` for the tunnel alone, breaks C4.

**Credential.** The secret `token` (pointer in `secrets.toml`); the setting `url`. `needs_setup` names whichever
is missing.

**Create, start, stop, delete** (to confirm against the CLI reference):

| Operation | What runs |
|---|---|
| choices (templates) | `coder templates list --output json` |
| create | `coder create <name> --template <t> [--parameter k=v …] --yes` (blocks until built; limit 20 minutes) |
| start / stop | `coder start <name> --yes` / `coder stop <name> --yes` |
| delete | `coder delete <name> --yes` |
| state, list | `coder list --output json` (the workspace's `latest_build.status` and `transition`, to confirm) |
| reach | `coder config-ssh …` as above, once the space is `running` |

**Options**: `template` (choice, dynamic, required), `parameters` (text lines `key=value`, at most 8, each checked).

**What B1's install needs there.** What the template makes: usually Linux with a non-root user; the check reports the rest. Home folder
`~/.smithagents` by default.

**Price.** None from Coder (`price = "none"`): `Coder does not tell SmithAgents what this costs. Your Coder deployment decides what it costs and when a Coder space stops by itself.` A Coder space may also be stopped by its template's own schedule: the next refresh shows `stopped`, the runtime's row says so, and nothing is restarted by itself.

**What stays.** Stop: `Coder stops the Coder space. What survives a stop is the template's choice; the home folder usually stays.` Delete: as the general question.

**What fails, and the sentence for each:**

| Failure | Sentence |
|---|---|
| `coder` missing / too old | the plugin machinery's sentence: `coder is not installed.` / `coder <found> is older than <min>.` |
| no token | `Coder needs its session token. Set it in Settings, Secrets.` |
| no address | `Coder needs the address of your Coder deployment.` (its field shows under the provider's choice in the form) |
| token refused | `Coder did not accept the session token. Make a new one in Coder and set it again.` |
| address unreachable | `SmithAgents could not reach <address>: <last line>.` |
| template not found / parameter wrong | `Coder refused: <its last line>.` |
| create exceeds 20 minutes | `Coder is still building <name> after 20 minutes. SmithAgents stopped waiting; it may finish. Refresh to look.` (state `unknown`, no repeat) |
| name taken at Coder | `Coder already has a Coder space named <name>.` |
| `config-ssh` fails | `Coder could not give SmithAgents a way to connect: <last line>.` |
| the space stops itself | `<name> was stopped by Coder. Start it from its row.` |

**Tested with a fake.** `fake-coder`, a script on a path given with `--coder-bin`, with a state file and
JSON answers recorded from a real `coder` (the recordings go in `crates/server/tests/fixtures/coder/`,
no account name, host or token in them: `coder.example`), writing a stanza whose `ProxyCommand` is another fake;
`smithagentsd coder-stdio` is tested with a fake `coder` that prints the variables it was given (the token there,
and nowhere in its arguments). `fake-ssh` accepts the stanza's file through `-F`. No network.

**Real runs needed**: needs a Coder deployment and an account on it (the owner's to say whether they have one;
a self-hosted one costs only the machine it runs on). Free reads: `coder --version`, `coder templates list`,
`coder list`, `coder config-ssh --dry-run` into a scratch path. One create, stop, start and delete of the smallest template (cost: the deployment's, unknown to the designer).

### RunPod (`runtime-runpod`, adapter `runpod`, HTTP)

**What it is.** RunPod rents GPU and CPU machines it calls pods. SmithAgents asks RunPod's REST API to make one.

**How it is reached.** Binding `.http`, host `api.runpod.io` (to confirm: the public pages show two API versions,
`https://api.runpod.io/v2` with `POST /pods`, `GET /pods`, `GET /pods/{id}`, `POST /pods/{id}/action` (start, stop, restart,
terminate) and `DELETE /pods/{id}`, and an older `https://rest.runpod.io/v1` with `…/pods/{podId}/stop`; the plan's first task
reads which is current and records it, `https://docs.runpod.io/api-reference-v2/pods/create-a-pod`,
`https://docs.runpod.io/api-reference-v2/migrate-from-v1`, `https://docs.runpod.io/pods/manage-pods`). Credential: an
API key (RunPod's credentials page, `https://docs.runpod.io/get-started/credentials`), the secret `api-key`, sent as a bearer token by
`HostServices` (built from the manifest, with its hosts rule, its public-address resolver, no redirect and its masking)
to the declared host only. No program is used (RunPod's own `runpodctl` wraps the same API, and what it reads its key from is not known).
Channel: **SSH over an exposed TCP port**. RunPod's basic SSH is proxied through its own systems and the documentation says it does not support
SCP or SFTP; direct SSH needs a public IP, `22/tcp` published and a template that runs an SSH server
(`https://docs.runpod.io/pods/configuration/use-ssh`). B1's install needs commands and a tar stream through `ssh` and a port-forward for the
data path, which the proxied form may not give, so the adapter creates pods with `22/tcp` and the owner's public key and refuses to continue
(`RunPod did not give this pod a public address for SSH.`) if the pod's answer has no public IP and mapped port (the field names to confirm).
The adapter writes the `ssh_config` of the machine from the pod's public IP, mapped port and user, with `UserKnownHostsFile` of its own;
the host key is trusted at first use into that file only (C10). A changed key at the same address is a host-key failure, which
the link no longer retries since the cleanup's Area 7: it stops and says so.

**Credential.** The secret `api-key`. The public key sent at creation is not a secret: the option `ssh_public_key` is the path of a `.pub` file on this computer, which the app reads
(never the private file); its private twin is `IdentityFile` in the stanza when it exists.

**Create, start, stop, delete** (to confirm):

| Operation | Request |
|---|---|
| choices (GPU types, with price where given) | `GET` the GPU or machine types (the call is named by the plan's first task) |
| create | `POST /pods` with the name `smithagents-<id8>-<name>`, the chosen type, image, disk, `ports ["22/tcp"]`, and the public key as the template documents (an environment variable or the account's key) |
| state | `GET /pods/{id}`; its status and, for the price, its cost per hour |
| stop / start | the pod state transition (`POST /pods/{id}/action` or `…/stop`, `…/start`) |
| delete | `DELETE /pods/{id}` |
| list (for refresh) | `GET /pods`, matched by name |

**Options**: `gpu` (choice, dynamic, required), `image` (text, default taken from the recorded run), `disk_gb` (number, 10 to 500, default 50), `ssh_public_key` (text, path).

**What B1's install needs there.** Linux x86_64, whatever the image has (RunPod's own images often run as root: the check reports it as a blocker, see the risk below), `tar`, `git`, network for mise.

**Price.** From the API before creating where it gives one (to confirm): `RunPod charges about <x> USD per hour while it runs (<what>).` and while stopped: `RunPod keeps the pod's disk and charges for it while stopped.` It keeps charging until stopped or deleted.

**What stays.** Stop: `RunPod stops the pod and keeps its disk, which it keeps charging for. It gives up the GPU: RunPod may have none free when you start it again.` Delete: as general, `RunPod removes the pod and its disk (a network volume you attached stays).`

**What fails, and the sentence for each:**

| Failure | Sentence |
|---|---|
| no key | `RunPod needs its API key. Set it in Settings, Secrets.` |
| key refused (401, 403) | `RunPod did not accept the API key.` |
| no capacity | `RunPod has no <gpu> free right now.` (its own answer's words, cut) |
| out of credit | `RunPod refused: <its sentence>.` |
| 409 (state transition not valid) | `RunPod says the pod cannot be <started, stopped> now: <its sentence>.` |
| no public IP / port | `RunPod did not give this pod a public address for SSH.` |
| no answer | `provider_timeout` as above |
| the pod is gone at RunPod | `<name> is not at RunPod any more.` (state `deleted`) |

**Tested with a fake.** `FakeProviderApi`, a loopback server in `tools/test-support` that keeps pods in memory and
answers the recorded shapes, started on port 0 and given with `--runpod-api http://127.0.0.1:<port>`; its requests are recorded to check
the token is in the header only, never in the body, a URL or a log, and that a create is never sent twice. No account, no network beyond loopback.

**Real runs needed**: an account, an API key and credit. Free: list the GPU types and the pods. Costs money (cents): one create of the
cheapest type, SSH to it, one stop, one start, one delete: the owner pays for the time between create and delete, about ten minutes at the type's hourly price; and one check of whether the pod accepts the install (root or not).

### Thunder Compute (`runtime-thunder`, adapter `thunder`, HTTP)

**What it is.** Thunder Compute rents GPU instances billed per minute. Its `tnr` program and its console both wrap a REST API.

**How it is reached.** Binding `.http`, host `api.thundercompute.com` (the public reference shows
`https://api.thundercompute.com:8443/v1`, bearer token; `https://www.thundercompute.com/docs/api-reference/instances/create-instance`; port 8443 to be
confirmed). Credential: an API token made in its console (`https://console.thundercompute.com/settings/tokens`), the secret `api-token`; the
documentation also names `TNR_API_TOKEN` for `tnr`, which SmithAgents does not use: `tnr` is not run (C11; decision 70 named it, the API is what it
wraps, and no program to install or to guard is needed). Channel: SSH to the instance's address, with the owner's public key given at creation (the
create request documents a `public_key` field). The reference found does not show where an instance's address, port and user come from (`tnr
connect` "wraps SSH and manages keys"; the `tnr` page says it writes an SSH alias, which is a change to the owner's `~/.ssh/config` that SmithAgents will not make): the plan's first task reads the
instance's read route and, if it gives no address, the adapter reports `unsupported` and the plan stops there (see the risk).

**Credential.** The secret `api-token`. The option `ssh_public_key`, as for RunPod.

**Create, start, stop, delete** (to confirm; the page shows `tnr create/start/stop/delete/status` and the API behind them):

| Operation | Request |
|---|---|
| create | `POST /instances/create` with GPU type, number of GPUs, vCPUs, template, disk and `public_key` (the docs show two forms of the path; the plan records the current one) |
| state, list | the instances list and one instance's read (statuses seen: queued, starting, running, stopped) |
| stop / start / delete | the instance's own routes (named by the plan's first task) |

**Options**: `gpu` (choice, dynamic, required), `num_gpus` (number, 1 to 8, default 1), `vcpus` (number), `template` (choice), `disk_gb` (number), `ssh_public_key`.

**What B1's install needs there.** Linux (a template's image), a user, `tar`, `git`, network for mise; the check reports the rest.

**Price.** The public pricing page lists per-hour rates by GPU (a search summary: RTX A6000 about 0.35 USD, A100 80 GB about 1.09 USD, billed per minute; sources disagree on other figures, `https://www.thundercompute.com/pricing`), and says a stopped instance keeps accruing storage cost. The
plan shows a price only if the API returns one before creating; otherwise `price_page` is the pricing page and the question says
`SmithAgents does not know what this costs. See what it costs.` No figure is kept in SmithAgents.

**What stays.** Stop: `Thunder Compute stops the instance and keeps its disk, which it keeps charging for.` Delete: `Thunder Compute deletes the instance and its data for good.`

**What fails, and the sentence for each:**

| Failure | Sentence |
|---|---|
| no token | `Thunder Compute needs its API token. Set it in Settings, Secrets.` |
| token refused | `Thunder Compute did not accept the API token.` |
| no capacity | `Thunder Compute has no <gpu> free right now.` |
| queued too long | `Thunder Compute is still queuing <name> after 10 minutes. SmithAgents stopped waiting; it may start. Refresh to look.` (state `unknown`) |
| out of credit | `Thunder Compute refused: <its sentence>.` |
| no address in the answer | `Thunder Compute did not say how to reach this instance.` |
| gone | `<name> is not at Thunder Compute any more.` |

**Tested with a fake.** `FakeProviderApi` as above, with Thunder's shapes, flag `--thunder-api`.

**Real runs needed**: an account, a token and credit. Free: list instances, read one. Costs money (cents): one create of the cheapest GPU, SSH, stop, start, delete (about ten minutes at its hourly rate, plus any storage while stopped).

## How it is tested

No test runs a real `docker`, `coder`, `ssh`, `mise`, `claude`, `agy` or `codex`, reaches a host but loopback,
creates an account, captures the screen or launches the app.

- **The manifest**: parse tests for every rule above; an installed plugin that declares the role is refused (and, under `Manifest::parse_strict`, nothing of the role is an unknown field); each of the four embedded manifests parses and is `builtin`; the status lists `provides: ["runtime"]`.
- **The wire**: `tools/contractgen`'s check passes with the new types and events; `WIRE_SCHEMA_HASH` changes with them.
- **The adapter's logic**, pure: the parsers of each provider's recorded answers (JSON fixtures with `coder.example`-style placeholders, no real name, address or token); the price lines; the `ssh_config` writer (golden files, the `Include` order, the path checks); the sentence for each failure above.
- **The service** on a temporary home with a `FakeAdapter` (a code adapter that keeps machines in memory and can be told to hang, fail or answer late): the journal is written before the first call; a hung create ends `unknown` and is never repeated; a restart turns `busy` into `unknown`; the cap; `plan_changed` when the price changes between plan and create; `confirm_mismatch`; the idle exit waits for a busy record; no event, answer or log holds a token, an address or a path.
- **The routes** through the real router with the fake adapter, every status and code above.
- **The channels**: `FakeSsh` and `tools/fake-ssh` for the SSH providers with the `-F` file (which `crates/ssh-options` and the fake learn); `tools/fake-docker` for the container; the `.sh` files run in a scratch folder under each shell of `shells()`, framed by their nonce, through both channels.
- **The folder rule and the variables**: `docker` and `coder` found in a scratch folder made group-writable are not found (never a test on `/Applications` or Homebrew's folders); the setting `docker_file` names a file that is then run as given; a `DOCKER_HOST` or `CODER_SESSION_TOKEN` set in the test's own environment never reaches the fake programs.
- **The loopback fake API** (`FakeProviderApi`): records each request; asserts the credential is only in the `Authorization` header; asserts that a create sent once is never sent again; can answer 401, 409, 429, 500, a late answer and a closed connection.
- **The guards**: a daemon under cargo with neither flag has every provider `needs_setup` with the guard's sentence and runs nothing (the `docker_file` setting included); `SMITHAGENTS_NO_PROVIDER_NETWORK=1` with a non-loopback flag is `provider_network_off`; the fake machine's profile and the harness's start check carry the new variable.
- **The app**: the list with a `machine` entry (read, kept, written back with every key it does not know; a frozen older reader keeps it as "Needs a newer SmithAgents"); `Place::Machine` rules (one machine, one Workspace); the forms' validation; the question's exact texts for each provider (a table test); the steps through a scripted provider client; Cancel before and after the create; Stop with 0, 2 and an unreachable daemon; Delete's route needs the exact name; the vocabulary test over the new constants, the guides and the daemon's sentences.
- **The log rule** (B1's S6) holds over a whole run: no name, address, path, sentence, token or fingerprint in the app's or daemon's log.

## Compatibility

- `PROTOCOL` becomes **`main`'s number plus one when the first plan merges** (9 on `main` today; another plan may take 10 first): the app now needs routes the older daemon lacks and the link accepts only an equal protocol. The wire's change also moves `WIRE_SCHEMA_HASH` and the files `tools/contractgen` writes.
- Migration **`0016_runtime_machines.sql`** in the state database (new table only; nothing altered; decision 127's number). A daemon built from an older `main` refuses the database once this has run (as after every migration): copy first if going back matters. The plugin cache's database is not touched.
- An older app: skips the two new event types; lists a `machine` or `container` runtime "Needs a newer SmithAgents" and keeps it whole; saves the list without losing it.
- An older daemon with a newer app: the link refuses it as older or newer, as built.
- The file's `version` stays 1; nothing is written at launch.
- A manifest with `[provides.runtime]` is honoured by this build only; an older daemon (any since the cleanup) loads it with the note `manifest field "provides.runtime" is not known to this build, so it is ignored` and provides no machines (the four are embedded, so this concerns only a plugin folder, which this build refuses).

## After the cleanup of 2026-12-05

What changed in this design when it was checked against `main` at `b426656`, one line each:

- The other machine's control is `.sh` files on `sh -s --` and `smithagentsd` subcommands (Area 7), not a script language: the container's channel streams the same files and command, each argument its own word.
- `tools/fake-ssh` refuses any option it does not know and shares `crates/ssh-options` with the client: `-F` is added to both.
- The connector connects to the lockfile's HTTPS port: a container's daemon listens on the same port number that the engine publishes on `127.0.0.1` (found while checking, not made by the cleanup).
- The folder rule (Area 3, decision 123) refuses Docker Desktop's `docker` on a Mac even after `chmod g-w /usr/local/bin`: the container provider gets the setting `docker_file` (C21), and the app runs the `docker` the daemon chose (the reach's `program`) instead of an `AppConfig.docker_bin` of its own.
- A program the daemon runs gets only the allowed variables (Area 3): no `DOCKER_*` or `CODER_*` of the owner's shell reaches `docker` or `coder`; a Docker context on another machine is refused.
- `coder` gets `--global-config` of our own, and Homebrew's `coder` needs `chmod g-w`; Install through mise passes the rule.
- Coder's tunnel must sign in from the app's `ssh`, which holds no secret: proposed `smithagentsd coder-stdio` (C22, found while checking, to rule).
- Manifests are forward-compatible (Area 2): an unknown `[provides.runtime]` loads with a note instead of being refused, so the refusal of an installed provider is this part's code, and an older daemon ignores the role.
- The plugin contract is 3 (`crates/plugin-sdk`); this part does not change it, and its manifests say `contract = 1` as the agent providers' do.
- HTTP providers go through `HostServices`; the loopback test flag sets `HttpPolicy::allow_insecure_loopback`.
- The app has no editor of a plugin's settings: the form shows a provider's missing settings itself.
- B3's second plan (Add runtime…, the selector, D11 to D14) is not on `main` yet: the app's plan waits for it; nothing acts on `connect` yet, and the stopped-machine rule does not need it.
- The provider client runs on the root's `RemoteRunner`; the Machines section is the root's, not a shell domain (Area 8).
- Migration `0016` in the state database (decision 127); `PROTOCOL` is `main`'s number plus one at the first plan's merge; `WIRE_SCHEMA_HASH` and `tools/contractgen` follow the wire (Area 9).
- Files that moved: the daemon's flags are in `crates/smithagentsd/src/main.rs`, errors in `crates/server/src/api/error.rs`, the idle rule in `crates/server/src/lifecycle.rs`; the daemon's vocabulary test also reads `crates/smithagentsd/src`.
- The plans' code meets the six clippy lints rules.md names.

## The plans

Six plans, each at most twelve tasks, each its own line in every estimate and report (the owner:
"Coder, Runpod, THunder Compute should be their own estimates"). Order, with the reason:

1. **The category, the contract and the provider daemon** (about 10 tasks): the manifest role and its rules; the embedded-only rule in discovery; the wire types and events, with `tools/contractgen`'s list; migration 0016 and the store; the service (journal, plan and fingerprint, operations, cap, idle exit, crash safety); the adapter trait and `FakeAdapter`; the routes and their errors; the guards and flags (`crates/smithagentsd/src/main.rs`) and the `.cargo/config.toml` change; `FakeProviderApi`; the guide `docs/runtime-providers.md` and the vocabulary tests (the daemon's now reading `crates/smithagentsd/src`).
2. **The app's side** (about 11 tasks; starts once B3's second plan has merged): `Place::Machine` and the file's `machine` kind with its rules; `ProviderClient` on the root's runner; `Ssh` takes a per-runtime config file (`-F`, with `crates/ssh-options` and `tools/fake-ssh`) and `RemoteConfig` a `Reach`; the provider choice, its options and its missing settings in the New and Add forms; the plan question and the steps with Cancel; the Machines section; a machine runtime's row, state and menu; the Stop, Start and Delete questions; the link's use of the reach and the stopped state; the texts and the vocabulary test. Built on a fake provider.
3. **A container on this computer** (about 11 tasks): `Channel` under `SshRemote`, with `Ssh` and `DockerExec`; the `container` adapter; the image build; options and mounts; reach, the one port and `program`; the `docker_file` setting, the folder rule's sentence and the guard for `docker`; `tools/fake-docker`; the check's non-root line; the guide chapter; the recorded-run notes. **First**, because it needs no account and no money, and because it settles the one contract change (the channel) that the others do not need.
4. **Coder** (about 10 tasks): the `coder` adapter with its own `--global-config`; templates as choices; `config-ssh` into our file; the tunnel's sign-in (`smithagentsd coder-stdio`, as C22 is ruled); its recordings; `fake-coder`; the sentences; the guide chapter. Second: free to run against a self-hosted deployment, no price to get right, and it exercises the SSH channel with a ProxyCommand.
5. **Thunder Compute** (about 9 tasks): the HTTP adapter and its fake API shapes; the price; the instance's reach (the first task decides whether the API gives it); the sentences; the guide chapter. Before RunPod [my call, C12]: its API is documented with a plain bearer token, its smallest real run costs cents, and it has no public-IP template question.
6. **RunPod** (about 10 tasks): the HTTP adapter; which API version; GPU choices and price; the exposed-TCP SSH requirement and the root-user question; the sentences; the guide chapter.

Plans 4 to 6 each need plans 1 and 2 merged and are independent of each other: the owner can reorder or drop one without touching the others. Plans 3 to 6 are one build at a time as the rest of the roadmap, one real run each only when the owner allows it. Plan 2 also needs B3's second plan on `main` (its "Add runtime…" and Runtime selector), and none needs B3's third.

## Left to the builder

- The exact `docker`, `coder` and API fields and paths named "to confirm" above: each provider's plan opens with a task that re-reads the public page, records what it says, and fixes the manifest (as decision 97 did for mise).
- The Dockerfile's exact text and the default image's tag; whether `buildpack-deps:stable-scm` is the right base (it needs git, `tar` and a user).
- The layout of the Machines section and of the provider choice; the exact constants (timeouts: container build 15 minutes, a Coder create 20, an API call 30 s, waits 10 minutes).
- How `ssh_config`'s `Include` is spelled where the owner's `~/.ssh/config` does not exist.
- The names of the Rust types and modules beyond the wire types above.
- How the code meets the six clippy lints (no `.unwrap()` or `.expect()` outside tests, `# Errors` on every public function that returns a `Result`, no function over about 100 lines): the adapters' parsers and the service are written to them from the first task.

## Risks

1. **Agents as root.** The daemon runs agents with permissions bypassed, and Claude Code refuses that mode as root (from the designer's knowledge; to confirm with one free run). RunPod pods usually run as root. If so RunPod's plan needs a first task that makes or picks a non-root user (a start command in the pod), or RunPod is built after the others and says so in the guide.
2. **Thunder Compute's reach is unconfirmed**: if its API gives no address and user for an instance, only the owner's own SSH alias (a change to their `~/.ssh/config`) would work, which the design forbids; the adapter would be `unsupported` and the plan stops after its first task, reported.
3. **RunPod's direct SSH needs a public IP**, which not every pod type has: a GPU type without one is refused with a sentence; the choices list marks them.
4. **The provider daemon is the app's own daemon**: a person who stops it by hand during a create leaves a record in `unknown` (never a forgotten machine, but one to refresh).
5. **Trust on first use of a host key** for a machine just made (C10) is a weaker rule than B1's "never accepts a host key for you", chosen because the address and key of a pod are new at every start.
6. **A Linux daemon must exist** for each machine's architecture (B1's standing limit): the whole part is unusable for a provider until the owner has built `smithagentsd` for it.
7. **Every provider fact here is from search summaries**, not from the pages; the first task of each plan exists for that.
8. **Docker Desktop's `docker` and the folder rule**: on a Mac it is found only through the setting `docker_file` (C21) or after the owner runs `chmod g-w` on `/usr/local/bin` and on `/Applications`, which is the system's folder; without either the container provider stays `needs_setup`.
9. **Coder's tunnel needs the session token in the app's `ssh`** (C22): until the coordinator rules, the Coder plan cannot connect to a Coder space without breaking C4.

## Calls made for the owner (to verify)

Each has its reason and its cost if wrong. To overrule one: say which.

- **C1. The provider daemon is the app home's daemon** (the coordinator's leaning). Reason: the new machine has no daemon; this one always exists; the credential lives with the owner's secrets. Cost if wrong: provider work needs the app's own daemon alive; a separate "provider daemon" would be another process to start and guard.
- **C2. Both bindings: commands for the container and Coder, HTTP for RunPod and Thunder Compute.** Reason: the owner's rule that the contract is independent of how a provider is reached, and two real bindings prove it. Cost if wrong: a provider changes binding with one adapter and one manifest table, nothing else.
- **C3. The container is reached through the engine's exec, not SSH, and the rule becomes "ends as a channel that runs B1's scripts".** Reason: no key, no host key, no server, nothing published beyond loopback; B1's code is reused. Cost if wrong: if the owner wants "an SSH destination, always", the container needs an SSH server in its image and a published SSH port (approach 1). Changed after the cleanup (its means, not the call): the channel carries B1's `.sh` files on `sh -s --` and the copy's one-line command (Area 7), each argument a word of `docker exec`'s own, and hands over to the daemon's subcommands as SSH does; and the daemon's port is one number inside and outside, because the built connector uses the lockfile's port. Cost if wrong: none beyond the channel.
- **C4. The credential is a secret pointer in the provider daemon's `secrets.toml`; the provider's own stored login is never used.** Reason: the owner has several accounts and wants assignments that never fall back. Cost if wrong: an owner who already ran `coder login` must also set the pointer once.
- **C5. What the app shows**: a plan question before anything is made, steps with Cancel, a Machines section for every machine ever made, a state on the runtime's row. Reason: no forgotten machine, no surprise charge. Cost if wrong: layout.
- **C6. No auto-stop and no auto-wake** (decision 70's open questions): every start and stop is pressed. Reason: each spends or releases something. Cost if wrong: a stopped machine's runtime stays disconnected until Start.
- **C7. Stopping a machine that holds working agents is asked, not refused**, with the count (or "does not know" when the daemon is unreachable). Reason: refusal traps an owner whose daemon is wedged. Cost if wrong: one question that could be a refusal.
- **C8. Prices only from the provider's own API (or none for the container); never a kept table.** Reason: a table is wrong by the time it is read. Cost if wrong: for a provider whose API gives no price the question links its pricing page.
- **C9. A provider machine's data path is the SSH port-forward only; its daemon opens no port.** Reason: a paid public machine's daemon runs agents with permissions bypassed; decision 8's default (HTTPS on every interface) is for a machine the owner owns. Cost if wrong: HTTPS on a provider's machine needs a published port and its own question.
- **C10. A host key is trusted at first use for a machine the app just made, into a known-hosts file of the runtime's own, never the owner's; a changed key at an unchanged address is refused.** Reason: a new machine's key cannot be known any other way (except Coder's authenticated tunnel). It departs from "never accepts a host key for you". Cost if wrong: a machine reached through an interception in its first minutes could receive the daemon's token.
- **C11. Thunder Compute through its API, not `tnr`** (decision 70 named `tnr`). Reason: the program writes an alias into the owner's SSH configuration and is a program to install and guard; the API is what it wraps. Cost if wrong: if the API gives no reach, `tnr` becomes a command binding in that plan.
- **C12. Order: the container, Coder, Thunder Compute, RunPod** (the coordinator's was container, Coder, RunPod, Thunder Compute). Reason above. Cost if wrong: swap two lines; the plans are independent.
- **C13. The container's image is built locally from a base the owner can see, once, after a question**, named `smithagents-runtime:1`, with a non-root user; the owner may name any image. Reason: no release pipeline to publish an image, and agents cannot run as root. Cost if wrong: about 400 MB downloaded once.
- **C14. The container's daemon folder is a named volume; a folder of this computer is mounted only if the owner lists it**, read-write, with the plain warning. Reason: nothing of this computer is shared unless chosen; cloning is A3's. Cost if wrong: a container with no repository until the owner mounts one or clones by hand.
- **C15. A cap of 4 machines per provider not deleted.** Reason: a loop that creates must stop. Cost if wrong: one constant.
- **C16. Machine runtimes are a new `kind: "machine"` entry, not `kind: "ssh"` with a key.** Reason: addresses change at each start and an older app should say "Needs a newer SmithAgents" instead of blaming SSH. Cost if wrong: an older app cannot use a provider's machine even by hand.
- **C17. A create or delete that may have reached a provider is never repeated by the daemon** and ends `unknown`, with Refresh adopting by name. Reason: a repeated create is a second paid machine. Cost if wrong: one more press by a person.
- **C18. Provider daemon states after a restart: every busy record becomes `unknown`**, nothing resumed. Reason as C17.
- **C19. Built-in providers only**, until approving a third party's commands is built, as agent providers.
- **C20. `PROTOCOL` `main`'s number plus one when the first plan merges, and migration `0016`.** Changed after the cleanup: the brief's `0014` went to D5's first plan when the cleanup took `0011` and `0012` (decision 127), and another plan may raise `PROTOCOL` to 10 first. Cost if wrong: two numbers, set again at the merge; a migration is never renumbered once run.
- **C21. `docker` is found by the strict folder rule, or is the file the person names in the container provider's setting `docker_file`, run as given as a `--docker-bin` flag's is; the app runs the file the daemon chose.** New after the cleanup: decision 123 keeps the folder rule strict, and on a Mac it refuses Docker Desktop's `docker` (a link into `/Applications`, which is `0775`, group `admin`) even after `chmod g-w /usr/local/bin`; an app started from the Finder has no `/usr/local/bin` on its `PATH` either. Reason: the person's own choice is the exemption the rule already makes for a flag, and SmithAgents never changes the Mac's folders. Cost if wrong: one setting and one reach member; without the setting the owner must `chmod g-w` both `/usr/local/bin` and `/Applications`, or the container provider stays `needs_setup`.
- **C22. Coder's tunnel signs in through `smithagentsd coder-stdio`**, a subcommand that resolves the session token's pointer itself and gives the token to that one `coder ssh --stdio` by its environment. Found while checking this design against `main` (not made by the cleanup): the `ProxyCommand` that `coder config-ssh` writes runs in the app's `ssh`, which holds no secret, and needs a signed-in `coder`. Reason: it keeps C4 (no stored login, no token by value anywhere) and follows the cleanup's own pattern of daemon subcommands. Cost if wrong: one subcommand and one task in Coder's plan; the other way, the owner's own `coder login` used for the tunnel alone, breaks C4 for the tunnel.
