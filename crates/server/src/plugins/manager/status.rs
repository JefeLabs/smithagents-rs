//! What the API and events say about a plugin: its state, and what it
//! declares (tools, icons, views, typed fields), in the wire types of
//! `smithagents_core::plugin`.

use smithagents_core::plugin::{
    ChildrenInfo, EnumValueInfo, FieldInfo, IconRef, MissingCommand, PluginState, PluginStatus,
    ResourceStatus, RoleInfo, ShapeInfo, SortInfo, ToolInfo, ViewInfo, Vocabulary,
};
use smithagents_plugin_protocol::{
    Category, EnumValue, FieldDecl, IconDecl, ResourceDecl, Role, Shape, SortDecl, Tone, ViewDecl,
};

use super::{commands, Inner, Live, Managed, Problem, UNREADABLE_STATE};
use crate::plugins::{settings, LoadedIcon, Origin};

/// Messages shown to users are at most this long.
const MAX_MESSAGE_BYTES: usize = 1024;
const ELLIPSIS: char = '…';

/// Text from a plugin, a guest or an error, made fit for an API response, an
/// event or a log: control characters, line and paragraph separators and
/// bidi marks become spaces, and the text is cut to 1 KiB on a character
/// boundary, ending in an ellipsis when cut. Reads no more than it keeps.
pub(crate) fn clean_message(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_control() || is_separator_or_bidi(c) {
            ' '
        } else {
            c
        };
        if out.len() + c.len_utf8() > MAX_MESSAGE_BYTES {
            while out.len() + ELLIPSIS.len_utf8() > MAX_MESSAGE_BYTES {
                out.pop();
            }
            out.push(ELLIPSIS);
            return out;
        }
        out.push(c);
    }
    out
}

/// [`clean_message`]'s cleaning without its byte cap, for user text the
/// caller bounds by characters itself: every control character, line or
/// paragraph separator and bidirectional override or isolate as a space.
pub(crate) fn clean_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || is_separator_or_bidi(c) {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// U+2028 and U+2029, U+202A to U+202E and U+2066 to U+2069.
fn is_separator_or_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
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

/// The plugin's state: unreadable stored state, a load failure, unapproved
/// commands or a stop first
/// (enabling does not clear them), then disabled, then invalid settings, then
/// a problem a run met. A plugin without resources never runs: see
/// [`settle_state`] for its commands.
fn raw_state(plugin: &Managed, live: &Live) -> PluginState {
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
    if let Some(Problem::Failed { message }) = &live.problem {
        return PluginState::Failed {
            message: message.clone(),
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
        Some(Problem::Failed { message }) => PluginState::Failed {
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
    if plugin.manifest.resources.is_empty() && state == PluginState::Ready {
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
        let running = live.running.as_ref().map(|r| r.kind.as_str());
        let resources: Vec<_> = live
            .resources
            .iter()
            .map(|r| {
                (
                    r.kind.clone(),
                    r.sync.clone(),
                    running == Some(r.kind.as_str()),
                )
            })
            .collect();
        (live.enabled, raw_state(plugin, &live), resources)
    };
    let manifest = &plugin.manifest;
    let state = settle_state(inner, plugin, state).await;
    let mut statuses = Vec::with_capacity(resources.len());
    for (decl, (kind, sync, syncing)) in manifest.resources.iter().zip(resources) {
        let item_count = match inner.store.count_items(&plugin.id, &kind).await {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(plugin = %plugin.id, resource = %kind, "cannot count items: {e}");
                0
            }
        };
        statuses.push(ResourceStatus {
            kind,
            label: decl.label.clone(),
            item_count,
            last_run_at: sync.last_run_at,
            last_ok_at: sync.last_ok_at,
            next_due_at: sync.next_due_at,
            last_error: sync.last_error.as_deref().map(clean_message),
            syncing,
            shape: known_shape(decl),
            fields: decl.fields.iter().map(field_info).collect(),
        });
    }
    PluginStatus {
        id: plugin.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.to_string(),
        host: manifest.host.to_string(),
        builtin: plugin.origin == Origin::Builtin,
        enabled,
        hosts: manifest.hosts.clone(),
        secrets: manifest.secrets.iter().map(|s| s.key.clone()).collect(),
        settings: settings::fields(manifest),
        resources: statuses,
        icon: plugin_icon(plugin),
        tools: tool_infos(plugin, &state),
        views: manifest.views.iter().map(view_info).collect(),
        not_honoured: plugin.not_honoured.clone(),
        state,
    }
}

/// The plugin's tools, each with the plugin's state as its status shows it.
pub(super) async fn tools(inner: &Inner, plugin: &Managed) -> Vec<ToolInfo> {
    let state = raw_state(plugin, &plugin.live());
    let state = settle_state(inner, plugin, state).await;
    tool_infos(plugin, &state)
}

/// The icon `decl` names: a catalog name, or a file if it loaded
/// (`loaded`). A file that was refused, like a form this build does not
/// know, is none.
fn icon_ref(decl: Option<&IconDecl>, loaded: Option<&LoadedIcon>) -> Option<IconRef> {
    match decl? {
        IconDecl::Name(name) => Some(IconRef::Name { name: name.clone() }),
        IconDecl::File { .. } => loaded.map(|icon| IconRef::File {
            version: icon.version.clone(),
        }),
        _ => None,
    }
}

/// The plugin's own icon.
fn plugin_icon(plugin: &Managed) -> Option<IconRef> {
    icon_ref(plugin.manifest.icon.as_ref(), plugin.loaded_icon(None))
}

/// The plugin's tools in the manifest's order, each with `state`. A tool
/// that names no icon, or a file that was refused, shows the plugin's.
fn tool_infos(plugin: &Managed, state: &PluginState) -> Vec<ToolInfo> {
    let own = plugin_icon(plugin);
    let manifest = &plugin.manifest;
    manifest
        .tools
        .iter()
        .filter_map(|t| {
            // Every tool of a parsed manifest has one.
            let view = manifest.tool_view(t)?;
            let icon = icon_ref(t.icon.as_ref(), plugin.loaded_icon(Some(&t.id)));
            Some(ToolInfo {
                id: format!("{}:{}", plugin.id, t.id),
                plugin_id: plugin.id.clone(),
                tool_id: t.id.clone(),
                label: t.label.clone(),
                icon: icon.or_else(|| own.clone()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_only_loses_control_characters_and_bidi_marks() {
        assert_eq!(clean_message("plain text é"), "plain text é");
        assert_eq!(
            clean_message("a\nb\r\tc\u{1b}[0m\u{7f}\u{85}"),
            "a b  c [0m  "
        );
        assert_eq!(clean_message("x\u{2028}y\u{202e}z\u{2066}"), "x y z ");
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
