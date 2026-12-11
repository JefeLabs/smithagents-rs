//! The link's chat commands against the real `smithagentsd`, with
//! `crates/server/tests/bin/fake-claude` standing in for `claude`: a message
//! sent and its reply streamed, a message's mode, a second message during a
//! turn, and a reply stream dropped before it ends. The repository and the
//! agent are made by a second client, as `tests/link.rs` makes them. No
//! window is opened. The fake chat's record of each mode is checked here too.
//!
//! A failure message names a failure by its logged line, never by its
//! sentence, which can hold the daemon's words or a path.

mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::chat::FakeChat;
use common::{daemon_bin, fake_claude, init_repo, KillPidFile, TestHome};
use futures::StreamExt as _;
use smithagents_app::link::{ChatCommands, DaemonLink, LinkConfig, LinkError};
use smithagents_app::model::{Action, Connection};
use smithagents_client::{Client, ClientError, ReplyChunk, SpawnOptions};
use smithagents_core::agent::{AddSourceControl, Agent, ChatMessage, Role, TurnMode};
use smithagents_core::daemon::read_lockfile;
use smithagents_core::ids::AgentId;
use tokio::sync::mpsc::Receiver;

const WAIT: Duration = Duration::from_secs(30);

/// The transcript fake-claude prints for a chat turn.
const HELLO_FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../server/tests/fixtures/claude_stream_hello.jsonl"
);

/// The reply [`HELLO_FIXTURE`] streams and stores.
const HELLO_REPLY: &str = "Hi! How can I help you today?";

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

/// The value of `answer`; a failure panics with `what` and the failure's
/// logged line.
fn ok<T>(what: &str, answer: Result<T, LinkError>) -> T {
    answer.unwrap_or_else(|e| panic!("{what} failed: {}", e.logged()))
}

/// The link's configuration, with fake-claude printing [`HELLO_FIXTURE`] and
/// `extra` added to its environment.
fn config(home: &TestHome, extra: &[(&str, PathBuf)]) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        daemon_bin().to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    );
    let Some(spawn) = config.spawn_mut() else {
        panic!("a local link has no spawn options");
    };
    let mut env = vec![("FAKE_CLAUDE_FIXTURE".into(), HELLO_FIXTURE.into())];
    env.extend(extra.iter().map(|(k, v)| ((*k).into(), v.clone().into())));
    *spawn = SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
        ],
        env,
    };
    spawn.args.extend(common::no_agy_or_codex(home.path()));
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    config
}

/// Starts the link and waits until it is connected. The receiver is kept so
/// the link has somewhere to send what it loads.
async fn connected(home: &TestHome, extra: &[(&str, PathBuf)]) -> (DaemonLink, Receiver<Action>) {
    let (link, mut rx) = DaemonLink::start(config(home, extra))
        .unwrap_or_else(|e| panic!("the link did not start: {:?}", e.kind()));
    within("connected", async {
        while let Some(action) = rx.recv().await {
            if action == Action::ConnectionChanged(Connection::Connected) {
                return;
            }
        }
        panic!("the link closed before it connected");
    })
    .await;
    (link, rx)
}

/// An agent of a new repository, made by a second client.
async fn an_agent(home: &TestHome) -> Agent {
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let lockfile = read_lockfile(home.path())
        .unwrap_or_else(|e| panic!("the lockfile is unreadable: {:?}", e.kind()));
    let Some(info) = lockfile else {
        panic!("the daemon wrote no lockfile");
    };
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
    other
        .create_agent(repo.id)
        .await
        .unwrap_or_else(|e| panic!("the agent was not made: {}", LinkError::from(e).logged()))
}

/// Reads the agent's messages after `after` until `done` holds for them.
async fn messages_until(
    link: &DaemonLink,
    agent: AgentId,
    after: u64,
    done: impl Fn(&[ChatMessage]) -> bool,
) -> Vec<ChatMessage> {
    within("the stored messages", async {
        loop {
            let messages = ok("a read", link.messages(agent, after).await);
            if done(&messages) {
                return messages;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

fn roles_and_texts(messages: &[ChatMessage]) -> Vec<(Role, &str)> {
    messages.iter().map(|m| (m.role, m.text.as_str())).collect()
}

/// Whether `file` holds a pid.
fn holds_a_pid(file: &Path) -> bool {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| t.trim().parse::<i32>().ok())
        .is_some()
}

#[tokio::test]
async fn a_message_sent_through_the_link_streams_its_reply_and_is_stored() {
    let home = TestHome::new();
    let (link, _rx) = connected(&home, &[]).await;
    let agent = an_agent(&home).await;

    let chunks = ok(
        "the chat",
        within(
            "the chat to open",
            link.chat(agent.id, "hello".into(), TurnMode::Agent),
        )
        .await,
    );
    let items: Vec<_> = within("the reply", chunks.collect::<Vec<_>>()).await;
    let mut texts = String::new();
    for item in &items {
        if let Ok(ReplyChunk::Text(text)) = item {
            texts.push_str(text);
        }
    }
    assert_eq!(texts, HELLO_REPLY);
    assert!(
        matches!(items.last(), Some(Ok(ReplyChunk::Finish))),
        "the last item is not Finish"
    );

    let both = messages_until(&link, agent.id, 0, |m| m.len() == 2).await;
    assert_eq!(
        roles_and_texts(&both),
        [(Role::User, "hello"), (Role::Assistant, HELLO_REPLY)]
    );
    let first_seq = both[0].seq;
    let after_first = ok("a read", link.messages(agent.id, first_seq).await);
    assert_eq!(
        roles_and_texts(&after_first),
        [(Role::Assistant, HELLO_REPLY)]
    );
    let last = ok("a tail read", link.last_messages(agent.id, 1).await);
    assert_eq!(roles_and_texts(&last), [(Role::Assistant, HELLO_REPLY)]);
}

#[tokio::test]
async fn the_link_s_chat_sends_the_mode() {
    let home = TestHome::new();
    let (link, _rx) = connected(&home, &[]).await;
    let agent = an_agent(&home).await;

    let chunks = ok(
        "the chat",
        within(
            "the chat to open",
            link.chat(agent.id, "hi".into(), TurnMode::Ask),
        )
        .await,
    );
    within("the reply", chunks.collect::<Vec<_>>()).await;
    let both = messages_until(&link, agent.id, 0, |m| m.len() == 2).await;
    assert_eq!(both[0].role, Role::User);
    assert_eq!(
        both[0].mode,
        Some(TurnMode::Ask),
        "the stored message's mode"
    );
}

#[test]
fn the_fake_chat_records_each_message_s_mode() {
    let fake = FakeChat::new();
    let agent = AgentId::new();
    let _reply = fake.reply();
    drop(fake.chat(agent, "x".into(), TurnMode::Plan));
    assert_eq!(fake.sent_modes(), [TurnMode::Plan]);
    assert_eq!(fake.sent(), [(agent, "x".to_owned())]);
}

#[tokio::test]
async fn a_second_message_during_a_turn_is_turn_in_progress() {
    let home = TestHome::new();
    let pid_file = home.scratch().join("claude.pid");
    let _cleanup = KillPidFile(pid_file.clone());
    let (link, _rx) = connected(
        &home,
        &[
            ("FAKE_CLAUDE_SLEEP", "30".into()),
            ("FAKE_CLAUDE_PID_FILE", pid_file.clone()),
        ],
    )
    .await;
    let agent = an_agent(&home).await;

    let _open = ok(
        "the first chat",
        within(
            "the chat to open",
            link.chat(agent.id, "hello".into(), TurnMode::Agent),
        )
        .await,
    );
    // fake-claude runs (and sleeps), so the guard has a process to kill.
    within("fake-claude's pid", async {
        while !holds_a_pid(&pid_file) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    let second = within(
        "the second chat's answer",
        link.chat(agent.id, "again".into(), TurnMode::Agent),
    )
    .await;
    match second {
        Err(LinkError::Client(ClientError::Api { status, code, .. })) => {
            assert_eq!(status, 409);
            assert_eq!(code, "turn_in_progress");
        }
        Err(e) => panic!(
            "the second chat was refused for another reason: {}",
            e.logged()
        ),
        Ok(_) => panic!("the second chat was taken"),
    }
}

#[tokio::test]
async fn a_reply_stream_dropped_early_leaves_the_turn_to_finish() {
    let home = TestHome::new();
    let (link, _rx) = connected(&home, &[]).await;
    let agent = an_agent(&home).await;

    let chunks = ok(
        "the chat",
        within(
            "the chat to open",
            link.chat(agent.id, "hello".into(), TurnMode::Agent),
        )
        .await,
    );
    drop(chunks);

    let stored = messages_until(&link, agent.id, 0, |m| {
        m.iter().any(|m| m.role == Role::Assistant)
    })
    .await;
    assert!(
        stored
            .iter()
            .any(|m| m.role == Role::Assistant && m.text == HELLO_REPLY),
        "the turn did not finish with its reply"
    );
}
