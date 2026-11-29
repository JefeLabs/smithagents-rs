//! What the start page shows for the list of Workspaces
//! ([`crate::views::workspaces`]): its rows and each row's menu
//! ([`row_menu`]), the texts of its New and Edit forms and of the question
//! before a remove, and how a name is checked ([`validate_name`]) and shown
//! ([`shown_name`]). Also the Workspace card at the top of the left pane
//! ([`card_vm`]) and its menu ([`card_choices`]), and the sentence of each
//! failure on the way to a daemon on another machine
//! ([`remote_failure_text`]). Pure: no GPUI.

use std::io;
use std::net::SocketAddr;
use std::path::Path;

use smithagents_client::remote::RemoteError;

use crate::link::LinkFailure;
use crate::model::Connection;
use crate::view_models::{agent_initial, connection_banner, BannerSeverity, BannerVm, DotStyle};
use crate::workspaces::{Entry, Runtime, Workspace, WorkspaceId, WorkspaceList, MAX_NAME_CHARS};

/// The page's heading.
pub const PAGE_TITLE: &str = "Workspaces";
/// The sentence under the heading.
pub const PAGE_INTRO: &str =
    "A Workspace groups repositories, agents, a queue and routines with the runtime they run on.";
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

/// The question's text for a Workspace on this computer: its folder stays,
/// and so does its daemon, which works through what it has queued: the app
/// does not stop it (it stops by itself once idle).
pub fn remove_local_text(folder: &Path) -> String {
    format!(
        "Its folder, {}, stays on disk with its intents and chats. \
         Work it has queued keeps running until it is done.",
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
    /// What the Edit form's name field starts with: the name as shown
    /// ([`shown_name`]), empty when nothing of it is left, so that Save
    /// never stores the id as a name.
    pub edit_name: String,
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
            let edit_name = shown_name(entry.name());
            let menu = row_menu(entry, open);
            match entry {
                Entry::Known(workspace) => {
                    let is_open = &workspace.id == open;
                    WorkspaceRowVm {
                        id,
                        name,
                        edit_name,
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
                    edit_name,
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

// ---- The Workspace card ------------------------------------------------------

/// The card menu's item that shows the page with its New form.
pub const NEW_WORKSPACE_ITEM: &str = "New Workspace…";
/// The card menu's item that shows the page.
pub const WORKSPACES_ITEM: &str = "Workspaces…";

/// How the open Workspace's connection is, as the card's dot shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardStatus {
    Connected,
    Connecting,
    Failed,
}

/// Failed when the banner is an error (another daemon version runs); Connecting while
/// connecting or reconnecting otherwise.
pub fn card_status(connection: &Connection, failure: Option<&LinkFailure>) -> CardStatus {
    // Only the banner's severity is read: the name in its text does not matter.
    card_status_of(connection_banner("", connection, failure).as_ref())
}

/// [`card_status`] from the banner the shell shows (`None` while connected),
/// which is where the card reads it.
pub fn card_status_of(banner: Option<&BannerVm>) -> CardStatus {
    match banner.map(|banner| banner.severity) {
        None => CardStatus::Connected,
        Some(BannerSeverity::Warning) => CardStatus::Connecting,
        Some(BannerSeverity::Error) => CardStatus::Failed,
    }
}

/// Filled, not dimmed: "status-ok", "status-warn", "status-error".
pub fn card_dot(status: CardStatus) -> DotStyle {
    let token = match status {
        CardStatus::Connected => "status-ok",
        CardStatus::Connecting => "status-warn",
        CardStatus::Failed => "status-error",
    };
    DotStyle {
        token,
        filled: true,
        dimmed: false,
    }
}

/// What the card shows for the open Workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardVm {
    /// Its name as shown ([`shown_name_or_id`]): one line, at most
    /// [`MAX_NAME_CHARS`] characters.
    pub name: String,
    /// Where it runs ([`runtime_line`]).
    pub line: String,
    /// What the compact card shows: [`agent_initial`] of the name.
    pub initial: String,
    pub status: CardStatus,
    /// "{name}\n{line}"
    pub tooltip: String,
    /// "Workspace {name}, {line}, {connected | connecting | not connected}"
    pub a11y_label: String,
}

/// The card of `workspace`, its connection being `connection` and the link's
/// last failure `failure`.
pub fn card_vm(
    workspace: &Workspace,
    connection: &Connection,
    failure: Option<&LinkFailure>,
) -> CardVm {
    card_vm_with(workspace, card_status(connection, failure))
}

/// [`card_vm`] for a status already known ([`card_status_of`]).
pub fn card_vm_with(workspace: &Workspace, status: CardStatus) -> CardVm {
    let name = shown_name_or_id(&workspace.name, &workspace.id);
    let line = runtime_line(&workspace.runtime).to_owned();
    let state = match status {
        CardStatus::Connected => "connected",
        CardStatus::Connecting => "connecting",
        CardStatus::Failed => "not connected",
    };
    CardVm {
        initial: agent_initial(&name),
        tooltip: format!("{name}\n{line}"),
        a11y_label: format!("Workspace {name}, {line}, {state}"),
        name,
        line,
        status,
    }
}

/// One Workspace in the card's menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardChoiceVm {
    pub id: WorkspaceId,
    /// Its name as shown ([`shown_name_or_id`]).
    pub name: String,
    /// The open one.
    pub checked: bool,
}

/// The Workspaces the card's menu lists, before [`NEW_WORKSPACE_ITEM`] and
/// [`WORKSPACES_ITEM`]: every one this version opens, in the list's order,
/// `open` checked. An entry of a newer kind is not listed.
pub fn card_choices(list: &WorkspaceList, open: &WorkspaceId) -> Vec<CardChoiceVm> {
    list.entries()
        .iter()
        .filter_map(|entry| match entry {
            Entry::Known(workspace) => Some(CardChoiceVm {
                id: workspace.id.clone(),
                name: shown_name_or_id(&workspace.name, &workspace.id),
                checked: &workspace.id == open,
            }),
            Entry::Newer { .. } => None,
        })
        .collect()
}

// ---- A Workspace on another machine -------------------------------------------

/// How the daemon's line begins when it cannot listen on its `--listen`
/// address: `smithagentsd: could not listen on <ip>:<port>: <reason>`.
const CANNOT_LISTEN: &str = "smithagentsd: could not listen on ";

/// The sentence for `error` on the way to the daemon of the Workspace named
/// `workspace` at `destination`; empty for NotAnswering with `in_a_row`
/// below 3 (the banner then shows its headline alone). What came from the
/// other machine (the last line `ssh` printed, the daemon's log) was cleaned
/// and cut by the runner already, and only that is shown of it.
pub fn remote_failure_text(workspace: &str, destination: &str, error: &RemoteError) -> String {
    match error {
        RemoteError::SshMissing => "The ssh program was not found on this computer.".to_owned(),
        RemoteError::SshFailed { last_line } => {
            let mut text = format!("SSH to {destination} failed: {last_line}");
            if error.host_key_failure() {
                text.push_str(&format!(
                    " Run \"ssh {destination}\" once in a terminal to accept that machine's host key."
                ));
            }
            if error.permission_failure() {
                text.push_str(&format!(
                    " SmithAgents uses your SSH keys and agent and never asks for a password. \
                     Check that \"ssh {destination}\" works in a terminal without asking anything."
                ));
            }
            text
        }
        RemoteError::SshTimedOut => format!("SSH to {destination} did not answer in time."),
        RemoteError::NoCheck => format!(
            "{destination} answered, but SmithAgents could not run its check there. It needs a \
             POSIX sh on that machine."
        ),
        RemoteError::NotInstalled => format!("SmithAgents is not installed on {workspace}."),
        RemoteError::Unusable => {
            format!("The SmithAgents daemon on {workspace} cannot be used by this app.")
        }
        RemoteError::Older { running, needed } => format!(
            "{workspace} runs an older SmithAgents daemon ({}, protocol {}; this app needs {}, \
             protocol {}).",
            running.version, running.protocol, needed.version, needed.protocol
        ),
        RemoteError::Newer { running, needed } => format!(
            "{workspace} runs a newer SmithAgents daemon ({}, protocol {}; this app has {}, \
             protocol {}). Update this app to open it.",
            running.version, running.protocol, needed.version, needed.protocol
        ),
        RemoteError::DidNotStart { exit, log } => {
            let last = log.last();
            let port = last
                .filter(|_| *exit == Some(4))
                .and_then(|line| cannot_listen_on(line));
            let sentence = match port {
                Some(port) => format!(
                    "The daemon on {workspace} could not listen on port {port}. Choose another \
                     HTTPS port for this Workspace."
                ),
                None => format!("The daemon did not start on {workspace}."),
            };
            match last {
                Some(line) => format!("{sentence}\n{line}"),
                None => sentence,
            }
        }
        RemoteError::PortInUse { port } => format!(
            "Port {port} is already in use on {workspace}. Choose another HTTPS port for this \
             Workspace."
        ),
        RemoteError::NotAnswering { in_a_row } if *in_a_row < 3 => String::new(),
        RemoteError::NotAnswering { .. } => {
            format!("The daemon on {workspace} is not answering.")
        }
        RemoteError::ForwardFailed { last_line } => {
            format!("The SSH port-forward to {destination} failed: {last_line}")
        }
        RemoteError::BadAnswer(what) => {
            format!("{destination} answered, but SmithAgents could not read the answer: {what}")
        }
    }
}

/// The port of the daemon's own line for a `--listen` address it could not
/// bind; `None` for any other line.
fn cannot_listen_on(line: &str) -> Option<u16> {
    let (address, _reason) = line.strip_prefix(CANNOT_LISTEN)?.split_once(": ")?;
    address
        .parse::<SocketAddr>()
        .ok()
        .map(|address| address.port())
}
