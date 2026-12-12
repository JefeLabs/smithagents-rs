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

use std::ffi::OsStr;

use smithagents_core::agent::{AgentProgram, TurnMode};
use smithagents_core::secrets::ProgramSignIn;
use smithagents_plugin_host::CommandFinder;
use smithagents_plugin_protocol::{AgentCommand, AgentRole, CommandDecl, Manifest};

use super::LoadedPlugin;
use crate::child_env::NO_MISE_INSTALL_ON_RUN;

/// Discovery's reason for an installed plugin that declares `[provides.agent]`.
pub(crate) const INSTALLED_AGENT_PROVIDER: &str = "plugin.toml is not valid here: an installed plugin cannot provide agent programs until approving a third party's commands is built";
/// The commands the embedded agent providers' bindings name: Claude Code's,
/// agy's and Codex's programs. A test holds it equal to the manifests.
pub const AGENT_PROGRAM_COMMANDS: [&str; 3] = ["claude", "agy", "codex"];
/// The variable that, set to exactly `1` (unset, empty or any other value
/// leaves it off), keeps a daemon from looking [`AGENT_PROGRAM_COMMANDS`]
/// up: each is found only where a flag gives it
/// ([`guard_program_lookup`]). The repository's `.cargo/config.toml` sets
/// it for every program cargo runs, so a test's daemon that forgot a flag
/// never runs one of them to read its plugins, and one given no
/// `--claude-bin` runs no `claude` for an agent's turn or a polish pass
/// either: a run fails with its program's sentence, which names this
/// variable and the flag, and starts nothing (an install still runs mise).
pub const NO_PROGRAM_LOOKUP: &str = "SMITHAGENTS_NO_PROGRAM_LOOKUP";

/// An agent provider the daemon honours.
#[derive(Debug, Clone)]
pub struct AgentProvider {
    pub plugin_id: String,
    /// Its `[provides.agent]`.
    role: AgentRole,
    /// Its `[provides.agent.command]`, held here so no reader has to
    /// `expect` it out of `role`.
    binding: AgentCommand,
    /// The `[[commands]]` entry its binding names.
    command: CommandDecl,
}

impl AgentProvider {
    /// `binding.adapter`.
    pub fn adapter(&self) -> &str {
        &self.binding.adapter
    }

    /// The program its adapter runs: `AgentProgram::from_adapter(self.adapter())`.
    /// Always `Some` for a provider the daemon honours.
    pub fn program(&self) -> Option<AgentProgram> {
        AgentProgram::from_adapter(self.adapter())
    }

    /// The command its binding names.
    pub fn command(&self) -> &CommandDecl {
        &self.command
    }

    /// Its binding's `fixed_env`, in name order.
    pub fn fixed_env(&self) -> Vec<(String, String)> {
        self.binding
            .fixed_env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    /// The model it gives when the runtime names none.
    pub fn default_model(&self) -> Option<&str> {
        self.role.default_model.as_deref()
    }

    /// The modes its turns can run in, in [`TurnMode::ALL`]'s order: those
    /// its manifest's `modes` names, Agent alone when it names none.
    pub fn modes(&self) -> Vec<TurnMode> {
        let words = self.role.mode_words();
        TurnMode::ALL
            .into_iter()
            .filter(|mode| words.contains(&mode.word()))
            .collect()
    }

    /// Its sign-in variables and folder, for its program.
    pub fn sign_in(&self) -> Option<ProgramSignIn> {
        Some(ProgramSignIn {
            program: self.program()?,
            variables: self.role.sign_in_variables.clone(),
            folder: self.role.sign_in_folder.clone(),
        })
    }
}

/// `finder`, with each of [`AGENT_PROGRAM_COMMANDS`] that no override names
/// never looked up ([`CommandFinder::never_looked_up`]) when `value`,
/// [`NO_PROGRAM_LOOKUP`]'s, is exactly `1`; else `finder` as it is.
pub fn guard_program_lookup(finder: CommandFinder, value: Option<&OsStr>) -> CommandFinder {
    if value != Some(OsStr::new("1")) {
        return finder;
    }
    AGENT_PROGRAM_COMMANDS
        .into_iter()
        .fold(finder, |finder, command| match finder.overridden(command) {
            Some(_) => finder,
            None => finder.never_looked_up(command),
        })
}

/// [`CommandFinder::default`], guarded as this process's
/// [`NO_PROGRAM_LOOKUP`] says ([`guard_program_lookup`]), as its
/// `SMITHAGENTS_NO_SANDBOX_LOOKUP` says
/// ([`guard_sandbox_lookup`](super::guard_sandbox_lookup)) and as its
/// [`NO_MISE_INSTALL`] says ([`guard_mise_lookup`]): the finder of
/// [`ManagerConfig::default`](super::ManagerConfig).
pub(crate) fn default_finder() -> CommandFinder {
    let no_lookup = std::env::var_os(NO_PROGRAM_LOOKUP);
    let finder = guard_program_lookup(CommandFinder::default(), no_lookup.as_deref());
    let finder = super::guard_command_plugin_lookup(finder, no_lookup.as_deref());
    let finder = super::guard_sandbox_lookup(
        finder,
        std::env::var_os(crate::sandbox::NO_SANDBOX_LOOKUP).as_deref(),
    );
    guard_mise_lookup(finder, std::env::var_os(NO_MISE_INSTALL).as_deref())
}

/// The variable that, set to exactly `1` (unset, empty or any other value
/// leaves it off), takes installing mise away from the daemon: its
/// installer is `MiseInstaller::none()` and its finder never looks `mise`
/// up ([`guard_mise_lookup`]), so an install that needs mise answers
/// [`MISE_TAKEN_AWAY`] and runs nothing of this computer. The repository's
/// `.cargo/config.toml` sets it for every program cargo runs. It only takes
/// installing away: no variable says where mise comes from.
pub const NO_MISE_INSTALL: &str = "SMITHAGENTS_NO_MISE_INSTALL";

/// What an install that needs mise answers (409 `mise_missing`) from a
/// daemon under [`NO_MISE_INSTALL`]: why it found and installed none.
pub const MISE_TAKEN_AWAY: &str = "mise is not looked up or installed here: this daemon was \
                                   started with SMITHAGENTS_NO_MISE_INSTALL=1 (the repository \
                                   sets that variable for everything cargo runs). Start it with \
                                   SMITHAGENTS_NO_MISE_INSTALL=0 to install mise.";

/// Whether `value`, [`NO_MISE_INSTALL`]'s, takes installing mise away: when
/// it is exactly `1`.
pub fn mise_install_taken_away(value: Option<&OsStr>) -> bool {
    value == Some(OsStr::new("1"))
}

/// `finder`, with `mise` never looked up ([`CommandFinder::never_looked_up`],
/// as [`guard_program_lookup`] does for the agent programs) when `value`,
/// [`NO_MISE_INSTALL`]'s, is exactly `1`; else `finder` as it is.
pub fn guard_mise_lookup(finder: CommandFinder, value: Option<&OsStr>) -> CommandFinder {
    if mise_install_taken_away(value) {
        finder.never_looked_up("mise")
    } else {
        finder
    }
}

/// The providers among `plugins` the daemon honours, in their order, and,
/// aligned with `plugins`, each one's sentence when its `[provides.agent]`
/// is not honoured (empty for every other plugin).
pub(crate) fn honour(plugins: &[LoadedPlugin]) -> (Vec<AgentProvider>, Vec<Vec<String>>) {
    let mut honoured: Vec<AgentProvider> = Vec::new();
    let mut sentences = Vec::with_capacity(plugins.len());
    // Every sign-in variable and folder any manifest names, honoured or not:
    // a `fixed_env` may name none of them.
    let sign_in: Vec<String> = plugins
        .iter()
        .filter_map(|plugin| plugin.manifest.provides().agent.as_ref())
        .flat_map(|role| role.sign_in_names().map(str::to_owned).collect::<Vec<_>>())
        .collect();
    for plugin in plugins {
        let mut not_honoured = Vec::new();
        if let Some(provider) = provider(&plugin.manifest) {
            match refusal(&provider, &honoured, &sign_in) {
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
    let role = manifest.provides().agent.as_ref()?;
    let binding = role.command.clone()?;
    let command = manifest
        .commands()
        .iter()
        .find(|c| c.name == binding.command)?
        .clone();
    Some(AgentProvider {
        plugin_id: manifest.id().to_string(),
        role: role.clone(),
        binding,
        command,
    })
}

/// Why `candidate` is not honoured beside the providers `honoured` before
/// it: the first sentence that applies, or `None` when it is honoured. The
/// adapter and the variable are the file's text, quoted as they are: the
/// manager cleans each sentence as it does every note.
fn refusal(
    candidate: &AgentProvider,
    honoured: &[AgentProvider],
    sign_in: &[String],
) -> Option<String> {
    let adapter = candidate.adapter();
    // The daemon's adapters are its programs' ([`AgentProgram::adapter`]).
    if AgentProgram::from_adapter(adapter).is_none() {
        return Some(format!(
            "[provides.agent.command] names the adapter {adapter:?}, which this daemon does not have, so it is unsupported here and provides no agent program"
        ));
    }
    if honoured.iter().any(|p| p.adapter() == adapter) {
        return Some(format!(
            "[provides.agent.command] names the adapter {adapter:?}, which another plugin provides, so this one provides no agent program"
        ));
    }
    // What the daemon sets itself, or an agent program signs in with, is not
    // a binding's to fix: the name only, never the value.
    let owned = candidate.binding.fixed_env.keys().find(|name| {
        name.starts_with("SMITHAGENTS_")
            || name.as_str() == NO_MISE_INSTALL_ON_RUN.0
            || sign_in.contains(name)
    });
    if let Some(name) = owned {
        return Some(format!(
            "[provides.agent.command] fixed_env names {name}, which the daemon sets itself or an agent program signs in with, so this one provides no agent program"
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
            backend: Err("never run".into()),
            icons: Vec::new(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_role_without_its_binding_or_its_command_is_not_honoured_and_claims_nothing() {
        let mut unbound = plugin("unbound");
        let role = unbound
            .manifest
            .provides_agent_mut_for_test()
            .as_mut()
            .unwrap();
        role.command = None;
        let mut dangling = plugin("dangling");
        let role = dangling
            .manifest
            .provides_agent_mut_for_test()
            .as_mut()
            .unwrap();
        role.command.as_mut().unwrap().command = "gone-cli".into();
        let mut plain = plugin("plain");
        *plain.manifest.provides_agent_mut_for_test() = None;

        let (honoured, sentences) = honour(&[unbound, dangling, plain, plugin("kept")]);
        let ids: Vec<&str> = honoured.iter().map(|p| p.plugin_id.as_str()).collect();
        // Neither claimed `codex` or `KEY`, so the last one has them.
        assert_eq!(ids, ["kept"]);
        assert!(sentences.iter().all(Vec::is_empty), "{sentences:?}");
        assert_eq!(sentences.len(), 4);
    }

    /// `plugin(id)` with `name` set in its binding's `fixed_env`, written
    /// past the manifest's own check.
    fn fixing(id: &str, name: &str) -> LoadedPlugin {
        let mut p = plugin(id);
        let binding = p
            .manifest
            .provides_agent_mut_for_test()
            .as_mut()
            .unwrap()
            .command
            .as_mut()
            .unwrap();
        binding.fixed_env.insert(name.into(), "given-5ecret".into());
        p
    }

    /// An agy provider whose sign-in variable is `OTHER_KEY` and folder
    /// `OTHER_HOME`.
    fn agy(id: &str) -> LoadedPlugin {
        let mut p = plugin(id);
        let role = p.manifest.provides_agent_mut_for_test().as_mut().unwrap();
        role.command.as_mut().unwrap().adapter = "agy".into();
        role.sign_in_variables = vec!["OTHER_KEY".into()];
        role.sign_in_folder = Some("OTHER_HOME".into());
        p
    }

    #[test]
    fn a_fixed_env_that_names_what_the_daemon_owns_is_refused_at_the_load() {
        for (name, other) in [
            ("SMITHAGENTS_TOKEN", None),
            ("MISE_NOT_FOUND_AUTO_INSTALL", None),
            // A sign-in variable, and a sign-in folder, of another program
            // whose provider comes after this one.
            ("OTHER_KEY", Some(agy("later"))),
            ("OTHER_HOME", Some(agy("later"))),
            // And of its own.
            ("KEY", None),
        ] {
            let mut plugins = vec![fixing("fixed", name)];
            plugins.extend(other);
            let (honoured, sentences) = honour(&plugins);
            let ids: Vec<&str> = honoured.iter().map(|p| p.plugin_id.as_str()).collect();
            assert!(!ids.contains(&"fixed"), "{name}: {ids:?}");
            assert!(
                sentences[0][0].contains(name) && !sentences[0][0].contains("given-5ecret"),
                "{name}: {:?}",
                sentences[0]
            );
        }
        // A name that is none of them is honoured.
        let (honoured, _) = honour(&[fixing("fine", "EXAMPLE_NO_UPDATE")]);
        assert_eq!(honoured.len(), 1);
    }

    #[test]
    fn a_fixed_env_may_not_name_the_sign_in_variable_of_an_unbound_role_either() {
        let mut unbound = plugin("unbound");
        let role = unbound
            .manifest
            .provides_agent_mut_for_test()
            .as_mut()
            .unwrap();
        role.command = None;
        role.sign_in_variables = vec!["UNBOUND_KEY".into()];
        let (honoured, sentences) = honour(&[fixing("fixed", "UNBOUND_KEY"), unbound]);
        assert!(honoured.is_empty(), "{honoured:?}");
        assert!(sentences[0][0].contains("UNBOUND_KEY"), "{sentences:?}");
    }

    #[test]
    fn the_guarded_commands_are_the_ones_the_embedded_providers_bind() {
        let mut bound: Vec<String> = crate::plugins::embedded_plugins()
            .iter()
            .filter_map(|plugin| provider(&plugin.manifest))
            .map(|provider| provider.binding.command)
            .collect();
        bound.sort();
        let mut guarded = AGENT_PROGRAM_COMMANDS.map(String::from).to_vec();
        guarded.sort();
        assert_eq!(bound, guarded);
    }

    #[test]
    fn this_test_process_has_the_guard_on_and_the_default_manager_looks_none_up() {
        assert_eq!(
            std::env::var_os(NO_PROGRAM_LOOKUP).as_deref(),
            Some(OsStr::new("1")),
            "{NO_PROGRAM_LOOKUP} is 1 in every program cargo runs here \
             (.cargo/config.toml): run the tests through cargo"
        );
        let finder = crate::plugins::ManagerConfig::default().commands;
        for command in AGENT_PROGRAM_COMMANDS {
            assert!(!finder.looks_up(command), "{command}");
        }
        assert!(finder.looks_up("gh"), "only the agent programs");
    }

    #[test]
    fn the_mise_switch_is_on_only_when_its_variable_is_1() {
        // Unset, `0`, empty, ` 1` and any other value leave it off.
        for value in [None, Some("0"), Some(""), Some(" 1"), Some("true")] {
            let value = value.map(OsStr::new);
            assert!(!mise_install_taken_away(value), "{value:?}");
            let finder = guard_mise_lookup(CommandFinder::new(Vec::new()), value);
            assert!(finder.looks_up("mise"), "{value:?}");
        }
        let on = Some(OsStr::new("1"));
        assert!(mise_install_taken_away(on));
        let finder = guard_mise_lookup(CommandFinder::new(Vec::new()), on);
        assert!(!finder.looks_up("mise"));
        assert!(finder.looks_up("gh"), "only mise");
        assert_eq!(NO_MISE_INSTALL, "SMITHAGENTS_NO_MISE_INSTALL");
        assert!(MISE_TAKEN_AWAY.contains("SMITHAGENTS_NO_MISE_INSTALL=1"));
    }

    #[test]
    fn under_the_mise_switch_the_default_manager_looks_no_mise_up() {
        assert_eq!(
            std::env::var_os(NO_MISE_INSTALL).as_deref(),
            Some(OsStr::new("1")),
            "{NO_MISE_INSTALL} is 1 in every program cargo runs here \
             (.cargo/config.toml): run the tests through cargo"
        );
        let finder = crate::plugins::ManagerConfig::default().commands;
        assert!(!finder.looks_up("mise"));
    }
}
