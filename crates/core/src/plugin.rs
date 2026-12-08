//! Plugin status and resource item types served by the API and carried by
//! events: what a plugin declares (tools, icons, views, typed fields), the
//! catalog of everything that can be composed, and pages of items and of a
//! field's values.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::action::ActionInfo;
use crate::ids::{AgentId, IntentId};
use crate::monitor::Monitor;

/// Where a plugin stands. On the wire: `{"kind": "<snake_case state>", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginState {
    Disabled,
    Ready,
    NeedsAuth {
        missing: Vec<String>,
        message: String,
    },
    NeedsSettings {
        message: String,
    },
    /// A command-line program the plugin depends on is missing or too old,
    /// or (for an installed plugin) its commands are not approved.
    NeedsSetup {
        commands: Vec<MissingCommand>,
        message: String,
    },
    Failed {
        message: String,
    },
    LoadFailed {
        message: String,
    },
}

/// A command a plugin needs, and how the user can get it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MissingCommand {
    /// The executable's name, such as `gh`.
    pub name: String,
    pub label: String,
    /// Why it cannot be used, such as `not installed`.
    pub reason: String,
    /// A page that explains how to install it.
    pub install_url: Option<String>,
    /// Installer name to package spec, such as `brew` to `gh`. The daemon can
    /// install a command with a `mise` entry when asked to.
    pub install: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ResourceStatus {
    pub kind: String,
    pub label: String,
    pub item_count: u64,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub last_run_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub last_ok_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub next_due_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub syncing: bool,
    /// What the resource is (`ticket`, `change`, ...), when it says and the
    /// daemon knows the shape.
    #[serde(default)]
    pub shape: Option<String>,
    /// Its typed fields, in the manifest's order, then those this daemon's
    /// vocabulary overrides add, in the overrides' order.
    #[serde(default)]
    pub fields: Vec<FieldInfo>,
}

/// An icon: a name from the app's catalog, which the app draws (or its
/// fallback for a name it does not have), or a file the daemon serves, by a
/// version that changes when its bytes do. On the wire:
/// `{"kind": "name", "name": ...}` or `{"kind": "file", "version": ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IconRef {
    Name { name: String },
    File { version: String },
}

/// A value an `enum` field is known to take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EnumValueInfo {
    pub value: String,
    pub label: String,
    /// `ok`, `warn`, `error`, `info` or `neutral`.
    pub tone: Option<String>,
    /// `todo`, `doing`, `done` or `dropped`, for a `status` field.
    pub category: Option<String>,
}

/// A typed field of a resource's items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FieldInfo {
    /// Its key in an item's `fields`.
    pub key: String,
    pub label: String,
    /// `text`, `number`, `bool`, `datetime`, `enum`, `tags`, `link` or `ref`.
    #[serde(rename = "type")]
    pub ty: String,
    /// A role of the catalog's vocabulary; a role the daemon does not know
    /// is not shown (the plugin's `not_honoured` says so).
    pub role: Option<String>,
    pub sortable: bool,
    pub filterable: bool,
    /// An `enum` field's known values.
    pub values: Vec<EnumValueInfo>,
    /// A `ref` field's resource kind.
    pub to: Option<String>,
    /// Whether this `ref` names the record's parent.
    pub parent: bool,
}

/// A sort: a field key, `title` or `updated_at`, and `asc` or `desc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SortInfo {
    pub by: String,
    pub dir: String,
}

/// The records a view's row expands to: those of `resource` whose parent is
/// the row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChildrenInfo {
    pub resource: String,
    pub columns: Vec<String>,
    pub sort: Option<SortInfo>,
}

/// How a tool shows one resource.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ViewInfo {
    /// A declared view's id, or for a resource's default view its kind.
    pub id: String,
    pub resource: String,
    /// Field keys, `title`, `url` or `updated_at`, in order.
    pub columns: Vec<String>,
    /// The default sort, filled in when the view declares none.
    pub sort: SortInfo,
    /// The filters the view offers.
    pub filters: Vec<String>,
    /// A preset filter, in the filter grammar of `Catalog::filter_grammar`.
    #[serde(rename = "where")]
    pub filter: Option<serde_json::Value>,
    pub children: Option<ChildrenInfo>,
}

/// An entry a plugin puts on the app's icon rail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ToolInfo {
    /// `<plugin id>:<tool id>`, which never changes once shipped.
    pub id: String,
    pub plugin_id: String,
    pub tool_id: String,
    pub label: String,
    /// The tool's own icon, else the plugin's, else none (the app's generic
    /// one). A file that was refused counts as none named. A file shown
    /// here is the one `GET /v1/plugins/{id}/tools/{tool}/icon` serves.
    pub icon: Option<IconRef>,
    /// `bottom` or `right`.
    pub placement: String,
    pub view: ViewInfo,
    /// The plugin's state.
    pub state: PluginState,
}

/// The distinct values of a field, for a filter's menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ValuesPage {
    pub values: Vec<String>,
    /// There are more than were given.
    pub more: bool,
}

/// A role of the vocabulary, and the field types that may carry it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoleInfo {
    pub name: String,
    pub types: Vec<String>,
}

/// A shape of the vocabulary, and the roles its resource's fields must have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ShapeInfo {
    pub name: String,
    pub needs: Vec<String>,
}

/// The words the daemon owns, which every plugin maps its own fields onto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Vocabulary {
    pub roles: Vec<RoleInfo>,
    pub shapes: Vec<ShapeInfo>,
    pub categories: Vec<String>,
    pub tones: Vec<String>,
}

/// An enabled plugin, as the catalog describes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CatalogPlugin {
    pub id: String,
    pub name: String,
    pub state: PluginState,
    pub resources: Vec<ResourceStatus>,
    /// The views it declares.
    pub views: Vec<ViewInfo>,
    /// The actions it declares, in the manifest's order. An older client
    /// ignores them.
    #[serde(default)]
    pub actions: Vec<ActionInfo>,
}

/// Everything that can be composed: `GET /v1/catalog`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Catalog {
    /// The version of the filter grammar the daemon reads.
    pub filter_grammar: u32,
    pub plugins: Vec<CatalogPlugin>,
    pub vocabulary: Vocabulary,
    /// The monitors of this daemon, a plugin's and a person's. An older
    /// client ignores them.
    #[serde(default)]
    pub monitors: Vec<Monitor>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SettingField {
    pub key: String,
    pub label: String,
    pub kind: String,
    pub required: bool,
}

/// A plugin as `GET /v1/plugins/{id}` shows it. A `plugin_updated` event
/// carries one without what the plugin declares ([`Self::for_event`]): no
/// resource's `fields` or `shape`, and no `tools`, `views`,
/// `not_honoured`, `provides`, `git_hosts` or `actions`. Read the status route
/// for those, and merge an event into it with [`Self::apply_event`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PluginStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub host: String,
    pub builtin: bool,
    pub enabled: bool,
    pub state: PluginState,
    pub hosts: Vec<String>,
    pub secrets: Vec<String>,
    pub settings: Vec<SettingField>,
    pub resources: Vec<ResourceStatus>,
    /// The plugin's own icon; none for none named or a file that was
    /// refused.
    #[serde(default)]
    pub icon: Option<IconRef>,
    /// The entries it puts on the icon rail, in the manifest's order.
    #[serde(default)]
    pub tools: Vec<ToolInfo>,
    /// The views it declares (not the default views of its tools).
    #[serde(default)]
    pub views: Vec<ViewInfo>,
    /// What loaded but is not honoured, and why: words of the vocabulary
    /// the daemon does not know, then icon files that were refused, then
    /// why an agent provider provides no agent program or an isolation
    /// provider no sandbox.
    #[serde(default)]
    pub not_honoured: Vec<String>,
    /// The categories its manifest declares, in this order: `context`
    /// (`[[resources]]` or `[[tools]]`), `agent` (`[provides.agent]`), `secrets`
    /// (`[provides.secrets]`), `isolation` (`[provides.isolation]`), `host`
    /// (`[provides.host]`). Empty for none. Never changes while the daemon
    /// runs, so `plugin_updated` leaves it out. An older client ignores it.
    #[serde(default)]
    pub provides: Vec<String>,
    /// The hosts it holds whose `[provides.host]` has `git`: git is given,
    /// while that plugin is on and can run, that secret for them, over HTTPS.
    /// Empty for none. Never changes while the daemon runs, so `plugin_updated`
    /// leaves it out. An older client ignores it.
    #[serde(default)]
    pub git_hosts: Vec<String>,
    /// The actions it declares, in the manifest's order. Never changes
    /// while the daemon runs, so `plugin_updated` leaves it out. An older
    /// client ignores it.
    #[serde(default)]
    pub actions: Vec<ActionInfo>,
}

impl PluginStatus {
    /// The status as a `plugin_updated` event carries it: without what the
    /// plugin declares, which is many times the rest (each resource's
    /// `fields` and `shape`, and the plugin's `tools`, `views`,
    /// `not_honoured`, `provides`, `git_hosts` and `actions`). Its state,
    /// counts, syncs, errors and icon stay. None of what it leaves out
    /// changes while the daemon runs, except each resource's `fields`, at a
    /// change of this daemon's vocabulary overrides: read the status route
    /// again after one.
    pub fn for_event(mut self) -> PluginStatus {
        for resource in &mut self.resources {
            resource.shape = None;
            resource.fields = Vec::new();
        }
        self.tools = Vec::new();
        self.views = Vec::new();
        self.not_honoured = Vec::new();
        self.provides = Vec::new();
        self.git_hosts = Vec::new();
        self.actions = Vec::new();
        self
    }

    /// Takes in the status a `plugin_updated` event carries, `self` being
    /// the full status a client holds (from `GET /v1/plugins/{id}`).
    /// Everything comes from `event` (state, counts, syncs, errors, icon and
    /// the rest) but what [`Self::for_event`] leaves out, which is kept from
    /// `self`: each resource's `shape` and `fields`, matched by kind, and
    /// the plugin's `tools`, `views`, `not_honoured`, `provides`, `git_hosts`
    /// and `actions`. A resource `self` does not have is taken as the event
    /// gives it. Each kept tool carries the plugin's state, so it takes the
    /// event's, as the status route would give it; nothing else about a
    /// tool changes. The `fields` it keeps are as the client last read them;
    /// they change at a change of this daemon's vocabulary overrides, after
    /// which the client reads the status route again.
    pub fn apply_event(&mut self, event: PluginStatus) {
        let held = std::mem::replace(self, event);
        self.tools = held.tools;
        for tool in &mut self.tools {
            tool.state = self.state.clone();
        }
        self.views = held.views;
        self.not_honoured = held.not_honoured;
        self.provides = held.provides;
        self.git_hosts = held.git_hosts;
        self.actions = held.actions;
        let mut declared: BTreeMap<String, (Option<String>, Vec<FieldInfo>)> = held
            .resources
            .into_iter()
            .map(|r| (r.kind, (r.shape, r.fields)))
            .collect();
        for resource in &mut self.resources {
            if let Some((shape, fields)) = declared.remove(&resource.kind) {
                resource.shape = shape;
                resource.fields = fields;
            }
        }
    }
}

/// What a daemon logs, once per agent provider per run, when it looks that
/// provider's command up because no flag gives its file. Every test home
/// that owns a daemon's log fails when it is dropped if this is there.
pub const AGENT_COMMAND_LOOKED_UP: &str =
    "an agent provider's command is looked up: no flag gives its file";

/// What a daemon logs, at `info`, when it begins to install mise from mise's
/// own published release into its user's home (no mise was found and a person
/// asked for an install). No test's daemon may: every test home that owns a
/// daemon's log fails when it is dropped if this is there, whatever its test
/// opted out of.
pub const MISE_INSTALL_STARTED: &str =
    "mise is not installed, so the daemon installs its published release for its own user";

/// One thing an install installs, as the install route names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InstallItem {
    /// `mise`, `Node.js`, or the command's label.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Where it goes, as a person reads it (`~/.local/bin/mise`); mise's only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// What `mise use --global` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
}

impl InstallItem {
    /// mise itself: its version and where it goes.
    pub fn mise(version: &str, place: &str) -> InstallItem {
        InstallItem {
            name: "mise".to_owned(),
            version: Some(version.to_owned()),
            place: Some(place.to_owned()),
            spec: None,
        }
    }

    /// Node.js, by the spec mise is given.
    pub fn node(spec: &str) -> InstallItem {
        InstallItem {
            name: "Node.js".to_owned(),
            version: None,
            place: None,
            spec: Some(spec.to_owned()),
        }
    }

    /// A plugin's command, by its label and the spec mise is given.
    pub fn command(label: &str, spec: &str) -> InstallItem {
        InstallItem {
            name: label.to_owned(),
            version: None,
            place: None,
            spec: Some(spec.to_owned()),
        }
    }

    /// As a sentence names it: `mise 2026.11.9`, `Node.js`, the label.
    pub fn said(&self) -> String {
        match &self.version {
            Some(version) => format!("{} {version}", self.name),
            None => self.name.clone(),
        }
    }
}

/// `GET /v1/plugins/{id}/commands/{name}/install`: what a `POST` would install now, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InstallPlan {
    pub will_install: Vec<InstallItem>,
}

/// `POST /v1/plugins/{id}/commands/{name}/install`: the plugin's status after
/// the install, and what the install installed. `installed` names what the
/// install installed, in order (mise, Node.js, the command); whether the
/// command itself now runs is `plugin`'s state (checked again after `mise
/// use`): the install did not make the
/// command usable when that state is `needs_setup` and names the command;
/// any other state that is not `ready` (such as a plugin that is turned
/// off, or one that waits for a sign-in or a setting) says why the plugin
/// does not run although the command was installed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InstallAnswer {
    pub plugin: PluginStatus,
    pub installed: Vec<InstallItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ResourceItem {
    pub id: String,
    pub title: String,
    pub url: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub updated_at: Option<DateTime<Utc>>,
    pub version: Option<String>,
    pub fields: serde_json::Value,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub synced_at: DateTime<Utc>,
}

/// A record of a plugin, by its address.
///
/// The three members are a plugin's text, and this type neither bounds nor
/// cleans them: they are checked where they enter the daemon and shown
/// only through [`crate::text::line`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordRef {
    pub plugin_id: String,
    pub resource: String,
    pub id: String,
}

/// `GET /v1/plugins/{id}/resources/{kind}/links`: the open agents and the
/// intents a stored record links to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordLinks {
    pub agents: Vec<AgentId>,
    pub intents: Vec<IntentId>,
}

/// Query parameters for `GET /v1/plugins/{id}/resources/{kind}/links`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordLinksQuery {
    /// The record's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ItemsPage {
    pub items: Vec<ResourceItem>,
    pub next: Option<String>,
}

/// What `Client::plugin_items` asks of a listing; each part is optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginItemsParams {
    /// Items a page: 1 to 200, 50 when absent.
    pub limit: Option<u32>,
    /// The `next` of the previous page of the same query.
    pub after: Option<String>,
    /// Text the title holds, ignoring case.
    pub q: Option<String>,
    /// `field` (ascending), `field:asc` or `field:desc`, where `field` is
    /// `title`, `updated_at` or a sortable field. Newest first when absent.
    pub sort: Option<String>,
    /// An object of field key to condition, in the filter grammar.
    pub filter: Option<serde_json::Value>,
    /// A record id: only the records whose parent it is.
    pub parent: Option<String>,
}

/// Query parameters for `GET /v1/plugins/{id}/resources/{kind}/items`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ItemsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// A JSON object, as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// Query parameters for `GET /v1/plugins/{id}/resources/{kind}/values`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ValuesQuery {
    pub field: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{AppliesToInfo, InputInfo};

    #[test]
    fn needs_setup_on_the_wire() {
        let state = PluginState::NeedsSetup {
            commands: vec![MissingCommand {
                name: "gh".into(),
                label: "GitHub CLI".into(),
                reason: "not installed".into(),
                install_url: Some("https://cli.github.com".into()),
                install: [("brew".to_string(), "gh".to_string())].into(),
            }],
            message: "needs GitHub CLI (gh): not installed".into(),
        };
        let json = r#"{"kind":"needs_setup","commands":[{"name":"gh","label":"GitHub CLI","reason":"not installed","install_url":"https://cli.github.com","install":{"brew":"gh"}}],"message":"needs GitHub CLI (gh): not installed"}"#;
        assert_eq!(serde_json::to_string(&state).unwrap(), json);
        assert_eq!(serde_json::from_str::<PluginState>(json).unwrap(), state);
    }

    #[test]
    fn an_install_item_says_only_what_it_has() {
        let json = |i: &InstallItem| serde_json::to_value(i).unwrap();
        let mise = InstallItem::mise("2026.11.9", "~/.local/bin/mise");
        let node = InstallItem::node("node@lts");
        let browser = InstallItem::command("agent-browser", "npm:agent-browser");
        assert_eq!(
            json(&mise),
            serde_json::json!({"name": "mise", "version": "2026.11.9", "place": "~/.local/bin/mise"})
        );
        assert_eq!(
            json(&node),
            serde_json::json!({"name": "Node.js", "spec": "node@lts"})
        );
        assert_eq!(
            json(&browser),
            serde_json::json!({"name": "agent-browser", "spec": "npm:agent-browser"})
        );
        assert_eq!(
            [mise.said(), node.said(), browser.said()],
            ["mise 2026.11.9", "Node.js", "agent-browser"]
        );
        for item in [mise, node, browser] {
            assert_eq!(
                serde_json::from_value::<InstallItem>(json(&item)).unwrap(),
                item
            );
        }
    }

    /// A status as a daemon built before tools, views and typed fields sent
    /// it.
    const OLDER_STATUS: &str = r#"{"id":"github","name":"GitHub","version":"1.0.0","host":"wasm","builtin":true,"enabled":true,"state":{"kind":"ready"},"hosts":["api.github.com"],"secrets":[],"settings":[],"resources":[{"kind":"issues","label":"Issues","item_count":4,"last_run_at":null,"last_ok_at":null,"next_due_at":null,"last_error":null,"syncing":false}]}"#;

    #[test]
    fn a_status_from_an_older_daemon_still_reads_and_round_trips() {
        let status: PluginStatus = serde_json::from_str(OLDER_STATUS).unwrap();
        assert_eq!(status.icon, None);
        assert!(status.tools.is_empty());
        assert!(status.views.is_empty());
        assert!(status.not_honoured.is_empty());
        assert!(status.provides.is_empty());
        assert!(status.git_hosts.is_empty());
        assert_eq!(status.resources[0].shape, None);
        assert!(status.resources[0].fields.is_empty());
        assert!(status.actions.is_empty());

        let json = serde_json::to_string(&status).unwrap();
        assert_eq!(serde_json::from_str::<PluginStatus>(&json).unwrap(), status);
    }

    /// [`OLDER_STATUS`] with every member a newer daemon adds set.
    fn declared_status() -> PluginStatus {
        let sort = SortInfo {
            by: "updated_at".into(),
            dir: "desc".into(),
        };
        let view = ViewInfo {
            id: "issues".into(),
            resource: "issue".into(),
            columns: vec!["title".into()],
            sort: sort.clone(),
            filters: vec!["status".into()],
            filter: Some(serde_json::json!({"status": ["open"]})),
            children: Some(ChildrenInfo {
                resource: "comment".into(),
                columns: vec!["title".into()],
                sort: Some(sort),
            }),
        };
        let mut status: PluginStatus = serde_json::from_str(OLDER_STATUS).unwrap();
        status.icon = Some(IconRef::File {
            version: "00ff00ff00ff00ff".into(),
        });
        status.tools = vec![ToolInfo {
            id: "github:issues".into(),
            plugin_id: "github".into(),
            tool_id: "issues".into(),
            label: "Issues".into(),
            icon: Some(IconRef::Name {
                name: "circle-dot".into(),
            }),
            placement: "bottom".into(),
            view: view.clone(),
            state: PluginState::Ready,
        }];
        status.views = vec![view];
        status.not_honoured = vec!["a note".into()];
        status.provides = vec!["context".into()];
        status.git_hosts = vec!["git.example.com".into()];
        status.resources[0].shape = Some("ticket".into());
        status.resources[0].fields = vec![FieldInfo {
            key: "status".into(),
            label: "Status".into(),
            ty: "enum".into(),
            role: Some("status".into()),
            sortable: false,
            filterable: true,
            values: vec![EnumValueInfo {
                value: "open".into(),
                label: "Open".into(),
                tone: Some("ok".into()),
                category: Some("todo".into()),
            }],
            to: None,
            parent: false,
        }];
        status.actions = vec![ActionInfo {
            id: "comment".into(),
            label: "Comment".into(),
            effect: "remote".into(),
            applies_to: Some(AppliesToInfo {
                resources: vec!["issues".into()],
                scope: "row".into(),
            }),
            inputs: vec![InputInfo {
                key: "body".into(),
                label: "Comment".into(),
                ty: "text".into(),
                multiline: true,
                required: true,
                values: Vec::new(),
                options_from: None,
            }],
        }];
        status
    }

    #[test]
    fn what_a_plugin_declares_on_the_wire() {
        let status = declared_status();
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(
            value["icon"],
            serde_json::json!({"kind": "file", "version": "00ff00ff00ff00ff"})
        );
        assert_eq!(
            value["tools"][0]["icon"],
            serde_json::json!({"kind": "name", "name": "circle-dot"})
        );
        assert_eq!(
            value["views"][0]["where"],
            serde_json::json!({"status": ["open"]})
        );
        assert_eq!(value["resources"][0]["fields"][0]["type"], "enum");
        assert_eq!(value["provides"], serde_json::json!(["context"]));
        assert_eq!(
            value["actions"][0]["applies_to"],
            serde_json::json!({"resources": ["issues"], "scope": "row"})
        );
        assert_eq!(value["actions"][0]["inputs"][0]["type"], "text");
        assert_eq!(
            serde_json::from_value::<PluginStatus>(value).unwrap(),
            status
        );
    }

    #[test]
    fn an_events_status_leaves_out_what_the_plugin_declares() {
        let status = declared_status();
        let event = status.clone().for_event();
        assert!(event.tools.is_empty() && event.views.is_empty());
        assert!(event.not_honoured.is_empty());
        assert!(event.provides.is_empty());
        assert!(event.git_hosts.is_empty());
        assert_eq!(event.resources[0].shape, None);
        assert!(event.resources[0].fields.is_empty());
        assert!(event.actions.is_empty());

        // Everything else is the status's.
        let mut rest = status;
        rest.tools.clear();
        rest.views.clear();
        rest.not_honoured.clear();
        rest.provides.clear();
        rest.git_hosts.clear();
        rest.actions.clear();
        rest.resources[0].shape = None;
        rest.resources[0].fields.clear();
        assert_eq!(event, rest);
        assert!(event.icon.is_some());
    }

    #[test]
    fn an_events_status_merged_into_the_full_one_gives_it_back() {
        let full = declared_status();
        let mut held = full.clone();
        held.apply_event(full.clone().for_event());
        assert_eq!(held, full);
    }

    #[test]
    fn a_merged_event_brings_its_state_and_counts_and_keeps_the_declarations() {
        let full = declared_status();
        let mut event = full.clone().for_event();
        event.state = PluginState::Failed {
            message: "down".into(),
        };
        event.resources[0].item_count = 9;
        event.resources[0].syncing = true;
        event.resources[0].last_error = Some("timed out".into());

        let mut held = full.clone();
        held.apply_event(event);
        assert_eq!(
            held.state,
            PluginState::Failed {
                message: "down".into()
            }
        );
        let issues = &held.resources[0];
        assert_eq!(issues.item_count, 9);
        assert!(issues.syncing);
        assert_eq!(issues.last_error.as_deref(), Some("timed out"));
        // What the event leaves out is the held status's.
        assert_eq!(issues.shape, full.resources[0].shape);
        assert_eq!(issues.fields, full.resources[0].fields);
        // The held tools, each with the plugin's new state, as the status
        // route would give them; nothing else about a tool changes.
        let mut tools = full.tools.clone();
        for tool in &mut tools {
            tool.state = held.state.clone();
        }
        assert_eq!(held.tools, tools);
        assert_ne!(held.tools, full.tools);
        assert_eq!(held.views, full.views);
        assert_eq!(held.not_honoured, full.not_honoured);
        assert_eq!(held.git_hosts, full.git_hosts);
        assert_eq!(held.actions, full.actions);
    }

    #[test]
    fn a_resource_the_held_status_lacks_is_taken_as_it_comes() {
        let full = declared_status();
        let mut event = full.clone().for_event();
        let mut added = event.resources[0].clone();
        added.kind = "pulls".into();
        added.item_count = 2;
        event.resources.push(added.clone());

        let mut held = full.clone();
        held.apply_event(event);
        assert_eq!(held.resources.len(), 2);
        assert_eq!(held.resources[0], full.resources[0]);
        assert_eq!(held.resources[1], added);
    }

    #[test]
    fn a_catalogs_plugin_from_an_older_daemon_reads_with_no_actions() {
        let older =
            r#"{"id":"github","name":"GitHub","state":{"kind":"ready"},"resources":[],"views":[]}"#;
        let plugin: CatalogPlugin = serde_json::from_str(older).unwrap();
        assert!(plugin.actions.is_empty());
        let json = serde_json::to_string(&plugin).unwrap();
        assert_eq!(
            serde_json::from_str::<CatalogPlugin>(&json).unwrap(),
            plugin
        );
    }
}
