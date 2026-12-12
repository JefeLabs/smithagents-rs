//! What the app logs of a chat sent through the link: nothing a person wrote
//! or an agent said, and never the daemon's token. A message is sent, its
//! reply read to its end and the stored messages read, against the real
//! `smithagentsd` with `fake-claude` standing in for `claude`; the sent text
//! and the reply's text are canaries.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread. No failure
//! message here prints the log: it is what is searched.

mod common;

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{daemon_bin, fake_claude, init_repo, TestHome};
use futures::StreamExt as _;
use smithagents_app::link::{ChatCommands, DaemonLink, LinkConfig, LinkError};
use smithagents_app::model::{Action, Connection};
use smithagents_client::{Client, ReplyChunk, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, TurnMode};
use smithagents_core::daemon::read_lockfile;

const WAIT: Duration = Duration::from_secs(30);

/// The transcript fake-claude prints for a chat turn, whose reply text the
/// test replaces.
const HELLO_FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../server/tests/fixtures/claude_stream_hello.jsonl"
);

const HELLO_REPLY: &str = "Hi! How can I help you today?";
const SENT_CANARY: &str = "CANARY-SENT-TEXT";
const REPLY_CANARY: &str = "CANARY-REPLY-TEXT";

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self
            .0
            .lock()
            .unwrap_or_else(|e| panic!("the capture is poisoned: {e}"));
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|e| io::Error::other(e.to_string()))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

async fn within<T>(what: &str, fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// Writes, at `fixture`, the transcript of [`HELLO_FIXTURE`] with its reply
/// text replaced by [`REPLY_CANARY`].
fn write_canary_fixture(fixture: &std::path::Path) {
    let original = std::fs::read_to_string(HELLO_FIXTURE)
        .unwrap_or_else(|e| panic!("the fixture is unreadable: {e}"));
    assert!(original.contains(HELLO_REPLY), "the fixture lost its reply");
    // The reply is whole in two lines of the fixture and split in two deltas
    // in others: the canary takes the first delta's place and the second's is
    // emptied, so the streamed text and the stored one are both the canary.
    let canary = original
        .replace(HELLO_REPLY, REPLY_CANARY)
        .replace(
            "\"text\":\"Hi! How\"",
            &format!("\"text\":\"{REPLY_CANARY}\""),
        )
        .replace("\"text\":\" can I help you today?\"", "\"text\":\"\"");
    std::fs::write(fixture, canary).unwrap_or_else(|e| panic!("the fixture was not written: {e}"));
}

#[tokio::test]
async fn the_link_logs_no_chat_text_and_no_token() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));

    let home = TestHome::new();
    let fixture = home.scratch().join("canary.jsonl");
    write_canary_fixture(&fixture);

    let mut config = LinkConfig::new(
        home.path().to_owned(),
        daemon_bin().to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    *config.spawn_mut().expect("a local link") = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
        ],
        env: vec![("FAKE_CLAUDE_FIXTURE".into(), fixture.into())],
    };
    let spawn = config.spawn_mut().expect("a local link");
    spawn.args.extend(common::no_agy_or_codex(home.path()));
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    let (link, mut rx) = DaemonLink::start(config)
        .unwrap_or_else(|e| panic!("the link did not start: {:?}", e.kind()));
    within("connected", async {
        while rx.recv().await.expect("link closed")
            != Action::ConnectionChanged(Connection::Connected)
        {}
    })
    .await;

    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let info = read_lockfile(home.path())
        .unwrap_or_else(|e| panic!("the lockfile is unreadable: {:?}", e.kind()))
        .expect("a lockfile");
    let other = Client::new(&info);
    let repo = other
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the repository was not added: {}",
                LinkError::from(e).logged()
            )
        });
    let agent = other
        .create_agent(repo.id)
        .await
        .unwrap_or_else(|e| panic!("the agent was not made: {}", LinkError::from(e).logged()));

    let chunks = within(
        "the chat to open",
        link.chat(agent.id, SENT_CANARY.into(), TurnMode::Agent),
    )
    .await
    .unwrap_or_else(|e| panic!("the chat failed: {}", e.logged()));
    let items = within("the reply", chunks.collect::<Vec<_>>()).await;
    let mut reply = String::new();
    for item in &items {
        if let Ok(ReplyChunk::Text(text)) = item {
            reply.push_str(text);
        }
    }
    assert_eq!(reply, REPLY_CANARY, "the reply is not the canary");
    let stored = within("the stored messages", async {
        loop {
            let messages = link
                .messages(agent.id, 0)
                .await
                .unwrap_or_else(|e| panic!("a read failed: {}", e.logged()));
            if messages.len() == 2 {
                return messages;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert_eq!(stored[0].text, SENT_CANARY, "the message was not stored");
    assert!(
        stored[1].text == REPLY_CANARY,
        "the stored reply is not the canary"
    );

    let log = captured.text();
    assert!(!log.is_empty(), "the capture heard nothing");
    assert!(!log.contains(SENT_CANARY), "the log holds the sent text");
    assert!(!log.contains(REPLY_CANARY), "the log holds the reply");
    assert!(
        !log.contains(info.token.expose()),
        "the log holds the daemon token"
    );
}
