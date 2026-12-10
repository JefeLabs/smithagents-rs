# The First Native Chat Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-10.** Written against `main` at `545f90dc`. Built on **`feat/chat-native`**, the design's branch.
> **It merges alone.** It lands after `fix/agent-tabs` (tabs open on New agent and on a click) and `fix/shell-look`
> (the `center-pane` colours), which are merging into `main` now.
> **Take `main` before building:** merge `main` into `feat/chat-native` once both are in, and before Task 1.
> **No daemon change:** it uses existing daemon routes only (`POST /v1/agents/{id}/chat`,
> `GET /v1/agents/{id}/messages`), so there is no `PROTOCOL` raise, no migration and no wire change.
> This is plan 1 of seven (design section 13). The later plans, in order: **modes**, **Create intent**, **model and
> thinking**, **tool and plan items**, **attach**, **document tabs**.

**Goal:** In the app's center tab, a person reads a real agent's transcript, sends a message with Enter, and watches the
reply stream in, in the owner's look.

**Architecture:**
- **The client** gains a reader of the daemon's chat stream (`Client::chat`).
- **The link** gains `ChatCommands` (read the messages, send and stream), with a fake for headless tests.
- **A pure transcript model** (`chat_vm.rs`) decides what is drawn while a reply streams beside stored messages.
- **A new shell domain, `ChatsState`,** keeps one chat per open agent tab. It reads the transcript, takes
  `message_appended`, sends, and drains the stream.
- **The center** draws the active tab's `ChatView` in its content area: a header, a `MessageScroller` of markdown
  `TextView`s with the live reply appended through `TextViewState::push_str`, and a composer card around a `Textarea`.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` as pinned (`gpui-component` / `gpui-base` 0.11.0:
`TextView`, `TextViewState`, `MessageScroller`, `Bubble`, `Textarea`, `TextareaState`); `smithagents-client`
(reqwest with its `stream` feature, already on in the workspace); futures; tracing. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-12-10-native-chat-design.md`, sections 0 to 5, 11 and 13. Where the code
differs from it, the code holds. The architecture spec's "Correction of 2026-12-10: chat tabs are native" says why.

## Global Constraints

**Words and sentences.**
- A **Workspace** groups runtimes and is never a "Space". A **runtime** is where a daemon runs.
- The older name "singularity" is never used.
- Comments and guides name no decision, plan, task, branch or review item.
- Every sentence a person reads is one in the Texts table below, or the daemon's own drawn through
  `crate::tools_vm::shown_text(…, MAX_SHOWN_MESSAGE_CHARS)`. A task invents no other.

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
- `ReplyChunk`, `ChatMessage` and `Transcript` are never logged.

**The view rules.**
- Every view is tested headlessly with the app's existing test patterns.
- Kit names in tests are imported one by one: a glob import would bring in GPUI's `test` attribute and shadow
  `#[test]`.
- `render` is pure: it reads state and makes no `update` and no `notify` (`crates/app/tests/architecture_remed.rs`).
- Entities (`TextViewState`, `TextareaState`) are made in event and observe handlers, never in `render`.

**Every colour is a token.** The chat follows the `center-pane` surfaces. No literal colour.

**No wire, store or contract change.**
- No migration; `smithagents_core::PROTOCOL` is not raised; generated wire files are not regenerated;
  `CONTRACT_VERSION` stays.
- A task that finds it needs one stops and reports BLOCKED.

**Public repository.**
- Made-up values that look made up: agent names from the palette ("Earth", "Mercury"), `feat/x`.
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
trailer the session gives. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or a
bare `git stash`.

### Texts

| Where (element id) | Text |
|---|---|
| Empty chat, first line (`CHAT_EMPTY_FIRST_ID`) | `Say something to {name}.` |
| Empty chat, second line (`CHAT_EMPTY_SECOND_ID`), with a session | `This chat is session {first 8 characters}; every message resumes it.` |
| … with no session yet | `Its first message starts a session.` |
| Composer placeholder | `Message {name}` |
| Send button's accessible name and tooltip (`SEND_ID`) | `Send (Enter)` |
| Close button's accessible name (`CHAT_CLOSE_ID`) | `Close chat` |
| The live reply before any text (`CHAT_WORKING_ID`) | `Working…` |
| Status (`CHAT_STATUS_ID`): `working`, `quiet` | `This agent is still working. The reply will appear here when it finishes.` |
| … `waiting` / `blocked` / `done` / `stopped` / `dead` | `This agent is waiting for input.` / `This agent is blocked.` / `This agent finished its run.` / `This agent has stopped.` / `This agent is closed.` |
| Notice (`CHAT_NOTICE_LINE_ID`), 409 `turn_in_progress` | `This agent is still working on the last message` |
| … a lost connection | `Lost the connection to the daemon.` |
| … an `error` chunk, another refusal | the daemon's text, through `shown_text` (a refusal through `command_error_text`) |
| Header detail (`CHAT_DETAIL_ID`) | `{program}` then ` · {model}` and ` · thinking {effort word}` when the runtime's agent defaults set them, e.g. `Claude Code · opus · thinking high` |

## Review Focus

1. **The streamed reply and the stored messages arrive in either order.** They come over two connections (the
   stream, and the events socket).
   - A reply never shows twice and never goes missing.
   - The live reply stays until the read after the stream answers, so no frame shows neither.
   - Pinned in Task 3 (`stored_replies_of_the_running_turn_are_held_until_it_ends`,
     `a_reply_stored_before_the_user_s_own_message_is_still_held`) and Task 4
     (`the_reply_shows_once_whichever_comes_first`, `the_live_reply_stays_until_the_read_after_it_answers`).
2. **A reply the chat cannot stream still ends up drawn.** This covers a turn started elsewhere, a stream lost in the
   middle, a stream that fell behind, and a reconnect in the middle of a turn.
   - Pinned in Task 4 (`a_lost_stream_reads_the_messages_and_says_so`,
     `a_resync_with_the_same_daemon_reads_only_what_came_after`, `an_error_chunk_is_said_under_the_chat`) and Task 5
     (`a_turn_started_elsewhere_draws_its_messages_as_they_come`).
3. **Enter at the wrong time, and a send with no answer.** On an empty box, before the transcript is read, during a
   reply, while the agent works, and twice quickly; and a send whose answer never came although the daemon took it.
   - There is never a second send, and typed text is never lost.
   - A text goes back only when the daemon did not take it, and only into an empty box.
   - Pinned in Task 3 (`sending_is_allowed_only_with_text_and_a_free_connected_agent`), Task 4
     (`no_send_before_the_first_read_answers`, `an_unanswered_send_the_daemon_took_keeps_the_message`,
     `an_unanswered_send_the_daemon_did_not_take_gives_the_text_back`) and Task 6
     (`enter_on_an_empty_or_blank_box_sends_nothing`, `enter_twice_quickly_sends_once`,
     `a_refused_message_never_overwrites_new_typing`).
4. **Tabs switched or closed while a reply streams.**
   - Each stream feeds only its own chat.
   - Closing a tab drops its reader, not the agent's turn.
   - Pinned in Task 2 (`a_reply_stream_dropped_early_leaves_the_turn_to_finish`) and Task 4
     (`a_reply_streams_into_its_own_chat_while_another_tab_shows`, `closing_a_tab_mid_reply_drops_its_reader_only`).
5. **Text in the log.** A message, a reply, an error chunk or a refusal's sentence never reaches the log. Pinned in
   Task 4 (`crates/app/tests/chat_log.rs`).

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **The chat is drawn in the center's content area, and the tab host keeps getting its effects** (design section 1,
   a ruling for the coordinator).
   - `TabManager` and `PlaceholderHost` stay as they are, so `tests/tabs_ui.rs` does not change.
   - No plan wires a real host into `host-desktop` before the document-tabs plan.
   - *Cost if wrong:* a real host wired early would paint a page over the chat.
2. **The reader gives three chunks** (`Text`, `Error`, `Finish`) and skips every other type. The silence limit is 45
   seconds, three missed keep-alives.
   - *Cost if wrong:* a later plan that needs `start`'s id or step boundaries adds a variant.
3. **`ChatCommands` is a trait of its own, not part of `AgentCommands`.** That keeps `AgentCommands`' fakes untouched.
   It is injected through `ShellOptions::chat_commands`, and `ConnectionState::chat_commands` falls back to the link,
   as `VocabularyCommands` does.
4. **One `ChatsState` for all chats, as a shell domain** (`ShellServices::chats`), and one `ChatView` per open tab in
   the center.
   - The domain owns the reads and streams, so tests read it through `Shell::services()` without parsing drawn
     markdown.
   - The view owns only GPUI parts: the text states and the composer's box.
   - *Cost:* two entities per tab.
5. **The whole transcript is read when a tab opens** (`messages(agent, 0)`, every page).
   - *Cost if wrong:* a very long transcript is slow to open; a later plan reads the last page and prepends.
6. **Tool messages are kept in the transcript and not drawn**, as the React page did. Plan 5 adds their row.
7. **The header's model and effort are the runtime's agent defaults for the agent's program**
   (`WorkspaceAgentsState::agent_defaults()`, `programs.of(agent.program)`), until plan 4 gives an agent its own.
8. **The live reply is one `TextViewState` fed by `push_str`, one call per wake.** All chunks that arrived together are
   joined first. The streamed fade-in is off.
   - *Cost:* the reparse of a long last block (design section 4) runs at most once per wake. The owner's check 4
     looks at it.

---

### Task 1: The client reads the chat stream

**Files:**
- Create: `crates/client/src/api/chat.rs` (with its unit tests in `#[cfg(test)] mod tests`)
- Modify: `crates/client/src/api/mod.rs` (`mod chat;`), `crates/client/src/lib.rs` (re-export `ReplyChunk`,
  `ReplyStream`, `REPLY_SILENCE`)
- Test: `crates/client/tests/e2e.rs` (one new test)

**Interfaces:**
- Produces:
  ```rust
  /// One piece of a reply, as `POST /v1/agents/{id}/chat` streams it.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ReplyChunk { Text(String), Error(String), Finish }
  /// The reply's chunks; ends after `[DONE]`, or with a lost connection.
  pub struct ReplyStream { /* Pin<Box<dyn Stream<Item = Result<ReplyChunk, ClientError>> + Send>> */ }
  impl Stream for ReplyStream { type Item = Result<ReplyChunk, ClientError>; }
  pub const REPLY_SILENCE: Duration = Duration::from_secs(45);
  impl Client {
      /// # Errors
      /// A refusal before the stream (`ClientError::Api`, e.g. 409 `turn_in_progress`), or no answer.
      pub async fn chat(&self, id: AgentId, text: &str) -> Result<ReplyStream, ClientError>;
  }
  // crate-private, tested here:
  #[derive(Default)] struct UiStreamDecoder;
  impl UiStreamDecoder {
      fn push(&mut self, bytes: &[u8]) -> Vec<Result<ReplyChunk, ClientError>>;
      fn is_done(&self) -> bool;
  }
  fn reply_stream<S, B>(bytes: S, silence: Duration) -> ReplyStream
  where S: Stream<Item = Result<B, ClientError>> + Send + 'static, B: AsRef<[u8]>;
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
  - `nothing_after_done_is_read`: `[DONE]` then a `text-delta` gives nothing for the delta.
  - `a_body_that_ends_before_finish_is_a_lost_connection` (tokio): `reply_stream` over one `text-delta` and then the
    end yields `Ok(Text(..))`, then an `Err(e)` with `e.is_connection_lost()`, then `None`.
  - `silence_past_the_limit_is_a_lost_connection` (`#[tokio::test(start_paused = true)]`):
    - a body that sends `: keep-alive` every 15 s for 120 s yields nothing and no error;
    - then 45 s of nothing yields one `Err(e)` with `e.is_connection_lost()`, then `None`.

  In `e2e.rs`, `chat_streams_the_reply_that_is_then_stored` (pattern of `chat_flow_end_to_end`):
  - `client.chat(agent.id, "hello")` is collected to its end;
  - the joined `Text`s equal `fx.reply`, the last item is `Ok(ReplyChunk::Finish)`, and there is no `Err`;
  - then `chat(&client, agent.id)` is `[said(Role::User, "hello"), said(Role::Assistant, &fx.reply)]`.

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-client chat` fails to compile on `UiStreamDecoder`,
  `ReplyChunk` and `Client::chat`.

- [ ] **Step 4: Implement.**
  - `chat` builds `self.http.post(self.url(&format!("/v1/agents/{id}/chat"))).json(&SendMessageRequest { text })`.
  - It awaits `send_inner` inside `tokio::time::timeout(self.timeouts.mutation, …)`. It does not use reqwest's
    per-request timeout, which would also bound the body. A timeout is `ClientError::Timeout`.
  - It hands `response.bytes_stream()` (errors through `from_reqwest`) to `reply_stream(…, REPLY_SILENCE)`.
  - `reply_stream` keeps the decoder. After `[DONE]` it ends. A body that ends with no `Finish` seen ends with
    `ClientError::Transport("the reply ended before it finished")`.
  - It waits on each read with `tokio::time::timeout(silence, …)`; a silence ends it with
    `ClientError::Transport("no data on the reply for 45 s")`.
  - The decoder keeps a byte buffer and cuts events at a blank line (`\n\n` or `\r\n\r\n`). It decodes UTF-8 per
    whole line, so a split character is never decoded alone.
  - JSON types: `{"type":"text-delta","delta"}`, `{"type":"error","errorText"}` and `{"type":"finish"}`. Every other
    `type` is skipped.

- [ ] **Step 5: Run to pass,** then `cargo fmt --all`, and clippy with the six lints for `smithagents-client`.

- [ ] **Step 6: The full check, then commit** `feat(client): read the reply a chat message streams`.

### Task 2: The link's chat commands and their fake

**Files:**
- Create: `crates/app/src/link/chat.rs`, `crates/app/tests/common/chat.rs`, `crates/app/tests/chat_link.rs`
- Modify:
  - `crates/app/src/link.rs`: `mod chat; pub use chat::{ChatCommands, ReplyChunks};`, and `Commander::stream` beside
    `Commander::run`.
  - `crates/app/src/shell.rs`: `ShellOptions::chat_commands`, handed to the connection domain as `vocabulary_commands`
    is.
  - `crates/app/src/shell_state/domains.rs`: `ConnectionState::{set_chat_commands, chat_commands}`.
  - `crates/app/tests/common/mod.rs`: `pub mod chat;`.

**Interfaces:**
- Consumes: Task 1's `Client::chat`, `ReplyChunk`.
- Produces:
  ```rust
  pub type ReplyChunks = LocalBoxStream<'static, Result<ReplyChunk, LinkError>>;
  /// What a chat asks of the daemon. `DaemonLink` is the production implementation; headless tests
  /// inject a fake through `ShellOptions::chat_commands`. Futures are `'static` and need not be `Send`.
  pub trait ChatCommands {
      /// The stored messages of `agent` after `after_seq`, every page. Reads only.
      fn messages(&self, agent: AgentId, after_seq: u64)
          -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>>;
      /// Sends `text` and answers, once the daemon has taken it, with the reply's chunks.
      /// Dropping the chunks stops reading; the turn goes on in the daemon.
      fn chat(&self, agent: AgentId, text: String)
          -> LocalBoxFuture<'static, Result<ReplyChunks, LinkError>>;
  }
  pub chat_commands: Option<Rc<dyn ChatCommands>>            // in ShellOptions
  pub fn chat_commands(&self) -> Option<&dyn ChatCommands>   // ConnectionState: the fake, else the link
  // tests/common/chat.rs
  pub struct FakeChat;
  impl FakeChat {
      pub fn new() -> Rc<Self>;
      pub fn store(&self, agent: AgentId, messages: Vec<ChatMessage>); // what `messages` answers, `seq > after`
      pub fn reply(&self) -> futures::channel::mpsc::UnboundedSender<Result<ReplyChunk, LinkError>>; // the next chat opens at once
      pub fn refuse(&self, error: LinkError);                          // the next chat answers `error`
      pub fn later(&self) -> futures::channel::oneshot::Sender<Result<ReplyChunks, LinkError>>; // the test answers it
      pub fn pause_reads(&self); pub fn release_reads(&self);          // `messages` waits while paused
      pub fn sent(&self) -> Vec<(AgentId, String)>;
      pub fn reads(&self) -> Vec<(AgentId, u64)>;
  }
  pub fn message(agent: AgentId, seq: u64, role: Role, text: &str) -> ChatMessage;
  pub fn turn_in_progress() -> LinkError; // LinkError::Client(ClientError::Api { status: 409, code: "turn_in_progress", .. })
  ```

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** in `crates/app/tests/chat_link.rs`, against this build's daemon, with
  `FAKE_CLAUDE_FIXTURE` set to `claude_stream_hello.jsonl` (as `intent_link.rs` does). The repository and agent are
  made by a second client, as `tests/link.rs` makes them.
  - `a_message_sent_through_the_link_streams_its_reply_and_is_stored`:
    - the joined `Text`s of `link.chat(agent.id, "hello".into())` are `"Hi! How can I help you today?"`, and the last
      item is `Ok(ReplyChunk::Finish)`;
    - `link.messages(agent.id, 0)` gives the roles and texts `[(User, "hello"), (Assistant, "Hi! How can I help you today?")]`;
    - `link.messages(agent.id, first_seq)` gives only the assistant one.
  - `a_second_message_during_a_turn_is_turn_in_progress`: with `FAKE_CLAUDE_SLEEP` 30 and the PID file and
    `KillPidFile` guard of `a_working_agent_is_dead_in_the_snapshot_after_the_daemon_is_killed`, a second `chat`
    while the first is open answers `Err(LinkError::Client(ClientError::Api { status: 409, code, .. }))` with
    `code == "turn_in_progress"`.
  - `a_reply_stream_dropped_early_leaves_the_turn_to_finish`: the chunks are dropped as soon as `chat` answers. Within
    `WAIT`, `messages(agent.id, 0)` holds the assistant reply.

- [ ] **Step 3: Run to fail.** `cargo test -p smithagents-app --test chat_link` fails to compile on `ChatCommands`.

- [ ] **Step 4: Implement.**
  - `messages` runs `client.messages(agent, after_seq)` through `Commander::run`.
  - `chat` uses `Commander::stream`. It takes the same client-and-`lost` lookup as `run` (`NotConnected` when not
    connected) and spawns on the link's runtime a task that:
    - opens `client.chat`;
    - answers the opening through a `oneshot`;
    - forwards each item, mapped into `LinkError::Client`, through an unbounded channel;
    - calls `tell_if_lost` on a lost-connection error;
    - ends when the receiver is gone.
  - The shell's plumbing follows `vocabulary_commands`, hunk for hunk.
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
      pub fn take(&mut self, messages: Vec<ChatMessage>) -> bool; // stored messages; an id held already is kept once; true when anything is new
      pub fn begin_turn(&mut self, text: String);                 // notes last_seq(), shows `text` as mine
      pub fn push_text(&mut self, text: &str);
      pub fn live_text(&self) -> Option<&str>;                    // Some while a turn of this chat runs
      pub fn turn_after(&self) -> Option<u64>;
      pub fn end_turn(&mut self);
      pub fn refuse_turn(&mut self) -> Option<String>;            // the sent text; no trace left
      pub fn sent_is_stored(&self) -> bool;                       // a stored user message came after turn_after
      pub fn clear(&mut self);
      pub fn items(&self) -> Vec<ChatItem<'_>>;
  }
  #[derive(Debug, PartialEq, Eq)]
  pub enum ChatItem<'a> {
      Mine { seq: Option<u64>, text: &'a str },
      Reply { seq: u64, text: &'a str },
      Live { text: &'a str },
  }
  pub fn status_sentence(state: AgentState) -> Option<&'static str>;
  pub fn empty_lines(agent: &Agent) -> (String, String);
  pub fn header_detail(agent: &Agent, defaults: Option<&AgentDefaults>) -> String;
  pub fn send_allowed(text: &str, streaming: bool, state: AgentState, connected: bool) -> bool;
  pub const WORKING: &str; pub const STILL_WORKING: &str; pub const LOST: &str; pub const SEND_LABEL: &str; pub const CLOSE_LABEL: &str;
  pub fn placeholder(agent: &Agent) -> String;
  /// A user's text as the markdown to draw: each single line break outside fenced code becomes a hard break
  /// (a backslash before it), since a soft break reflows to a space.
  pub fn mine_markdown(text: &str) -> String;
  ```
- The items rule, which is the code to write:
  - Stored `user` and `assistant` messages, in `seq` order. `tool` messages are held but are no item.
  - While a turn runs (from `begin_turn` to `end_turn`):
    - `assistant` messages with `seq > turn_after` are not items;
    - the sent text is `Mine { seq: None }` until the first stored `user` message with `seq > turn_after`, which takes
      its place;
    - `Live` is last.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** (`common::chat::message` builds messages):
  - `the_transcript_orders_by_seq_and_keeps_each_message_once`: `take` of 3, 1, 2, then 2 again. The items are in
    order, and the second `take` returns `false`.
  - `tool_messages_are_held_but_are_no_item`: a `tool` at seq 2 is no item; `last_seq()` is 2.
  - `a_sent_message_shows_as_mine_until_the_stored_one_comes`: `begin_turn("hi")` gives
    `[.., Mine { seq: None, text: "hi" }, Live { text: "" }]`; then `take` of user seq 3 `"hi"` gives
    `Mine { seq: Some(3), .. }`.
  - `stored_replies_of_the_running_turn_are_held_until_it_ends`:
    - during the turn, assistant seq 4 is no item;
    - `push_text("Hi")` gives `Live { text: "Hi" }`;
    - `end_turn` gives `[Mine { seq: Some(3) }, Reply { seq: 4, text: "Hi" }]` with no `Live`.
  - `a_reply_stored_before_the_user_s_own_message_is_still_held`: assistant seq 4 is taken before user seq 3; neither
    shows twice, and the reply shows only after `end_turn`.
  - `replies_from_before_the_turn_stay_drawn`.
  - `a_refused_turn_gives_its_text_back_and_leaves_no_trace`: `refuse_turn()` is `Some("hi")`, and the items are as
    before `begin_turn`.
  - `the_sent_message_is_stored_once_a_later_user_message_comes`: `sent_is_stored()` is `false` after `begin_turn`,
    still `false` after a `take` of an older user message, and `true` after user seq 3.
  - `a_user_s_line_breaks_are_kept`: `mine_markdown("a\nb") == "a\\\nb"`; `"a\n\nb"` is unchanged; the lines inside
    a fenced block (` ``` `) are unchanged.
  - `status_sentences_follow_the_state`: every row of the Texts table; `Idle` is `None`.
  - `the_empty_state_names_the_agent_and_its_session`:
    - `harness_session_id: None` gives `("Say something to Earth.", "Its first message starts a session.")`;
    - `Some("6ba214dc-1111-…")` gives `"This chat is session 6ba214dc; every message resumes it."`.
  - `the_header_detail_is_the_program_then_the_defaults`:
    - no defaults gives `"Claude Code"`;
    - `opus` with `Effort::High` gives `"Claude Code · opus · thinking high"`;
    - only `Effort::Max` gives `"Claude Code · thinking max"`.
  - `sending_is_allowed_only_with_text_and_a_free_connected_agent`:
    - `false` for `"   "`, while streaming, for `Working`, `Quiet`, `Stopped` and `Dead`, and when not connected;
    - `true` for `Idle`, `Done`, `Waiting` and `Blocked` with text.

- [ ] **Step 3: Run to fail** (`cargo test -p smithagents-app --test chat_vm`: unresolved `chat_vm`).

- [ ] **Step 4: Implement** in `chat_vm.rs`: a `BTreeMap<u64, ChatMessage>` and an optional turn. `Effort::word`,
  `AgentProgram::name` and `ProgramSettings::of` give the header's words.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the chat's transcript and texts`.

### Task 4: `ChatsState`: one chat per open tab, its reads and its stream

**Files:**
- Create: `crates/app/src/shell_state/chats.rs`
- Modify:
  - `crates/app/src/shell_state/mod.rs`.
  - `crates/app/src/shell_state/domains.rs`: `WorkspaceAgentsEvent::MessageAppended(ChatMessage)`, emitted where
    `message_appended` reaches the tabs; `WorkspaceAgentsEvent::Resynced`, emitted on `Action::Snapshot`;
    `ShellServices::chats`.
  - `crates/app/src/shell_state/facade.rs`: `chats` made with the other domains.
  - `crates/app/src/model.rs`: the comment over the ignored `MessageAppended` and `TurnDelta` becomes "Chat content
    belongs to the chats domain, which takes it from the agents domain."
- Test: `crates/app/tests/chats_state.rs`, `crates/app/tests/chat_log.rs` (ONE test, as `monitors_log.rs` sets its
  subscriber once)

**Interfaces:**
- Consumes: Task 2's `ChatCommands`, `FakeChat`; Task 3's `Transcript`, `send_allowed`.
- Produces:
  ```rust
  pub struct ChatsState;
  pub enum ChatsEvent {
      Text { agent: AgentId, text: String },       // the chunks of one wake, joined
      Refused { agent: AgentId, text: String },    // the sent text, for an empty box
      TurnEnded { agent: AgentId },
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ChatNotice { StillWorking, Lost, Daemon(String) }
  impl ChatNotice { pub fn text(&self) -> String; }
  impl ChatsState {
      pub fn transcript(&self, agent: AgentId) -> Option<&Transcript>;
      pub fn notice(&self, agent: AgentId) -> Option<&ChatNotice>;
      /// The first read of `agent`'s transcript has answered.
      pub fn ready(&self, agent: AgentId) -> bool;
      /// Sends `text` when `ready` and `send_allowed`; false (nothing sent) otherwise.
      pub fn send(&mut self, agent: AgentId, text: String, cx: &mut Context<Self>) -> bool;
  }
  pub chats: Entity<ChatsState>   // in ShellServices
  ```
- Behaviour:
  - **Sessions follow the tabs.** It observes the agents domain and keeps one session per id in `tabs()`. A session
    is made when its tab opens, reading `messages(agent, 0)`. It is dropped when the tab closes; its reader task goes
    with it, and the turn goes on.
  - **Events.** It subscribes to `WorkspaceAgentsEvent`:
    - `MessageAppended` goes to `take` of its agent's session.
    - On `Resynced`, a session compares the agents domain's `(port, token)` with the pair of its last read. When they
      are the same it reads `messages(agent, last_seq)`; when not, it calls `clear` and reads `messages(agent, 0)`.
      The token is compared, never logged.
  - **The first read.** A session is `ready` once its first read has answered. A failed first read sets the notice
    (`Lost` for a lost connection, else `Daemon(command_error_text(&e))`) and is read again on the next `Resynced`.
  - **`send`:**
    - `begin_turn`, clear the notice, then `chat`.
    - **A refusal** is an answer from the daemon: `LinkError::Client(ClientError::Api { .. })`, or
      `LinkError::NotConnected` (nothing was sent). It gets `refuse_turn` and `Refused`, and the notice
      `StillWorking` for 409 `turn_in_progress`, `Lost` for `NotConnected`, else `Daemon(command_error_text(&e))`.
    - **Any other error** (a timeout, a lost connection) may have reached the daemon. The session keeps the turn and
      reads `messages(agent, turn_after)`, then `take`.
      - If `sent_is_stored()`: `end_turn` (the turn goes on as one the chat did not start).
      - If not: `refuse_turn` and `Refused`.
      - Either way the notice is `Lost`.
  - **The stream:**
    - Each wake takes every ready item (`now_or_never` until none). The `Text`s are joined into one `push_text` and
      one `ChatsEvent::Text`.
    - `Error(t)` sets the notice `Daemon(shown_text(t))`.
    - On `Finish`, the end, or an `Err`, it reads `messages(agent, turn_after)`. Then, whether the read answered or
      failed, `take`, `end_turn` and `TurnEnded`. A lost connection sets the notice `Lost`.
  - **The log:** `tracing::debug!` with the agent id and a kind (`"sent"`, `"refused"`, `"ended"`, `"lost"`) and
    `LinkError::logged()`. Nothing else.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** in `chats_state.rs`. The shell is opened with `FakeChat`, connected, with
  tabs opened as `tests/tabs_ui.rs` opens them (its own copy of the harness). The tests read
  `shell.read(cx).services().chats`.
  - `opening_a_tab_reads_its_whole_transcript`: `reads() == [(earth, 0)]`, and the items are the stored ones.
  - `a_message_appended_reaches_the_chat_of_its_agent_only`.
  - `closing_a_tab_drops_its_chat`: `transcript(earth)` is `None`.
  - `a_resync_with_the_same_daemon_reads_only_what_came_after`: after `Action::Snapshot`, the last read is
    `(earth, 5)`.
  - `a_resync_with_another_daemon_reads_the_whole_transcript_again`: `connection_info` answers another port; the last
    read is `(earth, 0)`.
  - `a_send_streams_into_its_chat_and_ends_with_the_stored_reply`: the reply sender sends `Text("Hi")`,
    `Text(" there")` and `Finish`, and the fake stores user 1 and assistant 2. Mid-way, `live_text() == Some("Hi there")`.
    At the end the items are `[Mine { seq: Some(1) }, Reply { seq: 2, text: "Hi there" }]`.
  - `the_live_reply_stays_until_the_read_after_it_answers`: with `pause_reads`, after `Finish` there is still a
    `Live`; after `release_reads` there is none.
  - `the_reply_shows_once_whichever_comes_first`: assistant 2's `MessageAppended` comes (a) before the first chunk and
    (b) after `Finish`. Both end with exactly one `Reply { seq: 2 }`.
  - `chunks_that_arrive_together_are_one_text_event`: three `Text`s are sent before a frame; exactly one
    `ChatsEvent::Text` arrives, with their joined text.
  - `a_busy_agent_refuses_and_gives_the_text_back`: `refuse(turn_in_progress())` gives `Refused { text: "hi" }`,
    notice `StillWorking`, and no `Mine` item.
  - `a_lost_stream_reads_the_messages_and_says_so`: the sender is dropped with no `Finish`; one read
    `(earth, turn_after)` follows; notice `Lost`.
  - `an_error_chunk_is_said_under_the_chat`: `Error("The agent stopped unexpectedly.")` gives notice
    `Daemon("The agent stopped unexpectedly.")`.
  - `a_reply_streams_into_its_own_chat_while_another_tab_shows`: Earth streams while Mercury's tab is active; Mercury's
    transcript is unchanged.
  - `closing_a_tab_mid_reply_drops_its_reader_only`: after closing, the reply sender `is_closed()`; `commands`' fake
    saw no `close_agent`.
  - `a_send_that_is_not_allowed_sends_nothing`: Earth `Working`; `send` is `false`; `sent()` is empty.
  - `no_send_before_the_first_read_answers`: with `pause_reads`, `ready(earth)` is `false` and `send` is `false`;
    after `release_reads`, both are `true`.
  - `a_failed_first_read_says_so_and_is_read_again_on_resync`.
  - `an_unanswered_send_the_daemon_took_keeps_the_message`: `later()` is answered
    `Err(LinkError::Client(ClientError::Timeout))` while the fake has stored user 1 `"hi"`. There is no `Refused`;
    the items hold `Mine { seq: Some(1), text: "hi" }`; the notice is `Lost`.
  - `an_unanswered_send_the_daemon_did_not_take_gives_the_text_back`: the same with nothing stored gives
    `Refused { text: "hi" }` and no `Mine` item.

  In `chat_log.rs`, `the_chat_logs_kinds_and_codes_and_no_text`:
  - canaries go in a sent text, a reply chunk, an error chunk, a 409's message and a stored message;
  - the captured TRACE log holds none of them, and holds `"refused"` and `"ended"`.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement** per the Behaviour list. The stream's task is a `Task<()>` kept in the session. Reads go
  through `ConnectionState::chat_commands()`. No `chat_commands` means the session reads nothing and `send` is
  `false`.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): one chat per open tab, read, sent and streamed`.

### Task 5: The chat view in the center: header, transcript, status

**Files:**
- Create: `crates/app/src/views/chat/mod.rs` (`ChatView`, ids), `crates/app/src/views/chat/header.rs`,
  `crates/app/src/views/chat/transcript.rs`
- Modify:
  - `crates/app/src/views/mod.rs`.
  - `crates/app/src/views/center.rs`: a `ChatView` per open tab, made and dropped as tabs open and close. The active
    tab's view is drawn inside `CONTENT_ID`, and the empty hint stays for no tab.
  - `crates/app/src/shell.rs`: `Shell::center_panel()` beside `agents_pane()`, and `CenterPanel::chat(agent)` for
    tests.
- Test: `crates/app/tests/chat_ui.rs`

**Interfaces:**
- Consumes: Task 4's `ChatsState`, `ChatsEvent`, `ChatNotice`; Task 3's texts.
- Produces: ids `CHAT_ID`, `CHAT_HEADER_ID`, `CHAT_RING_ID`, `CHAT_TITLE_ID`, `CHAT_DETAIL_ID`, `CHAT_CLOSE_ID`,
  `CHAT_EMPTY_ID`, `CHAT_EMPTY_FIRST_ID`, `CHAT_EMPTY_SECOND_ID`, `CHAT_LIST_ID`, `CHAT_PENDING_ID`, `CHAT_LIVE_ID`,
  `CHAT_WORKING_ID`, `CHAT_STATUS_ID`, `CHAT_NOTICE_LINE_ID`, and `fn message_row_id(seq: u64) -> ElementId`
  (`("chat-message", seq)`). Also:
  ```rust
  impl ChatView {
      pub fn live_state(&self) -> Option<&Entity<TextViewState>>;
      pub fn message_state(&self, seq: u64) -> Option<&Entity<TextViewState>>;
  }
  ```
- The parts:
  - **Header:**
    - the agents pane's `status_dot` and its state paint, as a ring in the agent's hue;
    - a `Label` name;
    - a dimmer `Label` with `header_detail`;
    - a ghost × button that dispatches `Action::CloseTab`.
  - **Transcript:**
    - a `MessageScroller` following the tail, with the jump button and a bottom fade in the `center-pane` token;
    - `Mine` is a `Bubble` on the card surface, aligned right;
    - `Reply` is full width.
    - Each draws `TextView::new(&state)` of a `TextViewState::markdown(text, cx)` made when its seq first appears
      (keyed by seq) and kept while the tab is open.
    - `Live` draws `CHAT_WORKING_ID` (`Working…`, muted) while its text is empty. After that it draws the live state.
      That state is made with the first `ChatsEvent::Text` of a turn (`TextViewState::markdown` of that text), fed by
      `push_str` on each later one, and dropped on `TurnEnded`.
    - The `MessageScroller`'s item count follows `items().len()` through `splice` or `append`.
  - **Empty chat:** two `Label`s from `empty_lines`.
  - **Status:** a muted `Label` with `status_sentence(agent.state)`, under the list. The working sentence is not drawn
    while the transcript's `live_text()` is `Some`.
  - **`Mine`'s text** is drawn from `mine_markdown(text)`.
  - **Notice:** a `Label` with `notice.text()` in the error tone.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** in `chat_ui.rs` (`common::steps::{frame, with_window, click, drawn,
  label_of}`):
  - `an_open_tab_draws_its_chat_in_the_center_content`: `CHAT_ID`'s bounds lie inside `CONTENT_ID`'s;
    `EMPTY_HINT_ID` is not drawn.
  - `the_header_names_the_agent_its_program_and_the_defaults`: `label_of(CHAT_TITLE_ID) == "Earth"`; with agent
    defaults `opus` and `High`, `label_of(CHAT_DETAIL_ID) == "Claude Code · opus · thinking high"`.
  - `the_empty_chat_says_who_and_which_session`: both lines, with and without a session.
  - `each_stored_message_is_a_row_in_seq_order`: rows 1 and 3 are drawn with row 1 above row 3, and the tool at seq 2
    has no row. `message_state(1)`'s `rendered_text().as_str()` is the stored text.
  - `a_message_appended_draws_a_row`.
  - `the_live_reply_draws_working_then_its_text`:
    - `CHAT_WORKING_ID` is drawn before any chunk;
    - after `Text("Hi")` it is gone, and `live_state()`'s rendered text is `"Hi"`;
    - after `Text(" there")` it is `"Hi there"`, from the same entity, so the text was appended and not replaced.
  - `the_status_sentence_follows_the_agent`: an `AgentUpdated` to `Waiting` gives
    `label_of(CHAT_STATUS_ID) == "This agent is waiting for input."`.
  - `a_turn_started_elsewhere_draws_its_messages_as_they_come`: the agent is `Working` with no send. The status
    sentence is drawn, and each `MessageAppended` draws its row.
  - `the_working_sentence_is_not_drawn_beside_the_chat_s_own_reply`: during a send, with the agent `Working`,
    `CHAT_STATUS_ID` is not drawn; after `TurnEnded` with the agent `Done`, it reads `This agent finished its run.`.
  - `switching_tabs_keeps_each_chat`: Earth's `message_state(1)` is the same entity after Mercury's tab was shown and
    Earth's was shown again.
  - `the_close_button_closes_the_tab_not_the_agent`: a click on `CHAT_CLOSE_ID` removes Earth from `tabs()`, and the
    agent commands' fake saw no `close_agent`.
  - `a_streamed_chunk_wakes_the_chat_and_not_the_panes`: after one `Text` chunk, the agents pane, the intents pane and
    the settings pane render 0 times, counted as `architecture_remed.rs`' render tests count.

- [ ] **Step 3: Run to fail.**

- [ ] **Step 4: Implement.** Split `render` by part so no function passes about 100 lines. Colours come from the
  `center-pane` tokens and the agent palette only.

- [ ] **Step 5: Run to pass,** then fmt and clippy.

- [ ] **Step 6: The full check, then commit** `feat(app): the chat view in the center tab`.

### Task 6: The composer card and sending

**Files:**
- Create: `crates/app/src/views/chat/composer.rs`
- Modify: `crates/app/src/views/chat/mod.rs`
- Test: `crates/app/tests/chat_composer.rs`

**Interfaces:**
- Consumes: Task 4's `ChatsState::{send, ready}`, `ChatsEvent::Refused`; Task 3's `send_allowed`, `placeholder`,
  `SEND_LABEL`.
- Produces: ids `COMPOSER_ID` and `COMPOSER_INPUT_ID`, `SEND_ID`, and
  `ChatView::composer(&self) -> &Entity<TextareaState>`.
- The parts:
  - **The card:** a rounded card on the card surface, with a 2 px line in the agent's hue along its bottom edge.
  - **The box:**
    - `TextareaState::new(window, cx).auto_grow(1, 8).submit_on_enter(true).placeholder(placeholder(&agent))`, made
      once per `ChatView` (as `views/input_form.rs` makes its areas);
    - drawn with `Textarea::new(&state)`;
    - `InputEvent::PressEnter { .. }` sends.
  - **The send button:** a round icon button with an arrow, accessible name and tooltip `Send (Enter)`. It is
    disabled when `ChatsState::ready` or `send_allowed` is false.
  - **A send:** take the box's text, trimmed only for the check. When `ChatsState::send` returns `true`, empty the
    box.
  - **A refusal:** `ChatsEvent::Refused` puts its text back only into an empty box.
  - The paperclip, Create intent, and the mode, model and thinking dropdowns are not drawn in this plan.

- [ ] **Step 1: Record the clippy count.**

- [ ] **Step 2: Write the failing tests** in `chat_composer.rs` (`common::steps::{type_into, value_of, disabled,
  name_of, click}` and a local `press`):
  - `the_composer_says_message_name`: `composer().read(cx).placeholder() == "Message Earth"`.
  - `enter_sends_and_empties_the_box`: `type_into(COMPOSER_INPUT_ID, "hello")` then `press("enter")` gives
    `sent() == [(earth, "hello")]` and `value_of == ""`.
  - `shift_enter_makes_a_new_line_and_sends_nothing`: `"a"`, `shift-enter`, `"b"` gives `"a\nb"` and `sent()` empty.
  - `cmd_enter_sends`.
  - `enter_on_an_empty_or_blank_box_sends_nothing`: `""` and `"   "`.
  - `enter_twice_quickly_sends_once`: two presses before a frame give one send, because the turn has begun.
  - `the_send_button_sends_and_is_named_send_enter`: `name_of(SEND_ID) == Some("Send (Enter)")`, and a click sends.
  - `sending_is_off_while_a_reply_streams_and_while_the_agent_works`: `disabled(SEND_ID)`, and Enter sends nothing.
    The same holds before the first read answers (`pause_reads`).
  - `a_refused_message_comes_back_to_an_empty_box_and_the_chat_says_why`: `refuse(turn_in_progress())` gives
    `value_of == "hello"` and `label_of(CHAT_NOTICE_LINE_ID) == "This agent is still working on the last message"`.
  - `a_refused_message_never_overwrites_new_typing`: with `later()`, `"new"` is typed before the 409 is answered, and
    the box stays `"new"`.
  - `each_tab_keeps_its_own_draft`.
  - `the_box_grows_to_eight_rows_then_stops`: its height with 3 lines is above its height with 1, and its height with
    12 lines equals its height with 8.
  - `submit_on_enter_is_still_honoured_by_the_kit`: a direct `TextareaState` with `submit_on_enter(true)` emits
    `PressEnter` on Enter. This pins a `#[doc(hidden)]` builder, which a kit upgrade could drop.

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

What the owner finds goes to the coordinator. Nothing is built for it in this plan.
