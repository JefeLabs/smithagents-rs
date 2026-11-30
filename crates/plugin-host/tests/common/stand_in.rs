//! A loopback stand-in for mise's release host, written by hand so that a
//! test chooses every byte of the answer (a body cut short, a stall, a
//! redirect), and a fake mise for it to serve. Nothing here reaches beyond
//! 127.0.0.1, and nothing it serves is a real mise.

use std::path::Path;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use smithagents_plugin_host::{build_target, MiseRelease};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the stand-in answers to one request.
pub enum Reply {
    /// 200 with `Content-Length`.
    File(Vec<u8>),
    /// 200, `Transfer-Encoding: chunked`, ended properly.
    Chunked(Vec<u8>),
    /// That status, with a body of its own holding `5ecret`.
    Status(u16, &'static str),
    /// 302 to that `Location`.
    Redirect(String),
    /// `Content-Length: length`, then `sent`, then the connection is held open.
    Stall { length: u64, sent: Vec<u8> },
    /// `Content-Length: length`, then `sent` (shorter), then the connection is closed.
    CutShort { length: u64, sent: Vec<u8> },
}

/// A body no answer may ever let through: neither an error nor a log line
/// may hold it.
const STATUS_BODY: &[u8] = b"not-a-real-5ecret from the stand-in";

/// A loopback stand-in for mise's release host, written by hand: one request
/// per connection, answered by `reply(<its path>)`; every request's head kept.
pub struct StandIn {
    pub port: u16,
    heads: Arc<Mutex<Vec<String>>>,
    /// The connections a `Stall` holds open, until the stand-in is dropped.
    held: Arc<Mutex<Vec<TcpStream>>>,
    task: tokio::task::JoinHandle<()>,
}

impl StandIn {
    pub async fn start(reply: impl Fn(&str) -> Reply + Send + Sync + 'static) -> StandIn {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let held = Arc::new(Mutex::new(Vec::new()));
        let (kept, holding) = (heads.clone(), held.clone());
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let head = read_head(&mut stream).await;
                let path = head.split(' ').nth(1).unwrap_or("").to_owned();
                kept.lock().unwrap().push(head);
                if let Some(stream) = answer(stream, reply(&path)).await {
                    holding.lock().unwrap().push(stream);
                }
            }
        });
        StandIn {
            port,
            heads,
            held,
            task,
        }
    }

    /// Each request's path, in the order they came.
    pub fn paths(&self) -> Vec<String> {
        self.heads()
            .iter()
            .map(|head| head.split(' ').nth(1).unwrap_or("").to_owned())
            .collect()
    }

    /// Each request's head, as it arrived.
    pub fn heads(&self) -> Vec<String> {
        self.heads.lock().unwrap().clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
        self.held.lock().unwrap().clear();
    }
}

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

/// Writes `reply`, ignoring a client that has gone; the stream when it is
/// to be held open.
async fn answer(mut stream: TcpStream, reply: Reply) -> Option<TcpStream> {
    let ok = |length: u64| {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
    };
    let out: Vec<u8> = match &reply {
        Reply::File(bytes) => [ok(bytes.len() as u64).as_bytes(), bytes].concat(),
        Reply::Chunked(bytes) => {
            let mut out =
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
                    .to_vec();
            for chunk in bytes.chunks(64) {
                out.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
                out.extend_from_slice(chunk);
                out.extend_from_slice(b"\r\n");
            }
            out.extend_from_slice(b"0\r\n\r\n");
            out
        }
        Reply::Status(code, reason) => {
            let head = format!(
                "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                STATUS_BODY.len()
            );
            [head.as_bytes(), STATUS_BODY].concat()
        }
        Reply::Redirect(location) => format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes(),
        Reply::Stall { length, sent } | Reply::CutShort { length, sent } => {
            [ok(*length).as_bytes(), sent].concat()
        }
    };
    let _ = stream.write_all(&out).await;
    let _ = stream.flush().await;
    match reply {
        Reply::Stall { .. } => Some(stream),
        _ => {
            let _ = stream.shutdown().await;
            None
        }
    }
}

/// A fake mise's bytes: every run appends its arguments, one per line, to
/// `log`; then `--version` writes `MISE_NOT_FOUND_AUTO_INSTALL`'s,
/// `MISE_DISABLE_UPDATE_WARNING`'s and `MISE_STATE_DIR`'s values (each
/// `unset` when it has none), one `NAME=value` line each, to `<log>.env`
/// (`mise.log.env`) and prints `version_line`, and any other run runs
/// `then`.
pub fn served_mise(log: &Path, version_line: &str, then: &str) -> Vec<u8> {
    let log = log.display();
    format!(
        "#!/bin/sh\n\
         for arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{log}'; done\n\
         if [ \"$1\" = --version ]; then\n\
         printf 'MISE_NOT_FOUND_AUTO_INSTALL=%s\\nMISE_DISABLE_UPDATE_WARNING=%s\\nMISE_STATE_DIR=%s\\n' \
         \"${{MISE_NOT_FOUND_AUTO_INSTALL-unset}}\" \"${{MISE_DISABLE_UPDATE_WARNING-unset}}\" \
         \"${{MISE_STATE_DIR-unset}}\" > '{log}.env'\n\
         printf '%s\\n' '{version_line}'\n\
         exit 0\n\
         fi\n\
         {then}\n"
    )
    .into_bytes()
}

/// The test's one release, for this build's machine: `mise-test`, the bytes'
/// length and SHA-256 (its strings leaked, as the table's are `'static`).
pub fn release_of(bytes: &[u8]) -> MiseRelease {
    let sha256: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    MiseRelease {
        target: build_target().leak(),
        file: "mise-test",
        size: bytes.len() as u64,
        sha256: sha256.leak(),
    }
}

/// The names in `dir`, sorted (a test's own folder only).
pub fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}
