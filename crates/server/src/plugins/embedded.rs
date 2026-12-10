//! Built-in plugins compiled into the daemon: a manifest embedded in the
//! binary with [`PluginBackend::ManifestOnly`]. There are six: the feedback
//! plugin, the agent providers of Claude Code, agy and Codex, and the
//! isolation providers of Strands Box and Docker Sandboxes
//! ([`embedded_plugins`]). Such a plugin has no resources; it
//! declares the command-line programs the daemon's own code runs for it (see
//! [`PluginManager::run_command`](super::PluginManager::run_command)), and its
//! state says whether they are there.
//!
//! No directory can ask for this: discovery refuses the `in-process` host
//! mode, and refuses a directory in either plugin folder that uses one of
//! these ids, before anything in it is loaded. The daemon also lists these
//! before the plugins it discovers ([`embedded_first`]), and the manager
//! keeps the first of two equal ids.

use smithagents_plugin_protocol::Manifest;

use super::discovery::icon_note;
use super::{LoadedPlugin, Origin, PluginBackend};

/// The feedback tool's plugin: `gh` for issues and pull requests,
/// `agent-browser` for an idea's demo video.
pub const FEEDBACK_PLUGIN_ID: &str = "feedback";

/// Claude Code's plugin: the agent provider of the command `claude`.
pub const CLAUDE_CODE_PLUGIN_ID: &str = "claude-code";

/// agy's plugin: the agent provider of the command `agy`.
pub const AGY_PLUGIN_ID: &str = "agy";

/// Codex's plugin: the agent provider of the command `codex`.
pub const CODEX_PLUGIN_ID: &str = "codex";

/// Strands Box's plugin: the isolation provider of the command `box`. The
/// daemon never installs or configures `box`: it only looks it up, and the
/// sandbox service is the one that runs it.
pub const STRANDS_BOX_PLUGIN_ID: &str = "strands-box";

/// Docker Sandboxes' plugin: the isolation provider of the command `sbx`. The
/// daemon never installs, updates or configures `sbx`: it only looks it up,
/// and the sandbox service is the one that runs it.
pub const DOCKER_SANDBOXES_PLUGIN_ID: &str = "docker-sandboxes";

/// Each embedded plugin's id and manifest text. The id is written here as
/// well, so discovery reserves it without parsing the manifest. The
/// feedback plugin stays first.
const EMBEDDED: [(&str, &str); 6] = [
    (FEEDBACK_PLUGIN_ID, include_str!("embedded/feedback.toml")),
    (
        CLAUDE_CODE_PLUGIN_ID,
        include_str!("embedded/claude-code.toml"),
    ),
    (AGY_PLUGIN_ID, include_str!("embedded/agy.toml")),
    (CODEX_PLUGIN_ID, include_str!("embedded/codex.toml")),
    (
        STRANDS_BOX_PLUGIN_ID,
        include_str!("embedded/strands-box.toml"),
    ),
    (
        DOCKER_SANDBOXES_PLUGIN_ID,
        include_str!("embedded/docker-sandboxes.toml"),
    ),
];

/// The ids of the embedded plugins: no plugin directory may use one.
pub(super) fn embedded_ids() -> impl Iterator<Item = &'static str> {
    EMBEDDED.iter().map(|(id, _)| *id)
}

/// Every embedded plugin, built in and enabled when first seen:
/// [`FEEDBACK_PLUGIN_ID`], [`CLAUDE_CODE_PLUGIN_ID`], [`AGY_PLUGIN_ID`],
/// [`CODEX_PLUGIN_ID`], [`STRANDS_BOX_PLUGIN_ID`] and
/// [`DOCKER_SANDBOXES_PLUGIN_ID`], in that order.
pub fn embedded_plugins() -> Vec<LoadedPlugin> {
    EMBEDDED
        .iter()
        .filter_map(|(id, text)| match Manifest::parse(text) {
            Ok(manifest) if manifest.id().as_ref() == *id => Some(LoadedPlugin {
                icons: Vec::new(),
                notes: icon_notes(&manifest),
                manifest,
                origin: Origin::Builtin,
                backend: Ok(PluginBackend::ManifestOnly),
            }),
            // A test parses every embedded manifest; neither can ship.
            Ok(_) => {
                tracing::error!(plugin = %id, "an embedded plugin manifest has another id");
                None
            }
            Err(e) => {
                tracing::error!(plugin = %id, "an embedded plugin manifest is not valid: {e}");
                None
            }
        })
        .collect()
}

/// An embedded plugin has no directory: every icon file its manifest names
/// is refused, with a note.
fn icon_notes(manifest: &Manifest) -> Vec<String> {
    manifest
        .icon_files()
        .into_iter()
        .map(|(tool, _)| {
            icon_note(
                tool,
                "a plugin compiled into the daemon cannot ship an icon file",
            )
        })
        .collect()
}

/// The plugins the daemon starts with: the embedded ones, then
/// `discovered`. Listed first, an embedded plugin keeps its id even from a
/// directory that discovery let through, since the manager keeps the first
/// of two equal ids.
pub fn embedded_first(discovered: Vec<LoadedPlugin>) -> Vec<LoadedPlugin> {
    let mut plugins = embedded_plugins();
    plugins.extend(discovered);
    plugins
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_file_an_embedded_plugin_names_is_a_note() {
        let manifest = Manifest::parse(
            r#"id = "inline"
name = "Inline"
version = "0.1.0"
contract = 1
host = "in-process"
icon = { file = "icons/plugin.svg" }

[[resources]]
kind = "items"
label = "Items"
interval_secs = 60

[[tools]]
id = "files"
label = "Files"
resource = "items"
icon = { file = "icons/files.svg" }

[[tools]]
id = "named"
label = "Named"
resource = "items"
icon = "folder"
"#,
        )
        .unwrap();
        assert_eq!(
            icon_notes(&manifest),
            [
                "icon for the plugin: a plugin compiled into the daemon cannot ship an icon file",
                "icon for files: a plugin compiled into the daemon cannot ship an icon file",
            ]
        );
    }

    #[test]
    fn the_embedded_plugins_carry_no_icon_and_no_note() {
        for plugin in embedded_plugins() {
            assert!(plugin.icons.is_empty());
            assert!(plugin.notes.is_empty(), "{:?}", plugin.notes);
        }
    }
}
