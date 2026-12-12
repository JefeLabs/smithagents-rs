# The chat in an agent's tab, native (design, 2026-12-10)

Status: approved (ruled with decision 269; plan 1 built and merged into `main`, decision 284). Written against `main`
`545f90dc`.
Changed on 2026-12-10 for the owner's composer answers (decision 287, the owner's requirements item 8, asked while
trying `next10`). The program becomes a dropdown, joined by runtime and isolation, and changing any of them switches
the agent mid-chat. That switching has its own design (section 5). Create intent shows its drafts in the chat, and
the person confirms each one (section 9). Paste attaches images, files and links (section 9). Section 12 records the
answers, and section 13 gives the new order, with the plans renumbered.
Changed on 2026-12-11 for the approved switching design (decision 289). The program dropdown lists the runtime's
own program and sign-in pairs, several sign-ins of one program included (section 5; decision 295). Each mode resumes the agent's current session, which a switch replaces
(section 8). A moved agent's tab reads on from its new daemon (section 3). Plan 4 is split into 4a and 4b
(section 13).
Inputs: the owner's words and photo (`.superpowers/roadmap/chat-owner-requirements.md`), decision 269, the web view
design this replaces (`feat/chat-web-host`, `cf2bc795`, unmerged, kept as the record of that option), the daemon's
chat code (`crates/server/src/api/repos_agents.rs`, `ui_stream.rs`, `events.rs`, `service/turn.rs`), the client
(`crates/client/src/api`), the app (`crates/app/src/views/center.rs`, `tabs.rs`, `link.rs`,
`shell_state/domains.rs`) and the cached sources of `gpui-component` and `gpui-base` 0.11.0 under
`~/.cargo/registry/src/`.
Legend: **[decided]** decided by the owner, or by the coordinator for the owner (its decision number given);
**[my call]** proposed by the designer. The owner's answers are in section 12.

The chat is drawn natively in GPUI (decision 269). The React chat page in `web/` (`web/src/Chat.tsx` and its modules)
is not used by the desktop app.

## 0. What is true today

- **Every agent tab is empty.** `crates/host-desktop/src/main.rs` passes `PlaceholderHost` as the center-tab host, which
  draws nothing. The center panel keeps its content area (`CONTENT_ID`) for a web engine and reports its bounds to the
  `TabManager`; with no tab open it says "No chat open". A tab opens on New agent and on a click (`fix/agent-tabs`,
  merged at `9690afc9`, decision 270).
- **The daemon's chat routes.**
  - `POST /v1/agents/{id}/chat` with `{ "text" }` stores the user's message, starts the turn and answers with the
    reply as an AI SDK UI message stream (Server-Sent Events, `x-vercel-ai-ui-message-stream: v1`). The turn runs on
    if the caller goes away. A busy agent answers 409 `turn_in_progress` before any stream.
  - The stream is `start`, `start-step`, then one text part (`text-start` `t1`, `text-delta`s, `text-end`), then
    `finish-step`, `finish` and `data: [DONE]`; an `error` chunk comes before `finish-step` when the turn died or the
    stream fell behind. A `: keep-alive` comment comes every 15 seconds. `start`'s `messageId` is a fresh id, not the
    stored message's. The stream ends when the agent turns `done` or `dead` (`ChatStream::on_event`).
  - The streamed text is the only place the deltas exist: the per-agent delta hub feeds `/chat` and nothing else; a
    daemon test asserts that `turn_delta` is never published on the event bus (`crates/server/tests/api.rs`).
  - `GET /v1/agents/{id}/messages?after=&limit=` pages the stored transcript; `POST /v1/agents/{id}/messages` sends
    without a stream (202).
- **What a turn stores** (`service/turn.rs`): the user's message first; then assistant text is saved as its own
  message whenever a tool call follows it, and the tool call as a `tool` message whose text is `"Name: summary"`
  (`summarize_input`: the command, file path, pattern, URL or description, cut at 80 characters, masked); the rest of
  the text when the turn completes; a failure as an assistant message with the daemon's failure prefix. Text blocks
  within one saved message are joined by a blank line, which the stream does not carry.
- **Which agents take a message.** The daemon refuses a message only to a closed agent (`closed_at`;
  `service/agents.rs`). A `dead` agent takes one and resumes its session
  (`dead_agent_can_be_messaged_again_and_resumes`). `dead` is what a failed turn leaves (a rate limit, a sign-in
  failure), and what a daemon restart during a turn leaves. The daemon never sets `stopped`. A closed agent has no tab:
  the agents domain closes it (`remove_agent`). The chat is the app's only way to message an agent.
- **The client has no reader for that stream.** `smithagents-client` sends messages (`send_message`), pages the
  transcript (`messages`, `messages_page`) and reads the events WebSocket. The same `Client` serves local and remote
  runtimes: a remote one is reached through the relay's local listener.
- **The app ignores chat content**: `ShellModel` drops `message_appended` and `turn_delta` with the comment "Chat
  content belongs to the web tab"; `WorkspaceAgentsState` hands `message_appended` to the `TabManager`, whose host
  draws nothing.
- **The native parts exist** in `gpui-component` / `gpui-base` 0.11.0 (re-exported through `gpui-kit`):
  - `TextView` for markdown, selectable by default, with ⌘C copy, and a selection that spans several text views in
    one window (`text/text_selection.rs`, tested in `text/window_selection.rs`).
  - `TextViewState::push_str` and `set_text`, which turns an extension of the text into an append that parses in the
    background from the last block on.
  - `MessageScroller` (a virtual list that follows the tail, with a jump button and a bottom fade), `Message`,
    `Bubble`, `attachment` cards.
  - `TextareaState` with IME (`EntityInputHandler`), `auto_grow(min, max)` and `submit_on_enter` (`#[doc(hidden)]`):
    Enter submits, Shift+Enter inserts a new line, ⌘Enter always submits. The app already uses `TextareaState` with
    `auto_grow` (`views/input_form.rs`) and `TextView::markdown` (`views/intents/detail.rs`).
  - `Select`, `DropdownMenu`, `PopupMenu`, and GPUI's `group_hover` and `on_hover` for pointer-only hover.
  - Missing: a ready chat composer, a Rust reader of the UI message stream, tool and plan cards.

## 1. Where the chat is drawn

**Tab kinds** [decided, decision 269, for the split; my call for the names]:
- **Native:** the chat tab of an agent. It is drawn by the app with the parts above.
- **Through the center-tab host** (`CenterTabHost` and the app's `Engine`, which stay): document tabs (an artifact, a
  file, Markdown or HTML an agent made), dashboards, and the Browser tab on CEF (architecture spec 4.6).
- Not decided here: terminal and flow tabs.

**The first native chat (plan 1), transitional** [my call; a ruling for the coordinator]:
- The center draws the native chat for the active tab's agent inside the content area (`CONTENT_ID`), under the
  agent bar, where the web engine's rectangle was to go.
- The tab effects still go to the `TabManager` as today. In production its host is `PlaceholderHost`, which draws
  nothing, so nothing covers the chat.
- Tabs stay keyed by `AgentId`, as today.
- **Ruling:** until the document-tabs plan (plan 7), no plan wires a real host into `host-desktop`. A real host would
  open a page for every agent tab and paint it over the chat.

**The end state (plan 7):**
- A tab has its own id and a kind: `Chat(AgentId)` or `Document(…)`.
- Only the non-chat kinds reach `CenterTabHost`; the `TabManager` stops opening a page for agent tabs, and
  `TabKind::Chat` (`crates/center-host`) leaves the host's spec.
- The `Engine`'s occlusion guards apply to host tabs only.

**One chat view per open tab** [my call]. A chat view is made when its tab opens and dropped when the tab closes. So
switching tabs keeps each chat's scroll position, draft and running reply. **Drafts** have one store in the chat's
domain: in memory, by agent, for the app's run, never on disk and never in a log. A tab that closes leaves there the
text in its box, and a sent text no read has settled (section 3); each is added on a new line to what is kept. The
agent's next tab starts with it in the box. When the agent closes, its draft is dropped. The view has
three parts: the header, the transcript and the composer. Plan 1 uses neither `Select` nor `DropdownMenu`; they are
the later plans' (modes, model and thinking).

## 2. The app's reader of the chat stream

**In the client crate** (`crates/client/src/api/chat.rs`) [my call]. `Client::chat(id, text)` posts to
`/v1/agents/{id}/chat` and returns a stream of reply chunks.
- **The same reader for every runtime:** a remote runtime's `Client` reaches the daemon through the relay's Unix
  socket, which copies bytes and changes nothing in the stream.
- **What an open reply holds on a remote runtime.** On a pinned-HTTPS runtime, each connection the relay carries holds
  one of its turns (`RelayLimits::tls_carried`) for its whole life, and the chat makes the app's first long-lived HTTP
  request: one open reply per running turn the chat started. The 16 turns of today would let 15 open replies and the
  events socket make every other request wait 10 s and fail as a lost connection. Plan 1 raises `tls_carried` to 32,
  the daemon's own cap on one address's connections (`MAX_PER_ADDRESS` in `crates/server/src/tls.rs`; a 33rd is
  closed at accept, so more turns would carry nothing). Nothing caps open replies per runtime, since the daemon has no
  limit on running turns (fix-list 101). Plan 1 has no second, non-streaming send path.
- **The token:** it goes in the `Authorization` header, as on every call, and never in the URL.
- **Nothing is logged** of the stream's text, the user's text or a chunk.

**The decoder** is pure and is tested on its own:
- **Framing.** It buffers bytes, because a line, or one UTF-8 character, can be split across two network reads. An
  event is its `data:` lines up to a blank line. Comment lines (`: keep-alive`) are skipped. `data: [DONE]` ends the
  stream.
- **The chunks it gives:**
  - `text-delta` gives its `delta`;
  - `error` gives its `errorText`;
  - `finish` gives the end.
- **What it skips:** `start`, `start-step`, `text-start`, `text-end`, `finish-step`, and any type it does not know, so
  a newer daemon's added chunk types break nothing.
- **What fails:** a `data:` line that is not JSON is a decode error. One event longer than 1 MiB ends the stream with
  `ClientError::ResponseTooLarge`, as every other answer from a daemon is bounded (a daemon on another machine is not
  trusted to keep its answers small).

**Its limits:**
- Opening, until the daemon answers with a status, is bounded by the client's long-operation total
  (`LONG_OP_TOTAL_TIMEOUT`, 30 minutes), as a create is. The daemon stores the message only after it has resolved the
  agent's environment and the turn's place, which for a container or a sandbox can take minutes.
- After that there is no total limit, because a turn can run for hours. A silence limit of 45 seconds (three missed
  keep-alives) ends the stream as a lost connection.
- A body that ends before `finish` is also a lost connection (`ClientError::Transport`), so a remote link reconnects
  as it does for any other request.
- A refusal before the stream (409 `turn_in_progress`, 404, 401) is the client's usual `ClientError::Api`.

**In the app, `ChatCommands`** (`crates/app/src/link/chat.rs`) follows the link's other command traits. It has two
commands:
- `messages(agent, after_seq)`;
- `chat(agent, text)`, which resolves once the daemon has answered, to a stream of chunks.

`DaemonLink` runs the reader on the link's runtime and forwards each chunk to the UI over a channel. When the
receiving side goes (its tab closed), the reader stops at once, not at the next chunk, and the reply's connection
closes; the turn runs on in the daemon. The same holds while the send is still opening: a caller that goes ends the
request at once rather than after up to 30 minutes (the daemon's send runs detached, so the turn is not touched). An
opening that loses its connection tells a remote link, as every other request does. Headless tests inject a fake
through `ShellOptions`.

## 3. The transcript

**What it holds** [my call]:
- The stored messages, ordered by `seq` and deduplicated by id.
- At most one running turn the chat started itself.

**Where messages come from:**
- **On open:** the whole transcript, `messages(agent, 0)` (the client already pages it).
  - The client gives up on a transcript over 100 pages or 32 MiB (`ResponseTooLarge`). The chat then reads the pages
    itself and keeps only the last 1,000 messages. The daemon's route has `after` and `limit` only, so no read can
    start from the end. A later plan prepends older pages on scroll (`MessageScroller::prepend`), which needs a
    `before` on the route.
- **While open:** `message_appended` events. `WorkspaceAgentsState` passes each one to the chat of its agent.

**When the transcript is read again: one rule, kept in the chat's own domain** (decision 271, both rounds). A read
is **owed**:
- when the chat's session is made (with its tab, or with the shell for the tabs already open);
- after the connection reaches `Connected` (`ConnectionEvent::Connected`). The link sends its snapshot before it can
  serve a read, so a read at the snapshot can fail, and the events of a reconnect's gap are dropped as older than the
  snapshot;
- after a send that got no answer, and after a stream ends;
- after a read that failed.

An owed read is tried only while connected, and one read per chat at a time, the tail read included: when it becomes
owed, at each `Connected`, and each time the tab is shown again. The sessions made with the shell try theirs once the
shell is built (a deferred call), so a shell made already connected reads its tabs.
- **What it asks for:** the messages after the `seq` up to which the transcript holds every message
  (`whole_through`), not after the last `seq` held. An agent's `seq`s are dense, but events skip the messages stored
  while the link was down, so a held `seq` says nothing of the ones before it. A read's answer raises that mark to
  its last row; an event raises it only when its `seq` follows with no gap; the tail read sets it to its last row,
  so later reads do not ask from 0 and walk the tail again. The mark is read when the read becomes due, before its
  task runs, so events taken meanwhile cannot move it.
- **Each message is drawn once,** whatever came first: the transcript is keyed by `seq`, and a read's answer holding
  rows events already drew adds nothing for them.
- A failed read is not retried at once; it waits for the next `Connected` or the tab shown again, so a daemon that
  refuses reads is not asked in a loop. A failed read never clears what is drawn.
- A read owed while one runs is made as soon as the running one answers. A turn settles only on a read begun after
  its stream ended, so an answer from before the reply was stored never ends it.
- A read after a reconnect never starts again from 0: a restarted daemon keeps its store, so `seq`s never go back.
  Choosing another runtime in the runtime selector replaces the whole shell. An agent moved to another runtime
  mid-chat (the switching design, plan 4b) is the one change of daemon a tab sees. Its record and chat move with
  every `seq` kept, so the tab's reads go on after `whole_through` from the new runtime's daemon.
- A transcript too large even for the tail read ("gave up") is not read again, at `Connected` or when its tab is
  shown, until its tab is opened again.
- **A notice keeps its source** (the send, the stream or a read). A failed read says its sentence only when no
  sentence from the send or the stream is shown, so it never hides, say, "The agent stopped unexpectedly."; a read
  that answers clears a sentence a read set.

**A send, step by step.** The stream and the events come over two different connections, so their order is not
fixed. The rule below does not depend on it.
1. **Send.** The chat notes the last `seq` it holds, shows the sent text as a pending user message and opens the
   stream.
2. **The stored user message arrives.** The first stored user message after that `seq` whose text equals the sent
   text replaces the pending one. The daemon stores the text as sent, and the composer sends it untrimmed. A user
   message with other text (another window's) is a message of its own and never takes the pending one's place.
3. **While the reply streams:**
   - the streamed text shows as one live reply at the tail;
   - stored assistant and tool messages after that `seq` are kept but not drawn, so no text shows twice;
   - before any text has come, the live reply shows a muted "Working…".
4. **When the stream ends** (`finish`, `[DONE]`, an `error` chunk or a lost connection), the chat reads the messages
   after the noted `seq`. Once that read answers, or fails, the live reply is dropped and the stored messages show.
   Ending only after the read means no frame is drawn with neither the live text nor the stored text.
   - At a normal end (`finish`), the daemon ended the stream after the turn stored everything, so the read covers an
     events socket that lags behind.
   - After an `error` chunk or a lost connection, the turn may still be running. What it stores later draws as it
     arrives, as for a turn the chat did not start.

**Before the first read of the transcript answers, sending is off:** the `seq` a send notes would be wrong, and every
earlier reply would be held for the turn. A failed first read shows its notice and is owed.

**A turn the chat did not start** (an intent's run, another window, a reconnect in the middle of a turn) has no deltas
to read. The chat shows the agent's status sentence, and stored messages draw as they arrive.

**Status sentences**, from the agent's state (decision 271):

| State | Sentence |
|---|---|
| `working`, `quiet` | "This agent is still working. The reply will appear here when it finishes." |
| `waiting` | "This agent is waiting for input." |
| `blocked` | "This agent is blocked." |
| `dead` | "This agent stopped unexpectedly." (the state label's words; it still takes a message) |
| `stopped` | "This agent has stopped." (the daemon never sets it today) |
| `idle`, `done` | (none: a `done` agent takes the next message) |

While the chat's own reply streams, the working sentence is not shown: the live reply stands for it.

**Errors:**
- **A refusal** (an error answer from the daemon before any stream, or no connection to send on) means the message was
  not taken. The pending message is removed and its text goes back to the composer: into an empty box as it is, else
  added after what the box holds, on a new line, so typed text is never lost.
  - For 409 `turn_in_progress` the chat says "This agent is still working on the last message."
  - With no connection it says "Lost the connection to the daemon."
  - For any other refusal it says the daemon's sentence.
- **No answer** (a timeout, a lost connection) does not mean the message was not taken: the daemon stores it and
  starts the turn even when the caller goes away. The chat keeps the pending message, keeps Send off, and owes a read.
  - When a read answers with the stored user message (same text, after the noted `seq`), the turn goes on as one the
    chat did not start.
  - When a read answers without it, the text goes back to the composer as for a refusal.
  - Until a read answers, nothing is given back and nothing more can be sent.
  - The chat says "The daemon did not answer in time." after a timeout, and "Lost the connection to the daemon."
    after a lost connection.
  - **Accepted window** (decision 271, fix-list 100): a turn still preparing (its environment, container or sandbox)
    when that read answers may store the message afterwards, after its text was given back. The daemon reserves the
    agent's turn before the preparation (`reserve_turn`) and holds it until the turn ends, so a resend is refused for
    the whole turn: a duplicate needs the resend to land after the turn ends, by when the stored message has usually
    come by its event and is drawn.
  - **A tab closed before a read answers:** no read can give the text back any more, so when the chat closes with a
    sent text whose stream never opened and whose stored message was not seen, that text is kept as the agent's
    draft (see section 1).
- **An `error` chunk:** its text shows under the transcript until the next send. If the stream fell behind, the
  daemon's own sentence says the full reply will appear when the agent finishes, and it does, by the rule above.
- **A stream that cannot be read** (a decode error, or an event over the bound) ends like a lost one: the chat reads,
  and says the error's sentence.

## 4. Streaming into `TextView`

**How the kit parses** (`text/state.rs`): a full parse is synchronous only up to 4 KiB, and a longer one lands later
from a background parser. Each state also starts a background parser and a receiver task.

**Stored messages** (decision 271) [my call for the mechanics]:
- A stored row's `TextViewState` is made lazily, the first time the scroller lays the row out, and cached by `seq`
  while the tab is open. So opening a transcript of thousands of messages parses only the rows on screen, and
  scrolling back does not parse a row again.
- States are made only for rows that are drawn: a tool message has none.
- A reply held during a turn gets its state when it is taken, so it parses in the background while the turn runs.
- **The person's pending message** gets its state when the send begins. When its stored message takes its place, the
  same state moves to the stored row (same text), so a pasted text over 4 KiB never draws an empty bubble; a text
  given back drops it.
- Whether a selection survives its row leaving the virtual list, and whether a drag-selection can span unmounted rows,
  is unverified and on the owner's checklist.

**"Parsed"** means the state's rendered source is not empty (`rendered_text().source()`): the source trails the text
last given to the state until that text's parse lands. The rendered text itself is not the test, since a reply that
renders nothing keeps it empty after its parse.

**The live reply** has one `TextViewState`. The chat drains every chunk that arrived together and makes one `push_str`
per wake, so the work follows the frame rate rather than the chunk rate. `Working…` is drawn until the live state is
parsed: a first wake over 4 KiB parses in the background.

**The swap.** When the turn ends, the chat makes the state of any reply row of the turn that has none yet (a reply
that came in the very read that settled the turn was never held). The live reply stays drawn in place of the turn's
reply rows until each is parsed, or for at most one second. So a reply over 4 KiB never draws a frame with an empty
row where the live text was. Then the live state is dropped and the stored rows take its place, and the chat stops
watching their states. The person's own message is drawn throughout. A new send during the wait ends it at once.

**Model output is drawn with the app's rules for it**, on every chat `TextView`, the person's own text included. The
intent body's two guards move to a shared module:
- `no_image`: an image's source fails at once, so no Markdown `![…](…)` or HTML `<img>` is fetched. GPUI's HTTP
  client is a null one today, but the chat must not be the view that starts fetching the day one is installed.
- `open_body_link`: a clicked link opens only over http or https, never `file:` or another app's scheme.

**The cost found** (`text/state.rs`, `increment_update`):
- An append copies the whole text for the background parser and parses again from the last block on.
- A long last block, such as a big code block or table that is still streaming, is therefore parsed again on every
  append, and its total cost grows with the square of its length divided by the batch size.
- One append per wake bounds the batch to a frame. The parse runs off the UI thread, so the expected symptom is CPU
  time and a lagging tail, not a frozen window.
- Block surfaces (`markdown_ext.rs`, `block_surface`) are quadratic while streaming by their own docs. The chat does
  not use them.
- If the owner's check (section 11) finds a long code block lagging, the next step is to make the batch larger for a
  last block over a size threshold.

The streamed fade-in (`stream_fade`) is left off in plan 1 [my call]: it adds nothing a test can pin, and it can come
with the look's polish.

## 5. The look (from the owner's photo)

**The colours** (decision 271: a default, on the owner's checklist). Every colour is a token; nothing is hard-coded.
- The center stays `center-pane` (`fix/shell-look`).
- The person's messages are `Bubble`s of `BubbleVariant::Muted`: background `muted`, text `foreground`. That is a
  visible step from `center-pane` in both themes (dark: L 0.26 on 0.22; light: 0.955 on 0.985), and the variant sets
  its own text colour. (`card` is now the black side panes' surface, so a card-coloured bubble would be a black box.)
- The agent's replies have no bubble: text on `center-pane`.
- The composer card is `muted` with `foreground` text. The text field inside it draws no fill and no border of its own:
  `Textarea::appearance(false)`.

**Header: status ring, name, "Claude Code · opus · thinking high".** The photo's × is not drawn: the tab has its own
close (decision 271).
- **The ring:** the agents pane's status dot and its state paint, drawn as a ring in the agent's hue.
- **The name**, then in a smaller, dimmer type:
  - the program's name (`AgentProgram::name`): the program the agent's next message runs on. It changes when the
    person switches the program (plan 4);
  - the model and effort the next turn uses. Until plan 3 these are the runtime's agent defaults for that program
    (`AgentDefaults.programs`, read from the intents domain), each left out when it is not set. A model left out may
    still be one the provider's manifest names as its `default_model`, so "Claude Code" alone can hide the model in
    use until plan 3. From plan 3 on they are the agent's own (decision 287).

**Empty state: "Say something to Earth. This chat is session 6ba214dc; every message resumes it."**
- "Say something to NAME."
- Before the first turn the agent has no session (`harness_session_id` is `None`), so the second sentence reads "Its
  first message starts a session." When there is a session it shows the session id's first 8 characters.

**Messages** [my call]:
- the user's in a muted `Bubble`, aligned right;
- the agent's replies full width with no bubble;
- markdown in both. A markdown soft break reflows to a space (`gpui-base` `format/markdown.rs`,
  `test_soft_break_reflows_to_space`), so a user's single line breaks are made hard breaks before drawing, outside
  fenced code, with two trailing spaces (a backslash would show as a literal `\` at a block's end, such as a list
  item's or the line before a fence). The lines show as typed.
- The scroller's jump button says the kit's "Jump to latest".

**Composer card.**
- A rounded `muted` card with a thin accent line in the agent's hue along its bottom edge.
- The paperclip (attach, plan 6) at its top left.
- "Create intent" (plan 5) at its top right.
- The text area:
  - placeholder "Message NAME";
  - grows from 1 to 8 rows;
  - Enter sends, Shift+Enter makes a new line and never sends, ⌘Enter sends too. (With `submit_on_enter`, the kit
    still emits `PressEnter { shift: true }` after it breaks the line, so the chat sends only on
    `secondary || !shift`.)
- The bottom row:
  - the mode dropdown (plan 2);
  - the program dropdown, joined by the runtime and isolation dropdowns (plans 4a and 4b) [decided, decisions 287
    and 289]. Each can be changed at any time, on the same agent. The next message after a change starts a fresh
    session on the new program, runtime or isolation, handed the chat so far.
    - The program dropdown lists the agent's runtime's own program and sign-in pairs, never another runtime's
      (decisions 289 and 295). Each sign-in is named by its label, else its plan, never its email: "Claude Code · Max
      (personal)", "Claude Code · Max (work)".
    - Choosing another sign-in of the same program is a switch like a program's: a fresh session, handed the chat.
      It waits for the limits and usage design's plan (decision 294), which records each agent's sign-in.
    - The switching has its own design, approved: what stays the agent's, how the chat is handed over, what is
      refused, and how the row fits. It is `docs/superpowers/specs/2026-12-11-switching-an-agent-mid-chat-design.md`.
    - It replaces this design's earlier "the program's name, a label and not a dropdown" and "an agent keeps its
      program for life";
  - the model and thinking dropdowns (plan 3);
  - a round send button with an arrow. Its tooltip says "Send (Enter)", and the Enter hint moved there from the old
    placeholder.

**Send.**
- Sending is disabled while:
  - the text is empty or only whitespace;
  - a reply is streaming;
  - the agent works on another turn;
  - the agent is `stopped` (a state the daemon does not set today);
  - the app is not connected;
  - the transcript's first read has not answered;
  - a send got no answer and no read has answered since.
- A `done` or `dead` agent takes a new message: it resumes the session.
- Stopping a running turn has no daemon route and is not in the photo. It is left for later.

## 6. Tool calls and plan text, in their minimal first form (the old plan 5)

The response cards replace this section's plan (decision 274). Their design is
`docs/superpowers/specs/2026-12-10-chat-response-cards-design.md`, on `feat/chat-cards`, and their plans are built
on that branch beside these. The section is kept as the record of the minimal form.

- **A tool call** is a stored `tool` message, `"Name: summary"`. It is drawn as one compact row at its `seq`: the tool's
  name in a muted weight, then the summary on one line with an ellipsis. It does not expand. The text is the daemon's,
  masked and cut at 80 characters, and is drawn as plain text, never as markdown. Plan 1 keeps tool messages in the
  transcript but does not draw them, as the React page did not.
- **Plan text:**
  - The reply to a Plan message is marked "Plan" and has the "Go ahead" action (plan 2, section 8).
  - Where its text comes from is for the modes plan's pre-flight recording to say. It may arrive only inside the
    `ExitPlanMode` tool call's input; then the daemon's stream parser makes that input the reply's text.
  - Plan 5 draws a plan as a card: a "Plan" title and the plan's markdown.
- Whether a tool row needs more than the summary text (the input, the result, a structured record on the message)
  was the old plan 5's question. The minimal form needs no daemon change.

## 7. Artifacts

**Nothing in the daemon is called an artifact today.** No core type, route or event exists. The only trace of a file an
agent wrote is a tool line such as `Write: docs/report.md`, which is cut at 80 characters and masked. The app must not
derive artifacts from that display text.

**What the daemon would need** (plan 7, with its own short design):
- a record of what an agent made, kept with the turn: the path relative to the agent's folder, a kind (Markdown,
  HTML, an image, a dashboard document) and the `seq` it follows;
- an event when one is recorded;
- a read route for its content, scoped to the agent's folder, container or sandbox.

**In the chat:** a native item at its `seq` (an icon, the file's name and its kind) whose click opens a document tab.
That tab may be a web view, through the center-tab host (decision 269). Until plan 7 the chat shows no artifacts.

Forms and approval cards inside the chat (the architecture spec's A2UI in chat) stay open: native items, or links to
a document tab (decision 269).

## 8. The three modes: Ask, Plan and Agent (plan 2)

Unchanged from the web view design. Only its plan numbers and its page-side lines changed.

**What each mode means for the run.**
- **The same turn in all three:** each is one turn of the same agent, with the same folder, program, model and effort,
  and the same queue and limits.
- **The current session:** each resumes the agent's current session (`--resume`), so what an Ask or a Plan turn found
  is in the context of the next Agent turn ("go ahead with the plan" works). A switch of program, runtime or
  isolation starts a new session, handed the chat so far, and later turns resume that one (the switching design).
- **Only the permissions differ.** For Claude Code, the table compares against the two command lines the harness builds
  today (`crates/server/src/harness/claude.rs`):
  - a turn's `build_args`: `-p`, `--output-format stream-json`, `--verbose`, `--include-partial-messages`,
    `--dangerously-skip-permissions`, then `--resume`, `--model`, `--effort`, `--append-system-prompt`;
  - a polish pass's read-only `build_structured_args`.

| Mode | Meaning | Claude Code's command line: today's turn line, with |
|---|---|---|
| **Agent** | Works as today: reads, edits, runs commands and uses its MCP servers, all without asking. | Nothing changed: `--dangerously-skip-permissions`. |
| **Plan** | Reads and writes a plan; changes no file (Claude Code's plan permission mode). | `--permission-mode plan` and `--permission-prompts none` in place of `--dangerously-skip-permissions`. The mode refuses edits. `none` refuses at once anything that would ask (an MCP tool, a command that is not read-only, the approval `ExitPlanMode` asks for), so a turn never waits on a prompt no one can answer. Settings, hooks and MCP servers load as in Agent. |
| **Ask** | Answers from what it reads; changes no file. | **Unknown: not chosen here.** Plan 2's pre-flight recording tries the candidates below, and the coordinator picks from its findings. |

The candidates the recording tries for Ask (none is picked by this design):
- **A read-only tool set:** `--tools Read,Grep,Glob` (no Bash, Edit, Write, NotebookEdit or subagents), with
  `--permission-mode dontAsk` and `--permission-prompts none`, so anything that would ask is refused at once.
- **The same, plus the polish pass's other guards.** That read-only line is the one this daemon already runs against
  real Claude Code. Its guards:
  - `--restricted`: no settings file, so no hook or plugin;
  - `--strict-mcp-config`: no MCP server;
  - `--settings {"permissions":{"blockReadsOutsideWorkingDirectories":true}}`: reads stay in the folder.
- **A permission mode:** `--permission-mode plan` with an appended instruction to answer rather than plan, or another
  mode the program offers by then.
- **In every case** without `--no-session-persistence`, so the answer stays in the agent's session.

What the recording must show for the chosen line:
- no file in the folder or outside it changes (`git status` clean, nothing new);
- a question about the code is still answered from reads of the code;
- `--resume` of the agent's session works under it;
- the repository's `CLAUDE.md` still reaches the run;
- a refused tool ends the turn cleanly;
- the runtime's assigned sign-in works under it. A `--restricted` run is known to take the stored login
  (`recordings/claude/FINDINGS.md`); an assigned `CLAUDE_CODE_OAUTH_TOKEN` under `--restricted` was never tried.

**Version and refusals.**
- Plan's line needs Claude Code 2.1.259 or later (`MIN_STRUCTURED_VERSION`, the first version with
  `--permission-prompts`). So does Ask's, if it uses that option.
- A program that refuses one of a mode's options fails the turn with the existing "too old" or "lacks this option"
  sentence. `refused_option` matches only the structured line's options today; it is widened to the turn's.
- An Ask or Plan message is never retried as Agent.

**Where the modes apply.**
- Each agent provider's manifest declares its modes, and only the modes its recordings show:
  - Claude Code `["ask", "plan", "agent"]`;
  - agy and Codex `["agent"]` only. agy's recorded command line has `--dangerously-skip-permissions` and no plan or
    read-only flag. A mode is added with a recording that shows it.
- `GET /v1/programs` reports each program's modes.
- By isolation:
  - **Worktree and folder agents, containers and Docker Sandboxes:** the program's arguments pass through unchanged
    (`turn_args`, sbx's `exec_args`), so each mode's line applies as it is.
  - **Strands Box: refused for Ask and Plan** (409 `mode_unavailable`, "Ask and Plan are not available for an agent in
    a Strands Box yet."). The box's profile sets `agent.skip-permissions=true`, and the box adds the bypass itself
    after removing the daemon's, so a Plan or Ask line would run beside the bypass. The refusal is lifted when a
    recording shows a per-run way to turn the box's bypass off.

**What a message carries to the daemon.**
- **The body:** for `POST /v1/agents/{id}/chat` and `POST /v1/agents/{id}/messages` it becomes
  `{ "text": "…", "mode": "ask" | "plan" | "agent" }`. `mode` may be left out and then means `agent`, so every
  existing caller keeps today's behavior.
- **A new core enum,** `TurnMode { Ask, Plan, Agent }` (snake case, default `Agent`):
  - it is on `SendMessageRequest` and is carried into `TurnRequest.mode`;
  - it is recorded on the user's message (`ChatMessage.mode`), a new nullable column in a new migration; a row
    without it is `agent`;
  - the `message_appended` event carries it, so the transcript marks Ask and Plan messages.
- **Refusals,** before anything is stored:
  - a mode the agent's program does not declare: 400 `mode_unsupported`, "Claude Code is the only program with Ask
    and Plan.";
  - the Strands Box case above: 409 `mode_unavailable`.
- **Turns not started by a chat message** (an intent's start, its brief) stay Agent.
- **An older daemon** ignores `mode`, so `PROTOCOL` goes up with this change (the app refuses a daemon of another
  protocol). The app's `Client::chat` and `send_message` take the mode.
- **What the app offers:** Ask and Plan only for a program whose status lists them, which an older daemon's never does.

**The default** [decided, decision 287: the recommendation, told to the owner as going ahead unless they say otherwise].
- The composer opens on the mode of the agent's last message of the user's own, read from the transcript (no new
  field), so the choice survives closing the tab and restarting the app.
- With no such message:
  - **Ask** for an agent made with New agent: the v1 loop's research and ideation chat, the photo's choice, and the
    safe one;
  - **Agent** for an agent started from an intent: its chat steers work already under way.

**What the owner sees** [my call].
- The reply to a Plan message is the plan, marked "Plan", with one action under it, "Go ahead". It switches the
  composer to Agent and sends "Go ahead with the plan."
- A reply to an Ask message is marked "Ask".
- The dropdown shows each mode's one-line meaning:
  - "Answers without changing files";
  - "Writes a plan without changing files";
  - "Works in this agent's folder".

**Unknowns, settled by a pre-flight run before plan 2.** The coordinator runs it with its own config folder (decision
141), and the findings go under `recordings/claude/`.
1. **A Plan turn** (`--permission-mode plan`, `--permission-prompts none`):
   - Does it edit nothing?
   - Where is the plan's text? It may arrive only inside the `ExitPlanMode` tool call's input, and
     `--permission-prompts none` refuses that call's approval.
   - How does the turn end after the refusal?
2. **An Ask turn:** each candidate above, against the list of what it must show. The coordinator records the chosen
   line in the decisions file before plan 2's tasks are written.
3. **A resumed Agent turn after each:** does it see the plan or the answer?

## 9. Create intent, model and thinking, attach

**"Create intent" at the composer's top right (plan 5).**
- **Shown only while the pointer is over the text area component** (the composer card) [decided]. It is never shown
  on keyboard focus: a composer has the keyboard almost the whole time someone types, so the button would show nearly
  always. In GPUI this is the card's `group_hover`, a style that follows the pointer only.
- **What it does** [decided, decision 287, answer 2]. It drafts one or more intents from the session. The drafts
  appear in the chat, and the person confirms each one before it is sent as an intent. Nothing becomes an intent
  without that confirmation.
- **The daemon already has the intent route:**
  - `POST /v1/intents` with `SeedInput::Chat { agent_id, from_seq, to_seq }`;
  - the repository defaults to the agent's;
  - the seed is the transcript (`seed_from_transcript`), tagged with the chat and its session;
  - an empty transcript is refused.
  The route has no caller: the app's create screen sends `SeedInput::Text`.
- **Drafting** [my call for the mechanics]:
  - **A new route,** `POST /v1/agents/{id}/intent-drafts`, with `{ "typed": … }`, the composer's text if there is
    any. It builds the seed text as a chat seed does, with the typed text added as the last user line. It then runs
    one structured pass under the polish pass's program and model (`pass_program`), and answers with one to five
    drafts, each with a title, a description and a kind.
  - The pass is read-only and does not resume the agent's session. So it takes no turn, leaves the agent's context
    alone, and works while a turn runs.
  - **Nothing is stored.** An empty transcript with no typed text is refused (400), as a chat seed is today. In code
    a draft is an `IntentDraft`, apart from `IntentState::Draft`, the first state of an intent that exists.
- **In the chat:**
  - While drafting, the button shows that it is working and is disabled. A failed draft shows its sentence under the
    composer.
  - The drafts show after the last message as cards. Each has its title, description and kind, and two actions:
    "Create intent" and "Dismiss". They live in the chat view's memory, so closing the tab drops them [my call].
- **Confirming a draft.** "Create intent" on a card posts `POST /v1/intents` with `SeedInput::Chat`, a new
  `draft: Option<IntentDraft>` (serde default) and the draft's kind in the request's `kind`.
  - The seed text is the draft first, then the transcript as its context. So polish starts from what the person
    confirmed, and the intent keeps its chat source and session.
  - The card then reads "Intent created", with the intent's title, and the shell opens that intent in the right
    pane.
  - The typed text stays in the composer until the person sends or clears it.

**Model and thinking (plan 3).**
- **Today:**
  - model and effort exist only per program per runtime (agent defaults, `programs.{program}.{model,effort}`), read at
    the start of each turn;
  - the app has no editor for them;
  - no list of model names exists anywhere;
  - `--effort` takes `low`, `medium`, `high`, `xhigh` and `max`;
  - agy's level is part of its model name.
- **New, daemon:**
  - Each provider manifest lists its models (an `id`, a label, an optional context note such as "1M context") and its
    effort words. agy has none, so the thinking dropdown is hidden for an agy agent. Claude Code's list is `opus`,
    `sonnet`, `haiku` and the 1M-context forms (decision 287).
  - `ProgramStatus` reports both.
  - The choice is kept per agent (decision 287). Switching the agent's program resets both to "Default" (the
    switching design).
    - `Agent` gains `model: Option<String>` and `effort: Option<Effort>` (a new migration);
    - `PATCH /v1/agents/{id}` takes `{ "model": …, "effort": … }`. `null` returns to the runtime's default. The same
      model-name check as agent defaults applies (400 `invalid_model`);
    - a turn uses the agent's value, else the runtime's;
    - an `agent_updated` event follows.
- **New, app:**
  - two dropdowns (`Select`), each with "Default (…)" first, then the listed values; a stored value outside the list
    shows as itself;
  - the header's line follows.

**Attach (plan 6).** What it takes is decided (decision 287, answer 3). How it works gets its own short design first.
- Nothing exists end to end.
- **Three ways in:**
  - **The paperclip** opens the app's native open panel (files from disk, images included). The app reads and
    uploads them.
  - **Paste** (⌘V in the text area) takes what the pasteboard holds:
    - an image is attached as an image file;
    - files copied in Finder are attached as those files;
    - a link is fetched, and the page's contents are attached.
  - Pasted text that is not a link goes into the box as text, as today.
- **For attach's own design to settle about a pasted link:**
  - who fetches it: the app, on the person's machine, or the daemon where the agent runs;
  - what "the page's contents" are: the HTML, or its readable text as Markdown;
  - the size and time limits, and which schemes (http and https only);
  - what a link to a private or local address does;
  - whether the link's own text also stays in the message.
  My leaning [my call, for that design to confirm]: the app fetches it, over http or https only and with no cookies.
  It attaches the readable text as a Markdown file named after the page's title, bounded in size and time, and keeps
  the link in the message.
- An upload route, `POST /v1/agents/{id}/attachments`, with per-file and per-message limits.
- The files go where the agent can read them:
  - its folder, for worktree and folder agents;
  - inside the container or sandbox, for those. This is the hard part.
- The message names the files.
- `attachment` cards show them in the composer and in the message.
- An attachment from before a switch of runtime or isolation stays where it was put (the switching design).

## 10. Every daemon-side change, together

| Plan | Change | Wire |
|---|---|---|
| 1, first native chat | none | none |
| 2, modes | `TurnMode`; `mode` on `SendMessageRequest`, `TurnRequest` and `ChatMessage` (a new migration); manifest modes in `ProgramStatus`; Plan's line and the chosen Ask line; `refused_option` widened; the Strands Box refusal; the plan's text in the stream parser if the recording calls for it | `PROTOCOL` +1: an older daemon would run an Ask or Plan message as Agent |
| 3, model and thinking | manifest models and efforts in `ProgramStatus`; `Agent.model` and `Agent.effort` (a new migration); `PATCH /v1/agents/{id}`; the turn's choice | new route: 404 on an older daemon, which the app reports |
| 4a, program and isolation; 4b, runtime | as their design's section 11 says (`2026-12-11-switching-an-agent-mid-chat-design.md`) | as that section says |
| 5, Create intent | `POST /v1/agents/{id}/intent-drafts`; `SeedInput::Chat.draft` | new route: 404 on an older daemon; `PROTOCOL` +1 with `draft`, which an older daemon ignores |
| 6, attach | `POST /v1/agents/{id}/attachments`; per-isolation placement | new route: 404 on an older daemon |
| 7, document tabs | the artifact record, its event and its read route (section 7) | new route and event |

The old plan 5 (tool and plan items) needed no daemon change in its minimal form. The response cards, which replace
it, list their own changes.

- Each wire change regenerates `web/src/generated/wire.ts` and the schema with `cargo contractgen`, which moves
  `WIRE_SCHEMA_HASH`.
- `PROTOCOL` was 17 on `main` when this was written. Every merge takes main's next numbers (decision 318): the
  composer's first daemon change, the first to merge, took `PROTOCOL` 18 and migration `0020`. D7 and the cards
  renumber what is not yet in `main` when they take `main`, and the composer's later daemon change takes main's next
  at its merge.

## 11. What the owner checks by hand once the first chat shows

Headless tests cannot show these; they need the real window, the real keyboard and macOS's input methods. In the built
app, with a scratch home:
1. **IME.** Type Japanese or Chinese with the system input method:
   - the candidate window sits at the caret;
   - Enter while composing commits the composition and does **not** send;
   - a second Enter sends.
2. **Selection across messages.** Drag from inside one message into the next:
   - both highlight, and ⌘C copies both in order;
   - then scroll so the first message leaves the list and back again, and check the selection and copy once more
     (unverified in the parts check).
3. **Enter and Shift+Enter.**
   - Enter sends.
   - Shift+Enter makes a new line and the box grows up to 8 rows, then scrolls.
   - ⌘Enter sends.
   - Enter on an empty box does nothing.
4. **A long reply.** Ask for a long code block (a few thousand lines). The tail keeps up, the window stays responsive
   while it streams, and scrolling up during the stream stops following the tail until the jump button is used.
5. **The swap and a long transcript.**
   - When a long reply (well over 4 KiB) finishes, no empty row flashes where the live text was, and the list does
     not jump.
   - A chat of a few thousand messages opens without the window stalling.
6. **A remote runtime on pinned HTTPS.** A chat streams its reply, and after the connection drops and comes back
   (sleep the machine, or stop the network for a minute), the reply ends up drawn in full.
7. **The colours.** The muted bubble and composer card against the center, in the dark and the light theme.

## 12. The owner's answers (decision 287)

The owner answered while trying `next10` (requirements item 8). Where the owner gave no answer, the design's
recommendation stands: the coordinator told the owner it was going ahead with it unless the owner says otherwise.

1. **Program, runtime and isolation change at any time, on the same agent** (the owner's answer). The next message
   after a change starts a fresh session on the new program, runtime or isolation, handed the chat so far. This
   replaces "the program's name, a label and not a dropdown" and "an agent keeps its program for life". It has its
   own design first (`2026-12-11-switching-an-agent-mid-chat-design.md`).
2. **What "Create intent" makes** (the owner's answer; it replaces the old question 1). The owner's words: "i think
   i'd like the draft description(s) would shown in chat, and user whould confirm to send as a intent". The drafts,
   one or more from the session, appear in the chat, and the person confirms each before it becomes an intent
   (section 9). The typed text joins the seed as its last line [my call, kept from the old recommendation].
3. **Paste accepts images, files and links** (the owner's answer; it replaces the old question 4). Links are fetched
   and attached as the page's contents. The paperclip's picker stays, and attach keeps its own short design first.
4. **Where the model and thinking dropdowns write** (the recommendation stands): this agent, for every turn until
   changed, with "Default" returning it to the runtime's choice.
5. **Which models the dropdown lists** (the recommendation stands): each program's manifest carries its list. For
   Claude Code, `opus`, `sonnet`, `haiku` and the 1M-context forms, with labels such as "Claude Opus · 1M context".
6. **The mode dropdown's default** (the recommendation stands): the mode of the agent's last message of the person's
   own; with none, Ask for an agent made with New agent and Agent for an agent started from an intent.
7. **Order** (the owner's answer): the bottom row first (mode; model and thinking; then program, runtime and
   isolation), then Create intent, then attachments (section 13).

## 13. The plans, in order

The order is the owner's (decision 287). The plans are renumbered for it: model and thinking was plan 4, Create
intent was plan 3, and the old plan 5 (tool and plan items) is now the response cards' own plans. Notes written
before decision 287 (the owner's requirements item 8, earlier decisions) use the old numbers.

Plans 2 to 6 are built on one branch, `feat/chat-composer` from `main` `46dea59d`, one plan at a time, because they
all change `composer.rs` and `chat/mod.rs`. The response cards keep building on `feat/chat-cards` beside them.

1. **The first native chat** (`docs/superpowers/plans/2026-12-10-first-native-chat.md`): a real agent's transcript, a
   streamed reply and the composer that sends with Enter, in the owner's look, in the center tab. No daemon change.
   Built and merged (decision 284).
2. **Modes** (section 8): the pre-flight recording first. The mode a turn carries is settled with cards Tasks 15
   and 16 (decision 287).
3. **Model and thinking** (section 9).
4. **Program, runtime and isolation** (section 5), in two plans, from the approved switching design
   (`2026-12-11-switching-an-agent-mid-chat-design.md`, its section 13; decision 289):
   - **4a, program and isolation:** after plan 3, and after cards plan 1 is in `main`. The handover is inline only.
   - **4b, runtime:** after B3 plans 3 and 4 (every active runtime connected at once, and the Workspace's lists).
     Plans 5 and 6 do not wait for it: they follow 4a, and 4b comes when B3's plans are built [my call].
   - **The handover as a file** comes after plan 6, once attach gives it a placement in every isolation.
5. **Create intent** (section 9): the drafts in the chat, each confirmed.
6. **Attach** (section 9): its own short design first; the picker and paste.
7. **Document tabs**:
   - tab kinds;
   - the artifact record (section 7);
   - the document view on the center-tab host;
   - the web engine decision 268 chose, with its `unsafe` exemption, decided again for that plan.
