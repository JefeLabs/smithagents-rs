//! What the client takes of a JSON answer: at most 32 MiB, an error's
//! answer too, from a loopback server the test runs in place of a daemon and
//! writes HTTP to by hand. Over the limit is a refusal with a fixed
//! sentence, never the body; an ordinary answer is read as before. Nothing
//! here reaches beyond the loopback interface.

use std::future::Future;
use std::time::Duration;

use smithagents_client::{Client, ClientError};
use smithagents_core::daemon::DaemonInfo;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// The most a JSON answer may hold.
const LIMIT: usize = 32 * 1024 * 1024;
/// How long a test waits for the client before it calls it hung.
const PATIENCE: Duration = Duration::from_secs(60);
/// The refusal's code and sentence.
const TOO_LARGE: &str = "answer_too_large";
const TOO_LARGE_TEXT: &str = "the daemon's answer is larger than 32 MiB";
/// A body's pieces as the server writes them.
const PIECE: usize = 16 * 1024;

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

/// A loopback server that takes one connection and answers its request with
/// `answer`, which returns how many bytes of the body it wrote; a client
/// for it, and that count once the server is done.
async fn serve<F, Fut>(answer: F) -> (Client, oneshot::Receiver<usize>)
where
    F: FnOnce(TcpStream) -> Fut + Send + 'static,
    Fut: Future<Output = usize> + Send,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (written_tx, written) = oneshot::channel();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        read_head(&mut stream).await;
        let _ = written_tx.send(answer(stream).await);
    });
    let client = Client::new(&DaemonInfo {
        pid: 0,
        port,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    });
    (client, written)
}

/// Writes `len` bytes of JSON whitespace in pieces of [`PIECE`], as one
/// chunk each when `chunked`, until all are written or the client has gone;
/// returns how many were written.
async fn write_spaces(stream: &mut TcpStream, len: usize, chunked: bool) -> usize {
    let piece = vec![b' '; PIECE];
    let mut written = 0;
    while written < len {
        let n = PIECE.min(len - written);
        let sent = if chunked {
            let chunk = [format!("{n:x}\r\n").as_bytes(), &piece[..n], b"\r\n"].concat();
            stream.write_all(&chunk).await
        } else {
            stream.write_all(&piece[..n]).await
        };
        if sent.is_err() {
            return written;
        }
        written += n;
    }
    if chunked {
        let _ = stream.write_all(b"0\r\n\r\n").await;
    }
    written
}

/// The client's answer to `ask`; a client that takes longer than
/// [`PATIENCE`] fails the test.
async fn within<T>(ask: impl Future<Output = Result<T, ClientError>>) -> Result<T, ClientError> {
    tokio::time::timeout(PATIENCE, ask)
        .await
        .expect("the client answers")
}

/// How many bytes of the body the server wrote, once it is done: it ends
/// when it has written all of them or the client has gone.
async fn written(count: oneshot::Receiver<usize>) -> usize {
    tokio::time::timeout(PATIENCE, count)
        .await
        .expect("the server is done")
        .expect("the server counted")
}

/// `result` is the refusal of an answer of `status` over the limit, with
/// its fixed sentence.
fn assert_too_large<T: std::fmt::Debug>(result: &Result<T, ClientError>, status: u16) {
    match result {
        Err(ClientError::Api {
            status: got,
            code,
            message,
        }) => {
            // Lengths only: a failure must not print a body of 32 MiB.
            assert_eq!(
                (*got, code.as_str()),
                (status, TOO_LARGE),
                "a message of {} bytes",
                message.len()
            );
            assert!(
                message == TOO_LARGE_TEXT,
                "the message is not the fixed sentence: {} bytes",
                message.len()
            );
        }
        Err(other) => panic!(
            "not refused as too large: {}",
            other.to_string().chars().take(200).collect::<String>()
        ),
        Ok(_) => panic!("not refused"),
    }
}

#[tokio::test]
async fn an_answer_over_the_limit_by_its_length_is_refused_before_its_body_is_read() {
    let (client, count) = serve(|mut stream| async move {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
            LIMIT + 1
        );
        if stream.write_all(head.as_bytes()).await.is_err() {
            return 0;
        }
        write_spaces(&mut stream, LIMIT + 1, false).await
    })
    .await;
    let answer = within(client.list_repos()).await;
    assert_too_large(&answer, 200);
    drop(client);
    // The client let go of the connection unread: the server could not
    // write the whole body (what it did write sits in the sockets' buffers).
    let written = written(count).await;
    assert!(written < LIMIT / 2, "{written} bytes were taken");
}

#[tokio::test]
async fn an_answer_with_no_length_is_refused_one_byte_over_the_limit() {
    let (client, _count) = serve(|mut stream| async move {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                    transfer-encoding: chunked\r\n\r\n";
        if stream.write_all(head.as_bytes()).await.is_err() {
            return 0;
        }
        write_spaces(&mut stream, LIMIT + 1, true).await
    })
    .await;
    let answer = within(client.list_repos()).await;
    assert_too_large(&answer, 200);
}

#[tokio::test]
async fn an_answer_that_grows_past_the_limit_is_read_no_further() {
    // Twice the limit, with no length: the client stops at the limit and
    // one piece, and the server cannot write the rest.
    let (client, count) = serve(|mut stream| async move {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                    transfer-encoding: chunked\r\n\r\n";
        if stream.write_all(head.as_bytes()).await.is_err() {
            return 0;
        }
        write_spaces(&mut stream, 2 * LIMIT, true).await
    })
    .await;
    let answer = within(client.list_repos()).await;
    assert_too_large(&answer, 200);
    drop(client);
    let written = written(count).await;
    assert!(
        written < LIMIT + LIMIT / 2,
        "{written} bytes were taken of {}",
        2 * LIMIT
    );
}

#[tokio::test]
async fn an_error_s_answer_over_the_limit_is_refused_without_its_body() {
    let (client, _count) = serve(|mut stream| async move {
        let head = format!(
            "HTTP/1.1 500 Internal Server Error\r\ncontent-type: application/json\r\n\
             content-length: {}\r\n\r\n",
            LIMIT + 1
        );
        if stream.write_all(head.as_bytes()).await.is_err() {
            return 0;
        }
        write_spaces(&mut stream, LIMIT + 1, false).await
    })
    .await;
    let answer = within(client.list_repos()).await;
    assert_too_large(&answer, 500);
}

#[tokio::test]
async fn an_answer_of_exactly_the_limit_is_read() {
    // `[`, spaces, `]`: an empty list of exactly the limit.
    let (client, _count) = serve(|mut stream| async move {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {LIMIT}\r\n\r\n"
        );
        let mut written = 0;
        if stream.write_all(head.as_bytes()).await.is_ok() && stream.write_all(b"[").await.is_ok() {
            written = 1 + write_spaces(&mut stream, LIMIT - 2, false).await;
            if stream.write_all(b"]").await.is_ok() {
                written += 1;
            }
        }
        written
    })
    .await;
    let repos = within(client.list_repos())
        .await
        .expect("the limit itself is read");
    assert!(repos.is_empty());
}

/// Answers each of `answers` (status line and body) on a connection of its
/// own, with its length; returns a client for the server.
async fn serve_each(answers: Vec<(&'static str, &'static str)>) -> Client {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().await.unwrap();
            read_head(&mut stream).await;
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    Client::new(&DaemonInfo {
        pid: 0,
        port,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    })
}

#[tokio::test]
async fn an_ordinary_answer_is_read_as_before() {
    let client = serve_each(vec![
        (
            "200 OK",
            r#"{"version":"9.9.9","protocol":5,"pid":42,"instance_id":"abc","latest_seq":7,
                "running_agents":1,"ws_clients":2,"git":true}"#,
        ),
        (
            "409 Conflict",
            r#"{"error":"plugin_not_ready","message":"token: not set"}"#,
        ),
        ("502 Bad Gateway", "upstream went away"),
        ("200 OK", r#"{"not":"a health answer"}"#),
    ])
    .await;

    let health = within(client.health()).await.expect("an ordinary answer");
    assert_eq!(
        (
            health.version.as_str(),
            health.protocol,
            health.pid,
            health.latest_seq
        ),
        ("9.9.9", 5, 42, 7)
    );
    assert_eq!((health.git, health.host), (Some(true), None));

    // An error's answer: the daemon's code and message, or its text.
    match within(client.health()).await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => assert_eq!(
            (status, code.as_str(), message.as_str()),
            (409, "plugin_not_ready", "token: not set")
        ),
        other => panic!("{other:?}"),
    }
    match within(client.health()).await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => assert_eq!(
            (status, code.as_str(), message.as_str()),
            (502, "http_502", "upstream went away")
        ),
        other => panic!("{other:?}"),
    }

    // An answer that is not the type: an error of reading it, naming the
    // address, as reading it whole gave.
    match within(client.health()).await {
        Err(ClientError::Http(e)) => {
            assert!(e.is_decode(), "{e}");
            let url = e.url().map(|url| url.path().to_owned());
            assert_eq!(url.as_deref(), Some("/v1/health"));
        }
        other => panic!("{other:?}"),
    }
}

/// The two other reads of a connect, over their limits, as the link shows
/// them after "could not reach the daemon: ": a list of the snapshot (any
/// JSON answer) is the client's refusal, with its fixed sentence; the events
/// socket's first answer, its handshake's head, is read to at most 64 KiB
/// (tungstenite's own bound), over which the socket is not opened, with a
/// sentence of the client's own and none of the library's words. Neither
/// holds a byte of the answer.
#[tokio::test]
async fn a_snapshot_or_an_events_answer_over_its_limit_says_so() {
    let (client, written_count) = serve(|mut stream| async move {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            LIMIT + 1
        );
        let _ = stream.write_all(head.as_bytes()).await;
        write_spaces(&mut stream, LIMIT + 1, false).await
    })
    .await;
    let error = within(client.list_repos()).await.unwrap_err();
    assert!(error.is_too_large());
    assert_eq!(
        error.to_string(),
        format!("daemon answered 200 {TOO_LARGE}: {TOO_LARGE_TEXT}")
    );
    drop(client);
    written(written_count).await;

    let (client, _) = serve(|mut stream| async move {
        let _ = stream
            .write_all(b"HTTP/1.1 101 Switching Protocols\r\nX-Pad: ")
            .await;
        let pad = vec![b'q'; 70 * 1024];
        let _ = stream.write_all(&pad).await;
        let _ = stream.write_all(b"\r\n\r\n").await;
        let mut buf = [0u8; 64];
        let _ = stream.read(&mut buf).await;
        0
    })
    .await;
    let error = match within(client.events(None)).await {
        Ok(_) => panic!("an events socket opened on a head over 64 KiB"),
        Err(error) => error,
    };
    assert!(!error.is_too_large());
    let text = error.to_string();
    assert_eq!(
        text,
        "event stream failed: the daemon's answer to the event stream's handshake is too large \
         to read"
    );
    assert!(
        !text.contains("IO error") && !text.contains("Attack attempt"),
        "{text}"
    );
}
