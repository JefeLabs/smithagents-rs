//! What the start page shows for the list of Workspaces
//! ([`crate::views::workspaces`]): its rows and each row's menu
//! ([`row_menu`]), the texts of its New and Edit forms and of the question
//! before a remove, how a name is checked ([`validate_name`]) and shown
//! ([`shown_name`]), and how the fields of a Workspace on another machine
//! are checked ([`validate_destination`], [`validate_port`],
//! [`validate_remote_home`], [`validate_listen`], [`validate_address`]). Also the Workspace card at the top of the left pane
//! ([`card_vm`], with how a Workspace on another machine is reached and why
//! by an SSH port-forward, [`forward_reason_text`], and whether its
//! runtime's queue is held) and its menu
//! ([`card_choices`]), the sentence of each failure on the way to a daemon
//! on another machine ([`remote_failure_text`]) with how it names a kind of
//! machine ([`machine_kind_text`]) and a size ([`size_text`]; the sentence
//! of too little room rounds the free space down and what is needed up,
//! so that its two figures never read the same), and the label of the
//! repository path in Settings ([`repo_path_label`]). Pure: no GPUI.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use smithagents_client::remote::{
    megabytes, parse_address, Destination, ForwardReason, InvalidRemote, PathInUse, RemoteError,
    RemoteHome,
};
use smithagents_core::text;

use crate::link::LinkFailure;
use crate::model::Connection;
use crate::view_models::{agent_initial, connection_banner, BannerSeverity, BannerVm, DotStyle};
use crate::workspaces::{
    Entry, Runtime, SshRuntime, Workspace, WorkspaceId, WorkspaceList, MAX_NAME_CHARS,
};

/// The page's heading.
pub const PAGE_TITLE: &str = "Workspaces";
/// The sentence under the heading.
pub const PAGE_INTRO: &str = "A Workspace groups repositories, agents, a queue and routines. \
     Its agents run on its runtime: this computer, or another machine.";
/// A row's button, on every Workspace this version opens but the open one.
pub const OPEN_LABEL: &str = "Open";
/// The open Workspace's button: it closes the page and changes nothing else.
pub const BACK_TO_IT_LABEL: &str = "Back to it";
/// The runtime line of a Workspace on this computer.
pub const THIS_COMPUTER: &str = "This computer";
/// The line of an entry of a kind this version does not know.
pub const NEWER_KIND_TEXT: &str = "Needs a newer SmithAgents";
/// The line of an entry of a kind this version knows (a Workspace on another
/// machine) whose values it cannot read.
pub const UNREADABLE_TEXT: &str = "This version of SmithAgents cannot read this Workspace.";

/// The page's button that opens the New form, and the form's title.
pub const NEW_WORKSPACE_LABEL: &str = "New Workspace";
/// The form's name field.
pub const NAME_LABEL: &str = "Name";
/// The New form's choice of the Workspace's runtime ([`THIS_COMPUTER`] or
/// [`ANOTHER_MACHINE`]) and its radio group's name; the word that begins a
/// runtime's line where it is said in full ([`shown_runtime_line`]).
pub const RUNTIME_LABEL: &str = "Runtime";
/// The other runtime: another machine, reached with `ssh`.
pub const ANOTHER_MACHINE: &str = "Another machine, over SSH";
/// The SSH destination field, its placeholder and the text under it.
pub const DESTINATION_LABEL: &str = "SSH destination";
pub const DESTINATION_PLACEHOLDER: &str = "user@host";
pub const DESTINATION_HELP: &str = "What you would type after \"ssh\": user@host, or a Host from \
     your SSH config. SmithAgents uses your SSH keys and agent. It never asks for a password and \
     stores none.";
/// The SSH port field; blank: SSH decides.
pub const SSH_PORT_LABEL: &str = "SSH port";
/// The field of the daemon's home on that machine, and the text under it.
pub const HOME_LABEL: &str = "Folder on that machine";
pub const HOME_HELP: &str = "SmithAgents keeps the daemon, its database and agent worktrees here.";
/// The choice of how the app reaches the daemon, its two choices and the
/// text under each.
pub const CONNECTION_LABEL: &str = "Connection";
pub const HTTPS_CHOICE: &str = "HTTPS, with an SSH port-forward when the port cannot be reached";
pub const HTTPS_HELP: &str =
    "The daemon listens on this port on every network address of that machine (0.0.0.0) \
     unless you change Listen address. It answers nothing without this Workspace's token.";
pub const FORWARD_CHOICE: &str = "Always an SSH port-forward";
/// A daemon there runs as it was started until it is stopped: the choice
/// takes effect at its next start.
pub const FORWARD_HELP: &str = "From its next start, the daemon opens no network port. It \
     depends on the SSH connection staying up.";
/// The HTTPS port field, with the HTTPS choice.
pub const HTTPS_PORT_LABEL: &str = "HTTPS port";
/// Over the two fields that only the HTTPS choice has after the port.
pub const ADVANCED_LABEL: &str = "Advanced";
/// The address the daemon's HTTPS listener binds there.
pub const LISTEN_LABEL: &str = "Listen address";
/// Where this computer connects for HTTPS, and its placeholder (blank: the
/// host `ssh` reaches).
pub const ADDRESS_LABEL: &str = "Address this computer connects to";
pub const ADDRESS_PLACEHOLDER: &str = "the SSH host";
/// The form's primary button.
pub const CREATE_LABEL: &str = "Create Workspace";
/// The form's button that closes it.
pub const CANCEL_LABEL: &str = "Cancel";
/// Under the name field: the name is blank.
pub const NAME_REQUIRED: &str = "Enter a name";
/// Under the name field: the name is longer than [`MAX_NAME_CHARS`].
pub const NAME_TOO_LONG: &str = "A name has at most 60 characters.";
/// Under the SSH destination field: it is blank.
pub const DESTINATION_REQUIRED: &str = "Enter an SSH destination";
/// Under the SSH destination field: a character it may not have (a space,
/// a leading `-`), or an empty user or host around its `@`.
pub const DESTINATION_INVALID: &str =
    "An SSH destination is user@host or a host name, without spaces.";
/// Under the SSH destination field: more than 255 characters.
pub const DESTINATION_TOO_LONG: &str = "An SSH destination has at most 255 characters.";
/// Under a port field.
pub const PORT_INVALID: &str = "Enter a port from 1 to 65535";
/// Under the folder field: neither absolute nor under `~/`.
pub const HOME_INVALID: &str = "Enter an absolute path, or one that starts with ~/";
/// Under the folder field: a character that cannot reach that machine's
/// shell as itself.
pub const HOME_CHARACTERS_INVALID: &str =
    "Enter a path without a single quote, a backslash, an exclamation mark or a line break.";
/// Under the folder field: more than 1024 characters.
pub const HOME_TOO_LONG: &str = "Enter a path of at most 1024 characters.";
/// Under the listen address field.
pub const LISTEN_INVALID: &str = "Enter an IP address, such as 0.0.0.0.";
/// Under the field of the address this computer connects to.
pub const ADDRESS_INVALID: &str = "Enter a host name or an IP address.";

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

/// The question's text for a Workspace on another machine: nothing there is
/// touched, and its daemon, started never to stop by itself, keeps running.
/// One function, so a later part can add its sentence after it.
pub fn remove_ssh_text(ssh: &SshRuntime) -> String {
    format!(
        "The daemon and everything in {} on {} stay as they are. The daemon keeps running \
         there until you stop it.",
        ssh.home.as_str(),
        ssh.destination.as_str()
    )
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

/// The SSH destination, trimmed, or the sentence under its field:
/// [`Destination::parse`] is the one rule.
pub fn validate_destination(input: &str) -> Result<Destination, &'static str> {
    Destination::parse(input.trim()).map_err(|refusal| match refusal {
        InvalidRemote::Empty => DESTINATION_REQUIRED,
        InvalidRemote::TooLong => DESTINATION_TOO_LONG,
        InvalidRemote::Characters | InvalidRemote::NotAbsolute => DESTINATION_INVALID,
    })
}

/// A port from 1 to 65535, trimmed. Blank is None when `optional`, else PORT_INVALID.
pub fn validate_port(input: &str, optional: bool) -> Result<Option<u16>, &'static str> {
    let input = input.trim();
    if input.is_empty() && optional {
        return Ok(None);
    }
    match input.parse::<u16>() {
        Ok(port) if port != 0 => Ok(Some(port)),
        _ => Err(PORT_INVALID),
    }
}

/// The daemon's home on that machine, trimmed, or the sentence under its
/// field: [`RemoteHome::parse`] is the one rule, and each of its refusals
/// has its sentence.
pub fn validate_remote_home(input: &str) -> Result<RemoteHome, &'static str> {
    RemoteHome::parse(input.trim()).map_err(|refusal| match refusal {
        InvalidRemote::Empty | InvalidRemote::NotAbsolute => HOME_INVALID,
        InvalidRemote::Characters => HOME_CHARACTERS_INVALID,
        InvalidRemote::TooLong => HOME_TOO_LONG,
    })
}

/// The address the HTTPS listener binds there, trimmed: an IP address.
pub fn validate_listen(input: &str) -> Result<IpAddr, &'static str> {
    input.trim().parse().map_err(|_| LISTEN_INVALID)
}

/// Where this computer connects for HTTPS, trimmed: blank is None (the host
/// `ssh` reaches); else [`parse_address`] is the one rule.
pub fn validate_address(input: &str) -> Result<Option<String>, &'static str> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    parse_address(input).map(Some).map_err(|_| ADDRESS_INVALID)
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

/// What a Workspace's line says of its runtime: "This computer", or the
/// destination. [`shown_runtime_line`] puts the word before it.
pub fn runtime_line(runtime: &Runtime) -> String {
    match runtime {
        Runtime::Local => THIS_COMPUTER.to_owned(),
        Runtime::Ssh(ssh) => ssh.destination.as_str().to_owned(),
    }
}

/// A Workspace's runtime said in full (a row of the page, the Edit form,
/// the card's popover, tooltip and accessible names): "Runtime: {line}",
/// `line` being what is said of it ([`runtime_line`], with the card's path,
/// or the Edit form's choice), as it is. The card's own line, which is
/// narrow, draws `line` alone ([`CardVm::line`]).
pub fn shown_runtime_line(line: &str) -> String {
    format!("{RUNTIME_LABEL}: {line}")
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
        Entry::Newer { .. } | Entry::Unreadable { .. } => RowMenuVm {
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
    /// What its line says of its runtime ([`runtime_line`]), or
    /// [`NEWER_KIND_TEXT`] or [`UNREADABLE_TEXT`]; the row shows
    /// [`Self::shown_line`].
    pub line: String,
    /// Its runtime; `None` for an entry this version cannot read.
    pub runtime: Option<Runtime>,
    pub is_open: bool,
    /// OPEN_LABEL, BACK_TO_IT_LABEL on the open one, None for a newer kind.
    pub open_label: Option<&'static str>,
    /// Its menu ([`row_menu`]).
    pub menu: RowMenuVm,
}

impl WorkspaceRowVm {
    /// What the row shows under the name: [`shown_runtime_line`] of
    /// [`Self::line`]; for an entry this version cannot read, its line
    /// alone.
    pub fn shown_line(&self) -> String {
        match self.runtime {
            Some(_) => shown_runtime_line(&self.line),
            None => self.line.clone(),
        }
    }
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
                        line: runtime_line(&workspace.runtime),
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
                Entry::Newer { .. } | Entry::Unreadable { .. } => WorkspaceRowVm {
                    id,
                    name,
                    edit_name,
                    line: match entry {
                        Entry::Newer { .. } => NEWER_KIND_TEXT,
                        _ => UNREADABLE_TEXT,
                    }
                    .to_owned(),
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
    /// What the runtime's line says of it ([`runtime_line`]) and, for a
    /// Workspace on another machine while connected, how it is reached:
    /// "{destination} · HTTPS" or "{destination} · SSH port-forward". The
    /// card's line draws it as it is; its popover says it after
    /// [`shown_runtime_line`]'s word ([`Self::shown_line`]), and so do the
    /// tooltip and the accessible names.
    pub line: String,
    /// What the compact card shows: [`agent_initial`] of the name.
    pub initial: String,
    pub status: CardStatus,
    /// On an SSH port-forward while connected, why
    /// ([`forward_reason_text`]): the runtime's popover and its line's
    /// description say it, and nothing else does.
    pub reason: Option<String>,
    /// On the port-forward the Workspace always uses, while its daemon was
    /// started with HTTPS and still listens there: [`still_listens_text`],
    /// said under [`Self::reason`] by the same two.
    pub still_listens: Option<String>,
    /// The runtime's queue is held: the card carries a mark, and its names
    /// say so.
    pub held: bool,
    /// The tooltip on the name: "{name}\nRuntime: {line}".
    pub tooltip: String,
    /// "Workspace {name}, Runtime: {line}, {connected | connecting | not
    /// connected}", and ", queue held" while [`Self::held`].
    pub a11y_label: String,
    /// The runtime's line's own accessible name: "Runtime: {line}", and ",
    /// queue held" while [`Self::held`].
    pub runtime_a11y_label: String,
}

impl CardVm {
    /// The runtime's line as the card's popover shows it:
    /// [`shown_runtime_line`] of [`Self::line`].
    pub fn shown_line(&self) -> String {
        shown_runtime_line(&self.line)
    }
}

/// How the runtime's line names the path to a daemon on another machine.
const HTTPS_PATH: &str = "HTTPS";
const FORWARD_PATH: &str = "SSH port-forward";

/// The card of `workspace`, its connection being `connection`, the link's
/// last failure `failure`, the path the link took at its last connect
/// `path` ([`ShellModel::data_path`](crate::model::ShellModel::data_path)),
/// and whether its runtime's queue is `held`
/// ([`RuntimeInfoVm::held`](crate::limits_vm::RuntimeInfoVm::held)).
///
/// The line of a Workspace on another machine says the path only while
/// connected, "{destination} · HTTPS" or "{destination} · SSH port-forward",
/// and on the forward [`CardVm::reason`] says why. While not connected it is
/// the destination alone: the path of the last connect may be gone, and the
/// next connect says its own before it is connected. A Workspace on this
/// computer has no path to say.
pub fn card_vm(
    workspace: &Workspace,
    connection: &Connection,
    failure: Option<&LinkFailure>,
    path: Option<&PathInUse>,
    held: bool,
) -> CardVm {
    card_vm_with(workspace, card_status(connection, failure), path, held)
}

/// [`card_vm`] for a status already known ([`card_status_of`]).
pub fn card_vm_with(
    workspace: &Workspace,
    status: CardStatus,
    path: Option<&PathInUse>,
    held: bool,
) -> CardVm {
    let name = shown_name_or_id(&workspace.name, &workspace.id);
    let mut line = runtime_line(&workspace.runtime);
    let mut reason = None;
    let mut still_listens = None;
    let path = path.filter(|_| status == CardStatus::Connected);
    if let (Runtime::Ssh(_), Some(path)) = (&workspace.runtime, path) {
        match path {
            PathInUse::Https { .. } => line = format!("{line} · {HTTPS_PATH}"),
            PathInUse::PortForward(why) => {
                line = format!("{line} · {FORWARD_PATH}");
                reason = Some(forward_reason_text(&name, why));
                if let ForwardReason::Always {
                    still_listens: Some(port),
                } = why
                {
                    still_listens = Some(still_listens_text(*port));
                }
            }
        }
    }
    let state = card_status_text(status);
    let held_text = if held { HELD_TEXT } else { "" };
    let shown = shown_runtime_line(&line);
    CardVm {
        initial: agent_initial(&name),
        tooltip: format!("{name}\n{shown}"),
        a11y_label: format!("Workspace {name}, {shown}, {state}{held_text}"),
        runtime_a11y_label: format!("{shown}{held_text}"),
        name,
        line,
        status,
        reason,
        still_listens,
        held,
    }
}

/// What the card's names add while the runtime's queue is held.
const HELD_TEXT: &str = ", queue held";

/// The connection's word, as the card's name says it: "connected",
/// "connecting" or "not connected".
pub fn card_status_text(status: CardStatus) -> &'static str {
    match status {
        CardStatus::Connected => "connected",
        CardStatus::Connecting => "connecting",
        CardStatus::Failed => "not connected",
    }
}

/// Why the link of the Workspace named `workspace` (as shown) reaches its
/// daemon by an SSH port-forward, for the runtime's popover.
///
/// A host here is this computer's, never the other machine's: the
/// Workspace's own address, or the host `ssh -G` reads from this
/// computer's SSH configuration. Both were checked when they were read: an
/// address by [`parse_address`] (1 to 255 of `A-Z a-z 0-9 . _ : % [ ] -`),
/// and the host of a machine reached through another one cleaned as the
/// last line `ssh` prints is (no control, direction or zero-width
/// character, at most 256 characters).
pub fn forward_reason_text(workspace: &str, reason: &ForwardReason) -> String {
    match reason {
        ForwardReason::Always { .. } => {
            "This Workspace always uses an SSH port-forward.".to_owned()
        }
        ForwardReason::NoHttps => format!(
            "The daemon on {workspace} was started without HTTPS. It uses HTTPS after its next \
             start."
        ),
        ForwardReason::Proxied { host } => format!(
            "{host} is reached through another machine, so this Workspace uses an SSH \
             port-forward."
        ),
        ForwardReason::Unreachable { host, port } => {
            format!("Port {port} on {host} cannot be reached from this computer.")
        }
        ForwardReason::Impostor { host, port } => format!(
            "Port {port} on {host} is answered by something other than this Workspace's daemon."
        ),
    }
}

/// Under the reason of the port-forward a Workspace always uses, when its
/// daemon was started with HTTPS: the Workspace's choice takes effect at the
/// daemon's next start, and a daemon there never stops by itself. `port` is
/// the number the app read over SSH from the daemon's lockfile; nothing else
/// from the other machine is in the sentence.
pub fn still_listens_text(port: u16) -> String {
    format!(
        "Its daemon still listens for HTTPS on port {port}, as it was started. Stop it on that \
         machine to close the port."
    )
}

/// The label and accessible name of the repository path in Settings:
/// "Repository path", or "Repository path on {workspace}" for a Workspace
/// on another machine, where the path is one on that machine.
pub fn repo_path_label(workspace: &str, remote: bool) -> String {
    if remote {
        format!("Repository path on {workspace}")
    } else {
        "Repository path".to_owned()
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
            Entry::Newer { .. } | Entry::Unreadable { .. } => None,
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
            let mut text = format!("The SSH port-forward to {destination} failed: {last_line}");
            if error.host_key_failure() {
                text.push_str(&format!(
                    " Run \"ssh {destination}\" once in a terminal to accept that machine's host key."
                ));
            }
            if error.permission_failure() {
                text.push_str(&format!(
                    " The port-forward signs in on a connection of its own: check that \"ssh -o \
                     ControlMaster=no -o ControlPath=none {destination} true\" works in a terminal \
                     without asking anything."
                ));
            }
            text
        }
        RemoteError::BadAnswer(what) => {
            format!("{destination} answered, but SmithAgents could not read the answer: {what}")
        }
        RemoteError::CopyFailed { last_line } => {
            format!("Copying the daemon to {workspace} failed: {last_line}")
        }
        RemoteError::WrongBundle {
            folder,
            got,
            needed,
        } => format!(
            "The daemon in {} is {}; this app needs smithagentsd {} protocol {}.",
            folder.display(),
            got.as_deref()
                .unwrap_or("not a program that machine can run"),
            needed.version,
            needed.protocol
        ),
        RemoteError::DidNotStop => format!("The daemon on {workspace} did not stop."),
        RemoteError::NoTar => {
            format!("tar is not installed on {workspace}. SmithAgents needs it to copy the daemon.")
        }
        RemoteError::NoBundle {
            os,
            arch,
            folder: Some(folder),
        } => format!(
            "There is no SmithAgents daemon for {} on this computer. Put smithagentsd for that \
             kind of machine in {}, then try again.",
            machine_kind_text(os, arch),
            folder.display()
        ),
        RemoteError::NoBundle {
            os,
            arch,
            folder: None,
        } => format!(
            "There is no SmithAgents daemon for {}, a kind of machine SmithAgents does not know.",
            machine_kind_text(os, arch)
        ),
        RemoteError::BadBundle { path, reason } => {
            format!(
                "The daemon in {} cannot be copied: {reason}",
                path.display()
            )
        }
        RemoteError::NotWritable => format!(
            "The daemon's folder on {workspace} cannot be written, so the daemon cannot be put \
             there. Choose another folder with Edit…, or make it writable there."
        ),
        // Free space rounded down and what is needed rounded up: the two
        // never read the same while there is less free than needed.
        RemoteError::NoRoom { free, needed } => format!(
            "Only {} free on {workspace}; the daemon needs {}.",
            size_text_rounded(*free, Rounding::Down),
            size_text_rounded(*needed, Rounding::Up)
        ),
        RemoteError::ForeignBin => format!(
            "The daemon's folder on {workspace} has a bin folder that is not SmithAgents' own, \
             so the daemon cannot be put there. Choose another folder with Edit…."
        ),
    }
}

/// The most characters of a word the other machine printed for its kind
/// (an `os` or an `arch`) that are shown.
const KIND_WORD_CHARS: usize = 32;

/// "Linux x86_64", "macOS aarch64"; another os or arch as text::line(text, 32).
///
/// `os` and `arch` are the other machine's own words (Rust's names where
/// the check knows them): each is shown on one line, its hidden characters
/// gone, at most 32 characters, and as `unknown` when nothing is left of
/// it.
pub fn machine_kind_text(os: &str, arch: &str) -> String {
    let word = |text: &str| match text::line(text, KIND_WORD_CHARS) {
        shown if shown.is_empty() => "unknown".to_owned(),
        shown => shown,
    };
    let os = match os {
        "linux" => "Linux".to_owned(),
        "macos" => "macOS".to_owned(),
        other => word(other),
    };
    format!("{os} {}", word(arch))
}

/// "850 MB", "12 GB" (decision 7).
///
/// Decimal megabytes, rounded to the nearest whole, at least 1 (`0` is
/// `1 MB`); from 1000 MB on, decimal gigabytes rounded to the nearest
/// whole.
pub fn size_text(bytes: u64) -> String {
    match megabytes(bytes) {
        mb if mb < 1000 => format!("{mb} MB"),
        _ => {
            let gb = bytes / 1_000_000_000 + u64::from(bytes % 1_000_000_000 >= 500_000_000);
            format!("{gb} GB")
        }
    }
}

/// Which way [`size_text_rounded`] rounds.
#[derive(Clone, Copy)]
enum Rounding {
    Down,
    Up,
}

/// A size as [`size_text`] says it, in whole decimal megabytes below 1000
/// and whole gigabytes from there, but rounded down or up rather than to
/// the nearest; the unit is chosen by the figure so rounded, so it never
/// reads `1000 MB` nor `0 GB`. Rounded down, less than 1 MB reads `0 MB`.
/// The not-enough-room sentence shows its free space rounded down and
/// what is needed rounded up, so that its two figures differ whenever free
/// is less than needed.
fn size_text_rounded(bytes: u64, rounding: Rounding) -> String {
    let whole = |unit: u64| match rounding {
        Rounding::Down => bytes / unit,
        Rounding::Up => bytes / unit + u64::from(!bytes.is_multiple_of(unit)),
    };
    match whole(1_000_000) {
        mb if mb < 1000 => format!("{mb} MB"),
        _ => format!("{} GB", whole(1_000_000_000)),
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
