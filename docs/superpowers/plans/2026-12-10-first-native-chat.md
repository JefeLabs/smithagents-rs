# The First Native Chat Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Merged into `main`, 2026-12-10** (`--no-ff`, from `feat/chat-native` at `5f5659d8`; Tasks 1 to 6 built, reviewed and
> fixed; the last full check clean: 6957 passed, 0 failed, clippy 2936). The owner's check by hand is owed (below).

> **Status, 2026-12-10.** Written against `main` at `545f90dc`, then revised after its pre-flight
> (`.superpowers/roadmap/drafts/chatn-preflight.md`: BLOCKS 2, WRONG 11, SMALL 12), whose rulings are decision 271
> (`.superpowers/roadmap/chatn-rulings-1.md`), and after a second pre-flight of the reads, the unanswered send, the
> forwarder and the text states (`drafts/chatn-preflight2.md`: BLOCK 1, WRONG 3, SMALL 10; rulings in
> `chatn-rulings-2.md`). Every ruling of both is applied here and in the design; a builder needs nothing else. Built
> on **`feat/chat-native`**, the design's branch.
> **It merges alone.** It lands after `fix/agent-tabs` (merged into `main` at `9690afc9` and taken into this branch at
> `86acb581`) and `fix/shell-look` (the `center-pane` colours and the muted tier the chat draws with).
> **Taking `main`:** Tasks 1 to 3 touch no view and start on the branch as it is. Task 2 does touch `shell.rs`, but
> only to add one `ShellOptions` field and hand it to `ConnectionState` beside `set_vocabulary_commands` (today's
> lines 384, 523 and 636); `fix/shell-look` changes that file's imports, the center's creation (from line 699) and
> `render`, so the two do not meet. **Before Task 4, take `main` again**
> (`GIT_CONFIG_NOSYSTEM=1 git merge --no-ff main`): by then `fix/shell-look` is merged, and Tasks 4 and 5 change the
> center's creation it rewrites. Task 4 never starts on a branch without it.
> **No wire change:** one daemon fix only (a reply's next text block streams with its blank line, Task 6's first
> commit); it uses existing daemon routes only (`POST /v1/agents/{id}/chat`,
> `GET /v1/agents/{id}/messages`), so there is no `PROTOCOL` raise, no migration and no wire change. One client limit
> changes: the relay's `tls_carried` (Task 1, Decision 10).
> This is plan 1 of seven (design section 13). The later plans, in order: **modes**, **Create intent**, **model and
> thinking**, **tool and plan items**, **attach**, **document tabs**.

**Goal:** In the app's center tab, a person reads a real agent's transcript, sends a message with Enter, and watches the
reply stream in, in the owner's look.

**Architecture:**
- **The client** gains a reader of the daemon's chat stream (`Client::chat`), and a read of a transcript's last
  messages for one too long to read whole.
- **The link** gains `ChatCommands` (read the messages, send and stream), with a fake for headless tests.
- **A pure transcript model** (`chat_vm.rs`) decides what is drawn while a reply streams beside stored messages, and
  when a turn of the chat is settled.
- **A new shell domain, `ChatsState`,** keeps one chat per open agent tab. It reads the transcript, owes and retries
  reads by one rule, takes `message_appended`, sends, and drains the stream.
- **The center** draws the active tab's `ChatView` in its content area: a header, a `MessageScroller` of markdown
  `TextView`s with the live reply appended through `TextViewState::push_str`, and a composer card around a `Textarea`.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` as pinned (`gpui-component` / `gpui-base` 0.11.0:
`TextView`, `TextViewState`, `MessageScroller`, `MessageScrollerState`, `Bubble`, `BubbleVariant`, `Textarea`,
`TextareaState`); `smithagents-client` (reqwest with its `stream` feature, already on in the workspace); futures;
tokio (`sync::mpsc`); tracing. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-12-10-native-chat-design.md`, sections 0 to 5, 11 and 13. Where the code
differs from it, the code holds. The architecture spec's "Correction of 2026-12-10: chat tabs are native" says why.

## Global Constraints

**Words and sentences.**
- A **Workspace** groups runtimes and is never a "Space". A **runtime** is where a daemon runs.
- The older name "singularity" is never used.
- Comments and guides name no decision, plan, task, branch or review item.
- Every sentence a person reads is one in the Texts table below, or the daemon's own drawn through
  `crate::tools_vm::shown_text(…, MAX_SHOWN_MESSAGE_CHARS)` (a refusal through `command_error_text`). A task invents
  no other.

**Tests never show a window or launch the app.**
- The app's tests drive the model, `chat_vm` and the headless windows `common::ui::open_shell_options` opens
  (`#[gpui_kit::test]`, `TestAppContext`, `common::steps`).
- Nothing captures the screen, lists windows, opens a native dialog or launches the desktop app.
- No test opens the real `~/.smithagents`.

**No real program runs.**
- No test runs `claude`, `agy`, `codex`, `gh`, `mise`, `ssh`, `docker` or `agent-browser`, not even `--version`.
- A test that needs a daemon starts this build's `smithagentsd` with the stand-in `fake-claude`
  (`common::fake_claude()`) and `common::no_agy_or_codex`, as `crates/app/tests/link.rs`' `config` does. In the
  client crate it uses `FakeClaude`, as `crates/client/tests/e2e.rs` does.

**The token stays out of every URL and log.**
- The chat request carries the daemon token only in its `Authorization` header, through the client's `send_inner`.
- The URL is `self.url("/v1/agents/{id}/chat")` and nothing more.

**The log holds kinds and codes only.**
- Never a message's text, a draft, a chunk, an error chunk's text, an agent's name or a daemon's sentence.
- A failure is logged by `LinkError::logged()`, never by `Display` or `{:?}` of a value that holds text.
- `ReplyChunk`, `ChatMessage`, `Transcript` and `ChatsEvent` are never logged.

**Model output is drawn with the app's rules for it.** Every chat `TextView` (replies, and the person's own text)
takes `.image_source(no_image)` and `.on_link_click(open_body_link)` from `crate::views::model_text` (Task 5 moves
them there from `views/intents/detail.rs`). No image is fetched; a link opens only over http or https.

**The view rules.**
- Every view is tested headlessly with the app's existing test patterns.
- Kit names in tests are imported one by one: a glob import would bring in GPUI's `test` attribute and shadow
  `#[test]`.
- `render` is pure: it reads state and makes no `update` and no `notify` (`crates/app/tests/architecture_remed.rs`).
- Entities are made in constructors, event handlers and observe handlers, with one exception: a stored row's
  `TextViewState` is made by the scroller's row renderer the first time it lays the row out, into a cache the view
  shares with it (Decision 8). That renderer updates no entity and notifies nothing.

**Every colour is a token.** The center is `center-pane`; the person's messages and the composer card are the `muted`
tier (Decision 9). No literal colour.

**No wire, store or contract change.**
- No migration; `smithagents_core::PROTOCOL` is not raised; generated wire files are not regenerated;
  `CONTRACT_VERSION` stays.
- A task that finds it needs one stops and reports BLOCKED.

**Public repository.**
- Made-up values that look made up: agent names from the palette ("Earth", "Mercury"), `feat/x`,
  `https://example.invalid/…`.
- No personal names, emails, tokens, home-directory paths or private repository names.

**Agents never install system software.** `unsafe` stays forbidden.

**The lints.**
- The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`,
  `cognitive_complexity`) are kept as warnings and counted; this plan never raises the count.
- Each builder records the count before its first edit and gives it before and after.
- No `.unwrap()` or `.expect()` outside tests.
- Every public function returning a `Result` has `# Errors`.
- No new function is over about 100 lines; render functions are split by part.

**Test first.** Each "Write the failing tests" step is followed by a run that shows each new test red on its subject.

**The full check,** last before each commit, from the worktree's root:
`bash ../../.superpowers/roadmap/gate.sh "$PWD"`, foreground, with the longest timeout.
- It is judged by `cargo test exit 0` and the clippy, fmt and themegen exits it prints.
- `GATE BUSY` (exit 75): run it again.
- Three unclean runs: BLOCKED.
- No test `smithagentsd` may be left running.
- Where the coordinator's dispatch says so (decision 136), the builder runs fmt, clippy with the six lints and the
  touched crates' tests, and the coordinator runs the gate.

**One commit per task,** in the style of `git log` (`feat(client): …`, `feat(app): …`), ending with the co-author
trailer the session gives. Never push, open a pull request, run `gh`, force, amend, `git reset --hard` or a bare
`git stash`. The only merge is the header's merge of `main` before Task 4.

### Texts

| Where (element id) | Text |
|---|---|
| Empty chat, first line (`CHAT_EMPTY_FIRST_ID`) | `Say something to {name}.` |
| Empty chat, second line (`CHAT_EMPTY_SECOND_ID`), with a session | `This chat is session {first 8 characters}; every message resumes it.` |
| … with no session yet | `Its first message starts a session.` |
| Composer placeholder (`COMPOSER_INPUT_ID`) | `Message {name}` |
| Send button's accessible name and tooltip (`SEND_ID`) | `Send (Enter)` |
| Composer program (`COMPOSER_PROGRAM_ID`) | `{program}` |
| The live reply before any text (`CHAT_WORKING_ID`) | `Working…` |
| The scroller's jump button (the kit's own) | `Jump to latest` |
| Status (`CHAT_STATUS_ID`): `working`, `quiet` | `This agent is still working. The reply will appear here when it finishes.` |
| … `waiting` | `This agent is waiting for input.` |
| … `blocked` | `This agent is blocked.` |
| … `dead` | `This agent stopped unexpectedly.` |
| … `stopped` (never set by the daemon today) | `This agent has stopped.` |
| … `idle`, `done` | (none) |
| Notice (`CHAT_NOTICE_LINE_ID`), 409 `turn_in_progress` | `This agent is still working on the last message.` |
| … no connection, a lost connection | `Lost the connection to the daemon.` |
| … a timeout | `The daemon did not answer in time.` |
| … an `error` chunk | the daemon's text, through `shown_text` |
| … another refusal, an unreadable stream, a failed read | `command_error_text` of the error |
| Header detail (`CHAT_DETAIL_ID`) | `{program}` then ` · {model}` and ` · thinking {effort word}` when the runtime's agent defaults set them, e.g. `Claude Code · opus · thinking high` |

## Review Focus

1. **The streamed reply and the stored messages arrive in either order.** They come over two connections (the
   stream, and the events socket).
   - A reply never shows twice and never goes missing.
   - The live reply stays until a read after the turn answers and the turn's rows have parsed, so no frame shows
     neither, a reply over 4 KiB included.
   - Pinned in Task 3 (`stored_replies_of_the_running_turn_are_held_until_it_settles`,
     `a_reply_stored_before_the_user_s_own_message_is_still_held`), Task 4
     (`the_reply_shows_once_whichever_comes_first`, `the_live_reply_stays_until_a_read_after_it_answers`,
     `a_read_in_flight_when_the_stream_ends_does_not_settle_it`) and Task 5
     (`a_held_reply_over_four_kib_swaps_with_no_empty_frame`).
2. **A reply the chat cannot stream still ends up drawn,** and a read that cannot be made now is made later: a
   turn started elsewhere, a stream lost in the middle, a stream that fell behind, a snapshot that comes before the
   link can serve a read, a reconnect in the middle of a turn, and messages stored while the link was down, which no
   event brings.
   - A read asks after `whole_through()`, never past a message no read has brought.
   - Pinned in Task 3 (`whole_through_follows_reads_and_events_with_no_gap`), Task 4 (the owed-read table
     `reads_are_owed_and_retried_by_one_rule`, rows f, g and h among them,
     `a_lost_stream_reads_the_messages_and_says_so`, `a_reconnect_with_a_turn_open_draws_its_reply`,
     `an_error_chunk_is_said_under_the_chat`) and Task 5 (`a_turn_started_elsewhere_draws_its_messages_as_they_come`).
3. **Enter at the wrong time, and a send with no answer.** On an empty box, before the transcript is read, during a
   reply, while the agent works, twice quickly; and a send whose answer never came although the daemon took it.
   - There is never a second send, and typed text is never lost.
   - A text goes back only when a read shows the daemon did not take it, and is added to what the box holds.
   - Pinned in Task 3 (`sending_is_allowed_only_with_text_and_a_free_connected_agent`,
     `a_later_user_message_with_other_text_is_not_ours`), Task 4 (`no_send_before_the_first_read_answers`,
     `an_unanswered_send_the_daemon_took_keeps_the_message`, `a_timeout_whose_read_fails_is_settled_by_a_later_read`,
     `an_unanswered_send_the_daemon_did_not_take_gives_the_text_back`) and Task 6
     (`enter_on_an_empty_or_blank_box_sends_nothing`, `enter_twice_quickly_sends_once`,
     `shift_enter_makes_a_new_line_and_sends_nothing`, `a_refused_message_is_added_to_new_typing`,
     `a_tab_closed_during_an_unanswered_send_gives_the_text_back_on_the_next_open`).
4. **Tabs switched or closed, and agents closed, while a reply streams.**
   - Each stream feeds only its own chat.
   - Closing a tab drops its reader at once, not at the next chunk, and never the agent's turn.
   - Pinned in Task 2 (`a_forwarder_ends_when_its_receiver_goes_while_the_body_waits`,
     `an_opening_ends_when_its_caller_goes`, `a_reply_stream_dropped_early_leaves_the_turn_to_finish`) and Task 4
     (`a_reply_streams_into_its_own_chat_while_another_tab_shows`, `closing_a_tab_mid_reply_drops_its_reader_only`,
     `an_agent_closed_mid_reply_drops_its_chat`).
5. **Text in the log.** A message, a reply, an error chunk, a refusal's sentence or the daemon token never reaches
   the log, on the fake and on the real client and link. Pinned in Task 2 (`crates/app/tests/chat_link_log.rs`) and
   Task 4 (`crates/app/tests/chat_log.rs`).

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **The chat is drawn in the center's content area, and the tab host keeps getting its effects** (design section 1).
   - `TabManager` and `PlaceholderHost` stay as they are, so `tests/tabs_ui.rs` does not change.
   - No plan wires a real host into `host-desktop` before the document-tabs plan.
   - *Cost if wrong:* a real host wired early would paint a page over the chat.
2. **The reader gives three chunks** (`Text`, `Error`, `Finish`) and skips every other type.
   - The silence limit is 45 seconds, three missed keep-alives.
   - One event is bounded at 1 MiB; past it the stream ends with `ClientError::ResponseTooLarge` (decision 271, W6).
   - Opening is bounded by the long-operation total (`LONG_OP_TOTAL_TIMEOUT`, 30 minutes), not the mutation timeout:
     the daemon stores the message only after it has resolved the environment and the turn's place, which for a
     container or a sandbox can take minutes (decision 271, ruling 2). Only the opening is bounded so: `fetch_long_op`
     itself is not used, since it reads a whole body and bounds it too.
   - *Cost if wrong:* a later plan that needs `start`'s id or step boundaries adds a variant.
3. **`ChatCommands` is a trait of its own, not part of `AgentCommands`.** It is injected through
   `ShellOptions::chat_commands`, handed to `ConnectionState` only (not to the facade), and
   `ConnectionState::chat_commands` falls back to the link, as `VocabularyCommands` does.
4. **One `ChatsState` for all chats, as a shell domain** (`ShellServices::chats`), and one `ChatView` per open tab in
   the center.
   - The domain owns the reads and streams, so tests read it through `Shell::services()` without parsing drawn
     markdown. The view owns only GPUI parts: the text states, the scroller's state and the composer's box.
   - *Cost:* two entities per tab.
5. **One rule for reads, kept in the chat's domain** (decision 271, rulings 1 and 2 of both rounds). A failed read
   never clears what is drawn.
   - **A read is owed** when the session is made, after the connection reaches `Connected`
     (`ConnectionEvent::Connected`; the link's snapshot comes before the link can serve a read), after a send with no
     answer, after a stream ends, and after a failed read.
   - **When it is tried:** only while the connection's state is `Connected`, and only when no read of the session
     runs, the tail read included (one read per session at a time). It is tried when it becomes owed (but not after a
     failure), at each `Connected`, and each time the tab is shown again. A session made with the shell tries its
     first read in a `cx.defer`, which runs after the shell's construction has handed `ConnectionState` its commands,
     so a shell made already connected reads its tabs.
   - **A failed read is not retried at once:** it waits for the next `Connected` or the tab shown again, so a daemon
     that refuses reads is not asked in a loop.
   - **What it asks for:** the messages after `Transcript::whole_through()`, the `seq` up to which the transcript holds
     every message. An agent's `seq`s are dense (`MAX(seq) + 1`), but events skip the messages stored while the link
     was down (they are older than the snapshot), so the last `seq` held says nothing of the ones before it.
     - A read's answer raises `whole_through` to its last row's `seq` (or its `after`), then over any held `seq`s that
       follow with no gap. An event raises it only while its `seq` follows with no gap.
     - The tail read's answer sets it to its last `seq`, although the messages before its first are not held: else
       every later read would ask from 0, be refused as too large, and walk the tail again.
     - `after` is read in the handler that owes the read (the `Connected` subscriber, the stream's end, the tab
       shown), never inside the spawned task, so a batch of events taken before the task runs cannot move it.
     - A turn's noted `seq` (`turn_after`) stays `last_seq()`.
   - **Owed while a read runs:** the session sets `read_again`; when the running read answers or fails, it reads again
     at once, after `whole_through()` as it then stands. A turn settles only on a read begun after the turn began
     settling, so a read in flight when the stream ended never settles it on an answer from before the reply was
     stored.
   - **Each message is drawn once,** whatever came first: the transcript is keyed by `seq`, and a read's answer that
     holds rows events already drew adds nothing for them.
   - No resync by daemon identity: a restarted daemon keeps its store, so `seq`s never go back, and a switch of
     runtime replaces the whole shell (`AppRoot::show_runtime` → `replace_shell`).
   - **A transcript too large:** a first read (the chat not yet ready) that the client refuses as too large
     (`ResponseTooLarge`) is read again with `last_messages(agent, 1000)` and marks the chat ready. The route has
     `after` and `limit` only, so that read walks every page and keeps the tail (Task 1). If that read is refused as
     too large too, the session sets `gave_up`: its notice stays, Send stays off, and `Connected` and the tab shown
     skip it until the tab is opened again.
   - **The notice keeps its source** (send, stream or read). A read's failure sets the notice only when no notice
     from the send or the stream is shown; a read's answer clears a notice a read set.
6. **A turn of the chat is settled only by a read** (decision 271, ruling 2).
   - A turn begins with a pending message. The stream's opening means the daemon took the message.
   - When the stream ends, or the send got no answer, the turn waits for a read after its noted `seq`; Send stays off.
   - A read answering settles it. If the stream had opened, or a stored user message after the noted `seq` has the
     sent text, the turn ends. Otherwise the text is given back.
   - Only a stored user message whose text equals the sent text counts as ours. The composer sends untrimmed, and the
     daemon stores the text as sent (`message_text`, `start_turn`).
   - **Accepted window** (fix-list 100): a turn still preparing when the read answers may store the message after its
     text was given back. The turn's reservation (`reserve_turn`) is taken before the preparation and held until the
     turn ends (`run_turn` releases it), so a resend is refused with 409 for the whole turn: a duplicate needs the
     resend to land after the turn ends, by when the stored message has usually come by its event and is drawn.
7. **Tool messages are kept in the transcript and not drawn**, as the React page did. Plan 5 adds their row.
8. **Stored rows' `TextViewState`s are made lazily, and the swap waits for them** (decision 271, W8).
   - The scroller's row renderer (`'static`, with `&mut App`) makes a row's state the first time it lays the row out,
     into `Rc<RefCell<HashMap<u64, Entity<TextViewState>>>>` shared with the view. Opening a long transcript parses
     only the rows on screen.
   - States are made only for rows that are items: a tool message has none.
   - A reply held during a turn gets its state when it is taken (`ChatsEvent::Taken`, for the seqs in `held()`, which
     are assistant messages only), so it parses in the background while the turn runs.
   - **The person's pending message** gets its state when the turn begins (`ChatsEvent::TurnBegan`), kept apart from
     the cache. When its stored message takes its place (`ChatsEvent::Claimed { seq }`), the same entity moves into
     the cache under that `seq` (same text, so the same `mine_markdown`); on `GaveBack` it is dropped. So a pasted
     text over 4 KiB never draws an empty bubble.
   - **"Parsed"** means `!state.read(cx).rendered_text().source().is_empty()`: the source trails the text last given
     to the state until that text's parse lands, while the rendered text of a reply that renders nothing stays empty
     after its parse.
   - **The swap.** After `TurnEnded { after }`, the view makes the state of every `Reply` row with `seq > after` that
     has none yet (a reply that came in the very read that settled the turn was never held), and keeps drawing the
     live state in place of those rows until each is parsed, or one second has passed. The person's own row stays
     drawn throughout. The wait ends at once when a new turn begins (`TurnBegan`), and its end drops the observations
     of those rows' states.
   - The live reply is one `TextViewState` fed by `push_str`, one call per wake with every chunk that came together.
     `Working…` is drawn until the live state is parsed. The streamed fade-in is off.
9. **The colours** (decision 271, W9; on the owner's checklist).
   - The center stays `center-pane`.
   - The person's messages: `Bubble` with `BubbleVariant::Muted` (background `muted`, text `foreground`; dark L 0.26
     on 0.22, light 0.955 on 0.985). The variant sets its own text colour.
   - The agent's replies: no bubble, text on `center-pane`.
   - The composer card: `muted` with `foreground` text; the field inside draws no fill and no border:
     `Textarea::new(&state).appearance(false)`.
10. **The relay carries 32 connections at once on a pinned-HTTPS route** (decision 271, ruling 6, applied at 32).
    - One open reply holds one carried connection for its whole life, and the default of 16 would let 15 replies
      and the events socket starve every other request.
    - The ruling said 64. The daemon closes a 33rd connection from one address at accept
      (`MAX_PER_ADDRESS`, 32, `crates/server/src/tls.rs`), so turns past 32 would carry nothing; 32 is the most that
      helps. A test in `tls.rs` ties the two.
    - Nothing caps open replies per runtime (fix-list 101). No second, non-streaming send path.
11. **The header's model and effort are the runtime's agent defaults for the agent's program**
    (`IntentsState::agent_defaults()`, `programs.of(agent.program)`; the view observes `services.intents`), until
    plan 4 gives an agent its own. A model left out may be the provider's `default_model`, so "Claude Code" alone can
    hide the model in use until then.
12. **A `dead` agent takes a message** (decision 271, B2): the daemon refuses only a closed agent, and a closed one has
    no tab. `stopped` keeps Send off, but the daemon never sets it.
13. **No header ×**: the tab has its own close (decision 271, S9).
14. **Typed text is never lost** (decision 271, S7, and its second round's ruling 9).
    - A text given back goes into an empty box as it is, and after what a box holds on a new line (`given_back`).
    - **One draft store,** `ChatsState::keep_draft`/`take_draft`: in memory, by agent, for the app's run; never on
      disk, never in a log. Each kept text is added to the agent's draft with `given_back`, so two never overwrite.
    - It takes the composer's unsent text when its tab closes, and the sent text of a session that closes with a turn
      whose stream never opened and whose stored message was not seen (no read can answer for it any more).
    - The agent's next tab starts with it in the box (`take_draft`).
    - It drops an agent's draft when the agents domain no longer holds the agent (closed), and keeps nothing for an
      agent it does not hold.
15. **A user's single line breaks become two trailing spaces** before drawing, outside fenced code (decision 271, W7):
    a backslash would show as a literal `\` at a block's end.

---

### Task 1: The client reads the chat stream

**Files:**
- Create: `crates/client/src/api/chat.rs` (with its unit tests in `#[cfg(test)] mod tests`)
- Modify:
  - `crates/client/src/api/mod.rs`: `mod chat; pub use chat::{ReplyChunk, ReplyStream, REPLY_SILENCE};`.
  - `crates/client/src/lib.rs`: re-export those three.
  - `crates/client/src/api/agents.rs`: `Client::last_messages`.
  - `crates/client/src/remote/relay.rs`: `RelayLimits::default().tls_carried` 16 → 32, with a doc line on the field
    ("at most the daemon's connections per address").
  - `crates/client/tests/relay.rs`: `the_relays_limits_are_the_designs` expects 32.
  - `crates/server/src/tls.rs` (its unit tests): one assertion tying the two.
- Test: `crates/client/tests/e2e.rs` (two new tests)

**Interfaces:**
- Produces:
  ```rust
  /// One piece of a reply, as `POST /v1/agents/{id}/chat` streams it.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ReplyChunk { Text(String), Error(String), Finish }
  /// The reply's chunks; ends after `[DONE]`, or with an error.
  pub struct ReplyStream { /* Pin<Box<dyn Stream<Item = Result<ReplyChunk, ClientError>> + Send>> */ }
  impl Stream for ReplyStream { type Item = Result<ReplyChunk, ClientError>; }
  pub const REPLY_SILENCE: Duration = Duration::from_secs(45);
  impl Client {
      /// # Errors
      /// A refusal before the stream (`ClientError::Api`, e.g. 409 `turn_in_progress`), or no answer within the
      /// long-operation total (`ClientError::Timeout`), or no connection.
      pub async fn chat(&self, id: AgentId, text: &str) -> Result<ReplyStream, ClientError>;
      /// The last `keep` messages of the agent, oldest first: every page is read, only the tail is kept.
      /// # Errors
      /// A failed page read; more than `MAX_TAIL_PAGES` pages.
      pub async fn last_messages(&self, id: AgentId, keep: usize) -> Result<Vec<ChatMessage>, ClientError>;
  }
  // in api/chat.rs, private to it and tested there; the three marked `pub(super)` are used from api/agents.rs:
  const MAX_EVENT_BYTES: usize = 1024 * 1024;
  /// Rows per page of the tail walk: small, since each page's body is bounded at `MAX_ANSWER_BYTES` (32 MiB) and a
  /// transcript too large to read whole has large messages.
  pub(super) const TAIL_PAGE: usize = 100;
  pub(super) const MAX_TAIL_PAGES: usize = 2_000;
  #[derive(Default)] struct UiStreamDecoder;
  impl UiStreamDecoder {
      fn push(&mut self, bytes: &[u8]) -> Vec<Result<ReplyChunk, ClientError>>;
      fn is_done(&self) -> bool;
  }
  fn reply_stream<S, B>(bytes: S, silence: Duration) -> ReplyStream
  where S: Stream<Item = Result<B, ClientError>> + Send + 'static, B: AsRef<[u8]> + Send + 'static;
  /// `fetch(after)` gives the page after `after`, of at most `page` rows.
  pub(super) async fn keep_last<F, Fut>(fetch: F, page: usize, keep: usize, max_pages: usize)
      -> Result<Vec<ChatMessage>, ClientError>
  where F: FnMut(u64) -> Fut, Fut: Future<Output = Result<Vec<ChatMessage>, ClientError>>;
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests.** In `chat.rs`'s tests (the golden file is
  `include_str!("../../../server/tests/fixtures/ui_stream_golden.sse")`):
  - `the_golden_stream_is_its_text_then_finish`: one `push` of the whole file gives
    `[Text("Hello"), Text(" \"world\"\nCafé"), Finish]`, all `Ok`, and `is_done()`.
  - `the_golden_stream_split_at_every_byte_is_the_same`: one byte per `push` (so `é` is split) gives the same three.
  - `crlf_lines_are_the_same`: the golden file with `\n` made `\r\n` gives the same three.
  - `keep_alives_and_unknown_chunk_types_give_nothing`: `": keep-alive\n\n"`,
    `data: {"type":"reasoning-delta","id":"r","delta":"x"}`, `data: {"type":"start","messageId":"m"}` give `[]`.
  - `an_error_chunk_gives_its_text`: `data: {"type":"error","errorText":"The agent stopped unexpectedly."}` gives
    `[Ok(Error("The agent stopped unexpectedly."))]`.
  - `a_data_line_that_is_not_json_is_a_decode_error`: `data: {nope\n\n` gives one `Err(ClientError::Decode { .. })`.
  - `an_event_over_the_bound_is_too_large`: `data: ` followed by `MAX_EVENT_BYTES + 1` bytes with no blank line gives
    one `Err(ClientError::ResponseTooLarge { limit_bytes: MAX_EVENT_BYTES })`, and the decoder `is_done()`.
  - `nothing_after_done_is_read`: `[DONE]` then a `text-delta` gives nothing for the delta.
  - `a_body_that_ends_before_finish_is_a_lost_connection` (tokio): `reply_stream` over one `text-delta` and then the
    end yields `Ok(Text(..))`, then an `Err(e)` with `e.is_connection_lost()`, then `None`.
  - `silence_past_the_limit_is_a_lost_connection` (`#[tokio::test(start_paused = true)]`):
    - a body that sends `: keep-alive` every 15 s for 120 s yields nothing and no error;
    - then 45 s of nothing yields one `Err(e)` with `e.is_connection_lost()`, then `None`.
  - `keep_last_walks_every_page_and_keeps_the_tail` (tokio): a `fetch` over 7 messages with `page` 3 (`after` → the
    next 3) and `keep` 4 gives seqs 4 to 7, oldest first, after 3 fetches.
  - `keep_last_stops_at_its_page_bound`: a `fetch` that never ends (each page full, seqs rising) with `max_pages` 5
    gives `Err(ClientError::ResponseTooLarge { .. })` after 5 fetches.

  In `crates/server/src/tls.rs`' tests, `the_relay_carries_no_more_than_one_address_may_hold`:
  `assert!(smithagents_client::remote::RelayLimits::default().tls_carried <= MAX_PER_ADDRESS)` (the client is a
  dev-dependency of the server).

  In `crates/client/tests/relay.rs`, `the_relays_limits_are_the_designs` expects `tls_carried: 32`.

  In `e2e.rs` (pattern of `chat_flow_end_to_end`):
  - `chat_streams_the_reply_that_is_then_stored`: `client.chat(agent.id, "hello")` is collected to its end; the joined
    `Text`s equal `fx.reply`, the last item is `Ok(ReplyChunk::Finish)`, and there is no `Err`; then
    `chat(&client, agent.id)` is `[said(Role::User, "hello"), said(Role::Assistant, &fx.reply)]`.
  - `last_messages_keeps_the_newest`: after two turns (`"one"`, `"two"`), `client.last_messages(agent.id, 2)` is
    `[said(Role::User, "two"), said(Role::Assistant, &fx.reply)]`.

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-client chat` fails to compile on `UiStreamDecoder`,
  `ReplyChunk` and `Client::chat`; the relay and TLS tests fail on 16.

- [ ] **Step 4: Implement.**
  - `chat` builds `self.http.post(self.url(&format!("/v1/agents/{id}/chat"))).json(&SendMessageRequest { text:
    text.to_owned() })`.
  - It awaits `send_inner(request)` inside `tokio::time::timeout(self.timeouts.long_total, …)`. It sets no reqwest
    per-request timeout (that would also bound the body). A timeout is `ClientError::Timeout`.
  - It hands `response.bytes_stream()` (errors through `from_reqwest`) to `reply_stream(…, REPLY_SILENCE)`.
  - `reply_stream` keeps the decoder. After `[DONE]`, or after a decoder error, it ends. A body that ends with no
    `Finish` seen ends with `ClientError::Transport("the reply ended before it finished")`.
  - It waits on each read with `tokio::time::timeout(silence, …)`; a silence ends it with
    `ClientError::Transport("no data on the reply for 45 s")`.
  - The decoder keeps a byte buffer and cuts events at a blank line (`\n\n` or `\r\n\r\n`). It decodes UTF-8 per
    whole line, so a split character is never decoded alone. When the buffer holds more than `MAX_EVENT_BYTES`
    without a blank line, it gives `ResponseTooLarge` and is done.
  - JSON types: `{"type":"text-delta","delta"}`, `{"type":"error","errorText"}` and `{"type":"finish"}`. Every other
    `type` is skipped.
  - `last_messages` is `keep_last(|after| self.messages_page(id, after, TAIL_PAGE as u32), TAIL_PAGE, keep,
    MAX_TAIL_PAGES)`. `keep_last` keeps a `VecDeque` of at most `keep`, and stops at a page shorter than `page` or
    whose last `seq` does not rise. (200,000 messages at most; past that the chat says why and is not ready.)

- [ ] **Step 5: Run to pass,** then `cargo fmt --all`, and clippy with the six lints for `smithagents-client` and
  `smithagents-server`.

- [ ] **Step 6: The full check, then commit** `feat(client): read the reply a chat message streams`.

### Task 2: The link's chat commands and their fake

**Files:**
- Create: `crates/app/src/link/chat.rs` (with its unit tests in `#[cfg(test)] mod tests`),
  `crates/app/tests/common/chat.rs`, `crates/app/tests/chat_link.rs`, `crates/app/tests/chat_link_log.rs` (ONE test,
  as `monitors_log.rs` sets its subscriber once)
- Modify:
  - `crates/app/src/link.rs`: `mod chat; pub use chat::{ChatCommands, ReplyChunks};`, and `Commander::stream` beside
    `Commander::run`. (`link/chat.rs`, a child module, uses `tell_if_lost` from it as is.)
  - `crates/app/src/shell.rs`: `ShellOptions::chat_commands`, handed to `ConnectionState` only (not to the facade's
    state, unlike `vocabulary_commands`).
  - `crates/app/src/shell_state/domains.rs`: `ConnectionState::{set_chat_commands, chat_commands}`.
  - `crates/app/tests/common/mod.rs`: `pub mod chat;`.

**Interfaces:**
- Consumes: Task 1's `Client::chat`, `Client::last_messages`, `ReplyChunk`.
- Produces:
  ```rust
  pub type ReplyChunks = LocalBoxStream<'static, Result<ReplyChunk, LinkError>>;
  /// What a chat asks of the daemon. `DaemonLink` is the production implementation; headless tests
  /// inject a fake through `ShellOptions::chat_commands`. Futures are `'static` and need not be `Send`.
  pub trait ChatCommands {
      /// The stored messages of `agent` after `after_seq`, every page. Reads only.
      fn messages(&self, agent: AgentId, after_seq: u64)
          -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>>;
      /// The last `keep` messages of `agent`. Reads only.
      fn last_messages(&self, agent: AgentId, keep: usize)
          -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>>;
      /// Sends `text` and answers, once the daemon has taken it, with the reply's chunks.
      /// Dropping the chunks stops reading at once; the turn goes on in the daemon.
      fn chat(&self, agent: AgentId, text: String)
          -> LocalBoxFuture<'static, Result<ReplyChunks, LinkError>>;
  }
  pub chat_commands: Option<Rc<dyn ChatCommands>>            // in ShellOptions
  pub fn chat_commands(&self) -> Option<&dyn ChatCommands>   // ConnectionState: the fake, else the link
  // in link/chat.rs, unit-tested there; `open_and_forward` is `pub(super)` for `Commander::stream` in link.rs:
  /// The task `Commander::stream` spawns on the link's runtime: awaits `opening` (in production
  /// `client.chat(agent, &text)`) against `answer.cancellation()`, answers it, then forwards the reply.
  pub(super) async fn open_and_forward<F, S>(
      opening: F,
      answer: futures::channel::oneshot::Sender<Result<(), LinkError>>,
      tx: tokio::sync::mpsc::UnboundedSender<Result<ReplyChunk, LinkError>>,
      lost: Option<Arc<Notify>>, // the remote link's, as `Commander::run` has it; passed to `tell_if_lost`
  ) where F: Future<Output = Result<S, ClientError>>, S: Stream<Item = Result<ReplyChunk, ClientError>> + Unpin;
  async fn forward_reply<S>(
      chunks: S,
      tx: tokio::sync::mpsc::UnboundedSender<Result<ReplyChunk, LinkError>>,
      lost: Option<Arc<Notify>>,
  ) where S: Stream<Item = Result<ReplyChunk, ClientError>> + Unpin;
  // tests/common/chat.rs
  pub struct FakeChat;
  impl FakeChat {
      pub fn new() -> Rc<Self>;
      pub fn store(&self, agent: AgentId, messages: Vec<ChatMessage>); // what the reads answer, `seq > after`
      pub fn reply(&self) -> futures::channel::mpsc::UnboundedSender<Result<ReplyChunk, LinkError>>; // the next chat opens at once
      pub fn refuse(&self, error: LinkError);                          // the next chat answers `error`
      pub fn later(&self) -> futures::channel::oneshot::Sender<Result<ReplyChunks, LinkError>>; // the test answers it
      pub fn pause_reads(&self); pub fn release_reads(&self);          // reads wait while paused, and answer
                                                                       // what was stored when they were called
      pub fn fail_reads(&self, error: Option<LinkError>);              // reads answer `error` while set
      pub fn too_large(&self, agent: AgentId);                          // `messages(agent, 0)` answers ResponseTooLarge
      pub fn tail_too_large(&self, agent: AgentId);                     // `last_messages(agent, _)` does too
      pub fn sent(&self) -> Vec<(AgentId, String)>;
      pub fn reads(&self) -> Vec<(AgentId, u64)>;                      // `messages` calls
      pub fn tail_reads(&self) -> Vec<(AgentId, usize)>;               // `last_messages` calls
  }
  pub fn message(agent: AgentId, seq: u64, role: Role, text: &str) -> ChatMessage;
  pub fn turn_in_progress() -> LinkError; // LinkError::Client(ClientError::Api { status: 409, code: "turn_in_progress", .. })
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests.**
  In `link/chat.rs`' unit tests (tokio):
  - `a_forwarder_ends_when_its_receiver_goes_while_the_body_waits`: `forward_reply` over `futures::stream::pending()`
    with `lost` `None`; the receiver is dropped; the forwarder's future completes within 1 s and sent nothing.
  - `an_opening_ends_when_its_caller_goes`: `open_and_forward` over `futures::future::pending()`; the answer's
    receiver is dropped; the task completes within 1 s.
  - `an_opening_that_loses_its_connection_tells_the_link`: an opening that answers
    `Err(ClientError::Transport(..))` (one whose `is_connection_lost()` is true) with `lost` `Some(notify)`:
    `notify.notified()` completes within 1 s, and the answer is that error as `LinkError::Client`.

  In `crates/app/tests/chat_link.rs`, against this build's daemon, with `FAKE_CLAUDE_FIXTURE` set to
  `claude_stream_hello.jsonl` (as `intent_link.rs` does). The repository and agent are made by a second client, as
  `tests/link.rs` makes them.
  - `a_message_sent_through_the_link_streams_its_reply_and_is_stored`:
    - the joined `Text`s of `link.chat(agent.id, "hello".into())` are `"Hi! How can I help you today?"`, and the last
      item is `Ok(ReplyChunk::Finish)`;
    - `link.messages(agent.id, 0)` gives the roles and texts `[(User, "hello"), (Assistant, "Hi! How can I help you today?")]`;
    - `link.messages(agent.id, first_seq)` gives only the assistant one;
    - `link.last_messages(agent.id, 1)` gives only the assistant one.
  - `a_second_message_during_a_turn_is_turn_in_progress`: with `FAKE_CLAUDE_SLEEP` 30, the PID file, and a copy of
    `tests/link.rs`' private `KillPidFile` guard, a second `chat` while the first is open answers
    `Err(LinkError::Client(ClientError::Api { status: 409, code, .. }))` with `code == "turn_in_progress"`.
  - `a_reply_stream_dropped_early_leaves_the_turn_to_finish`: the chunks are dropped as soon as `chat` answers.
    Within `WAIT`, `messages(agent.id, 0)` holds the assistant reply.

  In `crates/app/tests/chat_link_log.rs`, `the_link_logs_no_chat_text_and_no_token`: TRACE capture as
  `monitors_log.rs` does; a fixture written into the test's scratch folder is `claude_stream_hello.jsonl` with its
  reply text replaced by a canary; the sent text is another canary; after `link.chat` to its end and
  `link.messages(agent, 0)`, the log holds neither canary and not the daemon token (read from the lockfile).

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test chat_link` fails to compile on `ChatCommands`.

- [ ] **Step 4: Implement.**
  - `messages` and `last_messages` run the client's reads through `Commander::run`.
  - `chat` uses `Commander::stream`. It takes the same client-and-`lost` lookup as `run` (`NotConnected` when not
    connected), makes the `tokio::sync::mpsc` pair and the `oneshot` pair on the UI's side, and spawns on the link's
    runtime `open_and_forward(client.chat(agent, &text), answer, tx, lost)`.
  - `open_and_forward` selects the opening against `answer.cancellation()`, so a caller that goes (its tab closed)
    ends the task and the request at once, not after up to 30 minutes. The daemon's send runs detached
    (`run_detached`), so the turn goes on. An opening error passes through `tell_if_lost` and is the answer. When the
    opening succeeds but the answer cannot be delivered, the response is dropped at once; otherwise it runs
    `forward_reply`.
  - `forward_reply` sends each item, mapped into `LinkError::Client`, through a `tokio::sync::mpsc` unbounded channel.
    It selects on `tx.closed()` beside the next item, so the receiver's going ends it with no further read. On an
    `Err` it calls `tell_if_lost(&error, lost.as_deref())`.
  - The UI's side awaits the `oneshot`; on `Ok(())` it answers
    `futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed_local()`.
  - `FakeChat` keeps its state in `RefCell`s; a `chat` with nothing queued panics, naming the agent.

- [ ] **Step 5: Run to pass,** then fmt and clippy with the six lints.

- [ ] **Step 6: The full check, then commit** `feat(app): the link sends a chat message and streams its reply`.

### Task 3: The transcript and the chat's texts (pure)

**Files:**
- Create: `crates/app/src/chat_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod chat_vm;`)
- Test: `crates/app/tests/chat_vm.rs`

**Interfaces:**
- Produces:
  ```rust
  #[derive(Debug, Default)] pub struct Transcript;
  impl Transcript {
      pub fn last_seq(&self) -> u64;                             // every stored message, tools included
      /// The `seq` up to which every message is held (0 before any read has answered).
      pub fn whole_through(&self) -> u64;
      /// Events: the seqs new to it; a `seq` held already is kept once. Raises `whole_through` only over
      /// `seq`s that follow it with no gap.
      pub fn take(&mut self, messages: Vec<ChatMessage>) -> Vec<u64>;
      /// A read's answer for `after`: as `take`, then `whole_through` becomes the largest of itself, `after` and
      /// the last row's `seq`, and then rises over any held `seq`s that follow with no gap.
      pub fn take_read(&mut self, after: u64, messages: Vec<ChatMessage>) -> Vec<u64>;
      /// The tail read's answer: as `take`, then `whole_through` becomes its last row's `seq`.
      pub fn take_tail(&mut self, messages: Vec<ChatMessage>) -> Vec<u64>;
      pub fn begin_turn(&mut self, text: String);                 // notes last_seq(), shows `text` as mine, streaming
      pub fn stream_opened(&mut self);                            // the daemon took the message
      pub fn push_text(&mut self, text: &str);
      pub fn stream_ended(&mut self);                             // streaming -> settling; also for a send with no answer
      pub fn settle(&mut self) -> Settled;                        // after a read past the noted seq was taken
      pub fn refuse_turn(&mut self) -> Option<String>;            // a refusal: the sent text; no trace left
      pub fn is_streaming(&self) -> bool;
      pub fn is_settling(&self) -> bool;
      pub fn live_text(&self) -> Option<&str>;                    // Some while a turn of this chat runs
      pub fn turn_after(&self) -> Option<u64>;                    // `last_seq()` when the turn began
      pub fn held(&self) -> Vec<u64>;                             // the running turn's held assistant seqs (no tools)
      pub fn pending_text(&self) -> Option<&str>;                 // the sent text while no stored message took its place
      pub fn claimed(&self) -> Option<u64>;                       // the stored user message that took its place
      /// The sent text when the turn's stream never opened and no stored message took its place: what a closing
      /// session keeps as the draft.
      pub fn unsettled_text(&self) -> Option<&str>;
      pub fn items(&self) -> Vec<ChatItem<'_>>;
  }
  #[derive(Debug, PartialEq, Eq)]
  pub enum Settled { Ended, GaveBack(String) }
  #[derive(Debug, PartialEq, Eq)]
  pub enum ChatItem<'a> {
      Mine { seq: Option<u64>, text: &'a str },
      Reply { seq: u64, text: &'a str },
      Live { text: &'a str },
  }
  pub fn status_sentence(state: AgentState) -> Option<&'static str>;
  pub fn empty_lines(agent: &Agent) -> (String, String);
  pub fn header_detail(agent: &Agent, defaults: Option<&AgentDefaults>) -> String;
  pub fn send_allowed(text: &str, busy: bool, state: AgentState, connected: bool) -> bool;
  pub fn placeholder(agent: &Agent) -> String;
  /// A user's text as the markdown to draw: each single line break outside fenced code gets two trailing spaces,
  /// since a soft break reflows to a space.
  pub fn mine_markdown(text: &str) -> String;
  /// What a given-back text makes of the box: `text` into an empty box, else the box, a new line, then `text`.
  pub fn given_back(box_text: &str, text: &str) -> String;
  pub const WORKING: &str; pub const STILL_WORKING: &str; pub const LOST: &str; pub const NO_ANSWER: &str;
  pub const SEND_LABEL: &str;
  ```
- The items rule, which is the code to write:
  - Stored `user` and `assistant` messages, in `seq` order. `tool` messages are held but are no item.
  - While a turn runs (from `begin_turn` until it is settled or refused):
    - `assistant` messages with `seq > turn_after` are not items;
    - the sent text is `Mine { seq: None }` until a stored `user` message with `seq > turn_after` and text equal to
      the sent text comes; that one takes its place. A `user` message with other text is an item of its own.
    - `Live` is last while streaming (its text may be empty), and while settling when its text is not empty.
  - `settle`: if the stream opened or a stored user message after `turn_after` has the sent text, the turn ends
    (`Ended`); otherwise `GaveBack(sent text)` and no trace is left.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** (`common::chat::message` builds messages):
  - `the_transcript_orders_by_seq_and_keeps_each_message_once`: `take` of 3, 1, 2, then 2 again. The items are in
    order, and the second `take` returns `[]`. A `take_read(0, ..)` of 1 to 4 after that returns `[4]`, and each of 1
    to 4 is one item.
  - `whole_through_follows_reads_and_events_with_no_gap`:
    - a new transcript: 0; `take([7])`: still 0 (a failed first read, then an event);
    - `take_read(0, 1..=7)`: 7; `take([8])`: 8; `take([10])`: 8 (a gap);
    - `take_read(8, [9])`: 10 (it rises over the held 10);
    - `take_read(10, [])`: 10;
    - on another transcript, `take_tail(901..=1000)`: 1000.
  - `a_claimed_message_is_noted`: `begin_turn("hi")`: `pending_text() == Some("hi")`, `claimed() == None`; `take` of
    user seq 3 `"hi"`: `pending_text() == None`, `claimed() == Some(3)`.
  - `only_a_send_never_taken_is_unsettled`: `begin_turn("hi")`: `unsettled_text() == Some("hi")`, also after
    `stream_ended` with no opening; after `stream_opened` it is `None`; on another transcript, after user seq 3
    `"hi"` is taken it is `None`.
  - `tool_messages_are_held_but_are_no_item`: a `tool` at seq 2 is no item; `last_seq()` is 2; during a turn, a tool
    at seq 5 is not in `held()`.
  - `a_sent_message_shows_as_mine_until_the_stored_one_comes`: `begin_turn("hi")` gives
    `[.., Mine { seq: None, text: "hi" }, Live { text: "" }]`; then `take` of user seq 3 `"hi"` gives
    `Mine { seq: Some(3), .. }`.
  - `a_later_user_message_with_other_text_is_not_ours`: during the turn, user seq 3 `"from elsewhere"` is its own
    `Mine { seq: Some(3) }`, and `Mine { seq: None, text: "hi" }` stays.
  - `stored_replies_of_the_running_turn_are_held_until_it_settles`:
    - during the turn, assistant seq 4 is no item, and `held() == [4]`;
    - `push_text("Hi")` gives `Live { text: "Hi" }`;
    - `stream_opened`, `stream_ended`: `Live { text: "Hi" }` stays;
    - `settle() == Ended` gives `[Mine { seq: Some(3) }, Reply { seq: 4, text: "Hi" }]` with no `Live`.
  - `a_reply_stored_before_the_user_s_own_message_is_still_held`: assistant seq 4 is taken before user seq 3; neither
    shows twice, and the reply shows only after `settle`.
  - `replies_from_before_the_turn_stay_drawn`.
  - `a_refused_turn_gives_its_text_back_and_leaves_no_trace`: `refuse_turn()` is `Some("hi")`, and the items are as
    before `begin_turn`.
  - `an_unanswered_turn_is_settled_by_what_the_read_found`:
    - `begin_turn("hi")`, `stream_ended` (never opened): `Mine { seq: None }`, no `Live`;
    - with user seq 3 `"hi"` taken, `settle() == Ended`;
    - with nothing taken, `settle() == GaveBack("hi")` and no trace;
    - with user seq 3 `"other"` taken, `settle() == GaveBack("hi")`, and seq 3 stays its own item.
  - `status_sentences_follow_the_state`: every status row of the Texts table; `Idle` and `Done` are `None`; `Dead` is
    `Some("This agent stopped unexpectedly.")`.
  - `the_empty_state_names_the_agent_and_its_session`:
    - `harness_session_id: None` gives `("Say something to Earth.", "Its first message starts a session.")`;
    - `Some("6ba214dc-1111-…")` gives `"This chat is session 6ba214dc; every message resumes it."`.
  - `the_header_detail_is_the_program_then_the_defaults`:
    - no defaults gives `"Claude Code"`;
    - `opus` with `Effort::High` gives `"Claude Code · opus · thinking high"`;
    - only `Effort::Max` gives `"Claude Code · thinking max"`.
  - `sending_is_allowed_only_with_text_and_a_free_connected_agent`:
    - `false` for `"   "`, while busy, for `Working`, `Quiet` and `Stopped`, and when not connected;
    - `true` for `Idle`, `Done`, `Waiting`, `Blocked` and `Dead` with text.
  - `a_user_s_line_breaks_are_kept`:
    - `mine_markdown("a\nb") == "a  \nb"`; `"a\n\nb"` is unchanged; the lines inside a fenced block (` ``` `) are
      unchanged;
    - `"- a\n- b"`, `"a\n```\nx\n```"` and `"a\n# h"`, parsed with `TextViewState::markdown` in a
      `#[gpui_kit::test]`, have a `rendered_text()` with no `\`.
  - `a_given_back_text_never_replaces_typing`: `given_back("", "hi") == "hi"`; `given_back("new", "hi") == "new\nhi"`.

- [ ] **Step 3: Run to fail** (`cargo test -p smithagents-app --test chat_vm`: unresolved `chat_vm`).

- [ ] **Step 4: Implement** in `chat_vm.rs`: a `BTreeMap<u64, ChatMessage>`, `whole_through`, and an optional turn
  with its phase (streaming or settling), its noted `seq`, its sent text, its claimed `seq`, whether its stream
  opened, and its live text.
  `Effort::word`, `AgentProgram::name` and `ProgramSettings::of` give the header's words.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the chat's transcript and texts`.

### Task 4: `ChatsState`: one chat per open tab, its reads and its stream

**Before this task, take `main` again** (header).

**Files:**
- Create: `crates/app/src/shell_state/chats.rs`
- Modify:
  - `crates/app/src/shell_state/mod.rs`.
  - `crates/app/src/shell_state/domains.rs`: `WorkspaceAgentsEvent::MessageAppended(ChatMessage)`, emitted where
    `message_appended` reaches the tabs; the enum's derive loses `Eq` (`ChatMessage` is `PartialEq` only; nothing
    compares the events); `ShellServices::chats`.
  - `crates/app/src/shell_state/facade.rs`: `chats` made with the other domains.
  - `crates/app/src/shell.rs`: the subscription to `WorkspaceAgentsEvent` gains a `_ => {}` arm.
  - `crates/app/src/model.rs`: the comment over the ignored `MessageAppended` and `TurnDelta` becomes "Chat content
    belongs to the chats domain, which takes it from the agents domain."
  - If one of them counts requests or log lines: `crates/app/tests/app_root.rs`, `menu_and_keys.rs` and
    `hosts_log.rs` (each opens tabs on a shell with a link, so each tab now reads its transcript; the new log lines
    are kinds only).
- Test: `crates/app/tests/chats_state.rs`, `crates/app/tests/chat_log.rs` (ONE test)

**Interfaces:**
- Consumes: Task 2's `ChatCommands`, `FakeChat`; Task 3's `Transcript`, `Settled`, `send_allowed`.
- Produces:
  ```rust
  pub struct ChatsState;
  pub enum ChatsEvent {                              // no Eq: carries text
      TurnBegan { agent: AgentId },                  // a send began; the pending text is `transcript.pending_text()`
      Text { agent: AgentId, text: String },         // the chunks of one wake, joined
      Taken { agent: AgentId, seqs: Vec<u64> },      // stored messages new to the transcript
      Claimed { agent: AgentId, seq: u64 },          // the stored user message took the pending one's place
      TurnEnded { agent: AgentId, after: u64 },      // the turn's reply rows are those with seq > after
      GaveBack { agent: AgentId, text: String },     // the sent text, for the box (`given_back`)
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ChatNotice { StillWorking, Lost, NoAnswer, Daemon(String) }
  impl ChatNotice { pub fn text(&self) -> String; }
  // private to chats.rs: where the shown notice came from
  enum NoticeFrom { Send, Stream, Read }
  impl ChatsState {
      pub fn transcript(&self, agent: AgentId) -> Option<&Transcript>;
      pub fn notice(&self, agent: AgentId) -> Option<&ChatNotice>;
      /// The first read of `agent`'s transcript has answered.
      pub fn ready(&self, agent: AgentId) -> bool;
      /// Whether a read of `agent` is owed.
      pub fn owes_read(&self, agent: AgentId) -> bool;
      /// Sends `text` when `ready`, no turn runs, and `send_allowed`; false (nothing sent) otherwise.
      pub fn send(&mut self, agent: AgentId, text: String, cx: &mut Context<Self>) -> bool;
      /// Adds a non-empty `text` to the agent's draft (`given_back`); nothing for an agent the agents domain
      /// does not hold.
      pub fn keep_draft(&mut self, agent: AgentId, text: String, cx: &App);
      pub fn take_draft(&mut self, agent: AgentId) -> Option<String>;
      /// The center's call when a tab closes: closes the session if it is still open (keeping its unsettled text),
      /// then keeps `box_text`. So the sent text comes first in the draft whichever observer ran first.
      pub fn close_tab(&mut self, agent: AgentId, box_text: String, cx: &mut Context<Self>);
  }
  pub chats: Entity<ChatsState>   // in ShellServices
  ```
- Behaviour:
  - **Sessions follow the tabs.** It observes the agents domain and keeps one session per id in `tabs()`, those
    present when it is made included. A session is dropped when its tab closes (an agent closed by `AgentUpdated`
    with `closed_at`, or `AgentClosed`, closes its tab through `remove_agent`); its reader task goes with it, and the
    turn goes on. A session that closes with a turn whose stream never opened and whose stored message was not seen
    (`unsettled_text()` is `Some`) keeps that text with `keep_draft` (which keeps nothing for a closed agent).
  - **Events.** It subscribes to `WorkspaceAgentsEvent::MessageAppended` and `take`s each into its agent's session,
    then emits `Taken` with the new seqs, and `Claimed` when `claimed()` became `Some`.
  - **The owed-read rule** (Decision 5).
    - **Owed:** when the session is made, after each `ConnectionEvent::Connected` (subscribed on
      `services.connection`), after a stream ends, after a send with no answer, and after a failed read.
    - **Tried** only when the connection domain's state is `Connected` and no read of the session runs, the tail read
      included: when it becomes owed (but not after a failure), at each `Connected`, and when the agents domain's
      `active_tab()` becomes the session's agent. While the state is not `Connected` it waits for the next
      `Connected`, so a snapshot that comes before the link can serve a read starts none.
    - **At construction,** the sessions of the tabs already open try their reads in a `cx.defer`: `chats` is made
      with the other domains before the shell hands `ConnectionState` its injected commands.
    - **It reads** `messages(agent, whole_through())`, with `after` read in the handler that tries the read, before
      the task is spawned. Its answer goes through `take_read(after, ..)`.
    - **Owed while a read runs:** the session sets `read_again`; when the running read answers or fails, it reads
      again at once.
    - **Which read settles a turn:** the session counts the reads it starts. `stream_ended` notes the count; `settle`
      runs only on the answer of a read started after that.
    - **An answer:** `take_read`, `Taken` (and `Claimed`), `ready = true`, the read no longer owed (unless
      `read_again`), a notice from a read cleared; then, if the turn is settling and the read may settle it,
      `settle`: `Ended` emits `TurnEnded { after: turn_after }`; `GaveBack(text)` emits `GaveBack`.
    - **A failure:** the read stays owed and waits for the next `Connected` or the tab shown again. When no notice
      from the send or the stream is shown, the notice (from the read) is `Lost` for a lost connection or
      `NotConnected`, else `Daemon(command_error_text(&e))`. Nothing drawn is cleared.
    - **Too large:** a read from 0 answered `ResponseTooLarge` is followed by `last_messages(agent, 1000)`, whose
      answer goes through `take_tail`, then as an answer. If that one is `ResponseTooLarge` too, the session sets
      `gave_up`: its notice stays, and `Connected` and the tab shown skip it until its tab is opened again.
  - **`send`:** `begin_turn`, clear the notice, emit `TurnBegan`, then `chat`.
    - **A refusal** (`LinkError::Client(ClientError::Api { .. })`, or `LinkError::NotConnected`): `refuse_turn`,
      `GaveBack`, and the notice (from the send) `StillWorking` for 409 `turn_in_progress`, `Lost` for
      `NotConnected`, else `Daemon(command_error_text(&e))`.
    - **Any other error** (a timeout, a lost connection): `stream_ended`, the notice (from the send) `NoAnswer` for
      `ClientError::Timeout` else `Lost`, and the read is owed.
    - **An open stream:** `stream_opened`.
  - **The stream:**
    - Each wake takes every ready item (`now_or_never` until none). The `Text`s are joined into one `push_text` and
      one `Text` event.
    - `Error(t)` sets the notice (from the stream) `Daemon(shown_text(t))`.
    - `Finish`, the end, or an `Err` (once, whichever comes first; later items are ignored): `stream_ended`, and the
      read is owed. An `Err` that is not a lost connection (decode, too large) sets the notice (from the stream)
      `Daemon(command_error_text(&e))`; a lost one sets `Lost`.
  - **Drafts** (Decision 14): `keep_draft` adds a non-empty text to the agent's draft with `given_back`, for an agent
    the agents domain holds; `take_draft` hands it back once. When the agents domain no longer holds an agent, its
    draft is dropped. Drafts are never written to disk or logged.
  - **The log:** `tracing::debug!` with the agent id and a kind (`"sent"`, `"refused"`, `"unanswered"`, `"ended"`,
    `"gave_back"`, `"read_failed"`) and `LinkError::logged()`. Nothing else.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** in `chats_state.rs`. The shell is opened with `FakeChat`, with tabs opened
  as `tests/tabs_ui.rs` opens them (its own copy of the harness, which seeds the model connected). **A reconnect** is
  the link's own order: `ConnectionChanged(Reconnecting)`, `Snapshot { .. }`, `ConnectionChanged(Connected)` (a
  `Connected` on a shell already connected emits no `ConnectionEvent`). The tests read
  `shell.read(cx).services().chats`.
  - `opening_a_tab_reads_its_whole_transcript`: `reads() == [(earth, 0)]`, and the items are the stored ones.
  - `a_shell_opened_with_tabs_reads_each`: a model with Earth's and Mercury's tabs, seeded connected, gives one read
    for each after the first frame.
  - `reads_are_owed_and_retried_by_one_rule`, one table, each row its own shell:

    | Row | What happens | What is read |
    |---|---|---|
    | a | `ConnectionChanged(Reconnecting)`, `OpenTab(earth)`, `Snapshot { .. }`, `ConnectionChanged(Connected)` (this pins the guard on the connection's state; `ChatsState` reads no connection info) | none before `Connected`; exactly one after it |
    | b | the first read fails (`fail_reads`); `fail_reads(None)`; then Mercury's tab is shown and Earth's again | `owes_read(earth)` and a `Lost` or `Daemon` notice after the failure; one more read when Earth is shown; then `ready(earth)` and `notice(earth)` is `None` |
    | c | a send answered `ClientError::Timeout`; its read fails; `fail_reads(None)`; a reconnect | the read after `Connected` finds user `"hi"`: the turn ends, no `GaveBack` |
    | d | stored 1 to 5 read; a reconnect | the read is `(earth, 5)` |
    | e | the first read answers `ResponseTooLarge` (`too_large`) | `tail_reads() == [(earth, 1000)]`, and `ready(earth)` |
    | e2 | row (e), then a reconnect | the read is `(earth, N)`, N the tail's last `seq`; `tail_reads()` stays at one |
    | f | the first read fails; `MessageAppended` seq 7 comes; `fail_reads(None)`; Earth's tab is shown again | the read is `(earth, 0)`, and the items hold 1 to 7 |
    | g | stored 1 to 5 read; 6 to 8 stored while the link is down; a reconnect, then `MessageAppended` seq 9 | the read is `(earth, 5)`, and the items hold 1 to 9 |
    | h | stored 1 to 5 read; 6 to 10 stored while the link is down; `pause_reads`; a reconnect (the read is called, `(earth, 5)`); `MessageAppended` 9 and 10 drawn; `release_reads` | the items hold 1 to 10, each exactly once |

  - `a_failed_read_never_clears_what_is_drawn`: a later read fails; the items are unchanged.
  - `a_message_appended_reaches_the_chat_of_its_agent_only`.
  - `closing_a_tab_drops_its_chat`: `transcript(earth)` is `None`.
  - `an_agent_closed_mid_reply_drops_its_chat`: `AgentUpdated` with `closed_at` set during a stream, and `AgentClosed`
    in another shell: the session is gone, and the reply sender `is_closed()`.
  - `a_send_streams_into_its_chat_and_ends_with_the_stored_reply`: the reply sender sends `Text("Hi")`,
    `Text(" there")` and `Finish`, and the fake stores user 1 and assistant 2. Mid-way, `live_text() == Some("Hi
    there")`. At the end the items are `[Mine { seq: Some(1) }, Reply { seq: 2, text: "Hi there" }]`, and one
    `TurnEnded { after: 0 }` came.
  - `the_live_reply_stays_until_a_read_after_it_answers`: with `pause_reads`, after `Finish` there is still a `Live`;
    after `release_reads` there is none.
  - `the_reply_shows_once_whichever_comes_first`: assistant 2's `MessageAppended` comes (a) before the first chunk and
    (b) after `Finish`. Both end with exactly one `Reply { seq: 2 }`.
  - `chunks_that_arrive_together_are_one_text_event`: three `Text`s are sent before a frame; exactly one
    `ChatsEvent::Text` arrives, with their joined text.
  - `finish_then_the_end_settles_once`: `Finish`, then the sender dropped: one read, one `TurnEnded`.
  - `a_read_in_flight_when_the_stream_ends_does_not_settle_it`: during a stream, a reconnect starts a read that
    `pause_reads` holds; `Finish` comes; the fake stores user 1 and assistant 2; `release_reads`. The held read's
    answer (without 2) leaves `Live` drawn and emits no `TurnEnded`; the read made at once after it settles the turn:
    one `TurnEnded`, one `Reply { seq: 2 }`.
  - `a_failed_read_is_not_retried_in_a_loop`: with `fail_reads` set, after the first failure `reads()` stays at one
    entry over several frames, and grows by one at the next reconnect.
  - `a_read_failure_does_not_hide_the_stream_s_sentence`: an `Error("The agent stopped unexpectedly.")` chunk, then
    `Finish`; the read after it fails: the notice is still `Daemon("The agent stopped unexpectedly.")`.
  - `a_transcript_too_large_twice_is_not_read_again`: `too_large(earth)` and `tail_too_large(earth)`: after two reconnects and Earth's tab shown again, `reads()` and `tail_reads()` each hold
    one entry.
  - `a_busy_agent_refuses_and_gives_the_text_back`: `refuse(turn_in_progress())` gives `TurnBegan`, then
    `GaveBack { text: "hi" }`, notice `StillWorking`, and no `Mine` item.
  - `a_claimed_message_is_announced`: during a send, user seq 1 `"hi"` by `MessageAppended` gives one
    `Claimed { seq: 1 }`.
  - `a_lost_stream_reads_the_messages_and_says_so`: the sender is dropped with no `Finish`; one read
    `(earth, whole_through)` follows; notice `Lost`.
  - `an_unreadable_stream_says_why`: `Err(LinkError::Client(ClientError::Decode { .. }))` mid-stream gives a
    `Daemon(..)` notice and a read.
  - `an_error_chunk_is_said_under_the_chat`: `Error("The agent stopped unexpectedly.")` gives notice
    `Daemon("The agent stopped unexpectedly.")`.
  - `a_reconnect_with_a_turn_open_draws_its_reply`: during a stream, `ConnectionChanged(Reconnecting)`; the stream
    ends lost, and no read is tried while not connected; the fake stores the reply; `Snapshot { .. }` and
    `ConnectionChanged(Connected)`: exactly one read, which finds the reply, and the turn ends.
  - `a_reply_streams_into_its_own_chat_while_another_tab_shows`: Earth streams while Mercury's tab is active; Mercury's
    transcript is unchanged.
  - `closing_a_tab_mid_reply_drops_its_reader_only`: after closing, the reply sender `is_closed()`; `commands`' fake
    saw no `close_agent`.
  - `a_send_that_is_not_allowed_sends_nothing`: Earth `Working`; `send` is `false`; `sent()` is empty.
  - `a_dead_agent_takes_a_message`: Earth `Dead`; `send` is `true`.
  - `no_send_before_the_first_read_answers`: with `pause_reads`, `ready(earth)` is `false` and `send` is `false`;
    after `release_reads`, both are `true`.
  - `an_unanswered_send_the_daemon_took_keeps_the_message`: `later()` is answered
    `Err(LinkError::Client(ClientError::Timeout))` while the fake has stored user 1 `"hi"`. There is no `GaveBack`;
    the items hold `Mine { seq: Some(1), text: "hi" }`; the notice is `NoAnswer`.
  - `a_timeout_whose_read_fails_is_settled_by_a_later_read`: as above, with `fail_reads` set until the tab is shown
    again; until then `send` is `false` and nothing is given back.
  - `an_unanswered_send_the_daemon_did_not_take_gives_the_text_back`: the same with nothing stored gives
    `GaveBack { text: "hi" }` and no `Mine` item.
  - `a_draft_is_kept_once_and_added_to`: `keep_draft(earth, "half")` and `keep_draft(earth, "more")`;
    `take_draft(earth) == Some("half\nmore")`, then `None`.
  - `a_tab_closed_during_an_unanswered_send_keeps_its_text`: `later()` held unanswered (and, in a second shell,
    answered `ClientError::Timeout` with `pause_reads`); Earth's tab closed: `take_draft(earth) == Some("hi")`. With
    the stream opened, or user `"hi"` taken, nothing is kept.
  - `a_closed_agent_s_draft_is_gone`: `keep_draft(earth, "half")`; `AgentClosed` for Earth: `take_draft(earth)` is
    `None`; and a tab closed during an unanswered send because its agent closed keeps nothing.

  In `chat_log.rs`, `the_chat_logs_kinds_and_codes_and_no_text`:
  - canaries go in a sent text, a reply chunk, an error chunk, a 409's message and a stored message;
  - the captured TRACE log holds none of them, and holds `"refused"` and `"ended"`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement** per the Behaviour list. The stream's and the read's tasks are `Task<()>`s kept in the
  session. Reads go through `ConnectionState::chat_commands()`. No `chat_commands` means the session reads nothing
  and `send` is `false`.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): one chat per open tab, read, sent and streamed`.

### Task 5: The chat view in the center: header, transcript, status

**Files:**
- Create: `crates/app/src/views/chat/mod.rs` (`ChatView`, ids), `crates/app/src/views/chat/header.rs`,
  `crates/app/src/views/chat/transcript.rs`, `crates/app/src/views/model_text.rs`
- Modify:
  - `crates/app/src/views/mod.rs`.
  - `crates/app/src/views/intents/detail.rs`: `no_image`, `open_body_link` and `opens_a_link` move to
    `views/model_text.rs` (`views/intents/actions.rs`, which imports `opens_a_link` from `detail`, imports it from
    there; the private copies in `run_sheet.rs` and `record_pane.rs` stay). The body uses them from there. The image
    error's words become "model output loads no images". `intent_vm::body_link_opens` stays.
  - `crates/app/src/views/center.rs`: `CenterPanel::new` takes the `Window` and uses `observe_in`, so it can make a
    `ChatView` (which makes a `TextareaState` in Task 6) per open tab, and drop it when the tab closes. The active
    tab's view is drawn inside `CONTENT_ID`; the empty hint stays for no tab. `CenterPanel::chat(agent)` for tests.
  - `crates/app/src/shell.rs`: a field keeping the center's entity (it is handed to `panel_handle` today), and
    `Shell::center_panel()` beside `agents_pane()`.
- Test: `crates/app/tests/chat_ui.rs`

**Interfaces:**
- Consumes: Task 4's `ChatsState`, `ChatsEvent`, `ChatNotice`; Task 3's texts and `mine_markdown`.
- Produces: ids `CHAT_ID`, `CHAT_HEADER_ID`, `CHAT_RING_ID`, `CHAT_TITLE_ID`, `CHAT_DETAIL_ID`, `CHAT_EMPTY_ID`,
  `CHAT_EMPTY_FIRST_ID`, `CHAT_EMPTY_SECOND_ID`, `CHAT_LIST_ID`, `CHAT_PENDING_ID`, `CHAT_LIVE_ID`, `CHAT_WORKING_ID`,
  `CHAT_STATUS_ID`, `CHAT_NOTICE_LINE_ID`, and `fn message_row_id(seq: u64) -> ElementId` (`("chat-message", seq)`).
  Also:
  ```rust
  // views/model_text.rs
  pub(crate) fn no_image(_: &SharedUri) -> ImageSource;
  pub(crate) fn open_body_link(url: &SharedString, event: &ClickEvent, window: &mut Window, cx: &mut App);
  pub(crate) fn opens_a_link(event: &ClickEvent) -> bool;
  // views/chat
  impl ChatView {
      pub fn live_state(&self) -> Option<&Entity<TextViewState>>;
      pub fn pending_state(&self) -> Option<&Entity<TextViewState>>;
      pub fn message_state(&self, seq: u64) -> Option<Entity<TextViewState>>;
      pub fn text_states_made(&self) -> usize;
  }
  /// Whether `state`'s last text has been parsed: its rendered source is not empty.
  pub(crate) fn parsed(state: &Entity<TextViewState>, cx: &App) -> bool;
  ```
- The parts:
  - **Header** (no ×):
    - the agents pane's `status_dot` and its state paint, as a ring in the agent's hue;
    - a `Label` name;
    - a dimmer `Label` with `header_detail`, the defaults read from `services.intents`.
  - **Transcript:**
    - a `MessageScroller` over a `MessageScrollerState` made in `ChatView::new`, following the tail, with the kit's
      jump button and a bottom fade in the `center-pane` token. Its item count follows `items().len()` through
      `splice` or `append`.
    - `Mine` is a `Bubble` of `BubbleVariant::Muted`, aligned right, drawing `mine_markdown(text)`.
    - `Reply` is full width with no bubble.
    - Each row draws `TextView::new(&state)` with `.image_source(no_image)` and `.on_link_click(open_body_link)`. The
      state comes from the shared cache, made by the row renderer on first layout (Decision 8), with two exceptions:
      - a held reply's, which the view makes on `ChatsEvent::Taken` for the seqs in `held()` (assistant only; no
        state is made for a tool message, which is no item);
      - the person's pending message's (`CHAT_PENDING_ID`), which the view makes on `ChatsEvent::TurnBegan` from
        `mine_markdown(pending_text())` and keeps apart. On `ChatsEvent::Claimed { seq }` the same entity moves into
        the cache under `seq`; on `GaveBack` it is dropped.
    - `Live` draws `CHAT_WORKING_ID` (`Working…`, muted) until the live state is `parsed`. The live state is made with
      the first `ChatsEvent::Text` of a turn (`TextViewState::markdown` of that text), and fed by `push_str` on each
      later one. (A first wake over 4 KiB parses in the background, so a row drawn as soon as the text is non-empty
      would be empty.)
    - **The swap:** on `TurnEnded { after }`, the view first makes the state of each `Reply` row with `seq > after`
      that has none in the cache (a reply that came in the read that settled the turn was never held, and the scroller
      never lays out a row the live state stands in for). It keeps the live state and draws it in place of those
      `Reply` rows until each of them is `parsed` (it observes each of their states), or a one-second timer task has
      run; then it drops the live state and those observations. A `TurnBegan` during the wait ends it at once. The
      person's own row is drawn throughout.
  - **Empty chat:** two `Label`s from `empty_lines`.
  - **Status:** a muted `Label` with `status_sentence(agent.state)`, under the list. The working sentence is not drawn
    while the transcript's `live_text()` is `Some`.
  - **Notice:** a `Label` with `notice.text()` in the error tone.
  - The view handles only its own agent's `ChatsEvent`s and tolerates a session that does not exist yet (observer
    order).

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** in `chat_ui.rs` (`common::steps::{frame, with_window, click, drawn,
  label_of}`):
  - `an_open_tab_draws_its_chat_in_the_center_content`: `CHAT_ID`'s bounds lie inside `CONTENT_ID`'s;
    `EMPTY_HINT_ID` is not drawn.
  - `the_header_names_the_agent_its_program_and_the_defaults`: `label_of(CHAT_TITLE_ID) == "Earth"`; with agent
    defaults `opus` and `High` loaded into the intents domain, `label_of(CHAT_DETAIL_ID) == "Claude Code · opus ·
    thinking high"`.
  - `the_empty_chat_says_who_and_which_session`: both lines, with and without a session.
  - `each_stored_message_is_a_row_in_seq_order`: rows 1 and 3 are drawn with row 1 above row 3, and the tool at seq 2
    has no row. `message_state(1)`'s `rendered_text().as_str()` is the stored text.
  - `a_message_appended_draws_a_row`.
  - `the_live_reply_draws_working_then_its_text`:
    - `CHAT_WORKING_ID` is drawn before any chunk;
    - after `Text("Hi")` it is gone, and `live_state()`'s rendered text is `"Hi"`;
    - after `Text(" there")` it is `"Hi there"`, from the same entity, so the text was appended and not replaced.
  - `a_first_chunk_over_four_kib_draws_working_until_it_is_parsed`: at every frame after a first `Text` of 6 KiB,
    either `CHAT_WORKING_ID` is drawn or the live state is `parsed`.
  - `a_held_reply_over_four_kib_swaps_with_no_empty_frame`, in two orders: (a) a reply of 6 KiB streams, its stored
    row is taken while held (`MessageAppended`), then `Finish` comes; (b) the same, but the stored row first comes in
    the read after `Finish` (the fake stores it only then). In both, at every frame drawn from `Finish` until the live
    state is dropped, either `CHAT_LIVE_ID` is drawn or the row's state is `parsed`, and the live state is dropped
    before the one-second bound (the parse, not the timer, ends the wait).
  - `a_send_during_the_swap_ends_its_wait`: with the stored reply's parse not landed (6 KiB, no frame run), a second
    send's `TurnBegan` drops the old live state at once; the new turn's `Working…` is drawn, and the old turn's row is.
  - `a_sent_text_over_four_kib_never_draws_empty`: a 6 KiB text is sent; at every frame until after its stored
    message is claimed, `pending_state()` or `message_state(seq)` is `parsed`, and after the claim
    `message_state(seq)` is the entity `pending_state()` was.
  - `a_tool_message_gets_no_state`: during a turn, a tool at seq 2 is taken; `message_state(2)` is `None`, and
    `text_states_made()` did not grow for it.
  - `a_long_transcript_makes_states_only_for_the_rows_laid_out`: 2,000 stored messages; after the first frames,
    `text_states_made()` is under 100.
  - `the_status_sentence_follows_the_agent`: `AgentUpdated` to `Waiting` gives
    `label_of(CHAT_STATUS_ID) == "This agent is waiting for input."`; to `Dead`, `"This agent stopped unexpectedly."`;
    to `Done`, no `CHAT_STATUS_ID`.
  - `the_working_sentence_is_not_drawn_beside_the_chat_s_own_reply`: during a send, with the agent `Working`,
    `CHAT_STATUS_ID` is not drawn.
  - `a_turn_started_elsewhere_draws_its_messages_as_they_come`: the agent is `Working` with no send. The status
    sentence is drawn, and each `MessageAppended` draws its row.
  - `switching_tabs_keeps_each_chat`: Earth's `message_state(1)` is the same entity after Mercury's tab was shown and
    Earth's was shown again.
  - `chat_text_fetches_no_remote_images`: as `intent_detail.rs`' `the_body_fetches_no_remote_images`, a stored reply
    and a stored user message holding `![x](https://example.invalid/a.png)` and `<img src="https://example.invalid/b.gif">`
    make no request through a `FakeHttpClient`.
  - `chat_links_open_only_over_http`: as `body_links_open_only_over_http`, a reply that is only
    `[f](file:///etc/hosts)` opens nothing on a click; one that is only `[w](https://example.invalid/x)` opens it.
  - `a_streamed_chunk_wakes_the_chat_and_not_the_panes`: after one `Text` chunk, the agents pane, the intents pane and
    the settings pane render 0 times, counted as `architecture_remed.rs`' render tests count.
  The intent detail tests still pass unchanged.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** Split `render` by part so no function passes about 100 lines. Colours come from the
  `center-pane` and `muted` tokens and the agent palette only.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the chat view in the center tab`.

### Task 6: The composer card and sending

**Files:**
- Create: `crates/app/src/views/chat/composer.rs`
- Modify: `crates/app/src/views/chat/mod.rs`, `crates/app/src/views/center.rs` (a closing tab's box text goes to
  `ChatsState::close_tab`, which keeps the session's unsettled text first whichever observer of the agents domain
  runs first)
- Test: `crates/app/tests/chat_composer.rs`

**Interfaces:**
- Consumes: Task 4's `ChatsState::{send, ready, close_tab, take_draft}`, `ChatsEvent::GaveBack`; Task 3's
  `send_allowed`, `placeholder`, `given_back`, `SEND_LABEL`.
- Produces: ids `COMPOSER_ID` and `COMPOSER_INPUT_ID`, `SEND_ID`, and
  `ChatView::composer(&self) -> &Entity<TextareaState>`.
- The parts:
  - **The card:** a rounded card of the `muted` tier with `foreground` text, and a 2 px line in the agent's hue along
    its bottom edge.
  - **The box:**
    - `TextareaState::new(window, cx).auto_grow(1, 8).submit_on_enter(true).placeholder(placeholder(&agent))`, made
      in `ChatView::new` (as `views/input_form.rs` makes its areas), holding `take_draft(agent)` when there is one;
    - drawn with `Textarea::new(&state).appearance(false)`: no fill and no border of its own;
    - `InputEvent::PressEnter { secondary, shift }` sends only when `secondary || !shift`: with `submit_on_enter`
      the kit breaks the line on Shift+Enter and then still emits `PressEnter { shift: true }`.
  - **The send button:** a round icon button with an arrow, accessible name and tooltip `Send (Enter)`. It is
    disabled when `ChatsState::ready` is false, a turn of the chat runs, or `send_allowed` is false.
  - **A send:** the box's text, untrimmed (trimmed only for the check). When `ChatsState::send` returns `true`, empty
    the box.
  - **A text given back:** `ChatsEvent::GaveBack` sets the box to `given_back(box, text)`.
  - The paperclip, Create intent, and the mode, model and thinking dropdowns are not drawn in this plan.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** in `chat_composer.rs` (`common::steps::{type_into, value_of, disabled,
  name_of, click, with_window}` and a local `press`):
  - `the_composer_says_message_name`: `window.find(COMPOSER_INPUT_ID).placeholder() == Some("Message Earth")`, as
    `tests/settings_clone.rs` reads a placeholder.
  - `enter_sends_and_empties_the_box`: `type_into(COMPOSER_INPUT_ID, "hello")` then `press("enter")` gives
    `sent() == [(earth, "hello")]` and `value_of == ""`.
  - `shift_enter_makes_a_new_line_and_sends_nothing`: `"a"`, `shift-enter`, `"b"` gives `"a\nb"` and `sent()` empty.
  - `cmd_enter_sends`.
  - `enter_on_an_empty_or_blank_box_sends_nothing`: `""` and `"   "`.
  - `enter_twice_quickly_sends_once`: two presses before a frame give one send, because the turn has begun.
  - `the_send_button_sends_and_is_named_send_enter`: `name_of(SEND_ID) == Some("Send (Enter)")`, and a click sends.
  - `sending_is_off_while_a_reply_streams_and_while_the_agent_works`: `disabled(SEND_ID)`, and Enter sends nothing.
    The same holds before the first read answers (`pause_reads`).
  - `a_dead_agent_s_box_sends`: Earth `Dead`; Enter sends.
  - `a_refused_message_comes_back_to_an_empty_box_and_the_chat_says_why`: `refuse(turn_in_progress())` gives
    `value_of == "hello"` and `label_of(CHAT_NOTICE_LINE_ID) == "This agent is still working on the last message."`.
  - `a_refused_message_is_added_to_new_typing`: with `later()`, `"new"` is typed before the 409 is answered, and the
    box becomes `"new\nhello"`.
  - `each_tab_keeps_its_own_draft`.
  - `a_closed_tab_s_draft_comes_back_when_it_opens_again`: `"half"` typed in Earth's box, the tab closed and opened
    again: the box holds `"half"`.
  - `a_tab_closed_during_an_unanswered_send_gives_the_text_back_on_the_next_open`: `"hello"` sent with `later()`
    never answered; `"more"` typed; the tab closed and opened again: the box holds `"hello\nmore"`.
  - `the_box_grows_to_eight_rows_then_stops`: its height with 3 lines is above its height with 1, and its height with
    12 lines equals its height with 8.
  - `submit_on_enter_is_still_honoured_by_the_kit`: a direct `TextareaState` with `submit_on_enter(true)`: Enter
    emits `PressEnter { shift: false, .. }` and inserts no line; Shift+Enter inserts one and emits
    `PressEnter { shift: true, .. }`. This pins a `#[doc(hidden)]` builder, which a kit upgrade could drop or change.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.**

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the chat's composer sends with Enter`.

---

## After the merge: the owner's check by hand

The coordinator builds the bundle (`.superpowers/roadmap/bundle-macos.sh`, beside a running app) with a scratch home,
and the owner goes through design section 11. In short:
1. **IME:** Enter while composing commits the composition and does not send.
2. **Selection across messages:** a drag across two messages copies both, also after the first has scrolled out of
   the list and back.
3. **Enter, Shift+Enter, ⌘Enter, and Enter on an empty box.**
4. **A long code block streams** without the window stalling.
5. **The swap and a long transcript:** no empty flash when a long reply finishes; a chat of a few thousand messages
   opens without a stall.
6. **A pinned-HTTPS remote runtime:** a chat streams, and after the connection drops and returns, the reply is drawn
   in full.
7. **The colours:** the muted bubble and composer card against the center, dark and light.

What the owner finds goes to the coordinator. Nothing is built for it in this plan.
