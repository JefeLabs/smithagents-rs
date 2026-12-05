//! What the app remembers between runs that is not a setting:
//! `<home>/app-state.json`, for example
//! `{ "last_repo_id": "<uuid>", "collapsed_settings_sections": ["appearance"],
//! "right_pane": "intents", "bottom_tool": "github:issues",
//! "shown_runtime": "<runtime id>", "runtimes": { "<runtime id>":
//! { "last_repo_id": "<uuid>", "bottom_tool": "linear:issues" } } }`.
//!
//! Whose each value is:
//!
//! - `collapsed_settings_sections` and `right_pane` are the Workspace's.
//! - `last_repo_id` and `bottom_tool` at the top are the values of the
//!   runtime whose id is its Workspace's id (every older file has them
//!   there, and an older app reads them there); every other runtime's are
//!   in `runtimes`, an object keyed by runtime id.
//! - `shown_runtime` is the id of the runtime the shell showed last.
//!
//! A store writes over what the file holds, key by key: every key it does
//! not know is written back with its value, in its place. A shell's change
//! writes the one value that changed ([`AppStateKey`]), so a value the shell
//! read before another write landed is never written back over it. An older
//! app that saves the file drops `shown_runtime` and `runtimes` and nothing
//! else.
//!
//! It is kept apart from `app-settings.json`, whose shape belongs to the theme
//! crate's `AppearanceSettings`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Serialize, Serializer};
use serde_json::{Map, Value};
use smithagents_core::ids::RepoId;

use crate::view_models::SettingsSection;
use crate::views::rail::RailEntry;
use crate::workspaces::{RuntimeId, WorkspaceId};

/// The file's name in a Workspace's folder.
///
/// Every write to it through the persistence worker is an update
/// ([`crate::persistence::FileUpdate`], made from what the file holds when
/// its turn comes), never whole bytes: bytes made earlier would overwrite
/// what the updates queued before them write (`shown_runtime`, another
/// shell's value), whether the worker ran those updates first or dropped
/// them. Its two writers, a shell's state ([`AppStateKey`]) and the runtime
/// shown, queue updates only; `tests/runtimes_through_the_worker.rs` pins it.
pub const APP_STATE_FILE_NAME: &str = "app-state.json";
const FILE_NAME: &str = APP_STATE_FILE_NAME;

/// The key of the runtime remembered last.
const SHOWN_RUNTIME_KEY: &str = "shown_runtime";
/// The key of the object that holds the other runtimes' values.
const RUNTIMES_KEY: &str = "runtimes";
/// The longest `shown_runtime` read back, in characters.
const SHOWN_RUNTIME_MAX_CHARS: usize = 64;

/// The remembered values. Each field loads on its own: one that is missing or
/// unreadable is `None` without losing the others.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AppState {
    /// The repository the last agent was created in from the picker; the
    /// picker preselects it while it still exists.
    pub last_repo_id: Option<RepoId>,
    /// The Settings pane's sections the user collapsed (all others are
    /// expanded, so a new section starts expanded). Each name once.
    #[serde(
        rename = "collapsed_settings_sections",
        serialize_with = "section_names"
    )]
    pub collapsed_sections: Vec<SettingsSection>,
    /// The rail entry the right dock showed last (`None`: never chosen, so
    /// Settings). Spelled as [`RailEntry::as_str`].
    #[serde(serialize_with = "rail_entry_name")]
    pub right_pane: Option<RailEntry>,
    /// The tool the bottom pane showed last, by its full id
    /// (`<plugin>:<tool>`): a tool of the daemon on the Workspace's runtime.
    /// It is kept while the daemon does not list it, and shown again once it
    /// does.
    pub bottom_tool: Option<String>,
}

/// One value of [`AppState`]: what a save names when one value changed, so
/// that it writes that value alone ([`AppStateStore::save_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppStateKey {
    LastRepoId,
    CollapsedSections,
    RightPane,
    BottomTool,
}

impl AppStateKey {
    /// Its key in the file.
    fn name(self) -> &'static str {
        match self {
            Self::LastRepoId => "last_repo_id",
            Self::CollapsedSections => "collapsed_settings_sections",
            Self::RightPane => "right_pane",
            Self::BottomTool => "bottom_tool",
        }
    }

    /// Whether it is a runtime's own value (its place is `runtimes.<id>` for
    /// every runtime but the one whose id is the Workspace's), not the
    /// Workspace's.
    fn is_the_runtimes(self) -> bool {
        matches!(self, Self::LastRepoId | Self::BottomTool)
    }

    /// Its value in `state`, as the file holds it.
    fn value_in(self, state: &AppState) -> io::Result<Value> {
        Ok(match self {
            Self::LastRepoId => {
                serde_json::to_value(state.last_repo_id).map_err(io::Error::other)?
            }
            Self::CollapsedSections => state
                .collapsed_sections
                .iter()
                .map(|section| section.as_str())
                .collect::<Vec<_>>()
                .into(),
            Self::RightPane => state
                .right_pane
                .map_or(Value::Null, |entry| Value::from(entry.as_str())),
            Self::BottomTool => state.bottom_tool.clone().map_or(Value::Null, Value::from),
        })
    }
}

fn section_names<S: Serializer>(sections: &[SettingsSection], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(sections.iter().map(|section| section.as_str()))
}

fn rail_entry_name<S: Serializer>(entry: &Option<RailEntry>, s: S) -> Result<S::Ok, S::Error> {
    match entry {
        Some(entry) => s.serialize_some(entry.as_str()),
        None => s.serialize_none(),
    }
}

/// Whether `text` has the form of a tool's full id, `<plugin>:<tool>`: two
/// parts of 1 to 64 lower-case letters, digits and `-`, each starting with a
/// letter, as the daemon makes plugin and tool ids. Only such a text is read
/// back as the bottom pane's tool.
fn is_full_tool_id(text: &str) -> bool {
    let part = |part: &str| {
        let bytes = part.as_bytes();
        bytes.len() <= 64
            && bytes.first().is_some_and(u8::is_ascii_lowercase)
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    };
    text.split_once(':')
        .is_some_and(|(plugin, tool)| part(plugin) && part(tool))
}

/// Sets `key` to `value`: in its place when the map has the key, else at the
/// end.
fn set_key(map: &mut Map<String, Value>, key: &str, value: Value) {
    map.insert(key.to_owned(), value);
}

/// The object `key` holds, made (or made anew, when it holds something that
/// is not an object) at the end of `map` when it is not there.
fn object_at<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = map
        .entry(key.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    match slot {
        Value::Object(object) => object,
        _ => unreachable!("the slot was just made an object"),
    }
}

/// Loads and saves [`AppState`] under a home directory.
#[derive(Debug, Clone)]
pub struct AppStateStore {
    home: PathBuf,
    /// Whose `last_repo_id` and `bottom_tool` the store keeps: `None` for
    /// the two keys at the top, else a runtime's id (its place in
    /// `runtimes`).
    runtime: Option<String>,
}

impl AppStateStore {
    /// As built: `last_repo_id` and `bottom_tool` are the two keys at the top
    /// of the file.
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            runtime: None,
        }
    }

    /// The store of the shell that shows `runtime` of Workspace `workspace`,
    /// whose folder is `home`. When the runtime's id is the Workspace's, it
    /// is `new(home)`: the two keys at the top are that runtime's. For any
    /// other runtime, `last_repo_id` and `bottom_tool` are read from and
    /// written to `runtimes.<runtime id>`, and the two keys at the top are
    /// neither read nor changed.
    pub fn for_runtime(home: &Path, workspace: &WorkspaceId, runtime: &RuntimeId) -> Self {
        if runtime.as_str() == workspace.as_str() {
            return Self::new(home);
        }
        Self {
            home: home.to_path_buf(),
            runtime: Some(runtime.as_str().to_owned()),
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn path(&self) -> PathBuf {
        self.home.join(FILE_NAME)
    }

    /// Reads the state leniently: a missing, empty or corrupt file, or a field
    /// of the wrong shape, reads as nothing remembered. Never fails; fields
    /// this version does not know are ignored. No log line holds a value of
    /// the file.
    pub fn load(&self) -> AppState {
        let text = match fs::read_to_string(self.path()) {
            Ok(text) => text,
            Err(e) => {
                tracing::debug!(kind = ?e.kind(), "no app state could be read");
                return AppState::default();
            }
        };
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(_) => {
                if !text.trim().is_empty() {
                    tracing::warn!("ignoring an app state that is not JSON");
                }
                return AppState::default();
            }
        };
        // The runtime's own values: the top of the file, or its object in
        // `runtimes` (nothing remembered when that is not an object).
        let own = match &self.runtime {
            None => Some(&value),
            Some(id) => value
                .get(RUNTIMES_KEY)
                .and_then(|runtimes| runtimes.get(id.as_str()))
                .filter(|own| own.is_object()),
        };
        let last_repo_id = own
            .and_then(|own| own.get("last_repo_id"))
            .filter(|id| !id.is_null())
            .and_then(|id| match id.as_str().map(str::parse::<RepoId>) {
                Some(Ok(id)) => Some(id),
                _ => {
                    tracing::warn!("ignoring a last_repo_id that is not a repository's id");
                    None
                }
            });
        let collapsed_sections = match value.get("collapsed_settings_sections") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(names)) => {
                let mut sections = Vec::new();
                for name in names {
                    match name.as_str().and_then(SettingsSection::parse) {
                        Some(section) if !sections.contains(&section) => sections.push(section),
                        Some(_) => {}
                        // A section of a newer app, or junk.
                        None => tracing::debug!(
                            "ignoring a collapsed section that is not a section's name"
                        ),
                    }
                }
                sections
            }
            Some(_) => {
                tracing::warn!("ignoring collapsed_settings_sections that is not a list");
                Vec::new()
            }
        };
        let right_pane = value
            .get("right_pane")
            .filter(|name| !name.is_null())
            .and_then(|name| {
                let entry = name.as_str().and_then(RailEntry::parse);
                if entry.is_none() {
                    // An entry of a newer app, or junk.
                    tracing::debug!("ignoring a right_pane that is not a rail entry's name");
                }
                entry
            });
        let bottom_tool = own
            .and_then(|own| own.get("bottom_tool"))
            .filter(|id| !id.is_null())
            .and_then(|id| match id.as_str() {
                Some(text) if is_full_tool_id(text) => Some(text.to_owned()),
                _ => {
                    tracing::debug!("ignoring a bottom_tool that is not a tool's full id");
                    None
                }
            });
        AppState {
            last_repo_id,
            collapsed_sections,
            right_pane,
            bottom_tool,
        }
    }

    /// `shown_runtime` when it is a text of at most 64 characters, as it is;
    /// else `None`. (A later version may write "all"; the caller matches the
    /// text against ids.)
    pub fn shown_runtime(&self) -> Option<String> {
        let value: Value = serde_json::from_str(&fs::read_to_string(self.path()).ok()?).ok()?;
        value
            .get(SHOWN_RUNTIME_KEY)?
            .as_str()
            .filter(|text| text.chars().count() <= SHOWN_RUNTIME_MAX_CHARS)
            .map(str::to_owned)
    }

    /// Sets `shown_runtime` to `runtime`'s id and nothing else of the file. A
    /// file that is missing, empty or not a JSON object is written anew, with
    /// that key alone.
    ///
    /// # Errors
    ///
    /// The file cannot be read (but for its absence) or written.
    pub fn set_shown_runtime(&self, runtime: &RuntimeId) -> io::Result<()> {
        let json = self.shown_runtime_bytes(runtime)?;
        crate::atomic_file::write_private(&self.home, FILE_NAME, &json)
    }

    /// What [`AppStateStore::set_shown_runtime`] writes, made from what the
    /// file holds now: for a write made later, off the UI thread, by a
    /// closure that calls this when its turn comes.
    ///
    /// # Errors
    ///
    /// The file cannot be read (but for its absence).
    pub fn shown_runtime_bytes(&self, runtime: &RuntimeId) -> io::Result<Vec<u8>> {
        let mut file = self.read_object()?;
        set_key(
            &mut file,
            SHOWN_RUNTIME_KEY,
            Value::String(runtime.as_str().to_owned()),
        );
        serde_json::to_vec_pretty(&Value::Object(file)).map_err(io::Error::other)
    }

    /// What [`AppStateStore::save`] writes, made from what the file holds
    /// now: the state over the file's object, key by key. For a write made
    /// later, off the UI thread, call it when that write's turn comes, so
    /// that what another write left in the file is kept.
    ///
    /// # Errors
    ///
    /// The file cannot be read (but for its absence).
    pub fn save_bytes(&self, state: &AppState) -> io::Result<Vec<u8>> {
        use AppStateKey::{BottomTool, CollapsedSections, LastRepoId, RightPane};
        let mut file = self.read_object()?;
        // In the order a new file has them.
        let keys = match &self.runtime {
            None => [LastRepoId, CollapsedSections, RightPane, BottomTool],
            Some(_) => [CollapsedSections, RightPane, LastRepoId, BottomTool],
        };
        for key in keys {
            self.set_value(&mut file, state, key)?;
        }
        serde_json::to_vec_pretty(&Value::Object(file)).map_err(io::Error::other)
    }

    /// What [`AppStateStore::save_key`] writes, made from what the file holds
    /// now: `key`'s value in `state` over the file's object, and nothing
    /// else of it. For a write made later, off the UI thread, call it when
    /// that write's turn comes.
    ///
    /// # Errors
    ///
    /// The file cannot be read (but for its absence).
    pub fn key_bytes(&self, state: &AppState, key: AppStateKey) -> io::Result<Vec<u8>> {
        let mut file = self.read_object()?;
        self.set_value(&mut file, state, key)?;
        serde_json::to_vec_pretty(&Value::Object(file)).map_err(io::Error::other)
    }

    /// Writes `key`'s value in `state` and nothing else of the file, as
    /// [`AppStateStore::save`] writes them all: what another shell, or an
    /// earlier change, left in the other keys stays as it is.
    ///
    /// # Errors
    ///
    /// The file cannot be read (but for its absence) or written.
    pub fn save_key(&self, state: &AppState, key: AppStateKey) -> io::Result<()> {
        let json = self.key_bytes(state, key)?;
        crate::atomic_file::write_private(&self.home, FILE_NAME, &json)
    }

    /// Sets `key`'s value in `state` in `file`: at the top, or in this
    /// store's runtime's object in `runtimes` for a runtime's own value.
    fn set_value(
        &self,
        file: &mut Map<String, Value>,
        state: &AppState,
        key: AppStateKey,
    ) -> io::Result<()> {
        let value = key.value_in(state)?;
        match &self.runtime {
            Some(id) if key.is_the_runtimes() => {
                set_key(
                    object_at(object_at(file, RUNTIMES_KEY), id),
                    key.name(),
                    value,
                );
            }
            _ => set_key(file, key.name(), value),
        }
        Ok(())
    }

    /// Writes the state atomically, mode 0600 (see
    /// [`crate::atomic_file::write_private`]), over what the file holds, key
    /// by key: the keys this version does not know, and `shown_runtime`, keep
    /// their places and values.
    ///
    /// # Errors
    ///
    /// The file cannot be read (but for its absence) or written.
    pub fn save(&self, state: &AppState) -> io::Result<()> {
        let json = self.save_bytes(state)?;
        crate::atomic_file::write_private(&self.home, FILE_NAME, &json)
    }

    /// The file's top-level object, or an empty one when the file is missing,
    /// empty or not a JSON object. A file that cannot be read for any other
    /// reason is left as it is: the save that asked is skipped, and logged by
    /// the error's kind, so another app's keys are never lost to a passing
    /// error.
    fn read_object(&self) -> io::Result<Map<String, Value>> {
        let text = match fs::read_to_string(self.path()) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(e) => {
                tracing::warn!(kind = ?e.kind(), "app state not saved: it could not be read");
                return Err(e);
            }
        };
        match serde_json::from_str(&text) {
            Ok(Value::Object(object)) => Ok(object),
            _ => Ok(Map::new()),
        }
    }
}
