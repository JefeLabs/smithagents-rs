//! Which plugin holds each git host: decided once, when the plugin manager starts, whatever
//! each plugin's enabled state. Built-in plugins (the embedded ones first, as loaded) are
//! walked before installed ones; within each, in the order loaded. The first that names a
//! host holds it; a later one is told so, and holds only the hosts no earlier one named.

use std::collections::BTreeMap;

use smithagents_plugin_protocol::PullRequestBinding;

use super::{LoadedPlugin, Origin};

/// The plugin that holds a host, and what its role gives the daemon for it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostHolder {
    pub plugin_id: String,
    /// The secret `[provides.host] git` names, when the role has `git`.
    pub git_secret: Option<String>,
    /// The user name `[provides.host] git` gives git with the secret, when the role has `git`.
    pub git_user: Option<String>,
    /// The action `[provides.host] pull_request` binds, when the role has one.
    pub pull_request: Option<PullRequestBinding>,
    /// The address template `[provides.host] compare` gives, when the role has one.
    pub compare: Option<String>,
}

/// Every held host, by name.
#[derive(Debug, Clone, Default)]
pub(crate) struct HostClaims(BTreeMap<String, HostHolder>);

impl HostClaims {
    /// The holder of `host`, which is in lower case.
    pub(crate) fn holder(&self, host: &str) -> Option<&HostHolder> {
        self.0.get(host)
    }

    /// The hosts `plugin` holds whose role has `git`, by name.
    pub(crate) fn git_hosts(&self, plugin: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(_, holder)| holder.plugin_id == plugin && holder.git_secret.is_some())
            .map(|(host, _)| host.clone())
            .collect()
    }

    /// The hosts `plugin` holds whose role's `git` names the secret `key`, by name.
    pub(crate) fn git_hosts_of_secret(&self, plugin: &str, key: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(_, holder)| {
                holder.plugin_id == plugin && holder.git_secret.as_deref() == Some(key)
            })
            .map(|(host, _)| host.clone())
            .collect()
    }
}

/// The claims among `plugins`, and, aligned with `plugins` as given, the sentences of each
/// plugin that named a host an earlier one holds: `<host> is held by <name>, which declared
/// it first; this plugin's [provides.host] is not honoured for it.` (`<name>` the holder's
/// manifest name), one per such host, in the order its role names them.
pub(crate) fn decide(plugins: &[LoadedPlugin]) -> (HostClaims, Vec<Vec<String>>) {
    let mut walk: Vec<usize> = (0..plugins.len()).collect();
    // A stable sort: built-in plugins first, each group in the order loaded.
    walk.sort_by_key(|&index| plugins[index].origin == Origin::Installed);
    let mut claims = BTreeMap::new();
    // The index of the plugin that holds each host.
    let mut holders: BTreeMap<&str, usize> = BTreeMap::new();
    let mut sentences = vec![Vec::new(); plugins.len()];
    for index in walk {
        let Some(role) = plugins[index].manifest.provides().host.as_ref() else {
            continue;
        };
        for host in &role.hosts {
            if let Some(&first) = holders.get(host.as_str()) {
                sentences[index].push(format!(
                    "{host} is held by {}, which declared it first; this plugin's [provides.host] is not honoured for it.",
                    plugins[first].manifest.name()
                ));
                continue;
            }
            holders.insert(host, index);
            claims.insert(
                host.clone(),
                HostHolder {
                    plugin_id: plugins[index].manifest.id().to_string(),
                    git_secret: role.git.as_ref().map(|git| git.secret.clone()),
                    git_user: role.git.as_ref().map(|git| git.user.clone()),
                    pull_request: plugins[index].manifest.pull_request_binding(),
                    compare: role.compare.clone(),
                },
            );
        }
    }
    (HostClaims(claims), sentences)
}
