//! What the link reads of the daemon's plugins and their tools, and the
//! commands a tool's view sends: a page of a resource's records, a field's
//! values for a filter's menu, and a tool's icon file.

use std::future::Future;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::{Client, ClientError, PluginItemsParams};
use smithagents_core::plugin::{ItemsPage, PluginStatus, ToolInfo, ValuesPage};

use super::{DaemonLink, LinkError, LIMITS_READ_TIMEOUT};
use crate::model::Action;

/// How long the read of the plugins, or of the tools, at connect may take
/// before it counts as failed: the limit of the reads while connected. The
/// daemon may check a plugin's commands to answer (`<command> --version`, up
/// to 10 s), and the connect must not wait for that.
const READ_TIMEOUT: Duration = LIMITS_READ_TIMEOUT;

/// Why a read of the plugins or the tools at connect gave nothing.
#[derive(Debug, thiserror::Error)]
pub(super) enum ReadFailed {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("no answer in {0:?}")]
    TimedOut(Duration),
}

/// The commands a tool's view sends to the daemon. [`DaemonLink`] is the
/// production implementation; headless tests inject a fake through
/// `ShellOptions::tool_commands`. They only read: the model learns nothing
/// from them, and the futures are `'static` and need not be `Send`, as for
/// [`AgentCommands`](super::AgentCommands).
pub trait ToolCommands {
    /// One page of `resource`'s records, as `params` asks.
    fn plugin_items(
        &self,
        plugin: &str,
        resource: &str,
        params: PluginItemsParams,
    ) -> LocalBoxFuture<'static, Result<ItemsPage, LinkError>>;
    /// The distinct values of `resource`'s `field`, for a filter's menu.
    fn plugin_values(
        &self,
        plugin: &str,
        resource: &str,
        field: &str,
    ) -> LocalBoxFuture<'static, Result<ValuesPage, LinkError>>;
    /// The bytes and version of the icon file the tool shows. The app does
    /// not call it yet: it draws no icon file (decision 14 of
    /// `docs/superpowers/plans/2026-11-29-plugin-tools-in-the-app.md`).
    fn tool_icon(
        &self,
        plugin: &str,
        tool: &str,
    ) -> LocalBoxFuture<'static, Result<(Vec<u8>, String), LinkError>>;
}

impl ToolCommands for DaemonLink {
    fn plugin_items(
        &self,
        plugin: &str,
        resource: &str,
        params: PluginItemsParams,
    ) -> LocalBoxFuture<'static, Result<ItemsPage, LinkError>> {
        let (plugin, resource) = (plugin.to_owned(), resource.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.plugin_items(&plugin, &resource, &params).await?) })
            .boxed_local()
    }

    fn plugin_values(
        &self,
        plugin: &str,
        resource: &str,
        field: &str,
    ) -> LocalBoxFuture<'static, Result<ValuesPage, LinkError>> {
        let (plugin, resource, field) = (plugin.to_owned(), resource.to_owned(), field.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.plugin_values(&plugin, &resource, &field).await?) })
            .boxed_local()
    }

    fn tool_icon(
        &self,
        plugin: &str,
        tool: &str,
    ) -> LocalBoxFuture<'static, Result<(Vec<u8>, String), LinkError>> {
        let (plugin, tool) = (plugin.to_owned(), tool.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.tool_icon(&plugin, &tool).await?) })
            .boxed_local()
    }
}

/// Reads the plugins with `plugins`, then the tools with `tools`, each
/// within [`READ_TIMEOUT`], for the connect to send
/// ([`plugins_at_connect`]). The tools are not asked for once the plugins
/// did not come: the answer is `Action::PluginsUnknown` either way.
pub(super) async fn read_at_connect(
    plugins: impl Future<Output = Result<Vec<PluginStatus>, ClientError>>,
    tools: impl Future<Output = Result<Vec<ToolInfo>, ClientError>>,
) -> Action {
    let plugins = within_limit(plugins).await;
    if plugins.is_err() {
        return plugins_at_connect(plugins, Ok(Vec::new()));
    }
    plugins_at_connect(plugins, within_limit(tools).await)
}

/// `read`'s answer, or [`ReadFailed::TimedOut`] once [`READ_TIMEOUT`] has
/// passed.
async fn within_limit<T>(
    read: impl Future<Output = Result<T, ClientError>>,
) -> Result<T, ReadFailed> {
    match tokio::time::timeout(READ_TIMEOUT, read).await {
        Ok(answer) => Ok(answer?),
        Err(_) => Err(ReadFailed::TimedOut(READ_TIMEOUT)),
    }
}

/// What the plugins and tools read at connect send: `Action::PluginsLoaded`
/// when both were read. The connect does not depend on them: when either
/// read failed or did not answer in time, this is logged once and is
/// `Action::PluginsUnknown`, so the UI drops what it kept from an earlier
/// connection (a daemon that restarted since may have other plugins), and
/// the link connects without them.
pub(super) fn plugins_at_connect(
    plugins: Result<Vec<PluginStatus>, ReadFailed>,
    tools: Result<Vec<ToolInfo>, ReadFailed>,
) -> Action {
    match (plugins, tools) {
        (Ok(plugins), Ok(tools)) => Action::PluginsLoaded { plugins, tools },
        (Err(e), _) | (_, Err(e)) => {
            tracing::warn!(
                "cannot read the plugins or their tools at connect, connecting without them: {e}"
            );
            Action::PluginsUnknown
        }
    }
}

/// The read after a `plugin_updated` event: the tools again
/// (`Action::ToolsLoaded`) while the plugins are `known`, else the plugins
/// and the tools (`Action::PluginsLoaded`). A read that fails is logged and
/// answers nothing: what the model holds stays.
pub(super) async fn reread(client: Client, known: bool) -> Option<Action> {
    let read = async {
        if known {
            return Ok(Action::ToolsLoaded(client.tools().await?));
        }
        let plugins = client.plugins().await?;
        let tools = client.tools().await?;
        Ok::<_, ClientError>(Action::PluginsLoaded { plugins, tools })
    };
    match read.await {
        Ok(action) => Some(action),
        Err(e) => {
            tracing::debug!("cannot read the tools after a plugin event: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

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
        /// The warnings logged since the last call.
        fn take_warnings(&self) -> Vec<String> {
            let bytes = std::mem::take(&mut *self.0.lock().unwrap());
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter(|line| line.contains("WARN"))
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

    fn refused() -> ReadFailed {
        ReadFailed::Client(ClientError::Api {
            status: 500,
            code: "internal".into(),
            message: "the store failed".into(),
        })
    }

    fn short(action: &Action) -> String {
        match action {
            Action::PluginsLoaded { plugins, tools } => {
                format!("plugins {}, tools {}", plugins.len(), tools.len())
            }
            Action::PluginsUnknown => "unknown".to_owned(),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn either_read_failing_at_connect_sends_unknown_with_one_warning() {
        let (log, _guard) = capture();
        let cases = [
            (Err(refused()), Ok(Vec::new()), "unknown"),
            (Ok(Vec::new()), Err(refused()), "unknown"),
            (
                Err(ReadFailed::TimedOut(READ_TIMEOUT)),
                Err(refused()),
                "unknown",
            ),
            (Ok(Vec::new()), Ok(Vec::new()), "plugins 0, tools 0"),
        ];
        for (i, (plugins, tools, expected)) in cases.into_iter().enumerate() {
            let action = plugins_at_connect(plugins, tools);
            assert_eq!(short(&action), expected, "case {i}");
            let warnings = log.take_warnings();
            let wanted = usize::from(expected == "unknown");
            assert_eq!(warnings.len(), wanted, "case {i}: {warnings:?}");
        }
    }

    #[tokio::test]
    async fn a_read_that_does_not_answer_at_connect_counts_as_failed() {
        let (log, _guard) = capture();
        let polled = Cell::new(false);
        let unread = async {
            polled.set(true);
            Ok(Vec::new())
        };
        let plugins_hang = async {
            let start = Instant::now();
            let action = read_at_connect(std::future::pending(), unread).await;
            (action, start.elapsed())
        };
        let tools_hang = async {
            let start = Instant::now();
            let action = read_at_connect(async { Ok(Vec::new()) }, std::future::pending()).await;
            (action, start.elapsed())
        };
        // Bounded: a read with no limit would wait for ever.
        let both = async { tokio::join!(plugins_hang, tools_hang) };
        let ((first, first_took), (second, second_took)) =
            tokio::time::timeout(Duration::from_secs(10), both)
                .await
                .expect("each read is given up on after its limit");
        assert_eq!(short(&first), "unknown");
        assert!(first_took >= READ_TIMEOUT, "{first_took:?}");
        assert!(
            !polled.get(),
            "the tools are not read once the plugins did not come"
        );
        assert_eq!(short(&second), "unknown");
        assert!(second_took >= READ_TIMEOUT, "{second_took:?}");
        let warnings = log.take_warnings();
        assert_eq!(warnings.len(), 2, "one each: {warnings:?}");
        assert!(
            warnings.iter().all(|w| w.contains("no answer in 3s")),
            "{warnings:?}"
        );
    }
}
