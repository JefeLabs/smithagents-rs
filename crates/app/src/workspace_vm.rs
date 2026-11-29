//! What the start page shows for the list of Workspaces
//! ([`crate::views::workspaces`]): its rows and each row's menu
//! ([`row_menu`]), the texts of its New and Edit forms and of the question
//! before a remove, and how a name is checked ([`validate_name`]) and shown
//! ([`shown_name`]). Pure: no GPUI.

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

/// A row menu's item that opens the Edit form.
pub const EDIT_LABEL: &str = "Edit…";
/// A row menu's item that asks before removing the Workspace.
pub const REMOVE_LABEL: &str = "Remove…";
/// The line above the open Workspace's menu items, which are disabled.
pub const OPEN_ANOTHER_FIRST: &str = "Open another Workspace first.";
/// The Edit form's primary button.
pub const SAVE_LABEL: &str = "Save";
/// The question's button that removes the Workspace from the list.
pub const REMOVE_BUTTON: &str = "Remove";
/// The question's text for an entry of a kind this version does not know.
pub const NEWER_REMOVE_TEXT: &str = "Nothing on disk is deleted.";

/// The Edit form's title, `name` being the Workspace's as shown.
pub fn edit_title(name: &str) -> String {
    format!("Edit {name}")
}

/// The question before a remove, `name` being the Workspace's as shown.
pub fn remove_title(name: &str) -> String {
    format!("Remove {name} from this app?")
}

/// The question's text for a Workspace on this computer: its folder stays.
pub fn remove_local_text(folder: &Path) -> String {
    format!(
        "Its folder, {}, stays on disk with its intents and chats.",
        folder.display()
    )
}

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

/// The items of a row's menu: `None`, not in the menu; `Some(enabled)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowMenuVm {
    /// [`EDIT_LABEL`].
    pub edit: Option<bool>,
    /// [`REMOVE_LABEL`].
    pub remove: Option<bool>,
    /// The line above the items, which says why they are disabled.
    pub reason: Option<&'static str>,
}

/// The menu of `entry`'s row, `open` being the open Workspace: `local` can
/// be edited, never removed; another Workspace this version opens can be
/// edited and removed; on the open one both are disabled, under
/// [`OPEN_ANOTHER_FIRST`]. An entry of a newer kind can only be removed.
pub fn row_menu(entry: &Entry, open: &WorkspaceId) -> RowMenuVm {
    match entry {
        Entry::Known(workspace) => {
            let is_open = &workspace.id == open;
            RowMenuVm {
                edit: Some(!is_open),
                remove: (!workspace.id.is_local()).then_some(!is_open),
                reason: is_open.then_some(OPEN_ANOTHER_FIRST),
            }
        }
        Entry::Newer { .. } => RowMenuVm {
            edit: None,
            remove: Some(true),
            reason: None,
        },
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
    /// Where it runs; `None` for an entry of a newer kind.
    pub runtime: Option<Runtime>,
    pub is_open: bool,
    /// OPEN_LABEL, BACK_TO_IT_LABEL on the open one, None for a newer kind.
    pub open_label: Option<&'static str>,
    /// Its menu ([`row_menu`]).
    pub menu: RowMenuVm,
}

/// One row per entry of `list`, in its order; `open` is the open Workspace.
pub fn workspace_rows(list: &WorkspaceList, open: &WorkspaceId) -> Vec<WorkspaceRowVm> {
    list.entries()
        .iter()
        .map(|entry| {
            let id = entry.id().clone();
            let name = shown_name_or_id(entry.name(), &id);
            let menu = row_menu(entry, open);
            match entry {
                Entry::Known(workspace) => {
                    let is_open = &workspace.id == open;
                    WorkspaceRowVm {
                        id,
                        name,
                        line: runtime_line(&workspace.runtime).to_owned(),
                        runtime: Some(workspace.runtime.clone()),
                        is_open,
                        open_label: Some(if is_open {
                            BACK_TO_IT_LABEL
                        } else {
                            OPEN_LABEL
                        }),
                        menu,
                    }
                }
                Entry::Newer { .. } => WorkspaceRowVm {
                    id,
                    name,
                    line: NEWER_KIND_TEXT.to_owned(),
                    runtime: None,
                    is_open: false,
                    open_label: None,
                    menu,
                },
            }
        })
        .collect()
}
