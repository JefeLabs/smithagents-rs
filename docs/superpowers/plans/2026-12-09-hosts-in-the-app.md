# Hosts in the App, Plan 4a, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-09.** Built: all twelve tasks (the whole-plan review approved it, and its fix wave followed); before them, Tasks 1 to 3 were built and approved, then A3 took `main` `31774e9b` (B4 plan 3 merged) at `eaa805e3`, so `PROTOCOL` is 17 on the branch and B4 plan 3's files are here (the review of that merge corrected this plan: `.superpowers/roadmap/drafts/a3-take-main-2-review.md`, ruled in `.superpowers/roadmap/a3-take-main-2-rulings.md`). "A3 plan 4a", the first half of the hosts design's plan 4: hosts in the app, GitHub through the daemon, the daemon's side of the meeting with Deliver. Written against the branch `feat/hosts-through-plugins` at `cbcc1a43` (plans 2a, 2b and 3 built; `main` `6eaa656c` taken in; `PROTOCOL` 16 on the branch, raised once by plan 2a). Its pre-flight (`.superpowers/roadmap/drafts/a3p4-preflight.md`: BLOCKS 1, WRONG 8, SMALL 12) is ruled (`.superpowers/roadmap/a3p4-rulings-1.md`, decision 241) and applied here, and so is its second pre-flight (`.superpowers/roadmap/drafts/a3p4-preflight2.md`: WRONG 2, SMALL 11; `.superpowers/roadmap/a3p4-rulings-2.md`, decision 243). Built on `feat/hosts-through-plugins`, in the worktree `.worktrees/hosts-github-actions`, after plan 3. **Twelve tasks (1 to 7, 8a, 8b, 9, 10 and 11a), none waiting for B4 plan 3.** Plan 4b ("What plan 4b carries", at the end: the agent bar's button, the guides and B4's texts) is drafted later, against `main` once B4 plan 3 is on it and A3's branch has taken it. No migration. `PROTOCOL` is not raised: Task 3 extends A3's history line. Plans 2a, 2b, 3, 4a and 4b merge into `main` together (decision 170, W6).

**Goal:** The app shows each repository's host and where a plugin's secret goes, clones a hosted repository from Settings or from a repository's record, and has the pull request's form ready for the agent bar; the daemon refuses an undelivered container agent's pull request, gives a container's clone and push the sign-in of the plugin that holds the remote's host when `[container_git]` has none for it, through the same guards as the daemon's own clone, and fills the compare page from that plugin's declaration; GitHub's whole path is tested through the daemon.

**Architecture:** On the daemon: the clone address's pure rule (`remote_identity` and the address check) moves to `smithagents_core::hosts`, which the app links; `check_pull_request` gains `not_delivered` and reads the holder once; the draft says whether its action offers a draft; B4's two scripts get the clone's guards on their credentialed git calls, and the push checks the address through a remote of its own (`sa-push`); `AgentEnvSource` gains two default methods (`held_git`, `held_compare`) that the sign-in service answers through `crate::hosts` with the plugin manager and the secrets service, so `AgentService` holds no plugin manager; B4's `compare_url` is replaced by `crate::hosts::fill_compare` over the holder's `compare`. On the app: a `HostsState` domain entity holds `GET /v1/repos/hosts`' answer, which a `HostsWatch` reads (at connect, after an add or a switch, on a host plugin's change) through a new `HostCommands` trait; Settings' rows draw from it; the "Add repository" form gains the clone choice; the Record panel gains `Clone to <runtime>…`; the pull request's view model and form are built (Task 11a), for plan 4b's bar to open.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, serde, schemars (core's `schema` feature); GPUI through `gpui-kit` and its headless `test-support` harness; the git CLI (never through a shell, but inside the container's own scripts); `fake-docker` (`crates/server/tests/bin/fake-docker`, through `smithagents_test_support::FakeDocker`); `tools/contractgen`. No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md`. Read, before any task: every "Corrections from …" section (plan 1, fix-list 28, plan 2a, plan 2b, plan 3), then "The host role (H1)", "The role `clone_url` (H2)", "A repository's host (H3)", "From a pushed branch to a pull request (H4)", "Where this part meets B4 (H7)", "The app (H9)", "Every sentence the daemon writes (new)", "How it is tested", "Compatibility" and "Real runs this part needs". Plans 2a (`docs/superpowers/plans/2026-12-08-generic-host-pieces.md`), 2b (`docs/superpowers/plans/2026-12-08-the-clone.md`) and 3 (`docs/superpowers/plans/2026-12-09-github-as-a-host.md`) are this plan's contract, as built: where their text and the code differ, the code holds, and this plan names the code. This plan's "Decisions made while planning" hold over the design's text; the design's and B4's design's corrections they make are in `.superpowers/roadmap/drafts/a3p4-design-corrections.md`, which the coordinator adds to both designs in the commit that adds this plan. The coordinator's runs this plan rests on: `.superpowers/roadmap/recordings/git/remote-vcs-2026-12-08.md` (its 2026-12-09 sections) and `.superpowers/roadmap/recordings/docker/R2-FINDINGS-2026-12-09.md` (its last section).

---

## Global Constraints

**Carried from the brief, word for word**

- A provider's work lives in its plugin (decision 170); the daemon's and the app's new files name no provider (the no-provider test's list grows with them).
- Tests run no real program but `git` against local folders under the test's own folder (every git command with `GIT_CONFIG_NOSYSTEM=1`: this machine's `/usr/bin/git` reads a system file naming the `osxkeychain` helper), never a network host, `gh`, `docker` or the app's window; nothing captures the screen or opens a native dialog.
- No token, URL with user info, path or typed text in any log line, error, event or `Debug`.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Every item lands in the task that first uses it. Clippy with the lints exits 0 with no `error` line, the six counted lints never rise; each builder records the count before its first edit and shows each test red on its subject before its code; `contractgen check` after any change to a wire type or its doc comments.
- A Workspace never "Space" and never runs on a machine; where agents run is a runtime; a container or a sandbox is never a runtime. Comments and guides name no decision, plan, task, branch or review item.
- **Every path that gives git a host's token (a container's clone, a push, a fetch) runs with `GIT_ALLOW_PROTOCOL=https` and the address check** (Task 5: for the clone, `ls-remote --get-url` and no configured `remote.origin.url` or `pushurl`, the clone naming its remote `origin` itself; for the push, a remote of its own whose fetch and push addresses git names).

**Carried from `rules.md` and plans 2a, 2b and B4 plan 3**

- Work only in the worktree and on the branch given. Never push, merge, run `gh`, amend, force, `git reset --hard` or bare `git stash`; install nothing; never stop or signal a process the builder did not start (a desktop app and its own daemon run on this machine). Never run `node` or `docker`. Builders never load the machine on purpose.
- A stand-in program a test writes is a guarded script: it starts with `#!` and holds, within its first five lines, one line with both `STAND_IN_WARM_UP` and `exit`; it is written and warmed through `smithagents_test_support::shell_script` (which does both) or warmed through `smithagents_test_support::warm`, never another way. `fake-docker` writes its own stubs and its git shim (Task 5) with the same two first lines.
- No test sets or clears its own process's environment (`std::env::set_var`); a test gives a child its variables on that child's own `Command`, or through `fake-docker`'s control files. A cargo command line may carry a variable for the run (Task 1's red).
- **The daemon's git in a test** is plan 2b's `common::clone::World` stand-in where a test reaches the clone; `with_git_program` and `with_git_timeout` are task-locals lost across `tokio::spawn`, `spawn_blocking` and `detached`. **The container's git in a test** is this computer's git, run by `fake-docker` under `env -i` behind the git shim of Task 5, with the fake's `remotes` rewrite to local bare repositories.
- **Every test plugin manager's finder** is `CommandFinder::new(vec![<the test's own empty folder>])` (plan 2a's `common::hosts::manager` does this).
- Words: `crates/server/tests/vocabulary.rs` fails on "Workspace" anywhere in `crates/server/src` and `crates/core/src`, comments too; `crates/app/tests/vocabulary.rs` reads the app's sources for a Workspace that runs somewhere. The daemon says "this runtime", "the daemon", "plugin", "host". The engine is "the container engine", its program `docker`.
- Lints: no `unwrap`/`expect` outside `#[test]` functions and `#[cfg(test)]` modules (a helper in a `tests/` file returns a `Result` or uses `unwrap_or_else(|e| panic!("…: {e}"))`; a poisoned lock is `.lock().unwrap_or_else(PoisonError::into_inner)`); every `pub fn` returning a `Result` has `# Errors`; no function, tests included, over about 100 lines after `rustfmt`; no `as` cast that can wrap; no `allow` of the six counted lints. `unsafe_code` stays forbidden. `clippy::too_many_arguments` is met by grouping arguments.
- `Debug`: a type that holds a token, a path, an address, a sentence from a plugin or a row, or typed text has a hand-written `Debug` that prints none of them.
- Test repositories are `octo/alpha`-style; made-up hosts are `git.example.com`, `git.example.org`, `example.invalid`; an address a test must never reach is on loopback port 9 (`https://127.0.0.1:9/…`, where nothing listens); the made-up tokens are the existing fixtures' (`made-up-clone-token-0123`, `containers.rs`' `PUSH_TOKEN`, `plugin_e2e.rs`' `TOKEN`).
- **The no-provider test** (`crates/server/tests/no_provider_names.rs`, `FILES`, paths relative to `crates/server`) reads every file this plan creates, the app's included (as `../app/src/…` and `../app/tests/…`), and refuses `gh`, `glab` and any word holding `github`, `gitlab`, `bitbucket` or `gitea`, and an empty file. Each task appends the files it creates; a file it only changes is not added. So a new file's text never names a provider, its tests included.

**Added by this plan**

- **Sentences.** Every sentence a person reads is quoted from the design, from B4's code as it is, or from this plan's Decisions (Decision 26 lists the new ones). The app shows the daemon's sentences as they come, through `shown_text` at `MAX_SHOWN_MESSAGE_CHARS` where a plugin's or a row's words are in them; the clone's six refusals are shown as written, never re-capitalized (Decision 20).
- **The app's log** holds counts, codes and ids, never an identity, an address, a path, a branch, a title or a sentence, **from Task 11a on**: until Task 11a changes it, `views::agents::notify` writes a notice's text at `debug`, as on `main` (Decision 22).
- **Waits.** A clone from the app waits the client's `LONG_OP_TOTAL_TIMEOUT` (30 minutes; re-exported as `smithagents_client::LONG_OP_TOTAL_TIMEOUT` by Task 9); the hosts read waits `HOSTS_READ_WAIT` (20 s: the daemon answers within 15); every other command the shell's command timeout.
- **Shared stores.** Tasks 8a to 11a touch the app's shared stores (`crates/app/src/model.rs`, `crates/app/src/shell_state/domains.rs`, `crates/app/src/shell_state/facade.rs`, `crates/app/src/shell.rs`), which B4 plan 3 also changes; "Files shared with other branches" names each hunk.

**The wire and the numbers**

- Two changes of the wire: `PullRequestDraft` gains `offers_draft` (Task 3), and `DeliverAnswer`'s doc no longer names a host (Task 7, a doc: the schema and its hash change, no member does). `PROTOCOL` stays A3's: 17 on the branch since A3 took `main` with B4 plan 3's 16 (`eaa805e3`); Task 3 extended A3's history line, and Task 7 adds none in `crates/core/src/lib.rs`. After each change: `nice -n 10 cargo run -q -p contractgen -- generate`, then `nice -n 10 cargo run -q -p contractgen -- check` exit 0, and the three generated files are committed (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`). Never edit a generated file by hand.
- No migration: nothing new is stored (the next free state migration, `0020`, stays free).

**The checks of every task.** Every cargo command under `nice -n 10`, in the foreground, with the longest timeout (600000 ms). Before the first edit, the clippy count of each crate the task touches: `nice -n 10 cargo clippy -p <crate> --all-targets -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap` (its `warning:` lines counted). Each step "run them; they fail" runs only the named tests and shows each failing on its subject (a test of a new function may fail by not compiling); a test that only adds coverage of code that already exists is shown failing against the change named beside it, then that change is put back. At the end: the touched crates' `--lib` whole and each touched integration target whole (`api` takes `--features test-util`), `nice -n 10 cargo fmt --all --check`, the same clippy exiting 0 with no `error` line and its count not above the first, and, where the wire changed, `contractgen check`. Then one commit, in the style of `git log`, with a body that says what changed and why, ending with the session's co-author trailer. **The full check is the coordinator's** (`bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root), judged by `cargo test exit 0` and the three other exits, and `clippy baseline warnings` not above the count of the `main` the branch last took.

## Decisions made while planning

1. **Plan 4 is two plans; this one, 4a, builds now.** The pre-flight's split (W1): Tasks 1 to 7, 8a, 8b, 9, 10 and 11a need nothing of B4 plan 3 (B4 plans 1 and 2 are on `main` and in A3's branch, so the daemon's side of the meeting with Deliver does not wait); plan 4b holds what changes B4 plan 3's own files (its agent bar, `isolation_vm::DELIVERY_NOTE`, `docs/isolation.md`, its secrets row's help), and is drafted against `main` once B4 plan 3 is on it and A3 has taken it. Tasks 8a to 11a share files with B4 plan 3's Tasks 3, 5, 6, 8 and 9, hunk by hunk ("Files shared"); their taking of `main` was a hand merge of separate hunks, done at `eaa805e3`: B4 plan 3's side is on the branch, and Tasks 6 to 11a edit beside it. *Cost if wrong:* none; plan 4b is written against what B4 plan 3 built.
2. **Task 1 is the branch's next commit, and holds every note carried "for plan 4's first commit"**: plan 2b's fix-round review N1, N3 and N4 (`.superpowers/roadmap/drafts/a3p2b-fixwave-review.md`) and the merge review's M1 to M3 (`.superpowers/roadmap/drafts/a3-take-main-review.md`). N2, N5, N6 and M4 landed with plan 3's commit. N3's design half (Correction 4's sentence) is one line of the design in the same commit. *Cost if wrong:* none.
3. **H2's rule lives in core, one copy** (plan 3's "For plan 4", item 2). `remote_identity` (pure) and the clone address's check move from `crates/server` to `smithagents_core::hosts`, with the two refusals' sentences; the server re-exports them, so plan 2b's and D6's callers keep their paths. The app applies H2 where `Clone to <runtime>…` is offered and again when it is sent (`record_clone_address`); the daemon still checks every clone (`clone_source`). `record_clone_address` takes only an ASCII address and compares the identity with the record's `repository` value by ASCII case folding (S7: `remote_identity` folds case with Unicode's rules, which turn U+212A KELVIN SIGN into `k`, so an address naming another path could read as the record's own). `remote_identity`'s doc example `gitlab.example.com/…` becomes `git.example.com/…` (the no-provider test reads core's `hosts.rs`); its unit tests stay in `repo_identity.rs`, which names providers and is not read by that test. *Cost if wrong:* a non-ASCII record address gets no `Clone to…` (GitHub's plugin keeps only ASCII names).
4. **"No repository here" is read from the app's hosts list, not `GET /v1/repos/match`**, which refuses a request without a `branch`, and a repository record has none. The list holds each repository's identity, made by the same `git::origin_url` and `remote_identity` the match uses. While the list is not known, the clone is not offered. *Cost if wrong:* a repository whose `origin` could not be read in time (`unreadable`, no identity) is not seen as here and the clone is offered; it goes into another folder, which is no harm.
5. **The hosts are read by a watch, not a sixth reread of the link's `forward`.** The route may take 15 s and the link's rereads give up at 3 s (`LIMITS_READ_TIMEOUT`); `forward` is also B4 plan 3's Task 3's. A `HostsState` domain entity (as `SignInsState` twins `SecretsState`) holds the answer and notifies only when it changes; the dispatcher makes it emit `HostsEvent::ReadWanted`, which wakes no view, on an added repository, a switched source control, a plugins load, and a `plugin_updated` event of a plugin whose kept `provides` holds `host` (S6: `PluginManager::publish_status` publishes one after every sync of every resource; `PluginsState` keeps `provides`, which `for_event` strips). A snapshot asks nothing: the `Connected` that follows it reads. `HostsWatch` (as `AlertsWatch`) reads at a connect and on each ask: one read at a time, no start sooner than `HOSTS_REREAD_GAP` (2 s) after the last, an ask while a read is out or within the gap giving exactly one more, each waiting `HOSTS_READ_WAIT` (20 s). A failed read drops what the app held (`RepoHostsUnknown`) and is tried again only at the next ask or connect. *Cost if wrong:* a host plugin's change seen up to one event later.
6. **`HostCommands` is a trait of its own** (`crates/app/src/link/hosts.rs`), not new `AgentCommands` methods: B4 plan 3 changes `AgentCommands` and every fake of it. It gains a method in the task that first calls it (`repo_hosts` in Task 8a, `clone_repo` in Task 9, `agent_pull_request_draft` and `open_agent_pull_request` in Task 11a). *Cost if wrong:* none.
7. **`not_delivered` is for a container agent only** (`isolation == Container` and no `delivery`), not for every agent `works_on_host()` calls not on the host (plan 2a's "For later plans" asked plan 4 to decide with it): a Docker Sandboxes worktree agent has no Deliver, its branch reaches the host as a worktree agent's does, and the sentence would send it to a button it does not have. *Cost if wrong:* such an agent whose branch is not on the host gets a run the plugin's plan refuses ("not on the host"), as a worktree agent's does.
8. **Small fix 66 lands with `not_delivered` (Task 3)**, the one task that touches `check_pull_request`: the holder and its binding come from the one `served` read `host_of` made, and the second `host_holder` lookup and the invented sentence `No plugin serves this host.` go. *Cost if wrong:* none.
9. **`PullRequestDraft` gains `offers_draft: bool`.** The form offers `Open as a draft` "when the action declares `draft`", and the app cannot tell which action the role binds (it is not on the wire); a guess from the plugin's action list would be a second reading of the role's binding rule. `#[serde(default)]`; A3's `PROTOCOL` history line gains it. *Cost if wrong:* one wire member.
10. **Decision 236's guard on B4's scripts (Task 5), before the seam widens which token flows (Task 6).** The design's W4(c) says plan 4 rewrites no script; its Correction 4 and decision 236 make plan 4 carry the guard into B4's clone and push, so W4(c) holds for everything but the guard lines (the correction is written in `a3p4-design-corrections.md`). Both scripts are written out in Task 5. Their rules:
    - **Every clone and push** runs with `GIT_ALLOW_PROTOCOL=https` set on that one git command (never script-wide: the push script's local fetch is the `file` transport) and `-c protocol.http.allow=never` (small fix 64). Both clone lines carry `--origin origin`, so no configured `clone.defaultRemoteName` names the remote after a configured one and fetches from its address (the coordinator's run on both gits, `recordings/git/remote-vcs-2026-12-08.md`).
    - **With a token**, the credentialed command also carries decision 225's `-c http.sslVerify=true -c "http.<address>.sslVerify=true"`, `-c core.hooksPath=/dev/null`, and `GIT_SSL_NO_VERIFY` unset. Before it, an address holding `=` is refused, and so is any address git does not name byte for byte (decision 228).
    - **The clone** asks `git ls-remote --get-url "$3"` in the empty work volume, and goes on only when the configuration names no `remote.origin.url` or `remote.origin.pushurl` (`git would clone from another address than the remote's`).
    - **The push** (B1, confirmed on both gits: a `pushInsteadOf` is unseen by `ls-remote --get-url`, and a global `[remote "origin"]` adds its own `url` and `pushurl`) adds the address as a remote named `sa-push` in its fresh bare repository. It goes on only when `git remote get-url --all sa-push` and `git remote get-url --push --all sa-push` each print exactly one line, the address byte for byte, and then pushes to `sa-push` by name. The `--push --all` check is the push's guard (a push to `sa-push` goes to its push addresses only); the `--all` one is belt and braces.
    - **Every other container call** of both scripts runs with `env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER` (W4), the push script's `mktemp` and its trap's `rm` included.
    - **A refusal** is a line the script prints to standard error with exit 1, which B4's existing sentences carry (`The clone of the repository failed: <line>.`, `The push to origin failed: <line>.`); no Rust mapping is added.
    - **The class (decision 243).** These checks catch the common settings that would steer the clone or the push: an `insteadOf` or `pushInsteadOf`, a configured `origin` or push remote, a default remote name, a `vcs`. **The image's whole git configuration is the person's own**: a configuration that redirects in another way (a conditional include keyed to the clone's folder, which the coordinator showed in the built image) is the person's choice in their own image. Whatever it does, git's helper gives the token only to the exact host `$7` (or `$4`) names; a hook of the image's own runs with the token in its environment, as anything in the person's image may. Its list of helpers is emptied and the daemon's helper is keyed to `https://<that host>`, so a redirect to another host is given no token (plan 2b's tests show it on both gits). The built image holds no git configuration. **Stop rule:** a further configuration key found to steer the clone or the push goes on the fix list, not into a new round, unless it gives the token to another host.
    - **The test fake.** `fake-docker` gains a git shim (Task 5): it records the script's protocol list and hands git `file` in its place (the run's own list passes as it is), so no test's clone or push reaches a network host and a canary transport can still be shown stopped; a test asserts on its record that every call holding the token was given exactly `https`. It answers the address questions without its own rewrite to local bare repositories. The image's git (2.47.3) answers both kinds of question (R2's last section).

    *Cost if wrong:* an image whose own git configuration rewrites the remote's address (an owner's image) cannot clone or push with a token until that rule is removed; the line says so.
11. **The boundary of those checks** (the race the pre-flight's B1 asked to state, and the class decision 243 ruled). The credentialed container calls read only the image's configuration (the system's and the image's own `/home/agent`: the setup and the push run in one-shot containers that mount the work volume alone, not the home volume) and, for the push, a fresh bare repository's own. The agent never writes any of these: the clone runs into the empty work volume before the agent's first turn, and the push fetches from the work volume with no token. So no check-then-call race is open to the agent. **The image's whole git configuration is the person's own** (its CA and proxy, its conditional includes, a hook it defines by name, any setting that redirects the clone or the push past the checks), as they own their host git's. A hook defined by name there still runs on git 2.54 and later, past `core.hooksPath`. Whatever it does, git's helper gives the token only to the exact host it is keyed to; a hook of the image's own runs with the token in its environment, as anything in the person's image may. The built image holds no git configuration. Plan 4b's `docs/hosts.md` says so in these words. A further configuration key found to steer the clone or the push goes on the fix list (decision 243's stop rule), unless it gives the token to another host. *Cost if wrong:* none beyond the person's own image.
12. **The seam: two default methods on `AgentEnvSource`** (W4(a)): `held_git(host) -> HeldGit` (the holder's credential, resolved now, and what a refusal says) and `held_compare(host) -> Option<String>` (the holder's template, nothing resolved), each answering nothing by default. Two methods, not one: Deliver reads the compare page whatever gives the token, and a provider command must not run for a remote that `[container_git]` already serves. `SignInSources` gains both as required methods (as its `container_git` is: a source that forgets them does not compile); `DaemonSources` answers through `crate::hosts::{held_git, held_compare}` with its plugin manager and secrets service; `SignInService` passes its overview's rows (`overview()` reads the cached derivation and starts no check) to `held_git`, for the row's words. `AgentServiceConfig` gains no field. *Cost if wrong:* a source other than the sign-in service (a test's) gives no host's sign-in unless it overrides them.
13. **`[container_git]` wins for its own host only** (call 14 with decision 177, which came after the design: its token is given to one host). The holder is asked when `[container_git]` gives nothing for the remote's host: no table, or a token for another host. A `[container_git]` token for the remote's host that does not resolve still refuses (`agent_env_unresolved`), and the holder is not asked. *Cost if wrong:* an owner with a broken `[container_git]` pointer and a signed-in plugin is told to fix the pointer rather than delivering with the plugin.
14. **The holder is asked only for a host it could hold**: the remote's https authority in ASCII lower case (B4's `remote_host`), and only when `is_host_name` takes it (no port, no user); the token then goes with the helper keyed to that held name, never to the raw authority. *Cost if wrong:* none.
15. **Deliver's refusal** (W4(b), decision 177, W8, S12). "A holder on" is a plugin that holds the host, is turned on, and whose role has `git` (`HeldGit::signs_in`): then `Delivering needs a token for <host>. Sign in to <plugin> on this runtime, or add [container_git] with a token to secrets.toml.`, followed by ` <why>.` when `HeldGit::why` says why it gave none. For a holder that is not ready, `why` is its own state's sentence, `<plugin> cannot run now: <its status's sentence>` (`holder_state`'s); for a ready holder whose secret did not resolve, it is `<plugin>'s sign-in on this runtime: <its row's message>` (the row's own state's words when it has no message, as `clone_refused` reads them). It is left out when that plugin has no row. With no holder on: `Delivering needs a token for <host>: add [container_git] with a token to secrets.toml.` When `[container_git]`'s token is for another host and no sign-in was given, B4's `HOST_HINT` (` [container_git]'s token is given only to its host (github.com unless the table names another).`) follows, as it already follows a failed clone's sentence. A remote whose host `is_host_name` refuses (a host that is not a full host name: a port, no dot, a `.` or `-` at either end, or a character other than a-z, 0-9, `.` and `-`) is refused with `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` (`DELIVERY_HOST_NOT_PLAIN`), followed by `HOST_HINT` when `[container_git]`'s token is for another host and no sign-in was given. *Cost if wrong:* wording.
16. **The compare page is read whatever the holder's state** (a link needs no sign-in, and what the owner sees after a delivery does not change when the plugin is off, ruling S19), and `fill_compare` fills nothing (answers `None`) for a `{base}` or `{head}` with a `/`-separated part that is empty, `.` or `..` ("Corrections from plan 3", item 1), or for a remote whose path is not at least two plain parts (no part empty, `.` or `..`; no `?` or `#`). `{path}` is the remote's own spelling, its trailing `/` then one `.git` dropped; each filled value percent-encoded but for `A-Za-z0-9-._~/`. *Cost if wrong:* none seen.
17. **`DeliverAnswer`'s doc** says `compare_url` is "only for a remote on github.com"; Task 7 rewrites it, which changes the schema and its hash: the three generated files are made again; no history line (a doc). *Cost if wrong:* none.
18. **`Also given to git for <hosts>.` is drawn on the secret's row only.** The app has no Plugins section in Settings, and no screen shows a plugin's hosts; the secret's row (Settings, Secrets) is where the secret is. `PluginStatus.git_hosts` stays unread by the app. *Cost if wrong:* one line under a plugin's name in a later Plugins screen.
19. **A clone from the app waits the client's 30 minutes** (`LONG_OP_TOTAL_TIMEOUT`, the design's "up to the client's 30 minutes"), and the app checks the typed address, trimmed, with core's rule before it sends (`clone_address`, the daemon's own sentences); the path field's `CLONE_UNSUPPORTED_TEXT`, now untrue, is reworded (Decision 26). The link sends `Action::RepoAdded` for a clone as it does for an add. *Cost if wrong:* an app that lost its daemon shows the form busy until the connection drops.
20. **The clone's six refusals are shown as the daemon writes them** (W5): `repo_error_text` gives an unknown code's message its first letter upper-cased, which would read `Git.example.com refused the clone: …`. One function, `hosts_vm::clone_error_text`, shows `clone_not_https`, `invalid_clone_source`, `clone_in_progress`, `clone_hooks_would_run`, `clone_refused` and `clone_failed` through `shown_text` at `MAX_SHOWN_MESSAGE_CHARS`, and every other refusal as `repo_error_text` does; Tasks 9 and 10 both use it. *Cost if wrong:* none.
21. **`Clone to <runtime>…` closes its dialog when Clone is pressed with a folder the app takes**; the clone then runs in the Record panel's command slot (every other action of the pane waits, as for its other actions), its button reading `Cloning <identity>…`; done is a notification `Cloned <identity> into <path>.`, a refusal or no answer a notification titled `Could not clone the repository` with `clone_error_text`'s sentence. A dialog held open for up to ten minutes would stop the app. `HostAction`'s `Debug` is hand-written and prints the variant only (S5: `Clone` holds an address). *Cost if wrong:* the refusal is read in a notification rather than in the dialog.
22. **The pull request's form is built now and opened by plan 4b's bar** (W1). Task 11a builds the offer rule, the form and its request, `HostCommands`' two methods and `HostsState::host_of`, and opens the form through `pull_request_form::open`, which its tests call. An agent whose intent is not loaded yet is not offered one (S8: else an idea's agent is offered one the daemon refuses). `views::agents::notify` logs a notice's title and kind, never its text (W6's first half: a refused draft, and after Task 6 a Deliver refusal, would log a repository's or a row's words). A log test (`hosts_log.rs`) holds the hosts read, the clone and the form to it. The form's first line names the draft's base, not one edited after. Once its request is sent the form cannot be closed (Cancel is off, Escape does nothing) until the answer, the timeout or a dropped connection ends the wait. *Cost if wrong:* one debug line less detailed for every agents notice.
23. **The pins plan 3 leaves for plan 4** ("For plan 4", items 3 and 4): GitHub's synced `clone_url` is checked through core's `record_clone_address` in `plugin_e2e.rs`; GitHub's `provides` holding `host`, its `git_hosts` and its token's `SecretStatus.git_hosts` being `["github.com"]`, and an empty `not_honoured`, are pinned in the real-daemon test (`the_real_daemon_runs_packed_wasm_plugins_and_survives_a_panic`), since the in-process harness builds its secrets service with no plugin and no manager view. *Cost if wrong:* none.
24. **The pull request's draft for a test plugin whose action has no `draft`** needs a manifest variant: `common::hosts::host_manifest_without_draft` (Task 3). *Cost if wrong:* none.
25. **No new crate, no migration**, and the client gains only the re-export of `LONG_OP_TOTAL_TIMEOUT` from its private `api` module (Task 9): plans 2a and 2b added its four calls. *Cost if wrong:* none.
26. **Texts this plan writes** (the design gives none):
    - **App:** `Enter a local folder here. To clone from an address, choose A clone of a hosted repository.` (the path field, for an address typed there); `Clone` (the add form's button with the clone choice); `Could not clone the repository` (a notification's title); `Nothing was cloned: this record no longer offers the same clone. Close this and try again once it does.` (`CLONE_RECORD_CHANGED_TEXT`: the record's clone dialog, when Clone is pressed after the record or the hosts stopped offering the same clone); `This box takes a folder on the runtime; the address comes from the record.` (`CLONE_ADDRESS_IN_FOLDER_TEXT`: the record's clone dialog, for an address typed in its folder box).
    - **The container scripts' lines** (S3 and B1): `the address holds an =, so the token is not given to it`; `git could not say which address it would use`; `the image's git configuration changes the address git would use, so the token is not given to it`; `git would clone from another address than the remote's`; `git would push to another address than the remote's`.
    - **Deliver's refusal:** `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` (`DELIVERY_HOST_NOT_PLAIN`, Decision 15).

## Review Focus

1. **A host's token given where it must not go from a container.** It must not go:
   - over a transport other than https (a configured `vcs` program);
   - after a redirect to http;
   - to an address the image's git would rewrite for a fetch or for a push alone, or to a push address of its own;
   - to another address than the remote's through a configured `origin` (its `url` or `pushurl`: refused with `git would clone from another address than the remote's`) or a default remote name (which `--origin origin` overrides);
   - to an address holding `=`;
   - in the variables of a call that does not carry it, or with a list of transports other than `https` alone, or past a hook of the image's own hook folder;
   - from the holder, for a remote with a port, or for a host `[container_git]` serves.

   The image's whole git configuration is the person's own (decision 243): the checks catch the common settings, a configuration that redirects in another way is the person's choice in their own image, and git's helper gives the token only to the exact host it is keyed to, while a hook of the image's own runs with the token in its environment, as anything in the person's image may. A further configuration key found to steer the clone or the push goes on the fix list, not into a new round, unless it gives the token to another host.

   Pinned by Task 5's `a_configured_transport_never_runs_with_the_token`, `an_address_the_image_s_git_would_rewrite_is_never_given_the_token`, `an_origin_of_the_image_s_own_is_never_given_the_token`, `a_push_only_rewrite_is_never_given_the_token`, `a_push_address_of_the_image_s_own_is_never_given_the_token`, `an_address_holding_an_equals_sign_is_never_given_the_token`, `the_token_s_variables_are_only_in_the_two_calls_that_carry_it`, `every_call_holding_the_token_was_given_https_alone`, `a_hook_path_of_the_image_s_own_never_runs_with_the_token` and the unit test's `--origin origin`; and Task 6's `a_remote_with_a_port_never_gets_the_token` and `container_git_for_the_remote_s_host_wins_and_the_holder_is_not_asked`.
2. **A compare page that climbs out of its repository.** A branch `../../user` or a remote `…/octo/../alpha` filled into the address. Pinned by Task 7's `a_part_that_climbs_fills_nothing`.
3. **A record's clone address naming another repository or host.** `Clone to <runtime>…` offered for a `clone_url` of another repository, another host, a user, a port, a hidden character or a non-ASCII letter that folds to ASCII. Pinned by Task 2's `a_record_s_clone_address_is_used_only_for_its_own_repository` and Task 10's `a_clone_address_of_another_repository_offers_no_clone`.
4. **A clone that outlives the command timeout.** The Settings form or the Record panel giving a ten-minute clone up at 60 s and saying the daemon is silent. Pinned by Task 9's `a_clone_waits_longer_than_the_command_timeout` and Task 10's `the_record_s_clone_waits_longer_than_the_command_timeout`.
5. **A pull request offered or drafted for an agent that cannot have one, or a box that does nothing.** A container agent not delivered, an idea's agent (also before the intents are loaded), a host not ready, not listed or not binding pull requests; `Open as a draft` for an action without `draft`. Pinned by Task 3's `a_container_agent_not_delivered_is_refused_before_its_host` and `the_draft_says_whether_its_action_offers_a_draft`, and Task 11a's `pull_request_offered_follows_the_design_s_rule` and `the_form_offers_a_draft_only_when_the_action_does`.

## Files shared with other branches

**`feat/isolation-in-the-app` (B4 plan 3), merged into `main` and taken into this branch at `eaa805e3`.** B4 plan 3's side of each file below is already on the branch, so each task here edits beside it; the lists say what each side holds (`crates/server/tests/bin/fake-docker` is the same on `main` and B4 plan 3, so Task 5's change of it meets nothing):

- `crates/server/src/service/containers.rs`:
  - **B4 plan 3:** Task 2 adds `ContainerCode::ImageBuilding` and two sentences; Task 6 passes `CONTAINER_CLONE_TIMEOUT` to the container's clone and drops `CLONE_TIMEOUT` from `use crate::git::{…}`.
  - **Here:** Task 6 changes `git_env_for`, `PushGit`, `Checked`, `remote_host`'s doc, `deliver`'s refusal and `clone_refused`, and removes `DELIVERY_CREDENTIAL_MISSING`; Task 7 removes `compare_url`, `percent_encoded` and `compare_url_is_github_s_only` and changes `deliver`'s answer.
  - **Touched by both:** the `use crate::git::{…}` line and the unit tests `each_code_has_its_wire_word_status_and_a_quiet_debug` and `the_fixed_sentences_are_the_design_s`.
- `crates/server/src/service/mod.rs`: the `pub use containers::{…}` list (B4 plan 3 Task 2 adds two names; Task 6 here replaces `DELIVERY_CREDENTIAL_MISSING` with `delivery_needs_token`). One line, both sides.
- `crates/core/src/agent.rs`: B4 plan 3 Task 6 adds `CONTAINER_CLONE_TIMEOUT` after `DeliverAnswer`; Task 7 here rewrites `DeliverAnswer`'s doc, the lines above it.
- `crates/core/src/lib.rs` (`PROTOCOL` and its history): both; the coordinator sets the numbers. The three generated wire files: made again after the merge, never merged by hand.
- `crates/app/src/lib.rs` (`pub mod` lines: B4 plan 3's `deliver_vm`, `isolation_vm`; here `hosts_vm`, `pull_request_vm`) and `crates/app/src/views/mod.rs` (B4 plan 3's `agent_bar`; here `hosts_watch`, `pull_request_form`).
- `crates/app/src/link.rs`: B4 plan 3 Tasks 3 and 6 (`mod programs;`, its `pub use`, `AgentCommands`); Task 8a here adds `mod hosts;` and `pub use hosts::HostCommands;` beside them, and `impl HostCommands for DaemonLink` lives in `link/hosts.rs`.
- `crates/app/src/model.rs`: B4 plan 3 Task 3 adds `Action::ProgramsLoaded`, `Action::ProgramsUnknown` and `ShellModel::programs`; Task 8a here adds `Action::RepoHostsLoaded`, `Action::RepoHostsUnknown` and `ShellModel::repo_hosts`, beside them.
- `crates/app/src/shell_state/domains.rs`:
  - **B4 plan 3:** Task 3 adds `IntentsState::programs`, the dispatcher's arms for its two actions and `ConnectionState::{program_commands, set_program_commands}`; Task 11 adds the connection's isolation hook.
  - **Here:** Task 8a adds `HostsState`, `HostsEvent`, `ShellServices::hosts`, the dispatcher's arms and `ConnectionState::{host_commands, set_host_commands}`; Task 11a adds `HostsState::host_of`.
- `crates/app/src/shell_state/facade.rs`: B4 plan 3 Task 3 (the compat `program_commands` pair); Task 8a here (the `HostsState` entity made, seeded and put in `ShellServices`; the compat `host_commands` pair).
- `crates/app/src/shell.rs`: B4 plan 3 Tasks 3 and 11 (`ShellOptions::program_commands`, the hook); Task 8a here (`ShellOptions::host_commands`, also in `Shell::new`'s destructuring of `ShellOptions`; `HostsWatch` made beside `AlertsWatch`; `Shell::hosts_watch`).
- `crates/app/src/view_models.rs`: B4 plan 3 Tasks 6 and 7 (`CONTAINER_COMMAND_TIMEOUT`, the New agent entries, `AgentMark`, `AgentRowVm.marks`); Tasks 8b and 9 here (`RepoRowVm.host`, `repo_rows`' third argument, `ADD_CHOICES`' fourth entry, `CLONE_UNSUPPORTED_TEXT`'s words).
- `crates/app/src/views/settings/repositories.rs`: B4 plan 3 Task 5 adds `id: None` to the `ADD_CHOICES` loop's `OptionVm`; Tasks 8b and 9 here draw the host line and the address field and change the add's button and slot; neither touches the other's lines.
- `crates/app/src/views/settings/mod.rs`: B4 plan 3 Task 5 builds the Isolation group in `SettingsPane::new`; Task 8b here hands `services` to `RepositoriesSection::new` (which takes `&ShellServices` and observes `services.hosts` among them) in the same function.
- `crates/app/src/secrets_vm.rs`, `crates/app/src/views/settings/secrets.rs`: B4 plan 3 Task 9 (`ContainerGitVm`, `SecretsVm.container_git`, its group; one `SecretsVm` literal in `crates/app/tests/secrets_vm.rs`); Task 8b here (`SecretRowVm.git_line`, drawn under a plugin's row; no test on either side holds a `SecretRowVm` literal).
- `crates/app/src/views/agents/mod.rs`: B4 plan 3 Task 7 makes `notify_link_error` and `notify_unreachable` `pub(crate)`; Task 11a here changes `notify`'s debug line.
- The app's tests both sides change: `crates/app/tests/architecture_remed.rs`, `settings_pane.rs`, `view_models.rs`, `model.rs`, `common/mod.rs` (`pub mod programs;` and `pub mod hosts;`, in name order); and Task 11a's `crates/app/tests/hosts_log.rs`, whose `AgentCommands` fake gains B4 plan 3's `close_agent_discarding` and `deliver_agent` (and `create_agent`'s second argument) in the task.

---

## Tasks

### Task 1: The clone's carried notes

A failed clone's take-back never follows a link put in place of a folder it made; the docs of `create_lock` and `add_clone` name what they hold; three tests say what they test.

**Files:**
- Modify: `crates/server/src/git/clone.rs` (`CloneFolder::take_back`)
- Modify: `crates/server/src/repo_coord.rs` (the doc of `Inner::create_lock`; the doc of `RepoCoordinator::add_clone`)
- Modify: `docs/superpowers/specs/2026-12-06-hosts-through-plugins-design.md` ("Corrections from plan 2b", item 4: its sentence about a call with no credential)
- Test: `crates/server/tests/clone_folders.rs`, `crates/server/tests/clone.rs`, `crates/server/tests/clone_hosts.rs`

**Interfaces:**
- Consumes: `CloneFolder { path, made }` (`path` canonical from `begin_clone`, made as real folders); `clone_folders.rs`' `Fx`, `fx.clone(name)`, `fx.w.{hold_fetch_in, fail_fetch_in, fetching_in, release_in, path}`, `ReleaseIn`, `failed_as_planned`, `gits()`, `a_sandboxed_folder_agent_in(&fx, name)`.
- Produces: nothing new.

- [ ] **Step 1: Record the clippy count of `smithagents-server`.**
- [ ] **Step 2: Write the failing test** in `crates/server/tests/clone_folders.rs` (N1; the stand-in keys its hold by its working folder before it waits, so the rename under a held fetch still fails it):
  ```rust
  #[tokio::test]
  async fn a_link_put_in_place_of_a_folder_the_clone_made_is_never_followed() {
      for (real, version) in gits() {
          let fx = Fx::new(&real, &version).await;
          let keep = fx.w.path("elsewhere/c/keep");
          std::fs::create_dir_all(keep.parent().unwrap_or_else(|| panic!("no parent")))
              .unwrap_or_else(|e| panic!("{version}: {e}"));
          std::fs::write(&keep, "kept").unwrap_or_else(|e| panic!("{version}: {e}"));
          fx.w.hold_fetch_in("a/b/c");
          fx.w.fail_fetch_in("a/b/c");
          let _release = ReleaseIn(&fx.w, &["a/b/c"]);
          let (failed, ()) = tokio::join!(fx.clone("a/b/c"), async {
              fx.w.fetching_in("a/b/c").await;
              // Another program of the same user swaps a folder the clone made for a link.
              std::fs::rename(fx.w.path("a/b"), fx.w.path("a/b-moved"))
                  .unwrap_or_else(|e| panic!("{version}: {e}"));
              std::os::unix::fs::symlink(fx.w.path("elsewhere"), fx.w.path("a/b"))
                  .unwrap_or_else(|e| panic!("{version}: {e}"));
              fx.w.release_in("a/b/c");
          });
          assert!(failed_as_planned(failed, false, &version), "{version}");
          assert!(keep.is_file(), "{version}: the take-back followed the link");
      }
  }
  ```
  And M3's third case, `a_clone_registers_while_a_sandboxed_folder_agent_holds_none_of_its_git_folders`: as `a_clone_whose_hooks_folder_is_in_a_sandboxed_folder_agents_folder_is_refused_and_taken_back`, with `a_sandboxed_folder_agent_in(&fx, "plain")` open and the clone's `core.hooksPath` set the same way to `<root>/elsewhere/hooks` (a folder outside `plain`): the clone registers (`Ok`), and its folder holds `.git`. It is shown failing against `register_clone` refusing every clone while any sandboxed folder agent is open (a one-line change of `refuse_repo_under_folder_agents`' call, put back after).
- [ ] **Step 3: Run them; the first fails** (the take-back removes `elsewhere/c`): `nice -n 10 cargo test -p smithagents-server --test clone_folders`.
- [ ] **Step 4: Implement N1.** At the top of `CloneFolder::take_back`: unless `tokio::fs::canonicalize(&self.path)` answers `self.path` itself, remove nothing, and log at `warn` `a clone's folder was not taken back: it no longer resolves to itself` (no path). This covers both branches (a made folder and one given empty).
- [ ] **Step 5: N3 and N4, and the docs.**
  - `crates/server/tests/clone.rs`, `the_credential_is_only_in_the_two_calls_that_reach_the_host`: a call that holds no token must have `GIT_ALLOW_PROTOCOL` `<unset>` only when it is one of `clone_command`'s (it holds `protocol.http.allow=never`); a call that holds the token must have `https`; the strict reads and the fill, which keep an inherited value, are not asserted. Shown failing first by running the old test with `GIT_ALLOW_PROTOCOL=file` on the cargo command's line, then passing with it.
  - `crates/server/tests/clone_hosts.rs`: `assert_eq!(given.credential.token.expose(), TOKEN);` becomes `assert!(given.credential.token.expose() == TOKEN, "the credential does not hold the holder's secret");`.
  - `repo_coord.rs`: `create_lock`'s doc reads "… by `set_source_control`, and by `add_repo` and `register_clone` around their folder check and the insert, …"; `add_clone`'s doc says the second locked step is "the overlap checked again, then, under the creation lock too, the open sandboxed folder agents, and the repository registered", and its `# Errors` gains `sandbox_folder_refused` and `not_repo_root`.
  - The design's "Corrections from plan 2b", item 4: "A call with no credential runs without the variable (an inherited one is removed)." becomes "A call `clone_command` builds with no credential runs without the variable (an inherited one is removed)."
- [ ] **Step 6: Run the task's checks:** `--lib` of `smithagents-server`; `--test clone_folders --test clone --test clone_hosts --test no_provider_names`; fmt; clippy.
- [ ] **Step 7: Commit:** `fix(server): a clone's take-back never follows a link put in place of a folder it made`.

---

### Task 2: The clone address's rule in core

`smithagents_core::hosts` holds `remote_identity` and the clone address's check, which the app reads (H2) and the daemon's `clone_source` wraps.

**Files:**
- Modify: `crates/core/src/hosts.rs` (`remote_identity`, `CloneAddress`, `CloneAddressRefused`, `clone_address`, `record_clone_address`, `INVALID_CLONE_SOURCE`, `CLONE_NOT_HTTPS`)
- Modify: `crates/server/src/repo_identity.rs` (`pub use smithagents_core::hosts::remote_identity;` in place of the function; its unit tests stay)
- Modify: `crates/server/src/hosts/clone.rs` (`pub type CloneSource = smithagents_core::hosts::CloneAddress;`; `clone_source` maps core's refusal; the two sentences re-exported from core)
- Test: the tests module of `crates/core/src/hosts.rs`

**Interfaces:**
- Consumes: `smithagents_plugin_protocol::is_host_name`; `smithagents_core::text::hidden`; `MAX_CLONE_SOURCE_BYTES`.
- Produces (`crates/core/src/hosts.rs`):
  ```rust
  pub const INVALID_CLONE_SOURCE: &str = "Give the https address of the repository to clone, with no user name, password or port in it, such as https://git.example.com/team/alpha.git.";
  pub const CLONE_NOT_HTTPS: &str = "SmithAgents clones over HTTPS: give the repository's https address.";
  /// A repository's identity as records name it (moved from the daemon, unchanged but its
  /// doc's example, which reads `git.example.com/group/sub/name`).
  pub fn remote_identity(url: &str) -> Option<String>;
  /// An address a clone may be made from, checked. `Debug` prints its host only.
  #[derive(Clone, PartialEq, Eq)]
  pub struct CloneAddress { /* address, host, identity: private */ }
  impl CloneAddress {
      pub fn address(&self) -> &str;   // as given: what `origin` is set to
      pub fn host(&self) -> &str;      // ASCII lower case
      pub fn identity(&self) -> &str;  // as `remote_identity` makes it
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum CloneAddressRefused { NotHttps, Invalid }
  impl CloneAddressRefused { pub fn sentence(self) -> &'static str; } // CLONE_NOT_HTTPS, INVALID_CLONE_SOURCE
  /// `clone_source`'s rule, as plan 2b built it, word for word.
  /// # Errors
  /// `NotHttps` for an `http`, `ssh`, `git`, `git+ssh`, `ssh+git` or `file` scheme, a `file:` path
  /// or a scp-like address; `Invalid` for anything else that is not taken.
  pub fn clone_address(text: &str) -> Result<CloneAddress, CloneAddressRefused>;
  /// H2: `clone_url` (a record's `clone_url` role value) when it is ASCII, an address a clone
  /// takes, and its identity is the record's `repository` value, compared by ASCII case folding.
  pub fn record_clone_address(repository: &str, clone_url: &str) -> Option<CloneAddress>;
  ```
  In the daemon: `clone_source(text: &str) -> Result<CloneSource, CloneRefusal>` keeps its signature, codes and sentences; `crate::repo_identity::remote_identity` and `crate::hosts::{INVALID_CLONE_SOURCE, CLONE_NOT_HTTPS}` keep their paths.

- [ ] **Step 1: Record the clippy counts of `smithagents-core` and `smithagents-server`.**
- [ ] **Step 2: Write the failing tests** in `crates/core/src/hosts.rs`' tests module:
  ```rust
  #[test]
  fn a_record_s_clone_address_is_used_only_for_its_own_repository() {
      let own = "git.example.com/octo/alpha";
      let kept = record_clone_address(own, "https://git.example.com/Octo/Alpha.git")
          .map(|a| a.address().to_owned());
      assert_eq!(kept.as_deref(), Some("https://git.example.com/Octo/Alpha.git"));
      assert!(record_clone_address("Git.Example.com/Octo/Alpha", "https://git.example.com/octo/alpha.git").is_some());
      for other in [
          "https://git.example.com/octo/beta.git",
          "https://git.example.org/octo/alpha.git",
          "https://api.git.example.com/octo/alpha.git",
          "https://git.example.com.example.org/octo/alpha.git",
          "https://git.example.com/octo/alpha/extra.git",
          "https://git.example.com/octo/../alpha.git",
          "https://user@git.example.com/octo/alpha.git",
          "https://git.example.com:8443/octo/alpha.git",
          "http://git.example.com/octo/alpha.git",
          "https://git.example.com/octo/alpha.git?x=1",
          "https://git.example.com/octo/alpha.git#top",
          "https://git.example.com/octo/al\u{200b}pha.git",
          "git@git.example.com:octo/alpha.git",
          "",
      ] {
          assert!(record_clone_address(own, other).is_none(), "{other}");
      }
      // U+212A KELVIN SIGN folds to `k` by Unicode's rules: never the record's own `key`.
      assert!(record_clone_address("git.example.com/octo/key", "https://git.example.com/octo/\u{212a}ey.git").is_none());
  }

  #[test]
  fn an_address_is_refused_as_the_daemon_refuses_it() {
      assert_eq!(clone_address("ssh://git.example.com/octo/alpha.git"), Err(CloneAddressRefused::NotHttps));
      assert_eq!(clone_address("git@git.example.com:octo/alpha.git"), Err(CloneAddressRefused::NotHttps));
      assert_eq!(clone_address("https://git.example.com"), Err(CloneAddressRefused::Invalid));
      assert_eq!(CloneAddressRefused::NotHttps.sentence(), CLONE_NOT_HTTPS);
      assert_eq!(CloneAddressRefused::Invalid.sentence(), INVALID_CLONE_SOURCE);
      let address = clone_address("https://Git.Example.com/octo/alpha.git").unwrap();
      assert_eq!((address.host(), address.identity()), ("git.example.com", "git.example.com/octo/alpha"));
      assert!(!format!("{address:?}").contains("octo"));
  }
  ```
- [ ] **Step 3: Run them; they fail** (not compiled): `nice -n 10 cargo test -p smithagents-core --lib hosts`.
- [ ] **Step 4: Implement.** Move `remote_identity` (with `is_scheme` and `without_port`) and `clone_source`'s body (with `other_than_https`) into core as above; `record_clone_address` is `clone_url.is_ascii()`, then `clone_address(clone_url).ok().filter(|a| a.identity().eq_ignore_ascii_case(repository))`. The server's `clone_source` is `clone_address(text).map_err(|refused| CloneRefusal::new(code_of(refused), refused.sentence()))`, `code_of` mapping `NotHttps` to `CloneCode::CloneNotHttps` and `Invalid` to `CloneCode::InvalidCloneSource`. Nothing else in the daemon changes.
- [ ] **Step 5: Run the task's checks:** `--lib` of both crates (`repo_identity.rs`' own tests of `remote_identity` run through the re-export); `smithagents-server --test clone --test clone_hosts --test clone_folders --test repo_hosts --test agent_pull_request --test no_provider_names`; fmt; clippy on both.
- [ ] **Step 6: Commit:** `feat(core): the clone address's rule and a remote's identity live in core, where the app reads them`.

---

### Task 3: The draft refuses an undelivered container agent, reads its holder once, and says whether it offers a draft

**Files:**
- Modify: `crates/server/src/hosts.rs` (`HostCode::NotDelivered`, `NOT_DELIVERED`, `check_pull_request`, `host_until`, `ready_target`)
- Modify: `crates/core/src/hosts.rs` (`PullRequestDraft.offers_draft`)
- Modify: `crates/core/src/lib.rs` (A3's `PROTOCOL` history line)
- Modify: `crates/server/tests/common/hosts.rs` (`host_manifest_without_draft`)
- Generated: the three wire files
- Test: `crates/server/tests/agent_pull_request.rs`; the tests modules of `crates/server/src/hosts.rs` and `crates/core/src/hosts.rs`; any literal of `PullRequestDraft` (`grep -rn "PullRequestDraft {"`)

**Interfaces:**
- Consumes: `Agent.{isolation, delivery, sandbox}`; `Served { holder, name, state, message }` and `served(plugins, host)`; `PullRequestBinding.draft`; `common::hosts::{host_manifest, role, agent_on, manager, synced, api}`.
- Produces:
  ```rust
  // crates/server/src/hosts.rs
  HostCode::NotDelivered               // "not_delivered", 409; in `ALL` after `IdeaPullRequest` (13 codes)
  const NOT_DELIVERED: &str = "Deliver this agent's work first: a pull request is opened from a branch on the host.";
  // crates/core/src/hosts.rs, in PullRequestDraft, after `draft`:
  /// The action the host's role binds declares the input `draft`: the form offers it.
  #[serde(default)]
  pub offers_draft: bool,
  // crates/server/tests/common/hosts.rs
  /// `host_manifest`, its action `open` declaring no `draft` input.
  pub fn host_manifest_without_draft(id: &str, name: &str, role: &str) -> String;
  ```

- [ ] **Step 1: Record the clippy counts of `smithagents-core` and `smithagents-server`.**
- [ ] **Step 2: Write the failing tests** in `crates/server/tests/agent_pull_request.rs` (its helpers as the file has them; a container agent is the `Agent` `common::hosts::agent_on` makes with `isolation: Isolation::Container`, stored through `store.insert_agent`):
  - `a_container_agent_not_delivered_is_refused_before_its_host`: an agent with `isolation: Isolation::Container`, a branch and `delivery: None`, in a repository whose `origin` names no held host: `GET /v1/agents/{id}/pull-request` answers 409 `not_delivered` with `NOT_DELIVERED`'s words (the host's `no_host_plugin` is never reached); the same agent with `delivery: Some(..)` answers `no_host_plugin`.
  - `a_sandboxed_worktree_agent_is_not_asked_to_deliver`: an agent with `isolation: Isolation::Worktree`, `sandbox: Some(AgentSandbox { provider: SandboxKind::DockerSandboxes, .. })` and no delivery: the answer is not `not_delivered` (it goes on to its host's refusal).
  - `the_draft_says_whether_its_action_offers_a_draft`: with `host_manifest(…, &role(&[HOST]))`, the draft's `offers_draft` is `true`; with `host_manifest_without_draft`, `false`.
  - In `crates/server/src/hosts.rs`' `each_code_is_named_and_has_its_status`, the table gains `(HostCode::NotDelivered, "not_delivered", 409)` after `IdeaPullRequest`.
  - In `crates/core/src/hosts.rs`' `a_draft_reads_back_as_it_was_written_and_always_holds_closes`, the draft gains `offers_draft: true`, and a JSON without `offers_draft` reads as `false`.
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-server --test agent_pull_request` and the two `--lib` modules.
- [ ] **Step 4: Implement.**
  - `check_pull_request`: after `idea_pull_request`, `if agent.isolation == Isolation::Container && agent.delivery.is_none()` refuse `not_delivered`.
  - Small fix 66: a crate-private variant of `host_until` answers the `RepoHost` and the `Served` it read (`None` when no plugin holds the host); `check_pull_request` calls it, and `ready_target` takes the binding from that `Served`'s `holder.pull_request` (filtered by the host's `pull_requests`), with no second `host_holder` call; a `ready` host is built only from a `Served`, so no branch is left for "a ready host with no holder" and the sentence `No plugin serves this host.` goes. `host_of` and `repo_hosts` answer as before.
  - The draft's `offers_draft` is the binding's `draft`.
  - A3's history line in `crates/core/src/lib.rs`: "an agent's pull request, drafted and started" becomes "an agent's pull request, drafted (with whether its action offers a draft) and started"; `PROTOCOL`'s value is not changed. Then `contractgen generate` and `check`.
- [ ] **Step 5: Run the task's checks:** `--lib` of both crates; `smithagents-server --test agent_pull_request --test repo_hosts --test no_provider_names`; `smithagents-client --test e2e`; fmt; clippy; `contractgen check`.
- [ ] **Step 6: Commit:** `feat(server): an agent in a container is delivered before its pull request is drafted, and the draft says whether it offers a draft`.

---

### Task 4: GitHub's pull request through the daemon

The built GitHub plugin, linked in against the loopback fake, opens an agent's pull request through the daemon's draft and start, D3's approval and send; plan 3's pins of GitHub's clone address and status.

**Files:**
- Test: `crates/server/tests/plugin_e2e.rs` (new tests and helpers; the real-daemon test's assertions)

**Interfaces:**
- Consumes: `plugin_e2e.rs`' `github()`, `Github::{call, get, synced, repo, approve, until_ended, assert_token_nowhere, item_ids}`, `FakeGitHub::{route_method, seen, writes}`, `Reply::{ok, status}`, `agent_on(repo, worktree, branch)`, `PLAN_CHANGED`, `REPO_ID` (`github.com/octo-org/widgets`), `PULLS` (the pull requests' listing target), `Daemon`'s `client`; Task 2's `record_clone_address`; Task 3's `offers_draft`; the routes `GET`/`POST /v1/agents/{id}/pull-request`. The plan's three reads are spelled as `plugins/github/src/actions/open_pull_request.rs` spells them (`branch_url`, `pulls_url`: a branch's `/` kept).
- Produces (test helpers in `plugin_e2e.rs`):
  ```rust
  const HEAD: &str = "agent/mercury-1a2b3c4d";
  const HEAD_SHA: &str = "1111111111111111111111111111111111111111";
  const PULLS_POST: &str = "/repos/octo-org/widgets/pulls";
  /// The fake's answers to the plan's three reads: the head at `sha`, `main`, no open pull request.
  fn route_the_plan_s_reads(gh: &Github, sha: &str);
  /// The repository `widgets` (origin GitHub's widgets) and an agent of it on `HEAD`, stored.
  async fn an_agent_of_widgets(gh: &Github, tmp: &TempDir) -> Agent;
  /// How many times the pull requests were listed.
  fn pull_listings(gh: &Github) -> usize;
  ```

- [ ] **Step 1: Record the clippy count of `smithagents-server`.**
- [ ] **Step 2: Write the tests.**
  ```rust
  fn route_the_plan_s_reads(gh: &Github, sha: &str) {
      let branch = |name: &str, sha: &str| json!({ "name": name, "commit": { "sha": sha } }).to_string();
      gh.fake.route_method("GET", &format!("/repos/octo-org/widgets/branches/{HEAD}"),
          Reply::status(200, &branch(HEAD, sha)));
      gh.fake.route_method("GET", "/repos/octo-org/widgets/branches/main",
          Reply::status(200, &branch("main", "2222222222222222222222222222222222222222")));
      gh.fake.route_method("GET",
          &format!("/repos/octo-org/widgets/pulls?state=open&head=octo-org:{HEAD}&base=main&per_page=1"),
          Reply::status(200, "[]"));
  }

  async fn an_agent_of_widgets(gh: &Github, tmp: &TempDir) -> Agent {
      let widgets = gh.repo(tmp, "widgets", Some("https://github.com/octo-org/widgets.git")).await;
      let repo: RepoId = serde_json::from_value(widgets["id"].clone())
          .unwrap_or_else(|e| panic!("repo id: {e}"));
      let agent = agent_on(repo, &tmp.path().join("wt-mercury"), HEAD);
      gh.state.store.insert_agent(&agent).await.unwrap_or_else(|e| panic!("agent: {e}"));
      agent
  }

  fn pull_listings(gh: &Github) -> usize {
      gh.fake.seen().iter().filter(|s| s.method == "GET" && s.target == PULLS).count()
  }

  #[tokio::test]
  async fn github_opens_an_agent_s_pull_request_once_it_is_approved() {
      let gh = github().await;
      gh.synced().await;
      let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
      let agent = an_agent_of_widgets(&gh, &tmp).await;
      route_the_plan_s_reads(&gh, HEAD_SHA);
      let link = "https://github.com/octo-org/widgets/pull/12";
      gh.fake.route_method("POST", PULLS_POST,
          Reply::status(201, &json!({ "number": 12, "html_url": link }).to_string()));
      let path = format!("/v1/agents/{}/pull-request", agent.id);
      let draft = gh.get(&path).await;
      assert_eq!((&draft["repository"], &draft["plugin_id"], &draft["head"], &draft["base"]),
          (&json!(REPO_ID), &json!("github"), &json!(HEAD), &json!("main")), "{draft}");
      assert_eq!((&draft["title"], &draft["offers_draft"]),
          (&json!(format!("Changes from {HEAD}")), &json!(true)));
      let (status, batch) = gh.call(Method::POST, &path, Some(json!({
          "title": "Parser reads an empty file", "body": "Two lines.\nAnd more.",
          "base": "main", "draft": true }))).await;
      assert_eq!(status, StatusCode::OK, "{batch}");
      let run = batch["runs"][0].clone();
      assert_eq!(run["state"], "proposed", "{run}");
      assert!(gh.fake.writes().is_empty(), "nothing is sent before approval");
      let listings = pull_listings(&gh);
      gh.approve(&run).await;
      let ended = gh.until_ended(&run).await;
      assert_eq!(ended["state"], "done", "{ended}");
      let writes = gh.fake.writes();
      assert_eq!(writes.len(), 1, "{writes:?}");
      assert_eq!((writes[0].method.as_str(), writes[0].target.as_str()), ("POST", PULLS_POST));
      assert_eq!(serde_json::from_slice::<Value>(&writes[0].body)
              .unwrap_or_else(|e| panic!("the body: {e}")),
          json!({ "title": "Parser reads an empty file", "head": HEAD, "base": "main",
                  "body": "Two lines.\nAnd more.", "draft": true }));
      let deadline = Instant::now() + PATIENCE;
      while pull_listings(&gh) == listings {
          assert!(Instant::now() < deadline, "no sync of the pull requests followed");
          tokio::time::sleep(Duration::from_millis(20)).await;
      }
      gh.assert_token_nowhere();
  }

  #[tokio::test]
  async fn a_push_between_the_proposal_and_the_approval_sends_nothing() {
      let gh = github().await;
      gh.synced().await;
      let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
      let agent = an_agent_of_widgets(&gh, &tmp).await;
      route_the_plan_s_reads(&gh, HEAD_SHA);
      let path = format!("/v1/agents/{}/pull-request", agent.id);
      let (status, batch) = gh.call(Method::POST, &path,
          Some(json!({ "title": "T", "base": "main" }))).await;
      assert_eq!(status, StatusCode::OK, "{batch}");
      let run = batch["runs"][0].clone();
      // The agent's branch moves on before the owner approves.
      route_the_plan_s_reads(&gh, "3333333333333333333333333333333333333333");
      gh.approve(&run).await;
      let ended = gh.until_ended(&run).await;
      assert_eq!((&ended["state"], &ended["error"]), (&json!("conflict"), &json!(PLAN_CHANGED)), "{ended}");
      assert_eq!(ended["requests_sent"], 0);
      assert!(gh.fake.writes().is_empty());
      assert_eq!(ended["plan"]["details"][0], json!(format!("{HEAD} is at 3333333 on GitHub now.")));
  }

  #[tokio::test]
  async fn a_github_repository_record_carries_a_clone_address_the_clone_takes() {
      let gh = github().await;
      gh.synced().await;
      let page = gh.get("/v1/plugins/github/resources/repository/items?limit=100").await;
      let record = page["items"].as_array().unwrap_or_else(|| panic!("no items: {page}"))
          .iter().find(|item| item["id"] == REPO_ID).unwrap_or_else(|| panic!("no {REPO_ID}"));
      let clone_url = record["fields"]["clone_url"].as_str()
          .unwrap_or_else(|| panic!("no clone address: {record}"));
      let address = record_clone_address(REPO_ID, clone_url)
          .unwrap_or_else(|| panic!("the clone does not take {clone_url}"));
      assert_eq!(address.identity(), REPO_ID);
  }
  ```
  In `the_real_daemon_runs_packed_wasm_plugins_and_survives_a_panic`, after `listed_github`:
  ```rust
  assert!(listed_github.provides.iter().any(|c| c == "host"), "{:?}", listed_github.provides);
  assert_eq!(listed_github.git_hosts, ["github.com"]);
  assert!(listed_github.not_honoured.is_empty(), "{:?}", listed_github.not_honoured);
  let overview = client.secrets().await.unwrap_or_else(|e| panic!("the secrets overview: {e}"));
  let token = overview.plugins.iter().find(|p| p.plugin_id == "github")
      .and_then(|p| p.secrets.iter().find(|s| s.key == "token"))
      .unwrap_or_else(|| panic!("GitHub's token is not listed"));
  assert_eq!(token.git_hosts, ["github.com"]);
  ```
- [ ] **Step 3: Run them**, each shown failing first against a named change put back after: the first against `start_request` leaving the `draft` input out (GitHub's plan then writes `"draft": false`); the second against `sends_the_same` answering `true`; the third against the plugin's `clone_url` field removed from `repo_widgets.json`; the real-daemon pins against `HostClaims::git_hosts` answering empty: `nice -n 10 cargo test -p smithagents-server --test plugin_e2e`.
- [ ] **Step 4: Run the task's checks:** `smithagents-server --test plugin_e2e` whole; fmt; clippy.
- [ ] **Step 5: Commit:** `test(server): GitHub opens an agent's pull request through the daemon only once it is approved`.

---

### Task 5: A container's clone and push with a token take the clone's guards

**Files:**
- Modify: `crates/server/src/engine/container.rs` (`SETUP_SCRIPT`, `PUSH_SCRIPT`, their docs and `setup_params`' doc (S4); the scripts' unit tests)
- Modify: `crates/server/tests/bin/fake-docker` (the git shim in `write_stubs`; the control files `allow`, `config`, `env`; the run's `FAKE_DOCKER_RUN` and `FAKE_DOCKER_ALLOW`; the header's list)
- Test: `crates/server/tests/containers.rs` (`GitCall`, `git_calls_of`, new tests), `crates/server/tests/fake_docker.rs` (`the_stubs_a_run_gets_are_guarded_stand_ins` gains `git`; `a_fetch_of_a_url_not_in_remotes_fails_at_once_before_any_lookup` gains a call that sets the list itself), `crates/server/tests/engine.rs` (unchanged; run)

**Interfaces:**
- Consumes: `setup_params` (`$1` the helper, empty without a token; `$2` the default branch; `$3` the remote; `$4` the branch; `$5`, `$6` the identity; `$7` the helper's host); `PUSH_SCRIPT`'s parameters (`$1` the helper, `$2` the branch, `$3` the remote, `$4` the helper's host); `containers.rs`' `Cx` (`tmp`, `fake`, `env`, `svc`), `container_fixture`, `agent_with_credential`, `container_agent`, `commit_in`, `deliver`, `refusal`, `repo_at`, `cx.repo(Remote::Https)`, `cx.create`, `cx.names`, `cx.env.{give_git, give_git_host}`, `PUSH_USER`, `PUSH_TOKEN`; `smithagents_test_support::shell_script`.
- Produces:
  - `SETUP_SCRIPT`, exactly:
    ```sh
    set -e
    if [ -n "$1" ]; then
      case $3 in *=*) echo "the address holds an =, so the token is not given to it" >&2; exit 1 ;; esac
      named=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git ls-remote --get-url "$3") || { echo "git could not say which address it would use" >&2; exit 1; }
      [ "$named" = "$3" ] || { echo "the image's git configuration changes the address git would use, so the token is not given to it" >&2; exit 1; }
      [ -z "$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config --get-all remote.origin.url)$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config --get-all remote.origin.pushurl)" ] || { echo "git would clone from another address than the remote's" >&2; exit 1; }
      env -u GIT_SSL_NO_VERIFY GIT_ALLOW_PROTOCOL=https git -c protocol.http.allow=never -c http.sslVerify=true -c "http.$3.sslVerify=true" -c core.hooksPath=/dev/null -c credential.helper= -c "credential.https://$7.helper=$1" clone --origin origin --single-branch --branch "$2" -- "$3" .
    else
      env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER GIT_ALLOW_PROTOCOL=https git -c protocol.http.allow=never -c credential.helper= -c "credential.https://$7.helper=$1" clone --origin origin --single-branch --branch "$2" -- "$3" .
    fi
    env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git switch -c "$4"
    env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config user.name "$5"
    env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config user.email "$6"
    ```
  - `PUSH_SCRIPT`, exactly:
    ```sh
    set -e
    work=$PWD
    clean=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER mktemp -d)
    trap 'env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER rm -rf "$clean"' EXIT
    cd "$clean"
    env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git init --bare -q
    env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git fetch -q --no-tags "$work" "+refs/heads/$2:refs/heads/$2"
    case $3 in *=*) echo "the address holds an =, so the token is not given to it" >&2; exit 1 ;; esac
    env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git remote add sa-push "$3"
    fetch=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git remote get-url --all sa-push) || { echo "git could not say which address it would use" >&2; exit 1; }
    push=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git remote get-url --push --all sa-push) || { echo "git could not say which address it would use" >&2; exit 1; }
    { [ "$fetch" = "$3" ] && [ "$push" = "$3" ]; } || { echo "git would push to another address than the remote's" >&2; exit 1; }
    env -u GIT_SSL_NO_VERIFY GIT_ALLOW_PROTOCOL=https git -c protocol.http.allow=never -c http.sslVerify=true -c "http.$3.sslVerify=true" -c core.hooksPath=/dev/null -c credential.helper= -c "credential.https://$4.helper=$1" push sa-push "refs/heads/$2:refs/heads/$2"
    env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git rev-parse "refs/heads/$2"
    ```
    A `$(…)` of two lines never equals `"$3"`, which holds no line break, so "exactly one line, the address" is that comparison. Both clone lines carry `--origin origin`: a configured `clone.defaultRemoteName` would otherwise name the clone's remote after a configured remote and fetch from that remote's address, unseen by the checks (the coordinator's run on both gits, `recordings/git/remote-vcs-2026-12-08.md`), and with it the remote the configured-origin check reads is the remote the clone makes. `mktemp` and the trap's `rm` run without the token's variables too: every container call that does not carry the token. The setup's `git config --get-all` pair runs in the empty work volume, so it reads the image's configuration (and the run's configuration keys) alone: a `[remote "origin"]` there would add its own `url` or `pushurl` to the `origin` the clone makes, which `ls-remote --get-url "$3"` cannot see (`git config` exits 1 for a key it does not find; inside `[ … ]` that refuses nothing). `setup_params` and `PUSH_SCRIPT`'s parameters do not change. The shim needs no change for it: `git config` is not an address question, so the run's configuration keys reach it as they are.
  - The shim `fake-docker` writes as `bin/git` (unless a file of that name is there), `@DIR@` replaced by the control folder, exactly:
    ```sh
    #!/bin/sh
    [ -z "$STAND_IN_WARM_UP" ] || exit 0
    # The fake engine's git: records each call, then runs this computer's git. The real git is
    # found with this folder left out, and PATH is left whole, so a `git-remote-<name>` a test
    # put here is found by git as it would be in a container.
    real=$(PATH=${PATH#'@DIR@/bin:'} command -v git) || { echo "fake-docker: no git" >&2; exit 127; }
    ssl=unset; [ "${GIT_SSL_NO_VERIFY+set}" = set ] && ssl=set
    token=unset; [ "${SMITHAGENTS_GIT_TOKEN+set}" = set ] && token=set
    { printf 'run=%s\037allow=%s\037ssl=%s\037token=%s' "${FAKE_DOCKER_RUN-}" "${GIT_ALLOW_PROTOCOL-<unset>}" "$ssl" "$token"
      for a in "$@"; do printf '\037%s' "$a"; done; printf '\n'; } >> '@DIR@/git.log'
    # A list the script gave is recorded above and replaced by the fake's own transport,
    # `file`: what the remotes file does not rewrite fails at once and reaches no network.
    # The run's own list (`FAKE_DOCKER_ALLOW`) passes as it is.
    if [ "${GIT_ALLOW_PROTOCOL-}" != "${FAKE_DOCKER_ALLOW-}" ]; then
      GIT_ALLOW_PROTOCOL=file; export GIT_ALLOW_PROTOCOL
    fi
    # A question of which address git uses is answered without the fake's own rewrites to
    # its bare repositories (`url.file://…`); every other key a test gave is kept.
    ask=0
    case " $* " in *" --get-url "*) ask=1 ;; esac
    if [ "$1" = remote ] && [ "$2" = get-url ]; then ask=1; fi
    if [ $ask = 1 ]; then
      n=0; i=0
      while [ $i -lt "${GIT_CONFIG_COUNT:-0}" ]; do
        eval "k=\$GIT_CONFIG_KEY_$i v=\$GIT_CONFIG_VALUE_$i"
        unset "GIT_CONFIG_KEY_$i" "GIT_CONFIG_VALUE_$i"
        case $k in
          url.file://*) ;;
          *) eval "GIT_CONFIG_KEY_$n=\$k GIT_CONFIG_VALUE_$n=\$v"
             export "GIT_CONFIG_KEY_$n" "GIT_CONFIG_VALUE_$n"; n=$((n + 1)) ;;
        esac
        i=$((i + 1))
      done
      GIT_CONFIG_COUNT=$n; export GIT_CONFIG_COUNT
    fi
    exec "$real" "$@"
    ```
    `run_command`: the run's own protocol list is the control file `allow` (default `file`), given as both `GIT_ALLOW_PROTOCOL` and `FAKE_DOCKER_ALLOW`; `FAKE_DOCKER_RUN` is the run's `--name`; each line `KEY=VALUE` of the control file `config` is one more `GIT_CONFIG_KEY_n`/`GIT_CONFIG_VALUE_n` after the `remotes` rewrites (the key is what comes before the first `=`); each line `NAME=VALUE` of the control file `env` is one more variable of the run. The header's list says each.
  - In `containers.rs`:
    ```rust
    /// One git call a run of the fake engine made, as its shim recorded it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct GitCall { run: String, allow: String, ssl_no_verify: bool, token: bool, args: Vec<String> }

    impl GitCall {
        /// Whether one of its arguments is `arg`.
        fn has(&self, arg: &str) -> bool {
            self.args.iter().any(|a| a == arg)
        }
    }

    /// The git calls of the run named `run`, in order (none when the shim wrote no log).
    fn git_calls_of(cx: &Cx, run: &str) -> Vec<GitCall> {
        let text = std::fs::read_to_string(cx.fake.dir().join("git.log")).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let mut parts = line.split('\u{1f}');
                let mut field = |key: &str| parts.next().and_then(|p| p.strip_prefix(key)).map(str::to_owned);
                let (of, allow, ssl, token) = (field("run=")?, field("allow=")?, field("ssl=")?, field("token=")?);
                (of == run).then(|| GitCall { run: of, allow, ssl_no_verify: ssl == "set",
                    token: token == "set", args: parts.map(str::to_owned).collect() })
            })
            .collect()
    }
    ```

- [ ] **Step 1: Record the clippy count of `smithagents-server`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/server/src/engine/container.rs`:
    ```rust
    #[test]
    fn the_credentialed_calls_carry_the_clone_s_guards() {
        // The credentialed command is the one line that unsets GIT_SSL_NO_VERIFY.
        let credentialed = |script: &str, sub: &str| -> String {
            script.lines().find(|l| l.contains("env -u GIT_SSL_NO_VERIFY") && l.contains(sub))
                .unwrap_or_else(|| panic!("no credentialed {sub}")).to_owned()
        };
        for (line, host) in [(credentialed(SETUP_SCRIPT, " clone "), "$7"), (credentialed(PUSH_SCRIPT, " push "), "$4")] {
            for guard in ["env -u GIT_SSL_NO_VERIFY", "-c protocol.http.allow=never", "-c http.sslVerify=true",
                          "-c \"http.$3.sslVerify=true\"", "-c core.hooksPath=/dev/null",
                          &format!("-c credential.helper= -c \"credential.https://{host}.helper=$1\"")] {
                assert!(line.contains(guard), "{guard} is not on {line}");
            }
        }
        assert!(PUSH_SCRIPT.contains("push sa-push \"refs/heads/$2:refs/heads/$2\""));
        assert!(PUSH_SCRIPT.contains("git remote get-url --all sa-push") && PUSH_SCRIPT.contains("git remote get-url --push --all sa-push"));
        assert!(SETUP_SCRIPT.contains("git ls-remote --get-url \"$3\""));
        assert!(SETUP_SCRIPT.contains("git config --get-all remote.origin.url")
            && SETUP_SCRIPT.contains("git config --get-all remote.origin.pushurl")
            && SETUP_SCRIPT.contains("git would clone from another address than the remote's"));
        // Both clones name their remote themselves, so no configured default name can take it.
        assert!(credentialed(SETUP_SCRIPT, " clone ").contains("clone --origin origin --single-branch"));
        assert_eq!(SETUP_SCRIPT.matches("clone --origin origin --single-branch").count(), 2);
        // The push script's other programs run without the token's variables too.
        for program in ["mktemp -d", "rm -rf \"$clean\""] {
            let line = PUSH_SCRIPT.lines().find(|l| l.contains(program))
                .unwrap_or_else(|| panic!("no {program}"));
            assert!(line.contains("env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER "), "{line}");
        }
        // Every other git call holds neither of the token's variables (what a line says after
        // `echo` is a refusal's words, not a call).
        for script in [SETUP_SCRIPT, PUSH_SCRIPT] {
            for line in script.lines() {
                let call = line.split("echo").next().unwrap_or(line);
                if call.contains("git ") && !call.contains("env -u GIT_SSL_NO_VERIFY") {
                    assert!(call.contains("env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER "), "{line}");
                }
            }
        }
    }
    ```
  - `crates/server/tests/containers.rs`:
    ```rust
    #[tokio::test]
    async fn a_clone_and_a_push_with_a_token_run_https_alone_and_check_the_address() {
        let cx = container_fixture().await;
        let agent = agent_with_credential(&cx).await;
        commit_in(&cx, &agent, "one.txt");
        deliver(&cx, &agent).await;
        let names = cx.names(&agent);
        let setup = git_calls_of(&cx, &names.setup);
        let at = |calls: &[GitCall], arg: &str| calls.iter().position(|c| c.has(arg))
            .unwrap_or_else(|| panic!("no git {arg}"));
        let clone = at(&setup, "clone");
        assert!(setup[..clone].iter().any(|c| c.has("--get-url")), "the address was not asked before the clone");
        let push = git_calls_of(&cx, &names.push);
        let pushed = at(&push, "push");
        // The `--push --all` question is the push's guard; the `--all` one, asked as itself, is
        // belt and braces.
        assert!(push[..pushed].iter().any(|c| c.has("get-url") && c.has("--all") && !c.has("--push")),
            "the fetch address was not asked before the push");
        assert!(push[..pushed].iter().any(|c| c.has("get-url") && c.has("--push") && c.has("--all")),
            "the push address was not asked before the push");
        for call in [&setup[clone], &push[pushed]] {
            assert_eq!(call.allow, "https", "{:?}", call.args);
            for guard in ["protocol.http.allow=never", "http.sslVerify=true", "core.hooksPath=/dev/null"] {
                assert!(call.has(guard), "{guard}: {:?}", call.args);
            }
        }
        assert_eq!(push[at(&push, "fetch")].allow, "file", "the local fetch is the run's own");
    }

    #[tokio::test]
    async fn the_token_s_variables_are_only_in_the_two_calls_that_carry_it() {
        let cx = container_fixture().await;
        cx.fake.set("env", "GIT_SSL_NO_VERIFY=1\n");
        let agent = agent_with_credential(&cx).await;
        commit_in(&cx, &agent, "one.txt");
        deliver(&cx, &agent).await;
        let names = cx.names(&agent);
        for call in git_calls_of(&cx, &names.setup).into_iter().chain(git_calls_of(&cx, &names.push)) {
            let carries = call.has("clone") || call.has("push");
            assert_eq!(call.token, carries, "{:?}", call.args);
            // A run's own GIT_SSL_NO_VERIFY reaches every call but the two that carry the token.
            assert_eq!(call.ssl_no_verify, !carries, "{:?}", call.args);
        }
    }

    #[tokio::test]
    async fn an_address_the_image_s_git_would_rewrite_is_never_given_the_token() {
        let cx = container_fixture().await;
        cx.fake.set("config", "url.https://127.0.0.1:9/other/.insteadOf=https://example.invalid/\n");
        cx.env.give_git(PUSH_USER, PUSH_TOKEN);
        let repo = cx.repo(Remote::Https).await;
        let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
        assert_eq!((code.as_str(), sentence.as_str()), ("container_clone_failed",
            "The clone of the repository failed: the image's git configuration changes the address git would use, so the token is not given to it."));
        let setup = git_calls_of(&cx, &cx.names_of_last_setup());
        assert!(!setup.iter().any(|c| c.has("clone")), "{setup:?}");
    }
    ```
    `Cx` gains, beside `setup_call` (a refused making leaves no agent to name the run by):
    ```rust
    /// The `--name` of the last setup run the fake engine recorded.
    fn names_of_last_setup(&self) -> String {
        self.fake.calls().iter().rev()
            .filter_map(|call| call.args.windows(2).find(|w| w[0] == "--name").map(|w| w[1].clone()))
            .find(|name| name.ends_with("-setup"))
            .unwrap_or_else(|| panic!("no setup run was recorded"))
    }
    ```

    ```rust
    /// Deliver of an agent made with a credential and one commit, after `config` (a line of the
    /// fake's configuration keys) is set: refused before any push.
    async fn the_push_is_refused_after(config: &str) {
        let cx = container_fixture().await;
        let agent = agent_with_credential(&cx).await;
        commit_in(&cx, &agent, "one.txt");
        cx.fake.set("config", config);
        let (code, sentence) = refusal(cx.svc.deliver(agent.id).await);
        assert_eq!((code.as_str(), sentence.as_str()), ("delivery_failed",
            "The push to origin failed: git would push to another address than the remote's."), "{config}");
        assert!(!git_calls_of(&cx, &cx.names(&agent).push).iter().any(|c| c.has("push")), "{config}");
    }

    #[tokio::test]
    async fn a_push_only_rewrite_is_never_given_the_token() {
        the_push_is_refused_after("url.https://127.0.0.1:9/other/.pushInsteadOf=https://example.invalid/\n").await;
    }

    #[tokio::test]
    async fn a_push_address_of_the_image_s_own_is_never_given_the_token() {
        the_push_is_refused_after("remote.sa-push.pushurl=https://127.0.0.1:9/other/alpha.git\n").await;
    }

    #[tokio::test]
    async fn an_origin_of_the_image_s_own_is_never_given_the_token() {
        for config in ["remote.origin.url=https://127.0.0.1:9/other/alpha.git\n",
                       "remote.origin.pushurl=https://127.0.0.1:9/other/alpha.git\n"] {
            let cx = container_fixture().await;
            cx.fake.set("config", config);
            cx.env.give_git(PUSH_USER, PUSH_TOKEN);
            let repo = cx.repo(Remote::Https).await;
            let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
            assert_eq!((code.as_str(), sentence.as_str()), ("container_clone_failed",
                "The clone of the repository failed: git would clone from another address than the remote's."), "{config}");
            let setup = git_calls_of(&cx, &cx.names_of_last_setup());
            assert!(!setup.iter().any(|c| c.has("clone")), "{config}: {setup:?}");
        }
    }

    #[tokio::test]
    async fn an_address_holding_an_equals_sign_is_never_given_the_token() {
        let cx = container_fixture().await;
        cx.env.give_git(PUSH_USER, PUSH_TOKEN);
        let repo = repo_at(&cx, "https://example.invalid/octo/alpha.v=2.git").await;
        let (code, sentence) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
        assert_eq!((code.as_str(), sentence.as_str()), ("container_clone_failed",
            "The clone of the repository failed: the address holds an =, so the token is not given to it."));
        let setup = git_calls_of(&cx, &cx.names_of_last_setup());
        assert!(!setup.iter().any(|c| c.has("--get-url") || c.has("clone")), "{setup:?}");
    }

    #[tokio::test]
    async fn a_clone_without_a_token_asks_no_address_and_runs_https_alone() {
        let cx = container_fixture().await;
        let agent = container_agent(&cx).await;
        let setup = git_calls_of(&cx, &cx.names(&agent).setup);
        let clone = setup.iter().find(|c| c.has("clone")).unwrap_or_else(|| panic!("no clone: {setup:?}"));
        assert_eq!(clone.allow, "https");
        assert!(clone.has("protocol.http.allow=never"));
        assert!(!clone.token && !setup.iter().any(|c| c.has("--get-url")), "{setup:?}");
    }
    ```
    The canary (W3):
    ```rust
    #[tokio::test]
    async fn a_configured_transport_never_runs_with_the_token() {
        let cx = container_fixture().await;
        let ran = cx.fake.dir().join("canary.ran");
        smithagents_test_support::shell_script(&cx.fake.dir().join("bin/git-remote-canary"),
            &format!("touch '{}'\nexit 1", ran.display()));
        // The run's own list lets the canary through: only the clone's own `https` can stop it.
        cx.fake.set("allow", "file:canary");
        cx.fake.set("config", "remote.origin.vcs=canary\n");
        cx.env.give_git(PUSH_USER, PUSH_TOKEN);
        let repo = cx.repo(Remote::Https).await;
        let (code, _) = refusal(cx.create(&repo, AgentProgram::ClaudeCode).await);
        assert_eq!(code, "container_clone_failed");
        assert!(!ran.exists(), "the configured transport ran with the token");
    }

    /// The shim hands git `file` in place of a script's list, so the canary shows only that a list
    /// was set: this shows which. Its messages name the variable, never a value.
    #[tokio::test]
    async fn every_call_holding_the_token_was_given_https_alone() {
        let cx = container_fixture().await;
        let agent = agent_with_credential(&cx).await;
        commit_in(&cx, &agent, "one.txt");
        deliver(&cx, &agent).await;
        let names = cx.names(&agent);
        let holding: Vec<GitCall> = git_calls_of(&cx, &names.setup).into_iter()
            .chain(git_calls_of(&cx, &names.push)).filter(|c| c.token).collect();
        assert_eq!(holding.len(), 2, "the clone and the push hold the token, and nothing else does");
        for call in holding {
            assert!(call.allow == "https", "a call holding the token was not given GIT_ALLOW_PROTOCOL=https alone");
        }
    }

    #[tokio::test]
    async fn a_hook_path_of_the_image_s_own_never_runs_with_the_token() {
        let cx = container_fixture().await;
        let hooks = cx.tmp.path().join("hooks");
        let with_token = cx.tmp.path().join("hook.with-token");
        std::fs::create_dir_all(&hooks).unwrap_or_else(|e| panic!("the hooks folder: {e}"));
        smithagents_test_support::shell_script(&hooks.join("post-checkout"), &format!(
            "if [ -n \"${{SMITHAGENTS_GIT_TOKEN+set}}\" ]; then touch '{}'; fi\nexit 0", with_token.display()));
        cx.fake.set("config", &format!("core.hooksPath={}\n", hooks.display()));
        cx.env.give_git(PUSH_USER, PUSH_TOKEN);
        let repo = cx.repo(Remote::Https).await;
        cx.create(&repo, AgentProgram::ClaudeCode).await
            .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
        // The token-free `git switch -c` may run the hook; the clone, which holds the token, never.
        assert!(!with_token.exists(), "a hook of the image's configuration ran with the token");
    }
    ```
  - `crates/server/tests/fake_docker.rs`: `the_stubs_a_run_gets_are_guarded_stand_ins`' list gains `git`; `a_fetch_of_a_url_not_in_remotes_fails_at_once_before_any_lookup` gains a call that sets the list itself, after its loop:
    ```rust
    let out = docker(&fake, &["run", "--rm", "-i", "--pull", "never", "smithagents-agent:1", "sh", "-c",
        "GIT_ALLOW_PROTOCOL=https git ls-remote https://example.invalid/octo/beta.git"]);
    assert_ne!(out.status.code(), Some(0));
    let err = text(&out.stderr);
    assert!(err.contains("not allowed") && !err.contains("resolve"), "a list the script sets: {err}");
    ```
- [ ] **Step 3: Run them; they fail** (the scripts carry none of it; the fake records nothing): `nice -n 10 cargo test -p smithagents-server --test containers --test fake_docker` and the `--lib` test. `an_origin_of_the_image_s_own_is_never_given_the_token`'s red is the `git config --get-all` pair removed: for `pushurl` the making succeeds, and for `url` it ends in a refusal other than the line, or none (the fake's keys are the command line's scope, read after the clone's own `url`; the builder's red shows which). The two push tests' reds (the `--push --all` check removed, so the push goes to port 9 over https) end on `transport 'https' not allowed` under the shim's `file`: still `delivery_failed`, with another line. `every_call_holding_the_token_was_given_https_alone`'s red is either credentialed line's `GIT_ALLOW_PROTOCOL=https` removed; `a_hook_path_of_the_image_s_own_never_runs_with_the_token`'s is the clone's `-c core.hooksPath=/dev/null` removed (a `-c` outranks the run's configuration keys). The canary's red is the clone's `GIT_ALLOW_PROTOCOL=https` removed: the canary then runs (that `git clone` honours `remote.origin.vcs` from the configuration keys as the coordinator's run showed it does from a global file is a premise this red shows).
- [ ] **Step 4: Implement.** The fake's shim and control files first: every existing test of `containers.rs`, `engine.rs`, `fake_docker.rs`, `programs.rs` and `api.rs` passes with them before the scripts change. Then the two scripts as above, and their docs. The docs say what each guard is for, and that the helper's host is the configured `[container_git].host` or the held name (S4: `SETUP_SCRIPT`'s and `setup_params`' docs said "never the remote's").
- [ ] **Step 5: Run the task's checks:** `--lib`; `--test containers --test engine --test fake_docker --test programs --test api --features test-util --test no_provider_names`; `smithagentsd --test daemon_process`; fmt; clippy.
- [ ] **Step 6: Commit:** `fix(server): a container's clone and push with a token use https alone, check the host's certificate and go on only when git names the address itself`.

---

### Task 6: Deliver takes the sign-in of the plugin that holds the remote's host

**Files:**
- Modify: `crates/server/src/secrets/agent_env.rs` (`HeldGit`; `AgentEnvSource::held_git`)
- Modify: `crates/server/src/secrets/mod.rs` (re-export `HeldGit`)
- Modify: `crates/server/src/hosts/clone.rs` (`held_git`)
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInSources::held_git`; `SignInService`'s `held_git`; its tests module's `Fake`)
- Modify: `crates/server/src/sign_ins/sources.rs` (`DaemonSources`' `held_git`)
- Modify: `crates/server/src/service/containers.rs`:
  - `PushGit`, `Checked`, `git_env_for`, `deliver`'s refusal, `clone_refused`, `delivery_needs_token`;
  - the docs of `remote_host`, `PushGit.host`, `Checked.host` and `git_env_for` (S4: "never in a config key or any argument of git" and "always the configured one" become untrue);
  - `DELIVERY_CREDENTIAL_MISSING` removed.
- Modify: `crates/server/src/service/mod.rs` (its `pub use containers::{…}`)
- Create: `crates/server/tests/held_hosts.rs`
- Modify: `crates/server/tests/no_provider_names.rs` (`tests/held_hosts.rs`)
- Test: `crates/server/tests/containers.rs` (`GivenEnv`; the tests below), `crates/server/tests/sign_ins_api.rs` (`FakeSources`), `crates/server/tests/held_hosts.rs`

**Interfaces:**
- Consumes: `served(plugins, host)` (its `message` is `holder_state`'s sentence), `sign_in_words`, `HostHolder.{git_secret, git_user}`, `SecretSource::resolve`, `GitCredential { user, host, token }`, `is_host_name`, B4's `remote_host`, `HOST_HINT`, `git_env`, `Masker`; `SignInService::overview().sign_ins`; `common::hosts::{host_manifest, role, role_without_git, loaded, manager, plugin_row, HOST}`, `StaticSecrets`.
- Produces:
  ```rust
  // crates/server/src/secrets/agent_env.rs
  /// What the plugin holding a git host gives a container's clone and push for it, read now.
  /// `Debug` prints whether each member is there, never a name, a token or a sentence.
  #[derive(Clone, Default)]
  pub struct HeldGit {
      /// The name of the plugin that holds the host, is turned on and whose role has `git`.
      pub signs_in: Option<String>,
      /// Its `git` secret for the host, resolved now, with its user and that host: `Some`
      /// only while it is ready and the secret resolves.
      pub credential: Option<GitCredential>,
      /// Why there is none while `signs_in` is `Some`, with no full stop at its end: not ready,
      /// its state's sentence (`<plugin> cannot run now: <its status's sentence>`); ready, its
      /// secret not resolved, `<plugin>'s sign-in on this runtime: <its row's message, else its
      /// state's words>`, `None` with no row.
      pub why: Option<String>,
  }
  // in `trait AgentEnvSource`:
  /// What the plugin holding `host` (a host name, lower case) gives a container's git for
  /// it. Nothing by default.
  async fn held_git(&self, host: &str) -> HeldGit { let _ = host; HeldGit::default() }
  // crates/server/src/sign_ins/mod.rs, in `trait SignInSources` (required):
  async fn held_git(&self, host: &str, sign_ins: &[SignIn]) -> HeldGit;
  // crates/server/src/hosts/clone.rs
  /// The holder of `host` and its credential, as `clone_credential` reads them, and why it
  /// gives none (`HeldGit::why`).
  pub async fn held_git(plugins: &PluginManager, secrets: &dyn SecretSource, host: &str, sign_ins: &[SignIn]) -> HeldGit;
  // crates/server/src/service/containers.rs
  /// Deliver's refusal for a remote on `host` (as `remote_host` gives it) with no token.
  pub fn delivery_needs_token(host: &str, held: &HeldGit, withheld: bool) -> String;
  ```
  `PushGit` gains `held: HeldGit` (its `credential` taken out into `env` and `masker`); `withheld` now means "a `[container_git]` token exists for another host and no sign-in was given".

- [ ] **Step 1: Record the clippy count of `smithagents-server`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/server/tests/held_hosts.rs` (made-up hosts only), over a manager of `common::hosts` plugins with `StaticSecrets` holding the holder's token, `held_git` called with its own `SecretSource`:
    - `a_ready_holder_with_git_gives_its_credential`. `credential` is `Some`: its `user` `x-access-token`, its `host` `git.example.com`, its token the secret. `signs_in` is the holder's name; `why` is `None`.
    - `a_turned_off_holder_gives_nothing_and_signs_in_no_one`: every member `None`.
    - `a_holder_that_cannot_run_says_its_own_state`. The holder needs settings: `signs_in` `Some`, `credential` `None`, `why` starting `Host Plug cannot run now: ` and not ending in `.`, never the row's words even with `plugin_row(…, SignInState::SignedIn, None)` present (W8).
    - `a_secret_that_does_not_resolve_says_the_row`. A ready holder, `held_git` given an empty `StaticSecrets`: with `plugin_row(…, SignInState::SignedOut, Some("No login on this computer."))`, `why` is `Some("Host Plug's sign-in on this runtime: No login on this computer")`. With `plugin_row(…, SignInState::SignedOut, None)`, it is `Some("Host Plug's sign-in on this runtime: signed out")`. With no row, `None`.
    - `a_role_without_git_signs_in_no_one` (`role_without_git`).
    - `no_holder_no_sign_in` (`git.example.org`).
    - `the_debug_form_names_nothing`: `format!("{held:?}")` holds neither the name, the token nor the sentence.
  - `crates/server/src/sign_ins/mod.rs`' tests: `the_service_hands_its_rows_to_held_git` (the `Fake` records the rows it was given: those of `overview()`).
  - `crates/server/tests/containers.rs`: `GivenEnv` gains `held: Arc<Mutex<Option<(String, HeldGit)>>>` (what it answers for that host) and `held_asked: Arc<AtomicUsize>`, with `fn hold(&self, host: &str, held: HeldGit)`; its `held_git` counts each ask and answers the held value for that host, else the default.
    ```rust
    #[tokio::test]
    async fn with_no_container_git_the_holder_s_sign_in_clones_and_delivers() {
        let cx = container_fixture().await;
        cx.env.hold("example.invalid", HeldGit {
            signs_in: Some("Host Plug".into()),
            credential: Some(GitCredential { user: "x-access-token".into(),
                host: "example.invalid".into(), token: Secret::new(PUSH_TOKEN) }),
            why: None,
        });
        let repo = cx.repo(Remote::Https).await;
        let agent = cx.create(&repo, AgentProgram::ClaudeCode).await
            .unwrap_or_else(|e| panic!("the agent was refused: {e}"));
        let setup = cx.setup_call(&agent);
        assert!(hands(&setup, "SMITHAGENTS_GIT_TOKEN"));
        let params = params_of(&setup, SETUP_SCRIPT);
        assert_eq!((params[0].as_str(), params[6].as_str()), (CREDENTIAL_HELPER, "example.invalid"));
        commit_in(&cx, &agent, "one.txt");
        deliver(&cx, &agent).await;
        let everything = format!("{:?}", cx.fake.calls());
        assert!(!everything.contains(PUSH_TOKEN));
    }

    #[tokio::test]
    async fn deliver_says_how_to_give_a_token() {
        let cx = container_fixture().await;
        let agent = container_agent(&cx).await;
        commit_in(&cx, &agent, "one.txt");
        assert_eq!(refusal(cx.svc.deliver(agent.id).await).1,
            "Delivering needs a token for example.invalid: add [container_git] with a token to secrets.toml.");
        cx.env.hold("example.invalid", HeldGit { signs_in: Some("Host Plug".into()), credential: None,
            why: Some("Host Plug's sign-in on this runtime: No login on this computer".into()) });
        assert_eq!(refusal(cx.svc.deliver(agent.id).await).1,
            "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug's sign-in on this runtime: No login on this computer.");
        cx.env.hold("example.invalid", HeldGit { signs_in: Some("Host Plug".into()), credential: None,
            why: Some("Host Plug cannot run now: Set its repositories first".into()) });
        assert_eq!(refusal(cx.svc.deliver(agent.id).await).1,
            "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml. Host Plug cannot run now: Set its repositories first.");
        cx.env.hold("example.invalid", HeldGit { signs_in: Some("Host Plug".into()), ..HeldGit::default() });
        assert_eq!(refusal(cx.svc.deliver(agent.id).await).1,
            "Delivering needs a token for example.invalid. Sign in to Host Plug on this runtime, or add [container_git] with a token to secrets.toml.");
    }
    ```
    - `container_git_for_the_remote_s_host_wins_and_the_holder_is_not_asked`: `give_git` for `example.invalid` and a held credential. `held_asked` stays 0, and the push hands `PUSH_USER`'s variables.
    - `a_token_for_another_host_gives_way_to_the_holder_s_sign_in`: `give_git_host("github.com")` and a held credential for `example.invalid`. The setup hands the token, its `params[6]` is `example.invalid`, and a failed clone's sentence does not end with `HOST_HINT`.
    - `a_remote_with_a_port_never_gets_the_token` (B4's, extended): `held_asked` stays 0, and Deliver's sentence is exactly `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.` (`DELIVERY_HOST_NOT_PLAIN`)

    The tests B4 wrote that pin the old sentence change (W4(d)):
    - `deliver_refuses_in_the_design_s_order` expects `Delivering needs a token for example.invalid: add [container_git] with a token to secrets.toml.`;
    - `a_token_for_another_host_is_withheld_and_deliver_is_refused_before_any_run` expects that sentence followed by `HOST_HINT`;
    - `the_fixed_sentences_are_the_design_s` loses `DELIVERY_CREDENTIAL_MISSING` and gains `delivery_needs_token`'s forms.
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-server --test held_hosts --test containers` and the `--lib` tests.
- [ ] **Step 4: Implement.**
  - `crate::hosts::held_git`:
    1. Read `served(plugins, host)`. No holder, a holder not enabled (`PluginOff`), or a role without `git` answers the default.
    2. Else `signs_in` is the holder's name.
    3. When `Unavailable`, `why` is `served.message` with one trailing `.` dropped (Deliver adds its own).
    4. When `Ready`, resolve the secret as `clone_credential` resolves it (its user, `host`). When it does not resolve, `why` comes from the row of kind `Plugin` for the holder's id: its message, else `sign_in_words(state)`, one trailing `.` dropped.

    `clone_credential` keeps its answer.
  - `DaemonSources::held_git` calls it with its plugin manager and secrets service. `SignInService::held_git` (the `AgentEnvSource` override) passes `self.overview().await.sign_ins`. The two test fakes of `SignInSources` answer the default.
  - `git_env_for(remote_host)`: the `[container_git]` path stays as it is when its host is the remote's. Otherwise (none, or a token for another host), when `is_host_name(remote_host)`, ask `source.held_git(remote_host)`. A credential gives `git_env(Some(&credential))`, its `Masker`, and `host` the held name. `withheld` is true only for a token for another host with no credential given. `clone_refused`'s hint follows `withheld`.
  - `deliver`, with no masker: when `is_host_name` refuses the remote's host, refuse `DeliveryCredentialMissing` with Decision 15's port sentence. Else refuse `delivery_needs_token(host, &held, withheld)`, where `host` is the remote's (`remote_host`). The sentences are Decision 15's.
- [ ] **Step 5: Run the task's checks:** `--lib`; `--test held_hosts --test containers --test sign_ins_api --test secrets --test no_provider_names`; `smithagentsd --test daemon_process`; fmt; clippy.
- [ ] **Step 6: Commit:** `feat(server): a container's clone and Deliver take the sign-in of the plugin that holds the remote's host when [container_git] has no token for it`.

---

### Task 7: The compare page from the host's role

**Files:**
- Create: `crates/server/src/hosts/compare.rs` (`fill_compare`, `percent_encoded`; their tests)
- Modify: `crates/server/src/hosts.rs` (`mod compare; pub use compare::*;`)
- Modify: `crates/server/src/plugins/hosts.rs` (`HostHolder.compare`, filled in `decide`)
- Modify: `crates/server/src/secrets/agent_env.rs` (`AgentEnvSource::held_compare`)
- Modify: `crates/server/src/sign_ins/mod.rs`, `crates/server/src/sign_ins/sources.rs` (`held_compare`); the two test fakes of `SignInSources` (`crates/server/tests/sign_ins_api.rs`' `FakeSources`, the `Fake` of `sign_ins/mod.rs`' tests) answer `None`
- Modify: `crates/server/src/service/containers.rs` (`deliver`'s `compare_url`; `compare_url`, `percent_encoded` and `compare_url_is_github_s_only` removed)
- Modify: `crates/core/src/agent.rs` (`DeliverAnswer`'s doc)
- Modify: `crates/server/tests/common/hosts.rs` (`role_with_compare`)
- Modify: `crates/server/tests/no_provider_names.rs` (`src/hosts/compare.rs`)
- Generated: the three wire files
- Test: `crates/server/tests/held_hosts.rs`, `crates/server/tests/containers.rs`

**Interfaces:**
- Consumes: Task 6's seam and `GivenEnv`; `HostRole.compare`.
- Produces:
  ```rust
  // crates/server/src/hosts/compare.rs
  /// `template` (a `[provides.host] compare` address) filled for `remote` (an https `origin`,
  /// its user information already dropped), `base` and `head`: `{path}` is the remote's path
  /// in its own spelling, its trailing `/` and then one `.git` dropped; each filled value is
  /// percent-encoded but for `A-Za-z0-9-._~/`. `None` for a path of fewer than two parts, a
  /// part that is empty, `.` or `..`, a `?` or `#` in it, a remote that is not https, or a
  /// `base` or `head` with a `/`-separated part that is empty, `.` or `..`.
  pub fn fill_compare(template: &str, remote: &str, base: &str, head: &str) -> Option<String>;
  // HostHolder gains:
  /// The address template `[provides.host] compare` gives, when the role has one.
  pub compare: Option<String>,
  // in `trait AgentEnvSource`:
  /// The `compare` template of the plugin holding `host`, whatever its state. None by default.
  async fn held_compare(&self, host: &str) -> Option<String> { let _ = host; None }
  // in `trait SignInSources` (required):
  async fn held_compare(&self, host: &str) -> Option<String>;
  // crates/server/tests/common/hosts.rs
  /// `role(hosts)` with `compare = "<template>"`.
  pub fn role_with_compare(hosts: &[&str], template: &str) -> String;
  // crates/server/tests/containers.rs: `GivenEnv` gains
  //   compare: Arc<Mutex<Option<(String, String)>>>   (a host and its template)
  //   fn hold_compare(&self, host: &str, template: &str)
  // and answers `held_compare(host)` with the template held for that host, else `None`.
  ```
  `DeliverAnswer`'s doc: "the agent with its delivery, and what a pull request needs. `compare_url`: the compare page the plugin holding the remote's host declares, filled in for this branch; `None` without one."

- [ ] **Step 1: Record the clippy counts of `smithagents-core` and `smithagents-server`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/server/src/hosts/compare.rs`:
    ```rust
    const T: &str = "https://git.example.com/{path}/compare/{base}...{head}?expand=1";

    #[test]
    fn the_page_keeps_the_remote_s_spelling() {
        let want = "https://git.example.com/Octo/Alpha/compare/main...agent/mercury-1a2b3c4d?expand=1";
        for remote in ["https://git.example.com/Octo/Alpha.git", "https://git.example.com/Octo/Alpha",
                       "https://git.example.com/Octo/Alpha/", "https://git.example.com/Octo/Alpha.git/"] {
            assert_eq!(fill_compare(T, remote, "main", "agent/mercury-1a2b3c4d").as_deref(), Some(want), "{remote}");
        }
        let r = "https://git.example.com/octo/alpha.git";
        assert_eq!(fill_compare(T, r, "main", "agent/a b#c").as_deref(),
            Some("https://git.example.com/octo/alpha/compare/main...agent/a%20b%23c?expand=1"));
        assert_eq!(fill_compare(T, r, "release/1.x", "agent/é").as_deref(),
            Some("https://git.example.com/octo/alpha/compare/release/1.x...agent/%C3%A9?expand=1"));
        assert_eq!(fill_compare("https://git.example.com/compare/{base}...{head}", r, "main", "x").as_deref(),
            Some("https://git.example.com/compare/main...x"));
    }

    #[test]
    fn a_part_that_climbs_fills_nothing() {
        let r = "https://git.example.com/octo/alpha.git";
        for branch in ["../../user", "agent/../x", "agent//x", "agent/./x", "/agent", "agent/", ".", ""] {
            assert_eq!(fill_compare(T, r, "main", branch), None, "head {branch}");
            assert_eq!(fill_compare(T, r, branch, "agent/x"), None, "base {branch}");
        }
        for remote in ["https://git.example.com/octo", "https://git.example.com//alpha",
                       "https://git.example.com/octo/../alpha", "https://git.example.com/octo/alpha?x=1",
                       "https://git.example.com/octo/alpha#top", "http://git.example.com/octo/alpha",
                       "git@git.example.com:octo/alpha.git", ""] {
            assert_eq!(fill_compare(T, remote, "main", "agent/x"), None, "{remote}");
        }
    }
    ```
  - `crates/server/tests/held_hosts.rs`: `the_holder_s_compare_is_read_whatever_its_state`. A holder with `role_with_compare`, turned off: `DaemonSources::held_compare` (or `PluginManager::host_holder`'s `compare`) answers the template. A holder without one answers `None`, and so does no holder.
  - `crates/server/tests/containers.rs`:
    - `deliver_answers_the_compare_page_the_holder_declares`: `GivenEnv` answers `held_compare("example.invalid")` with `https://example.invalid/{path}/compare/{base}...{head}?expand=1`. The answer's `compare_url` is `https://example.invalid/octo/alpha/compare/main...<branch>?expand=1`.
    - `with_no_compare_declared_deliver_answers_none`.
- [ ] **Step 3: Run them; they fail:** the `--lib` test and `--test held_hosts --test containers`.
- [ ] **Step 4: Implement.** `decide` sets `compare` from the role. `DaemonSources::held_compare` is `self.plugins.host_holder(host).and_then(|h| h.compare)`; `SignInService` forwards it. In `deliver`, after the push: `compare_url` is `held_compare(remote_host)` (asked only when `is_host_name` takes the remote's host) filled by `fill_compare(&template, &remote, &default_branch, &branch)`. Remove `compare_url`, `percent_encoded` and their test from `containers.rs`. Rewrite `DeliverAnswer`'s doc, then `contractgen generate` and `check`.
- [ ] **Step 5: Run the task's checks:** `--lib` of both crates; `--test held_hosts --test containers --test host_plugins --test sign_ins_api --test no_provider_names`; `smithagents-client --test e2e`; fmt; clippy; `contractgen check`.
- [ ] **Step 6: Commit:** `feat(server): Deliver's compare page is the one the plugin holding the remote's host declares`.

---

### Task 8a: The hosts in the app's model, read by a watch

**Files:**
- Create: `crates/app/src/link/hosts.rs` (`HostCommands` with `repo_hosts`; `DaemonLink::repo_hosts`)
- Create: `crates/app/src/views/hosts_watch.rs` (`HostsWatch`, `HOSTS_READ_WAIT`, `HOSTS_REREAD_GAP`)
- Modify: `crates/app/src/views/mod.rs` (`pub mod hosts_watch;`), `crates/app/src/link.rs` (`mod hosts;`, `pub use hosts::HostCommands;`)
- Modify: `crates/app/src/model.rs` (`Action::RepoHostsLoaded`, `Action::RepoHostsUnknown`; `ShellModel::repo_hosts`)
- Modify: `crates/app/src/shell_state/domains.rs` (`HostsState`, `HostsEvent`, `ShellServices::hosts`, the dispatcher's arms, `ConnectionState::{host_commands, set_host_commands}`)
- Modify: `crates/app/src/shell_state/facade.rs` (the entity made, seeded, in `ShellServices`; the compat `host_commands` pair)
- Modify: `crates/app/src/shell.rs` (`ShellOptions::host_commands`, also named in `Shell::new`'s destructuring of `ShellOptions`, which has no `..`; `HostsWatch` made beside `AlertsWatch`; `Shell::hosts_watch`)
- Create: `crates/app/tests/common/hosts.rs` (`FakeHosts`, `HostCall`, `repo_host`, `ready_host`, `git_repo`, `ALPHA_REPO`, `host_plugin_status`), `crates/app/tests/common/steps.rs` (`frame`, `with_window`; later tasks add their steps); Modify: `crates/app/tests/common/mod.rs` (`pub mod hosts;`, `pub mod steps;`)
- Modify: `crates/app/tests/common/tools.rs` (`field`, `role`, `resource`, `view` and `tool` become `pub`, for `host_plugin_status`)
- Create: `crates/app/tests/hosts_watch.rs`
- Modify: `crates/server/tests/no_provider_names.rs` (`../app/src/link/hosts.rs`, `../app/src/views/hosts_watch.rs`, `../app/tests/common/hosts.rs`, `../app/tests/common/steps.rs`, `../app/tests/hosts_watch.rs`)
- Not changed: the two `ShellServices { .. }` destructurings (`crates/app/src/views/sign_ins.rs`, `crates/app/src/views/workspaces/sign_ins_popover.rs`) use `..`.

**Interfaces:**
- Consumes: the client's `repo_hosts()`; `RepoHost`, `RepoHostState`; `PluginsModel::plugin(id)` and its `provides`; `answered(command, timer)`; `ShellDispatcher::dispatch`; `ConnectionEvent::{Connected, Dropped}`.
- Produces:
  ```rust
  // crates/app/src/link/hosts.rs
  /// The commands of a repository's host. A fake stands in for the link in tests.
  pub trait HostCommands {
      /// `GET /v1/repos/hosts`.
      fn repo_hosts(&self) -> LocalBoxFuture<'static, Result<Vec<RepoHost>, LinkError>>;
  }
  // crates/app/src/model.rs
  Action::RepoHostsLoaded(Vec<RepoHost>), Action::RepoHostsUnknown
  impl ShellModel { pub fn repo_hosts(&self) -> Option<&[RepoHost]>; }
  // crates/app/src/shell_state/domains.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum HostsEvent {
      /// What a repository's host depends on may have changed: read them again.
      ReadWanted,
  }
  /// Owned ONLY by [`HostsState`]: `GET /v1/repos/hosts`' answer, which `HostsWatch` keeps.
  #[derive(Default)]
  pub struct HostsState { /* repo_hosts: Option<Vec<RepoHost>> */ }
  impl EventEmitter<HostsEvent> for HostsState {}
  impl HostsState {
      pub fn new() -> Self;
      pub fn repo_hosts(&self) -> Option<&[RepoHost]>;
      pub(crate) fn seed_from_model(&mut self, model: &ShellModel);
      /// Whether `action` (`RepoHostsLoaded`, `RepoHostsUnknown`) changed what it holds.
      pub(crate) fn apply_action(&mut self, action: Action) -> bool;
  }
  // ShellServices gains `pub hosts: Entity<HostsState>`
  // crates/app/src/shell.rs
  impl Shell { pub fn hosts_watch(&self) -> &Entity<HostsWatch>; }
  ```
  **The dispatcher.** In `ShellDispatcher::dispatch_all`:
  - `RepoHostsLoaded` and `RepoHostsUnknown` go to `services.hosts`, notified only when what it holds changed.
  - These ask for a read: an `Action::RepoAdded`, an `Action::RepoUpdated`, an `Action::PluginsLoaded` (each after its own domain), and an `EventKind::PluginUpdated(status)` whose plugin, as `services.plugins` keeps it, has `provides` holding `host` (read before the event moves into its domain).
  - After the batch, any such ask makes `services.hosts` emit `HostsEvent::ReadWanted` once; this notifies no view.
  - A `Snapshot` asks nothing.
  **`HostsWatch`**, its read and re-read paths written out:
  ```rust
  pub const HOSTS_READ_WAIT: Duration = Duration::from_secs(20);
  pub const HOSTS_REREAD_GAP: Duration = Duration::from_secs(2);

  pub struct HostsWatch {
      services: ShellServices,
      /// The read out; dropping it gives it up.
      task: Option<Task<()>>,
      /// The one timer that waits out the gap.
      gap: Option<Task<()>>,
      /// An ask came while a read was out or the gap ran: one more read follows.
      wanted: bool,
      last_start: Option<Instant>,
      _subscriptions: Vec<Subscription>,
  }

  impl HostsWatch {
      pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
          let connected = services.connection.read(cx).connection() == Connection::Connected;
          let subscriptions = vec![
              cx.subscribe(&services.connection, |this, _, event: &ConnectionEvent, cx| match event {
                  ConnectionEvent::Connected => this.ask(cx),
                  ConnectionEvent::Dropped => this.give_up(),
              }),
              cx.subscribe(&services.hosts, |this, _, event: &HostsEvent, cx| match event {
                  HostsEvent::ReadWanted => this.ask(cx),
              }),
          ];
          let mut watch = Self { services, task: None, gap: None, wanted: false, last_start: None,
              _subscriptions: subscriptions };
          if connected {
              watch.ask(cx);
          }
          watch
      }

      /// Reads now, or once the read out or the gap is over; nothing while not connected.
      fn ask(&mut self, cx: &mut Context<Self>) {
          if self.services.connection.read(cx).connection() != Connection::Connected {
              return;
          }
          if self.task.is_some() || self.gap.is_some() {
              self.wanted = true;
              return;
          }
          let executor = cx.background_executor();
          let wait = self.last_start.map_or(Duration::ZERO, |start| {
              (start + HOSTS_REREAD_GAP).saturating_duration_since(executor.now())
          });
          if !wait.is_zero() {
              let timer = executor.timer(wait);
              self.wanted = true;
              self.gap = Some(cx.spawn(async move |this, cx| {
                  timer.await;
                  let _ = this.update(cx, |this, cx| {
                      this.gap = None;
                      this.ask_if_wanted(cx);
                  });
              }));
              return;
          }
          self.start(cx);
      }

      fn ask_if_wanted(&mut self, cx: &mut Context<Self>) {
          if std::mem::take(&mut self.wanted) {
              self.ask(cx);
          }
      }

      fn start(&mut self, cx: &mut Context<Self>) {
          let (read, wait) = {
              let conn = self.services.connection.read(cx);
              let Some(commands) = conn.host_commands() else { return };
              (commands.repo_hosts(), HOSTS_READ_WAIT.max(conn.command_timeout()))
          };
          let timer = cx.background_executor().timer(wait);
          self.last_start = Some(cx.background_executor().now());
          tracing::debug!("reading the repositories' hosts");
          self.task = Some(cx.spawn(async move |this, cx| {
              let answer = answered(read, timer).await;
              let _ = this.update(cx, |this, cx| {
                  this.task = None;
                  this.finish(answer, cx);
                  this.ask_if_wanted(cx);
              });
          }));
      }

      fn finish(&mut self, answer: Option<Result<Vec<RepoHost>, LinkError>>, cx: &mut Context<Self>) {
          let action = match answer {
              Some(Ok(hosts)) => Action::RepoHostsLoaded(hosts),
              Some(Err(e)) => {
                  tracing::warn!(error = %e.logged(), "cannot read the repositories' hosts");
                  Action::RepoHostsUnknown
              }
              None => {
                  tracing::warn!("the daemon did not answer the hosts read in time");
                  Action::RepoHostsUnknown
              }
          };
          ShellDispatcher::dispatch(&self.services, action, cx);
      }

      /// The connection dropped: the read out is given up, nothing waits, and the next
      /// connect reads at once.
      fn give_up(&mut self) {
          self.task = None;
          self.gap = None;
          self.wanted = false;
          self.last_start = None;
      }
  }
  ```
  `crates/app/tests/common/hosts.rs` (no provider named):
  ```rust
  /// One host command, as a view sent it.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum HostCall { RepoHosts }  // Task 9 adds Clone, Task 11a Draft and Open

  /// The answers of one command: queued ones first, then the senders of the calls held.
  struct Replies<T> {
      queued: RefCell<VecDeque<Result<T, LinkError>>>,
      held: RefCell<Vec<oneshot::Sender<Result<T, LinkError>>>>,
  }

  impl<T> Default for Replies<T> {
      fn default() -> Self {
          Self { queued: RefCell::default(), held: RefCell::default() }
      }
  }

  impl<T: 'static> Replies<T> {
      /// The next queued answer at once, else a call held until `release` (or for ever).
      fn reply(&self) -> LocalBoxFuture<'static, Result<T, LinkError>> {
          if let Some(answer) = self.queued.borrow_mut().pop_front() {
              return async move { answer }.boxed_local();
          }
          let (tx, rx) = oneshot::channel();
          self.held.borrow_mut().push(tx);
          async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
      }

      /// Answers the oldest call held; one given up meanwhile takes nothing.
      fn release(&self, answer: Result<T, LinkError>) {
          let mut held = self.held.borrow_mut();
          assert!(!held.is_empty(), "no call is held");
          let _ = held.remove(0).send(answer);
      }
  }

  /// Host commands for tests: each call recorded; answered with the next queued result, else
  /// held until the test releases it (or for ever).
  #[derive(Default)]
  pub struct FakeHosts {
      sent: RefCell<Vec<HostCall>>,
      hosts: Replies<Vec<RepoHost>>,
  }

  impl FakeHosts {
      /// The daemon's refusal with this status, code and message.
      pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
          LinkError::Client(ClientError::Api { status, code: code.to_owned(), message: message.to_owned() })
      }
      pub fn answer_hosts(&self, answer: Result<Vec<RepoHost>, LinkError>) {
          self.hosts.queued.borrow_mut().push_back(answer);
      }
      /// Answers the oldest hosts read that is held.
      pub fn release_hosts(&self, answer: Result<Vec<RepoHost>, LinkError>) {
          self.hosts.release(answer);
      }
      pub fn sent(&self) -> Vec<HostCall> {
          self.sent.borrow().clone()
      }
      /// How many hosts reads were sent.
      pub fn reads(&self) -> usize {
          self.sent.borrow().iter().filter(|c| **c == HostCall::RepoHosts).count()
      }
  }

  impl HostCommands for FakeHosts {
      fn repo_hosts(&self) -> LocalBoxFuture<'static, Result<Vec<RepoHost>, LinkError>> {
          self.sent.borrow_mut().push(HostCall::RepoHosts);
          self.hosts.reply()
      }
  }
  /// A host of `repo` in `state`, held by no plugin.
  pub fn repo_host(repo: RepoId, identity: Option<&str>, state: RepoHostState, message: Option<&str>) -> RepoHost;
  /// `identity`'s host for `repo`, ready, held by `hostplug` (`Host Plug`), binding pull
  /// requests and listing it.
  pub fn ready_host(repo: RepoId, identity: &str) -> RepoHost;
  /// The id the tests' repository `alpha` keeps from one call to the next.
  pub const ALPHA_REPO: &str = "6f1c0b2e-2d4a-4c55-9a51-0c3e8f2b7d10";
  /// A repository `id` at `path` with git, default branch `main`, made 2026-11-20 09:00 UTC.
  pub fn git_repo(id: RepoId, path: &str) -> Repo {
      Repo {
          id,
          path: path.into(),
          source_control: Some(SourceControl::Git { default_branch: "main".into() }),
          created_at: "2026-11-20T09:00:00Z".parse().unwrap_or_else(|e| panic!("a time: {e}")),
      }
  }
  /// The made-up host plugin `hostplug` (`Host Plug`), ready, enabled, providing `host`, with
  /// one tool `hostplug:repos` over its resource `repos` of shape `repository`: the fields
  /// `repository` (role `repository`) and `clone_url` (role `clone_url`).
  pub fn host_plugin_status() -> PluginStatus;
  ```
  `crates/app/tests/common/steps.rs` (the window steps the hosts' app tests share; Tasks 9 to 11a add theirs):
  ```rust
  //! The window steps the hosts' app tests share: a frame, a click, typing, and reading what
  //! is drawn. None of them prints what a person typed.

  use gpui_kit::base::Root;
  use gpui_kit::test::TestWindowExt as _;
  use gpui_kit::{TestAppContext, WindowHandle};

  /// Lets every task run, draws a frame, and lets what it started run.
  pub fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
      cx.run_until_parked();
      cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
          .unwrap_or_else(|e| panic!("the window is gone: {e}"));
      cx.run_until_parked();
  }

  /// Runs `f` on the window after a fresh frame.
  pub fn with_window<R>(
      cx: &mut TestAppContext,
      window: WindowHandle<Root>,
      f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
  ) -> R {
      let mut out = None;
      cx.update_window(window.into(), |_, window, cx| {
          window.render_frame(cx);
          out = Some(f(window, cx));
      })
      .unwrap_or_else(|e| panic!("the window is gone: {e}"));
      out.unwrap_or_else(|| panic!("the window drew no frame"))
  }
  ```

- [ ] **Step 1: Record the clippy count of `smithagents-app`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/app/tests/hosts_watch.rs` (`frame` from `common::steps`):
    ```rust
    const TIMEOUT: Duration = Duration::from_secs(5);

    struct Opened { window: WindowHandle<Root>, shell: Entity<Shell>, state: Entity<ShellState>, fake: Rc<FakeHosts> }

    /// An offline shell, connected, with one repository, whose host commands are `fake` and
    /// whose command timeout is `TIMEOUT`.
    fn open_with(cx: &mut TestAppContext, fake: Rc<FakeHosts>) -> Opened {
        let mut model = ShellModel::new();
        model.apply(Action::Snapshot { agents: vec![], repos: vec![alpha()], latest_seq: 1 });
        model.apply(Action::ConnectionChanged(Connection::Connected));
        let (window, shell) = open_shell_options(cx, ShellOptions {
            model, host_commands: Some(fake.clone()), command_timeout: Some(TIMEOUT), ..Default::default()
        }, (1200., 800.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        frame(cx, window);
        Opened { window, shell, state, fake }
    }

    fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
        opened.state.update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, opened.window);
    }

    fn advance(cx: &mut TestAppContext, opened: &Opened, by: Duration) {
        cx.executor().advance_clock(by);
        frame(cx, opened.window);
    }

    fn held(cx: &mut TestAppContext, opened: &Opened) -> Option<Vec<RepoHost>> {
        opened.shell.read_with(cx, |shell, cx| shell.services().hosts.read(cx).repo_hosts().map(<[RepoHost]>::to_vec))
    }

    /// The repository `alpha`, the same id each time, with source control.
    fn alpha() -> Repo {
        let id = ALPHA_REPO.parse::<RepoId>().unwrap_or_else(|e| panic!("an id: {e}"));
        git_repo(id, "/path/to/alpha")
    }

    fn plugin_updated(seq: u64, status: PluginStatus) -> Action {
        Action::Event(Event { seq, at: Utc::now(), kind: EventKind::PluginUpdated(status.for_event()) })
    }

    #[gpui_kit::test]
    fn the_hosts_are_read_at_connect_and_kept(cx: &mut TestAppContext) {
        let fake = Rc::new(FakeHosts::default());
        let hosts = vec![ready_host(alpha().id, "git.example.com/octo/alpha")];
        fake.answer_hosts(Ok(hosts.clone()));
        let opened = open_with(cx, fake);
        assert_eq!(opened.fake.reads(), 1);
        assert_eq!(held(cx, &opened), Some(hosts));
    }

    #[gpui_kit::test]
    fn an_added_repository_a_switch_and_a_plugins_load_read_them_again(cx: &mut TestAppContext) {
        let opened = open_with(cx, Rc::new(FakeHosts::default()));
        opened.fake.release_hosts(Ok(vec![]));
        frame(cx, opened.window);
        for (n, action) in [Action::RepoAdded(alpha()), Action::RepoUpdated(alpha()),
            Action::PluginsLoaded { plugins: vec![host_plugin_status()], tools: vec![] }].into_iter().enumerate() {
            dispatch(cx, &opened, action);
            advance(cx, &opened, HOSTS_REREAD_GAP);
            assert_eq!(opened.fake.reads(), n + 2);
            opened.fake.release_hosts(Ok(vec![]));
            frame(cx, opened.window);
        }
    }

    #[gpui_kit::test]
    fn only_a_host_plugin_s_update_reads_them_again(cx: &mut TestAppContext) {
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Ok(vec![]));
        fake.answer_hosts(Ok(vec![]));
        let opened = open_with(cx, fake);
        let mut other = host_plugin_status();
        other.id = "notes".into();
        other.provides = vec!["context".into()];
        dispatch(cx, &opened, Action::PluginsLoaded { plugins: vec![host_plugin_status(), other.clone()], tools: vec![] });
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(opened.fake.reads(), 2);
        dispatch(cx, &opened, plugin_updated(2, other));
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(opened.fake.reads(), 2, "another plugin's sync reads nothing");
        dispatch(cx, &opened, plugin_updated(3, host_plugin_status()));
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(opened.fake.reads(), 3);
    }

    #[gpui_kit::test]
    fn a_snapshot_reads_nothing_more(cx: &mut TestAppContext) {
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Ok(vec![]));
        let opened = open_with(cx, fake);
        dispatch(cx, &opened, Action::Snapshot { agents: vec![], repos: vec![alpha()], latest_seq: 5 });
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(opened.fake.reads(), 1);
    }

    #[gpui_kit::test]
    fn asks_while_a_read_is_out_read_once_more_only(cx: &mut TestAppContext) {
        let opened = open_with(cx, Rc::new(FakeHosts::default()));   // the connect's read is held
        for _ in 0..3 {
            dispatch(cx, &opened, Action::RepoAdded(alpha()));
        }
        assert_eq!(opened.fake.reads(), 1);
        opened.fake.release_hosts(Ok(vec![]));
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(opened.fake.reads(), 2);
        opened.fake.release_hosts(Ok(vec![]));
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(opened.fake.reads(), 2, "the three asks made one read");
    }

    #[gpui_kit::test]
    fn a_refused_read_drops_the_hosts_until_the_next_ask(cx: &mut TestAppContext) {
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Ok(vec![ready_host(alpha().id, "git.example.com/octo/alpha")]));
        fake.answer_hosts(Err(FakeHosts::api_error(503, "store_unavailable", "the store is busy")));
        let opened = open_with(cx, fake);
        dispatch(cx, &opened, Action::RepoAdded(alpha()));
        advance(cx, &opened, HOSTS_REREAD_GAP);
        assert_eq!(held(cx, &opened), None);
        advance(cx, &opened, HOSTS_READ_WAIT);
        assert_eq!(opened.fake.reads(), 2, "a refusal is not tried again by itself");
    }

    #[gpui_kit::test]
    fn a_read_waits_past_the_command_timeout_up_to_its_own(cx: &mut TestAppContext) {
        let opened = open_with(cx, Rc::new(FakeHosts::default()));
        advance(cx, &opened, TIMEOUT + Duration::from_secs(1));
        let hosts = vec![ready_host(alpha().id, "git.example.com/octo/alpha")];
        opened.fake.release_hosts(Ok(hosts.clone()));
        frame(cx, opened.window);
        assert_eq!(held(cx, &opened), Some(hosts));
        dispatch(cx, &opened, Action::RepoAdded(alpha()));
        advance(cx, &opened, HOSTS_REREAD_GAP + HOSTS_READ_WAIT);
        assert_eq!(held(cx, &opened), None, "no answer in its wait drops what was held");
    }

    #[gpui_kit::test]
    fn a_dropped_connection_gives_the_read_up_and_a_reconnect_reads_again(cx: &mut TestAppContext) {
        let opened = open_with(cx, Rc::new(FakeHosts::default()));
        dispatch(cx, &opened, Action::ConnectionChanged(Connection::Reconnecting));
        opened.fake.release_hosts(Ok(vec![ready_host(alpha().id, "git.example.com/octo/alpha")]));
        frame(cx, opened.window);
        assert_eq!(held(cx, &opened), None, "a read given up is not used");
        dispatch(cx, &opened, Action::ConnectionChanged(Connection::Connected));
        assert_eq!(opened.fake.reads(), 2);
    }

    #[gpui_kit::test]
    fn a_host_plugin_s_update_wakes_no_view(cx: &mut TestAppContext) {
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Ok(vec![]));
        let opened = open_with(cx, fake);
        dispatch(cx, &opened, Action::PluginsLoaded { plugins: vec![host_plugin_status()], tools: vec![] });
        let services = opened.shell.read_with(cx, |shell, _| shell.services().clone());
        let (hosts, agents) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
        let _subs = cx.update(|cx| {
            let (h, a) = (hosts.clone(), agents.clone());
            vec![cx.observe(&services.hosts, move |_, _| h.set(h.get() + 1)),
                 cx.observe(&services.agents, move |_, _| a.set(a.get() + 1))]
        });
        dispatch(cx, &opened, plugin_updated(2, host_plugin_status()));
        assert_eq!((hosts.get(), agents.get()), (0, 0));
    }
    ```
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test hosts_watch`.
- [ ] **Step 4: Implement** as the Interfaces say. `HostsState` is made, seeded and put in `ShellServices` in the facade beside `SignInsState`; the watch is made in `Shell::new` beside `AlertsWatch`.
- [ ] **Step 5: Run the task's checks:** `smithagents-app --lib`; `--test hosts_watch --test architecture_remed --test model --test monitors_watch --test shell_ui --test vocabulary`; `smithagents-server --test no_provider_names`; fmt; clippy.
- [ ] **Step 6: Commit:** `feat(app): the app reads each repository's host at connect and when a host plugin or a repository changes`.

---

### Task 8b: Each repository's host, and where a secret goes, in Settings

**Files:**
- Create: `crates/app/src/hosts_vm.rs` (`repo_host_line`, `git_hosts_line`)
- Modify: `crates/app/src/lib.rs` (`pub mod hosts_vm;`)
- Modify: `crates/app/src/view_models.rs` (`RepoRowVm.host`; `repo_rows`' third argument)
- Modify: `crates/app/src/views/settings/repositories.rs` (`RepositoriesSection::new` takes `&ShellServices` and observes `services.hosts` among them; draws `row.host`; `repo_host_id`), `crates/app/src/views/settings/mod.rs` (`SettingsPane::new` hands it `services`)
- Modify: `crates/app/src/secrets_vm.rs` (`SecretRowVm.git_line`), `crates/app/src/views/settings/secrets.rs` (draws it; `secret_git_line_id`)
- Create: `crates/app/tests/hosts_vm.rs`
- Modify: `crates/server/tests/no_provider_names.rs` (`../app/src/hosts_vm.rs`, `../app/tests/hosts_vm.rs`)
- Test: also `crates/app/tests/view_models.rs` (its `RepoRowVm { … }` literal gains `host: None`; every `repo_rows` call passes `None`), `crates/app/tests/settings_pane.rs`, `crates/app/tests/secrets_vm.rs`, `crates/app/tests/secrets_pane.rs`

**Interfaces:**
- Consumes: Task 8a's `HostsState::repo_hosts`, `ShellServices::hosts`, `common::hosts::{repo_host, ready_host, git_repo}`; `SecretStatus.git_hosts`; `shown_text`, `MAX_SHOWN_MESSAGE_CHARS`.
- Produces:
  ```rust
  // crates/app/src/hosts_vm.rs
  /// `<plugin name> · <identity>` when ready; else the identity, when there is one, then ` · `
  /// and the message; the daemon's words through `shown_text`.
  pub fn repo_host_line(host: &RepoHost) -> String;
  /// `Also given to git for <hosts>.` (joined with `, `), or `None` for none.
  pub fn git_hosts_line(hosts: &[String]) -> Option<String>;
  // crates/app/src/view_models.rs
  // RepoRowVm gains `pub host: Option<String>` (its repository's `repo_host_line`; None for a
  // plain folder, or while the hosts are not known or do not list it)
  pub fn repo_rows(repos: &[Repo], settings: Option<&FeedbackSettings>, hosts: Option<&[RepoHost]>) -> Vec<RepoRowVm>;
  // crates/app/src/views/settings/repositories.rs
  pub fn repo_host_id(id: RepoId) -> ElementId;                       // "repo-host-<id>"
  // crates/app/src/secrets_vm.rs: SecretRowVm gains `pub git_line: Option<String>`
  // crates/app/src/views/settings/secrets.rs
  pub fn secret_git_line_id(plugin_id: &str, key: &str) -> ElementId; // "secret-git-<plugin>-<key>"
  ```

- [ ] **Step 1: Record the clippy count of `smithagents-app`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/app/tests/hosts_vm.rs`:
    ```rust
    #[test]
    fn a_repository_s_host_line_follows_its_state() {
        let id = RepoId::new();
        assert_eq!(repo_host_line(&ready_host(id, "git.example.com/octo/alpha")), "Host Plug · git.example.com/octo/alpha");
        let off = "Host Plug serves git.example.com and is turned off. Turn on Host Plug to open pull requests and clone with its sign-in.";
        assert_eq!(repo_host_line(&repo_host(id, Some("git.example.com/octo/alpha"), RepoHostState::PluginOff, Some(off))),
            format!("git.example.com/octo/alpha · {off}"));
        let none = "This repository has no remote named origin on a host.";
        assert_eq!(repo_host_line(&repo_host(id, None, RepoHostState::NoRemote, Some(none))), none);
    }

    #[test]
    fn a_secret_given_to_git_says_for_which_hosts() {
        assert_eq!(git_hosts_line(&[]), None);
        assert_eq!(git_hosts_line(&["git.example.com".into()]).as_deref(), Some("Also given to git for git.example.com."));
        assert_eq!(git_hosts_line(&["a.example.com".into(), "b.example.com".into()]).as_deref(),
            Some("Also given to git for a.example.com, b.example.com."));
    }
    ```
  - `crates/app/tests/view_models.rs`:
    ```rust
    #[test]
    fn a_repository_row_carries_its_host_line() {
        let git = git_repo(RepoId::new(), "/path/to/alpha");
        let plain = Repo { source_control: None, ..git_repo(RepoId::new(), "/path/to/notes") };
        let hosts = vec![ready_host(git.id, "git.example.com/octo/alpha")];
        let rows = repo_rows(&[git.clone(), plain.clone()], None, Some(&hosts));
        let line = |id| rows.iter().find(|r| r.id == id).and_then(|r| r.host.clone());
        assert_eq!(line(git.id).as_deref(), Some("Host Plug · git.example.com/octo/alpha"));
        assert_eq!(line(plain.id), None);
        assert!(repo_rows(&[git], None, None).iter().all(|r| r.host.is_none()));
    }
    ```
  - `crates/app/tests/settings_pane.rs`:
    ```rust
    #[gpui_kit::test]
    fn a_repository_row_shows_its_host(cx: &mut TestAppContext) {
        let alpha = repo("/src/alpha");
        let plain = Repo { source_control: None, ..repo("/src/notes") };
        let setup = Setup { repos: vec![alpha.clone(), plain.clone()], ..Setup::new() };
        let (window, _, state) = setup.open(cx);
        state.update(cx, |state, cx| state.dispatch(
            Action::RepoHostsLoaded(vec![ready_host(alpha.id, "git.example.com/octo/alpha")]), cx));
        frame(cx, window);
        with_window(cx, window, |window, _| {
            assert_eq!(window.find(repo_host_id(alpha.id)).value(), Some("Host Plug · git.example.com/octo/alpha"));
            assert!(window.try_find(repo_host_id(plain.id)).is_none());
        });
    }
    ```
  - `crates/app/tests/secrets_vm.rs` (`common::secrets::design_overview`, whose plugin `github` declares `token`):
    ```rust
    #[test]
    fn a_secret_given_to_git_says_so_on_its_row() {
        let mut overview = design_overview();
        let plugin = overview.plugins.iter().position(|p| p.plugin_id == "github")
            .unwrap_or_else(|| panic!("no github group"));
        overview.plugins[plugin].secrets[0].git_hosts = vec!["github.com".into()];
        let vm = secrets_vm(&overview);
        let token = &vm.plugins[plugin].rows[0];
        assert_eq!(token.git_line.as_deref(), Some("Also given to git for github.com."));
        assert!(vm.plugins.iter().enumerate().filter(|(i, _)| *i != plugin)
            .flat_map(|(_, g)| &g.rows).all(|r| r.git_line.is_none()));
        assert!(vm.variables.iter().all(|r| r.git_line.is_none()));
    }
    ```
    `crates/app/tests/secrets_pane.rs` (its `open`, `label_of` and `is_shown`):
    ```rust
    #[gpui_kit::test]
    fn the_git_line_shows_under_the_secret_it_is_about(cx: &mut TestAppContext) {
        let mut overview = design_overview();
        for group in &mut overview.plugins {
            if group.plugin_id == "github" {
                group.secrets[0].git_hosts = vec!["github.com".into()];
            }
        }
        let opened = open(cx, Some(overview));
        assert_eq!(label_of(cx, opened.window, secret_git_line_id("github", "token")).as_deref(),
            Some("Also given to git for github.com."));
        assert!(!is_shown(cx, opened.window, secret_git_line_id("fake-vault", "config")));
    }
    ```
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test hosts_vm --test view_models --test settings_pane --test secrets_vm --test secrets_pane`.
- [ ] **Step 4: Implement** as the Interfaces say. The section reads `services.hosts` for its rows.
- [ ] **Step 5: Run the task's checks:** `smithagents-app --lib`; `--test hosts_vm --test view_models --test settings_pane --test secrets_vm --test secrets_pane --test secrets_log --test architecture_remed --test vocabulary`; `smithagents-server --test no_provider_names`; fmt; clippy.
- [ ] **Step 6: Commit:** `feat(app): Settings shows each repository's host and the hosts git is given a secret for`.

---

### Task 9: A clone of a hosted repository in "Add repository"

After Task 8b, whose host line and `hosts_vm.rs` it builds on.

**Files:**
- Modify: `crates/app/src/link/hosts.rs` (`HostCommands::clone_repo`; `DaemonLink::clone_repo`, which sends `Action::RepoAdded`)
- Modify: `crates/app/src/view_models.rs` (`ADD_CHOICES` gains its fourth; `CLONE_UNSUPPORTED_TEXT`'s words)
- Modify: `crates/app/src/hosts_vm.rs` (the clone's texts, `cloning_text`, `CLONE_WAIT`, `clone_error_text`)
- Modify: `crates/app/src/views/settings/repositories.rs` (the address field and its help, shown with the clone choice; the button `Clone`; the clone sent through `host_commands` and its refusal through `clone_error_text`)
- Modify: `crates/client/src/lib.rs` (`LONG_OP_TOTAL_TIMEOUT` joins its `pub use api::{…}` list)
- Create: `crates/app/tests/settings_clone.rs` (its window opens at least 2600 high: Agent defaults' Isolation group and Task 8b's host lines push Source repositories down; raise it if the address field is not drawn, and show each first red on its subject, never on a field that is not drawn)
- Modify: `crates/app/tests/common/hosts.rs` (`HostCall::Clone`; `answer_clone`, `release_clone`, `clones`), `crates/app/tests/common/steps.rs` (`click`, `choose_by_label`, `type_into`, `value_of`, `name_of`, `disabled`), `crates/server/tests/no_provider_names.rs` (`../app/tests/settings_clone.rs`)
- Test: `crates/app/tests/view_models.rs`, `crates/app/tests/settings_pane.rs` (its `const ADD_CHOICES: [&str; 3]` becomes four with `A clone of a hosted repository`, and `adding_a_repository_asks_which_of_the_three_it_is` becomes `…_of_the_four_it_is`, asserting four radios), `crates/app/tests/hosts_vm.rs`, `crates/app/tests/settings_clone.rs`

**Interfaces:**
- Consumes: `smithagents_core::hosts::{clone_address, CLONE_NOT_HTTPS, INVALID_CLONE_SOURCE}`; `Client::clone_repo(path, clone_from)`; `LONG_OP_TOTAL_TIMEOUT` (`crates/client/src/api/mod.rs`); `repo_error_text`; `validate_repo_path_input_in`; `shown_text`, `MAX_SHOWN_MESSAGE_CHARS`.
- Produces:
  ```rust
  // HostCommands gains
  /// Clones `clone_from` into `path` and adds it; the link tells the UI with `Action::RepoAdded`.
  fn clone_repo(&self, path: &Path, clone_from: &str) -> LocalBoxFuture<'static, Result<Repo, LinkError>>;
  // crates/app/src/view_models.rs
  pub const ADD_CHOICES: [(AddSourceControl, &str); 4]; // + (AddSourceControl::Clone, "A clone of a hosted repository")
  pub const CLONE_UNSUPPORTED_TEXT: &str = "Enter a local folder here. To clone from an address, choose A clone of a hosted repository.";
  // crates/app/src/hosts_vm.rs
  pub const CLONE_CHOICE_LABEL: &str = "A clone of a hosted repository";
  pub const ADDRESS_LABEL: &str = "Address";
  pub const ADDRESS_PLACEHOLDER: &str = "https://git.example.com/team/alpha.git";
  pub const ADDRESS_HELP: &str = "The repository's https address. It is cloned into the folder above, which must be missing or empty and outside SmithAgents' own folder. A plugin that serves the host gives its sign-in; a public repository needs none.";
  pub const CLONE_LABEL: &str = "Clone";
  /// How long a clone is waited for: the client's own bound on it.
  pub const CLONE_WAIT: Duration = LONG_OP_TOTAL_TIMEOUT;
  /// `Cloning <identity>…`
  pub fn cloning_text(identity: &str) -> String;
  /// A clone's refusal: the clone's six codes as the daemon writes them, through `shown_text`
  /// at `MAX_SHOWN_MESSAGE_CHARS`; anything else as `repo_error_text` reads it.
  pub fn clone_error_text(error: &LinkError) -> String;
  // crates/app/src/views/settings/repositories.rs
  pub const ADDRESS_INPUT_ID: &str = "repo-clone-address";
  pub const ADDRESS_HELP_ID: &str = "repo-clone-address-help";
  // crates/app/tests/common/hosts.rs
  // HostCall gains `Clone { path: PathBuf, address: String }`; FakeHosts gains
  pub fn answer_clone(&self, answer: Result<Repo, LinkError>);
  pub fn release_clone(&self, answer: Result<Repo, LinkError>);
  /// Each clone sent: its folder and its address.
  pub fn clones(&self) -> Vec<(PathBuf, String)>;
  ```
  `crates/app/tests/common/steps.rs` gains (its `use` lines gain `gpui_kit::test::TestQueryExt as _` and `gpui_kit::ElementId`):
  ```rust
  /// Clicks `id` after a fresh frame, then lets what it started run.
  pub fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
      let id = id.into();
      with_window(cx, window, |window, cx| window.click(id, cx));
      frame(cx, window);
  }

  /// Clicks the radio named `label` of the radio group `group`.
  pub fn choose_by_label(cx: &mut TestAppContext, window: WindowHandle<Root>, group: &'static str, label: &str) {
      with_window(cx, window, |window, cx| {
          let target = window.within(group).find_by_label(label);
          let id = target.path().last().cloned().unwrap_or_else(|| panic!("no radio named {label}"));
          window.within(group).click(id, cx);
      });
      frame(cx, window);
  }

  /// Puts `text` in the box `id` in place of what it holds.
  pub fn type_into(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>, text: &str) {
      let id = id.into();
      with_window(cx, window, |window, cx| {
          window.click(id, cx);
          window.press("cmd-a", cx);
          window.press("backspace", cx);
          window.input(text, cx);
      });
      frame(cx, window);
  }

  /// What the box `id` holds.
  pub fn value_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> String {
      let id = id.into();
      with_window(cx, window, |window, _| window.find(id).value().unwrap_or_default().to_owned())
  }

  /// The accessible name of `id` (a button's label), when it is drawn.
  pub fn name_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> Option<String> {
      let id = id.into();
      with_window(cx, window, |window, _| window.try_find(id).and_then(|e| e.label().map(str::to_owned)))
  }

  /// Whether `id` is drawn disabled.
  pub fn disabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
      let id = id.into();
      with_window(cx, window, |window, _| window.try_find(id).is_some_and(|e| e.disabled() == Some(true)))
  }
  ```
  The add button's label and accessible name are `Clone` with the clone choice (`Add` / `Add repository` with the others), and `cloning_text(identity)` while a clone runs.

- [ ] **Step 1: Record the clippy counts of `smithagents-app` and `smithagents-client`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/app/tests/hosts_vm.rs`:
    ```rust
    #[test]
    fn a_clone_s_refusal_reads_as_the_daemon_wrote_it() {
        let refused = "git.example.com refused the clone: it needs a sign-in that can read the repository.";
        assert_eq!(clone_error_text(&FakeHosts::api_error(502, "clone_refused", refused)), refused);
        assert_eq!(clone_error_text(&FakeHosts::api_error(409, "folder_not_empty", "x")),
            "A new repository needs a folder that is empty or does not exist yet.");
        assert_eq!(cloning_text("git.example.com/octo/alpha"), "Cloning git.example.com/octo/alpha…");
    }
    ```
  - `crates/app/tests/settings_clone.rs` (the steps of `common::steps`):
    ```rust
    const TIMEOUT: Duration = Duration::from_secs(5);

    struct Opened { window: WindowHandle<Root>, fake: Rc<FakeHosts> }

    /// An offline shell, connected, with no repository; its host commands a fresh `FakeHosts`
    /// (whose connect read is answered empty), its command timeout `TIMEOUT`.
    fn open(cx: &mut TestAppContext) -> Opened {
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Ok(vec![]));
        let mut model = ShellModel::new();
        model.apply(Action::Snapshot { agents: vec![], repos: vec![], latest_seq: 1 });
        model.apply(Action::ConnectionChanged(Connection::Connected));
        let (window, _) = open_shell_options(cx, ShellOptions {
            model, host_commands: Some(fake.clone()), command_timeout: Some(TIMEOUT), ..Default::default()
        }, (1200., 2600.));
        frame(cx, window);
        Opened { window, fake }
    }

    fn choose_clone(cx: &mut TestAppContext, window: WindowHandle<Root>) {
        choose_by_label(cx, window, ADD_CHOICES_ID, CLONE_CHOICE_LABEL);
    }

    /// The line under the path field, if any.
    fn line_under_path(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<String> {
        name_of(cx, window, REPO_PATH_ERROR_ID)
    }

    fn cloned_repo() -> Repo {
        git_repo(RepoId::new(), "/path/to/alpha")
    }

    #[gpui_kit::test]
    fn the_clone_choice_asks_for_an_address(cx: &mut TestAppContext) {
        let opened = open(cx);
        let w = opened.window;
        assert_eq!(name_of(cx, w, ADDRESS_INPUT_ID), None);
        assert_eq!(name_of(cx, w, ADD_REPO_ID).as_deref(), Some("Add repository"));
        choose_clone(cx, w);
        with_window(cx, w, |window, _| {
            assert_eq!(window.find(ADDRESS_INPUT_ID).placeholder(), Some(ADDRESS_PLACEHOLDER));
            assert_eq!(window.find(ADDRESS_HELP_ID).value(), Some(ADDRESS_HELP));
        });
        assert_eq!(name_of(cx, w, ADD_REPO_ID).as_deref(), Some(CLONE_LABEL));
        choose_by_label(cx, w, ADD_CHOICES_ID, "An existing git repository");
        assert_eq!(name_of(cx, w, ADDRESS_INPUT_ID), None);
        assert_eq!(name_of(cx, w, ADD_REPO_ID).as_deref(), Some("Add repository"));
    }

    #[gpui_kit::test]
    fn a_clone_sends_the_folder_and_the_address_and_says_what_it_clones(cx: &mut TestAppContext) {
        let opened = open(cx);
        let w = opened.window;
        choose_clone(cx, w);
        type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
        type_into(cx, w, ADDRESS_INPUT_ID, " https://git.example.com/octo/alpha.git ");
        click(cx, w, ADD_REPO_ID);
        assert_eq!(opened.fake.clones(),
            [(PathBuf::from("/path/to/alpha"), "https://git.example.com/octo/alpha.git".to_owned())]);
        assert_eq!(name_of(cx, w, ADD_REPO_ID).as_deref(), Some("Cloning git.example.com/octo/alpha…"));
        assert!(disabled(cx, w, ADD_REPO_ID) && disabled(cx, w, ADDRESS_INPUT_ID));
        opened.fake.release_clone(Ok(cloned_repo()));
        frame(cx, w);
        assert_eq!((value_of(cx, w, REPO_PATH_INPUT_ID), value_of(cx, w, ADDRESS_INPUT_ID)), (String::new(), String::new()));
        assert_eq!(line_under_path(cx, w), None);
    }

    #[gpui_kit::test]
    fn an_address_the_daemon_would_refuse_is_said_before_anything_is_sent(cx: &mut TestAppContext) {
        let opened = open(cx);
        let w = opened.window;
        choose_clone(cx, w);
        type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
        for (address, said) in [("ssh://git.example.com/octo/alpha.git", CLONE_NOT_HTTPS),
                                ("https://git.example.com", INVALID_CLONE_SOURCE)] {
            type_into(cx, w, ADDRESS_INPUT_ID, address);
            click(cx, w, ADD_REPO_ID);
            assert_eq!(line_under_path(cx, w).as_deref(), Some(said), "{address}");
        }
        assert!(opened.fake.clones().is_empty());
    }

    #[gpui_kit::test]
    fn a_refused_clone_shows_its_sentence_as_the_daemon_wrote_it(cx: &mut TestAppContext) {
        let opened = open(cx);
        let w = opened.window;
        let sentence = "git.example.com refused the clone: it needs a sign-in that can read the repository. Host Plug on this runtime: signed out.";
        opened.fake.answer_clone(Err(FakeHosts::api_error(502, "clone_refused", sentence)));
        choose_clone(cx, w);
        type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
        type_into(cx, w, ADDRESS_INPUT_ID, "https://git.example.com/octo/alpha.git");
        click(cx, w, ADD_REPO_ID);
        assert_eq!(line_under_path(cx, w).as_deref(), Some(sentence));
    }

    #[gpui_kit::test]
    fn a_clone_waits_longer_than_the_command_timeout(cx: &mut TestAppContext) {
        let opened = open(cx);
        let w = opened.window;
        choose_clone(cx, w);
        type_into(cx, w, REPO_PATH_INPUT_ID, "/path/to/alpha");
        type_into(cx, w, ADDRESS_INPUT_ID, "https://git.example.com/octo/alpha.git");
        click(cx, w, ADD_REPO_ID);
        cx.executor().advance_clock(TIMEOUT + Duration::from_secs(1));
        frame(cx, w);
        assert_eq!(line_under_path(cx, w), None, "still waiting after the command timeout");
        cx.executor().advance_clock(CLONE_WAIT);
        frame(cx, w);
        assert_eq!(line_under_path(cx, w).as_deref(), Some(DAEMON_SILENT_TEXT));
    }
    ```
  - `crates/app/tests/view_models.rs`: `a_url_says_cloning_is_not_supported_yet` becomes
    ```rust
    #[test]
    fn a_url_in_the_path_field_points_to_the_clone_choice() {
        assert_eq!(CLONE_UNSUPPORTED_TEXT,
            "Enter a local folder here. To clone from an address, choose A clone of a hosted repository.");
        for raw in ["https://github.com/acme/app.git", "http://example.com/app", "git@github.com:acme/app.git",
                    "  ssh://git@host/app ", "git://host/app", "HTTPS://GITHUB.COM/acme/app"] {
            assert_eq!(validate(raw), Err(CLONE_UNSUPPORTED_TEXT), "{raw}");
        }
    }
    ```
  - `crates/app/tests/settings_pane.rs`: `const ADD_CHOICES: [&str; 4]` gains `"A clone of a hosted repository"`; `adding_a_repository_asks_which_of_the_three_it_is` becomes `adding_a_repository_asks_which_of_the_four_it_is`, whose list reads
    ```rust
    assert_eq!(
        add_choices(cx, window),
        [
            (ADD_CHOICES[0].to_owned(), true, false),
            (ADD_CHOICES[1].to_owned(), false, false),
            (ADD_CHOICES[2].to_owned(), false, false),
            (ADD_CHOICES[3].to_owned(), false, false),
        ],
        "the four, the first selected"
    );
    ```
    and its last list, after the refused add, gains the fourth the same way:
    ```rust
    assert_eq!(
        add_choices(cx, window),
        [
            (ADD_CHOICES[0].to_owned(), false, false),
            (ADD_CHOICES[1].to_owned(), false, false),
            (ADD_CHOICES[2].to_owned(), true, false),
            (ADD_CHOICES[3].to_owned(), false, false),
        ]
    );
    ```
    The rest of it is unchanged (the three adds it sends are the first three choices').
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test settings_clone --test hosts_vm --test view_models --test settings_pane`.
- [ ] **Step 4: Implement.** The address's `InputState` is made in `RepositoriesSection::new`. With the clone choice, `submit_repo` takes the folder through `validate_repo_path_input_in`, the trimmed address through `clone_address` (a refusal's `sentence()` under the field, nothing sent), and sends `clone_repo` waiting `CLONE_WAIT.max(command timeout)`; the outcome is read as the add's (`finish_add`), a refusal through `clone_error_text`, the address field cleared too on an answer. The log says "cloning a repository" with no address or identity.
- [ ] **Step 5: Run the task's checks:** `smithagents-app --lib`; `--test settings_clone --test settings_pane --test view_models --test hosts_vm --test vocabulary`; `smithagents-client --lib`; `smithagents-server --test no_provider_names`; fmt; clippy on both crates.
- [ ] **Step 6: Commit:** `feat(app): Settings clones a hosted repository into a folder of the runtime`.

---

### Task 10: `Clone to <runtime>…` on a repository's record

**Files:**
- Modify: `crates/app/src/record_actions_vm.rs` (`HostAction::Clone` and its hand-written `Debug`; `host_actions` takes the hosts; `clone_label`, `clone_title`, `clone_folder_label`, `cloned_text`, `CLONE_FOLDER_HELP`, `CLONE_FAILED_TITLE`)
- Create: `crates/app/src/views/record_pane/clone.rs` (the dialog; the clone in the pane's slot)
- Modify: `crates/app/src/views/record_pane.rs` (`mod clone;`; observes `services.hosts`; the module doc's list), `crates/app/src/views/record_pane/actions.rs` (the button and `Command::Clone`; its two exhaustive matches on `HostAction`: `offered_start` gains `HostAction::Clone { .. } => None`, and the buttons' match gains the clone's button; `host_action_id`'s match is `record_actions_vm.rs`')
- Create: `crates/app/tests/record_clone.rs`
- Modify: `crates/app/tests/common/steps.rs` (`label_of`, `dialog_open`), `crates/server/tests/no_provider_names.rs` (`../app/src/views/record_pane/clone.rs`, `../app/tests/record_clone.rs`)
- Test: `crates/app/tests/record_actions_vm.rs` (every existing `host_actions` call gains a fourth argument, `None`), `crates/app/tests/record_clone.rs`

**Interfaces:**
- Consumes: Task 2's `record_clone_address`; Task 8a's `HostsState::repo_hosts`, `host_plugin_status`, `repo_host`; Task 9's `HostCommands::clone_repo`, `CLONE_WAIT`, `cloning_text`, `clone_error_text`, `FakeHosts::{answer_clone, release_clone, clones}`; `validate_repo_path_input_in`, `ABSOLUTE_PATH_TEXT`; `WorkspaceMeta::runtime_name`; `overlay::open_dialog`; `RecordPanel`'s `command_slot` and its `notify`; `SelectedRecord`; `RECORD_NOTICE_ID`.
- Produces:
  ```rust
  // crates/app/src/record_actions_vm.rs
  HostAction::Clone { identity: String, address: String } // a record of shape `repository` whose
      // `clone_url` value `record_clone_address` takes for its `repository` value, when the hosts
      // are known and none of them has that identity; `Debug` prints `Clone` only
  pub fn host_actions(item: &ResourceItem, shape: Option<&str>, fields: &[FieldInfo], hosts: Option<&[RepoHost]>) -> Vec<HostAction>;
  pub fn clone_label(runtime: &str) -> String;          // "Clone to <runtime>…"
  pub fn clone_title(identity: &str) -> String;         // "Clone <identity>"
  pub fn clone_folder_label(runtime: &str) -> String;   // "Folder on <runtime>"
  pub const CLONE_FOLDER_HELP: &str = "A folder that is missing or empty, outside SmithAgents' own folder. The repository is added to Source repositories.";
  pub fn cloned_text(identity: &str, path: &str) -> String; // "Cloned <identity> into <path>."
  pub const CLONE_FAILED_TITLE: &str = "Could not clone the repository";
  // host_action_id(&HostAction::Clone { .. }) is "record-clone"
  // crates/app/src/views/record_pane/clone.rs
  pub const CLONE_TITLE_ID: &str = "record-clone-title";
  pub const CLONE_FOLDER_ID: &str = "record-clone-folder";
  pub const CLONE_HELP_ID: &str = "record-clone-help";
  pub const CLONE_SAID_ID: &str = "record-clone-said";
  pub const CLONE_CANCEL_ID: &str = "record-clone-cancel";
  pub const CLONE_CONFIRM_ID: &str = "record-clone-confirm";
  ```
  `crates/app/tests/common/steps.rs` gains (its `use` lines gain `gpui_kit::component::WindowExt as _`, for `has_active_dialog`):
  ```rust
  /// What `id` reads to assistive technology: a `Label`'s text (its value), else its name;
  /// `None` when it is not drawn.
  pub fn label_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> Option<String> {
      let id = id.into();
      with_window(cx, window, |window, _| {
          window.try_find(id).and_then(|e| e.value().or(e.label()).map(str::to_owned))
      })
  }

  /// Whether a dialog shows.
  pub fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
      with_window(cx, window, |window, cx| window.has_active_dialog(cx))
  }
  ```

- [ ] **Step 1: Record the clippy count of `smithagents-app`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/app/tests/record_actions_vm.rs` (the record's fields are `host_plugin_status()`'s `repos` resource's):
    ```rust
    fn repos_fields() -> Vec<FieldInfo> {
        host_plugin_status().resources.into_iter().find(|r| r.kind == "repos")
            .map(|r| r.fields).unwrap_or_else(|| panic!("no repos resource"))
    }

    fn repository_item(repository: &str, clone_url: &str) -> ResourceItem {
        item(repository, repository, json!({ "repository": repository, "clone_url": clone_url }))
    }

    #[test]
    fn a_clone_address_of_another_repository_offers_no_clone() {
        let fields = repos_fields();
        let item = repository_item("git.example.com/octo/alpha", "https://git.example.com/octo/alpha.git");
        let none_here: Vec<RepoHost> = Vec::new();
        assert_eq!(host_actions(&item, Some("repository"), &fields, Some(&none_here)),
            [HostAction::Clone { identity: "git.example.com/octo/alpha".into(),
                address: "https://git.example.com/octo/alpha.git".into() }]);
        for other in ["https://git.example.com/octo/beta.git", "https://git.example.org/octo/alpha.git",
                      "https://user@git.example.com/octo/alpha.git", "https://git.example.com:8443/octo/alpha.git"] {
            let item = repository_item("git.example.com/octo/alpha", other);
            assert!(host_actions(&item, Some("repository"), &fields, Some(&none_here)).is_empty(), "{other}");
        }
        assert!(host_actions(&item, Some("repository"), &fields, None).is_empty(), "hosts not known");
        let here = vec![repo_host(RepoId::new(), Some("git.example.com/octo/alpha"), RepoHostState::NoPlugin,
            Some("No plugin serves git.example.com."))];
        assert!(host_actions(&item, Some("repository"), &fields, Some(&here)).is_empty(), "already here");
        assert!(host_actions(&item, Some("ticket"), &fields, Some(&none_here)).iter()
            .all(|a| !matches!(a, HostAction::Clone { .. })));
        let shown = format!("{:?}", HostAction::Clone { identity: "x".into(), address: "https://git.example.com/a/b.git".into() });
        assert!(!shown.contains("git.example.com"), "{shown}");
    }

    #[test]
    fn the_clone_s_texts_are_the_design_s() {
        assert_eq!(clone_label("build box"), "Clone to build box…");
        assert_eq!(clone_title("git.example.com/octo/alpha"), "Clone git.example.com/octo/alpha");
        assert_eq!(clone_folder_label("build box"), "Folder on build box");
        assert_eq!(cloned_text("git.example.com/octo/alpha", "/path/to/alpha"),
            "Cloned git.example.com/octo/alpha into /path/to/alpha.");
    }
    ```
  - `crates/app/tests/record_clone.rs`:
    ```rust
    const TIMEOUT: Duration = Duration::from_secs(5);
    const ALPHA: &str = "git.example.com/octo/alpha";
    const ALPHA_URL: &str = "https://git.example.com/octo/alpha.git";

    struct Opened { window: WindowHandle<Root>, state: Entity<ShellState>, fake: Rc<FakeHosts> }

    fn repository_item(clone_url: &str) -> ResourceItem {
        item(ALPHA, ALPHA, json!({ "repository": ALPHA, "clone_url": clone_url }))
    }

    /// An offline shell on the runtime `build box`, connected, whose hosts are known and hold
    /// no repository, with `Host Plug`'s repository record `alpha` selected.
    fn shown(cx: &mut TestAppContext, clone_url: &str) -> Opened {
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Ok(vec![]));
        let mut model = ShellModel::new();
        model.apply(Action::ConnectionChanged(Connection::Connected));
        let (window, shell) = open_shell_options(cx, ShellOptions {
            model, host_commands: Some(fake.clone()), command_timeout: Some(TIMEOUT),
            workspace_is_remote: true, runtime_name: Some("build box".to_owned()), ..Default::default()
        }, (1200., 800.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        let status = host_plugin_status();
        let tools = status.tools.clone();
        state.update(cx, |state, cx| state.dispatch(Action::PluginsLoaded { plugins: vec![status], tools }, cx));
        let record = SelectedRecord { tool_id: "hostplug:repos".into(), plugin_id: "hostplug".into(),
            resource: "repos".into(), item: repository_item(clone_url) };
        state.update(cx, |state, cx| state.select_record(record, cx));
        frame(cx, window);
        Opened { window, state, fake }
    }

    #[gpui_kit::test]
    fn the_dialog_asks_for_a_folder_and_clones_the_record_s_address(cx: &mut TestAppContext) {
        let opened = shown(cx, ALPHA_URL);
        let w = opened.window;
        assert_eq!(label_of(cx, w, "record-clone").as_deref(), Some("Clone to build box…"));
        click(cx, w, "record-clone");
        assert!(dialog_open(cx, w));
        assert_eq!(label_of(cx, w, CLONE_TITLE_ID).as_deref(), Some("Clone git.example.com/octo/alpha"));
        // An empty box's value is "": its accessible name is read, not `label_of`'s value.
        let folder = with_window(cx, w, |window, _| window.find(CLONE_FOLDER_ID).label().map(str::to_owned));
        assert_eq!(folder.as_deref(), Some("Folder on build box"));
        assert_eq!(label_of(cx, w, CLONE_HELP_ID).as_deref(), Some(CLONE_FOLDER_HELP));
        click(cx, w, CLONE_CANCEL_ID);
        assert!(!dialog_open(cx, w) && opened.fake.clones().is_empty());
        click(cx, w, "record-clone");
        type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
        click(cx, w, CLONE_CONFIRM_ID);
        assert!(!dialog_open(cx, w));
        assert_eq!(opened.fake.clones(), [(PathBuf::from("/path/to/alpha"), ALPHA_URL.to_owned())]);
        assert_eq!(label_of(cx, w, "record-clone").as_deref(), Some("Cloning git.example.com/octo/alpha…"));
        opened.fake.release_clone(Ok(cloned_repo()));
        frame(cx, w);
        assert_eq!(label_of(cx, w, RECORD_NOTICE_ID).as_deref(),
            Some("Cloned git.example.com/octo/alpha into /path/to/alpha."));
    }

    #[gpui_kit::test]
    fn a_folder_the_app_does_not_take_is_said_in_the_dialog(cx: &mut TestAppContext) {
        let opened = shown(cx, ALPHA_URL);
        let w = opened.window;
        click(cx, w, "record-clone");
        type_into(cx, w, CLONE_FOLDER_ID, "relative/path");
        click(cx, w, CLONE_CONFIRM_ID);
        assert!(dialog_open(cx, w));
        assert_eq!(label_of(cx, w, CLONE_SAID_ID).as_deref(), Some(ABSOLUTE_PATH_TEXT));
        assert!(opened.fake.clones().is_empty());
    }

    #[gpui_kit::test]
    fn a_refused_clone_is_a_notification(cx: &mut TestAppContext) {
        let opened = shown(cx, ALPHA_URL);
        let w = opened.window;
        let sentence = "git.example.com refused the clone: it needs a sign-in that can read the repository.";
        opened.fake.answer_clone(Err(FakeHosts::api_error(502, "clone_refused", sentence)));
        click(cx, w, "record-clone");
        type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
        click(cx, w, CLONE_CONFIRM_ID);
        assert_eq!(label_of(cx, w, RECORD_NOTICE_ID).as_deref(), Some(sentence));
    }

    #[gpui_kit::test]
    fn the_record_s_clone_waits_longer_than_the_command_timeout(cx: &mut TestAppContext) {
        let opened = shown(cx, ALPHA_URL);
        let w = opened.window;
        click(cx, w, "record-clone");
        type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
        click(cx, w, CLONE_CONFIRM_ID);
        cx.executor().advance_clock(TIMEOUT + Duration::from_secs(1));
        frame(cx, w);
        assert_eq!(label_of(cx, w, RECORD_NOTICE_ID), None, "still waiting after the command timeout");
        cx.executor().advance_clock(CLONE_WAIT);
        frame(cx, w);
        assert!(label_of(cx, w, RECORD_NOTICE_ID).is_some_and(|said| said.starts_with("The daemon did not answer")));
    }

    #[gpui_kit::test]
    fn a_record_whose_clone_address_changed_before_the_press_is_not_cloned(cx: &mut TestAppContext) {
        let opened = shown(cx, ALPHA_URL);
        let w = opened.window;
        click(cx, w, "record-clone");
        type_into(cx, w, CLONE_FOLDER_ID, "/path/to/alpha");
        // A newer copy of the record names another repository's address before Clone is pressed.
        let mut newer = repository_item("https://git.example.com/octo/beta.git");
        newer.synced_at += chrono::TimeDelta::seconds(1);
        opened.state.update(cx, |state, cx| state.refresh_selected("hostplug", "repos", &newer, cx));
        click(cx, w, CLONE_CONFIRM_ID);
        assert!(opened.fake.clones().is_empty(), "H2 at the send");
    }

    fn cloned_repo() -> Repo {
        git_repo(RepoId::new(), "/path/to/alpha")
    }
    ```
    (`ShellState::refresh_selected(plugin_id, resource, &item, cx)` is the facade's, which hands the newer copy to `PluginsState::refresh_selected`.)
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test record_actions_vm --test record_clone`.
- [ ] **Step 4: Implement.** `host_actions` gains the clone for `shape == "repository"`, after the start; the existing callers pass the hosts from `services.hosts`. The dialog's `InputState` is made when it opens (`overlay::open_dialog`, as `run_sheet::open` opens its own); Enter in the folder field presses nothing (`without_enter`); Clone validates the folder, checks the shown record again with `record_clone_address`, closes the dialog, and sends through `RecordPanel`'s slot waiting `CLONE_WAIT.max(command timeout)`; done and refused are the pane's `notify` (`CLONE_FAILED_TITLE` and `clone_error_text` for a refusal; the pane's silent text for no answer). The log names no identity, address or path.
- [ ] **Step 5: Run the task's checks:** `smithagents-app --lib`; `--test record_actions_vm --test record_clone --test record_pane --test record_plugin_actions --test vocabulary`; `smithagents-server --test no_provider_names`; fmt; clippy.
- [ ] **Step 6: Commit:** `feat(app): a repository's record offers to clone it into a folder of the runtime`.

---

### Task 11a: The pull request's form, ready for the agent bar

The offer rule, the form and its request, and the agents notices' log line. Nothing shows the button yet: plan 4b's bar does.

**Files:**
- Modify: `crates/app/src/link/hosts.rs` (`HostCommands::{agent_pull_request_draft, open_agent_pull_request}`; `DaemonLink`'s two)
- Modify: `crates/app/src/shell_state/domains.rs` (`HostsState::host_of`)
- Create: `crates/app/src/pull_request_vm.rs` (the offer rule, the form's fields and texts, the request)
- Create: `crates/app/src/views/pull_request_form.rs` (`PullRequestForm`; `open`)
- Modify: `crates/app/src/lib.rs` (`pub mod pull_request_vm;`), `crates/app/src/views/mod.rs` (`pub mod pull_request_form;`)
- Modify: `crates/app/src/views/agents/mod.rs` (`notify`'s debug line: the title and the kind, never the text)
- Create: `crates/app/tests/pull_request_vm.rs`, `crates/app/tests/pull_request_form.rs`, `crates/app/tests/hosts_log.rs` (its window opens at least 2600 high, raised if a field it types into is not drawn; its `RefusingClose` implements all of `AgentCommands`, with `Isolation` and `DeliverAnswer` from `smithagents_core::agent`)
- Modify: `crates/app/tests/common/hosts.rs` (`HostCall::{Draft, Open}`; `answer_draft`, `answer_open`; `pull_request_draft`), `crates/app/tests/common/steps.rs` (`drawn`, `ask_to_close`), `crates/server/tests/no_provider_names.rs` (the five new files)

**Interfaces:**
- Consumes: the client's `agent_pull_request_draft`, `open_agent_pull_request`; `PullRequestDraft` (Task 3's `offers_draft`), `ClosesIssue`, `OpenPullRequest`, `ActionBatch`; `InputForm::{new, with_entries, values}`, `FormField`, `FieldKind::{Text, Multiline, Bool}`, `Entry`, `form_control_id`; `without_enter`; `REVIEW_PLAN_LABEL`, `FORM_CANCEL_LABEL` (`actions_vm`); `run_sheet::open(services, SheetRuns::One(id), window, cx)`, `RUN_SHEET_ID`; `Action::ActionRunsUpserted`; `Intent::feedback_origin`; `IntentsState::{intent, intents_loaded}`; `command_error_text`, `shown_text`; Task 8a's `HostsState::repo_hosts`; `common::action_runs::{proposed, batch_id}`.
- Produces:
  ```rust
  // HostCommands gains
  fn agent_pull_request_draft(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<PullRequestDraft, LinkError>>;
  fn open_agent_pull_request(&self, agent: AgentId, req: OpenPullRequest) -> LocalBoxFuture<'static, Result<ActionBatch, LinkError>>;
  // crates/app/src/shell_state/domains.rs
  impl HostsState {
      /// The host of repository `id`, when the hosts are known and list it.
      pub fn host_of(&self, id: RepoId) -> Option<&RepoHost>;
  }
  // crates/app/src/pull_request_vm.rs
  pub const OPEN_PULL_REQUEST_LABEL: &str = "Open pull request…";
  pub const PULL_REQUEST_FAILED: &str = "Could not open a pull request";
  pub const FORM_TITLE: &str = "Open a pull request";
  /// `From <head> into <base> on <identity>. Nothing is sent until you approve the request <plugin name> plans.`
  pub fn form_first_line(draft: &PullRequestDraft) -> String;
  /// `Close <reference> when it merges: <title>`, the ticket's words through `shown_text`.
  pub fn closes_label(closes: &ClosesIssue) -> String;
  /// The design's rule: an open agent with a branch, not of a Feedback idea, a container agent
  /// only once delivered, whose repository's host is `ready` with `pull_requests` and `listed`.
  /// An agent whose intent is not loaded yet (`intent_id` set, `intent` None, `intents_loaded`
  /// false) is not offered one yet.
  pub fn pull_request_offered(agent: &Agent, host: Option<&RepoHost>, intent: Option<&Intent>, intents_loaded: bool) -> bool;
  /// The form's fields: `title` (Text, "Title", required), `body` (Multiline, "Description"),
  /// `base` (Text, "Into branch", required), `draft` (Bool, "Open as a draft", when `offers_draft`),
  /// `closes` (Bool, `closes_label`, when the draft has `closes`).
  pub fn form_fields(draft: &PullRequestDraft) -> Vec<FormField>;
  /// The draft's values: title, body, base, `draft` as drafted, `closes` ticked.
  pub fn form_entries(draft: &PullRequestDraft) -> Vec<Entry>;
  /// What `Review plan…` sends, from the form's values.
  pub fn open_request(values: &serde_json::Value) -> OpenPullRequest;
  // crates/app/src/views/pull_request_form.rs
  pub const PULL_REQUEST_FORM_ID: &str = "pull-request-form";
  pub const PULL_REQUEST_FIRST_LINE_ID: &str = "pull-request-first-line";
  pub const PULL_REQUEST_SAID_ID: &str = "pull-request-said";
  pub const PULL_REQUEST_CANCEL_ID: &str = "pull-request-cancel";
  pub const PULL_REQUEST_SUBMIT_ID: &str = "pull-request-submit";
  /// Opens the form for `draft` in a dialog. Its `Review plan…` sends the request (the shell's
  /// command timeout); an answer closes it, puts the run in the model and opens its sheet.
  pub fn open(services: ShellServices, draft: PullRequestDraft, window: &mut Window, cx: &mut App);
  // crates/app/tests/common/hosts.rs
  // HostCall gains `Draft(AgentId)` and `Open(AgentId, OpenPullRequest)`; FakeHosts gains
  pub fn answer_draft(&self, answer: Result<PullRequestDraft, LinkError>);
  pub fn answer_open(&self, answer: Result<ActionBatch, LinkError>);
  /// `agent`'s draft for `git.example.com/octo/alpha` by `Host Plug`: head
  /// `agent/mercury-1a2b3c4d`, base `main`, title `Parser reads an empty file`, body
  /// `Two lines.\nAnd more.`, `offers_draft`, and `closes`.
  pub fn pull_request_draft(agent: AgentId, offers_draft: bool, closes: Option<ClosesIssue>) -> PullRequestDraft;
  ```
  `crates/app/tests/common/steps.rs` gains (its `use` lines gain `gpui_kit::test::TestEventExt as _`, for `pointer_down` and `pointer_up`, `gpui_kit::MouseButton` and `smithagents_app::views::agents::CLOSE_AGENT_LABEL`):
  ```rust
  /// Whether `id` is drawn.
  pub fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
      let id = id.into();
      with_window(cx, window, |window, _| window.try_find(id).is_some())
  }

  /// Right-clicks the agents pane's item `id`, chooses `Close agent`, and lets the question open.
  pub fn ask_to_close(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
      cx.update_window(window.into(), |_, window, cx| window.right_click(id, cx))
          .unwrap_or_else(|e| panic!("the window is gone: {e}"));
      // The context menu is built after the event, deferred.
      cx.run_until_parked();
      cx.update_window(window.into(), |_, window, cx| {
          window.render_frame(cx);
          let item = window.find_by_label(CLOSE_AGENT_LABEL).bounds().center();
          window.pointer_down(item, MouseButton::Left, cx);
          window.pointer_up(item, MouseButton::Left, cx);
      })
      .unwrap_or_else(|e| panic!("the window is gone: {e}"));
      frame(cx, window);
  }
  ```

- [ ] **Step 1: Record the clippy count of `smithagents-app`.**
- [ ] **Step 2: Write the failing tests.**
  - `crates/app/tests/pull_request_vm.rs`:
    ```rust
    /// Intent `id`, made from a Feedback idea.
    fn idea_intent(id: IntentId) -> Intent {
        let mut idea = intent("fix-zoom", IntentState::Sent, Phase::Review);
        idea.id = id;
        idea.origin = Some(FeedbackOrigin {
            folder: "idea-folder".to_owned(),
            branch: "idea/fix-zoom".to_owned(),
            commit: "c".repeat(40),
            idea: Some(IdeaPackage {
                explainer: true, diagrams: false, demo_video: false, pr_url: None, not_done: None,
                implementation_intent_id: None, pr_commit: None, pr_pushed: false,
            }),
        }.into());
        idea
    }

    #[test]
    fn pull_request_offered_follows_the_design_s_rule() {
        let repo = RepoId::new();
        let ready = ready_host(repo, "git.example.com/octo/alpha");
        let worktree = Agent { repo_id: repo, branch: Some("agent/mercury-1a2b3c4d".into()), ..agent("Mercury") };
        assert!(pull_request_offered(&worktree, Some(&ready), None, true));
        assert!(!pull_request_offered(&Agent { branch: None, ..worktree.clone() }, Some(&ready), None, true));
        assert!(!pull_request_offered(&worktree, None, None, true), "hosts not known");
        for host in [RepoHost { listed: false, ..ready.clone() }, RepoHost { pull_requests: false, ..ready.clone() },
                     RepoHost { state: RepoHostState::PluginOff, ..ready.clone() }] {
            assert!(!pull_request_offered(&worktree, Some(&host), None, true), "{host:?}");
        }
        let container = Agent { isolation: Isolation::Container, ..worktree.clone() };
        assert!(!pull_request_offered(&container, Some(&ready), None, true), "not delivered");
        let delivered = Agent { delivery: Some(Delivery { commit: "1a2b3c4d".repeat(5),
            branch: "agent/mercury-1a2b3c4d".into(), remote: "https://git.example.com/octo/alpha".into(),
            at: Utc::now() }), ..container };
        assert!(pull_request_offered(&delivered, Some(&ready), None, true));
        let intent = IntentId::new();
        let of_idea = Agent { intent_id: Some(intent), ..worktree.clone() };
        assert!(!pull_request_offered(&of_idea, Some(&ready), Some(&idea_intent(intent)), true), "an idea's agent");
        assert!(!pull_request_offered(&of_idea, Some(&ready), None, false), "its intent is not loaded yet");
        assert!(pull_request_offered(&of_idea, Some(&ready), None, true), "an intent the store no longer has is none");
        assert!(!pull_request_offered(&Agent { closed_at: Some(Utc::now()), ..worktree }, Some(&ready), None, true));
    }

    #[test]
    fn the_form_offers_a_draft_only_when_the_action_does() {
        let id = AgentId::new();
        let keys = |d: &PullRequestDraft| form_fields(d).into_iter().map(|f| f.key).collect::<Vec<_>>();
        assert_eq!(keys(&pull_request_draft(id, false, None)), ["title", "body", "base"]);
        assert_eq!(keys(&pull_request_draft(id, true, None)), ["title", "body", "base", "draft"]);
        let closes = ClosesIssue { id: "git.example.com/octo/alpha#7".into(), reference: "#7".into(), title: "Parser crashes".into() };
        let fields = form_fields(&pull_request_draft(id, true, Some(closes)));
        assert_eq!(fields.last().map(|f| f.label.as_str()), Some("Close #7 when it merges: Parser crashes"));
        assert_eq!(form_first_line(&pull_request_draft(id, true, None)),
            "From agent/mercury-1a2b3c4d into main on git.example.com/octo/alpha. Nothing is sent until you approve the request Host Plug plans.");
        assert_eq!(open_request(&json!({"title": "T", "body": "B", "base": "main", "draft": true, "closes": true})),
            OpenPullRequest { title: "T".into(), body: "B".into(), base: "main".into(), draft: true, closes: true });
        assert_eq!(open_request(&json!({"title": "T", "base": "main"})),
            OpenPullRequest { title: "T".into(), body: String::new(), base: "main".into(), draft: false, closes: false });
    }
    ```
  - `crates/app/tests/pull_request_form.rs`:
    ```rust
    const TIMEOUT: Duration = Duration::from_secs(5);

    struct Opened { window: WindowHandle<Root>, fake: Rc<FakeHosts> }

    /// An offline shell, connected, with the form open on `draft`.
    fn form_on(cx: &mut TestAppContext, draft: PullRequestDraft) -> Opened {
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Ok(vec![]));
        let mut model = ShellModel::new();
        model.apply(Action::ConnectionChanged(Connection::Connected));
        let (window, shell) = open_shell_options(cx, ShellOptions {
            model, host_commands: Some(fake.clone()), command_timeout: Some(TIMEOUT), ..Default::default()
        }, (1200., 800.));
        let services = shell.read_with(cx, |shell, _| shell.services().clone());
        cx.update_window(window.into(), |_, window, cx| pull_request_form::open(services, draft, window, cx))
            .unwrap_or_else(|e| panic!("the window is gone: {e}"));
        frame(cx, window);
        Opened { window, fake }
    }

    #[gpui_kit::test]
    fn the_form_starts_from_the_draft_and_review_plan_opens_the_sheet(cx: &mut TestAppContext) {
        let id = AgentId::new();
        let closes = ClosesIssue { id: "git.example.com/octo/alpha#7".into(), reference: "#7".into(), title: "Parser crashes".into() };
        let opened = form_on(cx, pull_request_draft(id, true, Some(closes)));
        let w = opened.window;
        assert_eq!(label_of(cx, w, PULL_REQUEST_FIRST_LINE_ID).as_deref(), Some(
            "From agent/mercury-1a2b3c4d into main on git.example.com/octo/alpha. Nothing is sent until you approve the request Host Plug plans."));
        with_window(cx, w, |window, _| {
            assert_eq!(window.find(form_control_id("title")).value(), Some("Parser reads an empty file"));
            assert_eq!(window.find(form_control_id("base")).value(), Some("main"));
            assert_eq!(window.find(form_control_id("draft")).checked(), Some(false));
            assert_eq!(window.find(form_control_id("closes")).checked(), Some(true));
            assert_eq!(window.find(PULL_REQUEST_SUBMIT_ID).label(), Some(REVIEW_PLAN_LABEL));
        });
        type_into(cx, w, form_control_id("title"), "Parser reads an empty file again");
        let run = proposed(1, "git.example.com/octo/alpha");
        opened.fake.answer_open(Ok(ActionBatch { id: batch_id(1), runs: vec![run.clone()] }));
        click(cx, w, PULL_REQUEST_SUBMIT_ID);
        assert_eq!(opened.fake.sent().last(), Some(&HostCall::Open(id, OpenPullRequest {
            title: "Parser reads an empty file again".into(), body: "Two lines.\nAnd more.".into(),
            base: "main".into(), draft: false, closes: true })));
        assert!(!drawn(cx, w, PULL_REQUEST_FORM_ID));
        assert!(drawn(cx, w, RUN_SHEET_ID), "the run's sheet opens");
    }

    #[gpui_kit::test]
    fn enter_presses_nothing(cx: &mut TestAppContext) {
        let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
        click(cx, opened.window, form_control_id("title"));
        with_window(cx, opened.window, |window, cx| window.press("enter", cx));
        frame(cx, opened.window);
        assert!(!opened.fake.sent().iter().any(|c| matches!(c, HostCall::Open(..))));
        assert!(drawn(cx, opened.window, PULL_REQUEST_FORM_ID));
    }

    #[gpui_kit::test]
    fn a_refusal_is_said_in_the_form_which_keeps_every_value(cx: &mut TestAppContext) {
        let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
        let w = opened.window;
        let waiting = "A pull request for git.example.com/octo/alpha is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again.";
        opened.fake.answer_open(Err(FakeHosts::api_error(409, "pull_request_waiting", waiting)));
        type_into(cx, w, form_control_id("title"), "Kept as typed");
        click(cx, w, PULL_REQUEST_SUBMIT_ID);
        assert_eq!(label_of(cx, w, PULL_REQUEST_SAID_ID).as_deref(), Some(waiting));
        with_window(cx, w, |window, _| assert_eq!(window.find(form_control_id("title")).value(), Some("Kept as typed")));
    }

    #[gpui_kit::test]
    fn cancel_sends_nothing(cx: &mut TestAppContext) {
        let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));
        click(cx, opened.window, PULL_REQUEST_CANCEL_ID);
        assert!(!dialog_open(cx, opened.window));
        assert!(!opened.fake.sent().iter().any(|c| matches!(c, HostCall::Open(..))));
    }

    #[gpui_kit::test]
    fn no_answer_says_so_and_keeps_the_button_off(cx: &mut TestAppContext) {
        let opened = form_on(cx, pull_request_draft(AgentId::new(), true, None));   // the start is held
        let w = opened.window;
        click(cx, w, PULL_REQUEST_SUBMIT_ID);
        cx.executor().advance_clock(TIMEOUT + Duration::from_secs(1));
        frame(cx, w);
        assert_eq!(label_of(cx, w, PULL_REQUEST_SAID_ID).as_deref(), Some(START_SILENT_TEXT));
        with_window(cx, w, |window, _| assert_eq!(window.find(PULL_REQUEST_SUBMIT_ID).disabled(), Some(true)));
    }
    ```
  - `crates/app/tests/hosts_log.rs`, a test binary of its own with one test (a `tracing` capture is the process's one global subscriber, as `secrets_log.rs` explains), over `common::steps`. No failure message prints the log.
    ```rust
    const MARK: &str = "hosts-log-mark-4417";

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
        }
    }

    impl io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Agent commands whose close is refused with `MARK` in its sentence; nothing else is asked.
    struct RefusingClose;

    impl AgentCommands for RefusingClose {
        fn create_agent(&self, repo_id: RepoId, _: Option<Isolation>) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
            panic!("an agent was created in {repo_id}")
        }
        fn close_agent(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
            async { Err(FakeHosts::api_error(409, "turn_in_progress", &format!("{MARK} a turn is in progress"))) }
                .boxed_local()
        }
        fn close_agent_discarding(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
            panic!("an agent's work was discarded")
        }
        fn deliver_agent(&self, _: AgentId) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
            panic!("an agent was delivered")
        }
        fn add_repo(&self, path: &Path, _: AddSourceControl) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
            panic!("a repository was added: {}", path.display())
        }
        fn set_source_control(&self, id: RepoId, _: bool) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
            panic!("the source control of {id} was switched")
        }
    }

    #[gpui_kit::test]
    fn the_hosts_paths_log_no_identity_no_address_and_no_sentence(cx: &mut TestAppContext) {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone()).finish();
        tracing::subscriber::set_global_default(subscriber)
            .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
        cx.update(|cx| cx.set_reduce_motion(true));
        let refused = |code: &str| FakeHosts::api_error(409, code,
            &format!("{MARK} git.example.com/octo/alpha /path/to/alpha Parser reads"));
        let fake = Rc::new(FakeHosts::default());
        fake.answer_hosts(Err(refused("store_unavailable")));     // the connect's read
        fake.answer_clone(Err(refused("clone_refused")));        // Settings' clone
        fake.answer_clone(Err(refused("clone_failed")));         // the record's clone
        fake.answer_open(Err(refused("pull_request_waiting")));  // the form's start
        let mercury = agent("Mercury");
        let mut model = ShellModel::new();
        model.apply(Action::Snapshot { agents: vec![mercury.clone()], repos: vec![], latest_seq: 1 });
        model.apply(Action::ConnectionChanged(Connection::Connected));
        let (window, shell) = open_shell_options(cx, ShellOptions {
            model, host_commands: Some(fake.clone()), commands: Some(Rc::new(RefusingClose)),
            workspace_is_remote: true, runtime_name: Some("build box".to_owned()), ..Default::default()
        }, (1200., 2600.));
        let state = shell.read_with(cx, |shell, _| shell.state().clone());
        frame(cx, window);

        choose_by_label(cx, window, ADD_CHOICES_ID, CLONE_CHOICE_LABEL);
        type_into(cx, window, REPO_PATH_INPUT_ID, "/path/to/alpha");
        type_into(cx, window, ADDRESS_INPUT_ID, "https://git.example.com/octo/alpha.git");
        click(cx, window, ADD_REPO_ID);

        let status = host_plugin_status();
        let tools = status.tools.clone();
        state.update(cx, |state, cx| {
            state.dispatch(Action::RepoHostsLoaded(vec![]), cx);
            state.dispatch(Action::PluginsLoaded { plugins: vec![status], tools }, cx);
        });
        let record = SelectedRecord { tool_id: "hostplug:repos".into(), plugin_id: "hostplug".into(),
            resource: "repos".into(), item: item("git.example.com/octo/alpha", "alpha",
                json!({ "repository": "git.example.com/octo/alpha",
                        "clone_url": "https://git.example.com/octo/alpha.git" })) };
        state.update(cx, |state, cx| state.select_record(record, cx));
        frame(cx, window);
        click(cx, window, "record-clone");
        type_into(cx, window, CLONE_FOLDER_ID, "/path/to/alpha");
        click(cx, window, CLONE_CONFIRM_ID);

        let services = shell.read_with(cx, |shell, _| shell.services().clone());
        cx.update_window(window.into(), |_, window, cx| {
            pull_request_form::open(services, pull_request_draft(mercury.id, true, None), window, cx)
        }).unwrap_or_else(|e| panic!("the window is gone: {e}"));
        frame(cx, window);
        click(cx, window, PULL_REQUEST_SUBMIT_ID);
        click(cx, window, PULL_REQUEST_CANCEL_ID);

        ask_to_close(cx, window, agent_row_id(mercury.id));
        click(cx, window, CONFIRM_CLOSE_ID);

        let text = captured.text();
        for said in [MARK, "git.example.com", "/path/to/alpha", "Parser reads"] {
            assert!(!text.contains(said), "the log holds words of the daemon's or of the person's");
        }
    }
    ```
    It is shown failing first on the agents notice: before `notify` changes, its debug line holds the close's sentence, `MARK` included.
- [ ] **Step 3: Run them; they fail:** `nice -n 10 cargo test -p smithagents-app --test pull_request_vm --test pull_request_form --test hosts_log`.
- [ ] **Step 4: Implement.** `pull_request_vm` as its Interfaces say (labels through `shown_text`). `PullRequestForm` is an `InputForm` over `form_fields` and `form_entries`, made in `open`. Its first line is `PULL_REQUEST_FIRST_LINE_ID`, and its buttons are `FORM_CANCEL_LABEL` and `REVIEW_PLAN_LABEL`, Enter pressing neither (`without_enter`).
  - `Review plan…` sends `open_request(values)` in the form's own `CommandSlot` (the command timeout).
  - An answer closes the form, dispatches `ActionRunsUpserted(batch.runs)`, and opens `run_sheet::open(…, SheetRuns::One(run.id), …)` for its one run.
  - A refusal is said in the form through `command_error_text` and `shown_text`.
  - No answer says `START_SILENT_TEXT` (`actions_vm`) and keeps the button off.

  `views::agents::notify` logs `tracing::debug!(kind = ?kind, title = title.unwrap_or(""), "agents notice")`. The log holds the agent's id and codes only.
- [ ] **Step 5: Run the task's checks:** `smithagents-app --lib`; `--test pull_request_vm --test pull_request_form --test hosts_log --test agents_pane --test action_form --test run_sheet --test vocabulary`; `smithagents-server --test no_provider_names`; fmt; clippy.
- [ ] **Step 6: Commit:** `feat(app): the form that opens an agent's pull request, and an agents notice's log line without its text`.

---

## Real runs

The coordinator's, each needing the owner's word before it is made where it writes to a real host or uses the owner's sign-in. None gates a task's build. As `.superpowers/roadmap/a3p2a-rulings-1.md` rules:

| Run | Gates the joint merge? | What | When |
| --- | --- | --- | --- |
| R-H1 | Yes | A pull request on a scratch repository. Its added step: the holder signed out, to see `host_signed_out` on a real runtime | After plan 4b's button |
| R-H3 | Yes | A private scratch repository cloned from its record with GitHub's sign-in, then with GitHub off | After Task 10 |
| R-H2 | No | An issue | Any time |
| R-H5 | No | A remote runtime with its own GitHub sign-in | Any time |
| R-H4 | Only if B4's own real runs exist by then; else recorded as owed | See below | After the joint merge |

**R-H4.**
- **Already done:** the image's half (`recordings/docker/R2-FINDINGS-2026-12-09.md`, last section). Git 2.47.3 answers `ls-remote --get-url` outside a repository, and `remote get-url`/`--push` in a fresh bare repository.
- **Folded in:** Task 5 rewrites B4's container scripts, so B4's own hands-on run of a clone and a Deliver (its R4) is folded into R-H4. It is made **once**, on the scripts as they are after A3's joint merge, and the owner is asked once.
- **What it shows:**
  - a container agent made with GitHub's sign-in and no `[container_git]` on a private scratch repository, its clone and its Deliver succeeding;
  - one Deliver with `[container_git]`;
  - the compare link equal to B4's former GitHub link;
  - `Open pull request…` on it (plan 4b).

Findings go to `.superpowers/roadmap/recordings/github/`, with no token, account or private repository name kept.

## What plan 4b carries

Drafted against `main` once B4 plan 3 is on it and A3's branch has taken it; built on A3's branch after plan 4a; merged with plans 2a to 4a. Before it is drafted, its planner checks every B4 plan 3 name below on that `main`.

- **Task 11b, `Open pull request…` in B4 plan 3's `AgentBar`** (`crates/app/src/views/agent_bar.rs`, `crates/app/tests/agent_bar.rs`). The bar is drawn for the active tab's agent when it has a mark or `pull_request_offered(agent, hosts.host_of(agent.repo_id), intent, intents_loaded)`. The button is one, `OPEN_PULL_REQUEST_ID` (`open-pull-request`), left of Deliver, and serves as both the design's header button and its after-delivery offer (H7's correction, written now in `a3p4-design-corrections.md`). The press reads the draft in a slot of its own (the command timeout) and opens `pull_request_form::open`. A refusal is a notification titled `PULL_REQUEST_FAILED` with the daemon's sentence through `shown_text`. Its tests: a worktree agent offered one gets the bar with the button only; a container agent gets it once delivered; a refused draft is a notification; B4 plan 3's `the_bar_shows_for_a_container_agent_only` keeps passing.
- **W6's Deliver half.** `hosts_log.rs` gains a refused draft through the bar and a Deliver refused with a row's words; neither reaches the log (11a's `notify` line already keeps them out).
- **Task 12, the guides:**
  - **`docs/hosts.md`:**
    1. the rule; what a host plugin declares; which plugin holds a host; the host line;
    2. opening a pull request; cloning; where the sign-in goes and does not;
    3. section 7 holds Decision 11's boundary in its words: the image's whole git configuration (its CA and proxy, its conditional includes, a hook it defines by name) is the person's own, as the image is; git's helper gives the token only to the exact host it is keyed to, and a hook of the image's own runs with the token in its environment, as anything in the person's image may; the built image holds no git configuration;
    4. delivering a container agent; what is not built;
    5. a manual check before release.
  - **`docs/plugins.md`:** `[provides.host]`; the role `clone_url`; GitHub's section; "Not built yet".
  - **`docs/sign-ins.md`:** one sentence, beside B4's one line.
  - **B4 plan 3's guide** (S10): `docs/isolation.md`'s line saying SmithAgents does not open a pull request for a remote on github.com, the line saying the token comes only from `[container_git]`, and its manual check.
  - **B4 plan 3's app texts** (S10):
    - `isolation_vm::DELIVERY_NOTE` becomes `Delivering needs a token for the repository's host: [container_git] in secrets.toml (its host, github.com unless the table names another, is the one host it is given to), else the sign-in of the plugin that serves that host on this runtime. The agent never holds it.`
    - The secrets row's help `CONTAINER_GIT_HELP` names the plugin's sign-in as the other source.
    - Each one's pinning test changes with it.
- The real runs R-H1 and R-H4's app step (above).
