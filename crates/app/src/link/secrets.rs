//! What the link reads of the daemon's secrets overview (`GET /v1/secrets`:
//! where each declared secret and each variable of the agent's environment
//! points, and whether it resolves; never a value), and the commands the
//! Settings pane's Secrets section sends: the overview read again, Check
//! now, and a pointer set or removed.
//!
//! Everything of the overview is another party's text (for a runtime on
//! another machine, that machine's daemon's): it is data in the model, and
//! no log line here holds any of it. A failure is logged by
//! [`logged_client_error`] alone.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::{Client, ClientError};
use smithagents_core::secrets::{AgentVariable, PointerInput, SecretStatus, SecretsOverview};
use tokio::sync::mpsc;

use super::{logged_client_error, DaemonLink, LinkError, LIMITS_READ_TIMEOUT};
use crate::model::Action;

/// The answer of a secrets command. The model learns of the overview through
/// `Action::SecretsLoaded`, which the link sends itself (a fake leaves that
/// to the test).
pub type SecretAnswer<T> = LocalBoxFuture<'static, Result<T, LinkError>>;

/// The commands the Settings pane's Secrets section sends to the daemon.
/// [`DaemonLink`] is the production implementation; headless tests inject a
/// fake through `ShellOptions::secret_commands`. None of them sends or
/// answers a secret's value: a pointer names a variable or a provider's
/// reference. The futures are `'static` and need not be `Send`, as for
/// [`AgentCommands`](super::AgentCommands).
pub trait SecretCommands {
    /// Reads the overview again (the section came into view).
    fn refresh_secrets(&self) -> SecretAnswer<SecretsOverview>;
    /// Check now: everything (`check_secrets(None)`).
    fn check_secrets(&self) -> SecretAnswer<SecretsOverview>;
    /// Points the plugin's secret `key` at `pointer`.
    fn set_plugin_secret(
        &self,
        plugin_id: &str,
        key: &str,
        pointer: PointerInput,
    ) -> SecretAnswer<SecretStatus>;
    /// Removes the plugin's entry for `key`.
    fn remove_plugin_secret(&self, plugin_id: &str, key: &str) -> SecretAnswer<SecretStatus>;
    /// Adds the agent's variable `name`, or points it elsewhere.
    fn set_agent_variable(&self, name: &str, pointer: PointerInput) -> SecretAnswer<AgentVariable>;
    /// Removes the agent's variable `name`.
    fn remove_agent_variable(&self, name: &str) -> SecretAnswer<()>;
}

/// Each command runs on the link's runtime and sends the overview from
/// there, so it is not lost when the caller drops the future: a read or a
/// check sends its answer; an edit that succeeded reads the overview again
/// within `LIMITS_READ_TIMEOUT` and sends it (see `edited`); an edit that
/// failed reads nothing.
impl SecretCommands for DaemonLink {
    fn refresh_secrets(&self) -> SecretAnswer<SecretsOverview> {
        let known = self.cmd.secrets_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let overview = c.secrets().await?;
                known.store(true, Ordering::Release);
                let _ = tx.send(Action::SecretsLoaded(overview.clone())).await;
                Ok(overview)
            })
            .boxed_local()
    }

    fn check_secrets(&self) -> SecretAnswer<SecretsOverview> {
        let known = self.cmd.secrets_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let overview = c.check_secrets(None).await?;
                known.store(true, Ordering::Release);
                let _ = tx.send(Action::SecretsLoaded(overview.clone())).await;
                Ok(overview)
            })
            .boxed_local()
    }

    fn set_plugin_secret(
        &self,
        plugin_id: &str,
        key: &str,
        pointer: PointerInput,
    ) -> SecretAnswer<SecretStatus> {
        let (plugin_id, key) = (plugin_id.to_owned(), key.to_owned());
        let known = self.cmd.secrets_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let edit = c.set_plugin_secret(&plugin_id, &key, &pointer);
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }

    fn remove_plugin_secret(&self, plugin_id: &str, key: &str) -> SecretAnswer<SecretStatus> {
        let (plugin_id, key) = (plugin_id.to_owned(), key.to_owned());
        let known = self.cmd.secrets_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let edit = c.remove_plugin_secret(&plugin_id, &key);
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }

    fn set_agent_variable(&self, name: &str, pointer: PointerInput) -> SecretAnswer<AgentVariable> {
        let name = name.to_owned();
        let known = self.cmd.secrets_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let edit = c.set_agent_variable(&name, &pointer);
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }

    fn remove_agent_variable(&self, name: &str) -> SecretAnswer<()> {
        let name = name.to_owned();
        let known = self.cmd.secrets_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let edit = c.remove_agent_variable(&name);
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }
}

/// What an edit answers: `edit`'s own answer. When it succeeded, the
/// overview is read again within `limit` and sent as
/// `Action::SecretsLoaded` first. A read that fails or does not answer in
/// time is logged once at debug, by its kind, and sends nothing: the edit's
/// success stands, and the next `secrets_updated` event, or the section
/// coming into view, brings the overview. An edit that failed reads
/// nothing.
async fn edited<T>(
    client: &Client,
    tx: &mpsc::Sender<Action>,
    limit: Duration,
    edit: impl Future<Output = Result<T, ClientError>>,
    known: &AtomicBool,
) -> Result<T, LinkError> {
    let answer = edit.await?;
    match tokio::time::timeout(limit, client.secrets()).await {
        Ok(Ok(overview)) => {
            known.store(true, Ordering::Release);
            let _ = tx.send(Action::SecretsLoaded(overview)).await;
        }
        Ok(Err(e)) => tracing::debug!(
            "cannot read the secrets overview after a change: {}",
            logged_client_error(&e)
        ),
        Err(_) => tracing::debug!("the secrets overview did not come in {limit:?} after a change"),
    }
    Ok(answer)
}

/// What the overview read at connect sends: `Action::SecretsLoaded`. The
/// connect does not depend on it: a read that fails or does not answer
/// within `limit` is logged once, by its kind, and is
/// `Action::SecretsUnknown`, so the UI drops what it kept from an earlier
/// connection (a daemon that restarted since may point elsewhere), and the
/// link connects without it. A daemon without the route (one older than
/// this app) is such a failure.
pub(super) async fn overview_at_connect(
    limit: Duration,
    read: impl Future<Output = Result<SecretsOverview, ClientError>>,
) -> Action {
    let failure = match tokio::time::timeout(limit, read).await {
        Ok(Ok(overview)) => return Action::SecretsLoaded(overview),
        Ok(Err(e)) => logged_client_error(&e),
        Err(_) => format!("no answer in {limit:?}"),
    };
    tracing::warn!("cannot read the secrets overview at connect, connecting without it: {failure}");
    Action::SecretsUnknown
}

/// The read after a `secrets_updated` event, and after each read of the
/// limits status while the overview is not known (the connect's read
/// failed): the overview again (`Action::SecretsLoaded`). A read that fails
/// is logged at debug by its kind and answers nothing: what the model holds
/// stays.
pub(super) async fn reread_overview(client: Client) -> Option<Action> {
    match client.secrets().await {
        Ok(overview) => Some(Action::SecretsLoaded(overview)),
        Err(e) => {
            tracing::debug!(
                "cannot read the secrets overview again: {}",
                logged_client_error(&e)
            );
            None
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// Log lines written while a test runs.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        /// Every line logged since the last call.
        fn take(&self) -> Vec<String> {
            let bytes = std::mem::take(&mut *self.0.lock().unwrap());
            String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::to_owned)
                .collect()
        }
    }

    /// Captures this thread's whole log, at TRACE, until the guard drops.
    /// Every test that reaches a line listens for it: `tracing` records
    /// once, for every thread, whether anyone wants a log line, and a test
    /// reaching it with no subscriber could record "never" while another
    /// listens.
    fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        (captured, tracing::subscriber::set_default(subscriber))
    }

    /// An overview with one variable of the agent's environment.
    fn overview() -> SecretsOverview {
        serde_json::from_value(serde_json::json!({
            "file": {"state": "ok", "message": null},
            "providers": [],
            "plugins": [],
            "agent_env": [{
                "name": "A1_UNIT_ONE",
                "origin": {"kind": "env", "name": "SMITHAGENTS_SECRET_A1_UNIT_ONE"},
                "state": "unchecked",
                "message": null,
                "checked_at": null,
                "warning": null
            }],
            "unused": []
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_read_that_fails_at_connect_drops_the_overview_with_one_warning_by_its_code() {
        let (log, _guard) = capture();
        let limit = Duration::from_millis(20);

        // Refused: the daemon's message is never logged.
        let refused = async {
            Err(ClientError::Api {
                status: 500,
                code: "internal".into(),
                message: "A1_PASTED_5ecret".into(),
            })
        };
        assert_eq!(
            overview_at_connect(limit, refused).await,
            Action::SecretsUnknown
        );
        let lines = log.take();
        let warnings: Vec<&String> = lines.iter().filter(|l| l.contains("WARN")).collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("daemon answered 500 internal"),
            "{warnings:?}"
        );
        assert!(
            lines.iter().all(|l| !l.contains("5ecret")),
            "a message logged"
        );

        // Silent: given up on after the limit.
        let silent = overview_at_connect(limit, std::future::pending());
        let action = tokio::time::timeout(Duration::from_secs(10), silent)
            .await
            .expect("the read is given up on after its limit");
        assert_eq!(action, Action::SecretsUnknown);
        let warnings: Vec<String> = log
            .take()
            .into_iter()
            .filter(|l| l.contains("WARN"))
            .collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("no answer in 20ms"), "{warnings:?}");

        // Answered: the overview, and nothing logged.
        let answered = overview_at_connect(limit, async { Ok(overview()) }).await;
        assert_eq!(answered, Action::SecretsLoaded(overview()));
        let warnings: Vec<String> = log
            .take()
            .into_iter()
            .filter(|l| l.contains("WARN"))
            .collect();
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// How the stand-in daemon answers one request.
    #[derive(Clone, Copy)]
    pub(in crate::link) enum Answer {
        /// At once, with this status and JSON body.
        Now(u16, &'static str),
        /// Never: the connection is held until the client lets it go.
        Never,
    }

    /// A stand-in daemon on a loopback port, answering each request as
    /// `answer` says from its method and path. Returns a client of it, a
    /// receiver told each time the client closes a connection whose request
    /// was never answered, and the stand-in's task.
    pub(in crate::link) async fn stand_in(
        answer: fn(&str, &str) -> Answer,
    ) -> (
        Client,
        mpsc::UnboundedReceiver<()>,
        tokio::task::JoinHandle<()>,
    ) {
        use smithagents_core::daemon::{DaemonInfo, DaemonToken};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (closed_tx, closed) = mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, answer, closed_tx.clone()));
            }
        });
        let info = DaemonInfo {
            pid: 0,
            port,
            token: DaemonToken::new("a1-stand-in-token"),
            version: "0.0.0".into(),
            tls: None,
        };
        (Client::new(&info), closed, server)
    }

    /// Serves the requests of one connection, one after another.
    async fn serve(
        mut socket: tokio::net::TcpStream,
        answer: fn(&str, &str) -> Answer,
        closed: mpsc::UnboundedSender<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let head_end = loop {
                if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at + 4;
                }
                match socket.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                }
            };
            let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
            let length = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while buffer.len() < head_end + length {
                match socket.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                }
            }
            buffer.drain(..head_end + length);
            let mut words = head.split_whitespace();
            let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            match answer(method, path) {
                Answer::Now(status, body) => {
                    let response = format!(
                        "HTTP/1.1 {status} Stand-in\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    if socket.write_all(response.as_bytes()).await.is_err() {
                        return;
                    }
                }
                Answer::Never => {
                    while matches!(socket.read(&mut chunk).await, Ok(n) if n > 0) {}
                    let _ = closed.send(());
                    return;
                }
            }
        }
    }

    /// The variable `A1_STAND_IN` as a set answers it.
    pub(in crate::link) const STAND_IN_VARIABLE: &str = r#"{"name": "A1_STAND_IN",
        "origin": {"kind": "env", "name": "SMITHAGENTS_SECRET_A1_STAND_IN"},
        "state": "ok", "message": null, "checked_at": null, "warning": null}"#;

    pub(in crate::link) const NO_ROUTE: &str =
        r#"{"error": "not_found", "message": "no such route"}"#;

    fn stand_in_pointer() -> PointerInput {
        PointerInput::Env {
            name: "SMITHAGENTS_SECRET_A1_STAND_IN".into(),
        }
    }

    #[tokio::test]
    async fn an_edit_whose_overview_never_comes_answers_its_success_within_the_limit() {
        let (log, _guard) = capture();
        let (client, mut closed, server) = stand_in(|method, path| match (method, path) {
            ("PUT", "/v1/secrets/agent-env/A1_STAND_IN") => Answer::Now(200, STAND_IN_VARIABLE),
            ("GET", "/v1/secrets") => Answer::Never,
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let (tx, mut rx) = mpsc::channel(4);
        let limit = Duration::from_millis(100);
        let pointer = stand_in_pointer();
        let start = std::time::Instant::now();
        let known = AtomicBool::new(false);
        let edit = edited(
            &client,
            &tx,
            limit,
            client.set_agent_variable("A1_STAND_IN", &pointer),
            &known,
        );
        let answer = tokio::time::timeout(Duration::from_secs(10), edit)
            .await
            .expect("the edit answers");
        let took = start.elapsed();

        // The edit's success, once the read's limit has passed, and no
        // overview for that read.
        let variable = answer.expect("the edit's success stands");
        assert_eq!(variable.name, "A1_STAND_IN");
        assert!(
            took >= limit && took < limit + Duration::from_secs(1),
            "{took:?}"
        );
        assert!(rx.try_recv().is_err(), "an overview was sent");
        let lines = log.take();
        let said: Vec<&String> = lines
            .iter()
            .filter(|l| l.contains("secrets overview"))
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].contains("DEBUG") && said[0].contains("did not come in 100ms"),
            "{said:?}"
        );

        // Nothing is left waiting: the client lets the read's connection
        // go, and the stand-in stops.
        tokio::time::timeout(Duration::from_secs(10), closed.recv())
            .await
            .expect("the read's connection is closed")
            .expect("the stand-in tells");
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[tokio::test]
    async fn a_failed_read_again_logs_neither_a_name_nor_a_reason() {
        let (log, _guard) = capture();
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("PUT", "/v1/secrets/agent-env/A1_STAND_IN") => Answer::Now(200, STAND_IN_VARIABLE),
            ("GET", "/v1/secrets") => Answer::Now(
                409,
                r#"{"error": "secrets_file_unusable",
                    "message": "secrets.toml cannot be used: agent_env.A1_LOGGED_NAME: an a1 made-up reason"}"#,
            ),
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;

        // The read after a secrets event, or after a tick while the
        // overview is not known.
        assert_eq!(reread_overview(client.clone()).await, None);
        // The read after an edit: the edit's success stands.
        let (tx, mut rx) = mpsc::channel(4);
        let pointer = stand_in_pointer();
        let known = AtomicBool::new(false);
        let edit = edited(
            &client,
            &tx,
            Duration::from_secs(10),
            client.set_agent_variable("A1_STAND_IN", &pointer),
            &known,
        );
        assert_eq!(edit.await.unwrap().name, "A1_STAND_IN");
        assert!(rx.try_recv().is_err(), "an overview was sent");
        server.abort();

        let lines = log.take();
        for after in ["overview again", "after a change"] {
            assert!(
                lines.iter().any(|l| l.contains("DEBUG")
                    && l.contains(after)
                    && l.contains("daemon answered 409 secrets_file_unusable")),
                "no line {after}"
            );
        }
        // Not printed on failure: it is what is searched.
        for held in ["A1_LOGGED_NAME", "made-up reason"] {
            assert!(
                lines.iter().all(|l| !l.contains(held)),
                "the log holds {held}"
            );
        }
    }
}
