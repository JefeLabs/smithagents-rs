//! The HTTPS listener's warning that it is full.
//!
//! Alone in its test binary on purpose: tracing keeps whether a log
//! statement is enabled in one cache for the whole process. A test that
//! installs its own subscriber while another test of the same process
//! reaches the same statement for the first time can find the statement
//! switched off, and capture nothing.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use smithagents_server::tls::{
    make_server_config, serve, TlsLimits, TlsListener, HANDSHAKE_LIMIT, HEAD_LIMIT,
};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What a plain TCP connection to `port` that sends nothing reads first.
async fn first_read(port: u16, within: Duration) -> io::Result<usize> {
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut buf = [0u8; 16];
    tokio::time::timeout(within, tcp.read(&mut buf))
        .await
        .expect("the connection stayed open")
}

#[tokio::test]
async fn a_full_listener_says_so_once_and_names_no_peer() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let base = TlsLimits {
        handshake: HANDSHAKE_LIMIT,
        head: HEAD_LIMIT,
        max_open: 1,
        max_per_address: 1,
    };
    // Full for every address, then full for one address.
    for limits in [
        base,
        TlsLimits {
            max_open: 3,
            ..base
        },
    ] {
        let (config, _) = make_server_config().unwrap();
        let tcp = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = tcp.local_addr().unwrap().port();
        let listener = TlsListener::new(tcp, config, limits);
        tokio::spawn(serve(
            listener,
            Router::new(),
            Arc::from("test-token"),
            std::future::pending(),
        ));
        // Accepted first, it sends nothing: its handshake waits, holding the
        // slot.
        let _held = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        for _ in 0..2 {
            let refused = first_read(port, limits.handshake / 2).await;
            assert!(matches!(refused, Ok(0)), "{refused:?}");
        }
    }

    let log = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    let warnings = log
        .lines()
        .filter(|line| line.contains("the HTTPS listener is full; closing new connections"))
        .count();
    assert_eq!(warnings, 2, "once per listener; log:\n{log}");
    assert!(!log.contains("127.0.0.1"), "a peer is named; log:\n{log}");
}
