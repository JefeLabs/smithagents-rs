//! What the start page shows for the list of Workspaces
//! ([`crate::views::workspaces`]), its New form's texts, and how a name is
//! checked ([`validate_name`]) and shown ([`shown_name`]). Pure: no GPUI.

use std::io;
use std::path::Path;

use crate::workspaces::{Entry, Runtime, WorkspaceId, WorkspaceList, MAX_NAME_CHARS};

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

/// The page's button that opens the New form, and the form's title.
pub const NEW_WORKSPACE_LABEL: &str = "New Workspace";
/// The form's name field.
pub const NAME_LABEL: &str = "Name";
/// The form's line that says where the Workspace runs ([`THIS_COMPUTER`]).
pub const WHERE_LABEL: &str = "Where it runs";
/// The form's primary button.
pub const CREATE_LABEL: &str = "Create Workspace";
/// The form's button that closes it.
pub const CANCEL_LABEL: &str = "Cancel";
/// Under the name field: the name is blank.
pub const NAME_REQUIRED: &str = "Enter a name";
/// Under the name field: the name is longer than [`MAX_NAME_CHARS`].
pub const NAME_TOO_LONG: &str = "A name has at most 60 characters.";

/// The trimmed name, or the sentence under the field.
///
/// A name is one line: its lines and tabs are joined by a space, as the
/// banner shows the name on its first line. It is then 1 to
/// [`MAX_NAME_CHARS`] characters (`char`s).
pub fn validate_name(input: &str) -> Result<String, &'static str> {
    let name = one_line(input);
    if name.is_empty() {
        Err(NAME_REQUIRED)
    } else if name.chars().count() > MAX_NAME_CHARS {
        Err(NAME_TOO_LONG)
    } else {
        Ok(name)
    }
}

/// A name as the app shows it, whatever the file holds (the owner may
/// edit it by hand): trimmed, on one line and cut to [`MAX_NAME_CHARS`]
/// characters. The list keeps the name as read.
pub fn shown_name(name: &str) -> String {
    let cut: String = one_line(name).chars().take(MAX_NAME_CHARS).collect();
    cut.trim_end().to_owned()
}

/// What the app shows for Workspace `id` named `name`: the name as shown
/// ([`shown_name`]) or, when nothing of it is left (a hand-edited name of
/// control characters only), the id. The rows, the page's way back, and the
/// banner and status texts all show this.
pub fn shown_name_or_id(name: &str, id: &WorkspaceId) -> String {
    match shown_name(name) {
        shown if shown.is_empty() => id.to_string(),
        shown => shown,
    }
}

/// `text`'s lines, each trimmed, joined by one space; a tab or another
/// control character ends a line too, and blank lines are left out.
fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Under the form's buttons: the list, with the new Workspace in it, could
/// not be saved, so nothing was created.
pub fn save_failed_text(error: &io::Error) -> String {
    format!("Could not save the list of Workspaces: {error}")
}

/// Under the form's buttons: the new Workspace's folder could not be made.
pub fn folder_failed_text(folder: &Path, error: &io::Error) -> String {
    format!("Could not create the folder {}: {error}", folder.display())
}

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
    /// Its name as shown, or its id when nothing of the name is left
    /// ([`shown_name_or_id`]), so the row always shows something.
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
            let name = shown_name_or_id(entry.name(), &id);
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
