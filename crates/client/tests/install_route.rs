//! The install route's `GET`, what a `POST` would install, as the client
//! reads it: from a loopback server the test runs in place of a daemon and
//! writes HTTP to by hand, as `answer_limits.rs` does. A daemon older than
//! the route answers its `GET` with 405. Nothing here starts a daemon or
//! reaches beyond the loopback interface.

use std::time::Duration;

use smithagents_client::{Client, ClientError};
use smithagents_core::daemon::DaemonInfo;
use smithagents_core::plugin::{InstallItem, InstallPlan};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// How long a test waits for the client before it calls it hung.
const PATIENCE: Duration = Duration::from_secs(60);

/// One request's head, up to its blank line (lossy if not UTF-8).
async fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// A loopback server that takes one connection and answers its request with
/// `answer`, as it is; a client for it, and the request's head once it came.
async fn serve(answer: String) -> (Client, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (head_tx, head) = oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _ = head_tx.send(read_head(&mut stream).await);
        let _ = stream.write_all(answer.as_bytes()).await;
        let _ = stream.shutdown().await;
    });
    let client = Client::new(&DaemonInfo {
        pid: 0,
        port,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    });
    (client, head)
}

#[tokio::test]
async fn the_plan_is_read_and_an_older_daemon_without_the_get_says_405() {
    let plan =
        r#"{"will_install":[{"name":"mise","version":"2026.11.9","place":"~/.local/bin/mise"}]}"#;
    let answer = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{plan}",
        plan.len()
    );
    let (client, head) = serve(answer).await;
    let read = tokio::time::timeout(PATIENCE, client.install_plan("feedback", "gh"))
        .await
        .expect("the client answers");
    assert_eq!(
        read.unwrap(),
        InstallPlan {
            will_install: vec![InstallItem::mise("2026.11.9", "~/.local/bin/mise")]
        }
    );
    let head = head.await.unwrap();
    assert!(
        head.starts_with("GET /v1/plugins/feedback/commands/gh/install HTTP/1.1\r\n"),
        "{head}"
    );

    // A daemon older than the route: its method router answers 405 with an
    // empty body.
    let (client, _head) = serve(
        "HTTP/1.1 405 Method Not Allowed\r\nallow: POST\r\ncontent-length: 0\r\n\
         connection: close\r\n\r\n"
            .to_owned(),
    )
    .await;
    let read = tokio::time::timeout(PATIENCE, client.install_plan("feedback", "gh"))
        .await
        .expect("the client answers");
    assert!(
        matches!(read, Err(ClientError::Api { status: 405, ref code, .. }) if code == "http_405"),
        "{read:?}"
    );
}
