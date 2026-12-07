mod common;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request as AxumRequest, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures::StreamExt;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use smithagents_client::Client;
use smithagents_core::agent::AddSourceControl;
use smithagents_core::daemon::DaemonInfo;
use smithagents_core::event::EventKind;
use smithagents_core::ids::AgentId;
use smithagents_plugin_host::{
    build_target, CallPurpose, HostServices, HttpPolicy, MiseInstaller, MiseRelease, StaticSecrets,
    MISE_VERSION,
};
use smithagents_plugin_protocol::{Auth, HttpError, HttpRequest, Manifest};
use smithagents_server::api::{https_router, router, AppState};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::harness::HarnessEvent;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{ManagerConfig, PluginManager};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tower::ServiceExt;

const TOKEN: &str = "compression-test-token";

async fn build_state(tmp: &TempDir, harness: FakeHarness) -> AppState {
    let store = Store::open_in_memory().await.unwrap();
    let bus = EventBus::new(1024);
    let deltas = DeltaHub::new();
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths.ensure_dirs().unwrap();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: Arc::new(harness.clone()),
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: None,
        programs: None,
        agent_env: None,
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness: Arc::new(harness),
        agents: service.clone(),
        paths: paths.clone(),
        kicker: None,
        tasks: tasks.clone(),
    });
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        vec![],
        ManagerConfig::default(),
    )
    .await
    .unwrap();
    let secrets = SecretsService::new(
        &paths,
        &[],
        smithagents_plugin_host::CommandFinder::new(Vec::new()),
        bus.clone(),
        None,
    );
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths,
        tasks.clone(),
    );
    AppState {
        service,
        intents,
        feedback,
        bus,
        deltas,
        store,
        plugins,
        secrets,
        limits: None,
        programs: None,
        sign_ins: None,
        monitors: None,
        tasks,
        token: Arc::from(TOKEN),
        instance_id: Arc::from("0123456789abcdef"),
        ws_clients: Arc::new(AtomicUsize::new(0)),
        started_at: Instant::now(),
    }
}

fn gunzip(bytes: &[u8]) -> Vec<u8> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    out
}

fn unzstd(bytes: &[u8]) -> Vec<u8> {
    zstd::stream::decode_all(bytes).unwrap()
}

fn gzip_compress(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn zstd_compress(bytes: &[u8]) -> Vec<u8> {
    zstd::stream::encode_all(bytes, 1).unwrap()
}

#[tokio::test]
async fn daemon_compresses_large_json_with_gzip_and_zstd_and_client_decompresses() {
    let tmp = TempDir::new().unwrap();
    let state = build_state(&tmp, FakeHarness::scripted(vec![])).await;

    // Seed enough repos so GET /v1/repos is > 2 KiB JSON.
    for i in 0..10 {
        let dir = tmp.path().join(format!("repo-{i:02}"));
        common::init_repo(&dir);
        state
            .service
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap();
    }

    for (name, app) in [
        ("loopback", router(state.clone())),
        ("https", https_router(state.clone())),
    ] {
        // Baseline uncompressed response.
        let plain_req = Request::builder()
            .method(Method::GET)
            .uri("/v1/repos")
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let plain_res = app.clone().oneshot(plain_req).await.unwrap();
        assert_eq!(plain_res.status(), StatusCode::OK, "{name}");
        assert!(plain_res.headers().get(header::CONTENT_ENCODING).is_none());
        let plain_bytes = plain_res.into_body().collect().await.unwrap().to_bytes();
        assert!(
            plain_bytes.len() >= 1024,
            "test payload must exceed 1024 B threshold, got {}",
            plain_bytes.len()
        );

        // gzip
        let gz_req = Request::builder()
            .method(Method::GET)
            .uri("/v1/repos")
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::ACCEPT_ENCODING, "gzip")
            .body(Body::empty())
            .unwrap();
        let gz_res = app.clone().oneshot(gz_req).await.unwrap();
        assert_eq!(
            gz_res
                .headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("gzip"),
            "{name} gzip"
        );
        let gz_bytes = gz_res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(gunzip(&gz_bytes), plain_bytes.as_ref(), "{name} gzip body");

        // zstd
        let zstd_req = Request::builder()
            .method(Method::GET)
            .uri("/v1/repos")
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::ACCEPT_ENCODING, "zstd")
            .body(Body::empty())
            .unwrap();
        let zstd_res = app.clone().oneshot(zstd_req).await.unwrap();
        assert_eq!(
            zstd_res
                .headers()
                .get(header::CONTENT_ENCODING)
                .and_then(|v| v.to_str().ok()),
            Some("zstd"),
            "{name} zstd"
        );
        let zstd_bytes = zstd_res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            unzstd(&zstd_bytes),
            plain_bytes.as_ref(),
            "{name} zstd body"
        );

        // Small JSON (< 1024 B) is not compressed even when Accept-Encoding allows it.
        let health_req = Request::builder()
            .method(Method::GET)
            .uri("/v1/health")
            .header(header::HOST, "127.0.0.1")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::ACCEPT_ENCODING, "gzip, zstd")
            .body(Body::empty())
            .unwrap();
        let health_res = app.oneshot(health_req).await.unwrap();
        assert_eq!(health_res.status(), StatusCode::OK, "{name} health");
        assert!(
            health_res.headers().get(header::CONTENT_ENCODING).is_none(),
            "{name} health must not compress below 1024 B"
        );
    }

    // End-to-end daemon <-> smithagents_client::Client roundtrip over TCP.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = router(state);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let client = Client::new(&DaemonInfo {
        pid: std::process::id(),
        port,
        token: TOKEN.into(),
        version: "test".into(),
        tls: None,
    });
    let repos = client.list_repos().await.unwrap();
    assert_eq!(repos.len(), 10);
    let health = client.health().await.unwrap();
    assert_eq!(health.pid, std::process::id());
}

#[tokio::test]
async fn events_websocket_upgrade_is_not_compressed_when_accept_encoding_is_sent() {
    let tmp = TempDir::new().unwrap();
    let state = build_state(&tmp, FakeHarness::scripted(vec![])).await;
    let bus = state.bus.clone();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(state);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let mut req = format!("ws://{addr}/v1/events")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {TOKEN}").parse().unwrap(),
    );
    req.headers_mut()
        .insert(header::ACCEPT_ENCODING, "gzip, zstd".parse().unwrap());

    let (mut ws, resp) = tokio_tungstenite::connect_async(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SWITCHING_PROTOCOLS);
    assert!(resp.headers().get(header::CONTENT_ENCODING).is_none());

    let published = bus.publish(EventKind::AgentClosed {
        agent_id: AgentId::new(),
    });
    let frame = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("ws frame timeout")
        .unwrap()
        .unwrap();
    let WsMessage::Text(text) = frame else {
        panic!("expected text frame, got {frame:?}");
    };
    let decoded: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(decoded["seq"], published.seq);
}

#[tokio::test]
async fn chat_sse_stream_is_uncompressed_and_unbuffered_over_tcp() {
    let tmp = TempDir::new().unwrap();
    let harness = FakeHarness::scripted(vec![vec![
        HarnessEvent::AssistantText {
            text: "Hello".into(),
        },
        HarnessEvent::TurnCompleted {
            session_id: "s1".into(),
            is_error: false,
            result_text: None,
        },
    ]])
    // Delay each harness event by 400 ms so initial `start` / `start-step` SSE
    // chunks MUST arrive immediately before the turn finishes.
    .with_delay(Duration::from_millis(400));

    let state = build_state(&tmp, harness).await;
    let repo_dir = tmp.path().join("chat-repo");
    common::init_repo(&repo_dir);
    let repo = state
        .service
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap();
    let agent = state.service.create_agent(repo.id).await.unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(state);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let body = json!({ "text": "hello" }).to_string();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "POST /v1/agents/{}/chat HTTP/1.1\r\n\
         Host: 127.0.0.1:{}\r\n\
         Authorization: Bearer {TOKEN}\r\n\
         Accept-Encoding: gzip, zstd\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        agent.id,
        addr.port(),
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();

    // Read headers and initial SSE chunk well within the 400 ms turn delay.
    let mut buf = Vec::new();
    let mut tmp_buf = [0u8; 4096];
    let started = Instant::now();
    loop {
        let n = tokio::time::timeout(Duration::from_millis(200), stream.read(&mut tmp_buf))
            .await
            .expect("initial SSE response must not be buffered")
            .unwrap();
        assert!(n > 0, "stream closed before initial SSE chunk");
        buf.extend_from_slice(&tmp_buf[..n]);
        let text = String::from_utf8_lossy(&buf);
        if text.contains("data: {\"type\":\"start\"") {
            break;
        }
    }
    assert!(
        started.elapsed() < Duration::from_millis(350),
        "initial SSE chunk arrived too late ({:?}), likely buffered",
        started.elapsed()
    );

    let head_end = String::from_utf8_lossy(&buf).find("\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 200 ok"), "{head}");
    assert!(head.contains("content-type: text/event-stream"), "{head}");
    assert!(
        !head.contains("content-encoding:"),
        "SSE response must not set Content-Encoding: {head}"
    );

    // Drain remainder of stream until EOF and confirm full transcript is plaintext SSE.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let n = stream.read(&mut tmp_buf).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp_buf[..n]);
        }
    })
    .await
    .expect("SSE stream did not finish");

    let full = String::from_utf8_lossy(&buf);
    assert!(full.contains("data: [DONE]\n\n"), "{full}");
    assert!(full.contains("\"delta\":\"Hello\""), "{full}");
}

#[tokio::test]
async fn plugin_host_survives_cargo_feature_unification_with_client() {
    // `smithagents-client` is a dev-dependency of `smithagents-server`, so Cargo
    // feature unification enables `reqwest/gzip` and `reqwest/zstd` in this
    // build alongside `smithagents-plugin-host`.
    const SECRET: &str = "unif-5ecret-token-123";
    let received: Arc<Mutex<Vec<HeaderMap>>> = Arc::default();

    async fn mock_upstream(
        State(received): State<Arc<Mutex<Vec<HeaderMap>>>>,
        req: AxumRequest,
    ) -> Response {
        received.lock().unwrap().push(req.headers().clone());
        let auth = req
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let plain_body = format!("echo={auth}; secret={SECRET}");

        let mut headers = HeaderMap::new();
        headers.insert("x-echo", HeaderValue::from_str(&auth).unwrap());
        match req.uri().path() {
            "/gzip" => {
                headers.insert("content-encoding", HeaderValue::from_static("gzip"));
                (
                    StatusCode::OK,
                    headers,
                    gzip_compress(plain_body.as_bytes()),
                )
                    .into_response()
            }
            "/zstd" => {
                headers.insert("content-encoding", HeaderValue::from_static("zstd"));
                (
                    StatusCode::OK,
                    headers,
                    zstd_compress(plain_body.as_bytes()),
                )
                    .into_response()
            }
            _ => (StatusCode::OK, headers, plain_body.into_bytes()).into_response(),
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new()
        .fallback(mock_upstream)
        .with_state(Arc::clone(&received));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let manifest = Manifest::parse(
        r#"
id = "unif-plug"
name = "Unification test"
version = "0.1.0"
contract = 2
host = "in-process"
hosts = ["fixture.invalid"]

[[secrets]]
key = "token"
label = "Token"
hosts = ["fixture.invalid"]
"#,
    )
    .unwrap();
    let mut secrets: HashMap<(String, String), String> = HashMap::new();
    secrets.insert(("unif-plug".into(), "token".into()), SECRET.into());
    let policy = HttpPolicy {
        allow_insecure_loopback: true,
        ..HttpPolicy::default()
    };
    let services =
        Arc::new(HostServices::new(&manifest, Arc::new(StaticSecrets(secrets)), policy).unwrap());
    let auth = Auth::Bearer {
        secret: "token".into(),
    };

    // Plaintext response: masked in body and headers; Accept-Encoding is strictly identity.
    let send = services.begin_send();
    let plain = send
        .http(
            HttpRequest::post(format!("http://127.0.0.1:{port}/plain"))
                .with_body(Some(b"hi".to_vec()))
                .with_auth(Some(auth.clone())),
        )
        .await
        .unwrap();
    assert_eq!(plain.status, 200);
    assert_eq!(plain.body, b"echo=[secret]; secret=[secret]");
    assert_eq!(plain.header("x-echo"), Some("[secret]"));
    assert_eq!(
        received
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .get("accept-encoding")
            .map(|v| v.as_bytes()),
        Some(&b"identity"[..])
    );

    // Real gzip and zstd responses must NOT be transparently decompressed:
    // `unencoded()` drops the body, keeps `content-encoding`, and masks headers.
    for enc in ["gzip", "zstd"] {
        let send_ans = send
            .http(
                HttpRequest::post(format!("http://127.0.0.1:{port}/{enc}"))
                    .with_auth(Some(auth.clone())),
            )
            .await
            .unwrap();
        assert!(send_ans.body.is_empty(), "send {enc} body was not dropped");
        assert_eq!(send_ans.header("content-encoding"), Some(enc));
        assert_eq!(send_ans.header("x-echo"), Some("[secret]"));
        assert_eq!(
            received
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .get("accept-encoding")
                .map(|v| v.as_bytes()),
            Some(&b"identity"[..])
        );

        let sync_ans = services
            .begin_call(CallPurpose::Sync)
            .http(
                HttpRequest::get(format!("http://127.0.0.1:{port}/{enc}"))
                    .with_auth(Some(auth.clone())),
            )
            .await;
        // A sync's encoded answer is an error: the host cannot mask it, and
        // an empty body would read as an empty page.
        assert_eq!(
            sync_ans,
            Err(HttpError::Denied {
                reason: "the answer to a read with a credential was encoded, so the host could not mask it"
                    .into()
            }),
            "sync {enc}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn mise_installer_survives_cargo_feature_unification_with_client() {
    let work = TempDir::new().unwrap();
    let home = work.path().join("home");
    std::fs::create_dir_all(&home).unwrap();

    let script = format!("#!/bin/sh\necho '{MISE_VERSION} test (2026-11-16)'\n").into_bytes();
    let digest = format!("{:x}", Sha256::digest(&script));
    let release = MiseRelease {
        target: Box::leak(build_target().into_boxed_str()),
        file: Box::leak(format!("mise-v{MISE_VERSION}-test").into_boxed_str()),
        size: script.len() as u64,
        sha256: Box::leak(digest.into_boxed_str()),
    };

    let seen_accept: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = Router::new().fallback(get({
        let seen_accept = Arc::clone(&seen_accept);
        let script = script.clone();
        move |req: AxumRequest| {
            let ae = req
                .headers()
                .get(header::ACCEPT_ENCODING)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            seen_accept.lock().unwrap().push(ae);
            let body = script.clone();
            // Even if an upstream sets `Content-Encoding: gzip`, `mise` must
            // NOT transparently decompress it before SHA-256 verification.
            async move { ([(header::CONTENT_ENCODING, "gzip")], body) }
        }
    }));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let installed = MiseInstaller::loopback(port, vec![release], home)
        .install()
        .await
        .unwrap();
    assert!(installed.exists());
    let headers = seen_accept.lock().unwrap();
    assert_eq!(headers.len(), 1);
    assert!(
        headers[0].is_none(),
        "mise download client must not inject Accept-Encoding (got {:?})",
        headers[0]
    );
}
