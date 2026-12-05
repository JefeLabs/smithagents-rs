//! What the client takes of an icon file: at most 32 KiB, within 10 s, from
//! a loopback server the test runs in place of a daemon and writes HTTP to
//! by hand. Nothing here reaches beyond the loopback interface.

use std::future::Future;
use std::time::{Duration, Instant};

use smithagents_client::{Client, ClientError};
use smithagents_core::daemon::DaemonInfo;
use smithagents_core::icon::MAX_ICON_BYTES;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The client's own limit on an icon request, its whole body read.
const LIMIT: Duration = Duration::from_secs(10);
/// How long a test waits for the client before it calls it hung.
const PATIENCE: Duration = Duration::from_secs(30);
/// A body far over the limit.
const BIG: usize = 1024 * 1024;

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

/// A loopback server that takes one connection and does `answer` with it,
/// and a client for it.
async fn serve<F, Fut>(answer: F) -> Client
where
    F: FnOnce(TcpStream) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        answer(stream).await;
    });
    Client::new(&DaemonInfo {
        pid: 0,
        port,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    })
}

/// Writes `body` in pieces of 16 KiB until it is all written or the client
/// has gone.
async fn write_body(stream: &mut TcpStream, body: &[u8]) {
    for piece in body.chunks(16 * 1024) {
        if stream.write_all(piece).await.is_err() {
            return;
        }
    }
}

/// The client's answer for an icon, and how long it took; a client that
/// takes longer than [`PATIENCE`] fails the test.
async fn ask(client: &Client) -> (Result<(Vec<u8>, String), ClientError>, Duration) {
    let start = Instant::now();
    let answer = tokio::time::timeout(PATIENCE, client.tool_icon("typed", "issues"))
        .await
        .expect("the client gives up on its own");
    (answer, start.elapsed())
}

/// `answer` with an icon's bytes as their length, for a failure's message.
fn short(answer: &Result<(Vec<u8>, String), ClientError>) -> String {
    match answer {
        Ok((bytes, version)) => format!("Ok({} bytes, {version:?})", bytes.len()),
        Err(e) => format!("Err({e})"),
    }
}

fn is_too_large(answer: &Result<(Vec<u8>, String), ClientError>) -> bool {
    matches!(
        answer,
        Err(ClientError::ResponseTooLarge {
            limit_bytes: MAX_ICON_BYTES
        })
    )
}

fn is_timeout(answer: &Result<(Vec<u8>, String), ClientError>) -> bool {
    matches!(answer, Err(ClientError::Timeout))
}

#[tokio::test]
async fn an_icon_over_the_limit_by_its_length_is_refused() {
    let client = serve(|mut stream| async move {
        read_head(&mut stream).await;
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: image/svg+xml\r\ncontent-length: {BIG}\r\n\r\n"
        );
        if stream.write_all(head.as_bytes()).await.is_ok() {
            write_body(&mut stream, &vec![b' '; BIG]).await;
        }
    })
    .await;
    let (answer, took) = ask(&client).await;
    assert!(is_too_large(&answer), "{}", short(&answer));
    assert!(took < LIMIT, "{took:?}");
}

#[tokio::test]
async fn an_icon_over_the_limit_with_no_length_is_refused() {
    let client = serve(|mut stream| async move {
        read_head(&mut stream).await;
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: image/svg+xml\r\ntransfer-encoding: chunked\r\n\r\n";
        if stream.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        let piece = vec![b' '; 16 * 1024];
        for _ in 0..BIG / piece.len() {
            let chunk = [format!("{:x}\r\n", piece.len()).as_bytes(), &piece, b"\r\n"].concat();
            if stream.write_all(&chunk).await.is_err() {
                return;
            }
        }
        let _ = stream.write_all(b"0\r\n\r\n").await;
    })
    .await;
    let (answer, took) = ask(&client).await;
    assert!(is_too_large(&answer), "{}", short(&answer));
    assert!(took < LIMIT, "{took:?}");
}

#[tokio::test]
async fn an_icon_of_exactly_the_limit_is_taken() {
    let client = serve(|mut stream| async move {
        read_head(&mut stream).await;
        let head = "HTTP/1.1 200 OK\r\ncontent-type: image/svg+xml\r\netag: \"v1\"\r\ntransfer-encoding: chunked\r\n\r\n";
        let body = vec![b' '; MAX_ICON_BYTES];
        let chunk = [format!("{:x}\r\n", body.len()).as_bytes(), &body, b"\r\n0\r\n\r\n"].concat();
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(&chunk).await;
    })
    .await;
    let (answer, _) = ask(&client).await;
    let (bytes, version) = answer.expect("the limit itself is taken");
    assert_eq!((bytes.len(), version.as_str()), (MAX_ICON_BYTES, "v1"));
}

#[tokio::test]
async fn an_icon_whose_body_never_ends_is_given_up_on() {
    // A byte every 50 ms: never over the size limit, never quiet for long,
    // never done.
    let client = serve(|mut stream| async move {
        read_head(&mut stream).await;
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: image/svg+xml\r\ntransfer-encoding: chunked\r\n\r\n";
        if stream.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        while stream.write_all(b"1\r\n \r\n").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    let (answer, took) = ask(&client).await;
    assert!(is_timeout(&answer), "{}", short(&answer));
    assert!(took >= LIMIT - Duration::from_millis(500), "{took:?}");
}

#[tokio::test]
async fn an_icon_request_never_answered_is_given_up_on() {
    let client = serve(|stream| async move {
        // Holds the connection open and never reads or writes.
        let _stream = stream;
        std::future::pending::<()>().await;
    })
    .await;
    let (answer, took) = ask(&client).await;
    assert!(is_timeout(&answer), "{}", short(&answer));
    assert!(took >= LIMIT - Duration::from_millis(500), "{took:?}");
}
