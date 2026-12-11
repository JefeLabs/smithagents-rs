//! What the start page shows for the list of Workspaces
//! ([`crate::views::workspaces`]): each Workspace with its menu
//! ([`workspace_menu`]) and one row per runtime, the runtime this version
//! uses with a menu of its own ([`workspace_rows`]), the texts of its New,
//! Rename and Edit forms and of the question before a remove
//! ([`remove_text`]), how a name is checked ([`validate_name`]) and shown
//! ([`shown_name`]), and how the fields of a runtime on another machine
//! are checked ([`validate_destination`], [`validate_port`],
//! [`validate_remote_home`], [`validate_listen`], [`validate_address`]). Also the Workspace card at the top of the left pane
//! ([`card_vm`], with how a runtime on another machine is reached and why
//! by an SSH port-forward, [`forward_reason_text`], and whether its
//! runtime's queue is held) and its menu
//! ([`card_choices`]), the sentence of each failure on the way to a daemon
//! on another machine ([`remote_failure_text`]) with how it names a kind of
//! machine ([`machine_kind_text`]) and a size ([`size_text`]; the sentence
//! of too little room rounds the free space down and what is needed up,
//! so that its two figures never read the same), and the label of the
//! repository path in Settings ([`repo_path_label`]). Pure: no GPUI.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

use smithagents_client::remote::{
    megabytes, parse_address, Destination, ForwardReason, InvalidRemote, PathInUse, RemoteError,
    RemoteHome,
};
use smithagents_core::agent::Isolation;
use smithagents_core::intent::AgentDefaults;
use smithagents_core::text;

use crate::link::LinkFailure;
use crate::model::Connection;
use crate::view_models::{agent_initial, connection_banner, BannerSeverity, BannerVm, DotStyle};
use crate::workspaces::{
    workspace_folder, Kept, Place, PlaceRefused, RemoveRefused, Runtime, RuntimeEntry, RuntimeId,
    RuntimeRef, SignInFolders, SshRuntime, Workspace, WorkspaceId, WorkspaceList, MAX_NAME_CHARS,
    MAX_RUNTIMES,
};

/// The page's heading.
pub const PAGE_TITLE: &str = "Workspaces";
/// The sentence under the heading.
pub const PAGE_INTRO: &str =
    "A Workspace groups repositories, agents, queues and routines in this app. \
     Its agents run on its runtimes: this computer, and other machines you add.";
/// The New form's caption over its runtime's fields, and the line under it.
pub const FIRST_RUNTIME_CAPTION: &str = "First runtime";
pub const MORE_RUNTIMES_LATER_TEXT: &str = "You can add more runtimes later.";
/// A Workspace menu's item that opens the Add form of a runtime.
pub const ADD_RUNTIME_ITEM: &str = "Add runtime…";
/// The Add form's primary button.
pub const ADD_RUNTIME_BUTTON: &str = "Add runtime";
/// Over a disabled `Add runtime…`, and under the Add form's buttons when it is
/// refused: a Workspace holds [`MAX_RUNTIMES`] runtimes at most.
pub const MAX_RUNTIMES_TEXT: &str = "A Workspace has at most 16 runtimes.";
/// Under the Add form's disabled `This computer`, and when the root refuses
/// it.
pub const THIS_COMPUTER_TAKEN_TEXT: &str = "This computer is already a runtime of this Workspace.";
/// A row's button, on every Workspace this version opens but the open one.
pub const OPEN_LABEL: &str = "Open";
/// The open Workspace's button: it closes the page and changes nothing else.
pub const BACK_TO_IT_LABEL: &str = "Back to it";
/// A runtime on this computer: the name it is shown by while it has none
/// (the runtime line, the page's rows, [`runtime_default_name`]), the New
/// form's choice of it, the Edit form's line that says its kind, and the
/// grey placeholder of its Runtime name field.
pub const THIS_COMPUTER: &str = "This computer";
/// What is said of a runtime of a kind this version does not know.
pub const NEWER_KIND_TEXT: &str = "Needs a newer SmithAgents";
/// What is said of a runtime of a kind this version knows whose values, id,
/// name or `connect` it cannot read.
pub const UNREADABLE_TEXT: &str = "This version of SmithAgents cannot read this runtime.";
/// The caption over a Workspace's runtimes when it has two or more.
pub const RUNTIMES_CAPTION: &str = "Runtimes";

/// The page's button that opens the New form, and the form's title.
pub const NEW_WORKSPACE_LABEL: &str = "New Workspace";
/// The form's name field.
pub const NAME_LABEL: &str = "Name";
/// The New form's choice of the Workspace's runtime ([`THIS_COMPUTER`] or
/// [`ANOTHER_MACHINE`]) and its radio group's name; the word that begins a
/// runtime's line where it is said in full ([`shown_runtime_line`]).
pub const RUNTIME_LABEL: &str = "Runtime";

/// The New form's and the Add form's radio group of how the runtime's new
/// agents are kept apart (Worktree or Container), under [`RUNTIME_LABEL`]'s.
pub const AGENT_ISOLATION_LABEL: &str = "Agent isolation";

/// The defaults to send for a runtime's kept isolation: `stored` with
/// `isolation.default` set to `Container`; `None` when nothing is kept, what
/// is kept is not `Container`, or nothing was read. Everything else the
/// daemon holds (the queue limit, limits, programs, container settings and
/// sandbox) goes back as it was read.
pub fn isolation_push(
    kept: Option<Isolation>,
    stored: Option<&AgentDefaults>,
) -> Option<AgentDefaults> {
    if kept != Some(Isolation::Container) {
        return None;
    }
    let mut sent = stored?.clone();
    sent.isolation.default = Isolation::Container;
    Some(sent)
}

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
     unless you change Listen address. It answers nothing without its daemon's token.";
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

/// A Workspace menu's item that opens the Rename form.
pub const RENAME_LABEL: &str = "Rename…";
/// A runtime menu's item that opens the runtime's Edit form.
pub const EDIT_LABEL: &str = "Edit…";
/// A Workspace menu's item that asks before removing the Workspace.
pub const REMOVE_LABEL: &str = "Remove…";
/// The line above the open Workspace's menu items when one is disabled: a
/// name is a label, but the open Workspace is not removed.
pub const OPEN_ANOTHER_FIRST: &str = "Open another Workspace first.";
/// Over the SSH fields of the Edit form of the runtime the shell shows, and
/// (later) over its disabled Remove…: how the runtime the app is connected
/// to is reached does not change.
pub const SHOW_ANOTHER_FIRST: &str =
    "Show another runtime of this Workspace first, or open another Workspace.";
/// The Rename and Edit forms' primary button.
pub const SAVE_LABEL: &str = "Save";
/// The form's primary button while its change waits to be saved.
pub const SAVING_LABEL: &str = "Saving…";
/// The Edit form's field of the runtime's own name, which may be blank.
pub const RUNTIME_NAME_LABEL: &str = "Runtime name";
/// The question's button that removes the Workspace from the list.
pub const REMOVE_BUTTON: &str = "Remove";
/// The question's text for a runtime this version cannot use.
pub const NEWER_REMOVE_TEXT: &str = "Nothing on disk is deleted.";

/// Over a disabled `Remove…`: a Workspace's only runtime.
pub const LAST_RUNTIME_TEXT: &str =
    "A Workspace has at least one runtime. Add another runtime first, or remove the Workspace.";
/// Over a disabled `Remove…`: the first runtime, when the next cannot take
/// the first place.
pub const NEXT_CANNOT_STAND_FIRST_TEXT: &str = "The next runtime of this Workspace cannot take the first place in this version of SmithAgents. Remove that one first.";

/// The Edit form's title, `name` being the runtime's shown name.
pub fn edit_title(name: &str) -> String {
    format!("Edit {name}")
}

/// The Add form's title, `workspace` being the Workspace's as its card shows
/// it.
pub fn add_runtime_title(workspace: &str) -> String {
    format!("Add a runtime to {workspace}")
}

/// Where a refusal of a runtime shows in its form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormField {
    RuntimeName,
    /// Under the choice of this computer or another machine.
    Where,
    Destination,
    Home,
    /// Under the form's buttons.
    Buttons,
}

/// The sentence of `refused`, a refusal of a runtime at `place` that
/// [`WorkspaceList::place_refused`] gave, and the field it shows under. The
/// destination and the folder are the ones typed (`place`'s); the runtime and
/// its Workspace of a taken daemon are named as `list` shows them.
pub fn place_refused_text(
    list: &WorkspaceList,
    refused: &PlaceRefused,
    place: &Place,
) -> (FormField, String) {
    let (destination, folder) = match place {
        Place::Ssh(ssh) => (ssh.destination.as_str(), ssh.home.as_str()),
        Place::ThisComputer => ("", ""),
    };
    match refused {
        PlaceRefused::TooMany => (FormField::Buttons, MAX_RUNTIMES_TEXT.to_owned()),
        PlaceRefused::ThisComputerTaken => (FormField::Where, THIS_COMPUTER_TAKEN_TEXT.to_owned()),
        PlaceRefused::MachineTaken => (
            FormField::Destination,
            format!("{destination} is already a runtime of this Workspace."),
        ),
        PlaceRefused::DaemonTaken { workspace, runtime } => {
            let listed = list.get(workspace);
            let workspace_name = listed.map_or_else(
                || workspace.to_string(),
                |listed| shown_name_or_id(&listed.name, &listed.id),
            );
            let runtime_name = listed
                .and_then(|listed| listed.find(runtime))
                .map_or_else(|| runtime.to_string(), runtime_shown_name);
            (
                FormField::Home,
                format!(
                    "{folder} on {destination} is already the runtime {runtime_name} of \
                     {workspace_name}. A daemon belongs to one Workspace: choose another folder \
                     on that machine."
                ),
            )
        }
    }
}

/// The Rename form's title, `name` being the Workspace's as its card shows
/// it.
pub fn rename_title(name: &str) -> String {
    format!("Rename {name}")
}

/// The accessible name of the button that opens the menu of the Workspace
/// shown as `name`.
pub fn workspace_menu_label(name: &str) -> String {
    format!("{name} menu")
}

/// The accessible name of the button that opens the menu of the runtime
/// shown as `runtime`, of the Workspace shown as `workspace`.
pub fn runtime_menu_label(runtime: &str, workspace: &str) -> String {
    format!("{runtime} menu, a runtime of {workspace}")
}

/// The question before a remove, `name` being the Workspace's as shown.
pub fn remove_title(name: &str) -> String {
    format!("Remove {name} from this app?")
}

/// The question before a runtime is removed: "Remove <runtime> from
/// <Workspace>?", each as shown.
pub fn remove_runtime_title(runtime: &str, workspace: &str) -> String {
    format!("Remove {runtime} from {workspace}?")
}

/// What the question before `entry` is removed says stays: for this computer
/// with `folder`, the Workspace's folder; for another machine, its folder and
/// destination as typed; [`NEWER_REMOVE_TEXT`] for one this version cannot
/// use.
pub fn remove_runtime_text(entry: &RuntimeEntry, folder: &Path) -> String {
    match entry {
        RuntimeEntry::Known(runtime) => match &runtime.place {
            Place::ThisComputer => format!(
                "{} Adding {THIS_COMPUTER} to this Workspace again uses that folder again.",
                remove_local_text(folder)
            ),
            Place::Ssh(ssh) => format!(
                "{} Adding that machine and folder again brings its agents and intents back.",
                remove_ssh_text(ssh)
            ),
        },
        RuntimeEntry::Kept { .. } => NEWER_REMOVE_TEXT.to_owned(),
    }
}

/// What follows [`remove_runtime_text`] when the runtime is the only one of
/// its Workspace, shown as `workspace`, that this version can use.
pub fn no_runtime_left_text(workspace: &str) -> String {
    format!(" {workspace} then has no runtime this version of SmithAgents can open.")
}

/// The question's text for a Workspace whose runtime is on another machine:
/// nothing there is touched, and the daemon, started never to stop by
/// itself, keeps running.
/// One function, so a later part can add its sentence after it.
pub fn remove_ssh_text(ssh: &SshRuntime) -> String {
    format!(
        "The daemon and everything in {} on {} stay as they are. The daemon keeps running \
         there until you stop it. If its agents have a sign-in folder of their own on {}, it \
         stays signed in there. Its agy-home and logs/agy folders, if it has them, stay there \
         too.",
        ssh.home.as_str(),
        ssh.destination.as_str(),
        ssh.destination.as_str()
    )
}

/// What stays signed in on this computer when a runtime there is removed,
/// from the sign-in folders its Workspace's folder holds ([`SignInFolders`]),
/// one sentence per program that has one; `None` when it holds none.
/// `macos` adds Claude Code's sentence about the Keychain.
pub fn remove_folders_text(found: SignInFolders, macos: bool) -> Option<String> {
    let mut sentences: Vec<&str> = Vec::new();
    if found.claude_config {
        sentences.push(
            "Its agents' own Claude Code sign-in, in claude-config in that folder, stays \
             signed in. To end it, open the Workspace and sign its agents out in Sign-ins first.",
        );
        if macos {
            sentences.push(
                "Deleting the folder later does not end it: the login is kept in the Keychain.",
            );
        }
    }
    if found.codex_home {
        sentences.push(
            "Its agents' own Codex sign-in, in codex-home in that folder, stays signed in. To \
             end it, open the Workspace and sign its Codex agents out in Sign-ins first, or \
             delete that folder.",
        );
    }
    if found.agy {
        sentences.push(
            "Its agents' agy conversations, in agy-home, and agy's logs, in logs/agy, which \
             name the Google account, stay in that folder until you delete them.",
        );
    }
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// `text` and, when there is one, [`remove_folders_text`]'s sentence: after
/// a space on a one-line text, on a line of its own after several.
pub fn with_folders_text(text: String, found: SignInFolders, macos: bool) -> String {
    match remove_folders_text(found, macos) {
        None => text,
        Some(sentence) if text.contains('\n') => format!("{text}\n{sentence}"),
        Some(sentence) => format!("{text} {sentence}"),
    }
}

/// The question's text for a Workspace whose runtime is this computer: its
/// folder stays, and so does the daemon there, which works through what it
/// has queued: the app does not stop it (it stops by itself once idle).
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
/// banner shows the name on its first line, and so is what is around a
/// character that draws nothing or reorders the text ([`text::hidden`]). It
/// is then 1 to [`MAX_NAME_CHARS`] characters (`char`s).
///
/// # Errors
///
/// The sentence under the field for a blank or too long name.
pub fn validate_name(input: &str) -> Result<String, &'static str> {
    let name = clean_line(input);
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
    let cut: String = clean_line(name).chars().take(MAX_NAME_CHARS).collect();
    cut.trim_end().to_owned()
}

/// What the app shows for Workspace `id` named `name`: the name as shown
/// ([`shown_name`]) or, when nothing of it is left (a hand-edited name of
/// hidden characters only), the id. The rows, the page's way back, and the
/// banner and status texts all show this.
pub fn shown_name_or_id(name: &str, id: &WorkspaceId) -> String {
    match shown_name(name) {
        shown if shown.is_empty() => id.to_string(),
        shown => shown,
    }
}

/// `text`'s lines, each trimmed, joined by one space; a tab, another
/// control character or any other hidden character ([`text::hidden`]: one
/// that draws nothing or reorders the text, the zero-width joiner and the
/// variation selectors among them) ends a line too, and blank lines are
/// left out. So no character that draws nothing makes two names differ that
/// read the same, and a joined emoji is shown as its parts.
pub(crate) fn clean_line(text: &str) -> String {
    text.split(text::hidden)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The SSH destination, trimmed, or the sentence under its field:
/// [`Destination::parse`] is the one rule.
///
/// # Errors
///
/// The sentence under the field for each refusal of [`Destination::parse`].
pub fn validate_destination(input: &str) -> Result<Destination, &'static str> {
    Destination::parse(input.trim()).map_err(|refusal| match refusal {
        InvalidRemote::Empty => DESTINATION_REQUIRED,
        InvalidRemote::TooLong => DESTINATION_TOO_LONG,
        InvalidRemote::Characters | InvalidRemote::NotAbsolute => DESTINATION_INVALID,
    })
}

/// A port from 1 to 65535, trimmed. Blank is None when `optional`, else PORT_INVALID.
///
/// # Errors
///
/// `PORT_INVALID` for anything else.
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
///
/// # Errors
///
/// The sentence under the field for each refusal of [`RemoteHome::parse`].
pub fn validate_remote_home(input: &str) -> Result<RemoteHome, &'static str> {
    RemoteHome::parse(input.trim()).map_err(|refusal| match refusal {
        InvalidRemote::Empty | InvalidRemote::NotAbsolute => HOME_INVALID,
        InvalidRemote::Characters => HOME_CHARACTERS_INVALID,
        InvalidRemote::TooLong => HOME_TOO_LONG,
    })
}

/// The address the HTTPS listener binds there, trimmed: an IP address.
///
/// # Errors
///
/// `LISTEN_INVALID` for anything that is not an IP address.
pub fn validate_listen(input: &str) -> Result<IpAddr, &'static str> {
    input.trim().parse().map_err(|_| LISTEN_INVALID)
}

/// Where this computer connects for HTTPS, trimmed: blank is None (the host
/// `ssh` reaches); else [`parse_address`] is the one rule.
///
/// # Errors
///
/// The sentence under the field when [`parse_address`] refuses it.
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

/// "This computer" ([`THIS_COMPUTER`]), or the SSH destination.
pub fn runtime_default_name(place: &Place) -> String {
    match place {
        Place::ThisComputer => THIS_COMPUTER.to_owned(),
        Place::Ssh(ssh) => ssh.destination.as_str().to_owned(),
    }
}

/// A Workspace's runtime said in full (a row of the page, the Edit form,
/// the card's runtime line, popover, tooltip and accessible names):
/// "Runtime: {line}", `line` being what is said of it
/// ([`runtime_shown_name`], or the Edit form's choice), as it is.
pub fn shown_runtime_line(line: &str) -> String {
    format!("{RUNTIME_LABEL}: {line}")
}

/// An unnamed runtime on this computer inside a sentence
/// ([`runtime_in_sentence`]).
pub const THIS_COMPUTER_IN_SENTENCE: &str = "this computer";

/// A runtime's own name as shown ([`shown_name`]), when it has one with
/// something left of it once cleaned.
fn own_shown_name(name: Option<&str>) -> Option<String> {
    name.map(shown_name).filter(|shown| !shown.is_empty())
}

/// What a Rename form's Save stores for a Workspace whose file holds the
/// name `stored`: `sent`, checked ([`validate_name`]), unless it is
/// `stored` as the form showed it ([`shown_name`]), unchanged; then
/// `stored`, as the file holds it. A name edited by hand (longer than the
/// form shows, or on several lines) is the owner's: a Save that did not
/// touch it keeps it.
pub fn name_to_store(stored: &str, sent: String) -> String {
    if sent == shown_name(stored) {
        stored.to_owned()
    } else {
        sent
    }
}

/// [`name_to_store`] for a runtime's name: `sent`, checked
/// ([`validate_runtime_name`]; `None` is no name), unless it is what the
/// Edit form showed of `stored` (its own name as shown, or nothing when it
/// has none or nothing of it is left once cleaned); then `stored`.
pub fn runtime_name_to_store(stored: Option<&str>, sent: Option<String>) -> Option<String> {
    if sent == own_shown_name(stored) {
        stored.map(str::to_owned)
    } else {
        sent
    }
}

/// The runtime `workspace` is opened at: `remembered` (its `shown_runtime`)
/// when it is the id of one of its usable runtimes, else its first usable
/// one; `None` when it has none. A remembered text that names no usable
/// runtime ("all", an id that is gone, a runtime this version cannot use)
/// falls back the same way.
pub fn runtime_to_show<'a>(
    workspace: &'a Workspace,
    remembered: Option<&str>,
) -> Option<&'a Runtime> {
    remembered
        .and_then(|text| {
            workspace
                .usable()
                .find(|runtime| runtime.id.as_str() == text)
        })
        .or_else(|| workspace.first_usable())
}

/// Its name as [`shown_name`] cleans it, else (no name, or nothing of it
/// left) its default ([`runtime_default_name`]). The runtime keeps its name
/// as read: only what is shown is cleaned.
pub fn runtime_shown_name(runtime: &Runtime) -> String {
    own_shown_name(runtime.name.as_deref()).unwrap_or_else(|| runtime_default_name(&runtime.place))
}

/// The name a runtime that does not exist yet would be shown by, with `name`
/// (checked, `None` when blank) at `place`: [`runtime_shown_name`] of it.
pub fn shown_name_at(name: Option<String>, place: &Place) -> String {
    runtime_shown_name(&Runtime {
        id: RuntimeId::random(),
        name,
        connect: true,
        place: place.clone(),
        isolation: None,
    })
}

/// [`runtime_shown_name`], but an unnamed this computer reads
/// [`THIS_COMPUTER_IN_SENTENCE`].
pub fn runtime_in_sentence(runtime: &Runtime) -> String {
    match (own_shown_name(runtime.name.as_deref()), &runtime.place) {
        (Some(name), _) => name,
        (None, Place::ThisComputer) => THIS_COMPUTER_IN_SENTENCE.to_owned(),
        (None, place) => runtime_default_name(place),
    }
}

/// A runtime this version cannot use, at `index` (from 0) in its Workspace:
/// its name as shown when it has a text one with something left, else
/// "Runtime {index + 1}".
pub fn kept_shown_name(name: Option<&str>, index: usize) -> String {
    own_shown_name(name).unwrap_or_else(|| format!("Runtime {}", index + 1))
}

/// The shown name of each runtime of `workspace`, in order (usable:
/// [`runtime_shown_name`]; kept: [`kept_shown_name`] by its place now).
pub fn shown_names(workspace: &Workspace) -> Vec<String> {
    workspace
        .runtimes()
        .iter()
        .enumerate()
        .map(|(index, entry)| match entry {
            RuntimeEntry::Known(runtime) => runtime_shown_name(runtime),
            RuntimeEntry::Kept { name, .. } => kept_shown_name(name.as_deref(), index),
        })
        .collect()
}

/// `shown_names(workspace)[index]`; `None` when `index` is no place of it.
pub fn entry_shown_name(workspace: &Workspace, index: usize) -> Option<String> {
    shown_names(workspace).into_iter().nth(index)
}

/// [`shown_names`] but the one at `index`; all of them when `index` is no
/// place of `workspace`.
pub fn other_shown_names(workspace: &Workspace, index: usize) -> Vec<String> {
    let mut names = shown_names(workspace);
    if index < names.len() {
        names.remove(index);
    }
    names
}

/// The runtime name typed: `Ok(None)` when blank; else the name on one
/// line, 1 to [`MAX_NAME_CHARS`] characters ([`validate_name`]'s rule and
/// its [`NAME_TOO_LONG`]).
///
/// # Errors
///
/// What [`validate_name`] answers but for a blank name: [`NAME_TOO_LONG`].
pub fn validate_runtime_name(input: &str) -> Result<Option<String>, &'static str> {
    match validate_name(input) {
        Ok(name) => Ok(Some(name)),
        Err(NAME_REQUIRED) => Ok(None),
        Err(refusal) => Err(refusal),
    }
}

/// When `shown` is already the shown name of one of `others` (compared
/// ignoring letter case), the sentence under the runtime's name, naming
/// that other as it is shown.
pub fn runtime_name_taken(others: &[String], shown: &str) -> Option<String> {
    let shown = shown.to_lowercase();
    others
        .iter()
        .find(|other| other.to_lowercase() == shown)
        .map(|other| {
            format!(
                "Another runtime of this Workspace is shown as {other}. Give this one another \
                 name."
            )
        })
}

/// [`runtime_name_taken`]`(others, shown)`, unless `before` is the name the
/// runtime was shown by until now and `shown` is still that name (compared
/// ignoring letter case): a name it already shared with another is not
/// refused again, so that the rest of an Edit is saved. `before` is `None`
/// for a runtime being added.
pub fn runtime_name_refused(
    others: &[String],
    before: Option<&str>,
    shown: &str,
) -> Option<String> {
    if before.is_some_and(|before| before.to_lowercase() == shown.to_lowercase()) {
        return None;
    }
    runtime_name_taken(others, shown)
}

/// The items of a Workspace's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceMenuVm {
    /// [`RENAME_LABEL`], always in the menu: whether it is enabled.
    pub rename: bool,
    /// [`REMOVE_LABEL`]: `None`, not in the menu; `Some(enabled)`.
    pub remove: Option<bool>,
    /// The line above the items, which says why one is disabled; set only
    /// when one is.
    pub reason: Option<&'static str>,
    /// [`ADD_RUNTIME_ITEM`], always in the menu, between `Rename…` and
    /// `Remove…`: whether it is enabled.
    pub add_runtime: bool,
    /// The line above it when it is disabled: [`MAX_RUNTIMES_TEXT`].
    pub add_reason: Option<&'static str>,
}

/// The menu of `workspace`, `open` being the open Workspace: `Rename…` on
/// every Workspace, enabled, also on the open one (a name is a label) and
/// one whose first runtime this version cannot use; `Add runtime…` on every
/// one, the open one and the built-in one too, disabled under
/// [`MAX_RUNTIMES_TEXT`] when it has [`MAX_RUNTIMES`] runtimes; `Remove…` on
/// every one but `local`, disabled on the open one, under
/// [`OPEN_ANOTHER_FIRST`]. The open `local`'s menu has no disabled item, so
/// no line.
pub fn workspace_menu(workspace: &Workspace, open: &WorkspaceId) -> WorkspaceMenuVm {
    let is_open = &workspace.id == open;
    let remove = (!workspace.id.is_local()).then_some(!is_open);
    let add_runtime = workspace.runtimes().len() < MAX_RUNTIMES;
    WorkspaceMenuVm {
        rename: true,
        remove,
        reason: (remove == Some(false)).then_some(OPEN_ANOTHER_FIRST),
        add_runtime,
        add_reason: (!add_runtime).then_some(MAX_RUNTIMES_TEXT),
    }
}

/// The items of a runtime's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeMenuVm {
    /// Whether [`EDIT_LABEL`] is in the menu: a runtime this version can
    /// use. It is never disabled.
    pub edit: bool,
    /// [`REMOVE_LABEL`]: `None`, not in the menu; `Some(enabled)`.
    pub remove: Option<bool>,
    /// The line above the items, which says why `Remove…` is disabled; set
    /// only when it is.
    pub reason: Option<&'static str>,
    /// The install over SSH's items (a runtime on another machine): they
    /// show after a separator.
    pub daemon: bool,
}

/// One row of a Workspace's card: one of its runtimes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeRowVm {
    /// What its element ids carry, never reused by another runtime of the
    /// list: the runtime's id, or, for a kept one that took none,
    /// "kept-<16 hex digits>-<n>": a hash of what it holds
    /// (`std::hash::DefaultHasher` over its value written out) and its
    /// number, from 0, among the Workspace's kept runtimes without an id
    /// that hold exactly the same.
    pub key: String,
    /// How it is found again ([`RuntimeEntry::reference`]).
    pub target: RuntimeRef,
    /// Its shown name ([`shown_names`]).
    pub shown: String,
    /// What the row says of it. Alone in its Workspace: "Runtime: {shown}",
    /// and for a named runtime this version can use " · {its default}"
    /// after it; for one it cannot use, its [`Self::note`]'s sentence in
    /// the line's place. One of several: "{shown}", with a named usable
    /// one's default after it.
    pub line: String,
    /// Under the line, one of several: [`NEWER_KIND_TEXT`] or
    /// [`UNREADABLE_TEXT`] for a runtime this version cannot use; `None`
    /// for one it can.
    pub note: Option<&'static str>,
    /// The runtime, when this version can use it; its Edit form starts with
    /// it. `None` for one it cannot.
    pub runtime: Option<Runtime>,
    /// It is the runtime the open Workspace's shell shows.
    pub is_shown: bool,
    /// Its menu. A row whose menu has no item draws no button.
    pub menu: RuntimeMenuVm,
    /// The other runtimes' shown names ([`other_shown_names`]), which the
    /// Edit form checks against.
    pub others: Vec<String>,
    /// The question before it is removed: its title.
    pub remove_title: String,
    /// What that question says stays ([`remove_runtime_text`]), and after it
    /// [`no_runtime_left_text`] when this is the only runtime of its
    /// Workspace this version can use and the Workspace has another.
    pub remove_text: String,
    /// Its Workspace's folder when the runtime is this computer: where the
    /// question, when it opens, looks for sign-in folders
    /// ([`with_folders_text`]). `None` for any other.
    pub local_folder: Option<PathBuf>,
}

/// One Workspace of the page: its card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRowVm {
    pub id: WorkspaceId,
    /// Its name as shown, or its id when nothing of the name is left
    /// ([`shown_name_or_id`]), so the card always shows something.
    pub name: String,
    /// What the Rename form's name field starts with: the name as shown
    /// ([`shown_name`]), empty when nothing of it is left, so that Save
    /// never stores the id as a name.
    pub edit_name: String,
    pub is_open: bool,
    /// [`OPEN_LABEL`], [`BACK_TO_IT_LABEL`] on the open one; `None` when it
    /// has no runtime this version can use.
    pub open_label: Option<&'static str>,
    /// Its menu ([`workspace_menu`]).
    pub menu: WorkspaceMenuVm,
    /// [`RUNTIMES_CAPTION`] over the rows when the Workspace has two or more
    /// runtimes.
    pub runtimes_caption: Option<&'static str>,
    /// One row per runtime, in the file's order.
    pub runtimes: Vec<RuntimeRowVm>,
    /// What the question before a remove says stays ([`remove_text`]).
    pub remove_text: String,
    /// The Workspace's folder when a usable runtime of it is this computer:
    /// where the question, when it opens, looks for sign-in folders
    /// ([`with_folders_text`]). `None` when none is.
    pub local_folder: Option<PathBuf>,
    /// A usable runtime of it is this computer: the Add form's `This
    /// computer` is then disabled.
    pub has_this_computer: bool,
}

/// One card per Workspace of `list`, in its order, `open` being the open
/// Workspace and `app_home` the app's home, where every Workspace's folder
/// is ([`workspace_folder`]), which the question before a remove names.
/// `shown` is the runtime the open Workspace's shell shows.
pub fn workspace_rows(
    list: &WorkspaceList,
    open: &WorkspaceId,
    shown: &RuntimeId,
    app_home: &Path,
) -> Vec<WorkspaceRowVm> {
    list.workspaces()
        .iter()
        .map(|workspace| {
            let id = workspace.id.clone();
            let usable = workspace.first_usable().is_some();
            let is_open = usable && &workspace.id == open;
            let several = workspace.runtimes().len() > 1;
            let has_this_computer = workspace
                .usable()
                .any(|runtime| runtime.place == Place::ThisComputer);
            let names = shown_names(workspace);
            let keys = row_keys(workspace);
            let runtimes = workspace
                .runtimes()
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    let is_shown = is_open && entry.id() == Some(shown);
                    let mut row = runtime_row(
                        entry,
                        (index, several, is_shown),
                        keys[index].clone(),
                        &names,
                    );
                    set_remove(&mut row, list, workspace, entry, app_home);
                    row
                })
                .collect();
            WorkspaceRowVm {
                name: shown_name_or_id(&workspace.name, &id),
                edit_name: shown_name(&workspace.name),
                is_open,
                open_label: usable.then_some(if is_open {
                    BACK_TO_IT_LABEL
                } else {
                    OPEN_LABEL
                }),
                menu: workspace_menu(workspace, open),
                runtimes_caption: several.then_some(RUNTIMES_CAPTION),
                runtimes,
                remove_text: remove_text(workspace, app_home),
                local_folder: has_this_computer.then(|| workspace_folder(app_home, &id)),
                has_this_computer,
                id,
            }
        })
        .collect()
}

/// Gives `row`, the row of `entry` of `workspace`, its `Remove…` and the
/// question before it: not in the menu of the built-in Workspace's first
/// runtime; disabled, under its line, by the first of these that holds: the
/// Workspace's only runtime, the runtime the shell shows, the first when the
/// next cannot take the first place.
fn set_remove(
    row: &mut RuntimeRowVm,
    list: &WorkspaceList,
    workspace: &Workspace,
    entry: &RuntimeEntry,
    app_home: &Path,
) {
    let (remove, reason) = match list.remove_refused(&workspace.id, &row.target) {
        Some(RemoveRefused::BuiltInFirst) => (None, None),
        Some(RemoveRefused::Last) => (Some(false), Some(LAST_RUNTIME_TEXT)),
        _ if row.is_shown => (Some(false), Some(SHOW_ANOTHER_FIRST)),
        Some(RemoveRefused::NextCannotStandFirst) => {
            (Some(false), Some(NEXT_CANNOT_STAND_FIRST_TEXT))
        }
        Some(RemoveRefused::NotListed) => (Some(false), None),
        None => (Some(true), None),
    };
    row.menu.remove = remove;
    row.menu.reason = reason;
    let name = shown_name_or_id(&workspace.name, &workspace.id);
    row.remove_title = remove_runtime_title(&row.shown, &name);
    row.remove_text = remove_runtime_text(entry, &workspace_folder(app_home, &workspace.id));
    row.local_folder = matches!(
        entry,
        RuntimeEntry::Known(runtime) if runtime.place == Place::ThisComputer
    )
    .then(|| workspace_folder(app_home, &workspace.id));
    let only_usable = workspace.runtimes().len() > 1 && workspace.usable().count() == 1;
    if only_usable && matches!(entry, RuntimeEntry::Known(_)) {
        row.remove_text.push_str(&no_runtime_left_text(&name));
    }
}

/// The key of each runtime of `workspace`'s row, in order: its id, or for a
/// kept runtime that took none "kept-<16 hex digits>-<n>" ([`RuntimeRowVm::key`]).
fn row_keys(workspace: &Workspace) -> Vec<String> {
    let mut seen: Vec<(u64, usize)> = Vec::new();
    workspace
        .runtimes()
        .iter()
        .map(|entry| match entry {
            RuntimeEntry::Kept { id: None, raw, .. } => {
                let mut hasher = DefaultHasher::new();
                raw.to_string().hash(&mut hasher);
                let hash = hasher.finish();
                let number = match seen.iter_mut().find(|(other, _)| *other == hash) {
                    Some((_, count)) => {
                        *count += 1;
                        *count
                    }
                    None => {
                        seen.push((hash, 0));
                        0
                    }
                };
                format!("kept-{hash:016x}-{number}")
            }
            known_or_with_id => known_or_with_id
                .id()
                .map(|id| id.as_str().to_owned())
                .unwrap_or_default(),
        })
        .collect()
}

/// The row of `entry`: `(index, several, is_shown)` are its place among its
/// Workspace's runtimes, whether it has several, and whether the open
/// Workspace's shell shows it; `key` is [`RuntimeRowVm::key`] and `names`
/// the shown names of all the Workspace's runtimes ([`shown_names`]).
fn runtime_row(
    entry: &RuntimeEntry,
    (index, several, is_shown): (usize, bool, bool),
    key: String,
    names: &[String],
) -> RuntimeRowVm {
    let shown = names[index].clone();
    let mut others = names.to_vec();
    others.remove(index);
    let target = entry.reference(index);
    match entry {
        RuntimeEntry::Known(runtime) => {
            // A named runtime also says its default, where a row has room.
            let line = match own_shown_name(runtime.name.as_deref()) {
                Some(_) => format!("{shown} · {}", runtime_default_name(&runtime.place)),
                None => shown.clone(),
            };
            RuntimeRowVm {
                key,
                target,
                line: if several {
                    line
                } else {
                    shown_runtime_line(&line)
                },
                note: None,
                runtime: Some(runtime.clone()),
                is_shown,
                // Also the runtime the shell shows, whose Edit form changes
                // its name and keeps how it is reached.
                menu: RuntimeMenuVm {
                    edit: true,
                    remove: None,
                    reason: None,
                    daemon: matches!(runtime.place, Place::Ssh(_)),
                },
                shown,
                others,
                remove_title: String::new(),
                remove_text: String::new(),
                local_folder: None,
            }
        }
        RuntimeEntry::Kept { why, .. } => {
            let said = match why {
                Kept::NewerKind => NEWER_KIND_TEXT,
                Kept::Unreadable => UNREADABLE_TEXT,
            };
            let (line, note) = if several {
                (shown.clone(), Some(said))
            } else {
                (said.to_owned(), None)
            };
            RuntimeRowVm {
                key,
                target,
                shown,
                line,
                note,
                runtime: None,
                is_shown: false,
                menu: RuntimeMenuVm {
                    edit: false,
                    remove: None,
                    reason: None,
                    daemon: false,
                },
                others,
                remove_title: String::new(),
                remove_text: String::new(),
                local_folder: None,
            }
        }
    }
}

/// What the question before `workspace` is removed says stays, `app_home`
/// being the app's home: for one runtime its sentence alone
/// ([`remove_local_text`] of the Workspace's folder, [`remove_ssh_text`], or
/// [`NEWER_REMOVE_TEXT`] for one this version cannot use); for several, one
/// line per runtime, each "{shown name}: {its sentence}".
pub fn remove_text(workspace: &Workspace, app_home: &Path) -> String {
    let said = |entry: &RuntimeEntry| match entry {
        RuntimeEntry::Known(runtime) => match &runtime.place {
            Place::ThisComputer => remove_local_text(&workspace_folder(app_home, &workspace.id)),
            Place::Ssh(ssh) => remove_ssh_text(ssh),
        },
        RuntimeEntry::Kept { .. } => NEWER_REMOVE_TEXT.to_owned(),
    };
    match workspace.runtimes() {
        [one] => said(one),
        several => several
            .iter()
            .zip(shown_names(workspace))
            .map(|(entry, shown)| format!("{shown}: {}", said(entry)))
            .collect::<Vec<_>>()
            .join("\n"),
    }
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

/// What the card shows for the open Workspace: its button (the dot, the
/// name, the menu) and, under it, its runtime's line, whose popover says,
/// top to bottom, [`Self::plain_runtime_line`], [`Self::default_name`],
/// [`Self::connection`], [`Self::version`], then what the runtime reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardVm {
    /// Its name as shown ([`shown_name_or_id`]): one line, at most
    /// [`MAX_NAME_CHARS`] characters.
    pub name: String,
    /// What the compact card shows: [`agent_initial`] of the name.
    pub initial: String,
    pub status: CardStatus,
    /// The runtime's queue is held: the card carries a mark, and the
    /// runtime's names say so.
    pub held: bool,
    /// The runtime's line, drawn as it is: "Runtime: <shown name>"
    /// ([`shown_runtime_line`] of [`runtime_shown_name`]), and ` · {label}`
    /// after it while the default program's agents row has a label
    /// ([`card_with_sign_ins`]).
    pub runtime_line: String,
    /// The runtime's line without the sign-in label: the runtime's info
    /// popover's first line.
    pub plain_runtime_line: String,
    /// A named runtime's default ([`runtime_default_name`]), under its line
    /// in the popover.
    pub default_name: Option<String>,
    /// D28's item 2: the connection's lines, top to bottom. Connected:
    /// [`connected_text`] and, on an SSH port-forward, why
    /// ([`forward_reason_text`]) and, on the one the runtime always uses
    /// while its daemon still listens for HTTPS, [`still_listens_text`].
    /// Not connected: [`CONNECTING_TEXT`] or [`RECONNECTING_TEXT`] then the
    /// banner's lines after its headline, while it is a warning;
    /// [`CARD_NOT_CONNECTED_TEXT`] then the banner's lines, while it is an
    /// error.
    pub connection: Vec<String>,
    /// While connected, [`daemon_version_text`].
    pub version: Option<String>,
    /// The tooltip on the name: "{name}\nRuntime: {shown name}", the line
    /// ending with ` · {label}` when [`Self::runtime_line`] does.
    pub tooltip: String,
    /// The expanded card's button: "Workspace {name}, {connected |
    /// connecting | not connected}".
    pub a11y_label: String,
    /// The expanded card's runtime line: "Runtime: {shown name}, {state}",
    /// and ", queue held" while [`Self::held`]; the line may end with ` ·
    /// {label}`. It carries no count of signed-out sign-ins: the expanded
    /// card's Sign-ins button says it.
    pub runtime_a11y_label: String,
    /// The compact card, whose one node is its marker (no runtime line
    /// beside it): "Workspace {name}, Runtime: {shown name}, {state}", and
    /// ", queue held" while [`Self::held`]; the line may end with ` ·
    /// {label}`, and the name may end with `, {n} signed out`.
    pub compact_a11y_label: String,
    /// The name of the compact card's runtime marker when the card has two
    /// runtimes or more: [`Self::runtime_a11y_label`], which may end with
    /// `, {n} signed out`.
    pub compact_runtime_a11y_label: String,
    /// The Runtime selector as a menu ([`selector_vm`]): `Some` when the
    /// Workspace has two or more runtimes this version can use; `None`: the
    /// runtime's line stays a line.
    pub selector: Option<SelectorVm>,
    /// The compact card's runtime marker: [`agent_initial`] of the shown
    /// runtime's shown name.
    pub runtime_initial: String,
}

/// The Runtime selector's last item: it shows the page.
pub const RUNTIMES_ITEM: &str = "Runtimes…";

/// One runtime in the Runtime selector's menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorRowVm {
    /// As the page's row of it ([`RuntimeRowVm::key`]): what its element id
    /// carries.
    pub key: String,
    /// A usable runtime: its shown name. One this version cannot use:
    /// "<shown name> · <its sentence>" ([`NEWER_KIND_TEXT`] or
    /// [`UNREADABLE_TEXT`]).
    pub label: String,
    /// The runtime it switches to; `None`: drawn disabled, not choosable.
    pub runtime: Option<RuntimeId>,
    /// It is the runtime shown.
    pub checked: bool,
}

/// The Runtime selector as a menu: the Workspace's usable runtimes in their
/// order, then its other runtimes in theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorVm {
    pub rows: Vec<SelectorRowVm>,
}

/// `Some` when `workspace` has two or more runtimes this version can use;
/// `None`: the selector is the line, as built. `shown` is the runtime the
/// shell shows.
pub fn selector_vm(workspace: &Workspace, shown: &RuntimeId) -> Option<SelectorVm> {
    if workspace.usable().count() < 2 {
        return None;
    }
    let (names, keys) = (shown_names(workspace), row_keys(workspace));
    let entries = workspace.runtimes();
    let row = |index: usize| match &entries[index] {
        RuntimeEntry::Known(runtime) => SelectorRowVm {
            key: keys[index].clone(),
            label: names[index].clone(),
            checked: runtime.id == *shown,
            runtime: Some(runtime.id.clone()),
        },
        RuntimeEntry::Kept { why, .. } => SelectorRowVm {
            key: keys[index].clone(),
            label: format!("{} · {}", names[index], kept_text(why)),
            runtime: None,
            checked: false,
        },
    };
    let (usable, kept): (Vec<usize>, Vec<usize>) =
        (0..entries.len()).partition(|index| matches!(entries[*index], RuntimeEntry::Known(_)));
    Some(SelectorVm {
        rows: usable.into_iter().chain(kept).map(row).collect(),
    })
}

/// What a runtime this version cannot use says of itself.
fn kept_text(why: &Kept) -> &'static str {
    match why {
        Kept::NewerKind => NEWER_KIND_TEXT,
        Kept::Unreadable => UNREADABLE_TEXT,
    }
}

/// The connection's first line while connected to a daemon on this
/// computer, or on another machine before the link has said its path.
pub const CONNECTED_TEXT: &str = "Connected";
/// The connection's first line while connected through an SSH
/// port-forward.
pub const FORWARD_CONNECTED_TEXT: &str = "Connected through an SSH port-forward";
/// The connection's first line while the link connects for the first time.
pub const CONNECTING_TEXT: &str = "Connecting…";
/// The connection's first line while the link connects again.
pub const RECONNECTING_TEXT: &str = "Reconnecting…";
/// The connection's first line while the link has stopped on something
/// that needs the owner. (`view_models::NOT_CONNECTED_TEXT`, a command's
/// sentence, is another text.)
pub const CARD_NOT_CONNECTED_TEXT: &str = "Not connected";

/// The connection's first line while connected, `path` being the path the
/// link took at its last connect to a daemon on another machine (`None` for
/// this computer): [`CONNECTED_TEXT`], "Connected over HTTPS, port {port}"
/// or [`FORWARD_CONNECTED_TEXT`].
pub fn connected_text(path: Option<&PathInUse>) -> String {
    match path {
        None => CONNECTED_TEXT.to_owned(),
        Some(PathInUse::Https { port, .. }) => format!("Connected over HTTPS, port {port}"),
        Some(PathInUse::PortForward(_)) => FORWARD_CONNECTED_TEXT.to_owned(),
    }
}

/// The daemon's line while connected: the app's own version and protocol,
/// since a link accepts no other.
pub fn daemon_version_text() -> String {
    format!(
        "Daemon {}, protocol {}",
        smithagents_core::VERSION,
        smithagents_core::PROTOCOL
    )
}

/// The card of `workspace`, the name in a sentence its link started with
/// being `runtime` ([`runtime_in_sentence`]), its connection `connection`,
/// the banner the shell shows `banner` (`None` while connected), the path
/// the link took at its last connect `path`
/// ([`ShellModel::data_path`](crate::model::ShellModel::data_path)), and
/// whether its runtime's queue is `held`
/// ([`RuntimeInfoVm::held`](crate::limits_vm::RuntimeInfoVm::held)).
///
/// The shown name and the default come from `shown`, the runtime the shell
/// shows (a usable runtime of the Workspace; one the Workspace no longer
/// holds draws the line empty); `runtime` names it only in the port-forward's
/// reason. The path is said
/// only for a runtime on another machine while connected: the path of the
/// last connect may be gone, and the next connect says its own before it is
/// connected. A runtime on this computer has no path to say.
pub fn card_vm(
    workspace: &Workspace,
    shown: &RuntimeId,
    runtime: &str,
    connection: &Connection,
    banner: Option<&BannerVm>,
    path: Option<&PathInUse>,
    held: bool,
) -> CardVm {
    let name = shown_name_or_id(&workspace.name, &workspace.id);
    let status = card_status_of(banner);
    let first = workspace.find(shown);
    let runtime_line = shown_runtime_line(&first.map(runtime_shown_name).unwrap_or_default());
    let default_name = first
        .filter(|first| own_shown_name(first.name.as_deref()).is_some())
        .map(|first| runtime_default_name(&first.place));
    let connection = match banner {
        None => {
            let remote = first.is_some_and(|first| matches!(first.place, Place::Ssh(_)));
            let path = path.filter(|_| remote);
            let mut lines = vec![connected_text(path)];
            if let Some(PathInUse::PortForward(why)) = path {
                lines.push(forward_reason_text(runtime, why));
                if let ForwardReason::Always {
                    still_listens: Some(port),
                } = why
                {
                    lines.push(still_listens_text(*port));
                }
            }
            lines
        }
        Some(banner) => {
            // A warning's first line is its headline, which the word
            // stands for; an error's text is all its own.
            let (word, headline) = match (banner.severity, connection) {
                (BannerSeverity::Warning, Connection::Reconnecting) => (RECONNECTING_TEXT, 1),
                (BannerSeverity::Warning, _) => (CONNECTING_TEXT, 1),
                (BannerSeverity::Error, _) => (CARD_NOT_CONNECTED_TEXT, 0),
            };
            let lines = banner.text.lines().skip(headline);
            std::iter::once(word)
                .chain(lines.filter(|line| !line.trim().is_empty()))
                .map(str::to_owned)
                .collect()
        }
    };
    let state = card_status_text(status);
    let card = CardVm {
        initial: agent_initial(&name),
        selector: selector_vm(workspace, shown),
        runtime_initial: agent_initial(&first.map(runtime_shown_name).unwrap_or_default()),
        tooltip: String::new(),
        a11y_label: format!("Workspace {name}, {state}"),
        runtime_a11y_label: String::new(),
        compact_a11y_label: String::new(),
        compact_runtime_a11y_label: String::new(),
        version: (status == CardStatus::Connected).then(daemon_version_text),
        name,
        status,
        held,
        plain_runtime_line: runtime_line.clone(),
        runtime_line: String::new(),
        default_name,
        connection,
    };
    with_runtime_line(card, runtime_line, 0)
}

/// What the card's names add while the runtime's queue is held.
const HELD_TEXT: &str = ", queue held";

/// `card` with the runtime's line `line` and the names that say it: the
/// tooltip, the expanded card's runtime name, and the compact card's names,
/// which end with `, {signed_out} signed out` while `signed_out` is not 0.
fn with_runtime_line(mut card: CardVm, line: String, signed_out: usize) -> CardVm {
    let state = card_status_text(card.status);
    let held_text = if card.held { HELD_TEXT } else { "" };
    let count = if signed_out > 0 {
        format!(", {signed_out} signed out")
    } else {
        String::new()
    };
    card.tooltip = format!("{}\n{line}", card.name);
    card.runtime_a11y_label = format!("{line}, {state}{held_text}");
    card.compact_runtime_a11y_label = format!("{line}, {state}{held_text}{count}");
    card.compact_a11y_label = format!("Workspace {}, {line}, {state}{held_text}{count}", card.name);
    card.runtime_line = line;
    card
}

/// `card` with the label of the default program's agents row after its
/// runtime's line (` · {label}`), and, while `signed_out` is not 0, `,
/// {signed_out} signed out` at the end of the compact markers' names that
/// carry the runtime. The runtime's info popover keeps the plain line, and
/// the expanded card's names carry no count: its Sign-ins button says it.
pub fn card_with_sign_ins(card: CardVm, label: Option<&str>, signed_out: usize) -> CardVm {
    let line = match label {
        Some(label) => format!("{} · {label}", card.plain_runtime_line),
        None => card.plain_runtime_line.clone(),
    };
    with_runtime_line(card, line, signed_out)
}

/// The connection's word, as the card's name says it: "connected",
/// "connecting" or "not connected".
pub fn card_status_text(status: CardStatus) -> &'static str {
    match status {
        CardStatus::Connected => "connected",
        CardStatus::Connecting => "connecting",
        CardStatus::Failed => "not connected",
    }
}

/// Why the link to the runtime named `runtime` (its name in a sentence at
/// the link's start) reaches its daemon by an SSH port-forward, for the
/// runtime's popover.
///
/// A host here is this computer's, never the other machine's: the
/// runtime's own address, or the host `ssh -G` reads from this
/// computer's SSH configuration. Both were checked when they were read: an
/// address by [`parse_address`] (1 to 255 of `A-Z a-z 0-9 . _ : % [ ] -`),
/// and the host of a machine reached through another one cleaned as the
/// last line `ssh` prints is (no control, direction or zero-width
/// character, at most 256 characters).
pub fn forward_reason_text(runtime: &str, reason: &ForwardReason) -> String {
    match reason {
        ForwardReason::Always { .. } => "This runtime always uses an SSH port-forward.".to_owned(),
        ForwardReason::NoHttps => format!(
            "The daemon on {runtime} was started without HTTPS. It uses HTTPS after its next \
             start."
        ),
        ForwardReason::Proxied { host } => format!(
            "{host} is reached through another machine, so this runtime uses an SSH \
             port-forward."
        ),
        ForwardReason::Unreachable { host, port } => {
            format!("Port {port} on {host} cannot be reached from this computer.")
        }
        ForwardReason::Impostor { host, port } => format!(
            "Port {port} on {host} is answered by something other than this runtime's daemon."
        ),
    }
}

/// Under the reason of the port-forward a runtime always uses, when its
/// daemon was started with HTTPS: the runtime's choice takes effect at the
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
/// "Repository path", or "Repository path on {runtime}" for a runtime on
/// another machine, named as its link started with it, where the path is
/// one on that machine.
pub fn repo_path_label(runtime: &str, remote: bool) -> String {
    if remote {
        format!("Repository path on {runtime}")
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
/// `open` checked. One with no runtime this version can use is not listed.
pub fn card_choices(list: &WorkspaceList, open: &WorkspaceId) -> Vec<CardChoiceVm> {
    list.workspaces()
        .iter()
        .filter(|workspace| workspace.first_usable().is_some())
        .map(|workspace| CardChoiceVm {
            id: workspace.id.clone(),
            name: shown_name_or_id(&workspace.name, &workspace.id),
            checked: &workspace.id == open,
        })
        .collect()
}

// ---- A runtime on another machine ---------------------------------------------

/// How the daemon's line begins when it cannot listen on its `--listen`
/// address: `smithagentsd: could not listen on <ip>:<port>: <reason>`.
const CANNOT_LISTEN: &str = "smithagentsd: could not listen on ";

/// The sentence for `error` on the way to the daemon on the runtime named
/// `runtime` (its name in a sentence at the link's start) at `destination`;
/// empty for NotAnswering with `in_a_row` below 3 (the banner then shows its
/// headline alone). What came from the other machine (the last line `ssh`
/// printed, the daemon's log) was cleaned and cut by the runner already, and
/// only that is shown of it.
pub fn remote_failure_text(runtime: &str, destination: &str, error: &RemoteError) -> String {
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
        RemoteError::NotInstalled => format!("SmithAgents is not installed on {runtime}."),
        RemoteError::Unusable => {
            format!("The SmithAgents daemon on {runtime} cannot be used by this app.")
        }
        RemoteError::Older { running, needed } => format!(
            "{runtime} runs an older SmithAgents daemon ({}, protocol {}; this app needs {}, \
             protocol {}).",
            running.version, running.protocol, needed.version, needed.protocol
        ),
        RemoteError::Newer { running, needed } => format!(
            "{runtime} runs a newer SmithAgents daemon ({}, protocol {}; this app has {}, \
             protocol {}). Update this app to use it.",
            running.version, running.protocol, needed.version, needed.protocol
        ),
        RemoteError::DidNotStart { exit, log } => {
            let last = log.last();
            let port = last
                .filter(|_| *exit == Some(4))
                .and_then(|line| cannot_listen_on(line));
            let sentence = match port {
                Some(port) => format!(
                    "The daemon on {runtime} could not listen on port {port}. Choose another \
                     HTTPS port for this runtime."
                ),
                None => format!("The daemon did not start on {runtime}."),
            };
            match last {
                Some(line) => format!("{sentence}\n{line}"),
                None => sentence,
            }
        }
        RemoteError::PortInUse { port } => format!(
            "Port {port} is already in use on {runtime}. Choose another HTTPS port for this \
             runtime."
        ),
        RemoteError::NotAnswering { in_a_row } if *in_a_row < 3 => String::new(),
        RemoteError::NotAnswering { .. } => {
            format!("The daemon on {runtime} is not answering.")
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
            format!("Copying the daemon to {runtime} failed: {last_line}")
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
        RemoteError::DidNotStop => format!("The daemon on {runtime} did not stop."),
        RemoteError::NoTar => {
            format!("tar is not installed on {runtime}. SmithAgents needs it to copy the daemon.")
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
            "The daemon's folder on {runtime} cannot be written, so the daemon cannot be put \
             there. Choose another folder with Edit…, or make it writable there."
        ),
        // Free space rounded down and what is needed rounded up: the two
        // never read the same while there is less free than needed.
        RemoteError::NoRoom { free, needed } => format!(
            "Only {} free on {runtime}; the daemon needs {}.",
            size_text_rounded(*free, Rounding::Down),
            size_text_rounded(*needed, Rounding::Up)
        ),
        RemoteError::ForeignBin => format!(
            "The daemon's folder on {runtime} has a bin folder that is not SmithAgents' own, \
             so the daemon cannot be put there. Choose another folder with Edit…."
        ),
        // The names were cleaned and cut by the library. They read
        // `".DS_Store"`, `"a" and "b"`, `"a", "b" and "c"`; with more entries
        // than names, `"a", "b", "c", "d", "e" and 2 more`; with no name,
        // `1 entry` or `<count> entries`. The number of the verb and the
        // pronoun is the count's, and the count is never below the names
        // (the library's never is; an error built by hand may be). Inside
        // the quotes a `"` is written `\"` and a backslash `\\`, so one name
        // never reads as two.
        RemoteError::StrayInBin { names, count } => {
            let count = (*count).max(names.len() as u64);
            let quoted: Vec<String> = names
                .iter()
                .map(|name| format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\"")))
                .collect();
            let rest = count - names.len() as u64;
            let entries = match quoted.split_last() {
                None if count == 1 => "1 entry".to_owned(),
                None => format!("{count} entries"),
                Some(_) if rest > 0 => format!("{} and {rest} more", quoted.join(", ")),
                Some((last, [])) => last.clone(),
                Some((last, first)) => format!("{} and {last}", first.join(", ")),
            };
            let (verb, pronoun) = if count == 1 {
                ("is", "it")
            } else {
                ("are", "them")
            };
            format!(
                "The daemon's bin folder on {runtime} also holds {entries}, which {verb} not \
                 SmithAgents' own. Remove {pronoun} there, then try again."
            )
        }
        RemoteError::CannotTellMounts => format!(
            "SmithAgents cannot tell what is mounted in the daemon's folder on {runtime}, so it \
             does not put a daemon there."
        ),
        RemoteError::RunsWithoutProgram => format!(
            "A SmithAgents daemon is running on {runtime}, but its program there is missing or \
             cannot be used. Reinstall daemon… replaces it, after asking."
        ),
        RemoteError::DidNotAnswer => {
            format!("The daemon on {runtime} did not answer, so its version is not known.")
        }
        RemoteError::NoLocalRelay => "SmithAgents could not open its local relay.".to_owned(),
        RemoteError::RunsThere => format!("A SmithAgents daemon is running on {runtime} now."),
        RemoteError::OperationInProgress => format!(
            "Another operation is already updating the daemon on {runtime}. Wait a moment and try again."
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
