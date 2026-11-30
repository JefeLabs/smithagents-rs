//! Frozen: the reader and writer of `app-workspaces.json` as an older
//! SmithAgents has them (commit 11c18e6). Never edit it to follow the app.
//! Its value checks are the client's as built (`Destination::parse`,
//! `RemoteHome::parse`, `parse_address`), not frozen copies.
//!
//! What it is: `crates/app/src/workspaces.rs` at commit 11c18e6, its lines
//! 83 to 287, 309 to 495 and 822 to 1129, one after the other, each line as
//! it is there. Left out: the module's doc and `use` lines (1 to 82, the
//! `use` lines below are this copy's own), `SshRuntime::remote_config`
//! (288 to 308), the folder functions, the store and the module's own tests
//! (496 to 821 and 1130 to the end). Nothing was changed in what was copied:
//! `git show 11c18e6:crates/app/src/workspaces.rs | sed -n '83,287p;309,495p;822,1129p'`
//! prints, line for line, this file's lines 25 to 724, which stand between
//! its `use` lines and the line `// ---- Not part of the copy ----`.

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use smithagents_client::remote::{parse_address, Destination, RemoteHome};
use uuid::Uuid;

/// The name `local` gets when the list starts over or the file lacks it.
pub const LOCAL_NAME: &str = "Local";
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
/// The longest name, in `char`s after trimming.
pub const MAX_NAME_CHARS: usize = 60;
/// Where the daemon of a new Workspace on another machine keeps its home there.
pub const DEFAULT_REMOTE_HOME: &str = "~/.smithagents";
/// The port of a new Workspace's HTTPS listener on the other machine.
pub const DEFAULT_HTTPS_PORT: u16 = 7443;
/// The address a new Workspace's HTTPS listener binds on the other machine.
pub const DEFAULT_HTTPS_LISTEN: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);

const VERSION: u64 = 1;
const LOCAL_ID: &str = "local";
const LOCAL_KIND: &str = "local";
const SSH_KIND: &str = "ssh";
/// The keys this version reads and writes: of the file, of an entry of a
/// known kind and of its `runtime` (of each kind). Any other is kept
/// ([`Unknown`]).
const FILE_KEYS: [&str; 3] = ["version", "last_opened", "workspaces"];
const ENTRY_KEYS: [&str; 3] = ["id", "name", "runtime"];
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

/// Where a Workspace's daemon runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Runtime {
    /// On this computer, with the Workspace's folder as its home.
    Local,
    /// On another machine, reached with `ssh`.
    Ssh(SshRuntime),
}

impl Runtime {
    /// Whether `other` runs in the same kind of place: a Workspace never
    /// moves from one to the other.
    fn same_kind(&self, other: &Runtime) -> bool {
        matches!(
            (self, other),
            (Runtime::Local, Runtime::Local) | (Runtime::Ssh(_), Runtime::Ssh(_))
        )
    }
}

/// How the app reaches the daemon of an SSH Workspace.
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

/// A Workspace on another machine: what the owner typed in the form, and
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
        Self {
            destination,
            port: None,
            home: RemoteHome::parse(DEFAULT_REMOTE_HOME).expect("the default home is valid"),
            data_path: DataPathChoice::Auto,
            https_port: DEFAULT_HTTPS_PORT,
            https_listen: DEFAULT_HTTPS_LISTEN,
            https_address: None,
        }
    }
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
    /// A Workspace on another machine whose values this version cannot read
    /// (or whose name is blank), kept exactly as read, as a newer kind is.
    Unreadable {
        id: WorkspaceId,
        name: String,
        raw: Value,
    },
}

impl Entry {
    pub fn id(&self) -> &WorkspaceId {
        match self {
            Entry::Known(workspace) => &workspace.id,
            Entry::Newer { id, .. } | Entry::Unreadable { id, .. } => id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Entry::Known(workspace) => &workspace.name,
            Entry::Newer { name, .. } | Entry::Unreadable { name, .. } => name,
        }
    }
}

/// The Workspaces the app knows, in order. It always holds `local`, of a
/// local runtime; ids are unique; `last_opened` names an entry or is `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceList {
    last_opened: Option<WorkspaceId>,
    entries: Vec<Entry>,
    /// What the file held that this version does not know.
    unknown: Unknown,
}

/// The keys a file held that this version does not know, to be written back
/// in their places: those of the file's object, and those of each entry of a
/// known kind and of its `runtime`. An object is kept only when it holds
/// such a key, whole, with the keys this version writes set to `null` to
/// mark their places; an entry's `runtime` is kept inside it the same way.
/// An entry of a newer kind is kept whole in [`Entry::Newer`] instead, and
/// one this version cannot read in [`Entry::Unreadable`].
#[derive(Debug, Clone, Default, PartialEq)]
struct Unknown {
    /// The file's object.
    file: Option<Map<String, Value>>,
    /// The object of each entry of a known kind, by its id.
    entries: HashMap<WorkspaceId, Map<String, Value>>,
}

impl WorkspaceList {
    /// `local` alone, opened at launch.
    pub fn local_only() -> Self {
        Self {
            last_opened: None,
            entries: vec![Entry::Known(Workspace::local())],
            unknown: Unknown::default(),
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

    /// Appends a Workspace with a new id; `name` as given (the form trims it).
    pub fn add(&mut self, name: String, runtime: Runtime) -> WorkspaceId {
        let id = WorkspaceId::random();
        self.entries.push(Entry::Known(Workspace {
            id: id.clone(),
            name,
            runtime,
        }));
        id
    }

    /// [`WorkspaceList::add`] of a Workspace on this computer.
    pub fn add_local(&mut self, name: String) -> WorkspaceId {
        self.add(name, Runtime::Local)
    }

    /// Gives Workspace `id` `name` and `runtime`. Known entries only, and
    /// never from one kind of runtime to the other: false, and nothing
    /// changes, otherwise.
    pub fn update(&mut self, id: &WorkspaceId, name: String, runtime: Runtime) -> bool {
        let workspace = self.entries.iter_mut().find_map(|entry| match entry {
            Entry::Known(workspace) if &workspace.id == id => Some(workspace),
            _ => None,
        });
        match workspace {
            Some(workspace) if workspace.runtime.same_kind(&runtime) => {
                workspace.name = name;
                workspace.runtime = runtime;
                true
            }
            _ => false,
        }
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
        self.unknown.entries.remove(id);
        if self.last_opened.as_ref() == Some(id) {
            self.last_opened = None;
        }
        true
    }
}

/// Reads the file's bytes; the error says why they are not a list.
///
/// The error is logged, so it names an entry by its place and its id text,
/// never by what else it holds: an entry may say how to reach another machine.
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
        Some(_) => return Err("last_opened is neither an id nor null".to_owned()),
    };
    let Some(Value::Array(items)) = file.get("workspaces") else {
        return Err("it has no list of workspaces".to_owned());
    };
    let mut entries: Vec<Entry> = Vec::with_capacity(items.len() + 1);
    // Why each entry this version cannot read is kept, said once the list
    // is known to be kept.
    let mut kept = Vec::new();
    let mut unknown = Unknown {
        file: kept_layout(&file, &FILE_KEYS),
        entries: HashMap::new(),
    };
    for (index, item) in items.iter().enumerate() {
        let place = format!("workspaces[{index}]");
        let entry = parse_entry(&place, item, &mut kept)?;
        if entries.iter().any(|seen| seen.id() == entry.id()) {
            return Err(format!(
                "{place} has the id {} of an earlier entry",
                entry.id()
            ));
        }
        if let (Entry::Known(workspace), Value::Object(fields)) = (&entry, item) {
            if let Some(layout) = entry_layout(fields, runtime_keys(&workspace.runtime)) {
                unknown.entries.insert(workspace.id.clone(), layout);
            }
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
    for why in kept {
        tracing::warn!("{why}: it is kept as it is in the list of Workspaces and not opened");
    }
    Ok(WorkspaceList {
        last_opened,
        entries,
        unknown,
    })
}

/// One entry, at `place` in the file: of kind `local` with a non-blank name;
/// of kind `ssh` with a non-blank name and every value valid
/// ([`parse_ssh`]), else with any string name kept whole as read
/// ([`Entry::Unreadable`], why pushed to `kept` by its place, its id and the
/// key, for [`parse_list`] to log once the list is kept); or of a
/// kind this version does not know with any string name (kept whole, as
/// read). Like [`parse_list`]'s, the error holds only `place` and the id.
fn parse_entry(place: &str, item: &Value, kept: &mut Vec<String>) -> Result<Entry, String> {
    let Value::Object(fields) = item else {
        return Err(format!("{place} is not a JSON object"));
    };
    let id = match fields.get("id") {
        Some(Value::String(text)) => WorkspaceId::parse(text)
            .ok_or_else(|| format!("{place} has the id {text:?}, which is not a Workspace id"))?,
        _ => return Err(format!("{place} has no id")),
    };
    let kind = fields
        .get("runtime")
        .and_then(|runtime| runtime.get("kind"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{place} ({id}) has no runtime kind"))?;
    let name = fields.get("name").and_then(Value::as_str);
    let known_name = || {
        name.filter(|name| !name.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("{place} ({id}) has no name"))
    };
    if kind == LOCAL_KIND {
        Ok(Entry::Known(Workspace {
            name: known_name()?,
            id,
            runtime: Runtime::Local,
        }))
    } else if id.is_local() {
        Err(format!("{place} ({id}) does not run on this computer"))
    } else if kind == SSH_KIND {
        let any_name = name.ok_or_else(|| format!("{place} ({id}) has no name"))?;
        let ssh = fields
            .get("runtime")
            .and_then(Value::as_object)
            // Never: its kind was read from it.
            .ok_or("kind")
            .and_then(parse_ssh);
        match (ssh, known_name()) {
            (Ok(ssh), Ok(name)) => Ok(Entry::Known(Workspace {
                name,
                id,
                runtime: Runtime::Ssh(ssh),
            })),
            (ssh, _) => {
                let why = match ssh {
                    Err(key) => format!("no valid runtime.{key}"),
                    Ok(_) => "a blank name".to_owned(),
                };
                kept.push(format!("{place} ({id}) has {why}"));
                Ok(Entry::Unreadable {
                    id,
                    name: any_name.to_owned(),
                    raw: item.clone(),
                })
            }
        }
    } else {
        let name = name.ok_or_else(|| format!("{place} ({id}) has no name"))?;
        Ok(Entry::Newer {
            id,
            name: name.to_owned(),
            raw: item.clone(),
        })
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

/// The keys of `runtime`'s object that this version reads and writes.
fn runtime_keys(runtime: &Runtime) -> &'static [&'static str] {
    match runtime {
        Runtime::Local => &RUNTIME_KEYS,
        Runtime::Ssh(_) => &SSH_RUNTIME_KEYS,
    }
}

/// `runtime` as the file has it, in the order of the module's example.
fn runtime_values(runtime: &Runtime) -> Vec<(&'static str, Value)> {
    match runtime {
        Runtime::Local => vec![("kind", LOCAL_KIND.into())],
        Runtime::Ssh(ssh) => vec![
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

/// `object` with the values of its `known` keys set to `null`, when it holds
/// another key; else `None`, as nothing of it need be kept.
fn kept_layout(object: &Map<String, Value>, known: &[&str]) -> Option<Map<String, Value>> {
    let has_unknown = object.keys().any(|key| !known.contains(&key.as_str()));
    has_unknown.then(|| layout(object, known))
}

/// `object` with the values of its `known` keys set to `null`, which marks
/// where they go when it is written back.
fn layout(object: &Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    object
        .iter()
        .map(|(key, value)| {
            let value = if known.contains(&key.as_str()) {
                Value::Null
            } else {
                value.clone()
            };
            (key.clone(), value)
        })
        .collect()
}

/// What to keep of an entry of a known kind, read as `fields`, whose
/// runtime's keys this version knows are `runtime_keys`: its layout, with
/// its `runtime`'s inside it, when either holds a key this version does not
/// know; else `None`.
fn entry_layout(fields: &Map<String, Value>, runtime_keys: &[&str]) -> Option<Map<String, Value>> {
    let runtime = match fields.get("runtime") {
        Some(Value::Object(runtime)) => kept_layout(runtime, runtime_keys),
        _ => None,
    };
    let entry = kept_layout(fields, &ENTRY_KEYS);
    if entry.is_none() && runtime.is_none() {
        return None;
    }
    let mut entry = entry.unwrap_or_else(|| layout(fields, &ENTRY_KEYS));
    if let Some(runtime) = runtime {
        entry.insert("runtime".to_owned(), Value::Object(runtime));
    }
    Some(entry)
}

/// The object `kept` (a layout, or a new object when nothing was kept) with
/// `values` set: each in its place when `kept` has its key, else at the end,
/// in the order given.
fn filled(kept: Option<&Map<String, Value>>, values: Vec<(&str, Value)>) -> Value {
    let mut object = kept.cloned().unwrap_or_default();
    for (key, value) in values {
        object.insert(key.to_owned(), value);
    }
    Value::Object(object)
}

/// The file as written: the keys this version knows in the order of the
/// module's example, and those it does not know in their places as read.
fn list_file(list: &WorkspaceList) -> Value {
    let workspaces = list
        .entries
        .iter()
        .map(|entry| match entry {
            Entry::Known(workspace) => {
                let kept = list.unknown.entries.get(&workspace.id);
                let kept_runtime = kept
                    .and_then(|kept| kept.get("runtime"))
                    .and_then(Value::as_object);
                let runtime = filled(kept_runtime, runtime_values(&workspace.runtime));
                filled(
                    kept,
                    vec![
                        ("id", Value::from(workspace.id.as_str())),
                        ("name", Value::from(workspace.name.as_str())),
                        ("runtime", runtime),
                    ],
                )
            }
            // Written back exactly as read.
            Entry::Newer { raw, .. } | Entry::Unreadable { raw, .. } => raw.clone(),
        })
        .collect();
    let last_opened = list
        .last_opened
        .as_ref()
        .map_or(Value::Null, |id| Value::from(id.as_str()));
    filled(
        list.unknown.file.as_ref(),
        vec![
            ("version", Value::from(VERSION)),
            ("last_opened", last_opened),
            ("workspaces", Value::Array(workspaces)),
        ],
    )
}

// ---- Not part of the copy ----

/// The list an older app reads from `bytes`, or why it sets the file aside.
pub fn read(bytes: &[u8]) -> Result<WorkspaceList, String> {
    parse_list(bytes)
}

/// What an older app writes for `list`, as its store saves it.
pub fn write(list: &WorkspaceList) -> Vec<u8> {
    serde_json::to_vec_pretty(&list_file(list)).expect("a list is always JSON")
}
