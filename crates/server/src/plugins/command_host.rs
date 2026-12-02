//! The runtime of a plugin whose host is `command`.

use std::sync::Arc;

use async_trait::async_trait;
use smithagents_plugin_host::{CallError, CallHandle, PluginRuntime};
use smithagents_plugin_protocol::{HostMode, SyncPage, SyncRequest};

/// The runtime of a plugin whose host is `command`: it has no code. The
/// manager never calls it for a command-bound resource (it runs the
/// resource's command itself, as it runs an action's); a call would be a
/// contract error, answered as one and never run.
pub struct CommandHost;

impl CommandHost {
    pub fn runtime() -> Arc<dyn PluginRuntime> {
        Arc::new(CommandHost)
    }
}

#[async_trait]
impl PluginRuntime for CommandHost {
    fn mode(&self) -> HostMode {
        HostMode::Command
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        Err(CallError::Contract {
            message: "a command plugin has no code to call".into(),
        })
    }
}
