//! What the link reads of the daemon's secrets overview (`GET /v1/secrets`:
//! where each declared secret and each variable of the agent's environment
//! points, and whether it resolves; never a value), and the commands the
//! Settings pane's Secrets section sends: the overview read again, Check
//! now, and a pointer set or removed.
//!
//! Everything of the overview is another party's text (for a Workspace on
//! another machine, that machine's daemon's): it is data in the model, and
//! no log line here holds any of it. A failure is logged by
//! [`logged_client_error`] alone.

use std::future::Future;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::{Client, ClientError};
use smithagents_core::secrets::{AgentVariable, PointerInput, SecretStatus, SecretsOverview};
use tokio::sync::mpsc;

use super::{logged_client_error, DaemonLink, LinkError};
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
/// and sends it (that read's failure is logged, and the edit's answer
/// stands); an edit that failed reads nothing.
impl SecretCommands for DaemonLink {
    fn refresh_secrets(&self) -> SecretAnswer<SecretsOverview> {
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let overview = c.secrets().await?;
                let _ = tx.send(Action::SecretsLoaded(overview.clone())).await;
                Ok(overview)
            })
            .boxed_local()
    }

    fn check_secrets(&self) -> SecretAnswer<SecretsOverview> {
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let overview = c.check_secrets(None).await?;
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
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let status = c.set_plugin_secret(&plugin_id, &key, &pointer).await?;
                send_overview_after_edit(&c, &tx).await;
                Ok(status)
            })
            .boxed_local()
    }

    fn remove_plugin_secret(&self, plugin_id: &str, key: &str) -> SecretAnswer<SecretStatus> {
        let (plugin_id, key) = (plugin_id.to_owned(), key.to_owned());
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let status = c.remove_plugin_secret(&plugin_id, &key).await?;
                send_overview_after_edit(&c, &tx).await;
                Ok(status)
            })
            .boxed_local()
    }

    fn set_agent_variable(&self, name: &str, pointer: PointerInput) -> SecretAnswer<AgentVariable> {
        let name = name.to_owned();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let variable = c.set_agent_variable(&name, &pointer).await?;
                send_overview_after_edit(&c, &tx).await;
                Ok(variable)
            })
            .boxed_local()
    }

    fn remove_agent_variable(&self, name: &str) -> SecretAnswer<()> {
        let name = name.to_owned();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                c.remove_agent_variable(&name).await?;
                send_overview_after_edit(&c, &tx).await;
                Ok(())
            })
            .boxed_local()
    }
}

/// After an edit that succeeded: the overview again, as
/// `Action::SecretsLoaded`. A read that fails is logged at debug by its
/// kind, and sends nothing.
async fn send_overview_after_edit(client: &Client, tx: &mpsc::Sender<Action>) {
    match client.secrets().await {
        Ok(overview) => {
            let _ = tx.send(Action::SecretsLoaded(overview)).await;
        }
        Err(e) => tracing::debug!(
            "cannot read the secrets overview after a change: {}",
            logged_client_error(&e)
        ),
    }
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

/// The read after a `secrets_updated` event: the overview again
/// (`Action::SecretsLoaded`). A read that fails is logged at debug by its
/// kind and answers nothing: what the model holds stays.
pub(super) async fn reread_overview(client: Client) -> Option<Action> {
    match client.secrets().await {
        Ok(overview) => Some(Action::SecretsLoaded(overview)),
        Err(e) => {
            tracing::debug!(
                "cannot read the secrets overview after a secrets event: {}",
                logged_client_error(&e)
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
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

    /// Captures this thread's log until the guard drops. Every test that
    /// reaches the warning listens for it: `tracing` records once, for every
    /// thread, whether anyone wants a log line, and a test reaching it with
    /// no subscriber could record "never" while another listens.
    fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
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
}
