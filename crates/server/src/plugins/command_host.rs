//! The runtime of a plugin whose host is `command`.

use std::ffi::OsStr;
use std::sync::Arc;

use async_trait::async_trait;
use smithagents_plugin_host::{CallError, CallHandle, CommandFinder, PluginRuntime};
use smithagents_plugin_protocol::{HostMode, SyncPage, SyncRequest};

/// The commands a built-in command plugin's manifest names, which the program
/// guard keeps a test's daemon from finding: today `work`. Beside
/// `AGENT_PROGRAM_COMMANDS`, not in it. A test holds it to the packed
/// manifests.
pub const COMMAND_PLUGIN_PROGRAMS: [&str; 1] = ["work"];

/// As `guard_program_lookup`, for [`COMMAND_PLUGIN_PROGRAMS`]: each that no
/// override names is never looked up when `value`, `NO_PROGRAM_LOOKUP`'s, is
/// exactly `1`; else `finder` as it is. It is silent: `work` has no log
/// tripwire.
pub fn guard_command_plugin_lookup(finder: CommandFinder, value: Option<&OsStr>) -> CommandFinder {
    if value != Some(OsStr::new("1")) {
        return finder;
    }
    COMMAND_PLUGIN_PROGRAMS
        .into_iter()
        .fold(finder, |finder, command| match finder.overridden(command) {
            Some(_) => finder,
            None => finder.never_looked_up(command),
        })
}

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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use smithagents_plugin_host::CommandOverride;
    use smithagents_plugin_protocol::Manifest;

    use super::*;
    use crate::plugins::{embedded_plugins, NO_PROGRAM_LOOKUP};

    #[test]
    fn the_guard_keeps_work_from_being_looked_up_unless_a_flag_names_it() {
        let off = |v: Option<&str>| {
            guard_command_plugin_lookup(CommandFinder::new(Vec::new()), v.map(OsStr::new))
        };
        for v in [None, Some("0"), Some(""), Some(" 1"), Some("true")] {
            assert!(off(v).looks_up("work"), "{v:?}");
        }
        assert!(!off(Some("1")).looks_up("work"));
        assert!(off(Some("1")).looks_up("gh"), "only work");
        assert!(
            off(Some("1")).looks_up("claude"),
            "the agent programs have their own guard"
        );
        let over = CommandOverride::from_flag("--work-bin", Path::new("/bin/stand-in"), "work")
            .expect("a path overrides");
        let flagged = CommandFinder::new(Vec::new()).with_override("work", over);
        assert!(guard_command_plugin_lookup(flagged, Some(OsStr::new("1"))).looks_up("work"));
    }

    #[test]
    fn this_test_process_s_default_manager_looks_no_work_up() {
        assert_eq!(
            std::env::var_os(NO_PROGRAM_LOOKUP).as_deref(),
            Some(OsStr::new("1")),
            "{NO_PROGRAM_LOOKUP} is 1 in every program cargo runs here \
             (.cargo/config.toml): run the tests through cargo"
        );
        let finder = crate::plugins::ManagerConfig::default().commands;
        for command in COMMAND_PLUGIN_PROGRAMS {
            assert!(!finder.looks_up(command), "{command}");
        }
        assert!(finder.looks_up("gh"), "only the guarded programs");
    }

    /// The `[[commands]]` names of `manifest` that `COMMAND_PLUGIN_PROGRAMS`
    /// lacks, when its host is `command`: a name outside the list would be
    /// looked up for real by a test daemon.
    fn unguarded(manifest: &Manifest) -> Vec<String> {
        if manifest.host != HostMode::Command {
            return Vec::new();
        }
        manifest
            .commands
            .iter()
            .map(|c| c.name.clone())
            .filter(|name| !COMMAND_PLUGIN_PROGRAMS.contains(&name.as_str()))
            .collect()
    }

    #[test]
    fn every_command_a_built_in_command_plugin_declares_is_guarded() {
        // A second command plugin that names a program the list lacks would
        // run its real tool in a test daemon: it fails here.
        for plugin in embedded_plugins() {
            assert_eq!(unguarded(&plugin.manifest), Vec::<String>::new());
        }
        // workbrokr's is packed, not embedded: a command added to its
        // manifest that the list lacks fails here too.
        let workbrokr = Manifest::parse(smithagents_plugin_workbrokr::MANIFEST).unwrap();
        assert_eq!(unguarded(&workbrokr), Vec::<String>::new());
        let manifest = |name: &str| {
            Manifest::parse(&format!(
                r#"
id = "demo"
name = "Demo"
version = "0.1.0"
contract = 1
host = "command"

[[commands]]
name = "{name}"
label = "Tool"
min_version = "1.0.0"
install = {{ mise = "tool" }}

[[resources]]
kind = "thing"
label = "Things"
interval_secs = 60
[resources.command]
name = "{name}"
args = ["list"]
"#
            ))
            .unwrap()
        };
        assert_eq!(unguarded(&manifest("work")), Vec::<String>::new());
        assert_eq!(unguarded(&manifest("other-tool")), ["other-tool"]);
    }
}
