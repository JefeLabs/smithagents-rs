# Agents run by Claude Code, agy or Codex (Design)

Status: draft for the coordinator's approval, written 2026-11-29.
Part E1 of the roadmap (added by the owner on 2026-11-29; decisions 61 and 62
of the coordinator's record). Plans (later): four, listed under "Suggested
split into plans".
Amended on 2026-11-29 with what agy's recording runs showed ("Real runs
needed") and the coordinator's rulings on them, made in the owner's place
and marked [decided].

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
of its own (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`), so two Workspaces on one
computer and one OS user keep two accounts apart. **For agy it holds on one
computer and one OS user only with a Gemini API key per daemon.** agy keeps
its login in the operating system's keyring, one per OS user, shared by every
daemon of that user and by Antigravity's own app and editor extensions, and no
flag moves it: a run with a configuration folder of its own (`--gemini_dir`,
which SmithAgents always gives agy) still signs in from the keyring (seen in
the recordings). Two Workspaces of one user that both use agy's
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

## Intent

An agent today is Claude Code: one seam (`trait Harness`) has one
implementation, and Claude Code's name, flags, output and sign-in are written
into the daemon, the limits, the polish passes, the app's texts and two
designs not yet built. The owner wants "to support claude, agy and codex"
[owner]. This part makes the agent program something each agent has: chosen
when the agent is made, defaulted per Workspace, run through its own
non-interactive mode, its output mapped to the same events, its tokens to the
same usage, its sign-in kept apart per program, and its absence or age said in
a sentence. Where a program cannot do what SmithAgents relies on, the design
says what happens instead.

## Goals

- An agent runs under Claude Code, agy or Codex; it keeps its program for its
  whole life.
- A Workspace has a default program; New agent and Send use it unless the
  owner chooses another for that agent or intent.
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
- Installing a program, or running one the owner has not installed.
- Changing an agent's program after it was made.
- A model or effort per message (the architecture's composer sketch); this
  part has one model and effort per program per Workspace.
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
- `bin/smithagentsd.rs`: `--claude-bin` (default `claude`, found on `PATH`).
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
| **Structured answer (polish)** | `-p --output-format json --json-schema <schema> --dangerously-skip-permissions --no-session-persistence --strict-mcp-config --tools Read,Grep,Glob`; `structured_output` | the turn's command line and stdin line without `--dangerously-skip-permissions`, with `--json-schema <path>` (a file the daemon writes for the run; the inline form [unconfirmed], not used) and `--settings` holding a read-only deny list; `result.structured_output` | `codex exec --json --ephemeral --sandbox read-only --ignore-user-config --skip-git-repo-check -C <repo> --output-schema <file> -`; the last `agent_message`'s text parsed as JSON |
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
  log is LOG on the machine where this Workspace's agents run.`, a polish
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
  total, plan 2 keeps each agent's last total in memory and in a column of its
  own (`agents.program_usage_total`, added by plan 2's own migration only
  then), records the difference, and records a total smaller than the last one
  whole (a new thread).
- **Minimum versions** are the versions whose output a committed recording
  proves. The programs update themselves (no maximum is set); a newer version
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
| Agent program | The command-line program that runs an agent's turns: Claude Code, agy or Codex. |
| Harness | The code seam of that name, `crate::harness`. |
| The Workspace's default program | The program New agent and Send use unless another is chosen. |
| Program status | What the daemon found of a program where it runs: installed or not, its version. |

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
    /// "Claude Code", "agy", "Codex": every text the owner reads.
    pub fn name(self) -> &'static str;
    /// "claude", "agy", "codex": the command found on the daemon's PATH.
    pub fn command(self) -> &'static str;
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
- **The Workspace's default** is `AgentDefaults.program`, `claude_code` when
  absent, so an existing Workspace changes nothing until its owner chooses.
- **Per agent, with a default per Workspace** — the architecture's sketch —
  is confirmed, with one addition [my call]: an intent may name a program
  (`Intent.program`, `null` for the Workspace's default when its agent is
  made). Without it, sending one intent to Codex would mean changing the
  Workspace's default and back.
- **The polish passes run under the Workspace's default program** when a pass
  starts [my call]: they are the daemon's own runs, not an agent's.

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
    /// `None`: the program's own default (agy: this design's default slug).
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
  this design's default slug for agy, `gemini-3.8-flash-medium`. So the
  model, and its group of plan windows ("Limits per program"), is always
  known to the daemon.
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

- `StructuredRequest` loses `allowed_tools`: a structured run is read-only by
  definition (its only users are the polish passes), and each harness makes it
  read-only its own way (the table's polish row). The polish prompt's opening
  stops naming tools: "You may read the repository with read-only tools; you
  cannot change anything."
- **`Programs`**, a harness of its own (`harness/programs.rs`), holds one
  harness per program and passes each request to the one its `program` names.
  `AgentService` and `IntentService` keep their one `Arc<dyn Harness>`; the
  daemon gives them a `Programs`. A program without a harness in this build is
  `program_unavailable` (state `unsupported`, below).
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

- **On the daemon's machine** [decided: "the daemon should run on same
  [place] that the agents run"], found as `claude` is today: the daemon's
  flags `--claude-bin <path>`, `--agy-bin <path>`, `--codex-bin <path>`, each
  defaulting to the command's name looked up on the daemon's `PATH`. The
  local daemon gets the app's `PATH`; a remote daemon gets its owner's
  login-shell `PATH` from the start script. No setting in the app [my call]:
  a program the login shell cannot find is fixed in the login shell.
- **The daemon checks each program**: at its start (in the background, never
  delaying readiness), on `POST /v1/programs/check`, and again before it
  refuses anything for a program whose last check is more than 10 seconds
  old (so installing a program and retrying works without Check again). A
  check finds the file (a path given, or the first executable of that name on
  `PATH`), runs `<bin> --version` with stdin closed, at most 5 seconds, at
  most 4 KiB read, with the daemon's environment less `SMITHAGENTS_SECRET_*`
  (and `AGY_CLI_DISABLE_AUTO_UPDATE=true` for agy), and reads the first
  `N.N.N` in what it printed. The rest of the output is dropped.
- **agy's check then makes its `/usage` run** [decided]: `agy --gemini_dir
  <home>/agy-home --log-file <file> -p /usage`, with the same environment,
  stdin closed, at most 15 seconds [my call], at most 4 KiB read; it spends
  nothing (no model turn). Exit 0 with at least one line it can read ("Limits per
  program") proves that agy takes `--gemini_dir`, which `agy --help` does not
  list; its lines are also agy's plan readings and A2's sign-in check. A run
  that exits non-zero with `gemini_dir` in its standard error is agy refusing
  the flag [unconfirmed: no such agy was seen]: agy is `unsupported` with its
  sentence, and no agy run starts (never in the owner's own folder instead).
  Anything else (signed out, offline, nothing it can read) leaves the state
  as `--version` made it.
- **States**: `unchecked`, `ready`, `unknown_version` (found, version not
  read: it runs), `missing`, `too_old` (older than its minimum, compared as
  three numbers), `unsupported` (this build has no harness for it, or an agy
  that refuses `--gemini_dir`). A program is **usable** in `unchecked`,
  `ready` and `unknown_version`.
- **A program that is not usable**: a message to one of its agents is refused
  before it is kept (409 `program_unavailable`, the sentence); New agent with
  it is refused the same way; an intent's start fails before anything is
  made (`last_start_error`: `could not start the agent: <sentence>`) and is
  tried again at later passes and on `programs_updated`; a polish pass fails
  to start (`polish pass N could not start: <sentence>`). A turn whose spawn
  finds no file marks the program `missing` and publishes `programs_updated`.
- **agy's auto-updater** runs in the background whenever agy starts and holds
  a lock; several agents starting at once can wait on it [documented in agy's
  troubleshooting]. Every agy process the daemon starts gets
  `AGY_CLI_DISABLE_AUTO_UPDATE=true` [my call]; agy updates when its owner
  runs it.
- **A remote daemon's check** (the app's check over SSH, before a daemon
  runs) reports, per program, `program_claude=`, `program_agy=`,
  `program_codex=` with the path `command -v` finds under the owner's
  login-shell `PATH`, or empty. It runs no program. The version is the
  daemon's to find once it runs. The app says after a check that finds none:
  `Not found on build.example: agy, Codex. Agents there can use Claude Code
  only, until they are installed.` (only the missing ones named; nothing when
  all three are found).

### Sign-in per program

| | Claude Code | agy | Codex |
| --- | --- | --- | --- |
| **Variables it reads for its sign-in** | the 19 of the agent's environment plan (6 provider switches, 11 credentials, `ANTHROPIC_BASE_URL`, `ANTHROPIC_CUSTOM_HEADERS`) | the switch `AGY_ADC_AUTH`; the credential `GEMINI_API_KEY` (used only with `modelProvider: "gemini"`); where requests go, `GOOGLE_GEMINI_BASE_URL` | the credentials `CODEX_API_KEY`, `OPENAI_API_KEY`, `CODEX_ACCESS_TOKEN`; where requests go, `OPENAI_BASE_URL` |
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

**What the app can know.** Whether this Workspace's agy uses its stored login
or an API key: it uses the stored login unless `[agent_env]` names
`GEMINI_API_KEY` (the secrets overview lists the names; A2's agy row says
which). Where the Workspace runs: this computer, or another machine and the
OS user it signs in as over SSH. How many other Workspaces the app knows on
that same computer (its list of Workspaces).

**What it cannot know.** Whether another Workspace uses agy at all, or with
its stored login: another Workspace's `[agent_env]` is read only by its own
daemon, which may not be running, and the app never reads a `secrets.toml`.
Which Google account the stored login is: agy has no status command and
prints no account in its output (its log names it, and SmithAgents never
reads a log). Whether Antigravity's own app is signed in
with it.

So the app does not wait for "two Workspaces both use it" (it cannot see
that); it says what is shared whenever this Workspace's agy uses the stored
login. On agy's row (A2's Sign-ins popover and Settings, and agy's block in
Agent defaults), under its state:

| Where | Sentence |
| --- | --- |
| this computer, other Workspaces known on it | `Uses the Google sign-in stored for your user on this computer, the same as every Workspace of yours here that uses agy without an API key, and Antigravity's own app. To give this Workspace a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| this computer, no other Workspace known on it | `Uses the Google sign-in stored for your user on this computer, shared with Antigravity's own app and any Workspace you add here later. To give this Workspace a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| another machine | `Uses the Google sign-in stored for dev on build.example, the same as every Workspace that runs agy there as dev without an API key. To give this Workspace a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` (`dev` and `build.example` from the SSH destination; without a user in it: `for the user it signs in as on build.example`) |
| an API key is named | nothing |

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
3. What the daemon sets itself: `AGY_CLI_DISABLE_AUTO_UPDATE=true` for agy's
   processes; nothing for the others.

Polish passes get the same as an agent of the program they run under. A
variable inherited from the daemon of another program's list is left as it is
(an agent may run another program as a tool); only what `[agent_env]` names
is kept to its program.

```rust
// smithagents_core::secrets
pub struct SignInRule {
    pub program: AgentProgram,
    pub variables: &'static [&'static str],
    pub folder: Option<&'static str>,
}
pub const CLAUDE_CODE_SIGN_IN: SignInRule;   // the 19, CLAUDE_CONFIG_DIR
pub const AGY_SIGN_IN: SignInRule;           // AGY_ADC_AUTH, GEMINI_API_KEY, GOOGLE_GEMINI_BASE_URL; none
pub const CODEX_SIGN_IN: SignInRule;         // CODEX_API_KEY, OPENAI_API_KEY, CODEX_ACCESS_TOKEN, OPENAI_BASE_URL; CODEX_HOME
pub fn sign_in_rule(program: AgentProgram) -> &'static SignInRule;
/// Whether `name` is a sign-in or folder variable of `rule`'s program.
pub fn assigns_sign_in(rule: &SignInRule, name: &str) -> bool;
/// The program whose sign-in or folder variable `name` is, if any.
pub fn sign_in_program(name: &str) -> Option<AgentProgram>;

// crate::child_env
pub(crate) fn agent_process_env(snapshot: impl IntoIterator<Item = (OsString, OsString)>,
                                given: &AgentEnv, rule: &SignInRule) -> Vec<(OsString, OsString)>;
pub(crate) fn set_agent_env(cmd: &mut Command, given: &AgentEnv, rule: &SignInRule) -> &mut Command;
```

No name is in two lists (a test says so). Masking is unchanged: the values a
turn is given are masked in what it prints.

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
  intent's `program`, else the Workspace's default); the others start.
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
    Workspace's agy model, else the default slug), so a run with no model
    cannot arise [decided]. A slug whose group the daemon cannot tell holds
    nothing: its windows' reading is "unknown"; the program hold still
    applies.
  - **What is held, and until when**: with C1's "The plan's limit is
    reached" On, the queued intents that would start under agy, while a
    window of the group of the Workspace's agy model reads `rejected` in its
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
start under P (the intent's `program`, else the Workspace's default) stay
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
{"program": "codex", "name": "Codex", "command": "codex", "state": "ready",
 "path": "/path/to/codex", "version": "0.151.0", "minimum": "0.151.0", "message": null,
 "checked_at": "2026-11-29T10:00:00Z",
 "hold": {"reason": "failing", "since": "2026-11-29T14:10:00Z",
          "until": "2026-11-29T14:25:00Z", "probing": false}}
```

`hold` is `null` when P is not held; `reason` is `limit`, `refused` or
`failing` (A2 adds its own); `until` is `null` for a hold a person must
clear; `probing` is true from `until` on, until the probe's run ends.

### Routes, events and errors

All behind the daemon's token; errors `{"error", "message"}`; no refusal
repeats what the client sent.

| Route | Body | Answer |
| --- | --- | --- |
| `GET /v1/programs` | | 200, the three programs' status; runs nothing |
| `POST /v1/programs/check` | `{}` | 200, the status after checking all three (at most 5 s each, at once) |
| `POST /v1/programs/{program}/try-again` | `{}` | 200, the status: the program's hold ended and it is probing; the same answer when it was not held; 400 `unknown_program` |
| `POST /v1/agents` | `{"repo_id": "…", "program": "codex"}` (`program` optional: the Workspace's default) | as today; 409 `program_unavailable` |
| `PUT /v1/intents/{id}/program` | `{"program": "codex"}` or `{"program": null}` | 200, the intent; 409 `invalid_state` once it is Sent or Resolved |
| `GET`, `PUT /v1/agent-defaults` | the record above | as today; 400 `invalid_model` |
| `POST /v1/agents/{id}/messages`, `.../chat` | as today | also 409 `program_unavailable`, 409 `program_held` |
| `POST /v1/intents/{id}/send` | as today | also 409 `program_unavailable`; a held program queues the intent (200, Queued) |

```json
{"programs": [
  {"program": "claude_code", "name": "Claude Code", "command": "claude", "state": "ready",
   "path": "/path/to/claude", "version": "2.1.332", "minimum": "2.1.331",
   "message": null, "checked_at": "2026-11-29T10:00:00Z"},
  {"program": "agy", "name": "agy", "command": "agy", "state": "unknown_version",
   "path": "/path/to/agy", "version": null, "minimum": "1.5.18",
   "message": "agy did not say its version; SmithAgents runs it anyway.", "checked_at": "2026-11-29T10:00:00Z"},
  {"program": "codex", "name": "Codex", "command": "codex", "state": "missing",
   "path": null, "version": null, "minimum": "0.151.0",
   "message": "Codex is not installed where this Workspace's agents run: no codex on the daemon's PATH. Install it there, then Check again in Settings, Agent defaults.",
   "checked_at": "2026-11-29T10:00:00Z"}]}
```

`path` is on the daemon's machine and is shown to the owner; it is never
logged. Each entry also has `hold` (see the program hold). Event:
`{"type": "programs_updated", "data": {}}`, when any state, version, path or
hold changes, including a hold's `until` passing (the daemon keeps one timer
for the earliest); it also wakes the scheduler.

| Status | Code | Message |
| --- | --- | --- |
| 409 | `program_unavailable` | the program's sentence (below) |
| 409 | `program_held` | the hold's sentence (below) |
| 400 | `unknown_program` | `The program is claude_code, agy or codex.` |
| 400 | `invalid_model` | `A model is 1 to 100 letters, digits and . _ : / @ [ ] -, and does not start with -.` |

### What is stored

The next free migration number when this part merges (`0008` unless D2's
second plan merged first and took it; then `0009`), `NNNN_agent_programs.sql`:

- `agents` gains `program TEXT NOT NULL DEFAULT 'claude_code'`: every
  existing agent is a Claude Code agent.
- `intents` gains `program TEXT` (null: the Workspace's default).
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
- Program status is in memory only, but for its hold.
- On disk, in the daemon's home: `agy-home/` (agy's own folder, filled by
  agy: its configuration and conversations; never read or written by
  SmithAgents) and `logs/agy/` (the 50 newest agy logs).

### The app

**Settings, Agent defaults** gains, above "Agents working at once":

- `Program`, a menu button: `Claude Code`, `agy`, `Codex`, the current one
  checked; a program that is not usable is in the menu, disabled, with its
  state's short line under its name. Help: `New agents and intents use this
  program unless you choose another. An agent keeps the program it was made
  with.`
- A group `Agent programs`, one block per program, its name as the title:
  - its status line (texts below);
  - `Model`, a text field, placeholder `The program's default` (agy's:
    `gemini-3.8-flash-medium`, the slug used when the field is empty);
  - `Effort`, a menu: `The program's default`, `Low`, `Medium`, `High`,
    `Extra high`, `Max` (not in agy's block: under its `Model` field,
    `agy's model names carry their effort, as gemini-3.8-flash-medium does.`);
  - for agy only, under its status: the FAQ sentence above, the shared
    sign-in sentence of "agy's sign-in and the owner's rule" when it applies,
    and always `SmithAgents runs agy in a folder of its own, so agents run by
    agy do not use your MCP servers, plugins or hooks.`;
  - while the program is held: its hold line (below) and **Try again**.
  - At the group's foot: **Check again** (`POST /v1/programs/check`); while
    it runs, `Checking…`.

| State | Status line |
| --- | --- |
| `ready` | `Version 2.1.332 · /path/to/claude` |
| `unknown_version` | `Installed at /path/to/agy. Its version could not be read; it runs anyway.` |
| `missing` | `Not installed on this computer.` (on another machine: `Not installed on build.example.`) |
| `too_old` | `Version 0.140.0 is older than 0.151.0, the oldest SmithAgents works with. Update it, then Check again.` |
| `unsupported` | `This version of SmithAgents cannot run agy yet.` (an agy that refuses `--gemini_dir`: `This agy does not take --gemini_dir, so SmithAgents does not run it.`) |
| `unchecked` | `Not checked yet.` |
| no status (an older daemon, or not read yet) | nothing |

**New agent** keeps its click: an agent of the Workspace's default program.
Beside it a small menu button (accessible label `Choose the program for a new
agent`) lists `New agent with Claude Code`, `New agent with agy`, `New agent
with Codex`, the default's item ending ` (default)`, an unusable one disabled
with its status line as its tooltip. Choosing one then picks the repository
as New agent does today.

**An agent's row** shows, after its name, the program's name in the muted
tone when it is not the Workspace's default (`Mercury  Codex`); the
accessible label and the compact marker's tooltip always name it: `Mercury,
Codex, Working`. When the program is not usable, the row's status mark gains
the warning tone and its tooltip ends with the status line.

**An agent's chat page** header reads `Mercury · Codex` (the web page's
agent gains `program`; its name comes from the same three names).

**The intent editor**, beside Send while the intent is not Sent: `Program:`
and a menu, `Workspace default (Claude Code)`, `Claude Code`, `agy`, `Codex`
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

- A program missing or too old: the menus above; a message to its agent is
  refused with the daemon's sentence in the chat's notice; a queued intent
  reads `The agent could not start: <sentence>`.
- A program signed out or refused: the program hold's texts above; with A2,
  A2's sentences, made per program (A2's design says them).
- A program at its usage limit, or whose runs keep failing before they
  begin: the program hold's texts above.
- A program that refuses a turn: the chat shows `Agent process failed:` and
  the program's own message, as today.

### Every sentence the daemon writes

`PROGRAM` is the program's name; `WHERE` is `where this Workspace's agents run`.

| Case | Sentence |
| --- | --- |
| missing, found by name | `PROGRAM is not installed WHERE: no COMMAND on the daemon's PATH. Install it there, then Check again in Settings, Agent defaults.` |
| missing, a path given | `PROGRAM is not installed WHERE: nothing can run at PATH. Install it there, then Check again in Settings, Agent defaults.` |
| too old | `PROGRAM VERSION is older than MINIMUM, the oldest version SmithAgents works with. Update it WHERE, then Check again in Settings, Agent defaults.` |
| unsupported | `This daemon cannot run PROGRAM yet.` |
| unsupported: agy refuses `--gemini_dir` | `This agy does not take --gemini_dir, which SmithAgents needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it WHERE, then Check again in Settings, Agent defaults.` |
| version unreadable (usable) | `PROGRAM did not say its version; SmithAgents runs it anyway.` |
| a polish pass cannot start it | `polish pass N could not start PROGRAM; check that it is installed, then retry` |
| a polish pass failed in it | `polish pass N failed in PROGRAM; retry` |
| agy's run ended interrupted (a stop, not counted by the program hold; the agent `Dead`, as a stopped Claude Code turn) | `the turn was interrupted` |
| agy started no step within 120 s | `agy did not start the turn within 2 minutes. Its log is LOG on the machine where this Workspace's agents run.` (LOG the run's `--log-file`) |
| agy refused a turn | `result.error`'s first line, cut to 300 characters, after `Agent process failed: ` |
| a Codex answer that is not JSON | `PROGRAM's answer was not the JSON that was asked for` (log and `InvalidOutput`) |
| held, `limit` | `PROGRAM's usage limit is reached, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| held, `refused` | `PROGRAM refused its sign-in, so its agents wait. Sign it in again where this Workspace runs, then press Try again in Settings, Agent defaults.` |
| held, `failing` | `PROGRAM's last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |

The two polish sentences replace today's "the claude CLI" ones. The
not-usable and held sentences follow `polish pass N could not start: ` as they
are. The daemon's sentences hold no time: the app shows times from `until`.
The hold's beginning is logged at `warn` with the program and the reason, its
end at `info`; nothing a program printed is logged.

## How it is tested

No real `claude`, `agy` or `codex`; no network beyond loopback.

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
  go removed. agy's are made by hand by plan 3's first task [decided]:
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
  (Claude Code)`, `codex-cli 0.151.0`, nothing, and an older version;
  `AGY_CLI_DISABLE_AUTO_UPDATE` is set for agy only; agy's check runs
  `/usage` with `--gemini_dir`, and `FAKE_AGY_REFUSE_GEMINI_DIR` makes agy
  `unsupported` with its sentence and starts no agy run.
- **The environment**: an agent of each program gets its own program's
  assigned variables and none of another's; `[agent_env]` naming both
  `CLAUDE_CODE_OAUTH_TOKEN` and `CODEX_API_KEY` gives each to its program
  only; `GH_TOKEN` reaches all three; the three lists share no name.
- **Limits**: a migrated database's plan readings are Claude Code's; a
  `rejected` Claude Code reading holds a queued Claude Code intent and not a
  Codex one; budgets add up all three programs. agy's `/usage` lines become
  four readings of agy (`gemini_models.five_hour`, 0.01 used, its reset; the
  epoch read as no reset); a line that does not read is skipped and a run
  that fails records nothing; two checks within a minute make one run, and a
  turn's end makes one when the last is older; with the plan hold On and
  `gemini_models.five_hour` at 0%, a queued agy intent waits until that
  reset while the Workspace's agy model is `gemini-3.8-flash-medium` (or
  none is set: the default slug), and starts once it is a `claude-` slug or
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
again (agy's by plan 3's first task [decided]): session, conversation and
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
  newer daemon, or the reverse, meet the version banner.
- **Migration** as above. A daemon built before it refuses the newer
  database, as after `0006` and `0007`; copy the database first if going back
  matters.
- **What an older peer sees** is only the banner; within one protocol nothing
  is older. Every record written before reads as Claude Code.
- **The daemon's flags**: `--claude-bin` stays; `--agy-bin` and `--codex-bin`
  are new, with defaults, so a start script that passes none is unchanged.
- **Plugin contract**: unchanged (1).
- **Error codes**: new `program_unavailable`, `program_held`,
  `unknown_program`, `invalid_model`; `invalid_state` reused with its
  meaning. Look again after the rebase.
- **The hold at the upgrade**: no program is held; a hold begins only from a
  run after it. Every limit off still consults nothing of the limits
  (decision 21): the program hold is the program status's, not a limit.
- **The guides**: `docs/limits.md` (per-program plan windows; agy's read
  from its `/usage` run, Codex reporting none), a new `docs/agent-programs.md`
  (choosing a program, each program's command lines, sign-ins, the agy FAQ
  sentence, versions, `--agy-bin` and `--codex-bin`; agy's own folder and
  that agents run by agy have none of the owner's MCP servers, plugins or
  hooks; agy's logs, and leaving `logs/agy/` out of a copy of the home that
  leaves the machine).

## Suggested split into plans

Four, in this order, one implementer in the worktree at a time:

1. **The program as a thing an agent has.** `AgentProgram`, `Effort`,
   `AgentDefaults`' members, `Agent.program`, `Intent.program`; the
   migration; the shared runner out of `claude.rs`; `Programs`; the
   per-program sign-in rules in `child_env`; the program status (discovery,
   version, states, route, event, the refusals and the start errors); the
   program hold (its readings for Claude Code, the "cannot tell" count, the
   back-off, probing, Try again, `program_holds`); the polish passes under
   the default program, their sentences and the prompt's
   opening; model and effort through to Claude Code; the per-program plan
   readings and hold; `PROTOCOL`; the client's calls; the guides' first
   part. Claude Code alone is behind it; agy and Codex are `unsupported`.
2. **Codex**: its harness, parser and structured run, `fake-codex`, the
   fixtures from C1 to C6, its tests, its part of the guide.
3. **agy**: the same, from its recordings (A1 to A7, A1-print, A4b, A7b): a
   first task that makes the fixtures from them by hand, cleaned as "Real
   runs needed" says; agy's own folder and `--log-file`; the first step's
   time limit; the `/usage` run (the check's proof of `--gemini_dir`, the
   plan readings and agy's plan hold, the answer A2's check reads).
4. **The app**: Agent defaults' rows, New agent's menu, rows, tooltips, the
   chat page's header, the intent editor's menu, the Now block, the status
   lines and Check again, the hold's lines and Try again, agy's shared
   sign-in sentence; the remote check's three keys (after B1's plans
   2 and 3 merge).

Plans 2 and 3 wait for their recordings; whichever arrives first goes first.
agy's arrived on 2026-11-29 and Codex's are not made (decision 65), so plan 3
goes first.
Plan 4 needs plan 1 only and may go before 2 and 3 (agy and Codex then show
`unsupported`).

**Earlier plans that must change first.** The agent's environment plan
(A1's third, built next) must not hard-code Claude Code's list inside the
builder of an agent's process: see its changes below. A2's plans are written
after plan 1 here, against `AgentProgram`. B1's check script gains its keys
in plan 4, after B1 merges.

## Changes the two other documents need

### The agent's environment plan (`docs/superpowers/plans/2026-11-29-the-agents-environment.md`)

Given to its builder as a change set of exact texts, kept with the roadmap
files (`e1-patch-agents-environment-plan.md`). In short: the 19 become Claude
Code's rule as data (`SignInRule`, `CLAUDE_CODE_SIGN_IN`), `assigns_sign_in`,
`agent_process_env` and `set_agent_env` take the rule, the Claude Code
harness passes it, and "the agent CLI" becomes "Claude Code" where the plan
means it. Nothing the plan proves changes; E1's plan 1 adds the other two
rules and the rule that another program's sign-in variable never reaches an
agent.

### The sign-in design (`docs/superpowers/specs/2026-11-29-sign-in-service-design.md` on `feat/sign-in-service`)

Edited in place for three programs (its own commit there): one
`agents:<program>` row per program in use; own folders for Claude Code and
Codex, none for agy; each program's token variable; a check per program; its
hold made the program hold above, with A2's reasons added; its routes, stored
record, texts, sentences and stand-ins per program; every fact that waits for
a real run marked [unconfirmed]. Amended again after agy's recordings: agy's
check is its `/usage` run, and its refusal readings are as recorded.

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
  it; the design says what plan 2 does then).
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
- **A big first plan** touching shared files (the harness, the store, the
  limits, the defaults) beside A1's third plan and A2.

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

## Calls made for the owner (to verify)

1. (Confirmed by the owner on 2026-11-29, no longer a call: one sign-in of
   each program per daemon, belonging to the (daemon, program) pair.)
2. One adapter per program's own non-interactive mode, over one shared
   process runner; not ACP, not Codex's app server.
3. An agent keeps its program; existing agents become Claude Code agents; the
   Workspace's default is Claude Code until changed.
4. An intent may name its program (`null`: the default when its agent is
   made); the polish passes run under the Workspace's default.
5. One model and one effort per program per Workspace, read at each turn;
   models typed, not listed; `SMITHAGENTS_POLISH_MODEL` stays Claude Code's.
   (Decided on 2026-11-29: agy's effort is in its model's slug, and agy is
   never given `--effort`.)
6. agy's prompt through stream-json input (stdin, no `-p`: decided on
   2026-11-29 from the recordings); its append opens the first message;
   `artifactReviewPolicy: always-proceed` for turns; a deny list for polish;
   `WAITING` is a completed turn.
7. No sandbox for any program's turns (each would stop pushes or commits);
   Codex's read-only sandbox for its polish passes.
8. Minimum versions are the recorded ones; an older program is refused with a
   sentence, a newer one runs; a version that cannot be read runs.
9. Programs found by `--claude-bin`, `--agy-bin`, `--codex-bin` or `PATH`,
   with no setting in the app; checked at start, on request, and before a
   refusal older than 10 s.
10. `AGY_CLI_DISABLE_AUTO_UPDATE=true` for every agy process the daemon
    starts.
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
15. The remote check reports where each program is (`command -v`) and runs
    none of them.
16. The names: `claude_code`, `agy`, `codex`; "Claude Code", "agy", "Codex";
    `/v1/programs`, `programs_updated`, `program_unavailable`,
    `program_held`, `unknown_program`, `invalid_model`, `program_holds`,
    `<home>/codex-home`.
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
20. agy's shared sign-in is said whenever this Workspace's agy uses its
    stored login, since the app cannot see whether another Workspace does.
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
