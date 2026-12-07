# Sign-ins in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-07.** Written against `main` at `f8e4628` (A2 plan 2 merged at `dcad5e9`, decisions 185 and 186; `fix/audit-2` merged since), and read again at `8bcb62b`, where `fix/after-audit-2` has merged: it changed no file of `crates/app` and not `crates/server/tests/sign_ins.rs`, so every code fact below holds there; not built. The third and last plan of part A2 (item 3 of the design's "Suggested split into plans"). Revised after its pre-flight: every finding (F1 to F34) applied as the coordinator ruled, then every finding of its second pass (S1 to S15) likewise.
>
> - **Thirteen tasks**, one over the brief's twelve (ruled: Tasks 5 and 7 of the first draft were each split in two, for one builder and one reviewer each). **Old to new numbers** (the pre-flight and the ledger cite the old ones): 1 → 1, 2 → 2, 3 → 3, 4 → 4, 5 → 5 and 6, 6 → 7, 7 → 8 and 9, 8 → 10, 9 → 11, 10 → 12, 11 → 13.
> - **Branch and merge (decision 186).** Built on its own branch from `main`, and merged into `main` alone. `fix/after-audit-2` (a turn helper in `daemon_process.rs`, the guides `docs/plugins.md` and `docs/workspaces.md`) merged into `main` at `8bcb62b`; `feat/vocabulary-overrides` (`PROTOCOL` 14 and migration `0018`; `docs/plugins.md`, and `docs/sign-ins.md`, whose "Going back" now says to copy the database first, as that build adds migration `0018`) merges into `main` too, and this plan's branch takes `main` once after it merges, before Task 13. The plan is written against `main` as it will be then: it names no line of those guides, Task 12 reads `crates/server/tests/sign_ins.rs`' helpers as `main` has them at `8bcb62b` (which did not change that file), and Task 13 starts from the merged guides. `feat/vocabulary-overrides` does not change the 18 phrases of `crates/app/tests/vocabulary.rs` that "The words" below was checked against.
> - **Plan 2's appendix "Carried to plan 3" is built** (Task A `2040cef`, `63ad69b`, `e1c94b5`; Task B `e0d8cd2`, `d19e751`, then the final reviews' rounds). Nothing of it is here. Task 1's first commit corrects plan 2's header, which still says otherwise.
> - **The wire does not change.** No `PROTOCOL` raise, no migration (`0016` stays B2's, `0017` stays unused).
> - **Left to later plans:** A2 plan 4 (agy's and Codex's checks and turn readings, after E1 plans 5 and 7); E1 plan 6 (Agent defaults' hold lines and Try again, E1's own `limit` and `failing` lines in "Queue held:" and "Waiting:", agy's shared-sign-in sentence); B2 (the app's own `app:` rows: this plan builds only their merge).

**Goal:** The app shows each runtime's sign-ins and lets a person act on them: a Sign-ins button and popover on the Workspace card, a Settings section, the Assign, Keep it, Renew and Sign-out flows, Try again, and a held program's lines in the runtime's info and on its queued intents.

**Architecture:** The sign-in overview joins the model as the secrets overview did (`Action::SignInsLoaded` / `SignInsUnknown`, a `SignInsState` slice, a link that reads it at connect and again on `sign_ins_updated`). Commands go through a `SignInCommands` seam on the link, faked in tests. Every text is made by a GPUI-free view model (`sign_ins_vm.rs`); the views draw it. A multi-call assignment runs in the link as one command, in the design's order. One small daemon change (`hold_rules.rs`) gives `other_sign_in` a way out (fix-list 47).

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (headless `#[gpui_kit::test]`); tokio in the link; the client's existing calls. No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-11-29-sign-in-service-design.md`: read "The app", "Signing in", "Signing out", "How it is tested", "Left to the builder" and "Calls made for the owner" before any task. As built: plan 2 (`docs/superpowers/plans/2026-12-06-the-sign-in-assignment.md`, its Decisions and "After the last task"), the guide `docs/sign-ins.md`, and `crates/core/src/sign_ins.rs` (the wire).

## What this plan builds on, as built at `f8e4628`

- **The wire** (`crates/core/src/sign_ins.rs`): `SignInsOverview { interval_mins, sign_ins }`; `SignIn { id, kind, program, plugin_id, name, state, checking, message, checked_at, sign_in, sign_out, agents }`; `SignInState::{worse, counts_as_signed_out}`; `HowToSignIn::{Run { label, run, env, help }, Token { variable }, Secrets { help }}`; `HowToSignOut { label, run, env, by_daemon, help }`; `AgentsSignIn { choice, variables, folder, label, assigned_on, auth_method, account, ends_at, ends_by, last_turn, hold }`; `SignInHold { reason: SignInHoldReason, since }` and `From<SignInHoldReason> for HoldReason`; `INTERVAL_CHOICES`. `Debug` of `AgentsSignIn`, `Account`, `HowToSignIn`, `HowToSignOut` and `SignInAgentsRequest` already hides the label, the folder, the account and `env`'s values.
- **The client** (`crates/client/src/api/sign_ins.rs`): `sign_ins()`, `check_sign_ins(Option<&str>)`, `set_sign_in_interval(Option<u32>)`, `assign_agents(program, choice, label, assigned_on)`, `sign_agents_out(program)`; `programs.rs` `try_again(program) -> Result<ProgramsStatus, ClientError>`; `secrets.rs` `set_agent_variable(name, &PointerInput)`, `remove_agent_variable(name)` (404 `variable_not_found` for a name that is not there).
- **`PUT /v1/sign-ins/agents/{program}` takes all three members**: `label: null` clears a kept label; `assigned_on: null` keeps the stored date when the choice stays, and is today when it changes (decision 183 (a)).
- **The hold** is E1's program hold; a row's `agents.hold` carries every reason. `HoldReason::lifted_by_try_again` is true for `limit`, `refused`, `failing`, `account_on_hold`, `organization`. The daemon's sentences (`program_hold.rs` `hold_sentence`) name "Sign-ins", "Check now", "Assign another in Sign-ins" and "the machine's own sign-in there": this plan builds the screens they name, with those words.
- **Programs this daemon can run:** Claude Code alone (`programs::can_run`). An agy or Codex row reads `unknown` with `This daemon cannot run agy yet.` / `This daemon cannot run Codex yet.`; its assignment is accepted and kept; its sign-out route answers 409 `program_unavailable`. Only Claude Code's own-folder sign-out has `by_daemon: true`.
- **The app** (patterns this plan copies): `link/secrets.rs` (`SecretCommands`, `edited`, `overview_at_connect`, `reread_overview`); `SecretsState` and its routing in `ShellDispatcher::dispatch_all`; `ShellOptions::secret_commands` and `ConnectionState::secret_commands` (`None` with no link and nothing injected); `views/settings/secrets.rs` (the section, `CommandSlot`, `radio_group`, its refresh each time it comes into view while connected); `views/workspaces/remove.rs` and `views/agents/close.rs` (a destructive button, `.danger()`); `views/question.rs` (its rules: Cancel focused on opening, Enter cancels, Enter on the confirm does nothing); `tests/common/secrets.rs` (`FakeSecrets`); `tests/secrets_log.rs` (the log proof); `limits_vm::runtime_info` (the runtime's popover and the card's held mark, decisions 59 and 60); `intent_vm::queued_reason_for`; `workspace_vm` (`card_vm`, `remove_local_text`, `remove_ssh_text`, `remove_text`); `install_vm::install_sign_in_note`.

## Global Constraints

- **Words.** The product is SmithAgents. A **Workspace** groups runtimes and never runs anywhere; a **runtime** is where agents run; a daemon, a sandbox or a container is never a runtime. A sign-in belongs to a runtime's daemon: every sentence here says "this runtime", never "this Workspace's daemon". "Alerts" is a built-in entry of the app, never a tool. The section "The words" below is the one list of the design's sentences as this plan writes them; `crates/app/tests/vocabulary.rs` reads every app sentence and every guide.
- **Texts a person reads are quoted exactly** from this plan (which quotes the design, or says where it departs). No other wording.
- **The wire does not change.** No new field, route, event or error code; `PROTOCOL` stays; no migration. The app does not read `GET /v1/programs`.
- **No test, check or step launches the app, captures the screen, lists windows, asks for screen-recording permission, opens a native dialog or posts a real OS notification.** The app's tests run headless through GPUI's test harness and the view models, as the app's existing tests do. Copy writes to the test platform's clipboard (`cx.read_from_clipboard()`), never the system's.
- **A real run of `claude`, `agy` or `codex` spends the owner's money: no test, check or step runs one**, not even `claude auth status` or a `--version`. The daemon test of Task 12 uses the stand-ins through the daemon's flags (`--claude-bin`, `--agy-bin`, `--codex-bin` and the others its fixture passes). Under cargo `SMITHAGENTS_NO_PROGRAM_LOOKUP=1`, `SMITHAGENTS_NO_MISE_INSTALL=1` and `SMITHAGENTS_NO_ENGINE_LOOKUP=1` are set: never clear them, never drop a flag to "prove" the guard. A stand-in is a guarded script warmed only through `smithagents_test_support::warm`.
- **A sign-in is a pointer, never a credential:** the app sends a choice (the machine's own, a Secrets pointer, the daemon's own folder) and never a token; no form field takes a secret's value. The pointer field is A1's (`Points to`, a variable's name or a provider's reference), with A1's note under it.
- **The app's log holds counts and codes only:** never a label a person typed, an account's email or organization, a folder or a path, a variable's name, a pointer's reference, a daemon's sentence, or a token. Failures are logged through `LinkError::logged`. **No log line prints an `Action`, a `SignIn` or a `SignInsOverview`**: their `Debug` still prints variable names, commands and the daemon's sentences (only the label, the folder, the account and `env`'s values are hidden), and it is not changed.
- **Each runtime's daemon keeps its own sign-ins;** nothing is shared or summed across runtimes. The app shows the shown runtime's, says which runtime, and drops them at a switch of Workspace or of runtime.
- **Nothing is optimistic:** rows change when the overview the link reads after an answer arrives.
- Guides name no decision, plan, task or branch, and describe nothing unbuilt as built.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names. Made-up values look made up: `owner@example.com`, `Example Org`, `Max (personal)`, `dev@build.example`, `/path/to/home/claude-config`.
- Hard rules (`rules.md`): work only in the worktree and on the branch given; never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`; never stop or signal a process you did not start; never install system software or run a global `rustup update`; `unsafe_code` is forbidden.
- **Lints.** `unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity` are counted warnings; `main`'s count is 2936 at `f8e4628` and a branch never raises it. New code: no `.unwrap()`/`.expect()` outside tests (a helper in a `tests/` file returns a `Result` or fails with `unwrap_or_else(|e| panic!("…: {e}"))`), `# Errors` on a public function returning `Result`, no function over about 100 lines, no function with more than 7 arguments (clippy's `too_many_arguments` fails the check). Every other lint fails the check.
- **The checks of a task** (decisions 136 and 165): the builder runs, each with `nice -n 10`, `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` (its `clippy baseline warnings N` line no higher than the `main` it took) and the test files the task names, commits, and ends its turn. **Every task that changes `crates/app` also runs `--test vocabulary`**, which reads every comment and string of the app. **The full check**, `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, in the foreground, is judged by `cargo test exit 0` and the three other exits (clippy, fmt, themegen), never by pass counts; by decision 136 the coordinator runs it on each task's commit.
- **One commit per task** (Task 1 has two: the docs correction first), in the style of `git log`, with a body that says what changed and why, ending with the co-author trailer the builder's session gives.

## Decisions made while planning

1. **The wire does not change; no `PROTOCOL`, no migration.** Every text is built from `SignIn` as it is: the hold from `agents.hold`, the program of a queued intent from `Intent.program` or `AgentDefaults.program`, Try again through E1's existing route. *Cost if wrong:* none on the wire; a text that needs a field would wait for a later plan.
2. **Fix-list 47: a person's check that cannot tell, after a changed assignment, lifts an `other_sign_in` hold** (Task 12, `hold_rules.rs` `after_a_change`). The narrow form, for `other_sign_in` only, whatever made it (a turn or a check: the test pins both origins; a reading made under the old assignment says nothing of the new one): `refused`, `account_on_hold` and `organization` already have Try again; `signed_out` and `gone` have their own lifters. The screen alone cannot offer a way out, because nothing a person can press reaches the hold while `claude auth status` cannot answer. Decision 159 (b) keeps Try again off it (it would run the next turn under the same wrong sign-in); here the person changed the assignment first, then asked. *Cost if wrong:* one turn may run under another sign-in than the one now assigned; that turn's reading holds the program `other_sign_in` again.
3. **The design's "status bar line" goes in the runtime's info, never the status bar** (decisions 59 and 60; `views/status_bar.rs` holds only the app's own). `limits_vm::runtime_info` gives it as `held`, so the runtime's popover shows it in `status-warn` and the card carries the held mark and ", queue held", as for a limits hold. A program's sign-in hold comes before any limits hold, and shows only while an intent of that program is Queued (the design's rule). `runtime_info` now answers while connected when either the limits status or the sign-in overview is known; with the overview known and the limits not, and nothing held, the popover still says `NO_READINGS_TEXT` as today. *Cost if wrong:* the line moves; the texts stay.
4. **The card: the Sign-ins button sits after the runtime's line** (or after the Runtime selector), in the card's frame, because a sign-in is the runtime's daemon's. It is a sibling of `CARD_RUNTIME_ID` (or of the selector), outside both: hovering it opens neither popover, and opening the Sign-ins popover closes the runtime's. The label of the default program's agents row joins the card's runtime line only: `Runtime: This computer · Max (personal)` (the design's call 15, whose "second line" is now the runtime's, under the Workspace dropdown as the selector direction places it). The runtime's info popover keeps its first line plain (the runtime's name only), through one more `CardVm` field (`plain_runtime_line`); a second (`compact_runtime_a11y_label`) names the compact card's runtime marker when the card has two runtimes. The compact card has no button: while any row counts as signed out, the count (`, 2 signed out`) ends the name of the compact marker that carries the runtime and its popover (`compact_a11y_label` with one runtime; a compact-only name for the runtime's marker with two). The expanded card's `runtime_a11y_label` carries no count, since the button says it. An overview with no row reads `Sign-ins`. *Cost if wrong:* layout only; with two runtimes, a compact card whose screen-reader name lacks the count.
5. **Which runtime.** The popover and the section say it on their second line: `Runtime: <shown name>` (`workspace_vm::shown_runtime_line`). `WorkspaceMeta` keeps the shown runtime (`shown_runtime()`), set by `set_workspace`; while it is `None` (a bare shell in tests, or before the root sets it) the line reads `shown_runtime_line(THIS_COMPUTER)`, as `where_of(None)` is `ThisComputer`. A runtime switch, like a Workspace switch, makes a new shell, so nothing of the old runtime is shown. A program held on a runtime that is not the selected one shows nothing until that runtime is selected again, as for a limits hold today; the link reads its overview at connect. *Cost if wrong:* one line of text in two places; a person learns of another runtime's hold only when they select it.
6. **The words** (section "The words" below): every design sentence that said "this Workspace" of a sign-in says "this runtime"; the section's first line no longer holds "Workspace's daemon", a phrase `vocabulary.rs` refuses. *Cost if wrong:* a sentence edited in one constant.
7. **Try again shows only for `refused`, `account_on_hold` and `organization`** (the reasons both the design's "a reason a person may lift" and `lifted_by_try_again` cover, minus E1's own `limit` and `failing`, whose lines and Try again are E1 plan 6's, in Agent defaults). Never for `signed_out`, `other_sign_in`, `gone` or an unrecognised reason (plan 2's "After the last task"). The wire carries no `under`, so a `refused` the program hold set alone (E1's own) reaches the row as `refused` and has Try again there too: E1's sentence on that row still names a Try again in Settings, Agent defaults, which is not built, so the guides say that until it is, Try again for `refused` is in Sign-ins, on the program's row. After an answer whose program hold is probing, the row says E1's sentence `PROGRAM is being tried again with one intent.` until the row's hold or its `last_turn` changes (a probe that fails holds again with the same reason and `since`, so the hold alone can compare equal; the probe's run ends with a turn the service reads). *Cost if wrong:* a `limit` row without Try again until E1 plan 6; the probing line shows a little longer or shorter than the probe.
8. **agy's shared-sign-in sentence stays with E1 plan 6.** Its three forms depend on whether other runtimes of the app are on this computer, which the shell does not know (the Workspace list is the root's), and E1's split gives it to plan 6. This plan shows the FAQ sentence on agy's row and under agy's machine choice, with the machine choice's own sentence. *Cost if wrong:* agy's row says less until E1 plan 6; agy does not run in this build.
9. **Programs this daemon cannot run (agy and Codex today)** show the daemon's sentence on their row, are offered Assign… as the design reads (the daemon keeps it), and their Sign out is a command shown, never run (`by_daemon` is false). Codex is parked: its texts are the design's, unproved by a recording. *Cost if wrong:* an assignment kept for a program that cannot run yet, which does nothing until it can; Codex's texts may change once a recording reads them.
10. **A multi-call change runs in the link as one command** (`SignInCommands::assign`), on the link's runtime, so closing the form or the popover cannot stop it half way. A switch of Workspace or of runtime can: it replaces the shell and drops its link, whose runtime cancels the commands still running, so the change may stop between two calls. The design's order then leaves the program waiting, never on another sign-in, and the row says so when the person comes back (`Assigned, but gone from Secrets`, or one variable fewer, with the held line); Change… and Save finish it. Its order is a pure function (`sign_ins_vm::assign_steps`) of the row as the overview has it and what the form asks: the token or key choice sends `PUT … secrets` first, then the variable; leaving sign-in variables sends `PUT … secrets` first when they are not kept, then each `DELETE`, then the new choice. A `DELETE` answered `variable_not_found` counts as done. On a refusal the form keeps what was typed and says how much was done; Save again computes the steps from the overviews as they are then, so it finishes the change. *Cost if wrong:* a half-done change stays held until Save again or another choice; a person who switches during Save meets a waiting program, which its row explains, only when they come back.
11. **Every `PUT` resends the label and the date the row has** unless the form changes them: `label: null` clears a kept label. Renew sends the date it asks for and the row's label; Keep it the label and date of its small form; Change… opens filled with the row's label (and, for a Claude Code token, its date). *Cost if wrong:* a label lost.
12. **The assignment line names a single variable's kind** ("a token", "an API key", …) when exactly one sign-in variable is named; two or more read `Assigned: sign-in variables in Secrets (NAME, NAME)`. *Cost if wrong:* the line names its variables in a more general way.
13. **The Assign form draws its own `Points to` and field** from `secrets_vm`'s functions (`points_to_choices`, `chosen`, `field_label`, `form_start`, `pointer_problem`, `pointer_of`) and `radio_group`, rather than lifting the form out of `SecretsSection` (which A1 plan 4 built without the shared part the design asked for). The built Secrets section is untouched. With no secrets overview, the one choice is the variable. *Cost if wrong:* two drawings of the same fields; their texts and rules are shared.
14. **`<folder>` before the daemon made it** reads `claude-config in the daemon's home folder` (`codex-home in the daemon's home folder`): the app does not know the daemon's home path until the row's `folder` is sent, with `own_folder` only. *Cost if wrong:* a less exact sentence before the first own-folder assignment.
15. **Leaving sign-in variables says what Save removes:** `Save removes NAME, NAME from Secrets.` under the form (a plan text: the design sends the `DELETE`s without a word, and a command pointer cannot be written back from the app). *Cost if wrong:* one more line under the form.
16. **The Remove question looks for the sign-in folders when it opens**, never while rows are drawn: `workspaces::sign_in_folders` reads only the metadata of `claude-config`, `codex-home`, `agy-home` and `logs/agy` in the Workspace's folder, never anything inside. The SSH sentence joins `remove_ssh_text`, pure. *Cost if wrong:* a folder made between the question opening and the answer is not named.
17. **Secrets' Remove question for a kept sign-in:** `Agents then run under the sign-in the daemon itself has.` is false once the program's choice is `secrets`: removing the variable holds the program `gone`. The question then says `PROGRAM is assigned this sign-in in Sign-ins, so its agents then wait until it is back or another is assigned.` (a plan text). *Cost if wrong:* the question keeps a sentence that is false for a kept sign-in.
18. **Claude Code's other token variables** (`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`) have no design text for Sign in: their Sign in reads `Set where it points in Settings, Secrets.`, as a `secrets` how does. *Cost if wrong:* less help for a sign-in the app cannot make.
19. **Not connected:** the card's button is not drawn; the popover and the section say `Not connected to the daemon` and draw no row; every control is disabled. *Cost if wrong:* the last rows known are not shown while the daemon is away.
20. **`<time>` in a last turn's line is C1's `moment_text`** ("Dec 7 at 9:12 AM" for a time that has passed); the "checked … ago" times and the "ends" dates are the design's own forms. *Cost if wrong:* one format to change in one function.
21. **Sign out is offered wherever `sign_out` is sent**, in the popover and in Settings alike (the design's "(own folder)" in the Settings list reads as the row whose sign-out the daemon runs; a shown command is as useful there). *Cost if wrong:* a button the design did not list in Settings for a machine or plugin row.
22. **The app's own rows (`app:<name>`):** the view model takes them as a slice after the daemon's rows and counts them for the card; this plan passes none (B2 makes the Coder row). A row of kind `app` from a daemon is dropped. *Cost if wrong:* B2 changes one argument.
23. **Texts the design does not give, written here** (each a `pub const` of `sign_ins_vm`, made in Task 3 or Task 4 beside its neighbours and quoted there):
    - `Part of the change was made, not all of it. Save again to finish it.` (`HALF_DONE_TEXT`, Task 4, Decision 10);
    - `The daemon is still working on it: the rows change when it is done.` (`ASSIGN_GOES_ON_TEXT`, Task 4) and `The daemon is still working on it: the row changes when it is done.` (`SIGN_IN_CHECK_GOES_ON_TEXT`, Task 3), after a command outlasts the shell's command timeout, as the Secrets section says of its own;
    - the captions of two of the design's forms: Keep it's small form of Label and Made on (the design's: "PUT … with secrets, the label and the date, from a small form of those two fields") is captioned `Keep it: if it is removed from Secrets, the agents then wait instead of using the machine's own sign-in.` (`KEEP_IT_CAPTION`, Task 4), and Renew…'s form `Renew the token` (`RENEW_CAPTION`, Task 4);
    - Decisions 15, 17 and 18's sentences.

    *Cost if wrong:* each is one constant to reword.
24. **Sign out's question opens under its row**, inside `SignInRows`, as the design says, never as `views/question.rs`'s modal `Question`: it shows the title, the text, `Sign out` (`.danger()`, as `views/workspaces/remove.rs` and `views/agents/close.rs` draw theirs) and `Cancel`. It keeps `question.rs`'s rules by hand: Cancel is focused once, when it opens; Enter cancels; with the focus on Sign out, Enter does nothing (Sign out is drawn through `views::keys::without_enter`, as `question.rs` draws its own); and however the question closes (Cancel, Enter on Cancel, Escape, or Sign out pressed), the focus goes to the row's Sign out button (`sign_out_open_id`), never to nothing. In the card's popover, Escape always does something: while a question is open, the popover's intercept closes that question through `SignInRows` (the focus to its row's `sign_out_open_id`), wherever the focus is inside the popover; with no question open, Escape closes the popover (Task 7). Its ids are per row (`sign_out_confirm_id(place, id)`), and the popover never loses its question to "a click outside". `views/question.rs` is not changed. *Cost if wrong:* one inline confirm kept safe by hand (the other way needs a `danger` flag on `Question`, five literals changed, two `&'static str` ids, and a popover that stays open while its question is up).
25. **Keep it is drawn in Settings only**, beside Assign…, Change… and Renew… (which the design puts there), where the forms live; the popover shows the assignment line and its `Settings…` button. The design gives Keep it beside the assignment line, which the popover shows too. *Cost if wrong:* one more open of Settings to keep a sign-in.
26. **Sign-ins reads its overview again every time it comes into view while connected**, whether it has one or not, exactly as the Secrets section does: a section in view from the start asks nothing (the connect read it); one that comes into view later (expanded again, or Settings shown again) asks once each time; not connected, it asks nothing. *Cost if wrong:* one read of the overview per opening.
27. **A sign-out's first line:** on this computer it is the design's own text, `To sign <label> out, run on this computer:` (`To sign GitHub CLI out, run on this computer:`), not the where line (`In a terminal on this computer, run:`). Over SSH (the design gives "(or the SSH line)") it is `To sign <label> out, ` and then `where_line(place)` with its first letter lowercased, the port included: `To sign GitHub CLI out, in a terminal, run ssh dev@build.example, then:`, and with port 2222 `To sign GitHub CLI out, in a terminal, run ssh -p 2222 dev@build.example, then:`. Claude Code's `machine` sign-out takes the same first line (`To sign Claude Code out, run on this computer:`), then `claude auth logout` and its own last line. *Cost if wrong:* one sentence to reword.

## The words: the design's sentences as this plan writes them

Each was checked against the 18 phrases of `crates/app/tests/vocabulary.rs`.

| The design | This plan |
| --- | --- |
| `This computer · Max (personal)` (the card's second line) | `Runtime: This computer · Max (personal)` |
| `Assigned: this Workspace's own PROGRAM folder` | `Assigned: this runtime's own PROGRAM folder` |
| `Sign in with the account of the subscription this Workspace's agents should use. …` | `Sign in with the account of the subscription this runtime's agents should use. If no browser opens there, copy the address it shows into a browser here, and paste back the code it gives you.` |
| `Sign <Workspace name>'s PROGRAM agents out?` | `Sign this runtime's PROGRAM agents out?` |
| `PROGRAM forgets the login kept in this Workspace's own folder. …` | `PROGRAM forgets the login kept in this runtime's own folder. Its queued intents wait until you sign in again.` |
| `… and every Workspace there without a sign-in of its own. Then Check now.` | `That signs out your own PROGRAM there, and every runtime there without a sign-in of its own. Then Check now.` |
| `… every Workspace that uses its stored sign-in, and Antigravity's own app.` | `To sign agy out, run agy there, then type /logout. That signs out agy for your whole user there, every runtime that uses its stored sign-in, and Antigravity's own app.` |
| `What this Workspace's daemon is signed in to. …` | `What this runtime's daemon is signed in to. SmithAgents keeps no credential: each sign-in is kept by the program it was made with, or found through a pointer in Secrets.` |
| `This Workspace's PROGRAM agents use … Other Workspaces and programs are not changed.` | `This runtime's PROGRAM agents use the account you sign in with here. Other runtimes and programs are not changed.` |
| `This Workspace's own sign-in folder` / `Agents with this Workspace's own sign-in folder …` | `This runtime's own sign-in folder` / `Agents with this runtime's own sign-in folder …` |
| `This Workspace's own Codex folder` / `Agents with this Workspace's own Codex folder …` | `This runtime's own Codex folder` / `Agents with this runtime's own Codex folder …` |
| `Shared with every Workspace on that machine that has no sign-in of its own.` | `Shared with every runtime on that machine that has no sign-in of its own.` |
| `… The only way to give this Workspace an agy sign-in of its own on this computer.` | `… The only way to give this runtime an agy sign-in of its own.` |
| `<home>/claude-config`, `<home>/codex-home` before it is made | `claude-config in the daemon's home folder`, `codex-home in the daemon's home folder` |
| `To sign <label> out, run on this computer:` "(or the SSH line)" | on this computer, as the design says; over SSH, `To sign <label> out, ` and then the SSH where line with its first letter lowercased, its port included (`To sign <label> out, in a terminal, run ssh -p 2222 <destination>, then:`) (Decision 27) |
| "Wherever Queue held shows (C1's status bar; …)" | the runtime's info only (Decision 3) |

## Review Focus

1. **A save that loses the label or the date.** Renew, Keep it, a label-only Change… and Save again after a refusal each send the label and date the row has (or the form changed). Pinned by Task 4's `every_put_resends_the_label_and_the_date`, Task 8's `a_label_only_change_keeps_the_choice_and_sends_the_label` and Task 9's `renew_and_keep_it_keep_the_label`.
2. **A change that stops half way.** The token flow's second call refused, or one of several `DELETE`s: the form says so, keeps what was typed, and Save again sends only what is left; the program is never on another sign-in meanwhile. Pinned by Task 2's `an_assignment_stops_at_the_first_refusal_and_says_how_much_was_done`, Task 4's `the_steps_go_through_a_held_state` and Task 8's `a_half_done_change_says_so_and_save_again_finishes_it`.
3. **A switch shows the old runtime's sign-ins.** After a switch of Workspace or of runtime, nothing of the one left is drawn, also when a command of the old shell answers late. Pinned by Task 1's `a_switch_drops_the_sign_ins_of_the_workspace_it_leaves` and `a_runtime_switch_drops_the_sign_ins_of_the_runtime_it_leaves`, and Task 7's `a_check_answered_after_a_switch_changes_nothing`.
4. **A folder with a space or a quote.** `CLAUDE_CONFIG_DIR=… claude auth login` copied with a wrong quote signs in the machine's own folder. Pinned by Task 4's `a_command_is_quoted_for_a_posix_shell` and Task 6's `copy_puts_the_quoted_line_on_the_clipboard`.
5. **A label, an account, a folder or a reference in the log or a `Debug` print.** Pinned by Task 2's `an_assign_step_prints_no_label_and_no_pointer` and `tests/sign_ins_log.rs` (Tasks 6, 7, 9).

---

### Task 1: Plan 2's header corrected; the sign-ins in the model and the shell's state

**Files:**
- Modify (first commit): `docs/superpowers/plans/2026-12-06-the-sign-in-assignment.md` (the status block's bullets "Branch and merge (decision 161)" and "Carried to plan 3" only)
- Modify (second commit): `crates/app/src/model.rs` (`Action`, `ShellModel`, `apply`, `apply_event`'s comment), `crates/app/src/shell_state/domains.rs` (`SignInsState`, `ShellServices`, `ShellDispatcher::dispatch_all`, `WorkspaceMeta`), `crates/app/src/shell_state/mod.rs` (re-export `SignInsState`), `crates/app/src/shell_state/facade.rs` (where `ShellServices` is made; seeding the slice from the model)
- Test: `crates/app/tests/model.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/several_runtimes.rs`, `crates/app/tests/architecture_remed.rs` (the dispatcher's wake test)

**Interfaces:**
- Produces:
  ```rust
  // crates/app/src/model.rs
  pub enum Action { /* … */ SignInsLoaded(SignInsOverview), SignInsUnknown, /* … */ }
  impl ShellModel { pub fn sign_ins(&self) -> Option<&SignInsOverview>; }

  // crates/app/src/shell_state/domains.rs
  #[derive(Default)]
  pub struct SignInsState { /* sign_ins: Option<SignInsOverview> */ }
  impl SignInsState {
      pub fn new() -> Self;
      pub fn sign_ins(&self) -> Option<&SignInsOverview>;
      pub(crate) fn seed_from_model(&mut self, model: &ShellModel);
      pub(crate) fn apply_action(&mut self, action: Action) -> bool; // true when it changed
  }
  pub struct ShellServices { /* … */ pub sign_ins: Entity<SignInsState>, /* … */ }
  impl WorkspaceMeta { pub fn shown_runtime(&self) -> Option<&Runtime>; } // the runtime `set_workspace` was given
  ```

- [ ] **Step 1: Correct plan 2's header (the first commit).** In `docs/superpowers/plans/2026-12-06-the-sign-in-assignment.md`, replace the two bullets with:

  ```markdown
  > - **Branch and merge (decision 161, as decision 186 replaced it).** Plan 2 was built on its own branch, `feat/sign-in-assignment`, cut from a `main` that already had the small fix `fix/start-admits-again` (E1's M1: `launch_agent` asks `admit(program, Use::Message)` again immediately before `create_agent_with`; the coordinator built it, so no task here touches it), and **merged into `main` alone** (`dcad5e9`, decision 185). Decision 161 (d) and decision 164 had plans 2 and 3 merge together; decision 186 replaced that: plan 3 (the app) is built on its own branch from `main` and merges alone. **Real runs R3, R4 and R6 were made (decision 164; `recordings/claude/R3-FINDINGS.md`, `R4-R6-FINDINGS.md`):** `claude auth logout` with a configuration folder of its own ends only that folder's login, never the machine's. What the runs changed is in Decision 13, Decision 14, Task 5 and the table "Real runs this plan needs".
  > - **Carried to plan 3: built on this branch.** The appendix "Carried to plan 3" (old Tasks 11 and 12) was built here, as Tasks A and B, before the merge: the proofs on real daemons and the guides are on `main`. Plan 3 does not build them again.
  ```

  Keep every other line of the file as it is. Commit:

  ```bash
  git add docs/superpowers/plans/2026-12-06-the-sign-in-assignment.md
  git commit -m "docs: plan 2 merged alone and its appendix built (decision 186)"
  ```

- [ ] **Step 2: Write the failing tests**

  ```rust
  // crates/app/tests/model.rs, written as the_overview_is_replaced_and_dropped_and_counts_as_a_change
  // (`ShellModel::apply` returns `Vec<Effect>`: a change is read from `revision()`)
  #[test]
  fn the_sign_ins_overview_is_replaced_and_dropped_and_counts_as_a_change() {
      let mut m = ShellModel::new();
      assert!(m.sign_ins().is_none());
      let r0 = m.revision();
      m.apply(Action::SignInsLoaded(overview(15)));
      assert_eq!(m.sign_ins(), Some(&overview(15)));
      assert!(m.revision() > r0);
      let r1 = m.revision();
      m.apply(Action::SignInsLoaded(overview(15)));
      assert_eq!(m.revision(), r1, "the same overview changes nothing");
      m.apply(Action::SignInsLoaded(overview(60)));
      assert_eq!(m.sign_ins(), Some(&overview(60)));
      assert!(m.revision() > r1, "another overview is a change");
      let r2 = m.revision();
      m.apply(Action::SignInsUnknown);
      assert!(m.sign_ins().is_none());
      assert!(m.revision() > r2);
      let r3 = m.revision();
      m.apply(Action::SignInsUnknown);
      assert_eq!(m.revision(), r3, "nothing to drop");
      // the event changes nothing in the model: the link reads the overview again
      m.apply(ev(1, EventKind::SignInsUpdated {}));
      assert_eq!(m.revision(), r3);
  }
  // `overview(mins)`: SignInsOverview { interval_mins: Some(mins), sign_ins: vec![] }

  // crates/app/tests/app_root.rs, beside a_switch_drops_the_secrets_of_the_workspace_it_leaves.
  // Review Focus 3.
  #[gpui_kit::test]
  fn a_switch_drops_the_sign_ins_of_the_workspace_it_leaves(cx: &mut TestAppContext) {
      // Local's shell is given SignInsLoaded(a one-row overview); its services' sign_ins().is_some()
      // open_workspace(studio): the new shell's ShellServices.sign_ins reads None, and so does its
      //   model's sign_ins()
  }

  // crates/app/tests/several_runtimes.rs, with its helpers for a Workspace of two runtimes
  #[gpui_kit::test]
  fn a_runtime_switch_drops_the_sign_ins_of_the_runtime_it_leaves(cx: &mut TestAppContext) {
      // the shown runtime's shell is given SignInsLoaded(...); show_runtime(the other): the new
      //   shell's sign_ins() is None; its WorkspaceMeta::shown_runtime() is the other runtime
  }

  // crates/app/tests/model.rs. Review Focus 5.
  #[test]
  fn an_action_with_the_overview_prints_no_label_account_or_folder() {
      // a row of Claude Code, own_folder, label "Max (personal)", folder "/path/to/home/claude-config",
      //   account owner@example.com / Example Org / max
      let printed = format!("{:?}", Action::SignInsLoaded(overview_with_that_row));
      for secret in ["Max (personal)", "owner@example.com", "Example Org", "/path/to/home"] {
          assert!(!printed.contains(secret), "{secret}");
      }
  }
  ```

  And in `crates/app/tests/architecture_remed.rs`, beside `secrets_state_update_wakes_only_secrets_section_not_agents_or_intents` and built as it is: `sign_ins_state_update_wakes_only_sign_ins_not_agents_or_intents` (`SignInsLoaded` and `SignInsUnknown` change `ShellServices::sign_ins` alone and notify only it).

  `an_action_with_the_overview_prints_no_label_account_or_folder` prints an `Action` only to prove its `Debug`; no log line prints one (Global Constraints). The overview's `Debug` still prints variable names, commands and the daemon's sentences, and is not changed.

- [ ] **Step 3: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test model --test app_root --test several_runtimes --test architecture_remed`. Expected: `no variant named SignInsLoaded`.

- [ ] **Step 4: Implement.** `Action::SignInsLoaded`/`SignInsUnknown` beside `SecretsLoaded`/`SecretsUnknown`, applied as they are; the model keeps `sign_ins: Option<SignInsOverview>`. In `apply_event`, the arm `EventKind::ProgramsUpdated {} | EventKind::SignInsUpdated {} => false` stays, its comment now: the link reads the sign-in overview again on `sign_ins_updated`; the app does not read the programs. `SignInsState` is `SecretsState`'s twin; `ShellServices::sign_ins` is made where `secrets` is (`shell_state/facade.rs`); the dispatcher routes the two actions to it (a `sign_ins_changed` flag beside `secrets_changed`); the facade seeds it from its model. The two exhaustive matches on `Action`, in `ShellModel::apply` and `ShellDispatcher::dispatch_all`, gain the two arms in this commit; the matches with a wildcard (the slices' `apply_action`, `tests/link.rs`' `kind_of`, `link.rs`' test helper `short`) need none. `WorkspaceMeta` keeps the `RuntimeId` `set_workspace` is given and answers `shown_runtime()` through `Workspace::find`.

- [ ] **Step 5: Run them and see them pass** — the same command, and `--test vocabulary`.

- [ ] **Step 6: The checks** (Global Constraints), then commit:

  ```bash
  git add crates/app/src/model.rs crates/app/src/shell_state crates/app/tests/model.rs crates/app/tests/app_root.rs crates/app/tests/several_runtimes.rs crates/app/tests/architecture_remed.rs
  git commit -m "feat(app): the sign-ins overview in the model and the shell's state"
  ```

---

### Task 2: The link reads the sign-ins and runs their commands

**Files:**
- Create: `crates/app/src/link/sign_ins.rs`, `crates/app/tests/common/sign_ins.rs`, `crates/app/tests/link_sign_ins.rs`
- Modify: `crates/app/src/link.rs` (`mod sign_ins;` and its `pub use`; `connect_and_forward` reads the overview at connect; `forward`'s rereads), `crates/app/src/shell.rs` (`ShellOptions::sign_in_commands`), `crates/app/src/shell_state/domains.rs` (`ConnectionState::sign_in_commands`, `set_sign_in_commands`), `crates/app/src/shell_state/facade.rs` (the same pair), `crates/app/tests/common/mod.rs`
- Test: `crates/app/tests/link_sign_ins.rs`, the in-module tests of `link/sign_ins.rs` and `link.rs`

**Interfaces:**
- Consumes: Task 1's actions.
- Produces:
  ```rust
  // crates/app/src/link/sign_ins.rs, re-exported from crate::link
  pub type SignInAnswer<T> = LocalBoxFuture<'static, Result<T, LinkError>>;

  /// One call of an assignment, in the order it is sent.
  // `Debug` by hand: a label prints as `Some(..)`/`None`; a variable's name and pointer as `..`.
  #[derive(Clone, PartialEq)]
  pub enum AssignStep {
      Choice { program: AgentProgram, choice: SignInChoice, label: Option<String>, assigned_on: Option<String> },
      SetVariable { name: String, pointer: PointerInput },
      RemoveVariable { name: String },
  }

  #[derive(Debug)]
  pub struct AssignError { pub done: usize, pub error: LinkError } // `done`: the steps that succeeded

  pub trait SignInCommands {
      fn refresh_sign_ins(&self) -> SignInAnswer<SignInsOverview>;
      fn check_sign_ins(&self, id: Option<&str>) -> SignInAnswer<()>;
      fn set_sign_in_interval(&self, interval_mins: Option<u32>) -> SignInAnswer<()>;
      fn sign_agents_out(&self, program: AgentProgram) -> SignInAnswer<()>;
      fn try_again(&self, program: AgentProgram) -> SignInAnswer<ProgramsStatus>;
      fn assign(&self, steps: Vec<AssignStep>) -> LocalBoxFuture<'static, Result<(), AssignError>>;
  }
  impl SignInCommands for DaemonLink;

  // crate::shell
  pub struct ShellOptions { /* … */ pub sign_in_commands: Option<Rc<dyn SignInCommands>>, }
  // ConnectionState and ShellState
  pub fn sign_in_commands(&self) -> Option<&dyn SignInCommands>; // the injected one, else the link
  ```
  `tests/common/sign_ins.rs`, as `tests/common/secrets.rs`:
  ```rust
  #[derive(Debug, Clone, PartialEq)]
  pub enum SignInCall { Refresh, Check(Option<String>), Interval(Option<u32>), SignOut(AgentProgram),
                        TryAgain(AgentProgram), Assign(Vec<AssignStep>) }
  pub enum SignInReply { Overview(SignInsOverview), Done, Programs(ProgramsStatus),
                         Failed(LinkError), AssignFailed(AssignError) }
  pub struct FakeSignIns { pub calls: RefCell<Vec<SignInCall>>, /* replies, pending */ }
  impl FakeSignIns { pub fn queue(&self, reply: SignInReply); pub fn answer(&self, reply: SignInReply); }
  impl SignInCommands for FakeSignIns;
  // fixtures, every value made up:
  pub fn now() -> DateTime<Utc>;                // 2026-12-07T10:00:00Z
  pub fn claude_row(choice: SignInChoice, variables: &[&str]) -> SignIn; // agents:claude_code, signed_in
  pub fn sign_ins_overview() -> SignInsOverview;  // below
  pub fn held(row: SignIn, reason: SignInHoldReason) -> SignIn;
  ```
  `sign_ins_overview()`: interval 15; Claude Code `own_folder`, label `Max (personal)`, folder `/path/to/home/claude-config`, account `owner@example.com` / `Example Org` / `max`, `signed_in`, checked 4 minutes before `now()`, `last_turn` `{ at: now() - 10 min, found: assigned }`, `sign_in` `Run { label: "Claude Code", run: ["claude", "auth", "login"], env: {CLAUDE_CONFIG_DIR: "/path/to/home/claude-config"} }`, `sign_out` `by_daemon: true`; provider `Fake Vault`, `signed_in`; plugin `GitHub`, `signed_out`, message `GitHub CLI is not signed in.`, `sign_in` `Run { label: "GitHub CLI", run: ["gh", "auth", "login"] }`, `sign_out` `Run ["gh", "auth", "logout"]`, `by_daemon: false`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/src/link/sign_ins.rs, #[cfg(test)]: the sequence runs against a recording stand-in of the
  // three calls (a private `StepClient` trait the client implements), never HTTP.
  #[tokio::test]
  async fn an_assignment_sends_its_steps_in_order() {
      // [Choice{claude_code, secrets, Some("Max (personal)"), None}, SetVariable{CLAUDE_CODE_OAUTH_TOKEN, env}]
      // the stand-in saw exactly those two calls, in that order; Ok(())
  }

  // Review Focus 2
  #[tokio::test]
  async fn an_assignment_stops_at_the_first_refusal_and_says_how_much_was_done() {
      // [Choice, RemoveVariable A, RemoveVariable B, Choice]; B refused 409 "some_code"
      // => Err(AssignError { done: 2, error: LinkError::Client(Api { code: "some_code", .. }) });
      //    the last Choice was never sent
  }

  #[tokio::test]
  async fn a_variable_already_gone_counts_as_removed() {
      // RemoveVariable answered 404 "variable_not_found" => the next step is sent; Ok(())
  }

  // Review Focus 5
  #[test]
  fn an_assign_step_prints_no_label_and_no_pointer() {
      let printed = format!("{:?}", vec![
          AssignStep::Choice { program: AgentProgram::ClaudeCode, choice: SignInChoice::Secrets,
                               label: Some("Max (personal)".into()), assigned_on: Some("2026-11-29".into()) },
          AssignStep::SetVariable { name: "CLAUDE_CODE_OAUTH_TOKEN".into(),
                                    pointer: PointerInput::Env { name: "SMITHAGENTS_SECRET_WORK".into() } },
      ]);
      for secret in ["Max (personal)", "SMITHAGENTS_SECRET_WORK", "CLAUDE_CODE_OAUTH_TOKEN"] {
          assert!(!printed.contains(secret), "{secret}");
      }
      assert!(printed.contains("2026-11-29") && printed.contains("Secrets"));
  }

  #[tokio::test]
  async fn the_overview_at_connect_is_unknown_when_the_daemon_cannot_say_it() {
      // overview_at_connect(limit, a read that fails with 404) => Action::SignInsUnknown;
      // one that never answers => SignInsUnknown after `limit`; an answer => SignInsLoaded(it)
      // the captured log holds "daemon answered 404 …" and nothing of the answer's message
  }

  // crates/app/src/link.rs tests, beside `secrets_event`
  #[tokio::test]
  async fn a_sign_ins_event_reads_the_overview_again_once() {
      // forwarded_with_triggers with a counting sign-ins reread: three SignInsUpdated in a row =>
      //   at least one and at most two reads (single flight), each sending SignInsLoaded;
      // while the overview is unknown, a limits tick reads it again; once known, ticks do not
  }

  // crates/app/tests/link_sign_ins.rs, built as tests/link.rs' intent_commands_need_a_connection
  #[tokio::test]
  async fn sign_in_commands_need_a_connection() {
      // the config built as tests/link.rs' config_with_bin builds it (a copy in this file, the stand-in flags
      //   included), with a daemon path that does not exist: home.scratch().join("no-such-daemon")
      // let (link, _rx) = DaemonLink::start(cfg)
      // each SignInCommands method called on the link answers Err(LinkError::NotConnected);
      //   assign answers Err(AssignError { done: 0, error: LinkError::NotConnected })
  }

  // crates/app/tests/link_sign_ins.rs
  #[gpui_kit::test]
  fn a_shell_with_no_link_has_no_sign_in_commands(cx: &mut TestAppContext) {
      // a ShellState with no link and nothing injected: sign_in_commands().is_none(), as secret_commands()
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --lib link:: && nice -n 10 cargo test -p smithagents-app --test link_sign_ins`. Expected: `cannot find trait SignInCommands`.

- [ ] **Step 3: Implement `link/sign_ins.rs`.** As `link/secrets.rs`: each command runs on the link's runtime (`Commander::run`), so it is not lost when the caller drops its future (a switch of Workspace or runtime drops the link itself, and its runtime cancels the commands still running: Decision 10). `refresh_sign_ins` reads and sends `Action::SignInsLoaded`. `check_sign_ins`, `set_sign_in_interval`, `sign_agents_out` and `try_again` are edits: on success the overview is read again within `LIMITS_READ_TIMEOUT` and sent (a helper `edited` of this module, as secrets'); a failure reads nothing. `assign` runs the steps one after another (`Choice` → `Client::assign_agents(program, choice, label.as_deref(), assigned_on.as_deref())`; `SetVariable` → `set_agent_variable`; `RemoveVariable` → `remove_agent_variable`, where `ClientError::Api` with code `variable_not_found` is done), stops at the first failure, then, whatever happened, reads the sign-in overview and, when a variable step was sent, the secrets overview, each within `LIMITS_READ_TIMEOUT`, and sends them. Its log: one `debug` line on a stop, "an assignment stopped after {done} of {len} steps: {error.logged()}". `overview_at_connect` and `reread_overview` as secrets' (`SignInsLoaded` / `SignInsUnknown`; `None` on a failed reread).

- [ ] **Step 4: Wire the link.** `connect_and_forward` reads the sign-in overview in the same `tokio::join!` as the secrets overview, sends it, and passes `forward` the reread and whether it is known. In `forward`, the secrets reread task becomes one helper, `spawn_overview_reread(…) -> JoinHandle<()>` (its dirty flag, its `Notify`, its known flag, the reread closure and a name for its `debug` line), used for both overviews; the event loop marks the sign-ins dirty on `EventKind::SignInsUpdated {}`; the limits task's tick marks each unknown overview dirty. Bundle each overview's reread and its known flag in one argument (one struct for both overviews) so `forward` keeps its nine arguments. That argument changes every `forward(` call in `link.rs`' tests and the helpers `forwarded_with_triggers` and `ticked`: each passes a sign-ins reread that answers `None` (their `short` panics on an action it does not know, so it must never send `SignInsLoaded` there), except `a_sign_ins_event_reads_the_overview_again_once`, which passes its counting one and gives `short` the `SignInsLoaded` arm it reads. `ShellOptions::sign_in_commands` reaches `ConnectionState::set_sign_in_commands` and the facade as `secret_commands` does: `Shell::new` destructures `ShellOptions` without `..`, so it names the new field (`shell.rs`, where `secret_commands` is handed on); the tests' `ShellOptions` literals use `..Default::default()` and need no change.

- [ ] **Step 5: Write `tests/common/sign_ins.rs`** (`FakeSignIns` as `FakeSecrets`: record the call, then take the queued reply or wait for `answer`, which answers the oldest waiting call and panics when none waits; a reply of another call's kind panics naming the call; an answer whose receiver is gone is ignored (`let _ = sender.send(…)`, as `FakeSecrets`'); as a fake it leaves `SignInsLoaded` to the test) and the fixtures, and `pub mod sign_ins;` in `tests/common/mod.rs`.

- [ ] **Step 6: Run the tests and see them pass** — the command of Step 2, and `nice -n 10 cargo test -p smithagents-app --test link --test vocabulary`.

- [ ] **Step 7: The checks**, then commit:

  ```bash
  git add crates/app/src/link.rs crates/app/src/link/sign_ins.rs crates/app/src/shell.rs crates/app/src/shell_state crates/app/tests/common crates/app/tests/link_sign_ins.rs
  git commit -m "feat(app): the link reads the sign-ins and runs their commands"
  ```

---

### Task 3: The view model of the rows, the card and the held lines

**Files:**
- Create: `crates/app/src/sign_ins_vm.rs`, `crates/app/tests/sign_ins_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod sign_ins_vm;`)
- Test: `crates/app/tests/sign_ins_vm.rs`

**Interfaces:**
- Consumes: `secrets_vm::{StateTone, CHECK_NOW_LABEL, CHECKING_LABEL}` (`Check now` and `Checking…`: the row's button and, while checking, its state word, as Secrets draws them; Tasks 5 and 7 draw them from there), `limits_vm::{LocalZone, moment_text}`, `tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS}` (`pub(crate)`, used inside the crate), `view_models::NOT_CONNECTED_TEXT`.
- Produces (every text a `pub const` or a `pub fn` of `sign_ins_vm`):
  ```rust
  pub const SIGN_INS_TITLE: &str = "Sign-ins";
  /// Under a row whose command outlasted the shell's command timeout (Decision 23).
  pub const SIGN_IN_CHECK_GOES_ON_TEXT: &str = "The daemon is still working on it: the row changes when it is done.";
  pub const SIGN_INS_NOT_SAID_TEXT: &str = "The daemon has not said what it is signed in to yet.";
  pub const CHECK_ALL_LABEL: &str = "Check all";
  pub const SETTINGS_LABEL: &str = "Settings…";
  pub const SIGN_IN_LABEL: &str = "Sign in";
  pub const SIGN_OUT_LABEL: &str = "Sign out";
  pub const TRY_AGAIN_LABEL: &str = "Try again";
  pub const ASSIGN_LABEL: &str = "Assign…";
  pub const CHANGE_LABEL: &str = "Change…";
  pub const RENEW_LABEL: &str = "Renew…";
  pub const KEEP_IT_LABEL: &str = "Keep it";
  pub const COPY_LABEL: &str = "Copy";
  pub const AGY_FAQ_TEXT: &str = "Google's Antigravity FAQ says that running agy inside another application is not supported on consumer plans. A Gemini API key (GEMINI_API_KEY in Secrets) keeps within it.";

  pub fn state_word(state: SignInState, checking: bool) -> &'static str;
  pub fn state_tone(state: SignInState, checking: bool) -> StateTone;
  pub fn checked_text(checked_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String;
  pub fn account_line(account: &Account) -> Option<String>;
  pub fn assignment_line(program: AgentProgram, agents: &AgentsSignIn) -> String;
  pub fn last_turn_line(program: AgentProgram, agents: &AgentsSignIn, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String>;
  pub fn ends_line(agents: &AgentsSignIn, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String>;
  /// The program's hold when it is a sign-in's: refused, account_on_hold, organization, signed_out, other_sign_in, gone.
  pub fn sign_in_hold(overview: &SignInsOverview, program: AgentProgram) -> Option<SignInHoldReason>;
  pub fn held_line(program: AgentProgram) -> String;
  pub fn try_again_offered(reason: SignInHoldReason) -> bool;
  pub fn probing_text(program: AgentProgram) -> String;
  pub fn kept_programs(overview: &SignInsOverview) -> Vec<AgentProgram>; // agents rows whose choice is secrets

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum AssignButton { Assign, Change }

  #[derive(Debug, Clone, PartialEq)]
  pub struct SignInRowVm {
      pub id: String,                    // the wire id
      pub program: Option<AgentProgram>,
      pub name: String,                  // "Claude Code · Max (personal)"
      pub word: &'static str,
      pub tone: StateTone,
      pub time: String,
      pub message: Option<String>,
      pub account: Option<String>,
      pub assignment: Option<String>,
      pub keep_it: bool,
      pub ends: Option<String>,
      pub last_turn: Option<String>,
      pub agy_faq: bool,
      pub sign_in: bool,                 // Sign in drawn
      pub sign_out: bool,                // Sign out drawn
      pub try_again: bool,
      pub assign: Option<AssignButton>,  // agents rows only
      pub renew: bool,
  }

  #[derive(Debug, Clone, PartialEq)]
  pub struct SignInsVm { pub held: Vec<String>, pub agents: Vec<SignInRowVm>, pub others: Vec<SignInRowVm> }
  /// The daemon's rows (a daemon's `app` row dropped), then `app_rows`.
  pub fn sign_ins_vm(overview: &SignInsOverview, app_rows: &[SignIn], now: DateTime<Utc>, zone: &dyn LocalZone) -> SignInsVm;

  #[derive(Debug, Clone, PartialEq)]
  pub struct CardButtonVm { pub text: String, pub tone: StateTone, pub a11y_label: String }
  pub fn card_button(overview: Option<&SignInsOverview>, app_rows: &[SignIn], connected: bool) -> Option<CardButtonVm>;
  pub fn signed_out_count(overview: &SignInsOverview, app_rows: &[SignIn]) -> usize;
  /// The label of `program`'s agents row, cleaned (`shown_text`, MAX_SHOWN_LABEL_CHARS); None without one.
  pub fn default_label(overview: Option<&SignInsOverview>, program: AgentProgram) -> Option<String>;
  ```

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/sign_ins_vm.rs`; zone `FixedOffset::east_opt(0)`, `now()` from the fixtures)

  ```rust
  #[test]
  fn each_state_has_its_word_and_tone_and_checking_reads_in_its_place() {
      use SignInState::*;
      let cases = [(SignedIn, "Signed in", StateTone::Ok), (SignedOut, "Signed out", StateTone::Warn),
                   (Refused, "Refused", StateTone::Error), (OtherSignIn, "Another sign-in", StateTone::Error),
                   (Unknown, "Cannot tell", StateTone::Neutral), (Unchecked, "Not checked", StateTone::Neutral)];
      for (state, word, tone) in cases {
          assert_eq!((state_word(state, false), state_tone(state, false)), (word, tone));
          assert_eq!((state_word(state, true), state_tone(state, true)), (CHECKING_LABEL, StateTone::Neutral));
          assert_eq!(CHECKING_LABEL, "Checking…"); // secrets_vm's
      }
  }

  #[test]
  fn the_time_says_how_long_ago_it_was_checked() {
      let ago = |s: i64| checked_text(Some(now() - TimeDelta::seconds(s)), now());
      assert_eq!(ago(12), "checked 12 s ago");
      assert_eq!(ago(4 * 60), "checked 4 min ago");
      assert_eq!(ago(3 * 3600), "checked 3 h ago");
      assert_eq!(ago(86_400), "checked 1 day ago");
      assert_eq!(ago(2 * 86_400), "checked 2 days ago");
      assert_eq!(ago(-5), "checked 0 s ago"); // a clock ahead of ours
      assert_eq!(checked_text(None, now()), "never checked");
  }

  #[test]
  fn the_card_counts_what_is_signed_out() {
      // sign_ins_overview(): GitHub signed_out => text "1 signed out", Warn, a11y "Sign-ins: 1 signed out"
      // GitHub refused and a Claude Code row other_sign_in => "2 signed out", "Sign-ins: 2 signed out"
      // every row signed_in => "Signed in", Neutral, "Sign-ins: all signed in"
      // one unknown, none signed out => "Sign-ins", Neutral, "Sign-ins"
      // no row => "Sign-ins"
      // not connected, or None => None
      // an app row signed_out after sign_ins_overview() => "2 signed out"
  }

  #[test]
  fn an_agents_row_reads_its_name_account_assignment_and_last_turn() {
      let vm = sign_ins_vm(&sign_ins_overview(), &[], now(), &zone());
      let row = &vm.agents[0];
      assert_eq!(row.name, "Claude Code · Max (personal)");
      assert_eq!(row.account.as_deref(), Some("Account: owner@example.com · Example Org · max"));
      assert_eq!(row.assignment.as_deref(), Some("Assigned: this runtime's own Claude Code folder"));
      assert_eq!(row.time, "checked 4 min ago");
      assert_eq!(row.last_turn.as_deref(), Some("The last turn, Dec 7 at 9:50 AM, used the assigned sign-in."));
      assert_eq!((row.sign_in, row.sign_out, row.try_again, row.assign, row.renew),
                 (false, true, false, Some(AssignButton::Change), false));
      assert_eq!(vm.others.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Fake Vault", "GitHub"]);
      assert!(vm.others[1].sign_in); // signed_out with a `sign_in`
      // an account with only an email: "Account: owner@example.com"; with none: no line
  }

  #[test]
  fn every_assignment_has_its_line() {
      let line = |program, choice, vars: &[&str]| assignment_line(program, &agents(choice, vars));
      use AgentProgram::*; use SignInChoice::*;
      assert_eq!(line(ClaudeCode, Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]), "Assigned: a token in Secrets (CLAUDE_CODE_OAUTH_TOKEN)");
      assert_eq!(line(Codex, Secrets, &["CODEX_API_KEY"]), "Assigned: an OpenAI API key in Secrets (CODEX_API_KEY)");
      assert_eq!(line(Agy, Secrets, &["GEMINI_API_KEY"]), "Assigned: a Gemini API key in Secrets (GEMINI_API_KEY)");
      assert_eq!(line(ClaudeCode, Secrets, &["CLAUDE_CONFIG_DIR"]), "Assigned: a configuration folder in Secrets (CLAUDE_CONFIG_DIR)");
      assert_eq!(line(ClaudeCode, Secrets, &["ANTHROPIC_API_KEY"]), "Assigned: an API key in Secrets (ANTHROPIC_API_KEY)");
      assert_eq!(line(ClaudeCode, Secrets, &["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"]),
                 "Assigned: sign-in variables in Secrets (ANTHROPIC_API_KEY, CLAUDE_CODE_OAUTH_TOKEN)");
      assert_eq!(line(ClaudeCode, Secrets, &[]), "Assigned, but gone from Secrets");
      assert_eq!(line(ClaudeCode, Machine, &[]), "Not assigned: the machine's own sign-in");
      assert_eq!(line(ClaudeCode, Machine, &["CLAUDE_CODE_OAUTH_TOKEN"]),
                 "In Secrets (CLAUDE_CODE_OAUTH_TOKEN), not kept: if it is removed there, Claude Code uses the machine's own sign-in.");
      assert_eq!(line(Codex, OwnFolder, &[]), "Assigned: this runtime's own Codex folder");
      // the machine with a variable: keep_it true, assign Some(Assign); the machine with none: keep_it false,
      //   assign Some(Assign); own_folder or secrets: Some(Change)
  }

  #[test]
  fn every_last_turn_has_its_line() {
      // at = now() - 10 min => "Dec 7 at 9:50 AM"
      // Assigned, own_folder: "The last turn, Dec 7 at 9:50 AM, used the assigned sign-in."
      // Assigned, machine with no variable: "The last turn, Dec 7 at 9:50 AM, signed in."
      // Ran, agy: "The last turn, Dec 7 at 9:50 AM, ran, so agy is signed in. It does not say with which account."
      // Other, Refused: None
      // NotSignIn: "The last turn, Dec 7 at 9:50 AM, failed for another reason than the sign-in. Its chat shows Claude Code's message."
      // Nothing, Codex: "The last turn, Dec 7 at 9:50 AM, did not say which sign-in it used or why it failed, so the daemon cannot tell whether it used the assigned one. This version of Codex may not print it."
      // no last_turn: None
  }

  #[test]
  fn a_token_and_a_login_say_when_they_end() {
      // token, assigned_on 2026-11-29, ends_at 2027-11-29, TokenYear, now 2026-12-07:
      //   "Token made on 29 Nov 2026; it ends about 29 Nov 2027."
      // the same, now 2027-11-10: "The token ends about 29 Nov 2027. Renew it before then."
      // the same, now 2027-12-01: "The token was made over a year ago and has likely ended. Renew it."
      // Claude Code, secrets with CLAUDE_CODE_OAUTH_TOKEN, no assigned_on, no ends_by:
      //   "When the token was made is not known. Renew… lets you say."
      // login ending 2026-12-20, now 2026-12-07: "The login ends by 20 Dec 2026, perhaps up to three days earlier."
      // login ending 2026-12-15: "The login ends by 15 Dec 2026, perhaps up to three days earlier. Sign in again before then."
      // agy or Codex: None
      // renew: true only for Claude Code with the choice secrets and CLAUDE_CODE_OAUTH_TOKEN among its variables
  }

  #[test]
  fn a_held_program_says_so_and_try_again_is_offered_only_where_it_lifts() {
      use SignInHoldReason::*;
      for reason in [Refused, AccountOnHold, Organization] { assert!(try_again_offered(reason)); }
      for reason in [SignedOut, OtherSignIn, Gone, Limit, Failing, Unrecognised] { assert!(!try_again_offered(reason)); }
      let overview = overview_of(vec![held(claude_row(SignInChoice::Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]), SignedOut)]);
      let vm = sign_ins_vm(&overview, &[], now(), &zone());
      assert_eq!(vm.held, ["Claude Code's agents wait until its sign-in is fixed."]);
      // a Limit or Failing hold: no held line, no try_again, sign_in_hold(...) == None
      // a Refused hold: held line, try_again true
      // a Refused hold the program hold set alone (E1's own: the row's message is E1's sentence, "… then press
      //   Try again in Settings, Agent defaults."): the same row, held line, try_again true (the wire has no `under`)
      assert_eq!(probing_text(AgentProgram::Codex), "Codex is being tried again with one intent.");
  }

  #[test]
  fn agys_row_carries_the_faq_sentence_and_a_row_of_a_daemon_says_what_it_says() {
      // agy row (message "This daemon cannot run agy yet."): agy_faq true, message as sent, assign Some(Assign)
      // a row whose message holds a line break and 2000 characters: shown on one line, cut (shown_text)
      // a daemon's row of kind App: not in the vm; an app row passed in: last of `others`
  }

  #[test]
  fn the_default_programs_label_is_the_cards() {
      assert_eq!(default_label(Some(&sign_ins_overview()), AgentProgram::ClaudeCode).as_deref(), Some("Max (personal)"));
      assert_eq!(default_label(Some(&sign_ins_overview()), AgentProgram::Codex), None);
      assert_eq!(default_label(None, AgentProgram::ClaudeCode), None);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_vm`. Expected: `unresolved import smithagents_app::sign_ins_vm`.

- [ ] **Step 3: Implement `sign_ins_vm.rs`** with these exact texts:
  - Times: under a minute `checked {n} s ago`; under an hour `checked {n} min ago`; under a day `checked {n} h ago`; then `checked 1 day ago` / `checked {n} days ago`; a time ahead of `now` is 0 s; none `never checked`.
  - Assignment lines: `Assigned: this runtime's own {PROGRAM} folder`; with exactly one variable `Assigned: a token in Secrets (CLAUDE_CODE_OAUTH_TOKEN)`, `Assigned: an OpenAI API key in Secrets (CODEX_API_KEY)`, `Assigned: a Gemini API key in Secrets (GEMINI_API_KEY)`, `Assigned: a configuration folder in Secrets (CLAUDE_CONFIG_DIR)`, `Assigned: an API key in Secrets (ANTHROPIC_API_KEY)`; any other or several `Assigned: sign-in variables in Secrets ({NAMES})`; `secrets` with none `Assigned, but gone from Secrets`; `machine` with none `Not assigned: the machine's own sign-in`; `machine` with some `In Secrets ({NAMES}), not kept: if it is removed there, {PROGRAM} uses the machine's own sign-in.` (`{NAMES}` the row's variables, sorted, joined by `, `).
  - Last turn (`{time}` = `moment_text(at, now, zone)`): `The last turn, {time}, used the assigned sign-in.` (with `machine` and no variable: `The last turn, {time}, signed in.`); `The last turn, {time}, ran, so {PROGRAM} is signed in. It does not say with which account.`; `The last turn, {time}, failed for another reason than the sign-in. Its chat shows Claude Code's message.`; `The last turn, {time}, did not say which sign-in it used or why it failed, so the daemon cannot tell whether it used the assigned one. This version of {PROGRAM} may not print it.`; `other` and `refused` none.
  - Ends (Claude Code only; dates `%-d %b %Y`, a login's in `zone`): more than 30 days left `Token made on {assigned_on}; it ends about {end}.`; 0 to 30 days `The token ends about {end}. Renew it before then.`; past `The token was made over a year ago and has likely ended. Renew it.`; no date `When the token was made is not known. Renew… lets you say.`; a login `The login ends by {end}, perhaps up to three days earlier.` and, within 10 days, ` Sign in again before then.`
  - Account: `Account: ` and the fields present (email, organization, subscription), each cleaned (`shown_text`, `MAX_SHOWN_LABEL_CHARS`), joined by ` · `; none, no line.
  - Name: an agents row with a label `{PROGRAM} · {label}`; else the row's name; both cleaned.
  - Held line `{PROGRAM}'s agents wait until its sign-in is fixed.`; probing `{PROGRAM} is being tried again with one intent.`
  - Card: `1 signed out` / `{n} signed out` (Warn), `Signed in` (Neutral), `Sign-ins` (Neutral); accessible `Sign-ins: {n} signed out`, `Sign-ins: all signed in`, `Sign-ins`.
  - State words: as the first test; while `checking`, `secrets_vm::CHECKING_LABEL`.
  - `SIGN_IN_CHECK_GOES_ON_TEXT` as the Interfaces give it.
  - Buttons: `sign_in` = state is not `signed_in` and `sign_in` is sent; `sign_out` = `sign_out` is sent; `try_again` = the row's hold reason is offered; `assign` = `Assign` for `machine`, else `Change`; `renew` as the test says.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src/lib.rs crates/app/src/sign_ins_vm.rs crates/app/tests/sign_ins_vm.rs
  git commit -m "feat(app): the sign-ins' rows, the card's button and the held lines as text"
  ```

---

### Task 4: The view model of signing in and out, and of the Assign form

**Files:**
- Modify: `crates/app/src/sign_ins_vm.rs`
- Test: `crates/app/tests/sign_ins_vm.rs`

**Interfaces:**
- Consumes: Task 2's `AssignStep`; Task 3's module; `workspaces::{Runtime, Place, SshRuntime}`.
- Produces:
  ```rust
  /// Where the runtime's daemon is, for the where line.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Where { ThisComputer, Ssh { destination: String, port: Option<u16> } }
  pub fn where_of(runtime: Option<&Runtime>) -> Where;          // no runtime: ThisComputer
  pub fn where_line(place: &Where) -> String;
  pub fn shell_quoted(arg: &str) -> String;
  pub fn command_line(run: &[String], env: &BTreeMap<String, String>) -> String;

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct SignInStepsVm {
      pub before: Vec<String>,        // sentences above the where line
      pub where_line: Option<String>,
      pub command: Option<String>,    // with Copy
      pub after: Vec<String>,
      pub open_secrets: bool,         // "Open Settings, Secrets"
  }
  pub fn sign_in_steps(row: &SignIn, place: &Where) -> Option<SignInStepsVm>;

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum SignOutVm {
      /// The daemon runs it, after this question, drawn under the row (Decision 24).
      Confirm { title: String, text: String },
      Steps(SignInStepsVm),
  }
  pub fn sign_out_vm(row: &SignIn, place: &Where) -> Option<SignOutVm>;

  // The Assign form
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum AssignChoice { OwnFolder, Pointer, Machine }
  pub fn assign_choices(program: AgentProgram) -> Vec<(AssignChoice, &'static str)>; // order and names
  pub fn assign_start(row: &SignIn) -> AssignChoice;
  pub fn pointer_variable(program: AgentProgram) -> &'static str;
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct AssignFormVm {
      pub caption: String, pub first_line: String,
      pub choice_help: Vec<String>,   // under the chosen choice
      pub label_help: String,
      pub made_on: bool,              // Claude Code's token only
      pub leaving_note: Option<String>,  // the second folder sentence
      pub removes: Option<String>,    // "Save removes … from Secrets."
      pub agy_faq: bool,
  }
  pub fn assign_form(row: &SignIn, chosen: AssignChoice) -> AssignFormVm;

  #[derive(Debug, Clone, PartialEq)]
  pub struct AssignWanted { pub choice: AssignChoice, pub label: Option<String>,
                            pub made_on: Option<String>, pub pointer: Option<PointerInput> }
  pub fn assign_steps(row: &SignIn, wanted: &AssignWanted) -> Vec<AssignStep>;
  pub fn keep_it_steps(row: &SignIn, label: Option<String>, made_on: Option<String>) -> Vec<AssignStep>;
  pub fn renew_steps(row: &SignIn, made_on: String) -> Vec<AssignStep>;
  /// Under a form that stopped part way.
  pub const HALF_DONE_TEXT: &str = "Part of the change was made, not all of it. Save again to finish it.";
  pub const ASSIGN_GOES_ON_TEXT: &str = "The daemon is still working on it: the rows change when it is done.";
  /// The captions of the design's Keep it and Renew… forms (Decision 23).
  pub const KEEP_IT_CAPTION: &str = "Keep it: if it is removed from Secrets, the agents then wait instead of using the machine's own sign-in.";
  pub const RENEW_CAPTION: &str = "Renew the token";
  pub const LABEL_LABEL: &str = "Label";
  pub const LABEL_PLACEHOLDER: &str = "Max (personal)";
  pub const MADE_ON_LABEL: &str = "Made on";
  pub const HOW_LABEL: &str = "How";
  pub fn today_text(today: NaiveDate) -> String; // "2026-12-07", Made on's placeholder and Renew's start
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // Review Focus 4
  #[test]
  fn a_command_is_quoted_for_a_posix_shell() {
      assert_eq!(shell_quoted("claude"), "claude");
      assert_eq!(shell_quoted("/path/to/home/claude-config"), "/path/to/home/claude-config");
      assert_eq!(shell_quoted("cli_auth_credentials_store=file"), "cli_auth_credentials_store=file");
      assert_eq!(shell_quoted("/path/to/my home/claude-config"), "'/path/to/my home/claude-config'");
      assert_eq!(shell_quoted("/path/to/it's/claude-config"), r"'/path/to/it'\''s/claude-config'");
      assert_eq!(shell_quoted("$HOME"), "'$HOME'");
      assert_eq!(shell_quoted(""), "''");
      let env = BTreeMap::from([("CLAUDE_CONFIG_DIR".to_owned(), "/path/to/my home/claude-config".to_owned())]);
      assert_eq!(command_line(&args(&["claude", "auth", "login"]), &env),
                 "CLAUDE_CONFIG_DIR='/path/to/my home/claude-config' claude auth login");
  }

  #[test]
  fn the_where_line_says_where_to_run_it() {
      assert_eq!(where_line(&Where::ThisComputer), "In a terminal on this computer, run:");
      assert_eq!(where_line(&ssh("dev@build.example", None)), "In a terminal, run ssh dev@build.example, then:");
      assert_eq!(where_line(&ssh("dev@build.example", Some(2222))), "In a terminal, run ssh -p 2222 dev@build.example, then:");
  }

  #[test]
  fn each_how_has_its_steps() {
      // own_folder (sign_ins_overview's Claude Code row, signed_out for the test):
      //   before ["Sign in with the account of the subscription this runtime's agents should use. If no browser opens there, copy the address it shows into a browser here, and paste back the code it gives you."],
      //   where "In a terminal on this computer, run:", command "CLAUDE_CONFIG_DIR=/path/to/home/claude-config claude auth login",
      //   after ["Then Check now."]
      // machine: before [], command "claude auth login", after ["Then Check now."]
      // agy machine (run ["agy"]): before ["Run agy once in that terminal and sign in with Google when it asks, then quit it. agy has no login command."], command "agy"
      // a plugin with help "Sign in at example.com first.": command, after ["Sign in at example.com first.", "Then Check now."]
      // Secrets { help: Some(h) }: before [], no where line, no command, after ["Set where it points in Settings, Secrets.", h], open_secrets
      // Token CLAUDE_CODE_OAUTH_TOKEN: after, in order:
      //   "On a computer with a browser, run claude setup-token and sign in with the account of the subscription these agents should use. It prints a token that lasts a year."
      //   "Keep the token where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself."
      //   "Point CLAUDE_CODE_OAUTH_TOKEN at it: in Settings, Secrets for a variable or a provider, or by hand in secrets.toml under [agent_env] for a command."
      //   "Then Check now."
      //   and open_secrets
      // Token CODEX_API_KEY:
      //   "Create an API key for these agents in your OpenAI account's API settings. It is billed at API prices, not by your ChatGPT plan."
      //   "Keep the key where the daemon can reach it and nobody else can: in your vault or password manager, or in a file only you can read on the daemon's machine. Never in secrets.toml itself."
      //   "Point CODEX_API_KEY at it: in Settings, Secrets for a variable or a provider, or by hand in secrets.toml under [agent_env] for a command."
      //   "Then send a message: codex login status does not check a key, and the first turn says whether it works."
      // Token GEMINI_API_KEY:
      //   "Create a Gemini API key for these agents in Google AI Studio. It is billed by AI Studio, not by your Google AI plan."
      //   the key line, "Point GEMINI_API_KEY at it: …" as above,
      //   "Then send a message: agy's check does not see a key, and the first turn says whether it works."
      // Token ANTHROPIC_API_KEY: after ["Set where it points in Settings, Secrets."], open_secrets
      // a row with no `sign_in`: None
  }

  #[test]
  fn each_sign_out_says_what_it_ends() {
      // sign_ins_overview's Claude Code row (by_daemon): Confirm { title: "Sign this runtime's Claude Code agents out?",
      //   text: "Claude Code forgets the login kept in this runtime's own folder. Its queued intents wait until you sign in again." }
      // GitHub (a plugin's command): Steps { before ["To sign GitHub CLI out, run on this computer:"], command "gh auth logout",
      //   after ["That signs out every program of yours that uses GitHub CLI there, not only SmithAgents. Then Check now."] }
      //   over SSH: before ["To sign GitHub CLI out, in a terminal, run ssh dev@build.example, then:"] (Decision 27)
      //   over SSH with port 2222: before ["To sign GitHub CLI out, in a terminal, run ssh -p 2222 dev@build.example, then:"]
      // Claude Code machine (label "Claude Code", run ["claude","auth","logout"], no env, by_daemon false):
      //   before ["To sign Claude Code out, run on this computer:"] (over SSH: "To sign Claude Code out, in a terminal,
      //   run ssh dev@build.example, then:"), command "claude auth logout",
      //   after ["That signs out your own Claude Code there, and every runtime there without a sign-in of its own. Then Check now."]
      // Codex own folder, shown (env CODEX_HOME, by_daemon false): command "CODEX_HOME=/path/to/home/codex-home codex logout",
      //   after ["Then Check now."] (the daemon sends no `-c cli_auth_credentials_store=file` on it: shown as sent;
      //   A2 plan 4 reads it with Codex's recording)
      // agy (run None): Steps { before [], command None, after ["To sign agy out, run agy there, then type /logout. That signs out agy for your whole user there, every runtime that uses its stored sign-in, and Antigravity's own app."] }
      // no `sign_out`: None
  }

  #[test]
  fn the_assign_form_says_what_each_choice_does() {
      use AssignChoice::*;
      assert_eq!(assign_choices(AgentProgram::ClaudeCode), [(OwnFolder, "This runtime's own sign-in folder"),
          (Pointer, "A token from claude setup-token"), (Machine, "The machine's own sign-in")]);
      assert_eq!(assign_choices(AgentProgram::Codex), [(OwnFolder, "This runtime's own Codex folder"),
          (Pointer, "An OpenAI API key (CODEX_API_KEY)"), (Machine, "The machine's own sign-in")]);
      assert_eq!(assign_choices(AgentProgram::Agy), [(Pointer, "A Gemini API key (GEMINI_API_KEY)"),
          (Machine, "The machine's own sign-in")]);
      // Claude Code, machine row, chosen OwnFolder:
      //   caption "Assign a Claude Code sign-in"; first_line "This runtime's Claude Code agents use the account you sign in with here. Other runtimes and programs are not changed."
      //   choice_help ["You sign in once with claude auth login. Claude Code keeps the login in claude-config in the daemon's home folder and renews it.",
      //     "Agents with this runtime's own sign-in folder do not use your own Claude Code settings, plugins, skills, memory or connected (MCP) servers: those stay in ~/.claude and ~/.claude.json, and these agents start from an empty folder. What a repository keeps in its own .claude folder and .mcp.json still applies.",
      //     "Each agent's next message starts a new Claude Code session: what the agents remember of earlier turns stays with the folder they used before. Their chats are kept."]
      //   (an own_folder row: "… keeps the login in /path/to/home/claude-config and renews it.")
      //   label_help "A name for the subscription, shown on the card. Claude Code may also name the account once it is checked; when it does not, the label is all there is."
      // chosen Pointer: choice_help ["It lasts a year, and is found through a pointer: a variable of the daemon or a provider.", COMMAND_BY_HAND_NOTE]; made_on true
      // chosen Machine: choice_help ["Shared with every runtime on that machine that has no sign-in of its own."]
      // an own_folder row, chosen Pointer or Machine: leaving_note Some("Each agent's next message starts a new Claude Code session: …")
      // Codex OwnFolder: ["You sign in once with codex login. Codex keeps the login in codex-home in the daemon's home folder.",
      //   "Agents with this runtime's own Codex folder do not use your own Codex settings, MCP servers or skills: those stay in ~/.codex, and these agents start from an empty folder.",
      //   "Each agent's next message starts a new Codex session: what the agents remember of earlier turns stays with the folder they used before. Their chats are kept."]
      // Codex Pointer: ["Billed at API prices, not by your ChatGPT plan, and found through a pointer: a variable of the daemon or a provider.", COMMAND_BY_HAND_NOTE]
      // agy Pointer: ["Billed by Google AI Studio, not by your Google AI plan, found through a pointer. The only way to give this runtime an agy sign-in of its own.", COMMAND_BY_HAND_NOTE]
      // agy Machine: ["Shared with every runtime on that machine that has no sign-in of its own."], agy_faq true
      // Codex and agy label_help "A name for the account, shown on the card. Codex does not name it, so the label is all there is."
      // a machine row with CLAUDE_CODE_OAUTH_TOKEN, chosen OwnFolder or Machine: removes Some("Save removes CLAUDE_CODE_OAUTH_TOKEN from Secrets.")
      // start: machine => OwnFolder for Claude Code and Codex, Pointer for agy; own_folder => OwnFolder; secrets => Pointer
  }

  #[test]
  fn the_steps_go_through_a_held_state() { // Review Focus 2
      use AssignStep::*;
      let token = || PointerInput::Env { name: "SMITHAGENTS_SECRET_WORK".into() };
      // machine (no variable) -> Pointer: [Choice{secrets, label, made_on}, SetVariable{CLAUDE_CODE_OAUTH_TOKEN, token()}]
      // machine with CLAUDE_CODE_OAUTH_TOKEN (not kept) -> OwnFolder:
      //   [Choice{secrets, label, None}, RemoveVariable{CLAUDE_CODE_OAUTH_TOKEN}, Choice{own_folder, label, None}]
      // secrets with A and B (kept) -> Machine: [RemoveVariable{A}, RemoveVariable{B}, Choice{machine, label, None}]
      // own_folder -> Machine: [Choice{machine, label, None}]
      // secrets (gone, no variable) -> Pointer: [Choice{secrets, …}, SetVariable{…}] (Save again after a half-done token flow)
      // own_folder -> own_folder, label changed only: [Choice{own_folder, Some("New"), None}]
      // Pointer with no pointer typed: [] (Save stays off)
  }

  #[test]
  fn every_put_resends_the_label_and_the_date() { // Review Focus 1
      // row: secrets with CLAUDE_CODE_OAUTH_TOKEN, label "Max (personal)", assigned_on 2026-11-29
      // renew_steps(row, "2026-12-07") == [Choice{claude_code, secrets, Some("Max (personal)"), Some("2026-12-07")}]
      // keep_it_steps(machine row with the token, Some("Work"), Some("2026-12-01")) == [Choice{secrets, Some("Work"), Some("2026-12-01")}]
      // assign_steps(row, wanted Pointer, label Some("Max (personal)"), made_on Some("2026-11-29"), pointer) starts
      //   Choice{secrets, Some("Max (personal)"), Some("2026-11-29")}
      // a wanted label of "" or blank is None (it clears, as the person asked)
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_vm`.

- [ ] **Step 3: Implement.** `shell_quoted`: an argument of only ASCII letters, digits and `_./:@%+=,-` is as it is; any other (empty included) is wrapped in `'`, each `'` inside written `'\''`. `command_line`: each `env` entry as `NAME=quoted-value`, in name order, then the run's arguments quoted, joined by one space. `where_of` reads the runtime's `Place` (`Place::Ssh(ssh)`: `ssh.destination.as_str()`, `ssh.port`). `sign_in_steps` and `sign_out_vm` give the texts of the tests; a shown sign-out's first line is `To sign {label} out, run on this computer:` on this computer, and over SSH `To sign {label} out, ` followed by `where_line(place)` with its first letter lowercased, the port included (Decision 27); a `machine` program sign-out's tail applies when `env` is empty and `by_daemon` is false, a shown own-folder sign-out's is `Then Check now.` alone. `KEEP_IT_CAPTION` and `RENEW_CAPTION` are made here, beside `HALF_DONE_TEXT` and `ASSIGN_GOES_ON_TEXT`, for Task 9's forms. `assign_steps`: the program's sign-in variables are the row's `agents.variables`; "kept" is the choice `secrets`; the steps are those of the test, `made_on` sent only with the `Pointer` choice of Claude Code; a label is trimmed and `None` when empty. `keep_it_steps` sends the choice `secrets`.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src/sign_ins_vm.rs crates/app/tests/sign_ins_vm.rs
  git commit -m "feat(app): how to sign in and out, and the Assign form's texts and steps"
  ```

---

### Task 5: Settings → Sign-ins: the section, its rows, Check now, Check all and Check every

**Files:**
- Create: `crates/app/src/views/sign_ins.rs` (the rows, shared with Task 7's popover; Task 6 adds their actions), `crates/app/src/views/settings/sign_ins.rs` (the section), `crates/app/tests/sign_ins_pane.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod sign_ins;`), `crates/app/src/view_models.rs` (`SettingsSection::SignIns` and its exhaustive matches), `crates/app/src/views/settings/mod.rs` (the section in the pane, its exhaustive match on `SettingsSection`, its ids re-exported, its header focus), `crates/app/src/app_state.rs` only if a test there lists the sections
- Test: `crates/app/tests/sign_ins_pane.rs`, `crates/app/tests/view_models.rs`, `crates/app/tests/settings_pane.rs`, `crates/app/tests/secrets_pane.rs` (its assertion of `SettingsSection::ALL`, in `the_section_sits_between_agent_defaults_and_source_repositories_and_shows_each_row`, becomes the six sections; its `y` checks still hold; its Tab tests stay inside the Secrets section and its scroll test uses the section's index, so nothing else there moves), `crates/app/tests/agent_defaults.rs`, `crates/app/tests/secrets_log.rs`, `crates/app/tests/rail.rs` (run in Step 4; changed only if one's window is now too short)

**Interfaces:**
- Consumes: Tasks 1 to 4; `secrets_vm::{CHECK_NOW_LABEL, CHECKING_LABEL, secret_error_text}`; `workspace_vm::{shown_runtime_line, runtime_shown_name, THIS_COMPUTER}`.
- Produces:
  ```rust
  // view_models.rs
  pub enum SettingsSection { Appearance, AgentDefaults, SignIns, Secrets, Repositories, Limits }
  // ALL: [_; 6] in that order; title "Sign-ins"; spelled "sign_ins"; index 2 (Secrets 3, Repositories 4, Limits 5)

  // views/sign_ins.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SignInPlace { Popover, Settings }
  pub struct SignInRows { /* an entity: per row, the command in flight and its error line */ }
  impl SignInRows { pub fn new(place: SignInPlace, services: ShellServices, cx: &mut Context<Self>) -> Self; }
  pub fn sign_in_row_id(place: SignInPlace, id: &str) -> ElementId;  // "sign-in-{place}-{id}", likewise:
  pub fn sign_in_state_id(..), sign_in_time_id(..), sign_in_message_id(..), sign_in_account_id(..),
         sign_in_assignment_id(..), sign_in_ends_id(..), sign_in_last_turn_id(..), sign_in_faq_id(..),
         sign_in_check_id(..), sign_in_row_error_id(..) -> ElementId; // (place, id)
  pub fn held_line_id(place: SignInPlace, program: AgentProgram) -> ElementId;
  // The marks carry the tone of the state and of the held line for tests, as Secrets' marks do:
  pub fn sign_in_mark_id(place: SignInPlace, id: &str) -> ElementId;  // "sign-in-{place}-{id}/state-mark": the 6 px mark before a row's state
  pub fn held_mark_id(place: SignInPlace, program: AgentProgram) -> ElementId;  // "sign-in-{place}-held-{adapter}/mark": the mark before a held line

  // views/settings/sign_ins.rs, re-exported from views::settings
  pub const SIGN_INS_RUNTIME_ID, SIGN_INS_INTRO_ID, SIGN_INS_UNKNOWN_ID, SIGN_INS_CHECK_EVERY_ID, SIGN_INS_INTERVAL_ID,
            SIGN_INS_INTERVAL_NOTE_ID, SIGN_INS_CHECK_ALL_ID, SIGN_INS_CHECK_ERROR_ID,
            AGENTS_GROUP_ID, OTHERS_GROUP_ID, NO_PLUGIN_SIGN_INS_ID: &str;
  pub struct SignInsSection { /* an entity: the section; its SignInRows (Settings) */ }
  impl SignInsSection {
      /// Takes its entities from `services`, as `SignInRows::new` does.
      pub fn new(services: &ShellServices, window: &mut Window, cx: &mut Context<Self>) -> Self;
  }
  pub fn interval_item_id(mins: Option<u32>) -> ElementId;
  pub const SIGN_INS_INTRO: &str = "What this runtime's daemon is signed in to. SmithAgents keeps no credential: each sign-in is kept by the program it was made with, or found through a pointer in Secrets.";
  pub const CHECK_EVERY_LABEL: &str = "Check every";
  pub const INTERVAL_NOTE: &str = "Checks spend nothing: the daemon never runs an agent's turn to check.";
  pub const AGENTS_CAPTION: &str = "Agents";
  pub const OTHERS_CAPTION: &str = "Plugins and providers";
  pub const NO_PLUGIN_SIGN_INS_TEXT: &str = "No plugin needs a sign-in.";
  pub fn interval_label(mins: Option<u32>) -> String; // 5 minutes, 15 minutes, 30 minutes, 1 hour, 4 hours, 24 hours, Only when asked
  ```

- [ ] **Step 1: Write the failing tests** (`sign_ins_pane.rs`: `open_shell_options` with a connected model holding `sign_ins_overview()`, a `FakeSignIns` as `sign_in_commands`, a command timeout of 200 ms, `clock: Some(fixed_clock("2026-12-07T10:00:00Z"))` (`common::intents::fixed_clock`: the fixtures' `now()`, in UTC, so "checked 4 min ago", the last turn's `Dec 7 at 9:50 AM` and Made on's `2026-12-07` read as written), Settings shown)

  ```rust
  #[gpui_kit::test]
  fn the_section_sits_before_secrets_and_shows_each_row(cx: &mut TestAppContext) {
      // SettingsSection::ALL == [Appearance, AgentDefaults, SignIns, Secrets, Repositories, Limits]
      // in order: SIGN_INS_RUNTIME_ID "Runtime: This computer" (a bare shell: shown_runtime() is None, so
      //   shown_runtime_line(THIS_COMPUTER)), SIGN_INS_INTRO_ID (SIGN_INS_INTRO),
      //   the caption "Check every" and its menu's button SIGN_INS_INTERVAL_ID "15 minutes", SIGN_INS_INTERVAL_NOTE_ID (INTERVAL_NOTE),
      //   SIGN_INS_CHECK_ALL_ID "Check all",
      //   AGENTS_GROUP_ID "Agents" with Claude Code's row, OTHERS_GROUP_ID "Plugins and providers" with Fake Vault then GitHub
      // Claude Code's row: name "Claude Code · Max (personal)", state "Signed in" with its mark in status-ok
      //   (painted_at, token_background), time "checked 4 min ago", account, assignment, last turn,
      //   and the button Check now (CHECK_NOW_LABEL) (Sign in, Sign out and Try again are Task 6's; the forms' buttons
      //   Task 8's and Task 9's)
      // GitHub: "Signed out" in status-warn, its message, Check now
      // a held program (Claude Code held SignedOut): held_line_id(Settings, ClaudeCode)
      //   "Claude Code's agents wait until its sign-in is fixed." in status-warn, above the groups
      // only agents rows: NO_PLUGIN_SIGN_INS_ID "No plugin needs a sign-in."
      // the section's persisted spelling is "sign_ins": collapsing it writes it to app-state's collapsed list
  }

  #[gpui_kit::test]
  fn check_now_and_check_all_ask_the_daemon_and_nothing_is_optimistic(cx: &mut TestAppContext) {
      // click sign_in_check_id(Settings, "plugin:github"): calls == [Check(Some("plugin:github"))]; the button reads
      //   CHECKING_LABEL ("Checking…") and is disabled until the answer; the row's state word is unchanged until the test
      //   dispatches SignInsLoaded with the row `checking: true` => "Checking…" as the state word
      // click SIGN_INS_CHECK_ALL_ID: Check(None)
      // a refusal (Failed(api_error(409, "some_code", "The daemon cannot check that now."))): the sentence under the row
      //   (sign_in_row_error_id) and under Check all (SIGN_INS_CHECK_ERROR_ID) respectively
      // a check not answered within the command timeout: SIGN_IN_CHECK_GOES_ON_TEXT under its row; the button is enabled again
  }

  #[gpui_kit::test]
  fn check_every_sets_the_interval(cx: &mut TestAppContext) {
      // open SIGN_INS_INTERVAL_ID's menu: 7 items, interval_item_id(Some(5)) … interval_item_id(None) reading
      //   "5 minutes", "15 minutes", "30 minutes", "1 hour", "4 hours", "24 hours", "Only when asked", 15 checked
      // choose "Only when asked": calls == [Interval(None)]; the button still reads 15 minutes until the overview changes
  }

  #[gpui_kit::test]
  fn without_an_overview_or_a_connection_the_section_says_so(cx: &mut TestAppContext) {
      // connected, no overview: SIGN_INS_UNKNOWN_ID "The daemon has not said what it is signed in to yet.";
      //   no group; Check all enabled
      // not connected: "Not connected to the daemon", no group, Check all and Check every disabled
  }

  #[gpui_kit::test]
  fn the_section_asks_for_the_overview_when_it_comes_into_view(cx: &mut TestAppContext) {
      // written as secrets_pane.rs' test of that name (Decision 26), with Sign-ins' calls:
      // in view from the start (Settings shown, the section expanded): no call, nor after a SignInsLoaded
      // collapsed (no call) and expanded again: one Refresh
      // Settings hidden (no call) and shown again: a second
      // the same with no overview: it asks as well
      // not connected: no call through every toggle, nor at ConnectionChanged(Connected) while in view
  }
  ```

  In `view_models.rs`' `settings_sections_round_trip_their_persisted_names`: `SignIns` spelled `sign_ins`, titled `Sign-ins`, and `ALL` as above. In `secrets_pane.rs`, the assertion of `SettingsSection::ALL` lists the six sections.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_pane --test view_models --test settings_pane --test secrets_pane`.

- [ ] **Step 3: Implement.** `SignInRows` draws `sign_ins_vm` (connected) for its place: the held lines, then (Settings) the two groups, or (popover, Task 7) one list; each row its name, state word with a 6 px mark in its tone's token (never the colour alone), time, message, account, assignment, ends, last turn, agy's FAQ sentence, its error line, and Check now (`secrets_vm::CHECK_NOW_LABEL`, `CHECKING_LABEL` while it runs). One command at a time per row, each through a `CommandSlot` with the shell's command timeout; a command that outlasts it shows `SIGN_IN_CHECK_GOES_ON_TEXT` (Task 3) under its row, and the button is enabled again. Refusals read `secrets_vm::secret_error_text`. The section (`SignInsSection::new(services, window, cx)`, made in `SettingsPane::new`; it takes its entities from `services`, as `SignInRows::new` does, never in the eight-argument form of `SecretsSection::new`, which Task 11 removes) draws the runtime's line (`shown_runtime_line(&runtime_shown_name(r))` of `WorkspaceMeta::shown_runtime()`, and `shown_runtime_line(THIS_COMPUTER)` while that is `None`), the intro, the caption `Check every` and its menu (`INTERVAL_CHOICES` then `None`; its button reads the chosen `interval_label`), the note, Check all, then `SignInRows` (Settings). It observes `ShellServices::sign_ins` and `connection`, and reads the overview again each time it comes into view while connected, as `views/settings/secrets.rs` does (Decision 26). The pane focuses its header for `ChromeEvent::FocusSettings(SettingsSection::SignIns)` as it does Secrets'. The two exhaustive matches on `SettingsSection` (in `view_models.rs` and `views/settings/mod.rs`) gain `SignIns`. Log lines: a command's failure as `"a sign-in command failed: {kind} {error.logged()}"` with `kind` one of `check`, `check all`, `interval`.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, with `--test vocabulary --test agent_defaults --test secrets_log --test rail`. The new section sits above Secrets, Source repositories and Limits and takes room even with no overview (its runtime line, the intro, Check every, the note, Check all, and the unknown or not-connected line), and Settings scrolls: a test that clicks into a later section at a fixed window height (`agent_defaults.rs` at 1200×2000, "tall enough for every section"; `settings_pane.rs` at 1200×1600; `secrets_log.rs` at 1200×2600) may now find its control below the window's edge. A test whose window is now too short grows its height, and this task lists that file and adds it.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src crates/app/tests/sign_ins_pane.rs crates/app/tests/view_models.rs crates/app/tests/settings_pane.rs crates/app/tests/secrets_pane.rs
  git commit -m "feat(app): Settings, Sign-ins: the rows, Check now, Check all and Check every"
  ```

  Add with them any of `agent_defaults.rs`, `secrets_log.rs` and `rail.rs` whose window Step 4 made taller.

---

### Task 6: Sign in with Copy, Sign out and Try again on each row

**Files:**
- Create: `crates/app/tests/sign_ins_log.rs`
- Modify: `crates/app/src/views/sign_ins.rs` (the row's Sign in panel, its Sign-out question or steps, Try again and its probing line)
- Test: `crates/app/tests/sign_ins_pane.rs`, `crates/app/tests/sign_ins_log.rs`

**Interfaces:**
- Consumes: Task 3's `try_again_offered`, `probing_text`; Task 4's `where_of`, `sign_in_steps`, `sign_out_vm`, `SignOutVm`; `secrets_vm::OPEN_SECRETS_LABEL`; `ChromeState::request_settings_focus`.
- Produces, in `views/sign_ins.rs` (each `(place: SignInPlace, id: &str) -> ElementId`):
  ```rust
  pub fn sign_in_open_id(..), sign_in_steps_id(..), sign_in_copy_id(..), sign_in_open_secrets_id(..),
         sign_out_open_id(..), sign_out_question_id(..), sign_out_steps_id(..), sign_out_confirm_id(..),
         sign_out_cancel_id(..), try_again_id(..), sign_in_probing_id(..) -> ElementId;
  impl SignInRows {
      /// Whether one of its rows has Sign out's question open (the popover's Escape reads it, Task 7).
      pub fn question_open(&self) -> bool;
      /// Closes the open question as its Cancel does and focuses its row's `sign_out_open_id` (the popover's Escape).
      pub fn close_question(&mut self, window: &mut Window, cx: &mut Context<Self>);
  }
  ```

- [ ] **Step 1: Write the failing tests** (in `sign_ins_pane.rs`, set up as Task 5's)

  ```rust
  #[gpui_kit::test]
  fn sign_in_opens_its_steps_under_the_row(cx: &mut TestAppContext) {
      // click sign_in_open_id(Settings, "plugin:github"): sign_in_steps_id reads "In a terminal on this computer, run:",
      //   the command "gh auth login" in the monospace face, Copy, then "Then Check now."; a second click closes it
      // a runtime on another machine (meta's shown runtime Ssh dev@build.example, port 2222):
      //   "In a terminal, run ssh -p 2222 dev@build.example, then:"
      // a Secrets how: "Set where it points in Settings, Secrets." and OPEN_SECRETS_LABEL, which focuses Settings, Secrets
  }

  // Review Focus 4
  #[gpui_kit::test]
  fn copy_puts_the_quoted_line_on_the_clipboard(cx: &mut TestAppContext) {
      // Claude Code own_folder, folder "/path/to/my home/claude-config", signed_out
      // Sign in, then sign_in_copy_id: cx.read_from_clipboard() text ==
      //   "CLAUDE_CONFIG_DIR='/path/to/my home/claude-config' claude auth login"
  }

  #[gpui_kit::test]
  fn sign_out_asks_under_its_row_when_the_daemon_runs_it_and_shows_the_command_otherwise(cx: &mut TestAppContext) {
      // Claude Code (by_daemon): sign_out_open_id opens sign_out_question_id under the row (no window-wide dialog):
      //   title "Sign this runtime's Claude Code agents out?", its text, "Sign out" (sign_out_confirm_id, painted in
      //   token_background(.., "status-error"), the `danger` button's) and "Cancel" (sign_out_cancel_id)
      // Cancel has the focus once it opens; Enter there cancels (the question closes, nothing sent); Escape cancels
      // after the question closes by Cancel (a click), by Enter on Cancel or by Escape: sign_out_open_id has the focus
      // with the focus moved to Sign out, Enter does nothing (no call, the question stays)
      // a click on Sign out: calls == [SignOut(ClaudeCode)]; the question closes; a refusal shows its sentence under the row
      // GitHub: sign_out_steps_id holds "To sign GitHub CLI out, run on this computer:", "gh auth logout", Copy, the tail; no call
  }

  #[gpui_kit::test]
  fn try_again_is_offered_for_a_refusal_and_says_when_the_program_is_tried(cx: &mut TestAppContext) {
      // Claude Code held Refused: held_line_id(Settings, ClaudeCode) "Claude Code's agents wait until its sign-in is fixed."
      //   (status-warn) above the groups; try_again_id drawn
      // the same for a Refused the program hold set alone (the row's message E1's sentence, "… then press Try again in
      //   Settings, Agent defaults."): try_again_id drawn on the row
      // click: calls == [TryAgain(ClaudeCode)]; answered Programs(a status whose Claude Code hold is probing):
      //   sign_in_probing_id "Claude Code is being tried again with one intent."
      // a SignInsLoaded with the same hold (reason and since) and the same last_turn: the line stays
      // a SignInsLoaded with the same hold and a new last_turn (a probe that failed): the line goes
      // a SignInsLoaded without the hold: the line goes
      // held SignedOut, OtherSignIn or Gone: no try_again_id; held Limit: no held line, no try_again_id
  }

  // crates/app/tests/sign_ins_log.rs: one test (one global subscriber), on a bare shell set up as Task 5's; Tasks 7
  // and 9 add to it (Task 7 opens a root as a second window inside it). Review Focus 5.
  #[gpui_kit::test]
  fn the_sign_ins_log_holds_no_label_account_folder_or_sentence(cx: &mut TestAppContext) {
      // the global subscriber at TRACE into a buffer (as secrets_log.rs)
      // sign_ins_overview() with the folder "/path/to/home/5ecret-folder/claude-config" and the label "Max 5ecret";
      // Check now refused with "The 5ecret sentence"; Check all not answered (timeout); Check every changed;
      // Sign in opened and Copy pressed; Sign out asked, cancelled, then confirmed and refused; Try again answered
      // the buffer holds none of "5ecret", "owner@example.com", "Example Org", "/path/to/home"
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_pane --test sign_ins_log`.

- [ ] **Step 3: Implement.** Each row gains Sign in (while the vm's `sign_in`), Sign out (while `sign_out`) and Try again (while `try_again`); one panel open per row (Sign in's steps, or Sign out's question or steps), a second click on its button closing it. Sign in's panel draws `sign_in_steps(row, &where_of(meta.shown_runtime()))`: the lines before, the where line, the command in the monospace face with Copy (`ClipboardItem::new_string(command)`), the lines after, and `OPEN_SECRETS_LABEL` when asked (`ChromeState::request_settings_focus(SettingsSection::Secrets)`). Sign out: `SignOutVm::Steps` draws as Sign in's panel; `SignOutVm::Confirm` draws Decision 24's question under the row: title, text, `Sign out` (`.danger()`) and `Cancel`, Cancel focused once when it opens, Enter on Cancel cancels, Enter on Sign out does nothing (Sign out drawn through `views::keys::without_enter`, as `question.rs` draws its own), Escape cancels; however the question closes (Cancel, Enter on Cancel, Escape, or Sign out pressed), the focus goes to the row's `sign_out_open_id` button; `question_open` is true while a row's question is up; Sign out sends `sign_agents_out(program)` through the row's `CommandSlot`. Try again sends `try_again(program)`; on an answer whose program's `hold.probing` is true, the row keeps that program, its hold and its `last_turn` as they were, and draws `probing_text` until a later overview changes the row's hold or its `last_turn` (Decision 7). `views/question.rs` is not changed. Log lines as Task 5's, with `kind` `sign out` and `try again` too.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src/views/sign_ins.rs crates/app/tests/sign_ins_pane.rs crates/app/tests/sign_ins_log.rs
  git commit -m "feat(app): sign in, sign out and try again from a sign-in's row"
  ```

---

### Task 7: The card's Sign-ins button, the label on the runtime's line, and the popover

**Files:**
- Create: `crates/app/src/views/workspaces/sign_ins_popover.rs`, `crates/app/tests/sign_ins_card.rs`
- Modify: `crates/app/src/views/workspaces/card.rs` (the button after the runtime's line; the card holds `sign_ins` weakly and observes it; the runtime's info popover's first line from the plain field; the compact runtime marker's name; its module doc), `crates/app/src/views/workspaces/mod.rs` (`mod sign_ins_popover;`, ids re-exported), `crates/app/src/workspace_vm.rs` (`CardVm::plain_runtime_line`, `CardVm::compact_runtime_a11y_label`, `card_with_sign_ins`, and the docs of `CardVm`, `runtime_line`, `tooltip`, `runtime_a11y_label` and `compact_a11y_label`), `crates/app/tests/common/root.rs` (`offline_shells_with_sign_ins`)
- Test: `crates/app/tests/sign_ins_card.rs`, `crates/app/tests/workspace_vm.rs`, `crates/app/tests/sign_ins_log.rs`, `crates/app/tests/app_root.rs` (the switch test and its helper `open_two_with_sign_ins`, beside `open_two_with_tools`, which is private to that file)

**Interfaces:**
- Consumes: Task 3's `card_button`, `default_label`, `signed_out_count`; Tasks 5 and 6's `SignInRows` (`SignInPlace::Popover`).
- Produces:
  ```rust
  // workspace_vm.rs
  pub struct CardVm {
      /* … */
      /// The runtime's line without the sign-in label: the runtime's info popover's first line (Decision 4).
      pub plain_runtime_line: String,
      /// The name of the compact card's runtime marker when the card has two runtimes or more.
      pub compact_runtime_a11y_label: String,
  }
  /// `card` with the label of the default program's agents row after its runtime's line (" · {label}"),
  /// and, while n > 0, ", {n} signed out" at the end of the compact markers' names that carry the runtime.
  pub fn card_with_sign_ins(card: CardVm, label: Option<&str>, signed_out: usize) -> CardVm;
  // card.rs / sign_ins_popover.rs
  pub const CARD_SIGN_INS_ID: &str = "workspace-card-sign-ins";
  pub const SIGN_INS_POPOVER_ID: &str = "sign-ins-popover";
  pub const SIGN_INS_POPOVER_RUNTIME_ID: &str = "sign-ins-popover-runtime";
  pub const SIGN_INS_POPOVER_UNKNOWN_ID: &str = "sign-ins-popover-unknown";
  pub const SIGN_INS_POPOVER_CHECK_ALL_ID: &str = "sign-ins-popover-check-all";
  pub const SIGN_INS_POPOVER_SETTINGS_ID: &str = "sign-ins-popover-settings";
  pub const SIGN_INS_POPOVER_ERROR_ID: &str = "sign-ins-popover-error";
  // tests/common/root.rs: offline_shells_with_tools' twin, each shell's sign-in commands a FakeSignIns of its own,
  // its clock fixed at the fixtures' now(), 2026-12-07T10:00:00Z
  pub type BuiltSignIns = Rc<RefCell<Vec<Rc<FakeSignIns>>>>;
  pub fn offline_shells_with_sign_ins(
      app_home: &Path,
      agents: impl Fn(&Path) -> Vec<Agent> + 'static,
  ) -> (ShellFactory, Rc<RefCell<Vec<PathBuf>>>, BuiltSignIns);
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_card_carries_the_default_programs_label_and_the_count() {
      let card = card_with_sign_ins(card_vm(/* "Main", this computer, connected */), Some("Max (personal)"), 2);
      assert_eq!(card.runtime_line, "Runtime: This computer · Max (personal)");
      assert_eq!(card.plain_runtime_line, "Runtime: This computer");
      assert_eq!(card.tooltip, "Main\nRuntime: This computer · Max (personal)"); // no count: the expanded card's button says it
      assert_eq!(card.runtime_a11y_label, "Runtime: This computer · Max (personal), connected");
      assert_eq!(card.compact_a11y_label, "Workspace Main, Runtime: This computer · Max (personal), connected, 2 signed out");
      assert_eq!(card.compact_runtime_a11y_label, "Runtime: This computer · Max (personal), connected, 2 signed out");
      // held: "…, connected, queue held, 2 signed out"; no label and 0: the card as card_vm made it
      //   (plain_runtime_line == runtime_line, compact_runtime_a11y_label == runtime_a11y_label)
  }

  // crates/app/tests/sign_ins_card.rs: a root opened through common::root::open_root over
  //   offline_shells_with_sign_ins (with recording_engine and no_remote, as app_root.rs' open_two_with_tools does),
  //   with no list written, so the one Workspace is the built-in "Main" on this computer; the shown shell, reached
  //   through common::page::shell_state, given ConnectionChanged(Connection::Connected) and
  //   SignInsLoaded(sign_ins_overview()), as the switch test below gives Local's. The two-runtime cases open through common::page::open_with, with a list whose
  //   Workspace has more_runtimes (it writes the list, then opens the root over the recording engine).
  #[gpui_kit::test]
  fn the_button_reads_the_count_and_opens_the_popover(cx: &mut TestAppContext) {
      // CARD_SIGN_INS_ID reads "1 signed out" in status-warn, named "Sign-ins: 1 signed out", drawn after
      //   CARD_RUNTIME_ID (a sibling, outside it), whose line reads "Runtime: This computer · Max (personal)"
      // hovering CARD_SIGN_INS_ID shows no RUNTIME_INFO_ID; hovering the runtime's line shows RUNTIME_INFO_ID, whose first
      //   line reads "Runtime: This computer" (no label)
      // click: SIGN_INS_POPOVER_ID titled "Sign-ins", SIGN_INS_POPOVER_RUNTIME_ID "Runtime: This computer", the rows
      //   (sign_in_row_id(Popover, …)) of Claude Code, Fake Vault, GitHub in that order, then Check all and Settings…;
      //   a runtime popover open before is closed
      // Escape closes it and the focus returns to the button
      // Sign out on Claude Code's row in the popover: the question opens under the row and the popover stays open;
      //   a click on the question's Cancel leaves the popover open
      // with that question open again, Escape closes the question only (the popover stays open, the focus on the row's
      //   sign_out_open_id); a second Escape closes the popover and the focus returns to the button (Decision 24)
      // focus on Check all (SIGN_INS_POPOVER_CHECK_ALL_ID), a question open: Escape closes the question (the focus on
      //   its row's sign_out_open_id, the popover open)
      // Settings…: the popover closes; Settings shows, Sign-ins expanded and its header focused
      // not connected: no CARD_SIGN_INS_ID; no overview yet: none either
      // two runtimes (the selector): the button after the selector, outside it
      // the compact pane, one runtime: no button; the marker that carries the runtime is named
      //   "Workspace Main, Runtime: This computer · Max (personal), connected, 1 signed out"
      // the compact pane, two runtimes: no button; the runtime's marker is named
      //   "Runtime: This computer · Max (personal), connected, 1 signed out"; the Workspace's marker has no count
  }

  #[gpui_kit::test]
  fn the_popover_without_an_overview_says_so(cx: &mut TestAppContext) {
      // opened, then SignInsUnknown dispatched: SIGN_INS_POPOVER_UNKNOWN_ID "The daemon has not said what it is signed in to yet."
      // then ConnectionChanged(Reconnecting): "Not connected to the daemon"
  }

  // crates/app/tests/app_root.rs, beside a_switch_drops_the_secrets_of_the_workspace_it_leaves. Review Focus 3.
  #[gpui_kit::test]
  fn a_check_answered_after_a_switch_changes_nothing(cx: &mut TestAppContext) {
      // open_two_with_sign_ins (open_two_with_tools' twin in that file: the list local then Studio, local open, the root's
      //   shells built with offline_shells_with_sign_ins); Local's shell is given
      //   Action::ConnectionChanged(Connection::Connected), as
      //   a_list_that_cannot_be_set_aside_is_said_once_connected_and_kept does (the card's button needs a connection,
      //   Decision 19), and SignInsLoaded(sign_ins_overview()); its popover: Check now on GitHub,
      //   not answered (the one call waiting); open_workspace(studio); Studio's new shell is given Connected too
      // the old shell's FakeSignIns answers that Check with Done (its receiver dropped with the old shell; the fake
      //   ignores that, as FakeSecrets does); then: the new shell's card shows no CARD_SIGN_INS_ID (connected, so only
      //   an overview could draw it), its sign_ins() is None, and the new shell's FakeSignIns saw no call
      // (a fake sends no action, so this proves the new shell starts empty and the old one's answer reaches nothing of
      //   it; an assignment a switch stops part way is Decision 10's)
  }
  ```

  `sign_ins_log.rs` gains, inside its one test, a root opened as a second window as `sign_ins_card.rs` opens it (Task 6's bare shell stays): the popover opened, Check now in it, Settings… pressed; the same absences.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_card --test workspace_vm --test sign_ins_log --test app_root`.

- [ ] **Step 3: Implement.** `card_vm` keeps its seven arguments and fills the two new fields as `runtime_line` and `runtime_a11y_label` (it is the one `CardVm` literal at `f8e4628`; the tests build theirs through it). `card_with_sign_ins` sets `runtime_line` to the old line and ` · {label}`, and in `tooltip` (`{name}\n{line}`), `runtime_a11y_label` (`{line}, …`), `compact_a11y_label` (`Workspace {name}, {line}, …`) and `compact_runtime_a11y_label` puts the new line where the old one was, keeping what follows it; `plain_runtime_line` stays the old line; then, while n > 0, it appends `, {n} signed out` to `compact_a11y_label` and `compact_runtime_a11y_label` only. In `card.rs`, `info_lines` takes the runtime's info popover's first line from `plain_runtime_line`; the compact layout names its one marker `compact_a11y_label` (as today) and, with two runtimes, `Marker::runtime` takes `compact_runtime_a11y_label`. The card computes `card_button(sign_ins, &[], connected)`, `default_label(sign_ins, default program)` (the default program is `IntentsState`'s `AgentDefaults::program`, Claude Code while unknown) and `signed_out_count`, and draws the button (a small ghost button; its text in its tone's token) as a sibling placed after `CARD_RUNTIME_ID` (or after the selector), outside both, so hovering it opens neither the runtime's popover nor the selector, and its mouse-down is its own. The popover is opened by a click, Enter or Space on the button, and drawn as the runtime's popover is (`gpui_kit::base::Popup` with an `OcclusionGuard` on `OverlayLayer::Popover`), anchored under the button; opening it closes the runtime's popover; it takes the keyboard's focus while open and gives it back when it closes (Escape, a click outside it, Settings…); a click on its rows' own question is inside it. Its Escape goes through `cx.intercept_keystrokes`, as the runtime's popover's does in `card.rs`, which runs before any element's handler: while `SignInRows::question_open()`, the intercept closes that question through `SignInRows::close_question` (the focus to its row's `sign_out_open_id`, Decision 24), wherever the focus is inside the popover, and the Escape goes no further; with no question open, Escape closes the popover. Escape always does something. It never shows over the card's menu, the start page or the feedback annotator. It holds the title, the runtime's line (`shown_runtime_line`, `THIS_COMPUTER` while `shown_runtime()` is `None`), `SignInRows` (`SignInPlace::Popover`), Check all and Settings… (`ChromeState::request_settings_focus(SettingsSection::SignIns)`). In `workspace_vm.rs`, `CardVm`'s doc says the runtime's popover starts with `plain_runtime_line`; the docs of `runtime_line`, `tooltip`, `runtime_a11y_label` and `compact_a11y_label` say each may carry ` · {label}`, and those of `compact_a11y_label` and `compact_runtime_a11y_label` that they may end in `, {n} signed out`. The module doc of `card.rs` gains a paragraph on the button, the popover and the plain first line of the runtime's info. `offline_shells_with_sign_ins` is `offline_shells_with_tools` with `sign_in_commands` in place of `tool_commands`, and its clock reads the fixtures' time, `DateTime::parse_from_rfc3339("2026-12-07T10:00:00Z").unwrap_or_else(|e| panic!("a fixed time: {e}"))` (never `.expect`, which the gate counts); `offline_shells_with_tools` is not touched.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2 (`app_root` also holds the card's existing tests), with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src crates/app/tests/common/root.rs crates/app/tests/sign_ins_card.rs crates/app/tests/workspace_vm.rs crates/app/tests/sign_ins_log.rs crates/app/tests/app_root.rs
  git commit -m "feat(app): the card's Sign-ins button and popover, and the label on the runtime's line"
  ```

---

### Task 8: Assign… and Change…

**Files:**
- Modify: `crates/app/src/views/settings/sign_ins.rs` (the Assign form, under its row), `crates/app/src/views/sign_ins.rs` (the row's Assign…/Change… button in `SignInPlace::Settings`)
- Test: `crates/app/tests/sign_ins_pane.rs`

**Interfaces:**
- Consumes: Task 4's `assign_choices`, `assign_start`, `assign_form`, `assign_steps`, `pointer_variable`, `today_text`, `HALF_DONE_TEXT`, `ASSIGN_GOES_ON_TEXT` and the form's texts; `secrets_vm::{points_to_choices, chosen, field_label, form_start, pointer_problem, pointer_of, secrets_vm, POINTS_TO_LABEL, FIELD_NOTE, COMMAND_BY_HAND_NOTE, REMOTE_VARIABLE_NOTE, SAVE_LABEL, CANCEL_LABEL, secret_error_text}`; `workspace_vm::SAVING_LABEL`; `radio_group`; Task 2's `SignInCommands::assign`.
- Produces: `assign_open_id(id)` in `views/sign_ins.rs` (`(SignInPlace::Settings, id)` like the others); in `views/settings/sign_ins.rs`: `ASSIGN_FORM_ID`, `ASSIGN_HOW_ID`, `ASSIGN_CHOICE_HELP_ID`, `ASSIGN_POINTS_TO_ID`, `ASSIGN_FIELD_INPUT_ID`, `ASSIGN_LABEL_INPUT_ID`, `ASSIGN_MADE_ON_INPUT_ID`, `ASSIGN_LEAVING_ID`, `ASSIGN_REMOVES_ID`, `ASSIGN_SAVE_ID`, `ASSIGN_CANCEL_ID`, `ASSIGN_ERROR_ID`, `ASSIGN_HALF_DONE_ID`, and five the build added: `ASSIGN_FAQ_ID` (agy's FAQ sentence), `ASSIGN_FIELD_NOTE_ID` (the field's note), `ASSIGN_REMOTE_NOTE_ID` (the remote variable note), `ASSIGN_LABEL_HELP_ID` (the label's help) and `ASSIGN_FIELD_PROBLEM_ID` (what is wrong with the pointer typed); and the seam between the rows and the section's forms:
  ```rust
  // views/sign_ins.rs
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum SignInRowEvent {
      /// Assign… or Change… pressed on the row of this wire id (Settings only). Task 9 adds `KeepIt` and `Renew`.
      Assign(String),
  }
  impl EventEmitter<SignInRowEvent> for SignInRows {}
  impl SignInRows {
      /// Draws the section's open form under the row of that wire id; `None` draws nothing under any row.
      pub fn set_under_row(&mut self, under: Option<(String, AnyView)>, cx: &mut Context<Self>);
  }
  ```

- [ ] **Step 1: Write the failing tests** (`sign_ins_pane.rs`, set up as Task 5's, its clock included; a `FakeSecrets` too, holding `design_overview()` of `tests/common/secrets.rs`, for the providers; the sign-ins fixture is `sign_ins_overview()`)

  ```rust
  #[gpui_kit::test]
  fn assign_sends_the_token_flow_in_order_and_closes_on_success(cx: &mut TestAppContext) {
      // Claude Code machine row: click assign_open_id: ASSIGN_FORM_ID captioned "Assign a Claude Code sign-in",
      //   its first line; ASSIGN_HOW_ID "How" with the three choices, the own folder chosen and its three sentences
      // choose "A token from claude setup-token": its sentence, POINTS_TO "A variable of the daemon" and "Fake Vault",
      //   the field, FIELD_NOTE, COMMAND_BY_HAND_NOTE; Made on with placeholder "2026-12-07"; Save disabled while the field is empty
      // type "SMITHAGENTS_SECRET_WORK", the label "Max (personal)", Made on "2026-11-29"; Save:
      //   calls == [Assign([Choice{claude_code, secrets, Some("Max (personal)"), Some("2026-11-29")},
      //                     SetVariable{CLAUDE_CODE_OAUTH_TOKEN, Env{SMITHAGENTS_SECRET_WORK}}])]
      //   while it runs Save reads "Saving…" and every control of the form is disabled; answered Done: the form closes;
      //   the row is unchanged until the test dispatches SignInsLoaded
      // a remote runtime with the variable chosen: REMOTE_VARIABLE_NOTE under the note
      // not answered within the command timeout: ASSIGN_GOES_ON_TEXT under the form, which stays
  }

  #[gpui_kit::test]
  fn a_refusal_is_kept_under_the_form_with_what_was_typed(cx: &mut TestAppContext) {
      // AssignFailed(AssignError{done: 0, error: api_error(400, "invalid_label", "A label is 1 to 60 characters.")}):
      //   ASSIGN_ERROR_ID reads that sentence; the label and field keep their text; no ASSIGN_HALF_DONE_ID
  }

  // Review Focus 2
  #[gpui_kit::test]
  fn a_half_done_change_says_so_and_save_again_finishes_it(cx: &mut TestAppContext) {
      // the token flow refused at its second step: AssignFailed(AssignError{done: 1, error: …}):
      //   ASSIGN_ERROR_ID the sentence, ASSIGN_HALF_DONE_ID HALF_DONE_TEXT
      // the test dispatches the overview the daemon now has (choice secrets, no variable: gone, held Gone);
      //   Save again: calls' last == Assign([Choice{secrets, …}, SetVariable{…}])
      // leaving two kept variables for the machine, refused after the first DELETE (done 1); the overview then
      //   has one variable; Save again sends [RemoveVariable{the other}, Choice{machine, …}]
  }

  // Review Focus 1
  #[gpui_kit::test]
  fn a_label_only_change_keeps_the_choice_and_sends_the_label(cx: &mut TestAppContext) {
      // Change… on the own_folder row opens filled: the own folder chosen, the label "Max (personal)"; changing only the
      //   label to "Team" sends Assign([Choice{own_folder, Some("Team"), None}])
      // Change… on a secrets row with CLAUDE_CODE_OAUTH_TOKEN, assigned_on 2026-11-29: the token chosen, the field filled
      //   from that variable's row in Secrets (its `prefill`), Made on "2026-11-29"; Save sends that date back
  }

  #[gpui_kit::test]
  fn leaving_variables_says_what_save_removes(cx: &mut TestAppContext) {
      // a machine row with CLAUDE_CODE_OAUTH_TOKEN; Assign…, the own folder: ASSIGN_REMOVES_ID
      //   "Save removes CLAUDE_CODE_OAUTH_TOKEN from Secrets."
      // an own_folder row, Change…, the machine: ASSIGN_LEAVING_ID "Each agent's next message starts a new Claude Code session: …"
  }

  #[gpui_kit::test]
  fn agy_and_codex_are_assigned_as_the_design_says(cx: &mut TestAppContext) {
      // an agy row (unknown, "This daemon cannot run agy yet."): Assign… offers two choices, the key first;
      //   its machine choice shows AGY_FAQ_TEXT; saving the key: [Choice{agy, secrets, …}, SetVariable{GEMINI_API_KEY, …}]
      // a Codex row: three choices; the own folder saves [Choice{codex, own_folder, …}]
      // in the popover (sign_in_row_id(Popover, …)): no assign_open_id (Decision 25)
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_pane`.

- [ ] **Step 3: Implement.** Assign…/Change… emits `SignInRowEvent::Assign(id)` (the row's wire id); the section subscribes to its `SignInRows`, makes the form (an entity of its own, holding what follows) and hands it to the rows with `set_under_row(Some((id, form.into())))`, which draw it under that row; a form that closes is `set_under_row(None)`. One form open at a time in the section, under its row; opening another closes the first. The Assign form keeps `AssignChoice`, `PointsTo`, the field, the label and Made on as `InputState`s; it draws `assign_form(row, choice)`'s texts, A1's pointer fields for `pointer_variable(program)` when the choice is `Pointer` (choices from the secrets overview through `points_to_choices(overview, true)`, or the variable alone without one; Change… on a row whose program's pointer variable is listed starts from that variable row's `prefill` in `secrets_vm(overview)`), and Label (placeholder `Max (personal)`, its help) and, for Claude Code's `Pointer`, Made on (placeholder `today_text(today)`, the connection's clock in its zone). Save builds `AssignWanted` and sends `assign(assign_steps(row, &wanted))` through a `CommandSlot` with the shell's command timeout; while it runs, Save reads `workspace_vm::SAVING_LABEL` (`Saving…`, the Workspace form's) and the form is disabled; on success the form closes; on `AssignError` the form stays, shows `secret_error_text(&error.error)` and, when `done > 0`, `HALF_DONE_TEXT`; on the timeout it shows `ASSIGN_GOES_ON_TEXT` and closes nothing (the link goes on). The row the form was opened for is found again by its wire id at Save; a row gone since closes the form. A switch of Workspace or runtime drops the form with its shell (Decision 10). The section now observes `ShellServices::secrets` too. Log line: an assignment's failure as `"a sign-in command failed: assign {done} {error.logged()}"`.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src/views crates/app/tests/sign_ins_pane.rs
  git commit -m "feat(app): assign and change a program's sign-in from Settings"
  ```

---

### Task 9: Keep it and Renew…

**Files:**
- Modify: `crates/app/src/views/settings/sign_ins.rs` (the two small forms, under their row), `crates/app/src/views/sign_ins.rs` (the row's Keep it and Renew… buttons in `SignInPlace::Settings`)
- Test: `crates/app/tests/sign_ins_pane.rs`, `crates/app/tests/sign_ins_log.rs`

**Interfaces:**
- Consumes: Task 4's `keep_it_steps`, `renew_steps`, `today_text`, `KEEP_IT_CAPTION`, `RENEW_CAPTION`, the token lines of `sign_in_steps`; Task 8's form pieces (Label, Made on, Save, the error and half-done lines) and its seam (`SignInRowEvent`, `SignInRows::set_under_row`).
- Produces: `keep_it_id(id)`, `renew_id(id)` in `views/sign_ins.rs` (`(SignInPlace::Settings, id)`); `KEEP_FORM_ID`, `RENEW_FORM_ID` in `views/settings/sign_ins.rs`; `SignInRowEvent::KeepIt(String)` and `SignInRowEvent::Renew(String)`. The small forms' Label, Made on, Save, Cancel, error and half-done lines reuse Task 8's ids, `ASSIGN_LABEL_INPUT_ID`, `ASSIGN_MADE_ON_INPUT_ID`, `ASSIGN_SAVE_ID`, `ASSIGN_CANCEL_ID`, `ASSIGN_ERROR_ID` and `ASSIGN_HALF_DONE_ID`: one form is open at a time in the section, so they never meet.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // Review Focus 1
  #[gpui_kit::test]
  fn renew_and_keep_it_keep_the_label(cx: &mut TestAppContext) {
      // a secrets row with CLAUDE_CODE_OAUTH_TOKEN, label "Max (personal)", assigned_on 2026-11-29:
      //   renew_id opens RENEW_FORM_ID: RENEW_CAPTION "Renew the token", the four token lines, Made on (ASSIGN_MADE_ON_INPUT_ID)
      //   filled "2026-12-07"; Save (ASSIGN_SAVE_ID): Assign([Choice{secrets, Some("Max (personal)"), Some("2026-12-07")}])
      // a machine row with the token: keep_it_id opens KEEP_FORM_ID: KEEP_IT_CAPTION, Label (ASSIGN_LABEL_INPUT_ID, empty),
      //   Made on (ASSIGN_MADE_ON_INPUT_ID), Save (ASSIGN_SAVE_ID);
      //   typing "Work" and Made on "2026-12-01": Assign([Choice{secrets, Some("Work"), Some("2026-12-01")}])
      //   typing "Work" and Made on left empty: Assign([Choice{secrets, Some("Work"), None}]) (the daemon keeps or sets
      //   the date, decision 183 (a))
      // in the popover (sign_in_row_id(Popover, …)): no keep_it_id and no renew_id (Decision 25)
  }
  ```

  `sign_ins_log.rs` gains: an assignment saved with the label "Max 5ecret" and the pointer `SMITHAGENTS_SECRET_5ecret`, one refused with "The 5ecret sentence", Renew and Keep it saved; the same absences.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_pane --test sign_ins_log`.

- [ ] **Step 3: Implement.** Keep it (while the vm's `keep_it`) and Renew… (while `renew`) emit `SignInRowEvent::KeepIt(id)` and `SignInRowEvent::Renew(id)`; the section opens small forms of Task 8's kind under their row through the same `set_under_row`, one form open at a time in the section, their fields and lines under Task 8's ids: Keep it's captioned `KEEP_IT_CAPTION`, with Label and, for Claude Code's token, Made on, sending `keep_it_steps(row, label, made_on)`; Renew…'s captioned `RENEW_CAPTION`, with the four token lines and Made on filled with `today_text(today)`, sending `renew_steps(row, made_on)`. Save, the refusal, the half-done and the timeout lines behave as Task 8's.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src/views crates/app/tests/sign_ins_pane.rs crates/app/tests/sign_ins_log.rs
  git commit -m "feat(app): keep and renew a program's sign-in from Settings"
  ```

---

### Task 10: A held program in the runtime's info and on its queued intents

**Files:**
- Modify: `crates/app/src/limits_vm.rs` (`runtime_info`), `crates/app/src/intent_vm.rs` (`Holds`, `queued_reason_for`, `queued_reason`), `crates/app/src/sign_ins_vm.rs` (the two texts), `crates/app/src/shell_state/domains.rs` (`IntentsState::runtime_info`), `crates/app/src/views/workspaces/card.rs` (passes the sign-ins), `crates/app/src/views/intents/actions.rs` (passes `Holds`; its entity observes `ShellServices::sign_ins`)
- Test: `crates/app/tests/limits_vm.rs`, `crates/app/tests/intent_vm.rs`, `crates/app/tests/sign_ins_card.rs`

**Interfaces:**
- Consumes: Task 3's `sign_in_hold`.
- Produces:
  ```rust
  // sign_ins_vm.rs
  pub fn queue_held_sign_in_text(program: AgentProgram, reason: SignInHoldReason) -> Option<String>;
  pub fn waiting_sign_in_text(program: AgentProgram, reason: SignInHoldReason) -> Option<String>;
  // intent_vm.rs
  #[derive(Debug, Clone, Copy, Default)]
  pub struct Holds<'a> { pub limits: Option<&'a LimitsStatus>, pub sign_ins: Option<&'a SignInsOverview>,
                         pub default_program: AgentProgram }
  pub fn queued_reason_for(intents: &[&Intent], agents: &[&Agent], repos: &[Repo], holds: Holds<'_>,
                           intent: &Intent, now: DateTime<Utc>, zone: &dyn LocalZone) -> String;
  // domains.rs
  impl IntentsState { pub fn runtime_info(&self, conn: &ConnectionState, sign_ins: Option<&SignInsOverview>) -> Option<RuntimeInfoVm>; }
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/limits_vm.rs
  #[test]
  fn a_sign_in_hold_comes_before_a_limits_hold_while_its_intent_waits() {
      // connected; limits with a plan hold; sign-ins: Claude Code held SignedOut; one Queued intent, program None,
      //   defaults' program Claude Code => held Some("Queue held: Claude Code is not signed in")
      // Refused, AccountOnHold, Organization => "Queue held: Claude Code's sign-in was refused"
      // Gone => "… is not signed in"; OtherSignIn => "Queue held: Claude Code uses another sign-in"
      // Limit or Failing => the plan hold's own text (E1's lines are not this plan's)
      // the queued intent's program Codex while Claude Code is held => the plan hold's text
      // no Queued intent => None held
      // limits unknown, sign-ins held, an intent queued => Some(RuntimeInfoVm{ held: Some(…), readings: vec![] })
      // limits and sign-ins unknown => None, as before
  }

  // crates/app/tests/intent_vm.rs
  #[test]
  fn a_queued_intent_of_a_held_program_says_how_to_fix_it() {
      // SignedOut / Gone: "Waiting: Claude Code is not signed in. Sign-ins says how."
      // Refused / AccountOnHold / Organization: "Waiting: Claude Code's sign-in was refused. Sign it in again, then Check now in Sign-ins."
      // OtherSignIn: "Waiting: Claude Code uses another sign-in than the one assigned. Sign-ins says which."
      // a dependency not resolved still comes first; a held folder second; then this; then a limits hold
      // an intent of another program: the limits hold or "Waiting for a free agent slot."
  }

  // crates/app/tests/sign_ins_card.rs
  #[gpui_kit::test]
  fn a_held_program_marks_the_runtime_and_its_popover_says_why(cx: &mut TestAppContext) {
      // a Queued intent and Claude Code held SignedOut: CARD_RUNTIME_MARK_ID drawn; the runtime's line named
      //   "Runtime: This computer · Max (personal), connected, queue held"; hovering the line: RUNTIME_INFO_ID's first
      //   line "Runtime: This computer", then "Queue held: Claude Code is not signed in" in status-warn
      // the overview known, the limits not, nothing held: RUNTIME_INFO_ID says NO_READINGS_TEXT as today
      // the intent's card reads QUEUED_REASON_ID "Waiting: Claude Code is not signed in. Sign-ins says how."
      // SignInsLoaded without the hold: the mark goes and the reason reads "Waiting for a free agent slot."
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test limits_vm --test intent_vm --test sign_ins_card`.

- [ ] **Step 3: Implement.** Texts: `Queue held: {PROGRAM}'s sign-in was refused` (`refused`, `account_on_hold`, `organization`), `Queue held: {PROGRAM} is not signed in` (`signed_out`, `gone`), `Queue held: {PROGRAM} uses another sign-in` (`other_sign_in`); `Waiting: {PROGRAM}'s sign-in was refused. Sign it in again, then Check now in Sign-ins.`, `Waiting: {PROGRAM} is not signed in. Sign-ins says how.`, `Waiting: {PROGRAM} uses another sign-in than the one assigned. Sign-ins says which.`; any other reason `None`. An intent's program is `intent.program.unwrap_or(default)`, the default being `AgentDefaults::program` (or `AgentProgram::default()` while unknown). `runtime_info` looks at the programs in `AgentProgram::ALL` order and takes the first held one with a Queued intent; then the limits hold as today; it answers while connected when the limits status or the sign-in overview is known (readings from the limits status only). `queued_reason` builds `Holds` from the model. `IntentsState::runtime_info` applies `SignInsLoaded` to its temporary model.

- [ ] **Step 4: Run them and see them pass**, and the rest of `limits_vm.rs`, `intent_vm.rs`, `status_bar.rs` and `intents_pane.rs` unchanged, with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src crates/app/tests/limits_vm.rs crates/app/tests/intent_vm.rs crates/app/tests/sign_ins_card.rs
  git commit -m "feat(app): a program held by its sign-in holds the runtime's queue and says why"
  ```

---

### Task 11: The Remove question, the install's note and Secrets' Remove sentence

**Files:**
- Modify: `crates/app/src/workspaces.rs` (`SignInFolders`, `sign_in_folders`), `crates/app/src/workspace_vm.rs` (`remove_ssh_text`, `remove_folders_text`, `with_folders_text`, `WorkspaceRowVm::local_folder`, `RuntimeRowVm::local_folder`), `crates/app/src/views/workspaces/mod.rs` (the two Remove items), `crates/app/src/install_vm.rs` (`install_sign_in_note`), `crates/app/src/secrets_vm.rs` (`secrets_vm_kept`, `kept_sign_in_remove_text`), `crates/app/src/views/settings/secrets.rs` (`ask_remove` reads the kept programs; `SecretsSection::new(services: &ShellServices, fallback_focus: FocusHandle, window: &mut Window, cx: &mut Context<Self>)`, taking its entities from `services`, `ShellServices::sign_ins` among them, so it drops its `too_many_arguments` allow instead of taking a ninth argument), `crates/app/src/views/settings/mod.rs` (its one call site)
- Test: `crates/app/tests/workspace_vm.rs` (the new test, and the existing whole-text assertions of the SSH Remove question, which gain the SSH sentence after "until you stop it."), `crates/app/tests/workspaces.rs`, `crates/app/tests/install_vm.rs`, `crates/app/tests/another_machine.rs` (its install test quotes the note), `crates/app/tests/app_root.rs` (its test that reads the whole SSH Remove question, ending "until you stop it.", gains the SSH sentence), `crates/app/tests/secrets_vm.rs`, `crates/app/tests/secrets_pane.rs`

**Interfaces:**
- Produces:
  ```rust
  // workspaces.rs
  #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
  pub struct SignInFolders { pub claude_config: bool, pub codex_home: bool, pub agy: bool }
  /// Which sign-in folders `folder` holds, by their metadata alone (`symlink_metadata`, a directory):
  /// `claude-config`, `codex-home`, and `agy-home` or `logs/agy`. Never reads inside one.
  pub fn sign_in_folders(folder: &Path) -> SignInFolders;
  // workspace_vm.rs
  pub fn remove_folders_text(found: SignInFolders, macos: bool) -> Option<String>;
  /// `text` and, when there is one, `remove_folders_text`'s sentence: after a space on a one-line text,
  /// on a line of its own after several.
  pub fn with_folders_text(text: String, found: SignInFolders, macos: bool) -> String;
  // secrets_vm.rs
  pub fn secrets_vm_kept(overview: &SecretsOverview, kept: &[AgentProgram]) -> SecretsVm; // secrets_vm(o) == secrets_vm_kept(o, &[])
  pub fn kept_sign_in_remove_text(program: &str) -> String;
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/workspace_vm.rs
  #[test]
  fn the_remove_question_says_what_stays_signed_in() {
      let all = SignInFolders { claude_config: true, codex_home: true, agy: true };
      assert_eq!(remove_folders_text(all, true).as_deref(), Some(
          "Its agents' own Claude Code sign-in, in claude-config in that folder, stays signed in. To end it, open the Workspace and sign its agents out in Sign-ins first. \
           Deleting the folder later does not end it: the login is kept in the Keychain. \
           Its agents' own Codex sign-in, in codex-home in that folder, stays signed in. To end it, open the Workspace and sign its Codex agents out in Sign-ins first, or delete that folder. \
           Its agents' agy conversations, in agy-home, and agy's logs, in logs/agy, which name the Google account, stay in that folder until you delete them."));
      // macos false: without the Keychain sentence; SignInFolders::default(): None
      // with_folders_text("A.".into(), all, false) starts "A. Its agents' own Claude Code sign-in"; a two-line text gains a third line
      // remove_ssh_text(&an SshRuntime to dev@build.example, home /path/to/home) ends "… until you stop it." and then " If its agents have a sign-in folder of their own on dev@build.example, it stays signed in there. Its agy-home and logs/agy folders, if it has them, stay there too."
      // a row of a Workspace on this computer has local_folder Some(its folder); one only on another machine None
      // the struct literals of WorkspaceRowVm and RuntimeRowVm in tests/workspace_vm.rs's helpers gain local_folder
      // the existing assertions of tests/workspace_vm.rs that read the whole SSH Remove question (remove_ssh_text,
      //   remove_text and remove_runtime_text of a runtime on another machine: five of them) gain the SSH sentence
      //   after "until you stop it.": three end there; in the annex's ("…\nRuntime 2: Nothing on disk is deleted.")
      //   and remove_runtime_text's ("… Adding that machine and folder again…") the text that followed still follows
  }

  // crates/app/tests/workspaces.rs
  #[test]
  fn the_sign_in_folders_are_found_without_reading_inside() {
      // tempdir: nothing => default; claude-config/ made with mode 0o000 => claude_config true (never opened);
      //   a file named codex-home => false; logs/agy/ => agy true; agy-home/ => agy true
      // a symbolic link named claude-config to a folder => false
      // before the test ends, claude-config/'s mode is set back to 0o700, so the tempdir's drop removes it
  }

  // crates/app/tests/install_vm.rs (the existing test's expectation)
  // install_sign_in_note("dev@build.example") == "The agent programs there need a sign-in: Sign-ins, on the Workspace card, says how and checks it. To sign in: ssh dev@build.example, then run claude."

  // crates/app/tests/secrets_vm.rs
  #[test]
  fn removing_a_kept_sign_in_says_its_agents_wait() {
      // a variable CLAUDE_CODE_OAUTH_TOKEN: secrets_vm_kept(o, &[ClaudeCode])'s question text ends
      //   "Claude Code is assigned this sign-in in Sign-ins, so its agents then wait until it is back or another is assigned."
      //   and does not hold REMOVE_SIGN_IN_TEXT; secrets_vm(o) still holds REMOVE_SIGN_IN_TEXT
  }
  ```

  `secrets_pane.rs` gains: with `SignInsLoaded` of a Claude Code row whose choice is `secrets`, Remove's question on `CLAUDE_CODE_OAUTH_TOKEN` reads the kept sentence. The Remove items' tests (`crates/app/tests/workspaces.rs`, where `confirm_remove`'s text is read) gain: a Workspace whose folder holds `claude-config/` has the sentence in its question; one without has not. In `app_root.rs`, the test that reads the whole SSH Remove question gains the SSH sentence; in `another_machine.rs` and `install_vm.rs`, the note's quotes read the new note.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test workspace_vm --test workspaces --test install_vm --test another_machine --test app_root --test secrets_vm --test secrets_pane`.

- [ ] **Step 3: Implement.** The row builders set `local_folder` (`workspace_folder(app_home, &workspace.id)` when the Workspace, or the runtime, is on this computer) and do no file system work. The two Remove items' click handlers, inside their `window.defer`, call `with_folders_text(text, sign_in_folders(&folder), cfg!(target_os = "macos"))` when `local_folder` is `Some`. `install_sign_in_note`'s first sentence is replaced; its second stays. `variable_row` pushes `kept_sign_in_remove_text(name)` in place of `REMOVE_SIGN_IN_TEXT` when the rule's program (`SIGN_IN_RULES`' name) is the name of a program in `kept`; `ask_remove` uses `secrets_vm_kept(overview, &kept_programs(sign_ins))`. No comment or string copies the design's two headings for these questions (they name a Workspace on this computer or on another machine, two of the phrases `vocabulary.rs` refuses): say "a runtime on this computer" or "a runtime on another machine", or name the function, instead.

- [ ] **Step 4: Run them and see them pass** — the command of Step 2, with `--test vocabulary`.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/app/src crates/app/tests/workspace_vm.rs crates/app/tests/workspaces.rs crates/app/tests/install_vm.rs crates/app/tests/another_machine.rs crates/app/tests/app_root.rs crates/app/tests/secrets_vm.rs crates/app/tests/secrets_pane.rs
  git commit -m "feat(app): what a removal leaves signed in, the install's sign-in note and a kept sign-in's removal"
  ```

---

### Task 12: A person's check after a changed assignment ends an `other_sign_in` that no check can read

**Files:**
- Modify: `crates/server/src/sign_ins/hold_rules.rs` (`after_a_change`, its doc, the table test), `docs/sign-ins.md` (the lift table's row and the bullet on a check that cannot tell)
- Test: `crates/server/src/sign_ins/hold_rules.rs` (`the_rule_table_in_every_cell`), `crates/server/tests/sign_ins.rs` (its helpers `turns`, `events_of`, `ran`, `held_as`, `stand_in_says`, `set_agent_env`, `until` and `auth_log` as `main` has them at `8bcb62b`)

**Interfaces:**
- Produces: no new signature. `after_a_change(facts: &HoldFacts<'_>) -> HoldMove` (private) reads the hold from `facts.current`.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // hold_rules.rs, `the_assignment_changed`: its existing assertion
  //   `case(&other, Found3::Unknown, true, true, "d1") == Keep` ("a person's check that could not tell keeps it too")
  //   flips to Lift, its comment with it
  // a person's check that could not tell ends an other_sign_in, whoever made it (both origins)
  assert_eq!(case(&other, Found3::Unknown, true, true, "d1"), Lift);
  assert_eq!(case(&held(HoldReason::OtherSignIn, Origin::Check), Found3::Unknown, true, true, "d1"), Lift);
  assert_eq!(case(&other, Found3::Unknown, true, false, "d1"), Lift); // moved to the machine's own
  // a check no person asked for still keeps it
  assert_eq!(at(&other, Found3::Unknown, true), Keep);
  // a refusal keeps: Try again is its way out
  assert_eq!(case(&refused, Found3::Unknown, true, true, "d1"), Keep);
  // the same assignment: a person's check that cannot tell keeps it (rule 7, unchanged)
  assert_eq!(case(&other, Found3::Unknown, true, true, "d0"), Keep);

  // crates/server/tests/sign_ins.rs, built as
  // a_key_source_that_is_not_the_assigned_one_holds_as_other_sign_in_under_either_choice (its own-folder case)
  // and a_gone_assignment_is_lifted_by_a_check_that_cannot_tell
  #[tokio::test]
  async fn a_persons_check_that_cannot_tell_after_a_changed_assignment_lifts_a_turns_other_sign_in() {
      // Fx::start(Opts { own_folder: true, .. })
      // fx.turns(vec![events_of(API_KEY_HELPER)]), run.ran(): held_as() == Some((OtherSignIn, true))
      // fx.stand_in_says("not an answer") (Claude Code's check cannot tell)
      // the same assignment first: a person's check that cannot tell keeps it (rule 7, unchanged):
      //   let before = the number of status runs in fx.auth_log();
      //   must(fx.svc.check_now(Some("agents:claude_code")).await, "the check") (it joins the flight, whose run
      //   reconciles before it ends: no wait); then at once held_as() == Some((OtherSignIn, true)) and the auth log
      //   holds one status run more than `before`
      // fx.set_agent_env(&[("CLAUDE_CODE_OAUTH_TOKEN", "tok-5ecret")]), then
      // fx.svc.assign(CLAUDE, &assigning(SignInChoice::Secrets), &Lent(run.agents.clone())):
      //   the assignment changed, and its person's check reads unknown
      // fx.until("the check that could not tell lifted it", |fx| fx.held_as().is_none())
      // the auth log holds only status runs (no "login", no "logout")
  }
  ```

  Own folder to Secrets is the change, because `assign` refuses a move *to* `own_folder` while `[agent_env]` names one of the program's sign-in variables (`refuse_own_folder`). Step 2 must see this test fail on `main`'s rule (the hold stays until `until` gives up). If it passes before Step 3, something else lifted the hold: stop and report it, and never weaken the test to make it fail.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-server --lib sign_ins:: && nice -n 10 cargo test -p smithagents-server --test sign_ins` (the whole module and the whole test file: other in-module tests under `sign_ins/` read `after_a_change` too). Expected: the flipped cell and the three new `Lift` cells, and the new integration test (its `until` gives up after 30 s).

- [ ] **Step 3: Implement.** In `after_a_change`, `Found3::Unknown` lifts when `facts.by_person` and `facts.current` is a hold of `HoldReason::OtherSignIn` (whichever `Origin`), and keeps otherwise. Its doc says why: after a changed assignment, `other_sign_in` speaks of the old one; a person who changed it and asked has no other way out while the check cannot read (Try again never lifts it). In `docs/sign-ins.md`, the lift table's row for a turn's `refused`, `account_on_hold`, `organization` or `other_sign_in` adds: "for `other_sign_in`, also a check a person asked for after the assignment changed that cannot tell"; the bullet "A check that cannot tell (`unknown`) sets and lifts nothing, but …" adds "and an `other_sign_in` after the assignment changed, when a person asked for the check".

- [ ] **Step 4: Run them and see them pass** — the command of Step 2.

- [ ] **Step 5: The checks**, then commit:

  ```bash
  git add crates/server/src/sign_ins/hold_rules.rs crates/server/tests/sign_ins.rs docs/sign-ins.md
  git commit -m "fix(server): a person's check after a changed assignment ends an other_sign_in it cannot read"
  ```

---

### Task 13: The guides

**Files:**
- Modify: `docs/sign-ins.md`, `docs/workspaces.md`, `docs/limits.md`, `docs/plugins.md`, `docs/agent-programs.md`
- Test: `crates/app/tests/vocabulary.rs` (unchanged; it reads the guides)

The guides are edited as `main` has them once `feat/vocabulary-overrides` has merged after `fix/after-audit-2` (merged at `8bcb62b`); both change `docs/plugins.md`, and `fix/after-audit-2` `docs/workspaces.md` too: each step names a part by its heading, never a line.

- [ ] **Step 1: `docs/sign-ins.md`.**
  - The intro (first paragraph): the guide now covers the daemon's side and the app's; drop "The app's screens are not built yet".
  - A new part **In the app**, in the Contents line after "several subscriptions, step by step": the card's button after the runtime's line (its three texts and tones, its accessible names, nothing while not connected; the compact card has no button and says the count, `, 2 signed out`, in the name of its runtime's marker), the label on the card's runtime line (`Runtime: This computer · Max (personal)`; the runtime's info keeps its first line plain), the popover (title, the runtime's line, the held line, each row's lines and buttons, Check all, Settings…), Settings → Sign-ins (its place before Secrets, its first line, Check every and its note, Check all, the two groups and `No plugin needs a sign-in.`), Sign in (the where line, the command quoted for a POSIX shell, Copy, `Then Check now.`; the token and key steps), Sign out (the question under the row for the runtime's own folder; a command shown for every other), Try again (for `refused`, `account_on_hold`, `organization` only, on the program's row), Assign…, Change…, Keep it and Renew… (in Settings only; the choices per program, the order of the calls, a change that stops part way and Save again), that a switch of Workspace or runtime can stop an assignment between two calls and leaves the program waiting, which Change… and Save finish, that a held program of a runtime that is not the selected one shows when that runtime is selected, and that nothing changes on the screen before the daemon says so. Every text quoted as Tasks 3 to 11 write it.
  - "Several subscriptions, step by step": each step says what to press in Sign-ins first, then the route, for a client.
  - "When a program's sign-in fails": the runtime's popover and the card's mark (`Queue held: …`), and a queued intent's `Waiting: …` lines. It says plainly: until Settings, Agent defaults, has Try again, Try again for `refused` is in Sign-ins, on the program's row (also when the program's own sentence names Agent defaults).
  - "Not built yet": the item "The app's screens" is replaced by what is still not built: agy's sentence that its stored Google sign-in is shared (and with which runtimes), Try again for `limit` and `failing` and their lines in Agent defaults, and the app's own sign-ins (a Coder connection).
- [ ] **Step 2: `docs/workspaces.md`.** The card: the Sign-ins button after the runtime's line and the label on the line (the runtime's info keeps its first line plain); the held mark also for a program held by its sign-in. "A sign-in per runtime": Sign-ins, on the card and in Settings, shows and assigns it. The install's note (in "Install, upgrade, reinstall and restart") quoted as Task 11 writes it. "Removing a runtime" and "Removing a Workspace": the sign-in folders' sentences, the Keychain's on macOS, and the SSH sentence.
- [ ] **Step 3: `docs/limits.md`.** "The runtime's popover": the sign-in hold's three `Queue held:` texts, before any limits hold, while an intent of that program is queued. "A queued intent": the three `Waiting:` texts, after the folder and before a limits hold.
- [ ] **Step 4: `docs/plugins.md`.** Where Remove's question is quoted: for a variable whose program's sign-in is kept in Sign-ins, `Claude Code is assigned this sign-in in Sign-ins, so its agents then wait until it is back or another is assigned.` in place of `Agents then run under the sign-in the daemon itself has.`
- [ ] **Step 5: `docs/agent-programs.md`.** "The status of each program" says the app shows none of the hold and has no Try again; "Not built yet" lists "The app's part of the program hold". Both now say what is built: the app shows a program held by its sign-in (the six sign-in reasons) in the runtime's info, on its queued intents and in Sign-ins, with Try again there for `refused`, `account_on_hold` and `organization`; it still does not read `GET /v1/programs`, and the `limit` and `failing` lines and their Try again in Settings, Agent defaults, are still to come (the route stays the way for a client). It says plainly: until Settings, Agent defaults, has Try again, Try again for `refused` is in Sign-ins, on the program's row.
- [ ] **Step 6: Check the words.** No guide names a decision, plan, task or branch; nothing unbuilt reads as built; no home path, no real email. Run `nice -n 10 cargo test -p smithagents-app --test vocabulary` and the guide tests that read these files (`grep -l "docs/sign-ins.md\|docs/workspaces.md\|docs/limits.md\|docs/plugins.md\|docs/agent-programs.md" crates/*/tests/*.rs` names them; at `f8e4628` none pins a sentence of these guides, so the guides changing in this last task fails no earlier task's check).
- [ ] **Step 7: The checks**, then commit:

  ```bash
  git add docs/sign-ins.md docs/workspaces.md docs/limits.md docs/plugins.md docs/agent-programs.md
  git commit -m "docs: sign-ins in the app"
  ```

---

## After the last task

- The wire is unchanged: `PROTOCOL` and `WIRE_SCHEMA_HASH` stay as `main` has them; contractgen's files are not touched.
- **Real runs:** none. The app talks only to the daemon's routes; every program run is a stand-in's.
- **E1 plan 6** takes: Try again and the hold's lines for `limit` and `failing` (Agent defaults, the runtime's info, "Waiting:"), agy's shared-sign-in sentence on agy's row and under its machine choice, and E1's own `refused` sentence, which still names Try again in Settings, Agent defaults.
- **A2 plan 4** takes agy's and Codex's checks and readings (and the re-check after a part-way logout, plan 2 Task 12's minor 6), and Codex's own-folder sign-out: the daemon sends it as `codex logout` without the `-c cli_auth_credentials_store=file` its sign-in carries; the app shows what it is sent, and Codex's recording decides.
- **For the fix list, not this plan:** a check-made `signed_out` after a changed assignment, whose checks keep reading `unknown`, stays held and Try again never lifts it; and a signal on the runtime selector for a held program of a runtime that is not the selected one (its work, with the selector).
- **B2** makes the app's own Coder row; `sign_ins_vm` already merges `app_rows` and counts them.

## Carried items, placed

| Item | Where |
| --- | --- |
| Decision 186 (merges alone; plan 2's header) | Task 1, first commit; the status block |
| Decision 161 (d), 164 (joint merge) | replaced by 186: Task 1's first commit says so in plan 2 |
| Decision 158 (a) a row's how follows the check's list; (c) a `signed_in` row can be held | Task 4 reads `HowToSignIn` as sent; Task 3's held line and Task 6's Try again |
| Decision 159 (b) Try again never for `signed_out`, `other_sign_in`, `gone` | Task 3 `try_again_offered`, Task 6's test |
| Decision 159 (d), plan 2 Decision 12: agy's and Codex's checks | A2 plan 4; Task 3 shows their rows as the daemon says |
| Decision 179 (a sign-out runs whatever turns run) | Task 4's question: "Its queued intents wait until you sign in again." |
| Decision 183 (a) a null date keeps the stored one; (d) `gone` waits for a reading | Task 4 `assign_steps` sends the date only when asked, Task 9's Keep it with Made on left empty; nothing optimistic (Task 8) |
| Decision 185 / fix-list 47 / progress notes (m5, "plan 3's carries") | Task 12 |
| Plan 2 Task 12's minor 6 (re-check after a part-way logout) | A2 plan 4, as plan 2 left it |
| Plan 2 "After the last task": the app's sentences; no Try again for three reasons | Tasks 3 and 4; Task 3's test |
| Plan 2 Decision 5 (the app writes "Workspace") | replaced by the later ruling on words: "The words" |
| The ledger's "plan 3" lines (dispatch, decision 186) | this plan, and its status block |
| The coordinator's rulings on the planner's six questions | 1: Decision 7, Tasks 3 and 6, Task 13; 2: Decision 8; 3: Decision 2, Task 12; 4: Decision 21; 5: Decision 23; 6: Decision 4, Task 7 |
