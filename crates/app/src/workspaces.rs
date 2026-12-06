//! The Workspaces this app knows and their runtimes:
//! `<app home>/app-workspaces.json`, for example
//!
//! ```json
//! { "version": 1,
//!   "last_opened": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
//!   "workspaces": [
//!     { "id": "local", "name": "Main", "runtime": { "kind": "local" } },
//!     { "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio",
//!       "runtime": { "kind": "local", "name": "Laptop" },
//!       "more_runtimes": [
//!         { "id": "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0d", "name": "build box",
//!           "kind": "ssh", "destination": "dev@build.example", "port": null,
//!           "home": "~/.smithagents", "data_path": "auto", "https_port": 7443,
//!           "https_listen": "0.0.0.0", "https_address": null },
//!         { "id": "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e",
//!           "kind": "ssh", "destination": "dev@gpu.example", "port": null,
//!           "home": "~/.smithagents", "data_path": "port_forward", "https_port": 7443,
//!           "https_listen": "0.0.0.0", "https_address": null, "connect": false } ] } ] }
//! ```
//!
//! - The entry `local` always exists and cannot be removed. It is the
//!   Workspace the app had before there were several: its folder is the app
//!   home, and its first runtime is always this computer, of id `local`,
//!   with that folder as its daemon's home. A file without it gets it back,
//!   first, named [`BUILT_IN_NAME`]. A name the file holds is never changed:
//!   an older app named it "Local", and a list it wrote keeps that name.
//! - Every other entry has a UUID id (lower case, with hyphens) and the
//!   folder `<app home>/app-workspaces/<id>/` ([`workspace_folder`]); when
//!   its first runtime is this computer, that folder is the daemon's home.
//!   Ids are checked whenever the file is read, so an id is always safe as a
//!   folder name.
//! - A name is 1 to [`MAX_NAME_CHARS`] characters after trimming and is
//!   stored trimmed (the form that takes it checks it). Names need not be
//!   unique.
//! - A Workspace has one or more runtimes ([`Workspace::runtimes`]): the
//!   first in `runtime`, the others in `more_runtimes`, which is left out
//!   when there is one. A runtime object
//!   is a `kind` with that kind's keys, `local` (this computer) or `ssh`
//!   (another machine, [`SshRuntime`]), and three keys of every kind: `id`
//!   ([`RuntimeId`]; in `runtime` only when it is not the Workspace's id),
//!   `name` (left out when it has none) and `connect` (left out when true).
//!   So a list in which no runtime was added, named or removed is written as
//!   an app that knows one runtime per Workspace writes it.
//! - A runtime that is added ([`WorkspaceList::add_runtime`]) is appended to
//!   `more_runtimes` with an id of its own, a UUID that no Workspace and no
//!   runtime of the list has; a `more_runtimes` that was not a list of
//!   runtimes is this version's key from then on, at its place. A runtime
//!   that is removed ([`WorkspaceList::remove_runtime`]) leaves the list
//!   and nothing else: what the file held of it that this version does not
//!   know goes with it, and no file or folder is touched. When it was the
//!   first, the next takes its place in `runtime` with the id it has, which
//!   is never the Workspace's, so the Workspace's id stays with its first
//!   runtime only; that is refused when the next could be read differently
//!   as `runtime` than it was as an item (one an older app would set the whole file aside for, or
//!   a usable one while the Workspace's name is blank). The built-in
//!   Workspace's first runtime is never removed, and a Workspace keeps at
//!   least one. At most [`MAX_RUNTIMES`] are added to a Workspace; a file
//!   that holds more is read whole.
//! - A runtime's id is unique across the whole file. A first runtime that
//!   carries none has its Workspace's id; every Workspace's id is kept for
//!   its own first runtime, and `local`'s first runtime has the id `local`
//!   whatever its `id` says.
//! - An `ssh` runtime holds what its keys say and nothing else: each value
//!   is checked as it is read, as the form checks it (a destination and a
//!   home by the client's own parsers, ports 1 to 65535). `port` and
//!   `https_address` may be `null` or left out.
//! - A runtime this version cannot use is kept exactly as read and written
//!   back so, in its place ([`RuntimeEntry::Kept`]): one of a kind it does
//!   not know ([`Kept::NewerKind`]), and one with an id that is taken or
//!   cannot be used, a `name` or a `connect` of another shape, an `ssh`
//!   value that does not pass, or, for a first runtime, a blank name of its
//!   Workspace ([`Kept::Unreadable`]). A later version may write a value
//!   this one refuses, and the owner's other Workspaces and runtimes must
//!   not be lost for it. It is never connected or edited, and nothing of it
//!   reaches `ssh`. A Workspace whose first runtime is kept is listed and
//!   never opened; it may be renamed or removed. Nothing about a runtime
//!   sets the file aside. An older SmithAgents that knows only `local` keeps
//!   an `ssh` entry the same way.
//! - A key this version does not know, at the top of the file, on an entry
//!   or inside a runtime object it can use, is kept and written back in its
//!   place: a newer app, or the owner by hand, may have put it there. A
//!   `more_runtimes` that is not a list of at least one item is such a key.
//!   An object's keys keep the order they were read in (serde_json's
//!   `preserve_order`); a key this version writes that the file lacked goes
//!   at the end of its object, and one of its own that it no longer writes
//!   is taken out. Such a key is never logged.
//! - `last_opened` is the Workspace opened at launch
//!   ([`WorkspaceList::at_launch`]). Launching writes nothing.
//! - The file is the owner's. One that was read and could not be
//!   understood is set aside as [`SET_ASIDE_FILE`], never deleted and never
//!   written over, and the list starts over with `local`. One that could not
//!   be read at all (its permissions, an I/O error) may be a good list: it
//!   is held, left where it is and never written over, and the list's
//!   changes are not saved ([`WorkspacesStore::load`]).
//! - Only one app process per app home changes the list (the one that holds
//!   the app home's lock, [`crate::app_lock`]). Another reads it as always
//!   but never writes it ([`WorkspacesStore::read_only`]).
//! - Nothing in the file is a secret: no token, fingerprint, password or key.
//!   A daemon on another machine has its token and its certificate's
//!   fingerprint read over SSH at each connect, never written here.
//! - Like every other file of this app in the app home, the list and the
//!   folder are named `app-…`. The app home may be shared with another tool
//!   that keeps a `workspaces.json` or a `workspaces/` there: the app never
//!   reads, renames, writes, lists or creates either.
//!
//! The file is written atomically with mode 0600 (see
//! [`crate::atomic_file::write_private`]).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use smithagents_client::remote::{
    parse_address, Destination, HttpsListen, RemoteConfig, RemoteHome,
};
use uuid::Uuid;

/// The name `local` gets when the list starts over or the file lacks it.
pub const BUILT_IN_NAME: &str = "Main";
/// The list's file, in the app home.
pub const WORKSPACES_FILE: &str = "app-workspaces.json";
/// Where a file that cannot be read is set aside, in the app home.
pub const SET_ASIDE_FILE: &str = "app-workspaces.json.unreadable";
/// The status bar's text when the file was set aside.
pub const LIST_SET_ASIDE_TEXT: &str =
    "The list of Workspaces could not be read. It was set aside as app-workspaces.json.unreadable.";
/// The status bar's text, and the start page's notice, in an app process
/// that does not hold the app home's lock.
pub const LIST_READ_ONLY_TEXT: &str = "SmithAgents is already open on this computer. \
     Changes to the list of Workspaces are not saved in this window.";
/// What an Add says when the Workspace's `more_runtimes` holds a value this
/// version cannot read: another version wrote it, and an Add would lose it.
pub const MORE_RUNTIMES_UNREADABLE_TEXT: &str = "This Workspace's runtimes were saved by another \
     version of SmithAgents that this one cannot read, so no runtime is added here.";
/// The longest name, in `char`s after trimming.
pub const MAX_NAME_CHARS: usize = 60;
/// The most runtimes a Workspace is given: a limit on adding. A file that
/// holds more is read whole.
pub const MAX_RUNTIMES: usize = 16;
/// Where the daemon of a new runtime on another machine keeps its home there.
pub const DEFAULT_REMOTE_HOME: &str = "~/.smithagents";
/// The port of a new runtime's HTTPS listener on the other machine.
pub const DEFAULT_HTTPS_PORT: u16 = 7443;
/// The address a new runtime's HTTPS listener binds on the other machine.
pub const DEFAULT_HTTPS_LISTEN: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);

const VERSION: u64 = 1;
const LOCAL_ID: &str = "local";
const LOCAL_KIND: &str = "local";
const SSH_KIND: &str = "ssh";
/// The keys this version reads and writes: of the file, of an entry and of
/// a runtime object (those of its kind, and [`RUNTIME_ID`], [`RUNTIME_NAME`]
/// and [`RUNTIME_CONNECT`] of every kind). Any other is kept ([`Unknown`]).
const FILE_KEYS: [&str; 3] = ["version", "last_opened", "workspaces"];
const ENTRY_KEYS: [&str; 3] = ["id", "name", "runtime"];
/// An entry's runtimes after the first: this version's key when it is a
/// list of at least one item, else a key it does not know.
const MORE_RUNTIMES: &str = "more_runtimes";
const RUNTIME_KEYS: [&str; 1] = ["kind"];
const SSH_RUNTIME_KEYS: [&str; 8] = [
    "kind",
    "destination",
    "port",
    "home",
    "data_path",
    "https_port",
    "https_listen",
    "https_address",
];
const RUNTIME_ID: &str = "id";
const RUNTIME_NAME: &str = "name";
const RUNTIME_CONNECT: &str = "connect";
/// Why a runtime is kept, as the log says it: never a value of the file.
const ID_CANNOT_BE_USED: &str = "its id cannot be used";
const ID_TAKEN: &str = "its id is taken";
const NAME_OR_CONNECT: &str = "its name or connect cannot be read";
/// The folder, in the app home, that holds every Workspace's folder but `local`'s.
const WORKSPACES_FOLDER: &str = "app-workspaces";

/// `local`, or a UUID in canonical form (lower-case, hyphenated): always safe as a folder name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WorkspaceId(String);

impl WorkspaceId {
    pub fn local() -> Self {
        Self(LOCAL_ID.to_owned())
    }

    /// A new UUID v4.
    pub fn random() -> Self {
        Self(Uuid::new_v4().hyphenated().to_string())
    }

    /// `local`, or a UUID written exactly as [`WorkspaceId::random`] writes
    /// one; any other spelling (upper case, braces, no hyphens) is refused.
    pub fn parse(text: &str) -> Option<Self> {
        if text == LOCAL_ID {
            return Some(Self::local());
        }
        let uuid = Uuid::parse_str(text).ok()?;
        (uuid.hyphenated().to_string() == text).then(|| Self(text.to_owned()))
    }

    pub fn is_local(&self) -> bool {
        self.0 == LOCAL_ID
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Text that is not a [`WorkspaceId`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a Workspace id: `local`, or a UUID in lower case with hyphens")]
pub struct InvalidWorkspaceId(String);

impl TryFrom<String> for WorkspaceId {
    type Error = InvalidWorkspaceId;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).ok_or(InvalidWorkspaceId(text))
    }
}

impl From<WorkspaceId> for String {
    fn from(id: WorkspaceId) -> Self {
        id.0
    }
}

/// A runtime's id: a UUID in lower case with hyphens, or the id of the
/// Workspace whose first runtime carries none (`local` for the built-in
/// one). Unique across the list. It keys the app's own state for that
/// runtime; it is never a folder's name and never sent to a daemon.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RuntimeId(String);

impl RuntimeId {
    /// A new UUID v4.
    pub fn random() -> Self {
        Self(Uuid::new_v4().hyphenated().to_string())
    }

    /// The id of Workspace `id`'s first runtime when that carries none.
    pub fn of_workspace(id: &WorkspaceId) -> Self {
        Self(id.as_str().to_owned())
    }

    /// A UUID written exactly as [`RuntimeId::random`] writes one; anything
    /// else (`local`, upper case, braces, no hyphens) is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let uuid = Uuid::parse_str(text).ok()?;
        (uuid.hyphenated().to_string() == text).then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RuntimeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a runtime's daemon is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// This computer, with the Workspace's folder as the daemon's home.
    ThisComputer,
    /// Another machine, reached with `ssh`.
    Ssh(SshRuntime),
}

impl Place {
    /// Whether `other` is the same kind of place: a runtime never moves from
    /// one to the other.
    fn same_kind(&self, other: &Place) -> bool {
        matches!(
            (self, other),
            (Place::ThisComputer, Place::ThisComputer) | (Place::Ssh(_), Place::Ssh(_))
        )
    }
}

/// How the app reaches the daemon of a runtime on another machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataPathChoice {
    /// HTTPS to the daemon's own port, pinned to the certificate read over
    /// SSH, and an SSH port-forward when that port cannot be used
    /// (`"auto"`).
    Auto,
    /// Always an SSH port-forward: the daemon opens no network port
    /// (`"port_forward"`).
    PortForward,
}

impl DataPathChoice {
    fn as_str(self) -> &'static str {
        match self {
            DataPathChoice::Auto => "auto",
            DataPathChoice::PortForward => "port_forward",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(DataPathChoice::Auto),
            "port_forward" => Some(DataPathChoice::PortForward),
            _ => None,
        }
    }
}

/// A runtime on another machine: what the owner typed in the form, and
/// all that is kept of it. No token and no fingerprint: both are read over
/// SSH at each connect.
///
/// The destination and the home are checked when they are made
/// ([`Destination::parse`], [`RemoteHome::parse`]); the file and the form
/// keep the ports from 1 to 65535 and check the address
/// ([`parse_address`]).
#[derive(Clone, PartialEq, Eq)]
pub struct SshRuntime {
    /// What `ssh` is given: `user@host`, or a Host of the SSH configuration.
    pub destination: Destination,
    /// `ssh -p`; `None`: SSH decides.
    pub port: Option<u16>,
    /// The daemon's home on that machine.
    pub home: RemoteHome,
    pub data_path: DataPathChoice,
    /// The port of the daemon's HTTPS listener there (with [`DataPathChoice::Auto`]).
    pub https_port: u16,
    /// The address that listener binds there.
    pub https_listen: IpAddr,
    /// Where this computer connects for HTTPS; `None`: the host `ssh`
    /// reaches.
    pub https_address: Option<String>,
}

/// The destination and the SSH port, which are no secret: they are what
/// `ssh` is given, and the page and the card show the destination. Nothing
/// else, as the link's own `Debug` does: no log needs the home or the
/// addresses on that machine.
impl fmt::Debug for SshRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshRuntime")
            .field("destination", &self.destination.as_str())
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl SshRuntime {
    /// Defaults of the form: home ~/.smithagents, Auto, 7443, 0.0.0.0, no address.
    pub fn new(destination: Destination) -> Self {
        #[allow(clippy::expect_used)]
        let home = RemoteHome::parse(DEFAULT_REMOTE_HOME).expect("the default home is valid");
        Self {
            destination,
            port: None,
            home,
            data_path: DataPathChoice::Auto,
            https_port: DEFAULT_HTTPS_PORT,
            https_listen: DEFAULT_HTTPS_LISTEN,
            https_address: None,
        }
    }

    /// How the client reaches this machine with `ssh_program`: HTTPS on
    /// [`SshRuntime::https_listen`] and [`SshRuntime::https_port`] with
    /// [`DataPathChoice::Auto`], none with [`DataPathChoice::PortForward`].
    pub fn remote_config(&self, ssh_program: &Path) -> RemoteConfig {
        let https = match self.data_path {
            DataPathChoice::Auto => Some(HttpsListen {
                ip: self.https_listen,
                port: self.https_port,
            }),
            DataPathChoice::PortForward => None,
        };
        RemoteConfig {
            ssh_program: ssh_program.to_owned(),
            destination: self.destination.clone(),
            ssh_port: self.port,
            home: self.home.clone(),
            https,
            https_address: self.https_address.clone(),
        }
    }

    /// The same destination, SSH port and folder as typed: one daemon's
    /// place (D11 compares the same).
    pub fn same_place_and_folder(&self, other: &SshRuntime) -> bool {
        self.destination == other.destination && self.port == other.port && self.home == other.home
    }

    /// Whether `other` may reach the same daemon as this one: the same
    /// machine, SSH port and folder, compared loosely over what was typed,
    /// for what a run on one holds off of the other (S1). A match that is
    /// not one only holds a link back for one run; a miss would let a link
    /// start a daemon in the middle of an activation, so what cannot be
    /// told apart here matches:
    /// - the host (what follows the destination's last `@`, or all of it)
    ///   without regard to ASCII case and without one dot at its end;
    /// - the user before that `@` exactly, and a destination with none
    ///   matches any user: the user SSH takes by itself is not known here;
    /// - the SSH port, none being 22;
    /// - the folder without the `/` at its end (never down to nothing).
    ///
    /// Two limits, where one daemon's place does not match itself: it does
    /// not read the SSH configuration, so a Host named there and the
    /// machine it stands for do not match; and it does not know where `~`
    /// is on that machine, so `~/.smithagents` and the same folder written
    /// as an absolute path (`/home/<user>/.smithagents`) do not match.
    /// [`SshRuntime::same_place_and_folder`] stays the comparison of what
    /// was typed.
    pub fn may_be_the_same_daemon(&self, other: &SshRuntime) -> bool {
        fn user_and_host(destination: &str) -> (Option<&str>, &str) {
            let (user, host) = match destination.rsplit_once('@') {
                Some((user, host)) => (Some(user), host),
                None => (None, destination),
            };
            (user, host.strip_suffix('.').unwrap_or(host))
        }
        fn folder(home: &str) -> &str {
            let trimmed = home.trim_end_matches('/');
            if trimmed.is_empty() {
                "/"
            } else {
                trimmed
            }
        }
        let (user, host) = user_and_host(self.destination.as_str());
        let (other_user, other_host) = user_and_host(other.destination.as_str());
        let same_user = match (user, other_user) {
            (Some(user), Some(other_user)) => user == other_user,
            _ => true,
        };
        same_user
            && host.eq_ignore_ascii_case(other_host)
            && self.port.unwrap_or(22) == other.port.unwrap_or(22)
            && folder(self.home.as_str()) == folder(other.home.as_str())
    }
}

/// A runtime this version can use.
#[derive(Clone, PartialEq, Eq)]
pub struct Runtime {
    pub id: RuntimeId,
    /// The name its owner gave it; `None`: it has none.
    pub name: Option<String>,
    /// Whether the app connects to it; written only when false. It is read
    /// and written back, and nothing acts on it yet.
    pub connect: bool,
    pub place: Place,
}

/// Its id and its kind, never its name or a value of its place: a `Debug`
/// line may reach a log, and a name is what its owner typed.
impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.place {
            Place::ThisComputer => LOCAL_KIND,
            Place::Ssh(_) => SSH_KIND,
        };
        f.debug_struct("Runtime")
            .field("id", &self.id)
            .field("kind", &kind)
            .finish_non_exhaustive()
    }
}

impl Runtime {
    /// The first runtime of Workspace `workspace`: its id, no name,
    /// connected.
    pub fn first_of(workspace: &WorkspaceId, place: Place) -> Self {
        Self {
            id: RuntimeId::of_workspace(workspace),
            name: None,
            connect: true,
            place,
        }
    }
}

/// Which of the two lines a kept runtime shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// A kind this version does not know.
    NewerKind,
    /// A kind it knows with a value it refuses, or an id, a `name` or a
    /// `connect` it cannot use.
    Unreadable,
}

/// One runtime of a Workspace.
#[derive(Clone, PartialEq)]
pub enum RuntimeEntry {
    Known(Runtime),
    /// Kept exactly as read and written back so. Found by its place; `id` is
    /// the one it took (one whose id, `name` and `connect` can be used takes
    /// its id, also when its kind keeps it), if any; `name` is its `name`
    /// when that is a text.
    Kept {
        why: Kept,
        id: Option<RuntimeId>,
        name: Option<String>,
        raw: Value,
    },
}

/// A known runtime as its own `Debug` says it; a kept one by why it is kept
/// and the id it took, never its name or a value it holds, which may be
/// anything a newer SmithAgents or a hand wrote.
impl fmt::Debug for RuntimeEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuntimeEntry::Known(runtime) => f.debug_tuple("Known").field(runtime).finish(),
            RuntimeEntry::Kept { why, id, .. } => f
                .debug_struct("Kept")
                .field("why", why)
                .field("id", id)
                .finish_non_exhaustive(),
        }
    }
}

impl RuntimeEntry {
    pub fn id(&self) -> Option<&RuntimeId> {
        match self {
            RuntimeEntry::Known(runtime) => Some(&runtime.id),
            RuntimeEntry::Kept { id, .. } => id.as_ref(),
        }
    }

    /// The runtime, when this version can use it.
    pub fn known(&self) -> Option<&Runtime> {
        match self {
            RuntimeEntry::Known(runtime) => Some(runtime),
            RuntimeEntry::Kept { .. } => None,
        }
    }

    /// How this entry, at `index` of its Workspace, is found again.
    pub fn reference(&self, index: usize) -> RuntimeRef {
        match self {
            RuntimeEntry::Kept { id: None, raw, .. } => RuntimeRef::Place {
                index,
                raw: raw.to_string(),
            },
            RuntimeEntry::Kept { id: Some(id), .. } => RuntimeRef::Id(id.clone()),
            RuntimeEntry::Known(runtime) => RuntimeRef::Id(runtime.id.clone()),
        }
    }
}

/// How a runtime is found again in its Workspace, whatever was added or
/// removed meanwhile.
#[derive(Clone, PartialEq, Eq)]
pub enum RuntimeRef {
    /// By its id: every usable runtime, and a kept one that took an id.
    Id(RuntimeId),
    /// A kept runtime that took no id: its place among its Workspace's
    /// runtimes (from 0) and what it holds, written out
    /// (`serde_json::to_string` of its value). It is found only while the
    /// item at that place is still a kept one without an id that holds
    /// exactly that.
    Place { index: usize, raw: String },
}

/// `Id(<id>)`, or exactly `Place { index: <n> }`: never what the item holds.
impl fmt::Debug for RuntimeRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuntimeRef::Id(id) => f.debug_tuple("Id").field(id).finish(),
            RuntimeRef::Place { index, .. } => {
                f.debug_struct("Place").field("index", index).finish()
            }
        }
    }
}

/// A Workspace of the list: its name and its runtimes.
#[derive(Clone, PartialEq)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    /// Never empty, and in the file's order: `runtime`, then
    /// `more_runtimes`. Private, so that nothing can leave a Workspace with
    /// none.
    runtimes: Vec<RuntimeEntry>,
}

impl Workspace {
    /// Workspace `id`, named `name`, with `first` as its one runtime.
    pub fn new(id: WorkspaceId, name: String, first: Runtime) -> Self {
        Self {
            id,
            name,
            runtimes: vec![RuntimeEntry::Known(first)],
        }
    }

    /// The built-in Workspace as a list that starts over has it: `local`,
    /// named [`BUILT_IN_NAME`], its one runtime this computer of id `local`.
    pub fn local() -> Self {
        let id = WorkspaceId::local();
        let first = Runtime::first_of(&id, Place::ThisComputer);
        Self::new(id, BUILT_IN_NAME.to_owned(), first)
    }

    /// Its runtimes, the first first.
    pub fn runtimes(&self) -> &[RuntimeEntry] {
        &self.runtimes
    }

    /// [`WorkspaceList::undo_change`] for this Workspace: `was` is how the
    /// change found it, `left` how it left it. The name, and each runtime by
    /// its id, go back to `was` only where they are still as `left` has them.
    fn undo_change(&mut self, was: &Self, left: &Self) {
        if was.name != left.name && self.name == left.name {
            self.name.clone_from(&was.name);
        }
        let ids_of = |workspace: &Self| -> Vec<RuntimeId> {
            workspace
                .runtimes
                .iter()
                .filter_map(|entry| entry.id().cloned())
                .collect()
        };
        let (was_ids, left_ids) = (ids_of(was), ids_of(left));
        let entry_of = |workspace: &Self, id: &RuntimeId| -> Option<RuntimeEntry> {
            workspace
                .runtimes
                .iter()
                .find(|entry| entry.id() == Some(id))
                .cloned()
        };
        // Back first what the change changed or took out, then take out
        // what it added, so the Workspace is never left without a runtime.
        for id in &was_ids {
            let (was_entry, left_entry) = (entry_of(was, id), entry_of(left, id));
            if was_entry == left_entry || entry_of(self, id) != left_entry {
                continue;
            }
            let Some(was_entry) = was_entry else { continue };
            match self
                .runtimes
                .iter()
                .position(|entry| entry.id() == Some(id))
            {
                Some(at) => self.runtimes[at] = was_entry,
                None => {
                    let at = was.runtimes.iter().position(|entry| entry.id() == Some(id));
                    let at = at.map_or(self.runtimes.len(), |at| at.min(self.runtimes.len()));
                    self.runtimes.insert(at, was_entry);
                }
            }
        }
        for id in left_ids.iter().filter(|id| !was_ids.contains(id)) {
            if entry_of(self, id) == entry_of(left, id) {
                self.runtimes.retain(|entry| entry.id() != Some(id));
            }
        }
    }

    pub fn first(&self) -> &RuntimeEntry {
        &self.runtimes[0]
    }

    /// Its runtimes this version can use, in order.
    pub fn usable(&self) -> impl Iterator<Item = &Runtime> {
        self.runtimes.iter().filter_map(RuntimeEntry::known)
    }

    /// The first of them; `None`: the Workspace is listed and never opened.
    pub fn first_usable(&self) -> Option<&Runtime> {
        self.usable().next()
    }

    /// Its usable runtime of id `id`.
    pub fn find(&self, id: &RuntimeId) -> Option<&Runtime> {
        self.usable().find(|runtime| &runtime.id == id)
    }

    /// Where `runtime` stands now; `None` when it is no longer there (see
    /// [`RuntimeRef`]).
    pub fn position(&self, runtime: &RuntimeRef) -> Option<usize> {
        match runtime {
            RuntimeRef::Id(id) => self
                .runtimes
                .iter()
                .position(|entry| entry.id() == Some(id)),
            RuntimeRef::Place { index, .. } => match self.runtimes.get(*index) {
                Some(entry @ RuntimeEntry::Kept { id: None, .. })
                    if &entry.reference(*index) == runtime =>
                {
                    Some(*index)
                }
                _ => None,
            },
        }
    }

    /// Whether its first runtime, when this version can use it, runs over
    /// SSH on another host. The shell asks the runtime it shows instead
    /// (`WorkspaceMeta::set_workspace`).
    pub fn is_remote(&self) -> bool {
        self.first()
            .known()
            .is_some_and(|runtime| matches!(runtime.place, Place::Ssh(_)))
    }
}

/// Its id and its runtimes as their own `Debug` says them, never its name: a
/// name is what its owner typed.
impl fmt::Debug for Workspace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workspace")
            .field("id", &self.id)
            .field("runtimes", &self.runtimes)
            .finish()
    }
}

/// The Workspaces the app knows, in order. It always holds `local`, whose
/// first runtime is this computer; a Workspace's id is unique in the list,
/// and so is a runtime's; `last_opened` names a Workspace or is `None`.
#[derive(Clone, PartialEq)]
pub struct WorkspaceList {
    last_opened: Option<WorkspaceId>,
    workspaces: Vec<Workspace>,
    /// What the file held that this version does not know.
    unknown: Unknown,
}

/// The Workspaces as their own `Debug` says them, and what is kept of the
/// file by counts and ids: never a value the file held.
impl fmt::Debug for WorkspaceList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceList")
            .field("last_opened", &self.last_opened)
            .field("workspaces", &self.workspaces)
            .field("unknown", &self.unknown)
            .finish()
    }
}

/// The keys a file held that this version does not know, to be written back
/// in their places: the layout ([`Layout`]) of the file's object, that of
/// each entry by its Workspace's id, and that of each usable runtime's
/// object by the runtime's id. A layout is kept only when its object holds
/// such a key; an entry's also when its `runtime` holds one or is kept, so
/// that the entry keeps its keys' order. A runtime this version cannot use
/// is kept whole instead ([`RuntimeEntry::Kept`]).
#[derive(Clone, Default, PartialEq)]
struct Unknown {
    file: Option<Layout>,
    entries: HashMap<WorkspaceId, Layout>,
    runtimes: HashMap<RuntimeId, Layout>,
}

/// Which layouts are kept, by id, and each one's counts; never a value.
impl fmt::Debug for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut entries: Vec<_> = self.entries.iter().collect();
        entries.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let mut runtimes: Vec<_> = self.runtimes.iter().collect();
        runtimes.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        f.debug_struct("Unknown")
            .field("file", &self.file)
            .field("entries", &entries)
            .field("runtimes", &runtimes)
            .finish()
    }
}

/// An object as read: its keys in their order, those this version read as
/// its own (`own`) with `null` to mark their places, the others with their
/// values. A `null` alone does not say which: the built-in Workspace's
/// `"id": null` inside its `runtime` is a key this version does not know.
#[derive(Clone, Default, PartialEq)]
struct Layout {
    object: Map<String, Value>,
    own: Vec<&'static str>,
}

/// How many keys it holds and which are this version's own, never a key or
/// a value the file held.
impl fmt::Debug for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Layout")
            .field("keys", &self.object.len())
            .field("own", &self.own)
            .finish()
    }
}

impl WorkspaceList {
    /// `local` alone, opened at launch.
    pub fn local_only() -> Self {
        Self {
            last_opened: None,
            workspaces: vec![Workspace::local()],
            unknown: Unknown::default(),
        }
    }

    pub fn workspaces(&self) -> &[Workspace] {
        &self.workspaces
    }

    /// Any listed Workspace, also one this version does not open.
    pub fn get(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.workspaces.iter().find(|workspace| &workspace.id == id)
    }

    /// A Workspace this version opens: one with a runtime it can use
    /// ([`Workspace::first_usable`]).
    pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.get(id)
            .filter(|workspace| workspace.first_usable().is_some())
    }

    /// `last_opened` when it is a Workspace this version opens, else local.
    pub fn at_launch(&self) -> &Workspace {
        static FALLBACK_LOCAL: OnceLock<Workspace> = OnceLock::new();
        self.last_opened
            .as_ref()
            .and_then(|id| self.workspace(id))
            .or_else(|| self.workspace(&WorkspaceId::local()))
            .unwrap_or_else(|| FALLBACK_LOCAL.get_or_init(Workspace::local))
    }

    /// Makes `id` the Workspace opened at launch, when it is one this
    /// version opens; otherwise leaves the list as it is.
    pub fn set_last_opened(&mut self, id: &WorkspaceId) {
        if self.workspace(id).is_some() {
            self.last_opened = Some(id.clone());
        }
    }

    /// Appends a Workspace with a new id, `name` as given (the form trims
    /// it); its one runtime takes that id, and `runtime_name`.
    pub fn add(&mut self, name: String, runtime_name: Option<String>, place: Place) -> WorkspaceId {
        let id = WorkspaceId::random();
        let first = Runtime {
            name: runtime_name,
            ..Runtime::first_of(&id, place)
        };
        self.workspaces
            .push(Workspace::new(id.clone(), name, first));
        id
    }

    /// [`WorkspaceList::add`] of a Workspace whose one runtime is this
    /// computer, with no name.
    pub fn add_local(&mut self, name: String) -> WorkspaceId {
        self.add(name, None, Place::ThisComputer)
    }

    /// Any listed Workspace, also one whose first runtime this version
    /// cannot use, whose runtimes are written back as they were read; false
    /// when it is not listed.
    pub fn rename(&mut self, id: &WorkspaceId, name: String) -> bool {
        match self
            .workspaces
            .iter_mut()
            .find(|workspace| &workspace.id == id)
        {
            Some(workspace) => {
                workspace.name = name;
                true
            }
            None => false,
        }
    }

    /// A usable runtime `runtime` of Workspace `workspace` gets `name` and
    /// `place`, never from one kind of place to the other; false, and
    /// nothing changes, otherwise. It does not check the place rules
    /// (`place_refused`): its callers check them first.
    pub fn update_runtime(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeId,
        name: Option<String>,
        place: Place,
    ) -> bool {
        let found = self
            .workspaces
            .iter_mut()
            .find(|listed| &listed.id == workspace)
            .and_then(|listed| {
                listed.runtimes.iter_mut().find_map(|entry| match entry {
                    RuntimeEntry::Known(known) if &known.id == runtime => Some(known),
                    _ => None,
                })
            });
        match found {
            Some(known) if known.place.same_kind(&place) => {
                known.name = name;
                known.place = place;
                true
            }
            _ => false,
        }
    }

    /// Puts back what one change did, when it did not save: `before` is the
    /// list as the change found it, `after` as the change left it, and this
    /// list is as it is now, with other changes made since. Each Workspace
    /// the change touched (added, removed, or changed in its name or in one
    /// of its runtimes) goes back to what `before` had of it, piece by
    /// piece: a piece (a name, a runtime, `last_opened`) is put back only
    /// when it is still as the change left it, so a later change, also one
    /// to the same Workspace, is never undone with the one that failed.
    pub fn undo_change(&mut self, before: &Self, after: &Self) {
        let mut touched: Vec<&WorkspaceId> = Vec::new();
        for workspace in before.workspaces.iter().chain(&after.workspaces) {
            if !touched.contains(&&workspace.id) {
                touched.push(&workspace.id);
            }
        }
        for id in touched {
            let (was, left) = (before.get(id), after.get(id));
            if was == left {
                continue;
            }
            match (was, left) {
                (Some(was), Some(left)) => {
                    if let Some(now) = self.workspaces.iter_mut().find(|w| &w.id == id) {
                        now.undo_change(was, left);
                    }
                }
                (Some(was), None) if self.get(id).is_none() => {
                    let at = before.workspaces.iter().position(|w| &w.id == id);
                    let at = at.map_or(self.workspaces.len(), |at| at.min(self.workspaces.len()));
                    self.workspaces.insert(at, was.clone());
                }
                (None, Some(left)) if self.get(id) == Some(left) => {
                    self.workspaces.retain(|workspace| &workspace.id != id);
                }
                _ => {}
            }
        }
        if before.last_opened != after.last_opened && self.last_opened == after.last_opened {
            self.last_opened.clone_from(&before.last_opened);
        }
    }

    /// Never `local`; false when it was not removed. Removes the Workspace,
    /// with all its runtimes, from the list only (its folder is not
    /// touched); when it was `last_opened`, local is opened at launch again.
    pub fn remove(&mut self, id: &WorkspaceId) -> bool {
        if id.is_local() {
            return false;
        }
        let Some(index) = self
            .workspaces
            .iter()
            .position(|workspace| &workspace.id == id)
        else {
            return false;
        };
        let removed = self.workspaces.remove(index);
        self.unknown.entries.remove(id);
        for runtime in removed.runtimes.iter().filter_map(RuntimeEntry::id) {
            self.unknown.runtimes.remove(runtime);
        }
        if self.last_opened.as_ref() == Some(id) {
            self.last_opened = None;
        }
        true
    }

    /// Why a runtime at `place` cannot be put in Workspace `workspace`
    /// (`None`: in a new Workspace), or why the usable runtime `except` of
    /// it cannot be given `place` by an edit. Checked in this order:
    /// [`PlaceRefused::TooMany`] (only when adding to a listed Workspace),
    /// [`PlaceRefused::ThisComputerTaken`], [`PlaceRefused::MachineTaken`],
    /// [`PlaceRefused::DaemonTaken`]. `except` itself is never compared
    /// with, and an edit that leaves `except`'s destination and SSH port as
    /// they are is never `MachineTaken`, one that also leaves its folder
    /// never `DaemonTaken`: what the list already holds is not refused
    /// again. Kept runtimes are never compared with.
    pub fn place_refused(
        &self,
        workspace: Option<&WorkspaceId>,
        except: Option<&RuntimeId>,
        place: &Place,
    ) -> Option<PlaceRefused> {
        let listed = workspace.and_then(|id| self.get(id));
        if except.is_none() && listed.is_some_and(|listed| listed.runtimes.len() >= MAX_RUNTIMES) {
            return Some(PlaceRefused::TooMany);
        }
        // The places of the Workspace's other usable runtimes.
        let others: Vec<&Place> = listed
            .into_iter()
            .flat_map(Workspace::usable)
            .filter(|runtime| Some(&runtime.id) != except)
            .map(|runtime| &runtime.place)
            .collect();
        let ssh = match place {
            Place::ThisComputer => {
                let taken = others.contains(&&Place::ThisComputer);
                return taken.then_some(PlaceRefused::ThisComputerTaken);
            }
            Place::Ssh(ssh) => ssh,
        };
        let now = except
            .and_then(|id| listed.and_then(|listed| listed.find(id)))
            .and_then(|runtime| match &runtime.place {
                Place::Ssh(now) => Some(now),
                Place::ThisComputer => None,
            });
        let keeps_machine =
            now.is_some_and(|now| now.destination == ssh.destination && now.port == ssh.port);
        let keeps_folder = keeps_machine && now.is_some_and(|now| now.home == ssh.home);
        if !keeps_machine
            && others.iter().any(|other| {
                matches!(other, Place::Ssh(other) if other.destination == ssh.destination
                    && other.port == ssh.port)
            })
        {
            return Some(PlaceRefused::MachineTaken);
        }
        if keeps_folder {
            return None;
        }
        self.workspaces.iter().find_map(|listed| {
            listed.usable().find_map(|runtime| match &runtime.place {
                Place::Ssh(other)
                    if Some(&runtime.id) != except && other.same_place_and_folder(ssh) =>
                {
                    Some(PlaceRefused::DaemonTaken {
                        workspace: listed.id.clone(),
                        runtime: runtime.id.clone(),
                    })
                }
                _ => None,
            })
        })
    }

    /// Appends to Workspace `workspace` a runtime at `place` named `name`,
    /// connected, with a new id (a UUID that is no Workspace's id and no
    /// runtime's of the list), and answers that id. Refused, nothing
    /// changed: `place_refused(Some(workspace), None, &place)`.
    ///
    /// # Errors
    ///
    /// [`AddRefused::NotListed`] when the Workspace is not listed,
    /// [`AddRefused::Place`] when the place rules refuse `place`, and
    /// [`AddRefused::MoreRuntimesUnreadable`] when the Workspace's
    /// `more_runtimes` is a value this version cannot read.
    pub fn add_runtime(
        &mut self,
        workspace: &WorkspaceId,
        name: Option<String>,
        place: Place,
    ) -> Result<RuntimeId, AddRefused> {
        if self.get(workspace).is_none() {
            return Err(AddRefused::NotListed);
        }
        if let Some(refused) = self.place_refused(Some(workspace), None, &place) {
            return Err(AddRefused::Place(refused));
        }
        // A `more_runtimes` that is not a list is another version's value:
        // an Add would throw it away, so it is refused. A `null` or an
        // empty list holds nothing to lose.
        if let Some(layout) = self.unknown.entries.get(workspace) {
            let unreadable = layout.object.get(MORE_RUNTIMES).is_some_and(|value| {
                !is_own(&layout.own, MORE_RUNTIMES)
                    && !matches!(value, Value::Null)
                    && value.as_array().is_none_or(|items| !items.is_empty())
            });
            if unreadable {
                return Err(AddRefused::MoreRuntimesUnreadable);
            }
        }
        let id = loop {
            let candidate = RuntimeId::random();
            let taken = self.workspaces.iter().any(|listed| {
                listed.id.as_str() == candidate.as_str()
                    || listed
                        .runtimes
                        .iter()
                        .any(|entry| entry.id() == Some(&candidate))
            });
            if !taken {
                break candidate;
            }
        };
        let Some(listed) = self
            .workspaces
            .iter_mut()
            .find(|listed| &listed.id == workspace)
        else {
            return Err(AddRefused::NotListed);
        };
        // A `more_runtimes` that was `null` or an empty list is this
        // version's key from now on, at the place it had.
        if let Some(layout) = self.unknown.entries.get_mut(workspace) {
            if layout.object.contains_key(MORE_RUNTIMES) && !is_own(&layout.own, MORE_RUNTIMES) {
                layout.own.push(MORE_RUNTIMES);
                layout.object.insert(MORE_RUNTIMES.to_owned(), Value::Null);
            }
        }
        listed.runtimes.push(RuntimeEntry::Known(Runtime {
            id: id.clone(),
            name,
            connect: true,
            place,
        }));
        Ok(id)
    }

    /// Takes `runtime` out of Workspace `workspace`, from the list only.
    /// When it was the first, the next takes the first place. What the file
    /// held of it that this version does not know goes with it.
    ///
    /// # Errors
    ///
    /// What [`WorkspaceList::remove_refused`] answers, nothing changed.
    pub fn remove_runtime(
        &mut self,
        workspace: &WorkspaceId,
        runtime: &RuntimeRef,
    ) -> Result<(), RemoveRefused> {
        if let Some(refused) = self.remove_refused(workspace, runtime) {
            return Err(refused);
        }
        // Both were found by `remove_refused`: these answers are its own.
        let Some(listed) = self
            .workspaces
            .iter_mut()
            .find(|listed| &listed.id == workspace)
        else {
            return Err(RemoveRefused::NotListed);
        };
        let Some(index) = listed.position(runtime) else {
            return Err(RemoveRefused::NotListed);
        };
        let removed = listed.runtimes.remove(index);
        if let Some(id) = removed.id() {
            self.unknown.runtimes.remove(id);
        }
        Ok(())
    }

    /// Whether [`WorkspaceList::remove_runtime`] would refuse, without
    /// changing anything. A runtime that goes first must be read as it was
    /// when it stands in `runtime`: a usable one while the Workspace's name
    /// is not blank, or a kept one that took an id and whose value is an
    /// object with a `kind` in text. Anything else is read differently
    /// there, or makes an older app set the whole file aside.
    pub fn remove_refused(
        &self,
        workspace: &WorkspaceId,
        runtime: &RuntimeRef,
    ) -> Option<RemoveRefused> {
        let Some(listed) = self.get(workspace) else {
            return Some(RemoveRefused::NotListed);
        };
        let Some(index) = listed.position(runtime) else {
            return Some(RemoveRefused::NotListed);
        };
        if workspace.is_local() && index == 0 {
            return Some(RemoveRefused::BuiltInFirst);
        }
        let Some(next) = listed.runtimes.get(1) else {
            return Some(RemoveRefused::Last);
        };
        if index != 0 {
            return None;
        }
        let stands_first = match next {
            RuntimeEntry::Known(_) => !listed.name.trim().is_empty(),
            RuntimeEntry::Kept { id, raw, .. } => {
                id.is_some() && raw.get("kind").is_some_and(Value::is_string)
            }
        };
        (!stands_first).then_some(RemoveRefused::NextCannotStandFirst)
    }
}

/// Why a runtime's place is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceRefused {
    /// The Workspace has [`MAX_RUNTIMES`] runtimes or more (usable or kept).
    TooMany,
    /// The Workspace has a usable runtime on this computer.
    ThisComputerTaken,
    /// A usable runtime of the Workspace has the same destination and SSH
    /// port, as typed.
    MachineTaken,
    /// A usable runtime anywhere in the list has the same destination, SSH
    /// port and folder, as typed ([`SshRuntime::same_place_and_folder`]):
    /// that runtime and its Workspace.
    DaemonTaken {
        workspace: WorkspaceId,
        runtime: RuntimeId,
    },
}

/// Why [`WorkspaceList::add_runtime`] added nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddRefused {
    NotListed,
    Place(PlaceRefused),
    /// The Workspace's `more_runtimes` is a value this version cannot read
    /// ([`MORE_RUNTIMES_UNREADABLE_TEXT`]).
    MoreRuntimesUnreadable,
}

/// Why [`WorkspaceList::remove_runtime`] removed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveRefused {
    /// The Workspace, or the runtime in it, is no longer listed.
    NotListed,
    /// The built-in Workspace's first runtime.
    BuiltInFirst,
    /// The Workspace's only runtime.
    Last,
    /// It is the first, and the next one cannot take the first place.
    NextCannotStandFirst,
}

/// The app home for `local`; `<app home>/app-workspaces/<id>` for any other.
pub fn workspace_folder(app_home: &Path, id: &WorkspaceId) -> PathBuf {
    if id.is_local() {
        app_home.to_path_buf()
    } else {
        app_home.join(WORKSPACES_FOLDER).join(id.as_str())
    }
}

/// Makes Workspace `id`'s folder ([`workspace_folder`]) with mode 0700, and
/// `app-workspaces/` first when it is missing (0700 too), so a daemon's start
/// never makes them with the default mode. A folder already there is left
/// as it is; something else there fails. True when this call made the
/// Workspace's own folder. The error names the folder it is about.
///
/// # Errors
///
/// A folder cannot be made, or something that is not a folder is in its
/// place: with that folder's path.
pub fn make_workspace_folder(
    app_home: &Path,
    id: &WorkspaceId,
) -> Result<bool, (PathBuf, io::Error)> {
    if !id.is_local() {
        owner_only_folder(&app_home.join(WORKSPACES_FOLDER))?;
    }
    owner_only_folder(&workspace_folder(app_home, id))
}

/// Makes the folder `path` with mode 0700 on Unix; true when this call made it.
fn owner_only_folder(path: &Path) -> Result<bool, (PathBuf, io::Error)> {
    let failed = |e| Err((path.to_owned(), e));
    match crate::atomic_file::create_private_dir_single(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => Ok(false),
            Ok(_) => failed(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "something that is not a folder is there",
            )),
            Err(e) => failed(e),
        },
        Err(e) => failed(e),
    }
}

/// What [`WorkspacesStore::load`] found.
#[derive(Clone, PartialEq)]
pub struct LoadedList {
    pub list: WorkspaceList,
    /// For the status bar, when the file could not be read.
    pub notice: Option<String>,
}

/// The list as its own `Debug` says it, and whether there is a notice: the
/// notice can hold an error's text.
impl fmt::Debug for LoadedList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoadedList")
            .field("list", &self.list)
            .field("notice", &self.notice.is_some())
            .finish()
    }
}

/// Loads and saves the [`WorkspaceList`] in an app home.
#[derive(Debug)]
pub struct WorkspacesStore {
    app_home: PathBuf,
    /// The file could not be read or set aside, so it is never written over.
    held: bool,
    /// Another app process holds the app home's lock: it is the one that
    /// writes the file, never this store.
    read_only: bool,
}

impl WorkspacesStore {
    pub fn new(app_home: &Path) -> Self {
        Self {
            app_home: app_home.to_path_buf(),
            held: false,
            read_only: false,
        }
    }

    /// A store for an app process that does not hold the app home's lock
    /// ([`crate::app_lock`]): it reads the list as [`WorkspacesStore::new`]'s
    /// does, but never writes anything, not even to set an unreadable file
    /// aside, and every load says [`LIST_READ_ONLY_TEXT`].
    pub fn read_only(app_home: &Path) -> Self {
        Self {
            read_only: true,
            ..Self::new(app_home)
        }
    }

    pub fn path(&self) -> PathBuf {
        self.app_home.join(WORKSPACES_FILE)
    }

    pub fn home(&self) -> &Path {
        &self.app_home
    }

    /// The last [`WorkspacesStore::load`] could neither read the file nor
    /// set it aside, so [`WorkspacesStore::save`] refuses.
    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Another app process changes the list: [`WorkspacesStore::save`]
    /// always refuses. Not the same as held: the list is read as always.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Never fails. Missing file: local alone, no notice, nothing written. Read and not
    /// understood: renamed to SET_ASIDE_FILE, local alone, notice LIST_SET_ASIDE_TEXT; when
    /// the rename fails, the file stays, the notice is "The list of Workspaces could not be
    /// read or set aside (<error>). Changes to the list are not saved." and `save` refuses
    /// from then on.
    ///
    /// The move never replaces anything: something already at SET_ASIDE_FILE
    /// makes it fail (see `set_aside`). A file that cannot be read for any
    /// reason but its absence (its permissions, an I/O error, a folder at its
    /// name) may be a good list, so it is never moved: it is held as a failed
    /// set-aside is, with the same notice.
    pub fn load(&mut self) -> LoadedList {
        self.load_on(&RealDisk)
    }

    /// [`WorkspacesStore::load`], moving names on disk through `disk`.
    fn load_on(&mut self, disk: &impl Disk) -> LoadedList {
        self.held = false;
        if self.read_only {
            return self.load_read_only();
        }
        let path = self.path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return LoadedList {
                    list: WorkspaceList::local_only(),
                    notice: None,
                }
            }
            Err(e) => {
                tracing::warn!(
                    kind = ?e.kind(),
                    "cannot read the list of Workspaces; \
                     it is left where it is and not written over"
                );
                self.held = true;
                return LoadedList {
                    list: WorkspaceList::local_only(),
                    notice: Some(held_text(&e)),
                };
            }
        };
        let reason = match parse_list(&bytes) {
            Ok(list) => return LoadedList { list, notice: None },
            Err(reason) => reason,
        };
        tracing::warn!(reason = %reason, "the list of Workspaces is unreadable");
        let notice = match self.set_aside(disk) {
            Ok(()) => LIST_SET_ASIDE_TEXT.to_owned(),
            Err(e) => {
                tracing::warn!(kind = ?e.kind(), "cannot set the list of Workspaces aside");
                self.held = true;
                held_text(&e)
            }
        };
        LoadedList {
            list: WorkspaceList::local_only(),
            notice: Some(notice),
        }
    }

    /// A read-only store's load: the file as it is, set aside never, and
    /// always [`LIST_READ_ONLY_TEXT`].
    fn load_read_only(&self) -> LoadedList {
        let path = self.path();
        let list = match fs::read(&path) {
            Ok(bytes) => parse_list(&bytes).unwrap_or_else(|reason| {
                tracing::warn!(
                    reason = %reason,
                    "the list of Workspaces is unreadable; \
                     another app process holds it, so it is left where it is"
                );
                WorkspaceList::local_only()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => WorkspaceList::local_only(),
            Err(e) => {
                tracing::warn!(
                    kind = ?e.kind(),
                    "the list of Workspaces cannot be read; \
                     another app process holds it, so it is left where it is"
                );
                WorkspaceList::local_only()
            }
        };
        LoadedList {
            list,
            notice: Some(LIST_READ_ONLY_TEXT.to_owned()),
        }
    }

    /// Serializes `list` for saving after checking [`WorkspacesStore::writable`].
    ///
    /// # Errors
    ///
    /// What [`WorkspacesStore::writable`] answers, or a list that cannot be
    /// serialized.
    pub fn save_bytes(&self, list: &WorkspaceList) -> io::Result<Vec<u8>> {
        self.writable()?;
        serde_json::to_vec_pretty(&list_file(list)).map_err(io::Error::other)
    }

    pub fn app_home(&self) -> &Path {
        &self.app_home
    }

    /// Atomic, 0600, through `atomic_file::write_private`. Refused when the
    /// list is held or read-only ([`WorkspacesStore::writable`]).
    ///
    /// # Errors
    ///
    /// What [`WorkspacesStore::save_bytes`] answers, or a write that fails.
    pub fn save(&self, list: &WorkspaceList) -> io::Result<()> {
        let json = self.save_bytes(list)?;
        crate::atomic_file::write_private(&self.app_home, WORKSPACES_FILE, &json)
    }

    /// Whether [`WorkspacesStore::save`] would write: the error it answers
    /// when the list is read-only or held, so a change can be refused before
    /// anything is done.
    ///
    /// # Errors
    ///
    /// The list is read-only (another app process holds it) or held (it
    /// could neither be read nor set aside).
    pub fn writable(&self) -> io::Result<()> {
        if self.read_only {
            return Err(io::Error::other(
                "another SmithAgents process holds the list of Workspaces",
            ));
        }
        if self.held {
            return Err(io::Error::other(format!(
                "{WORKSPACES_FILE} could not be read or set aside, so it is not written over"
            )));
        }
        Ok(())
    }

    /// Moves the file to SET_ASIDE_FILE beside it, never replacing anything:
    ///
    /// - A hard link, then the old name removed, rather than `fs::rename`,
    ///   which would replace a file set aside earlier: the link fails when
    ///   anything is at that name.
    /// - Before the old name is removed, both names must still be one file.
    ///   When they are not, another app process saved a list in between; it
    ///   is left in place and the set-aside counts as failed.
    /// - When the old name cannot be removed, the file is under both names and
    ///   the set-aside counts as failed, so it is still never written over.
    /// - Where links are not supported (exFAT, some network shares) and the
    ///   name is free, a rename, which then has nothing to replace. Every
    ///   other failure of the link is a failed set-aside.
    ///
    /// The checks between two calls narrow the window in which another
    /// writer could change a name; they do not close it. Since the app
    /// home's lock ([`crate::app_lock`]), only the process that holds it sets
    /// the list aside or saves it, so a second writer exists only when the
    /// lock could not be taken at all
    /// ([`AppLock::Unavailable`](crate::app_lock::AppLock::Unavailable)).
    fn set_aside(&self, disk: &impl Disk) -> io::Result<()> {
        let path = self.path();
        let aside = self.app_home.join(SET_ASIDE_FILE);
        let already_there = || {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{SET_ASIDE_FILE} is already there"),
            )
        };
        match disk.hard_link(&path, &aside) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(already_there()),
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                return match fs::symlink_metadata(&aside) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => disk.rename(&path, &aside),
                    Ok(_) => Err(already_there()),
                    Err(e) => Err(e),
                };
            }
            Err(e) => return Err(e),
        }
        if !same_file(&path, &aside)? {
            return Err(io::Error::other(format!(
                "{WORKSPACES_FILE} was replaced while it was being set aside"
            )));
        }
        disk.remove_file(&path)
    }
}

/// The notice of a list held because the file could not be read, or could
/// not be set aside, for `error`.
fn held_text(error: &io::Error) -> String {
    format!(
        "The list of Workspaces could not be read or set aside ({error}). \
         Changes to the list are not saved."
    )
}

/// Saves `list` through `store`, the store that loaded it, as another
/// Workspace opens; what the new shell says, if anything. `held` is the
/// notice of a list the store refuses to save, one that could not be read
/// or set aside or one another app process holds: such a list is never
/// saved and the notice is said again. A save that fails says
/// "Could not save the list of Workspaces: <error>".
pub fn save_for_switch(
    store: &WorkspacesStore,
    list: &WorkspaceList,
    held: Option<&str>,
) -> Option<String> {
    if let Some(notice) = held {
        return Some(notice.to_owned());
    }
    let e = store.save(list).err()?;
    tracing::warn!(kind = ?e.kind(), "cannot save the list of Workspaces");
    Some(format!("Could not save the list of Workspaces: {e}"))
}

/// Whether two names are one file: the same device and inode on Unix, or
/// `same_file::is_same_file` on other platforms.
fn same_file(a: &Path, b: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let (a, b) = (fs::symlink_metadata(a)?, fs::symlink_metadata(b)?);
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(not(unix))]
    {
        same_file::is_same_file(a, b)
    }
}

/// The calls that change names on disk while a file is set aside, so a test
/// can make one fail or replace the file between two of them.
trait Disk {
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
}

struct RealDisk;

impl Disk for RealDisk {
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::hard_link(from, to)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }
}

/// Reads the file's bytes; the error says why they are not a list.
///
/// The file's own rules come first, for every entry ([`parse_entry`]): only
/// they set the file aside. Then the runtimes of each entry are read, in the
/// file's order ([`RuntimeReader`]): a runtime this version cannot use is
/// kept as read, and said in the log once the list is known to be kept.
///
/// The error is logged, so it names an entry by its place and its id text,
/// never by what else it holds: an entry may say how to reach another machine.
fn parse_list(bytes: &[u8]) -> Result<WorkspaceList, String> {
    // The parser's own text can quote what the file holds, so it is dropped.
    let value: Value = serde_json::from_slice(bytes).map_err(|_| "not JSON".to_owned())?;
    let Value::Object(file) = value else {
        return Err("not a JSON object".to_owned());
    };
    if file.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err(format!("its version is not {VERSION}"));
    }
    let last_opened = match file.get("last_opened") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.as_str()),
        Some(_) => return Err("last_opened is neither an id nor null".to_owned()),
    };
    let Some(Value::Array(items)) = file.get("workspaces") else {
        return Err("it has no list of workspaces".to_owned());
    };
    let mut entries: Vec<ReadEntry> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let entry = parse_entry(format!("workspaces[{index}]"), item)?;
        if entries.iter().any(|seen| seen.id == entry.id) {
            return Err(format!(
                "{} has the id {} of an earlier entry",
                entry.place, entry.id
            ));
        }
        entries.push(entry);
    }
    let mut reader = RuntimeReader {
        reserved: entries.iter().map(|entry| entry.id.as_str()).collect(),
        taken: HashSet::new(),
        kept: Vec::new(),
        layouts: HashMap::new(),
    };
    let mut unknown = Unknown {
        file: kept_layout(&file, FILE_KEYS.to_vec()),
        ..Unknown::default()
    };
    let mut workspaces = Vec::with_capacity(entries.len() + 1);
    for entry in &entries {
        let (workspace, layout) = reader.workspace(entry);
        if let Some(layout) = layout {
            unknown.entries.insert(workspace.id.clone(), layout);
        }
        workspaces.push(workspace);
    }
    unknown.runtimes = reader.layouts;
    if !workspaces.iter().any(|workspace| workspace.id.is_local()) {
        workspaces.insert(0, Workspace::local());
    }
    // One that names no Workspace is dropped.
    let last_opened = last_opened.and_then(|text| {
        workspaces
            .iter()
            .map(|workspace| &workspace.id)
            .find(|id| id.as_str() == text)
            .cloned()
    });
    for why in reader.kept {
        tracing::warn!("{why}; it is kept as it is in the list of Workspaces and not used");
    }
    Ok(WorkspaceList {
        last_opened,
        workspaces,
        unknown,
    })
}

/// An entry that passed the file's own rules ([`parse_entry`]).
struct ReadEntry<'a> {
    /// Where it is in the file: `workspaces[<n>]`.
    place: String,
    id: WorkspaceId,
    name: String,
    fields: &'a Map<String, Value>,
}

/// One entry, at `place` in the file, by the file's own rules: an object
/// with a Workspace id and a `runtime` whose `kind` is a text; of kind
/// `local` with a non-blank name, and of any other kind with any name in
/// text; `local` itself of kind `local`. What its runtimes hold is read
/// afterwards ([`RuntimeReader`]) and never sets the file aside. Like
/// [`parse_list`]'s, the error holds only `place` and the id.
fn parse_entry(place: String, item: &Value) -> Result<ReadEntry<'_>, String> {
    let Value::Object(fields) = item else {
        return Err(format!("{place} is not a JSON object"));
    };
    let id = match fields.get("id") {
        Some(Value::String(text)) => WorkspaceId::parse(text)
            .ok_or_else(|| format!("{place} has an id that is not a Workspace id"))?,
        _ => return Err(format!("{place} has no id")),
    };
    let kind = fields
        .get("runtime")
        .and_then(|runtime| runtime.get("kind"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{place} ({id}) has no runtime kind"))?;
    let name = fields.get("name").and_then(Value::as_str);
    let name = if kind == LOCAL_KIND {
        name.filter(|name| !name.trim().is_empty())
    } else if id.is_local() {
        return Err(format!(
            "{place} ({id}) has a runtime that is not this computer"
        ));
    } else {
        name
    };
    let name = name
        .ok_or_else(|| format!("{place} ({id}) has no name"))?
        .to_owned();
    Ok(ReadEntry {
        place,
        id,
        name,
        fields,
    })
}

/// Where a runtime object stands in its entry: how its id is read, and how
/// the log names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// The `runtime` of the entry `local`.
    BuiltIn,
    /// The `runtime` of any other entry.
    First,
    /// `more_runtimes[<n>]`.
    Item(usize),
}

impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Slot::BuiltIn | Slot::First => f.write_str("runtime"),
            Slot::Item(n) => write!(f, "more_runtimes[{n}]"),
        }
    }
}

/// Reads the runtimes of the file's entries, entry after entry in the
/// file's order, each entry's `runtime` first and then the items of its
/// `more_runtimes`. Nothing it reads sets the file aside: a runtime this
/// version cannot use is kept as read ([`RuntimeEntry::Kept`]).
///
/// A runtime id is unique across the file: every Workspace's id is kept for
/// its own first runtime (`reserved`), wherever its entry stands, and a
/// runtime takes an id no runtime before it took (`taken`), so of two that
/// say one id the first in the file's order keeps it.
struct RuntimeReader<'a> {
    /// The id of every entry of the file.
    reserved: HashSet<&'a str>,
    /// The ids the runtimes read so far took.
    taken: HashSet<RuntimeId>,
    /// Why each runtime is kept: the entry's place, the Workspace's id, the
    /// runtime's place and a reason, never a value of the file.
    kept: Vec<String>,
    /// The layout of each usable runtime whose object holds a key this
    /// version does not know, by its id.
    layouts: HashMap<RuntimeId, Layout>,
}

impl RuntimeReader<'_> {
    /// The Workspace of `entry`, with its runtimes: its `runtime`, and the
    /// items of its `more_runtimes` when that is a list of at least one item
    /// (anything else there is a key this version does not know). Its layout
    /// when the entry holds a key this version does not know, and, so that
    /// the entry keeps its keys' order as it was read, when its `runtime`
    /// holds one or is kept.
    fn workspace(&mut self, entry: &ReadEntry<'_>) -> (Workspace, Option<Layout>) {
        let slot = if entry.id.is_local() {
            Slot::BuiltIn
        } else {
            Slot::First
        };
        // The file's rules found a `kind` in it, so it is there.
        let first = self.read(entry, slot, &entry.fields["runtime"]);
        let first_holds_unknown = first.id().is_some_and(|id| self.layouts.contains_key(id));
        let first_kept = first.known().is_none();
        let more = match entry.fields.get(MORE_RUNTIMES) {
            Some(Value::Array(items)) if !items.is_empty() => items.as_slice(),
            _ => &[],
        };
        let mut runtimes = Vec::with_capacity(1 + more.len());
        runtimes.push(first);
        for (n, item) in more.iter().enumerate() {
            runtimes.push(self.read(entry, Slot::Item(n), item));
        }
        let mut own = ENTRY_KEYS.to_vec();
        if !more.is_empty() {
            own.push(MORE_RUNTIMES);
        }
        let layout = match kept_layout(entry.fields, own.clone()) {
            None if first_holds_unknown || first_kept => Some(layout(entry.fields, own)),
            kept => kept,
        };
        let workspace = Workspace {
            id: entry.id.clone(),
            name: entry.name.clone(),
            runtimes,
        };
        (workspace, layout)
    }

    /// The runtime object `value`, at `slot` of `entry`.
    ///
    /// Its id: for the built-in Workspace's first runtime `local`, whatever
    /// its `id` says; for another first runtime its Workspace's id when `id`
    /// is absent, `null` or that id. Else, and always for an item of
    /// `more_runtimes`, `id` is a UUID in lower case with hyphens that is no
    /// Workspace's id and that no runtime before it took. Its `name` is
    /// absent, `null` or a text, and its `connect` absent, true or false;
    /// the built-in Workspace's first runtime reads another value as absent
    /// and keeps it as a key this version does not know. A runtime that
    /// passes these takes its id; one that does not is kept and takes none.
    /// Then its kind: `local` is this computer; `ssh` needs every value valid
    /// ([`parse_ssh`]) and, for a first runtime, a Workspace whose name is
    /// not blank; any other kind, and no kind in text, is kept.
    fn read(&mut self, entry: &ReadEntry<'_>, slot: Slot, value: &Value) -> RuntimeEntry {
        let Value::Object(object) = value else {
            let reason = "it is not a JSON object";
            return self.keep(entry, slot, (Kept::Unreadable, None), value, reason);
        };
        let id = match self.id(&entry.id, slot, object) {
            Ok(id) => id,
            Err(reason) => return self.keep(entry, slot, (Kept::Unreadable, None), value, reason),
        };
        let name = match object.get(RUNTIME_NAME) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(name)) => Some(Some(name.clone())),
            Some(_) => None,
        };
        let connect = match object.get(RUNTIME_CONNECT) {
            None => Some(true),
            Some(Value::Bool(connect)) => Some(*connect),
            Some(_) => None,
        };
        let (name, connect) = match (name, connect) {
            (Some(name), Some(connect)) => (name, connect),
            (name, connect) if slot == Slot::BuiltIn => (name.flatten(), connect.unwrap_or(true)),
            _ => {
                let reason = NAME_OR_CONNECT;
                return self.keep(entry, slot, (Kept::Unreadable, None), value, reason);
            }
        };
        self.taken.insert(id.clone());
        let place = match object.get("kind").and_then(Value::as_str) {
            Some(LOCAL_KIND) => Place::ThisComputer,
            Some(SSH_KIND) => match parse_ssh(object) {
                Ok(_) if slot == Slot::First && entry.name.trim().is_empty() => {
                    let reason = "a blank name";
                    return self.keep(entry, slot, (Kept::Unreadable, Some(id)), value, reason);
                }
                Ok(ssh) => Place::Ssh(ssh),
                Err(key) => {
                    let reason = format!("no valid {slot}.{key}");
                    return self.keep(entry, slot, (Kept::Unreadable, Some(id)), value, &reason);
                }
            },
            Some(_) => {
                let reason = "a kind this version does not know";
                return self.keep(entry, slot, (Kept::NewerKind, Some(id)), value, reason);
            }
            None => {
                let reason = format!("no valid {slot}.kind");
                return self.keep(entry, slot, (Kept::Unreadable, Some(id)), value, &reason);
            }
        };
        // Its keys that this version read as its own.
        let mut own = place_keys(&place).to_vec();
        if slot != Slot::BuiltIn && object.contains_key(RUNTIME_ID) {
            own.push(RUNTIME_ID);
        }
        if matches!(
            object.get(RUNTIME_NAME),
            Some(Value::Null | Value::String(_))
        ) {
            own.push(RUNTIME_NAME);
        }
        if matches!(object.get(RUNTIME_CONNECT), Some(Value::Bool(_))) {
            own.push(RUNTIME_CONNECT);
        }
        if let Some(layout) = kept_layout(object, own) {
            self.layouts.insert(id.clone(), layout);
        }
        RuntimeEntry::Known(Runtime {
            id,
            name,
            connect,
            place,
        })
    }

    /// The id the runtime object `object`, at `slot` of Workspace
    /// `workspace`, takes ([`RuntimeReader::read`]), or why it takes none.
    fn id(
        &self,
        workspace: &WorkspaceId,
        slot: Slot,
        object: &Map<String, Value>,
    ) -> Result<RuntimeId, &'static str> {
        let its_own = || RuntimeId::of_workspace(workspace);
        match (slot, object.get(RUNTIME_ID)) {
            (Slot::BuiltIn, _) | (Slot::First, None | Some(Value::Null)) => Ok(its_own()),
            (Slot::First, Some(Value::String(text))) if text == workspace.as_str() => Ok(its_own()),
            (_, Some(Value::String(text))) => {
                let id = RuntimeId::parse(text).ok_or(ID_CANNOT_BE_USED)?;
                if self.reserved.contains(text.as_str()) || self.taken.contains(&id) {
                    Err(ID_TAKEN)
                } else {
                    Ok(id)
                }
            }
            _ => Err(ID_CANNOT_BE_USED),
        }
    }

    /// `raw`, at `slot` of `entry`, kept exactly as read: `why` it is kept
    /// and the id it took, if any. `reason` is said once the list is kept.
    fn keep(
        &mut self,
        entry: &ReadEntry<'_>,
        slot: Slot,
        (why, id): (Kept, Option<RuntimeId>),
        raw: &Value,
        reason: &str,
    ) -> RuntimeEntry {
        self.kept
            .push(format!("{} ({}), {slot}: {reason}", entry.place, entry.id));
        RuntimeEntry::Kept {
            why,
            id,
            name: raw
                .get(RUNTIME_NAME)
                .and_then(Value::as_str)
                .map(str::to_owned),
            raw: raw.clone(),
        }
    }
}

/// An `ssh` runtime, each value checked as the form checks it: the
/// destination and the home by the client's own parsers, the ports 1 to
/// 65535, the listen address an IP address, the address a host name or an
/// IP address ([`parse_address`]). `port` and `https_address` may be `null`
/// or left out. The error is the key of the first value that is missing or
/// not valid, never the value: it is logged, and an entry says how to reach
/// another machine.
fn parse_ssh(runtime: &Map<String, Value>) -> Result<SshRuntime, &'static str> {
    let text = |key: &'static str| runtime.get(key).and_then(Value::as_str).ok_or(key);
    let port = |key: &'static str| {
        runtime
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port != 0)
            .ok_or(key)
    };
    let given = |key: &str| !matches!(runtime.get(key), None | Some(Value::Null));
    let destination = Destination::parse(text("destination")?).map_err(|_| "destination")?;
    let ssh_port = if given("port") {
        Some(port("port")?)
    } else {
        None
    };
    let home = RemoteHome::parse(text("home")?).map_err(|_| "home")?;
    let data_path = DataPathChoice::parse(text("data_path")?).ok_or("data_path")?;
    let https_port = port("https_port")?;
    let https_listen = text("https_listen")?
        .parse::<IpAddr>()
        .map_err(|_| "https_listen")?;
    let https_address = if given("https_address") {
        let address = text("https_address")?;
        Some(parse_address(address).map_err(|_| "https_address")?)
    } else {
        None
    };
    Ok(SshRuntime {
        destination,
        port: ssh_port,
        home,
        data_path,
        https_port,
        https_listen,
        https_address,
    })
}

/// The keys of a runtime object of `place`'s kind that this version reads
/// and writes.
fn place_keys(place: &Place) -> &'static [&'static str] {
    match place {
        Place::ThisComputer => &RUNTIME_KEYS,
        Place::Ssh(_) => &SSH_RUNTIME_KEYS,
    }
}

/// `place` as a runtime object has it, in the order of the module's example.
fn place_values(place: &Place) -> Vec<(&'static str, Value)> {
    match place {
        Place::ThisComputer => vec![("kind", LOCAL_KIND.into())],
        Place::Ssh(ssh) => vec![
            ("kind", SSH_KIND.into()),
            ("destination", ssh.destination.as_str().into()),
            ("port", ssh.port.map_or(Value::Null, Value::from)),
            ("home", ssh.home.as_str().into()),
            ("data_path", ssh.data_path.as_str().into()),
            ("https_port", ssh.https_port.into()),
            ("https_listen", ssh.https_listen.to_string().into()),
            (
                "https_address",
                ssh.https_address
                    .as_deref()
                    .map_or(Value::Null, Value::from),
            ),
        ],
    }
}

/// `object`'s layout when it holds a key that is not in `own`; else `None`,
/// as nothing of it need be kept.
fn kept_layout(object: &Map<String, Value>, own: Vec<&'static str>) -> Option<Layout> {
    let holds_unknown = object.keys().any(|key| !is_own(&own, key));
    holds_unknown.then(|| layout(object, own))
}

/// `object`'s layout: the values of its keys in `own` set to `null`, which
/// marks where they go when it is written back.
fn layout(object: &Map<String, Value>, own: Vec<&'static str>) -> Layout {
    let object = object
        .iter()
        .map(|(key, value)| {
            let value = if is_own(&own, key) {
                Value::Null
            } else {
                value.clone()
            };
            (key.clone(), value)
        })
        .collect();
    Layout { object, own }
}

/// Whether `key` is one of `own`.
fn is_own(own: &[&str], key: &str) -> bool {
    own.contains(&key)
}

/// The object `kept` (a layout, or a new object when nothing was kept) with
/// `values` set: each in its place when `kept` has its key, else at the
/// end, in the order given. A key without a value is not written: taken
/// out of `kept` when it read it as this version's own (never left as
/// `null`, and the other keys keep their order), and left with its value
/// when it is a key this version does not know.
fn filled(kept: Option<&Layout>, values: Vec<(&str, Option<Value>)>) -> Value {
    let mut object = kept.map(|kept| kept.object.clone()).unwrap_or_default();
    for (key, value) in values {
        match value {
            Some(value) => {
                object.insert(key.to_owned(), value);
            }
            None if kept.is_some_and(|kept| is_own(&kept.own, key)) => {
                object.shift_remove(key);
            }
            None => {}
        }
    }
    Value::Object(object)
}

/// The file as written: the keys this version knows in the order of the
/// module's example, and those it does not know in their places as read.
/// Each entry has `id`, `name` and `runtime`, then `more_runtimes` only when
/// its Workspace has more than one runtime.
fn list_file(list: &WorkspaceList) -> Value {
    let workspaces = list
        .workspaces
        .iter()
        .map(|workspace| {
            let first = workspace.first();
            let more = &workspace.runtimes()[1..];
            let runtime = runtime_value(&list.unknown, &workspace.id, first, true);
            let more = (!more.is_empty()).then(|| {
                more.iter()
                    .map(|entry| runtime_value(&list.unknown, &workspace.id, entry, false))
                    .collect::<Vec<_>>()
                    .into()
            });
            filled(
                list.unknown.entries.get(&workspace.id),
                vec![
                    ("id", Some(workspace.id.as_str().into())),
                    ("name", Some(workspace.name.as_str().into())),
                    ("runtime", Some(runtime)),
                    (MORE_RUNTIMES, more),
                ],
            )
        })
        .collect();
    let last_opened = list
        .last_opened
        .as_ref()
        .map_or(Value::Null, |id| Value::from(id.as_str()));
    filled(
        list.unknown.file.as_ref(),
        vec![
            ("version", Some(Value::from(VERSION))),
            ("last_opened", Some(last_opened)),
            ("workspaces", Some(Value::Array(workspaces))),
        ],
    )
}

/// A runtime of Workspace `workspace` as the file has it: one this version
/// cannot use exactly as read; a usable one in its layout, when one was
/// kept, with its kind's keys, then `id`, `name` when it has one and
/// `connect` when it is false. As `runtime` (`first`) its `id` is written
/// only when it is not the Workspace's, so never for `local`'s; an item of
/// `more_runtimes` always has one and begins with `id` and `name`, as the
/// module's example does.
fn runtime_value(
    unknown: &Unknown,
    workspace: &WorkspaceId,
    entry: &RuntimeEntry,
    first: bool,
) -> Value {
    let runtime = match entry {
        RuntimeEntry::Known(runtime) => runtime,
        RuntimeEntry::Kept { raw, .. } => return raw.clone(),
    };
    let id = (!first || runtime.id.as_str() != workspace.as_str())
        .then(|| Value::from(runtime.id.as_str()));
    let name = runtime.name.as_deref().map(Value::from);
    let connect = (!runtime.connect).then_some(Value::Bool(false));
    let place = place_values(&runtime.place)
        .into_iter()
        .map(|(key, value)| (key, Some(value)));
    let values = if first {
        place
            .chain([
                (RUNTIME_ID, id),
                (RUNTIME_NAME, name),
                (RUNTIME_CONNECT, connect),
            ])
            .collect()
    } else {
        [(RUNTIME_ID, id), (RUNTIME_NAME, name)]
            .into_iter()
            .chain(place)
            .chain([(RUNTIME_CONNECT, connect)])
            .collect()
    };
    filled(unknown.runtimes.get(&runtime.id), values)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const UNREADABLE: &str = "{not json";
    const FRESH: &str = r#"{"version": 1, "workspaces": []}"#;
    const HELD: &str = "The list of Workspaces could not be read or set aside (";

    /// The real calls, with a failure or a race put in, and a record of
    /// every call in order.
    #[derive(Default)]
    struct Faulty {
        /// `hard_link` does nothing and fails with this kind.
        link_fails: Option<io::ErrorKind>,
        /// Once the link is made, another app process saves FRESH, as a save
        /// does: a new file renamed over the old name.
        saved_after_link: bool,
        /// `remove_file` does nothing and fails with this kind.
        unlink_fails: Option<io::ErrorKind>,
        calls: RefCell<Vec<&'static str>>,
    }

    impl Disk for Faulty {
        fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.calls.borrow_mut().push("hard_link");
            if let Some(kind) = self.link_fails {
                return Err(kind.into());
            }
            fs::hard_link(from, to)?;
            if self.saved_after_link {
                let fresh = from.with_extension("fresh");
                fs::write(&fresh, FRESH)?;
                fs::rename(&fresh, from)?;
            }
            Ok(())
        }

        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.calls.borrow_mut().push("rename");
            fs::rename(from, to)
        }

        fn remove_file(&self, path: &Path) -> io::Result<()> {
            self.calls.borrow_mut().push("remove_file");
            match self.unlink_fails {
                Some(kind) => Err(kind.into()),
                None => fs::remove_file(path),
            }
        }
    }

    /// An app home holding an unreadable `app-workspaces.json`.
    fn unreadable_home() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join(WORKSPACES_FILE), UNREADABLE).unwrap();
        home
    }

    fn read(home: &Path, name: &str) -> String {
        fs::read_to_string(home.join(name)).unwrap()
    }

    #[test]
    fn a_file_replaced_between_the_link_and_the_unlink_is_left_in_place() {
        let home = unreadable_home();
        let disk = Faulty {
            saved_after_link: true,
            ..Faulty::default()
        };
        let mut store = WorkspacesStore::new(home.path());
        let loaded = store.load_on(&disk);
        let notice = loaded.notice.unwrap();
        assert!(notice.starts_with(HELD), "{notice}");
        assert_eq!(*disk.calls.borrow(), ["hard_link"], "never unlinked");
        assert_eq!(read(home.path(), WORKSPACES_FILE), FRESH);
        assert_eq!(read(home.path(), SET_ASIDE_FILE), UNREADABLE);
        assert!(store.save(&loaded.list).is_err());
        assert_eq!(read(home.path(), WORKSPACES_FILE), FRESH);
    }

    #[test]
    fn where_links_are_not_supported_a_free_name_is_taken_by_a_rename() {
        let home = unreadable_home();
        let disk = Faulty {
            link_fails: Some(io::ErrorKind::Unsupported),
            ..Faulty::default()
        };
        let mut store = WorkspacesStore::new(home.path());
        let loaded = store.load_on(&disk);
        assert_eq!(loaded.notice.as_deref(), Some(LIST_SET_ASIDE_TEXT));
        assert_eq!(*disk.calls.borrow(), ["hard_link", "rename"]);
        assert_eq!(read(home.path(), SET_ASIDE_FILE), UNREADABLE);
        assert!(!home.path().join(WORKSPACES_FILE).exists());
        store.save(&loaded.list).unwrap();
        assert_eq!(read(home.path(), SET_ASIDE_FILE), UNREADABLE);
    }

    #[test]
    fn where_links_are_not_supported_a_taken_name_is_never_replaced() {
        let home = unreadable_home();
        fs::write(home.path().join(SET_ASIDE_FILE), "the older list").unwrap();
        let disk = Faulty {
            link_fails: Some(io::ErrorKind::Unsupported),
            ..Faulty::default()
        };
        let mut store = WorkspacesStore::new(home.path());
        let loaded = store.load_on(&disk);
        let notice = loaded.notice.unwrap();
        assert!(notice.starts_with(HELD), "{notice}");
        assert_eq!(*disk.calls.borrow(), ["hard_link"]);
        assert_eq!(read(home.path(), SET_ASIDE_FILE), "the older list");
        assert_eq!(read(home.path(), WORKSPACES_FILE), UNREADABLE);
        assert!(store.save(&loaded.list).is_err());
    }

    #[test]
    fn any_other_link_failure_leaves_the_file_where_it_is() {
        let home = unreadable_home();
        let disk = Faulty {
            link_fails: Some(io::ErrorKind::PermissionDenied),
            ..Faulty::default()
        };
        let mut store = WorkspacesStore::new(home.path());
        let loaded = store.load_on(&disk);
        let notice = loaded.notice.unwrap();
        assert!(notice.starts_with(HELD), "{notice}");
        assert_eq!(*disk.calls.borrow(), ["hard_link"], "no rename");
        assert!(!home.path().join(SET_ASIDE_FILE).exists());
        assert!(store.save(&loaded.list).is_err());
        assert_eq!(read(home.path(), WORKSPACES_FILE), UNREADABLE);
    }

    #[test]
    fn an_unlink_that_fails_after_the_link_holds_the_list() {
        let home = unreadable_home();
        let disk = Faulty {
            unlink_fails: Some(io::ErrorKind::PermissionDenied),
            ..Faulty::default()
        };
        let mut store = WorkspacesStore::new(home.path());
        let loaded = store.load_on(&disk);
        let notice = loaded.notice.unwrap();
        assert!(notice.starts_with(HELD), "{notice}");
        assert_eq!(*disk.calls.borrow(), ["hard_link", "remove_file"]);
        assert_eq!(read(home.path(), SET_ASIDE_FILE), UNREADABLE);
        assert!(store.save(&loaded.list).is_err());
        assert_eq!(read(home.path(), WORKSPACES_FILE), UNREADABLE);
    }
}
