//! What the chats domain logs: kinds and codes, never a message's text, a
//! reply's chunk, an error chunk's text or a refusal's sentence. A message is
//! sent and its reply streamed, then a second message is refused, on a
//! headless shell with `FakeChat` standing in for the daemon's chat; each
//! text is a canary. No daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own. No failure message here prints the log: it is what is searched.

mod common;

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::Utc;
use common::chat::{message, FakeChat};
use common::steps::frame;
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::TestAppContext;
use smithagents_app::link::LinkError;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::tabs::SharedHost;
use smithagents_center_host::{CenterTabHost, RecordingHost};
use smithagents_client::{ClientError, ReplyChunk};
use smithagents_core::agent::Role;
use smithagents_core::event::{Event, EventKind};

const SENT: &str = "CANARY-CHAT-SENT-TEXT";
const REPLY: &str = "CANARY-CHAT-REPLY-CHUNK";
const ERROR: &str = "CANARY-CHAT-ERROR-CHUNK";
const REFUSAL: &str = "CANARY-CHAT-REFUSAL-SENTENCE";
const STORED: &str = "CANARY-CHAT-STORED-MESSAGE";
const NAME: &str = "CANARY-CHAT-AGENT-NAME";

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[gpui_kit::test]
fn the_chat_logs_kinds_and_codes_and_no_text(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));

    let earth = agent(NAME);
    let fake = FakeChat::new();
    fake.store(earth.id, vec![message(earth.id, 1, Role::User, STORED)]);
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![earth.clone()],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::OpenTab(earth.id));
    let host = SharedHost::new(RecordingHost::default());
    let options = ShellOptions {
        model,
        tab_host: Some(Box::new(move |_: &mut gpui_kit::App| {
            Box::new(host) as Box<dyn CenterTabHost>
        })),
        connection_info: Some(fake_connection()),
        chat_commands: Some(fake.clone()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let chats = shell.read_with(cx, |shell, _| shell.services().chats.clone());
    frame(cx, window);

    // Each send's kind is searched for below, so a send that did not go
    // fails the test there.
    let tx = fake.reply();
    chats.update(cx, |chats, cx| chats.send(earth.id, SENT.to_owned(), cx));
    frame(cx, window);
    let stored_reply = message(earth.id, 3, Role::Assistant, REPLY);
    fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, STORED),
            message(earth.id, 2, Role::User, SENT),
            stored_reply.clone(),
        ],
    );
    // The stored reply comes by its event as well as by the read.
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    state.update(cx, |state, cx| {
        state.dispatch(
            Action::Event(Event {
                seq: 2,
                at: Utc::now(),
                kind: EventKind::MessageAppended(stored_reply),
            }),
            cx,
        );
    });
    for chunk in [
        ReplyChunk::Text(REPLY.to_owned()),
        ReplyChunk::Error(ERROR.to_owned()),
        ReplyChunk::Finish,
    ] {
        assert!(
            tx.unbounded_send(Ok(chunk)).is_ok(),
            "the reply's reader is gone"
        );
    }
    frame(cx, window);

    fake.refuse(LinkError::Client(ClientError::Api {
        status: 409,
        code: "turn_in_progress".to_owned(),
        message: REFUSAL.to_owned(),
    }));
    chats.update(cx, |chats, cx| chats.send(earth.id, SENT.to_owned(), cx));
    frame(cx, window);

    let log = captured.text();
    assert!(!log.is_empty(), "the capture heard nothing");
    for (canary, what) in [
        (SENT, "the sent text"),
        (REPLY, "a reply's chunk"),
        (ERROR, "an error chunk's text"),
        (REFUSAL, "a refusal's sentence"),
        (STORED, "a stored message"),
        (NAME, "an agent's name"),
    ] {
        assert!(!log.contains(canary), "the log holds {what}");
    }
    assert!(
        log.contains(r#"kind="refused""#),
        "the refusal's kind is not logged"
    );
    assert!(
        log.contains(r#"kind="ended""#),
        "the reply's end is not logged"
    );
}
