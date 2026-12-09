//! What the client waits for the two commands that take a container's clone
//! or push: a create and a Deliver are read as the long operations are, so an
//! answer that comes after the mutation timeout is still read. The loopback
//! server answers after a delay of its own; nothing here reaches beyond the
//! loopback interface.

use std::time::Duration;

use chrono::{DateTime, Utc};
use smithagents_client::Client;
use smithagents_core::agent::{Agent, AgentProgram, AgentState, CreateAgentRequest, Isolation};
use smithagents_core::daemon::DaemonInfo;
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::palette::AgentColor;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// How long the server waits before it answers: longer than the client's
/// mutation timeout below, shorter than its long-operation limits.
const DELAY: Duration = Duration::from_millis(300);

/// An agent as the daemon answers a create with it.
fn agent_json() -> serde_json::Value {
    let at: DateTime<Utc> = "2026-11-24T09:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    let agent = Agent {
        id: AgentId::new(),
        name: "mercury".into(),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: 100.0,
        },
        repo_id: RepoId::new(),
        worktree_path: "/path/to/alpha".into(),
        branch: Some("agent/mercury-1a2b3c4d".into()),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: at,
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Container,
        delivery: None,
        sandbox: None,
    };
    serde_json::to_value(agent).unwrap_or_else(|e| panic!("an agent as JSON: {e}"))
}

/// Reads one request's head, up to its blank line.
async fn read_head(stream: &mut TcpStream) {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
}

/// A client for a loopback server that reads one request and, after `delay`,
/// answers it `200` with `body`. The client's mutation timeout is 100 ms; its
/// long operations have 2 s idle and 5 s in all.
async fn serve_after(delay: Duration, body: serde_json::Value) -> Client {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("a loopback port: {e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("the port: {e}"))
        .port();
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        read_head(&mut stream).await;
        tokio::time::sleep(delay).await;
        let body = body.to_string();
        let answer = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             connection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(answer.as_bytes()).await;
    });
    Client::new(&DaemonInfo {
        pid: 0,
        port,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    })
    .with_timeouts(Duration::from_millis(100), Duration::from_millis(100))
    .with_long_op_timeouts(Duration::from_secs(2), Duration::from_secs(5))
}

#[tokio::test]
async fn a_create_answered_after_the_mutation_timeout_is_read() {
    let client = serve_after(DELAY, agent_json()).await;
    let agent = client
        .create_agent_with(&CreateAgentRequest {
            repo_id: RepoId::new(),
            base: None,
            program: None,
            isolation: Some(Isolation::Container),
            sandbox: None,
        })
        .await;
    assert!(agent.is_ok(), "{agent:?}");
}

#[tokio::test]
async fn a_delivery_answered_after_the_mutation_timeout_is_read() {
    let body = serde_json::json!({
        "agent": agent_json(), "branch": "agent/mercury-1a2b3c4d", "base": "main",
        "commit": "1a2b3c4d".repeat(5), "remote": "https://example.invalid/octo/alpha.git",
        "compare_url": null, "uncommitted": false
    });
    let client = serve_after(DELAY, body).await;
    let answer = client.deliver_agent(AgentId::new()).await;
    assert_eq!(
        answer.map(|a| a.branch).ok().as_deref(),
        Some("agent/mercury-1a2b3c4d")
    );
}
