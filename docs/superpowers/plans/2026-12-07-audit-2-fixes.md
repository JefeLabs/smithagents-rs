# The Audit-2 Fix Batch Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the small fixes the coordinator ruled from the second outside audit and A3 plan 1's final review: the approval sheet flags a hidden character anywhere in a plan and D3's no-record claim gets its test; an authenticated sync never gets an emptied answer as success; strangers on the relay's TCP port cannot take the app's places; the save before an action's send survives a power loss; the daemon's log is proven free of a query token and the unused `tauri` origins go; the remote copy fails closed, refuses another account's folder and waits on a lock whose holder has not written its number; and the guides say what the code does.

**Architecture:** Seven narrow changes, each in the module that owns the rule, one commit each. The plan shown for approval (`plugins/manager/actions/plan.rs`) reads the whole body and the plugin's own summary and details for hidden characters and raises the existing per-request flag; the host's `Call::http` (`plugin-host/src/services.rs`) answers a sync's authenticated read with a masked answer or an `HttpError`; the relay (`client/src/remote/relay.rs`) reads a TCP connection's head under a bound of its own and takes one of its places only after the token gate admits it; the state store (`store/action_runs.rs`) gains one save flushed to the drive, used by the carry (`plugins/manager/actions/carry.rs`) before each request and before a command starts; the copy script (`client/src/remote/scripts/copy_unpack.sh`) and the daemon's control lock (`smithagentsd/src/remote_ops.rs`) take the daemon's own rules; the last task carries every guide sentence.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx 0.9.1 over SQLite (WAL), reqwest, rustls; POSIX `sh` for the remote scripts; `tools/contractgen` for the generated wire files. **No new crate dependency** (`std::fs::File::set_modified` and sqlx's `PoolConnection::close_on_drop` are already there).

**Spec:** the rulings, which are the truth for WHAT: `.superpowers/roadmap/drafts/audit2-rulings.md` (Accepted items 1 to 5b, Set C's C1.2, C1.3, C1.4, C1.5), decisions 175 and 176 in `.superpowers/roadmap/decisions.md`, and `.superpowers/roadmap/small-fixes-list.md` items 24, 26, 27 and 31. Read the ruling of a task before building it. Where a ruling's line number no longer matches `main` (`d9655ee`), this plan names the code by function; each task says so.

## Global Constraints

- **Words.** The product is SmithAgents. A **Workspace** (never a "Space") groups runtimes; a Workspace is never said to run on, or be on, a machine: its runtimes' daemons run there. Where agents run is a **runtime**. A plugin's command-line program is a **command**. The guides (`docs/*.md`) name no decision, plan, task or roadmap part. Plain English in comments, docs and messages, in the voice of the code around them. The app's `crates/app/tests/vocabulary.rs` reads every guide and runs in every full check.
- **The repository is public.** No personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Made-up values that look made up (`octo/alpha`, `item-1`, `/path/to/...`). A test token is a made-up hex string.
- **Tests run no real program**: no `gh`, `ssh`, `docker`, `mise`, `claude`, `agy`, `codex` or `agent-browser`, not even `--version`; no network beyond the loopback interface; no app launch. The remote copy is tested only through the existing stand-ins (`Machine` in `crates/client/tests/remote_scripts.rs`) and the scripts' own tests. Nothing captures the screen, lists windows or opens a dialog. A stand-in starts with `#!` and has its guard line in its first five lines: write it with the existing `script()` or `Machine::stand_in_program`, never by hand; a stand-in is warmed only through `smithagents_test_support::warm`, never by a private warm-up.
- **Logs.** The daemon's and the relay's logs never hold a token, a path, a secret's value or what a person typed. A test that proves a token is absent from a log proves it for a token sent in a query string too (`?token=`). New log lines in this plan hold run ids, counts and fixed words only.
- **Numbers.** No migration. `smithagents_core::PROTOCOL` stays as it is on `main` (11). No task changes the wire's shape. Task 1 rewrites one doc comment of a wire type (`PlannedRequest::hidden_characters`), so it regenerates the three generated wire files: `crates/core/wire-schema.json` carries the comment as a description and `WIRE_SCHEMA_HASH` follows from that file. Regenerate with `cargo run -p contractgen -- generate` and see `cargo run -p contractgen -- check` exit 0; never edit a generated file by hand; never run `node`. On a merge conflict in one of them, take either side and generate again.
- **The copy script.** `crates/client/src/remote/scripts/copy_unpack.sh` travels as ONE line (`copy_unpack_command` trims each line, drops empty lines and lines that start with `#`, and joins the rest with spaces), inside `sh -c '...'`. It never holds `'`, `\` or `!`, its comments included (`the_scripts_travel_in_single_quotes` checks the collapsed line). A comment is a whole line that starts with `#`; never a comment after code on a line. Each statement ends with `;`, `then`, `do`, `else` or `{` as the lines around it do, since the line breaks go.
- **Lints.** The Cargo workspace keeps `unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines` and `cognitive_complexity` as counted warnings (main's count: 2939 at `d9655ee`); this plan never raises the count. Code outside tests has no `.unwrap()` and no `.expect()`; a helper in a `tests/` file never calls them (it returns a `Result`, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module); every public function that returns a `Result` has a `# Errors` section; no function grows past about 100 lines. An `#[allow]` of one of the six does not help.
- **The checks a task runs** (decision 136: the builder does NOT run the full check). Every cargo command runs under `nice -n 10`, in the foreground, with the longest timeout the tool has (a command the tool moves to the background is run again, the same, in the foreground; never a background run or a monitor). Run only the test files and filters the task names. Then `nice -n 10 cargo fmt --all --check` (never a writing `cargo fmt`), and the lint check on each crate the task touched:
  `nice -n 10 cargo clippy -p <crate> --all-targets -- -D warnings -A clippy::unwrap_used -A clippy::expect_used -A clippy::missing_errors_doc -A clippy::too_many_lines -A clippy::cognitive_complexity -A clippy::cast_possible_wrap`
  exactly as written, once per touched crate, and it must exit 0: any other lint (a `useless_conversion`, say) is an error the full check refuses too, so a report of "clean" quotes that exit. The six it allows are still held by the Lints rule above. **The full check** (`bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, judged by `cargo test exit 0` and its three other exits, never by pass counts) is the coordinator's, on the task's commit.
- **One commit per task**, in the style of `git log` (`fix(server): …`), its body saying what changed and why, ending with the trailer line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Before committing, `git status` shows only the task's files. Never push, merge, amend, force, `git reset --hard` or bare `git stash`. Work only in `.worktrees/audit-2` on `fix/audit-2`.
- **Never install anything.** `unsafe` stays forbidden.
- **Files shared with open branches** (none merged; each task names its own): `feat/sign-in-assignment` (A2 plan 2) has `crates/server/src/api/mod.rs`, `crates/server/tests/api.rs`, `crates/smithagentsd/tests/daemon_process.rs` and the three generated wire files, and its Task B will edit `docs/plugins.md`; `feat/agent-isolation` (B4) has those same five, `crates/smithagentsd/src/remote_ops.rs` and `crates/server/src/store/mod.rs` (Task 4 adds one line in `DbPools::open`'s `writer_opts`, far from its hunks); `feat/vocabulary-overrides` (D6) has `crates/server/src/api/mod.rs`, `crates/server/src/store/mod.rs`, the generated wire files, and will edit `docs/plugins.md`. This plan touches no line those branches changed: keep each change as narrow as its step says.

## Review Focus

1. **A hidden character the sheet never draws.** A bidirectional mark or a zero-width character past the body's first 8 KiB (the shipped GitHub component writes JSON members sorted, so a title can sit there), or in the plan's summary or a detail (whose one line turns it into a space), must withhold Approve in the app. Fix-list 31 is a precondition of D7 (decision 176). A body of several lines (a comment, a description) must stay approvable. Pinned in Task 1 (`a_hidden_character_anywhere_in_the_body_is_flagged`, `a_hidden_character_anywhere_in_a_plan_is_flagged`, `an_ordinary_plan_of_several_lines_is_not_flagged`).
2. **An empty page read as "no items".** A sync's authenticated answer that came encoded, or that masking grew past the 5 MiB read bound, reached the plugin as a 200 with no body, which a plugin can read as a complete, empty listing and the host then removes that resource's records. It must be an error, while an action's answer keeps its documented rule (headers, no body). Pinned in Task 2 (`a_syncs_answer_is_masked_or_an_error_never_emptied`, the Sync rounds of `every_authenticated_read_is_masked_including_sync` and `every_request_asks_for_identity_and_strips_encoded_body_when_masked`).
3. **A stranger locks the app out of its remote runtime, or the head the gate read is lost.** Any local process could hold all 128 places by opening TCP connections and saying nothing. Once the head is read rather than peeked, every byte read must still reach the daemon first. Pinned in Task 3 (`strangers_on_the_tcp_port_hold_no_place_of_the_relays`, `a_tcp_connection_beyond_the_heads_being_read_is_closed_at_accept`, and the existing `tcp_gate_rejects_missing_or_wrong_token_without_dialing_upstream`, whose upstream reads the whole head).
4. **A sent request that reads "nothing was sent" after a power loss.** The count saved before a request is handed over, and a command's move to running, must be on the drive before the request leaves or the command starts; every other write keeps `NORMAL`, a later checkpoint syncs fully, and the one writer connection must never be left flushing every commit. Pinned in Task 4 (`the_saves_before_a_request_or_a_command_are_flushed_to_the_drive`, `a_flushed_save_is_saved_and_leaves_the_writer_as_the_store_set_it`, `the_flushed_pragmas_are_full_and_fullfsync_and_set_back`).
5. **The copy installs what nobody checked, in a folder someone else controls, or takes a live holder's lock.** A daemon that said it checks its own copy and then died must not be moved into `bin.new`; a home another account owns must be refused before anything runs from it; an empty or unreadable pid in the control lock must be waited on for 2 s, in the shell and in Rust alike. Pinned in Task 6 (`a_copy_whose_daemon_said_it_checks_and_then_gave_no_answer_installs_nothing`, `the_copy_tightens_its_own_folder_and_refuses_another_accounts`, `a_lock_with_no_number_in_its_pid_file_is_cleared_only_after_two_seconds_of_waiting`, `a_pid_file_with_no_number_is_stale_only_once_the_lock_is_old`).

## Decisions made while planning

1. **The summary's and details' flag goes on every request (Task 1).** `PlannedRequest::hidden_characters` is the only flag the app reads (`PlanVm::as_sent`), and `RunPlan::Requests` has no flag of its own; adding one would change the wire's shape and `PROTOCOL`. So a plan whose summary or a detail holds a hidden character sets `hidden_characters` on each of its requests (a plan holds 1 to 10, `ActionPlan::validate`). Why: Approve is withheld exactly as for a hidden body, with no wire change. Cost if wrong: Approve is withheld in the app (the plan can still be approved through the API after reading it there), and the sheet says "Part of this request cannot be shown as it is sent…" under each request when the character was in the summary; the plan-level sentence above it is right either way. A later plan that wants a plan-level flag adds a field and raises `PROTOCOL`.
2. **What counts as hidden (Task 1).** In a **body**, anywhere in it (up to `MAX_PLAN_BODY_BYTES`, 1 MiB): bytes that are not UTF-8, and every character `hidden(c)` names **except** a line feed `\n`, a tab `\t`, and a carriage return immediately followed by a line feed (`\r\n`). So these count: a lone `\r` (not followed by `\n`: `keep_lines` shows it as a line break, which it is not where it is sent), U+2028 and U+2029 (shown as line breaks), U+0085 and every other control character, and the zero-width, bidirectional, filler, variation-selector and tag characters `hidden` names. A cut alone does not count. A body is ordinary text of several lines (a comment, a description), so a line break or a tab must leave it approvable. **This relaxes today's rule for the first 8 KiB:** today `shown_body` flags whatever `keep_lines` changes, so a `\r\n` or a tab in the first 8 KiB withholds Approve; after this task neither does, anywhere (the sheet still shows a `\r\n` as a line break and a tab as a space). In a **summary or a detail**, one-line texts the sheet shows through `line()`: any character `hidden(c)` names, a line break included (`line()` makes it a space). No shipped action relies on `line()` to clean text of several lines: a single-line input refuses a line break (`InputError::LineBreak`, `breaks_line`), and every text a GitHub summary or detail carries is either a single-line input (a title, a branch) or the plugin's own words, its details writing the owner's values through `quoted`, which escapes every hidden character; the fixture's `note` writes the record's title in its summary and the typed text only in the body; command plans have no summary or details. A summary or detail that is merely cut at 200 characters is not flagged (the ellipsis shows the cut). Cost if wrong: `hidden` names the zero-width joiner U+200D and the variation selector U+FE0F, so a summary or detail holding a joined emoji (or a line break) now withholds Approve in the app, as a body holding one already does in its first 8 KiB. No shipped plugin writes one: GitHub's details write what the owner typed through `quoted`, which escapes every hidden character, and its summaries hold a title, which its JSON body carries raw anyway.
3. **The core doc comment changes, so the wire files are regenerated (Task 1).** `PlannedRequest::hidden_characters`' comment says "A body cut at 8 KiB does not set it", true, but it lists only what showing changed; it gains the whole body and the summary and details. `wire-schema.json` holds the comment, so the three generated files and `WIRE_SCHEMA_HASH` change; `PROTOCOL` does not (as for `85730a51`). Cost: a daemon of this build reports another schema hash than one of `main`, as every wire doc fix has.
4. **The sync's two errors (Task 2).** An encoded body is `HttpError::Denied` with the fixed reason `the answer to a read with a credential was encoded, so the host could not mask it` (`Denied` is the host's own refusal; `Transport` would say the service could not be reached). A body masking made longer than the read bound is `HttpError::TooLarge`, whose meaning ("the answer's body is over 5 MiB") it is. An encoded answer with **no** body (a `HEAD`'s, a 204, a 304) is handed on, its headers masked: nothing is emptied, so nothing can be misread. A sync's request without a credential is handed on as it came (there is nothing to mask). Actions keep their rule. Cost if wrong: a sync of a service that answers an encoded body despite `identity` fails where it got an empty page before; that failure is what the ruling asks for. The ruling names two test places; a third, `crates/server/tests/compression.rs`' `plugin_host_survives_cargo_feature_unification_with_client`, also asserts the old sync rule and changes with them.
5. **The relay reads the head; it does not peek it (Task 3).** tokio's `TcpStream::peek` never clears the socket's readiness while unread bytes wait, so waiting for readability after a peek returns at once: the 2 ms sleep was what stopped a spin. A read waits for readability properly. So `read_http_head` reads (at most `HEAD_READ_LIMIT`, within `HEAD_READ_TIMEOUT`, the old peek's bounds renamed) and returns every byte read; an admitted connection writes those bytes upstream before it copies the rest (`pipe`). TCP heads being read are bounded by a private `MAX_TCP_HEADS` (32), their own semaphore; `RelayLimits` and its pinned test do not change. The Unix socket keeps taking `held` at accept, after its peer-user check. `LocalStream::disconnected` for TCP waits for an error only: that is what it did before, since the head was always still buffered then, and a half-closed client awaiting its answer must not now read as gone. Cost if wrong: this is not a 5 s delay. A process of another account holding 32 silent TCP heads, reopened as each lapses, keeps new TCP connections closed at accept for as long as it runs; no shipped client takes that road today, and the app's own socket connections are not touched by it.
6. **The flush (Task 4).** Mechanism: a per-save switch of the one writer connection. `Store::save_action_run_flushed` acquires the writer (`max_connections(1)`), sets `PRAGMA synchronous = FULL` and `PRAGMA fullfsync = ON`, runs the same `UPDATE` as `save_action_run` (an autocommit statement: SQLite refuses to change the safety level inside a transaction, "Safety level may not be changed inside a transaction"), and sets both back to the store's own (`NORMAL`, `OFF`, as `DbPools::open` sets them). If setting them back fails, the connection is closed on drop (`PoolConnection::close_on_drop`) so the pool never hands out a writer that flushes every commit; the save itself stands. The carry runs in its own spawned task and is never dropped part way, so the switch is not left on by a cancellation. Not taken: a checkpoint after the save (a `PASSIVE` checkpoint syncs the WAL only when readers let it copy frames, so it is not a sure flush); an `fsync` of the `-wal` file from outside SQLite (it leans on SQLite's file naming and its internals). Cost if wrong: 5.7 to 14 ms a flush (measured below); if the switch were ever left on, every write would pay it until the daemon restarts.
   - **Why one flush covers the earlier commits.** SQLite's documentation: "With synchronous=FULL in WAL mode, an additional sync operation of the WAL file happens after each transaction commit" and "A transaction committed in WAL mode with synchronous=NORMAL might roll back following a power loss or system crash" (`pragma.html`, PRAGMA synchronous); "If the fullfsync flag is set, then the F_FULLFSYNC syncing method is used for all sync operations" (PRAGMA checkpoint_fullfsync); "Writers sync the WAL on every transaction commit if PRAGMA synchronous is set to FULL but omit this sync if PRAGMA synchronous is set to NORMAL" (`wal.html` 2.3). The WAL is appended to in commit order, each frame's checksum is "computed consecutively on the first 24 bytes of the WAL header and the first 8 bytes and the content of all frames up to and including the current frame" (`fileformat2.html` 4.1), and a reader takes "the last valid instance of page P that is followed by a commit frame" (4.5). A sync of the WAL file writes all of it, so the approval's and the move to running's frames, written before, reach the drive with it, and recovery keeps every commit up to the flushed one. Where a checkpoint had already copied those frames into the database file, that checkpoint synced the database file (`NORMAL`'s rule), and macOS' `fcntl(2)` says of `F_FULLFSYNC`: "data that had been fsync'd on the same device before is guaranteed to be persisted when this call returns". The bundled SQLite (`libsqlite3-sys` 0.40.0, SQLite 3.54.1) calls `fcntl(fd, F_FULLFSYNC)` for a full sync on macOS.
   - **The checkpoint's sync (the coordinator's addition).** A later checkpoint, under `NORMAL`, would sync the database file with a plain `fsync`, which on macOS may leave pages in the drive's cache; once the WAL then starts again, a flushed commit would rest on that plain sync. So `DbPools::open` sets `PRAGMA checkpoint_fullfsync = ON` on its writer options, which serve both writers (the state's and the cache's): every checkpoint syncs with `F_FULLFSYNC` (SQLite reads it only while `fullfsync` is off, which is the store's own setting). Cost: one full flush a checkpoint, every 1000 pages. Pinned by `the_flushed_pragmas_are_full_and_fullfsync_and_set_back`, which reads it on both writers (0 on today's code).
   - **Measured** on this machine at a load average of about 14: `F_FULLFSYNC` of a 4 KiB append took 5.7 to 14 ms (a plain `fsync` 0.06 to 0.18 ms). A run of requests flushes once per request (at most 10), a command once: about 0.15 s at worst per run.
   - **Command actions' pre-run mark.** A command run has no `requests_sent`; its mark is the `running` saved by `start_running`, after which `carry_command` may re-plan, prepares and runs the command. Today that save is `NORMAL`, so a power loss can turn a command that ran into "the daemon stopped before it ran; nothing was run". It is flushed for a command plan (`PlanToSend::Command`). A plan of requests keeps its `running` save `NORMAL`: the first `note_sending` flush covers it before anything leaves.
7. **The proof of the flush is the log (Task 4).** Nothing outside SQLite can see a sync. Each flushed save writes one `debug` line, by run id, holding "flushed to the drive"; `plugin_actions.rs` already captures the daemon's log at `debug` for the whole binary (`captured_log`), and the test counts that run's lines. The store's own tests pin the switch (`FULL` and `ON` while it is set, `NORMAL` and `OFF` after) and `checkpoint_fullfsync` on both writers. The test stays out of `plugin_e2e.rs` (D6 edits it). Cost if wrong: a later change that drops a log line, not the flush, fails the test; one that drops the flush and keeps the line passes it (the store tests pin the switch itself).
8. **The query-token test (Task 5)** opens the event stream over the loopback port with the right token in its query (`connect_async`, as `daemon_process.rs` already does), closes it, and sends a wrong made-up token in the query over both ports; the log holds neither. The test is extended, not joined by another (B4 and A2 plan 2 add tests to that file). Cost if wrong: none beyond a slower test (one more connection and two refusals).
9. **Three `tauri` origins, not four (Task 5).** `is_loopback_or_app_origin` holds `tauri://localhost`, `http://tauri.localhost` and `https://tauri.localhost`, in `crates/server/src/api/mod.rs` and in the relay. All three go, in both places, and both tests list them as refused. Cost if wrong: a future host on one of those origins adds it back in its own plan.
10. **The copy's owner test (Task 6).** The ruling says to use "the ownership test the script's not-ours check already uses"; `check_ours_cp` has none. The scripts' one owner test is `tools_bootstrap.sh`'s `mode_and_owner` (`ls -lndL`, `id -u`); the copy reads the home's owner the same way, refuses `failed=the folder belongs to another account there`, refuses `failed=the owner of the folder cannot be told there` when either number cannot be read (fails closed), and then `chmod 700`, the daemon's own `ensure_private_dir` rule; a failing `chmod` answers with its last line of standard error, as the copy's `mkdir` does. Both refusals reuse the existing `failed=` road (`parse_copy`, `RemoteError::CopyFailed`), shown as "Copying the daemon to \<runtime\> failed: \<line\>": no new app sentence or code. Cost if wrong: an owner who picked a folder of theirs that others may read sees it made private, as the daemon already makes it when it starts there.
11. **The copy's 2 s, counted in its own steps (Task 6).** A shell has no portable way to read a folder's time, so the copy counts the lock loop's own steps (`waited`, in 0.2 s; a whole-second `sleep` counts 5): an empty or non-numeric pid seen at the same lock for 10 steps in a row (2 s, `STALE_LOCK_DIR_AGE`) is cleared; any other sight (a number, no pid file) starts the count again. That is never sooner than the folder's own age would allow. A missing pid file keeps the copy's rule of today (it is waited on); the ruling names only empty and non-numeric. The Rust lock reads the folder's time, as it does for a missing pid file. The ruling covers the copy and the Rust lock only: the fallback scripts `start.sh`, `activate.sh` and `legacy_stop.sh` (run where the daemon there is too old to do it itself) keep their rule (they never clear an empty pid), and the guide's sentence names the daemon and the copy only. Cost if wrong: a holder killed between making the pid file and writing it still wedges those three until the daemon or a copy clears it.
12. **C1.2's sentence (Task 6).** `failed=the new daemon did not finish checking its copy there`, after `bin.part` is removed. A daemon that never says it has `verify-copy` keeps the documented fallback (the move and `copied=1`). Cost if wrong: a daemon that crashes while checking makes the copy fail where it used to install unchecked; the owner sees the sentence and tries again.
13. **The guide carries every new sentence, in the last task (Task 7).** Decision 175 puts the guide words of item 2 and C1.4 in one last commit with the protocol's `manifest` and `monitors` tests, so that `docs/plugins.md` (which D6 and A2 plan 2 also edit) changes once. The same commit also carries the guide words that Tasks 1 and 6 make true: `docs/plugins.md`'s "What a proposal shows" and the sheet's passage (fix-list 31), and one sentence in `docs/workspaces.md` for C1.5's refusal. Cost if wrong: between Tasks 1 and 7 the guide says less than the code does.
14. **Line numbers that moved.** `services.rs:992-998, 981-983` are `unencoded` and `within_read_bound`, and the branch is in `Call::http`; `services.rs:68-72, 692, 871-877` are `Rules::of_an_action`, `Masks` and `Call::http`'s doc comments; `relay.rs:543-551` is the TCP branch of `accept`; `send_masks.rs:371-389, 540-555` are the Sync rounds of `every_authenticated_read_is_masked_including_sync` and `every_request_asks_for_identity_and_strips_encoded_body_when_masked`; `plan.rs` about 376-381 is `shown_body`. `daemon_process.rs:1146` and `copy_unpack.sh` about 132 still match.

## Texts

Every sentence this plan adds that a person or a plugin reads:

| Where | Text |
| --- | --- |
| `HttpError::Denied`'s reason for a sync's encoded answer (Task 2) | `the answer to a read with a credential was encoded, so the host could not mask it` (shown as `denied: the answer to a read with a credential was encoded, so the host could not mask it`) |
| The copy's `failed=` lines (Task 6), shown as "Copying the daemon to \<runtime\> failed: \<line\>" | `the folder belongs to another account there`; `the owner of the folder cannot be told there`; `the new daemon did not finish checking its copy there` |
| The daemon's log at `debug` (Task 4) | `an action run's count of requests sent was flushed to the drive` (fields `run_id`, `sent`); `an action run's move to running was flushed to the drive` (field `run_id`) |
| The daemon's log at `warn` (Task 4) | `the state database's writer could not be set back after a flushed save, so it is closed: {e}` |
| The guides (Task 7) | as Task 7 quotes them |

## File map

| Task | Files |
| --- | --- |
| 1 | `crates/server/src/plugins/manager/actions/plan.rs`, `crates/core/src/action.rs`, `crates/core/wire-schema.json`, `crates/server/tests/fixtures/wire_golden.json`, `web/src/generated/wire.ts`, `crates/server/tests/plugin_actions.rs` |
| 2 | `crates/plugin-host/src/services.rs`, `crates/plugin-sdk/src/types.rs`, `crates/plugin-host/tests/send_masks.rs`, `crates/server/tests/compression.rs` |
| 3 | `crates/client/src/remote/relay.rs`, `crates/client/tests/relay.rs` |
| 4 | `crates/server/src/store/action_runs.rs`, `crates/server/src/store/mod.rs` (one line in `DbPools::open`), `crates/server/src/plugins/manager/actions/carry.rs`, `crates/server/tests/plugin_actions.rs` |
| 5 | `crates/smithagentsd/tests/daemon_process.rs`, `crates/server/src/api/mod.rs`, `crates/server/tests/api.rs`, `crates/client/src/remote/relay.rs` |
| 6 | `crates/client/src/remote/scripts/copy_unpack.sh`, `crates/client/tests/remote_scripts.rs`, `crates/smithagentsd/src/remote_ops.rs` |
| 7 | `docs/plugins.md`, `docs/workspaces.md`, `crates/client/tests/remote_scripts.rs` |

---

### Task 1: The sheet flags a hidden character anywhere in a plan; D3's no-record claim gets its test

Fix-list 24 and 31 together, first in the batch. **Fix-list 31 is a precondition of D7 and of any route where the owner does not type the inputs (decision 176): neither starts before this task lands.** Today `shown_body` looks for hidden characters only in the body's first 8 KiB (what it shows), and `line()` cleans a summary or a detail without raising any flag, so the app, which sees only the cleaned text, offers Approve. And nothing starts an action that applies to no record (GitHub's `create_issue`) twice, so "one at a time" for it rests on `claim_key` alone. A line break is not a hidden character in a body: a comment's or a description's body is ordinary text of several lines and stays approvable; the line-break rule (a line break counts) is for a summary or a detail only (Decision 2).

**Files:**
- Modify: `crates/server/src/plugins/manager/actions/plan.rs` (`proposal`, `shown_body`, new `shown_as_sent` and `words_hide_something`; its `mod tests`, which use the dev-dependency `smithagents-plugin-github` the crate already has)
- Modify: `crates/core/src/action.rs` (the doc comment of `PlannedRequest::hidden_characters` only)
- Regenerate: `crates/core/wire-schema.json`, `crates/server/tests/fixtures/wire_golden.json`, `web/src/generated/wire.ts` (shared with all three open branches: resolved by generating again)
- Test: `crates/server/tests/plugin_actions.rs` (the fixture's manifest and `Counting::plan`, two new tests)

**Interfaces:**
- Consumes: `smithagents_plugin_protocol::text::{hidden, keep_lines, line}` (re-exported from the SDK's `text`), `MAX_SHOWN_BODY_BYTES`, `head`.
- Produces (private to `plan.rs`):
  ```rust
  /// Whether `body` hides nothing, anywhere in it (past the first 8 KiB as
  /// well as in them): UTF-8 throughout, and no character [`hidden`] names
  /// but a line feed, a tab, or a carriage return just before a line feed.
  /// A cut is not looked at.
  fn shown_as_sent(body: &[u8]) -> bool;
  /// Whether the plan's summary or a detail holds a character [`hidden`]
  /// names (a line break included), which its one line ([`line`]) would
  /// show as a space.
  fn words_hide_something(plan: &ActionPlan) -> bool;
  /// Unchanged signature; its bool now comes from `!shown_as_sent(body)`.
  fn shown_body(body: &[u8]) -> (RequestBody, bool);
  ```

- [ ] **Step 1: Write the unit test of the body** in `plan.rs`' `mod tests`, beside `a_shown_body_says_when_showing_changed_it` (which stays as it is):

  ```rust
  #[test]
  fn a_hidden_character_anywhere_in_the_body_is_flagged() {
      // 9 KiB of `x`, then `tail`: what is shown is the first 8 KiB.
      let past = |tail: &[u8]| {
          let mut body = vec![b'x'; 9 * 1024];
          body.extend_from_slice(tail);
          body
      };
      // Plain past the cut, or ordinary lines there (a line feed, a blank
      // line, `\r\n`, a tab): cut, and not flagged.
      for tail in [&b"plain"[..], b"a\nb", b"\n\n", b"a\r\nb", b"a\tb"] {
          let (shown, changed) = shown_body(&past(tail));
          assert_eq!((shown.text.len(), changed), (8 * 1024, false), "{tail:?}");
      }
      // Past the first 8 KiB: a zero-width space, a bidirectional mark, a
      // lone carriage return, a line separator, a next-line control, and
      // bytes that are not UTF-8.
      for tail in [
          "a\u{200b}b".as_bytes(),
          "\u{202e}".as_bytes(),
          b"a\rb",
          b"a\r",
          "a\u{2028}b".as_bytes(),
          "a\u{85}b".as_bytes(),
          b"\xff\xfe",
      ] {
          let (shown, changed) = shown_body(&past(tail));
          assert!(changed, "{tail:?}");
          assert_eq!(shown.text, "x".repeat(8 * 1024), "{tail:?}: still the first 8 KiB");
      }
  }

  /// GitHub as the plugin's own tests script it, answered by the kind of
  /// address: an issue is open, a branch is at one commit, and no pull
  /// request is open.
  struct GitHubAnswers;

  impl HostApi for GitHubAnswers {
      fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
          let body = if req.url.contains("/pulls?") {
              json!([])
          } else if req.url.contains("/branches/") {
              json!({ "commit": { "sha": "0123456789abcdef0123456789abcdef01234567" } })
          } else {
              json!({ "number": 7, "state": "open" })
          };
          Ok(HttpResponse::new(
              200,
              vec![("Content-Type".to_owned(), "application/json".to_owned())],
              body.to_string().into_bytes(),
          ))
      }

      fn log(&self, _level: LogLevel, _message: &str) {}
  }

  /// A body of several lines (a blank one, a `\r\n` and a tab among them)
  /// is not flagged, in the first 8 KiB as past them; and each action the
  /// GitHub plugin ships, planned as its own tests plan it, with a comment
  /// or a description of those lines, flags nothing: Approve is offered.
  #[test]
  fn an_ordinary_plan_of_several_lines_is_not_flagged() {
      let lines = "First line.\n\nSecond line,\r\n\tindented.";
      let (shown, changed) = shown_body(lines.as_bytes());
      assert_eq!((shown.text.as_str(), changed), ("First line.\n\nSecond line,\n indented.", false));
      let issue = Item::new("github.com/octo-org/widgets#7", "Widget does not spin").with_fields(json!({
          "repository": "github.com/octo-org/widgets",
          "number": 7,
          "reference": "#7",
          "status": "open",
          "body": "an issue",
      }));
      let alpha = Item::new("github.com/octo/alpha", "octo/alpha").with_fields(json!({
          "repository": "github.com/octo/alpha",
          "default_branch": "main",
      }));
      let asked = |action: &str, resource: &str, target: Option<Item>, repo: &str, inputs: Value| {
          ActionRequest::new(action, inputs, json!({ "repositories": [repo] }))
              .with_resource(Some(resource.into()))
              .with_target(target)
      };
      for req in [
          asked("comment", "issue", Some(issue.clone()), "octo-org/widgets", json!({ "body": lines })),
          asked("set_state", "issue", Some(issue), "octo-org/widgets", json!({ "state": "completed" })),
          asked("create_issue", "issue", None, "octo/alpha", json!({
              "repository": "github.com/octo/alpha",
              "title": "Parser crashes on an empty file",
              "body": lines,
              "labels": ["bug", "parser"],
          })),
          asked("open_pull_request", "repository", Some(alpha), "octo/alpha", json!({
              "head": "feature/parser",
              "base": "main",
              "title": "Parser reads an empty file",
              "body": lines,
              "closes": "github.com/octo/alpha#7",
          })),
      ] {
          let action = req.action.clone();
          let plan = GitHub
              .plan_action(&GitHubAnswers, req)
              .unwrap_or_else(|e| panic!("{action}: {e:?}"));
          assert!(!words_hide_something(&plan), "{action}: {plan:?}");
          for request in &plan.requests {
              let to = PlannedTarget {
                  host: "api.github.com".into(),
                  path: "/".into(),
              };
              assert!(!shown_request(request, to).hidden_characters, "{action}: {request:?}");
          }
      }
  }
  ```
  Bring into `mod tests`: `serde_json::{json, Value}`, `smithagents_plugin_github::GitHub` and, from `smithagents_plugin_protocol`, `ActionRequest`, `HostApi`, `HttpError`, `HttpResponse`, `Item`, `LogLevel` and `Plugin` (for `plan_action`), beside what it imports already. If the GitHub plugin refuses one of these requests (it checks its record and inputs before it reads anything), match the record or inputs to that plugin's own test of the action (`plugins/github/tests/actions.rs`, `create_issue.rs`, `open_pull_request.rs`), never the assertion. Command actions (the `workbrokr` plugin, the `work` fixture) plan no summary, details or body; this task does not change how their arguments are shown.

- [ ] **Step 2: Write the integration tests** in `crates/server/tests/plugin_actions.rs`.
  - In `manifest`, add `"hidden-late"`, `"hidden-summary"` and `"hidden-detail"` to the list of row actions (the `for action in [...]` loop, after `"echo"`), and move `own-note` out from under the comment "Never planned: each is started only to be refused." into its own `[[actions]]` block above that comment, with a comment line `# Planned: one run at a time of an action on no record.` (TOML comment inside the raw string).
  - In `Counting::plan`, add arms before the `_ =>` arm:

    ```rust
    "own-note" => Ok(one_post("Note the plugin".into(), Vec::new(), url)),
    "hidden-late" => {
        let mut body = vec![b'x'; 9 * 1024];
        body.extend_from_slice("\u{202e}".as_bytes());
        Ok(ActionPlan::new(
            "Note a long text",
            vec![HttpRequest::post(url).with_body(Some(body))],
        ))
    }
    "hidden-summary" => Ok(ActionPlan::new(
        "Note\u{2066} it",
        vec![
            HttpRequest::post(url.clone()).with_body(Some(b"n".to_vec())),
            HttpRequest::post(url).with_body(Some(b"n".to_vec())),
        ],
    )),
    "hidden-detail" => Ok(one_post("Note it".into(), vec!["zero\u{200b}width".into()], url)),
    ```
  - Add to `Counting`'s doc comment, in its voice: "`own-note` plans one `POST` with no record; `hidden-late` plans a body whose one hidden character comes after its first 8 KiB; `hidden-summary` plans two requests under a summary with a hidden character, `hidden-detail` one under a detail with one."
  - The tests, beside `one_run_at_a_time_per_action_and_record`:

    ```rust
    /// An action that applies to no record (as GitHub's `create_issue`) is
    /// one claim of its own: a second start while the first is open is
    /// refused with nothing planned, and once it ends another may start.
    #[tokio::test]
    async fn one_run_at_a_time_of_an_action_on_no_record() {
        let fx = fixture().await;
        let mut first = fx.start("own-note", &[], json!({"text": "n"})).await.unwrap();
        let first = first.runs.remove(0);
        assert_eq!(first.state, RunState::Proposed, "{first:?}");
        let plans = fx.setup.counting.plans.load(Ordering::SeqCst);
        assert!(matches!(
            fx.start("own-note", &[], json!({"text": "again"})).await,
            Err(ManagerError::ActionInProgress)
        ));
        assert_eq!(
            fx.setup.counting.plans.load(Ordering::SeqCst),
            plans,
            "nothing was planned"
        );
        fx.manager.cancel_run(first.id).await.unwrap();
        let next = fx
            .start("own-note", &[], json!({"text": "again"}))
            .await
            .unwrap();
        fx.manager.cancel_batch(next.id).await.unwrap();
    }

    /// A hidden character the sheet would never draw is flagged before
    /// Approve is offered: in the body past its first 8 KiB, and in the
    /// summary or a detail, whose one line shows none (then every request
    /// of the plan says so).
    #[tokio::test]
    async fn a_hidden_character_anywhere_in_a_plan_is_flagged() {
        let fx = fixture().await;
        let flags = |run: &ActionRun| match &run.plan {
            Some(RunPlan::Requests { requests, .. }) => requests
                .iter()
                .map(|r| r.hidden_characters)
                .collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(flags(&fx.run_of("hidden-late", "item-1").await), [true]);
        assert_eq!(flags(&fx.run_of("hidden-summary", "item-2").await), [true, true]);
        assert_eq!(flags(&fx.run_of("hidden-detail", "item-3").await), [true]);
        // Nothing hidden anywhere: nothing flagged, a body of several
        // lines included (a blank one, `\r\n` and a tab among them).
        assert_eq!(flags(&fx.run_of("note", "item-4").await), [false]);
        let mut lines = fx
            .start("note", &["item-5"], json!({"text": "one\n\ntwo\r\n\tthree"}))
            .await
            .unwrap();
        assert_eq!(flags(&lines.runs.remove(0)), [false]);
    }
    ```
  Use the imports the file already has (`ActionRun`, `RunPlan`, `RunState`, `ManagerError`, `Ordering`, `ActionPlan`, `HttpRequest`); add any that is missing to the existing `use` lines.

- [ ] **Step 3: Run them to see them fail.** `nice -n 10 cargo test -p smithagents-server --lib plugins::manager::actions::plan` and `nice -n 10 cargo test -p smithagents-server --test plugin_actions -- a_hidden_character_anywhere one_run_at_a_time_of_an_action_on_no_record`. Expected: the unit tests do not compile (`words_hide_something` does not exist; with it stubbed to `false`, `a_hidden_character_anywhere_in_the_body_is_flagged` fails on the first flagged tail, and `an_ordinary_plan_of_several_lines_is_not_flagged` fails at its first assert: today a `\r\n` and a tab in the first 8 KiB are flagged); `a_hidden_character_anywhere_in_a_plan_is_flagged` fails on `hidden-late`. `one_run_at_a_time_of_an_action_on_no_record` passes already: it pins `claim_key`, which this task does not change (fix-list 24). So break it once, in a scratch edit that is never committed: in `ActionsState::claim` (`crates/server/src/plugins/manager/actions.rs`), make its first line `let wanted: Vec<_> = wanted.into_iter().filter(|((.., target), _)| target.is_some()).collect();` (a run on no record takes no claim), run `nice -n 10 cargo test -p smithagents-server --test plugin_actions -- one_run_at_a_time_of_an_action_on_no_record`, see it fail at the `ActionInProgress` assert, remove the line (`git diff crates/server/src/plugins/manager/actions.rs` shows nothing), and keep the failing line for the task's report.

- [ ] **Step 4: Implement.**
  - `shown_body` keeps its shown text (the first 8 KiB, read lossily, `keep_lines`) and returns `(RequestBody { text, size }, !shown_as_sent(body))`. Its doc comment: "The bool says the body may hide something, anywhere in it and not only in what is shown: bytes that are not UTF-8, or a hidden character other than a line feed, a tab or a `\r\n` ([`shown_as_sent`]). A body of several lines is ordinary and is not flagged, though its `\r\n` is shown as a line break and its tab as a space; a cut alone does not count." Drop the `Cow` match it no longer needs (and its import if nothing else uses it).
  - `shown_as_sent(body)`:

    ```rust
    fn shown_as_sent(body: &[u8]) -> bool {
        let Ok(text) = std::str::from_utf8(body) else {
            return false;
        };
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            let ordinary = match c {
                '\n' | '\t' => true,
                '\r' => chars.next_if_eq(&'\n').is_some(),
                c => !hidden(c),
            };
            if !ordinary {
                return false;
            }
        }
        true
    }
    ```
    Import `hidden` beside `keep_lines` and `line`.
  - `words_hide_something(plan)`: `std::iter::once(&plan.summary).chain(&plan.details).any(|text| text.chars().any(hidden))`.
  - In `proposal`, after the requests are shown and before `RunPlan::Requests` is built: when `words_hide_something(&plan)`, set `hidden_characters = true` on every request in `requests`, with the comment "A summary or a detail is shown as one line, which turns a hidden character into a space: the plan cannot be shown as the plugin wrote it, so each request says so, and the app offers no Approve."
  - `shown_request`'s doc comment: "`hidden_characters` says showing changed a header's value (…) or that the body holds a hidden character or bytes that are not UTF-8, anywhere ([`shown_body`]); [`proposal`] also sets it when the summary or a detail holds a hidden character."
  - `crates/core/src/action.rs`, the doc comment of `PlannedRequest::hidden_characters`, replaced whole:

    ```rust
    /// What is shown is not all of what is sent, or may hide something: a
    /// header's value (what is shown of it is not what is sent: a hidden
    /// character, white space collapsed or trimmed, or a cut); the body,
    /// which holds bytes that are not UTF-8, or a hidden character other
    /// than a line feed, a tab or a `\r\n`, anywhere in it, past its first
    /// 8 KiB too; or the plan's summary or a detail, which holds a hidden
    /// character, a line break included (then every request of the plan
    /// says so). A body of several lines does not set it, nor does a body
    /// cut at 8 KiB and nothing else: its `size` is over 8192 exactly when
    /// it was cut.
    ```

- [ ] **Step 5: Regenerate the wire files.** `nice -n 10 cargo run -p contractgen -- generate`, then `nice -n 10 cargo run -p contractgen -- check` (exit 0) and `nice -n 10 cargo test -p smithagents-core --test wire_schema`. `git diff --stat` shows the three generated files changed by the description and the hash only.

- [ ] **Step 6: Run the task's tests.** `nice -n 10 cargo test -p smithagents-server --lib plugins::manager::actions::plan` and `nice -n 10 cargo test -p smithagents-server --test plugin_actions`: all pass, `the_plan_is_shown_bounded_and_clean_with_its_headers_and_credential` unchanged. Then `nice -n 10 cargo fmt --all --check` and the lint check on `smithagents-server` and `smithagents-core`.

- [ ] **Step 7: Commit** (the coordinator runs the full check on it): `fix(server): the approval sheet flags a hidden character anywhere in a plan`, its body naming fix-list 31 as a precondition of D7 (decision 176), the no-record claim's test (fix-list 24), and the regenerated wire files (a doc comment; `PROTOCOL` unchanged).

---

### Task 2: An authenticated sync's encoded or over-bound answer is an error

Audit items 1 and 2 (code and doc comments; the guide's words are Task 7's). The code masks every authenticated answer, a sync's included (decision 175 supersedes decision 114's "a sync's answer is not masked"); but for a sync it also empties an encoded body and a body masking grew past the read bound, and hands that on as a success.

**Files:**
- Modify: `crates/plugin-host/src/services.rs` (`Call::http`, new `sync_answer`, new `encoded`, `unencoded`; the doc comments of `CallPurpose::Sync`, `Rules::of_an_action`, `MIN_MASKED_BYTES`, `Masks`, `Call::http`, `SendHandle::http`, `CallHandle::http`; its `mod tests`)
- Modify: `crates/plugin-sdk/src/types.rs` (the doc comment of `HttpError::Denied` only)
- Test: `crates/plugin-host/tests/send_masks.rs` (two Sync rounds and its module doc), `crates/server/tests/compression.rs` (the `sync_ans` round)

**Interfaces:**
- Produces (private to `services.rs`):
  ```rust
  /// The reason a sync's authenticated answer with an encoded body is refused.
  const ENCODED_ANSWER: &str =
      "the answer to a read with a credential was encoded, so the host could not mask it";
  /// A sync's answer to a request with a credential: masked, or an error,
  /// never emptied.
  fn sync_answer(answer: HttpResponse, masks: &Masks, max: usize) -> Result<HttpResponse, HttpError>;
  /// Whether `answer` has a `Content-Encoding` that is anything but
  /// `identity` (white space around it aside, in any case).
  fn encoded(answer: &HttpResponse) -> bool;
  ```
- The wire and the plugin contract do not change: `HttpError` already has `Denied` and `TooLarge`.

- [ ] **Step 1: Write the unit test** in `services.rs`' `mod tests`, beside `a_masked_body_over_the_read_bound_is_not_handed_on`:

  ```rust
  #[test]
  fn a_syncs_answer_is_masked_or_an_error_never_emptied() {
      // A 1-byte named header, as in the test above.
      let masks = Masks::of(&HeaderValue::from_static("x"), &[]);
      let max = HttpPolicy::default().max_response_bytes;
      let answer = |encoding: Option<&str>, body: Vec<u8>| {
          let mut headers = vec![("x-echo".to_owned(), "x".to_owned())];
          headers.extend(encoding.map(|e| ("content-encoding".to_owned(), e.to_owned())));
          HttpResponse::new(200, headers, body)
      };
      // Plain and within the bound: masked, body and headers.
      let given = sync_answer(answer(None, b"a x b".to_vec()), &masks, max).unwrap();
      assert_eq!(given.body, b"a [secret] b");
      assert_eq!(given.header("x-echo"), Some("[secret]"));
      // An encoded body: an error naming no header value.
      for enc in ["gzip", "zstd", "identity, gzip", ""] {
          assert_eq!(
              sync_answer(answer(Some(enc), b"\x1f\x8b".to_vec()), &masks, max),
              Err(denied(ENCODED_ANSWER)),
              "{enc:?}"
          );
      }
      // An encoded answer with no body has nothing to mask: handed on.
      let given = sync_answer(answer(Some("gzip"), Vec::new()), &masks, max).unwrap();
      assert_eq!(given.header("x-echo"), Some("[secret]"));
      // Grown past the read bound by masking: too large, never an empty page.
      assert_eq!(
          sync_answer(answer(None, b"x-".repeat(max / 2)), &masks, max),
          Err(HttpError::TooLarge)
      );
  }
  ```

- [ ] **Step 2: Change the integration tests' Sync rounds.** In `crates/plugin-host/tests/send_masks.rs` add, near the other test constants, `const ENCODED: &str = "the answer to a read with a credential was encoded, so the host could not mask it";`.
  - In `every_authenticated_read_is_masked_including_sync`, the encoded loop: take `let answer = call.http(encoded).await;`; when `purpose == CallPurpose::Sync`, `assert_eq!(answer, Err(denied(ENCODED)), "{enc}");` and `continue;` (comment: "A sync is never handed an emptied page: an error instead."); otherwise `let answer = answer.unwrap();` and the asserts as they are. Change the loop's comment to "Answers that say they are encoded: for a plan and a completion, headers masked and no body; for a sync, an error."
  - In `every_request_asks_for_identity_and_strips_encoded_body_when_masked`, the last round: `let answer = services.begin_call(CallPurpose::Sync).http(get).await;`, keep the `accept-encoding` assert, then `assert_eq!(answer, Err(denied(ENCODED)));` in place of the body and echo asserts; its comment: "A sync with auth also asks for identity, and an encoded answer is an error, not an empty page."
  - In `crates/server/tests/compression.rs`' `plugin_host_survives_cargo_feature_unification_with_client`, the `sync_ans` round: drop the `.unwrap()` after its `.await`, and **remove the three asserts that follow it** (`assert!(sync_ans.body.is_empty(), …)`, `assert_eq!(sync_ans.header("content-encoding"), Some(enc))` and `assert_eq!(sync_ans.header("x-echo"), Some("[secret]"))`), replacing them with the one `assert_eq!(sync_ans, Err(HttpError::Denied { reason: "the answer to a read with a credential was encoded, so the host could not mask it".into() }), "sync {enc}");` (`HttpError` comes in through `smithagents_plugin_protocol`'s `pub use smithagents_plugin_sdk::*`: add it to that `use` line), with the comment "A sync's encoded answer is an error: the host cannot mask it, and an empty body would read as an empty page."
  - `send_masks.rs`' module doc: its first paragraph's last sentence, "A sync's answer is handed on as it came.", becomes "A sync's answer to a request with a credential is masked too, and one whose body came encoded is an error." (Task 7's check reads only `docs/plugins.md`, so this one is checked here: `grep -n "handed on as it came" crates/plugin-host/tests/send_masks.rs` finds nothing.)

- [ ] **Step 3: Run them to see them fail.** `nice -n 10 cargo test -p smithagents-plugin-host --lib services` (fails to compile: `sync_answer` and `ENCODED_ANSWER` do not exist), `nice -n 10 cargo test -p smithagents-plugin-host --test send_masks` (the Sync rounds get `Ok`).

- [ ] **Step 4: Implement.**
  - `encoded` is the test `unencoded` makes today, moved out; `unencoded` calls it.
  - `sync_answer`: `if encoded(&answer) && !answer.body.is_empty() { return Err(denied(ENCODED_ANSWER)); }`; `let masked = masks.applied(answer);` `if masked.body.len() > max { return Err(HttpError::TooLarge); }` `Ok(masked)`. Its doc comment: "A body in an encoding is [`HttpError::Denied`] with [`ENCODED_ANSWER`], since the masks cannot see inside it; a body masking made longer than `max` is [`HttpError::TooLarge`]. Either, handed on emptied, would read as a page with nothing on it, and a plugin that ends its listing on it would have the host remove that resource's records. An encoded answer with no body (a `HEAD`'s, a 304) has nothing to mask and is handed on, its headers masked."
  - In `Call::http`, the branch after the send becomes:

    ```rust
    if req.auth.is_some() || self.rules.of_an_action() {
        let max = policy.max_response_bytes;
        if self.rules == Rules::Call(CallPurpose::Sync) {
            return sync_answer(answer, &masks, max);
        }
        Ok(within_read_bound(masks.applied(unencoded(answer)), max))
    } else {
        Ok(within_read_bound(answer, policy.max_response_bytes))
    }
    ```
  - The doc comments say what the code does, in their voice:
    - `CallPurpose::Sync`: "Reading for a sync: GET and HEAD only. An answer to a request with a credential is masked, as an action's is."
    - `Rules::of_an_action`: "Whether the request is made during an action: the daemon's send, or a plugin's own read while it plans an action or reads its answers. Every answer the host hands on during an action is masked, and so is a sync's answer to a request with a credential ([`Call::http`])."
    - `MIN_MASKED_BYTES`: "…which masking would blank in an answer the plugin reads (a listing, or what its completion reads)…", in place of "in the answer the plugin's completion reads".
    - `Masks`: "What the host replaces in an answer to a request with a credential, and in every answer during an action ([`Call::http`])…" in place of "during an action (…)".
    - `Call::http`: the last paragraph becomes "Every request goes with `Accept-Encoding: identity` (a plugin may set none: [`HostServices::check`]). An answer during an action ([`Rules::of_an_action`]), and any answer to a request with a credential, is masked ([`Masks`]) before anything else is given it. During an action an encoded body is dropped ([`unencoded`]) and a body masking took over the read bound is dropped ([`within_read_bound`]), the headers kept; a sync is never handed an emptied answer: either is an error ([`sync_answer`]). A sync's answer to a request without a credential is handed on as it came."
    - `SendHandle::http`'s "What it leaves open" list: the bullet "a sync's answer is not masked ([`CallHandle::http`] says why); a plan's and a completion's own reads are, as this send is;" is removed.
    - `CallHandle::http`: "The one rule for what comes back: every answer the host hands a plugin during an action is masked, and so is a sync's answer to a request with a credential." The first bullet stays; the second becomes: "A sync's request asks for `identity` as every request does. Its answer, when the request carries a credential, is masked the same way, so a listing never holds the credential either; but a sync is never handed an emptied answer: one whose body is encoded is [`HttpError::Denied`] (`the answer to a read with a credential was encoded, so the host could not mask it`), and one whose body masking made longer than the read bound is [`HttpError::TooLarge`]. A short named header, masked at any length, blanks that text wherever it occurs in a listing too. A sync's answer to a request without a credential is handed on as it came."
  - `crates/plugin-sdk/src/types.rs`, `HttpError::Denied`'s doc comment gains a sentence: "During a sync it is also what an answer to a read with a credential is when its body came encoded, which the host cannot mask; the reason says so and never holds a header's value."

- [ ] **Step 5: Run the task's tests.** `nice -n 10 cargo test -p smithagents-plugin-host --lib services`, `nice -n 10 cargo test -p smithagents-plugin-host --test send_masks`, `nice -n 10 cargo test -p smithagents-server --test compression`: all pass, `an_encoded_answer_keeps_its_headers_and_no_body` and `a_masked_body_over_the_read_bound_is_not_handed_on` unchanged. Then `nice -n 10 cargo fmt --all --check` and the lint check on `smithagents-plugin-host`, `smithagents-plugin-sdk` and `smithagents-server`.

- [ ] **Step 6: Commit** (the coordinator runs the full check on it): `fix(plugin-host): an authenticated sync never gets an emptied answer as success`, its body saying that the doc comments now say every authenticated answer is masked (decision 175 supersedes decision 114's sync clause) and that actions keep their rule.

---

### Task 3: The relay's places go only to connections its token gate admits

Audit item 3. `accept` takes one of `held`'s 128 places at the TCP accept, before `admit_tcp` reads the head and checks the token, so any local process can hold all of them by connecting and saying nothing, and the app's own socket connections to its remote runtime are then closed at accept. And `peek_http_head` waits for more of a head by sleeping 2 ms.

**Files:**
- Modify: `crates/client/src/remote/relay.rs` (`accept`, `admit_tcp`, `peek_http_head` renamed `read_http_head`, `admit`, `admit_stream`, `carry`, `pipe`, `LocalStream::disconnected`; the constants)
- Test: `crates/client/tests/relay.rs`

**Interfaces:**
- Produces (private):
  ```rust
  /// Maximum HTTP request head read by the loopback TCP token gate.
  const HEAD_READ_LIMIT: usize = 16 * 1024;           // was HEAD_PEEK_LIMIT
  /// Maximum time waited for a whole HTTP request head on TCP accept.
  const HEAD_READ_TIMEOUT: Duration = Duration::from_secs(5); // was HEAD_PEEK_TIMEOUT
  /// TCP connections whose head is being read at once. A connection holds
  /// one of these until the gate decides, never one of the relay's places
  /// ([`RelayLimits::held`]); one beyond them is closed at accept.
  const MAX_TCP_HEADS: usize = 32;
  /// Reads a loopback TCP connection's request head: every byte read (the
  /// head and what came after it in the same reads) and the head's length.
  async fn read_http_head(stream: &mut TcpStream) -> Option<(Vec<u8>, usize)>;
  async fn admit_tcp(local: TcpStream, route: Route, waiting: Arc<Semaphore>, shared: Arc<Shared>,
                     held: Arc<Semaphore>, reading: OwnedSemaphorePermit);
  async fn admit_stream(local: LocalStream, first: Vec<u8>, route: Route, waiting: &Arc<Semaphore>,
                        turn_limit: Duration, user: u32, held: OwnedSemaphorePermit);
  async fn carry(local: LocalStream, first: Vec<u8>, route: Route, _turn: Option<OwnedSemaphorePermit>,
                 user: u32, _held: OwnedSemaphorePermit);
  async fn pipe(local: LocalStream, first: Vec<u8>, upstream: impl AsyncRead + AsyncWrite + Unpin,
                cancel: watch::Receiver<bool>);
  ```
- `RelayLimits`, its defaults and `the_relays_limits_are_the_designs` do not change.

- [ ] **Step 1: Write the tests** in `crates/client/tests/relay.rs`, after `tcp_gate_rejects_missing_or_wrong_token_without_dialing_upstream`:

  ```rust
  /// Strangers on the TCP port hold none of the relay's places while their
  /// head is read: a head without the token after them is answered, the
  /// app's own socket connections are carried, and so is a token holder
  /// whose head comes in two writes, with every byte it sent.
  #[tokio::test]
  async fn strangers_on_the_tcp_port_hold_no_place_of_the_relays() {
      let forward = PlainServer::start().await;
      let relay = relay_to(
          Upstream::Plain {
              socket: forward.socket.clone(),
          },
          RelayLimits {
              held: 3,
              ..RelayLimits::default()
          },
      )
      .await;
      // More strangers than there are places, saying nothing.
      let mut strangers = Vec::new();
      for _ in 0..8 {
          strangers.push(TcpStream::connect(("127.0.0.1", relay.port())).await.unwrap());
      }
      // The listener hands connections over in order: this one is read
      // after the eight, and answered.
      let mut asked =
          sends_tcp(&relay, b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").await;
      let (status, _, _) = read_response(&mut asked).await;
      assert_eq!(status, 401);
      let _one = carried(&relay, b'1').await;
      let _two = carried(&relay, b'2').await;
      // A token holder's head in two writes: read whole, then every byte
      // read goes upstream first (the upstream echoes).
      let head = request_with_token(test_token().expose());
      let (start, rest) = head.split_at(16);
      let mut holder = TcpStream::connect(("127.0.0.1", relay.port())).await.unwrap();
      holder.write_all(start.as_bytes()).await.unwrap();
      tokio::time::sleep(Duration::from_millis(50)).await;
      holder.write_all(rest.as_bytes()).await.unwrap();
      let mut back = vec![0u8; head.len()];
      within("the head echoed back", holder.read_exact(&mut back))
          .await
          .unwrap();
      assert_eq!(back, head.as_bytes());
      assert_eq!(forward.open.load(Ordering::SeqCst), 3);
      drop(strangers);
  }

  /// At most 32 heads are read at once: a TCP connection beyond them is
  /// closed at accept, unread, and once the strangers go a head is read
  /// again.
  #[tokio::test]
  async fn a_tcp_connection_beyond_the_heads_being_read_is_closed_at_accept() {
      let forward = PlainServer::start().await;
      let relay = relay_to(
          Upstream::Plain {
              socket: forward.socket.clone(),
          },
          RelayLimits::default(),
      )
      .await;
      let unauthorized = b"GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
      let mut strangers = Vec::new();
      for _ in 0..32 {
          strangers.push(TcpStream::connect(("127.0.0.1", relay.port())).await.unwrap());
      }
      let mut one_too_many = TcpStream::connect(("127.0.0.1", relay.port())).await.unwrap();
      // It may be closed before this write: that is the point.
      let _ = one_too_many.write_all(unauthorized).await;
      assert_closed(&mut one_too_many).await;
      drop(strangers);
      within("a head read again", async {
          loop {
              let mut next = TcpStream::connect(("127.0.0.1", relay.port())).await.unwrap();
              let _ = next.write_all(unauthorized).await;
              let mut status = [0u8; 12];
              if next.read_exact(&mut status).await.is_ok() {
                  assert_eq!(&status, b"HTTP/1.1 401");
                  return;
              }
              tokio::time::sleep(Duration::from_millis(10)).await;
          }
      })
      .await;
  }
  ```

- [ ] **Step 2: Run them to see them fail.** `nice -n 10 cargo test -p smithagents-client --test relay -- strangers_on_the_tcp_port a_tcp_connection_beyond`. Expected: the first fails at `read_response` (the ninth connection is closed at accept: the strangers hold all three places); the second fails in `assert_closed` (a 401 comes back: nothing bounds the heads).

- [ ] **Step 3: Implement.**
  - Rename the two constants (`HEAD_PEEK_LIMIT`, `HEAD_PEEK_TIMEOUT`) as the Interfaces say and add `MAX_TCP_HEADS`.
  - `read_http_head` replaces `peek_http_head`: a deadline `HEAD_READ_TIMEOUT` from its start; a `Vec<u8>` of what was read; each turn reads with `tokio::time::timeout_at(deadline, stream.read(&mut buf[..want]))` into a 4 KiB buffer, `want` being the smaller of 4096 and what is left of `HEAD_READ_LIMIT`, so that nothing past the limit is read; a read of 0, an error or the deadline is `None`; after each read it looks for `\r\n\r\n` from three bytes before the new ones, and returns `Some((read, end + 4))` when found; a full `HEAD_READ_LIMIT` with no head is `None`. Its doc comment: "Each read waits for the socket to be readable: nothing polls." No `tokio::time::sleep` is left in it.
  - `accept`: a `heads` semaphore of `MAX_TCP_HEADS` beside `held` and `waiting`. The TCP branch takes `heads`, not `held`: `if let (Some(route), Ok(reading)) = (route, Arc::clone(&heads).try_acquire_owned())`, and spawns `admit_tcp(local, route, waiting, shared, Arc::clone(&held), reading)`. With no route, or no free head, the connection is dropped (closed) at accept, as before. The Unix branch is unchanged (`held` at accept, after `accepted_by`).
  - `admit_tcp`: reads with `read_http_head` (the `select!` with the route's cancel stays), classifies `&read[..head_len]` with `classify_tcp_head` (unchanged), and answers `CorsPreflightAllowed`, `CorsPreflightForbidden` and `Unauthorized` as today. On `Authorized`: `drop(reading);` then `let Ok(place) = held.try_acquire_owned() else { return; };` (comment: "A place is taken only now, once the token is known: a stranger never holds one. None free: closed, as a connection at accept was."), then `admit_stream(LocalStream::Tcp(local), read, route, &waiting, shared.limits.turn, shared.user, place)`.
  - `admit` (the Unix road) passes `Vec::new()` as `first`. `admit_stream` and `carry` pass `first` on. `carry` calls `pipe` in three places, and each passes `first`: the warm TLS connection (`route.take_warm()`), a new TLS connection (`connect_pinned_with`), and the plain one (`connect_plain`); only one of them runs, so moving `first` into each compiles. `pipe` writes it upstream before copying: the `up` future becomes `if to_upstream.write_all(&first).await.is_ok() { let _ = tokio::io::copy(&mut from_local, &mut to_upstream).await; }` then the `CLOSE_LIMIT` shutdown as today. Its doc comment gains: "`first`, the bytes the token gate read off a TCP connection, goes upstream before anything else."
  - `LocalStream::disconnected`, the TCP arm becomes `let _ = tcp.ready(Interest::ERROR).await;` with the comment "The gate read this connection's head, so its request is held here: only a reset or an error ends the wait, and a client that half-closed while it awaits its answer is not taken for gone (as before, when the head was still buffered)." Its doc comment: "Resolves once the local peer has gone (a reset or an error; for a socket, also a closed read end)."

- [ ] **Step 4: Run the task's tests.** `nice -n 10 cargo test -p smithagents-client --lib remote::relay` and `nice -n 10 cargo test -p smithagents-client --test relay`: all pass, the existing 128-place tests and `queued_peer_disconnect_while_waiting_releases_permit_without_upstream_dial` unchanged. Then `nice -n 10 cargo fmt --all --check` and the lint check on `smithagents-client`.

- [ ] **Step 5: Commit** (the coordinator runs the full check on it): `fix(client): the relay's places go only to connections its token gate admits`.

---

### Task 4: The saves before an action's send are flushed to the drive

Audit item 4. The state database runs WAL with `synchronous = NORMAL`, which can lose commits on an operating-system crash or a power loss: a run whose request was sent can then read "nothing was sent", or return to awaiting approval and be sent twice. Only the saves that precede a send are made durable (Decision 6 above: the mechanism, the documentation that one flush covers the earlier commits, the measurement, and the command's mark). Everything else keeps `NORMAL`, and the test pinning `synchronous == 1` stays.

**Files:**
- Modify: `crates/server/src/store/action_runs.rs` (new `Store::save_action_run_flushed`, `FLUSHED`, `NOT_FLUSHED`, `set_all`; its `mod tests`)
- Modify: `crates/server/src/store/mod.rs` (one line in `DbPools::open`'s `writer_opts`, and its comment; nothing else. Shared with B4, whose hunks are in imports and tests, and D6, whose hunk is in its tests: both far from `writer_opts`, so the merge stays mechanical)
- Modify: `crates/server/src/plugins/manager/actions/carry.rs` (`start_running`, `save_and_announce`, its other three callers, `Run::note_sending`, new `Durability`)
- Test: `crates/server/tests/plugin_actions.rs` (not `plugin_e2e.rs`)

**Interfaces:**
- Produces:
  ```rust
  impl Store {
      /// [`Self::save_action_run`], on the drive before it returns.
      ///
      /// # Errors
      ///
      /// As [`Self::save_action_run`]; [`StoreError::Sqlx`] when the writer
      /// cannot be had or switched, and then nothing was saved.
      pub async fn save_action_run_flushed(&self, run: &RunRecord) -> Result<(), StoreError>;
  }
  // private to action_runs.rs
  const FLUSHED: [&str; 2] = ["PRAGMA synchronous = FULL", "PRAGMA fullfsync = ON"];
  const NOT_FLUSHED: [&str; 2] = ["PRAGMA synchronous = NORMAL", "PRAGMA fullfsync = OFF"];
  // `&'static str`: sqlx 0.9.1's `query()` takes `impl SqlSafeStr`, which
  // only a `&'static str` (of the plain string types) implements.
  async fn set_all(conn: &mut SqliteConnection, pragmas: [&'static str; 2]) -> Result<(), sqlx::Error>;
  // store/mod.rs, DbPools::open's writer_opts, beside `wal_autocheckpoint`:
  //     .pragma("checkpoint_fullfsync", "ON")
  // private to carry.rs
  #[derive(Clone, Copy, PartialEq, Eq)]
  enum Durability { Normal, Flushed }
  async fn save_and_announce(inner: &Inner, record: &RunRecord, durability: Durability) -> bool;
  ```

- [ ] **Step 1: Write the store's tests** in `action_runs.rs`' `mod tests` (on a file, since an in-memory database does not sync):

  ```rust
  /// A store on a file of its own folder.
  async fn on_disk() -> (tempfile::TempDir, Store) {
      let dir = tempfile::tempdir().unwrap();
      let store = Store::open(&dir.path().join("state.db")).await.unwrap();
      (dir, store)
  }

  /// `PRAGMA synchronous`, `PRAGMA fullfsync` and `PRAGMA
  /// checkpoint_fullfsync` as `conn` has them.
  async fn safety(conn: &mut sqlx::SqliteConnection) -> (i64, i64, i64) {
      let mut read = Vec::new();
      for pragma in [
          "PRAGMA synchronous",
          "PRAGMA fullfsync",
          "PRAGMA checkpoint_fullfsync",
      ] {
          let value: i64 = sqlx::query_scalar(pragma)
              .fetch_one(&mut *conn)
              .await
              .unwrap();
          read.push(value);
      }
      (read[0], read[1], read[2])
  }

  /// The writers sync a checkpoint fully (`checkpoint_fullfsync`, both the
  /// state's and the cache's), and a flushed save switches the state's
  /// writer to `FULL` and `fullfsync` and back.
  #[tokio::test]
  async fn the_flushed_pragmas_are_full_and_fullfsync_and_set_back() {
      let (_dir, store) = on_disk().await;
      let mut cache = store.cache.writer().acquire().await.unwrap();
      assert_eq!(safety(&mut cache).await, (1, 0, 1), "the cache's writer: NORMAL, OFF, ON");
      drop(cache);
      let mut conn = store.state.writer().acquire().await.unwrap();
      assert_eq!(safety(&mut conn).await, (1, 0, 1), "the store's own: NORMAL, OFF, ON");
      set_all(&mut conn, FLUSHED).await.unwrap();
      assert_eq!(safety(&mut conn).await, (2, 1, 1), "FULL, ON, ON");
      set_all(&mut conn, NOT_FLUSHED).await.unwrap();
      assert_eq!(safety(&mut conn).await, (1, 0, 1));
  }

  #[tokio::test]
  async fn a_flushed_save_is_saved_and_leaves_the_writer_as_the_store_set_it() {
      let (_dir, store) = on_disk().await;
      let run = record("fixture", RunState::Proposed, at(1));
      store
          .insert_action_runs(std::slice::from_ref(&run))
          .await
          .unwrap();
      let mut sent = run.clone();
      sent.run.state = RunState::Running;
      sent.run.requests_sent = 1;
      store.save_action_run_flushed(&sent).await.unwrap();
      assert_eq!(store.action_run(run.run.id).await.unwrap(), Some(sent));
      let mut conn = store.state.writer().acquire().await.unwrap();
      assert_eq!(safety(&mut conn).await, (1, 0, 1));
      drop(conn);
      // A run with no row: a conflict, as for `save_action_run`, and the
      // writer is set back all the same.
      let unknown = record("fixture", RunState::Proposed, at(2));
      assert!(matches!(
          store.save_action_run_flushed(&unknown).await,
          Err(StoreError::Conflict(_))
      ));
      let mut conn = store.state.writer().acquire().await.unwrap();
      assert_eq!(safety(&mut conn).await, (1, 0, 1));
  }
  ```
  (`RunRecord` is `PartialEq`; the module's tests already compare `store.action_run(id)` with `Some(record)` this way. Add `SqliteConnection` to the module's `use sqlx::sqlite::…` line.)

- [ ] **Step 2: Write the manager's test** in `crates/server/tests/plugin_actions.rs`, after `a_request_that_got_no_answer_may_have_reached_the_service`:

  ```rust
  /// A power loss cannot undo the save made before a request is handed
  /// over, nor a command's move to running: each is flushed to the drive,
  /// and the log says so by the run's id (at debug). Nothing else is.
  #[tokio::test]
  async fn the_saves_before_a_request_or_a_command_are_flushed_to_the_drive() {
      let flushed = |id: ActionRunId| {
          logged()
              .lines()
              .filter(|l| l.contains(&id.to_string()) && l.contains("flushed to the drive"))
              .count()
      };
      // Two requests: one flush before each.
      let fx = fixture().await;
      let two = carried_with(&fx, "two-notes", "item-4", "two").await;
      assert_eq!(two.requests_sent, 2, "{two:?}");
      assert_eq!(flushed(two.id), 2);
      // Cancelled before it was approved: nothing sent, nothing flushed.
      let cancelled = fx.run_of("note", "item-1").await;
      fx.manager.cancel_run(cancelled.id).await.unwrap();
      assert_eq!(flushed(cancelled.id), 0);
      // A command: its move to running, once.
      let w = work().await;
      w.records(vec![effort("effort-1", "alpha", None, &w.project())])
          .await;
      let ran = w.carried("finish", "effort-1", json!({})).await;
      assert_eq!(ran.state, RunState::Done, "{ran:?}");
      assert_eq!(flushed(ran.id), 1);
  }
  ```

- [ ] **Step 3: Run them to see them fail.** `nice -n 10 cargo test -p smithagents-server --lib store::action_runs` (fails to compile: `save_action_run_flushed`, `set_all`, `FLUSHED` do not exist; with them stubbed, `the_flushed_pragmas_are_full_and_fullfsync_and_set_back` fails at its first assert, `checkpoint_fullfsync` reading 0) and `nice -n 10 cargo test -p smithagents-server --test plugin_actions -- the_saves_before_a_request` (no line says "flushed to the drive").

- [ ] **Step 4: Implement the store's save** in `action_runs.rs`, after `save_action_run`, and the checkpoint's sync in `store/mod.rs`:
  - `DbPools::open`, `writer_opts`: add `.pragma("checkpoint_fullfsync", "ON")` right after `.pragma("wal_autocheckpoint", "1000")`, with the comment "A checkpoint syncs the database file with `F_FULLFSYNC` on macOS (a plain `fsync` there may leave it in the drive's cache): once the WAL starts again, a save flushed to the drive ([`Store::save_action_run_flushed`]) rests on that sync. Checkpoints are rare (every 1000 pages), so it costs one full flush each." One `writer_opts` serves both writers `DbPools::open` makes (the state's and the cache's); the readers are `read_only` and never checkpoint. `fullfsync` stays off there: SQLite reads `checkpoint_fullfsync` only while `fullfsync` is off, and when a flushed save turns `fullfsync` on, every sync is full anyway.
  - `set_all(conn, pragmas: [&'static str; 2])` runs each of the two statements on `conn`, in order (`sqlx::query(pragma).execute(&mut *conn)`: `query()` takes `impl SqlSafeStr`, which a `&'static str` is).
  - `save_action_run_flushed(run)`: `let row = Columns::of(run)?;` `let mut writer = self.state.writer().acquire().await?;` `let saved = match set_all(&mut writer, FLUSHED).await { Ok(()) => update(&mut *writer, row).await, Err(e) => Err(e.into()) };` then `if let Err(e) = set_all(&mut writer, NOT_FLUSHED).await { writer.close_on_drop(); tracing::warn!("the state database's writer could not be set back after a flushed save, so it is closed: {e}"); }` and return `saved`.
  - Its doc comment: "[`Self::save_action_run`], on the drive before it returns. The one writer connection commits it under `PRAGMA synchronous = FULL` and `PRAGMA fullfsync = ON`, so SQLite syncs the WAL at this commit (on macOS with `F_FULLFSYNC`, which also flushes the drive's cache); then both are set back to the store's own, `NORMAL` and `OFF` ([`DbPools::open`]). The WAL is appended to in order and a sync covers all of it, so every commit before this one is on the drive with it (a run's approval and its move to running); and a later checkpoint that copies it into the database file syncs that file fully too (`checkpoint_fullfsync`, set by [`DbPools::open`]). A writer that cannot be set back is closed rather than handed out again, so that no later write pays for a flush; the save stands. For the saves before a send or a command's start only: every other write keeps `NORMAL`."
  - The comment above `FLUSHED`: "The statements a flushed save is committed under, and those that set the writer back as `DbPools::open` made it. SQLite refuses to change the safety level inside a transaction, so each runs on its own, around an `UPDATE` that commits by itself."

- [ ] **Step 5: Use it in the carry** (`carry.rs`):
  - `Durability`, with doc comments: `Normal`, "the state database's own rule: on the drive by the next checkpoint"; `Flushed`, "on the drive before the save returns ([`Store::save_action_run_flushed`]): a save that precedes a send or a command's start".
  - `save_and_announce` takes `durability` and saves with `save_action_run` or `save_action_run_flushed`; after a flushed save that succeeded it logs `tracing::debug!(run_id = %run.id, "an action run's move to running was flushed to the drive")`; the rest (its info line, the event, the error lines) is as today. Its doc comment gains "`durability` says whether the save is flushed to the drive first."
  - `start_running`: the cancelled save passes `Durability::Normal`; the move to running passes `Durability::Flushed` when `matches!(record.plan, Some(PlanToSend::Command { .. }))`, else `Durability::Normal`, with the comment "A command's move to running is its only mark before it runs: flushed, so that a power loss cannot make a command that ran read `nothing was run`. A plan of requests is flushed before its first request instead ([`Run::note_sending`]), which covers this save too." `Run::conflict` and `Run::finish` pass `Durability::Normal`.
  - `Run::note_sending` saves with `save_action_run_flushed` and, when it succeeded, logs `tracing::debug!(run_id = %run.id, sent = n, "an action run's count of requests sent was flushed to the drive")`. Its error line is as today. Its doc comment (or a new one) says: "Saves the count of requests sent, flushed to the drive, before request `n` is handed over: after a power loss the run reads `up to n of m` rather than `nothing was sent`."
  - `start_running`'s doc comment gains: "A command's move to running is flushed to the drive ([`Durability::Flushed`])."

- [ ] **Step 6: Run the task's tests.** `nice -n 10 cargo test -p smithagents-server --lib store::`, `nice -n 10 cargo test -p smithagents-server --lib plugins::manager::actions` and `nice -n 10 cargo test -p smithagents-server --test plugin_actions`: all pass, the store's `synchronous == 1` test unchanged. `git diff --stat crates/server/src/store/mod.rs` shows two or three lines, all in `writer_opts`. Then `nice -n 10 cargo fmt --all --check` and the lint check on `smithagents-server`.

- [ ] **Step 7: Commit** (the coordinator runs the full check on it): `fix(server): the saves before an action's send are flushed to the drive`, its body stating the mechanism, `checkpoint_fullfsync = ON` on both writers (so a later checkpoint cannot be the plain-`fsync` step a flushed commit rests on; one full flush a checkpoint), the documentation quoted in Decision 6 (one flush covers the earlier commits), the measured cost (5.7 to 14 ms a flush here, at most ten a run of requests, one a command), and that every other write keeps `NORMAL`.

---

### Task 5: The log test sends a query token; the `tauri` origins go

Audit items 5 and 5b. `/v1/events` takes the token in its query (browsers cannot set a header on a WebSocket upgrade), and nothing pins that it never reaches the log: extend the existing log test rather than add one (B4 and A2 plan 2 add tests in that file). The three `tauri` origins are in no spec and used by nothing.

**Files:**
- Test: `crates/smithagentsd/tests/daemon_process.rs` (`the_token_and_the_fingerprint_are_not_in_the_daemons_log` only; shared with A2 plan 2 and B4, which add tests elsewhere in the file)
- Modify: `crates/server/src/api/mod.rs` (`is_loopback_or_app_origin` only; shared with all three branches, whose changes are imports and routes)
- Test: `crates/server/tests/api.rs` (`cors_allows_loopback_and_app_origins_and_excludes_evil_origin` only; shared with A2 plan 2 and B4, which add tests elsewhere)
- Modify: `crates/client/src/remote/relay.rs` (`is_loopback_or_app_origin` and `tcp_gate_allows_loopback_and_app_preflight_and_rejects_untrusted_origins`)

**Interfaces:** none new; the origin lists shrink.

- [ ] **Step 1: Extend the log test.** In `the_token_and_the_fingerprint_are_not_in_the_daemons_log`, after the HTTPS health request and before the log is read:

  ```rust
  // The event stream's token in its query, as a browser sends it: taken
  // over the loopback port, and a wrong one refused over either port.
  let wrong = "7e57".repeat(16);
  let url = format!("ws://127.0.0.1:{}/v1/events?token={token}", info.port);
  let (ws, _) = tokio::time::timeout(PATIENCE, tokio_tungstenite::connect_async(url))
      .await
      .expect("the WebSocket did not open")
      .unwrap();
  drop(ws);
  let url = format!("ws://127.0.0.1:{}/v1/events?token={wrong}", info.port);
  assert!(tokio::time::timeout(PATIENCE, tokio_tungstenite::connect_async(url))
      .await
      .expect("no answer to a wrong token")
      .is_err());
  let (status, _) = https_get(
      tls.port,
      &tls.fingerprint,
      &format!("/v1/events?token={wrong}"),
      None,
  )
  .await;
  assert_eq!(status, 401);
  ```
  and with the log's asserts: `assert!(!log.contains(&wrong), "a token sent in a query is in the daemon's log");` (the real token's own assert, `!log.contains(token)`, now covers it sent in a query too). The log is read after these requests, as today.

- [ ] **Step 2: Name the `tauri` origins as refused in both tests.**
  - `crates/server/tests/api.rs`, `cors_allows_loopback_and_app_origins_and_excludes_evil_origin`: after the `evil_req` asserts, the same request and asserts for each of `tauri://localhost`, `http://tauri.localhost` and `https://tauri.localhost` (status 200, no `access-control-allow-origin`), in a `for` loop with the comment "In no spec and used by nothing: a future host adds its own origin in its own plan."
  - `relay.rs`, `tcp_gate_allows_loopback_and_app_preflight_and_rejects_untrusted_origins`: `"tauri://localhost"` moves from the allowed list to the rejected one, with `"http://tauri.localhost"` and `"https://tauri.localhost"`.

- [ ] **Step 3: Run them to see them fail.** `nice -n 10 cargo test -p smithagents-server --test api -- cors_allows_loopback_and_app_origins_and_excludes_evil_origin` and `nice -n 10 cargo test -p smithagents-client --lib remote::relay -- tcp_gate_allows`: both fail on `tauri://localhost`. `nice -n 10 cargo test -p smithagentsd --test daemon_process -- the_token_and_the_fingerprint_are_not_in_the_daemons_log` passes already (nothing logs a URI today; this pins it). So break it once, in a scratch edit that is never committed: make the first line of `authenticate` (`crates/server/src/api/auth.rs`) `tracing::warn!("asked for {}", req.uri());`, run that test again, see it fail on `the token is in the daemon's log` (the right token, sent in the `/v1/events` query), remove the line (`git diff crates/server/src/api/auth.rs` shows nothing), and keep the failing line for the task's report.

- [ ] **Step 4: Implement.** In both `is_loopback_or_app_origin`, the exact list is `smithagents://app` alone: the three `tauri` comparisons go. Nothing else in either function changes.

- [ ] **Step 5: Run the task's tests** (the three commands of Step 3): all pass. Then `nice -n 10 cargo fmt --all --check` and the lint check on `smithagentsd`, `smithagents-server` and `smithagents-client`.

- [ ] **Step 6: Commit** (the coordinator runs the full check on it): `test(daemon): no query token reaches the daemon's log; the tauri origins leave the CORS lists`.

---

### Task 6: The remote copy fails closed, refuses another account's folder, and waits on an unwritten lock

Set C items 6 to 9 (C1.2, C1.5, C1.4, C1.3). `copy_unpack.sh` stays one line without `'`, `\` or `!` (Global Constraints).

**Files:**
- Modify: `crates/client/src/remote/scripts/copy_unpack.sh` (the header's variable table; the home's `[ -d "$h" ]` branch; the control lock's loop; the `verify-copy` branch)
- Test: `crates/client/tests/remote_scripts.rs` (three new tests)
- Modify: `crates/smithagentsd/src/remote_ops.rs` (`clean_if_stale_lock_dir`, new `lock_dir_is_old`; a test in its `mod tests`, placed right after `empty_home_refuses_tilde_expansion`, away from B4's edit of `wrapper_flags_before_subcommand_are_skipped` and of `WRAPPER_FLAGS`)

**Interfaces:**
- The copy's answers: three new `failed=` lines (Texts); everything else as today.
- Produces (private to `remote_ops.rs`):
  ```rust
  /// Whether `lock_dir` was last changed more than `STALE_LOCK_DIR_AGE`
  /// ago. A time that cannot be read, or one ahead of the clock, is not old.
  fn lock_dir_is_old(lock_dir: &Path) -> bool;
  ```

- [ ] **Step 1: Write the copy's tests** in `crates/client/tests/remote_scripts.rs`, after `a_copy_that_fails_removes_only_what_it_made` (each runs every shell in turn, as that test does):

  ```rust
  /// A daemon that says it checks its own copy (`--help` names
  /// `verify-copy`) and then gives no framed answer (killed, or a line that
  /// is no answer) is not installed: `bin.part` is removed and nothing is
  /// moved to `bin.new`. One that does not say so keeps the move, as older
  /// builds do.
  #[test]
  fn a_copy_whose_daemon_said_it_checks_and_then_gave_no_answer_installs_nothing() {
      for shell in shells() {
          for (what, then) in [("killed", "kill -KILL $$"), ("no frame", "echo checked")] {
              let m = Machine::new(shell);
              let folder = m.path("checking-bundle");
              std::fs::create_dir_all(&folder).unwrap();
              script(
                  &folder.join("smithagentsd"),
                  &format!(
                      "case \"$1\" in --help) echo \"verify-copy\";; \
                       --version) printf \"%s\\n\" {};; verify-copy) {then};; esac",
                      quoted(STAND_IN_LINE)
                  ),
              );
              let stream = m.stream_of(&folder);
              let count = entries(&stream);
              let out = m.run_fed(COPY_SCRIPT, &["~/.smithagents", STAND_IN_LINE, &count], &stream);
              assert_eq!(
                  out,
                  "copied=0\nfailed=the new daemon did not finish checking its copy there\n",
                  "{shell} {what}"
              );
              let home = m.daemon_home();
              assert!(!home.join("bin.part").exists(), "{shell} {what}");
              assert!(!home.join("bin.new").exists(), "{shell} {what}");
          }
      }
  }

  /// The copy holds an existing daemon folder to the daemon's own rule
  /// before it unpacks anything: one another account owns, or whose owner
  /// cannot be read, is refused with nothing made in it; one of this
  /// account's is made readable by it alone (0700), then copied.
  #[test]
  fn the_copy_tightens_its_own_folder_and_refuses_another_accounts() {
      for shell in shells() {
          let m = Machine::new(shell);
          let stream = m.bundle_stream("bundle", STAND_IN_LINE);
          let count = entries(&stream);
          let copy = || m.run_fed(COPY_SCRIPT, &["~/shared", STAND_IN_LINE, &count], &stream);
          let home = m.home().join("shared");
          std::fs::create_dir_all(&home).unwrap();
          std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755)).unwrap();
          let owner = std::fs::metadata(&home).unwrap().uid();
          // Another account's: `id -u` answers another number than its owner.
          m.stand_in_program("id", &format!("echo {}", owner + 1));
          assert_eq!(
              copy(),
              "copied=0\nfailed=the folder belongs to another account there\n",
              "{shell}"
          );
          // Whose owner cannot be told: `id` answers nothing.
          m.stand_in_program("id", "exit 1");
          assert_eq!(
              copy(),
              "copied=0\nfailed=the owner of the folder cannot be told there\n",
              "{shell}"
          );
          assert_eq!(mode(&home), 0o755, "{shell}: left as it was");
          for made in ["bin.part", "bin.new", "run"] {
              assert!(!home.join(made).exists(), "{shell} {made}");
          }
          // This account's: tightened, then copied.
          std::fs::remove_file(m.path("bin").join("id")).unwrap();
          assert_eq!(copy(), "copied=1\n", "{shell}");
          assert_eq!(mode(&home), 0o700, "{shell}");
          assert!(home.join("bin.new").join("smithagentsd").exists(), "{shell}");
      }
  }

  /// A control lock whose pid file is empty or not a number (a holder
  /// between making the file and writing its number, or one killed then)
  /// is waited on for 2 s of the lock's own steps (10 of 0.2 s; a `sleep`
  /// without fractions counts 1 s as 5), and only then cleared: never at
  /// once. A lock whose number lives is waited on to the end. Counted in the
  /// quick `sleep`'s ticks, not by a clock.
  #[test]
  fn a_lock_with_no_number_in_its_pid_file_is_cleared_only_after_two_seconds_of_waiting() {
      let fractions = vec!["0.2"; 10];
      let whole = vec!["0.2", "1", "0.2", "1"];
      let live = std::process::id().to_string();
      for shell in shells() {
          for (what, pid, whole_seconds) in [
              ("empty", "", false),
              ("not a number", "holder\n", false),
              ("empty, whole seconds", "", true),
          ] {
              let m = Machine::new(shell);
              m.quick_sleep();
              if whole_seconds {
                  m.whole_seconds_only();
              }
              let stream = m.bundle_stream("bundle", STAND_IN_LINE);
              let count = entries(&stream);
              let lock = m.daemon_home().join("run").join("control.lock.d");
              std::fs::create_dir_all(&lock).unwrap();
              std::fs::write(lock.join("pid"), pid).unwrap();
              let out =
                  m.run_fed(COPY_SCRIPT, &["~/.smithagents", STAND_IN_LINE, &count], &stream);
              assert_eq!(out, "copied=1\n", "{shell} {what}");
              let wanted = if whole_seconds { &whole } else { &fractions };
              assert_eq!(&m.ticks(), wanted, "{shell} {what}");
              assert!(!lock.exists(), "{shell} {what}: the copy let go of the lock it took");
          }
          // A number that lives: waited on for all 25 steps, then busy.
          let m = Machine::new(shell);
          m.quick_sleep();
          let stream = m.bundle_stream("bundle", STAND_IN_LINE);
          let count = entries(&stream);
          let lock = m.daemon_home().join("run").join("control.lock.d");
          std::fs::create_dir_all(&lock).unwrap();
          std::fs::write(lock.join("pid"), format!("{live}\n")).unwrap();
          let out = m.run_fed(COPY_SCRIPT, &["~/.smithagents", STAND_IN_LINE, &count], &stream);
          assert_eq!(out, "operation_in_progress=1\n", "{shell}");
          assert_eq!(m.ticks(), vec!["0.2"; 25], "{shell}");
      }
  }
  ```
  `script`, `quoted`, `mode`, `entries`, `shells`, `Machine::{stream_of, bundle_stream, run_fed, stand_in_program, quick_sleep, whole_seconds_only, ticks, daemon_home, home, path}` are the file's own; `MetadataExt` and `PermissionsExt` are already imported. If `m.ticks()`' type is `Vec<String>`, compare with `.iter().map(String::as_str).collect::<Vec<_>>()`.

- [ ] **Step 2: Write the Rust lock's test** in `remote_ops.rs`' `mod tests`, right after `empty_home_refuses_tilde_expansion`:

  ```rust
  #[test]
  fn a_pid_file_with_no_number_is_stale_only_once_the_lock_is_old() {
      let dir = tempfile::tempdir().unwrap();
      let past = SystemTime::now() - STALE_LOCK_DIR_AGE - Duration::from_secs(1);
      let ahead = SystemTime::now() + Duration::from_secs(3600);
      let lock_with = |written: &str, when: SystemTime| {
          let lock = dir.path().join("control.lock.d");
          let pid = lock.join("pid");
          fs::create_dir(&lock).unwrap();
          fs::write(&pid, written).unwrap();
          fs::File::open(&lock).unwrap().set_modified(when).unwrap();
          (lock, pid)
      };
      for written in ["", "holder\n"] {
          // Not yet older than the grace: a holder may be about to write
          // its number.
          let (lock, pid) = lock_with(written, ahead);
          assert!(!clean_if_stale_lock_dir(&lock, &pid), "{written:?}");
          assert!(pid.exists(), "{written:?}");
          fs::remove_file(&pid).unwrap();
          fs::remove_dir(&lock).unwrap();
          // Older: cleared.
          let (lock, pid) = lock_with(written, past);
          assert!(clean_if_stale_lock_dir(&lock, &pid), "{written:?}");
          assert!(!lock.exists(), "{written:?}");
      }
      // A number that lives is never stale, however old the lock.
      let (lock, pid) = lock_with(&format!("{}\n", std::process::id()), past);
      assert!(!clean_if_stale_lock_dir(&lock, &pid));
      assert!(pid.exists());
  }
  ```
  Import `SystemTime` (and `Duration`, if the module's tests lack it) in `mod tests`.

- [ ] **Step 3: Run them to see them fail.** `nice -n 10 cargo test -p smithagents-client --test remote_scripts -- a_copy_whose_daemon_said the_copy_tightens a_lock_with_no_number` and `nice -n 10 cargo test -p smithagentsd --bin smithagentsd -- remote_ops::tests::a_pid_file_with_no_number`. Expected: the first answers `copied=1`; the second answers `copied=1` for another account's folder; the third takes the lock at once (no ticks) for an empty or non-numeric pid; the Rust test's "older" case is not cleared.

- [ ] **Step 4: Implement the copy** (`copy_unpack.sh`; every statement as the lines around it end them):
  - **C1.3, the variable table**, as whole-line comments right after the existing header (its `Args:` line stays), every line starting with `#`, none holding `'`, `\` or `!`:

    ```sh
    # Variables. The script travels as one line, without its comments, so each
    # value has a name of two or three letters; this table says what each holds.
    #   sn       the sentinel nonce ($1): every answer is framed by BEGIN and END with it
    #   h        the daemon home ($2), a leading ~/ expanded against HOME
    #   v        the version line this app needs ($3), as smithagentsd --version prints it
    #   w        how many entries the stream holds ($4, digits alone)
    #   ot       the mount table to read ($5), empty or missing where there is none
    #   q, t     a word read for digits alone: q what is left of it, t set while all were digits
    #   oq       a line break, for case patterns
    #   n, k     <home>/bin.new and <home>/bin.part
    #   b, o     <home>/bin and <home>/bin.old
    #   check_pair, cp_name, cp_dir   the folder the not-ours loop asks about: name:path, its name, its path
    #   hu, hi   the owner of an existing home and this account, as numbers
    #   e, x     what the command just run printed on its standard error, and its exit code
    #   d        <home>/run
    #   ld       the control lock, <home>/run/control.lock.d; its file pid names its holder
    #   lh       set while this run holds the lock
    #   waited   how long the lock was waited for, in steps of 0.2 s (a sleep of 1 s counts 5)
    #   lp       the pid the lock names
    #   lw       the step at which the lock was first seen, in a row, with no number in its pid
    #   c        how many entries were unpacked into bin.part
    #   tm       a timeout that works there, or empty
    #   g        the first line bin.part/smithagentsd --version printed
    #   vc       what verify-copy printed
    # Functions:
    #   fail_cp <line>    prints copied=0 and failed=<line>, framed, and ends the run
    #   only_dig <word>   whether the word is digits alone (od_in, od_q, od_t)
    #   check_mounts_cp <folder>   sets om: 1 when something is mounted at or below the folder (od),
    #     0 when nothing is, empty when nothing can tell. os is set once something is mounted, ov while
    #     nothing can tell yet. With a table: op is the folder as its physical path, oh an escape
    #     character made at run time and oj a tab, oz and o2 the path as the table writes it (blanks,
    #     tabs, line breaks and the escape escaped; o2 with # too), or, o3 and ou the walk over op, oy
    #     a mount point the table names. Without one: of and og a file system (df -P) or a device
    #     (stat), oe each entry of the folder.
    #   check_ours_cp <folder>    sets ok when the folder is SmithAgents own: the daemon program, a
    #     plugins folder and nothing else, with nothing mounted there (od the folder, on its entries
    #     counted, oa the line breaks in their names, oe each entry, ox set when it is not ours, ou a
    #     name or a count, and those of check_mounts_cp)
    #   rel_lock          lets go of the lock when this run holds it (its file pid names this shell)
    ```
  - **C1.5, the home**, the `if [ -d "$h" ]; then :; else … fi;` block becomes:

    ```sh
    # An existing home is held to the daemon rule before anything runs from it: one another
    # account owns is refused, and one of this account is made readable by it alone (0700).
    if [ -d "$h" ]; then
      hu="$(ls -lndL "$h" 2>/dev/null | { read -r x x hu x; printf "%s" "$hu"; })"; hi="$(id -u 2>/dev/null)";
      if only_dig "$hu" && only_dig "$hi"; then :; else fail_cp "the owner of the folder cannot be told there"; fi;
      if [ "$hu" = "$hi" ]; then :; else fail_cp "the folder belongs to another account there"; fi;
      e="$(chmod 700 "$h" 2>&1)" || {
        x="$?"; fail_cp "$(printf "%s" "${e:-chmod exited with code $x}" | tail -n 1)"; };
    else
      e="$(mkdir -p "$h" 2>&1 && chmod 700 "$h" 2>&1)" || {
        x="$?"; fail_cp "$(printf "%s" "${e:-mkdir exited with code $x}" | tail -n 1)"; };
    fi;
    ```
  - **C1.4, the lock loop**: `waited=0;` becomes `waited=0; lw=;`, and the `if [ -f "$ld/pid" ]; then … fi;` block inside the loop becomes:

    ```sh
      # A pid file with no number is a holder between making it and writing its number, or one
      # killed then: cleared only once it has been so for 10 steps in a row (2 s, as the daemon
      # lock waits on a folder with no pid file). A number, or no file, starts the count again.
      if [ -f "$ld/pid" ]; then
        lp="$(cat "$ld/pid" 2>/dev/null)"; q="$lp"; t=; while [ -n "$q" ]; do case "$q" in [0123456789]*) q="${q#?}"; t=1;; *) q=; t=;; esac; done;
        if [ -n "$t" ]; then
          lw=;
          if kill -0 "$lp" 2>/dev/null; then :; else rm -f "$ld/pid" 2>/dev/null; rmdir "$ld" 2>/dev/null; continue; fi;
        elif [ -z "$lw" ]; then lw="$waited";
        elif [ "$((waited - lw))" -ge 10 ]; then rm -f "$ld/pid" 2>/dev/null; rmdir "$ld" 2>/dev/null; lw=; continue;
        fi;
      else lw=; fi;
    ```
  - **C1.2, `verify-copy`**: after the `case "$vc" in *"BEGIN $sn"*"END $sn"*) …; esac;` line, still inside the `if … grep -q "verify-copy"; then` block, add:

    ```sh
        # It said it checks its own copy and gave no framed answer (killed, crashed): not installed.
        # Only a daemon that never says so falls back to the move below, as older builds do.
        rm -rf "$k"; fail_cp "the new daemon did not finish checking its copy there";
    ```

- [ ] **Step 5: Implement the Rust lock** (`remote_ops.rs`): `lock_dir_is_old` is the age test `clean_if_stale_lock_dir` makes today for a missing pid file, moved out (`symlink_metadata`, `modified`, `elapsed`, `> STALE_LOCK_DIR_AGE`). In `clean_if_stale_lock_dir`, a pid file that reads: a number that lives is not stale; a number that does not live clears the pid file and the folder (as today); **anything else (empty, or not a number) clears them only when `lock_dir_is_old(lock_dir)`**, with the comment "A holder between making the file and writing its number, or one killed then: stale only once the lock is older than `STALE_LOCK_DIR_AGE`, as for a missing file." A missing pid file is as today, through `lock_dir_is_old`. Its doc comment says the same three cases.

- [ ] **Step 6: Run the task's tests.** `nice -n 10 cargo test -p smithagents-client --lib remote::check` (with `the_scripts_travel_in_single_quotes`), `nice -n 10 cargo test -p smithagents-client --test remote_scripts`, `nice -n 10 cargo test -p smithagentsd --bin smithagentsd -- remote_ops::tests`: all pass. `remote_scripts.rs`' two known load failures (`the_daemon_is_started_outside_the_session_where_the_user_lingers`, `the_machine_and_tools_scripts_read_the_same_in_every_shell`) are run once more alone if they fail, both verdicts reported. Then `nice -n 10 cargo fmt --all --check` and the lint check on `smithagents-client` and `smithagentsd`. (`crates/client/tests/remote.rs`, which runs the copy through its fake `ssh`, is in the coordinator's full check.)

- [ ] **Step 7: Commit** (the coordinator runs the full check on it): `fix(remote): the copy fails closed, refuses another account's folder and waits on an unwritten lock`.

---

### Task 7: The guides say what the code does; a test's name says what it checks

Decision 175's one last commit for `docs/plugins.md`, with the protocol's `manifest` and `monitors` tests (both parse it) and the app's `monitors_guide.rs` (no two headings share an anchor, every in-page link lands): item 2's words, C1.4's sentence, and with them the words Tasks 1 and 6 made true (Decision 13). Plus fix-list 26, a test's rename. No heading is added or renamed. `docs/plugins.md` is shared with D6 and A2 plan 2 (each edits other sections); `docs/workspaces.md` with no open branch.

**Files:**
- Modify: `docs/plugins.md` (five passages, below), `docs/workspaces.md` (two paragraphs, below)
- Modify: `crates/client/tests/remote_scripts.rs` (one test's name)

**Interfaces:** none.

- [ ] **Step 1: `docs/plugins.md`, the opening** (the paragraph that starts "A plugin never touches the network"): its last two sentences, from "During an action, every answer…" to "…([actions](#actions) says why).", become:

  > Every answer to a request that carries a credential, in a sync as in an action, and every answer the host hands a plugin during an action, has what the host added for the credential masked ([actions](#actions) says how).

- [ ] **Step 2: `docs/plugins.md`, "The contract"**, the bullet "During either call a plugin may only read…": its second sentence, "Unlike a sync's, each answer to such a read is masked as an answer to the daemon's send is, and the read may not set `Accept-Encoding` ([actions](#actions)).", becomes:

  > Each answer to such a read is handed on as an answer to the daemon's send is: masked, and with no encoded body ([actions](#actions)).

- [ ] **Step 3: `docs/plugins.md`, "What a proposal shows"** (the actions section): from "`hidden_characters` says showing changed…" to "…exactly when it was cut." becomes:

  > `hidden_characters` says that what is shown is not all of what is sent, or may hide something: a header's value (what is shown of it is not what is sent: a hidden character, white space collapsed or trimmed, or a cut); the body, which holds bytes that are not UTF-8, or a hidden character other than a line feed, a tab or a `\r\n`, anywhere in it, past its first 8 KiB too; or the plan's summary or a detail, which holds a hidden character, a line break included, that its one line does not show (then every request of the plan says so). A body of several lines does not set it (its `\r\n` is shown as a line break and its tab as a space), nor does a body cut at 8 KiB and nothing else: its `size` is over 8192 exactly when it was cut.

- [ ] **Step 4: `docs/plugins.md`, the masking bullet** of the actions section: from "One rule holds for every answer:" to "…hands it to the plugin." becomes:

  > One rule holds for every answer: **every answer to a request with a credential, and every answer the host hands a plugin during an action, is masked.** An answer to a plan's or a completion's own read is treated as an answer to the send is (`identity` asked for, no encoded body handed on, the same masks), so what a plugin puts in a plan or in an outcome never holds the credential. A sync's request asks for `identity` too, and its answer, when the request carries a credential, is masked the same way, so a listing never holds the credential either. A sync is never handed an emptied answer as if it were whole: an answer whose body came encoded is the error `denied: the answer to a read with a credential was encoded, so the host could not mask it`, and one whose body masking made longer than the read bound (5 MiB) is `response too large`; a plugin that took an empty page for "no items" could otherwise have the daemon remove what it holds of that resource. A short named header, masked at any length, blanks that text wherever it occurs in a listing too. A sync's answer to a request without a credential is handed on as it came: there is nothing in it to mask.

- [ ] **Step 5: `docs/plugins.md`, the HTTP policy's "Four kinds of call"**: the table's row `| A sync | \`GET\`, \`HEAD\` | none | the method overrides |` gains `, \`Accept-Encoding\`` in its last cell; in the paragraph under the table, the two sentences "`Accept-Encoding` is refused in every request of an action (the send, and a plan's and a completion's own reads): the host sets it itself, to `identity`, so that an answer comes back as the host can mask it ([actions](#actions)). A sync may set it, and its answer is handed on as it came." become:

  > `Accept-Encoding` is refused in every request, a sync's included: the host sets it itself, to `identity`, so that an answer comes back as the host can mask it ([actions](#actions)).

- [ ] **Step 6: `docs/plugins.md`, the sheet's passage** (the paragraph with "**Approve is offered only for a plan the app drew whole and as it is sent**"): "A request the daemon flags `hidden_characters` (what is shown of a header, a body or an argument is not what is sent) says" becomes "A request the daemon flags `hidden_characters` (what is shown of a header, a body or an argument is not what is sent, or the plan's summary or a detail holds a hidden character) says". Nothing else in it changes.

- [ ] **Step 7: `docs/workspaces.md`, two paragraphs.**
  - In "The daemon's folder there is SmithAgents' own", after the paragraph about a `bin.new` or a `bin.old` that another run left there:

    > The copy also holds the daemon's folder there to the rule the daemon keeps when it starts, before it unpacks anything: a folder that another account on that machine owns is refused, "Copying the daemon to build box failed: the folder belongs to another account there" (or "…: the owner of the folder cannot be told there" when that machine does not say who owns it), and one of yours is made readable by you alone. A folder made inside a folder that another account can write is not refused: choose a folder of your own with Edit….

  - In "Install, upgrade, reinstall and restart", after the paragraph that starts "**One at a time.**":

    > **When the daemon's folder there stays busy.** An install, an upgrade, a reinstall, a restart and a stop each take a lock on that machine first: the folder `run/control.lock.d` in the daemon's folder there, whose file `pid` names the process that holds it. A run that finds it held waits about five seconds, then says "Another operation is already updating the daemon on build box. Wait a moment and try again." A lock whose process has ended is cleared by the next run. The daemon there, and the copy of a new daemon, also clear one whose `pid` file is empty or holds no number once it has been so for two seconds. A lock whose process number has since been taken by another process of that account stays held while that process runs. When no run of yours is under way on that machine and the sentence stays, remove the lock there by hand, and try again:
    >
    > ```sh
    > home=~/.smithagents   # the runtime's Folder on that machine
    > ps -p "$(cat "$home/run/control.lock.d/pid")" -o pid= -o comm=   # what holds it, if anything
    > rm -f "$home/run/control.lock.d/pid" && rmdir "$home/run/control.lock.d"
    > ```

  (In the guide, "build box" is the example runtime's name, as elsewhere in that file. The blockquotes above show the words; the guide's text is plain paragraphs and a fenced block, not quotes.)

- [ ] **Step 8: Fix-list 26.** In `crates/client/tests/remote_scripts.rs`, rename `a_slow_login_shell_still_gives_its_profile_path` to `the_fake_machine_lets_a_login_shell_slower_than_5_s_give_its_profile_path`. Its doc comment and body do not change.

- [ ] **Step 9: Run the checks.** `nice -n 10 cargo test -p smithagents-plugin-protocol --test manifest --test monitors`, `nice -n 10 cargo test -p smithagents-app --test monitors_guide --test vocabulary`, `nice -n 10 cargo test -p smithagents-client --test remote_scripts -- the_fake_machine_lets_a_login_shell`: all pass. `grep -n "a sync's is not\|handed on as it came, so\|A sync may set it" docs/plugins.md` finds nothing. Then `nice -n 10 cargo fmt --all --check` and the lint check on `smithagents-client`.

- [ ] **Step 10: Commit** (the coordinator runs the full check on it): `docs: every authenticated answer is masked, the sheet flags any hidden character, and a held lock can be cleared`, its body naming fix-list 26's rename.

## After the last task

The coordinator's full check on Task 7's commit is the batch's last. The batch then waits for the coordinator's final review and merge; nothing is pushed. When `feat/sign-in-assignment`, `feat/agent-isolation` or `feat/vocabulary-overrides` next takes `main` after this batch merges, the three generated wire files are regenerated there (`cargo run -p contractgen -- generate`), and `monitors_guide.rs` applies to their own `docs/plugins.md` edits.
