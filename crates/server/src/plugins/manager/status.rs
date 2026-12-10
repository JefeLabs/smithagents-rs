//! What the API and events say about a plugin: its state, and what it
//! declares (tools, icons, views, typed fields, actions), in the wire types
//! of `smithagents_core::plugin` and `smithagents_core::action`.

use smithagents_core::action::{ActionInfo, AppliesToInfo, InputInfo, MAX_MESSAGE_BYTES};
use smithagents_core::plugin::{
    ChildrenInfo, EnumValueInfo, FieldInfo, IconRef, MissingCommand, PluginState, PluginStatus,
    ResourceStatus, RoleInfo, ShapeInfo, SortInfo, ToolInfo, ViewInfo, Vocabulary,
};
use smithagents_plugin_protocol::text::{line, ELLIPSIS};
use smithagents_plugin_protocol::{
    ActionDecl, Category, EnumValue, FieldDecl, InputDecl, Manifest, ResourceDecl, Role, Shape,
    SortDecl, Tone, ViewDecl,
};

use super::{commands, Inner, Live, Managed, Problem, ShownIcon, UNREADABLE_STATE};
use crate::plugins::{settings, Origin};

/// Text from a plugin, a guest or an error, made fit for an API response, an
/// event or a log: one [`line`], each hidden character
/// ([`smithagents_plugin_protocol::text::hidden`]) a space and each run of
/// white space one space, trimmed, and cut to 1 KiB on a character boundary,
/// ending in an ellipsis when cut. Reads no further than it keeps, and never
/// more than [`MAX_READ_CHARS`](smithagents_plugin_protocol::text::MAX_READ_CHARS)
/// characters.
pub(crate) fn clean_message(text: &str) -> String {
    let shown = line(text, MAX_MESSAGE_BYTES);
    if shown.len() <= MAX_MESSAGE_BYTES {
        return shown;
    }
    let mut end = MAX_MESSAGE_BYTES - ELLIPSIS.len_utf8();
    while !shown.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = shown[..end].trim_end().to_owned();
    out.push(ELLIPSIS);
    out
}

/// [`clean_message`]'s cleaning without its byte cap, for user text the
/// caller bounds by characters itself: one [`line`], cut only where `line`
/// stops reading, past
/// [`MAX_READ_CHARS`](smithagents_plugin_protocol::text::MAX_READ_CHARS)
/// characters.
pub(crate) fn clean_text(text: &str) -> String {
    line(text, usize::MAX)
}

/// `state` with every message through [`clean_message`], here as well as
/// where it is made, so none can reach a response or an event uncapped.
fn clean_state(state: PluginState) -> PluginState {
    match state {
        PluginState::Disabled => PluginState::Disabled,
        PluginState::Ready => PluginState::Ready,
        PluginState::NeedsAuth { missing, message } => PluginState::NeedsAuth {
            missing,
            message: clean_message(&message),
        },
        PluginState::NeedsSettings { message } => PluginState::NeedsSettings {
            message: clean_message(&message),
        },
        PluginState::NeedsSetup { commands, message } => PluginState::NeedsSetup {
            commands: commands
                .into_iter()
                .map(|c| MissingCommand {
                    label: clean_message(&c.label),
                    reason: clean_message(&c.reason),
                    ..c
                })
                .collect(),
            message: clean_message(&message),
        },
        PluginState::Failed { message } => PluginState::Failed {
            message: clean_message(&message),
        },
        PluginState::LoadFailed { message } => PluginState::LoadFailed {
            message: clean_message(&message),
        },
    }
}

/// The plugin's state: unreadable stored state, a load failure or unapproved
/// commands first (enabling does not clear them), then disabled, then invalid
/// settings, then a problem a run met. A plugin without resources never runs:
/// see [`settle_state`] for its commands.
pub(super) fn raw_state(plugin: &Managed, live: &Live) -> PluginState {
    if plugin.is_unreadable() {
        return PluginState::LoadFailed {
            message: UNREADABLE_STATE.to_string(),
        };
    }
    if let Err(message) = &plugin.loaded {
        return PluginState::LoadFailed {
            message: message.clone(),
        };
    }
    if plugin.unapproved_commands {
        return PluginState::NeedsSetup {
            commands: commands::unapproved(&plugin.manifest),
            message: commands::UNAPPROVED.to_string(),
        };
    }
    if !live.enabled {
        return PluginState::Disabled;
    }
    if let Some(message) = &live.settings_error {
        return PluginState::NeedsSettings {
            message: message.clone(),
        };
    }
    match &live.problem {
        None => PluginState::Ready,
        Some(Problem::NeedsAuth { missing, message }) => PluginState::NeedsAuth {
            missing: missing.clone(),
            message: message.clone(),
        },
        Some(Problem::NeedsSettings { message }) => PluginState::NeedsSettings {
            message: message.clone(),
        },
        Some(Problem::NeedsSetup { commands, message }) => PluginState::NeedsSetup {
            commands: commands.clone(),
            message: message.clone(),
        },
    }
}

/// `state` as the status shows it. A plugin with resources checks its
/// commands before a run, and its state says what the last run found. One
/// without resources never runs, so when it would otherwise be ready, its
/// commands are checked here (a check is trusted for 60 s): a missing one
/// makes it `NeedsSetup`, which is advice and holds nothing back. Every
/// message is cleaned.
async fn settle_state(inner: &Inner, plugin: &Managed, state: PluginState) -> PluginState {
    if plugin.manifest.resources().is_empty() && state == PluginState::Ready {
        let missing = commands::missing_commands(inner, plugin).await;
        if !missing.is_empty() {
            return clean_state(PluginState::NeedsSetup {
                message: commands::setup_message(&missing),
                commands: missing,
            });
        }
    }
    clean_state(state)
}

/// The plugin's status; its state as [`settle_state`] says.
pub(super) async fn status(inner: &Inner, plugin: &Managed) -> PluginStatus {
    let (enabled, state, resources) = {
        let live = plugin.live();
        let resources: Vec<_> = live
            .resources
            .iter()
            .map(|r| (r.kind.clone(), r.sync.clone(), r.running.is_some()))
            .collect();
        (live.enabled, raw_state(plugin, &live), resources)
    };
    let manifest = &plugin.manifest;
    // The resources' fields are what this daemon reads records by; the rest
    // of the status is the plugin's own.
    let effective = plugin.effective();
    let state = settle_state(inner, plugin, state).await;
    let mut statuses = Vec::with_capacity(resources.len());
    // `effective_decl` is the resource with the overrides applied; `manifest`
    // above is the plugin's own: only the resource's fields come from the first.
    for (effective_decl, (kind, sync, syncing)) in
        effective.manifest.resources().iter().zip(resources)
    {
        let item_count = match inner.store.count_items(&plugin.id, &kind).await {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(plugin = %plugin.id, resource = %kind, "cannot count items: {e}");
                0
            }
        };
        statuses.push(ResourceStatus {
            kind,
            label: effective_decl.label.clone(),
            item_count,
            last_run_at: sync.last_run_at,
            last_ok_at: sync.last_ok_at,
            next_due_at: sync.next_due_at,
            last_error: sync.last_error.as_deref().map(clean_message),
            syncing,
            shape: known_shape(effective_decl),
            fields: effective_decl.fields.iter().map(field_info).collect(),
        });
    }
    PluginStatus {
        id: plugin.id.clone(),
        name: manifest.name().to_owned(),
        version: manifest.version().to_string(),
        host: manifest.host().to_string(),
        builtin: plugin.origin == Origin::Builtin,
        enabled,
        hosts: manifest.hosts().to_vec(),
        secrets: manifest.secrets().iter().map(|s| s.key.clone()).collect(),
        settings: settings::fields(manifest),
        resources: statuses,
        icon: icon_ref(plugin.shown_icon(None)),
        tools: tool_infos(plugin, &state),
        views: manifest.views().iter().map(view_info).collect(),
        not_honoured: plugin.not_honoured.clone(),
        provides: provides(manifest),
        git_hosts: inner.hosts.git_hosts(&plugin.id),
        state,
        actions: manifest.actions().iter().map(action_info).collect(),
    }
}

/// The categories `manifest` declares, in the design's order: `context`
/// (resources or tools), `agent`, `secrets`, `isolation`, `host`. What it
/// declares, whatever its state: a plugin that is disabled, not honoured or
/// needs setup lists its categories all the same.
fn provides(manifest: &Manifest) -> Vec<String> {
    let mut categories = Vec::new();
    if !manifest.resources().is_empty() || !manifest.tools().is_empty() {
        categories.push("context".to_owned());
    }
    if manifest.provides().agent.is_some() {
        categories.push("agent".to_owned());
    }
    if manifest.provides().secrets.is_some() {
        categories.push("secrets".to_owned());
    }
    if manifest.provides().isolation.is_some() {
        categories.push("isolation".to_owned());
    }
    if manifest.provides().host.is_some() {
        categories.push("host".to_owned());
    }
    categories
}

/// The plugin's tools, each with the plugin's state as its status shows it.
/// A plugin that declares no tools answers none before its state is read,
/// so reading the rail checks none of its commands.
pub(super) async fn tools(inner: &Inner, plugin: &Managed) -> Vec<ToolInfo> {
    if plugin.manifest.tools().is_empty() {
        return Vec::new();
    }
    let state = raw_state(plugin, &plugin.live());
    let state = settle_state(inner, plugin, state).await;
    tool_infos(plugin, &state)
}

/// A shown icon as the API names it: a file by its version.
fn icon_ref(shown: Option<ShownIcon<'_>>) -> Option<IconRef> {
    Some(match shown? {
        ShownIcon::Name(name) => IconRef::Name {
            name: name.to_owned(),
        },
        ShownIcon::File(icon) => IconRef::File {
            version: icon.version.clone(),
        },
    })
}

/// The plugin's tools in the manifest's order, each with `state` and the
/// icon it shows.
fn tool_infos(plugin: &Managed, state: &PluginState) -> Vec<ToolInfo> {
    let manifest = &plugin.manifest;
    manifest
        .tools()
        .iter()
        .filter_map(|t| {
            // Every tool of a parsed manifest has one.
            let view = manifest.tool_view(t)?;
            Some(ToolInfo {
                id: format!("{}:{}", plugin.id, t.id),
                plugin_id: plugin.id.clone(),
                tool_id: t.id.clone(),
                label: t.label.clone(),
                icon: icon_ref(plugin.shown_icon(Some(t))),
                placement: t.placement.name().to_owned(),
                view: view_info(&view),
                state: state.clone(),
            })
        })
        .collect()
}

/// A view, with its sort and its children's filled in when they declare
/// none.
fn view_info(v: &ViewDecl) -> ViewInfo {
    ViewInfo {
        id: v.id.clone(),
        resource: v.resource.clone(),
        columns: v.columns.clone(),
        sort: sort_info(&v.sort_or_default()),
        filters: v.filters.clone(),
        filter: v.filter.clone(),
        children: v.children.as_ref().map(|c| ChildrenInfo {
            resource: c.resource.clone(),
            columns: c.columns.clone(),
            sort: Some(sort_info(&c.sort_or_default())),
        }),
    }
}

fn sort_info(sort: &SortDecl) -> SortInfo {
    SortInfo {
        by: sort.by.clone(),
        dir: sort.dir.name().to_owned(),
    }
}

/// The resource's shape, if the daemon knows it. One it does not know is
/// not honoured, which the plugin's notes say, and is not shown: a word
/// from the manifest at any length.
fn known_shape(r: &ResourceDecl) -> Option<String> {
    let shape = r.shape.as_deref().and_then(Shape::parse)?;
    Some(shape.name().to_owned())
}

/// A field; a role or a category the daemon does not know is not shown, as
/// for [`known_shape`].
fn field_info(f: &FieldDecl) -> FieldInfo {
    FieldInfo {
        key: f.key.clone(),
        label: f.label.clone(),
        ty: f.ty.name().to_owned(),
        role: f
            .role
            .as_deref()
            .and_then(Role::parse)
            .map(|role| role.name().to_owned()),
        sortable: f.sortable,
        filterable: f.filterable,
        values: f.values.iter().map(enum_value_info).collect(),
        to: f.to.clone(),
        parent: f.parent,
    }
}

fn enum_value_info(v: &EnumValue) -> EnumValueInfo {
    EnumValueInfo {
        value: v.value.clone(),
        label: v.label.clone(),
        tone: v.tone.map(|tone| tone.name().to_owned()),
        category: v
            .category
            .as_deref()
            .and_then(Category::parse)
            .map(|category| category.name().to_owned()),
    }
}

/// Every word of the vocabulary this build knows, in the order it
/// declares them.
pub(super) fn vocabulary() -> Vocabulary {
    Vocabulary {
        roles: Role::ALL
            .iter()
            .map(|role| RoleInfo {
                name: role.name().to_owned(),
                types: role.types().iter().map(|ty| ty.name().to_owned()).collect(),
            })
            .collect(),
        shapes: Shape::ALL
            .iter()
            .map(|shape| ShapeInfo {
                name: shape.name().to_owned(),
                needs: shape
                    .needs()
                    .iter()
                    .map(|role| role.name().to_owned())
                    .collect(),
            })
            .collect(),
        categories: Category::ALL.iter().map(|c| c.name().to_owned()).collect(),
        tones: Tone::ALL
            .iter()
            .map(|tone| tone.name().to_owned())
            .collect(),
    }
}

/// An action as a status and the catalog show it: what the manifest
/// declares, without how it is fulfilled.
fn action_info(a: &ActionDecl) -> ActionInfo {
    ActionInfo {
        id: a.id.clone(),
        label: a.label.clone(),
        effect: a.effect.name().to_owned(),
        applies_to: a.applies_to.as_ref().map(|to| AppliesToInfo {
            resources: to.resources.clone(),
            scope: to.scope.name().to_owned(),
        }),
        inputs: a.inputs.iter().map(input_info).collect(),
    }
}

/// An action's input; an `enum` input's values as a field's are shown.
fn input_info(i: &InputDecl) -> InputInfo {
    InputInfo {
        key: i.key.clone(),
        label: i.label.clone(),
        ty: i.ty.name().to_owned(),
        multiline: i.multiline,
        required: i.required,
        values: i.values.iter().map(enum_value_info).collect(),
        options_from: i.options_from.as_ref().map(|o| o.resource.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_one_line_without_hidden_characters() {
        assert_eq!(clean_message("plain text é"), "plain text é");
        assert_eq!(clean_message("a\nb\r\tc\u{1b}[0m\u{7f}\u{85}"), "a b c [0m");
        assert_eq!(clean_message("x\u{2028}y\u{202e}z\u{2066}"), "x y z");
        assert_eq!(clean_message("zero\u{200b}width\u{3164}"), "zero width");
    }

    #[test]
    fn long_text_is_cut_to_one_kib_on_a_character_boundary() {
        let exact = "a".repeat(MAX_MESSAGE_BYTES);
        assert_eq!(clean_message(&exact), exact);

        let cut = clean_message(&"a".repeat(MAX_MESSAGE_BYTES + 1));
        assert_eq!(cut.len(), MAX_MESSAGE_BYTES);
        assert!(cut.ends_with(ELLIPSIS));

        // Two-byte characters: the cut never splits one.
        let cut = clean_message(&"é".repeat(MAX_MESSAGE_BYTES));
        assert!(cut.len() <= MAX_MESSAGE_BYTES);
        assert!(cut.ends_with(ELLIPSIS));
        assert!(cut.trim_end_matches(ELLIPSIS).chars().all(|c| c == 'é'));
    }
}
