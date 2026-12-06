//! What the sign-in service reads of each plugin: its manifest's sign-in
//! facts and its raw state. Reading them runs nothing, not even a command's
//! `--version`: they are for an overview a client asks for at any time.

use std::collections::BTreeMap;

use smithagents_core::plugin::PluginState;
use smithagents_plugin_protocol::SignInDecl;

use super::{status, Managed, PluginManager};
use crate::plugins::Origin;

/// One plugin's sign-in facts, as the sign-in service reads them.
#[derive(Debug, Clone)]
pub struct PluginSignIn {
    pub plugin_id: String,
    pub name: String,
    /// Shipped beside the daemon: its commands may run.
    pub builtin: bool,
    pub enabled: bool,
    /// The plugin declares `[provides.secrets]`.
    pub provider: bool,
    /// The plugin's state as it is held, with no command checked for it.
    pub state: PluginState,
    /// The manifest's `[sign_in]`, when it has one.
    pub decl: Option<SignInDecl>,
    /// The secret keys the sign-in is made of: `[sign_in]`'s, or every
    /// secret with hosts.
    pub keys: Vec<String>,
    /// Each declared secret's help, by key, for the secrets that have one.
    pub helps: BTreeMap<String, String>,
    /// Each declared command's label, by command name.
    pub labels: BTreeMap<String, String>,
}

impl PluginSignIn {
    fn of(plugin: &Managed) -> PluginSignIn {
        let manifest = &plugin.manifest;
        let (enabled, state) = {
            let live = plugin.live();
            (live.enabled, status::raw_state(plugin, &live))
        };
        let decl = manifest.sign_in().cloned();
        let keys = match &decl {
            Some(decl) => decl.secret_keys(manifest.secrets()),
            None => manifest
                .secrets()
                .iter()
                .filter(|secret| !secret.hosts.is_empty())
                .map(|secret| secret.key.clone())
                .collect(),
        };
        PluginSignIn {
            plugin_id: manifest.id().to_string(),
            name: manifest.name().to_owned(),
            builtin: plugin.origin == Origin::Builtin,
            enabled,
            provider: manifest.provides().secrets.is_some(),
            state,
            decl,
            keys,
            helps: manifest
                .secrets()
                .iter()
                .filter_map(|secret| Some((secret.key.clone(), secret.help.clone()?)))
                .collect(),
            labels: manifest
                .commands()
                .iter()
                .map(|command| (command.name.clone(), command.label.clone()))
                .collect(),
        }
    }
}

impl PluginManager {
    /// Every plugin's sign-in facts, sorted by id. Runs nothing: a plugin's
    /// state is the one it is held in, and no command is checked for it.
    pub async fn sign_in_plugins(&self) -> Vec<PluginSignIn> {
        self.inner.plugins.values().map(PluginSignIn::of).collect()
    }
}
