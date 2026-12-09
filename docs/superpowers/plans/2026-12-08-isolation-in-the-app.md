# Isolation in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-08.** Ruled by the coordinator on 2026-12-08 (decision 230), and its pre-flight's findings ruled and applied (decision 232), then the second pre-flight's first findings (`b4p3-rulings-2.md`); written against `main` at `5d25950` (`PROTOCOL` 15, state migrations up to `0019`), where plans 1 and 2 of the design are built and merged (`docs/superpowers/plans/2026-12-06-the-isolation-record-and-engine.md`, `docs/superpowers/plans/2026-12-06-the-container-agent.md`). Where their text and the code differ, the code holds and this plan names the code. Built and merged into `main` on 2026-12-09 (`e65cfc30`, the branch at `fbde1d47`: its eleven tasks, a whole-plan review and its fix round, `main` taken in before the final full check). Where the code differs from this text: the app decides whether the engine is wanted from the stored default and its own agents list (the design's "Corrections from plan 3"); a runtime whose Isolation is chosen in Settings has its kept key cleared after every list restore. Built on the branch `feat/isolation-in-the-app`, cut from `main` by the coordinator, in the worktree it gives. **Built, 2026-12-09:** the eleven tasks, and then one fix round after the whole-plan review (the app shows the container engine, its image row and New agent's container entry only while the engine is wanted, by the stored default and the app's own agents; a runtime's Isolation choice stays forgotten for the session and only Container is kept; tests for the link's container commands, the first-connect push in a real connect's order, the build's cancelled end, and hand-written `Debug` on four view models), with the design's "Corrections from plan 3".

**Goal:** The owner builds SmithAgents' agent image from the app, sees the container engine's state, chooses worktree or container (and a container's image, memory and CPUs) in Settings, makes an agent of either isolation from New agent, sees which agents are in a container, delivers a container agent's branch and opens its compare page, closes one with undelivered work only by choosing to discard it, sees the push token's state among the secrets, sets a new runtime's isolation when the Workspace is made, and reads all of it in `docs/isolation.md`.

**Architecture:** The daemon gains the Dockerfile (a file of its source, `crates/server/src/engine/agent-image.Dockerfile`, compiled in with `include_str!`), one run of `docker` with a standard input (`engine::call::call_with_input`), a build state kept beside the engine's held answer and laid over it in `ContainerEngine::status`, `ProgramService::build_image` and the route `POST /v1/container-image/build` (202 at once; the build runs as a task of the daemon's `TaskScope`, so the idle exit waits for it and the stop ends it). The app reads the programs status at connect and again on each `programs_updated` (the fifth reread of the link's `forward`, as the secrets and sign-ins overviews are read), keeps it in `IntentsState` beside the agent defaults, and sends commands through a new `ProgramCommands` trait. Settings' "Agent defaults" gains an Isolation group (`views/settings/isolation.rs` over the pure `isolation_vm.rs`), saved whole through `DefaultsCoordinator`. New agent's picker lists `NewAgentEntryVm`s (a repository, and the isolation it sends). A native agent bar above the chat (`views/agent_bar.rs`, in the center panel between the tab strip and the web content) carries the marks and Deliver. The close question takes its text from the agent and, on `undelivered_work`, asks a second question whose danger button is "Close and discard". The secrets section shows `container_git` as a row that cannot be edited. The New Workspace form keeps a container choice in the runtime's entry of `app-workspaces.json` and the app sends it once, at that runtime's first connect, or until an Isolation choice is made in Settings there.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, serde, schemars (core's `schema` feature), `sha2` (already a dependency of `crates/server`), `url` (already a dependency of `crates/app`), tracing; GPUI through `gpui-kit` for the app and its `test-support` harness; `fake-docker` (`crates/server/tests/bin/fake-docker`, through `smithagents_test_support::FakeDocker`) for every engine call; `tools/contractgen` for the generated wire files. No new crate in the Cargo workspace.

**Spec:** `docs/superpowers/specs/2026-12-03-agent-isolation-design.md`: read "The image", "The app", "What the guides say", "How it is tested", "Real runs needed", "Compatibility", "After the cleanup of 2026-12-05", "Suggested split into plans" item 3, "Left to the builder" and "Calls made for the owner" before any task. Of `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md`, read "The app" and "What the guides say": its plan 4 adds to the group, the picker, the marks and the guide this plan makes, and nothing of it is built here.

## Global Constraints

**Carried from the brief, word for word**

- **No test, check or step runs the real `docker`** (nor `claude`, `agy`, `codex`, `mise`, `gh`, `ssh`, `sbx`, `box`): tests use `fake-docker` through `--docker-bin`; the engine guard is never cleared; no flag is dropped to "prove" one. The image is never built by a test.
- **No test or check launches the app, captures the screen, opens a native dialog or posts an OS notification**; the app's tests use its existing test harness and fixtures. No app bundle is built by the plan.
- **A secret's value never appears on a command line, in a log line, in a `Debug`, in an event or on a screen**; the app's log holds counts and codes only.
- **The daemon's log** never holds a path, an engine's printed text beyond the design's readings, a program's text, a secret's value or text from `secrets.toml`.
- Sentences keep the vocabulary: a Workspace (never "Space") groups runtimes and never runs on a machine; where agents run is a runtime; an agent in a container or a sandbox is never a runtime. Guides and comments name no decision, plan, task, branch, R-number or fix-list item.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Builders never load the machine on purpose (no `yes`, CPU burners, parallel loops, stress runs).

**From rules.md and plans 1 and 2, binding every task**

- Words: the product is SmithAgents; the grouping is a Workspace, and the word never appears in `crates/server/src` or `crates/core/src`, comments included (`crates/server/tests/vocabulary.rs` reads them; `crates/app/tests/vocabulary.rs` reads the app's); the daemon says "this runtime" and "the daemon". The engine is "the container engine", its program `docker`, and "Docker" only where a person must act on it.
- Hard rules: work only in the worktree the coordinator gives, on `feat/isolation-in-the-app`; never push, merge, amend, force, `git reset --hard` or bare `git stash`; install nothing (no Docker, no `brew`, no global `rustup update`); never stop or signal a process you did not start (a desktop app and its own daemon run on this machine). Never run `node`.
- **What may run.** The only engine a test or a test's daemon runs is a copy of `crates/server/tests/bin/fake-docker` made by `smithagents_test_support::FakeDocker::new`, given by `--docker-bin` or `EngineLookup::flagged`. The fake's `build` accepts only `build -t NAME [--label K=V]... -`, writes what it read on its standard input to `build.dockerfile` in its control folder, adds `NAME` to `images` and prints `naming to NAME done`; a number other than `0` in its `build` file makes it fail with that code (standard error `fake-docker: the build failed`); `hang` holding `build` makes the build hang after recording its call, its process id in `hang.pid`. A stand-in a test writes is a guarded script warmed only through the shared `warm` (rules.md).
- Tests: no helper in a `tests/` file calls `unwrap` or `expect` (it returns a `Result` or uses `unwrap_or_else(|e| panic!("…: {e}"))`); no test sets or clears its own process's environment; test repositories are `octo/alpha`-style and remotes `https://example.invalid/octo/alpha.git`.
- Lints: no `unwrap`/`expect` outside tests (a poisoned lock is `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning a `Result` has `# Errors`; no function, tests included, over about 100 lines after `rustfmt`; no `as` cast that can wrap; no `allow` of the six counted lints. `unsafe_code` stays forbidden. `clippy::too_many_arguments` (not one of the six) is met by grouping arguments, not by an `allow`, except on `forward` in `crates/app/src/link.rs`, which has one already.
- `Debug`: a type that holds a path, a value, a sentence an engine printed or a name from `secrets.toml` has a hand-written `Debug` that prints none of them.
- Migrations: none in this plan. A migration file is immutable once committed.

**Added by this plan**

- **The engine runs only when it is wanted** (plan 1's `ContainerEngine::settle`: `container` is the stored default, or an open agent is a container agent). The build route checks that first and runs nothing when it is not (Decision 4). `ContainerEngine::ready_with` stays the paths of a container agent and the build route's, nothing else.
- **The build:** `docker build -t smithagents-agent:1 -` (the arguments exactly, `engine::image::build_args`), the Dockerfile on its standard input, the daemon's home as its working folder, no value handed (`values` empty), at most `BUILD_TIMEOUT` (30 minutes), its process group killed at that time, when the daemon stops (its `TaskScope`'s token) and when its future is dropped. One build at a time. A failure keeps the last non-empty line of the engine's standard error, cut to 300 characters (`BUILD_LINE_MAX`), in the image's sentence; never retried by itself. The image's number stays `1`: no image was ever built under it.
- **Time limits in the app:** a create whose agent will be in a container and a Deliver wait `CONTAINER_COMMAND_TIMEOUT` (11 minutes: the daemon's clone has 10, its push 5); every other command waits the shell's command timeout, as today. The client's `create_agent_with` and `deliver_agent` wait as its long operations do (`fetch_long_op`).
- **The log.** New daemon lines, exactly: `container image build started` (`info`, no field) and `container image build ended` (`info`, field `end`: `built`, `failed`, `not_in_time`, `not_started` or `cancelled`). New app lines log codes and counts only (`LinkError::logged`). Never an image name, a line the engine printed, a path, a branch, a commit or a URL.
- **Texts.** Every sentence a person reads is quoted from the design or written by this plan's Decisions (each listed in Decision 14). Element ids are the constants the tasks name.
- **Shared stores.** Tasks 3, 5, 6, 7 and 11 touch the app's shared stores (`crates/app/src/model.rs`, `crates/app/src/shell_state/domains.rs`, `crates/app/src/shell_state/facade.rs`, `crates/app/src/shell.rs`); Task 1 touches the programs status types (`crates/core/src/program.rs`); Task 9 the secrets overview's view; Task 11 the New Workspace form. Each task says so.

**The wire**

- One wire change: the route `POST /v1/container-image/build` (Task 2). `PROTOCOL` is **the number on `main` plus one, which the coordinator sets again after `main` is merged into the branch** (16 against `5d25950`; `feat/hosts-through-plugins` takes 16 at its own merge, and the later of the two takes the next), with its history line in `crates/core/src/lib.rs`. No new wire type; `ProgramsStatus` is the route's answer. `cargo run -q -p contractgen -- generate`, then `cargo run -q -p contractgen -- check` exit 0, and the three generated files are committed (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`). Never edit a generated file by hand.
- The new refusal code `image_building` (409) is `ContainerCode::ImageBuilding`, the sixteenth, answered through `ServiceError::Container` as the other fifteen are.

**The checks of every task** (the brief's). Every cargo command under `nice -n 10`, in the foreground: the touched crates' `--lib` whole, plus each touched integration target whole (`api` takes `--features test-util`); `nice -n 10 cargo fmt --all --check`; clippy on the touched crates, `nice -n 10 cargo clippy -p <crate> --all-targets -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`, which exits 0 with no `error` line, and whose count of `warning:` lines is not above the same command's count on the task's starting commit (run it once before the first edit); and, where the wire changes, `nice -n 10 cargo run -q -p contractgen -- check`. Then one commit, in the style of `git log` (`feat(server): …`), ending with the session's co-author trailer. **The full check is the coordinator's**, after each task: `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, in the foreground, judged by `cargo test exit 0` and the three other exits (`clippy exit 0`, `fmt exit 0`, `themegen exit 0`), `clippy baseline warnings` not above the count of the `main` the branch last took, and no test daemon of the worktree left; never by pass counts. A flake is run again, never ignored.

## Decisions made while planning

The brief's five questions first (each a proposal; the coordinator rules), then what the code made the plan settle.

1. **The build runs in the daemon, and the route does not wait for it** (question 1). `POST /v1/container-image/build` answers **202** with the programs status at once (image `building`) and the build runs as a task of the daemon's `TaskScope` (`AppState.tasks`): `TaskScope::active_count` is already a term of the idle monitor's sum in `crates/smithagentsd/src/main.rs` (`active_tasks.active_count()`), so a build keeps a daemon with no app connected up, as the design asks, with no new term; the stop's `tasks.shutdown(SHUTDOWN_GRACE)` cancels the task's token, which drops the call and kills its process group. It may take `BUILD_TIMEOUT`, 30 minutes (the design: "takes minutes, and about a gigabyte"; a slow link at 1 MB/s needs about 17). Progress is the state only (`building`, then `present` or `failed`), published as `programs_updated`; no percentage (the engine's progress lines are its printed text, which the log and the wire do not carry). While it runs the app's image row says `Building smithagents-agent:1…` with no button; when it fails, the image's sentence (`The image build failed: LINE`) and **Build image** again. *Cost if wrong:* a route that waits would hold a request for up to 30 minutes past the client's long-operation idle limit (60 s), and the app would show nothing while it runs.
2. **agy's package does not join the image now** (question 1). The design runs only Claude Code in a container; agy has no adapter that can run there and no token sign-in yet; `small-fixes-list.md` item 19 adds its package when agy in a container is built. *Cost if wrong:* one more mise package and a new image number later, which that work makes anyway.
3. **One read at connect, a reread on each `programs_updated`, no poll** (question 2). The link reads `GET /v1/programs` at connect beside the secrets and sign-ins overviews (joined, within `LIMITS_READ_TIMEOUT`) and sends `Action::ProgramsLoaded(status)`, or `Action::ProgramsUnknown` when the read fails; `forward` gains a fifth `OverviewRead`, woken by `EventKind::ProgramsUpdated {}` and, while the status is not known, by the limits ticks, as the sign-ins overview is. A command whose answer is a `ProgramsStatus` (Check, Build image, a program's Try again) sends it as `ProgramsLoaded` itself. The status lives in `IntentsState` beside the agent defaults (the design's place) and in `ShellModel`. **A state the app does not know cannot reach it:** the client refuses a daemon whose `PROTOCOL` or schema hash differs (`EnsureError::ProtocolMismatch`; the remote check's `version_order` counts a different schema hash as older), so no `#[serde(other)]` is added. What the app does not know is `unknown` and an unread status: `unknown` while the engine is not wanted reads `Docker is checked only once Container is chosen or an agent runs in a container.` with no Check; `unknown` while it is wanted, `Docker has not been checked yet. Press Check.` with Check; a status that could not be read, `Docker's state could not be read from this runtime.` with Check. *Cost if wrong:* a poll would run the daemon's status every few seconds for nothing; a missed event is caught by the next tick while unknown and by any Check.
4. **The build route runs nothing unless the engine is wanted** (question 4, and call 19). Under a `worktree` default with no open container agent, `POST /v1/container-image/build` answers 409 `container_unavailable` with `Containers are not in use on this runtime. Choose Container under Isolation in Settings, then build the image.` and runs no `docker`; the app never offers Build then (the engine's status is `unknown`, so it has no image row). When wanted, it checks the engine again (`ready_with(BUILT_IMAGE, ZERO, ZERO)`): a state that is not `ready` is 409 `container_unavailable` with that state's sentence; a build already running is 409 `image_building` with `The agent image is being built already.` *Cost if wrong:* the owner switches the default to Container once before the first build; the alternative (a pressed Build counts as wanting the engine) breaks the design's anti-goal "never runs the engine … not to check".
5. **What a person sees when Docker cannot be used** (question 4). In Settings: the engine line is the daemon's sentence with a warning mark and **Check**: `Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check.`, `Docker is installed but not running. Start it, then press Check.`, `Docker {version} is older than SmithAgents needs (20.10 or later).`, the `file_unusable` sentence, or the guard's sentence; no image row, so no Build. In New agent: the container entry is still offered (the design: "a choice the engine cannot meet is still offered"); choosing it shows the notice `Could not create the agent` with the daemon's refusal (`container_unavailable` with the same sentence), as every refusal is shown today. Under a `container` default the `<name> in a worktree` entry stays usable. *Cost if wrong:* none beyond the design's own call.
6. **The Isolation group and the picker, shaped for sandboxes plan 4** (question 3). The group is its own entity, `IsolationGroup` (`crates/app/src/views/settings/isolation.rs`), drawn inside "Agent defaults" after "Agents working at once", over a pure view model, `isolation_vm::isolation_group(...) -> IsolationGroupVm`, and saved through `DefaultsCoordinator` with one `DefaultsControl` per control. *Plan 4 adds* a Sandbox part after the delivery note (a `sandbox` member of `IsolationGroupVm`, its own controls and `DefaultsControl` variants). *E1's sixth plan* puts the program rows between "Agents working at once" and this group. The picker lists `NewAgentEntryVm { repo, title, path, isolation, preselected }` from `new_agent_entries(...)`; *plan 4 adds* a `sandbox` member and its entries (`<name> in Strands Box`, `<name> in Docker Sandboxes`, `<name> without a sandbox`) in the same function. The marks come from `agent_marks(&Agent) -> Vec<AgentMark>`; *plan 4 adds* `AgentMark::StrandsBox` and `AgentMark::DockerSandboxes`. The close question's text comes from `close_description(&Agent)`; *plan 4 adds* its two sentences there. `docs/isolation.md` gets a section "Sandboxes" holding one sentence and no link yet; *plan 4 adds* its paragraph and the link to `docs/sandboxes.md`.
7. **The design's calls this plan builds in** (question 5), one line each:
   - Call 1, a runtime default plus a per-agent choice: the group's radio and the picker's second entry. *Cost if wrong:* a per-repository setting would replace the radio.
   - Call 2, folder is not a choice: the radio is Worktree / Container only; a plain repository has its one entry. *Cost if wrong:* one radio option.
   - Call 3, worktree stays the default: Worktree is selected first, and the New Workspace row starts on Worktree. *Cost if wrong:* one default.
   - Call 12, the image only when asked: Build image behind the design's confirmation; the daemon never pulls. *Cost if wrong:* a build at the first container agent would surprise the owner with a gigabyte.
   - Call 13, a container's defaults: Memory 4096 MB and CPUs 2 shown and changeable. *Cost if wrong:* two menus.
   - Call 15, closing with undelivered work asks: Close and discard on `undelivered_work` only. *Cost if wrong:* a lost branch, which is why it asks twice.
   - Call 16, no `gh`: Deliver shows the compare page only; A3 adds the pull request beside it. *Cost if wrong:* none here.
   - Call 17, a container agent's `worktree_path` is not shown: the app's native views show no agent path (Decision 9). *Cost if wrong:* none.
   - Call 18, the New Workspace row, kept in the list and sent at first connect, for both kinds of runtime. *Cost if wrong:* one row hidden for the SSH choice.
   - Call 19, the engine only when wanted: Check is hidden and Build refused while it is not. *Cost if wrong:* Decision 4's.
   - Call 20, Docker Desktop's numbers: said in `docs/isolation.md` and `docs/limits.md`. *Cost if wrong:* a paragraph.
8. **New agent offers the other isolation as the design writes it, and the code makes that rarer than the design thought** (where the code differs; ruled: the design's rule, as drafted). The design: "when a repository has source control and the engine is not `unknown` or the default is `container`", two entries. On `main` the engine is `unknown` whenever it is not wanted (`ContainerEngine::status`), and under a `worktree` default it is wanted only while a container agent is open; so a runtime on `worktree` never offers `<name> in a container` until a container agent exists, and the first one needs the default switched to Container once (after which `<name> in a worktree` is offered, and switching back leaves the container entry offered while any container agent is open). This plan builds the design's rule as written (`isolation_offer`), and traced in the code that is the one way every sentence leads somewhere: a create in a container runs the engine's check whether the engine is wanted or not (`ContainerEngine::ready_with`), but a refused create leaves no container agent, so the engine stays not wanted; Settings then shows no Check and no image row and the build route refuses (Decision 4), while the refusal's sentence (`image_missing`) says "Build one in Settings". Offering the entry under a `worktree` default would lead there. Under the design's rule the entry appears only once the engine is wanted (the default is Container, or a container agent is open), and then Settings holds Check and Build image. So `docs/isolation.md`'s first steps say that the first container agent on a runtime starts with choosing Container under Isolation in Settings, and the group's text for an engine that is not wanted (Decision 14's first sentence) is the way in. The other way, offering `<name> in a container` for every repository with source control whatever the engine says, costs one more click on every New agent for people who never use Docker. *Cost if wrong:* a person on Worktree who wants one container agent switches the default once (and may switch back while it is open); the other way is `isolation_offer` returning `Some(Container)` under a `worktree` default without reading the engine (one line and its test).
9. **The marks and Deliver are drawn natively, above the chat** (where the code differs). The design puts the mark and **Deliver changes** in "the chat header"; on `main` the chat's header is the web page's (`web/src/Chat.tsx`), which builders cannot build (no `node`) and the gate does not test. The app draws a bar of its own, `AgentBar`, between the center panel's tab strip and `CONTENT_ID` (the web engine's rectangle, which shrinks by the bar's height through its `on_prepaint` report), shown only for an active agent that has a mark. The rows of the agents pane show the mark too. No native view shows an agent's branch or path today, so "no branch path for a container agent" holds with nothing to remove. *Cost if wrong:* the bar moves into the web page later, and its view models (`deliver_vm.rs`) stay.
10. **Long waits** (where the code differs). The app's command timeout is 60 s (`DEFAULT_COMMAND_TIMEOUT`) and the client's mutation timeout 120 s (`MUTATION_TIMEOUT`), while the daemon's container create clones for up to 10 minutes (`CLONE_TIMEOUT`) and Deliver pushes for up to 5 (`PUSH_TIMEOUT`). The daemon finishes either anyway (each runs detached), so the app would say `The daemon did not answer` and then the agent would appear. The client's `create_agent_with` and `deliver_agent` move to `fetch_long_op`, and the app waits `CONTAINER_COMMAND_TIMEOUT` (11 minutes) for a create whose agent will be in a container and for Deliver (`create_wait`). That wait is derived from the clone's bound, which the app cannot read where it is today (`CLONE_TIMEOUT` is in the daemon's crate, which the app does not and must not depend on: it reaches the daemon through the client and the wire types alone). So the bound moves to `smithagents-core`, which both read: `smithagents_core::agent::CONTAINER_CLONE_TIMEOUT` (10 minutes), read by name by the daemon's container clone (`service/containers.rs`, the one user of `engine/call.rs`'s `CLONE_TIMEOUT`, which is deleted), and the app's wait `CONTAINER_CLONE_TIMEOUT` plus one minute. Deliver's push has 5 minutes (`PUSH_TIMEOUT`), inside the same wait. `fetch_long_op`'s 60-second idle limit is on the answer's body only (`answer_body`), its 30 minutes on the whole, and the link's command runner (`run`) has no limit of its own, so the app's slot is the one wait that ends a create; a worktree create, and any create in a repository without source control (its agent works in its folder, whatever the default), still gives up at the command timeout, as today. Every create's client request is bounded by the long operation's 30 minutes, a worktree create's too (the client cannot tell them apart when the request leaves the isolation to the default): a request the app gave up on stays open on the link's runtime until the daemon answers or those 30 minutes end, where today it ends at 120 s; `LONG_OP_TOTAL_TIMEOUT`'s doc says so. *Cost if wrong:* a daemon that hangs holds the New agent button busy for 11 minutes instead of 60 s.
11. **The build's call** (where the code differs). `engine::call::call` closes standard input and cuts the last line to 200 characters; the build needs its Dockerfile on standard input and the design's 300. `call_with_input(file, cwd, args, values, timeout, snapshot, input: Input<'_>)` is `call` with the bytes written to a piped standard input (closed after them; a write the program refuses is ignored) and the line cut to `input.line_max`; `call` becomes `call_with_input` with no bytes and `LINE_MAX`. *Masked:* the build is given no value (no secret reaches its command or its environment beyond the engine's allowed names), so there is nothing for a masker to hide; the line is cut and kept as it came. *Cost if wrong:* a masker over the daemon's agent environment, which the build never sees.
12. **The build state is kept beside the held answer** (where the code differs). `ContainerEngine` has no setter for an image's state, and every check replaces the held answer (`run_check`), so a Check during a build would show `missing`. The engine keeps `build: Mutex<BuildState>` (`Idle`, `Building`, `Failed(String)`) and `status()` lays it over the held answer when that answer's image is `BUILT_IMAGE`: `Building` gives `state: building` and no sentence; `Failed` gives `state: failed` and its sentence while the image is not `present`. A `BuildTicket` (from `try_begin_build`) sets `Idle` when dropped while still `Building`, so a build that panics, is cancelled or is refused before it starts never leaves `building` for ever. After a build ends (any end but `cancelled`), the engine runs `check()` once (when wanted), so the held answer is about the stored image again (an image of the owner's, when one is named) and says `present` after a build. `ImageStatus` gets a hand-written `Debug` (its `sentence` as `Some(..)`), since it now carries a line the engine printed. *Cost if wrong:* a stale `building` after a crash of the task, which the ticket rules out.
13. **The image row with an image of the owner's** (where the design is silent). The design's row names the built image. When **Use my own image** names one, the engine's status is about that image (`need()` inspects the stored name): the row says `{name} is on this runtime.` when present, the image's own sentence (`image_missing`) when not, and offers no Build (building SmithAgents' image would not change what runs). Memory and CPUs are menus of choices, as the Limits section's are (`MEMORY_CHOICES_MB` 512, 1024, 2048, 4096, 8192, 16384, 32768; `CPU_CHOICES` 0.5, 1, 2, 4, 8, 16), with the stored value always among them; the image is a text field with **Save** (empty means the built one). *Cost if wrong:* a value between the choices is set by hand in the record (the daemon accepts it and the menu shows it).
14. **Texts this plan writes** (the design gives none): `Docker is checked only once Container is chosen or an agent runs in a container.`; `Docker has not been checked yet. Press Check.`; `Docker's state could not be read from this runtime.`; `{name} is on this runtime.`; `The image build failed: LINE` (LINE as the engine printed it, cut to 300 characters); `The image build failed, and Docker said nothing about why.`; `The image build did not end within 30 minutes.`; `The agent image is being built already.`; `Containers are not in use on this runtime. Choose Container under Isolation in Settings, then build the image.`; the close question of a container agent `Its chat tab closes and it leaves the list. Its container's work is removed after it is closed. Deliver it first if you want to keep it.` (the existing first sentence, then the design's, in place of the worktree sentence a container agent does not have); the second question's title `Discard the work of {name}?` with the daemon's sentence as its text; the notice titles `Could not deliver the changes` and `Could not build the image`; the button label while a Deliver runs, `Delivering…`; the secrets caption `Delivering from containers` with the help `The token Deliver pushes with, from [container_git] in secrets.toml. No agent is given it. Edit secrets.toml to change it.`; the menu labels `{n} MB` and `{n} CPUs` (`1 CPU` for one); `Save`. The design's delivery note holds backticks around `host` inside a backticked text; the app's text has none: `Delivering needs a token for the repository's host in secrets.toml, under [container_git] (its host, github.com unless the table names another, is the one host it is given to). The agent never holds it.`
15. **The Dockerfile's values, given by the coordinator** (left to the builder by the design: "the SHA-256 of mise's release, the base image's digest"; the planner and the builders have no network). Read on 2026-12-08 from Docker Hub, mise's GitHub release and npm, mise's two hashes checked against both the release's file digests and its `SHASUMS256.txt`, the Debian index holding `linux/amd64` and `linux/arm64/v8`: `BASE_IMAGE` = `debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0` (the same index as `debian:13-slim`); `MISE_VERSION` = `2026.12.5`; `MISE_SHA256_X64` = `144e9d71401f86e975375a1b466e8ee419f2e0c3f7a5d5d217e436545e1cc624` (`mise-v2026.12.5-linux-x64`); `MISE_SHA256_ARM64` = `6a229559d0f862ab0d336bea6878fe969b4833c3ee334506fb1c9b20c65365c6` (`mise-v2026.12.5-linux-arm64`); `CLAUDE_VERSION` = `2.1.337` (at or above the manifest's `min_version`, `2.1.331`). Task 1's step holds them written in. R2 proves `arm64` on this Mac; the `x64` checksum is first proven by an `amd64` build, which the guide's acceptance list names. `CLAUDE_VERSION` was read from npm while the Dockerfile installs mise's `claude` (a native program): R2 shows that version on mise's channel, and if it is not there the coordinator gives the nearest one at or above `2.1.331` that R2's build accepts (then the Dockerfile's line and the hash its test pins change together, before Task 2). *Cost if wrong:* a failed build with the checksum's or the package's line, never a wrong binary.
16. **The isolation kept with a new runtime is Container only** (where the design is silent). The form's row starts on Worktree, which writes nothing: a runtime on this computer may connect to a daemon whose defaults already say `container`, and a first connect must not undo that. Choosing Container writes `"isolation": "container"` in the runtime's entry; at the first connect to that runtime the app sends the defaults it read with `isolation.default` changed, and its push removes the key only after the daemon answers. A failed send keeps the key, and the next connect tries again; once removed, nothing is ever sent again. Once an Isolation choice is made in Settings on that runtime, the key is removed too, when that choice is sent (by the runtime the save was sent to, whatever the daemon answers), so a send that failed can never later undo it, and the key is read only as `container` (any other value, `worktree` included, is kept as it came and sends nothing): a later choice in Settings is never overwritten. *Cost if wrong:* a Worktree chosen in the form does not override a daemon that was set to Container in Settings, which the owner can see there.
17. **The guide's acceptance list** ("the rebuilt acceptance list" of the brief). The design's guide holds "Real runs needed"; guides name no R-number, so `docs/isolation.md` ends with "Manual check before release (for testers)", as `docs/limits.md` does: numbered checks, each what to do and what to see, covering the design's seven runs and this plan's app (the list is Task 10's). "After the last task" maps them to R1 to R7.

**Where the code differs from the design, in one place:** Decisions 8 (the picker's rule never offers a container under a worktree default with no container agent), 9 (the chat header is a web page), 10 (the app's and the client's waits are shorter than the clone and the push), 11 (`call` closes standard input and cuts at 200), 12 (no image-state setter; a check replaces the held answer; `ImageStatus`'s derived `Debug`), the close's existing text names a worktree (Task 8), the idle sum needs no new term (Decision 1), and the delivery note's inner backticks (Decision 14).

**Numbers.** `PROTOCOL`: the number on `main` plus one, which the coordinator sets again after `main` is merged into the branch (Task 2). No migration: the build state is in the daemon's memory, and the runtime's isolation is in the app's `app-workspaces.json`; no stored column or word is new.

**Real runs, and the work each settles.** R2 (the coordinator's, under decision 167, once Task 1 is committed and while no full check runs): from the worktree's root `docker build -t smithagents-agent:1 - < crates/server/src/engine/agent-image.Dockerfile` (the same bytes the daemon sends), then `docker run --rm smithagents-agent:1 claude --version`, `docker run --rm smithagents-agent:1 git --version`, and `docker run --rm --user 1000:1000 smithagents-agent:1 sh -c 'id -u; stat -c %u /work /home/agent'` (`1000` three times). Task 1's Dockerfile and its pinned hash are trusted only after R2, which also shows `claude@2.1.337` on mise's channel and proves the `arm64` checksum (the `amd64` one is the guide's check 2 on an x86-64 machine; Decision 15); Task 2's route and Task 5's Build flow are trusted end to end only after the same build is made once through the app (the first check of the guide's list). R3 (the owner's: a turn in the built image with a token) settles that `claude` installed under `/opt/mise` runs as uid 1000 with its home on the volume and does not update itself into it; Tasks 1 and 6 are trusted for a real turn only after it. R4 (the owner's: a clone and a Deliver against a scratch repository) settles `/work` owned by uid 1000 in a fresh volume of the built image and the app's Deliver line and compare page; Tasks 1 and 7 are trusted for a real push only after it. R1 and R5 to R7 belong to plans 1 and 2 and are listed in the guide.

**Files shared with other branches** (each named again in its task):

- `feat/hosts-through-plugins` (A3): `crates/server/src/engine/call.rs` (Task 1 adds beside `LINE_MAX`; A3 moves `CLONE_TIMEOUT` to `crates/server/src/git/credential.rs`, where its own clone of a repository it adds (`repo_coord.rs`, `hosts/clone.rs`) and, on its branch, the container's clone read it; Task 6 deletes `engine/call.rs`'s `CLONE_TIMEOUT` and makes the container's clone in `service/containers.rs` read `smithagents_core::agent::CONTAINER_CLONE_TIMEOUT` by name. **At whichever merge comes second**, A3's `git::CLONE_TIMEOUT` stays A3's, with its value and doc, for its own clone; the container's call in `service/containers.rs` keeps core's constant, and that file's `use crate::git::{…}` drops `CLONE_TIMEOUT`, which it no longer uses), `crates/core/src/agent.rs` (A3 adds `MAX_CLONE_SOURCE_BYTES` after `MAX_BRANCH_BYTES`; Task 6 adds `CONTAINER_CLONE_TIMEOUT` after `DeliverAnswer`: separate lines), `crates/server/src/api/mod.rs` (A3 adds `/v1/repos/hosts`, `/v1/agents/{id}/pull-request` and `mod hosts`; Task 2 adds one route and `mod container_image`), `crates/server/src/service/containers.rs` and `crates/server/src/service/error.rs` (A3 edits seven lines each; Task 2 adds `ContainerCode::ImageBuilding`; Task 6 changes the container clone's bound and its `use` line, beside A3's own change of that `use`), `crates/core/src/lib.rs` (both raise `PROTOCOL` with a history line: **the one merge that is more than mechanical**, the numbers and lines set by the coordinator), the three generated wire files (generated again after the merge, never merged by hand), `crates/smithagentsd/tests/daemon_process.rs` (Task 2 adds one test at its end), `crates/client/src/api/mod.rs` (A3 adds `mod hosts;`, a separate line, and both branches rewrite the end of `LONG_OP_TOTAL_TIMEOUT`'s doc: **a hand merge that keeps both lists**, A3's `clone_repo` with its sentence and this plan's `create_agent_with` and `deliver_agent` with its sentence that every create is now bounded by it), `crates/client/src/api/agents.rs` (A3 adds `clone_from: None` in `add_repo` and a new `clone_repo`; Task 6 changes `create_agent_with` and `deliver_agent`: separate hunks), `crates/app/tests/common/secrets.rs` and `crates/app/tests/secrets_pane.rs` (A3 adds `git_hosts: Vec::new()` to a literal; Task 9 adds a fixture beside it). A3's later plans add app screens for hosts and "Open pull request…" beside Deliver (`AgentBar`, Task 7) and "Also given to git for…" on the secrets rows (Task 9's section).
- `feat/docker-sandboxes` (sandboxes plan 3, daemon side, being planned): the agent creation path and `repo_coord` are not touched here. It meets this plan in `crates/server/src/service/mod.rs` (it edits its `pub use sandboxes::{…}` list; Task 2 the `containers` list), `crates/smithagentsd/tests/daemon_process.rs` (it appends three tests; Task 2 appends one and changes `start_container_daemon`), `crates/server/src/service/containers.rs` (it only reads it; Task 2 adds to `ContainerCode`) and the programs status's `sandboxes` member (read, never changed, by Task 3). Each merge is mechanical.

## Review Focus

1. **A container agent's create and Deliver outlive the app's wait.** The daemon clones for up to 10 minutes and pushes for up to 5; an app that gives up at 60 s says the daemon is silent and then the agent appears. Pinned by Task 6's `a_create_of_a_container_agent_waits_the_container_timeout` and the client's `a_create_answered_after_the_mutation_timeout_is_read` (`crates/client/tests/slow_answers.rs`), and Task 7's `deliver_waits_the_container_timeout`.
2. **A build that never ends its state, or outlives its daemon.** `building` must end when the build ends, fails, times out, panics or is cancelled; a Check during a build must not show `missing`; the daemon's stop must kill the build's whole process group; a build must keep a daemon with no app up. Pinned by Task 1's `a_check_during_a_build_keeps_it_building_and_a_cancel_kills_its_group` and `a_ticket_dropped_unused_leaves_no_build`, and Task 2's `a_build_keeps_the_daemon_up_and_its_stop_ends_it`.
3. **`docker` run where nothing wants it.** Under a `worktree` default with no container agent the build route and the app's Check run nothing. Pinned by Task 2's `the_build_runs_nothing_while_containers_are_not_wanted` (the fake's `calls()` empty) and Task 4's `an_engine_not_wanted_offers_no_check`.
4. **Close and discard offered where it must not be, or not offered where it must.** Only `undelivered_work` offers it, with the daemon's own sentence (which is the engine's sentence when the engine cannot answer); any other refusal is a notice; Cancel discards nothing; Enter does not discard. Pinned by Task 8's `undelivered_work_asks_again_and_only_close_and_discard_discards` and `another_refusal_of_a_close_offers_no_discard`.
5. **The first-connect push overwriting a choice, or repeating.** It sends `container` once, keeps the queue limit, limits, programs, container settings and sandbox it read, removes the key only after the daemon answers, keeps it when the send fails, and sends nothing for a runtime with no key. Pinned by Task 11's `the_runtime_s_isolation_is_sent_once_at_its_first_connect`, `a_failed_send_keeps_the_runtime_s_isolation`, `a_runtime_with_no_isolation_sends_nothing`, `an_isolation_choice_sent_from_settings_forgets_only_its_own_runtime_s_key`, `an_isolation_choice_tells_the_app_when_it_is_sent` and `an_isolation_this_version_never_sends_is_kept_as_it_came`.

## Tasks

### Task 1: The Dockerfile, a run with a standard input, and the build state

The engine can build `smithagents-agent:1` from the Dockerfile of its source and says `building`, then `present` or `failed`, whatever checks run meanwhile. Nothing calls it yet (Task 2's route does), so `build_image` is reached only by its tests in this task.

**Shared:** `crates/server/src/engine/call.rs` with `feat/hosts-through-plugins` (it removes `CLONE_TIMEOUT`'s two lines; this task adds `Input` and `call_with_input` after `LINE_MAX`: a merge of separate lines). `crates/core/src/program.rs` is the programs status types (a hand-written `Debug` only; no wire change).

**Files:**
- Create: `crates/server/src/engine/agent-image.Dockerfile`
- Create: `crates/server/src/engine/image.rs`
- Modify: `crates/server/src/engine/mod.rs` (`pub mod image;`; re-export `BuildEnd`, `BuildTicket` from `service`)
- Modify: `crates/server/src/engine/call.rs` (`Input`, `call_with_input`; `call` delegates; `last_line` takes its limit)
- Modify: `crates/server/src/engine/service.rs` (`BuildState`, `BuildTicket`, `BuildEnd`, `building`, `try_begin_build`, `build_image`, the overlay in `status`)
- Modify: `crates/core/src/program.rs` (`ImageStatus`'s hand-written `Debug`)
- Test: `crates/server/tests/engine.rs`; unit tests in `image.rs`, `call.rs` and `crates/core/src/program.rs`

**Interfaces:**
- Consumes: `check::BUILT_IMAGE`; `ReadyEngine { file, version, image }` from `ContainerEngine::ready_with(image, usable_for, refuses_for)`; `ContainerEngine::check()` (runs only when wanted); `child_env`'s `set_engine_env_with` (inside `call.rs`); `tokio_util::sync::CancellationToken`.
- Produces:
  ```rust
  // crates/server/src/engine/image.rs
  pub const DOCKERFILE: &str = include_str!("agent-image.Dockerfile");
  pub const BUILD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
  pub const BUILD_LINE_MAX: usize = 300;
  pub const BUILD_SAID_NOTHING: &str = "The image build failed, and Docker said nothing about why.";
  pub const BUILD_NOT_IN_TIME: &str = "The image build did not end within 30 minutes.";
  pub fn build_args(image: &str) -> Vec<String>;   // ["build", "-t", image, "-"]
  pub fn build_failed(line: &str) -> String;       // "The image build failed: {line}"

  // crates/server/src/engine/call.rs
  #[derive(Clone, Copy)]
  pub struct Input<'a> { pub bytes: &'a [u8], pub line_max: usize }
  pub async fn call_with_input(file: &Path, cwd: &Path, args: &[String],
      values: &[(OsString, OsString)], timeout: Duration,
      snapshot: &[(OsString, OsString)], input: Input<'_>) -> Result<Called, CallFailed>;

  // crates/server/src/engine/service.rs (re-exported from crate::engine)
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum BuildEnd { Built, Failed, NotInTime, NotStarted, Cancelled }
  impl BuildEnd { pub fn word(self) -> &'static str }  // "built", "failed", "not_in_time", "not_started", "cancelled"
  pub struct BuildTicket { /* the engine; Drop: Building -> Idle */ }
  impl ContainerEngine {
      pub fn building(&self) -> bool;
      pub fn try_begin_build(&self) -> Option<BuildTicket>;
      pub async fn build_image(&self, ticket: BuildTicket, ready: &ReadyEngine,
          cwd: &Path, cancel: CancellationToken) -> BuildEnd;
  }
  ```

- [ ] **Step 1: Write the Dockerfile** at `crates/server/src/engine/agent-image.Dockerfile`, exactly as here (Decision 15's five values are written in):

  ```dockerfile
  # The image SmithAgents builds for agents that work in a container. The
  # daemon sends this text on the standard input of `docker build -t`, with
  # the image's name (BUILT_IMAGE) and no context. A change to it raises the
  # number in that name and the hash its test pins.
  FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

  RUN apt-get update \
   && apt-get install -y --no-install-recommends ca-certificates curl git \
   && rm -rf /var/lib/apt/lists/*

  # mise, a fixed release, checked against its published SHA-256.
  RUN set -eu; \
      arch="$(dpkg --print-architecture)"; \
      case "$arch" in \
        amd64) target=x64; sum=144e9d71401f86e975375a1b466e8ee419f2e0c3f7a5d5d217e436545e1cc624 ;; \
        arm64) target=arm64; sum=6a229559d0f862ab0d336bea6878fe969b4833c3ee334506fb1c9b20c65365c6 ;; \
        *) echo "no mise release for $arch" >&2; exit 1 ;; \
      esac; \
      curl -fsSL -o /usr/local/bin/mise \
        "https://github.com/jdx/mise/releases/download/v2026.12.5/mise-v2026.12.5-linux-$target"; \
      echo "$sum  /usr/local/bin/mise" | sha256sum -c -; \
      chmod 0755 /usr/local/bin/mise

  # The agent program, through mise's own package, kept out of /home/agent
  # (a volume), so the image's copy is the one that runs.
  ENV MISE_DATA_DIR=/opt/mise \
      MISE_CONFIG_DIR=/opt/mise/config \
      MISE_CACHE_DIR=/opt/mise/cache \
      DISABLE_AUTOUPDATER=1
  RUN MISE_YES=1 mise use --global claude@2.1.337 \
   && ln -s "$(mise which claude)" /usr/local/bin/claude \
   && claude --version

  # The user every container runs as, and the folders its volumes copy.
  RUN useradd --uid 1000 --user-group --create-home --home-dir /home/agent --shell /bin/sh agent \
   && mkdir /work \
   && chown 1000:1000 /work /home/agent
  USER agent
  WORKDIR /work
  ```

  Then `shasum -a 256 crates/server/src/engine/agent-image.Dockerfile` (a read of a file, nothing more) gives the hash Step 2's first test pins.

- [ ] **Step 2: Write the failing tests.** In `crates/server/src/engine/image.rs`'s `#[cfg(test)] mod tests` (with `use sha2::{Digest, Sha256};`):

  ```rust
  #[test]
  fn the_dockerfile_is_the_one_its_image_number_names() {
      let hex: String = Sha256::digest(DOCKERFILE.as_bytes())
          .iter()
          .map(|b| format!("{b:02x}"))
          .collect();
      // A changed Dockerfile raises the number in BUILT_IMAGE, and this pair with it.
      assert_eq!(
          (BUILT_IMAGE, hex.as_str()),
          ("smithagents-agent:1", "<the 64 hex digits Step 1 printed>")
      );
  }

  #[test]
  fn the_dockerfile_holds_what_the_image_needs() {
      for needed in [
          "FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0",
          "sum=144e9d71401f86e975375a1b466e8ee419f2e0c3f7a5d5d217e436545e1cc624",
          "sum=6a229559d0f862ab0d336bea6878fe969b4833c3ee334506fb1c9b20c65365c6",
          "/download/v2026.12.5/mise-v2026.12.5-linux-$target",
          "claude@2.1.337", "git", "ca-certificates", "dpkg --print-architecture",
          "sha256sum -c -", "MISE_DATA_DIR=/opt/mise", "claude@", "DISABLE_AUTOUPDATER=1",
          "/usr/local/bin/claude", "--uid 1000", "--home-dir /home/agent", "mkdir /work",
          "chown 1000:1000 /work /home/agent", "USER agent", "WORKDIR /work",
      ] {
          assert!(DOCKERFILE.contains(needed), "{needed}");
      }
      // An empty context: nothing is copied in.
      assert!(DOCKERFILE.lines().all(|l| !l.starts_with("COPY") && !l.starts_with("ADD")));
  }

  #[test]
  fn the_build_s_arguments_and_sentences() {
      assert_eq!(build_args("smithagents-agent:1"), ["build", "-t", "smithagents-agent:1", "-"]);
      assert_eq!(build_failed("E: no space"), "The image build failed: E: no space");
  }
  ```

  In `crates/server/src/engine/call.rs`'s tests, replace the calls of `last_line(tail)` with `last_line(tail, LINE_MAX)` and add:

  ```rust
  #[test]
  fn the_last_line_is_cut_at_the_limit_it_is_given() {
      let long = "x".repeat(400);
      assert_eq!(last_line(long.as_bytes(), 300).map(|l| l.chars().count()), Some(300));
      assert_eq!(last_line(long.as_bytes(), LINE_MAX).map(|l| l.chars().count()), Some(200));
  }
  ```

  In `crates/core/src/program.rs`'s tests:

  ```rust
  #[test]
  fn an_image_s_debug_holds_no_sentence() {
      let image = ImageStatus {
          name: "smithagents-agent:1".into(),
          state: ImageState::Failed,
          sentence: Some("The image build failed: sa-debug-marker".into()),
      };
      let shown = format!("{image:?}");
      assert!(shown.contains("Failed") && shown.contains("Some(..)"), "{shown}");
      assert!(!shown.contains("sa-debug-marker"), "{shown}");
  }
  ```

  In `crates/server/tests/engine.rs` (imports: `smithagents_server::engine::call::{call_with_input, Input}`, `smithagents_server::engine::image::{build_args, DOCKERFILE}`, `smithagents_server::engine::{BuildEnd}`, `tokio_util::sync::CancellationToken`; `BUILT_IMAGE` from `check`), using the file's `engine_over`, `wait_until_gone`, `snap` and `words`:

  ```rust
  #[tokio::test]
  async fn a_call_with_input_hands_its_bytes_and_cuts_its_line_where_told() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let given = Input { bytes: b"FROM scratch\n", line_max: 300 };
      let built = call_with_input(fake.file(), tmp.path(), &build_args("img:1"), &[],
          CALL_TIMEOUT, &snap(), given).await.unwrap();
      assert_eq!(built.status, Some(0));
      assert_eq!(std::fs::read_to_string(fake.dir().join("build.dockerfile")).unwrap(),
          "FROM scratch\n");
      fake.set("images", "img\n");
      let loud = words(&["run", "--rm", "img", "sh", "-c", "printf '%0400d' 0 >&2; exit 1"]);
      let cut = |c: &smithagents_server::engine::call::Called| {
          c.last_line.as_ref().map(|l| l.chars().count())
      };
      let at_300 = call_with_input(fake.file(), tmp.path(), &loud, &[], CALL_TIMEOUT, &snap(),
          Input { bytes: &[], line_max: 300 }).await.unwrap();
      assert_eq!(cut(&at_300), Some(300));
      let at_200 = call(fake.file(), tmp.path(), &loud, &[], CALL_TIMEOUT, &snap()).await.unwrap();
      assert_eq!(cut(&at_200), Some(200));
  }

  #[tokio::test]
  async fn a_build_sends_the_dockerfile_and_leaves_the_image_present() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
      assert_eq!(engine.check().await.image.unwrap().state, ImageState::Missing);
      let ticket = engine.try_begin_build().unwrap();
      assert_eq!(engine.status().image.unwrap().state, ImageState::Building);
      let ready = engine.ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO).await.unwrap();
      let end = engine.build_image(ticket, &ready, tmp.path(), CancellationToken::new()).await;
      assert_eq!(end, BuildEnd::Built);
      assert_eq!(std::fs::read_to_string(fake.dir().join("build.dockerfile")).unwrap(), DOCKERFILE);
      assert!(fake.calls().iter().any(|c| c.args == build_args(BUILT_IMAGE)));
      assert!(!engine.building());
      assert_eq!(engine.status().image.unwrap().state, ImageState::Present);
  }

  #[tokio::test]
  async fn a_failed_build_keeps_its_line_and_is_never_retried() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("build", "22");
      let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
      engine.check().await;
      let ticket = engine.try_begin_build().unwrap();
      let ready = engine.ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO).await.unwrap();
      assert_eq!(engine.build_image(ticket, &ready, tmp.path(), CancellationToken::new()).await,
          BuildEnd::Failed);
      engine.check().await;
      let image = engine.status().image.unwrap();
      assert_eq!((image.state, image.sentence.as_deref()),
          (ImageState::Failed, Some("The image build failed: fake-docker: the build failed")));
      let builds = fake.calls().iter().filter(|c| c.args.first().map(String::as_str) == Some("build")).count();
      assert_eq!(builds, 1, "a failed build is never run again by itself");
  }

  #[tokio::test]
  async fn after_a_build_the_status_is_about_the_owner_s_image_again() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("images", "octo/agent:2\n");
      fake.set("build", "22");
      let (_store, engine) = engine_over(&fake, Isolation::Container, Some("octo/agent:2")).await;
      assert_eq!(engine.check().await.image.unwrap().name, "octo/agent:2");
      let ticket = engine.try_begin_build().unwrap();
      let ready = engine.ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO).await.unwrap();
      assert_eq!(engine.build_image(ticket, &ready, tmp.path(), CancellationToken::new()).await,
          BuildEnd::Failed);
      let image = engine.status().image.unwrap();
      assert_eq!((image.name.as_str(), image.state, image.sentence),
          ("octo/agent:2", ImageState::Present, None));
  }

  #[tokio::test]
  async fn a_check_during_a_build_keeps_it_building_and_a_cancel_kills_its_group() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("hang", "build");
      let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
      engine.check().await;
      let ticket = engine.try_begin_build().unwrap();
      let ready = engine.ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO).await.unwrap();
      let cancel = CancellationToken::new();
      let (building, token, dir) = (engine.clone(), cancel.clone(), tmp.path().to_path_buf());
      let task = tokio::spawn(async move { building.build_image(ticket, &ready, &dir, token).await });
      wait_for_file(&fake.dir().join("hang.pid")).await;
      engine.check().await;
      assert_eq!(engine.status().image.unwrap().state, ImageState::Building);
      assert!(engine.try_begin_build().is_none(), "one build at a time");
      cancel.cancel();
      assert_eq!(task.await.unwrap(), BuildEnd::Cancelled);
      wait_until_gone(&fake.dir().join("hang.pid")).await;
      wait_until_gone(&fake.dir().join("hang.child.pid")).await;
      assert!(!engine.building());
      assert_eq!(engine.status().image.unwrap().state, ImageState::Missing);
  }

  #[tokio::test]
  async fn a_ticket_dropped_unused_leaves_no_build() {
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
      drop(engine.try_begin_build().unwrap());
      assert!(!engine.building());
      assert!(engine.try_begin_build().is_some());
      assert!(fake.calls().is_empty(), "a ticket runs nothing");
  }

  #[tokio::test]
  async fn a_build_logs_its_end_word_and_nothing_the_engine_said() {
      let logs = common::logs::logs();
      let tmp = tempfile::tempdir().unwrap();
      let fake = FakeDocker::new(tmp.path());
      fake.set("build", "3");
      let (_store, engine) = engine_over(&fake, Isolation::Container, None).await;
      engine.check().await;
      let ticket = engine.try_begin_build().unwrap();
      let ready = engine.ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO).await.unwrap();
      engine.build_image(ticket, &ready, tmp.path(), CancellationToken::new()).await;
      let text = logs.text();
      assert!(text.lines().any(|l| l.contains("container image build ended") && l.contains("end=failed")), "{text}");
      assert!(!text.contains("the build failed"), "what the engine printed was logged");
      assert!(!text.contains("smithagents-agent"), "the image's name was logged");
      assert!(!text.contains(&tmp.path().display().to_string()), "a path was logged");
  }
  ```

  `wait_for_file`, `wait_until_gone`, `engine_over`, `snap` and `common::logs::logs` are the file's own already.

- [ ] **Step 3: Run them; they fail to compile** (`image`, `Input`, `call_with_input`, `BuildEnd` and the methods do not exist):
  `nice -n 10 cargo test -p smithagents-server --lib engine` and `nice -n 10 cargo test -p smithagents-server --test engine`.

- [ ] **Step 4: Implement.**
  - `image.rs`: the constants and functions of the Interfaces (a module comment saying what the image is for; the Dockerfile's values are raised together with `BUILT_IMAGE`'s number).
  - `call.rs`: `call_with_input` is today's `call` with `cmd.stdin(Stdio::piped())` when `input.bytes` is not empty (else `Stdio::null()`), the bytes written by a fourth future joined with the three reads and the wait (`write_all`, then `shutdown`, then the handle dropped; an error of either is ignored: a program that exits without reading its input is answered by its exit), and `last_line(&tail, input.line_max)`. `call` is `call_with_input(…, Input { bytes: &[], line_max: LINE_MAX })`. `Input` has no `Debug`.
  - `service.rs`: `Inner` gains `build: Mutex<BuildState>` (`enum BuildState { Idle, Building, Failed(String) }`, no `Debug` derive). `try_begin_build` turns `Idle` or `Failed` into `Building` and returns the ticket, or `None` while `Building`. `BuildTicket::fail(self, sentence)` (private) sets `Failed(sentence)`; its `Drop` sets `Idle` only while the state is `Building`. `building()` reads it. `status()` becomes: `unknown` unless wanted; else the held answer's status with the build laid over it when `status.image`'s name is `BUILT_IMAGE` (`Building`: `state: building`, `sentence: None`; `Failed(s)` while the image is not `present`: `state: failed`, `sentence: Some(s)`). `build_image` logs `container image build started`, runs `call_with_input(&ready.file, cwd, &build_args(BUILT_IMAGE), &[], BUILD_TIMEOUT, &snapshot, Input { bytes: DOCKERFILE.as_bytes(), line_max: BUILD_LINE_MAX })` under `tokio::select!` with `cancel.cancelled()` (the losing call is dropped, which kills its group), maps exit 0 to `Built`, another exit to `Failed` with `build_failed(line)` or `BUILD_SAID_NOTHING`, `TimedOut` to `NotInTime` with `BUILD_NOT_IN_TIME`, `Start(_)` to `NotStarted` with `BUILD_SAID_NOTHING` (the image's sentence, never the engine's `NOT_RUNNING`: a later check that finds the engine ready would show an engine sentence beside **Build image**; each of the last three through `ticket.fail(sentence)`); after every end but `Cancelled` it runs `self.check().await` once, before a `Built` ticket is dropped, so the held answer is again about the stored image (the route readied `BUILT_IMAGE` even when an image of the owner's is named) and says `present` after a build; drops the ticket; logs `container image build ended` with `end = end.word()`; answers the end.
  - `crates/core/src/program.rs`: `ImageStatus` drops `Debug` from its derive and gets one by hand printing `name`, `state` and `sentence` as `Some(..)` or `None` (the comment says why: a failed build's sentence is a line the engine printed).

- [ ] **Step 5: Run the task's checks:** `nice -n 10 cargo test -p smithagents-server --lib`; `nice -n 10 cargo test -p smithagents-server --test engine`; `nice -n 10 cargo test -p smithagents-core --lib`; `nice -n 10 cargo fmt --all --check`; clippy (Global Constraints) on `smithagents-server` and `smithagents-core`. All pass.

- [ ] **Step 6: Commit:** `feat(server): the agent image's Dockerfile and its build, with a build state laid over the engine's answer`.

---

### Task 2: `POST /v1/container-image/build`

The route the app's Build image presses: 202 at once with the status, the build in the daemon's task scope, `programs_updated` when it starts and ends.

**Shared:** `crates/server/src/api/mod.rs`, `crates/server/src/service/containers.rs`, `crates/core/src/lib.rs`, the three generated wire files and `crates/smithagentsd/tests/daemon_process.rs` with `feat/hosts-through-plugins` (see "Files shared"; `lib.rs`'s `PROTOCOL` is the one merge the coordinator settles by hand). `crates/server/src/service/mod.rs` (its own `pub use sandboxes::{…}` list) and `crates/smithagentsd/tests/daemon_process.rs` (three tests appended) with `feat/docker-sandboxes`, which only reads `service/containers.rs`: mechanical merges.

**Files:**
- Create: `crates/server/src/api/container_image.rs`
- Modify: `crates/server/src/api/mod.rs` (`.route("/v1/container-image/build", post(build_container_image))` after the `/v1/programs` routes; `mod container_image;` and its `use`, as the others are)
- Modify: `crates/server/src/programs.rs` (`ProgramService::build_image`)
- Modify: `crates/server/src/service/containers.rs` (`ContainerCode::ImageBuilding`; `IMAGE_BUILDING`, `BUILD_NEEDS_CONTAINERS`)
- Modify: `crates/server/src/service/mod.rs` (re-export the two sentences beside the others)
- Modify: `crates/client/src/api/programs.rs` (`build_container_image`)
- Modify: `crates/core/src/lib.rs` (`PROTOCOL` and its history line)
- Generated: `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`
- Test: `crates/server/tests/api.rs`, `crates/server/tests/programs.rs`, `crates/smithagentsd/tests/daemon_process.rs`, `containers.rs`'s unit test

**Interfaces:**
- Consumes: Task 1's `try_begin_build`, `build_image`, `BuildEnd`; `ContainerEngine::settle`, `ready_with`; `ProgramService::{engine, status}`; `TaskScope::{spawn, child_token}`; `IntentService::paths().home`; `program_status(&s)` (the 503 `programs_unavailable` of `api/intents.rs`).
- Produces:
  ```rust
  // crates/server/src/service/containers.rs
  ContainerCode::ImageBuilding            // code "image_building", 409; ALL has 16
  pub const IMAGE_BUILDING: &str = "The agent image is being built already.";
  pub const BUILD_NEEDS_CONTAINERS: &str = "Containers are not in use on this runtime. Choose Container under Isolation in Settings, then build the image.";

  // crates/server/src/programs.rs
  impl ProgramService {
      /// # Errors
      /// `container_unavailable` (not wanted, or not ready, with the state's
      /// sentence) or `image_building`.
      pub async fn build_image(&self, tasks: &TaskScope, cwd: PathBuf)
          -> Result<ProgramsStatus, ContainerRefusal>;
  }

  // crates/server/src/api/container_image.rs
  /// Builds SmithAgents' agent image, always `smithagents-agent:1`, even when
  /// an image of the owner's is named under Isolation: that image is never
  /// built here, and while this build runs the status's image is
  /// `smithagents-agent:1`, `building`, until the check after it.
  pub(super) async fn build_container_image(State(s): State<AppState>)
      -> Result<(StatusCode, Json<ProgramsStatus>), ApiError>;   // 202

  // crates/client/src/api/programs.rs
  /// `POST /v1/container-image/build`: the status with the image `building`.
  /// # Errors
  /// The daemon's refusal, or the transport's.
  pub async fn build_container_image(&self) -> Result<ProgramsStatus, ClientError>;
  ```

- [ ] **Step 1: Write the failing tests.** In `containers.rs`'s `each_code_has_its_wire_word_status_and_a_quiet_debug`, the list ends with `"image_building"` (409 like the others). In `crates/server/tests/api.rs` (its `Setup { programs: true, docker: true, .. }` fixture, `fx.call`, `assert_error`; a helper `async fn want_containers(fx: &Fx)` that sends the `PUT /v1/settings/agent-defaults` body `{"queue_limit": null, "isolation": {"default": "container"}}` and asserts 200, and `async fn image_state(fx: &Fx) -> Value` that reads `GET /v1/programs`'s `container_engine.image`):

  ```rust
  #[tokio::test]
  async fn the_build_runs_nothing_while_containers_are_not_wanted() {
      let fx = fixture_with(FakeHarness::scripted(vec![]), 1024,
          Setup { programs: true, docker: true, ..Setup::default() }).await;
      let (status, body) = fx.call(Method::POST, "/v1/container-image/build", None).await;
      assert_eq!(status, StatusCode::CONFLICT, "{body}");
      assert_error(&body, "container_unavailable");
      assert_eq!(body["message"], BUILD_NEEDS_CONTAINERS);
      assert!(fx.docker.as_ref().unwrap().calls().is_empty(), "nothing wants the engine");
  }

  #[tokio::test]
  async fn a_build_answers_building_at_once_and_ends_present() {
      let fx = fixture_with(FakeHarness::scripted(vec![]), 1024,
          Setup { programs: true, docker: true, ..Setup::default() }).await;
      want_containers(&fx).await;
      let (status, body) = fx.call(Method::POST, "/v1/container-image/build", None).await;
      assert_eq!(status, StatusCode::ACCEPTED, "{body}");
      assert_eq!(body["container_engine"]["image"]["state"], "building");
      wait_until_image(&fx, "present").await;   // at most 10 s, reading image_state
      let fake = fx.docker.as_ref().unwrap();
      assert_eq!(fake.calls().iter().filter(|c| c.args == build_args(BUILT_IMAGE)).count(), 1);
      assert_eq!(std::fs::read_to_string(fake.dir().join("build.dockerfile")).unwrap(), DOCKERFILE);
  }

  #[tokio::test]
  async fn a_second_build_while_one_runs_is_image_building() {
      let fx = fixture_with(FakeHarness::scripted(vec![]), 1024,
          Setup { programs: true, docker: true, ..Setup::default() }).await;
      fx.docker.as_ref().unwrap().set("hang", "build");
      want_containers(&fx).await;
      assert_eq!(fx.call(Method::POST, "/v1/container-image/build", None).await.0, StatusCode::ACCEPTED);
      assert!(fx.state.tasks.active_count() >= 1, "the build is a task of the daemon's scope");
      let (status, body) = fx.call(Method::POST, "/v1/container-image/build", None).await;
      assert_eq!(status, StatusCode::CONFLICT, "{body}");
      assert_error(&body, "image_building");
      assert_eq!(body["message"], IMAGE_BUILDING);
      fx.state.tasks.cancel();   // the hung build ends with the scope
  }

  #[tokio::test]
  async fn a_failed_build_is_failed_with_its_line() {
      let fx = fixture_with(FakeHarness::scripted(vec![]), 1024,
          Setup { programs: true, docker: true, ..Setup::default() }).await;
      fx.docker.as_ref().unwrap().set("build", "22");
      want_containers(&fx).await;
      assert_eq!(fx.call(Method::POST, "/v1/container-image/build", None).await.0, StatusCode::ACCEPTED);
      wait_until_image(&fx, "failed").await;
      assert_eq!(image_state(&fx).await["sentence"],
          "The image build failed: fake-docker: the build failed");
  }

  #[tokio::test]
  async fn the_build_refuses_an_engine_that_is_not_ready_with_its_sentence() {
      let fx = fixture_with(FakeHarness::scripted(vec![]), 1024,
          Setup { programs: true, docker: true, ..Setup::default() }).await;
      let fake = fx.docker.as_ref().unwrap();
      fake.set("state", "not_running");
      want_containers(&fx).await;
      let (status, body) = fx.call(Method::POST, "/v1/container-image/build", None).await;
      assert_eq!(status, StatusCode::CONFLICT, "{body}");
      assert_error(&body, "container_unavailable");
      assert_eq!(body["message"], NOT_RUNNING);
      assert!(fake.calls().iter().all(|c| c.args.first().map(String::as_str) != Some("build")));
  }
  ```

  `the_program_routes_are_unavailable_where_no_status_is_connected` gains `(Method::POST, "/v1/container-image/build", None)` (503 `programs_unavailable`). `wait_until_image` is a helper of the file's own, bounded at 10 s, panicking with no path.

  The fixture of `api.rs` does not start the program status, so the events are tested in `crates/server/tests/programs.rs`, beside `a_change_of_the_engine_s_status_is_published_as_any_other_change_is` and with its set-up (a started `ProgramService` over a `FakeDocker`, a store whose defaults say `container`) and its `next_programs_updated`:

  ```rust
  #[tokio::test]
  async fn a_build_s_start_and_its_end_are_published() {
      use smithagents_core::agent::Isolation;
      use smithagents_core::intent::{AgentDefaults, IsolationSettings};
      use smithagents_core::program::ImageState;
      let (bin, engine_dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
      let fake = FakeDocker::new(engine_dir.path());
      fake.set("images", "");
      let bus = EventBus::new(64);
      let store = Store::open_in_memory().await.unwrap();
      let defaults = AgentDefaults {
          isolation: IsolationSettings { default: Isolation::Container, ..IsolationSettings::default() },
          ..AgentDefaults::default()
      };
      store.set_setting("agent_defaults", &defaults).await.unwrap();
      let service =
          ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await)
              .with_engine(ContainerEngine::new(EngineLookup::flagged(fake.file()), store.clone()));
      let mut events = bus.subscribe(None).unwrap().live;
      let _handle = service.start(bus.clone(), CancellationToken::new());
      next_programs_updated(&mut events).await;
      let before = checked(&service, bin.path()).await;
      assert_eq!(before.container_engine.image.unwrap().state, ImageState::Missing);
      tokio::task::yield_now().await;
      while !no_programs_updated(&mut events) {}
      let tasks = TaskScope::new();
      let started = service.build_image(&tasks, engine_dir.path().to_path_buf()).await.unwrap();
      assert_eq!(started.container_engine.image.unwrap().state, ImageState::Building);
      next_programs_updated(&mut events).await;   // building
      next_programs_updated(&mut events).await;   // present, after the build's check
      assert_eq!(service.status().await.container_engine.image.unwrap().state, ImageState::Present);
      assert!(tasks.shutdown(Duration::from_secs(5)).await, "the build's task ended");
  }
  ```

  In `crates/smithagentsd/tests/daemon_process.rs`, after `a_daemon_runs_no_docker_until_a_container_agent_is_wanted`, using `container_setup`, `want_containers`, a new `start_container_daemon_with`, and the file's own `read_pid` (it waits, at most `PATIENCE`, for the file and reads it) and `wait_until_group_gone(pid, PATIENCE)` (no copy of `engine.rs`'s helpers: their `wait_until` takes three arguments, the file's two). The fake leads its own process group (`call` starts it with `process_group(0)`), so one wait on that group covers `hang.child.pid` too. The daemon leaves for being idle once it has had no events socket and no activity (`TaskScope::active_count` among it) for its whole idle limit, sampled every tenth of it (`IdleMonitor::wait_idle_exit`). So the test holds an events socket open while it sets up, whatever the machine's load, and lets go of it only once the build runs; then it waits more than twice the limit:

  ```rust
  #[tokio::test]
  async fn a_build_keeps_the_daemon_up_and_its_stop_ends_it() {
      let tmp = tempfile::tempdir().unwrap();
      let setup = container_setup(tmp.path(), &[("FAKE_CLAUDE_FIXTURE", HELLO_TURN)]);
      setup.fake.set("images", "");
      setup.fake.set("hang", "build");
      let (mut daemon, client) =
          start_container_daemon_with(tmp.path(), "daemon", &setup, &["--idle-timeout-secs", "3"]).await;
      let held = client.events(None).await.unwrap_or_else(|e| panic!("events: {e}"));
      want_containers(&client).await;
      let status = client.build_container_image().await.unwrap();
      assert_eq!(status.container_engine.image.unwrap().state, ImageState::Building);
      let build = read_pid(&setup.fake.dir().join("hang.pid")).await;
      drop(held);
      // A sleep, not a wait on a condition: what is shown is that the daemon
      // did NOT leave over more than twice its idle limit, which no event
      // marks (the file's other idle tests do the same).
      tokio::time::sleep(Duration::from_secs(7)).await;
      client.health().await.unwrap_or_else(|e| panic!("the daemon stopped mid-build: {e}"));
      let log = daemon.stop_for_its_whole_log().await;
      wait_until_group_gone(build, PATIENCE).await;
      assert!(log.contains("container image build started"), "{log}");
      assert!(!log.contains("smithagents-agent"), "the image's name was logged");
  }
  ```

  `start_container_daemon_with(tmp, name, setup, extra: &[&str])` is today's `start_container_daemon` with `extra` after `"--docker-bin"` and its file; `start_container_daemon(tmp, name, setup)` becomes `start_container_daemon_with(tmp, name, setup, &[])` (one helper, its callers unchanged). The test's one sleep is kept on purpose, with its comment, as `daemon_process.rs`'s idle tests keep theirs (a reviewer is told so): there is no condition to wait on for a daemon that stays.

- [ ] **Step 2: Run them; they fail** (no route: 404/405; no client function: compile error): `nice -n 10 cargo test -p smithagents-server --features test-util --test api` and `nice -n 10 cargo test -p smithagentsd --test daemon_process a_build_keeps`.

- [ ] **Step 3: Implement.**
  - `ProgramService::build_image`: no engine, or `!engine.settle().await`: `Err(ContainerRefusal::new(ContainerCode::Unavailable, BUILD_NEEDS_CONTAINERS))`. `engine.try_begin_build()` is `None`: `Err(… ImageBuilding, IMAGE_BUILDING)`. `engine.ready_with(BUILT_IMAGE, Duration::ZERO, Duration::ZERO)` fails with a status: drop the ticket, `self.status().await` (the fresh check may have changed what is published), `Err(… Unavailable, status.sentence.unwrap_or_else(|| NOT_RUNNING.to_owned()))`. Ready: `let answer = self.status().await;` (the ticket is held: `building`, published) **before** spawning, then `tasks.spawn` of `engine.build_image(ticket, &ready, &cwd, tasks.child_token())` followed by `this.status().await` (a clone of the service), and `Ok(answer)`.
  - The route: `program_status(&s)?`, then `detached(&s.tasks, …)` of `programs.build_image(&tasks, s.intents.paths().home.clone())` (the scope cloned in), the refusal as `ServiceError::Container(r)` into `ApiError`, the answer `(StatusCode::ACCEPTED, Json(status))`.
  - `ContainerCode::ImageBuilding` at the end of `ALL`, its `code()` and its `status()` 409.
  - The client: `self.fetch_mutation(self.http.post(self.url("/v1/container-image/build"))).await`.
  - `PROTOCOL` = the number on `main` plus one (16 against `5d25950`), which the coordinator sets again after `main` is merged into the branch; its history line: `/// 16: the agent image's build: POST /v1/container-image/build and the error image_building.`
  - `nice -n 10 cargo run -q -p contractgen -- generate`; commit the three files it writes.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-server --lib`; `nice -n 10 cargo test -p smithagents-server --features test-util --test api`; `nice -n 10 cargo test -p smithagents-server --test engine --test programs`; `nice -n 10 cargo test -p smithagents-client --lib`; `nice -n 10 cargo test -p smithagents-core --lib`; `nice -n 10 cargo test -p smithagents-core --tests`; `nice -n 10 cargo test -p smithagentsd --test daemon_process`; `nice -n 10 cargo run -q -p contractgen -- check`; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-server`, `smithagents-client`, `smithagents-core` and `smithagentsd`.

- [ ] **Step 5: Commit:** `feat(server): POST /v1/container-image/build answers at once and builds the agent image in the daemon`.

---

### Task 3: The app reads the programs status

The app learns the programs status at connect and on each `programs_updated`, keeps it beside the agent defaults, and gains the commands that answer with it. Nothing draws it yet (Task 5 does).

**Shared stores:** this task touches `crates/app/src/model.rs`, `crates/app/src/shell_state/domains.rs`, `crates/app/src/shell_state/facade.rs` and `crates/app/src/shell.rs`. E1's sixth plan, when built, reads the same status from `IntentsState::programs` and adds Try again and install to `ProgramCommands`; it does not read the status a second time.

**Files:**
- Create: `crates/app/src/link/programs.rs`
- Create: `crates/app/tests/common/programs.rs`
- Modify: `crates/app/src/link.rs` (`mod programs;` and its `pub use`; `Live.programs_known` and `Commander::programs_known()`, beside `sign_ins_known()`; the connect's joined reads and the order it sends them; `forward`'s fifth `OverviewRead`; the tests module's `short()` and its `forwarded_*` helpers)
- Modify: `crates/app/src/link/sign_ins.rs` (`try_again` ends in a new `tried_again`, which sends its answer as `ProgramsLoaded`; its unit test)
- Modify: `crates/app/src/model.rs` (`Action::ProgramsLoaded`, `Action::ProgramsUnknown`; `ShellModel::programs`)
- Modify: `crates/app/src/shell_state/domains.rs` (`IntentsState::programs`; `seed_from_model`; `apply_action`; `ShellDispatcher` sends both actions to `services.intents`; `ConnectionState::program_commands` and `set_program_commands`, beside its `sign_in_commands` pair)
- Modify: `crates/app/src/shell.rs` (`ShellOptions::program_commands`, handed to the connection and its compat copy as `sign_in_commands` is)
- Modify: `crates/app/src/shell_state/facade.rs` (the compat `ShellState`'s own `program_commands` and `set_program_commands`, beside its `sign_in_commands` pair)
- Modify: `crates/app/tests/common/mod.rs` (`pub mod programs;`)
- Create: `crates/app/tests/link_programs.rs`
- Test: `crates/app/tests/link.rs` (the connect-order test, and the helpers `loads_then_connected` and `loads_then_connected_on`, which read the connect's actions one at a time), `crates/app/tests/intent_link.rs` (its connect reads them one at a time too), `crates/app/tests/link_programs.rs`, `crates/app/tests/architecture_remed.rs`, `crates/app/tests/model.rs`, the tests modules of `crates/app/src/link.rs` and `crates/app/src/link/sign_ins.rs`

**Interfaces:**
- Consumes: the client's `programs()`, `check_programs()` and Task 2's `build_container_image()`; `EventKind::ProgramsUpdated {}`; the link's `LIMITS_READ_TIMEOUT`, `OverviewRead::shared`, `spawn_overview_reread`, `Wake`.
- Produces:
  ```rust
  // crates/app/src/model.rs
  Action::ProgramsLoaded(ProgramsStatus)
  Action::ProgramsUnknown            // the read at connect failed: drops what was kept
  impl ShellModel { pub fn programs(&self) -> Option<&ProgramsStatus> }

  // crates/app/src/shell_state/domains.rs
  impl IntentsState { pub fn programs(&self) -> Option<&ProgramsStatus> }

  // crates/app/src/link/programs.rs
  pub type ProgramAnswer = LocalBoxFuture<'static, Result<ProgramsStatus, LinkError>>;
  /// What Settings asks of the daemon's programs. Each answer is also sent as
  /// `Action::ProgramsLoaded` by the link itself (a fake leaves that to the test).
  pub trait ProgramCommands {
      /// `POST /v1/programs/check`.
      fn check_programs(&self) -> ProgramAnswer;
      /// `POST /v1/container-image/build`.
      fn build_container_image(&self) -> ProgramAnswer;
  }
  impl ProgramCommands for DaemonLink { … }
  pub(super) async fn status_at_connect(limit: Duration,
      read: impl Future<Output = Result<ProgramsStatus, ClientError>>) -> Action;  // ProgramsLoaded or ProgramsUnknown
  pub(super) async fn reread_status(client: Client) -> Option<Action>;         // ProgramsLoaded, or None when the read fails
  /// Marks the status known and sends it as `ProgramsLoaded`; answers it.
  pub(super) async fn sent_answer(tx: &mpsc::Sender<Action>, known: &AtomicBool,
      status: ProgramsStatus) -> ProgramsStatus;

  // crates/app/src/shell.rs
  ShellOptions { pub program_commands: Option<Rc<dyn ProgramCommands>>, .. }
  // crates/app/src/shell_state/domains.rs (and the compat ShellState in facade.rs, the same pair)
  impl ConnectionState { pub fn program_commands(&self) -> Option<&dyn ProgramCommands> }  // the injected one, else the link

  // crates/app/src/link.rs
  impl Commander { fn programs_known(&self) -> Arc<AtomicBool> }   // as sign_ins_known()

  // crates/app/src/link/sign_ins.rs
  /// Try again's end: the edit's answer, then the sign-ins read again as after
  /// every edit, then the programs status it answered sent as
  /// `ProgramsLoaded` and marked known.
  async fn tried_again(
      tx: &mpsc::Sender<Action>,
      limit: Duration,
      edit: impl Future<Output = Result<ProgramsStatus, ClientError>>,
      sign_ins: impl Future<Output = Result<SignInsOverview, ClientError>>,
      sign_ins_known: &AtomicBool,
      programs_known: &AtomicBool,
  ) -> Result<ProgramsStatus, LinkError>;

  // crates/app/tests/common/programs.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ProgramCall { Check, Build }
  #[derive(Default)]
  pub struct FakePrograms { pub calls: RefCell<Vec<ProgramCall>>, /* queued answers */ }
  impl FakePrograms { pub fn queue(&self, answer: Result<ProgramsStatus, LinkError>) }
  /// No programs, git `ok`, the engine in `state` with no version, sentence or image.
  pub fn programs_status(state: EngineState) -> ProgramsStatus;
  ```

- [ ] **Step 1: Write the failing tests.**
  - `crates/app/tests/model.rs` (it stays light: the status is built here, not from `common`), beside `the_sign_ins_overview_is_replaced_and_dropped_and_counts_as_a_change`:
    ```rust
    fn programs_with(engine: EngineState) -> ProgramsStatus {
        let mut status: ProgramsStatus = serde_json::from_value(serde_json::json!({
            "programs": [],
            "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
        }))
        .unwrap_or_else(|e| panic!("a programs status: {e}"));
        status.container_engine.state = engine;
        status
    }

    #[test]
    fn the_programs_status_is_replaced_and_dropped_and_counts_as_a_change() {
        let mut m = ShellModel::new();
        assert!(m.programs().is_none());
        let r0 = m.revision();
        m.apply(Action::ProgramsLoaded(programs_with(EngineState::Unknown)));
        assert_eq!(m.programs(), Some(&programs_with(EngineState::Unknown)));
        assert!(m.revision() > r0);
        let r1 = m.revision();
        m.apply(Action::ProgramsLoaded(programs_with(EngineState::Unknown)));
        assert_eq!(m.revision(), r1, "the same status changes nothing");
        m.apply(Action::ProgramsLoaded(programs_with(EngineState::Ready)));
        assert_eq!(m.programs(), Some(&programs_with(EngineState::Ready)));
        assert!(m.revision() > r1, "another status is a change");
        let r2 = m.revision();
        m.apply(Action::ProgramsUnknown);
        assert!(m.programs().is_none());
        assert!(m.revision() > r2);
        let r3 = m.revision();
        m.apply(Action::ProgramsUnknown);
        assert_eq!(m.revision(), r3, "nothing to drop");
        // the event changes nothing in the model: the link reads the status again
        m.apply(ev(1, EventKind::ProgramsUpdated {}));
        assert_eq!(m.revision(), r3);
    }
    ```
    (imports: `smithagents_core::program::{EngineState, ProgramsStatus}`.)
  - `crates/app/tests/architecture_remed.rs`, beside `sign_ins_state_update_wakes_only_sign_ins_not_agents_or_intents` and with its helpers (`agent`, `open_shell`, `connected_model`, `render_frame`); imports `common::programs::programs_status` and `smithagents_core::program::EngineState`:
    ```rust
    #[gpui_kit::test]
    fn programs_status_update_wakes_intents_state_not_agents(cx: &mut TestAppContext) {
        let (window, shell) = open_shell(cx, connected_model(vec![agent("Mercury")], Vec::new()));
        render_frame(cx, window);
        let (services, agents_pane) =
            shell.read_with(cx, |shell, _| (shell.services().clone(), shell.agents_pane().clone()));
        let intents_state = services.intents.clone();
        let agents_wakes = Rc::new(Cell::new(0usize));
        let intents_wakes = Rc::new(Cell::new(0usize));
        let _subs = cx.update(|cx| {
            let a = agents_wakes.clone();
            let i = intents_wakes.clone();
            vec![
                cx.observe(&agents_pane, move |_, _| a.set(a.get() + 1)),
                cx.observe(&intents_state, move |_, _| i.set(i.get() + 1)),
            ]
        });
        let ready = || Action::ProgramsLoaded(programs_status(EngineState::Ready));

        cx.update(|cx| ShellDispatcher::dispatch(&services, ready(), cx));
        cx.run_until_parked();
        let after_first = intents_wakes.get();
        assert!(after_first > 0, "IntentsState must wake when the status changes");
        cx.update(|cx| ShellDispatcher::dispatch(&services, ready(), cx));
        cx.run_until_parked();
        assert_eq!(intents_wakes.get(), after_first, "the same status twice wakes nothing the second time");
        cx.update(|cx| ShellDispatcher::dispatch(&services, Action::ProgramsUnknown, cx));
        cx.run_until_parked();
        assert!(intents_wakes.get() > after_first, "a dropped status wakes IntentsState");
        cx.update(|cx| assert!(intents_state.read(cx).programs().is_none()));
        assert_eq!(agents_wakes.get(), 0, "AgentsPane must NOT wake when the programs status changes");
    }
    ```
    The agents pane gets no observer of `services.intents` in this plan (Task 6's render reads it, and a redraw is not a notify of the pane), so this test holds after Task 6 too.
  - `crates/app/tests/link.rs`: the connect-order test's list gains `"ProgramsLoaded"` right after `"SignInsLoaded"`, its `kind_of` maps `Action::ProgramsLoaded(_)` to `"ProgramsLoaded"` and `Action::ProgramsUnknown` to `"ProgramsUnknown"`, and its reads of `DaemonHostLoaded` and `DataPathChanged` move from `actions[from + 8]` and `[from + 9]` to `[from + 9]` and `[from + 10]`.
  - The three other places that read the connect's actions one at a time, each gaining one read right after the sign-ins overview's (else each fails, reading `ProgramsLoaded` where it expects `DaemonHostLoaded`):
    - `crates/app/tests/link.rs`, `loads_then_connected`, after its `SignInsLoaded` match:
      ```rust
      assert!(matches!(next(rx, "programs status").await, Action::ProgramsLoaded(_)));
      ```
    - `crates/app/tests/link.rs`, `loads_then_connected_on`, after its loop over the names (the loop is unchanged):
      ```rust
      assert!(matches!(next(rx, "programs status").await, Action::ProgramsLoaded(_)));
      ```
    - `crates/app/tests/intent_link.rs`, after its `shell.next("sign-ins overview")` match:
      ```rust
      assert!(matches!(
          shell.next("programs status").await,
          Action::ProgramsLoaded(_)
      ));
      ```
  - The tests module of `crates/app/src/link/sign_ins.rs`, beside `a_read_after_a_change_marks_the_overview_known_only_when_it_answers` and in its shape (its `overview()`):
    ```rust
    #[tokio::test]
    async fn try_again_reads_the_sign_ins_again_and_sends_the_programs_status_it_answered() {
        let (tx, mut rx) = mpsc::channel(4);
        let limit = Duration::from_millis(20);
        let status: ProgramsStatus = serde_json::from_value(serde_json::json!({
            "programs": [],
            "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
        }))
        .unwrap();
        let (sign_ins_known, programs_known) = (AtomicBool::new(false), AtomicBool::new(false));
        let answered = tried_again(&tx, limit, async { Ok(status.clone()) },
            async { Ok(overview()) }, &sign_ins_known, &programs_known).await;
        assert_eq!(answered.ok(), Some(status.clone()));
        assert_eq!(rx.try_recv().ok(), Some(Action::SignInsLoaded(overview())));
        assert_eq!(rx.try_recv().ok(), Some(Action::ProgramsLoaded(status)));
        assert!(sign_ins_known.load(Ordering::Acquire), "the sign-ins not marked known");
        assert!(programs_known.load(Ordering::Acquire), "the programs status not marked known");
        // A refused Try again sends nothing and marks nothing.
        let (sign_ins_known, programs_known) = (AtomicBool::new(false), AtomicBool::new(false));
        let refused = tried_again(&tx, limit,
            async { Err(ClientError::Api { status: 409, code: "some_code".into(), message: "refused".into() }) },
            async { Ok(overview()) }, &sign_ins_known, &programs_known).await;
        assert!(refused.is_err());
        assert!(rx.try_recv().is_err(), "a refusal sent an action");
        assert!(!sign_ins_known.load(Ordering::Acquire));
        assert!(!programs_known.load(Ordering::Acquire));
    }
    ```
  - Create `crates/app/tests/link_programs.rs`, in `crates/app/tests/link_sign_ins.rs`' shape (its `config_with_bin`, copied):
    ```rust
    #[tokio::test]
    async fn program_commands_need_a_connection() {
        let home = TestHome::new();
        let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
        let (link, _rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("the link: {e}"));
        assert!(matches!(link.check_programs().await, Err(LinkError::NotConnected)));
        assert!(matches!(link.build_container_image().await, Err(LinkError::NotConnected)));
    }

    #[gpui_kit::test]
    fn a_shell_given_program_commands_uses_them(cx: &mut gpui_kit::TestAppContext) {
        let fake = Rc::new(FakePrograms::default());
        fake.queue(Ok(common::programs::programs_status(EngineState::Ready)));
        let (_window, shell) = open_shell_options(cx,
            ShellOptions { program_commands: Some(fake.clone()), ..Default::default() }, (900., 600.));
        let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
        let answer = connection.read_with(cx, |conn, _| conn.program_commands().map(ProgramCommands::check_programs));
        let answer = cx.foreground_executor().block_on(answer.unwrap_or_else(|| panic!("no program commands")));
        assert_eq!(answer.map(|s| s.container_engine.state).ok(), Some(EngineState::Ready));
        assert_eq!(*fake.calls.borrow(), [ProgramCall::Check]);
    }

    #[gpui_kit::test]
    fn a_shell_with_no_link_has_no_program_commands(cx: &mut gpui_kit::TestAppContext) {
        let (_window, shell) = open_shell_options(cx, ShellOptions::default(), (900., 600.));
        let connection = shell.read_with(cx, |shell, _| shell.services().connection.clone());
        assert!(connection.read_with(cx, |conn, _| conn.program_commands().is_none()));
    }
    ```
    (`a_shell_given_sign_in_commands_uses_them` shows how that file awaits a fake's answer; use the same.)
  - The tests module of `crates/app/src/link.rs`, beside the sign-ins' (`forwarded_with_overviews` and `ticked_overviews` gain `programs: OverviewRead<Q>` after `sign_ins`; every existing caller passes `no_overview()`):
    ```rust
    fn programs_event(seq: u64) -> Event {
        Event { seq, at: "2026-12-08T10:00:00Z".parse().unwrap(), kind: EventKind::ProgramsUpdated {} }
    }

    fn empty_programs() -> ProgramsStatus {
        serde_json::from_value(serde_json::json!({
            "programs": [],
            "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
        }))
        .unwrap()
    }

    /// `slow_sign_ins_reread`'s twin: a moment long, counting its calls.
    fn slow_programs_reread(
        calls: &Arc<std::sync::atomic::AtomicUsize>,
    ) -> impl FnMut() -> futures::future::BoxFuture<'static, Option<Action>> + Send + 'static {
        use std::sync::atomic::Ordering;
        let calls = calls.clone();
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some(Action::ProgramsLoaded(empty_programs()))
            }
            .boxed()
        }
    }

    #[tokio::test]
    async fn a_programs_event_reads_the_status_again_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let events = vec![programs_event(1), programs_event(2), programs_event(3)];
        let sent = forwarded_with_overviews(events, true, |_| async { None }, no_overview(),
            no_overview(), OverviewRead::new(slow_programs_reread(&calls), true), 4).await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen[..3], ["event 1", "event 2", "event 3"], "{seen:?}");
        assert_eq!(seen[3], "programs", "{seen:?}");
        let reads = calls.load(Ordering::SeqCst);
        assert!((1..=2).contains(&reads), "{reads} reads for three events in a row");
    }

    #[tokio::test]
    async fn while_the_programs_are_unknown_a_limits_tick_reads_them_again() {
        use crate::model::ShellModel;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let at_connect =
            programs::status_at_connect(Duration::from_millis(20), std::future::pending()).await;
        assert_eq!(at_connect, Action::ProgramsUnknown);
        let calls = Arc::new(AtomicUsize::new(0));
        let reread = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::ProgramsLoaded(empty_programs())))
            }
        };
        let (sent, _) =
            ticked_overviews(4, no_overview(), no_overview(), OverviewRead::new(reread, false)).await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.contains(&"programs".to_owned()), "{seen:?}");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "read again once, then known: {seen:?}");
        let mut model = ShellModel::new();
        model.apply(at_connect);
        assert_eq!(model.programs(), None);
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.programs(), Some(&empty_programs()));
        // Known: the ticks never ask.
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(3, no_overview(), no_overview(), OverviewRead::new(unasked, true)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_program_command_s_answer_is_sent_and_known_to_the_ticks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let known = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::channel(4);
        let answered = programs::sent_answer(&tx, &known, empty_programs()).await;
        assert_eq!(answered, empty_programs());
        assert_eq!(rx.try_recv().ok(), Some(Action::ProgramsLoaded(empty_programs())));
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(3, no_overview(), no_overview(),
            OverviewRead::shared(unasked, Arc::clone(&known))).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    ```
    `short()` gives `"programs"` for `ProgramsLoaded` and `"programs unknown"` for `ProgramsUnknown`.

- [ ] **Step 2: Run them; they fail to compile:** `nice -n 10 cargo test -p smithagents-app --lib link` and `nice -n 10 cargo test -p smithagents-app --test model --test architecture_remed --test link --test link_programs --test intent_link`.

- [ ] **Step 3: Implement.**
  - `link/programs.rs` in `link/sign_ins.rs`'s shape: `status_at_connect` runs `read` within `limit` (`Ok(Ok(s))` is `ProgramsLoaded(s)`, anything else `ProgramsUnknown`, logged at `debug` by kind only); `reread_status` answers `None` on a failure; `DaemonLink`'s two commands run on the link's runtime through `self.cmd.clone().run(…)` and end in `sent_answer` (the connection's `programs_known` flag set, `Action::ProgramsLoaded` sent, the status answered).
  - `link.rs`: `Live` gains `programs_known: Arc<AtomicBool>` (with an accessor on the command runner, as `sign_ins_known()`); `connect_and_forward` joins `programs::status_at_connect(LIMITS_READ_TIMEOUT, …)` with the other three reads and sends its action after the sign-ins' and before `DaemonHostLoaded`; `forward` gains `programs: OverviewRead<Q>` after `sign_ins`, spawned through `spawn_overview_reread("programs", …, |a| matches!(a, Action::ProgramsLoaded(_)))`, marked by `matches!(event.kind, EventKind::ProgramsUpdated {})` and by the limits ticks through `mark_if_unknown`, as the sign-ins' is.
  - `link/sign_ins.rs`: `try_again` takes `self.cmd.sign_ins_known()` and `self.cmd.programs_known()` and runs `tried_again(&tx, LIMITS_READ_TIMEOUT, c.try_again(program), c.sign_ins(), &sign_ins_known, &programs_known)`, whose body is `let status = edit.await?;`, then `send_read(tx, limit, "sign-ins overview", sign_ins, Action::SignInsLoaded, sign_ins_known).await` (what `edited` does today), then `Ok(programs::sent_answer(tx, programs_known, status).await)`. The other edits keep `edited`.
  - `model.rs` and `domains.rs`: the two actions, kept as `secrets` and `sign_ins` are (`Option<ProgramsStatus>`, changed only when different); `IntentsState::seed_from_model` copies it; `ShellDispatcher` routes both to `services.intents` (the arm that sends `AgentDefaultsLoaded` there).
  - `shell.rs`, `facade.rs`: `program_commands` as `sign_in_commands` (field, setter, accessor falling back to the link).
  - `tests/common/programs.rs`: `FakePrograms` answers each call with the next queued answer, else waits for ever, and records `ProgramCall`s; it sends no action.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test model --test architecture_remed --test link --test intent_link --test link_programs --test link_sign_ins --test sign_ins_pane`; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app`.

- [ ] **Step 5: Commit:** `feat(app): read the programs status at connect and on programs_updated`.

---

### Task 4: The Isolation group's view model

Everything the group shows, as pure functions, with no window.

**Files:**
- Create: `crates/app/src/isolation_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod isolation_vm;`)
- Test: `crates/app/tests/isolation_vm.rs`

**Interfaces:**
- Consumes: `AgentDefaults`, `IsolationSettings`, `ContainerSettings` (`DEFAULT_MEMORY_MB` 4096, `DEFAULT_CPUS` 2.0), `Isolation`, `Agent.isolation`, `ProgramsStatus.container_engine`, `ContainerEngineStatus`, `EngineState`, `ImageState`.
- Produces:
  ```rust
  pub const ISOLATION_CAPTION: &str = "Isolation";
  pub const WORKTREE_LABEL: &str = "Worktree";
  pub const CONTAINER_LABEL: &str = "Container";
  pub const ISOLATION_HELP: &str = "A worktree is a folder of its own under this runtime's home. A container runs the agent in Docker on a clone of the repository: it can touch nothing on this computer, starts from what the remote has (not from work here that is not pushed), and delivers a branch for a pull request. Repositories without source control always work in their folder.";
  pub const CHECK_LABEL: &str = "Check";
  pub const ENGINE_NOT_WANTED_TEXT: &str = "Docker is checked only once Container is chosen or an agent runs in a container.";
  pub const ENGINE_NOT_CHECKED_TEXT: &str = "Docker has not been checked yet. Press Check.";
  pub const PROGRAMS_UNREAD_TEXT: &str = "Docker's state could not be read from this runtime.";
  pub const BUILD_IMAGE_LABEL: &str = "Build image";
  pub const BUILD_CONFIRM_TEXT: &str = "Build the agent image? It downloads about a gigabyte and takes a few minutes. Nothing is installed on this computer.";
  pub const OWN_IMAGE_LABEL: &str = "Use my own image";
  pub const OWN_IMAGE_HELP: &str = "It must hold git and claude, a user named agent (uid 1000) and the folders /work and /home/agent.";
  pub const SAVE_LABEL: &str = "Save";
  pub const MEMORY_LABEL: &str = "Memory (MB)";
  pub const CPUS_LABEL: &str = "CPUs";
  pub const CONTAINER_LIMITS_HELP: &str = "Each container gets at most this much.";
  pub const DELIVERY_NOTE: &str = "Delivering needs a token for the repository's host in secrets.toml, under [container_git] (its host, github.com unless the table names another, is the one host it is given to). The agent never holds it.";
  pub const MEMORY_CHOICES_MB: [u32; 7] = [512, 1024, 2048, 4096, 8192, 16384, 32768];
  pub const CPU_CHOICES: [f32; 6] = [0.5, 1.0, 2.0, 4.0, 8.0, 16.0];

  #[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum EngineMark { Ready, Warning, Unknown }
  #[derive(Debug, Clone, PartialEq, Eq)] pub struct EngineLineVm { pub text: String, pub mark: EngineMark, pub check: bool }
  #[derive(Debug, Clone, PartialEq, Eq)] pub struct ImageRowVm { pub text: String, pub build: bool }
  #[derive(Debug, Clone, PartialEq)] pub struct IsolationGroupVm {
      pub selected: Isolation, pub engine: EngineLineVm, pub image: Option<ImageRowVm>,
      pub own_image: String, pub memory_mb: u32, pub memory_choices: Vec<u32>,
      pub cpus: f32, pub cpu_choices: Vec<f32>,
  }
  #[derive(Debug, Clone, PartialEq)] pub enum IsolationChange { Default(Isolation), Image(Option<String>), MemoryMb(u32), Cpus(f32) }

  pub fn engine_wanted<'a>(defaults: &AgentDefaults, agents: impl IntoIterator<Item = &'a Agent>) -> bool;
  pub fn engine_line(status: Option<&ProgramsStatus>, wanted: bool) -> EngineLineVm;
  pub fn image_row(engine: &ContainerEngineStatus, own_image: Option<&str>) -> Option<ImageRowVm>;
  pub fn memory_choices(current: u32) -> Vec<u32>;      // MEMORY_CHOICES_MB with `current`, sorted, once
  pub fn cpu_choices(current: f32) -> Vec<f32>;         // CPU_CHOICES with `current`, sorted, once
  pub fn memory_label(mb: u32) -> String;               // "4096 MB"
  pub fn cpus_label(cpus: f32) -> String;               // "1 CPU", "2 CPUs", "0.5 CPUs"
  pub fn own_image_input(text: &str) -> Option<String>; // trimmed; empty is None
  pub fn with_isolation_change(stored: &AgentDefaults, change: &IsolationChange) -> AgentDefaults;
  pub fn isolation_group<'a>(defaults: &AgentDefaults, status: Option<&ProgramsStatus>,
      agents: impl IntoIterator<Item = &'a Agent>) -> IsolationGroupVm;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/isolation_vm.rs` (helpers `defaults(default: Isolation, image: Option<&str>) -> AgentDefaults`, `engine(state, version, sentence, image: Option<ImageStatus>) -> ProgramsStatus`, which is Task 3's `common::programs::programs_status(state)` with `container_engine` set to `ContainerEngineStatus { state, version, sentence, image, ..ContainerEngineStatus::default() }` (`ProgramsStatus` has no `Default`; `ContainerEngineStatus` has), and `common::ui::agent(name)` with `isolation` set; the builder writes these helpers, each a function of the test file returning its value):

  ```rust
  #[test]
  fn an_engine_not_wanted_offers_no_check() {
      let status = engine(EngineState::Unknown, None, None, None);
      assert_eq!(engine_line(Some(&status), false),
          EngineLineVm { text: ENGINE_NOT_WANTED_TEXT.into(), mark: EngineMark::Unknown, check: false });
      assert_eq!(engine_line(Some(&status), true),
          EngineLineVm { text: ENGINE_NOT_CHECKED_TEXT.into(), mark: EngineMark::Unknown, check: true });
      assert_eq!(engine_line(None, false),
          EngineLineVm { text: PROGRAMS_UNREAD_TEXT.into(), mark: EngineMark::Unknown, check: true });
  }

  #[test]
  fn each_state_of_the_engine_is_its_sentence_with_its_mark() {
      let ready = engine(EngineState::Ready, Some("27.3.1"), None, None);
      assert_eq!(engine_line(Some(&ready), true),
          EngineLineVm { text: "Docker 27.3.1 is ready.".into(), mark: EngineMark::Ready, check: true });
      for (state, sentence) in [
          (EngineState::NotInstalled, "Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check."),
          (EngineState::NotRunning, "Docker is installed but not running. Start it, then press Check."),
          (EngineState::TooOld, "Docker 19.3.0 is older than SmithAgents needs (20.10 or later)."),
      ] {
          let status = engine(state, None, Some(sentence), None);
          assert_eq!(engine_line(Some(&status), true),
              EngineLineVm { text: sentence.into(), mark: EngineMark::Warning, check: true });
      }
  }

  #[test]
  fn the_built_image_s_row_in_each_state() {
      let row = |state, sentence: Option<&str>| image_row(&engine(EngineState::Ready, Some("27.3.1"), None,
          Some(ImageStatus { name: "smithagents-agent:1".into(), state, sentence: sentence.map(Into::into) }))
          .container_engine, None);
      assert_eq!(row(ImageState::Present, None), Some(ImageRowVm { text: "smithagents-agent:1 is built.".into(), build: false }));
      assert_eq!(row(ImageState::Missing, Some("The image smithagents-agent:1 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.")),
          Some(ImageRowVm { text: "smithagents-agent:1 is not built yet.".into(), build: true }));
      assert_eq!(row(ImageState::Building, None), Some(ImageRowVm { text: "Building smithagents-agent:1…".into(), build: false }));
      assert_eq!(row(ImageState::Failed, Some("The image build failed: E: no space")),
          Some(ImageRowVm { text: "The image build failed: E: no space".into(), build: true }));
  }

  #[test]
  fn an_image_of_the_owner_s_offers_no_build() {
      let status = |state, sentence: Option<&str>| engine(EngineState::Ready, Some("27.3.1"), None,
          Some(ImageStatus { name: "octo/agent:2".into(), state, sentence: sentence.map(Into::into) })).container_engine;
      assert_eq!(image_row(&status(ImageState::Present, None), Some("octo/agent:2")),
          Some(ImageRowVm { text: "octo/agent:2 is on this runtime.".into(), build: false }));
      let missing = "The image octo/agent:2 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.";
      assert_eq!(image_row(&status(ImageState::Missing, Some(missing)), Some("octo/agent:2")),
          Some(ImageRowVm { text: missing.into(), build: false }));
      assert_eq!(image_row(&engine(EngineState::NotRunning, None, Some("x"), None).container_engine, None), None,
          "no row while the engine is not ready");
  }

  #[test]
  fn the_engine_is_wanted_by_the_default_or_an_open_container_agent() {
      let mercury = Agent { isolation: Isolation::Container, ..agent("Mercury") };
      let venus = agent("Venus");   // a worktree agent
      assert!(engine_wanted(&defaults(Isolation::Container, None), []));
      assert!(engine_wanted(&defaults(Isolation::Worktree, None), [&mercury]));
      assert!(!engine_wanted(&defaults(Isolation::Worktree, None), [&venus]));
  }

  #[test]
  fn a_change_keeps_every_other_member_of_the_record() {
      let mut stored = defaults(Isolation::Worktree, None);
      stored.queue_limit = Some(3);
      stored.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
      let changed = with_isolation_change(&stored, &IsolationChange::Default(Isolation::Container));
      assert_eq!(changed.isolation.default, Isolation::Container);
      assert_eq!(AgentDefaults { isolation: IsolationSettings { default: Isolation::Worktree, ..changed.isolation.clone() }, ..changed },
          stored, "only the default changed");
      let image = with_isolation_change(&stored, &IsolationChange::Image(own_image_input("  octo/agent:2 ")));
      assert_eq!(image.isolation.container.image.as_deref(), Some("octo/agent:2"));
      assert_eq!(with_isolation_change(&image, &IsolationChange::Image(own_image_input("   "))).isolation.container.image, None);
  }

  #[test]
  fn the_menus_always_hold_the_stored_value() {
      assert_eq!(memory_choices(4096), MEMORY_CHOICES_MB.to_vec());
      assert_eq!(memory_choices(3000), vec![512, 1024, 2048, 3000, 4096, 8192, 16384, 32768]);
      assert_eq!(cpu_choices(3.0), vec![0.5, 1.0, 2.0, 3.0, 4.0, 8.0, 16.0]);
      assert_eq!((memory_label(4096), cpus_label(1.0), cpus_label(2.0), cpus_label(0.5)),
          ("4096 MB".into(), "1 CPU".into(), "2 CPUs".into(), "0.5 CPUs".into()));
  }
  ```

  (`SandboxKind` and `SandboxSettings.default` are `crates/core/src/sandbox.rs`'s.)

- [ ] **Step 2: Run them; they fail to compile:** `nice -n 10 cargo test -p smithagents-app --test isolation_vm`.

- [ ] **Step 3: Implement** `isolation_vm.rs`. `engine_line`: `None` gives `PROGRAMS_UNREAD_TEXT` with Check; `Unknown` gives `ENGINE_NOT_WANTED_TEXT` without Check, or `ENGINE_NOT_CHECKED_TEXT` with it when `wanted`; `Ready` gives `format!("Docker {version} is ready.")` (the version as the daemon sent it); any other state its `sentence` (an absent one: `PROGRAMS_UNREAD_TEXT`) with `Warning`. `image_row`: `None` unless `state == Ready` and `image` is `Some`; with `own_image` set (`Some`), `{name} is on this runtime.` when present, else the image's sentence (else `format!("The image {name} is not on this runtime.")`), never `build`; with none, the four rows of the test. `with_isolation_change` clones `stored` and replaces the one member. `isolation_group` puts them together, `selected` the stored default, `own_image` the stored name or `""`.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test isolation_vm --test vocabulary`; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app`.

- [ ] **Step 5: Commit:** `feat(app): the Isolation group's view model`.

---

### Task 5: Settings' Isolation group

The group drawn in "Agent defaults", after "Agents working at once": the radio, the engine's line and Check, the image row with Build image and its confirmation, the image field, the two menus and the note, each saving the whole record through `DefaultsCoordinator`.

**Shared stores:** reads `IntentsState` (defaults and programs) and `WorkspaceAgentsState` (the open agents); writes through `DefaultsCoordinator` and `ConnectionState::program_commands`.

**Files:**
- Create: `crates/app/src/views/settings/isolation.rs`
- Modify: `crates/app/src/views/settings/agent_defaults.rs` (`DefaultsControl::{Isolation, ContainerImage, ContainerMemory, ContainerCpus}` and their error ids; `AgentDefaultsSection::new` takes the group's entity and draws it after the queue limit's help, re-rendering when it notifies; `DefaultsCoordinator`'s two `debug` lines log the control and whether an image is named, never the whole record)
- Modify: `crates/app/src/views/settings/mod.rs` (`mod isolation;`, its `pub use` of the ids; `SettingsPane::new` builds the group with `&services` and the coordinator before the section)
- Test: `crates/app/tests/agent_defaults.rs`

**Interfaces:**
- Consumes: Task 4's view model; Task 3's `IntentsState::programs` and `ProgramCommands`; `DefaultsCoordinator::{busy, stored_defaults, set_defaults}`; `radio_group`'s `OptionVm` and arrow keys; `overlay::open_alert_dialog` (as `close.rs` uses it); `intent_error_text` (`intent_vm.rs`, as `DefaultsCoordinator` uses it).
- Produces (ids, all `pub` and re-exported from `views::settings`):
  ```rust
  pub const ISOLATION_GROUP_ID: &str = "isolation-group";           // the radio group, labelled ISOLATION_CAPTION
  pub fn isolation_option_id(isolation: Isolation) -> ElementId;     // "isolation-worktree", "isolation-container"
  pub const ISOLATION_HELP_ID: &str = "isolation-help";
  pub const ISOLATION_ERROR_ID: &str = "isolation-error";
  pub const ENGINE_LINE_ID: &str = "engine-line";
  pub const ENGINE_CHECK_ID: &str = "engine-check";
  pub const ENGINE_ERROR_ID: &str = "engine-error";
  pub const IMAGE_ROW_ID: &str = "image-row";
  pub const BUILD_IMAGE_ID: &str = "build-image";
  pub const CONFIRM_BUILD_ID: &str = "confirm-build-image";
  pub const CANCEL_BUILD_ID: &str = "cancel-build-image";
  pub const BUILD_DESCRIPTION_ID: &str = "build-image-description";
  pub const IMAGE_ERROR_ID: &str = "image-error";
  pub const OWN_IMAGE_ID: &str = "own-image";
  pub const OWN_IMAGE_SAVE_ID: &str = "own-image-save";
  pub const OWN_IMAGE_ERROR_ID: &str = "container-image-error";
  pub const MEMORY_ID: &str = "container-memory";
  pub fn memory_item_id(mb: u32) -> ElementId;                        // "container-memory-<mb>"
  pub const MEMORY_ERROR_ID: &str = "container-memory-error";
  pub const CPUS_ID: &str = "container-cpus";
  pub fn cpus_item_id(cpus: f32) -> ElementId;                        // "container-cpus-<cpus>"
  pub const CPUS_ERROR_ID: &str = "container-cpus-error";
  pub const DELIVERY_NOTE_ID: &str = "delivery-note";
  pub struct IsolationGroup { /* services, coordinator, image input, check and build slots, errors */ }
  impl IsolationGroup {
      pub(super) fn new(services: &ShellServices, coordinator: Entity<DefaultsCoordinator>,
          window: &mut Window, cx: &mut Context<Self>) -> Self;
  }
  ```

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/agent_defaults.rs`. They use the file's `Opened`, `frame`, `with_window`, `click`, `label_of`, `is_shown`, `disabled`, `calls` and `store`, Task 3's `common::programs::{FakePrograms, ProgramCall, programs_status}`, and these helpers the builder adds to the file:
  ```rust
  /// The defaults with `isolation` the default and nothing else changed.
  fn isolated(isolation: Isolation) -> AgentDefaults {
      let mut defaults = AgentDefaults::default();
      defaults.isolation.default = isolation;
      defaults
  }

  /// The programs status with the engine in `state` (version 27.3.1 when ready), its
  /// `sentence`, and SmithAgents' image in `image`.
  fn engine(state: EngineState, sentence: Option<&str>, image: Option<ImageState>) -> ProgramsStatus {
      let mut status = programs_status(state);
      status.container_engine.version = (state == EngineState::Ready).then(|| "27.3.1".to_owned());
      status.container_engine.sentence = sentence.map(Into::into);
      status.container_engine.image =
          image.map(|state| ImageStatus { name: "smithagents-agent:1".into(), state, sentence: None });
      status
  }

  /// `open_at`'s shell at `NOW`, with `defaults` and `programs` (or none) loaded and
  /// `FakePrograms` for its program commands.
  fn open_isolation(
      cx: &mut TestAppContext,
      defaults: AgentDefaults,
      programs: Option<ProgramsStatus>,
  ) -> (Opened, Rc<FakePrograms>) {
      let fake = Rc::new(FakeIntents::default());
      let fake_programs = Rc::new(FakePrograms::default());
      let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
      let mut model = model_with(vec![], vec![], vec![]);
      model.apply(Action::AgentDefaultsLoaded(defaults));
      if let Some(status) = programs {
          model.apply(Action::ProgramsLoaded(status));
      }
      let (window, shell) = open_shell_options(
          cx,
          ShellOptions {
              model,
              intent_commands: Some(fake.clone()),
              program_commands: Some(fake_programs.clone()),
              app_state: Some(smithagents_app::app_state::AppStateStore::new(home.path())),
              clock: Some(fixed_clock(NOW)),
              ..Default::default()
          },
          (1200., 2000.),   // `open_at`'s size: if Step 4 shows a limit no longer clicked, raise both
      );
      let state = shell.read_with(cx, |shell, _| shell.state().clone());
      frame(cx, window);
      (Opened { window, state, fake, home }, fake_programs)
  }

  /// Whether the option labelled `label` of the radio group `group` is chosen.
  fn checked(cx: &mut TestAppContext, window: WindowHandle<Root>, group: &'static str, label: &str) -> bool {
      with_window(cx, window, |window, _| {
          window.within(group).find_by_label(label).checked() == Some(true)
      })
  }

  /// Clicks the field `id`, which gives it the focus, and types `typed`.
  fn type_into(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>, typed: &str) {
      let id = id.into();
      with_window(cx, window, |window, cx| {
          window.click(id, cx);
          window.input(typed, cx);
      });
      frame(cx, window);
  }

  /// Opens the menu `menu` and picks `item`, as `choose_limit` does.
  fn pick(cx: &mut TestAppContext, window: WindowHandle<Root>, menu: &'static str, item: ElementId) {
      click(cx, window, menu);
      with_window(cx, window, |window, cx| window.within("popup-menu").click(item, cx));
      frame(cx, window);
  }

  fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
      opened.state.update(cx, |state, cx| state.dispatch(action, cx));
      frame(cx, opened.window);
  }
  ```
  (`checked` is `crates/app/tests/settings_pane.rs`' and `type_into` is `crates/app/tests/action_form.rs`'; no helper calls `unwrap` or `expect`.)

  ```rust
  #[gpui_kit::test]
  fn the_isolation_group_shows_worktree_first_with_the_design_s_help(cx: &mut TestAppContext) {
      let (opened, _programs) =
          open_isolation(cx, AgentDefaults::default(), Some(programs_status(EngineState::Unknown)));
      let window = opened.window;
      assert!(checked(cx, window, ISOLATION_GROUP_ID, WORKTREE_LABEL));
      assert!(!checked(cx, window, ISOLATION_GROUP_ID, CONTAINER_LABEL));
      assert_eq!(label_of(cx, window, ISOLATION_HELP_ID).as_deref(), Some(ISOLATION_HELP));
      assert_eq!(label_of(cx, window, DELIVERY_NOTE_ID).as_deref(), Some(DELIVERY_NOTE));
      assert_eq!(label_of(cx, window, MEMORY_ID).as_deref(), Some("4096 MB"));
      assert_eq!(label_of(cx, window, CPUS_ID).as_deref(), Some("2 CPUs"));
      assert_eq!(label_of(cx, window, ENGINE_LINE_ID).as_deref(), Some(ENGINE_NOT_WANTED_TEXT));
      assert!(!is_shown(cx, window, ENGINE_CHECK_ID), "nothing wants Docker: no Check");
      assert!(!is_shown(cx, window, IMAGE_ROW_ID));
  }

  #[gpui_kit::test]
  fn choosing_container_saves_the_whole_record_with_it(cx: &mut TestAppContext) {
      let mut stored = AgentDefaults { queue_limit: Some(3), ..AgentDefaults::default() };
      stored.limits.memory_min_free_gb = Some(8);
      stored.isolation.container.memory_mb = 8192;
      let (opened, _programs) = open_isolation(cx, stored.clone(), None);
      click(cx, opened.window, isolation_option_id(Isolation::Container));
      let mut sent = stored;
      sent.isolation.default = Isolation::Container;
      assert_eq!(calls(&opened), [IntentCall::SetDefaults(sent)]);
  }

  #[gpui_kit::test]
  fn a_refused_isolation_says_why_under_the_radio(cx: &mut TestAppContext) {
      let (opened, _programs) = open_isolation(cx, AgentDefaults::default(), None);
      let window = opened.window;
      opened.fake.queue(Err(FakeIntents::api_error(
          400, "invalid_isolation_settings", "the isolation settings are not valid")));
      click(cx, window, isolation_option_id(Isolation::Container));
      assert_eq!(label_of(cx, window, ISOLATION_ERROR_ID).as_deref(),
          Some("The isolation settings are not valid"));
      assert!(checked(cx, window, ISOLATION_GROUP_ID, WORKTREE_LABEL), "the stored choice stays");
  }

  #[gpui_kit::test]
  fn check_asks_the_daemon_and_its_error_shows_under_the_line(cx: &mut TestAppContext) {
      let (opened, programs) = open_isolation(
          cx, isolated(Isolation::Container), Some(programs_status(EngineState::Unknown)));
      let window = opened.window;
      assert_eq!(label_of(cx, window, ENGINE_LINE_ID).as_deref(), Some(ENGINE_NOT_CHECKED_TEXT));
      programs.queue(Err(FakeIntents::api_error(
          503, "programs_unavailable", "the programs' status cannot be read on this runtime")));
      click(cx, window, ENGINE_CHECK_ID);
      assert_eq!(*programs.calls.borrow(), [ProgramCall::Check]);
      assert_eq!(label_of(cx, window, ENGINE_ERROR_ID).as_deref(),
          Some("The programs' status cannot be read on this runtime"));
      // An answer reaches the view as the link sends it.
      dispatch(cx, &opened,
          Action::ProgramsLoaded(engine(EngineState::Ready, None, Some(ImageState::Present))));
      assert_eq!(label_of(cx, window, ENGINE_LINE_ID).as_deref(), Some("Docker 27.3.1 is ready."));
      assert_eq!(label_of(cx, window, IMAGE_ROW_ID).as_deref(), Some("smithagents-agent:1 is built."));
      assert!(!is_shown(cx, window, BUILD_IMAGE_ID));
  }

  #[gpui_kit::test]
  fn build_image_asks_first_and_cancel_builds_nothing(cx: &mut TestAppContext) {
      let (opened, programs) = open_isolation(cx, isolated(Isolation::Container),
          Some(engine(EngineState::Ready, None, Some(ImageState::Missing))));
      let window = opened.window;
      assert_eq!(label_of(cx, window, IMAGE_ROW_ID).as_deref(),
          Some("smithagents-agent:1 is not built yet."));
      click(cx, window, BUILD_IMAGE_ID);
      with_window(cx, window, |window, cx| {
          assert!(window.has_active_dialog(cx), "a question first");
          assert_eq!(window.find(BUILD_DESCRIPTION_ID).value(), Some(BUILD_CONFIRM_TEXT));
          assert_eq!(window.find(CANCEL_BUILD_ID).focused(), Some(true), "Cancel is the default");
          window.press("enter", cx);
      });
      frame(cx, window);
      click(cx, window, BUILD_IMAGE_ID);
      click(cx, window, CANCEL_BUILD_ID);
      assert!(programs.calls.borrow().is_empty(), "Enter and Cancel build nothing");
      click(cx, window, BUILD_IMAGE_ID);
      click(cx, window, CONFIRM_BUILD_ID);
      assert_eq!(*programs.calls.borrow(), [ProgramCall::Build]);
      dispatch(cx, &opened,
          Action::ProgramsLoaded(engine(EngineState::Ready, None, Some(ImageState::Building))));
      assert_eq!(label_of(cx, window, IMAGE_ROW_ID).as_deref(), Some("Building smithagents-agent:1…"));
      assert!(!is_shown(cx, window, BUILD_IMAGE_ID));
  }

  #[gpui_kit::test]
  fn docker_not_running_shows_its_sentence_and_no_image_row(cx: &mut TestAppContext) {
      let sentence = "Docker is installed but not running. Start it, then press Check.";
      let (opened, _programs) = open_isolation(cx, isolated(Isolation::Container),
          Some(engine(EngineState::NotRunning, Some(sentence), None)));
      let window = opened.window;
      assert_eq!(label_of(cx, window, ENGINE_LINE_ID).as_deref(), Some(sentence));
      assert!(is_shown(cx, window, ENGINE_CHECK_ID));
      assert!(!is_shown(cx, window, IMAGE_ROW_ID));
      assert!(!is_shown(cx, window, BUILD_IMAGE_ID));
  }

  #[gpui_kit::test]
  fn the_own_image_field_saves_a_name_and_empty_clears_it(cx: &mut TestAppContext) {
      let (opened, _programs) = open_isolation(cx, isolated(Isolation::Container), None);
      let window = opened.window;
      type_into(cx, window, OWN_IMAGE_ID, "  octo/agent:2 ");
      click(cx, window, OWN_IMAGE_SAVE_ID);
      let mut named = isolated(Isolation::Container);
      named.isolation.container.image = Some("octo/agent:2".into());
      assert_eq!(calls(&opened), [IntentCall::SetDefaults(named.clone())]);
      store(cx, &opened, named);
      with_window(cx, window, |window, cx| {
          window.click(OWN_IMAGE_ID, cx);
          window.press("cmd-a", cx);
          window.press("backspace", cx);
      });
      frame(cx, window);
      click(cx, window, OWN_IMAGE_SAVE_ID);
      assert_eq!(calls(&opened)[1], IntentCall::SetDefaults(isolated(Isolation::Container)),
          "an empty field is the built image");
  }

  #[gpui_kit::test]
  fn a_refused_image_name_says_why_under_the_field(cx: &mut TestAppContext) {
      let (opened, _programs) = open_isolation(cx, isolated(Isolation::Container), None);
      let window = opened.window;
      opened.fake.queue(Err(FakeIntents::api_error(
          400, "invalid_isolation_settings", "the image name is not one Docker accepts")));
      type_into(cx, window, OWN_IMAGE_ID, "Octo Agent");
      click(cx, window, OWN_IMAGE_SAVE_ID);
      assert_eq!(label_of(cx, window, OWN_IMAGE_ERROR_ID).as_deref(),
          Some("The image name is not one Docker accepts"));
  }

  #[gpui_kit::test]
  fn memory_and_cpus_are_menus_that_save_the_record_one_change_at_a_time(cx: &mut TestAppContext) {
      let (opened, _programs) = open_isolation(cx, isolated(Isolation::Container), None);
      let window = opened.window;
      pick(cx, window, MEMORY_ID, memory_item_id(8192));
      let mut more = isolated(Isolation::Container);
      more.isolation.container.memory_mb = 8192;
      assert_eq!(calls(&opened), [IntentCall::SetDefaults(more.clone())]);
      assert!(disabled(cx, window, CPUS_ID), "one change at a time");
      store(cx, &opened, more.clone());
      assert_eq!(label_of(cx, window, MEMORY_ID).as_deref(), Some("8192 MB"));
      pick(cx, window, CPUS_ID, cpus_item_id(4.0));
      let mut faster = more;
      faster.isolation.container.cpus = 4.0;
      assert_eq!(calls(&opened)[1], IntentCall::SetDefaults(faster));
  }
  ```

- [ ] **Step 2: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test agent_defaults`.

- [ ] **Step 3: Implement.** `IsolationGroup` observes `services.intents` and `services.agents` and re-renders; `render` builds `isolation_group(defaults, intents.programs(), agents.agents())` and draws, in order: the caption `ISOLATION_CAPTION`; the radio (`Worktree`, `Container`) with `ISOLATION_HELP` under it and its error line; the engine line with its mark (the theme's success, warning or muted color) and `CHECK_LABEL` when `check`; the image row with `BUILD_IMAGE_LABEL` when `build`, and its error line; `OWN_IMAGE_LABEL` with an `InputState` (prefilled with `own_image`) and `SAVE_LABEL`, `OWN_IMAGE_HELP` under it; `MEMORY_LABEL` and `CPUS_LABEL` as `PopupMenu` buttons (as the queue limit's), `CONTAINER_LIMITS_HELP` under them; `DELIVERY_NOTE`. Each save is `coordinator.set_defaults(control, with_isolation_change(&stored, &change), …)`. Check and Build each run in a `CommandSlot` of the group with the shell's command timeout; an error is `intent_error_text(&e)`, as the rest of the group's are (the radio's and the fields' come from `DefaultsCoordinator`, which uses it: one style of error in the group), a time-out `DAEMON_SILENT_TEXT`; their answers reach the view through `ProgramsLoaded`, which the link sends. The Build confirmation: `open_alert_dialog` with the title `BUILD_IMAGE_LABEL`, the description `BUILD_CONFIRM_TEXT`, Cancel focused on its first build (Enter dismisses, as the close question's), and the primary button `BUILD_IMAGE_LABEL`. While the section has no defaults, the controls are disabled with `UNAVAILABLE_LABEL`, as the queue limit's are. `DefaultsCoordinator::set_defaults` logs `tracing::debug!(?control, image = defaults.isolation.container.image.is_some(), "setting the agent defaults")` and its answer `tracing::debug!(?control, image = stored.isolation.container.image.is_some(), "agent defaults stored")`, in place of `?defaults` and `?stored`: an image of the owner's can name a private registry, and the log holds no image name.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test agent_defaults --test settings_pane --test settings --test vocabulary`. The group adds about ten rows above Limits inside the `(1200., 2000.)` window `agent_defaults.rs`'s `open_at` chose so that every limit can be clicked: if an existing limit test now fails to click, raise the height in both `open_at` and `open_isolation`, and say so in the report; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app`.

- [ ] **Step 5: Commit:** `feat(app): Settings' Isolation group: worktree or container, Docker's state, the agent image and a container's limits`.

---

### Task 6: New agent's entries, and the agent commands a container agent needs

The picker offers `<name> in a container` (or `<name> in a worktree` under a `container` default) as the design's rule says; the create sends the choice and waits as long as a clone may take. The three commands Tasks 7 and 8 use join `AgentCommands` here, so their fakes change once.

**Shared stores:** reads `IntentsState` (defaults, programs); `crates/app/src/link.rs`'s `AgentCommands`.

**Shared:** `crates/server/src/engine/call.rs`, `crates/server/src/service/containers.rs`, `crates/core/src/agent.rs`, `crates/client/src/api/mod.rs` and `crates/client/src/api/agents.rs` with `feat/hosts-through-plugins`. `LONG_OP_TOTAL_TIMEOUT`'s doc is rewritten by both branches: the merge is by hand and keeps both lists (A3's `clone_repo` and its sentence; this task's two functions and its sentence that every create is bounded by it); `agents.rs` merges by separate hunks. On `main`, `engine/call.rs`'s `CLONE_TIMEOUT` has one user, the container's clone in `service/containers.rs`: this task makes that call read core's `CONTAINER_CLONE_TIMEOUT` by name and deletes `CLONE_TIMEOUT` from `call.rs` (no user is left; nothing is defined from it). A3 moves `CLONE_TIMEOUT` into `crates/server/src/git/credential.rs` for its own clones; at whichever merge comes second that constant stays A3's, with its value and doc, and the container's call keeps core's constant (the coordinator's, at the merge; see "Files shared" for A3's users of it and the `use` line that drops it).

**Files:**
- Modify: `crates/core/src/agent.rs` (`CONTAINER_CLONE_TIMEOUT`, after `DeliverAnswer`)
- Modify: `crates/server/src/engine/call.rs` (delete `CLONE_TIMEOUT` and its doc line)
- Modify: `crates/server/src/service/containers.rs` (the container's clone, `one_shot(…, CLONE_TIMEOUT)`, passes `CONTAINER_CLONE_TIMEOUT`, imported from `smithagents_core::agent`; `CLONE_TIMEOUT` leaves its `use crate::engine::call::{…}` list; its `use smithagents_core::agent::{…}` gains `CONTAINER_CLONE_TIMEOUT`)
- Modify: `crates/app/src/view_models.rs` (`CONTAINER_COMMAND_TIMEOUT`, `isolation_offer`, `new_agent_plan_offering`, `NewAgentEntryVm`, `new_agent_entries`, `create_wait`; `new_agent_plan` becomes `new_agent_plan_offering(…, None)`)
- Modify: `crates/app/src/views/agents/new_agent.rs` (`on_new_agent`, `new_agent_button` and `picker_menu` take the entries; `pick_repo(repo, isolation)`; `start_create(repo, isolation)` waits `create_wait`)
- Modify: `crates/app/src/views/agents/mod.rs` (`AgentsPane::render` builds the plan and the entries from `services.intents` and hands them to `new_agent_button`; no new observer)
- Modify: `crates/app/src/link.rs` (`AgentCommands::create_agent` takes `isolation`; `close_agent_discarding`, `deliver_agent`; `DaemonLink::{create_agent_isolated, close_agent_discarding, deliver_agent}`)
- Modify: `crates/client/src/api/agents.rs` (`create_agent_with` and `deliver_agent` through `fetch_long_op`)
- Modify: `crates/client/src/api/mod.rs` (`LONG_OP_TOTAL_TIMEOUT`'s doc)
- Create: `crates/client/tests/slow_answers.rs`
- Modify (fakes): `crates/app/tests/agents_pane.rs`, `crates/app/tests/status_bar.rs`, `crates/app/tests/settings_pane.rs`
- Test: `crates/app/tests/view_models.rs`, `crates/app/tests/agents_pane.rs`, `crates/client/tests/slow_answers.rs`

**Interfaces:**
- Consumes: `CreateAgentRequest { repo_id, base, program, isolation, sandbox }`; the client's `create_agent_with`, `close_agent_discarding`, `deliver_agent`; `Repo.source_control`; Task 3's `IntentsState::programs`.
- Produces:
  ```rust
  // crates/core/src/agent.rs
  /// The time the daemon gives the clone of a container agent's repository. The app waits
  /// a minute more for a create in a container.
  pub const CONTAINER_CLONE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

  // crates/server/src/engine/call.rs: `CLONE_TIMEOUT` is deleted.

  // crates/app/src/view_models.rs
  /// How long the app waits for a create in a container and for a Deliver: the daemon's
  /// clone, and a minute more (a push has less).
  pub const CONTAINER_COMMAND_TIMEOUT: Duration =
      CONTAINER_CLONE_TIMEOUT.saturating_add(Duration::from_secs(60));
  /// The isolation New agent offers beside the runtime's default for a repository with source
  /// control: `Worktree` under a `container` default; `Container` when the engine is not `unknown`.
  pub fn isolation_offer(defaults: Option<&AgentDefaults>, engine: Option<&ContainerEngineStatus>) -> Option<Isolation>;
  pub fn new_agent_plan_offering(repos: &[Repo], last_used: Option<RepoId>, offer: Option<Isolation>) -> NewAgentPlan;
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct NewAgentEntryVm { pub repo: RepoId, pub title: String, pub path: String,
      pub isolation: Option<Isolation>, pub preselected: bool }
  pub fn new_agent_entries(repos: &[Repo], order: &[RepoId], preselected: RepoId, offer: Option<Isolation>) -> Vec<NewAgentEntryVm>;
  /// How long New agent waits for a create: `CONTAINER_COMMAND_TIMEOUT` when the agent will be
  /// in a container (the isolation sent, else the stored default, and only in a repository with
  /// source control: a plain repository's agent works in its folder); else `command_timeout`.
  pub fn create_wait(isolation: Option<Isolation>, has_source_control: bool,
      defaults: Option<&AgentDefaults>, command_timeout: Duration) -> Duration;

  // crates/app/src/link.rs
  pub trait AgentCommands {
      fn create_agent(&self, repo_id: RepoId, isolation: Option<Isolation>) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
      fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>>;
      /// Closes `id`, discarding a container agent's work that was not delivered.
      fn close_agent_discarding(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>>;
      /// Pushes a container agent's branch (`POST /v1/agents/{id}/deliver`).
      fn deliver_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>>;
      fn add_repo(…); fn set_source_control(…);   // unchanged
  }
  impl DaemonLink {
      pub fn create_agent_isolated(&self, repo_id: RepoId, isolation: Option<Isolation>) -> impl Future<Output = Result<Agent, LinkError>>;
      pub fn close_agent_discarding(&self, id: AgentId) -> impl Future<Output = Result<(), LinkError>>;
      pub fn deliver_agent(&self, id: AgentId) -> impl Future<Output = Result<DeliverAnswer, LinkError>>;
  }
  ```
  `DaemonLink::create_agent(repo_id)` stays (its tests call it) and is `create_agent_isolated(repo_id, None)`.

- [ ] **Step 1: Write the failing tests.**
  - `crates/app/tests/view_models.rs`:
    ```rust
    #[test]
    fn the_other_isolation_is_offered_as_the_design_s_rule_says() {
        let worktree = defaults_with(Isolation::Worktree);
        let container = defaults_with(Isolation::Container);
        let unknown = ContainerEngineStatus::default();
        let ready = ContainerEngineStatus { state: EngineState::Ready, ..ContainerEngineStatus::default() };
        assert_eq!(isolation_offer(Some(&worktree), Some(&unknown)), None);
        assert_eq!(isolation_offer(Some(&worktree), None), None);
        assert_eq!(isolation_offer(Some(&worktree), Some(&ready)), Some(Isolation::Container));
        let not_running = ContainerEngineStatus { state: EngineState::NotRunning, ..ContainerEngineStatus::default() };
        assert_eq!(isolation_offer(Some(&worktree), Some(&not_running)), Some(Isolation::Container),
            "a choice the engine cannot meet is still offered");
        assert_eq!(isolation_offer(Some(&container), Some(&unknown)), Some(Isolation::Worktree));
        assert_eq!(isolation_offer(None, None), None);
    }

    #[test]
    fn a_repository_with_source_control_gets_its_second_entry() {
        let (git, plain) = (repo_with_git("/path/to/alpha"), plain_repo("/path/to/notes"));
        let entries = new_agent_entries(&[git.clone(), plain.clone()], &[git.id, plain.id], git.id,
            Some(Isolation::Container));
        let shown: Vec<(&str, Option<Isolation>, bool)> =
            entries.iter().map(|e| (e.title.as_str(), e.isolation, e.preselected)).collect();
        assert_eq!(shown, [("alpha", None, true), ("alpha in a container", Some(Isolation::Container), false),
            ("notes", None, false)]);
        let under_container = new_agent_entries(&[git.clone()], &[git.id], git.id, Some(Isolation::Worktree));
        assert_eq!(under_container[1].title, "alpha in a worktree");
    }

    #[test]
    fn one_repository_with_an_offer_is_picked_not_created_at_once() {
        let git = repo_with_git("/path/to/alpha");
        assert_eq!(new_agent_plan_offering(&[git.clone()], None, None), NewAgentPlan::Create(git.id));
        assert_eq!(new_agent_plan_offering(&[git.clone()], None, Some(Isolation::Container)),
            NewAgentPlan::Pick { repos: vec![git.id], preselected: git.id });
        let plain = plain_repo("/path/to/notes");
        assert_eq!(new_agent_plan_offering(&[plain.clone()], None, Some(Isolation::Container)),
            NewAgentPlan::Create(plain.id), "a plain repository has its one entry");
    }

    #[test]
    fn a_create_of_a_container_agent_waits_the_container_timeout() {
        assert_eq!(CONTAINER_COMMAND_TIMEOUT, CONTAINER_CLONE_TIMEOUT + Duration::from_secs(60));
        assert_eq!(CONTAINER_COMMAND_TIMEOUT, Duration::from_secs(11 * 60));
        let short = Duration::from_secs(60);
        assert_eq!(create_wait(Some(Isolation::Container), true, None, short), CONTAINER_COMMAND_TIMEOUT);
        assert_eq!(create_wait(None, true, Some(&defaults_with(Isolation::Container)), short), CONTAINER_COMMAND_TIMEOUT);
        assert_eq!(create_wait(None, true, Some(&defaults_with(Isolation::Worktree)), short), short);
        assert_eq!(create_wait(Some(Isolation::Worktree), true, Some(&defaults_with(Isolation::Container)), short), short);
        assert_eq!(create_wait(None, false, Some(&defaults_with(Isolation::Container)), short), short,
            "a repository without source control: its agent works in its folder under any default");
    }
    ```
  - `crates/app/tests/agents_pane.rs` (its `FakeCommands` gains `isolations: RefCell<Vec<Option<Isolation>>>` beside `creates`, `discards: RefCell<Vec<AgentId>>`, `delivers: RefCell<Vec<AgentId>>`, `discard_results` and `deliver_results` queues, each answered as `close_results` is):
    `create_agent(repo_id, isolation)` pushes `repo_id` to `creates` and `isolation` to `isolations`, then answers as today. New imports: `smithagents_core::agent::Isolation`, `smithagents_core::intent::{AgentDefaults, IsolationSettings}`, `smithagents_core::program::{EngineState, ProgramsStatus}`, `common::programs::programs_status`, and `view_models::CONTAINER_COMMAND_TIMEOUT`. The tests (every model has its defaults, and the programs status where a test needs the engine, loaded before the pane is built, except the last test, which changes the default after):
    ```rust
    fn defaults_with(isolation: Isolation) -> AgentDefaults {
        AgentDefaults {
            isolation: IsolationSettings { default: isolation, ..IsolationSettings::default() },
            ..AgentDefaults::default()
        }
    }

    /// `connected`, with no agents, these repositories, `defaults` and, when given, the
    /// programs status loaded.
    fn connected_with(repos: Vec<Repo>, defaults: AgentDefaults, programs: Option<ProgramsStatus>) -> ShellModel {
        let mut model = connected(vec![], repos);
        model.apply(Action::AgentDefaultsLoaded(defaults));
        if let Some(status) = programs {
            model.apply(Action::ProgramsLoaded(status));
        }
        model
    }

    /// Opens New agent's picker, checks the label of `ix`, and chooses it.
    fn choose_entry(cx: &mut TestAppContext, window: WindowHandle<Root>, ix: usize, label: &str) {
        cx.update_window(window.into(), |_, window, cx| {
            window.click(NEW_AGENT_ID, cx);
            window.render_frame(cx);
            let mut menu = window.within("popup-menu");
            assert_eq!(menu.find(repo_choice_id(ix)).label(), Some(label));
            menu.click(repo_choice_id(ix), cx);
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        cx.run_until_parked();
    }

    #[gpui_kit::test]
    fn a_container_default_offers_the_worktree_entry_and_sends_it(cx: &mut TestAppContext) {
        let alpha = repo("/path/to/alpha", 0);
        let fake = Rc::new(FakeCommands::default());
        let model = connected_with(vec![alpha.clone()], defaults_with(Isolation::Container), None);
        let (window, _state) = open_with_commands(cx, model, &fake, None);
        cx.update_window(window.into(), |_, window, cx| {
            window.click(NEW_AGENT_ID, cx);
            window.render_frame(cx);
            let mut menu = window.within("popup-menu");
            assert_eq!(menu.find(repo_choice_id(0)).label(), Some("alpha, /path/to/alpha"));
            assert_eq!(menu.find(repo_choice_id(1)).label(), Some("alpha in a worktree, /path/to/alpha"));
            menu.click(repo_choice_id(1), cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(*fake.creates.borrow(), [alpha.id]);
        assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Worktree)]);
    }

    #[gpui_kit::test]
    fn a_worktree_default_with_docker_unknown_creates_at_once_as_today(cx: &mut TestAppContext) {
        let alpha = repo("/path/to/alpha", 0);
        let fake = Rc::new(FakeCommands::default());
        let model = connected_with(vec![alpha.clone()], defaults_with(Isolation::Worktree),
            Some(programs_status(EngineState::Unknown)));
        let (window, _state) = open_with_commands(cx, model, &fake, None);
        cx.update_window(window.into(), |_, window, cx| window.click(NEW_AGENT_ID, cx)).unwrap();
        cx.run_until_parked();
        assert_eq!(*fake.creates.borrow(), [alpha.id]);
        assert_eq!(*fake.isolations.borrow(), [None]);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("popup-menu").is_none(), "no picker");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_container_create_is_not_given_up_at_the_command_timeout(cx: &mut TestAppContext) {
        let alpha = repo("/path/to/alpha", 0);
        let fake = Rc::new(FakeCommands::default());
        // A ready engine under the worktree default: `alpha in a container` is offered.
        let (window, state) = open_pane(cx, ShellOptions {
            model: connected_with(vec![alpha.clone()], defaults_with(Isolation::Worktree),
                Some(programs_status(EngineState::Ready))),
            commands: Some(fake.clone()),
            command_timeout: Some(Duration::from_secs(5)),
            ..Default::default()
        });
        choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
        assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Container)]);
        cx.executor().advance_clock(Duration::from_secs(6));
        cx.run_until_parked();
        assert_eq!(notice(cx, window), None, "not given up at the command timeout");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(NEW_AGENT_ID).disabled(), Some(true), "still waiting");
        })
        .unwrap();
        cx.executor().advance_clock(CONTAINER_COMMAND_TIMEOUT);
        cx.run_until_parked();
        assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
        assert_eq!(status(cx, &state), None, "a silent daemon sets no status");
    }

    #[gpui_kit::test]
    fn a_refused_container_create_shows_the_daemon_s_sentence(cx: &mut TestAppContext) {
        let alpha = repo("/path/to/alpha", 0);
        let fake = Rc::new(FakeCommands::default());
        let sentence = "Docker is installed but not running. Start it, then press Check.";
        fake.create_results.borrow_mut().push_back(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "container_unavailable".into(),
            message: sentence.into(),
        })));
        // A choice the engine cannot meet is still offered.
        let model = connected_with(vec![alpha.clone()], defaults_with(Isolation::Worktree),
            Some(programs_status(EngineState::NotRunning)));
        let (window, state) = open_with_commands(cx, model, &fake, None);
        choose_entry(cx, window, 1, "alpha in a container, /path/to/alpha");
        assert_eq!(*fake.isolations.borrow(), [Some(Isolation::Container)]);
        assert_eq!(notice(cx, window).as_deref(), Some(sentence));
        assert_eq!(status(cx, &state),
            Some((StatusKind::Error, format!("Could not create the agent: {sentence}"))));
    }

    #[gpui_kit::test]
    fn a_default_changed_after_the_pane_opened_reaches_new_agent(cx: &mut TestAppContext) {
        let alpha = repo("/path/to/alpha", 0);
        let fake = Rc::new(FakeCommands::default());
        let model = connected_with(vec![alpha.clone()], defaults_with(Isolation::Worktree), None);
        let (window, state) = open_with_commands(cx, model, &fake, None);
        // Drawn under the worktree default (one entry: a click would create at once), then
        // the default changes, as Settings' save sends it.
        state.update(cx, |state, cx| {
            state.dispatch(Action::AgentDefaultsLoaded(defaults_with(Isolation::Container)), cx)
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(NEW_AGENT_ID, cx);
            window.render_frame(cx);
            assert!(window.try_find("popup-menu").is_some(), "the first click opens the picker");
        })
        .unwrap();
        cx.run_until_parked();
        assert!(fake.creates.borrow().is_empty(), "nothing was created at once");
    }
    ```
  - `crates/app/tests/status_bar.rs` and `crates/app/tests/settings_pane.rs`: their fakes take `_: Option<Isolation>`; `close_agent_discarding` and `deliver_agent` panic with `the status bar never delivers or discards` (and `the settings pane …`).
  - `crates/client/tests/slow_answers.rs` (a loopback server of its own in `crates/client/tests/answer_limits.rs`'s shape: it reads the request head and answers 200 with a JSON body after 300 ms; the client `with_timeouts(Duration::from_millis(100), Duration::from_millis(100))` and `with_long_op_timeouts(Duration::from_secs(2), Duration::from_secs(5))`):
    ```rust
    #[tokio::test]
    async fn a_create_answered_after_the_mutation_timeout_is_read() {
        let client = serve_after(Duration::from_millis(300), agent_json()).await;
        let agent = client.create_agent_with(&CreateAgentRequest { repo_id: RepoId::new(), base: None,
            program: None, isolation: Some(Isolation::Container), sandbox: None }).await;
        assert!(agent.is_ok(), "{agent:?}");
    }

    #[tokio::test]
    async fn a_delivery_answered_after_the_mutation_timeout_is_read() {
        let body = serde_json::json!({
            "agent": agent_json(), "branch": "agent/mercury-1a2b3c4d", "base": "main",
            "commit": "1a2b3c4d".repeat(5), "remote": "origin",
            "compare_url": null, "uncommitted": false
        });
        let client = serve_after(Duration::from_millis(300), body).await;
        let answer = client.deliver_agent(AgentId::new()).await;
        assert_eq!(answer.map(|a| a.branch).ok().as_deref(), Some("agent/mercury-1a2b3c4d"));
    }
    ```
    The builder writes the file's two helpers: `agent_json() -> serde_json::Value` (`serde_json::to_value` of an `Agent` the file builds, `octo/alpha`-style), and `serve_after(delay, body) -> Client` (binds `127.0.0.1:0`, answers one request with `200`, `content-type: application/json` and `body` after `delay`, and gives a `Client` with the timeouts above; a helper returning its value, failing with `unwrap_or_else(|e| panic!("…: {e}"))`).
  - The helpers of `crates/app/tests/view_models.rs`'s tests are the builder's to write: `defaults_with(isolation) -> AgentDefaults` (the default with `isolation.default` set), `repo_with_git(path) -> Repo` and `plain_repo(path) -> Repo` (as `crates/app/tests/agents_pane.rs`' `repo` and `git_repo` in `crates/app/tests/app_root.rs` build them).

- [ ] **Step 2: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test view_models --test agents_pane` and `nice -n 10 cargo test -p smithagents-client --test slow_answers`.

- [ ] **Step 3: Implement.** `isolation_offer`: the stored default (none read: `Worktree`); `Container` → `Some(Worktree)`; else `Some(Container)` when `engine` is `Some` with a state other than `Unknown`; else `None`. `new_agent_plan_offering`: `new_agent_plan`'s rule, except that one repository with source control and an offer is `Pick { repos: vec![id], preselected: id }`. `new_agent_entries`: `repo_choices`' order and titles, each repository with source control followed, when `offer` is `Some`, by `format!("{title} in a container")` or `format!("{title} in a worktree")` with that isolation (never preselected). `create_wait`: `command_timeout` when `!has_source_control`; else `CONTAINER_COMMAND_TIMEOUT.max(command_timeout)` when `isolation` is `Some(Container)`, or `None` with a stored `container` default; else `command_timeout`. In `new_agent.rs` the offer comes from `services.intents`' defaults and `programs().map(|p| &p.container_engine)`; `picker_menu` takes `&[NewAgentEntryVm]` (the same element per entry and `repo_choice_id(ix)`), and its click calls `pick_repo(entry.repo, entry.isolation)`; `start_create` passes `create_wait` the repository's `source_control.is_some()` (from the repositories the plan was built from). In `views/agents/mod.rs`, `AgentsPane::render` builds the plan with `new_agent_plan_offering` and the entries with `new_agent_entries` from what `services.intents` holds, and hands them to `new_agent_button`; **no observer on `services.intents`**: the render reads it, and the pane, placed as a plain child of the shell (no cached view), is drawn again when that store notifies (Task 3's architecture test counts the pane's own notifies; an observer would break it). `a_default_changed_after_the_pane_opened_reaches_new_agent` shows that the render reads the store at each frame; the redraw on the store's notify is GPUI's, which no headless test shows (a headless click refreshes the frame first). `crates/server/src/service/containers.rs`: the container's clone passes `CONTAINER_CLONE_TIMEOUT` where it passed `CLONE_TIMEOUT`; `crates/server/src/engine/call.rs` loses `CLONE_TIMEOUT` and its doc line. The client: `create_agent_with` and `deliver_agent` call `self.fetch_long_op(…)`; the doc comment of `LONG_OP_TOTAL_TIMEOUT` lists them and says that every create is now bounded by it, a worktree create's too (the client cannot tell a container create from a worktree create when the request leaves the isolation to the daemon's default), so a create the app gave up on can stay open up to 30 minutes on the link's runtime where it ended at `MUTATION_TIMEOUT`. `RepoChoiceVm` and `repo_choices` stay for intents' create and feedback's submit.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-core --lib`; `nice -n 10 cargo test -p smithagents-server --lib`; `nice -n 10 cargo test -p smithagents-server --test engine`; `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test view_models --test agents_pane --test status_bar --test settings_pane --test link --test architecture_remed`; `nice -n 10 cargo test -p smithagents-client --lib`; `nice -n 10 cargo test -p smithagents-client --test slow_answers`; `nice -n 10 cargo run -q -p contractgen -- check` (unchanged: a constant is no wire type); `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-core`, `smithagents-server`, `smithagents-app` and `smithagents-client`.

- [ ] **Step 5: Commit:** `feat(app): New agent offers the other isolation, and a container create waits as long as its clone`.

---

### Task 7: The marks, and Deliver above the chat

A container agent's row and the bar above its chat say **Container**; the bar's **Deliver changes** pushes its branch and says what was pushed, with **Open compare page** for a link the rule allows.

**Shared stores:** reads `WorkspaceAgentsState` (the active tab and its agent); `crates/app/src/views/center.rs` (the web engine's rectangle). A3's later plans put **Open pull request…** in this bar, beside Deliver.

**Files:**
- Create: `crates/app/src/deliver_vm.rs`
- Create: `crates/app/src/views/agent_bar.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod deliver_vm;`), `crates/app/src/views/mod.rs` (`pub mod agent_bar;`)
- Modify: `crates/app/src/view_models.rs` (`AgentMark`, `agent_marks`, `AgentRowVm.marks`, the row's accessible label)
- Modify: `crates/app/src/views/center.rs` (the bar between `tab_strip` and `CONTENT_ID`)
- Modify: `crates/app/src/views/agents/mod.rs` (the row draws its marks; `agent_mark_id`; `notify_link_error` and `notify_unreachable` become `pub(crate)`)
- Test: `crates/app/tests/deliver_vm.rs`, `crates/app/tests/agent_bar.rs`, `crates/app/tests/view_models.rs`, `crates/app/tests/agents_pane.rs`

**Interfaces:**
- Consumes: Task 6's `AgentCommands::deliver_agent` and `CONTAINER_COMMAND_TIMEOUT`; `DeliverAnswer { agent, branch, base, commit, remote, compare_url, uncommitted }`; `Agent.{isolation, delivery, state}`; `Delivery { commit, branch, remote, at }`; `CommandSlot`; `cx.open_url`.
- Produces:
  ```rust
  // crates/app/src/view_models.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum AgentMark { Container }
  impl AgentMark {
      pub fn label(self) -> &'static str;   // "Container"
      pub fn word(self) -> &'static str;    // "container", for element ids
  }
  pub fn agent_marks(agent: &Agent) -> Vec<AgentMark>;  // [Container] for a container agent, else []
  // AgentRowVm gains `pub marks: Vec<AgentMark>`; its a11y_label ends ", Container" for one.

  // crates/app/src/deliver_vm.rs
  pub const DELIVER_LABEL: &str = "Deliver changes";
  pub const DELIVERING_LABEL: &str = "Delivering…";
  pub const OPEN_COMPARE_LABEL: &str = "Open compare page";
  pub const UNCOMMITTED_TEXT: &str = "Some changes are not committed, so they were not pushed.";
  pub const DELIVER_FAILED: &str = "Could not deliver the changes";
  pub fn can_deliver(agent: &Agent) -> bool;                        // a container agent, Idle or Done
  pub fn delivered_text(commit: &str, branch: &str) -> String;      // "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d."
  pub fn compare_page(url: Option<&str>) -> Option<String>;         // only an http or https address
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct DeliveryVm { pub line: String, pub compare: Option<String>, pub uncommitted: bool }
  /// The last answer of this app's session for `agent`, else its stored delivery (no link, no note).
  pub fn delivery_vm(agent: &Agent, last: Option<&DeliverAnswer>) -> Option<DeliveryVm>;

  // crates/app/src/views/agent_bar.rs
  pub const AGENT_BAR_ID: &str = "agent-bar";
  pub fn agent_bar_mark_id(mark: AgentMark) -> ElementId;  // "agent-bar-mark-<word>"
  pub const DELIVER_ID: &str = "deliver-changes";
  pub const DELIVERED_LINE_ID: &str = "delivered-line";
  pub const UNCOMMITTED_LINE_ID: &str = "uncommitted-line";
  pub const OPEN_COMPARE_ID: &str = "open-compare-page";
  pub struct AgentBar { /* services, a CommandSlot<AgentId>, the session's answers by agent */ }
  impl AgentBar { pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self; }

  // crates/app/src/views/agents/mod.rs
  pub fn agent_mark_id(id: AgentId, mark: AgentMark) -> ElementId;   // "agent-mark-<id>-<word>"
  ```

- [ ] **Step 1: Write the failing tests.**
  - `crates/app/tests/deliver_vm.rs`:
    ```rust
    #[test]
    fn the_design_s_texts_after_a_delivery() {
        assert_eq!(delivered_text(&"1a2b3c4d".repeat(5), "agent/mercury-1a2b3c4d"),
            "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.");
        let answer = deliver_answer(Some("https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1"), true);
        assert_eq!(delivery_vm(&answer.agent, Some(&answer)), Some(DeliveryVm {
            line: "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.".into(),
            compare: Some("https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1".into()),
            uncommitted: true }));
    }

    #[test]
    fn only_an_http_or_https_compare_page_is_offered() {
        assert_eq!(compare_page(Some("http://example.invalid/c")), Some("http://example.invalid/c".into()));
        for refused in ["file:///etc/passwd", "javascript:alert(1)", "not a url", ""] {
            assert_eq!(compare_page(Some(refused)), None, "{refused}");
        }
        assert_eq!(compare_page(None), None);
    }

    #[test]
    fn a_stored_delivery_shows_its_line_without_link_or_note() {
        let agent = container_agent_delivered("1a2b3c4d".repeat(5), "agent/mercury-1a2b3c4d");
        assert_eq!(delivery_vm(&agent, None), Some(DeliveryVm {
            line: "Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.".into(), compare: None, uncommitted: false }));
    }

    #[test]
    fn deliver_is_for_an_idle_or_done_container_agent() {
        for (state, offered) in [(AgentState::Idle, true), (AgentState::Done, true), (AgentState::Working, false),
            (AgentState::Waiting, false), (AgentState::Dead, false)] {
            assert_eq!(can_deliver(&container_agent(state)), offered, "{state:?}");
        }
        assert!(!can_deliver(&worktree_agent(AgentState::Idle)));
    }
    ```
  - `crates/app/tests/view_models.rs` (its `agent`; `AgentRowVm` has no literal in the app's tests, so none changes):
    ```rust
    #[test]
    fn a_container_agent_is_marked_and_its_row_says_so() {
        let container = Agent { isolation: Isolation::Container, ..agent("Mercury") };
        let worktree = Agent { isolation: Isolation::Worktree, ..agent("Venus") };
        let folder = Agent { isolation: Isolation::Folder, ..agent("Mars") };
        assert_eq!(agent_marks(&container), [AgentMark::Container]);
        assert!(agent_marks(&worktree).is_empty());
        assert!(agent_marks(&folder).is_empty());
        let rows = agent_rows_from([&container, &worktree], None, &[]);
        assert_eq!(rows[0].marks, [AgentMark::Container]);
        assert!(rows[1].marks.is_empty());
        assert_eq!(rows[0].a11y_label, format!("Mercury, {}, Container", rows[0].state_label));
        assert_eq!(rows[1].a11y_label, format!("Venus, {}", rows[1].state_label));
    }
    ```
  - `crates/app/tests/agent_bar.rs` (headless, `open_shell_options`). Its helpers, written out:
    ```rust
    /// Agent commands for the bar: each Deliver is recorded and answered with the next
    /// queued result, else waits for ever; every other command panics (the bar sends none).
    #[derive(Default)]
    struct FakeDeliveries {
        delivers: RefCell<Vec<AgentId>>,
        results: RefCell<VecDeque<Result<DeliverAnswer, LinkError>>>,
    }

    impl FakeDeliveries {
        fn queue(&self, result: Result<DeliverAnswer, LinkError>) {
            self.results.borrow_mut().push_back(result);
        }
    }

    impl AgentCommands for FakeDeliveries {
        fn deliver_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
            self.delivers.borrow_mut().push(id);
            match self.results.borrow_mut().pop_front() {
                Some(result) => async move { result }.boxed_local(),
                None => futures::future::pending().boxed_local(),
            }
        }
        fn create_agent(&self, repo_id: RepoId, _: Option<Isolation>) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
            panic!("the agent bar created an agent in {repo_id}")
        }
        fn close_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
            panic!("the agent bar closed {id}")
        }
        fn close_agent_discarding(&self, id: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
            panic!("the agent bar discarded {id}")
        }
        fn add_repo(&self, path: &std::path::Path, _: AddSourceControl) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
            panic!("the agent bar added a repository: {}", path.display())
        }
        fn set_source_control(&self, id: RepoId, _: bool) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
            panic!("the agent bar switched the source control of {id}")
        }
    }

    fn container_agent(name: &str, state: AgentState) -> Agent {
        Agent { isolation: Isolation::Container, state, ..agent(name) }
    }

    fn answer_for(agent: &Agent, compare_url: Option<&str>, uncommitted: bool) -> DeliverAnswer {
        DeliverAnswer {
            agent: agent.clone(),
            branch: "agent/mercury-1a2b3c4d".into(),
            base: "main".into(),
            commit: "1a2b3c4d".repeat(5),
            remote: "origin".into(),
            compare_url: compare_url.map(str::to_owned),
            uncommitted,
        }
    }

    /// The shell's options: these agents, `fake` for the commands, tabs that open.
    fn with_commands(agents: Vec<Agent>, fake: &Rc<FakeDeliveries>) -> ShellOptions {
        ShellOptions {
            model: connected(agents, vec![]),
            commands: Some(fake.clone()),
            connection_info: Some(fake_connection()),
            ..Default::default()
        }
    }

    fn open_tab(cx: &mut TestAppContext, state: &Entity<ShellState>, id: AgentId) {
        state.update(cx, |state, cx| state.dispatch(Action::OpenTab(id), cx));
        cx.run_until_parked();
    }

    /// Sends the daemon's event `kind` as number `seq`.
    fn agent_event(cx: &mut TestAppContext, state: &Entity<ShellState>, kind: EventKind, seq: u64) {
        let at = "2026-11-24T10:00:00Z".parse().unwrap_or_else(|e| panic!("a time: {e}"));
        state.update(cx, |state, cx| state.dispatch(Action::Event(Event { seq, at, kind }), cx));
        cx.run_until_parked();
    }

    fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
        let id = id.into();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        cx.run_until_parked();
    }

    /// The first text drawn inside `id` in a fresh frame, if `id` is drawn.
    fn label_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> Option<String> {
        let id = id.into();
        let mut text = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            text = texts_within(window, &id).into_iter().next().map(|(text, _)| text);
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        text
    }

    fn disabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> Option<bool> {
        let id = id.into();
        let mut disabled = None;
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            disabled = window.try_find(id).and_then(|element| element.disabled());
        })
        .unwrap_or_else(|e| panic!("the window: {e}"));
        disabled
    }

    /// The center's top edge as the shell last reported it, after a frame and its
    /// deferred report.
    fn center_top(cx: &mut TestAppContext, window: WindowHandle<Root>, state: &Entity<ShellState>) -> f64 {
        cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
            .unwrap_or_else(|e| panic!("the window: {e}"));
        cx.run_until_parked();
        state
            .read_with(cx, |state, _| state.center_rect())
            .unwrap_or_else(|| panic!("the center was not laid out"))
            .y
    }
    ```
    `connected(agents, repos)`, `open_bar` (`open_pane`'s body), `notice`, `status` and `texts_within` are copies of `crates/app/tests/agents_pane.rs`' `connected`, `open_pane`, `notice`, `status` and `texts_within`, each `unwrap()` there written `unwrap_or_else(|e| panic!("…: {e}"))` here. The tests:
    ```rust
    #[gpui_kit::test]
    fn the_bar_shows_for_a_container_agent_only(cx: &mut TestAppContext) {
        let venus = agent("Venus");
        let mercury = container_agent("Mercury", AgentState::Idle);
        let fake = Rc::new(FakeDeliveries::default());
        let (window, state) = open_bar(cx, with_commands(vec![venus.clone(), mercury.clone()], &fake));
        open_tab(cx, &state, venus.id);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(AGENT_BAR_ID).is_none(), "no bar for a worktree agent");
        })
        .unwrap();
        open_tab(cx, &state, mercury.id);
        assert_eq!(label_of(cx, window, agent_bar_mark_id(AgentMark::Container)).as_deref(), Some("Container"));
        assert_eq!(label_of(cx, window, DELIVER_ID).as_deref(), Some(DELIVER_LABEL));
        assert_ne!(disabled(cx, window, DELIVER_ID), Some(true), "enabled while Idle");
        let working = Agent { state: AgentState::Working, ..mercury.clone() };
        agent_event(cx, &state, EventKind::AgentUpdated(working), 2);
        assert_eq!(disabled(cx, window, DELIVER_ID), Some(true), "disabled while Working");
    }

    #[gpui_kit::test]
    fn deliver_shows_what_was_pushed_and_opens_only_an_allowed_page(cx: &mut TestAppContext) {
        let mercury = container_agent("Mercury", AgentState::Idle);
        let fake = Rc::new(FakeDeliveries::default());
        let page = "https://github.com/octo/alpha/compare/main...agent/mercury-1a2b3c4d?expand=1";
        fake.queue(Ok(answer_for(&mercury, Some(page), true)));
        let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
        open_tab(cx, &state, mercury.id);
        click(cx, window, DELIVER_ID);
        assert_eq!(*fake.delivers.borrow(), [mercury.id]);
        assert_eq!(label_of(cx, window, DELIVERED_LINE_ID).as_deref(),
            Some("Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d."));
        assert_eq!(label_of(cx, window, UNCOMMITTED_LINE_ID).as_deref(), Some(UNCOMMITTED_TEXT));
        click(cx, window, OPEN_COMPARE_ID);
        assert_eq!(cx.opened_url().as_deref(), Some(page));

        fake.queue(Ok(answer_for(&mercury, None, false)));
        click(cx, window, DELIVER_ID);
        assert_eq!(fake.delivers.borrow().len(), 2);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(OPEN_COMPARE_ID).is_none(), "no address, no button");
            assert!(window.try_find(UNCOMMITTED_LINE_ID).is_none(), "nothing left uncommitted");
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_refused_delivery_shows_the_daemon_s_sentence(cx: &mut TestAppContext) {
        let mercury = container_agent("Mercury", AgentState::Idle);
        let fake = Rc::new(FakeDeliveries::default());
        let sentence = "This agent has no commits to deliver.";
        fake.queue(Err(LinkError::Client(ClientError::Api {
            status: 409,
            code: "nothing_to_deliver".into(),
            message: sentence.into(),
        })));
        let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
        open_tab(cx, &state, mercury.id);
        click(cx, window, DELIVER_ID);
        assert_eq!(notice(cx, window).as_deref(), Some(sentence));
        assert_eq!(status(cx, &state), Some((StatusKind::Error, format!("{DELIVER_FAILED}: {sentence}"))));
        assert_eq!(label_of(cx, window, DELIVER_ID).as_deref(), Some(DELIVER_LABEL), "free again");
    }

    #[gpui_kit::test]
    fn a_dropped_connection_gives_a_delivery_up(cx: &mut TestAppContext) {
        let mercury = container_agent("Mercury", AgentState::Idle);
        let fake = Rc::new(FakeDeliveries::default());   // no answer queued: it waits for ever
        let (window, state) = open_bar(cx, with_commands(vec![mercury.clone()], &fake));
        open_tab(cx, &state, mercury.id);
        click(cx, window, DELIVER_ID);
        assert_eq!(label_of(cx, window, DELIVER_ID).as_deref(), Some(DELIVERING_LABEL));
        state.update(cx, |state, cx| {
            state.dispatch(Action::ConnectionChanged(Connection::Reconnecting), cx)
        });
        cx.run_until_parked();
        assert_eq!(label_of(cx, window, DELIVER_ID).as_deref(), Some(DELIVER_LABEL));
        assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
    }

    #[gpui_kit::test]
    fn the_page_starts_under_the_bar_and_takes_its_room_back(cx: &mut TestAppContext) {
        let venus = agent("Venus");
        let mercury = container_agent("Mercury", AgentState::Idle);
        let fake = Rc::new(FakeDeliveries::default());
        let (window, state) = open_bar(cx, with_commands(vec![venus.clone(), mercury.clone()], &fake));
        open_tab(cx, &state, venus.id);
        let without = center_top(cx, window, &state);
        open_tab(cx, &state, mercury.id);
        let with_bar = center_top(cx, window, &state);
        assert!(with_bar > without, "the page starts under the bar: {with_bar} against {without}");
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let (bar, content) = (window.find(AGENT_BAR_ID).bounds(), window.find(CONTENT_ID).bounds());
            assert!(bar.bottom() <= content.top(), "{bar:?} ends above {content:?}");
        })
        .unwrap();
        open_tab(cx, &state, venus.id);
        assert!((center_top(cx, window, &state) - without).abs() < 0.5, "a worktree agent's tab takes the room back");
        open_tab(cx, &state, mercury.id);
        agent_event(cx, &state, EventKind::AgentClosed { agent_id: mercury.id }, 2);
        assert!((center_top(cx, window, &state) - without).abs() < 0.5, "closing the container agent takes the room back");
    }
    ```
    And Review Focus 1's test:
      ```rust
      #[gpui_kit::test]
      fn deliver_waits_the_container_timeout(cx: &mut TestAppContext) {
          let mercury = container_agent("Mercury", AgentState::Idle);
          let fake = Rc::new(FakeDeliveries::default());   // no answer queued: it waits for ever
          let (window, state) = open_bar(cx, ShellOptions {
              model: connected(vec![mercury.clone()], vec![]),
              commands: Some(fake.clone()),
              connection_info: Some(fake_connection()),
              command_timeout: Some(Duration::from_secs(5)),
              ..Default::default()
          });
          state.update(cx, |state, cx| state.dispatch(Action::OpenTab(mercury.id), cx));
          cx.update_window(window.into(), |_, window, cx| {
              window.render_frame(cx);
              window.click(DELIVER_ID, cx)
          })
          .unwrap();
          cx.run_until_parked();
          cx.executor().advance_clock(Duration::from_secs(6));
          cx.run_until_parked();
          assert_eq!(notice(cx, window), None, "still waiting after the command timeout");
          assert_eq!(label_of(cx, window, DELIVER_ID).as_deref(), Some(DELIVERING_LABEL));
          cx.executor().advance_clock(CONTAINER_COMMAND_TIMEOUT);
          cx.run_until_parked();
          assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
          assert_eq!(*fake.delivers.borrow(), [mercury.id]);
      }
      ```
  - `crates/app/tests/agents_pane.rs` (imports `agent_mark_id` and `view_models::AgentMark`):
    ```rust
    #[gpui_kit::test]
    fn a_container_agent_s_row_shows_its_mark(cx: &mut TestAppContext) {
        let mercury = Agent { isolation: Isolation::Container, ..agent_with("Mercury", 0, 200.0, AgentState::Idle) };
        let venus = agent_with("Venus", 5, 260.0, AgentState::Idle);
        let fake = Rc::new(FakeCommands::default());
        let (window, _state) =
            open_with_commands(cx, connected(vec![mercury.clone(), venus.clone()], vec![]), &fake, None);
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let mark: ElementId = agent_mark_id(mercury.id, AgentMark::Container);
            let texts: Vec<String> = texts_within(window, &mark).into_iter().map(|(text, _)| text).collect();
            assert_eq!(texts, ["Container"]);
            assert!(window.try_find(agent_mark_id(venus.id, AgentMark::Container)).is_none(),
                "a worktree agent's row has no mark");
        })
        .unwrap();
    }
    ```

- [ ] **Step 2: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test deliver_vm --test agent_bar --test view_models --test agents_pane`.

- [ ] **Step 3: Implement.** `delivered_text` takes the first 7 characters of the commit. `compare_page` parses with `url::Url` and keeps only the schemes `http` and `https`. `AgentBar` observes `services.agents`, and subscribes to `services.connection` as the agents pane does: on `ConnectionEvent::Dropped` it gives its slot up (`CommandSlot::give_up`, whose command then ends `Disconnected`) and notifies, since a Deliver's answer may never come. It renders nothing unless the active tab's agent has a mark: then, in one row, each mark as a small label, `DELIVER_LABEL` (or `DELIVERING_LABEL` while its slot is busy; enabled when `can_deliver` and nothing is in flight) for a container agent, and under it `delivery_vm`'s line, `UNCOMMITTED_TEXT` when set, and `OPEN_COMPARE_LABEL` when `compare` is `Some` (its click: `cx.open_url(&url)`, logged at `debug` as "opening a compare page" with no address). Deliver runs in the bar's `CommandSlot<AgentId>` with `CONTAINER_COMMAND_TIMEOUT.max(conn.command_timeout())`; an answer is kept for this session by agent id; a refusal is `notify_link_error(&services.chrome, DELIVER_FAILED, &e, …)`, a time-out or a disconnect `notify_unreachable(DELIVER_FAILED, DAEMON_SILENT_TEXT, …)`. `Center` owns the bar's entity and puts it between `tab_strip` and the `CONTENT_ID` element, whose reported bounds then start under it. The rows of the agents pane (expanded mode) draw each mark after the name; the compact markers draw none and keep it in their label.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test deliver_vm --test agent_bar --test view_models --test agents_pane --test shell_ui --test tabs_ui --test vocabulary`; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app`.

- [ ] **Step 5: Commit:** `feat(app): mark container agents and deliver their branch from a bar above the chat`.

---

### Task 8: Closing a container agent, and Close and discard

The close question says what closing removes, and the refusal `undelivered_work` is answered by a second question whose danger button is **Close and discard**.

**Files:**
- Modify: `crates/app/src/view_models.rs` (`CLOSE_WORKTREE_TEXT` and `CLOSE_IN_PLACE_TEXT` move here from `close.rs`, `pub`; `CLOSE_CONTAINER_TEXT`, `CLOSE_AND_DISCARD_LABEL`, `close_description`, `discard_title`, `is_undelivered_work`)
- Modify: `crates/app/src/views/agents/close.rs` (`confirm_close` takes the description; `finish_close` opens `confirm_discard` on `undelivered_work`; `discard_and_close`)
- Modify: `crates/app/src/views/agents/mod.rs` (the new ids; the keyboard close, `close_focused`, which calls `works_in_place` and `confirm_close(…, in_place, …)` today, hands `close_description(agent)` to `confirm_close` as the menu does)
- Test: `crates/app/tests/view_models.rs`, `crates/app/tests/agents_pane.rs`

**Interfaces:**
- Consumes: Task 6's `AgentCommands::close_agent_discarding`; `ClientError::Api { status, code, message }`; `command_error_text`; `overlay::open_alert_dialog`.
- Produces:
  ```rust
  // crates/app/src/view_models.rs
  pub const CLOSE_WORKTREE_TEXT: &str = "Its chat tab closes and it leaves the list. Its worktree stays on disk.";
  pub const CLOSE_IN_PLACE_TEXT: &str = "Its chat tab closes and it leaves the list. The folder is not touched.";
  pub const CLOSE_CONTAINER_TEXT: &str = "Its chat tab closes and it leaves the list. Its container's work is removed after it is closed. Deliver it first if you want to keep it.";
  pub const CLOSE_AND_DISCARD_LABEL: &str = "Close and discard";
  pub fn close_description(agent: &Agent) -> &'static str;
  pub fn discard_title(name: Option<&str>) -> String;   // "Discard the work of {name}?"; no name or a blank one reads `UNNAMED` ("Unnamed agent")
  pub fn is_undelivered_work(error: &LinkError) -> bool; // a daemon's answer with the code undelivered_work

  // crates/app/src/views/agents/mod.rs
  pub const DISCARD_TITLE_ID: &str = "discard-title";
  pub const DISCARD_DESCRIPTION_ID: &str = "discard-description";
  pub const CANCEL_DISCARD_ID: &str = "cancel-discard";
  pub const CONFIRM_DISCARD_ID: &str = "confirm-discard";
  ```

- [ ] **Step 1: Write the failing tests.**
  - `crates/app/tests/view_models.rs`:
    ```rust
    #[test]
    fn the_close_question_says_what_closing_does_to_each_agent() {
        assert_eq!(close_description(&container_agent(AgentState::Idle)), CLOSE_CONTAINER_TEXT);
        assert_eq!(close_description(&worktree_agent(AgentState::Idle)), CLOSE_WORKTREE_TEXT);
        assert_eq!(close_description(&folder_agent()), CLOSE_IN_PLACE_TEXT);
    }

    #[test]
    fn only_undelivered_work_is_answered_by_a_discard() {
        let api = |code: &str| LinkError::Client(ClientError::Api { status: 409, code: code.into(), message: "m".into() });
        assert!(is_undelivered_work(&api("undelivered_work")));
        for other in ["agent_closed", "turn_in_progress", "container_unavailable"] {
            assert!(!is_undelivered_work(&api(other)), "{other}");
        }
        assert!(!is_undelivered_work(&LinkError::NotConnected));
        assert_eq!(discard_title(Some("Mercury")), "Discard the work of Mercury?");
        assert_eq!(discard_title(None), "Discard the work of Unnamed agent?");
        assert_eq!(discard_title(Some("  ")), "Discard the work of Unnamed agent?");
    }
    ```
    (`ClientError::Api { status: u16, code: String, message: String }`.)
  - `crates/app/tests/agents_pane.rs` (its `FakeCommands` from Task 6):
    - From the row's menu and from the keyboard (the two paths that open the question):
      ```rust
      #[gpui_kit::test]
      fn closing_a_container_agent_says_its_work_is_removed(cx: &mut TestAppContext) {
          let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
          let fake = Rc::new(FakeCommands::default());
          let (window, _state) =
              open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
          ask_to_close(cx, window, agent_row_id(mercury.id));
          cx.update_window(window.into(), |_, window, cx| {
              assert_eq!(window.find(CLOSE_DESCRIPTION_ID).value(), Some(CLOSE_CONTAINER_TEXT));
              window.press("enter", cx);
          })
          .unwrap();
          cx.run_until_parked();
          assert!(!dialog_open(cx, window));
          cx.update_window(window.into(), |_, window, cx| {
              window.render_frame(cx);
              window.click(agent_row_id(mercury.id), cx);
              window.press("backspace", cx);
          })
          .unwrap();
          cx.run_until_parked();
          assert!(dialog_open(cx, window), "backspace asks first");
          cx.update_window(window.into(), |_, window, _| {
              assert_eq!(window.find(CLOSE_DESCRIPTION_ID).value(), Some(CLOSE_CONTAINER_TEXT));
          })
          .unwrap();
          assert!(fake.closes.borrow().is_empty(), "nothing was closed");
      }
      ```
    - `undelivered_work_asks_again_and_only_close_and_discard_discards` (with the file's `agent_with`, `connected`, `open_with_commands`, `ask_to_close`, `dialog_open`, `notice` and `status`, and two the builder adds: `container(agent) -> Agent` setting `isolation: Isolation::Container`, and `refusal(code, message) -> LinkError`, a 409 `ClientError::Api`):
      ```rust
      const UNDELIVERED: &str = "This agent's container holds work that was not delivered. Deliver it first, or close it and discard the work.";

      #[gpui_kit::test]
      fn undelivered_work_asks_again_and_only_close_and_discard_discards(cx: &mut TestAppContext) {
          let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
          let fake = Rc::new(FakeCommands::default());
          for _ in 0..2 {
              fake.close_results.borrow_mut().push_back(Err(refusal("undelivered_work", UNDELIVERED)));
          }
          let (window, state) =
              open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
          ask_to_close(cx, window, agent_row_id(mercury.id));
          cx.update_window(window.into(), |_, window, cx| window.click(CONFIRM_CLOSE_ID, cx)).unwrap();
          cx.run_until_parked();
          assert!(dialog_open(cx, window), "a second question");
          cx.update_window(window.into(), |_, window, cx| {
              window.render_frame(cx);
              assert_eq!(window.find(DISCARD_TITLE_ID).value(), Some("Discard the work of Mercury?"));
              assert_eq!(window.find(DISCARD_DESCRIPTION_ID).value(), Some(UNDELIVERED));
              assert_eq!(window.find(CANCEL_DISCARD_ID).focused(), Some(true), "Cancel is the default");
              window.press("enter", cx);
          })
          .unwrap();
          cx.run_until_parked();
          assert!(!dialog_open(cx, window), "Enter dismissed it");
          assert!(fake.discards.borrow().is_empty(), "Enter discards nothing");
          assert_eq!(notice(cx, window), None, "the refusal is asked, not noticed");

          ask_to_close(cx, window, agent_row_id(mercury.id));
          cx.update_window(window.into(), |_, window, cx| window.click(CONFIRM_CLOSE_ID, cx)).unwrap();
          cx.run_until_parked();
          cx.update_window(window.into(), |_, window, cx| {
              window.render_frame(cx);
              window.click(CONFIRM_DISCARD_ID, cx)
          })
          .unwrap();
          cx.run_until_parked();
          assert_eq!(*fake.closes.borrow(), [mercury.id, mercury.id]);
          assert_eq!(*fake.discards.borrow(), [mercury.id]);
          assert_eq!(status(cx, &state), Some((StatusKind::Info, "Agent Mercury closed".into())));
      }
      ```
    - When the engine cannot answer, the daemon's sentence is the engine's:
      ```rust
      #[gpui_kit::test]
      fn undelivered_work_with_the_engine_s_sentence_shows_that_sentence(cx: &mut TestAppContext) {
          let sentence = "Docker is installed but not running. Start it, then press Check.";
          let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Idle));
          let fake = Rc::new(FakeCommands::default());
          fake.close_results.borrow_mut().push_back(Err(refusal("undelivered_work", sentence)));
          let (window, _state) =
              open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
          ask_to_close(cx, window, agent_row_id(mercury.id));
          cx.update_window(window.into(), |_, window, cx| window.click(CONFIRM_CLOSE_ID, cx)).unwrap();
          cx.run_until_parked();
          assert!(dialog_open(cx, window), "a second question");
          cx.update_window(window.into(), |_, window, cx| {
              window.render_frame(cx);
              assert_eq!(window.find(DISCARD_DESCRIPTION_ID).value(), Some(sentence));
              assert!(window.try_find(CONFIRM_DISCARD_ID).is_some(), "Close and discard is offered");
          })
          .unwrap();
          assert!(fake.discards.borrow().is_empty(), "nothing discarded until it is chosen");
      }
      ```
    - `another_refusal_of_a_close_offers_no_discard`:
      ```rust
      #[gpui_kit::test]
      fn another_refusal_of_a_close_offers_no_discard(cx: &mut TestAppContext) {
          let mercury = container(agent_with("Mercury", 0, 200.0, AgentState::Working));
          let fake = Rc::new(FakeCommands::default());
          fake.close_results.borrow_mut().push_back(Err(refusal(
              "turn_in_progress", "a turn is already in progress for this agent")));
          let (window, state) =
              open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
          ask_to_close(cx, window, agent_row_id(mercury.id));
          cx.update_window(window.into(), |_, window, cx| window.click(CONFIRM_CLOSE_ID, cx)).unwrap();
          cx.run_until_parked();
          assert!(!dialog_open(cx, window), "no second question");
          assert_eq!(notice(cx, window).as_deref(), Some("a turn is already in progress for this agent"));
          assert_eq!(status(cx, &state), Some((StatusKind::Error,
              "Could not close the agent: a turn is already in progress for this agent".into())));
          cx.update_window(window.into(), |_, window, _| assert!(window.try_find(DISCARD_TITLE_ID).is_none()))
              .unwrap();
          assert!(fake.discards.borrow().is_empty());
      }
      ```

- [ ] **Step 2: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test view_models --test agents_pane`.

- [ ] **Step 3: Implement.** `close_description`: `Isolation::Container` gives `CLOSE_CONTAINER_TEXT`; else `works_in_place()` gives `CLOSE_IN_PLACE_TEXT`; else `CLOSE_WORKTREE_TEXT`. `is_undelivered_work`: `matches!(error, LinkError::Client(ClientError::Api { code, .. }) if code == "undelivered_work")`. `close_menu` and the keyboard's `close_focused` (`views/agents/mod.rs`) each read the agent once and hand `close_description(agent)` to `confirm_close` (the `in_place` parameter and `works_in_place` helper go). `finish_close`: an `Error(e)` with `is_undelivered_work(&e)` logs its code at `info` and defers `confirm_discard(pane, id, name, command_error_text(&e), …)` (`finish_close`'s `name` is an `Option<String>`; the question's title is `discard_title(name.as_deref())`); every other error is the notice as today. `confirm_discard` is `confirm_close`'s twin: the title, the daemon's sentence as its description, Cancel focused on its first build (Enter dismisses), and a danger button `CLOSE_AND_DISCARD_LABEL` that calls `discard_and_close(id, name)`, which sends `close_agent_discarding` through the same `closing` slot and ends in `finish_close(id, name, …)`. The module comment says what the second question is for.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test view_models --test agents_pane --test vocabulary`; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app`.

- [ ] **Step 5: Commit:** `feat(app): the close question of a container agent, and Close and discard on undelivered work`.

---

### Task 9: `container_git` in the secrets overview

The Secrets section shows the push token's pointer and state, which nothing in the app edits.

**Shared:** the secrets overview's view (`crates/app/src/secrets_vm.rs`, `crates/app/src/views/settings/secrets.rs`); `crates/app/tests/common/secrets.rs` and `crates/app/tests/secrets_pane.rs` with `feat/hosts-through-plugins` (it adds `git_hosts: Vec::new()` to a `SecretStatus` literal; this task adds a fixture function beside it). A3's later plans add "Also given to git for…" to the plugin rows of the same section.

**Files:**
- Modify: `crates/app/src/secrets_vm.rs` (`CONTAINER_GIT_CAPTION`, `CONTAINER_GIT_HELP`, `ContainerGitVm`, `SecretsVm.container_git`)
- Modify: `crates/app/src/views/settings/secrets.rs` (the group after the agent environment's)
- Modify: `crates/app/tests/common/secrets.rs` (`overview_with_container_git(state)`)
- Test: `crates/app/tests/secrets_vm.rs`, `crates/app/tests/secrets_pane.rs`

**Interfaces:**
- Consumes: `SecretsOverview.container_git: Option<AgentVariable>`; `origin_text`, `state_label`, `state_tone`, and the cleaning `secrets_vm_kept` applies to a variable's message and warning.
- Produces:
  ```rust
  pub const CONTAINER_GIT_CAPTION: &str = "Delivering from containers";
  pub const CONTAINER_GIT_HELP: &str = "The token Deliver pushes with, from [container_git] in secrets.toml. No agent is given it. Edit secrets.toml to change it.";
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ContainerGitVm { pub origin: String, pub state: &'static str, pub tone: StateTone,
      pub message: Option<String>, pub warning: Option<String> }
  // SecretsVm gains `pub container_git: Option<ContainerGitVm>`
  // crates/app/src/views/settings/secrets.rs, re-exported from views::settings
  pub const CONTAINER_GIT_ID: &str = "container-git";            // the group
  pub const CONTAINER_GIT_CAPTION_ID: &str = "container-git-caption";
  pub const CONTAINER_GIT_HELP_ID: &str = "container-git-help";
  pub const CONTAINER_GIT_ORIGIN_ID: &str = "container-git-origin";
  pub const CONTAINER_GIT_STATE_ID: &str = "container-git-state";
  pub const CONTAINER_GIT_MESSAGE_ID: &str = "container-git-message";
  pub const CONTAINER_GIT_WARNING_ID: &str = "container-git-warning";

  // crates/app/tests/common/secrets.rs
  /// The design's overview with `[container_git]`'s token, a command pointer, in `state`.
  pub fn overview_with_container_git(state: SecretState) -> SecretsOverview {
      SecretsOverview {
          container_git: Some(AgentVariable { state, ..variable("token", command("gh", 2)) }),
          ..design_overview()
      }
  }
  ```

- [ ] **Step 1: Write the failing tests.** Every `SecretsVm` literal in the app's tests gains `container_git: None`.
  - `crates/app/tests/secrets_vm.rs` (with `common::secrets::{command, design_overview, overview_with_container_git}`):
    ```rust
    #[test]
    fn the_container_push_token_is_a_row_of_its_own() {
        let before = secrets_vm(&design_overview());
        assert_eq!(before.container_git, None, "a file without the table shows none");
        let vm = secrets_vm(&overview_with_container_git(SecretState::Ok));
        assert_eq!(vm.container_git, Some(ContainerGitVm {
            origin: origin_text(&command("gh", 2), &[]),
            state: "Resolves",
            tone: StateTone::Ok,
            message: None,
            warning: None,
        }));
        assert_eq!(SecretsVm { container_git: None, ..vm }, before, "nothing else changed");
    }

    #[test]
    fn the_push_token_s_sentence_is_shown_cleaned() {
        let mut o = overview_with_container_git(SecretState::SignedOut);
        if let Some(token) = o.container_git.as_mut() {
            token.message = Some("gh has no login on this computer\n".into());
            token.warning = Some("\u{200b}".into());
        }
        let row = secrets_vm(&o).container_git.unwrap();
        assert_eq!((row.state, row.tone), ("Not signed in", StateTone::Warn));
        assert_eq!(row.message.as_deref(), Some("gh has no login on this computer"));
        assert_eq!(row.warning, None, "nothing left once cleaned draws no line");
    }
    ```
  - `crates/app/tests/secrets_pane.rs` (with the file's `open`, `label_of`, `is_shown`, `bounds` and `texts_within`):
    ```rust
    #[gpui_kit::test]
    fn the_container_push_token_shows_after_the_agent_environment_with_no_edit(cx: &mut TestAppContext) {
        let opened = open(cx, Some(overview_with_container_git(SecretState::Ok)));
        let window = opened.window;
        assert_eq!(label_of(cx, window, CONTAINER_GIT_CAPTION_ID).as_deref(), Some(CONTAINER_GIT_CAPTION));
        assert_eq!(label_of(cx, window, CONTAINER_GIT_HELP_ID).as_deref(), Some(CONTAINER_GIT_HELP));
        assert_eq!(label_of(cx, window, CONTAINER_GIT_ORIGIN_ID),
            Some(origin_text(&command("gh", 2), &[])));
        assert_eq!(label_of(cx, window, CONTAINER_GIT_STATE_ID).as_deref(), Some("Resolves"));
        assert!(!is_shown(cx, window, CONTAINER_GIT_MESSAGE_ID));
        let words = texts_within(cx, window, CONTAINER_GIT_ID);
        assert!(!words.iter().any(|w| w == CHANGE_LABEL || w == REMOVE_LABEL), "{words:?}");
        let (env, git) = (bounds(cx, window, AGENT_ENV_GROUP_ID), bounds(cx, window, CONTAINER_GIT_ID));
        assert!(env.origin.y < git.origin.y, "after the agent environment");
    }

    #[gpui_kit::test]
    fn a_file_without_the_table_draws_no_push_token(cx: &mut TestAppContext) {
        let opened = open(cx, Some(design_overview()));
        assert!(!is_shown(cx, opened.window, CONTAINER_GIT_ID));
    }
    ```

- [ ] **Step 2: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test secrets_vm --test secrets_pane`.

- [ ] **Step 3: Implement** the view model in `secrets_vm_kept` (the variables' own cleaning of `message` and `warning`) and the group in the section, after the agent environment's: `CONTAINER_GIT_CAPTION` and `CONTAINER_GIT_HELP`, then one row (the origin, the state's label with its mark in its tone, the message and the warning under it, each only when there is one), no actions. While the file cannot be used the row shows as the variables do.

- [ ] **Step 4: Run the task's checks:** `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test secrets_vm --test secrets_pane --test secrets_log --test link_secrets`; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app`.

- [ ] **Step 5: Commit:** `feat(app): show the container push token among the secrets`.

---

### Task 10: The guides and the acceptance list

`docs/isolation.md` and a paragraph each in `docs/limits.md` and `docs/agent-programs.md`. (`docs/workspaces.md`'s paragraph is Task 11's, with the row it describes.)

**Files:**
- Create: `docs/isolation.md`
- Modify: `docs/limits.md` (a section "Agents in containers" before "Not built / known gaps")
- Modify: `docs/agent-programs.md` (a section "Claude Code alone runs in a container" before "Not built yet"; the sentences that say the app does not read the programs status, corrected)
- Modify: `docs/sign-ins.md` (the same correction, in "Not built yet")

- [ ] **Step 1: Write `docs/isolation.md`**, in the voice of `docs/limits.md`, with these sections and facts (paths in examples are `/path/to/...`; no decision, plan, task, branch, R-number or fix-list item is named):
  1. **Folder, worktree or container.** A repository without source control: its agent works in the folder. With it: a worktree (a folder of its own under this runtime's home) or a container (Docker, on a clone of the repository in volumes of its own). The design's help text of the radio, quoted. A container agent is never a runtime: the daemon that runs it is.
  2. **Choosing.** Settings, Agent defaults, Isolation: the runtime's default for new agents (Worktree first). The first container agent on a runtime starts there: choose Container under Isolation in Settings (the group says `Docker is checked only once Container is chosen or an agent runs in a container.` until then), press Check, and build the image if it is not built. From then on New agent offers the other one as a second entry per repository (`<name> in a worktree` under Container; `<name> in a container` under Worktree while a container agent is open), so a runtime set back to Worktree keeps offering containers while one is open, once Docker has been checked (Check under Isolation). An intent started from a branch of this computer (a base branch, feedback) always gets a worktree.
  3. **What a container can and cannot touch.** Nothing of this computer's folders is mounted; it starts from what the remote has, so unpushed work and local-only branches are not in it; it runs as a user `agent` (uid 1000) with no capabilities, the engine's default network, at most 512 processes, and the memory and CPUs set under Isolation.
  4. **Finding Docker.** The design's sentence, in these words: `On Linux, docker in /usr/bin is found. On a Mac, Docker Desktop's docker is found where it links it, in /usr/local/bin or ~/.docker/bin. A docker anywhere else is found only on the daemon's PATH, or when the daemon is started by hand with --docker-bin and its path.` Then each state's sentence as the app shows it (ready, not installed, not running, too old, a file that cannot run, and the guard's), that SmithAgents never installs Docker, and that Docker is asked nothing until Container is chosen or an agent runs in a container.
  5. **The image.** Build image builds `smithagents-agent:1` from a Dockerfile in the daemon: a Debian slim base pinned by digest, `git` and `ca-certificates`, a fixed mise release checked against its SHA-256, and Claude Code through mise's own package; about a gigabyte and a few minutes; nothing is installed on this computer; the daemon never pulls an image and never builds one by itself; a failed build shows the engine's last line and is not tried again until Build image is pressed. Use my own image: its help text, quoted, and that the image must be on the runtime already.
  6. **The sign-in.** A container cannot use a folder or machine login: `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]` of `secrets.toml` (`claude setup-token` prints one).
  7. **Delivering.** `[container_git]` in `secrets.toml` (`token`, a pointer as `[agent_env]`'s are; `user`, default `x-access-token`; `host`, default `github.com`, the one host the token is offered to); the agent never holds it; Deliver changes pushes commits only (`Some changes are not committed, so they were not pushed.`); a remote on github.com gets Open compare page, where the owner opens the pull request; an ssh remote is refused.
  8. **Closing.** The volumes are removed when the agent closes; work that was not delivered asks first, and only Close and discard closes it anyway.
  9. **Limits.** Each container gets at most its memory and CPUs; on Docker Desktop the machine's memory and CPU readings do not see inside its virtual machine, so these caps are what holds a container there.
  10. **Volumes.** Each container agent has `sa-<id12>-work` (at `/work`) and `sa-<id12>-home` (at `/home/agent`), labelled `smithagents.home` and `smithagents.agent`. A volume of no agent the daemon knows is kept and never removed by the daemon. To find them by hand: `docker volume ls --filter label=smithagents.agent --format '{{.Name}} {{.Label "smithagents.agent"}} {{.Label "smithagents.home"}}'` lists each volume with its agent's id and its home's label; the agents a runtime knows are the `id` column of the `agents` table in its home's `smithagents.db` (`sqlite3 /path/to/home/smithagents.db 'select id from agents'`, on a copy or with the daemon stopped), and a volume whose agent is not among them belongs to no agent. The home label is the first 16 hex digits of the SHA-256 of the home's full path (`printf %s "$(realpath /path/to/home)" | shasum -a 256 | cut -c1-16`), so the volumes of a scratch home and of the everyday one are told apart with `--filter label=smithagents.home=<those 16 digits>`. To remove an agent's two: `docker volume rm sa-<id12>-work sa-<id12>-home` (`<id12>`: the first 12 hex digits of its id, without dashes). Restoring an older copy of the state database leaves the volumes of the agents made since then; they are found and removed the same way.
  11. **Going back to an older version.** A daemon from before containers refuses a state database that has run this version's migration (copy `smithagents.db` before upgrading) and a `secrets.toml` that holds `[container_git]` (`[container_git] is not a plugin id`: remove the table first).
  12. **Sandboxes.** One sentence: an agent in a container takes no sandbox; its container keeps it apart.
  13. **Manual check before release (for testers).** No automated test runs Docker, an agent program or the network. After a build, with `SMITHAGENTS_HOME` set to a scratch directory (`/path/to/scratch`) and Docker installed, check:
      1. Settings, Isolation: choose Container, press Check: `Docker <version> is ready.`, with Docker Desktop's `docker` found through `/usr/local/bin` or `~/.docker/bin` and no setting. Quit Docker and press Check: `Docker is installed but not running. Start it, then press Check.`
      2. Press Build image and confirm: `Building smithagents-agent:1…`, then `smithagents-agent:1 is built.` Then `docker run --rm smithagents-agent:1 claude --version` and `docker run --rm smithagents-agent:1 git --version` print their versions, and `docker run --rm --user 1000:1000 smithagents-agent:1 sh -c 'id -u; stat -c %u /work /home/agent'` prints `1000` three times. Once on an Apple silicon Mac and once on an x86-64 machine.
      3. With `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]`, New agent, `<repository>` (Container is the default since check 1), one small message: the reply streams in; a second message continues the same conversation.
      4. With a scratch repository of your own on github.com and a `[container_git]` token that may push to it: make a commit through the agent, press Deliver changes: `Delivered <7 hex> to origin as agent/<name>-<8 hex>.`; Open compare page opens the compare page; the remote has that branch and nothing else changed.
      5. Quit the daemon during a turn: at its next start, `docker ps -a --filter label=smithagents.agent` lists nothing. Do the same by stopping a turn from the app.
      6. Give containers 512 MB and ask for a task that needs more: the turn ends with `The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.`
      7. Remove an idle container agent's `sa-<id12>-work` by hand and send it a message: `The work of this agent's container is gone: its volume was removed outside SmithAgents. Close the agent.`
      8. Close a container agent with a commit that was not delivered: the second question appears; Cancel keeps the agent; Close and discard closes it and `docker volume ls --filter label=smithagents.agent` no longer lists its two volumes.
- [ ] **Step 2: `docs/limits.md`**, "Agents in containers": a container agent counts as a running agent for the queue's limit; its container gets at most the memory and CPUs set under Isolation (`docs/isolation.md`); on Docker Desktop the Now block's figures do not see inside Docker's virtual machine, so those caps are what holds a container there.
- [ ] **Step 3: `docs/agent-programs.md`**, "Claude Code alone runs in a container": the image holds Claude Code only; agy keeps its login in the system keyring, which a container cannot use, and Codex is not supported yet, so a container agent of either is refused with `agy does not run in a container yet. Choose Claude Code, or a worktree.` (or Codex's); a container agent's program is checked by its plugin's state only, since the image's `claude` is the one that runs. Then, since the app now reads the programs status, these sentences change (each replaced whole; the rest of each line stays):
  - `docs/agent-programs.md`, "The app's connect.": `The app does not read this status yet. Its connect reads the plugin list,` becomes `The app reads this status at connect, beside the secrets and sign-ins overviews, and again at each programs_updated; Settings' Isolation group draws the container engine's part of it. Its connect also reads the plugin list,` (with `programs_updated` in backticks, as the guide writes event names) and `It stops waiting for them only when the app reads this status instead.` becomes `Reading this status did not change the plugin list's read, which still waits for them.`
  - `docs/agent-programs.md`, "Who listens.": `The app does not read it yet.` becomes `The app reads the status again on it.`
  - `docs/agent-programs.md`, "What the app shows of it.": `It does not read GET /v1/programs: it reads the hold from the sign-ins overview.` (with its backticks) becomes `It reads the hold from the sign-ins overview; its read of GET /v1/programs serves the Isolation group.` (with `GET /v1/programs` in backticks).
  - `docs/agent-programs.md`, "Not built yet": in the first item, `The app does not have them, and does not read the status or the event yet. Until it does,` becomes `The app does not have them (it reads the status and the event, and its Isolation group's Check, shown while Docker is wanted, runs the same check as POST /v1/programs/check). Until it does,` (the route in backticks); the item `The app's connect reading GET /v1/programs: until then it still waits for agy's and Codex's checks through the plugin list.` becomes `The app's connect waiting for agy's and Codex's checks through the plugin list: it reads GET /v1/programs too, but the plugin list's read was not changed to use it.` (the route in backticks); in the item after it, `but it does not read GET /v1/programs, and the lines` becomes `and reads GET /v1/programs for its Isolation group, but the lines` (the route in backticks).
  - `docs/sign-ins.md`, "Try again for `limit` and `failing`, and their lines.": `The app does not read GET /v1/programs.` becomes `The app reads GET /v1/programs for its Isolation group only, and shows no line of these holds.` (the route in backticks).
  Install and Check again of a program, and the `limit` and `failing` lines, stay unbuilt, as those items say.
- [ ] **Step 4: Read the four files once for the vocabulary** (Workspace, never "Space"; runtime; no personal data; no decision, plan, task, branch or R-number), then `nice -n 10 cargo test -p smithagents-app --test vocabulary` (it reads every `docs/*.md` for the phrases that have a Workspace run somewhere) and `nice -n 10 cargo fmt --all --check` (unchanged).
- [ ] **Step 5: Commit:** `docs: isolation, Docker and the agent image, with the manual check before release`.

---

### Task 11: The New Workspace form's isolation row and its first-connect push

**Agent isolation** under the form's Runtime choice, for this computer and for another machine; a Container choice is kept with the runtime in `app-workspaces.json` and sent to that runtime's daemon once, at its first connect, or until an Isolation choice is made in Settings there. The design's last task of the app's part; it moves to B3's plan if that plan reworks the form first.

**Shared:** the New Workspace form (`crates/app/src/views/workspaces/form.rs`, `crates/app/src/views/workspaces/mod.rs`), `crates/app/src/workspaces.rs` (the list's file) and `crates/app/src/app_root.rs`; of the app's shared stores, the shell's `IntentsState` is read, and `ConnectionState` (`crates/app/src/shell_state/domains.rs`) gains the hook an Isolation choice sent from Settings calls (`crates/app/src/shell.rs` hands it in); Task 5's `DefaultsCoordinator` (`crates/app/src/views/settings/agent_defaults.rs`) calls it.

**Files:**
- Modify: `crates/app/src/workspaces.rs` (`Runtime.isolation`; `RUNTIME_ISOLATION`, a key of every kind of runtime beside `id`, `name` and `connect` (`RUNTIME_KEYS` stays `["kind"]`), read in `RuntimeReader::read` and written by `runtime_value` for both kinds and both orders; `WorkspaceList::add` and `add_runtime` take it; `set_runtime_isolation`; the keys' doc)
- Modify: `crates/app/src/views/workspaces/form.rs` (the row, in the New and Add runtime forms; `FORM_ISOLATION_ID`, `form_isolation_id`)
- Modify: `crates/app/src/views/workspaces/mod.rs` (`PageEvent::Create` and `PageEvent::AddRuntime` gain `isolation`)
- Modify: `crates/app/src/app_root.rs` (`create_workspace`, `create_workspace_async`, `add_runtime`, `add_runtime_async` pass it; `build_shell` hands each shell its `IsolationChosen` hook and the root keeps a subscription to that shell's `ConnectionState`, both holding the `(WorkspaceId, RuntimeId)` the shell was built for; the push at `ConnectionEvent::Connected`, in flight per runtime; `forget_runtime_isolation`)
- Modify: `crates/app/src/workspace_vm.rs` (`AGENT_ISOLATION_LABEL`, `isolation_push`)
- Modify: `crates/app/src/shell_state/domains.rs` (`IsolationChosen`; `ConnectionState::{isolation_chosen, set_isolation_chosen}`)
- Modify: `crates/app/src/shell.rs` (`ShellOptions::isolation_chosen`, handed to the connection as the commands are)
- Modify: `crates/app/src/views/settings/agent_defaults.rs` (`DefaultsCoordinator::set_defaults` calls the hook, through `cx.defer`, when it sends a `DefaultsControl::Isolation` save)
- Modify: `docs/workspaces.md` ("A new Workspace" and "The list's file") and `docs/isolation.md` (one more check in the list)
- Modify (callers of the changed signatures and the `Runtime` literal, each gaining `None` or `isolation: None`): `crates/app/tests/sign_ins_vm.rs` (a `Runtime` literal, near line 972), `crates/app/tests/another_machine.rs` (`PageEvent::Create`, near 3754), `crates/app/tests/several_runtimes.rs` (near 1913, 2554 and 2653), `crates/app/tests/runtimes_through_the_worker.rs` (near 437 and 773), `crates/app/tests/workspace_runtimes.rs` (`add` near 425, `add_runtime` at ten places), `crates/app/tests/workspaces.rs` (near 935, 1284 and 1486), `crates/app/tests/workspaces_older_app.rs` (near 543)
- Test: `crates/app/tests/workspaces.rs`, `crates/app/tests/workspaces_older_app.rs`, `crates/app/tests/workspace_vm.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/agent_defaults.rs`

**Interfaces:**
- Consumes: Task 4's `with_isolation_change` shape (here the whole record, `isolation.default` replaced); `IntentCommands::set_agent_defaults`; `ConnectionEvent::Connected`; `AppRoot::save_change` (and the persistence worker's save) as a rename uses them; `store.is_read_only()`.
- Produces:
  ```rust
  // crates/app/src/workspaces.rs
  pub struct Runtime { pub id, pub name, pub connect, pub place,
      /// Sent once to its daemon as the agent defaults' isolation, then removed, or removed
      /// unsent once an Isolation choice is made in Settings on it; only `Container` is ever
      /// written by the form, and only `"container"` is read.
      pub isolation: Option<Isolation> }
  impl WorkspaceList {
      pub fn add(&mut self, name: String, runtime_name: Option<String>, place: Place, isolation: Option<Isolation>) -> WorkspaceId;
      pub fn add_runtime(&mut self, workspace: &WorkspaceId, name: Option<String>, place: Place, isolation: Option<Isolation>) -> /* as today */;
      pub fn set_runtime_isolation(&mut self, workspace: &WorkspaceId, runtime: &RuntimeId, isolation: Option<Isolation>) -> bool;
  }
  // crates/app/src/workspace_vm.rs
  pub const AGENT_ISOLATION_LABEL: &str = "Agent isolation";
  /// The defaults to send for a runtime's kept isolation: `stored` with `isolation.default`
  /// set to `Container`; `None` when nothing is kept, what is kept is not `Container`, or
  /// nothing was read.
  pub fn isolation_push(kept: Option<Isolation>, stored: Option<&AgentDefaults>) -> Option<AgentDefaults>;
  // crates/app/src/views/workspaces/form.rs
  pub const FORM_ISOLATION_ID: &str = "form-isolation";             // the radio group, labelled AGENT_ISOLATION_LABEL
  pub fn form_isolation_id(isolation: Isolation) -> ElementId;   // "form-isolation-worktree", "form-isolation-container"
  // crates/app/src/shell_state/domains.rs
  /// Called when this shell's Settings sends an Isolation choice: the app forgets the
  /// isolation kept with the runtime that shell was built for (the one runtime its saves
  /// are sent to), whatever the daemon answers, so a push that failed earlier never undoes
  /// the choice.
  pub type IsolationChosen = Rc<dyn Fn(&mut App)>;
  impl ConnectionState {
      pub fn isolation_chosen(&self) -> Option<IsolationChosen>;   // a clone of the hook
      pub(crate) fn set_isolation_chosen(&mut self, hook: IsolationChosen);
  }
  // crates/app/src/shell.rs
  ShellOptions { pub isolation_chosen: Option<IsolationChosen>, .. }
  // crates/app/src/workspaces.rs (private, beside RUNTIME_ID, RUNTIME_NAME and RUNTIME_CONNECT)
  const RUNTIME_ISOLATION: &str = "isolation";
  ```

- [ ] **Step 1: Write the failing tests.**
  - `crates/app/tests/workspaces.rs` (its `read_json`, `write_file`, `id`, `A`, `B`, `build_example` and `ssh_runtime_json`; imports `smithagents_core::agent::Isolation` and `workspaces::{Place, RuntimeId, SshRuntime}`). Each test runs over this computer's runtime, another machine's and an item of `more_runtimes`, since the keys a runtime reads as its own differ by kind and the two orders of `runtime_value` differ:
    ```rust
    /// A runtime added to Studio, in its `more_runtimes`.
    const ITEM: &str = "5f0c6b7a-1d2e-4f3a-9b8c-7d6e5f4a3b2c";

    fn gpu_box() -> Place {
        Place::Ssh(SshRuntime::new(
            Destination::parse("dev@gpu.example").unwrap_or_else(|e| panic!("a destination: {e}")),
        ))
    }

    #[test]
    fn a_runtime_s_kept_isolation_is_written_read_back_and_removed() {
        let home = tempfile::tempdir().unwrap();
        let mut store = WorkspacesStore::new(home.path());
        let mut list = WorkspaceList::local_only();
        let container = Some(Isolation::Container);
        let studio = list.add("Studio".into(), None, Place::ThisComputer, container);
        list.add("Annex".into(), None, Place::ThisComputer, None);
        let far = list.add("build box".into(), None, Place::Ssh(SshRuntime::new(build_example())), container);
        let added = list.add_runtime(&studio, Some("gpu box".into()), gpu_box(), container).unwrap();
        store.save(&list).unwrap();
        let file = read_json(&store.path());
        assert_eq!(file["workspaces"][1]["runtime"], json!({"kind": "local", "isolation": "container"}));
        assert_eq!(file["workspaces"][1]["more_runtimes"][0]["isolation"], "container", "an added runtime's");
        assert_eq!(file["workspaces"][2]["runtime"], json!({"kind": "local"}), "None writes no key");
        assert_eq!(file["workspaces"][3]["runtime"]["isolation"], "container", "another machine's");
        let mut loaded = store.load().list;
        assert_eq!(loaded, list);
        let kept = [(studio.clone(), RuntimeId::of_workspace(&studio)), (studio.clone(), added),
            (far.clone(), RuntimeId::of_workspace(&far))];
        for (workspace, runtime) in &kept {
            let isolation = loaded.get(workspace).and_then(|w| w.find(runtime)).and_then(|r| r.isolation);
            assert_eq!(isolation, container, "{runtime:?}");
            assert!(loaded.set_runtime_isolation(workspace, runtime, None));
        }
        store.save(&loaded).unwrap();
        let file = read_json(&store.path());
        assert_eq!(file["workspaces"][1]["runtime"], json!({"kind": "local"}));
        assert!(file["workspaces"][1]["more_runtimes"][0].get("isolation").is_none(), "{file}");
        assert_eq!(file["workspaces"][3]["runtime"], ssh_runtime_json());
    }

    #[test]
    fn an_isolation_this_version_never_sends_is_kept_as_it_came() {
        for value in ["worktree", "somewhere-new"] {
            let home = tempfile::tempdir().unwrap();
            let mut far = ssh_runtime_json();
            far["isolation"] = json!(value);
            let mut item = ssh_runtime_json();
            item["id"] = json!(ITEM);
            item["destination"] = json!("dev@gpu.example");
            item["isolation"] = json!(value);
            write_file(home.path(), &json!({"version": 1, "last_opened": A, "workspaces": [
                {"id": A, "name": "Studio", "runtime": {"kind": "local", "isolation": value},
                    "more_runtimes": [item]},
                {"id": B, "name": "build box", "runtime": far}]}));
            let mut store = WorkspacesStore::new(home.path());
            let loaded = store.load();
            assert_eq!(loaded.notice, None);
            for workspace in [id(A), id(B)] {
                let found = loaded.list.get(&workspace).unwrap_or_else(|| panic!("{workspace:?} is listed"));
                assert_eq!(found.usable().count(), if workspace == id(A) { 2 } else { 1 });
                assert!(found.usable().all(|runtime| runtime.isolation.is_none()), "{value} is never sent");
            }
            store.save(&loaded.list).unwrap();
            let file = read_json(&store.path());
            assert_eq!(file["workspaces"][1]["runtime"]["isolation"], value, "this computer's, as it came");
            assert_eq!(file["workspaces"][1]["more_runtimes"][0]["isolation"], value, "an added runtime's");
            assert_eq!(file["workspaces"][2]["runtime"]["isolation"], value, "another machine's");
        }
    }
    ```
    (`Destination` from `smithagents_client::remote`, as `build_example` uses it. The list puts `local` back first, so Studio is the file's second entry.)
  - `crates/app/tests/workspace_vm.rs`:
    ```rust
    #[test]
    fn the_push_changes_only_the_default_isolation() {
        let mut stored = AgentDefaults { queue_limit: Some(2), ..AgentDefaults::default() };
        stored.isolation.container.memory_mb = 8192;
        stored.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
        let sent = isolation_push(Some(Isolation::Container), Some(&stored)).unwrap();
        assert_eq!(sent.isolation.default, Isolation::Container);
        assert_eq!(AgentDefaults { isolation: IsolationSettings { default: Isolation::Worktree, ..sent.isolation.clone() }, ..sent }, stored);
        assert_eq!(isolation_push(None, Some(&stored)), None);
        assert_eq!(isolation_push(Some(Isolation::Worktree), Some(&stored)), None, "only Container is ever sent");
        assert_eq!(isolation_push(Some(Isolation::Container), None), None);
    }
    ```
  - `crates/app/tests/app_root.rs` (its `ShellFactory` with `FakeIntents` as `intent_commands`):
    - The form (its `open_form`, `chosen`, `click`, `drawn`, `type_text`, `open_id`, `press` and `read_json`):
      ```rust
      #[gpui_kit::test]
      fn the_form_keeps_container_with_the_new_runtime(cx: &mut TestAppContext) {
          let dir = tempfile::tempdir().unwrap();
          let home = dir.path().to_owned();
          let TwoOpened { window, root, .. } = open_form(cx, &home);
          assert_eq!(chosen(cx, window, FORM_ISOLATION_ID), "Worktree", "Worktree first");
          click(cx, window, WHERE_SSH_ID);
          assert!(drawn(cx, window, form_isolation_id(Isolation::Container)), "for another machine too");
          click(cx, window, WHERE_LOCAL_ID);
          click(cx, window, form_isolation_id(Isolation::Container));
          assert_eq!(chosen(cx, window, FORM_ISOLATION_ID), "Container");
          click(cx, window, NAME_INPUT_ID);
          type_text(cx, window, "Studio");
          click(cx, window, CREATE_ID);
          let id = open_id(cx, &root);
          assert_eq!(read_json(&home.join(WORKSPACES_FILE))["workspaces"][1],
              json!({"id": id.as_str(), "name": "Studio", "runtime": {"kind": "local", "isolation": "container"}}));

          // The first choice, Worktree, keeps nothing.
          press(cx, window, "cmd-shift-o");
          click(cx, window, NEW_WORKSPACE_ID);
          type_text(cx, window, "Annex");
          click(cx, window, CREATE_ID);
          assert_eq!(read_json(&home.join(WORKSPACES_FILE))["workspaces"][2]["runtime"], json!({"kind": "local"}));
      }
      ```
    - The three pinned tests, `a_read_only_list_sends_nothing` and the Settings test below, with helpers the builder adds to the file: `write_list_keeping(home, local: Option<&str>, studio: Option<&str>)` (`write_list`'s two Workspaces, `last_opened` Studio, each runtime object holding `"isolation"` when given), `isolation_shells(home, stored, fake) -> ShellFactory` (`feedback_shells`' shape: each shell's model is `ShellModel::new()` with `Action::AgentDefaultsLoaded(stored.clone())` applied and NOT connected, `intent_commands: Some(fake.clone())`), `open_root_with(cx, home, shells, list_read_only) -> (WindowHandle<Root>, Entity<AppRoot>)` (`open_listed_with`'s body with those shells), and `connection(cx, root, to: Connection)` (dispatches `Action::ConnectionChanged(to)` on `shell_state(cx, root)`, then `cx.run_until_parked()`). The connect sends `AgentDefaultsLoaded` before it says `Connected` (`crates/app/tests/link.rs`' connect-order test), so the defaults are there when the push runs.
      ```rust
      fn stored() -> AgentDefaults {
          let mut stored = AgentDefaults { queue_limit: Some(2), ..AgentDefaults::default() };
          stored.isolation.container.memory_mb = 8192;
          stored
      }

      #[gpui_kit::test]
      fn the_runtime_s_isolation_is_sent_once_at_its_first_connect(cx: &mut TestAppContext) {
          let home = tempfile::tempdir().unwrap();
          write_list_keeping(home.path(), None, Some("container"));
          let fake = Rc::new(FakeIntents::default());
          fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));   // any Ok: saved
          let (_window, root) =
              open_root_with(cx, home.path(), isolation_shells(home.path(), &stored(), &fake), false);
          connection(cx, &root, Connection::Connected);
          let sent = isolation_push(Some(Isolation::Container), Some(&stored())).unwrap();
          assert_eq!(*fake.calls.borrow(), [IntentCall::SetDefaults(sent)]);
          let saved = read_json(&home.path().join(WORKSPACES_FILE));
          assert!(!saved.to_string().contains("isolation"), "{saved}");
          connection(cx, &root, Connection::Reconnecting);
          connection(cx, &root, Connection::Connected);
          assert_eq!(fake.calls.borrow().len(), 1, "sent once");
      }

      #[gpui_kit::test]
      fn a_failed_send_keeps_the_runtime_s_isolation(cx: &mut TestAppContext) {
          let home = tempfile::tempdir().unwrap();
          write_list_keeping(home.path(), None, Some("container"));
          let fake = Rc::new(FakeIntents::default());
          fake.queue(Err(FakeIntents::api_error(503, "store_unavailable", "x")));
          fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));
          let (_window, root) =
              open_root_with(cx, home.path(), isolation_shells(home.path(), &stored(), &fake), false);
          connection(cx, &root, Connection::Connected);
          assert_eq!(fake.calls.borrow().len(), 1);
          let kept = read_json(&home.path().join(WORKSPACES_FILE));
          assert!(kept.to_string().contains("\"isolation\":\"container\""), "{kept}");
          connection(cx, &root, Connection::Reconnecting);
          connection(cx, &root, Connection::Connected);
          assert_eq!(fake.calls.borrow().len(), 2, "sent again at the next connect");
          let saved = read_json(&home.path().join(WORKSPACES_FILE));
          assert!(!saved.to_string().contains("isolation"), "{saved}");
      }

      #[gpui_kit::test]
      fn a_runtime_with_no_isolation_sends_nothing(cx: &mut TestAppContext) {
          let home = tempfile::tempdir().unwrap();
          write_list_keeping(home.path(), None, None);
          let fake = Rc::new(FakeIntents::default());
          let (_window, root) =
              open_root_with(cx, home.path(), isolation_shells(home.path(), &stored(), &fake), false);
          connection(cx, &root, Connection::Connected);
          assert!(fake.calls.borrow().is_empty());
      }

      #[gpui_kit::test]
      fn a_read_only_list_sends_nothing(cx: &mut TestAppContext) {
          let home = tempfile::tempdir().unwrap();
          write_list_keeping(home.path(), None, Some("container"));
          let fake = Rc::new(FakeIntents::default());
          let (_window, root) =
              open_root_with(cx, home.path(), isolation_shells(home.path(), &stored(), &fake), true);
          connection(cx, &root, Connection::Connected);
          assert!(fake.calls.borrow().is_empty(), "another app process holds the list");
      }

      /// Studio's two runtimes each keep Container. Build box's push gets no answer (in
      /// flight); its Settings sends an Isolation choice (the shell calls its hook at the
      /// send: `agent_defaults.rs` pins that call); the person goes back to Laptop, within
      /// the same Workspace. Build box's key is gone and Laptop's kept, whatever answer
      /// comes later (`Stopped` included), and Laptop's own push is sent while build box's
      /// is in flight: the in-flight mark is per runtime.
      #[gpui_kit::test]
      fn an_isolation_choice_sent_from_settings_forgets_only_its_own_runtime_s_key(cx: &mut TestAppContext) {
          let home = tempfile::tempdir().unwrap();
          write_two_runtimes_keeping(home.path());
          let fake = Rc::new(FakeIntents::default());
          let (window, root) =
              open_root_with(cx, home.path(), isolation_shells(home.path(), &stored(), &fake), false);
          show(cx, window, &root, &build_box());
          connection(cx, &root, Connection::Connected);
          assert_eq!(fake.calls.borrow().len(), 1, "build box's push, in flight");
          let hook = root
              .read_with(cx, |root, cx| {
                  root.shell().read(cx).services().connection.read(cx).isolation_chosen()
              })
              .unwrap_or_else(|| panic!("the root hands each shell its hook"));
          cx.update(|cx| hook(cx));
          cx.run_until_parked();
          show(cx, window, &root, &RuntimeId::of_workspace(&studio()));
          let saved = read_json(&home.path().join(WORKSPACES_FILE));
          assert!(saved["workspaces"][1]["more_runtimes"][0].get("isolation").is_none(),
              "build box's key, the choice's runtime, is forgotten: {saved}");
          assert_eq!(saved["workspaces"][1]["runtime"]["isolation"], "container",
              "Laptop's, the runtime shown now, is kept: {saved}");
          fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));
          connection(cx, &root, Connection::Connected);
          assert_eq!(fake.calls.borrow().len(), 2, "Laptop's push is sent: the in-flight mark is per runtime");
          fake.answer(Err(LinkError::Stopped));   // build box's push ends as a stopped link ends it
          cx.run_until_parked();
          let saved = read_json(&home.path().join(WORKSPACES_FILE));
          assert!(saved["workspaces"][1]["more_runtimes"][0].get("isolation").is_none(), "{saved}");
          assert!(saved["workspaces"][1]["runtime"].get("isolation").is_none(),
              "Laptop's push was answered: {saved}");
          let pushed = isolation_push(Some(Isolation::Container), Some(&stored()))
              .unwrap_or_else(|| panic!("a push"));
          assert_eq!(*fake.calls.borrow(), [IntentCall::SetDefaults(pushed.clone()), IntentCall::SetDefaults(pushed)]);
      }
      ```
      `write_two_runtimes_keeping(home)` writes Local (keeping nothing) and Studio (`STUDIO`, last opened) whose first runtime is this computer and whose `more_runtimes` holds build box (`BUILD_BOX_RUNTIME`, `crates/app/tests/several_runtimes.rs`' `build_box_runtime` object), each with `"isolation": "container"`; `BUILD_BOX_RUNTIME`, `build_box()` and `show(cx, window, root, runtime)` are copies of `several_runtimes.rs`' (`show` calls `AppRoot::show_runtime`). Studio opens at its first runtime, Laptop.
  - `crates/app/tests/agent_defaults.rs` (Task 5's file): `open_isolation`'s body moves into `open_isolation_with(cx, defaults, programs, isolation_chosen: Option<IsolationChosen>)`, which puts it in the shell's options, and `open_isolation` calls it with `None` (its callers unchanged). Then:
    ```rust
    #[gpui_kit::test]
    fn an_isolation_choice_tells_the_app_when_it_is_sent(cx: &mut TestAppContext) {
        let told = Rc::new(Cell::new(0usize));
        let hook: IsolationChosen = {
            let told = told.clone();
            Rc::new(move |_: &mut App| told.set(told.get() + 1))
        };
        let (opened, _programs) =
            open_isolation_with(cx, isolated(Isolation::Container), None, Some(hook));
        let window = opened.window;
        opened.fake.queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));
        pick(cx, window, MEMORY_ID, memory_item_id(8192));
        assert_eq!(told.get(), 0, "a memory change tells nothing");
        opened.fake.queue(Err(FakeIntents::api_error(503, "store_unavailable", "the store cannot be read")));
        click(cx, window, isolation_option_id(Isolation::Worktree));
        assert_eq!(told.get(), 1, "a choice sent tells the app, one the daemon refuses too");
        click(cx, window, isolation_option_id(Isolation::Worktree));   // no answer queued: in flight
        assert_eq!(told.get(), 2, "told at the send, before any answer");
        click(cx, window, isolation_option_id(Isolation::Worktree));
        assert_eq!(told.get(), 2, "nothing is sent while a save is in flight, so nothing is told");
        assert_eq!(calls(&opened).len(), 3);
    }
    ```

- [ ] **Step 2: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test workspaces --test workspaces_older_app --test workspace_vm --test app_root --test agent_defaults`.

- [ ] **Step 3: Implement.**
  - The list: `"isolation"` (`RUNTIME_ISOLATION`) is a key of every kind of runtime, as `id`, `name` and `connect` are, and `RUNTIME_KEYS` stays `["kind"]` (it is this computer's place keys only; another machine's are `SSH_RUNTIME_KEYS`). `RuntimeReader::read` reads it beside `name` and `connect`: the value `"container"` is `Some(Isolation::Container)` and pushes `RUNTIME_ISOLATION` onto `own`; any other value, `"worktree"` included, is `None` and stays outside `own`, so `kept_layout` keeps it as it came. `runtime_value` writes `(RUNTIME_ISOLATION, isolation.map(|_| "container"))` for every kind, in both orders (after `connect` for the first runtime, and after `connect` for a `more_runtimes` item); `None` removes a key read as `"container"` (it is then in `own`, and `filled` drops an own key written as `None`) and leaves a kept value alone. The keys' doc (`workspaces.rs`, above `FILE_KEYS`) names `RUNTIME_ISOLATION` among the keys of every kind. Every `Runtime { … }` literal gains `isolation: None`. `isolation_push` answers `Some` only for `Some(Isolation::Container)` with defaults read.
  - The form: a radio **Agent isolation** (`FORM_ISOLATION_ID`) with Worktree (selected first) and Container under the Runtime choice, in the New form and the Add runtime form, whatever the place's kind; Create and Add send `isolation: (choice == Container).then_some(Isolation::Container)`.
  - The push: when `AppRoot` builds a shell (`build_shell`, called at the start, on a switch and by `show_runtime`), it subscribes to that shell's `ConnectionState`, capturing `(workspace.id, runtime.id)` in the subscription (kept with the shell, replaced with it). On `ConnectionEvent::Connected`: nothing when the list is read only or those ids are in `isolation_pushes: HashSet<(WorkspaceId, RuntimeId)>` (the in-flight mark, per runtime); else the runtime's kept isolation is read from the list by those ids, and `isolation_push(kept, intents.agent_defaults())` (that shell's `IntentsState`), when `Some`, is sent through that shell's `intent_commands()`, the ids put in `isolation_pushes`, the answer awaited in a task of `AppRoot`. The answer takes the ids out of `isolation_pushes`; `Ok` is `set_runtime_isolation(&workspace, &runtime, None)` and the list saved as a rename saves it; an error has its code logged (`LinkError::logged`) at `info` as "the runtime's isolation is sent at its next connect", and the key kept. Nothing reads `shown_runtime()` for the push.
  - An Isolation choice made in Settings: `build_shell` sets `options.isolation_chosen` to a hook holding `cx.weak_entity()` and the shell's `(workspace.id, runtime.id)`, which calls `AppRoot::forget_runtime_isolation(&workspace, &runtime, cx)` (nothing when the list is read only or nothing is kept; else `set_runtime_isolation(…, None)` and the save, as above). `shell.rs` hands it to the `ConnectionState` (`set_isolation_chosen`). `DefaultsCoordinator::set_defaults`, for `DefaultsControl::Isolation`, when it sends (after its busy and not-connected checks, once the command is spawned) and the connection holds the hook, calls it through `cx.defer`: the runtime forgotten is the one the shell was built for, the save's own, whatever the daemon answers and whatever runtime is shown by then. (A detached task could not wait for the answer past a switch: the shell's link stops with it, and its commands end `Stopped`.)
  - Decision 16's rule, so: the key is sent at most until it is forgotten, by a push answered `Ok` or once an Isolation choice is made in Settings on that runtime; a push that failed is tried again at the next connect only while neither happened. A choice the daemon refuses still forgets the form's choice: the person saw the error under the radio and can choose again.
- [ ] **Step 4: Docs.** `docs/workspaces.md`, "A new Workspace": the row **Agent isolation** (Worktree, or Container), for either kind of runtime; a Container choice is kept with the runtime and given to its daemon the first time the app connects to it, then forgotten; it is forgotten too, never sent, once an Isolation choice is made in Settings on that runtime, and a send that failed is tried again at the next connect only until then; after that the choice is in Settings, Agent defaults, Isolation (`docs/isolation.md`). "The list's file": the optional key `isolation` of a runtime, read only as `"container"` (any other value is kept as it came and sends nothing), and that it is removed once sent or once an Isolation choice is made in Settings on that runtime. `docs/isolation.md`'s list gains: `9. Make a Workspace whose runtime is this computer with Agent isolation Container: once it connects, Settings, Isolation shows Container, and app-workspaces.json no longer holds the key.`
- [ ] **Step 5: Run the task's checks:** `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test workspaces --test workspaces_older_app --test workspace_vm --test app_root --test agent_defaults --test workspace_runtimes --test several_runtimes --test runtimes_through_the_worker --test another_machine --test sign_ins_vm --test workspaces_log --test vocabulary`; `nice -n 10 cargo fmt --all --check`; clippy on `smithagents-app`.
- [ ] **Step 6: Commit:** `feat(app): the New Workspace form's agent isolation, sent to the runtime's daemon at its first connect`.

---

## After the last task

- **The coordinator** runs the full check on the branch's last commit, then the whole-branch review (Opus) before the merge, and the advisor before the merge (as every merge into `main`).
- **Merging `main`:** take `main` into the branch first; set `PROTOCOL` to the number on `main` plus one with its history line after `main`'s (if `feat/hosts-through-plugins` merged first with 16, this is 17); run `cargo run -q -p contractgen -- generate` and commit the three files; judge the lints against `main`'s count. `crates/server/src/api/mod.rs`, `crates/server/src/service/containers.rs`, `crates/core/src/agent.rs` and `crates/smithagentsd/tests/daemon_process.rs` then merge line by line; `crates/server/src/engine/call.rs` too (both branches delete its `CLONE_TIMEOUT`). If A3 is on `main` by then, its `git::CLONE_TIMEOUT` in `crates/server/src/git/credential.rs` stays A3's, with its value and doc, for A3's own clone (`repo_coord.rs`, `hosts/clone.rs`); the container's clone in `crates/server/src/service/containers.rs` keeps `smithagents_core::agent::CONTAINER_CLONE_TIMEOUT`, and `CLONE_TIMEOUT` leaves that file's `use crate::git::{…}`. The same holds whichever branch merges second. `crates/client/src/api/mod.rs`'s `LONG_OP_TOTAL_TIMEOUT` doc is also merged by hand: it keeps both lists, A3's `clone_repo` and its sentence, and this plan's `create_agent_with` and `deliver_agent` with the sentence that every create is now bounded by it (`crates/client/src/api/agents.rs` merges by separate hunks).
- **Real runs:** R2 is the coordinator's (the commands in "Real runs" above, from the worktree's root, once Task 1 is committed and while no full check runs). R3 and R4 are the owner's, with the built image. The guide's list maps to the design's runs: checks 1 to R1, 2 to R2, 3 to R3, 4 to R4, 5 to R5, 6 to R6, 7 to R7; 8 and 9 are this plan's app.
- **Left for later, each named where it belongs:** agy's package in the image (`small-fixes-list.md` item 19); "Open pull request…" beside Deliver (A3); the program rows above the Isolation group (E1's sixth plan); the Sandbox part, sandbox entries and marks, and `docs/sandboxes.md` (sandboxes plan 4).
