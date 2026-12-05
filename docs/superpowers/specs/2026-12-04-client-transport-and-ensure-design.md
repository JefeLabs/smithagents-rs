# Area 6: Client Transport, Relay & Local Daemon Discovery (Design)

Status: implemented (2026-12-05, remed/area-6).
Audit area: **Area 6 (P1 — High)**.
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 7).

---

## 1. Problem Statement & Goals

`crates/client` (9.1k prod LOC) and `crates/app/src/link.rs` connect the desktop app to both local and remote daemons over loopback HTTP, WebSockets, TLS 1.3 pinning, and an SSH-forwarded local relay. Six concrete reliability, security, and API-hygiene bugs sit in this transport layer:

1. **Half-close response truncation in `Relay::pipe()` (`crates/client/src/remote/relay.rs:310-326`):** `tokio::select! { () = down => {}, () = up => {} }` immediately aborts `down` when a local peer half-closes its write side (`FIN`), truncating in-flight HTTP responses or WebSocket Close frames.
2. **Unauthenticated loopback `Relay` & tunnel lifecycle leaks (`relay.rs:174-273`, `connect.rs:305-325`):**
   - Plain `127.0.0.1:0` accepts any local process, enabling local slot exhaustion (`tls_carried: 16`, `waiting: 64`, `held: 128`) and unauthenticated dialing over `Upstream::Plain`.
   - `set_upstream(None)` / `Connector::pause()` / `disconnect()` never abort active tunnels in `connections: JoinSet`.
   - `admit()` does not detect local peer disconnect while queued up to 10 s, then wastes a remote TLS handshake for a dead socket.
   - `accept_failed()` sleeps 1 s inline inside `accept()`, starving `connections.join_next()` reaping during `EMFILE` FD exhaustion.
   - `Connector::drop` aborts tasks without draining before killing `Forward` / deleting `SocketDir`.
3. **Self-DoS TOCTOU race & cleartext bearer token leak in `ensure.rs` (`ensure.rs:169-278, 358-407`):**
   - `remove_stale_lockfile()` unlinks `daemon.json` outside `daemon.lock`; a concurrent client can delete a freshly started live daemon's lockfile, permanently wedging startup in `StartTimeout`.
   - `pid_alive()` treats `Errno::PERM` (another user's process!) as alive and immediately sends `Authorization: Bearer <token>` in plaintext over TCP to the stale port before checking `health.pid`.
   - `wait_until_ready` constructs a brand-new `reqwest::Client` every 50 ms (~100 pools per 5 s), runs blocking `std::fs` inline in async fns, and never rotates local `daemon.log`.
4. **Bracketed IPv6 failure & TLS handshake churn (`config.rs:127-129`, `pin.rs:81-255`, `connect.rs:563-576`):** `parse_address` accepts `[2001:db8::1]`, which fails `TcpStream::connect((host, port))` every time and silently falls back to SSH forwarding; `connect_pinned` rebuilds `aws_lc_rs::default_provider()` + `rustls::ClientConfig` on every connection; `Connector::open_path` discards its verified TLS probe stream and immediately runs a second full TLS 1.3 handshake for `/v1/health`.
5. **Client HTTP/WS limits, leaky `ClientError` & `reqwest`/`tungstenite` hack (`client/src/api.rs`):** Almost no HTTP endpoints have request timeouts; `messages()` paginates without bound; `open_events()` uses 64 MiB default WS max size (2× `MAX_ANSWER_BYTES`) with Nagle enabled; `events()` collapses all failures into `None`; `Client::fetch` wraps `Vec<u8>` in a fake `tungstenite::http::Response` → `reqwest::Response` just to fabricate a `reqwest::Error`; `ClientError` leaks `reqwest`/`tungstenite` (forcing `crates/app` dev-deps) and abuses `status: 200` `ClientError::Api` for oversized answers; 10+ DTOs are duplicated as untyped `json!()` across client and server.
6. **WS head-of-line blocking in `DaemonLink::forward` (`crates/app/src/link.rs:1654-1751`):** Serial 3 s HTTP rereads (up to 9 s per tick) run inline inside the WebSocket loop, stalling `Ping`/`Pong` responses and risking slow-consumer eviction.

### Goals
- Fix `Relay::pipe` half-close truncation, isolate/gate local Relay access, revoke active tunnels on disconnect/pause, fix `admit`/`accept_failed`/shutdown drain, and eliminate IPv6 + double-TLS handshake bugs.
- Eliminate `ensure.rs`'s lockfile TOCTOU self-DoS, prevent cleartext token transmission on PID reuse/`EPERM`, reuse one HTTP client, offload `std::fs`, and rotate local `daemon.log`.
- Harden `Client` (`api.rs`) with tiered HTTP timeouts, bounded pagination, aligned WS config, typed `EventStreamError`, transport-agnostic `ClientError`, shared DTOs in `crates/core`, and non-blocking coalesced rereads in `DaemonLink`.

---

## 2. `Relay` Redesign (`crates/client/src/remote/relay.rs`, `connect.rs`)

### 2.1 Asymmetric Half-Close Forwarding (`Relay::pipe`)
Preserve the verified test invariant (`crates/client/tests/relay.rs:514`: upstream EOF must reclaim immediately even if the local peer never reads) while stopping local half-close truncation:
- Race `down` (upstream → local) and `up` (local → upstream) in `tokio::select!`:
  - **Upstream ends first (`down` completes):** flush & `to_local.shutdown().await`, return immediately.
  - **Local half-closes first (`up` completes):** `timeout(CLOSE_LIMIT, to_upstream.shutdown()).await`, then **continue awaiting `down`** (bounded by a response drain deadline, e.g. `30s` `[my call]`, and route cancellation token) so the full upstream HTTP response or WS Close frame reaches the local peer.

### 2.2 Local Peer Isolation & Auth Gate
Respecting the WebView constraint (browser tabs issue `fetch()` + tokenless CORS `OPTIONS` to `127.0.0.1:<port>` until Area 9 moves CEF to host-mediated IPC):
- **Native Rust `Client` → `Relay` (`[my call]`):** On Unix, expose a `0600` Unix domain socket inside a `0700` private dir verifying `stream.peer_cred()?.uid() == this_user()` before admission (zero TCP exposure to other local users).
- **Loopback TCP endpoint (for WebView / cross-platform):** Front admissions with a lightweight HTTP-head peek/gate that verifies `Authorization: Bearer <expected_token>` (or answers CORS `OPTIONS` locally) **before** acquiring a `turn` semaphore permit or dialing `connect_pinned`/`connect_plain`, stopping unauthenticated local processes from exhausting upstream slots or reaching `Upstream::Plain`.

### 2.3 Tunnel Revocation, Disconnect-Aware Admission, Non-Starving Backoff & Graceful Drain
- **Route cancellation:** Attach a `tokio::sync::watch::Sender<bool>` (or `CancellationToken`) to each `Route`. Calling `Relay::set_upstream(None)` (and `Connector::pause()` / `Connector::disconnect()` / route swap) cancels the superseded route's token, immediately aborting in-flight `carry()`/`pipe()` tunnels and releasing permits. *(Update `crates/client/tests/relay.rs:455, 623` to assert revocation semantics.)*
- **Local disconnect detection in `admit()`:** While awaiting `turns.acquire_owned()`, monitor `local.ready(Interest::READABLE | Interest::ERROR)` — if `is_error()`, or `is_read_closed()` with `local.peek(&mut [0u8; 1]) == Ok(0)`, abort admission immediately and free `place`/`held`. If request bytes are already buffered (`peek == Ok(1)`), switch to awaiting `local.ready(Interest::ERROR)` to detect TCP RST without spinning.
- **Non-starving `accept_failed` backoff:** Store `backoff: Option<Pin<Box<tokio::time::Sleep>>>` in `accept()`'s `tokio::select!` loop, gating only the `listener.accept()` arm with `if backoff.is_none()` so `connections.join_next()` continuously reaps closed FDs during `EMFILE`/`ENFILE`.
- **Bounded async shutdown:** Add `Relay::shutdown(self, drain: Duration)` and `Connector::shutdown(self, drain: Duration)` that stop accepting, cancel active routes, drain `tasks` up to `CLOSE_LIMIT (1s)`, abort stragglers, and only then drop `Forward`. Keep `Drop` as a non-blocking cancel fallback.

---

## 3. `ensure.rs` Lockfile Safety, Token Protection & Hygiene

### 3.1 Eliminating `remove_stale_lockfile()` Self-DoS TOCTOU
- Make `run/daemon.json` **daemon-owned**: delete `remove_stale_lockfile()` (`ensure.rs:250-262`).
- Before reading or trusting `daemon.json`, probe `<home>/run/daemon.lock` (open without `O_CREAT`; non-blocking `fs2::try_lock_exclusive` on a blocking thread):
  - If `daemon.lock` does not exist or the lock succeeds (immediately dropped): **no daemon is running for this home**—skip probing `daemon.json` entirely and spawn `smithagentsd`, which atomically overwrites `daemon.json` while holding `daemon.lock`.
  - Only if `daemon.lock` reports lock contention (`WouldBlock`) is a live daemon holding this home, so `ensure` proceeds to verify and connect to `daemon.json`.
  - *(Note: eliminates the TOCTOU window completely; update `crates/client/tests/ensure.rs:280-342, 678-850` to align with daemon-lock ownership.)*

### 3.2 Preventing Cleartext Bearer Token Leak on `EPERM` / PID Reuse
Defense in depth before ever sending `Authorization: Bearer <token>` over loopback TCP:
1. **`pid_alive` fix (`ensure.rs:277`):** Require `Ok(())` from `test_kill_process(pid)` — treat `Err(Errno::PERM)` as **not our daemon** (`false`), never transmitting our bearer token to another user's process!
2. **`daemon.lock` contention gate** (above): guarantees a daemon holding our `0600` lockfile is live.
3. **Process identity check (Linux):** Read `/proc/<pid>/stat` (reject zombie `'Z'`) and `/proc/<pid>/comm` (`smithagentsd`).
4. **Server-proves-token challenge (`GET /v1/identify?nonce=<32-hex>` `[my call]`):** Add a lightweight unauthenticated endpoint on `smithagentsd` returning `{ pid, hmac: HMAC-SHA256(token, nonce) }` (zero sensitive fields). `ensure` verifies `hmac` matches our lockfile `token` before sending `Authorization: Bearer <token>` on `/v1/health`, mathematically closing local PID/port-reuse token theft on both macOS and Linux.

### 3.3 Polling Churn, Async FS & Local Log Rotation
- Construct **one** `reqwest::Client` in `ensure_daemon_with` and pass it into `wait_until_ready` / `connect` (`Client::with_http`) instead of rebuilding up to ~100 pools per 5 s.
- Offload `read_lockfile`, `daemon.lock` probing, and `open_log` to `tokio::task::spawn_blocking`.
- Rotate `<home>/run/daemon.log` → `daemon.log.1` inside `open_log` when `len() > 10 * 1024 * 1024` (matching remote `START_SCRIPT`'s 10 MiB threshold).

---

## 4. `pin.rs` IPv6 Fix, Cached `ClientConfig` & Single-Handshake `open_path`

- **IPv6 bracket stripping (`pin.rs:94`, `config.rs:127-129`):** Strip `[` / `]` via `host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host)` before `TcpStream::connect((bare_host, port))`. Tighten `config::parse_address` to reject unmatched brackets or brackets around non-IPv6 literals.
- **Cached `CryptoProvider` & `Arc<rustls::ClientConfig>`:**
  - Cache `aws_lc_rs::default_provider()` in a `OnceLock<Arc<CryptoProvider>>`.
  - Replace `PinnedCertificate.refused: AtomicBool` with a typed marker error `#[derive(Debug)] struct PinRefused;` returned inside `rustls::Error::InvalidCertificate(CertificateError::Other(OtherError(Arc::new(PinRefused))))` and downcast from the handshake `io::Error` to classify `PinError::Mismatch`.
  - Build `Arc<rustls::ClientConfig>` **once** per `Upstream::Tls` `Route` instead of on every TCP connection.
- **Single TLS handshake in `Connector::open_path` (`connect.rs:563-576`):** Hand the verified `TlsStream<TcpStream>` from `open_path`'s probe into a one-shot warm slot on `Route` (`Mutex<Option<(TlsStream<TcpStream>, Instant)>>`, TTL `5s`), consumed by step 6's `/v1/health` call instead of dropping the probe and performing a second full TLS 1.3 handshake.

---

## 5. `Client` API Hardening, Shared DTOs & Non-Blocking `DaemonLink`

### 5.1 Timeouts, Pagination & WebSocket Alignment (`crates/client/src/api.rs`)
- **Tiered HTTP timeouts:**
  - `READ_TIMEOUT = 30s` (`icon` remains `10s`) on all `GET` endpoints.
  - `MUTATION_TIMEOUT = 120s` on standard `POST`/`PUT`/`PATCH`/`DELETE` mutations.
  - `LONG_OP_IDLE_TIMEOUT = 60s` chunk-idle / `30m` total on `submit_feedback`, `retry_feedback`, `open_pull_request`, `create_implementation_intent`, `install_plugin_command`.
- **Bounded `messages()` pagination (`api.rs:356-377`):** Enforce `MAX_MESSAGE_PAGES = 100` (100k messages) and cumulative `MAX_ANSWER_BYTES` cap, returning `ClientError::ResponseTooLarge` on overflow; expose `messages_page(id, after, limit)`.
- **Aligned WebSocket config (`api.rs:1238`, `server/src/api.rs:2160`):** Use `connect_async_with_config(..., Some(ws_config), true)` with `disable_nagle = true` and `max_message_size = Some(MAX_ANSWER_BYTES)` (32 MiB); set server-side `ws.max_message_size(64 * 1024)` for `/v1/events`.
- **Typed `EventStream` (`api.rs:1196-1512`):** Return `pub struct EventStream` yielding `Result<Event, EventStreamError>` (`Lagged`, `Closed { code, reason }`, `Silent(Duration)`, `Decode(String)`, `UnexpectedBinary`, `Transport(String)`) instead of collapsing every error into `None`.

### 5.2 Transport-Agnostic `ClientError`, Removing `reqwest` Hack & Shared Core DTOs
- Replace `Client::fetch`'s `reqwest::Response::from(tungstenite::http::Response::new(body)).json().await` (`api.rs:1267-1276`) with direct `serde_json::from_slice::<T>(&body)`.
- Replace `ClientError`'s `Http(reqwest::Error)` / `Ws(tungstenite::Error)` and `status: 200` `Api` abuse with transport-agnostic variants: `Timeout`, `Connect(String)`, `Transport(String)` (with `is_connection_lost()`), `Decode { path, message }`, `ResponseTooLarge { limit_bytes }`, `Api { status, code, message }` (real non-2xx only), `WebSocket(String)`, `EventsHandshakeTooLarge`, `File { path, source }`, `InvalidPathSegment`. Removes `reqwest` and `tokio-tungstenite` from `crates/app/Cargo.toml` `[dev-dependencies]`.
- Consolidate duplicated wire DTOs into `crates/core`: `Health`, `ErrorBody`, `AddRepoRequest`, `SetSourceControlRequest`, `CreateAgentRequest` (unifying the 3 ad-hoc `create_agent*` methods so `base` + `program` compose!), `SendMessageRequest`, `EditItemRequest`, `SetIntentProgramRequest`, `IdeaActionRequest`, and typed query structs (`PluginItemsParams`, `ListAgentsQuery`, `ListIntentsQuery`).
- Replace `api.rs:600` `.expect("a feedback request serializes")` with `?` error propagation, use `Url::query_pairs_mut()` in `list_intents`, and split `client/src/api.rs` into `api/{mod,agents,intents,plugins,actions,secrets,feedback,programs,events}.rs`.

### 5.3 Non-Blocking WS Loop in `DaemonLink::forward` (`crates/app/src/link.rs:1654-1751`)
- Keep `forward()` dedicated to draining `events.next()` and forwarding `Action::Event(event)` without awaiting HTTP calls inline.
- Spawn three session-scoped single-flight coalescing tasks (each using `Arc<Notify>` + `AtomicBool` dirty flag, cancelled when `forward` ends): (1) limits ticker, (2) plugins/tools reread (woken on `PluginUpdated`), and (3) secrets reread (woken on `SecretsUpdated`). Eliminates up to 9 s head-of-line stalls on the WS drain loop.

---

## 6. Testing & Verification Plan

1. **`Relay` tests (`crates/client/tests/relay.rs`):**
   - Local peer writes HTTP request and immediately calls `local.shutdown()` (half-close): assert full multi-KB upstream response arrives intact.
   - Upstream closes while local peer never reads: assert turn reclaims immediately.
   - `set_upstream(None)` / `pause()` / `disconnect()` aborts active tunnels promptly and frees all permits.
   - Queued local peer drops before turn granted: assert zero upstream dial and instant permit release.
   - Simulated `EMFILE` accept error does not block reaping of completed connections.
2. **`ensure.rs` tests (`crates/client/tests/ensure.rs`):**
   - Concurrent `ensure_daemon_with` race with stale `daemon.json`: assert zero `StartTimeout` wedges.
   - `pid_alive` on `EPERM` returns `false`; impostor process on stale port receives zero `Authorization: Bearer` headers (verified via mock TCP server inspecting incoming bytes before `/v1/identify` fails).
   - Local `daemon.log` > 10 MiB rotates to `daemon.log.1` on spawn.
3. **IPv6 & `pin.rs` tests:** `connect_pinned("[::1]", port, &fp)` succeeds; `Connector::open_path` establishes `/v1/health` in exactly **1** TLS handshake (counting mock server handshakes).
4. **Client & `link.rs` tests:** Per-endpoint timeout triggers `ClientError::Timeout`; oversized 200 OK returns `ClientError::ResponseTooLarge`; `EventStream` surfaces `Lagged`/`Silent`/`Decode` explicitly; `link.rs` drains incoming WS events immediately while a slow limits/plugins HTTP reread is in flight.

---

## 7. Owner Decisions to Check (`[my call]`)

1. **Challenge endpoint `GET /v1/identify?nonce=...` (3.2):** Adding a zero-secret HMAC challenge probe so `ensure` verifies daemon identity before transmitting `Authorization: Bearer` on loopback TCP (vs relying solely on `daemon.lock` + OS PID checks).
2. **Native `Client` → `Relay` over Unix domain socket (2.2):** Using a `0600` UDS with `peer_cred` for Rust `Client` and keeping an auth-gated loopback TCP listener solely for WebViews (until Area 9 CEF IPC retires WebView TCP).
3. **`Relay::pipe` post-half-close drain limit (2.1):** Bounding upstream drain after local write half-close to `30s` (aligned with `READ_TIMEOUT`).
