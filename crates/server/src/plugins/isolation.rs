//! Which isolation providers the daemon honours. Decided once, when the
//! plugin manager starts, walking its plugins in load order (the embedded
//! plugins first, then the built-in folders by id), whatever each one's
//! enabled state: the first plugin to name an adapter keeps it. A plugin that
//! is not honoured claims nothing and still loads; its `not_honoured` says
//! why.
//!
//! A provider is honoured only when the daemon has the adapter its binding
//! names, and only for the words it knows: a word it does not know is left
//! out with a sentence, and a provider left with nothing to guard or nothing
//! to wrap is not honoured.
//!
//! Only a built-in plugin may provide a sandbox: an installed one that
//! declares `[provides.isolation]` is refused by discovery, and dropped by
//! the manager should a list bypass discovery.

use std::collections::BTreeMap;
use std::ffi::OsStr;

use smithagents_core::agent::{AgentProgram, Isolation};
use smithagents_core::sandbox::SandboxKind;
use smithagents_plugin_host::CommandFinder;
use smithagents_plugin_protocol::{CommandDecl, IsolationCommand, IsolationRole, Manifest};

use super::LoadedPlugin;
use crate::child_env::NO_MISE_INSTALL_ON_RUN;
use crate::sandbox::AdapterWords;

/// The commands the isolation providers' bindings name: Strands Box's and
/// Docker Sandboxes'.
pub const SANDBOX_COMMANDS: [&str; 2] = ["box", "sbx"];

/// `finder`, with each of [`SANDBOX_COMMANDS`] that no override names never
/// looked up ([`CommandFinder::never_looked_up`]) when `value`,
/// [`crate::sandbox::NO_SANDBOX_LOOKUP`]'s, is exactly `1`; else `finder` as
/// it is. It is silent: a sandbox tool has no log tripwire here.
pub fn guard_sandbox_lookup(finder: CommandFinder, value: Option<&OsStr>) -> CommandFinder {
    if value != Some(OsStr::new("1")) {
        return finder;
    }
    SANDBOX_COMMANDS
        .into_iter()
        .fold(finder, |finder, command| match finder.overridden(command) {
            Some(_) => finder,
            None => finder.never_looked_up(command),
        })
}

/// Discovery's reason for an installed plugin that declares `[provides.isolation]`.
pub(crate) const INSTALLED_ISOLATION_PROVIDER: &str = "plugin.toml is not valid here: an installed plugin cannot provide sandboxes until approving a third party's commands is built";

/// Where a guarded worktree's work happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeWork {
    /// In the agent's own worktree, as it is.
    InPlace,
    /// In a copy the tool keeps of it.
    OwnCopy,
}

impl WorktreeWork {
    fn from_word(word: &str) -> Option<WorktreeWork> {
        match word {
            "in_place" => Some(WorktreeWork::InPlace),
            "own_copy" => Some(WorktreeWork::OwnCopy),
            _ => None,
        }
    }
}

/// What a sandbox tool keeps a record of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    Commands,
    CommandFiles,
    NetworkRequests,
    NetworkHosts,
    McpCalls,
}

impl RecordKind {
    fn from_word(word: &str) -> Option<RecordKind> {
        match word {
            "commands" => Some(RecordKind::Commands),
            "command_files" => Some(RecordKind::CommandFiles),
            "network_requests" => Some(RecordKind::NetworkRequests),
            "network_hosts" => Some(RecordKind::NetworkHosts),
            "mcp_calls" => Some(RecordKind::McpCalls),
            _ => None,
        }
    }
}

/// An isolation provider the daemon honours.
#[derive(Debug, Clone)]
pub struct IsolationProvider {
    pub plugin_id: String,
    pub kind: SandboxKind,
    /// `folder` and `worktree` only: the words it knows.
    pub guards: Vec<Isolation>,
    /// The manifest's words that the adapter's `wraps` holds too.
    pub wraps: Vec<AgentProgram>,
    pub worktree_work: Option<WorktreeWork>,
    pub records: Vec<RecordKind>,
    /// `secrets = "injected"`.
    pub injects_secrets: bool,
    /// The `[[commands]]` entry its binding names.
    command: CommandDecl,
    /// Its binding's `fixed_env`.
    fixed_env: BTreeMap<String, String>,
}

impl IsolationProvider {
    /// The command its binding names.
    pub fn command(&self) -> &CommandDecl {
        &self.command
    }

    /// Its binding's `fixed_env`, in name order.
    pub fn fixed_env(&self) -> Vec<(String, String)> {
        self.fixed_env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }
}

/// The providers among `plugins` the daemon honours, in their order, and,
/// aligned with `plugins`, each one's sentences when its `[provides.isolation]`
/// is not honoured or has words left out (empty for every other plugin).
/// `adapters` are the daemon's: the kinds it has an adapter for, with the
/// programs each runs.
pub(crate) fn honour(
    plugins: &[LoadedPlugin],
    adapters: &[AdapterWords],
) -> (Vec<IsolationProvider>, Vec<Vec<String>>) {
    let mut honoured: Vec<IsolationProvider> = Vec::new();
    let mut sentences = Vec::with_capacity(plugins.len());
    // Every sign-in variable and folder any agent manifest names, honoured
    // or not: a `fixed_env` may name none of them.
    let sign_in: Vec<String> = plugins
        .iter()
        .filter_map(|plugin| plugin.manifest.provides().agent.as_ref())
        .flat_map(|role| role.sign_in_names().map(str::to_owned).collect::<Vec<_>>())
        .collect();
    for plugin in plugins {
        let mut notes = Vec::new();
        if let Some(candidate) = candidate(&plugin.manifest) {
            match admit(candidate, &honoured, adapters, &sign_in) {
                Ok((provider, left_out)) => {
                    notes = left_out;
                    honoured.push(provider);
                }
                Err(why) => notes = why,
            }
        }
        sentences.push(notes);
    }
    (honoured, sentences)
}

/// What a manifest declares of a provider, before the daemon reads its words.
struct Candidate<'a> {
    plugin_id: String,
    role: &'a IsolationRole,
    binding: &'a IsolationCommand,
    command: CommandDecl,
}

/// The provider `manifest` declares, with its binding and the command the
/// binding names. `None` for a plugin without the role, and for a role
/// without a binding or whose binding names a command the manifest lacks:
/// [`Manifest::parse`] refuses both, so only a manifest built without it
/// can be one, and it is not honoured, with no sentence.
fn candidate(manifest: &Manifest) -> Option<Candidate<'_>> {
    let role = manifest.provides().isolation.as_ref()?;
    let binding = role.command.as_ref()?;
    let command = manifest
        .commands()
        .iter()
        .find(|c| c.name == binding.command)?
        .clone();
    Some(Candidate {
        plugin_id: manifest.id().to_string(),
        role,
        binding,
        command,
    })
}

/// `candidate` read for the daemon, with the sentences of the words left out;
/// or why it is not honoured beside the providers `honoured` before it.
fn admit(
    candidate: Candidate<'_>,
    honoured: &[IsolationProvider],
    adapters: &[AdapterWords],
    sign_in: &[String],
) -> Result<(IsolationProvider, Vec<String>), Vec<String>> {
    let words = refusal(&candidate, honoured, adapters, sign_in).map_err(|why| vec![why])?;
    let role = candidate.role;
    let mut notes = Vec::new();
    let guards = known("guards", &role.guards, guarded, &mut notes);
    let wraps = wrapped(role, words, &mut notes);
    let records = known("records", &role.records, RecordKind::from_word, &mut notes);
    let worktree_work = known_one(
        "worktree_work",
        role.worktree_work.as_deref(),
        WorktreeWork::from_word,
        &mut notes,
    );
    let secrets = known_one("secrets", role.secrets.as_deref(), injected, &mut notes);
    if guards.is_empty() || wraps.is_empty() {
        notes.push(
            "[provides.isolation] has no guards or wraps this daemon can use, so this one provides no sandbox"
                .to_owned(),
        );
        return Err(notes);
    }
    let provider = IsolationProvider {
        plugin_id: candidate.plugin_id,
        kind: words.kind,
        guards,
        wraps,
        worktree_work,
        records,
        injects_secrets: secrets.is_some(),
        command: candidate.command,
        fixed_env: candidate.binding.fixed_env.clone(),
    };
    Ok((provider, notes))
}

/// The adapter words `candidate` is honoured with, or the first refusal that
/// applies. The adapter and the names are the file's text, quoted as they are
/// (the manager cleans each sentence as it does every note); a value is never
/// quoted.
fn refusal<'a>(
    candidate: &Candidate<'_>,
    honoured: &[IsolationProvider],
    adapters: &'a [AdapterWords],
    sign_in: &[String],
) -> Result<&'a AdapterWords, String> {
    let adapter = candidate.binding.adapter.as_str();
    let have = SandboxKind::from_adapter(adapter)
        .and_then(|kind| adapters.iter().find(|words| words.kind == kind));
    let Some(words) = have else {
        return Err(format!(
            "[provides.isolation.command] names the adapter {adapter:?}, which this daemon does not have, so it is unsupported here and provides no sandbox"
        ));
    };
    if honoured.iter().any(|p| p.kind == words.kind) {
        return Err(format!(
            "[provides.isolation.command] names the adapter {adapter:?}, which another plugin provides, so this one provides no sandbox"
        ));
    }
    // What the daemon sets itself, or an agent program signs in with, is not
    // a binding's to fix: the name only, never the value.
    let owned = candidate.binding.fixed_env.keys().find(|name| {
        name.starts_with("SMITHAGENTS_")
            || name.as_str() == NO_MISE_INSTALL_ON_RUN.0
            || sign_in.contains(name)
    });
    match owned {
        Some(name) => Err(format!(
            "[provides.isolation.command] fixed_env names {name}, which the daemon sets itself or an agent program signs in with, so this one provides no sandbox"
        )),
        None => Ok(words),
    }
}

/// `word` as an isolation a sandbox can guard: a folder or a worktree, never
/// a container.
fn guarded(word: &str) -> Option<Isolation> {
    [Isolation::Folder, Isolation::Worktree]
        .into_iter()
        .find(|isolation| isolation.word() == word)
}

/// `secrets = "injected"`: the only way the daemon knows a secret reaches a
/// tool.
fn injected(word: &str) -> Option<()> {
    (word == "injected").then_some(())
}

/// The words of `key` that `read` knows, in order; a sentence in `notes` for
/// each it does not.
fn known<T>(
    key: &str,
    words: &[String],
    read: impl Fn(&str) -> Option<T>,
    notes: &mut Vec<String>,
) -> Vec<T> {
    let mut read_words = Vec::new();
    for word in words {
        match read(word) {
            Some(value) => read_words.push(value),
            None => notes.push(unknown(key, word)),
        }
    }
    read_words
}

/// [`known`] for a word that may be absent.
fn known_one<T>(
    key: &str,
    word: Option<&str>,
    read: impl Fn(&str) -> Option<T>,
    notes: &mut Vec<String>,
) -> Option<T> {
    let word = word?;
    let value = read(word);
    if value.is_none() {
        notes.push(unknown(key, word));
    }
    value
}

/// The programs `role` wraps that the daemon knows and `words`' adapter runs;
/// a sentence in `notes` for each other.
fn wrapped(
    role: &IsolationRole,
    words: &AdapterWords,
    notes: &mut Vec<String>,
) -> Vec<AgentProgram> {
    let mut wraps = Vec::new();
    for word in &role.wraps {
        match AgentProgram::from_adapter(word) {
            None => notes.push(unknown("wraps", word)),
            Some(program) if !words.wraps.contains(&program) => notes.push(format!(
                "[provides.isolation] wraps names {word:?}, which this daemon's {} adapter does not run, so it is left out",
                words.kind.word()
            )),
            Some(program) => wraps.push(program),
        }
    }
    wraps
}

/// The sentence for a word of `key` the daemon does not know.
fn unknown(key: &str, word: &str) -> String {
    format!(
        "[provides.isolation] {key} names {word:?}, which this daemon does not know, so it is left out"
    )
}

#[cfg(test)]
mod tests {
    use smithagents_core::agent::{AgentProgram, Isolation};
    use smithagents_core::sandbox::SandboxKind;
    use smithagents_plugin_protocol::Manifest;

    use super::*;
    use crate::plugins::{LoadedPlugin, Origin, PluginBackend};
    use crate::sandbox::AdapterWords;

    /// A copy of `STRANDS_BOX` in
    /// `crates/plugin-protocol/tests/isolation.rs`: the design's Strands Box
    /// `[provides.isolation]`.
    const STRANDS_BOX: &str = r#"
[provides.isolation]
guards = ["folder", "worktree"]
wraps = ["claude_code"]
worktree_work = "in_place"
records = ["commands", "command_files", "network_requests", "mcp_calls"]
secrets = "injected"

[provides.isolation.command]
adapter = "strands_box"
command = "box"
fixed_env = { BOX_TELEMETRY = "0", DO_NOT_TRACK = "1" }
"#;

    /// Strands Box's adapter words.
    fn box_words() -> AdapterWords {
        AdapterWords {
            kind: SandboxKind::StrandsBox,
            wraps: vec![AgentProgram::ClaudeCode],
        }
    }

    /// A built-in plugin `id` with the command `box` and `isolation_toml`;
    /// its backend is never called.
    fn plugin(id: &str, isolation_toml: &str) -> LoadedPlugin {
        let text = format!(
            "id = \"{id}\"\nname = \"N {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\
             [[commands]]\nname = \"box\"\nlabel = \"Strands Box\"\nmin_version = \"0.3.3\"\n{isolation_toml}"
        );
        LoadedPlugin {
            manifest: Manifest::parse(&text).unwrap(),
            origin: Origin::Builtin,
            backend: Ok(PluginBackend::ManifestOnly),
            icons: Vec::new(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_provider_is_honoured_with_the_words_it_knows() {
        let (honoured, notes) = honour(&[plugin("strands-box", STRANDS_BOX)], &[box_words()]);
        let p = &honoured[0];
        assert_eq!(
            (p.kind, p.guards.clone(), p.wraps.clone()),
            (
                SandboxKind::StrandsBox,
                vec![Isolation::Folder, Isolation::Worktree],
                vec![AgentProgram::ClaudeCode]
            )
        );
        assert_eq!(p.worktree_work, Some(WorktreeWork::InPlace));
        assert_eq!(
            p.records,
            [
                RecordKind::Commands,
                RecordKind::CommandFiles,
                RecordKind::NetworkRequests,
                RecordKind::McpCalls
            ]
        );
        assert!(p.injects_secrets);
        assert_eq!(
            p.fixed_env(),
            [
                ("BOX_TELEMETRY".into(), "0".into()),
                ("DO_NOT_TRACK".into(), "1".into())
            ]
        );
        assert_eq!(p.command().name, "box");
        assert_eq!(p.plugin_id, "strands-box");
        assert_eq!(notes, [Vec::<String>::new()]);
    }

    /// The sentences `honour` gives for `plugins` under `adapters`, with the
    /// ids of the providers it honours.
    fn answer(
        plugins: &[LoadedPlugin],
        adapters: &[AdapterWords],
    ) -> (Vec<String>, Vec<Vec<String>>) {
        let (honoured, notes) = honour(plugins, adapters);
        (honoured.into_iter().map(|p| p.plugin_id).collect(), notes)
    }

    /// `STRANDS_BOX` with `from` written as `to`.
    fn changed(from: &str, to: &str) -> String {
        assert!(STRANDS_BOX.contains(from), "{from}");
        STRANDS_BOX.replace(from, to)
    }

    #[test]
    fn an_adapter_the_daemon_does_not_have_is_not_honoured() {
        // Not a kind at all.
        let kiro = plugin("kiro", &changed("\"strands_box\"", "\"kiro_box\""));
        let (ids, notes) = answer(&[kiro], &[box_words()]);
        assert!(ids.is_empty());
        assert_eq!(
            notes,
            [["[provides.isolation.command] names the adapter \"kiro_box\", which this daemon does not have, so it is unsupported here and provides no sandbox"]]
        );
        // A kind with no adapter registered.
        let docker = plugin(
            "docker",
            &changed("\"strands_box\"", "\"docker_sandboxes\""),
        );
        let (ids, notes) = answer(&[docker], &[box_words()]);
        assert!(ids.is_empty());
        assert_eq!(
            notes,
            [["[provides.isolation.command] names the adapter \"docker_sandboxes\", which this daemon does not have, so it is unsupported here and provides no sandbox"]]
        );
        // No adapter at all.
        let (ids, _) = answer(&[plugin("strands-box", STRANDS_BOX)], &[]);
        assert!(ids.is_empty());
    }

    #[test]
    fn the_first_plugin_to_name_an_adapter_keeps_it() {
        let plugins = [plugin("first", STRANDS_BOX), plugin("second", STRANDS_BOX)];
        let (ids, notes) = answer(&plugins, &[box_words()]);
        assert_eq!(ids, ["first"]);
        assert_eq!(
            notes,
            [
                Vec::<String>::new(),
                vec!["[provides.isolation.command] names the adapter \"strands_box\", which another plugin provides, so this one provides no sandbox".to_owned()]
            ]
        );
    }

    #[test]
    fn a_fixed_env_the_daemon_owns_is_not_honoured_and_the_value_is_never_said() {
        // An agent program's sign-in variable, from the embedded Claude Code
        // provider that comes first.
        let with = |name: &str| {
            plugin(
                "strands-box",
                &changed(
                    "fixed_env = { BOX_TELEMETRY = \"0\", DO_NOT_TRACK = \"1\" }",
                    &format!("fixed_env = {{ {name} = \"given-5ecret\" }}"),
                ),
            )
        };
        // Without the embedded Strands Box and Docker Sandboxes, whose own
        // manifests would keep the adapter.
        let mut plugins: Vec<LoadedPlugin> = crate::plugins::embedded_plugins()
            .into_iter()
            .filter(|p| {
                ![
                    crate::plugins::STRANDS_BOX_PLUGIN_ID,
                    crate::plugins::DOCKER_SANDBOXES_PLUGIN_ID,
                ]
                .contains(&p.manifest.id().as_ref())
            })
            .collect();
        plugins.push(with("ANTHROPIC_API_KEY"));
        let (ids, notes) = answer(&plugins, &[box_words()]);
        assert!(!ids.contains(&"strands-box".to_owned()), "{ids:?}");
        assert_eq!(
            notes.last().map(Vec::as_slice),
            Some(["[provides.isolation.command] fixed_env names ANTHROPIC_API_KEY, which the daemon sets itself or an agent program signs in with, so this one provides no sandbox".to_owned()].as_slice())
        );
        // A name the manifest's own check refuses (`is_usable_variable`),
        // written past it.
        let mut owned = with("BOX_TELEMETRY");
        owned
            .manifest
            .provides_isolation_mut_for_test()
            .as_mut()
            .unwrap()
            .command
            .as_mut()
            .unwrap()
            .fixed_env
            .insert("SMITHAGENTS_HOME".into(), "given-5ecret".into());
        let (ids, notes) = answer(&[owned], &[box_words()]);
        assert!(ids.is_empty());
        assert_eq!(
            notes,
            [["[provides.isolation.command] fixed_env names SMITHAGENTS_HOME, which the daemon sets itself or an agent program signs in with, so this one provides no sandbox"]]
        );
        // The variable that keeps mise from installing on a run.
        let mise = with(smithagents_plugin_host::NO_AUTO_INSTALL.0);
        let (ids, _) = answer(&[mise], &[box_words()]);
        assert!(ids.is_empty());
        // A name that is none of them is honoured.
        let (ids, _) = answer(&[with("EXAMPLE_NO_UPDATE")], &[box_words()]);
        assert_eq!(ids, ["strands-box"]);
    }

    #[test]
    fn a_word_the_daemon_does_not_know_is_left_out_with_a_sentence() {
        let container = plugin(
            "strands-box",
            &changed(
                "[\"folder\", \"worktree\"]",
                "[\"folder\", \"container\", \"worktree\"]",
            ),
        );
        let (honoured, notes) = honour(&[container], &[box_words()]);
        assert_eq!(honoured[0].guards, [Isolation::Folder, Isolation::Worktree]);
        assert_eq!(
            notes,
            [["[provides.isolation] guards names \"container\", which this daemon does not know, so it is left out"]]
        );

        let more = plugin(
            "strands-box",
            &changed("\"mcp_calls\"]", "\"mcp_calls\", \"screens\"]")
                .replace("\"in_place\"", "\"elsewhere\"")
                .replace("\"injected\"", "\"sealed\""),
        );
        let (honoured, notes) = honour(&[more], &[box_words()]);
        let p = &honoured[0];
        assert_eq!(p.records.len(), 4);
        assert_eq!(p.worktree_work, None);
        assert!(!p.injects_secrets);
        assert_eq!(
            notes,
            [[
                "[provides.isolation] records names \"screens\", which this daemon does not know, so it is left out",
                "[provides.isolation] worktree_work names \"elsewhere\", which this daemon does not know, so it is left out",
                "[provides.isolation] secrets names \"sealed\", which this daemon does not know, so it is left out",
            ]]
        );
    }

    #[test]
    fn a_program_the_adapter_does_not_run_is_left_out() {
        let two = plugin(
            "strands-box",
            &changed("[\"claude_code\"]", "[\"claude_code\", \"agy\"]"),
        );
        let (honoured, notes) = honour(&[two], &[box_words()]);
        assert_eq!(honoured[0].wraps, [AgentProgram::ClaudeCode]);
        assert_eq!(
            notes,
            [["[provides.isolation] wraps names \"agy\", which this daemon's strands_box adapter does not run, so it is left out"]]
        );
    }

    #[test]
    fn a_provider_with_nothing_it_can_guard_or_wrap_is_not_honoured() {
        // Only a program the daemon does not know.
        let kiro = plugin("strands-box", &changed("[\"claude_code\"]", "[\"kiro\"]"));
        let (ids, notes) = answer(&[kiro], &[box_words()]);
        assert!(ids.is_empty());
        assert_eq!(
            notes,
            [[
                "[provides.isolation] wraps names \"kiro\", which this daemon does not know, so it is left out",
                "[provides.isolation] has no guards or wraps this daemon can use, so this one provides no sandbox",
            ]]
        );
        // Only a place the daemon does not know.
        let only = plugin(
            "strands-box",
            &changed("[\"folder\", \"worktree\"]", "[\"container\"]")
                .replace("worktree_work = \"in_place\"\n", ""),
        );
        let (ids, notes) = answer(&[only], &[box_words()]);
        assert!(ids.is_empty());
        assert_eq!(notes[0].len(), 2, "{notes:?}");
        assert!(notes[0][1].contains("has no guards or wraps"), "{notes:?}");
    }

    #[test]
    fn a_plugin_without_the_role_has_no_sentence_and_claims_nothing() {
        let mut plain = plugin("plain", STRANDS_BOX);
        *plain.manifest.provides_isolation_mut_for_test() = None;
        let (ids, notes) = answer(&[plain, plugin("kept", STRANDS_BOX)], &[box_words()]);
        assert_eq!(ids, ["kept"]);
        assert!(notes.iter().all(Vec::is_empty), "{notes:?}");
    }

    /// A copy of `tests/common/sandbox.rs`' `canary`: a script `name` in
    /// `dir` whose run would write `ran` beside it.
    fn canary(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
        smithagents_test_support::shell_script(&dir.join(name), "touch \"$(dirname \"$0\")/ran\"")
    }

    #[test]
    fn under_the_guard_the_manager_s_finder_never_looks_box_or_sbx_up() {
        use smithagents_plugin_host::{CommandFinder, CommandOverride, OverrideTo};
        use std::ffi::OsStr;

        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
        let (box_file, sbx_file) = (canary(dir.path(), "box"), canary(dir.path(), "sbx"));
        let finder = || CommandFinder::new(vec![dir.path().to_path_buf()]);
        let guarded = guard_sandbox_lookup(finder(), Some(OsStr::new("1")));
        assert_eq!(guarded.find("box"), None);
        assert_eq!(guarded.find("sbx"), None);
        assert!(!guarded.looks_up("box") && !guarded.looks_up("sbx"));
        assert!(guarded.looks_up("claude") && guarded.looks_up("gh"));
        for value in [None, Some("0"), Some(""), Some(" 1"), Some("true")] {
            let off = guard_sandbox_lookup(finder(), value.map(OsStr::new));
            assert_eq!(off.find("box"), Some(box_file.clone()), "{value:?}");
            assert_eq!(off.find("sbx"), Some(sbx_file.clone()), "{value:?}");
        }
        // A flag names the command: it answers first, under the guard too.
        let over = CommandOverride {
            flag: "--box-bin".to_owned(),
            to: OverrideTo::Path(box_file.clone()),
        };
        let flagged =
            guard_sandbox_lookup(finder().with_override("box", over), Some(OsStr::new("1")));
        assert_eq!(flagged.find("box"), Some(box_file));
        assert_eq!(flagged.find("sbx"), None);
        assert_eq!(SANDBOX_COMMANDS, ["box", "sbx"]);
        assert!(!dir.path().join("ran").exists());
    }

    #[test]
    fn this_test_process_s_default_manager_looks_no_sandbox_tool_up() {
        use crate::sandbox::NO_SANDBOX_LOOKUP;
        use std::ffi::OsStr;

        assert_eq!(
            std::env::var_os(NO_SANDBOX_LOOKUP).as_deref(),
            Some(OsStr::new("1")),
            "{NO_SANDBOX_LOOKUP} is 1 in every program cargo runs here \
             (.cargo/config.toml): run the tests through cargo"
        );
        let finder = crate::plugins::ManagerConfig::default().commands;
        for command in SANDBOX_COMMANDS {
            assert!(!finder.looks_up(command), "{command}");
        }
        assert!(finder.looks_up("gh"), "only the sandbox tools");
    }
}
