# Enhancement: HTTP/2 Multiplexing & Remote Response Compression (Design)

Status: Phases 1–2 implemented (2026-12-05, remed/area-2 + remed/e1-ph2); Phase 3 (remote TLS h2) deferred pending WAN profiling.
Kind: **Enhancement Spec** (extends **Area 2 — Plugin Sandbox & Protocol** and **Area 6 — Client Transport, Relay & Local Daemon Discovery**).
Builds on: `2026-12-04-plugin-ffi-and-runtimes-design.md` (Area 1), `2026-12-04-plugin-sandbox-and-protocol-design.md` (Area 2), `2026-12-04-client-transport-and-ensure-design.md` (Area 6), and `2026-12-04-webview-and-web-contract-design.md` (Area 9).
Legend: **`[decided]`** = confirmed by owner. **`[my call]`** = proposed by designer; owner should check (collected in Section 7).

---

## 1. Problem Statement, Per-Leg Ruling & Goals

`smithagents-rs` speaks HTTP/1.1 across all three of its HTTP hops. Upgrading blindly to HTTP/2 everywhere would add complexity without proportional gain—so this spec evaluates each hop separately and sequences changes by ROI:

| HTTP Leg | Current Transport | Verdict | Rationale |
|---|---|---|---|
| **1. Plugin Host → Upstream APIs** (`crates/plugin-host/src/http.rs`) | HTTPS over HTTP/1.1 (`reqwest` built without `http2`) | **Adopt HTTP/2 (Phase 1)** | Area 1 (`max_concurrent_per_plugin = 2`) + Area 2 (`http_batch` fan-out) send many concurrent requests to the same upstream host (`api.github.com`, Datadog, AWS, Atlassian). HTTP/2 multiplexes them over 1 TLS 1.3 connection with HPACK header compression and automatic ALPN fallback to `http/1.1`. |
| **2. Client ↔ Remote Daemon** (`crates/client` ↔ `crates/server/src/tls.rs`) | TLS 1.3 ALPN `http/1.1` only (`NoServerSessionStorage`), piped via raw TCP `Relay` | **Adopt response compression first (Phase 2), then optional TLS+`h2` REST (Phase 3)** | Over WAN (50–150 ms RTT), JSON compression (`gzip`/`zstd`) cuts payload bytes 5–10× with minimal complexity. Adding `h2` over TLS 1.3 for REST then eliminates repeated full TLS 1.3 handshakes across parallel UI calls while keeping `/v1/events` WebSockets on `http/1.1`. |
| **3. Client ↔ Local Daemon** (`127.0.0.1` / UDS) | Plaintext HTTP/1.1 + WebSocket `/v1/events` | **Keep HTTP/1.1 (Non-Goal)** | Loopback / UDS RTT is `< 0.1 ms` with keep-alive pooling (`POOL_IDLE = 5s`). Plaintext `h2c` has zero browser/WebView support, does not work with `tokio-tungstenite` WebSockets, and adds framing overhead for no perceptible local gain. |

### Goals
- Enable HTTP/2 with ALPN auto-negotiation on `crates/plugin-host`'s outbound `reqwest` client while preserving every HTTP policy and response-masking invariant.
- Add opt-in, size-thresholded `gzip`/`zstd` response compression on `smithagentsd` with decompression-bomb protection in `crates/client` and strict Cargo feature-unification isolation from `crates/plugin-host`.
- Specify a clean, DoS-hardened HTTP/2 over TLS 1.3 upgrade path for remote daemon REST calls (`tls.rs` + pinned `Client`) that preserves `tls.rs`'s pre-auth single-strike termination, `NoServerSessionStorage` pinning invariant, and HTTP/1.1 `/v1/events` WebSocket compatibility.

### Non-Goals
- Plaintext HTTP/2 (`h2c`) on local loopback or Unix domain sockets.
- Replacing `/v1/events` WebSockets with RFC 8441 WebSocket-over-HTTP/2 or gRPC streaming.
- Enabling upstream gRPC (HTTP/2 trailers / `TE: trailers`) for WASM plugins (Phase 1 enables the underlying `http2` transport prerequisite, but plugin HTTP policy stays unchanged here).

---

## 2. Phase 1: Outbound HTTP/2 in `crates/plugin-host`

### 2.1 Cargo Feature & Client Tuning
1. **`crates/plugin-host/Cargo.toml`:**
   Update `reqwest` from `features = ["rustls"]` (`L20`) to:
   ```toml
   reqwest = { workspace = true, features = ["rustls", "http2"] }
   ```
   *(Verified in `reqwest 0.13.5`: `http2` enables `dep:h2`, `hyper/http2`, `hyper-util/http2`, and `hyper-rustls/http2`. It does **not** enable `gzip`/`zstd` decompression.)*
2. **`crates/plugin-host/src/http.rs::client()` (`L51-58`):**
   Keep `.redirect(Policy::none())`, `.no_proxy()`, `.dns_resolver(PublicOnly)`, and `.user_agent(USER_AGENT)`, and add explicit HTTP/2 pool/keepalive tuning so long-lived `HostServices` clients recover cleanly from NAT/LB idle drops without leaking idle pings:
   ```rust
   pub(crate) fn client() -> Result<reqwest::Client, reqwest::Error> {
       reqwest::Client::builder()
           .redirect(reqwest::redirect::Policy::none())
           .no_proxy()
           .dns_resolver(PublicOnly)
           .user_agent(USER_AGENT)
           .http2_adaptive_window(true)
           .http2_keep_alive_interval(Some(Duration::from_secs(30)))
           .http2_keep_alive_timeout(Duration::from_secs(10))
           .http2_keep_alive_while_idle(false)
           .pool_idle_timeout(Some(Duration::from_secs(60)))
           .build()
   }
   ```

### 2.2 Security & Policy Invariants
- **ALPN auto-fallback:** TLS connections to public HTTPS:443 hosts offer ALPN `["h2", "http/1.1"]`. Servers that support HTTP/2 multiplex concurrent calls (from Area 1 per-resource concurrency and Area 2 `http_batch`) over a single TLS 1.3 connection; HTTP/1.1-only servers and test `allow_insecure_loopback` HTTP mocks transparently continue speaking HTTP/1.1.
- **Unchanged HTTP policy:** `PublicOnly` DNS resolution, HTTPS-only port 443, `routing_or_framing` header bans (`te`, `trailer`, `connection`, `upgrade`, etc. at `http.rs:149-163`), `max_request_bytes` (1 MiB), `max_response_bytes` (5 MiB), `max_requests_per_call` (50), and `Accept-Encoding: identity` response secret masking (actions today; uniformly across `Sync` and actions post-Area 2) are untouched. HTTP/2 HPACK compresses headers on the wire only—it never applies body `Content-Encoding`, so response secret masking operates identically.

---

## 3. Phase 2: Bounded Response Compression (`gzip` / `zstd`) on Daemon ↔ Client

### 3.1 Server Middleware (`crates/server`)
- **`crates/server/Cargo.toml`:** Add `features = ["compression-gzip", "compression-zstd"]` (or `compression-gzip` only `[my call]`) to `tower-http` (`0.7.1`, already in `Cargo.lock`).
- **`crates/server/src/api.rs`:** Layer `tower_http::compression::CompressionLayer` with an explicit predicate:
  - **Compress when:** client sends matching `Accept-Encoding`, response size is unknown or `>= 1024` bytes (`SizeAbove::new(1024)`), and `Content-Type` is compressible (`application/json`, `text/*`, `image/svg+xml`).
  - **Never compress:** WebSocket upgrades (`/v1/events`), streaming/SSE responses (`text/event-stream`), or already-compressed binary payloads (`image/png`, `image/jpeg`, `image/webp`, `image/gif`).
- **BREACH consideration:** All daemon routes authenticate via `Authorization: Bearer <token>` (never ambient cookies), secrets are never returned in API responses, and WebViews are restricted to trusted local origins (Area 9). Keeping compression opt-in via `Accept-Encoding` and excluding WebSockets/binaries keeps the surface minimal.

### 3.2 Client Decompression & Decompression-Bomb Protection (`crates/client`)
- **`crates/client/Cargo.toml`:** Enable `gzip` (and `zstd` if selected on the server) on `crates/client`'s `reqwest` dependency:
  ```toml
  reqwest = { workspace = true, features = ["gzip", "zstd"] }
  ```
- **Decompression-bomb invariant (`crates/client/src/api.rs:66-72, 1303-1350`):**
  A remote daemon is untrusted to bound answer sizes (`MAX_ANSWER_BYTES = 32 MiB`).
  - `reqwest`'s `gzip`/`zstd` features wrap the body in `tower-http`'s streaming `DecompressionBody`, so `answer_body()`'s chunk loop automatically counts **decompressed bytes** and aborts once cumulative decompressed size exceeds `MAX_ANSWER_BYTES` (holding at most `MAX_ANSWER_BYTES + 1 chunk` in RAM).
  - Verify `answer_body()` checks both compressed `Content-Length` (fast-fail if `> MAX_ANSWER_BYTES`) **and** cumulative decompressed chunk bytes, returning `ClientError::ResponseTooLarge` (post-Area 6).

### 3.3 Mandatory Cargo Feature-Unification Guardrail (`crates/plugin-host`)
> **Critical subtlety:** Because `crates/client` and `crates/plugin-host` share workspace `reqwest`, enabling `reqwest/gzip` or `reqwest/zstd` in `crates/client/Cargo.toml` causes Cargo feature unification to compile automatic `Accept-Encoding` injection and response decompression into `crates/plugin-host` as well.
>
> `crates/plugin-host` relies on explicit `Accept-Encoding` control and must **never** auto-inject `gzip`/`zstd` or transparently decompress upstream responses (under Area 2, `CallPurpose::Sync` and actions uniformly enforce `Accept-Encoding: identity` + `unencoded()` + secret masking; transparent `reqwest` decompression would defeat `unencoded()` and hide compressed bodies before masking checks run).

Therefore, when Phase 2 lands:
- Call `.no_gzip().no_zstd()` (or `.gzip(false).zstd(false)` as exposed by `reqwest 0.13.5`) unconditionally in `crates/plugin-host/src/http.rs::client()` and `crates/plugin-host/src/mise.rs`'s `reqwest::Client::builder()`.
- Add a workspace-level test (or verify `send_masks.rs` under `--workspace`) asserting `plugin-host` never injects `gzip`/`zstd` in `Accept-Encoding` and never transparently decompresses `Content-Encoding: gzip` responses even when `reqwest/gzip` and `reqwest/zstd` are unified in the workspace build (asserting `Accept-Encoding: identity` + `unencoded()` post-Area 2).

---

## 4. Phase 3: HTTP/2 over TLS 1.3 for Remote Daemon REST

### 4.1 Server-Side ALPN Dispatch & HTTP/2 Hardening (`crates/server/src/tls.rs`)
1. **Dependencies (`Cargo.toml` / `crates/server/Cargo.toml`):**
   Enable `http2` on `hyper` (`1.13.0`) and `hyper-util` (`0.1.21`).
2. **ALPN advertisement (`tls.rs:109`):**
   ```rust
   config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
   ```
   Keep `TLS13` only, `NoServerSessionStorage`, and `send_tls13_tickets = 0` untouched (`tls.rs:106-111`) so every new TLS connection still performs a full pinned-certificate handshake.
3. **Protocol dispatch after handshake (`tls.rs:148-177`):**
   Read `connection.get_ref().1.alpn_protocol()` on the accepted `TlsConnection`:
   - **`Some(b"h2")`:** Serve with `hyper::server::conn::http2::Builder::new(TokioExecutor::new())`:
     - `max_concurrent_streams(32)` `[my call]`
     - `initial_stream_window_size(1 * 1024 * 1024)` (1 MiB)
     - `initial_connection_window_size(2 * 1024 * 1024)` (2 MiB)
     - `max_header_list_size(64 * 1024)` (64 KiB)
     - `max_pending_accept_reset_streams(Some(20))` *(CVE-2023-44487 HTTP/2 Rapid Reset mitigation)*
     - `keep_alive_interval(Duration::from_secs(30))`
     - `keep_alive_timeout(Duration::from_secs(10))`
     - Reject `/v1/events` WebSocket upgrade requests over `h2` cleanly (`426 Upgrade Required` with `Upgrade: websocket` or documented HTTP/1.1-only route) so clients never hang waiting on an unsupported RFC 8441 Extended `CONNECT`.
   - **`Some(b"http/1.1")` or `None`:** Serve with the existing `http1::Builder` + `.with_upgrades()` unchanged—preserving `/v1/events` WebSockets, older clients, and rejection of HTTP/2 prior-knowledge prefaces sent on `http/1.1`-ALPN connections (`tls.rs:827`).
4. **Preserving `tls.rs`'s Pre-Auth Single-Strike & Head-Deadline Posture on `h2`:**
   In HTTP/1.1, `header_read_timeout(head_limit)` stops slowloris and `close_unless` (`tls.rs:188-196`) injects `Connection: close` whenever `!carries_token`. In HTTP/2, `Connection: close` is a protocol error (RFC 9113 §8.2.2) and one connection can multiplex streams. Replace both on `h2` connections with a per-connection gate:
   - Create `auth_state: Arc<H2AuthGate>` holding `authenticated: AtomicBool` and a `reject: Notify` (plus a `tokio::time::sleep(head_limit)` timer armed until `authenticated` becomes `true`).
   - Middleware on `h2` connections:
     - **Does NOT insert `Connection: close`.**
     - If `carries_token(&request, &token)` → sets `authenticated.store(true, Release)`.
     - If `!carries_token(&request, &token)` → returns the `401` (or `404`/CORS) response **and notifies `reject`** so the connection task immediately calls `served.as_mut().graceful_shutdown()` (sending `GOAWAY` and closing the connection after that single response—matching HTTP/1.1's "a stranger gets one per handshake" invariant!).
   - If the `head_limit` timer fires while `!authenticated.load(Acquire)` (e.g., peer sends TLS + HTTP/2 preface/SETTINGS and stalls without sending an authenticated HEADERS frame), abort/close the `h2` connection immediately.

### 4.2 Client Architecture: Direct Pinned `h2` vs. HTTP-Terminating `Relay` (`[my call]`)
Because local `Client` currently sends plaintext HTTP/1.1 to `Relay` (a raw TCP byte pipe to the remote TLS 1.3 port), two client architectures can consume `tls.rs`'s `h2` listener:

- **Option A (Recommended `[my call]`): Direct Pinned `h2` for Native `Client` REST; Keep `Relay` as a Simple Byte Pipe**
  - Add `pub enum Alpn { Http1Only, Http2Preferred }` to `crates/client/src/remote/pin.rs` (built on Area 6's cached `Arc<rustls::ClientConfig>` per `Route`).
  - For `Upstream::Tls`, native Rust `Client` runs REST calls over a dedicated `h2` pool backed by `connect_pinned(..., Alpn::Http2Preferred)` (multiplexing all concurrent REST requests over **1 persistent TLS 1.3 connection**—eliminating `tls_carried: 16` fan-out and repeated full TLS handshakes!).
  - `/v1/events` WebSocket opens via `connect_pinned(..., Alpn::Http1Only)` so `tokio-tungstenite` works untouched.
  - `Relay` (hardened with Area 6's `0600` UDS / auth-gated TCP) stays a thin byte pipe for `Upstream::Plain` (SSH port-forward) and legacy WebView traffic (which Area 9's CEF host-mediated IPC retires anyway), reusing Area 6's single cached `Arc<rustls::ClientConfig>` in `pin.rs` with zero duplicated TLS config construction.
  - **Trade-off:** Zero HTTP proxy complexity in `relay.rs`; native GPUI app (the primary high-concurrency caller) gets full WAN `h2` multiplexing immediately.

- **Option B: Upgrade `Relay` to an HTTP/1.1 → HTTP/2 Reverse Proxy**
  - `Relay` terminates local HTTP/1.1 from both `Client` and WebViews, forwards REST requests over a persistent remote `h2` client pool, and switches to raw TCP tunneling only on `Upgrade: websocket`.
  - **Trade-off:** Also multiplexes WebView fetches over WAN today, at the cost of full HTTP proxy semantics in `relay.rs` (hop-by-hop header stripping, streaming upload/download forwarding, per-route error mapping).

---

## 5. Phased Rollout & Blast Radius

| Phase | Scope | Risk | Primary Files |
|---|---|---|---|
| **Phase 1: Plugin-Host Outbound HTTP/2** | Add `reqwest/http2` in `plugin-host`; add HTTP/2 keepalive/adaptive-window tuning in `http::client()`. | **Very Low** | `crates/plugin-host/Cargo.toml`, `crates/plugin-host/src/http.rs` |
| **Phase 2: Daemon ↔ Client Compression** | Add `CompressionLayer` (`gzip`/`zstd`, `>= 1024 B`, non-WS/non-binary) in `server`; enable decompression in `client` with bounded `answer_body`; guard `plugin-host` with `.no_gzip().no_zstd()`. | **Low** | `crates/server/Cargo.toml`, `crates/server/src/api.rs`, `crates/client/Cargo.toml`, `crates/plugin-host/src/{http,mise}.rs` |
| **Phase 3: Remote TLS HTTP/2 REST** | Advertise ALPN `["h2", "http/1.1"]` in `tls.rs` with `http2::Builder`, Rapid Reset limits, and `H2AuthGate`; route native `Client` remote REST over pinned `h2` while keeping `/v1/events` on `http/1.1`. | **Medium** | `Cargo.toml`, `crates/server/Cargo.toml`, `crates/server/src/tls.rs`, `crates/client/src/remote/{pin,connect}.rs`, `crates/client/src/api.rs` |

---

## 6. Testing & Verification Plan

1. **Phase 1 (`crates/plugin-host/tests/`):**
   - Spin up a local TLS + HTTP/2 test server (or verify against `hyper::server::conn::http2` under loopback) and assert concurrent requests from one `HostServices` share a single TCP connection and negotiate `Version::HTTP_2`.
   - Verify HTTP/1.1-only mock servers continue to pass every existing test in `http_policy.rs`, `send_masks.rs`, and `wasm.rs` with zero regressions.
2. **Phase 2 (`crates/server/tests/api.rs`, `crates/client/tests/`, `crates/plugin-host/tests/send_masks.rs`):**
   - Assert JSON responses `>= 1024 B` return `Content-Encoding: zstd` / `gzip` when requested via `Accept-Encoding`, while responses `< 1024 B`, `/v1/events` WebSocket upgrades, and PNG/WebP icon responses remain uncompressed.
   - **Decompression bomb test:** Mock remote server sends a tiny `< 100 KiB` gzip payload that expands to `40 MiB` (`> MAX_ANSWER_BYTES = 32 MiB`); assert `Client` aborts cleanly with `ResponseTooLarge` without buffering 40 MiB in RAM.
   - **Feature-unification regression:** Run `cargo test -p smithagents-plugin-host --test send_masks` in the full workspace build and assert `plugin-host` never sends `gzip`/`zstd` in `Accept-Encoding` (sending `identity` post-Area 2) and never transparently decompresses `Content-Encoding: gzip` responses.
3. **Phase 3 (`crates/server/src/tls.rs`, `crates/client/tests/`):**
   - **ALPN dispatch:** Client offering `["h2", "http/1.1"]` negotiates `h2` and serves 16 concurrent authenticated REST requests over **1 TLS handshake** (counting server handshakes). Client offering `["http/1.1"]` negotiates `http/1.1` and opens `/v1/events` WebSocket cleanly.
   - **Prior-knowledge rejection preserved:** Client negotiating `http/1.1` ALPN and sending raw HTTP/2 preface (`PRI * HTTP/2.0...`) is still rejected and closed (`tls.rs:827`).
   - **Pre-auth single-strike & stall protection on `h2`:**
     - Unauthenticated `h2` request returns `401` (with **no** `Connection: close` header) and receives `GOAWAY` / connection close immediately.
     - Peer completing TLS `h2` handshake + preface without sending an authenticated request within `head_limit` is closed and its listener slot reclaimed.
     - Burst of rapid `RST_STREAM` frames beyond `max_pending_accept_reset_streams` terminates the offending peer without impacting other connections.
   - **Graceful shutdown:** `tls::serve` sends `GOAWAY` on active `h2` connections, lets in-flight streams finish, and drains `open_tx` cleanly.

---

## 7. Owner Decisions to Check (`[my call]`)

1. **Compression codecs (Phase 2 — 3.1/3.2):** Support both `zstd` and `gzip` (best ratio and speed for Rust `Client`, `gzip` fallback for WebViews/curl), vs. `gzip` only (fewer crate dependencies in `Cargo.lock` since `flate2` is already present via `tar`/PNG stack while `zstd` adds a C/Rust dep).
2. **Remote `h2` client architecture (Phase 3 — 4.2):** **Option A** (direct pinned `h2` for native `Client` REST; keep `Relay` as a simple byte pipe for SSH + WebView until Area 9 CEF IPC) vs. **Option B** (turn `Relay` into an HTTP/1.1→HTTP/2 reverse proxy).
3. **`h2` stream cap (Phase 3 — 4.1):** Default `max_concurrent_streams = 32` per remote TLS connection (vs. tighter `16` to match `tls_carried` or higher `64`).
4. **Sequencing relative to Area 6:** Ship Phase 1 immediately alongside Area 1/Area 2, ship Phase 2 right after Area 6's `ClientError::ResponseTooLarge` cleanup, and defer Phase 3 until remote workspace profiling confirms WAN TLS handshake latency justifies the added `tls.rs` HTTP/2 code.
