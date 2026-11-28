//! The Workspaces this app knows: `<app home>/workspaces.json`, for example
//!
//! ```json
//! { "version": 1,
//!   "last_opened": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11",
//!   "workspaces": [
//!     { "id": "local", "name": "Local", "runtime": { "kind": "local" } },
//!     { "id": "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11", "name": "Studio", "runtime": { "kind": "local" } } ] }
//! ```
//!
//! - The entry `local` always exists and cannot be removed. It is the
//!   Workspace the app had before there were several: its folder and daemon
//!   home is the app home. A file without it gets it back, first, named
//!   [`LOCAL_NAME`].
//! - Every other entry has a UUID id (lower case, with hyphens) and the
//!   folder `<app home>/workspaces/<id>/` ([`workspace_folder`]); for a local
//!   runtime that folder is the daemon home. Ids are checked whenever the file
//!   is read, so an id is always safe as a folder name.
//! - A name is 1 to [`MAX_NAME_CHARS`] characters after trimming and is
//!   stored trimmed (the form that takes it checks it). Names need not be
//!   unique.
//! - An entry whose `runtime.kind` this version does not know is kept exactly
//!   as read ([`Entry::Newer`]) and written back unchanged. It is never opened
//!   and never edited; it may be removed.
//! - `last_opened` is the Workspace opened at launch
//!   ([`WorkspaceList::at_launch`]). Launching writes nothing.
//! - The file is the owner's. One that cannot be read is set aside as
//!   [`SET_ASIDE_FILE`], never deleted and never written over, and the list
//!   starts over with `local` ([`WorkspacesStore::load`]).
//! - Nothing in the file is a secret: no token, fingerprint, password or key.
//!
//! The file is written atomically with mode 0600 (see
//! [`crate::atomic_file::write_private`]).

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The name `local` gets when the list starts over or the file lacks it.
pub const LOCAL_NAME: &str = "Local";
/// The list's file, in the app home.
pub const WORKSPACES_FILE: &str = "workspaces.json";
/// Where a file that cannot be read is set aside, in the app home.
pub const SET_ASIDE_FILE: &str = "workspaces.json.unreadable";
/// The status bar's text when the file was set aside.
pub const LIST_SET_ASIDE_TEXT: &str =
    "The list of Workspaces could not be read. It was set aside as workspaces.json.unreadable.";
/// The longest name, in `char`s after trimming.
pub const MAX_NAME_CHARS: usize = 60;

const VERSION: u64 = 1;
const LOCAL_ID: &str = "local";
const LOCAL_KIND: &str = "local";
/// The folder, in the app home, that holds every Workspace's folder but `local`'s.
const WORKSPACES_FOLDER: &str = "workspaces";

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

/// Where a Workspace's daemon runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runtime {
    /// On this computer, with the Workspace's folder as its home.
    Local,
}

/// A Workspace this version opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    pub runtime: Runtime,
}

impl Workspace {
    /// `local` as the list starts it: named [`LOCAL_NAME`], on this computer.
    pub fn local() -> Self {
        Self {
            id: WorkspaceId::local(),
            name: LOCAL_NAME.to_owned(),
            runtime: Runtime::Local,
        }
    }
}

/// One entry of the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Known(Workspace),
    /// A kind this version does not know, kept exactly as read.
    Newer {
        id: WorkspaceId,
        name: String,
        raw: Value,
    },
}

impl Entry {
    pub fn id(&self) -> &WorkspaceId {
        match self {
            Entry::Known(workspace) => &workspace.id,
            Entry::Newer { id, .. } => id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Entry::Known(workspace) => &workspace.name,
            Entry::Newer { name, .. } => name,
        }
    }
}

/// The Workspaces the app knows, in order. It always holds `local`, of a
/// local runtime; ids are unique; `last_opened` names an entry or is `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceList {
    last_opened: Option<WorkspaceId>,
    entries: Vec<Entry>,
}

impl WorkspaceList {
    /// `local` alone, opened at launch.
    pub fn local_only() -> Self {
        Self {
            last_opened: None,
            entries: vec![Entry::Known(Workspace::local())],
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// A Workspace this version opens.
    pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.entries.iter().find_map(|entry| match entry {
            Entry::Known(workspace) if &workspace.id == id => Some(workspace),
            _ => None,
        })
    }

    /// `last_opened` when it is a Workspace this version opens, else local.
    pub fn at_launch(&self) -> &Workspace {
        self.last_opened
            .as_ref()
            .and_then(|id| self.workspace(id))
            .or_else(|| self.workspace(&WorkspaceId::local()))
            .expect("the list always holds local, of a local runtime")
    }

    /// Makes `id` the Workspace opened at launch, when it is one this
    /// version opens; otherwise leaves the list as it is.
    pub fn set_last_opened(&mut self, id: &WorkspaceId) {
        if self.workspace(id).is_some() {
            self.last_opened = Some(id.clone());
        }
    }

    /// Appends a local Workspace with a new id; `name` as given (the form trims it).
    pub fn add_local(&mut self, name: String) -> WorkspaceId {
        let id = WorkspaceId::random();
        self.entries.push(Entry::Known(Workspace {
            id: id.clone(),
            name,
            runtime: Runtime::Local,
        }));
        id
    }

    /// Known entries only; false otherwise.
    pub fn rename(&mut self, id: &WorkspaceId, name: String) -> bool {
        let workspace = self.entries.iter_mut().find_map(|entry| match entry {
            Entry::Known(workspace) if &workspace.id == id => Some(workspace),
            _ => None,
        });
        match workspace {
            Some(workspace) => {
                workspace.name = name;
                true
            }
            None => false,
        }
    }

    /// Never `local`; false when it was not removed. Removes the entry from
    /// the list only (its folder is not touched); when it was `last_opened`,
    /// local is opened at launch again.
    pub fn remove(&mut self, id: &WorkspaceId) -> bool {
        if id.is_local() {
            return false;
        }
        let Some(index) = self.entries.iter().position(|entry| entry.id() == id) else {
            return false;
        };
        self.entries.remove(index);
        if self.last_opened.as_ref() == Some(id) {
            self.last_opened = None;
        }
        true
    }
}

/// The app home for `local`; `<app home>/workspaces/<id>` for any other.
pub fn workspace_folder(app_home: &Path, id: &WorkspaceId) -> PathBuf {
    if id.is_local() {
        app_home.to_path_buf()
    } else {
        app_home.join(WORKSPACES_FOLDER).join(id.as_str())
    }
}

/// What [`WorkspacesStore::load`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedList {
    pub list: WorkspaceList,
    /// For the status bar, when the file could not be read.
    pub notice: Option<String>,
}

/// Loads and saves the [`WorkspaceList`] in an app home.
#[derive(Debug)]
pub struct WorkspacesStore {
    app_home: PathBuf,
    /// The file could not be read or set aside, so it is never written over.
    held: bool,
}

impl WorkspacesStore {
    pub fn new(app_home: &Path) -> Self {
        Self {
            app_home: app_home.to_path_buf(),
            held: false,
        }
    }

    pub fn path(&self) -> PathBuf {
        self.app_home.join(WORKSPACES_FILE)
    }

    /// Never fails. Missing file: local alone, no notice, nothing written. Unreadable: renamed
    /// to SET_ASIDE_FILE, local alone, notice LIST_SET_ASIDE_TEXT; when the rename fails, the
    /// file stays, the notice is "The list of Workspaces could not be read or set aside
    /// (<error>). Changes to the list are not saved." and `save` refuses from then on.
    ///
    /// The rename never replaces a file already at SET_ASIDE_FILE: one there
    /// makes it fail.
    pub fn load(&mut self) -> LoadedList {
        self.held = false;
        let path = self.path();
        let reason = match fs::read(&path) {
            Ok(bytes) => match parse_list(&bytes) {
                Ok(list) => return LoadedList { list, notice: None },
                Err(reason) => reason,
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return LoadedList {
                    list: WorkspaceList::local_only(),
                    notice: None,
                }
            }
            Err(e) => format!("it cannot be read: {e}"),
        };
        tracing::warn!(
            "the list of Workspaces {} is unreadable: {reason}",
            path.display()
        );
        let notice = match self.set_aside() {
            Ok(()) => LIST_SET_ASIDE_TEXT.to_owned(),
            Err(e) => {
                tracing::warn!("cannot set aside {}: {e}", path.display());
                self.held = true;
                format!(
                    "The list of Workspaces could not be read or set aside ({e}). \
                     Changes to the list are not saved."
                )
            }
        };
        LoadedList {
            list: WorkspaceList::local_only(),
            notice: Some(notice),
        }
    }

    /// Atomic, 0600, through `atomic_file::write_private`.
    pub fn save(&self, list: &WorkspaceList) -> io::Result<()> {
        if self.held {
            return Err(io::Error::other(format!(
                "{WORKSPACES_FILE} could not be read or set aside, so it is not written over"
            )));
        }
        let json = serde_json::to_vec_pretty(&ListFile::from(list)).map_err(io::Error::other)?;
        crate::atomic_file::write_private(&self.app_home, WORKSPACES_FILE, &json)
    }

    /// Moves the file to SET_ASIDE_FILE beside it. A hard link and then the
    /// old name removed, rather than `fs::rename`, which would replace a file
    /// set aside earlier: the link fails when anything is at that name. When
    /// the old name cannot be removed, the file is under both names and the
    /// set-aside counts as failed, so it is still never written over.
    fn set_aside(&self) -> io::Result<()> {
        let aside = self.app_home.join(SET_ASIDE_FILE);
        fs::hard_link(self.path(), &aside).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(e.kind(), format!("{SET_ASIDE_FILE} is already there"))
            } else {
                e
            }
        })?;
        fs::remove_file(self.path())
    }
}

/// Reads the file's bytes; the error says why they are not a list.
fn parse_list(bytes: &[u8]) -> Result<WorkspaceList, String> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
    let Value::Object(file) = value else {
        return Err("not a JSON object".to_owned());
    };
    if file.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err(format!("its version is not {VERSION}"));
    }
    let last_opened = match file.get("last_opened") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id.as_str()),
        Some(other) => return Err(format!("last_opened {other} is not a string")),
    };
    let Some(Value::Array(items)) = file.get("workspaces") else {
        return Err("it has no list of workspaces".to_owned());
    };
    let mut entries: Vec<Entry> = Vec::with_capacity(items.len() + 1);
    for item in items {
        let entry = parse_entry(item)?;
        if entries.iter().any(|seen| seen.id() == entry.id()) {
            return Err(format!("two entries have the id {}", entry.id()));
        }
        entries.push(entry);
    }
    if !entries.iter().any(|entry| entry.id().is_local()) {
        entries.insert(0, Entry::Known(Workspace::local()));
    }
    // One that names no entry is dropped.
    let last_opened = last_opened.and_then(|text| {
        entries
            .iter()
            .map(Entry::id)
            .find(|id| id.as_str() == text)
            .cloned()
    });
    Ok(WorkspaceList {
        last_opened,
        entries,
    })
}

/// One entry: of kind `local` with a non-blank name, or of a kind this
/// version does not know with any string name (kept whole, as read).
fn parse_entry(item: &Value) -> Result<Entry, String> {
    let Value::Object(fields) = item else {
        return Err(format!("the entry {item} is not a JSON object"));
    };
    let id = fields
        .get("id")
        .and_then(Value::as_str)
        .and_then(WorkspaceId::parse)
        .ok_or_else(|| format!("the entry {item} has no valid id"))?;
    let kind = fields
        .get("runtime")
        .and_then(|runtime| runtime.get("kind"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the entry {id} has no runtime kind"))?;
    let name = fields.get("name").and_then(Value::as_str);
    if kind == LOCAL_KIND {
        let name = name
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| format!("the entry {id} has no name"))?;
        Ok(Entry::Known(Workspace {
            id,
            name: name.to_owned(),
            runtime: Runtime::Local,
        }))
    } else if id.is_local() {
        Err(format!(
            "the entry local runs on {kind:?}, not this computer"
        ))
    } else {
        let name = name.ok_or_else(|| format!("the entry {id} has no name"))?;
        Ok(Entry::Newer {
            id,
            name: name.to_owned(),
            raw: item.clone(),
        })
    }
}

/// The file as written, its keys in the order of the module's example.
#[derive(Serialize)]
struct ListFile<'a> {
    version: u64,
    last_opened: Option<&'a WorkspaceId>,
    workspaces: Vec<EntryFile<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum EntryFile<'a> {
    Known {
        id: &'a WorkspaceId,
        name: &'a str,
        runtime: RuntimeFile,
    },
    /// Written back exactly as read.
    Newer(&'a Value),
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RuntimeFile {
    Local,
}

impl<'a> From<&'a WorkspaceList> for ListFile<'a> {
    fn from(list: &'a WorkspaceList) -> Self {
        let workspaces = list
            .entries
            .iter()
            .map(|entry| match entry {
                Entry::Known(workspace) => EntryFile::Known {
                    id: &workspace.id,
                    name: &workspace.name,
                    runtime: match workspace.runtime {
                        Runtime::Local => RuntimeFile::Local,
                    },
                },
                Entry::Newer { raw, .. } => EntryFile::Newer(raw),
            })
            .collect();
        Self {
            version: VERSION,
            last_opened: list.last_opened.as_ref(),
            workspaces,
        }
    }
}
