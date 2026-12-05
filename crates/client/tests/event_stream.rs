//! The client's event stream against a scripted local WebSocket server: a kind
//! this version does not know is skipped without ending the stream, and the
//! intent kinds decode into typed variants.

use std::time::Duration;

use chrono::Utc;
use futures::{SinkExt, StreamExt};
use smithagents_client::{Client, EventStreamError};
use smithagents_core::daemon::DaemonInfo;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{IntentId, RepoId};
use smithagents_core::intent::{Content, Intent, IntentKind, IntentState, Phase, Seed, SeedSource};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

fn intent() -> Intent {
    let now = Utc::now();
    Intent {
        id: IntentId::new(),
        repo_id: RepoId::new(),
        slug: "t".into(),
        state: IntentState::Draft,
        phase: Phase::Questions,
        seed: Seed {
            kind: None,
            source: SeedSource::Text,
            text: "seed".into(),
        },
        content: Content {
            title: "T".into(),
            kind: IntentKind::Task,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: None,
        created_at: now,
        updated_at: now,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: None,
        origin: None,
        program: None,
    }
}

#[tokio::test]
async fn unknown_kind_is_skipped_and_intent_kinds_decode() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let created = intent();
    let updated = intent();
    let at = Utc::now();
    let frames = vec![
        serde_json::json!({"seq": 1, "at": at, "kind": {"type": "from_the_future", "data": {}}}),
        serde_json::to_value(Event {
            seq: 2,
            at,
            kind: EventKind::IntentCreated(created.clone()),
        })
        .unwrap(),
        serde_json::json!({"seq": 3, "at": at, "kind": {"type": "also_new", "data": [1]}}),
        serde_json::to_value(Event {
            seq: 4,
            at,
            kind: EventKind::IntentUpdated(updated.clone()),
        })
        .unwrap(),
    ];
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        for frame in frames {
            ws.send(Message::text(frame.to_string())).await.unwrap();
        }
        ws.close(None).await.unwrap();
    });

    let client = Client::new(&DaemonInfo {
        pid: std::process::id(),
        port,
        token: "t".into(),
        version: "0".into(),
        tls: None,
    });
    let mut events = client.events(None).await.unwrap();
    let mut seen = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(item) = events.next().await {
            seen.push(item.unwrap());
        }
    })
    .await
    .expect("the stream ends when the server closes");
    let seqs: Vec<u64> = seen.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [2, 4]);
    assert_eq!(seen[0].kind, EventKind::IntentCreated(created));
    assert_eq!(seen[1].kind, EventKind::IntentUpdated(updated));
}

#[tokio::test]
async fn event_stream_surfaces_lagged_closed_silent_decode_and_binary_errors() {
    let client_for = |port| {
        Client::new(&DaemonInfo {
            pid: std::process::id(),
            port,
            token: "t".into(),
            version: "0".into(),
            tls: None,
        })
    };

    // 1. Lagged (Close 1008 "lagged")
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let _ = ws
            .close(Some(CloseFrame {
                code: CloseCode::Policy,
                reason: "lagged".into(),
            }))
            .await;
    });
    let mut stream = client_for(port).events(None).await.unwrap();
    assert!(matches!(
        stream.next().await,
        Some(Err(EventStreamError::Lagged))
    ));
    assert!(stream.next().await.is_none());

    // 2. Non-normal close (Close 1011)
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let _ = ws
            .close(Some(CloseFrame {
                code: CloseCode::Error,
                reason: "boom".into(),
            }))
            .await;
    });
    let mut stream = client_for(port).events(None).await.unwrap();
    assert!(matches!(
        stream.next().await,
        Some(Err(EventStreamError::Closed { code: 1011, .. }))
    ));
    assert!(stream.next().await.is_none());

    // 3. Silent timeout
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut _ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let mut stream = client_for(port)
        .events_until_silent(None, Duration::from_millis(50))
        .await
        .unwrap();
    assert!(matches!(
        stream.next().await,
        Some(Err(EventStreamError::Silent(_)))
    ));
    assert!(stream.next().await.is_none());

    // 4. Decode error (malformed JSON)
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        ws.send(Message::text("{not json")).await.unwrap();
    });
    let mut stream = client_for(port).events(None).await.unwrap();
    assert!(matches!(
        stream.next().await,
        Some(Err(EventStreamError::Decode(_)))
    ));
    assert!(stream.next().await.is_none());

    // 5. UnexpectedBinary frame
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        ws.send(Message::Binary(vec![1, 2, 3].into()))
            .await
            .unwrap();
    });
    let mut stream = client_for(port).events(None).await.unwrap();
    assert!(matches!(
        stream.next().await,
        Some(Err(EventStreamError::UnexpectedBinary))
    ));
    assert!(stream.next().await.is_none());
}
