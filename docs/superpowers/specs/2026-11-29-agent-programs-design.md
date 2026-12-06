# Agents run by Claude Code, agy or Codex (Design)

Status: draft for the coordinator's approval, written 2026-11-29.
Part E1 of the roadmap (added by the owner on 2026-11-29; decisions 61 and 62
of the coordinator's record). Plans (later): seven, one parked, listed under
"Suggested split into plans".
Amended on 2026-11-29 with what agy's recording runs showed ("Real runs
needed") and the coordinator's rulings on them, made in the owner's place
and marked [decided].
Amended again on 2026-11-29 with three decisions of the owner and the
coordinator's twelve rulings on them, all marked [decided]: an agent program
is a built-in plugin of the category "agent provider" ("Agent providers: a
category of plugin"); the agent programs a runtime needs are installed with
mise, and mise itself when it is missing, while git is checked and reported
("Installing a program, and mise"); and the
glossary's Workspace, the logical grouping of runtimes and their agents,
whose definition lives in the client while a daemon lives on each runtime
and knows nothing of the grouping ("Words"). So an agent program's sign-in,
install and state are a daemon's, so one runtime's, never a Workspace's.
Then, the same day, the coordinator's rulings on the ten questions that
amendment raised, marked [decided] where they apply (the lookup and its
condition, the states, Node.js, agy, `[sign_in]`, the default program, root,
a program turned off, the runtime's check, mise's constants).

Legend: **[owner]** = the owner's words. **[decided]** = already in the
architecture design or a recorded decision. **[my call]** = the designer's;
collected at the end for the owner to verify. **[unconfirmed]** = read from a
program's documentation or `--help` but not seen in a real run; each waits for
a real run (those listed under "Real runs needed", or, for agy, one not made
yet).

**One sign-in of each program per daemon** [owner, confirmed 2026-11-29]:
"each deamon can have one sign-in of claude, agy and codex" (first said as
"deamon is limited to one per type of each"). One daemon has at most one
sign-in of each agent program: one Claude Code sign-in, one agy sign-in, one
Codex sign-in. An assigned sign-in belongs to a (daemon, program) pair, never
to an agent or a container. Two accounts of the same program mean two
daemons, so two runtimes.

**Where that rule holds, program by program.** For Claude Code and Codex it
holds wherever a daemon runs: each daemon gives its agents a sign-in folder
of its own (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`), so two daemons on one
computer and one OS user (the local runtimes of two Workspaces) keep two
accounts apart. **For agy it holds on one
computer and one OS user only with a Gemini API key per daemon.** agy keeps
its login in the operating system's keyring, one per OS user, shared by every
daemon of that user and by Antigravity's own app and editor extensions, and no
flag moves it: a run with a configuration folder of its own (`--gemini_dir`,
which SmithAgents always gives agy) still signs in from the keyring (seen in
the recordings). Two daemons of one user on one computer that both use agy's
stored login use one Google account; to give each its own, give each its own
`GEMINI_API_KEY`, or run it as another OS user, on another machine or in a
container. The app says so on agy's row (the sentence is under "agy's
sign-in and the owner's rule").

## What was read, and when

On 2026-11-29, reading only; no prompt, `exec`, `--print`, `acp`, `login`,
`logout`, `models`, `agents` or `mcp` was run, and no program's own folder was
opened.

- `--help` of `claude` (2.1.332), `agy` (1.5.18) and `codex` (codex-cli
  0.151.0) on this computer; `agy help acp|models|agents|mcp|plugin|install|
  remote-control|changelog`; `codex exec --help`, `codex exec resume --help`,
  `codex login --help`, `codex login status --help`, `codex logout --help`,
  `codex doctor --help`, `codex sandbox --help`, `codex app-server --help`.
- Antigravity's documentation as Markdown, `antigravity.google/docs/...`:
  `cli/headless`, `cli/reference`, `cli/acp`, `cli/conversations`,
  `cli/modes`, `cli/credits`, `cli/commands/usage`, `cli/troubleshooting`,
  `cli/using`, `cli/best-practices`, `cli/gcli-migration`, `install` (sign-in),
  `settings`, `permissions`, `sandbox`, `plans`, `faq`, `ide/extensions/acp`.
  One public GitHub issue (`google-antigravity/antigravity-cli#76`) and one
  public forum thread (`discuss.ai.google.dev`, "external orchestration of
  Antigravity CLI headless mode").
- Codex's documentation as Markdown, `developers.openai.com/codex/...` and
  `learn.chatgpt.com/docs/...`: `noninteractive`, `auth`, `cli/reference`,
  `config-reference`, `config-advanced`, `app-server`.
- `agy` is the Antigravity CLI: its documentation describes exactly the flags
  its `--help` shows (`--print`, `--output-format text|json|stream-json`,
  `--input-format stream-json`, `--conversation`, `--json-schema`,
  `--settings`, `acp`), and `agy acp --help` names its Google endpoints. The
  coordinator's reading is confirmed.
- In this repository: the architecture design (section 9 and 4.4), the
  parallel-work board, folder mode's design, `crates/server/src/harness/`,
  `service.rs`, `intents.rs`, `polish.rs`, `brief.rs`, `child_env.rs`,
  `limits/`, `store.rs` and the migrations, `bin/smithagentsd.rs`,
  `crates/core/src/{agent,intent,limits,lib}.rs`, the app's agents pane,
  Agent defaults and view models, `web/src/Chat.tsx`, `fake-claude`; on other
  branches (read, not changed): the agent's environment plan
  (`docs/superpowers/plans/2026-11-29-the-agents-environment.md` on `main`),
  the sign-in design (`.worktrees/sign-in-service`), the remote daemon's check
  and start scripts (`.worktrees/remote-runtimes`, `crates/client/src/remote/`).
- Later the same day the coordinator made agy's recording runs with agy 1.5.18
  ("Real runs needed"). agy's rows below say what they showed; the contract
  table says so once.
- For the second amendment, reading only: on `main`, the plugin guide
  (`docs/plugins.md`: the manifest, `[[commands]]`, `[provides.secrets]` and
  its binding, the install route, the host modes, the feedback plugin),
  `crates/plugin-host/src/commands.rs` (`CommandFinder`: the lookup, the
  version check, `install`, `MISE_INSTALL_URL`), its tests
  (`crates/plugin-host/tests/commands.rs`: a fake mise in a folder the
  finder is given), `crates/plugin-protocol/src/manifest.rs` (`Provides`,
  `SecretsRole`, `CommandDecl`, `is_valid_spec`), `crates/server/src/api.rs`
  (`install_error`), `bin/smithagentsd.rs` and the tests that pass
  `--claude-bin`; the sign-in design's `[sign_in]` and its agents rows; the
  install-over-SSH plan's machine check (`feat/remote-runtimes`). On the web,
  through a search engine's summaries only (no page was read whole, nothing
  was installed or run): mise's "Installing mise" page (its releases, its
  `SHASUMS256.txt`, its platforms, `~/.local/bin`) and its npm backend page
  (Node.js is needed to run what it installs, and is not installed with
  it); Claude Code's setup page (its npm package `@anthropic-ai/claude-code`
  beside the native installer); Codex's repository `openai/codex` (`npm
  install -g @openai/codex`, and binaries on its GitHub Releases);
  Antigravity's CLI install page (an install script that puts `agy` in
  `~/.local/bin`, Homebrew, winget; no mise package).

Measured 2026-11-30 on a fresh Debian 12 machine (aarch64) with mise
2026.11.9: `mise use --global npm:@anthropic-ai/claude-code` reports success
and leaves a `claude` that does not run (mise installs an npm package with
its own installer and does not run the package's post-install step, which is
what fetches the real program; `MISE_NPM_PACKAGE_MANAGER=npm`,
`MISE_NPM_SHELL_OUT=1` and `npm_config_ignore_scripts=false` change
nothing). mise's own registry names `claude` (`aqua:anthropics/claude-code`),
`codex` (`aqua:openai/codex`) and `agy`
(`aqua:google-antigravity/antigravity-cli`) each install a native program
that runs and needs no Node.js: Claude Code 2.1.332, Codex 0.172.0 and agy
1.5.20. So the three manifests' `install.mise` are `claude`, `codex` and
`agy`.

## Intent

An agent today is Claude Code: one seam (`trait Harness`) has one
implementation, and Claude Code's name, flags, output and sign-in are written
into the daemon, the limits, the polish passes, the app's texts and two
designs not yet built. The owner wants "to support claude, agy and codex"
[owner]. This part makes the agent program something each agent has: chosen
when the agent is made, defaulted on each runtime, run through its own
non-interactive mode, its output mapped to the same events, its tokens to the
same usage, its sign-in kept apart per program, and its absence or age said in
a sentence. Where a program cannot do what SmithAgents relies on, the design
says what happens instead.

Each program comes to the daemon as a built-in plugin of the category
"agent provider" [owner: "we can have categories for like context providers
and agent providers"]: its manifest says, as data, which command it is, how
it is installed, its minimum version, its sign-in rule, its default model
and how its plan windows are read, and names the daemon's own code that runs
it. A program that is missing is installed from the app with mise, on the
runtime where its agents run, and mise first when it is not there [owner:
"yes install with mise; if install is missing - install mise"].

## Goals

- An agent runs under Claude Code, agy or Codex; it keeps its program for its
  whole life.
- Each runtime has a default program, kept by its daemon; New agent and Send
  use it unless the owner chooses another for that agent or intent.
- Each program is a built-in plugin of the category "agent provider", told
  apart from the other categories by what its manifest declares; the
  daemon's plugin listing says each plugin's categories.
- A program that is not installed on a runtime is installed there, when a
  person asks, with mise; mise is installed first when it is missing, from
  a fixed release checked against its published SHA-256. `git` is checked
  and reported.
- Every ability SmithAgents relies on is supplied by each program, or the
  design says what replaces it: resume (a hard requirement [decided]), the
  turn's events, unattended running, the structured answer of the polish
  passes, tokens, version.
- Each program's sign-in is its own: one per program per daemon [owner]; the
  sign-in variables of one program never reach another program's agents.
- A program that is not installed, too old, or signed out is said in a
  sentence, before anything is kept or made.
- A program that keeps refusing (a usage limit, a refused sign-in, runs that
  fail before they begin) holds its own agents and queued intents on this
  daemon, for a time that grows, and never the other programs'.
- Tests never run a real program; each program has a stand-in that prints
  what the real one printed once.

## Non-goals

- A custom SDK, GitHub Copilot (later parts).
- Choosing a program automatically per task.
- Installing anything on its own: at a daemon's start, by a check, or by
  anything but a person's Install. Installing a program with anything but
  mise, or one that has no mise package. Installing `git`, Node.js or any
  system package. Signing in, ever.
- An agent provider from a third party (an installed plugin), and approving
  a third party's commands; the app's screens for plugins; runtime
  providers (Coder, RunPod, Thunder Compute: another roadmap part names the
  category; nothing of it is designed here).
- Changing an agent's program after it was made.
- A model or effort per message (the architecture's composer sketch); this
  part has one model and effort per program per runtime.
- Reading a program's plan windows where its non-interactive output carries
  none (Codex); the room left is named. agy's are read from a run of their
  own ("Limits per program").
- MCP servers, plugins or hooks for agents run by agy: agy runs in a folder of
  SmithAgents' own that has none ("Notes on the table"). A way for a
  Workspace to give its agents MCP servers is a later part.
- Stopping a turn from the app (still a non-goal, as in folder mode).

## Anti-goals

- A turn running under a program other than the agent's.
- One program's sign-in variable in another program's agent process.
- A queued intent burning through agents, worktrees and branches because its
  program is missing.
- A real program run by a test.
- Text a program printed in a log line, a sentence or an event, beyond what
  is already kept today (the transcript).
- An agent's turn run by agy in the owner's own agy folder (`~/.gemini`),
  with the owner's MCP servers, hooks and permission rules, and added to the
  owner's history.
- A plugin that starts an agent's process, sees its environment, or puts
  code into the runner.
- A script from the network piped into a shell; a mise that did not match
  its published SHA-256 made executable; an install that asks for more rights
  than the daemon's user has (`sudo`, a system folder), or one made on one
  runtime by another runtime's daemon.

## Constraints (from what is built)

- `crates/server/src/harness/mod.rs`: `trait Harness { run_turn, run_structured }`,
  `TurnRequest { prompt, cwd, resume_session_id, model, system_prompt_append }`,
  `StructuredRequest { prompt, cwd, schema, model, system_prompt_append,
  allowed_tools, timeout }`, `HarnessEvent` (`SessionStarted`,
  `TextBlockStarted`, `AssistantText`, `ToolUse`, `TurnCompleted`, `Failed`,
  `Usage`, `RateLimit`), `HarnessError` (`Spawn`, `MissingCwd`, `Timeout`,
  `Failed`, `InvalidOutput`).
- `harness/claude.rs`: spawns `claude` in its own process group with the
  prompt on stdin, a stderr tail, `GroupKiller` (TERM, then KILL after 2 s),
  the drain deadlines; `claude_parser.rs` reads stream-json lines one at a
  time, statelessly; `structured.rs` reads `structured_output`.
- `service.rs`: one `Arc<dyn Harness>`; `TurnRequest.model` is always `None`;
  the session id is saved as `agents.harness_session_id`; a turn that cannot
  start is recorded as `Agent process failed: <reason>` and the agent is
  `Dead`.
- `intents.rs`: the polish passes call `run_structured`; their sentences say
  "the claude CLI" (`PassFailure::user_message`); the polish model comes from
  `SMITHAGENTS_POLISH_MODEL` (`bin/smithagentsd.rs`).
- `polish.rs`: the prompt names Claude Code's tools ("Read, Grep, Glob") and
  `allowed_tools` holds those names.
- `brief.rs`: the brief is composed by the daemon (no run): a system-prompt
  append and a first message. Only the two polish passes are structured runs.
- `bin/smithagentsd.rs`: `--claude-bin` (default `claude`, found on `PATH`),
  which a dozen tests in `crates/app`, `crates/client` and `crates/server`
  pass with the path of `fake-claude`; `--git-bin` (default `git`).
- The plugin part (`docs/plugins.md`, `crates/plugin-protocol`,
  `crates/plugin-host`): a manifest's tables are strict (`deny_unknown_fields`,
  `Provides` among them, so a table this build does not know refuses the
  manifest); `[provides.secrets]` is a declaration with one binding,
  `[provides.secrets.command]`, and without the binding the manifest is
  refused (`a secrets provider fulfilled by code needs a newer contract`);
  `[[commands]]` has `name`, `label`, `min_version`, `install_url`,
  `install` (only `mise` is ever run) and `env`, and is honoured for built-in
  plugins only; `CommandFinder` finds a command by its bare name in `PATH`,
  mise's shims, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`,
  keeps only a regular executable owned by root or the user and written by
  no one else, reads the first version of the first line `--version`
  prints (with a `min_version`, a version it cannot read is
  `Missing { UnreadableVersion }`, which makes the plugin `needs_setup`),
  and is built from folders a test gives it; `POST /v1/plugins/{id}/commands/{name}/install` runs `mise use
  --global <spec>`, one install at a time, at most 10 minutes, and answers
  `mise_missing` with `https://mise.jdx.dev` when no mise is found: "mise is
  never installed by the daemon". The feedback plugin is the model of a
  plugin that is daemon code: embedded in the binary (`host = "in-process"`),
  `builtin: true`, enabled, commands only; a plugin without resources has
  its commands checked when its status is read (trusted 60 seconds), and a
  missing one makes it `needs_setup`.
- The sign-in design (A2, not built) defines `[sign_in]` and its binding
  `[sign_in.command]` (`command`, `sign_in`, `sign_out`, `check`,
  `signed_out_exit`), and an agents row per program (`agents:<program>`).
- `child_env.rs`: `remove_plugin_secrets`; the agent's environment plan adds
  `agent_process_env` and `set_agent_env` there.
- Limits (`limits/`, `docs/limits.md`, migration `0007_limits.sql`): `run_usage`
  rows and `plan_windows` keyed by window name alone; `Hold::Plan` holds every
  intent; the plan's readings come from Claude Code's `rate_limit_event`.
- Store: `agents` (no program), `intents` (columns), `settings` (JSON per key;
  `agent_defaults` holds `AgentDefaults { queue_limit, limits }`). Migrations
  `0001` to `0007` on `main`; D2's second plan expects `0008`.
- `PROTOCOL` is 5 on `main`.
- The app: agent rows (`view_models.rs`, `AgentRowVm`), Agent defaults
  (`views/settings/agent_defaults.rs`), the chat page's header (`web/src/Chat.tsx`,
  `{agent.name}`).
- The remote daemon's start script takes `PATH` from the owner's login shell
  (`START_SCRIPT`); its check script runs no agent program (`CHECK_SCRIPT`).

## The contract of an agent program

One row per ability, one column per program. "Cannot" says what SmithAgents
does instead. Every command line below runs with the agent's folder as its
working directory, its own process group, stdin piped, and the agent's
environment (see "The agent's environment per program").

agy's column is what its recording runs showed [confirmed 2026-11-29, agy
1.5.18], except where a cell says [unconfirmed]. Every agy turn, polish pass
and `/usage` run has `--gemini_dir <home>/agy-home` and `--log-file <file>`
(notes below); `agy --version` runs alone.

| Ability | Claude Code (`claude`) | agy (`agy`) | Codex (`codex`) |
| --- | --- | --- | --- |
| **Start a session in a folder** | `claude -p --output-format stream-json --verbose --include-partial-messages --dangerously-skip-permissions`; the prompt on stdin; the id is `system/init`'s `session_id` | `agy --gemini_dir <home>/agy-home --log-file <file> --input-format stream-json --output-format stream-json --dangerously-skip-permissions --settings <JSON>`, no `-p`; stdin is one line `{"event":"user","message":{"content":"<prompt>"}}`, then closed; agy runs that one turn and exits; the id is `init`'s `conversation_id` (at the line's top level) | `codex exec --json --dangerously-bypass-approvals-and-sandbox --skip-git-repo-check -C <folder> -`; the prompt on stdin (`-`); the id is `thread.started`'s `thread_id` |
| **Continue it later** (hard requirement) | `--resume <id>` | `--conversation <id>`, with the same stdin line; the new run's `init` has the same id; only with the same `--gemini_dir` folder, which keeps the conversations | `codex exec <the same flags> resume <id> -` (flags before `resume` [unconfirmed order]) |
| **Text** | `stream_event` `text_delta`, `content_block_start` of a text block | `step_update` lines, every field nested under `step_update`: `step_type` `agent_response`, its `text_delta` on an `ACTIVE` update, on the `DONE` one, or both (a step that only calls tools has a `DONE` with no text); a new `step_index` starts a block | `item.completed` of type `agent_message`: its whole `text` (no deltas) |
| **Tool use** | `assistant` `tool_use` blocks | `step_update.step_type` `tool`, its `ACTIVE` update: `tool_name`, `tool_info.parameters`; then `DONE` (`tool_info.output`) or `ERROR` (`tool_info.error`) | `item.started` of type `command_execution` (`command`), `mcp_tool_call`, `web_search`; `item.completed` of type `file_change` (`changes[].path`) |
| **Completion** | `result` (`is_error`, `result`, `session_id`) | `result`, every field nested under `result`: `status` (`SUCCESS`, `ERROR`), `response`, `error`, `finished_reason` (absent on success), `conversation_id`; exit 0 | `turn.completed`; `turn.failed` (`error.message`) |
| **Errors** | non-zero exit and stderr tail; `result.is_error` | `result.status` `ERROR` with `finished_reason` `error` and the message in `result.error` (after an `error_message` step), exit 3; a non-zero exit without a `result` | `turn.failed`; an `error` line; non-zero exit |
| **Stop a running turn** | TERM to the group, KILL after 2 s (as today) | the same: a `result` at once, `status` `ERROR`, `finished_reason` `interrupted`, exit 1, no child left; the conversation resumes after it | the same [unconfirmed what it prints] |
| **Run unattended** | `--dangerously-skip-permissions`: every tool, no prompt | `--dangerously-skip-permissions` (`always-proceed`) and `artifactReviewPolicy: always-proceed` in `--settings`, so it never waits on a plan review | `--dangerously-bypass-approvals-and-sandbox`: no approval, no sandbox |
| **What it risks; sandbox** | everything the user can do; no sandbox used | the same; `--sandbox` exists (blocks `~/.ssh`, `.env`, unapproved network): not used, since an agent pushes over SSH and calls `gh` | the same; `--sandbox workspace-write` exists but blocks the network and writes outside the folder, and a worktree's git data is outside it (commits would fail): not used for turns |
| **Model** | `--model <name>` | `--model <slug>`, always passed (the default slug when none is set); the slug carries the effort (`gemini-3.8-flash-low`, `-medium`, `-high`; `agy models` lists them) | `-m <name>` |
| **Effort** | `--effort low\|medium\|high\|xhigh\|max` | in the model's slug; `--effort` exists but is not passed (how it combines with a slug's effort [unconfirmed]) | `-c model_reasoning_effort="<level>"` |
| **System-prompt append** | `--append-system-prompt <text>`, every turn | cannot: the append opens the session's first message (below) | `-c developer_instructions=<TOML string>`, every turn |
| **Structured answer (polish)** | `-p --output-format json --json-schema <schema> --restricted --permission-mode dontAsk --permission-prompts none --settings {"permissions":{"blockReadsOutsideWorkingDirectories":true}} --no-session-persistence --strict-mcp-config --tools Read,Grep,Glob` (as built by the plugin plan, `harness/claude.rs`: no `--dangerously-skip-permissions`, no `--add-dir`), needing Claude Code 2.1.259 or later (`MIN_STRUCTURED_VERSION`); it reads only inside the working folder (three kinds of outside read were refused in real runs of 2.1.332; the plugin guide says what was not tried); `structured_output` | NOT YET SHOWN to keep reads inside the working folder: the turn's command line and stdin line without `--dangerously-skip-permissions`, with `--json-schema <path>` (a file the daemon writes for the run; the inline form [unconfirmed], not used) and `--settings` holding a deny list of the tools that write or run; `result.structured_output` | NOT YET SHOWN to keep reads inside the working folder: `codex exec --json --ephemeral --sandbox read-only --ignore-user-config --skip-git-repo-check -C <repo> --output-schema <file> -`; the last `agent_message`'s text parsed as JSON |
| **Tokens and cost** | `result.usage`, `total_cost_usd` | the sum of the `usage` of the turn's `DONE` `agent_response` steps (`input_tokens`, `output_tokens`, `cache_read_tokens`); no cost; `result.usage` is the conversation's running total, not used | `turn.completed.usage`: `input_tokens` less `cached_input_tokens`, `cached_input_tokens`, `output_tokens`; no cost |
| **Plan or account limits** | `rate_limit_event` | not in its stream; read from a run of its own, `agy --gemini_dir <home>/agy-home -p /usage`: the percent left per model group and window, with its reset, and no model turn ("Limits per program") | cannot in `exec` (the experimental app-server's `account/rateLimits/read` has them: later); no reading |
| **Version; minimum** | `claude --version` (`2.1.332 (Claude Code)`); minimum `2.1.331`, the version the committed recordings came from | `agy --version` (not in `--help`) prints `1.5.18`; minimum `1.5.18`, the version of the recordings | `codex --version` (`codex-cli 0.151.0`); minimum: the version of the recordings (expected `0.151.0`) |
| **Extra folders** (nothing in SmithAgents uses them today) | `--add-dir` | `--add-dir` | `--add-dir` |
| **MCP servers and per-run settings** | turns: the user's and the repository's servers load, as today; polish: `--strict-mcp-config` loads none | turns: none of the owner's: agy runs in the daemon's own folder (`--gemini_dir`), which holds no MCP server, plugin, hook or setting; a repository's `.agents/mcp_config.json` [unconfirmed: not seen]; polish: `mcp(*)` denied | turns: `config.toml`'s servers load; a repository's own only for a project the owner trusted; polish: `--ignore-user-config` loads none |
| **A refused sign-in in its output** | A2's readings: an `assistant` `error` of `authentication_failed`, `account_on_hold`, `oauth_org_not_allowed`; `api_error_status` 401; `apiKeySource` | a refused key: an `error_message` step, then `result.status` `ERROR`, `finished_reason` `error`, `result.error` holding `API key not valid`, exit 3; no login: `result.error` holding `authentication required` [unconfirmed: a signed-out agy was not seen] | text of `turn.failed` / `error` [unconfirmed shape] |
| **A usage limit in its output** | a `rate_limit_event` with `status: "rejected"` | [unconfirmed]: what an exhausted quota prints (none was made); its `/usage` run shows a window at 0% before | [unconfirmed]: exec's lines for a usage limit (the app server calls it `usageLimitExceeded`) |

Where a program cannot say that it refused or that a limit is reached, the
program hold counts its runs that fail before they begin ("When a program
keeps refusing", below).

Notes on the table:

- **agy's prompt goes on stdin through stream-json input**, with no `-p`, for
  a turn and for a structured run [decided]. With `-p` the prompt is an
  argument, and an argument is bounded (128 KiB for one argument on Linux)
  while a polish seed may be 200 KiB; stream-json input carries it on stdin,
  as Claude Code's and Codex's do. agy reads the one line, runs that turn and
  exits once stdin is closed (seen; a run with `-p "<prompt>"` instead
  answered the same). Several lines in one run were not tried [unconfirmed].
- **agy's own folder** [decided]. Every agy turn, polish pass and `/usage`
  run the daemon starts gets `--gemini_dir <home>/agy-home`, agy's
  configuration folder. In a new empty
  folder agy makes its `antigravity-cli/` and `config/` and keeps its
  conversations there, so a resume needs the same folder. Without the flag
  agy runs in the owner's own folder (`~/.gemini`): an MCP server of the
  owner's that never connects blocks every unattended turn without a word
  (the first step's time limit, below), the owner's hooks and permission
  rules apply to agents, and each agent turn lands in the owner's own
  history. So **an agent run by agy has no MCP server, plugin or hook of the
  owner's**: a limit of this part, said in the guide and in agy's block in
  Agent defaults; a way for a Workspace to give its agents MCP servers is a
  later part. The flag is not in `agy --help`: the program check proves it
  ("Where a program must be"), an agy that refuses it is `unsupported` with
  its sentence, and the daemon never runs agy without it (no fallback to the
  owner's folder). The folder is not a sign-in: agy's login stays in the
  keyring ("Sign-in per program"). The daemon makes `<home>/agy-home` (mode
  0700) when it is missing and never reads or writes inside it.
- **Every agy run gets `--log-file`** [decided]: a turn, a polish pass and
  the `/usage` run each write `<home>/logs/agy/<start, UTC, as
  20261129T120000Z>-<8 hex digits>.log`, in a folder of mode 0700. The daemon
  keeps the 50 newest and removes the older ones when it starts an agy run
  [my call]. A log names the Google account, so SmithAgents never reads,
  shows, copies or sends one; only the first step's sentence names a log's
  path. The guide says to leave `logs/agy/` out of a copy of the home that
  leaves the machine.
- **The first step's time limit** [decided]. agy starts no step until every
  MCP server it starts has connected; one that never connects leaves the
  stream at `init` for ever, and only the log says why (seen with the owner's
  folder). So an agy turn or polish pass with no `step_update` 120 s after
  the run started is ended as a stop is (TERM to its group, KILL after 2 s)
  and fails: a turn with `agy did not start the turn within 2 minutes. Its
  log is LOG on this runtime.`, a polish
  pass with `polish pass N failed in agy; retry`. The program hold counts it
  as a run that failed before it began ("cannot tell": two in a row). agy's
  own `--print-timeout` is not
  used: it was seen with `-p` only [unconfirmed with the stdin form].
- **agy's `--settings`** is "a JSON object of settings.json keys … for this
  session only, never saved". A turn passes `{"artifactReviewPolicy":
  "always-proceed"}`, and `"modelProvider": "gemini"` too when the agent's
  environment holds `GEMINI_API_KEY` (the documented way to run on an API key;
  seen: a run given an invented key so was refused by Google's service).
  A polish pass passes `{"agentMode": "", "toolPermission": "request-review",
  "permissions": {"deny": ["write_file(*)", "command(*)", "mcp(*)",
  "execute_url(*)"]}}`: deny wins over every allow [documented], and in
  headless mode an action that would ask is refused and the run goes on
  (seen: a denied tool's step ends `ERROR` at once and the run answers). agy's
  own folder holds no settings of the owner's, so nothing else merges in.
- **agy's `WAITING`** ("the run ended while waiting on input") is a completed
  turn: its text is the agent's question, and the owner answers in the chat
  [unconfirmed: not seen].
- **agy in a plain folder** (folder mode) was not tried: every recording ran
  in a git repository [unconfirmed].
- **The append for agy** has no flag. On a turn with no session yet (the
  first message), the agy harness sends `<append>` then a blank line then the
  message; later turns send the message alone. A compaction inside agy may
  drop it (a risk, below).
- **Codex's `-c developer_instructions=`** takes a TOML value; the harness
  writes the text as a TOML basic string (`"` and `\` escaped, control
  characters as `\uXXXX`) so no text can change the meaning of the flag.
  Whether a resumed thread takes the value of the resuming run is
  [unconfirmed]; the text is the same at every turn, so either is right.
- **Codex's `--output-schema`** takes a file: the harness writes the schema to
  `<home>/run/schemas/<uuid>.json` (mode 0600, in the daemon's private run
  folder) and removes it when the run ends, however it ends.
- **agy's `--json-schema`** is given a file's path the same way [decided]: the
  recorded structured runs passed one, so the agy harness writes the schema
  to its own `<home>/run/schemas/<uuid>.json` for the run (mode 0600),
  passes that path, and removes the file when the run ends, however it ends.
  The inline form (the JSON itself as the argument) is [unconfirmed] for agy
  and not used.
- **Codex needs `--skip-git-repo-check`** because a plain folder (folder mode)
  is not a git repository; it is passed always.
- **Codex's tokens:** its `input_tokens` include the cached ones (its sample:
  24763 input, 24448 cached), so the cached ones are taken out, and
  SmithAgents' `input_tokens` means the same for the three programs: input
  that was not a cache read. agy's do not include them (a resumed turn: 2,251
  input, 7,469 cache reads). Whether Codex's `output_tokens` includes
  `reasoning_output_tokens` is [unconfirmed]; agy's `total_tokens` equals input
  plus output (seen), and whether its `output_tokens` holds `thinking_tokens`
  is [unconfirmed]: every recording had none.
- **Per turn, not per thread.** agy's `result.usage`, `num_turns` and
  `duration_seconds` are the conversation's running totals (a resumed turn's
  `result` said 11,762 input: the first turn's 9,511 and its own 2,251), so a
  turn's usage is the sum of the `usage` of its `DONE` `agent_response` steps
  [decided], each one model call's, and `result.usage` is not used. A stopped
  turn's model call that never reached `DONE` is not counted (its `result`
  counted it: 11,800 input against 9,509 in its steps), so a stopped turn
  records less than it spent. Whether
  Codex's `turn.completed.usage` is the turn's or the thread's running total
  on a resumed thread is [unconfirmed] (real run C2). If it is a running
  total, Codex's plan (plan 7) keeps each agent's last total in memory and in a column of its
  own (`agents.program_usage_total`, added by plan 7's own migration only
  then), records the difference, and records a total smaller than the last one
  whole (a new thread).
- **Minimum versions** are the versions whose output a committed recording
  proves, written as the `min_version` of the program's command in its
  plugin's manifest. The programs update themselves (no maximum is set); a newer version
  that changes its output fails a turn with the parser's sentence, and the
  owner's report brings a new recording.

## Approaches considered: one way in or three

agy speaks the Agent Client Protocol (`agy acp`); Claude Code and Codex do not
(each has an adapter maintained by a third party, not installed here). Codex
also has an experimental JSON-RPC app server.

| | A. Each program's own non-interactive mode | B. ACP for agy, own mode for the others | C. ACP for all, through bridges |
| --- | --- | --- | --- |
| Resume | all three by id | ACP `session/load` for agy | through each bridge |
| Structured answer (polish) | all three have a schema flag | ACP has none: agy's polish would need its own mode anyway | none for any |
| Tokens | all three report them | ACP's prompt answer has a stop reason, no documented usage | lost or partial |
| Plan windows | Claude Code's line, as today; agy's own `/usage` run | the same | Claude Code's line lost |
| Unattended | each program's flag | ACP asks the client for each permission; the client must answer, or agy runs with its flag | each bridge's own rules |
| Stop | signals | `session/cancel`, a clean stop | `session/cancel` |
| Cost | three parsers and three stand-ins over one shared process runner | a JSON-RPC client (a new crate), two shapes of adapter | two programs the owner has not installed (out of scope), a Node runtime |

**Chosen: A.** [my call] It is the only way that keeps resume, the structured
answer and the token readings for all three, with nothing new installed. Its
cost is held down by one shared runner: everything `claude.rs` does with a
process today (spawn in a group, the prompt on stdin, the stderr tail, the
drain after exit, the stop) moves into `harness/run.rs`, and each program adds
only its command line and its parser. B gains a clean stop and loses agy's
tokens and schema; C fails the scope. Codex's app server (rate limits through
`account/rateLimits/read`, `turn/interrupt`, `account/read`) is the room left
for Codex's plan windows: experimental, one long-lived process per agent, and
its documentation warns that its authentication endpoints "never [were]
permitted for commercial or hosted services". Not this part.

## The design

### Words

| Word | Meaning here |
| --- | --- |
| Workspace | The logical grouping of runtimes and their agents [owner, 2026-11-29]. Its definition (its name and its runtimes) lives in the client, in the app's own list; never called a "Space". |
| Runtime | Where a daemon runs agents: this computer or a remote machine. The glossary's "space" is the same thing. A daemon lives on each runtime and knows nothing of the Workspace it is grouped in, so everything a daemon keeps (its programs' sign-ins, installs, states, holds, limits and agent defaults) is one runtime's. Until roadmap part B3, a Workspace has exactly one runtime. |
| Agent program | The command-line program that runs an agent's turns: Claude Code, agy or Codex. |
| Agent provider | A plugin of that category: it declares `[provides.agent]`. Each agent program is one, built in. |
| Adapter | The daemon's own code that runs one agent program (its command lines, its parser, its stand-in), named by the agent provider's binding: `claude_code`, `agy` or `codex`. In the code it is the program's harness. |
| Harness | The code seam of that name, `crate::harness`. |
| The default program | The program New agent and Send use unless another is chosen: one per runtime, kept by its daemon in its agent defaults, as its limits are [decided]. |
| Program status | What the daemon found of a program on its runtime: its state (derived from its plugin's, "Where a program must be"), its version, its hold. |

### Agent providers: a category of plugin

[decided: the owner's "should Agent providers be a type of plugin?" and "we
can have categories for like context providers and agent providers"; the
coordinator's rulings 1 to 6]

**Categories.** A plugin's categories are read from what its manifest
declares; no key names them.

| Category | Its word | A plugin is in it when its manifest declares | Example |
| --- | --- | --- | --- |
| Context provider | `context` | `[[resources]]` or `[[tools]]`: records, and the tools that show them | GitHub |
| Agent provider | `agent` | `[provides.agent]` (this part) | Claude Code, agy, Codex |
| Secrets provider | `secrets` | `[provides.secrets]` (built) | the tests' Fake Vault |
| Runtime provider | `runtime` | planned in another roadmap part, for Coder, RunPod and Thunder Compute; nothing of it is designed here, and today a manifest with `[provides.runtime]` is refused as any table this build does not know is | |

- A plugin may be in more than one, or in none: the feedback plugin, whose
  behaviour is the daemon's own code, declares commands only.
- **The plugin listing says it in one member**, `provides`, in a plugin's
  status (`GET /v1/plugins`, `GET /v1/plugins/{id}`): its categories' words
  in the table's order, `[]` for none. Claude Code's plugin has
  `"provides": ["agent"]`, GitHub's `["context"]`, the Fake Vault's
  `["secrets"]`. [my call: not `categories`, since "category" is already
  the word of an enum value's category in the plugin guide and in
  `GET /v1/catalog`'s `vocabulary`.] It cannot change while the daemon
  runs, so `plugin_updated` leaves it out, as it leaves out `tools`. An older
  client ignores it.
- The contract stays 1: a category is a declaration the host reads.

**The declaration and its binding.** `[provides.agent]` says what is
provided: an agent program, its sign-in rule, its default model, and how its
plan windows are read. `[provides.agent.command]` says how it is fulfilled:
by one of the plugin's `[[commands]]`, run in its own non-interactive mode
by one of the daemon's compiled-in adapters. This is the form of
`[provides.secrets]` and its `[provides.secrets.command]`, and of A2's
`[sign_in]` and its `[sign_in.command]`; a command is the only binding
built. Claude Code's manifest, embedded in the daemon:

```toml
id = "claude-code"
name = "Claude Code"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "claude"
label = "Claude Code"
min_version = "2.1.331"                  # the version of the committed recordings
install_url = "https://code.claude.com/docs/en/setup"
install = { mise = "claude" }            # mise's registry name: a native program

[provides.agent]                         # the declaration: what is provided
sign_in_variables = [                    # A1 plan 3's 19, in its order
  "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY",
  "CLAUDE_CODE_USE_MANTLE", "CLAUDE_CODE_USE_ANTHROPIC_AWS", "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
  "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
  "AWS_BEARER_TOKEN_BEDROCK", "ANTHROPIC_AWS_API_KEY", "ANTHROPIC_FOUNDRY_API_KEY",
  "ANTHROPIC_FOUNDRY_AUTH_TOKEN", "ANTHROPIC_IDENTITY_TOKEN_FILE", "ANTHROPIC_PROFILE",
  "ANTHROPIC_FEDERATION_RULE_ID",
  "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS",
]
sign_in_folder = "CLAUDE_CONFIG_DIR"
plan_windows = "in_turn"                 # read from each turn's own output
                                         # no default_model: the program's own

[provides.agent.command]                 # the binding: how it is fulfilled
adapter = "claude_code"                  # one of the daemon's adapters
command = "claude"                       # one of the manifest's [[commands]]
```

agy's and Codex's, past the same first five lines (`id`, `name`, `version`,
`contract`, `host`):

```toml
# id = "agy", name = "agy"
[[commands]]
name = "agy"
label = "agy"
min_version = "1.5.18"
install_url = "https://antigravity.google/docs/cli/install"
install = { mise = "agy" }               # mise's registry name: a native program

[provides.agent]
sign_in_variables = ["AGY_ADC_AUTH", "GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"]
                                         # no sign_in_folder: agy keeps its login in the keyring
default_model = "gemini-3.8-flash-medium"
plan_windows = "own_run"

[provides.agent.command]
adapter = "agy"
command = "agy"
plan_windows_args = ["-p", "/usage"]     # the adapter adds --gemini_dir and --log-file
fixed_env = { AGY_CLI_DISABLE_AUTO_UPDATE = "true" }

# id = "codex", name = "Codex"
[[commands]]
name = "codex"
label = "Codex"
min_version = "0.151.0"                  # expected: the version of the recordings, once made
install_url = "https://github.com/openai/codex"
install = { mise = "codex" }             # mise's registry name: a native program

[provides.agent]
sign_in_variables = ["CODEX_API_KEY", "OPENAI_API_KEY", "CODEX_ACCESS_TOKEN", "OPENAI_BASE_URL"]
sign_in_folder = "CODEX_HOME"
plan_windows = "none"

[provides.agent.command]
adapter = "codex"
command = "codex"
```

A2's first plan adds each one's `[sign_in]` (its sign-in check), once it
parses that table ("Sign-in per program"); until then a manifest holding it
would be refused, since the tables are strict.

The rules, each with a `ManifestError` and its `rule()` sentence; a
manifest that breaks one is refused, as `[provides.secrets]`'s are:

| Rule | `rule()` |
| --- | --- |
| `[provides.agent]` without `[provides.agent.command]` | `an agent provider fulfilled by code needs a newer contract` |
| `sign_in_variables`: at most 32, each a variable name (`^[A-Za-z_][A-Za-z0-9_]{0,127}$`) that is not reserved (`SMITHAGENTS_*`, `LD_*`, `DYLD_*`, `PATH`, `HOME`, as for a command's `env`), each once; `sign_in_folder` optional, by the same rule and not in the list | `an agent provider's sign-in variable is not a valid, unreserved name, or is named twice` |
| `default_model`: optional; a model by this part's rule (1 to 100 letters, digits and `. _ : / @ [ ] -`, not starting with `-`) | `an agent provider's default_model is not a model name` |
| `command`: one of the manifest's `[[commands]]`, and not one that has `env` (an agent's environment is the daemon's, built from `[agent_env]`, and never holds a plugin's secrets) | `[provides.agent.command] names a command the manifest does not declare, or one with env` |
| `plan_windows_args`: present exactly when `plan_windows` is `own_run`; 1 to 16 arguments, each 1 to 128 characters with no control character | `[provides.agent.command] plan_windows_args must be given with plan_windows = "own_run" only, as 1 to 16 plain arguments` |
| `fixed_env`: at most 8; each name valid, not reserved, and not a sign-in or folder variable of this provider; each value 1 to 256 characters with no control character | `[provides.agent.command] fixed_env holds a name or a value that is not allowed` |

What depends on the daemon rather than on the file is loaded and reported in
`not_honoured`, one sentence each, as an unknown role is:

- an `adapter` this daemon does not have (below);
- a `plan_windows` word it does not know (read as `none`): `[provides.agent]
  plan_windows is "WORD", which this build does not know, so no plan
  windows are read`;
- an adapter another loaded plugin already provides (the embedded one wins):
  `[provides.agent.command] names the adapter "NAME", which another plugin
  provides, so this one provides no agent program`;
- a sign-in or folder variable that is already another loaded agent
  provider's: `[provides.agent] names NAME, which is already another agent
  provider's sign-in variable, so this one provides no agent program`. So
  no variable is in two programs' rules.

**Tested against another binding, in the head.** An agent program reached
over an API would add a binding beside the command (say
`[provides.agent.http]`, naming an adapter of its own and its hosts) and
change nothing in `[provides.agent]`: its `sign_in_variables` would still
be its credentials, kept from the other programs' agents and given to its
requests rather than to a process; it would leave `sign_in_folder` out; its
`default_model` would mean the same; `plan_windows = "in_turn"` would be read
from its responses. Nothing in the declaration names a process, a flag or an
argument: those are the binding's (`command`, `plan_windows_args`,
`fixed_env`).

**What stays in the daemon, and why** [decided]. The plugin is data. The
daemon starts and stops the agent's process (the shared runner, its process
group, the stop), builds its environment (`child_env`, the sign-in rules),
masks what it prints, applies the time limits (the drain, agy's first step,
a structured run's), keeps the holds (the program hold, the plan holds) and,
for now, each program's parser of its own output. Why: a plugin that
started the process would hold every credential an agent is given and reach
every repository its agents work in; masking, the limits and the holds must
be the same for every program and cannot be left to a plugin to apply; and
a parser is code, for which contract 1 has no function. So the binding
names one of the daemon's compiled-in adapters, a fixed list: `claude_code`,
`agy`, `codex` (the wire names of `AgentProgram`). A plugin never starts an
agent's process, never sees its environment, and supplies no code to the
runner.

**An adapter the daemon does not have.** The plugin loads: the adapter is a
word of the daemon's vocabulary, so the file alone cannot be judged, as for
a role. Its `not_honoured` says `[provides.agent.command] names the adapter
"NAME", which this daemon does not have, so it is unsupported here and
provides no agent program`, and `GET /v1/programs`, which lists the
daemon's own adapters, has no row for it. A program of the list that this
build cannot run yet (plan 3's build has Claude Code's adapter only, until
agy's plan 5 and Codex's plan 7), or that
no loaded plugin provides, is `unsupported`: `This daemon cannot run PROGRAM
yet.`

**Only built in** [decided]. An installed plugin (one under
`<home>/plugins/`) that declares `[provides.agent]` is refused at load,
until approving a third party's commands is built: it does not load, no
route lists it, and the daemon's log says, in the fixed form of every
refused folder, `plugin.toml is not valid here: an installed plugin cannot
provide agent programs until approving a third party's commands is built`.
A built-in plugin (embedded, or in the `plugins/` folder beside the daemon)
may.

**The three built-in agent providers** [my call: embedded] are compiled into
the daemon as the feedback plugin is: host mode `in-process`, their
manifests in the binary, `builtin: true`, enabled at the start, their ids
`claude-code`, `agy` and `codex` reserved from every plugin folder. They have
no code of their own, and no resources, hosts, secrets or settings: a
manifest, and through it an adapter. Their plugin state is `ready`, or
`needs_setup` when the command is missing or too old (advice, as for every
plugin without resources: what refuses an agent's message is the program
status), or `disabled`.

| `AgentProgram` and adapter | Plugin id | `name` | Command | `min_version` | `install.mise` |
| --- | --- | --- | --- | --- | --- |
| `claude_code` | `claude-code` | Claude Code | `claude` | `2.1.331` | `claude` |
| `agy` | `agy` | agy | `agy` | `1.5.18` | `agy` |
| `codex` | `codex` | Codex | `codex` | `0.151.0` (expected) | `codex` |

Where each hint comes from is under "Installing a program, and mise".

### The program of an agent

```rust
// smithagents_core::agent
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProgram {
    #[default]
    ClaudeCode,
    Agy,
    Codex,
}

impl AgentProgram {
    pub const ALL: [AgentProgram; 3] = [Self::ClaudeCode, Self::Agy, Self::Codex];
    /// "Claude Code", "agy", "Codex": every text the owner reads; equal to
    /// its built-in plugin's `name` (a test holds them equal).
    pub fn name(self) -> &'static str;
    /// "claude_code", "agy", "codex": the adapter an agent provider's
    /// binding names, and the program's name on the wire. Its command is
    /// its plugin's (`[provides.agent.command] command`), not the program's.
    pub fn adapter(self) -> &'static str;
}

pub struct Agent {
    // as before, and:
    /// The program that runs this agent's turns, for its whole life.
    #[serde(default)]
    pub program: AgentProgram,
}
```

- On the wire: `"program": "claude_code"`, `"agy"` or `"codex"`. A record
  without it reads as `claude_code`.
- **An agent keeps its program** [my call], as it keeps its way of working
  (folder mode): its session id means nothing to another program.
- **Existing agents become Claude Code agents**, by the migration's default.
- **The default program** is the daemon's `AgentDefaults.program`,
  `claude_code` when absent, so an existing runtime changes nothing until
  its owner chooses.
- **Per agent, with a default** — the architecture's sketch said "a default
  per Workspace"; it is a default per runtime [decided: the coordinator, on
  this design's question 6], since each daemon keeps its agent defaults (as
  it keeps its limits) and knows nothing of its Workspace; until B3 a
  Workspace has one runtime, so the two are the same. The program's model
  and effort are the runtime's too. A Workspace-wide default, if there is
  ever one, is the client's, kept with the Workspace's definition, and is
  applied to each of its runtimes (for the design of several runtimes in
  one Workspace).
  It is confirmed with one addition [my call]: an intent may name a program
  (`Intent.program`, `null` for the default program of the daemon that
  starts it, read when its agent is made). Without it, sending one intent to
  Codex would mean changing the default and back.
- **The polish passes run under the default program** when a pass
  starts [my call]: they are the daemon's own runs, not an agent's.
  Decided on 2026-11-30 (the coordinator's ruling, from the plugin plan's
  whole-branch review): a polish pass runs only under a program that can
  be held to the working folder (a structured run reads only inside it,
  "The seam"). Under one that cannot, or has not been shown to (agy and
  Codex today), the pass fails with a sentence that names the program;
  whether another program may polish instead is a setting the
  agent-programs plans decide. Cost if wrong: a Workspace whose only
  program cannot be held to the folder gets no polish until it can.

`AgentDefaults` gains:

```rust
pub struct AgentDefaults {
    pub queue_limit: Option<u32>,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub program: AgentProgram,
    #[serde(default)]
    pub programs: ProgramSettings,
}

#[derive(Default)]
pub struct ProgramSettings {
    #[serde(default)] pub claude_code: ProgramDefaults,
    #[serde(default)] pub agy: ProgramDefaults,
    #[serde(default)] pub codex: ProgramDefaults,
}

#[derive(Default)]
pub struct ProgramDefaults {
    /// `None`: the provider's `default_model` when its manifest has one
    /// (agy's), else the program's own default.
    pub model: Option<String>,
    pub effort: Option<Effort>,
}

#[serde(rename_all = "snake_case")]
pub enum Effort { Low, Medium, High, Xhigh, Max }
```

```json
{"queue_limit": 3, "limits": {"cpu_max_percent": null, "...": "..."},
 "program": "claude_code",
 "programs": {
   "claude_code": {"model": null, "effort": null},
   "agy": {"model": "gemini-3.8-flash-medium", "effort": null},
   "codex": {"model": null, "effort": "high"}}}
```

- A model is 1 to 100 characters of letters, digits and `. _ : / @ [ ] -`,
  not starting with `-` (it is an argument after `--model`); otherwise 400
  `invalid_model`. Models are typed, not listed: listing them (`agy models`)
  reaches a service.
- The model and effort are read at each turn and each polish pass, so a
  change applies at the agent's next turn. An effort the model does not
  accept fails that turn with the program's own message.
- **agy's effort is in its model's slug** [decided]: `gemini-3.8-flash-medium`
  is that model at medium effort, and agy's model stays a slug. agy is never
  given `--effort` (how it combines with a slug's own effort was not tried),
  so `programs.agy.effort` is not passed, and agy's block in Agent defaults
  has no Effort menu.
- **agy is always given `--model`** [decided]: `programs.agy.model`, else
  its manifest's `default_model`, `gemini-3.8-flash-medium`. So the
  model, and its group of plan windows ("Limits per program"), is always
  known to the daemon. The rule is the data's [decided: ruling 2]: a program
  whose manifest has a `default_model` is always given a model; one without
  (Claude Code, Codex) is given one only when the runtime's setting names it.
- `SMITHAGENTS_POLISH_MODEL`, when set, still wins for a polish pass under
  Claude Code, and only there (it holds a Claude model's name).

### The seam

```rust
pub struct TurnRequest {
    pub program: AgentProgram,
    pub prompt: String,
    pub cwd: PathBuf,
    pub resume_session_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub system_prompt_append: Option<String>,
    pub env: AgentEnv,                 // the agent's environment plan
}

pub struct StructuredRequest {
    pub program: AgentProgram,
    pub prompt: String,
    pub cwd: PathBuf,
    pub schema: serde_json::Value,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub system_prompt_append: Option<String>,
    pub timeout: Duration,
    pub env: AgentEnv,
}
```

- `StructuredRequest` loses `allowed_tools`: a structured run reads only
  inside the working folder by definition (its only users are the polish
  passes, and that is the contract the plugin plan built), and each harness
  holds it there its own way (the table's polish row), or answers that its
  program cannot be, and is then given no structured run ("The program of
  an agent"). The polish prompt's opening stops naming tools: "You may read
  the repository with read-only tools; you cannot change anything."
- **`Programs`**, a harness of its own (`harness/programs.rs`), holds one
  harness per program and passes each request to the one its `program` names.
  `AgentService` and `IntentService` keep their one `Arc<dyn Harness>`; the
  daemon gives them a `Programs`. Each harness is an adapter: it runs the
  file its program's status found (its plugin's command, "Where a program
  must be"), with its binding's `fixed_env`, and takes nothing else from the
  plugin. A program without a harness in this build is
  `program_unavailable` (state `unsupported`, below). Claude Code's harness
  moves behind `Programs` with no change of its command line, its parser or
  its events [decided].
- **The shared runner** (`harness/run.rs`): spawn (the agent's environment
  set by `child_env`), the prompt written on stdin by its own task (agy's as
  one stream-json line), stderr's tail (20 lines, 4 KiB), the drain after exit
  (1 s, at most 10 s), `GroupKiller`, `folder_is_missing`. Each program gives
  it a command line and a **parser for one run**: a value with state, fed one
  line at a time, giving `HarnessEvent`s, and asked once at the end for what
  the run's end means (Codex's `turn.completed` carries no thread id; agy's
  usage is summed over its `DONE` `agent_response` steps). Claude Code's
  parser keeps its stateless `parse_events` inside. agy's harness adds the
  first step's time limit (notes on the table).
- `HarnessEvent` does not change. `RateLimit` comes from Claude Code only;
  agy's plan readings come from its `/usage` run, outside any turn ("Limits
  per program").

### Mapping each program's output

**Claude Code**: as today.

**agy** (`--output-format stream-json`; one JSON object per line, `event`
naming its kind, and every other field nested under a member of that name,
`step_update` or `result`, as recorded [decided]):

| Line | Events |
| --- | --- |
| `{"event":"init","conversation_id":…,"init":{…}}` | `SessionStarted` |
| `step_update`, `step_type` `agent_response`, a non-empty `text_delta`, the first of its `step_index` | `TextBlockStarted`, then the `text_delta` as `AssistantText` |
| `step_update`, `agent_response`, a non-empty `text_delta`, its `step_index` seen | the `text_delta` as `AssistantText` |
| `step_update`, `agent_response`, `state` `DONE` with `usage` | added to the turn's usage |
| `step_update`, `step_type` `tool`, a `step_index` not seen yet (its `ACTIVE` update) | `ToolUse { name: tool_name, summary }` |
| `step_update` with `subagent_info` | nothing (a subagent's work, as Claude Code's sub-agent lines) [unconfirmed: not seen] |
| `step_update` of `user_input`, `system_message` (at a resume), `error_message` (before a failed `result`), `finish` (a structured run's last), a `tool` in `DONE` or `ERROR`, or a step type it does not know | nothing; an unknown step type is never an error |
| `result` | `Usage` (the turn's sum), then `TurnCompleted { session_id: conversation_id, is_error, result_text }` |

The step's state is `state`, never `status`. `result.status` `SUCCESS` is
`is_error: false` with `result_text` `result.response`; so is `WAITING`
[unconfirmed: not seen]. `finished_reason` `interrupted` (TERM or INT to agy)
is a stop, never a failure the program hold counts [decided], and it leaves
the agent exactly as a stopped Claude Code turn does today [decided]. Today
the owner cannot stop a turn (closing an agent while a turn runs is refused,
`crates/server/src/service.rs:618`); a Claude Code turn whose process is
stopped otherwise ends without a completed `result`, which `drive_turn`
records through `record_failure` (`service.rs:809`, `service.rs:900`: the
text so far, then `Agent process failed: <reason>`, and `TurnEnd::Dead`),
and `run_turn` stores the agent `Dead` (`service.rs:757`); a turn still
running when the daemon stops is marked `Dead` at the next start
(`store.rs:523`, `mark_stale_running_agents_dead`, called at
`bin/smithagentsd.rs:202`). So agy's `interrupted` is `TurnCompleted {
is_error: true, result_text: "the turn was interrupted" }`: the chat shows
`Agent process failed: the turn was interrupted` after what it printed, the
agent is `Dead` (its session kept: a message resumes it), and the program
hold does not count it. When the stop was the first step's time limit, the
harness gives that limit's failure instead. Any
other `status` (`ERROR` with `finished_reason` `error`, exit 3) is `is_error:
true`, and `result_text`, the refusal a person reads, is `result.error`'s
first line cut to 300 characters [decided; the length is my call]; agy's
standard error (an `error:` line and an `AGY_ERROR:` line) is not used. A
tool's summary is the first string of its `tool_info.parameters` under
`CommandLine` (`run_command`), `Path` (`write_file`), `AbsolutePath`,
`TargetFile`, `Query`, `Url` (the last four [unconfirmed]: not seen), else its
first string parameter (`schedule`'s `Prompt`), cut to 80 characters as Claude
Code's are. `step_index` goes on counting across a resume, so "seen" is
within one run.

**Codex** (`--json`; `type` naming each line's kind):

| Line | Events |
| --- | --- |
| `thread.started` | `SessionStarted { thread_id }` |
| `item.completed`, `agent_message` | `TextBlockStarted`, `AssistantText { text }`; its text kept as the last message |
| `item.started`, `command_execution` | `ToolUse { name: "command", summary: command }` |
| `item.started`, `mcp_tool_call` | `ToolUse { name: "<server>.<tool>", summary: "" }` |
| `item.started`, `web_search` | `ToolUse { name: "web_search", summary: query }` |
| `item.completed`, `file_change` | `ToolUse { name: "file_change", summary: the first path }` |
| `reasoning`, `todo_list` and other items | nothing |
| `error` | its message kept, used if the run ends without a turn line |
| `turn.completed` | `Usage`, then `TurnCompleted { session_id: the thread id, is_error: false, result_text: the last message }` |
| `turn.failed` | `Usage` when it has one, then `TurnCompleted { is_error: true, result_text: error.message }` |

Codex prints a message whole, so a Codex agent reads "quiet" while it thinks
for more than 30 seconds; the state is right, the agent is silent.

### Structured runs (the polish passes)

| | Read from | `is_error` / failure | Usage |
| --- | --- | --- | --- |
| Claude Code | the last JSON object's `structured_output` (as today) | `is_error: true` | `usage`, `total_cost_usd` |
| agy | `result.structured_output` (an object) | `result.status` other than `SUCCESS`, or no `structured_output` (`InvalidOutput`); a tool step in `ERROR` (a denied tool, refused at once) is not a failure | the sum of its `DONE` `agent_response` steps |
| Codex | the last `agent_message`'s text, parsed as one JSON object | `turn.failed`, or a text that is not a JSON object (`InvalidOutput`) | `turn.completed.usage` |

The polish schemas already mark `additionalProperties: false` and list every
property as required, which OpenAI's strict schemas demand; whether Codex
accepts their `minItems` and `maxItems` is [unconfirmed] (real run C4 uses
pass 1's own schema). Claude Code takes the schema inline; agy and Codex a
file's path (notes on the table).

### Where a program must be

- **On the daemon's runtime** [decided: "the daemon should run on same
  [place] that the agents run"]. A program is its plugin's command, found as
  every plugin's command is found [decided: ruling 5]: by its bare name
  (`claude`, `agy`, `codex`) in `PATH`, then mise's shims folder,
  `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`, keeping only a
  regular executable owned by root or the daemon's user and written by no
  one else (the plugin host's `CommandFinder`). The local daemon gets the
  app's `PATH`; a remote daemon gets its owner's login-shell `PATH` from the
  start script; a program mise installed is found through mise's shims
  where `PATH` lacks them. The harness runs the file the check found. No
  setting in the app [my call]. (Today `claude` is found on `PATH` alone;
  "Compatibility" says exactly what this changes.)
- **The one lookup is kept, on one condition: nothing that runs today may
  stop running** [decided: the coordinator, on this design's question 1].
  So plan 3, which moves Claude Code behind the seam, has as a requirement
  a test, with fakes, for each place Claude Code's own installers put
  `claude`: its native installer's `~/.local/bin/claude` (a link into its
  versions folder), an npm global bin folder on `PATH` (a link to the
  package's script, as npm makes it), and Homebrew's (`/opt/homebrew/bin` and
  `/usr/local/bin`, a link into the Caskroom), each with the modes those
  installers give their files and folders. Each must be found and run. If
  the trust rule would refuse one of them (a folder or file its group can
  write, as an npm under a `umask` of 002 can leave), the rule gains that
  case in that task, so that no place Claude Code installs itself to is
  refused.
- **The flags stay, as the override of a command's path** [decided: ruling
  5]: `--claude-bin <path>` (on `main`), `--agy-bin <path>` and `--codex-bin
  <path>` (new). With one, the daemon runs that file for that program, as
  given, with no lookup and no check of who owns it (the person who started
  the daemon chose it, as today), and checks its version as a found file's;
  a value with no `/` is a command name, looked up as above. `CommandFinder`
  gains overrides, a command's name to a path, which `find` answers before
  its folders, and the daemon builds its finder with the three flags. So
  every test that starts a daemon with `--claude-bin <fake-claude>` runs
  unchanged, `--agy-bin` and `--codex-bin` point the daemon's tests at
  `fake-agy` and `fake-codex`, and a test of the plugin host gives a finder
  folders of its own holding a stand-in of that name, as its install tests
  do for `mise`. While a flag overrides a program's path, its Install is
  refused [my call]: 409 `command_overridden`, `this daemon was started with
  FLAG, so it runs that file; an install would not change what runs`.
- **The daemon checks each program as the plugin host checks a command**,
  and the program's state is derived from that one check (below)
  [decided: ruling 5]: at its start (in the background, never delaying
  readiness), on `POST /v1/programs/check`, when its plugin's status is
  read (the plugin host's rule for a plugin without resources, trusted 60
  seconds), after an install, and again before it refuses anything for a
  program whose last check is more than 10 seconds old (so installing a
  program by hand and retrying works without Check again). A check finds the
  file, runs `<file> --version` as the plugin host runs every command (no
  shell, from `/`, stdin closed, stderr discarded, every `SMITHAGENTS_*`
  variable left out, at most 10 seconds), with its binding's `fixed_env`
  (`AGY_CLI_DISABLE_AUTO_UPDATE=true` for agy), and compares the first
  version in the first line it printed with the command's `min_version`.
  The plugin host's check takes those variables from its caller ("What this
  changes in the plugin part").
- **agy's check then makes its plan run** [decided]: its binding's
  `plan_windows_args`, `agy --gemini_dir <home>/agy-home --log-file <file>
  -p /usage` (the adapter puts its two flags first), with the same environment,
  stdin closed, at most 15 seconds [my call], at most 4 KiB read; it spends
  nothing (no model turn). Exit 0 with at least one line it can read ("Limits per
  program") proves that agy takes `--gemini_dir`, which `agy --help` does not
  list; its lines are also agy's plan readings and A2's sign-in check. A run
  that exits non-zero with `gemini_dir` in its standard error is agy refusing
  the flag [unconfirmed: no such agy was seen]: agy is `unsupported` with its
  sentence, and no agy run starts (never in the owner's own folder instead).
  Anything else (signed out, offline, nothing it can read) leaves the state
  as `--version` made it.
- **States: one list, derived** [decided: ruling 5]. A program's state is
  read from its plugin's state, its command's state (the plugin host's
  `CommandState`, the same check that makes the plugin `needs_setup`) and
  its sign-in; there is no list of the program's own beside the plugin's.

  | State | Derived from | Usable |
  | --- | --- | --- |
  | `turned_off` | its plugin is disabled (below) | no |
  | `unsupported` | no loaded plugin provides it; this build has no adapter for it; or (agy) its plan run showed it refusing `--gemini_dir` | no |
  | `missing` | the command is `Missing`: no file where the daemon looks (`NotFound`) | no |
  | `too_old` | the command is `TooOld`: older than `min_version`, compared as three numbers | no |
  | `signed_out` | its sign-in: the program is held for a sign-in reason (this part's `refused`; with A2, its agents row of the program `refused`, `signed_out` or `other_sign_in`, each of which A2 makes a hold) | no: refused as the hold refuses (409 `program_held`), one way to refuse |
  | `unknown_version` | the command is `UnknownVersion`: found, but its version line could not be read | **yes, with a warning** |
  | `unchecked` | its command not checked since the daemon started | yes |
  | `ok` | the command is `Ready`: found, and at least `min_version` | yes |

  The first that applies, in the table's order, is the state. So the
  plugin's `needs_setup` and the program's `missing` or `too_old` are one
  check's answer read twice. `ready` of the earlier text is `ok`. The
  ruling's list names `ok`, `missing`, `too_old`, `unsupported` and signed
  out; `turned_off` (a disabled plugin) and `unchecked` (before the first
  check) are kept beside them [decided: the coordinator, on this design's
  question 2].
- **A version line that cannot be read never stops the agents** [decided:
  the coordinator; call 8 stands]: a program's version line can change
  without notice, and that must never stop every agent. Such a program is
  `unknown_version`: it runs, and its block in Agent defaults, its line in
  the runtime's info area and the agent rows' tooltips carry the warning
  (`PROGRAM did not say its version; SmithAgents runs it anyway.`); its
  first finding is logged once at `warn` with the program's name. The
  plugin host has no such case today (with a `min_version`, an unreadable
  version is `Missing { UnreadableVersion }`, and the plugin
  `needs_setup`), so plan 1 adds one: `CommandState::UnknownVersion { path
  }`, which `check` gives in place of `Missing { reason: UnreadableVersion
  }` (that reason goes). A plugin whose command is in that state is read as
  before for every plugin that is not an agent provider (`needs_setup`,
  with the built sentence `could not read its version`, so `gh` and the
  secrets providers change nothing), and as `ready` for an agent provider,
  whose program is `unknown_version`.
- **A program that is not usable**: a message to one of its agents is refused
  before it is kept (409 `program_unavailable`, the sentence, or for
  `signed_out` the hold's 409 `program_held`); New agent with
  it is refused the same way; an intent's start fails before anything is
  made (`last_start_error`: `could not start the agent: <sentence>`) and is
  tried again at later passes and on `programs_updated`; a polish pass fails
  to start (`polish pass N could not start: <sentence>`). A turn whose spawn
  finds no file marks the program `missing` and publishes `programs_updated`.
- **A program turned off** [decided: the coordinator, on question 8].
  Disabling an agent provider's plugin (`POST /v1/plugins/{id}/disable`,
  built) is allowed and never refused, also for the last program turned on
  and for the default program. Its program is `turned_off`: its agents keep
  their program, and cannot run until its plugin is turned on again; nothing
  of them is changed or lost.
  - A message to one is refused before it is kept (409
    `program_unavailable`): `PROGRAM is turned off on this runtime (its
    plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is
    turned on again. Turn the plugin on, then send again.`
  - An intent's start under it fails before anything is made
    (`last_start_error`): `could not start the agent: PROGRAM is turned off
    on this runtime (its plugin, PLUGIN_ID, is disabled). The intent starts
    once the plugin is turned on.`, and it is tried again on
    `programs_updated`, which turning the plugin on publishes. A polish pass
    under it does not start, with the same sentence.
  - A new agent cannot be given it: New agent with it (named, or as the
    default program) is 409 `program_unavailable`, `PROGRAM is turned off on
    this runtime, so a new agent cannot be given it. Turn its plugin on, or
    choose another program.`; the app's menus show it disabled. An intent
    may still name it, and waits as above.
  - A turn already running when its plugin is disabled is not stopped
    [my call].
- **agy's auto-updater** runs in the background whenever agy starts and holds
  a lock; several agents starting at once can wait on it [documented in agy's
  troubleshooting]. Every agy process the daemon starts gets
  `AGY_CLI_DISABLE_AUTO_UPDATE=true` [my call], now from its manifest's
  `fixed_env`; agy updates when its owner runs it.
- **`git` is checked and reported, never installed** [decided: ruling 10].
  The same check (at the start, on `POST /v1/programs/check`) finds git as
  the daemon runs it today (`--git-bin`, else `git` on the daemon's `PATH`:
  how git is found does not change), runs `git --version` under the rules
  of every command, and reads its version (`git version 2.47.1` gives
  2.47.1; no minimum). `GET /v1/programs` answers it as `git`, beside the
  programs: `ok` with its path and version, `missing`, or `unchecked`. The
  sentence when it is missing: `git is not installed on this runtime: no git
  on the daemon's PATH. Agents need it for every repository that is not a
  plain folder. Install it there with the system's own installer, then Check
  again in Settings, Agent defaults.` It refuses nothing that is not refused
  today: adding or working in a git repository already fails with its own
  sentence, and folder mode needs no git [my call]. It is shown in the
  runtime's info area (decision 60: a line `git 2.47.1`, or the sentence
  with the warning mark) and at the foot of Settings, Agent defaults' Agent
  programs group.
- **A remote daemon's check** (the app's check over SSH, before a daemon
  runs; B1's install-over-SSH plan already reports `claude=` and
  `claude_version=`) reports, for git, mise and each program, the path
  `command -v` finds under the owner's login-shell `PATH`, or empty, and the
  first line its `--version` prints: `git=`, `git_version=`, `mise=`,
  `mise_version=`, `claude=`, `claude_version=`, `agy=`, `agy_version=`,
  `codex=`, `codex_version=` [my call: B1's key names kept, the rest made
  alike]. The check of a runtime runs `--version` for git, mise and each
  program, none of which spends anything [decided: the coordinator, on
  question 9; the earlier text, that it runs none of them, is withdrawn]:
  each with its own time limit of 5 seconds, agy's with
  `AGY_CLI_DISABLE_AUTO_UPDATE=true`, its output read as one line, cleaned
  and bounded (the first line only, at most 4 KiB read, each hidden or
  control character a space, white space joined, cut to 200 characters [my
  call on the bounds]); whether a version is new enough is the daemon's to
  say once it runs. It runs nothing else. Its step
  "Check the machine" says what it found: `Linux x86_64 · git 2.43.0 · mise
  2026.10.19 · Claude Code 2.1.332`. The app says after a check that finds
  a program missing: `Not found on build.example: agy, Codex. Agents there
  can use Claude Code only until they are installed. Once the daemon runs
  there, Settings, Agent defaults, can install agy and Codex with mise.`
  (only the missing ones named, in the first and the third sentence;
  nothing when all three are found), and, when git is
  missing: `git is not installed on build.example, so agents there can work
  only in plain folders until it is installed.` A missing mise is not
  reported: an Install installs it.

### Installing a program, and mise

[decided: the owner's "yes install with mise; if install is missing -
install mise"; the coordinator's rulings 7 to 9 and 11]

- **The route is the plugin's.** Each program is a built-in plugin's
  command, so the built route `POST
  /v1/plugins/{plugin_id}/commands/{command}/install` installs it
  (`claude-code`/`claude`, `agy`/`agy`, `codex`/`codex`); this part adds no
  install route of its own. It runs `mise use --global <spec>` for the
  command's `install.mise` (installing the program and adding it to the
  user's global mise configuration, so it is on the user's `PATH` through
  mise's shims too), one install at a time per daemon
  (`install_in_progress`), mise's own install within it. Afterwards the
  command is checked again, and `programs_updated` is published when the
  program's state changed.
- **Only when a person asks.** Nothing is installed except in answer to that
  route: never at a daemon's start, never by a check, a turn, an intent or a
  scheduled run [decided: ruling 8]. In the app it is the Install of a
  program's block in Settings, Agent defaults.
- **On its own runtime.** The app asks the daemon of the runtime it shows,
  and a daemon on a remote machine installs there, as the user it runs as
  [decided: ruling 9]. No daemon installs on another runtime.
- **Signing in is never done by SmithAgents** [decided: ruling 9]. An
  install installs the program only; the owner signs it in on that runtime
  (A2's Sign-ins say how).
- **The hints, and where each comes from** [decided: ruling 7; the specs,
  the coordinator, on the measurement of 2026-11-30]:

  | Program | `install.mise` | From |
  | --- | --- | --- |
  | Claude Code | `claude` | mise's own registry name, `aqua:anthropics/claude-code`: a native program that runs and needs no Node.js (measured on 2026-11-30, "What was read, and when"). The npm package Claude Code's setup page names, `@anthropic-ai/claude-code`, installed by mise as `npm:@anthropic-ai/claude-code`, leaves a `claude` that does not run, so it is not used. That npm install needs Node.js 18 or newer [documented by Claude Code]: the Node.js minimum below. |
  | Codex | `codex` | mise's own registry name, `aqua:openai/codex` (Codex's GitHub Releases binaries): a native program that runs and needs no Node.js (measured on 2026-11-30). |
  | agy | `agy` | mise's own registry name, `aqua:google-antigravity/antigravity-cli`: a native program that runs and needs no Node.js (measured on 2026-11-30). Antigravity's own install page names an install script, Homebrew and winget, and no mise package. |

**Node.js, for an `npm:` spec** [decided: the coordinator, on question 3].
Before `mise use --global <spec>` for a spec that begins with `npm:`
(the feedback plugin's `npm:agent-browser`),
the install makes sure Node.js is there, through mise: when the lookup
finds no `node` whose `--version` (read as a command's version is) is 18
or newer [my call: Claude Code's documented minimum], it runs `mise use
--global node@lts` first (Node.js's long-term release, added to the user's
global mise configuration, so on the user's `PATH` through mise's shims),
for at most its own 10 minutes, then the program's spec. A `node` that is
there and new enough is left as it is. When Node.js's install fails, the
program's is not tried: 502 `install_failed`, `mise could not install
Node.js (exit status N), so LABEL was not installed` (or `… did not finish
within 10 minutes …`); mise stays installed if this install installed it.

**What an install will install, named before and after** [decided: the
coordinator, on question 3]:

- `GET /v1/plugins/{plugin_id}/commands/{command}/install` (new, in the
  plugin part) answers what a `POST` would install now, in order, and
  installs nothing: it runs only the lookups and `node --version`. Its
  refusals are the `POST`'s (`no_installer`, `not_allowed`,
  `command_overridden`, `mise_missing`). It answers
  `{"will_install": [{"name": "mise", "version": "VERSION", "place":
  "~/.local/bin/mise"}, {"name": "Claude Code", "spec": "claude"}]}`, each
  item there only when it would be installed (the command's own always is).
- The app asks before it installs (a question with **Install** and
  **Cancel**, Cancel the default), its text made from that answer: `Install
  on this runtime, with mise: mise VERSION (in ~/.local/bin), Claude Code
  (claude)? It can take a few minutes.`, naming only what is in
  `will_install`.
- The `POST`'s answer, today the plugin's status, becomes `{"plugin":
  <the plugin's status>, "installed": [...]}`, `installed` in the same shape,
  naming what this install installed, in order (a change of the built
  answer, in plan 2; the client's `install_plugin_command` returns it). A
  failure names, in its sentence, what was installed before it failed.

**mise, when it is missing** [decided: ruling 8]. When the install finds no
mise (the same lookup: `PATH`, mise's shims, `/opt/homebrew/bin`,
`/usr/local/bin`, `~/.local/bin`), the same Install installs mise first,
then Node.js when the spec needs it, then runs `mise use --global <spec>`
with it. The order of one install is always mise, Node.js, the program.

1. **Which mise.** One fixed version, and per supported target one release
   file and its SHA-256, as constants in the plugin host, in a new module
   `crates/plugin-host/src/mise.rs` beside `commands.rs`:

   ```rust
   /// The mise this daemon installs when none is found. Changing it is a
   /// change of these constants, reviewed: nothing is fetched at run time to
   /// decide what is trusted.
   pub const MISE_VERSION: &str = "…";
   pub const MISE_DOWNLOAD_BASE: &str = "https://github.com/jdx/mise/releases/download";
   pub struct MiseRelease {
       /// The daemon's own build target, `cfg(target_os, target_arch)`.
       pub target: &'static str,
       /// The release's file for that target, `mise-v<version>-<platform>`.
       pub file: &'static str,
       /// Its SHA-256 in hex, copied from the release's `SHASUMS256.txt`.
       pub sha256: &'static str,
   }
   pub const MISE_RELEASES: [MiseRelease; 4] = [/* macos-aarch64: …-macos-arm64,
       macos-x86_64: …-macos-x64, linux-x86_64: …-linux-x64-musl,
       linux-aarch64: …-linux-arm64-musl */];
   ```

   The version and the four SHA-256s are constants copied by the plan's
   writer from mise's published release page [decided: the coordinator, on
   question 10]: the writer picks a mise release at least two weeks old when
   the plan is written, copies its version and each file's SHA-256 from that
   release's page and its `SHASUMS256.txt`, and writes the page's address in
   the plan, so its reviewer checks the constants against it. Nothing but the
   release file itself is fetched at run time. The target is the daemon's own build (a daemon is built for
   the machine it runs on), so a daemon on a remote machine fetches that
   machine's file. The Linux files are mise's static builds (`-musl`), which
   need no particular C library [my call]. The files' exact names
   [unconfirmed: from mise's naming of its release files; the plan reads
   them on the release page].
2. **Download** `<base>/v<version>/<file>` over HTTPS, following redirects to
   `https` addresses only (GitHub serves release files from another host),
   at most 5 minutes and 100 MB [my call], streamed into a new file in
   `~/.local/bin` named `.mise-<16 hex digits>.part`, mode 0600, its SHA-256
   computed as it is written; the `.part` file is removed however the
   install ends, unless it was renamed into place. The base is the constant; only a test gives
   another (a loopback stand-in), through the installer's constructor; no
   flag or variable changes where mise comes from.
3. **Check** that SHA-256 against the constant before the file is made
   executable. A file that differs is deleted.
4. **Place** it: mode 0755, renamed to `~/.local/bin/mise`, where mise's own
   installer puts it for a user (`$HOME/.local/bin`, made with mode 0755
   when it is missing). **Never more rights than the daemon's user has**
   [decided: the coordinator, on question 7]: no `sudo`, no system folder,
   no script from the network, no shell; mise is installed for the user the
   daemon runs as, in that user's own home. When that user is root (a
   container's normal case), it is installed for root, in root's own home
   (its `~/.local/bin`); that is not a case of `mise_missing`. A file already at `~/.local/bin/mise` that the
   lookup refused (written by others, or not a regular executable) is never
   replaced: the install fails.
5. **Prove** it: `~/.local/bin/mise --version`, read as a command's version
   is, must give `MISE_VERSION`; else the file is removed and the install
   fails. Then Node.js when the spec needs it, then `mise use --global
   <spec>`, as built, each for at most its 10 minutes.

Every failure of these steps answers 502 `mise_install_failed` (new), each
message a fixed sentence holding nothing mise or the network printed; the
log gives the step and an I/O error's kind, and names no path but
`~/.local/bin`:

| Step | Message |
| --- | --- |
| the download: an HTTP status | `mise VERSION could not be downloaded (HTTP status N); nothing was installed` |
| the download: the connection | `mise VERSION could not be downloaded (the connection failed); nothing was installed` |
| the download: 5 minutes passed | `mise VERSION could not be downloaded within 5 minutes; nothing was installed` |
| the download: over 100 MB | `mise VERSION could not be downloaded: it was larger than 100 MB; nothing was installed` |
| the checksum | `the mise VERSION that was downloaded is not the file mise published (its SHA-256 differs), so it was deleted; nothing was installed` |
| the write | `mise could not be written to ~/.local/bin (REASON); nothing was installed`, REASON one of `permission denied`, `no space left`, `the daemon has no home folder`, `a file named mise is there that the daemon does not run`, `a file system error` |
| the proof | `mise VERSION was written to ~/.local/bin but does not run on this runtime, so it was removed; nothing was installed` |

`mise_missing` (409, built) stays for the one case where there is no mise
to install: a target with no file in the table (`mise is not installed,
and SmithAgents has no mise for this kind of machine (OS ARCH); install it
from https://mise.jdx.dev, then try again`). Once mise is installed, a
`mise use` that fails answers as built (`install_failed`), and mise stays
installed.

### Sign-in per program

A program's sign-in belongs to a daemon, so to one runtime: each daemon
checks, assigns and holds the sign-ins of its own programs, and the app
shows them per runtime [decided: the coordinator's ruling on words]. Its
sign-in rule (the first two rows below) is its manifest's
`sign_in_variables` and `sign_in_folder`, and its check (the row "A check
that spends nothing") is declared through A2's `[sign_in]`, which A2's
first plan adds to the three manifests, with its parser; the agent
programs plans leave them without it [decided: ruling 2, and the
coordinator on question 5]. Each check runs as its adapter runs the program: with the agent's
environment for that program, the adapter's own flags (agy's `--gemini_dir`
and `--log-file`, Codex's `-c cli_auth_credentials_store="file"` with an own
folder), and the adapter reading what the row says. agy's check is its plan
run: one run, at most once a minute, is both.

| | Claude Code | agy | Codex |
| --- | --- | --- | --- |
| **Variables it reads for its sign-in** | the 19 of its manifest, A1 plan 3's list (6 provider switches, 11 credentials, `ANTHROPIC_BASE_URL`, `ANTHROPIC_CUSTOM_HEADERS`) | the switch `AGY_ADC_AUTH`; the credential `GEMINI_API_KEY` (used only with `modelProvider: "gemini"`); where requests go, `GOOGLE_GEMINI_BASE_URL` | the credentials `CODEX_API_KEY`, `OPENAI_API_KEY`, `CODEX_ACCESS_TOKEN`; where requests go, `OPENAI_BASE_URL` |
| **Its folder variable** | `CLAUDE_CONFIG_DIR` | none: its configuration folder is a flag, `--gemini_dir`, always `<home>/agy-home` [decided], and it holds no login | `CODEX_HOME` |
| **Precedence, highest first** | as the agent's environment plan says | an API key (`modelProvider` gemini with `GEMINI_API_KEY`; seen: an invented key was refused, not passed over for the stored login); Application Default Credentials (`AGY_ADC_AUTH=true`); the stored login | `CODEX_API_KEY` (documented for `exec`); the stored login in `CODEX_HOME` (ChatGPT, or an API key given to `codex login --with-api-key`). Whether `exec` reads `OPENAI_API_KEY`, `CODEX_ACCESS_TOKEN` or `OPENAI_BASE_URL` itself is [unconfirmed]; they are listed because inheriting them could only send a credential elsewhere |
| **Left inherited on purpose** | as the agent's environment plan says | `GOOGLE_CLOUD_PROJECT`, `GOOGLE_CLOUD_LOCATION`, `GOOGLE_CLOUD_QUOTA_PROJECT`, `GOOGLE_APPLICATION_CREDENTIALS` (inert without the switch; an agent's tools use them) | `CODEX_CA_CERTIFICATE`, `SSL_CERT_FILE` |
| **Where a login is kept** | `.credentials.json` in its folder (Linux, Windows) or the Keychain, keyed to the folder (macOS) | the OS keyring (the Keychain item "Antigravity CLI"; Linux's secret service over D-Bus; Windows' Credential Manager), one per OS user, shared with Antigravity's app and IDE extensions on that user; seen: a run in a new empty `--gemini_dir` folder signed in from it | `$CODEX_HOME/auth.json` or the OS keyring, as `cli_auth_credentials_store` says |
| **Kept apart per daemon by** | `CLAUDE_CONFIG_DIR=<home>/claude-config` (A2's own folder) | nothing: each daemon's own `--gemini_dir` folder keeps its conversations and settings apart, not the login, which stays in the keyring: agy runs on the account the OS user's agy is signed in to, whatever folder it is given, so every daemon of one OS user runs agy on the same Google account [decided]. Apart only by a Gemini API key per daemon, or by another OS user, machine or container | `CODEX_HOME=<home>/codex-home`, with `-c cli_auth_credentials_store="file"` on the login command and on every run, so the login is that folder's `auth.json` (whether a keyring entry is keyed per `CODEX_HOME` is not documented) |
| **A check that spends nothing** | `claude auth status --json` (exit 0 signed in, 1 not) | its `/usage` run, `agy --gemini_dir <home>/agy-home -p /usage` (no model turn) [decided]: exit 0 with at least one line it can read is signed in; anything else is "cannot tell" (a signed-out agy was not seen). It reads the stored login only. agy has no `login`, `logout` or status subcommand | `codex login status`: exit 0 when credentials are present [documented]; only the exit status is read (its text may show part of a key) |
| **How a refusal shows** | A2's three readings | `result.status` `ERROR`, `finished_reason` `error`, exit 3, `result.error` holding `API key not valid` (a refused key, seen) or `authentication required` (no login [unconfirmed]) | [unconfirmed]: real run C5 |

- **One sign-in of each program per daemon** [owner]: `[agent_env]` is per
  daemon and each program's variables are its own list, so a daemon can name
  one of each. A2's own folders are one per program per daemon.
- **agy and the owner's Google account.** Antigravity's FAQ: "Antigravity
  CLI headless mode (`agy -p`) is intended for direct scripting and CI
  workflows. Wrapping `agy` inside third-party coding agents or applications,
  or automating account rotation, is not supported under consumer plans."
  A forum reply by a staff member says the opposite for a local orchestrator
  launching the official binary. SmithAgents does what the reply describes
  (it runs the official `agy` and never touches its credentials), but the FAQ
  is the official page. SmithAgents runs agy under whatever sign-in agy has;
  agy's group in Agent defaults says, always: `Google's Antigravity FAQ says
  that running agy inside another application is not supported on consumer
  plans. A Gemini API key (GEMINI_API_KEY in Secrets) keeps within it.`
  [my call: support it and say so; the owner decides whether to use agy on a
  personal Google account]
- **agy on a remote Linux machine** needs an unlocked secret service over
  D-Bus for its login [documented]; a daemon started over SSH has none. The
  API key way works there; the guide says so.

### agy's sign-in and the owner's rule

The owner's rule (one sign-in of each program per daemon) holds for agy on one
computer and one OS user only with a Gemini API key per daemon (top of this
document). agy's stored login is one per OS user, shared by every daemon of
that user and by Antigravity's app and editor extensions.

**What the app can know.** Whether this runtime's agy uses its stored login
or an API key: it uses the stored login unless its daemon's `[agent_env]`
names `GEMINI_API_KEY` (the secrets overview lists the names; A2's agy row
says which). Where the runtime is: this computer, or another machine and the
OS user it signs in as over SSH. How many other runtimes the app knows on
that same computer (its list of Workspaces, which lives in the client, and
their runtimes).

**What it cannot know.** Whether another runtime's daemon uses agy at all,
or with its stored login: another daemon's `[agent_env]` is read only by
that daemon, which may not be running, and the app never reads a
`secrets.toml`. Which Google account the stored login is: agy has no status
command and prints no account in its output (its log names it, and
SmithAgents never reads a log). Whether Antigravity's own app is signed in
with it.

So the app does not wait for "two runtimes both use it" (it cannot see
that); it says what is shared whenever this runtime's agy uses the stored
login. On agy's row (A2's Sign-ins popover and Settings, and agy's block in
Agent defaults), under its state:

| Where | Sentence |
| --- | --- |
| this computer, other runtimes known on it | `Uses the Google sign-in stored for your user on this computer, the same as every runtime of yours here that uses agy without an API key, and Antigravity's own app. To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| this computer, no other runtime known on it | `Uses the Google sign-in stored for your user on this computer, shared with Antigravity's own app and any runtime you add here later. To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| another machine | `Uses the Google sign-in stored for dev on build.example, the same as every runtime that runs agy there as dev without an API key. To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` (`dev` and `build.example` from the SSH destination; without a user in it: `for the user it signs in as on build.example`) |
| an API key is named | nothing |

"Runtime" is the word the app uses for a Workspace's machine (the
glossary); each Workspace's local runtime on this computer has a daemon and
a home of its own, so two of them are two runtimes here.

The guide (`docs/agent-programs.md`) says the same, and why the app cannot
tell which account it is.

### The agent's environment per program

The agent's environment plan's rule, made per program. For an agent of
program P, what its process is given, in order, the later winning:

1. The daemon's environment without `SMITHAGENTS_SECRET_*`, and without any
   of P's sign-in variables when `[agent_env]` assigns P a sign-in (names one
   of P's sign-in variables or P's folder variable).
2. Each variable of `[agent_env]`, **except a sign-in or folder variable of
   another program**: `CLAUDE_CODE_OAUTH_TOKEN` named in `[agent_env]` reaches
   Claude Code's agents only, `CODEX_API_KEY` Codex's only. Every other
   variable (`GH_TOKEN`, `NPM_TOKEN`) reaches every agent.
3. What P's binding sets, its manifest's `fixed_env`:
   `AGY_CLI_DISABLE_AUTO_UPDATE=true` for agy's processes; nothing for the
   others.

Polish passes get the same as an agent of the program they run under. A
variable inherited from the daemon of another program's list is left as it is
(an agent may run another program as a tool); only what `[agent_env]` names
is kept to its program.

The rules are data from the manifests [decided: ruling 2]: A1 plan 3's
`SignInRule` gains owned lists, made from each loaded agent provider's
`[provides.agent]` when the plugins load, and the code that applies them
knows no program, as A1 plan 3 already says of it.

```rust
// smithagents_core::secrets
pub struct SignInRule {
    pub program: AgentProgram,
    /// Its manifest's `sign_in_variables`.
    pub variables: Vec<String>,
    /// Its manifest's `sign_in_folder`.
    pub folder: Option<String>,
}
/// One rule per program a loaded agent provider provides; no name in two.
pub struct SignInRules { /* … */ }
impl SignInRules {
    pub fn rule(&self, program: AgentProgram) -> Option<&SignInRule>;
    /// The program whose sign-in or folder variable `name` is, if any.
    pub fn program_of(&self, name: &str) -> Option<AgentProgram>;
}
/// Whether `name` is a sign-in or folder variable of `rule`'s program.
pub fn assigns_sign_in(rule: &SignInRule, name: &str) -> bool;

// crate::child_env
pub(crate) fn agent_process_env(snapshot: impl IntoIterator<Item = (OsString, OsString)>,
                                given: &AgentEnv, program: AgentProgram, rules: &SignInRules,
                                fixed: &[(String, String)]) -> Vec<(OsString, OsString)>;
pub(crate) fn set_agent_env(cmd: &mut Command, given: &AgentEnv, program: AgentProgram,
                            rules: &SignInRules, fixed: &[(String, String)]) -> &mut Command;
```

A1 plan 3's constant `CLAUDE_CODE_SIGN_IN` (and its
`CLAUDE_CODE_SIGN_IN_VARIABLES`) becomes the list in Claude Code's manifest;
a test holds the manifest's 19 equal to A1 plan 3's, in its order. No name
is in two rules: the plugin load says so ("Agent providers"), and a test
does too. A program with no loaded provider has no rule, and no agent of it
runs (`unsupported`). Masking is unchanged: the values a turn is given are
masked in what it prints.

### Limits per program

- **`TurnUsage` does not change**; each parser fills it as the table says:
  `input_tokens` never includes cache reads, `cache_creation_tokens` is 0 and
  `cost_usd` `None` for agy and Codex. A budget counts input, output and
  cache-write tokens of all programs together.
- **Budgets, the machine's limits, spacing and "Agents working at once"
  stay per daemon** [owner: "limit is owned by each instance of a daemon"],
  not split per program.
- **The plan hold becomes per program** [my call], because a plan is one
  program's account: Claude Code's 5-hour window refusing says nothing about
  Codex's account, and holding a Codex intent for it would be wrong. A
  reading is kept per (program, window). The `plan` hold names its program
  and holds the queued intents that would start under that program (the
  intent's `program`, else the default program); the others start.
  Claude Code reports its windows in its stream and agy's are read from a
  run of their own (below); Codex reports none, so for Codex "the plan's
  limit is reached" holds nothing: its windows are "not known". What keeps
  Codex's queue (and agy's, when its runs fail another way) from burning
  through intents is the program hold, below.
- **agy's windows** [decided] come from `agy --gemini_dir <home>/agy-home
  --log-file <file> -p /usage`, which answers without a model turn (seen:
  exit 0 in about 2 s). It prints one line per model group and window, four
  today, tab-separated: the group, the window, the percent **left**, and
  when it resets (UTC; the epoch when there is nothing to reset):

      Gemini Models<TAB>Weekly Limit Remaining<TAB>99%<TAB>2026-12-04T18:00:00Z
      Gemini Models<TAB>Five Hour Limit Remaining<TAB>99%<TAB>2026-11-29T19:00:00Z
      Claude and GPT models<TAB>Weekly Limit Remaining<TAB>100%<TAB>1970-01-01T00:00:00Z
      Claude and GPT models<TAB>Five Hour Limit Remaining<TAB>100%<TAB>1970-01-01T00:00:00Z

  - **A line is read** when it has four fields, the third `N%` with N a
    whole number from 0 to 100 and the fourth a UTC time. Each line read is
    one reading of agy, as a `RateLimitReading`: `window` the group and the
    window as one name (`gemini_models.weekly`, `gemini_models.five_hour`,
    `claude_and_gpt_models.weekly`, `claude_and_gpt_models.five_hour`: each
    lowercased, its words joined by `_`, the window's `Limit Remaining` left
    out; at most 40 characters, as Claude Code's), `utilization` (100 − N) /
    100, `status` `rejected` at 0% left and `allowed` otherwise, `resets_at`
    the time, or none for the epoch. It is recorded with the run's end as
    its `seen_at`, as the limits record Claude Code's readings.
  - **A line it cannot read is ignored.** A run that fails, passes its 15
    seconds or reads no line is "unknown": it records nothing, and never
    holds.
  - **How often**: after each agy turn or polish pass ends, and at the
    program check ("Where a program must be"), never more than once a
    minute: a turn's end or a check within a minute of the last run uses
    that run's answer. A2's sign-in check is the same run.
  - **Which group a model belongs to**, by its slug, as `agy models` lists
    them: `gemini-…` to `gemini_models`; `claude-…` and `gpt-…` to
    `claude_and_gpt_models`. The daemon always passes `--model` for agy (the
    runtime's agy model, else the manifest's `default_model`), so a run with no model
    cannot arise [decided]. A slug whose group the daemon cannot tell holds
    nothing: its windows' reading is "unknown"; the program hold still
    applies.
  - **What is held, and until when**: with C1's "The plan's limit is
    reached" On, the queued intents that would start under agy, while a
    window of the group of the runtime's agy model reads `rejected` in its
    newest reading; until the latest believed reset time of those windows
    (C1's `believed_reset`), or `PLAN_RETRY_AFTER` after the reading when
    none is believed. As C1's plan hold, it holds no message.
  - **Types**: today's carry it, with this part's `program` beside them:
    `RateLimitReading` and `PlanWindow` (`window`, `status`, `utilization`,
    `resets_at`, `seen_at`) and `Hold::Plan { window, resets_at, until }`.
    No new type. What is new is the rule for agy: its hold looks at the two
    windows of the model's group, read together, where C1's `plan_hold`
    looks at the newest reading of all of Claude Code's.
- **The status bar's sentence** shows a `plan` hold while an intent of its
  program is queued.
- **Usage rows record their program** (`run_usage.program`), so a later view
  can split them; nothing in this part reads it but the per-program plan.

```json
{"plan": [{"program": "claude_code", "window": "five_hour", "status": "allowed_warning",
           "utilization": 0.82, "resets_at": "2026-11-28T17:40:00Z", "seen_at": "2026-11-28T14:52:00Z"},
          {"program": "agy", "window": "gemini_models.five_hour", "status": "allowed",
           "utilization": 0.01, "resets_at": "2026-11-28T18:10:00Z", "seen_at": "2026-11-28T14:50:00Z"}],
 "holds": [{"kind": "plan", "program": "claude_code", "window": "five_hour",
            "resets_at": "2026-11-28T17:40:00Z", "until": "2026-11-28T17:40:00Z"}]}
```

### When a program keeps refusing: the program hold

Without it, a queue of Codex or agy intents starts one after another into a
usage limit or a refused sign-in, each making an agent, a worktree and a
branch that fails at once: Codex reports no plan window, agy's are read only
between its runs, and C1's plan hold is off unless the owner turns it on. The program hold is always on
[my call]: it is not a limit the owner sets but a program that is refusing.

**Not the limits' `Hold`, and why.** The limits' holds (`crates/server/src/limits/`)
fit in shape (a reason, an `until`, a "Waiting:" line, the runtime's warning
mark) but not in three rules that are built: with every limit off the limits
code is not consulted at all (decision 21), and this must work with every
limit off; a limits hold holds queued intents only and "agents you start
yourself never wait", and this must hold messages to the program's agents
too; and the limits are what the owner sets, this is never set. So it lives
with the program status (`crate::programs`, E1's own), beside `missing` and
`too_old`, and borrows from the limits: C1's rule for believing a reset time
(`believed_reset`: after the reading, at most `PLAN_RESET_MAX` after it), C1's
time texts, the "Waiting:" line on a queued intent, the idle monitor's count
of intents that wait for a time, and the runtime's info popover (decision 60)
with its warning mark.

**What counts.** A run of program P (a turn of any of P's agents, or a polish
pass under P) that ends failed (an error result, a reported failure, or a
non-zero exit), read as one of:

| Reading | Claude Code | agy | Codex | Holds after |
| --- | --- | --- | --- | --- |
| `limit` | a `rate_limit_event` with `status: "rejected"` during the run | [unconfirmed]: no run can make an exhausted quota cheaply; until one is seen, none | [unconfirmed]: until a recording shows exec's usage-limit line, none | one run |
| `refused` | A2's readings: an `assistant` `error` of `authentication_failed`, `account_on_hold` or `oauth_org_not_allowed`; `api_error_status` 401 | `result.status` `ERROR` with `result.error` holding `API key not valid` (seen) or `authentication required` [unconfirmed] | [unconfirmed]: real run C5 | one run |
| cannot tell (`failing`) | a failed run with neither reading that printed no assistant text and used no tool: it never began its work | the same | the same | two runs in a row |

Not counted, and the count is left as it is: a run the daemon stopped, a
polish pass that timed out, a folder that is gone (`MissingCwd`), a program
that could not be started (that is `missing`). A run of P that completes, or
that printed assistant text or used a tool before it failed (the agent's own
work went wrong, so P itself answered), sets P's count back to 0. "In a row"
is per program per daemon, across all of P's agents and polish passes. Until
a recording shows a program's `limit` or `refused` line, its refusals land in
"cannot tell", so its hold comes after two runs, not one.

For agy [decided]: a run that ends with exit 3 and `finished_reason` `error`
is a refusal that counts, read by the table (a refused key is `refused`;
another error is "cannot tell" unless it printed text or used a tool); one
that ends `interrupted` is a stop and is not counted; a tool step in `ERROR`
(a denied tool) is the tool's, not the run's. A run ended by the first
step's time limit (a turn or a polish pass) is one that failed before it
began ("cannot tell": two in a row); it counts although the other runs the
daemon stops do not, because it is agy that did not start, not a person who
stopped it.

**What is held**, on this daemon and for P only. Queued intents that would
start under P (the intent's `program`, else the default program) stay
Queued: the queue does not try them, so they get no start error and nothing is
made. Send on a Complete intent of P queues it. A message or chat to an agent
of P is refused before it is kept (409 `program_held`). A polish pass under P
does not start (`polish pass N could not start: <sentence>`). New agent with P
is allowed (it sends nothing). A turn already running is never stopped. The
other programs' agents and intents go on.

**For how long.**

| Reason | The hold ends |
| --- | --- |
| `limit`, with a reset time believed (Claude Code's reading) | at that time |
| `limit` with none; `failing` | after the back-off: 15 minutes the first time, twice the last each time a probe fails again, at most 4 hours |
| `refused` | when a person clears it (Try again), or when a check a person asks for in A2's Sign-ins finds P signed in (agy's check, its `/usage` run, sees its stored login only, so a refused agy key ends by Try again alone) |

When a timed hold ends, P is **probing**: the queue starts at most one intent
of P until that run ends, and messages are let through. The probe's run
decides: it completes, or fails after it printed text or used a tool: the hold
is gone and the back-off starts again at 15 minutes; it fails with a reading,
or fails before it began (one such run is enough while probing): P is held
again with the next back-off. A person's message during probing is a probe
too.

**How a person clears it.** **Try again**, on P's block in Settings, Agent
defaults, and on P's line in the runtime's info: `POST /v1/programs/{program}/try-again`
ends the hold at once and P is probing. For `refused`, sign P in first (A2's
Sign-ins says how, once it is built; until then the guide does).

**What is kept.** The hold survives a restart: a row per held program in
`program_holds` (below), with its reason, when it began, its `until`, its
back-off and whether it is probing. The count of "cannot tell" runs is in
memory; a restart starts it at 0. A daemon whose queued intents wait only for
a timed hold does not exit as idle (they count with the limits' waiting
intents); one held `refused` may exit, and holds again when it starts.

**With C1's plan hold** (Claude Code only, when "The plan's limit is reached"
is On): both may hold Claude Code. C1's holds from a reading before anything
fails; this one after a run failed. Both end at the same believed reset time.

**With A2.** A2's hold of the agents' sign-in becomes this hold, one per
program: A2 adds its reasons (`account_on_hold` and `organization` from a
turn; `signed_out` and `other_sign_in` from a check; `gone`) and its lifting
rules, and sets and lifts the row here; its sentences are A2's. Try again
lifts a hold that came from a turn, never `signed_out`, `other_sign_in` or
`gone`, which only a check or a changed assignment lifts (so Try again can
never run a turn under another sign-in than the assigned one). One hold per
program, one way to refuse.

On the wire, each program's status gains `hold`:

```json
{"program": "codex", "plugin_id": "codex", "name": "Codex", "command": "codex", "state": "ok",
 "path": "/path/to/codex", "version": "0.151.0", "minimum": "0.151.0",
 "installable": true, "install_url": "https://github.com/openai/codex", "message": null,
 "checked_at": "2026-11-29T10:00:00Z",
 "hold": {"reason": "failing", "since": "2026-11-29T14:10:00Z",
          "until": "2026-11-29T14:25:00Z", "probing": false}}
```

`hold` is `null` when P is not held; `reason` is `limit`, `refused` or
`failing` (A2 adds its own); `until` is `null` for a hold a person must
clear; `probing` is true from `until` on, until the probe's run ends. While
the reason is a sign-in's (`refused`, and A2's), the program's `state` is
`signed_out` ("Where a program must be"): the state says what the person
reads, the hold what is refused.

### Routes, events and errors

All behind the daemon's token; errors `{"error", "message"}`; no refusal
repeats what the client sent.

| Route | Body | Answer |
| --- | --- | --- |
| `GET /v1/programs` | | 200, the three programs' status and git's; runs nothing |
| `POST /v1/programs/check` | `{}` | 200, the status after checking all three and git (at most 10 s each, at once) |
| `POST /v1/programs/{program}/try-again` | `{}` | 200, the status: the program's hold ended and it is probing; the same answer when it was not held; 400 `unknown_program` |
| `GET /v1/plugins/{plugin_id}/commands/{command}/install` (new, in the plugin part) | | 200, `{"will_install": [...]}`: what a `POST` would install now; installs nothing; the `POST`'s refusals |
| `POST /v1/plugins/{plugin_id}/commands/{command}/install` (built) | none | 200, `{"plugin": <its status>, "installed": [...]}` (was the status alone; "Installing a program, and mise"); also 502 `mise_install_failed`, 409 `command_overridden` |
| `POST /v1/agents` | `{"repo_id": "…", "program": "codex"}` (`program` optional: the default program) | as today; 409 `program_unavailable` |
| `PUT /v1/intents/{id}/program` | `{"program": "codex"}` or `{"program": null}` | 200, the intent; 409 `invalid_state` once it is Sent or Resolved |
| `GET`, `PUT /v1/agent-defaults` | the record above | as today; 400 `invalid_model` |
| `POST /v1/agents/{id}/messages`, `.../chat` | as today | also 409 `program_unavailable`, 409 `program_held` |
| `POST /v1/intents/{id}/send` | as today | also 409 `program_unavailable`; a held program queues the intent (200, Queued) |

```json
{"programs": [
  {"program": "claude_code", "plugin_id": "claude-code", "name": "Claude Code", "command": "claude",
   "state": "ok", "path": "/path/to/claude", "version": "2.1.332", "minimum": "2.1.331",
   "installable": true, "install_url": "https://code.claude.com/docs/en/setup",
   "message": null, "checked_at": "2026-11-29T10:00:00Z", "hold": null},
  {"program": "agy", "plugin_id": "agy", "name": "agy", "command": "agy",
   "state": "unsupported", "path": "/path/to/agy", "version": "1.5.18", "minimum": "1.5.18",
   "installable": true, "install_url": "https://antigravity.google/docs/cli/install",
   "message": "This daemon cannot run agy yet.", "checked_at": "2026-11-29T10:00:00Z", "hold": null},
  {"program": "codex", "plugin_id": "codex", "name": "Codex", "command": "codex",
   "state": "missing", "path": null, "version": null, "minimum": "0.151.0",
   "installable": true, "install_url": "https://github.com/openai/codex",
   "message": "Codex is not installed on this runtime: no codex where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.",
   "checked_at": "2026-11-29T10:00:00Z", "hold": null}],
 "git": {"state": "ok", "path": "/usr/bin/git", "version": "2.47.1", "message": null,
         "checked_at": "2026-11-29T10:00:00Z"}}
```

`path` is on the daemon's machine and is shown to the owner; it is never
logged. `plugin_id` is the agent provider that provides the program (`null`
with no provider), `command` its command's name, `minimum` its
`min_version`. `installable` is true when the command has an `install.mise`
and no flag overrides its path, so the app offers Install; `install_url` is
the command's. Each entry has `hold` (see the program hold). Event:
`{"type": "programs_updated", "data": {}}`, when any state, version, path or
hold changes, git's included, and including a hold's `until` passing (the
daemon keeps one timer for the earliest); it also wakes the scheduler.

| Status | Code | Message |
| --- | --- | --- |
| 409 | `program_unavailable` | the program's sentence (below) |
| 409 | `program_held` | the hold's sentence (below) |
| 400 | `unknown_program` | `The program is claude_code, agy or codex.` |
| 400 | `invalid_model` | `A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.` |
| 409 | `command_overridden` | `this daemon was started with FLAG, so it runs that file; an install would not change what runs` (on the plugin's install route) |
| 502 | `mise_install_failed` | the step's sentence ("Installing a program, and mise"; on the plugin's install route) |

### What is stored

Two migrations, one per plan that needs it [my call: plans 3 and 4 below],
each the next free number when its plan merges (`0008` and `0009` unless
D2's second plan took `0008` first). Plan 3's `NNNN_agent_programs.sql`:

- `agents` gains `program TEXT NOT NULL DEFAULT 'claude_code'`: every
  existing agent is a Claude Code agent.
- `intents` gains `program TEXT` (null: the default program).

Plan 4's `NNNN_program_holds.sql`:

- `run_usage` gains `program TEXT NOT NULL DEFAULT 'claude_code'`.
- `plan_windows` is rebuilt with `program TEXT NOT NULL` and the primary key
  `(program, window)`; its rows move with `program = 'claude_code'`.
- A new table `program_holds`: `program TEXT PRIMARY KEY NOT NULL`, `reason
  TEXT NOT NULL`, `since TEXT NOT NULL`, `until TEXT` (null: a person clears
  it), `backoff_mins INTEGER NOT NULL`, `probing INTEGER NOT NULL DEFAULT 0`,
  `under TEXT` (A2's digest of the assignment a sign-in hold was set under;
  null for E1's own reasons). No row: not held.
- The agent defaults' new members live in the `settings` row as JSON; a row
  without them reads as Claude Code with every model and effort the
  program's own.
- Program status is in memory only, but for its hold; git's status is in
  memory only. The agent providers' manifests are in the binary; a disabled
  one is kept as every plugin's enabled state is (the plugin store, built).
- On disk, in the daemon's home: `agy-home/` (agy's own folder, filled by
  agy: its configuration and conversations; never read or written by
  SmithAgents) and `logs/agy/` (the 50 newest agy logs).
- Outside the home, only in answer to an Install: `~/.local/bin/mise` (and
  that folder when it is missing), and what `mise use --global` writes
  (mise's data folder and the user's global mise configuration).

### The app

**Settings, Agent defaults** is the shown runtime's (its daemon's agent
defaults, as its limits are), and gains, above "Agents working at once":

- `Program`, a menu button: `Claude Code`, `agy`, `Codex`, the current one
  checked; a program that is not usable is in the menu, disabled, with its
  state's short line under its name. Help: `New agents and intents use this
  program unless you choose another. An agent keeps the program it was made
  with.`
- A group `Agent programs`, one block per program, its name as the title:
  - its status line (texts below);
  - when the state is `missing` or `too_old` and the program is
    `installable`: **Install…** (the plugin's install route), with under it
    `Installs PROGRAM on this runtime with mise, and mise itself (in
    ~/.local/bin) when it is not there.`. It asks first
    [decided: the coordinator, on question 3]: the route's `GET` says what
    will be installed, and the question names all of it (`Install on this
    runtime, with mise: mise VERSION (in ~/.local/bin), Claude Code
    (claude)? It can take a few minutes.`, with **Install** and **Cancel**,
    Cancel the default); then
    the `POST`; while it runs, `Installing…`; when it ends, `Installed:
    mise VERSION, Claude Code.` from the answer's `installed`; a
    refusal shows the route's message under the block. When its command
    has no `install.mise` (none of the three today): `Install PROGRAM by
    hand on this runtime: INSTALL_URL`, a link.
  - `Model`, a text field, placeholder `The program's default` (agy's:
    `gemini-3.8-flash-medium`, its manifest's `default_model`, used when the
    field is empty);
  - `Effort`, a menu: `The program's default`, `Low`, `Medium`, `High`,
    `Extra high`, `Max` (not in agy's block: under its `Model` field,
    `agy's model names carry their effort, as gemini-3.8-flash-medium does.`);
  - for agy only, under its status: the FAQ sentence above, the shared
    sign-in sentence of "agy's sign-in and the owner's rule" when it applies,
    and always `SmithAgents runs agy in a folder of its own, so agents run by
    agy do not use your MCP servers, plugins or hooks.`;
  - while the program is held: its hold line (below) and **Try again**.
  - At the group's foot: git's line (`git 2.47.1 · /usr/bin/git`, or the
    daemon's sentence when it is missing), then **Check again** (`POST
    /v1/programs/check`); while it runs, `Checking…`.

| State | Status line |
| --- | --- |
| `ok` | `Version 2.1.332 · /path/to/claude` |
| `missing` | `Not installed on this computer.` (on another machine: `Not installed on build.example.`) |
| `unknown_version` | `Installed at /path/to/agy. Its version could not be read; it runs anyway.`, with the warning mark |
| `too_old` | `Version 0.140.0 is older than 0.151.0, the oldest SmithAgents works with. Update it, then Check again.` |
| `unsupported` | `This version of SmithAgents cannot run agy yet.` (an agy that refuses `--gemini_dir`: `This agy does not take --gemini_dir, so SmithAgents does not run it.`) |
| `turned_off` | `Turned off on this runtime (its plugin is disabled).` |
| `signed_out` | the hold's line (below) |
| `unchecked` | `Not checked yet.` |
| no status (an older daemon, or not read yet) | nothing |

**New agent** keeps its click: an agent of the shown runtime's default program.
Beside it a small menu button (accessible label `Choose the program for a new
agent`) lists `New agent with Claude Code`, `New agent with agy`, `New agent
with Codex`, the default's item ending ` (default)`, an unusable one disabled
with its status line as its tooltip. Choosing one then picks the repository
as New agent does today.

**An agent's row** shows, after its name, the program's name in the muted
tone when it is not its runtime's default (`Mercury  Codex`); the
accessible label and the compact marker's tooltip always name it: `Mercury,
Codex, Working`. When the program is not usable, the row's status mark gains
the warning tone and its tooltip ends with the status line.

**An agent's chat page** header reads `Mercury · Codex` (the web page's
agent gains `program`; its name comes from the same three names).

**The intent editor**, beside Send while the intent is not Sent: `Program:`
and a menu, `Default (Claude Code)` [my call: was `Workspace default (…)`;
the default is the runtime's], `Claude Code`, `agy`, `Codex`
(`PUT /v1/intents/{id}/program`). A queued intent's card names the program
when it is not the default. A Sent intent's card shows its agent's.

**The Limits section's Now block** names the program before each window:
`Claude Code, 5-hour window: 82% used, resets at 12:40 PM, read 12m ago`;
agy's name their group too: `agy, Gemini models, 5-hour window: 1% used,
resets at 1:10 PM, read 2m ago`.

**A held program.** Times are C1's time texts (a time on another day reads
with its date).

| Where | `limit`, reset time believed | `limit` without one | `refused` | `failing` | probing |
| --- | --- | --- | --- | --- | --- |
| a queued intent of that program | `Waiting: Claude Code's usage limit is reached. It resets at 12:40 PM.` | `Waiting: Codex's usage limit is reached. Codex is tried again at 2:40 PM.` | `Waiting: agy refused its sign-in. Sign it in again, then press Try again.` | `Waiting: Codex's last two runs failed before they began. Codex is tried again at 2:40 PM.` | `Waiting: Codex is being tried again with one intent first.` |
| the runtime's info (each held program, one line, with **Try again**; the runtime's line keeps the warning mark) and agy's, Codex's or Claude Code's block in Agent defaults | `Claude Code is held: its usage limit is reached, until it resets at 12:40 PM.` | `Codex is held: its usage limit is reached, until 2:40 PM.` | `agy is held: it refused its sign-in.` | `Codex is held: its last two runs failed before they began, until 2:40 PM.` | `Codex is being tried again with one intent.` |
| wherever "Queue held:" shows (C1's status bar; the runtime's line after decision 59) | `Queue held: Claude Code's usage limit is reached until 12:40 PM` | `Queue held: Codex's usage limit is reached until 2:40 PM` | `Queue held: agy refused its sign-in` | `Queue held: Codex's runs fail before they begin` | nothing |

"Queue held:" shows a program hold only while an intent of that program is
queued, before any limits hold, as C1's rule for its own holds. An agent's
row of a held program keeps its state's mark and gains the warning tone; its
tooltip ends with the runtime's-info line. A message to it is refused with the
daemon's sentence in the chat's notice.

**What a person reads**:

- A program missing or too old: the menus above and its block's Install; a
  message to its agent is
  refused with the daemon's sentence in the chat's notice; a queued intent
  reads `The agent could not start: <sentence>`.
- git missing: its line in the runtime's info area and in Agent defaults.
- A program signed out or refused: the program hold's texts above; with A2,
  A2's sentences, made per program (A2's design says them).
- A program at its usage limit, or whose runs keep failing before they
  begin: the program hold's texts above.
- A program that refuses a turn: the chat shows `Agent process failed:` and
  the program's own message, as today.

### Every sentence the daemon writes

`PROGRAM` is the program's name (its plugin's `name`), `COMMAND` its
command's name, `FLAG` the flag that gave a path. Every sentence that said
`where this Workspace's agents run` now says `on this runtime`: a program's
install and state are its daemon's [decided: the coordinator's ruling on
words].

| Case | Sentence |
| --- | --- |
| missing, found by name, installable | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.` |
| missing, found by name, no mise package | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it there by hand (INSTALL_URL), then Check again in Settings, Agent defaults.` |
| missing, a path given | `PROGRAM is not installed on this runtime: nothing can run at PATH, which the daemon was given with FLAG. Install it there, then Check again in Settings, Agent defaults.` |
| version unreadable (`unknown_version`: it runs, a warning) | `PROGRAM did not say its version; SmithAgents runs it anyway.` |
| too old | `PROGRAM VERSION is older than MINIMUM, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.` |
| unsupported | `This daemon cannot run PROGRAM yet.` |
| unsupported: agy refuses `--gemini_dir` | `This agy does not take --gemini_dir, which SmithAgents needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.` |
| turned off: a message | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` |
| turned off: an intent's start (after `could not start the agent: `), a polish pass (after `polish pass N could not start: `) | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled). The intent starts once the plugin is turned on.` (a polish pass: without the last sentence) |
| turned off: New agent | `PROGRAM is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.` |
| git missing (reported, refuses nothing) | `git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.` |
| an install, and mise | the sentences of "Installing a program, and mise" |
| a polish pass cannot start it | `polish pass N could not start PROGRAM; check that it is installed, then retry` |
| a polish pass failed in it | `polish pass N failed in PROGRAM; retry` |
| agy's run ended interrupted (a stop, not counted by the program hold; the agent `Dead`, as a stopped Claude Code turn) | `the turn was interrupted` |
| agy started no step within 120 s | `agy did not start the turn within 2 minutes. Its log is LOG on this runtime.` (LOG the run's `--log-file`) |
| agy refused a turn | `result.error`'s first line, cut to 300 characters, after `Agent process failed: ` |
| a Codex answer that is not JSON | `PROGRAM's answer was not the JSON that was asked for` (log and `InvalidOutput`) |
| held, `limit` | `PROGRAM's usage limit is reached, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| held, `refused` | `PROGRAM refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults.` |
| held, `failing` | `PROGRAM's last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |

The two polish sentences replace today's "the claude CLI" ones. The
not-usable and held sentences follow `polish pass N could not start: ` as they
are. The daemon's sentences hold no time: the app shows times from `until`.
The hold's beginning is logged at `warn` with the program and the reason, its
end at `info`; nothing a program printed is logged.

## How it is tested

No real `claude`, `agy`, `codex` or `mise`; no network beyond loopback;
nothing downloaded or installed [decided: ruling 11].

- **Stand-ins** beside `fake-claude`, in `crates/server/tests/bin/`:
  `fake-agy` and `fake-codex`, POSIX `sh` like it. Each is driven by its own
  variables (`FAKE_AGY_…`, `FAKE_CODEX_…`): `FIXTURE` (the JSONL printed on
  stdout), `ARGS_FILE`, `STDIN_FILE`, `EXIT`, `SLEEP`, `PID_FILE`,
  `TERM_FILE`, `STDERR`, `CONTROL_DIR`, `ENV_NAMES_FILE`, `ENV_VALUES` and
  `ENV_VALUES_FILE` (as the agent's environment plan gives `fake-claude`),
  `VERSION` (printed for `--version`; default the minimum), and
  `STRUCTURED_FILE` (agy: printed as the `result`'s `structured_output` when
  argv has `--json-schema`, and the schema file copied to
  `FAKE_AGY_SCHEMA_COPY`; Codex: printed as the last `agent_message`'s text
  when argv has `--output-schema`, and the schema file copied to
  `FAKE_CODEX_SCHEMA_COPY`; so a test sees it existed while the run ran).
  `fake-codex` answers `login status` with `FAKE_CODEX_LOGIN_STATUS_EXIT`
  (A2's check) and appends each `login`/`logout` run to `FAKE_CODEX_AUTH_LOG`.
  `fake-agy` answers `-p /usage` with `FAKE_AGY_USAGE` (default the
  `agy_usage.txt` fixture) and `FAKE_AGY_USAGE_EXIT`, appends each such run's
  argv to `FAKE_AGY_USAGE_LOG`, and with `FAKE_AGY_REFUSE_GEMINI_DIR` set
  exits 1 with `gemini_dir` on its standard error, as an agy without the
  flag might.
- **Fixtures**, each made from a real recording (below) with only what must
  go removed. agy's are made by hand by agy's plan's first task (plan 5) [decided]:
  `agy_stream_hello.jsonl` (A1), `agy_stream_resumed.jsonl` (A2),
  `agy_stream_tool_use.jsonl` (A3), `agy_stream_structured.jsonl` (A4),
  `agy_stream_structured_denied.jsonl` (A4b), `agy_usage.txt` (A5's
  `/usage`), `agy_stream_key_refused.jsonl` (A6),
  `agy_stream_interrupted.jsonl` (A7), `agy_stream_resumed_after_stop.jsonl`
  (A7b), and `agy_stream_init_only.jsonl` (A1's `init` line alone, for the
  first step's time limit); A2 adds a hand-made `agy_stream_signed_out.jsonl`.
  Codex's: `codex_exec_hello.jsonl`, `codex_exec_resumed.jsonl`,
  `codex_exec_tool_use.jsonl`, `codex_exec_structured.jsonl`,
  `codex_exec_signed_out.jsonl`, `codex_exec_interrupted.jsonl`.
- **Parsers**: unit tests per fixture, as `claude_parser.rs` has (every event
  in order; usage; the session id; text joined equals the result's text);
  lines that miss fields never panic; an unknown line is skipped. For agy:
  fields are read nested and `state` never `status`; `user_input`,
  `system_message`, `error_message`, `finish` and a made-up step type give
  nothing; a turn's usage sums only its `DONE` `agent_response` steps (the
  resumed turn's input is 2,251, not its `result`'s 11,762; the stopped
  turn's 9,509, not 11,800); `interrupted` gives `is_error: true` with
  `the turn was interrupted` (the agent `Dead`, as a stopped Claude Code
  turn's) and is not counted by the program hold; the
  refused key's `result_text` is one line of at most 300 characters; a
  denied tool's `ERROR` does not fail the structured run.
- **Harnesses**: `crates/server/tests/agy_harness.rs` and
  `codex_harness.rs` check the argv of a new and a resumed turn, the prompt
  on stdin (agy's as one stream-json line), model and effort, the append (agy:
  on the first message only; Codex: the TOML string, with a text holding `"`,
  `\` and a line break), `--settings` (and `modelProvider` when the
  environment holds `GEMINI_API_KEY`), the structured run's flags, the schema
  file (agy's `--json-schema` path, Codex's `--output-schema`) removed after
  success, failure and timeout. For agy also: every run has `--gemini_dir
  <home>/agy-home` and `--log-file` under `<home>/logs/agy/`, never `-p` for
  a turn or a structured run, always `--model` (the default slug when none
  is set), never `--effort`; the 50 newest logs are kept; `agy_stream_init_only.jsonl` with
  `SLEEP` ends at the first step's time limit (the limit a parameter the test
  sets short) with TERM to the group and the sentence naming the log. The
  process's life (exit, stderr tail, grandchildren, stop) is tested once, on
  the shared runner, through `claude_harness.rs` as today.
- **The daemon**: `Programs` passes each request to its program; a
  `FakeHarness` records `program`; a message to an agent whose program is
  `missing` is refused with 409 and not kept, and is accepted after the
  stand-in appears and 10 s pass (a paused clock); a queued intent on a
  missing program leaves nothing and starts on `programs_updated`; New agent
  with `program` absent uses the default; the version check reads `2.1.332
  (Claude Code)`, `codex-cli 0.151.0`, nothing (`unknown_version`: a
  message is accepted and the turn runs, the warning is in the status and
  logged once), and an older version (`too_old`, refused);
  `AGY_CLI_DISABLE_AUTO_UPDATE` is set for agy only, its version check
  included; agy's check runs
  `/usage` with `--gemini_dir`, and `FAKE_AGY_REFUSE_GEMINI_DIR` makes agy
  `unsupported` with its sentence and starts no agy run. The states: each
  row of the table from its plugin's and command's state (a `refused`
  hold is `signed_out` and refuses with 409 `program_held`). Turned off:
  disabling the `claude-code` plugin is accepted, also when the other two
  are already disabled; a message to a Claude Code agent is 409 with the
  message's sentence and is not kept; a queued Claude Code intent gets the
  start's sentence, nothing is made, and it starts once the plugin is
  enabled again (on `programs_updated`); New agent with Claude Code, or with
  it as the default, is 409 with its sentence; the agents keep `program`
  `claude_code` throughout; a turn running when it is disabled ends as it
  would have. The plugin's
  `needs_setup` and the program's `missing` come from one check (one
  `--version` run, counted by the stand-in's `ARGS_FILE`). The flags:
  `--claude-bin`, `--agy-bin`, `--codex-bin` with a path run that file with
  no lookup; with a bare name, it is looked up; with none, a stand-in named
  `claude` in a folder of the test's finder is found; Install with a flag is
  409 `command_overridden`. git: `--git-bin` pointed at a stand-in that
  prints `git version 2.47.1` is `ok` with that version, at a missing path
  `missing` with its sentence, and nothing is refused for it.
- **Agent providers** (in `crates/plugin-protocol` and the plugin manager,
  with manifests written in the tests): each rule of `[provides.agent]` and
  its binding refuses a manifest with its `rule()` sentence; `provides` is
  `["agent"]` for the three built-in ones, `["context"]` for GitHub's,
  `["secrets"]` for the Fake Vault, `[]` for feedback, and a plugin with
  resources and `[provides.secrets]` has both, in order; an unknown adapter,
  an unknown `plan_windows`, a second plugin binding one adapter and a
  sign-in variable already another's each load, are reported in
  `not_honoured` with their sentences, and provide no program; an installed
  plugin that declares `[provides.agent]` does not load, and the log has the
  sentence; the three embedded manifests parse, their ids are refused to a
  plugin folder, and `AgentProgram::name` equals each plugin's `name`;
  Claude Code's `sign_in_variables` equal A1 plan 3's 19, in order; no name
  is in two manifests' rules.
- **Installing, and mise** (in `crates/plugin-host`, as its install tests
  are: a fake mise in a folder the finder is given; no real mise, no
  download beyond loopback, nothing installed outside the test's folders;
  the test's `HOME` a temporary folder): with mise found, Install runs the
  built `mise use --global <spec>` and nothing is downloaded (the stand-in
  sees no request); with none, the installer, given a loopback stand-in as
  its base and a release table of the test's (a fake-mise script's bytes and
  their SHA-256), downloads `<base>/v<version>/<file>`, writes
  `~/.local/bin/mise` mode 0755, proves it with `--version`, and then runs
  `use --global <spec>` with it; **the checksum rule against a wrong file**:
  the stand-in serves other bytes, the answer is `mise_install_failed` with
  the checksum's sentence, nothing is at `~/.local/bin/mise` and no `.part`
  file is left, and nothing was run; an HTTP 404, a dropped connection, a
  body over the limit and a download past its time (a paused clock) each
  answer their sentence; a read-only `~/.local/bin`, and a file already
  there that the lookup refuses (mode 0777), answer the write's sentences
  and leave the file as it was; a served mise whose `--version` prints
  another version is removed; a target with no release in the table
  answers `mise_missing` with its sentence and downloads nothing; the
  folder the installer writes to is the given home's `.local/bin` whoever
  the user is (no root case of its own); two installs at
  once: the second is `install_in_progress`; a daemon's start and every
  check with no mise make no request to the stand-in and write nothing;
  every message holds nothing the stand-in or the fake mise printed.
  **Node.js**: for an `npm:` spec with no `node` found (or one printing
  `v16.20.0`), the fake mise is run with `use --global node@lts`, then with
  the spec; with a stand-in `node` printing `v22.11.0`, only with the spec;
  a fake mise that fails `node@lts` answers its `install_failed` sentence
  and is never run with the spec; for a spec without `npm:` (`gh`), no
  `node` is looked for. **Named before and after**: the `GET` of the
  install route answers `will_install` with mise, Node.js and the program,
  or fewer, as the folders hold them, and runs nothing but `node
  --version`; the `POST`'s `installed` names what it installed, in order.
- **The environment**: an agent of each program gets its own program's
  assigned variables and none of another's; `[agent_env]` naming both
  `CLAUDE_CODE_OAUTH_TOKEN` and `CODEX_API_KEY` gives each to its program
  only; `GH_TOKEN` reaches all three; the three rules, read from the
  manifests, share no name; agy's `fixed_env` is set over `[agent_env]`.
- **Limits**: a migrated database's plan readings are Claude Code's; a
  `rejected` Claude Code reading holds a queued Claude Code intent and not a
  Codex one; budgets add up all three programs. agy's `/usage` lines become
  four readings of agy (`gemini_models.five_hour`, 0.01 used, its reset; the
  epoch read as no reset); a line that does not read is skipped and a run
  that fails records nothing; two checks within a minute make one run, and a
  turn's end makes one when the last is older; with the plan hold On and
  `gemini_models.five_hour` at 0%, a queued agy intent waits until that
  reset while the runtime's agy model is `gemini-3.8-flash-medium` (or
  none is set: the manifest's `default_model`), and starts once it is a `claude-` slug or
  a slug of no known group, and a Claude Code intent starts meanwhile.
- **The program hold** (a paused clock; fixtures made from the recordings,
  and A2's hand-made `claude_stream_auth_failed.jsonl`): five queued Codex
  intents, a queue limit of one, every limit off: two runs that fail before
  they begin hold Codex, the other three stay Queued with no start error and
  nothing made, a queued Claude Code intent starts meanwhile, a message to a
  Codex agent is 409 `program_held` and is not kept; after 15 minutes one
  intent starts (probing), fails the same way, and Codex is held for 30; after
  a completed probe the back-off is 15 again; a run that printed text and
  then failed holds nothing and sets the count to 0; a run that timed out or
  lost its folder is not counted; one `refused` reading holds at once and
  only Try again (or A2's check) ends it; a `rejected` Claude Code reading in
  a failed run holds until its believed reset time; agy's refused key holds
  agy at once (`refused`), its `interrupted` run counts nothing, and a run
  ended by the first step's time limit counts as one that failed before it
  began; the hold and its back-off come back after a restart of a real
  daemon; the daemon does not exit as idle while an intent waits for a timed
  hold.
- **The app**: headless GPUI tests and view models for every text above; the
  web page's header.

### Real runs needed (agy's made on 2026-11-29; Codex's not made)

Each in a scratch folder made for it (`git init` in an empty folder), with
the program's smallest model and low effort, recorded with stdout to a file
and stderr to another. agy's were made by the coordinator on 2026-11-29 with
agy 1.5.18 on `gemini-3.8-flash-low`, each with a configuration folder of
their own (`--gemini_dir`) and a `--log-file` (neither is committed).
Codex's are not made: the owner has no Codex subscription yet (decision 65).
Spend is an estimate, not a quote: each run is one short turn; each program
sends a large system prompt (tens of thousands of input tokens, mostly cache
reads after the first).

| # | Program | Run | Made, and what it showed |
| --- | --- | --- | --- |
| C1 | Codex | the turn command line above, prompt `Reply with the single word: hello.` | not made: the owner has no Codex subscription yet (decision 65). To show: `thread.started`, items, `turn.completed` usage |
| C2 | Codex | `resume <C1's id>`, prompt `Reply with the single word: again.` | not made: the owner has no Codex subscription yet (decision 65). To show: the flag order around `resume`; per-turn or running usage; the same id |
| C3 | Codex | prompt `Run ls here, then create a file note.txt containing hi, then say done.` | not made: the owner has no Codex subscription yet (decision 65). To show: `command_execution`, `file_change` items |
| C4 | Codex | the polish command line with pass 1's schema, prompt `Return the title probe, kind task, current behavior none, and no questions.` | not made: the owner has no Codex subscription yet (decision 65). To show: `--output-schema` with the real schema; the answer's text |
| C5 | Codex | C1 with `CODEX_HOME` an empty folder; and `codex login status` there and in the signed-in folder; and `codex --version` | not made: the owner has no Codex subscription yet (decision 65). To show: a refusal's lines (spends nothing); status exits |
| C6 | Codex | prompt `Run sleep 60, then say done.`; TERM to its group after 5 s; then C2's resume on that id | not made: the owner has no Codex subscription yet (decision 65). To show: what a stopped turn prints; resume after a stop |
| R1 | Claude Code | a turn and a polish pass (pass 1's command line) on an account whose sign-in is refused, prompt `Reply with the single word: hello.` | made on 2026-12-05 by the coordinator with the owner's leave (Claude Code 2.1.337, nothing spent). A refused key or sign-in token ends with the assistant line's `error` `authentication_failed` and the result's `api_error_status` 401. A program with no sign-in answers `api_error` `no_credential` with `api_error_status` `null`; both end as a failed run (`is_error` true). Not recorded: a real subscription sign-in the server refuses (expired or revoked). The fixture `claude_stream_auth_failed.jsonl` (and three more beside it) is made from these lines, with paths and ids replaced, and holds the first shape |
| A1 | agy | the turn command line above, prompt `Reply with exactly the word: hello.` | `init`; `user_input`; `agent_response` with `hello` on `ACTIVE` and a line break on `DONE`, which has the usage; `result` `SUCCESS`; exit 0 in 5 s |
| A1-print | agy | A1 with `-p "<prompt>"` and no stdin line | the same stream and answer (the form is not used) |
| A2 | agy | the same with `--conversation <A1's id>`, prompt `Reply with exactly the word: again.` | the same id in `init`; a `system_message` step; `num_turns` 2; `result.usage` the conversation's running total |
| A3 | agy | prompt `Run ls here, then create a file note.txt containing hi, then say done.` | an `agent_response` with no text, then `tool` steps `run_command` (`CommandLine`) and `write_file` (`Path`), each `ACTIVE` then `DONE`; `done.` |
| A4 | agy | the polish command line with pass 1's schema and the deny list, prompt `Return the title probe, kind task, current behavior none, and no questions.` | `init.permission_mode` `request-review`; the answer on the last `agent_response`'s `DONE`; a `finish` step; `result.structured_output` |
| A4b | agy | A4, asked first to write a file and run a command | both tools refused at once (`state` `ERROR`, the deny rule named), then the structured answer, `SUCCESS`; nothing written |
| A5 | agy | `agy --version`; `agy --gemini_dir <folder> -p /usage` | `1.5.18`; four lines of plan windows, no model turn, exit 0 in 2 s |
| A6 | agy | A1 with `"modelProvider":"gemini"` in `--settings` and `GEMINI_API_KEY=not-a-key` | an `error_message` step; `result` `ERROR`, `finished_reason` `error`, `error` holding `API key not valid`; usage zero; exit 3 |
| A7 | agy | prompt `Run sleep 60, then say done.`; TERM to its group during the tool step | the model set a timer (`schedule`) and ran no command; on TERM a `result` at once, `ERROR`, `finished_reason` `interrupted`; exit 1; no child left |
| A7b | agy | A2's resume on A7's id | the conversation resumes and answers; `step_index` goes on counting |

agy's eight runs that used a model each sent about 9,500 input tokens (agy's
own system prompt), then cache reads; `/usage` afterwards read 99% of both
Gemini windows left. A5 and A6 spent no model turn. Codex's C1 to C4 and C6
would each spend one small turn: on a subscription a small share of its
5-hour window; on an API key, cents; C5 none. No run signs in, out, or
changes a stored login (C5 uses an empty folder of its own; A6 an invented
key).

**Removed from a recording before it is committed**, by hand, then read
again (agy's by plan 5's first task [decided]): session, conversation and
thread ids (replaced by made-up UUIDs, the same one throughout a file, and a
resume's the same as its first run's); every absolute path (agy's
`init.cwd`, a tool's `Path`, a denied tool's error message, Codex's
`command` strings, `tool_info.output`, `log_uri`, `workspace_uris`) as
`/work`; anything of the machine in a tool's output (`tool_info.output`,
Codex's command output): its times, as one fixed made-up time in UTC, its
user and group names, and its paths [decided]; the folder listing of `ls`
beyond `note.txt`; any account name, email, organization or plan name; any
token or key, and the invented key of A6; host names; every line of a log
(agy's `--log-file` logs name the account; none is committed). Kept: event
kinds, field names, usage numbers, model names, `status` and error texts
that hold none of the above.

## Compatibility

- **`PROTOCOL`: raised by one**, set by the coordinator after the rebase
  (decision 11): new routes and an event the app relies on, a field New agent
  sends that an older daemon would ignore (making a Claude Code agent where
  Codex was asked for), and a hold that names its program. An older app and a
  newer daemon, or the reverse, meet the version banner. The plugin status's
  `provides` is a member an older client ignores.
- **Migrations** as above. A daemon built before them refuses the newer
  database, as after `0006` and `0007`; copy the database first if going back
  matters.
- **What an older peer sees** is only the banner; within one protocol nothing
  is older. Every record written before reads as Claude Code.
- **The daemon's flags**: `--claude-bin` stays, now the override of the
  `claude-code` plugin's command's path; `--agy-bin` and `--codex-bin` are
  new. Without them the programs are looked up, so a start script that
  passes none is unchanged, and every test that passes `--claude-bin` runs
  as before.
- **How Claude Code is found changes** [decided: the coordinator, on this
  design's question 1], exactly this, and the harness's command line,
  output and events do not:
  - **Found in more places.** Today `claude` is the first `claude` on the
    daemon's `PATH`, whatever it is. With no flag it is now the first that
    passes the trust rule in `PATH`, then mise's shims folder,
    `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`. So a daemon
    whose `PATH` lacks `claude` (one the app started without the login
    shell's `PATH`) now finds one in those folders where today it finds
    none.
  - **What the trust rule can refuse**, where today the file would run: a
    folder of `PATH` that others can write, or that its group can write
    and neither root nor the daemon's user owns (skipped, and the next
    folder searched); a `claude`, after its links are followed, that is not
    a regular file, not executable, owned by a user other than root or the
    daemon's, or writable by its group or by others. Such a `claude` is
    passed over for a later one, or, with none, the program is `missing`
    with its sentence.
  - **Nothing that runs today stops running** where Claude Code's own
    installers put it: plan 3's tests for each of those places ("Where a
    program must be") hold the rule to that, widening it where they must.
    What the rule refuses is then only a file placed otherwise with the
    modes above, which the guide names, and `--claude-bin` still runs any
    file as given, so such a daemon can be started as before.
- **A version line that cannot be read** still runs, as before, now as the
  state `unknown_version` with its warning; the plugin host gains
  `CommandState::UnknownVersion` for it.
- **Plugin contract**: unchanged (1): `[provides.agent]`, its binding and
  the categories are declarations the host reads. A daemon built before
  them refuses a manifest that has `[provides.agent]` (its `Provides` is
  strict); only a built-in plugin folder could carry one, and those ship with
  their daemon.
- **The plugin listing** gains three built-in plugins, `claude-code`, `agy`
  and `codex`, each `provides: ["agent"]`, and their ids are reserved: a
  client or test that expects `GET /v1/plugins` to hold GitHub and feedback
  only sees them, and a plugin folder of one of those ids is skipped ("a
  built-in plugin has this id").
- **The install route** answers two new codes, `mise_install_failed` and
  `command_overridden`; `mise_missing` now only for a kind of machine with no
  mise in the table; where it answered `mise_missing` before, it now
  downloads and installs mise; for an `npm:` spec it installs Node.js first
  when none new enough is found; its `POST` answers `{"plugin", "installed"}`
  where it answered the plugin's status; and a `GET` of it (new) says what a
  `POST` would install.
- **Error codes**: new `program_unavailable`, `program_held`,
  `unknown_program`, `invalid_model`, `mise_install_failed`,
  `command_overridden`; `invalid_state` reused with its meaning. Look again
  after the rebase.
- **The hold at the upgrade**: no program is held; a hold begins only from a
  run after it. Every limit off still consults nothing of the limits
  (decision 21): the program hold is the program status's, not a limit.
- **The guides**: `docs/limits.md` (per-program plan windows; agy's read
  from its `/usage` run, Codex reporting none), `docs/plugins.md` (the change
  set under "What this changes in the plugin part"), a new
  `docs/agent-programs.md`
  (choosing a program, each program's command lines, sign-ins, the agy FAQ
  sentence, versions, `--claude-bin`, `--agy-bin` and `--codex-bin`; each
  program as an agent provider and its manifest; Install with mise, mise
  installed in `~/.local/bin` when it is missing, each program installed
  by mise's own name for it, a native program that needs no Node.js;
  git reported; agy's own folder and
  that agents run by agy have none of the owner's MCP servers, plugins or
  hooks; agy's logs, and leaving `logs/agy/` out of a copy of the home that
  leaves the machine).

## Suggested split into plans

Seven, one implementer in the worktree at a time, each a size one reviewer
can hold [decided: the coordinator's brief; the cut is my call]:

1. **Agent providers, a category of plugin** (the plugin part only:
   `crates/plugin-protocol`, `crates/plugin-host`, the plugin manager,
   `docs/plugins.md`). Defines `[provides.agent]` and
   `[provides.agent.command]`, their rules, errors and `not_honoured`
   sentences; the categories and the status's `provides`; the refusal at
   load of an installed plugin that declares the role; the three built-in
   plugins `claude-code`, `agy` and `codex`, embedded with their manifests
   (`[[commands]]` with their `install` hints and minimums, the sign-in
   rules, the default model, the plan windows, the adapters' names);
   `CommandFinder`'s overrides and a version check given the binding's
   `fixed_env`; `CommandState::UnknownVersion` in place of `Missing {
   UnreadableVersion }`, read as `needs_setup` for every plugin that is not
   an agent provider (nothing built changes) and as `ready` for one;
   `--agy-bin` and `--codex-bin` beside `--claude-bin`, which
   become the overrides, and the install route's `command_overridden`. No
   agent runs through it yet: the harness still
   runs `--claude-bin` as today, and every test that passes it runs
   unchanged. The guide's change set items 1 to 7 below.
   (`installable` and the programs' states come in plan 3, which reads
   them.)
2. **mise when it is missing** (the plugin host's install, the install
   route, the guide's change set items 8 to 11). `crates/plugin-host/src/mise.rs`
   (`MISE_VERSION`, `MISE_RELEASES`, `MISE_DOWNLOAD_BASE`, copied by the
   plan's writer from mise's published release page, whose address the plan
   gives for its reviewer), the download, the checksum, the write to the
   daemon's user's `~/.local/bin/mise` (root's own home for root), the
   proof, `mise_install_failed` and its sentences, `mise_missing`'s one
   case, the installer given to the plugin manager as its finder is;
   Node.js first for an `npm:` spec; the route's `GET` (what a `POST` would
   install) and the `POST`'s `{"plugin", "installed"}`; the tests with a
   fake mise and a loopback stand-in. It installs only what the route already
   installs (`gh`, `agent-browser`, and the programs once plan 1 has merged).
   Plans 1 and 2 touch different code and may go in either order.
3. **The seam: the program as a thing an agent has** (old plan 1's first
   half). `AgentProgram`, `Effort`, `AgentDefaults`' members,
   `Agent.program`, `Intent.program`; plan 3's migration; the shared runner
   out of `claude.rs`; `Programs`; **Claude Code's harness moves behind the
   seam here, with no change of its command line, its parser or its events**,
   running the file its program status found; **a requirement of this plan:
   a test, with fakes, for each place Claude Code's own installers put
   `claude` (its native installer's `~/.local/bin`, an npm global bin folder
   on `PATH`, Homebrew's), each found and run; where the trust rule would
   refuse one, the rule gains that case in the same task, so nothing that
   runs today stops running** ("Where a program must be"); the states with
   `unknown_version` (it runs, with its warning) and `turned_off` (its
   sentences); the sign-in rules read from
   the manifests (`SignInRule`'s owned lists, `SignInRules`) in `child_env`,
   with `fixed_env`; the program status derived from the plugin's (states,
   `GET /v1/programs`, `POST /v1/programs/check`, the event, the refusals,
   the start errors, `installable`), and git in it; the polish passes under
   the default program, their sentences and the prompt's opening; model and
   effort through to Claude Code; `PROTOCOL`; the client's calls; the
   guide's first part. Claude Code alone is behind it; agy and Codex are
   `unsupported`.
4. **The program hold and the plans per program** (old plan 1's second
   half). The program hold (its readings for Claude Code, the "cannot
   tell" count, the back-off, probing, Try again, `program_holds`, the
   `signed_out` state from a `refused` hold); the per-program plan readings
   and plan hold; `run_usage.program`; plan 4's migration; `docs/limits.md`.
5. **agy** (its recordings were made on 2026-11-29): its adapter, parser and
   structured run, `fake-agy`, a first task that makes the fixtures from
   the recordings (A1 to A7, A1-print, A4b, A7b) by hand, cleaned as "Real
   runs needed" says; agy's own folder and `--log-file`; the first step's
   time limit; the plan run (the check's proof of `--gemini_dir`, the plan
   readings and agy's plan hold, the answer A2's check reads); its part of
   the guide, with its install with mise.
6. **The app**: Agent defaults' rows with Install (its question, from the
   route's `GET`, naming all it will install, and its answer's
   `installed`) and git's line, New
   agent's menu, rows, tooltips, the chat page's header, the intent editor's
   menu, the Now block, the status lines and Check again, the hold's lines
   and Try again, agy's shared sign-in sentence; the remote check's keys
   and its sentences (after B1's plans 2 and 3 merge).
7. **Codex**, parked: the owner has no Codex subscription yet (decision
   65), so its recordings (C1 to C6) are not made. Then: its adapter,
   parser and structured run, `fake-codex`, the fixtures, its tests, its part
   of the guide.

Order: 1 and 2 first (either first), then 3, then 4; then 5 and 6 in either
order (6 shows agy `unsupported` until 5 merges); 7 when its recordings
exist.

**Earlier plans that must change first.** The agent's environment plan
(A1's third, built next) must not hard-code Claude Code's list inside the
builder of an agent's process: see its changes below. A2's plans are written
after plan 3 here, against `AgentProgram`. **`[sign_in]`**: the sign-in
part's first plan adds it to the three manifests of plan 1 (its parser and
its tables); the agent programs plans leave the manifests without it
[decided: the coordinator, on question 5], and the sign-in part's list of
what it needs says the same ("Changes other documents need"). B1's check script gains its
keys in plan 6, after B1 merges.

## What this changes in the plugin part (built)

[decided: ruling 12] Every sentence of `docs/plugins.md` on `main` and every
behaviour of the install route that becomes false or incomplete, as a
change set for the plan that builds it (the plan's number in brackets).

**`docs/plugins.md`:**

1. [1] The opening, "A plugin lets SmithAgents show records from another
   service, such as the repositories, issues and pull requests of GitHub.",
   is incomplete: a plugin also provides agent programs, or secrets. It
   gains the categories (context, agent, secrets, and runtime as planned),
   how each is read from a manifest, and the status's `provides`; "Words"
   gains **agent provider** and **adapter**.
2. [1] "The manifest": its example and its table of names have no
   `[provides.agent]`; they gain the table, its binding and their rules.
   "What refuses a manifest, and what is only reported": "Loaded, and
   reported" gains an adapter this build does not have, a `plan_windows`
   word it does not know, an adapter or a sign-in variable another plugin
   already provides.
3. [1] "Commands", **Lookup**: "A command is found by its bare name in a
   fixed list of absolute directories" is no longer the whole rule: an agent
   provider's command whose path a flag gives (`--claude-bin`, `--agy-bin`,
   `--codex-bin`) is that file, with no lookup.
4. [1] "Commands", **Version**: "the daemon runs `<command> --version`" with
   no variables of its own becomes: with the agent binding's `fixed_env`
   for an agent provider's command.
5. [1] "Commands", **Installed plugins**: "`[[commands]]` and
   `from_command` are honoured for built-in plugins only. An installed
   plugin that declares a command shows `needs_setup`" gains: an installed
   plugin that declares `[provides.agent]` does not load at all, with its
   sentence. "Host modes and discovery", **Discovery's trust rules**, gains
   the same line beside "an installed plugin may not be `dylib`".
6. [1] "Where plugins live": "Embedded: compiled into the daemon (today only
   `feedback`)" becomes false: `feedback`, `claude-code`, `agy`, `codex`.
   "no directory … may use the id of a plugin compiled into the daemon
   (`feedback`)" names the four.
7. [1] "The API": "A plugin's status carries `id`, `name`, `version`,
   `host`, `builtin`, …" gains `provides`; "The status inside
   `plugin_updated` leaves out … `tools`, `views` and `not_honoured`" gains
   `provides`. "Not built yet": "Approval of a third-party plugin's
   command-line programs: an installed plugin that declares `[[commands]]`
   stays in `needs_setup`" gains "and one that declares `[provides.agent]`
   does not load"; the list gains runtime providers (Coder, RunPod, Thunder
   Compute) and an agent provider fulfilled by a plugin's own code.
8. [2] "Commands", **Installing**: "mise is never installed by the daemon;
   if it is missing the answer is `mise_missing` with the page to install it
   from." is false. It becomes: when mise is missing, the same install
   installs mise first (the fixed version, the file for the daemon's kind
   of machine, its SHA-256, the daemon's user's `~/.local/bin/mise`, never
   with more rights than that user has, never a script), then Node.js for
   an `npm:` spec when none new enough is found, and `mise_missing` is only
   for a kind of machine with no mise in the table. "One install runs at a
   time, for at most 10 minutes" gains the download's 5 minutes before
   mise's 10, and Node.js's own 10. A new paragraph says what an install
   will install, named by the route's `GET` and by the `POST`'s
   `installed`.
9. [2] "The API", the route table: "`POST
   /v1/plugins/{id}/commands/{name}/install` | Installs a built-in plugin's
   command with mise (see above)." gains "and mise first, and Node.js for
   an `npm:` spec, when they are missing; its answer is `{"plugin",
   "installed"}`", and the table gains `GET
   /v1/plugins/{id}/commands/{name}/install`, what a `POST` would install.
10. [2] "The API", the error codes: "`install_in_progress` (409),
    `mise_missing` (409); `install_failed` (502, mise failed or timed out)"
    gains `mise_install_failed` (502, mise could not be downloaded, did not
    match its SHA-256, could not be written or does not run), Node.js's
    `install_failed` sentence, and `mise_missing`'s one case. (Plan 1 adds `command_overridden`, 409, a
    flag gives the command's path, to the same list.)
11. [2] The GitHub and feedback sections' "installs it with mise" stay
    true, and now hold where mise is missing too; nothing else changes
    there.
12. [3] "Secrets": "The daemon's own environment reaches agents and `git`,
    except every `SMITHAGENTS_SECRET_*` variable" (as A1 plan 3 leaves it)
    gains: a program's sign-in variables named in `[agent_env]` reach that
    program's agents only.
13. [6] "Not built yet": "The app's screens for a plugin's settings and
    sign-in. Today … a built-in plugin's commands are installed, through the
    API (or `curl`)" stays true but for the agent programs, which Settings,
    Agent defaults installs.

**The install route's behaviours** (`crates/plugin-host/src/commands.rs`,
`crates/server/src/api.rs`, the plugin manager):

- [2] `CommandFinder::install`: "no mise found" is no longer
  `InstallError::MiseMissing { install_url }`; it calls the mise installer,
  which the plugin manager is given as it is given its `CommandFinder` (the
  daemon builds the default one; every test builds its own, so no test can
  reach the default base). `MISE_INSTALL_URL`'s doc, "The daemon never
  installs mise itself.", is false.
- [2] `InstallError` gains a variant for mise's own install (its step and
  reason, never what was printed), answered `mise_install_failed`;
  `MiseMissing` now means no file for this kind of machine, and
  `install_error`'s `mise_missing` message says so.
- [2] `CommandFinder::install`, for an `npm:` spec, makes sure of Node.js
  first (`mise use --global node@lts` when no `node` of 18 or newer is
  found), and returns what it installed; a new `CommandFinder::install_plan`
  answers the route's `GET` with lookups and `node --version` only. The
  route's `POST` answer becomes `{"plugin", "installed"}` (the client's
  `install_plugin_command` returns it). The feedback plugin's
  `npm:agent-browser` gains Node.js the same way.
- [1] `CommandState` gains `UnknownVersion { path }` in place of
  `Missing { reason: UnreadableVersion }` (which goes); the plugin manager
  reads it as `needs_setup` for every plugin that is not an agent provider,
  so nothing built changes, and as `ready` for an agent provider.
- [2] Tests that are false as written: `crates/plugin-host/tests/commands.rs`
  `without_mise_the_error_names_its_install_page` (no mise is no longer an
  error: it becomes a download from the test's loopback stand-in, and the
  `mise_missing` case moves to an empty release table);
  `crates/server/tests/plugin_api.rs` `install_refusals_say_why` and
  `crates/server/tests/plugin_manager.rs`'s `MiseMissing` case (their
  managers get an installer with an empty release table, so they still
  answer `mise_missing`, now with its reason, and nothing is downloaded).
- [1] `CommandFinder::find` answers an override before its folders;
  `CommandFinder::check` takes the caller's variables (`fixed_env`).
- [1] An install of a command that a flag overrides is refused
  (`command_overridden`) before mise is looked for.
- Unchanged: one install at a time (`install_in_progress`), `no_installer`
  for a command with no `install.mise`, `not_allowed` for an
  installed plugin's command, `install_failed` for `mise use`, its 10
  minutes, its output never read.

## Changes other documents need

### The agent's environment plan (`docs/superpowers/plans/2026-11-29-the-agents-environment.md`)

Given to its builder as a change set of exact texts, kept with the roadmap
files (`e1-patch-agents-environment-plan.md`). In short: the 19 become Claude
Code's rule as data (`SignInRule`, `CLAUDE_CODE_SIGN_IN`), `assigns_sign_in`,
`agent_process_env` and `set_agent_env` take the rule, the Claude Code
harness passes it, and "the agent CLI" becomes "Claude Code" where the plan
means it. Nothing the plan proves changes; E1's plan 3 reads the rules from
the agent providers' manifests (Claude Code's 19 move into its manifest, and
`SignInRule` gains owned lists), adds the other two rules and the rule that
another program's sign-in variable never reaches an agent.

### The sign-in design (`docs/superpowers/specs/2026-11-29-sign-in-service-design.md` on `feat/sign-in-service`)

Edited in place for three programs (its own commit there): one
`agents:<program>` row per program in use; own folders for Claude Code and
Codex, none for agy; each program's token variable; a check per program; its
hold made the program hold above, with A2's reasons added; its routes, stored
record, texts, sentences and stand-ins per program; every fact that waits for
a real run marked [unconfirmed]. Amended again after agy's recordings: agy's
check is its `/usage` run, and its refusal readings are as recorded.

Needed now, for agent providers and runtimes (not made here; the
coordinator's to hand on):

- **Each agents row is its agent provider's.** `agents:<program>` gains
  `plugin_id` (`claude-code`, `agy`, `codex`) where it has `null`; the
  `plugin` kind ("an enabled plugin that is not a provider declares
  `[sign_in]`") leaves out agent providers, whose `[sign_in]` is their
  agents row, so no program has two rows. A disabled agent provider's
  program has no row, as a disabled plugin has none.
- **`[sign_in]` in the three manifests**, added by A2's first plan with its
  parser: Claude Code's `[sign_in.command]` `command = "claude"`,
  `sign_in = ["auth", "login"]`, `sign_out = ["auth", "logout"]`,
  `check = ["auth", "status", "--json"]`, `signed_out_exit = [1]`; Codex's
  `command = "codex"`, `sign_in = ["login"]`, `sign_out = ["logout"]`,
  `check = ["login", "status"]`; agy's `command = "agy"` with no `sign_in`
  or `sign_out` (it has none) and a `help`, its check its plan run. Its
  rules then need: `secrets = []` with no `check` allowed for an agent
  provider whose plan run is its check; empty `sign_in` with a `help`. Its
  "What this part needs from plans not built yet" says so: its first plan
  adds `[sign_in]` (the parser and these tables) to the manifests the agent
  programs part's plan 1 made, which that part leaves without it [decided:
  the coordinator].
- **An agent provider's check is run by its adapter**, not as
  `PluginManager::run_command` runs a plugin's: with the program's
  environment from the assignment, the adapter's flags (Codex's `-c
  cli_auth_credentials_store="file"` with an own folder; agy's
  `--gemini_dir` and `--log-file`), the file the program status found, and
  the adapter reading more than the exit status where its design says
  (Claude Code's JSON fields, agy's lines). "Only its exit status is used"
  stays the rule for plugins and providers.
- **Its references to flags and constants**: "the daemon's `--claude-bin`"
  and `--codex-bin` become "the file the program status found (a flag's,
  when one is given)"; `&CLAUDE_CODE_SIGN_IN`, `&CODEX_SIGN_IN`,
  `&AGY_SIGN_IN` become the rules read from the manifests (`SignInRules`).
- **The program's state shows the sign-in**: E1's `signed_out` state is
  derived from the agents row (`refused`, `signed_out`, `other_sign_in`,
  each already a hold of A2's), so the program blocks and A2's rows say the
  same thing; nothing else in A2's holds changes.
- **Runtime, not Workspace**: "Assignment: which account one agent program
  uses for a Workspace's agents", "the Workspace's own sign-in folder",
  the interval "in Workspace scope", and the agy sentences ("To give this
  Workspace a sign-in of its own") put a daemon's sign-in on a Workspace;
  they become the runtime's (this design's agy sentences show the words).
- **Signing in is never done by SmithAgents** stays as it is written there
  (ruling 9 agrees); an Install never signs in.

### The install-over-SSH plan (`docs/superpowers/plans/2026-11-28-install-over-ssh.md` on `feat/remote-runtimes`)

Its machine check should show git, mise and the programs (not made here):

- **The check script** gains, beside its `claude=` and `claude_version=`:
  `git=`, `git_version=`, `mise=`, `mise_version=`, `agy=`,
  `agy_version=` (run with `AGY_CLI_DISABLE_AUTO_UPDATE=true`), `codex=`,
  `codex_version=`; each a `command -v` path under the login shell's `PATH`
  or empty, and the first line of `--version`, each with its own time
  limit of 5 seconds, read as one cleaned line of at most 200 characters.
- **"Check the machine" says**: `<OS> <arch> · git <v> · mise <v> ·
  Claude Code <v> · agy <v> · Codex <v>`, the found ones only (`Linux
  x86_64 · git 2.43.0 · Claude Code 2.1.332`).
- **Its warning "Claude Code not found"** (`Claude Code is not installed on
  <name>, so agents cannot run there yet. Install it on that machine and
  sign in there. SmithAgents never signs in for you.`) becomes one for
  "none of the three found": `No agent program is installed on <name>, so
  agents cannot run there yet. Once the daemon runs, install Claude Code,
  agy or Codex from Settings, Agent defaults (with mise), or install one by
  hand there, and sign in there. SmithAgents never signs in for you.`; with one
  or two found, E1's `Not found on <name>: …` sentence. A missing git gets
  `git is not installed on <name>, so agents there can work only in plain
  folders until it is installed.`; a missing mise gets nothing.
- **Its first-install note** ("SmithAgents does not check that Claude Code
  is signed in. To sign in: ssh <destination>, then run claude.") stays
  until A2 builds the checks.
- **Its tests**: the fake remote's `remote-bin` gains stand-in `git` and
  `mise` scripts that print a version for `--version`, so no test runs a
  real one (its rule already forbids a real `mise`).

## Risks

- **agy on a personal Google account**: the official FAQ says running agy
  inside another application is not supported on consumer plans, and
  breaking Google's terms "can result in suspension or termination of your
  account". The design says so in the app; the owner decides.
- **agy's login cannot be kept apart per daemon** on one OS user, and needs a
  desktop keyring: a remote Linux daemon started over SSH may not reach it.
  The API key way works everywhere.
- **Output that no one promises**: neither agy's stream nor Codex's JSONL has
  a versioned schema (Codex's changed shape in 2025, its own pull request
  says). Each parser is proven against one recording; the programs update
  themselves. A change fails turns with a parser's sentence, not silently,
  and needs a new recording.
- **Codex's usage may be a running total** on a resumed thread (C2 settles
  it; the design says what plan 7 does then).
- **No plan windows for Codex, and agy's only between runs**: the program
  hold stops a queue after the first refused run or the second that fails
  before it begins, but with no queue limit every intent queued at that
  moment may already have started together, and each probe spends one
  intent. agy's windows are read at most once a minute, so agy turns started
  together can reach a window's end before a reading shows it. Until a
  recording shows their limit lines (and Codex's refusal line), a limit
  reached needs two runs, not one.
- **agy's own folder flag is not in its help** (`--gemini_dir`): an agy that
  refuses it is `unsupported` at the check; one that ignored it without a
  word would run in the owner's own folder, and the check would not see it.
- **Agents run by agy have none of the owner's MCP servers, plugins or
  hooks**, and a Workspace cannot give them any until a later part.
- **agy's first step can wait for ever** on an MCP server that never
  connects (a repository's own, now that the owner's are not loaded): the
  first step's time limit ends it after 2 minutes, holding one place of the
  queue that long.
- **agy's append rides in the first message** and may be summarised away by
  a compaction inside agy.
- **Unattended in three ways**: each program's flag bypasses everything; each
  program loads MCP servers and settings its own way. The blast radius stays
  the runtime's machine [decided], now through three programs.
- **Codex's text arrives whole**: its agents read "quiet" while working.
- **Shared files** (the harness, the store, the limits, the defaults, the
  plugin manager) touched by plans 1, 3 and 4 beside A1's third plan and
  A2; the old first plan is cut in three to keep each reviewable.
- **The programs are installed by mise's own registry names** (`claude`,
  `codex`, `agy`), not by what their own pages name (an npm package for
  Claude Code and Codex, no mise package for agy): measured on Linux
  (aarch64) only, on 2026-11-30. On a machine where mise has no build of a
  program, its Install answers with mise's own failure (`install_failed`).
- **A program found through mise's shims runs the version a repository's
  own mise configuration names**, when it names one: the check runs from
  `/` and may read another version than a turn runs in that repository.
- **The pinned mise ages**: it is replaced only by a reviewed change of the
  constants. The checksum keeps a changed file out, not an outage of
  GitHub's releases or a network that blocks them (the install then fails
  with the download's sentence).
- **How Claude Code is found changes** (the plugin host's lookup and its
  trust rule): a `claude` that its group can write, found today, is
  `missing` after plan 3.
- **Three more plugins** in every plugin listing, which a client or test
  that counts plugins sees.

## Left to the builder

- The shape of a per-run parser (a trait or an enum) and where Claude Code's
  stateless parser sits in it.
- How the program status is shared between the routes, the agent service,
  the intent service and the scheduler, without a loop.
- The layout of the Program menu, the Agent programs group, the New agent
  menu and the intent editor's menu, in the app's voice for sentences not
  quoted here.
- How the per-program plan hold is split in `StartGate` (a set of held
  programs beside the held repositories).
- The test names, with the cases under "How it is tested".
- Where the table of agent providers (program to plugin, rule and binding)
  is kept, and how the program status reads the plugin manager's command
  state without a second check.
- The names of the new `ManifestError` variants (their `rule()` sentences
  are above), and the HTTP client of mise's download (one the workspace
  already builds, with its redirects limited to `https`).

## Calls made for the owner (to verify)

1. (Confirmed by the owner on 2026-11-29, no longer a call: one sign-in of
   each program per daemon, belonging to the (daemon, program) pair.)
2. One adapter per program's own non-interactive mode, over one shared
   process runner; not ACP, not Codex's app server.
3. An agent keeps its program; existing agents become Claude Code agents; the
   default program is Claude Code until changed. (Amended on 2026-11-29:
   the default is the runtime's, kept by its daemon, not the Workspace's.)
4. An intent may name its program (`null`: the default when its agent is
   made); the polish passes run under the default program. (Decided on
   2026-11-30: only under a program that can be held to the working
   folder; under any other the pass fails with a sentence naming the
   program, "The program of an agent".)
5. One model and one effort per program per runtime, read at each turn;
   models typed, not listed; `SMITHAGENTS_POLISH_MODEL` stays Claude Code's.
   (Decided on 2026-11-29: agy's effort is in its model's slug, and agy is
   never given `--effort`.)
6. agy's prompt through stream-json input (stdin, no `-p`: decided on
   2026-11-29 from the recordings); its append opens the first message;
   `artifactReviewPolicy: always-proceed` for turns; a deny list for polish;
   `WAITING` is a completed turn.
7. No sandbox for any program's turns (each would stop pushes or commits);
   Codex's read-only sandbox for its polish passes, not yet shown to keep
   reads inside the working folder.
8. Minimum versions are the recorded ones; an older program is refused with a
   sentence, a newer one runs; a version that cannot be read runs, with a
   warning (`unknown_version`). (Kept by the coordinator on 2026-11-29: a
   version line can change without notice, and that must never stop every
   agent.)
9. Programs found as every plugin command is found, or at the path
   `--claude-bin`, `--agy-bin` or `--codex-bin` gives, with no setting in
   the app; checked at start, on request, when the plugin's status is read,
   after an install, and before a refusal older than 10 s. (Amended on
   2026-11-29: the lookup is the plugin host's, not `PATH` alone.)
10. `AGY_CLI_DISABLE_AUTO_UPDATE=true` for every agy process the daemon
    starts, now as its manifest's `fixed_env`.
11. A program's sign-in variables named in `[agent_env]` reach that
    program's agents only; each program has its own list; agy has no sign-in
    folder (its own configuration folder, decided on 2026-11-29, holds no
    login), Codex's own folder forces the file store.
12. The plan hold per program; budgets, machine limits, spacing and the queue
    limit per daemon; usage rows record their program.
13. agy is supported under any sign-in it has, with the FAQ's sentence
    always shown in its settings; a Gemini API key is the way the app points
    to.
14. (Decided by the coordinator on 2026-11-29 from agy's recordings, no
    longer a call: agy's check is its `/usage` run, exit 0 with a line it
    can read signed in, anything else "cannot tell".) Codex's check reads
    only `codex login status`'s exit status.
15. (Decided by the coordinator on 2026-11-29, no longer a call: the
    check of a runtime reports where git, mise and each program are
    (`command -v`) and runs `--version` for each, with its own short time
    limit, its output one cleaned and bounded line.) The bounds (5 seconds,
    the first line of at most 4 KiB, 200 characters) are mine.
16. The names: `claude_code`, `agy`, `codex`; "Claude Code", "agy", "Codex";
    `/v1/programs`, `programs_updated`, `program_unavailable`,
    `program_held`, `unknown_program`, `invalid_model`, `program_holds`,
    `<home>/codex-home`; the plugins `claude-code`, `agy`, `codex`; the
    status member `provides` and its words `context`, `agent`, `secrets`,
    `runtime`; `[provides.agent]`'s `sign_in_variables`, `sign_in_folder`,
    `default_model`, `plan_windows` (`in_turn`, `own_run`, `none`) and its
    binding's `adapter`, `command`, `plan_windows_args`, `fixed_env`; the
    states `turned_off`, `unchecked` and `unknown_version`;
    `CommandState::UnknownVersion`; `will_install`, `installed`;
    `command_overridden`,
    `mise_install_failed`, `MISE_VERSION`, `MISE_RELEASES`.
17. **The program hold**, always on (not a limit): one refusal or limit
    reading holds; two runs in a row that fail before they begin hold;
    a run that printed text or used a tool is P's own work and resets the
    count. It holds starts, messages and polish passes of that program on
    this daemon only; Send queues; a running turn is never stopped.
18. The hold's time: a believed reset time, else 15 minutes doubling to 4
    hours; then one probe; `refused` only by a person (Try again, or A2's
    check); it survives a restart; the count does not.
19. The program hold lives with the program status, not the limits' `Hold`
    (which is not consulted with every limit off and never holds messages);
    A2's sign-in hold becomes it, with A2's reasons.
20. agy's shared sign-in is said whenever this runtime's agy uses its
    stored login, since the app cannot see whether another runtime's daemon
    does.
21. agy's logs: `<home>/logs/agy/`, one file per run, the 50 newest kept.
22. The refusal a person reads from agy (`result.error`) is cut to its first
    line and 300 characters.
23. agy's `/usage` run: at most 15 seconds; a check or a turn's end within a
    minute of the last run uses its answer. (Decided on 2026-11-29, no
    longer a call: `--model` is always passed for agy, so only a slug of no
    group the daemon can tell holds nothing.)
24. (Decided on 2026-11-29, no longer a call, and the earlier call that an
    `interrupted` agy turn leaves its agent `Done` is withdrawn: it leaves it
    `Dead`, as a stopped Claude Code turn does today, `service.rs:809`,
    `:900`, `:757`. A run that the first step's time limit ended, turn or
    polish pass, counts toward the program hold as "cannot tell".)

Added with the second amendment (2026-11-29); what the rulings decided is
not listed here, only the gaps they left:

25. The status member is `provides`, not `categories` ("category" is
    already an enum value's word in the plugin guide and the catalog).
26. The three agent providers are embedded (`in-process`), as the feedback
    plugin is.
27. `[provides.agent]` holds the sign-in rule (`sign_in_variables`,
    `sign_in_folder`), `default_model` and `plan_windows`; the binding holds
    `adapter`, `command`, `plan_windows_args` and `fixed_env` (agy's
    `AGY_CLI_DISABLE_AUTO_UPDATE` is data there, set on its version check
    too). Limits: 32 sign-in variables, 8 fixed variables of at most 256
    characters, 16 plan-run arguments.
28. An unknown `plan_windows` word reads as `none`; an adapter or a sign-in
    variable another loaded plugin already provides is reported and not
    honoured (the embedded plugin wins).
29. The order of precedence of the states' table, and the name
    `unknown_version` for a program whose version line cannot be read (it
    runs, with a warning). (`turned_off` and `unchecked` beside the ruling's
    list, and that `unknown_version` runs: decided by the coordinator.)
30. A flag's path is used as given, with no trust check (as today); a flag
    with no `/` is a name to look up; Install is refused while a flag
    overrides (`command_overridden`).
31. Node.js "there" means a `node` of 18 or newer found by the lookup
    (Claude Code's documented minimum). (Node.js installed first through
    mise for an `npm:` spec: decided by the coordinator. The specs, mise's
    own registry names `claude`, `codex` and `agy`: decided by the
    coordinator on the measurement of 2026-11-30, in place of Claude Code's
    and Codex's documented npm packages and none for agy.)
32. mise: GitHub's release files, Linux's static builds, a download of at
    most 5 minutes and 100 MB into a `.part` file in `~/.local/bin` (mode
    0600, then 0755 and renamed), its `--version` proved before it is used;
    a file already at `~/.local/bin/mise` that the lookup refused is never
    replaced. (A root daemon installs it in root's own home: decided by the
    coordinator.)
33. git: found as the daemon runs it today (`--git-bin` or `PATH`), no
    minimum, refuses nothing; shown in the runtime's info area and in Agent
    defaults.
34. The remote check's keys follow B1's `claude=` and `claude_version=`.
35. (Withdrawn: Install now asks first, its question naming everything it
    will install, decided by the coordinator.) What tells the app what will
    be installed is a `GET` of the install route; the `POST` answers
    `{"plugin", "installed"}`.
36. Two migrations (plans 3 and 4), not one.
37. (Decided by the coordinator, no longer a call: the sign-in part's
    first plan adds `[sign_in]` to the three manifests.)
38. The intent editor's menu reads `Default (Claude Code)`. (The default
    program, its model and its effort are the runtime's: decided by the
    coordinator.)
