//! What the shell's model holds of the daemon's plugins: each plugin's
//! status and the tools, as the link loads them at connect and the daemon's
//! events change them, and a data revision for each resource that tells an
//! open table when to read its records again. GPUI-free; the
//! [`ShellModel`](crate::model::ShellModel) drives it.

use std::collections::{BTreeMap, BTreeSet};

use smithagents_core::plugin::{PluginStatus, ResourceStatus, ToolInfo};

/// The plugins and the tools of one daemon, as the model has them.
#[derive(Debug, Clone, Default)]
pub struct PluginsModel {
    /// Every plugin's status, as the last load gave it with the events since
    /// merged in; `None` before a load, and after one that failed.
    statuses: Option<Vec<PluginStatus>>,
    /// In the daemon's rail order; empty while the statuses are not known.
    tools: Vec<ToolInfo>,
    /// Each resource's data revision, by plugin and kind. Never lowered, and
    /// kept when the statuses are dropped, so a value is never seen twice.
    revisions: BTreeMap<(String, String), u64>,
}

impl PluginsModel {
    /// A `PluginsLoaded` was applied, and no `PluginsUnknown` since.
    pub fn known(&self) -> bool {
        self.statuses.is_some()
    }

    /// The tools in the daemon's rail order; empty while not known.
    pub fn tools(&self) -> &[ToolInfo] {
        &self.tools
    }

    /// A tool by its full id (`<plugin>:<tool>`).
    pub fn tool(&self, id: &str) -> Option<&ToolInfo> {
        self.tools.iter().find(|t| t.id == id)
    }

    /// A plugin's status, while known.
    pub fn plugin(&self, id: &str) -> Option<&PluginStatus> {
        self.statuses.as_ref()?.iter().find(|p| p.id == id)
    }

    /// A resource of a plugin, while known.
    pub fn resource(&self, plugin: &str, kind: &str) -> Option<&ResourceStatus> {
        self.plugin(plugin)?
            .resources
            .iter()
            .find(|r| r.kind == kind)
    }

    /// Moves when the resource's records may have changed; 0 before. It is
    /// raised for every resource by each load, for a resource by a
    /// `resource_synced` that names it and by a `plugin_updated` that changes
    /// its count, and for every resource under it (by its parent refs) by a
    /// `resource_synced` that removed records, whose children the daemon
    /// removed with them and names in no event.
    pub fn data_revision(&self, plugin: &str, kind: &str) -> u64 {
        self.revisions
            .get(&(plugin.to_owned(), kind.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    /// Takes in `plugins` and `tools` in place of what is held (a
    /// `PluginsLoaded`), and raises the data revision of every resource it
    /// lists or that was ever held: the records may have changed while
    /// nothing was followed. Returns whether anything held changed, which a
    /// load always does once any resource was ever held; before that, only
    /// when the plugins or the tools differ.
    pub(crate) fn load(&mut self, plugins: Vec<PluginStatus>, tools: Vec<ToolInfo>) -> bool {
        let mut raised: BTreeSet<(String, String)> = self.revisions.keys().cloned().collect();
        raised.extend(
            plugins
                .iter()
                .flat_map(|p| p.resources.iter().map(|r| (p.id.clone(), r.kind.clone()))),
        );
        let changed =
            !raised.is_empty() || self.statuses.as_ref() != Some(&plugins) || self.tools != tools;
        for key in raised {
            *self.revisions.entry(key).or_default() += 1;
        }
        self.statuses = Some(plugins);
        self.tools = tools;
        changed
    }

    /// Drops the statuses and the tools (a `PluginsUnknown`); returns
    /// whether any were held.
    pub(crate) fn forget(&mut self) -> bool {
        let held = self.statuses.take().is_some() || !self.tools.is_empty();
        self.tools.clear();
        held
    }

    /// Takes in `tools` in place of the tools held (a `ToolsLoaded`),
    /// unless the statuses are not known: tools alone are not taken. Returns
    /// whether the tools changed.
    pub(crate) fn load_tools(&mut self, tools: Vec<ToolInfo>) -> bool {
        if !self.known() || self.tools == tools {
            return false;
        }
        self.tools = tools;
        true
    }

    /// Takes each resource's `fields` from `statuses` in place of those held,
    /// matched by plugin id and resource kind; a plugin or a resource not held
    /// is skipped. Nothing else is taken: not a count, a state, a sync time, a
    /// shape, a tool or an action (a read may have begun before a later event),
    /// and no data revision moves. Returns whether any held field list changed.
    pub(crate) fn take_fields(&mut self, statuses: Vec<PluginStatus>) -> bool {
        let Some(held) = self.statuses.as_mut() else {
            return false;
        };
        let mut changed = false;
        for read in statuses {
            let Some(plugin) = held.iter_mut().find(|p| p.id == read.id) else {
                continue;
            };
            for read in read.resources {
                let Some(resource) = plugin.resources.iter_mut().find(|r| r.kind == read.kind)
                else {
                    continue;
                };
                if resource.fields != read.fields {
                    resource.fields = read.fields;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Merges the status a `plugin_updated` event carries into the held
    /// status of its plugin ([`PluginStatus::apply_event`]), so what the
    /// event leaves out (fields, shape, tools, views) stays; the plugin's
    /// entries among the tools take its state. An event of a plugin not
    /// held is ignored. Returns whether anything held changed.
    pub(crate) fn apply_update(&mut self, event: PluginStatus) -> bool {
        let Some(held) = self
            .statuses
            .as_mut()
            .and_then(|statuses| statuses.iter_mut().find(|p| p.id == event.id))
        else {
            return false;
        };
        let before = held.clone();
        held.apply_event(event);
        let mut changed = *held != before;
        let counted = held.resources.iter().filter(|r| {
            before
                .resources
                .iter()
                .find(|old| old.kind == r.kind)
                .is_none_or(|old| old.item_count != r.item_count)
        });
        for resource in counted {
            *self
                .revisions
                .entry((held.id.clone(), resource.kind.clone()))
                .or_default() += 1;
            changed = true;
        }
        for tool in self.tools.iter_mut().filter(|t| t.plugin_id == held.id) {
            if tool.state != held.state {
                tool.state = held.state.clone();
                changed = true;
            }
        }
        changed
    }

    /// Takes in a `resource_synced` event: raises `resource`'s data
    /// revision and, when the run removed records (`deleted`), that of every
    /// resource of the plugin under it, by its parent refs. An event of a
    /// plugin not held is ignored. Returns whether a revision moved.
    pub(crate) fn apply_synced(&mut self, plugin: &str, resource: &str, deleted: u32) -> bool {
        let Some(status) = self.plugin(plugin) else {
            return false;
        };
        let mut raised = vec![resource.to_owned()];
        if deleted > 0 {
            raised.extend(
                status
                    .resources
                    .iter()
                    .filter(|r| r.kind != resource && descends_from(status, &r.kind, resource))
                    .map(|r| r.kind.clone()),
            );
        }
        for kind in raised {
            *self.revisions.entry((plugin.to_owned(), kind)).or_default() += 1;
        }
        true
    }
}

/// Whether following `kind`'s parent refs (`ref` fields with `parent` set),
/// and theirs, reaches `ancestor`. A loop of refs ends the search.
fn descends_from(status: &PluginStatus, kind: &str, ancestor: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![kind];
    while let Some(kind) = next.pop() {
        if !seen.insert(kind) {
            continue;
        }
        let Some(resource) = status.resources.iter().find(|r| r.kind == kind) else {
            continue;
        };
        for parent in resource
            .fields
            .iter()
            .filter(|f| f.parent)
            .filter_map(|f| f.to.as_deref())
        {
            if parent == ancestor {
                return true;
            }
            next.push(parent);
        }
    }
    false
}
