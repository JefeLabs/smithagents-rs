//! The link's chat commands against the real `smithagentsd`, with
//! `crates/server/tests/bin/fake-claude` standing in for `claude`: a message
//! sent and its reply streamed, a message's mode, a second message during a
//! turn, and a reply stream dropped before it ends. The repository and the
//! agent are made by a second client, as `tests/link.rs` makes them. The
//! fake chat's record of each mode is checked here too.
//!
//! One test runs a headless shell on the link, through a stand-in that
//! answers its chats with the daemon's refusals of a mode: that one captures
//! the log, as `tests/chat_link_log.rs` does, with the process's one global
//! subscriber. No other test opens a window.
//!
//! A failure message names a failure by its logged line, never by its
//! sentence, which can hold the daemon's words or a path.

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::chat::FakeChat;
use common::page::until;
use common::remote::local_daemon;
use common::steps::frame;
use common::ui::{allow_link_threads, fake_connection, open_shell_options};
use common::{daemon_bin, fake_claude, init_repo, KillPidFile, TestHome};
use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::base::Root;
use gpui_kit::{Entity, TestAppContext, WindowHandle};
use smithagents_app::link::{ChatCommands, DaemonLink, LinkConfig, LinkError, ReplyChunks};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{ChatNotice, ChatsState};
use smithagents_app::tabs::SharedHost;
use smithagents_center_host::{CenterTabHost, RecordingHost};
use smithagents_client::{Client, ClientError, ReplyChunk, SpawnOptions};
use smithagents_core::agent::{
    AddSourceControl, Agent, ChatMessage, Role, TurnMode, MODE_UNAVAILABLE, MODE_UNSUPPORTED,
};
use smithagents_core::daemon::{lockfile_path, read_lockfile, DaemonInfo};
use smithagents_core::ids::AgentId;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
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
    connected_on(config(home, extra)).await
}

/// As [`connected`], for a link on `config`.
async fn connected_on(config: LinkConfig) -> (DaemonLink, Receiver<Action>) {
    let (link, mut rx) = DaemonLink::start(config)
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

/// Makes a capture the process's one global subscriber, at TRACE as the app
/// sets its own: it hears every line the app writes, on any thread.
fn capture_the_log() -> Captured {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    captured
}

/// A daemon's refusal of a chat: its status and the status's reason, its
/// code and its sentence.
#[derive(Clone, Copy)]
struct Refusal {
    status: u16,
    reason: &'static str,
    code: &'static str,
    sentence: &'static str,
}

impl Refusal {
    /// The refusal as the daemon answers it, its connection closing.
    fn answer(&self) -> String {
        let body = serde_json::json!({ "error": self.code, "message": self.sentence }).to_string();
        format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.status,
            self.reason,
            body.len()
        )
    }

    /// The app's log line of the refusal: its status and its code.
    fn logged(&self) -> String {
        format!("daemon answered {} {}", self.status, self.code)
    }
}

/// The daemon's refusals of a mode, as the daemon's own tests see them.
const REFUSALS: [Refusal; 2] = [
    Refusal {
        status: 400,
        reason: "Bad Request",
        code: "mode_unsupported",
        sentence: MODE_UNSUPPORTED,
    },
    Refusal {
        status: 409,
        reason: "Conflict",
        code: "mode_unavailable",
        sentence: MODE_UNAVAILABLE,
    },
];

/// The refusals a [`Refuser`] has left, in order.
type Refusals = Arc<Mutex<VecDeque<Refusal>>>;

/// The half of a carried connection that writes to the link.
type ToLink = Arc<tokio::sync::Mutex<OwnedWriteHalf>>;

/// A stand-in on 127.0.0.1 in front of a daemon: it carries each connection
/// to the daemon's port, but answers each chat request itself with the next
/// of its refusals, and the daemon never hears of that request. Nothing it
/// reads is printed: a request holds the daemon's token.
struct Refuser {
    port: u16,
}

impl Refuser {
    async fn start(to: u16, refusals: &[Refusal]) -> Refuser {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap_or_else(|e| panic!("could not listen: {e}"));
        let port = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("no address: {e}"))
            .port();
        let refusals: Refusals = Arc::new(Mutex::new(refusals.iter().copied().collect()));
        tokio::spawn(async move {
            while let Ok((local, _)) = listener.accept().await {
                tokio::spawn(carry_or_refuse(local, to, refusals.clone()));
            }
        });
        Refuser { port }
    }
}

/// Whether `bytes` begin a request to an agent's chat route.
fn is_a_chat(bytes: &[u8]) -> bool {
    let line = bytes.split(|b| *b == b'\n').next().unwrap_or_default();
    line.starts_with(b"POST /v1/agents/") && line.ends_with(b"/chat HTTP/1.1\r")
}

/// Carries `local` to the daemon's port `to` both ways, but for a chat
/// request, which [`up`] refuses.
async fn carry_or_refuse(local: TcpStream, to: u16, refusals: Refusals) {
    let Ok(upstream) = TcpStream::connect(("127.0.0.1", to)).await else {
        return;
    };
    let (from_link, to_link) = local.into_split();
    let (from_daemon, to_daemon) = upstream.into_split();
    let to_link: ToLink = Arc::new(tokio::sync::Mutex::new(to_link));
    tokio::join!(
        up(from_link, to_daemon, to_link.clone(), refusals),
        down(from_daemon, to_link),
    );
}

/// What the link sends, carried to the daemon; but a chat request, while a
/// refusal is left, is answered with it. Then the rest of the request is read
/// to its end (a socket closed with bytes unread is reset) and both ends
/// close.
async fn up(
    mut from_link: OwnedReadHalf,
    mut to_daemon: OwnedWriteHalf,
    to_link: ToLink,
    refusals: Refusals,
) {
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n @ 1..) = from_link.read(&mut buf).await {
        let refusal = if is_a_chat(&buf[..n]) {
            refusals.lock().ok().and_then(|mut left| left.pop_front())
        } else {
            None
        };
        if let Some(refusal) = refusal {
            let mut to_link = to_link.lock().await;
            let _ = to_link.write_all(refusal.answer().as_bytes()).await;
            let _ = to_link.shutdown().await;
            drop(to_link);
            while let Ok(1..) = from_link.read(&mut buf).await {}
            break;
        }
        if to_daemon.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
    let _ = to_daemon.shutdown().await;
}

/// What the daemon answers, carried to the link.
async fn down(mut from_daemon: OwnedReadHalf, to_link: ToLink) {
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n @ 1..) = from_daemon.read(&mut buf).await {
        if to_link.lock().await.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
    let _ = to_link.lock().await.shutdown().await;
}

/// A config for a link that reaches the daemon `runs` started through
/// `refuser`: its home holds the daemon's lock and a lockfile that names the
/// stand-in, as in `tests/link_programs_daemon.rs`.
fn config_through(refuser: &Refuser, info: &DaemonInfo, runs: &TestHome) -> (TestHome, LinkConfig) {
    let home = TestHome::new();
    let lockfile = lockfile_path(home.path());
    let run = lockfile
        .parent()
        .unwrap_or_else(|| panic!("a lockfile has a folder"))
        .to_owned();
    std::fs::create_dir_all(&run).unwrap_or_else(|e| panic!("could not make the run folder: {e}"));
    std::fs::hard_link(
        runs.path().join("run").join("daemon.lock"),
        run.join("daemon.lock"),
    )
    .unwrap_or_else(|e| panic!("could not link the daemon's lock: {e}"));
    let through = DaemonInfo {
        port: refuser.port,
        ..info.clone()
    };
    let text = serde_json::to_string(&through).unwrap_or_else(|e| panic!("the lockfile: {e}"));
    std::fs::write(&lockfile, text).unwrap_or_else(|e| panic!("could not write the lockfile: {e}"));
    let cfg = config(&home, &[]);
    (home, cfg)
}

/// The link as a shell's chat commands, until [`StopsTheLink`] stops it.
#[derive(Clone)]
struct Stoppable(Rc<RefCell<Option<DaemonLink>>>);

impl Stoppable {
    fn ask<T: 'static>(
        &self,
        ask: impl FnOnce(&DaemonLink) -> LocalBoxFuture<'static, Result<T, LinkError>>,
    ) -> LocalBoxFuture<'static, Result<T, LinkError>> {
        match self.0.borrow().as_ref() {
            Some(link) => ask(link),
            None => async { Err(LinkError::Stopped) }.boxed_local(),
        }
    }
}

impl ChatCommands for Stoppable {
    fn messages(
        &self,
        agent: AgentId,
        after_seq: u64,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>> {
        self.ask(|link| link.messages(agent, after_seq))
    }

    fn last_messages(
        &self,
        agent: AgentId,
        keep: usize,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>> {
        self.ask(|link| link.last_messages(agent, keep))
    }

    fn chat(
        &self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
    ) -> LocalBoxFuture<'static, Result<ReplyChunks, LinkError>> {
        self.ask(|link| link.chat(agent, text, mode))
    }
}

/// Stops the link when dropped, before the homes of the test go: a link left
/// running would start a daemon of its own once the test's daemon stops.
struct StopsTheLink(Stoppable);

impl Drop for StopsTheLink {
    fn drop(&mut self) {
        let link = self.0 .0.borrow_mut().take();
        if let Some(link) = link {
            link.shutdown();
        }
    }
}

/// A shell on a model seeded connected with `agent`, its chats through
/// `link`, and `agent`'s tab open; and its chats domain.
fn shell_on(
    cx: &mut TestAppContext,
    agent: &Agent,
    link: Stoppable,
) -> (WindowHandle<Root>, Entity<ChatsState>) {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![agent.clone()],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let host = SharedHost::new(RecordingHost::default());
    let options = ShellOptions {
        model,
        tab_host: Some(Box::new(move |_: &mut gpui_kit::App| {
            Box::new(host) as Box<dyn CenterTabHost>
        })),
        connection_info: Some(fake_connection()),
        chat_commands: Some(Rc::new(link)),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(Action::OpenTab(agent.id), cx)
    });
    frame(cx, window);
    let chats = shell.read_with(cx, |shell, _| shell.services().chats.clone());
    (window, chats)
}

/// Whether a turn of `agent`'s chat runs: its sent text shown, or its reply.
fn turn_runs(cx: &mut TestAppContext, chats: &Entity<ChatsState>, agent: AgentId) -> bool {
    chats.read_with(cx, |chats, _| {
        chats
            .transcript(agent)
            .is_some_and(|t| t.pending_text().is_some() || t.live_text().is_some())
    })
}

/// The daemon's refusals of a mode, through the link: each is the daemon's
/// sentence in the chat and leaves no turn, and the app's log has each
/// refusal's status and code, never its sentence.
#[gpui_kit::test]
fn a_mode_the_daemon_refuses_is_its_sentence_in_the_chat(cx: &mut TestAppContext) {
    let captured = capture_the_log();
    allow_link_threads(cx);
    let rt = tokio::runtime::Runtime::new().unwrap_or_else(|e| panic!("no runtime: {e}"));
    let runs = TestHome::new();
    let info = rt.block_on(local_daemon(&runs));
    let agent = rt.block_on(an_agent(&runs));
    let refuser = rt.block_on(Refuser::start(info.port, &REFUSALS));
    let (_home, cfg) = config_through(&refuser, &info, &runs);
    let (link, mut rx) = rt.block_on(connected_on(cfg));
    rt.spawn(async move { while rx.recv().await.is_some() {} });
    let link = Stoppable(Rc::new(RefCell::new(Some(link))));
    let _stops = StopsTheLink(link.clone());
    let (window, chats) = shell_on(cx, &agent, link);
    until(cx, "the chat's first read", |cx| {
        chats.read_with(cx, |chats, _| chats.ready(agent.id))
    });

    for (refusal, mode) in REFUSALS.iter().zip([TurnMode::Plan, TurnMode::Ask]) {
        let sent = chats.update(cx, |chats, cx| {
            chats.send_as(agent.id, "hi".to_owned(), mode, cx)
        });
        assert!(sent, "the message met by {} was not sent", refusal.code);
        frame(cx, window);
        until(cx, "the refusal", |cx| !turn_runs(cx, &chats, agent.id));
        let notice = chats.read_with(cx, |chats, _| chats.notice(agent.id).cloned());
        assert!(
            matches!(&notice, Some(ChatNotice::Daemon(said)) if said == refusal.sentence),
            "the notice of {} is not its sentence",
            refusal.code
        );
    }

    let log = captured.text();
    for refusal in REFUSALS {
        assert!(
            log.contains(&refusal.logged()),
            "the log has no line of {}",
            refusal.code
        );
        assert!(
            !log.contains(refusal.sentence),
            "the log holds the sentence of {}",
            refusal.code
        );
    }
}
