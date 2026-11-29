//! What the start page shows for the list of Workspaces
//! ([`crate::views::workspaces`]). Pure: no GPUI.

use crate::workspaces::{Entry, Runtime, WorkspaceId, WorkspaceList};

/// The page's heading.
pub const PAGE_TITLE: &str = "Workspaces";
/// The sentence under the heading.
pub const PAGE_INTRO: &str =
    "A Workspace is one runtime with its repositories, agents, queue and routines.";
/// A row's button, on every Workspace this version opens but the open one.
pub const OPEN_LABEL: &str = "Open";
/// The open Workspace's button: it closes the page and changes nothing else.
pub const BACK_TO_IT_LABEL: &str = "Back to it";
/// The runtime line of a Workspace on this computer.
pub const THIS_COMPUTER: &str = "This computer";
/// The line of an entry of a kind this version does not know.
pub const NEWER_KIND_TEXT: &str = "Needs a newer SmithAgents";

/// The page's way back: `Back to <name>`, `name` being the open Workspace's.
pub fn back_label(name: &str) -> String {
    format!("Back to {name}")
}

/// The line under a Workspace's name that says where it runs.
pub fn runtime_line(runtime: &Runtime) -> &'static str {
    match runtime {
        Runtime::Local => THIS_COMPUTER,
    }
}

/// One row of the page: a Workspace of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRowVm {
    pub id: WorkspaceId,
    /// Its name; its id when the name is blank (only an entry of a newer
    /// kind, kept as read, can have one), so the row always shows something.
    pub name: String,
    /// Where it runs, or [`NEWER_KIND_TEXT`].
    pub line: String,
    pub is_open: bool,
    /// OPEN_LABEL, BACK_TO_IT_LABEL on the open one, None for a newer kind.
    pub open_label: Option<&'static str>,
}

/// One row per entry of `list`, in its order; `open` is the open Workspace.
pub fn workspace_rows(list: &WorkspaceList, open: &WorkspaceId) -> Vec<WorkspaceRowVm> {
    list.entries()
        .iter()
        .map(|entry| {
            let id = entry.id().clone();
            let name = if entry.name().trim().is_empty() {
                id.to_string()
            } else {
                entry.name().to_owned()
            };
            match entry {
                Entry::Known(workspace) => {
                    let is_open = &workspace.id == open;
                    WorkspaceRowVm {
                        id,
                        name,
                        line: runtime_line(&workspace.runtime).to_owned(),
                        is_open,
                        open_label: Some(if is_open {
                            BACK_TO_IT_LABEL
                        } else {
                            OPEN_LABEL
                        }),
                    }
                }
                Entry::Newer { .. } => WorkspaceRowVm {
                    id,
                    name,
                    line: NEWER_KIND_TEXT.to_owned(),
                    is_open: false,
                    open_label: None,
                },
            }
        })
        .collect()
}
