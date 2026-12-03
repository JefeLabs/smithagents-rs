# Parallel work: who builds what, where, and in what order

Read this before starting or merging any part of the roadmap. It says which
parts can run side by side, what each one may touch, the numbers that must not
collide, and the order things merge in. The roadmap itself, with the reasons,
is in `docs/superpowers/specs/2026-11-23-smithagents-architecture-design.md`,
"Roadmap after folder mode (2026-11-28)".

Coordinator: the session that keeps this file up to date. On 2026-11-28 that
is the session named `smithagents-rs-51`. A session that takes a track writes
its name in the board below (in its own branch, or by telling the coordinator)
before it starts. When no coordinator session is running, this file is the
coordination: follow it, and record what you took.

## The board

Last updated 2026-11-29.

| Track | Part | State | Branch | Worktree | Taken by | Waits for |
|---|---|---|---|---|---|---|
| Folder mode | source control optional per repository | merged and pushed, 2026-11-28 | (merged) | (removed) | `smithagents-rs-51` | nothing |
| D1 | plugin typed data and tools in the daemon | merged into `main`, 2026-11-28 (`plans/2026-11-28-plugin-typed-data-and-tools.md`) | (merged) | (removed) | `smithagents-rs-51` | nothing |
| C1 | resource and usage limits | merged into `main`, 2026-11-28 (`specs/2026-11-28-resource-and-usage-limits-design.md`; plans `2026-11-28-resource-limits-daemon.md` and `2026-11-28-resource-limits-app.md`; the guide is `docs/limits.md`) | (merged) | (removed) | `smithagents-rs-51` | nothing |
| B1 | several Workspaces and remote runtimes | COMPLETE: its three plans are merged into `main`. Several Workspaces on this computer (`plans/2026-11-28-several-workspaces.md`) and a daemon on another machine reached over SSH (`plans/2026-11-28-a-remote-daemon.md`), 2026-11-29; the machine side of install over SSH (`plans/2026-11-28-install-over-ssh.md`, its Tasks 1 to 7), 2026-11-30; and its screens, planned again as "add a runtime on another machine" (`plans/2026-11-30-add-a-runtime-on-another-machine.md`), 2026-12-02: on the Workspaces page the app checks the machine of a runtime on another machine without changing anything there, and installs (from Create), upgrades, reinstalls and restarts the daemon there, each after a question that names what changes and where, shown as steps with Cancel during the copy, and shows the daemon's log; no run stops a daemon newer than this app, or one that does not answer without its own question; while a run works on a machine and folder, no link of this app reaches the daemon there. The guide is `docs/workspaces.md`. Left for later: the banner's buttons, the first repository of a runtime (the plan's "The plan after this one") | (merged) | `.worktrees/remote-runtimes` | `smithagents-rs-51` | nothing |
| A1 | secrets service and the agent environment | all four of its plans are merged into `main`. The first three, 2026-11-29: the secrets service in the daemon (`plans/2026-11-28-secrets-service.md`), secret providers (`2026-11-28-secret-providers.md`: a plugin, such as a vault's command-line program, resolves a reference; the daemon's log never holds text from `secrets.toml`) and the agent's environment (`2026-11-29-the-agents-environment.md`: `[agent_env]` gives every agent process its variables, so a Workspace's agents run under their own assigned sign-in, and their values are masked in what the daemon keeps, shows and logs); design `specs/2026-11-28-secrets-service-design.md`; the guide is the Secrets section of `docs/plugins.md`, and "A sign-in per Workspace" in `docs/workspaces.md`. The fourth, secrets in the app (`2026-11-29-secrets-in-the-app.md`), is merged into `main`, 2026-11-30: Settings → Secrets shows where the secrets of the daemon on the open Workspace's runtime point (each variable agents are given, each plugin's secret, the providers, the entries nothing uses), never a value; `Check now`; a form that sets a variable's name or a provider's reference as a pointer and never takes a value (a command pointer is written in `secrets.toml` by hand); `Remove`, which asks first for every variable and for any entry that runs a command; and `Open Settings, Secrets` wherever a refusal for the agent's environment is shown. The app's log never holds a variable's name, a reference, a sentence of the daemon or what was typed. Not built, each a later piece: the section's state is keyed by names and must be reset when a pane's runtime can change in place (the several-runtimes plans); Change on a command entry replaces it after no question; the daemon's own refusals that begin in lower case | merged | | | nothing |
| D2 | plugin tools in the app | both of its plans are merged into `main`. The first, 2026-11-29 (`plans/2026-11-29-plugin-tools-in-the-app.md`; the guide is "In the app" in `docs/plugins.md`): a plugin's tools on the rail, each tool's records in a table that sorts, pages, expands rows and is filtered by chips, and a selected record's detail. The app draws a tool's icon from its catalog by name; an icon FILE a plugin ships is checked and served by the daemon and shown as the generic icon for now (drawing a third party's SVG safely is a later piece of chain D). The second plan (`2026-11-29-plugin-tools-host-actions.md`) is merged into `main`, 2026-11-30: a record's detail offers the product's own actions ("Create an intent from this…" for a ticket, whose intent's origin records the plugin, resource and record; "Start an agent from this branch…", which cuts an idle agent from the LOCAL branch of that name as it is, nothing fetched, through a checkout that runs no git hook or is refused), each after a question that says what will happen and where; a polish pass reads only inside its intent's repository (Claude Code's restricted command line, 2.1.259 or later); a ticket's text is marked as an outside author's wherever it reaches the agent program; a table sorts and opens rows from the keyboard. Not built, each a later piece: a start from a FORK's pull request (it needs the pull request's commit in the record and a check against it; a fork offers no start today); a sign-in the daemon assigns under the restricted command line, a symbolic link out of the repository and the program's own documented files were not tried with a real run; a sign in the Intents pane that an intent came from a ticket | merged | | | nothing |
| A2 | sign-in service and its Settings section | designed, for three agent programs (`specs/` on its branch); its plans are written when A1's plan for the agent's environment is built | `feat/sign-in-service` | `.worktrees/sign-in-service` | `smithagents-rs-51` | A1's later plans, to build |
| E1 | agent programs: Claude Code, agy and Codex | designed (`specs/2026-11-29-agent-programs-design.md`): seven plans. Two are merged into `main`, 2026-11-30. The first, agent providers as a category of plugin (`plans/2026-11-30-agent-providers.md`): a plugin's manifest can declare that it provides an agent program; Claude Code, agy and Codex are built-in plugins; the daemon takes `--agy-bin` and `--codex-bin` beside `--claude-bin`; and listing the plugins checks the three programs' versions. The second, mise when it is missing (`plans/2026-11-30-mise-when-missing.md`): when a person asks the daemon to install a plugin's command and no mise is found, the daemon places one pinned release of mise at `~/.local/bin/mise`, checked by its SHA-256 before it can run, and installs with it; a `GET` says beforehand what an install would do; and mise installs nothing that a person did not ask for. No app screen offers the install yet, and no agent runs through the plugins yet. Until the plan that checks the programs at the daemon's start, an app's connect waits for the three version checks (three seconds at most). Tests never reach the real programs or a real mise: under cargo a daemon finds them only where a flag gives them, and installs no mise. Next: the program of an agent. The Codex plan waits for a Codex subscription | `feat/agent-programs` | `.worktrees/agent-programs` | `smithagents-rs-51` | the plan before each; a build slot |
| B2 | runtime providers | not started. Planned providers: Coder, RunPod, Thunder Compute, and a container on this computer (the daemon inside it: a runtime of its own). Whatever a provider creates is reached over SSH, so what B1 builds (install, recovery, the data path) applies to each | | | | B1 and A2; a build slot |
| B4 | agent isolation | not started. The strategy a runtime's daemon runs an agent with, one of three: folder, worktree or container. Folder and worktree exist today (which one follows from whether the repository has source control); the part makes the strategy a choice and builds the container one, with the daemon outside it: still one runtime. A container assumes source control: its changes are delivered as a pull request | | | | B1; a build slot |
| B3 | a Workspace and its runtimes | designed 2026-11-30 (`specs/2026-11-30-workspace-runtimes-design.md`), moved forward after the owner said the built screens misrepresent a Workspace (it is the grouping made in the app and never runs somewhere: its runtimes do, each a destination where a daemon runs and manages its agents). Four plans; the first, the words, the model and the file with one runtime per Workspace still (`plans/2026-11-30-workspace-runtimes-words-model-file.md`), is merged into `main`, 2026-11-30: the list's file holds each Workspace's runtimes (and keeps what a newer or an older app wrote), runtimes have names, the Workspaces page shows a Workspace's card with its runtime's own row and menu, the open Workspace can be renamed, and nothing on screen, in the guides or in the daemon's sentences says a Workspace runs somewhere; two vocabulary tests hold the words. B1's screens ("add a runtime on another machine") are merged too, 2026-12-02. Next on this chain: the second plan (several runtimes in a Workspace, one shown at a time), planned and to be built | `feat/workspace-runtimes` | `.worktrees/workspace-runtimes` | `smithagents-rs-51` | five questions for the owner at the design's end, each with a decision taken meanwhile |
| D3 | plugin actions | the first of its two plans, the daemon's side (`plans/2026-11-30-plugin-actions.md`; the guide is "Actions" in `docs/plugins.md`), is merged into `main`, 2026-12-02: a plugin's manifest declares `[[actions]]`; contract version 2 lets a plugin's code plan an action and read its answers; the daemon shows the plan with a digest and sends it itself, only after an approval that names that digest, masking the credential in every answer an action reads; a local action runs a built-in plugin's command; runs are stored (migration `0009`), listed, approved and cancelled through seven routes with their event (`PROTOCOL` 8); a proposal expires after 24 hours and a restart sends nothing again; GitHub has `comment` and `set_state`. No app screen shows a run yet. Next: its second plan, the app's side | (merged) | `.worktrees/plugin-tools-app` | `smithagents-rs-51` | a build slot |
| D4 | command plugins | merged into `main`, 2026-12-03 (`plans/2026-12-02-command-plugins.md`; the guide is "Command plugins" in `docs/plugins.md`): a BUILT-IN plugin may have `host = "command"`, every resource listed by running its declared command once per page (whole arguments, never a shell, in `/`, at most 5 MiB and 20 pages, a time limit per page), each page checked and masked before it is kept; an installed command plugin is refused; the daemon takes `--work-bin` and its guard covers `work`; the workbrokr plugin ships (efforts and leases; `finish` and `retire`), needing workbrokr 0.5.0 with `work plugin sync`, which is workbrokr's own repository's change (the plan's last section says what it must print) | (merged) | `.worktrees/secrets-service` | `smithagents-rs-51` | workbrokr 0.5.0 |
| D5 to D7, A3 | see the roadmap | not started | | | | the part before each; a build slot |

Branch and worktree names are reserved, not made: make them when the work
starts, from `main` as it is then.

## What may run side by side

- **Now:** E1's third part (the program of an agent and the programs'
  status, on `feat/agent-program-seam`), D3's second plan (plugin actions,
  the app's side, on `feat/plugin-actions-app`) and B3's second plan
  (several runtimes in a Workspace, on `feat/several-runtimes`). A1, B1, D2
  and D4 have merged, and so have B3's first plan, E1's first two plans
  and D3's first plan. They touch different parts of the code (below);
  each edits the app's shell only where its task says.
- **D1 and C1 have merged.** A plugin manifest says `[[commands]]` and
  `from_command`; the limits are in `main` with their own Settings section.
  A branch cut before either rebases onto `main` before its next task.
- **At most three builds at once on one machine**, and only one full check
  at a time (the check script takes its turn by itself). The full check uses
  every core for about six minutes. Designs and plans cost nothing and can
  always run.

## Who touches what

| Area | Folder mode | D1 | C1 | B1 | A1 |
|---|---|---|---|---|---|
| `crates/core` types on the wire | `Repo`, `Agent` | plugin status types | usage on a turn, limits in agent defaults | health, connection info | secret and environment declarations |
| `crates/server/src/store.rs` and migrations | `repos`, `agents` | plugin item values | turn usage | | |
| `crates/server/src/api.rs` routes | `/v1/repos` | `/v1/plugins/...`, catalog | usage and limits routes | listener, TLS | secrets and environment routes |
| `crates/server/src/queue.rs`, `intents.rs` | the held-folder rule | | the limit gates | | |
| `crates/server/src/harness/claude.rs` | the working-folder check | | reading usage and the rate-limit line | | the agent's environment |
| `crates/plugin-protocol`, `crates/plugin-host`, `plugins/` | | all of D1 | | | secret sources (after D1's rename) |
| `crates/client` | repository calls | plugin calls | usage calls | connecting to a remote daemon | |
| `crates/app` Settings pane | "Source repositories" | rename only | its own section, "Limits" | a Workspace switcher, start page | a secrets section |
| `crates/app` elsewhere | intent and agent texts | | status bar, intent card reason | shell, link | |
| `docs/plugins.md` | the feedback API reference | most of it | | | the secrets part |

Two tracks that share a cell will conflict in that file. That is expected and
is settled by the merge order: the later one rebases.

## Numbers that must not collide

Take a number here before you write the file that uses it.

| Thing | In use | Reserved | Rule |
|---|---|---|---|
| Database migrations (`crates/server/migrations`) | `0001` to `0008` on `main` (`0006_plugin_fields` is D1's, `0007_limits` is C1's, `0008_intent_origin_kind` is D2's) | none | A migration's number is final once it is on `main`. An unmerged branch renames its file if another branch merged first; a development database made from the unmerged branch is then thrown away. A file that was only added is not noticed by an incremental build: rebuild `crates/server` from clean before the last full check of a merge. |
| `smithagents_core::PROTOCOL` | `7` on `main` (D1 took 3: a renamed route and error codes; C1 took 4: the limits in the agent defaults, their route and event; A1's first plan took 5: the secrets routes, their event, and a plugin's secrets resolved at use; A1's third plan took 6: the agent environment's routes, the check's scope, the refusal's code and a variable's warning; D2's second plan took 7: an intent's origin in two kinds, and `base` on `POST /v1/agents`) | none | It goes up by one, at merge time, in every branch that changes what goes over the wire incompatibly: take `main`'s number plus one. Two branches that each raised the same number merge that line WITHOUT a conflict and leave it one too low (it happened with 6): set it by hand, one more than the higher of the two. |
| Plugin contract version | `1` | `2` for D3 (actions) | D1 keeps it at 1 on purpose. |
| Error codes | the nine of folder mode (see its plan) | | A code is never reused with another meaning. Search `status_and_code` before adding one. |

## The order things merge in

1. Folder mode merged first (done). Everything else is based on it.
2. D1 before anything in chain A.
3. Otherwise first ready, first merged. Before its last full check a branch
   rebases onto `main`; the check that counts is the one after the rebase.
4. A branch is merged with a merge commit pinned to the commit that was
   checked, and only when the owner says so.


## Rules every track follows

- One implementer per worktree at a time. Reviewers only read.
- The full check, judged by `cargo test`'s exit status and never by adding up
  pass counts: `cargo test --workspace --no-fail-fast`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo fmt --all --check`, `cargo themegen check`, and no test
  `smithagentsd` left running.
- Only one full check runs on this machine at a time; the check script takes
  its turn by itself. Never wait for another check with `pgrep` on its
  command line: two waiters see each other and wait for ever.
- No test is known to fail by chance: the three that did under load (a
  crash inside `stabby` in the `smithagents-plugin-protocol` tests, wall-clock
  tests in `crates/server/tests/claude_harness.rs`, a race on the environment
  in the plugin host's tests) were fixed at their causes on 2026-11-28. A test
  that fails only sometimes is a defect to report, not to run again until it
  passes. Never load the machine on purpose to make one show.
- Tests never run a real `gh`, `claude`, `mise` or `agent-browser`, never
  capture the screen, never open a native dialog, never launch the app.
- The repository is public: no names, emails, tokens or home paths in
  anything committed.
- In the app home, the desktop app's own files are named `app-…`
  (`app-workspaces.json`, `app-workspaces/<id>/`, `app-layout.json`,
  `app.lock`). The app never reads, writes or renames `workspaces.json` or
  `workspaces/` there: they are an older tool's on the owner's machine, and
  `workspaces/<org>/<workspace>/` is where the architecture design puts a
  daemon host's Workspace settings.
- The limits are owned by each instance of a daemon, and a daemon runs where
  its agents run. An "agent runtime" is that machine or container, never a
  word for a daemon.
- The grouping is a Workspace, never a "Space". A plugin's command-line
  program is a "command" once D1 has merged.
- Nothing is pushed, merged or installed unless the owner asks.
- A part is built only from a design the owner approved and a plan written
  from it.

## Open with the owner

- Answered on 2026-11-28: the names of the owner's own command-line tools,
  which the plugin design uses, may appear in this public repository. Nothing
  else of the owner's may (names of people, emails, tokens, home paths,
  private repository names). Each push is still asked for.
- On 2026-11-28 the owner asked for the whole roadmap to be built and its
  decisions made for them. Every decision made in their place is listed for
  them to verify, at the end of each design ("Calls made for the owner") and
  in the coordinator's own record; among them: folder mode's queue rule stays
  as built, the owner sets the limits of C1, and one Workspace on several
  runtimes is one home runtime and workers.
