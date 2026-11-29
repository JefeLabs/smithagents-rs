//! What the link reads of the daemon's plugins and their tools, and the
//! commands a tool's view sends: a page of a resource's records, a field's
//! values for a filter's menu, and a tool's icon file.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::{Client, ClientError, PluginItemsParams};
use smithagents_core::plugin::{ItemsPage, PluginStatus, ToolInfo, ValuesPage};

use super::{DaemonLink, LinkError};
use crate::model::Action;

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
    /// The bytes and version of the icon file the tool shows.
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

/// What the plugins and tools read at connect send: `Action::PluginsLoaded`
/// when both were read. The connect does not depend on them: when either
/// read failed this is logged and is `Action::PluginsUnknown`, so the UI
/// drops what it kept from an earlier connection (a daemon that restarted
/// since may have other plugins), and the link connects without them.
pub(super) fn plugins_at_connect(
    plugins: Result<Vec<PluginStatus>, ClientError>,
    tools: Result<Vec<ToolInfo>, ClientError>,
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
