//! Which agent providers the daemon honours. Decided once, when the plugin
//! manager starts, walking its plugins in load order (the embedded plugins
//! first, then the built-in folders by id), whatever each one's enabled
//! state: the first plugin to name an adapter, or a sign-in variable, keeps
//! it. A plugin that is not honoured claims nothing and still loads; its
//! `not_honoured` says why.
//!
//! Only a built-in plugin may provide an agent program: an installed one
//! that declares `[provides.agent]` is refused by discovery, and dropped by
//! the manager should a list bypass discovery.

use smithagents_plugin_protocol::{AgentCommand, AgentRole, CommandDecl, Manifest};

use super::LoadedPlugin;

/// The daemon's compiled-in adapters, which an agent provider's binding names.
pub const ADAPTERS: [&str; 3] = ["claude_code", "agy", "codex"];
/// Discovery's reason for an installed plugin that declares `[provides.agent]`.
pub(crate) const INSTALLED_AGENT_PROVIDER: &str = "plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built";

/// An agent provider the daemon honours.
#[derive(Debug, Clone)]
pub struct AgentProvider {
    pub plugin_id: String,
    /// Its `[provides.agent]`.
    pub role: AgentRole,
    /// Its `[provides.agent.command]`, held here so no reader has to
    /// `expect` it out of `role`.
    pub binding: AgentCommand,
    /// The `[[commands]]` entry its binding names.
    pub command: CommandDecl,
}

impl AgentProvider {
    /// `binding.adapter`.
    pub fn adapter(&self) -> &str {
        &self.binding.adapter
    }
}

/// The providers among `plugins` the daemon honours, in their order, and,
/// aligned with `plugins`, each one's sentence when its `[provides.agent]`
/// is not honoured (empty for every other plugin).
pub(crate) fn honour(plugins: &[LoadedPlugin]) -> (Vec<AgentProvider>, Vec<Vec<String>>) {
    let mut honoured: Vec<AgentProvider> = Vec::new();
    let mut sentences = Vec::with_capacity(plugins.len());
    for plugin in plugins {
        let mut not_honoured = Vec::new();
        if let Some(provider) = provider(&plugin.manifest) {
            match refusal(&provider, &honoured) {
                Some(sentence) => not_honoured.push(sentence),
                None => honoured.push(provider),
            }
        }
        sentences.push(not_honoured);
    }
    (honoured, sentences)
}

/// The provider `manifest` declares, with its binding and the command the
/// binding names. `None` for a plugin without the role, and for a role
/// without a binding or whose binding names a command the manifest lacks:
/// [`Manifest::parse`] refuses both, so only a manifest built without it
/// can be one, and it is not honoured, with no sentence.
fn provider(manifest: &Manifest) -> Option<AgentProvider> {
    let role = manifest.provides.agent.as_ref()?;
    let binding = role.command.clone()?;
    let command = manifest
        .commands
        .iter()
        .find(|c| c.name == binding.command)?
        .clone();
    Some(AgentProvider {
        plugin_id: manifest.id.to_string(),
        role: role.clone(),
        binding,
        command,
    })
}

/// Why `candidate` is not honoured beside the providers `honoured` before
/// it: the first sentence that applies, or `None` when it is honoured. The
/// adapter and the variable are the file's text, quoted as they are: the
/// manager cleans each sentence as it does every note.
fn refusal(candidate: &AgentProvider, honoured: &[AgentProvider]) -> Option<String> {
    let adapter = candidate.adapter();
    if !ADAPTERS.contains(&adapter) {
        return Some(format!(
            "[provides.agent.command] names the adapter {adapter:?}, which this daemon does not have, so it is unsupported here and provides no agent program"
        ));
    }
    if honoured.iter().any(|p| p.adapter() == adapter) {
        return Some(format!(
            "[provides.agent.command] names the adapter {adapter:?}, which another plugin provides, so this one provides no agent program"
        ));
    }
    let taken = candidate.role.sign_in_names().find(|name| {
        honoured
            .iter()
            .any(|p| p.role.sign_in_names().any(|n| n == *name))
    });
    taken.map(|name| {
        format!(
            "[provides.agent] names {name}, which is already another agent provider's sign-in variable, so this one provides no agent program"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::plugins::Origin;

    /// A built-in plugin of the agent provider `id`, bound to `codex` by its
    /// command `<id>-cli`, naming `KEY`; it never runs.
    fn plugin(id: &str) -> LoadedPlugin {
        let text = format!(
            "id = \"{id}\"\nname = \"N {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\
             [[commands]]\nname = \"{id}-cli\"\nlabel = \"L\"\n\
             [provides.agent]\nsign_in_variables = [\"KEY\"]\n\
             [provides.agent.command]\nadapter = \"codex\"\ncommand = \"{id}-cli\"\n"
        );
        LoadedPlugin {
            manifest: Manifest::parse(&text).unwrap(),
            origin: Origin::Builtin,
            runtime: Err("never run".into()),
            icons: Vec::new(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_role_without_its_binding_or_its_command_is_not_honoured_and_claims_nothing() {
        let mut unbound = plugin("unbound");
        let role = unbound.manifest.provides.agent.as_mut().unwrap();
        role.command = None;
        let mut dangling = plugin("dangling");
        let role = dangling.manifest.provides.agent.as_mut().unwrap();
        role.command.as_mut().unwrap().command = "gone-cli".into();
        let mut plain = plugin("plain");
        plain.manifest.provides.agent = None;

        let (honoured, sentences) = honour(&[unbound, dangling, plain, plugin("kept")]);
        let ids: Vec<&str> = honoured.iter().map(|p| p.plugin_id.as_str()).collect();
        // Neither claimed `codex` or `KEY`, so the last one has them.
        assert_eq!(ids, ["kept"]);
        assert!(sentences.iter().all(Vec::is_empty), "{sentences:?}");
        assert_eq!(sentences.len(), 4);
    }
}
