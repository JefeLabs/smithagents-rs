//! `<home>/secrets.toml`: read again when it changed, and edited one entry at
//! a time.
//!
//! One table per plugin id, and `[agent_env]`, the variables every agent's
//! process is given (each key a variable's name, none of the daemon's, at
//! most 64); each key one pointer: `{ env = "NAME" }`,
//! `{ command = ["program", "arg", ...] }` or
//! `{ provider = "<plugin id>", reference = "<text>" }`. A file that group or
//! others can write cannot be used, and neither can one with a mistake. The
//! file may hold a pasted token (a command's argument, or a value typed where
//! a pointer belongs), so a sentence about it names a table, a key or a line
//! and never quotes its text. A token can also be pasted AS a table or a key,
//! so the daemon's log is given only the class of a reason ([`Unusable`]),
//! which names neither: the log never holds text from the file.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::{File, Metadata};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use smithagents_core::secrets::{FileState, FileStatus};
use smithagents_plugin_protocol::{CommandDecl, PluginId};
use toml_edit::{DocumentMut, InlineTable, Item, Key, KeyMut, RawString, Table, TableLike, Value};

use super::pointer::{is_reference, is_variable_name, Pointer};
use crate::paths::replace_private_file;

/// The first line of a file the daemon makes.
pub(crate) const HEADER: &str =
    "# Where SmithAgents finds secrets. Pointers only: never put a value here.";

const OTHERS_CAN_WRITE: &str = "it is writable by group or others";
const CANNOT_BE_READ: &str = "it cannot be read";

/// The most links a write follows to the file it replaces.
const MAX_LINKS: usize = 40;

/// The largest file read: a link to something large is not read whole.
const MAX_BYTES: u64 = 1024 * 1024;

/// A table's or a key's name is shown in a sentence up to this many
/// characters.
const MAX_SHOWN: usize = 64;

/// The one table that is not a plugin's: the variables every agent's process
/// is given, each key a variable's name. No plugin's table has this name: a
/// plugin id has no `_`. Its entries are `("agent_env", NAME)`.
pub(crate) const AGENT_ENV: &str = "agent_env";

/// The most variables `[agent_env]` holds.
pub(crate) const MAX_AGENT_VARIABLES: usize = 64;

/// The second table that is no plugin's (a plugin id has no `_`): the push
/// credential. Its one entry is `("container_git", "token")`.
pub(crate) const CONTAINER_GIT: &str = "container_git";
/// The key of `[container_git]` that is a pointer.
pub(crate) const GIT_TOKEN_KEY: &str = "token";
/// The key of `[container_git]` that is a plain string, never an entry.
pub(crate) const GIT_USER_KEY: &str = "user";
/// The most characters `[container_git].user` has.
const MAX_GIT_USER: usize = 128;
/// The key of `[container_git]` that names the one host the token is given to.
pub(crate) const GIT_HOST_KEY: &str = "host";
/// The most characters `[container_git].host` has.
const MAX_GIT_HOST: usize = 253;

/// The plain strings of `[container_git]`, which are no entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GitPlain {
    pub(crate) user: Option<String>,
    pub(crate) host: Option<String>,
}

/// The file's pointers by `(table, key)`.
pub(crate) type Entries = BTreeMap<(String, String), Pointer>;

/// What the last read found. Never log one, nor its `Debug`: it holds the
/// file's tables, keys and pointers, or the sentence that names them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileRead {
    /// There is no file: no entries.
    Missing,
    Read(Entries),
    /// The file cannot be used: its sentence, and what the log says.
    Unusable(Unusable),
}

/// Why the file cannot be used, in its two texts, both made from one
/// [`Reason`] (`From<Reason>` is the only way to make one, so the two always
/// belong together). Never log one, nor its `Debug`, which prints the
/// sentence: log [`Unusable::logged`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unusable {
    sentence: String,
    logged: String,
}

impl Unusable {
    /// `secrets.toml cannot be used: REASON`, for the overview and the
    /// API's answers, which reach the holder of the daemon's token only. It
    /// can name a table or a key as the owner wrote it.
    pub(crate) fn sentence(&self) -> &str {
        &self.sentence
    }

    /// `secrets.toml cannot be used: CLASS`, for the daemon's log: it names
    /// no table and no key, and holds nothing of the file but a line number.
    pub(crate) fn logged(&self) -> &str {
        &self.logged
    }
}

impl From<Reason> for Unusable {
    fn from(reason: Reason) -> Unusable {
        Unusable {
            sentence: format!("secrets.toml cannot be used: {}", reason.text()),
            logged: format!("secrets.toml cannot be used: {}", reason.class()),
        }
    }
}

/// Why the file cannot be used. Each reason has its two texts here, side by
/// side, so a new one cannot lack the log's: [`Reason::text`] names the
/// table, the key or the line it is about; [`Reason::class`], which the log
/// gives, names no table and no key (a token pasted as one would otherwise
/// be logged, and stay in the log after the file is fixed). Its `Debug`
/// prints the class only: a reason holds the owner's names.
enum Reason {
    OthersCanWrite,
    /// Also not a file, larger than 1 MiB, or a failed read.
    CannotBeRead,
    /// Not TOML, or not UTF-8: the line it stopped at, when it is known.
    NotToml(Option<usize>),
    /// A table whose name is not a plugin id.
    NotPluginId(String),
    /// A plugin's table that is not a table.
    NotTable(String),
    /// An entry that breaks a pointer's rule.
    Entry {
        table: String,
        key: String,
        mistake: Mistake,
    },
    /// A key of `[agent_env]` that is no variable's name.
    AgentVariableName(String),
    /// A key of `[agent_env]` that names one of the daemon's variables
    /// ([`CommandDecl::is_reserved_env_name`]).
    AgentVariableReserved(String),
    /// `[agent_env]` has more than [`MAX_AGENT_VARIABLES`] keys.
    TooManyAgentVariables,
    /// A key of `[container_git]` that is neither `token` nor `user`.
    ContainerGitKey(String),
    /// `[container_git].user` is not a string of 1 to 128 characters with no
    /// control character.
    ContainerGitUser,
    /// `[container_git].host` is not a host name (1 to 253 ASCII letters,
    /// digits, dots and hyphens).
    ContainerGitHost,
}

impl Reason {
    /// The reason as the overview and the API's answers give it: a table's
    /// or a key's name as [`shown`] shows it, never what a line holds.
    fn text(&self) -> String {
        match self {
            Reason::OthersCanWrite => OTHERS_CAN_WRITE.to_string(),
            Reason::CannotBeRead => CANNOT_BE_READ.to_string(),
            Reason::NotToml(line) => not_toml_text(*line),
            Reason::NotPluginId(table) => format!("[{}] is not a plugin id", shown(table)),
            Reason::NotTable(table) => format!("{} must be a table of secrets", shown(table)),
            Reason::Entry {
                table,
                key,
                mistake,
            } => mistake.reason(table, key),
            // Not "a variable's name is ...", which an entry whose `env` names
            // no variable says ([`Mistake::VariableName`]): that one is about
            // the variable it points at, this one about its own key.
            Reason::AgentVariableName(name) => format!(
                "{AGENT_ENV}.{}: this name is not a variable's name (a letter or _, then up to 127 letters, digits or _)",
                shown(name)
            ),
            Reason::AgentVariableReserved(name) => format!(
                "{AGENT_ENV}.{}: the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)",
                shown(name)
            ),
            Reason::TooManyAgentVariables => TOO_MANY_AGENT_VARIABLES.to_string(),
            Reason::ContainerGitKey(key) => format!(
                "{CONTAINER_GIT}.{}: the table holds only token, user and host",
                shown(key)
            ),
            Reason::ContainerGitUser => CONTAINER_GIT_USER.to_string(),
            Reason::ContainerGitHost => CONTAINER_GIT_HOST.to_string(),
        }
    }

    /// The reason as the daemon's log gives it: fixed text, or a line
    /// number, and never a table's or a key's name.
    fn class(&self) -> Cow<'static, str> {
        match self {
            Reason::OthersCanWrite => Cow::Borrowed(OTHERS_CAN_WRITE),
            Reason::CannotBeRead => Cow::Borrowed(CANNOT_BE_READ),
            Reason::NotToml(line) => Cow::Owned(not_toml_text(*line)),
            Reason::NotPluginId(_) => Cow::Borrowed("a table is not a plugin id"),
            Reason::NotTable(_) => Cow::Borrowed("a table does not hold secrets"),
            Reason::Entry { mistake, .. } => Cow::Borrowed(mistake.class()),
            Reason::AgentVariableName(_) => Cow::Borrowed("an agent variable's name is not valid"),
            Reason::AgentVariableReserved(_) => {
                Cow::Borrowed("an agent variable's name is reserved")
            }
            // It names nothing the owner wrote: the same as the sentence.
            Reason::TooManyAgentVariables => Cow::Borrowed(TOO_MANY_AGENT_VARIABLES),
            Reason::ContainerGitKey(_) => Cow::Borrowed("a key of container_git is not known"),
            Reason::ContainerGitUser => Cow::Borrowed("the container git user is not valid"),
            Reason::ContainerGitHost => Cow::Borrowed("the container git host is not valid"),
        }
    }
}

/// [`Reason::TooManyAgentVariables`]'s sentence, and its class.
const TOO_MANY_AGENT_VARIABLES: &str = "agent_env has more than 64 variables";

/// [`Reason::ContainerGitUser`]'s sentence: it names the key, which is the
/// design's, and nothing the file holds.
const CONTAINER_GIT_USER: &str =
    "container_git.user must be 1 to 128 characters, none of them a control character";

/// [`Reason::ContainerGitHost`]'s sentence.
const CONTAINER_GIT_HOST: &str =
    "container_git.host must be a host name only: 1 to 253 letters, digits, dots and hyphens";

/// `Reason("an entry has the wrong shape")`: the class, never a name.
impl fmt::Debug for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Reason").field(&self.class()).finish()
    }
}

/// `secrets.toml` as it was last read. Never log one, nor its `Debug`: it
/// holds what [`FileRead`] holds.
#[derive(Debug)]
pub(crate) struct SecretsFile {
    path: PathBuf,
    /// The stamp of the last read; `None` before the first.
    stamp: Option<Stamp>,
    current: FileRead,
    /// `[container_git]`'s `user` and `host` as last read: not entries, so
    /// they are kept beside them.
    git: GitPlain,
}

impl SecretsFile {
    /// Reads nothing: until the first [`SecretsFile::refresh`] the file is
    /// [`FileRead::Missing`].
    pub(crate) fn new(path: PathBuf) -> SecretsFile {
        SecretsFile {
            path,
            stamp: None,
            current: FileRead::Missing,
            git: GitPlain::default(),
        }
    }

    /// `[container_git].user` as last read: `None` when absent, or when the
    /// file is missing or unusable.
    pub(crate) fn git_user(&self) -> Option<&str> {
        self.git.user.as_deref()
    }

    /// `[container_git].host` as last read, as written: `None` when absent,
    /// or when the file is missing or unusable.
    pub(crate) fn git_host(&self) -> Option<&str> {
        self.git.host.as_deref()
    }

    /// Reads the file again when its stamp (modification time, size, Unix
    /// device, inode and permission bits; none when it is missing) differs
    /// from the last read. True when it read a changed file, false on the
    /// first read and when nothing changed.
    ///
    /// An edit in place within the clock's resolution that keeps the size is
    /// not seen; a file replaced by rename is, by its inode. A save in place
    /// read half-written can parse as a shorter file, so the stamp is looked
    /// at again after the read, and the file read again when it moved: twice
    /// at most, then what was read last is used (with its own stamp, so the
    /// next look reads it again if it moved since).
    pub(crate) fn refresh(&mut self) -> bool {
        let opened = Opened::open(&self.path);
        let mut stamp = opened.stamp();
        if self.stamp == Some(stamp) {
            return false;
        }
        let first = self.stamp.is_none();
        let mut current = read(opened);
        for _ in 0..2 {
            at(Moment::Read);
            let again = Opened::open(&self.path);
            if again.stamp() == stamp {
                break;
            }
            stamp = again.stamp();
            current = read(again);
        }
        let (current, git) = current;
        self.current = current;
        self.git = git;
        self.stamp = Some(stamp);
        !first
    }

    pub(crate) fn current(&self) -> &FileRead {
        &self.current
    }

    pub(crate) fn status(&self) -> FileStatus {
        let (state, message) = match &self.current {
            FileRead::Missing => (FileState::Missing, None),
            FileRead::Read(_) => (FileState::Ok, None),
            FileRead::Unusable(unusable) => {
                (FileState::Unusable, Some(unusable.sentence().to_owned()))
            }
        };
        FileStatus { state, message }
    }
}

/// What one read of the file found, and the `[container_git]` strings it
/// holds (none unless the file was read).
fn read(opened: Opened) -> (FileRead, GitPlain) {
    match opened.text().and_then(|text| {
        text.as_deref()
            .map(|text| document(text).map(|(_, entries, git)| (entries, git)))
            .transpose()
    }) {
        Ok(None) => (FileRead::Missing, GitPlain::default()),
        Ok(Some((entries, git))) => (FileRead::Read(entries), git),
        Err(reason) => (FileRead::Unusable(reason.into()), GitPlain::default()),
    }
}

/// The moments a unit test can act at: between a read of the file and the
/// second look at its stamp that follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moment {
    /// [`SecretsFile::refresh`] has read the file.
    Read,
    /// [`write_entry`] has read the file and made the text it would write.
    Edited,
}

/// What a unit test does at a [`Moment`].
#[cfg(test)]
type Hook = Box<dyn FnMut(Moment)>;

#[cfg(test)]
thread_local! {
    /// The unit test's hook, on its own thread.
    static AT: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

/// Runs the unit test's hook at `moment`; outside unit tests, nothing.
fn at(moment: Moment) {
    #[cfg(test)]
    {
        let hook = AT.with(|hook| hook.borrow_mut().take());
        if let Some(mut hook) = hook {
            hook(moment);
            AT.with(|slot| *slot.borrow_mut() = Some(hook));
        }
    }
    #[cfg(not(test))]
    let _ = moment;
}

/// What tells a changed file from the one last read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stamp {
    Missing,
    /// It is there and could not be opened, or its metadata not read.
    Unopened,
    File {
        modified: Option<SystemTime>,
        len: u64,
        /// Which file it is: another one renamed over it has another inode.
        #[cfg(unix)]
        dev: u64,
        #[cfg(unix)]
        ino: u64,
        #[cfg(unix)]
        permissions: u32,
    },
}

/// The file opened for one read. Its stamp and its mode come from the open
/// handle, so they belong to the text read from it.
enum Opened {
    Missing,
    Unopened,
    File(File, Metadata),
}

impl Opened {
    fn open(path: &Path) -> Opened {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        // Opening a FIFO waits for a writer; without waiting it opens, and is
        // then refused as no file. On a file the flag does nothing.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(
            &mut options,
            rustix::fs::OFlags::NONBLOCK.bits().cast_signed(),
        );
        match options.open(path) {
            Ok(file) => match file.metadata() {
                Ok(meta) => Opened::File(file, meta),
                Err(_) => Opened::Unopened,
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Opened::Missing,
            Err(_) => Opened::Unopened,
        }
    }

    fn stamp(&self) -> Stamp {
        match self {
            Opened::Missing => Stamp::Missing,
            Opened::Unopened => Stamp::Unopened,
            Opened::File(_, meta) => {
                #[cfg(unix)]
                use std::os::unix::fs::MetadataExt;
                Stamp::File {
                    modified: meta.modified().ok(),
                    len: meta.len(),
                    #[cfg(unix)]
                    dev: meta.dev(),
                    #[cfg(unix)]
                    ino: meta.ino(),
                    #[cfg(unix)]
                    permissions: meta.mode() & 0o7777,
                }
            }
        }
    }

    /// The text, `None` when there is no file, or the reason it cannot be
    /// used: not a file (a directory, a FIFO), writable by group or others,
    /// larger than 1 MiB, or not UTF-8.
    fn text(self) -> Result<Option<String>, Reason> {
        let (file, meta) = match self {
            Opened::Missing => return Ok(None),
            Opened::Unopened => return Err(Reason::CannotBeRead),
            Opened::File(file, meta) => (file, meta),
        };
        if !meta.is_file() {
            return Err(Reason::CannotBeRead);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o022 != 0 {
                return Err(Reason::OthersCanWrite);
            }
        }
        // The length on the handle is checked, and the read bounded too, in
        // case the length was not the whole story.
        if meta.len() > MAX_BYTES {
            return Err(Reason::CannotBeRead);
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Reason::CannotBeRead)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Reason::CannotBeRead);
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|e| not_toml(e.as_bytes(), Some(e.utf8_error().valid_up_to())))
    }
}

/// The entries, or why the file cannot be used.
fn parse(text: &str) -> Result<Entries, Reason> {
    document(text).map(|(_, entries, _)| entries)
}

/// The document, which keeps the file's layout for an edit, its entries, and
/// the `[container_git]` strings it holds, which are no entries.
fn document(text: &str) -> Result<(DocumentMut, Entries, GitPlain), Reason> {
    // The parser's own message quotes what it did not expect: only the line
    // it points at is kept.
    let doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        not_toml(text.as_bytes(), e.span().map(|span| span.start))
    })?;
    let mut entries = Entries::new();
    let mut git = GitPlain::default();
    for (table, item) in doc.iter() {
        // The two tables that are not a plugin's, known before any id is.
        let agent_env = table == AGENT_ENV;
        let container_git = table == CONTAINER_GIT;
        if !agent_env && !container_git && table.parse::<PluginId>().is_err() {
            return Err(Reason::NotPluginId(table.to_string()));
        }
        let keys = item
            .as_table_like()
            .ok_or_else(|| Reason::NotTable(table.to_string()))?;
        for (before, (key, value)) in keys.iter().enumerate() {
            if agent_env {
                agent_variable(key, before)?;
            }
            if container_git && container_git_key(key, value, &mut git)? {
                continue;
            }
            let pointer = pointer(value).map_err(|mistake| Reason::Entry {
                table: table.to_string(),
                key: key.to_string(),
                mistake,
            })?;
            entries.insert((table.to_string(), key.to_string()), pointer);
        }
    }
    Ok((doc, entries, git))
}

/// The rules of a key of `[container_git]`: `token` is a pointer, which the
/// caller reads as any entry's (false); `user` is a string of 1 to
/// [`MAX_GIT_USER`] characters, none a control character, and `host` a host
/// name only ([`is_host_name`]), each kept in `git` and no entry (true); any
/// other key is refused.
fn container_git_key(key: &str, value: &Item, git: &mut GitPlain) -> Result<bool, Reason> {
    match key {
        GIT_TOKEN_KEY => Ok(false),
        GIT_USER_KEY => {
            let text = value
                .as_str()
                .filter(|text| {
                    (1..=MAX_GIT_USER).contains(&text.chars().count())
                        && !text.chars().any(char::is_control)
                })
                .ok_or(Reason::ContainerGitUser)?;
            git.user = Some(text.to_owned());
            Ok(true)
        }
        GIT_HOST_KEY => {
            let text = value
                .as_str()
                .filter(|text| is_host_name(text))
                .ok_or(Reason::ContainerGitHost)?;
            git.host = Some(text.to_owned());
            Ok(true)
        }
        _ => Err(Reason::ContainerGitKey(key.to_string())),
    }
}

/// A host name only: 1 to [`MAX_GIT_HOST`] ASCII letters, digits, dots and
/// hyphens (no scheme, port, path, `@` or space).
fn is_host_name(text: &str) -> bool {
    (1..=MAX_GIT_HOST).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// The rules of a key of `[agent_env]` that `before` keys come before, in
/// order: a variable's name ([`is_variable_name`]), not one of the daemon's
/// ([`CommandDecl::is_reserved_env_name`]), and at most
/// [`MAX_AGENT_VARIABLES`] of them. Its pointer is checked after, as any
/// entry's.
fn agent_variable(name: &str, before: usize) -> Result<(), Reason> {
    if !is_variable_name(name) {
        return Err(Reason::AgentVariableName(name.to_string()));
    }
    if CommandDecl::is_reserved_env_name(name) {
        return Err(Reason::AgentVariableReserved(name.to_string()));
    }
    if before >= MAX_AGENT_VARIABLES {
        return Err(Reason::TooManyAgentVariables);
    }
    Ok(())
}

/// What is wrong with one entry.
#[derive(Clone, Copy)]
enum Mistake {
    Shape,
    VariableName,
    Reference,
    Provider,
}

impl Mistake {
    /// The reason, naming the entry `table.key`.
    fn reason(self, table: &str, key: &str) -> String {
        let at = format!("{}.{}", shown(table), shown(key));
        match self {
            Mistake::Shape => format!(
                "{at} must be {{ env = ... }}, {{ command = [...] }} or {{ provider = ..., reference = ... }}"
            ),
            Mistake::VariableName => format!(
                "{at}: a variable's name is a letter or _, then up to 127 letters, digits or _"
            ),
            Mistake::Reference => format!(
                "{at}: a reference is 1 to 1024 characters, holds no control character and does not begin with -"
            ),
            Mistake::Provider => format!("{at}: a provider is named by its plugin id"),
        }
    }

    /// The reason's class, for the log: it names no entry.
    fn class(self) -> &'static str {
        match self {
            Mistake::Shape => "an entry has the wrong shape",
            Mistake::VariableName => "an entry's variable name is not valid",
            Mistake::Reference => "an entry's reference is not valid",
            Mistake::Provider => "an entry's provider is not a plugin id",
        }
    }
}

/// One entry's pointer.
fn pointer(item: &Item) -> Result<Pointer, Mistake> {
    let fields = item.as_table_like().ok_or(Mistake::Shape)?;
    let text = |name: &str| {
        fields
            .get(name)
            .and_then(Item::as_str)
            .ok_or(Mistake::Shape)
    };
    let mut names: Vec<&str> = fields.iter().map(|(name, _)| name).collect();
    names.sort_unstable();
    match names.as_slice() {
        ["env"] => {
            let name = text("env")?;
            if !is_variable_name(name) {
                return Err(Mistake::VariableName);
            }
            Ok(Pointer::Env(name.to_string()))
        }
        ["command"] => {
            let argv: Vec<String> = fields
                .get("command")
                .and_then(Item::as_array)
                .and_then(|items| {
                    items
                        .iter()
                        .map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or(Mistake::Shape)?;
            match argv.first() {
                Some(program) if !program.is_empty() => Ok(Pointer::Command(argv)),
                _ => Err(Mistake::Shape),
            }
        }
        ["provider", "reference"] => {
            let provider = text("provider")?.parse().map_err(|_| Mistake::Provider)?;
            let reference = text("reference")?;
            if !is_reference(reference) {
                return Err(Mistake::Reference);
            }
            Ok(Pointer::Provider {
                provider,
                reference: reference.to_string(),
            })
        }
        _ => Err(Mistake::Shape),
    }
}

/// Not valid TOML, with the line `at` (a byte offset) is on.
fn not_toml(text: &[u8], at: Option<usize>) -> Reason {
    Reason::NotToml(at.map(|at| {
        // As the parser counts it: an error at the very end is on the last line.
        let at = at.min(text.len().saturating_sub(1));
        text[..at].iter().filter(|&&b| b == b'\n').count() + 1
    }))
}

/// `it is not valid TOML (line N)`, or without the line when it is not known.
fn not_toml_text(line: Option<usize>) -> String {
    match line {
        Some(line) => format!("it is not valid TOML (line {line})"),
        None => "it is not valid TOML".to_string(),
    }
}

/// A table's or a key's name as a sentence shows it: its first 64
/// characters (then `…` when it is longer), and every control or format
/// character and line or paragraph separator escaped (`\u{202e}`), so a
/// sentence stays one short line. The overview's unused entries are named so
/// too.
pub(super) fn shown(name: &str) -> String {
    let mut shown = String::new();
    for (count, c) in name.chars().enumerate() {
        if count == MAX_SHOWN {
            shown.push('…');
            break;
        }
        if c.is_control() || is_format(c) || matches!(c, '\u{2028}' | '\u{2029}') {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
    }
    shown
}

/// Unicode's format characters (category Cf): bidi controls, zero-width
/// characters and the like, which change how the text around them shows.
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{600}'..='\u{605}'
            | '\u{61c}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// One change to the file.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Edit<'a> {
    /// Points `table.key` at `pointer`, adding the table when it is new.
    Set {
        table: &'a str,
        key: &'a str,
        pointer: &'a Pointer,
    },
    /// Removes `table.key`, and the table with its last key.
    Remove { table: &'a str, key: &'a str },
}

/// Why [`write_entry`] wrote nothing. The file is as it was.
#[derive(Debug)]
pub(crate) enum WriteError {
    /// The file cannot be used: its whole sentence ([`Unusable::sentence`]),
    /// which the route answers with and nothing logs.
    Unusable(String),
    Io(io::Error),
}

/// Reads the file again (refusing one that cannot be used, with its sentence),
/// applies `edit`, and replaces the file atomically with mode 0600 through any
/// link. False when there was nothing to change (removing what is not there).
///
/// Everything outside the edited entry is kept as it was written: comments,
/// blank lines, the order of keys, every other entry, and CRLF line ends
/// when the file uses them throughout.
/// - A changed entry keeps its place, the comment lines above it and the
///   comment after it.
/// - A removed entry takes its lines and the comment lines directly above it
///   (no blank line between); everything above its last blank line stays,
///   before what now follows. A table removed with its last entry leaves all
///   the text above its header.
/// - A new entry goes after the last one of its table; a new table goes at
///   the end, after the comments that end the file.
/// - A file without a final newline gains one when its last line is an entry.
/// - A file that did not exist, or was empty, starts with [`HEADER`] and a
///   blank line.
///
/// The written text must read as exactly the entries that were read, with
/// the edit applied, or nothing is written. The owner may save the file
/// while it is edited: when its stamp moved between the read and the write,
/// it is read and the edit applied once more; when it moved again, nothing is
/// written (`ResourceBusy`). The temporary file is one no one else's can be
/// (see [`replace_private_file`]); an existing `secrets.toml.tmp` is left
/// alone.
///
/// Callers serialize writes: two edits at once would each apply to the same
/// read, and one of them would be lost. The service holds one lock around
/// every write.
pub(crate) fn write_entry(path: &Path, edit: Edit<'_>) -> Result<bool, WriteError> {
    let refused = |reason: Reason| WriteError::Unusable(Unusable::from(reason).sentence);
    for _ in 0..2 {
        let opened = Opened::open(path);
        let stamp = opened.stamp();
        let text = opened.text().map_err(refused)?;
        let (doc, entries, crlf) = match text.filter(|text| !text.is_empty()) {
            Some(text) => {
                let (doc, entries, _) = document(&text).map_err(refused)?;
                (doc, entries, uses_crlf(&text))
            }
            None if matches!(edit, Edit::Remove { .. }) => return Ok(false),
            // A missing or empty file starts with the comment line.
            None => {
                let mut doc = DocumentMut::new();
                doc.set_trailing(format!("{HEADER}\n\n"));
                (doc, Entries::new(), false)
            }
        };
        if let Some(written) = apply(path, stamp, doc, entries, crlf, edit)? {
            return Ok(written);
        }
    }
    Err(WriteError::Io(io::Error::new(
        io::ErrorKind::ResourceBusy,
        "secrets.toml changed twice while it was edited",
    )))
}

/// Applies `edit` to `doc`, read from `path` with the stamp `stamp`, whose
/// entries are `entries`, and replaces the file with the result while its
/// stamp is still `stamp`. `Some(false)`: there was nothing to change;
/// `None`: the file changed since it was read, and nothing was written.
fn apply(
    path: &Path,
    stamp: Stamp,
    mut doc: DocumentMut,
    mut expected: Entries,
    crlf: bool,
    edit: Edit<'_>,
) -> Result<Option<bool>, WriteError> {
    match edit {
        Edit::Set {
            table,
            key,
            pointer,
        } => {
            set(&mut doc, table, key, pointer);
            expected.insert((table.to_owned(), key.to_owned()), pointer.clone());
        }
        Edit::Remove { table, key } => {
            if expected
                .remove(&(table.to_owned(), key.to_owned()))
                .is_none()
            {
                return Ok(Some(false));
            }
            remove(&mut doc, table, key);
        }
    }
    let mut text = doc.to_string();
    if crlf {
        text = with_crlf(&text);
    }
    // The daemon never writes a file it could not use: one larger than it
    // reads, or one with a mistake (a table that is no plugin id, a pointer
    // against the rules), which its callers check for first.
    if text.len() as u64 > MAX_BYTES {
        return Err(WriteError::Io(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "the edit would make secrets.toml larger than 1 MiB",
        )));
    }
    // Nor one that is not the file as read with this one edit made. No file
    // known reaches this (the entries come from the very document edited,
    // and each edit changes its one entry); it is kept as a guard, so that an
    // edit that did nothing (`set` and `replace_lines` stop where they cannot
    // find their place) or changed another entry is refused, not answered as
    // done.
    if parse(&text).ok() != Some(expected) {
        return Err(WriteError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the edit would not leave secrets.toml as asked",
        )));
    }
    at(Moment::Edited);
    if Opened::open(path).stamp() != stamp {
        return Ok(None);
    }
    let target = link_target(path).map_err(WriteError::Io)?;
    replace_private_file(&target, text.as_bytes()).map_err(WriteError::Io)?;
    Ok(Some(true))
}

/// Whether every line of `text` ends with CRLF.
fn uses_crlf(text: &str) -> bool {
    let ends = text.matches('\n').count();
    ends > 0 && ends == text.matches("\r\n").count()
}

/// `text` with every line end CRLF: the document writes `\n` after each
/// header and entry it writes.
fn with_crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 16);
    let mut previous = None;
    for c in text.chars() {
        if c == '\n' && previous != Some('\r') {
            out.push('\r');
        }
        out.push(c);
        previous = Some(c);
    }
    out
}

/// Points `table.key` at `pointer`.
fn set(doc: &mut DocumentMut, table: &str, key: &str, pointer: &Pointer) {
    let mut value = inline(pointer);
    let Some(item) = doc.get_mut(table) else {
        return add_table(doc, table, key, value);
    };
    if let Item::Value(Value::InlineTable(fields)) = item {
        return set_inline(fields, key, value);
    }
    let Some(keys) = item.as_table_like_mut() else {
        return;
    };
    match keys.get_mut(key) {
        Some(Item::Value(old)) => {
            // In place: the key keeps its place and the comment lines above
            // it, the value the comment after it.
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        Some(_) => replace_lines(doc, table, key, value),
        None => {
            keys.insert(key, Item::Value(value));
            give_header(doc, table);
        }
    }
}

/// Adds `[table]` with `key` at the end of the file, after the comments that
/// end it.
fn add_table(doc: &mut DocumentMut, table: &str, key: &str, value: Value) {
    let mut keys = Table::new();
    keys.insert(key, Item::Value(value));
    let trailing = doc.trailing().as_str().unwrap_or_default();
    if !trailing.trim().is_empty() {
        let mut prefix = trailing.to_string();
        if !prefix.ends_with('\n') {
            prefix.push('\n');
        }
        if !ends_with_blank_line(&prefix) {
            prefix.push('\n');
        }
        keys.decor_mut().set_prefix(prefix);
        doc.set_trailing("");
    }
    doc.insert(table, Item::Table(keys));
}

/// Whether `text`, which ends with a newline, ends with a blank line.
fn ends_with_blank_line(text: &str) -> bool {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let body = body.strip_suffix('\r').unwrap_or(body);
    body.is_empty() || body.ends_with('\n')
}

/// Sets `key` in a plugin's table written inline (`github = { ... }`); the
/// space before its `}` stays before it.
fn set_inline(fields: &mut InlineTable, key: &str, mut value: Value) {
    if let Some(old) = fields.get_mut(key) {
        *value.decor_mut() = old.decor().clone();
        *old = value;
        return;
    }
    if let Some((_, last)) = fields.iter_mut().last() {
        if let Some(closing) = last.decor().suffix().cloned() {
            last.decor_mut().set_suffix("");
            value.decor_mut().set_suffix(closing);
        }
    }
    fields.insert(key, value);
}

/// Replaces an entry written over several lines (dotted keys, or a sub-table
/// `[table.key]`) with one line, keeping the text around it.
fn replace_lines(doc: &mut DocumentMut, table: &str, key: &str, value: Value) {
    let before = doc.clone();
    let Some(keys) = doc.get_mut(table).and_then(Item::as_table_like_mut) else {
        return;
    };
    let old_lines = keys
        .get(key)
        .and_then(Item::as_table_like)
        .map_or(0, |old| old.get_values().len());
    keys.insert(key, Item::Value(value));
    let was = places(&before);
    let now: HashSet<Place> = places(doc).into_iter().collect();
    // The old entry's first line, which held the text above it.
    let Some(at) = was.iter().position(|place| !now.contains(place)) else {
        return;
    };
    let text = prefix(&before, &was[at]);
    let (above, own, old_value) = match &was[at] {
        // Dotted keys: the entry stays where it was, and so does all of
        // the text above it; one line keeps the comment after it too.
        Place::Line(body, path) => {
            let old = line_value(&before, *body, path).filter(|_| old_lines == 1);
            ("", text.as_str(), old)
        }
        // A sub-table: its own comment lines go with it.
        _ => {
            let (above, own) = split_attached(&text);
            (above, own, None)
        }
    };
    let Some(keys) = doc.get_mut(table).and_then(Item::as_table_like_mut) else {
        return;
    };
    if let (Some(old), Some(new)) = (old_value, keys.get_mut(key).and_then(Item::as_value_mut)) {
        *new.decor_mut() = old.decor().clone();
    }
    if let Some(mut line) = keys.key_mut(key) {
        line.fmt();
        line.leaf_decor_mut().set_prefix(own);
    }
    match (&was[at], doc.get_mut(table).and_then(Item::as_table_mut)) {
        // A table written only through its sub-tables gets a header where
        // this one's was, below the text that is not the entry's. A table of
        // dotted keys is implicit too, and has no header to give.
        (Place::Header(position), Some(parent)) if parent.is_implicit() && !parent.is_dotted() => {
            parent.set_implicit(false);
            parent.set_position(Some(*position));
            parent.decor_mut().set_prefix(above);
        }
        _ => {
            let next = following(&was, &now, at);
            put_before(doc, &next, above);
        }
    }
}

/// A table written only through its sub-tables (`[github.token]`) that now
/// has an entry of its own gets a header where its first sub-table's was,
/// below the text that is not that sub-table's own. A table of dotted keys
/// (`fake-vault.config = ...`) is left as it is: its entries are lines of the
/// root, and the encoder writes no text above it.
fn give_header(doc: &mut DocumentMut, table: &str) {
    let Some(parent) = doc
        .get_mut(table)
        .and_then(Item::as_table_mut)
        .filter(|parent| parent.is_implicit() && !parent.is_dotted())
    else {
        return;
    };
    let mut subs = Vec::new();
    headers(parent, &mut subs);
    let Some(first) = subs.iter().map(|(position, _)| *position).min() else {
        parent.set_implicit(false);
        return;
    };
    let above = match table_at(parent, first) {
        Some(sub) => {
            let text = sub
                .decor()
                .prefix()
                .and_then(RawString::as_str)
                .unwrap_or_default()
                .to_owned();
            let (above, own) = split_attached(&text);
            sub.decor_mut().set_prefix(own);
            above.to_owned()
        }
        None => String::new(),
    };
    parent.set_implicit(false);
    parent.set_position(Some(first));
    parent.decor_mut().set_prefix(above);
}

/// A pointer as an inline table: `{ env = "NAME" }`, `{ command = [...] }` or
/// `{ provider = "...", reference = "..." }`.
fn inline(pointer: &Pointer) -> Value {
    let mut fields = InlineTable::new();
    match pointer {
        Pointer::Env(name) => {
            fields.insert("env", name.as_str().into());
        }
        Pointer::Command(argv) => {
            let argv = argv.iter().map(String::as_str).collect();
            fields.insert("command", Value::Array(argv));
        }
        Pointer::Provider {
            provider,
            reference,
        } => {
            let provider: &str = provider.as_ref();
            fields.insert("provider", provider.into());
            fields.insert("reference", reference.as_str().into());
        }
    }
    Value::InlineTable(fields)
}

/// Removes `table.key`, and the table when it was its last key. False when
/// there was no such entry.
fn remove(doc: &mut DocumentMut, table: &str, key: &str) -> bool {
    let Some(keys) = doc.get(table).and_then(Item::as_table_like) else {
        return false;
    };
    if keys.get(key).is_none() {
        return false;
    }
    let emptied = keys.len() == 1;
    let header = doc
        .get(table)
        .and_then(Item::as_table)
        .filter(|table| !table.is_dotted() && !table.is_implicit())
        .and_then(Table::position)
        .filter(|_| emptied);
    let before = doc.clone();
    match doc.get_mut(table) {
        Some(Item::Value(Value::InlineTable(fields))) if !emptied => remove_inline(fields, key),
        Some(item) => {
            if let Some(keys) = item.as_table_like_mut() {
                keys.remove(key);
            }
        }
        None => {}
    }
    if emptied {
        doc.remove(table);
    }
    keep_text_around(&before, doc, header);
    true
}

/// Removes `key` from a plugin's table written inline; the space before its
/// `}` stays before it.
fn remove_inline(fields: &mut InlineTable, key: &str) {
    let last = fields.iter().last().is_some_and(|(name, _)| name == key);
    let Some(removed) = fields.remove(key) else {
        return;
    };
    if let (true, Some(closing), Some((_, new_last))) =
        (last, removed.decor().suffix(), fields.iter_mut().last())
    {
        new_last.decor_mut().set_suffix(closing.clone());
    }
}

/// After a removal, the text above each line that went and is not the
/// line's own goes before the line that now follows it: all of it above a
/// removed table's header (at `header`), what is above the last blank line
/// above the removed entry's first line, nothing above the entry's other
/// lines.
fn keep_text_around(before: &DocumentMut, doc: &mut DocumentMut, header: Option<isize>) {
    let was = places(before);
    let now: HashSet<Place> = places(doc).into_iter().collect();
    let mut kept = Vec::new();
    let mut entry_seen = false;
    for (at, place) in was.iter().enumerate() {
        if now.contains(place) {
            continue;
        }
        let text = prefix(before, place);
        let text = match place {
            Place::Header(position) if Some(*position) == header => text,
            _ if entry_seen => continue,
            _ => {
                entry_seen = true;
                split_attached(&text).0.to_owned()
            }
        };
        kept.push((following(&was, &now, at), text));
    }
    // Last first: text that comes earlier in the file ends up first.
    for (next, text) in kept.into_iter().rev() {
        put_before(doc, &next, &text);
    }
}

/// Splits the text above a line where its last blank line ends: before is
/// what stays where it was written, after is the comment lines directly
/// above the line, its own.
fn split_attached(text: &str) -> (&str, &str) {
    let mut end = 0;
    let mut start = 0;
    for (at, _) in text.match_indices('\n') {
        if text[start..at].trim().is_empty() {
            end = at + 1;
        }
        start = at + 1;
    }
    text.split_at(end)
}

/// Where a line of the file starts; the text above it (comments and blank
/// lines since the line before) belongs to it in the document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Place {
    /// An entry's line in a body: the root's (`None`) or that of the header
    /// at a position, by its key path from there.
    Line(Option<isize>, Vec<String>),
    /// A table's header, by its position.
    Header(isize),
    /// The end of the file: the text after the last line.
    End,
}

/// Every place a line starts, in the order the file is written, then the end.
fn places(doc: &DocumentMut) -> Vec<Place> {
    let mut found = Vec::new();
    headers(doc.as_table(), &mut found);
    found.sort_by_key(|(position, _)| *position);
    let mut places: Vec<Place> = lines(doc.as_table())
        .into_iter()
        .map(|path| Place::Line(None, path))
        .collect();
    for (position, table) in found {
        places.push(Place::Header(position));
        places.extend(
            lines(table)
                .into_iter()
                .map(|path| Place::Line(Some(position), path)),
        );
    }
    places.push(Place::End);
    places
}

/// The tables written with a header under `table`, at any depth, with their
/// positions.
fn headers<'a>(table: &'a Table, found: &mut Vec<(isize, &'a Table)>) {
    for (_, item) in table.iter() {
        if let Some(sub) = item.as_table() {
            if let Some(position) = sub
                .position()
                .filter(|_| !sub.is_dotted() && !sub.is_implicit())
            {
                found.push((position, sub));
            }
            headers(sub, found);
        }
    }
}

/// The key paths of the entries' lines in a body, in the order they are
/// written (dotted keys included, sub-tables not).
fn lines(body: &Table) -> Vec<Vec<String>> {
    body.get_values()
        .into_iter()
        .map(|(path, _)| path.into_iter().map(|key| key.get().to_owned()).collect())
        .collect()
}

/// The first place after `was[at]` that is still there.
fn following(was: &[Place], now: &HashSet<Place>, at: usize) -> Place {
    was[at + 1..]
        .iter()
        .find(|place| now.contains(place))
        .cloned()
        .unwrap_or(Place::End)
}

/// The text above `place`.
fn prefix(doc: &DocumentMut, place: &Place) -> String {
    let raw = match place {
        Place::Line(body, path) => {
            line_key(doc, *body, path).and_then(|key| key.leaf_decor().prefix())
        }
        Place::Header(position) => {
            find_table(doc.as_table(), *position).and_then(|table| table.decor().prefix())
        }
        Place::End => Some(doc.trailing()),
    };
    raw.and_then(RawString::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Puts `text` above `place`, before the text already there.
fn put_before(doc: &mut DocumentMut, place: &Place, text: &str) {
    if text.is_empty() {
        return;
    }
    let merged = format!("{text}{}", prefix(doc, place));
    match place {
        Place::Line(body, path) => {
            if let Some(mut key) = line_key_mut(doc, *body, path) {
                key.leaf_decor_mut().set_prefix(merged);
            }
        }
        Place::Header(position) => {
            if let Some(table) = table_at(doc.as_table_mut(), *position) {
                table.decor_mut().set_prefix(merged);
            }
        }
        Place::End => doc.set_trailing(merged),
    }
}

/// The table-like that holds a line's last key.
fn line_parent<'a>(
    doc: &'a DocumentMut,
    body: Option<isize>,
    path: &[String],
) -> Option<&'a dyn TableLike> {
    let body = match body {
        None => Some(doc.as_table()),
        Some(position) => find_table(doc.as_table(), position),
    };
    let mut keys: Option<&dyn TableLike> = body.map(|body| body as &dyn TableLike);
    for name in &path[..path.len().saturating_sub(1)] {
        keys = keys
            .and_then(|keys| keys.get(name))
            .and_then(Item::as_table_like);
    }
    keys
}

/// A line's last key, which holds the text above the line.
fn line_key<'a>(doc: &'a DocumentMut, body: Option<isize>, path: &[String]) -> Option<&'a Key> {
    line_parent(doc, body, path)?.key(path.last()?)
}

/// A line's last key, to change the text above the line.
fn line_key_mut<'a>(
    doc: &'a mut DocumentMut,
    body: Option<isize>,
    path: &[String],
) -> Option<KeyMut<'a>> {
    let (leaf, parents) = path.split_last()?;
    let body = match body {
        None => Some(doc.as_table_mut()),
        Some(position) => table_at(doc.as_table_mut(), position),
    };
    let mut keys: Option<&mut dyn TableLike> = body.map(|body| body as &mut dyn TableLike);
    for name in parents {
        keys = keys
            .and_then(|keys| keys.get_mut(name))
            .and_then(Item::as_table_like_mut);
    }
    keys?.key_mut(leaf)
}

/// A line's value.
fn line_value<'a>(doc: &'a DocumentMut, body: Option<isize>, path: &[String]) -> Option<&'a Value> {
    line_parent(doc, body, path)?.get(path.last()?)?.as_value()
}

/// The table whose header is at `position`, at any depth.
fn find_table(table: &Table, position: isize) -> Option<&Table> {
    table
        .iter()
        .filter_map(|(_, item)| item.as_table())
        .find_map(|sub| {
            if sub.position() == Some(position) && !sub.is_dotted() {
                Some(sub)
            } else {
                find_table(sub, position)
            }
        })
}

/// The table whose header is at `position`, at any depth.
fn table_at(table: &mut Table, position: isize) -> Option<&mut Table> {
    table
        .iter_mut()
        .filter_map(|(_, item)| item.as_table_mut())
        .find_map(|sub| {
            if sub.position() == Some(position) && !sub.is_dotted() {
                Some(sub)
            } else {
                table_at(sub, position)
            }
        })
}

/// The file a write replaces: `path`, or the file its links lead to (which
/// need not exist yet).
fn link_target(path: &Path) -> io::Result<PathBuf> {
    let mut target = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let next = std::fs::read_link(&target)?;
                // A relative link is relative to the directory it is in.
                target = match target.parent() {
                    Some(dir) => dir.join(next),
                    None => next,
                };
            }
            Ok(_) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(target),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many links"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use smithagents_core::secrets::{FileState, FileStatus};

    use super::*;
    use crate::test_log::Log;

    const SHAPE_LIT_TOKEN: &str = "lit-plug.token must be { env = ... }, { command = [...] } or { provider = ..., reference = ... }";
    const GROUP_OR_OTHERS: &str = "secrets.toml cannot be used: it is writable by group or others";

    fn k(table: &str, key: &str) -> (String, String) {
        (table.into(), key.into())
    }

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Writes `text` at `path` with mode 0600.
    #[cfg(unix)]
    fn write_private(path: &Path, text: impl AsRef<[u8]>) {
        fs::write(path, text).unwrap();
        chmod(path, 0o600);
    }

    fn entries(file: &SecretsFile) -> &Entries {
        match file.current() {
            FileRead::Read(entries) => entries,
            other => panic!("not read: {other:?}"),
        }
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_three_pointer_forms_are_read() {
        let entries = parse(
            "[github]\ntoken = { command = [\"/opt/homebrew/bin/gh\", \"auth\", \"token\"] }\n\
             [fake-vault]\nconfig = { env = \"FAKE_VAULT_CONFIG\" }\n\
             [jira]\ntoken = { provider = \"fake-vault\", reference = \"team/jira-token\" }\n",
        )
        .unwrap();
        assert_eq!(
            entries[&k("github", "token")],
            Pointer::Command(argv(&["/opt/homebrew/bin/gh", "auth", "token"]))
        );
        assert_eq!(
            entries[&k("fake-vault", "config")],
            Pointer::Env("FAKE_VAULT_CONFIG".into())
        );
        assert_eq!(
            entries[&k("jira", "token")],
            Pointer::Provider {
                provider: "fake-vault".parse().unwrap(),
                reference: "team/jira-token".into()
            }
        );
        assert_eq!(entries.len(), 3);

        // A pointer written as a table of its own, with dotted keys, or a
        // plugin's table written inline, is the same pointer; a key's name
        // is not checked here.
        let entries = parse(
            "fake-vault = { config = { env = \"FV\" } }\n\
             [github.token]\nenv = \"GH\"\n[jira]\nToken_Odd.env = \"JIRA\"\n",
        )
        .unwrap();
        assert_eq!(entries[&k("github", "token")], Pointer::Env("GH".into()));
        assert_eq!(
            entries[&k("jira", "Token_Odd")],
            Pointer::Env("JIRA".into())
        );
        assert_eq!(
            entries[&k("fake-vault", "config")],
            Pointer::Env("FV".into())
        );
        assert_eq!(parse("# nothing yet\n").unwrap(), Entries::new());
    }

    #[test]
    fn each_mistake_has_its_sentence_and_quotes_no_value() {
        for (text, reason) in [
            (
                "[gh]\n\ntoken = \"literal-5ecret\n",
                "it is not valid TOML (line 3)",
            ),
            (
                "[gh]\ntoken = { env = \"A\" }\ntoken = { env = \"literal-5ecret\" }\n",
                "it is not valid TOML (line 3)",
            ),
            (
                "[Not_An_Id]\ntoken = { env = \"X\" }\n",
                "[Not_An_Id] is not a plugin id",
            ),
            (
                "[agent_env_2]\nGH_TOKEN = { env = \"X\" }\n",
                "[agent_env_2] is not a plugin id",
            ),
            (
                "[\"a\\nb\"]\ntoken = { env = \"X\" }\n",
                "[a\\u{a}b] is not a plugin id",
            ),
            (
                "lit-plug = \"literal-5ecret\"\n",
                "lit-plug must be a table of secrets",
            ),
            (
                "[[lit-plug]]\ntoken = { env = \"X\" }\n",
                "lit-plug must be a table of secrets",
            ),
            ("[lit-plug]\ntoken = \"literal-5ecret\"\n", SHAPE_LIT_TOKEN),
            (
                "[lit-plug]\ntoken = { value = \"literal-5ecret\" }\n",
                SHAPE_LIT_TOKEN,
            ),
            (
                "[lit-plug]\ntoken = { env = \"literal-5ecret\", command = [\"x\"] }\n",
                SHAPE_LIT_TOKEN,
            ),
            ("[lit-plug]\ntoken = {}\n", SHAPE_LIT_TOKEN),
            ("[lit-plug]\ntoken = { command = [] }\n", SHAPE_LIT_TOKEN),
            ("[lit-plug]\ntoken = { command = [\"\"] }\n", SHAPE_LIT_TOKEN),
            (
                "[lit-plug]\ntoken = { command = [\"prog\", 3] }\n",
                SHAPE_LIT_TOKEN,
            ),
            (
                "[lit-plug]\ntoken = { command = \"literal-5ecret\" }\n",
                SHAPE_LIT_TOKEN,
            ),
            (
                "[lit-plug]\ntoken = { provider = \"fake-vault\" }\n",
                SHAPE_LIT_TOKEN,
            ),
            (
                "[lit-plug]\ntoken = { env = \"literal-5ecret\" }\n",
                "lit-plug.token: a variable's name is a letter or _, then up to 127 letters, digits or _",
            ),
            (
                "[lit-plug]\ntoken = { env = \"\" }\n",
                "lit-plug.token: a variable's name is a letter or _, then up to 127 letters, digits or _",
            ),
            (
                "[lit-plug]\ntoken = { provider = \"fake-vault\", reference = \"-literal-5ecret\" }\n",
                "lit-plug.token: a reference is 1 to 1024 characters, holds no control character and does not begin with -",
            ),
            (
                "[lit-plug]\ntoken = { provider = \"Literal-5ecret\", reference = \"a\" }\n",
                "lit-plug.token: a provider is named by its plugin id",
            ),
        ] {
            let err = parse(text).unwrap_err().text();
            assert_eq!(err, reason, "{text:?}");
            assert!(
                !err.contains("literal-5ecret") && !err.contains("Literal-5ecret"),
                "{err}"
            );
        }
    }

    const RESERVED: &str = "the name is reserved (SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME)";
    /// Of a key of `[agent_env]`.
    const NOT_A_NAME: &str =
        "this name is not a variable's name (a letter or _, then up to 127 letters, digits or _)";
    /// Of an entry's `env`, which names the variable it points at.
    const NOT_A_POINTED_NAME: &str =
        "a variable's name is a letter or _, then up to 127 letters, digits or _";

    /// `[agent_env]` with `count` variables, `{prefix}N = { env = "X" }`.
    fn agent_env_of(prefix: &str, count: usize) -> String {
        let mut text = "[agent_env]\n".to_string();
        for n in 0..count {
            text.push_str(&format!("{prefix}{n} = {{ env = \"X\" }}\n"));
        }
        text
    }

    #[test]
    fn the_agent_environment_table_is_read_with_its_rules() {
        let entries = parse(
            "[agent_env]\nGH_TOKEN = { provider = \"fake-vault\", reference = \"team/github-token\" }\n\
             NPM_TOKEN = { env = \"WORK_NPM_TOKEN\" }\n\
             [github]\ntoken = { env = \"GH\" }\n",
        )
        .unwrap();
        assert_eq!(
            entries[&k("agent_env", "GH_TOKEN")],
            Pointer::Provider {
                provider: "fake-vault".parse().unwrap(),
                reference: "team/github-token".into()
            }
        );
        assert_eq!(
            entries[&k("agent_env", "NPM_TOKEN")],
            Pointer::Env("WORK_NPM_TOKEN".into())
        );
        assert_eq!(entries[&k("github", "token")], Pointer::Env("GH".into()));
        assert_eq!(entries.len(), 3);
        assert_eq!(AGENT_ENV, "agent_env");

        // Any layout, and names compared byte for byte: `Path` and
        // `ld_preload` are not reserved; `_` and 128 characters are names.
        let long = "A".repeat(128);
        for (text, names) in [
            (
                "agent_env.Path = { env = \"X\" }\nagent_env.ld_preload.env = \"Y\"\n".to_string(),
                vec!["Path", "ld_preload"],
            ),
            (
                format!(
                    "agent_env = {{ _ = {{ command = [\"x\"] }}, {long} = {{ env = \"X\" }} }}\n"
                ),
                vec![long.as_str(), "_"],
            ),
            (
                "[agent_env]\nA = { env = \"X\" }\n[agent_env.SUB]\nenv = \"Y\"\n".to_string(),
                vec!["A", "SUB"],
            ),
            ("[agent_env]\n".to_string(), vec![]),
        ] {
            let entries = parse(&text).unwrap();
            let found: Vec<&str> = entries
                .keys()
                .map(|(table, key)| {
                    assert_eq!(table, AGENT_ENV);
                    key.as_str()
                })
                .collect();
            assert_eq!(found, names, "{text:?}");
        }

        for (text, reason) in [
            (
                "[agent_env]\nPATH = { env = \"X\" }\n".to_string(),
                format!("agent_env.PATH: {RESERVED}"),
            ),
            (
                "[agent_env]\nHOME = { env = \"X\" }\n".to_string(),
                format!("agent_env.HOME: {RESERVED}"),
            ),
            (
                "[agent_env]\nLD_PRELOAD = { env = \"X\" }\n".to_string(),
                format!("agent_env.LD_PRELOAD: {RESERVED}"),
            ),
            (
                "[agent_env]\nDYLD_INSERT_LIBRARIES = { env = \"X\" }\n".to_string(),
                format!("agent_env.DYLD_INSERT_LIBRARIES: {RESERVED}"),
            ),
            (
                "[agent_env]\nSMITHAGENTS_HOME = { env = \"X\" }\n".to_string(),
                format!("agent_env.SMITHAGENTS_HOME: {RESERVED}"),
            ),
            (
                "[agent_env]\n\"1X\" = { env = \"X\" }\n".to_string(),
                format!("agent_env.1X: {NOT_A_NAME}"),
            ),
            (
                "[agent_env]\nGH-TOKEN = { env = \"X\" }\n".to_string(),
                format!("agent_env.GH-TOKEN: {NOT_A_NAME}"),
            ),
            (
                "[agent_env]\n\"\" = { env = \"X\" }\n".to_string(),
                format!("agent_env.: {NOT_A_NAME}"),
            ),
            (
                format!("[agent_env]\n{} = {{ env = \"X\" }}\n", "A".repeat(129)),
                format!("agent_env.{}…: {NOT_A_NAME}", "A".repeat(64)),
            ),
            (
                "[agent_env]\nGH_TOKEN = \"literal-5ecret\"\n".to_string(),
                "agent_env.GH_TOKEN must be { env = ... }, { command = [...] } or { provider = ..., reference = ... }".to_string(),
            ),
            // A good key whose `env` names no variable: the sentence of
            // any entry's, not the key's.
            (
                "[agent_env]\nGH_TOKEN = { env = \"literal-5ecret\" }\n".to_string(),
                format!("agent_env.GH_TOKEN: {NOT_A_POINTED_NAME}"),
            ),
            // The name is checked before the pointer.
            (
                "[agent_env]\nPATH = \"literal-5ecret\"\n".to_string(),
                format!("agent_env.PATH: {RESERVED}"),
            ),
            (
                "[agent_env]\n\"1X\" = \"literal-5ecret\"\n".to_string(),
                format!("agent_env.1X: {NOT_A_NAME}"),
            ),
            (
                "agent_env = \"literal-5ecret\"\n".to_string(),
                "agent_env must be a table of secrets".to_string(),
            ),
        ] {
            let err = parse(&text).unwrap_err().text();
            assert_eq!(err, reason, "{text:?}");
            assert!(!err.contains("literal-5ecret"), "{err}");
        }

        // 64 variables are read; a 65th is refused, before its pointer is
        // looked at.
        assert_eq!(
            TOO_MANY_AGENT_VARIABLES,
            format!("agent_env has more than {MAX_AGENT_VARIABLES} variables")
        );
        assert_eq!(parse(&agent_env_of("V", 64)).unwrap().len(), 64);
        for text in [
            agent_env_of("V", 65),
            format!("{}V64 = \"literal-5ecret\"\n", agent_env_of("V", 64)),
        ] {
            assert_eq!(
                parse(&text).unwrap_err().text(),
                "agent_env has more than 64 variables"
            );
        }
        // A table named agent-env is a plugin's (a plugin id): its keys are
        // the plugin's, under no variable's rule.
        let plugin_s = format!(
            "{}PATH = {{ env = \"X\" }}\n",
            agent_env_of("V", 65).replace("[agent_env]", "[agent-env]")
        );
        let entries = parse(&plugin_s).unwrap();
        assert_eq!(entries.len(), 66);
        assert_eq!(entries[&k("agent-env", "PATH")], Pointer::Env("X".into()));
        assert!(entries.keys().all(|(table, _)| table == "agent-env"));
    }

    #[cfg(unix)]
    #[test]
    fn an_app_edit_of_the_agent_environment_keeps_the_rest_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        let text = "# mine\n[github]   # the CLI\ntoken = { command = [\"gh\", \"auth\", \"token\"] }\n\n# the end\n";
        write_private(&path, text);
        let gh = Pointer::Provider {
            provider: "fake-vault".parse().unwrap(),
            reference: "team/github-token".into(),
        };
        let set = |key, pointer| Edit::Set {
            table: AGENT_ENV,
            key,
            pointer,
        };
        assert!(write_entry(&path, set("GH_TOKEN", &gh)).unwrap());
        let one = format!(
            "{text}\n[agent_env]\nGH_TOKEN = {{ provider = \"fake-vault\", reference = \"team/github-token\" }}\n"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), one);
        assert_eq!(mode(&path), 0o600);
        let npm = Pointer::Env("WORK_NPM_TOKEN".into());
        assert!(write_entry(&path, set("NPM_TOKEN", &npm)).unwrap());
        let two = format!("{one}NPM_TOKEN = {{ env = \"WORK_NPM_TOKEN\" }}\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), two);
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(entries(&file)[&k("agent_env", "GH_TOKEN")], gh);
        assert_eq!(entries(&file)[&k("agent_env", "NPM_TOKEN")], npm);

        // Removing its last key removes the table, as for a plugin's.
        for key in ["GH_TOKEN", "NPM_TOKEN"] {
            let remove = Edit::Remove {
                table: AGENT_ENV,
                key,
            };
            assert!(write_entry(&path, remove).unwrap(), "{key}");
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{text}\n"));

        // An edit that would break the table's rules writes nothing.
        let x = Pointer::Env("X".into());
        write_private(&path, agent_env_of("V", 64));
        for edit in [set("PATH", &x), set("1X", &x), set("V64", &x)] {
            let result = write_entry(&path, edit);
            assert!(matches!(result, Err(WriteError::Io(_))), "{result:?}");
            assert_eq!(fs::read_to_string(&path).unwrap(), agent_env_of("V", 64));
        }
        // Replacing one of the 64 is an edit like any other.
        let y = Pointer::Env("Y".into());
        assert!(write_entry(&path, set("V0", &y)).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            agent_env_of("V", 64).replace("V0 = { env = \"X\" }", "V0 = { env = \"Y\" }")
        );
    }

    /// Tokens pasted as a table (a plugin id by the rule) and as a key.
    const PASTED_TABLE: &str = "fake-5ecret-0000000000000000000";
    const PASTED_KEY: &str = "ghp_fake5ecret0000000000000000000000000000";

    // The log never holds text from the file: of each of the twelve reasons,
    // what the log says names no table and no key, while the sentence of the
    // overview, the check and the 409 names them as the owner wrote them.
    #[cfg(unix)]
    #[test]
    fn the_log_gives_each_reason_s_class_and_never_a_table_or_a_key() {
        let (table, key) = (PASTED_TABLE, PASTED_KEY);
        let at = format!("{table}.{key}");
        // (the file's text, the sentence's reason, the log's, what the
        // sentence names)
        let parsed = [
            (
                format!("[{table}]\n{key} = \n"),
                "it is not valid TOML (line 2)".to_string(),
                "it is not valid TOML (line 2)",
                None,
            ),
            (
                format!("[{key}]\ntoken = {{ env = \"X\" }}\n"),
                format!("[{key}] is not a plugin id"),
                "a table is not a plugin id",
                Some(key),
            ),
            (
                format!("{table} = \"x\"\n"),
                format!("{table} must be a table of secrets"),
                "a table does not hold secrets",
                Some(table),
            ),
            (
                format!("[{table}]\n{key} = \"x\"\n"),
                format!(
                    "{at} must be {{ env = ... }}, {{ command = [...] }} or {{ provider = ..., reference = ... }}"
                ),
                "an entry has the wrong shape",
                Some(key),
            ),
            (
                format!("[{table}]\n{key} = {{ env = \"-\" }}\n"),
                format!(
                    "{at}: a variable's name is a letter or _, then up to 127 letters, digits or _"
                ),
                "an entry's variable name is not valid",
                Some(key),
            ),
            (
                format!("[{table}]\n{key} = {{ provider = \"fake-vault\", reference = \"-x\" }}\n"),
                format!(
                    "{at}: a reference is 1 to 1024 characters, holds no control character and does not begin with -"
                ),
                "an entry's reference is not valid",
                Some(key),
            ),
            (
                format!("[{table}]\n{key} = {{ provider = \"Fake_Vault\", reference = \"x\" }}\n"),
                format!("{at}: a provider is named by its plugin id"),
                "an entry's provider is not a plugin id",
                Some(key),
            ),
            // `[agent_env]`'s keys are variables' names: one pasted there with
            // a `-` is not a name, and one after a reserved prefix is reserved.
            (
                format!("[agent_env]\n{table} = {{ env = \"X\" }}\n"),
                format!("agent_env.{table}: {NOT_A_NAME}"),
                "an agent variable's name is not valid",
                Some(table),
            ),
            (
                format!("[agent_env]\nLD_{key} = {{ env = \"X\" }}\n"),
                format!("agent_env.LD_{key}: {RESERVED}"),
                "an agent variable's name is reserved",
                Some(key),
            ),
            (
                agent_env_of(key, 65),
                "agent_env has more than 64 variables".to_string(),
                "agent_env has more than 64 variables",
                None,
            ),
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        for (text, reason, class, names) in &parsed {
            let found = parse(text).unwrap_err();
            assert_eq!(format!("{found:?}"), format!("Reason({class:?})"));
            let unusable = Unusable::from(found);
            let sentence = format!("secrets.toml cannot be used: {reason}");
            assert_eq!(unusable.sentence(), sentence, "{text:?}");
            assert_eq!(
                unusable.logged(),
                format!("secrets.toml cannot be used: {class}"),
                "{text:?}"
            );
            assert!(
                !unusable.logged().contains("5ecret"),
                "{}",
                unusable.logged()
            );
            if let Some(name) = names {
                assert!(
                    unusable.sentence().contains(name),
                    "{}",
                    unusable.sentence()
                );
            }
            // The overview's file and the route's refusal keep the sentence.
            write_private(&path, text);
            let mut file = SecretsFile::new(path.clone());
            file.refresh();
            assert_eq!(file.current(), &FileRead::Unusable(unusable));
            assert_eq!(file.status().message.as_deref(), Some(sentence.as_str()));
            let set = Edit::Set {
                table: "gh",
                key: "token",
                pointer: &Pointer::Env("GH".into()),
            };
            match write_entry(&path, set) {
                Err(WriteError::Unusable(message)) => assert_eq!(message, sentence),
                other => panic!("{text:?}: {other:?}"),
            }
        }

        // The parser that names no place, and the two the file system gives.
        let texts = |read: &FileRead| match read {
            FileRead::Unusable(unusable) => {
                (unusable.sentence().to_owned(), unusable.logged().to_owned())
            }
            other => panic!("usable: {other:?}"),
        };
        let not_toml = "secrets.toml cannot be used: it is not valid TOML".to_string();
        assert_eq!(
            texts(&FileRead::Unusable(Reason::NotToml(None).into())),
            (not_toml.clone(), not_toml)
        );
        write_private(&path, format!("[{table}]\n{key} = {{ env = \"X\" }}\n"));
        chmod(&path, 0o666);
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        let others = GROUP_OR_OTHERS.to_string();
        assert_eq!(texts(file.current()), (others.clone(), others));
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        let cannot = "secrets.toml cannot be used: it cannot be read".to_string();
        assert_eq!(texts(file.current()), (cannot.clone(), cannot));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_write_cannot_be_used_and_a_missing_one_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");

        let mut file = SecretsFile::new(path.clone());
        assert!(!file.refresh(), "the first read");
        assert_eq!(file.current(), &FileRead::Missing);
        assert_eq!(
            file.status(),
            FileStatus {
                state: FileState::Missing,
                message: None
            }
        );
        assert!(!file.refresh(), "still missing");

        for others in [0o666, 0o646, 0o620] {
            write_private(&path, "[gh]\ntoken = { env = \"GH\" }\n");
            chmod(&path, others);
            let mut file = SecretsFile::new(path.clone());
            assert!(!file.refresh());
            assert_eq!(
                file.status(),
                FileStatus {
                    state: FileState::Unusable,
                    message: Some(GROUP_OR_OTHERS.into())
                },
                "{others:o}"
            );
        }

        chmod(&path, 0o644);
        let mut file = SecretsFile::new(path.clone());
        assert!(!file.refresh());
        assert_eq!(
            file.status(),
            FileStatus {
                state: FileState::Ok,
                message: None
            }
        );
        assert_eq!(entries(&file)[&k("gh", "token")], Pointer::Env("GH".into()));

        // Not UTF-8: not TOML, with the line.
        write_private(&path, b"[gh]\ntoken = { env = \"\xff\" }\n");
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(
            file.current(),
            &FileRead::Unusable(Reason::NotToml(Some(2)).into())
        );

        // Something that is not a file cannot be read.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(
            file.current(),
            &FileRead::Unusable(Reason::CannotBeRead.into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_change_is_read_once_and_a_replacement_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        write_private(&path, "[gh]\ntoken = { env = \"ONE\" }\n");
        let mut file = SecretsFile::new(path.clone());
        assert!(!file.refresh(), "the first read");
        assert!(!file.refresh(), "unchanged");

        // Another size.
        write_private(
            &path,
            "[gh]\ntoken = { env = \"ONE\" }\nother = { env = \"TWO\" }\n",
        );
        assert!(file.refresh());
        assert_eq!(
            entries(&file)[&k("gh", "other")],
            Pointer::Env("TWO".into())
        );
        assert!(!file.refresh(), "read once");

        // Replaced by rename with the same size and modification time: its
        // inode tells.
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let new = dir.path().join("new.toml");
        write_private(
            &new,
            "[gh]\ntoken = { env = \"ONE\" }\nother = { env = \"TWX\" }\n",
        );
        fs::File::options()
            .write(true)
            .open(&new)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(
            fs::metadata(&new).unwrap().len(),
            fs::metadata(&path).unwrap().len()
        );
        fs::rename(&new, &path).unwrap();
        assert!(file.refresh(), "a replacement is seen");
        assert_eq!(
            entries(&file)[&k("gh", "other")],
            Pointer::Env("TWX".into())
        );

        // Edited in place within the clock's resolution, keeping its size:
        // not seen, as the design says.
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(
            &path,
            "[gh]\ntoken = { env = \"ONE\" }\nother = { env = \"TWY\" }\n",
        )
        .unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert!(!file.refresh(), "the same stamp");
        assert_eq!(
            entries(&file)[&k("gh", "other")],
            Pointer::Env("TWX".into())
        );

        // The mode counts at once, both ways.
        chmod(&path, 0o666);
        assert!(file.refresh());
        assert_eq!(
            file.current(),
            &FileRead::Unusable(Reason::OthersCanWrite.into())
        );
        chmod(&path, 0o600);
        assert!(file.refresh());
        assert_eq!(
            entries(&file)[&k("gh", "other")],
            Pointer::Env("TWY".into())
        );

        fs::remove_file(&path).unwrap();
        assert!(file.refresh(), "a deleted file is a change");
        assert_eq!(file.current(), &FileRead::Missing);
        assert!(!file.refresh());
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_keeps_comments_and_other_entries_and_leaves_mode_0600() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        let text = "# mine\n[github]   # the CLI\ntoken = { command = [\"gh\", \"auth\", \"token\"] }\n\n[other-plug]\nkey = { env = \"OTHER\" }  # keep\n";
        write_private(&path, text);

        let set = Edit::Set {
            table: "other-plug",
            key: "new-key",
            pointer: &Pointer::Env("NEW_ONE".into()),
        };
        assert!(write_entry(&path, set).unwrap());
        let after = fs::read_to_string(&path).unwrap();
        for kept in [
            "# mine",
            "# the CLI",
            "token = { command = [\"gh\", \"auth\", \"token\"] }",
            "key = { env = \"OTHER\" }  # keep",
        ] {
            assert!(after.contains(kept), "{kept:?} lost:\n{after}");
        }
        assert!(after.contains("new-key = { env = \"NEW_ONE\" }"), "{after}");
        // Byte for byte, outside the new entry.
        assert_eq!(after, format!("{text}new-key = {{ env = \"NEW_ONE\" }}\n"));
        assert_eq!(mode(&path), 0o600);

        // A changed entry keeps its place, the comment above it and its own.
        let commented = "# mine\n[github]   # the CLI\n# from gh\ntoken = { command = [\"gh\", \"auth\", \"token\"] }  # gh's own\nnext = { env = \"NEXT\" }\n";
        write_private(&path, commented);
        let set = Edit::Set {
            table: "github",
            key: "token",
            pointer: &Pointer::Provider {
                provider: "fake-vault".parse().unwrap(),
                reference: "team/x".into(),
            },
        };
        assert!(write_entry(&path, set).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# mine\n[github]   # the CLI\n# from gh\ntoken = { provider = \"fake-vault\", reference = \"team/x\" }  # gh's own\nnext = { env = \"NEXT\" }\n"
        );
        let set = Edit::Set {
            table: "github",
            key: "token",
            pointer: &Pointer::Command(argv(&["acme-cli", "token"])),
        };
        assert!(write_entry(&path, set).unwrap());
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("token = { command = [\"acme-cli\", \"token\"] }  # gh's own\n"));

        // Removing the last keys of a table removes the table.
        write_private(&path, format!("{text}new-key = {{ env = \"NEW_ONE\" }}\n"));
        for key in ["key", "new-key"] {
            let remove = Edit::Remove {
                table: "other-plug",
                key,
            };
            assert!(write_entry(&path, remove).unwrap(), "{key}");
        }
        let after = fs::read_to_string(&path).unwrap();
        assert_eq!(
            after,
            "# mine\n[github]   # the CLI\ntoken = { command = [\"gh\", \"auth\", \"token\"] }\n\n"
        );

        // Removing what is not there writes nothing.
        chmod(&path, 0o644);
        for (table, key) in [("other-plug", "key"), ("github", "absent")] {
            assert!(!write_entry(&path, Edit::Remove { table, key }).unwrap());
            assert_eq!(fs::read_to_string(&path).unwrap(), after);
            assert_eq!(mode(&path), 0o644, "not written");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_removed_table_leaves_the_text_above_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        write_private(
            &path,
            "# first\n[a-plug]\nkey = { env = \"A\" }\n\n# about b\n[b-plug]\nkey = { env = \"B\" }\n\n[c-plug]\nkey = { env = \"C\" }\n",
        );
        // Only the header's line and the entry's go, as if deleted by hand.
        let remove = |table| Edit::Remove { table, key: "key" };
        assert!(write_entry(&path, remove("b-plug")).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# first\n[a-plug]\nkey = { env = \"A\" }\n\n# about b\n\n[c-plug]\nkey = { env = \"C\" }\n"
        );
        assert!(write_entry(&path, remove("c-plug")).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# first\n[a-plug]\nkey = { env = \"A\" }\n\n# about b\n\n"
        );
        assert!(write_entry(&path, remove("a-plug")).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# first\n\n# about b\n\n"
        );

        // A new table goes after the comments that end the file.
        let set = Edit::Set {
            table: "d-plug",
            key: "key",
            pointer: &Pointer::Env("D".into()),
        };
        assert!(write_entry(&path, set).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# first\n\n# about b\n\n[d-plug]\nkey = { env = \"D\" }\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_new_file_starts_with_its_comment_and_a_link_is_followed() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir(&home).unwrap();
        let path = home.join("secrets.toml");
        let gh = Pointer::Env("GH".into());
        let set = Edit::Set {
            table: "github",
            key: "token",
            pointer: &gh,
        };
        let remove = Edit::Remove {
            table: "github",
            key: "token",
        };

        assert!(!write_entry(&path, remove).unwrap(), "nothing to remove");
        assert!(!path.exists(), "and no file made");
        assert!(write_entry(&path, set).unwrap());
        let created = format!("{HEADER}\n\n[github]\ntoken = {{ env = \"GH\" }}\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), created);
        assert_eq!(mode(&path), 0o600);
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(entries(&file)[&k("github", "token")], gh);

        // Its last entry removed, the comment stays; set again, it is as new.
        assert!(write_entry(&path, remove).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{HEADER}\n\n"));
        assert!(write_entry(&path, set).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), created);

        // secrets.toml a link, relative, to a file elsewhere.
        fs::remove_file(&path).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let real = elsewhere.join("real.toml");
        write_private(&real, "[other-plug]\nkey = { env = \"OTHER\" }\n");
        symlink("../elsewhere/real.toml", &path).unwrap();
        assert!(write_entry(&path, set).unwrap());
        assert!(fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            fs::read_to_string(&real).unwrap(),
            "[other-plug]\nkey = { env = \"OTHER\" }\n\n[github]\ntoken = { env = \"GH\" }\n"
        );
        assert_eq!(mode(&real), 0o600);
        assert_eq!(names(&home), ["secrets.toml"]);
        assert_eq!(names(&elsewhere), ["real.toml"], "no temporary file left");

        // A link to nothing yet: the file it names is made, and it stays a link.
        fs::remove_file(&real).unwrap();
        assert!(write_entry(&path, set).unwrap());
        assert!(fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), created);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_used_is_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        let text = "[gh]\ntoken = { env = \"A\" }\n";
        let set = Edit::Set {
            table: "gh",
            key: "other",
            pointer: &Pointer::Env("B".into()),
        };

        write_private(&path, text);
        chmod(&path, 0o644);
        assert!(write_entry(&path, set).unwrap(), "0644 is fine");
        assert_eq!(mode(&path), 0o600, "and is left 0600");

        for (bytes, mode_bits, sentence) in [
            (text, 0o664, GROUP_OR_OTHERS),
            (
                "[gh]\n\ntoken = \"oops\n",
                0o600,
                "secrets.toml cannot be used: it is not valid TOML (line 3)",
            ),
            (
                "[gh]\ntoken = { env = \"bad-name\" }\n",
                0o600,
                "secrets.toml cannot be used: gh.token: a variable's name is a letter or _, then up to 127 letters, digits or _",
            ),
        ] {
            write_private(&path, bytes);
            chmod(&path, mode_bits);
            for edit in [
                set,
                Edit::Remove {
                    table: "gh",
                    key: "token",
                },
            ] {
                match write_entry(&path, edit) {
                    Err(WriteError::Unusable(message)) => assert_eq!(message, sentence),
                    other => panic!("{other:?}"),
                }
                assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
                assert_eq!(mode(&path), mode_bits);
            }
        }
        assert_eq!(names(dir.path()), ["secrets.toml"]);

        // Nor is a usable file written into one that is not.
        write_private(&path, text);
        let bad_name = Pointer::Env("bad-name".into());
        for edit in [
            Edit::Set {
                table: "Not_An_Id",
                key: "token",
                pointer: &bad_name,
            },
            Edit::Set {
                table: "gh",
                key: "token",
                pointer: &bad_name,
            },
        ] {
            let result = write_entry(&path, edit);
            assert!(matches!(result, Err(WriteError::Io(_))), "{result:?}");
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        assert_eq!(names(dir.path()), ["secrets.toml"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_leaves_the_file_whole_and_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir(&home).unwrap();
        let path = home.join("secrets.toml");
        let text = "[gh]\ntoken = { env = \"A\" }\n";
        let set = Edit::Set {
            table: "gh",
            key: "other",
            pointer: &Pointer::Env("B".into()),
        };

        // A file of the owner's named as a temporary file is the owner's:
        // the edit's own temporary file has another name, and none is left.
        write_private(&path, text);
        let tmp = home.join("secrets.toml.tmp");
        fs::write(&tmp, "the owner's own").unwrap();
        chmod(&tmp, 0o644);
        assert!(write_entry(&path, set).unwrap());
        assert_eq!(names(&home), ["secrets.toml", "secrets.toml.tmp"]);
        assert_eq!(fs::read_to_string(&tmp).unwrap(), "the owner's own");
        assert_eq!(mode(&tmp), 0o644);
        assert_eq!(mode(&path), 0o600);
        fs::remove_file(&tmp).unwrap();

        // A directory that cannot be written to (root writes anyway).
        if rustix::process::geteuid().is_root() {
            return;
        }
        write_private(&path, text);
        chmod(&home, 0o500);
        let result = write_entry(&path, set);
        chmod(&home, 0o700);
        assert!(matches!(result, Err(WriteError::Io(_))), "{result:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert_eq!(names(&home), ["secrets.toml"]);
    }

    /// Removes this thread's hook when dropped, also when an assertion fails
    /// first.
    struct Unhook;

    impl Drop for Unhook {
        fn drop(&mut self) {
            AT.with(|slot| slot.borrow_mut().take());
        }
    }

    /// Runs `hook` at each [`Moment`] on this test's thread until the guard
    /// is dropped.
    fn hook(hook: impl FnMut(Moment) + 'static) -> Unhook {
        AT.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
        Unhook
    }

    /// Replaces the file at `path` with `text` (mode 0600), as an editor that
    /// saves to a new file and renames it does.
    #[cfg(unix)]
    fn save_by_rename(path: &Path, text: &str) {
        let new = path.with_extension("new");
        write_private(&new, text);
        fs::rename(&new, path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_changes_while_it_is_read_is_read_again() {
        use std::cell::Cell;
        use std::rc::Rc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        // What a save in place shows when it is read half-written: the
        // first table, and the second not yet.
        write_private(&path, "[gh]\ntoken = { env = \"A\" }\n");
        let whole = "[gh]\ntoken = { env = \"A\" }\n[jira]\ntoken = { env = \"J\" }\n";
        let looks = Rc::new(Cell::new(0));
        let _hook = hook({
            let (looks, path) = (looks.clone(), path.clone());
            move |moment| {
                assert_eq!(moment, Moment::Read);
                looks.set(looks.get() + 1);
                if looks.get() == 1 {
                    fs::write(&path, whole).unwrap();
                }
            }
        });
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(
            entries(&file).get(&k("jira", "token")),
            Some(&Pointer::Env("J".into())),
            "the rest of the save is read"
        );
        assert_eq!(looks.get(), 2, "read twice, the second time unchanged");
        assert!(!file.refresh(), "and the stamp kept is the second read's");
        drop(_hook);

        // A file that moves at every look is read three times at most, and
        // the last read is used.
        fs::write(&path, "[gh]\ntoken = { env = \"V\" }\n").unwrap();
        let looks = Rc::new(Cell::new(0));
        let _hook = hook({
            let (looks, path) = (looks.clone(), path.clone());
            move |_| {
                looks.set(looks.get() + 1);
                let name = format!("V{}", "x".repeat(looks.get()));
                fs::write(&path, format!("[gh]\ntoken = {{ env = \"{name}\" }}\n")).unwrap();
            }
        });
        assert!(file.refresh());
        assert_eq!(looks.get(), 2);
        assert_eq!(
            entries(&file)[&k("gh", "token")],
            Pointer::Env("Vxx".into())
        );
        drop(_hook);
        assert!(!file.refresh());
    }

    #[cfg(unix)]
    #[test]
    fn an_owner_s_save_during_an_edit_is_read_again_and_kept() {
        use std::cell::Cell;
        use std::rc::Rc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        write_private(&path, "[gh]\ntoken = { env = \"A\" }\n");
        let owner = "[gh]\ntoken = { env = \"A\" }\nowner = { env = \"OWNER\" }\n";
        let b = Pointer::Env("B".into());
        let set = Edit::Set {
            table: "gh",
            key: "other",
            pointer: &b,
        };

        // Saved between the edit's read and its write: read once more, and
        // the owner's entry is kept beside the edit's.
        let looks = Rc::new(Cell::new(0));
        let _hook = hook({
            let (looks, path) = (looks.clone(), path.clone());
            move |moment| {
                assert_eq!(moment, Moment::Edited);
                looks.set(looks.get() + 1);
                if looks.get() == 1 {
                    save_by_rename(&path, owner);
                }
            }
        });
        assert!(write_entry(&path, set).unwrap());
        assert_eq!(looks.get(), 2);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{owner}other = {{ env = \"B\" }}\n")
        );
        assert_eq!(names(dir.path()), ["secrets.toml"]);
        drop(_hook);

        // Saved again before the second write: nothing is written, and the
        // owner's last save is the file.
        let saves = Rc::new(Cell::new(0));
        let _hook = hook({
            let (saves, path) = (saves.clone(), path.clone());
            move |_| {
                saves.set(saves.get() + 1);
                let text = format!("[gh]\ntoken = {{ env = \"SAVE{}\" }}\n", saves.get());
                save_by_rename(&path, &text);
            }
        });
        match write_entry(&path, set) {
            Err(WriteError::Io(e)) => assert_eq!(e.kind(), io::ErrorKind::ResourceBusy),
            other => panic!("{other:?}"),
        }
        assert_eq!(saves.get(), 2);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[gh]\ntoken = { env = \"SAVE2\" }\n"
        );
        assert_eq!(names(dir.path()), ["secrets.toml"]);
    }

    // No file reaches these (see `apply`): the document and the entries are
    // given here as no read would give them.
    #[cfg(unix)]
    #[test]
    fn an_edit_whose_result_is_not_the_entries_asked_for_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        let text = "[gh]\ntoken = { env = \"A\" }\n";
        write_private(&path, text);
        let stamp = Opened::open(&path).stamp();
        let b = Pointer::Env("B".into());
        let refused = |doc: &str, entries: Entries, edit: Edit<'_>| {
            let doc: DocumentMut = doc.parse().unwrap();
            match apply(&path, stamp, doc, entries, false, edit) {
                Err(WriteError::Io(e)) => assert_eq!(e.kind(), io::ErrorKind::InvalidInput),
                other => panic!("{other:?}"),
            }
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert_eq!(names(dir.path()), ["secrets.toml"]);
        };
        let set = |table, key| Edit::Set {
            table,
            key,
            pointer: &b,
        };

        // The result would hold an entry that was not read: another entry
        // than the one asked for changed.
        refused(text, Entries::new(), set("gh", "other"));
        // The edit cannot find its place (a table written as a value), and
        // does nothing.
        refused("gh = 1\n", Entries::new(), set("gh", "token"));
        // A removal the document cannot make: the entry is not in it.
        let read = Entries::from([(k("gh", "token"), Pointer::Env("A".into()))]);
        refused(
            "[gh]\nother = { env = \"O\" }\n",
            read,
            Edit::Remove {
                table: "gh",
                key: "token",
            },
        );
    }

    #[cfg(unix)]
    #[test]
    fn nothing_read_or_written_is_logged_or_printed() {
        let (log, _logging) = Log::capture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        let pasted = "[gh]\ntoken = { command = [\"gh\", \"--token\", \"pasted-5ecret\"] }\n";
        write_private(&path, pasted);

        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(
            entries(&file)[&k("gh", "token")],
            Pointer::Command(argv(&["gh", "--token", "pasted-5ecret"]))
        );
        let set = Edit::Set {
            table: "gh",
            key: "other",
            pointer: &Pointer::Command(argv(&["acme-cli", "--token", "set-5ecret"])),
        };
        assert!(write_entry(&path, set).unwrap());
        assert!(file.refresh());
        let printed = format!("{file:?} {:?} {set:?}", file.status());
        assert!(!printed.contains("5ecret"), "{printed}");

        // A file that cannot be used, holding a value where a pointer belongs.
        write_private(&path, "[gh]\ntoken = \"pasted-5ecret\"\n");
        assert!(file.refresh());
        let refused = write_entry(&path, set);
        let printed = format!("{file:?} {:?} {refused:?}", file.status());
        assert!(!printed.contains("5ecret"), "{printed}");
        assert!(printed.contains("gh.token must be"), "{printed}");

        assert_eq!(log.lines("5ecret"), Vec::<String>::new());
    }

    /// Writes `before`, applies `edit`, and checks every byte written.
    #[cfg(unix)]
    fn edits_to(before: &str, edit: Edit<'_>, after: &str) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        write_private(&path, before);
        assert!(write_entry(&path, edit).unwrap(), "{before:?} {edit:?}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            after,
            "{before:?} {edit:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_waiting_for_a_writer() {
        use std::os::unix::fs::{symlink, FileTypeExt, OpenOptionsExt};
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("secrets.toml");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let link = dir.path().join("linked.toml");
        symlink(&fifo, &link).unwrap();

        for path in [fifo.clone(), link] {
            let (sent, answer) = std::sync::mpsc::channel();
            let asked = path.clone();
            std::thread::spawn(move || {
                let mut file = SecretsFile::new(asked.clone());
                file.refresh();
                let gh = Pointer::Env("GH".into());
                let set = Edit::Set {
                    table: "gh",
                    key: "token",
                    pointer: &gh,
                };
                let written = format!("{:?}", write_entry(&asked, set));
                let _ = sent.send((file.current().clone(), written));
            });
            let answer = answer.recv_timeout(Duration::from_secs(10));
            if answer.is_err() {
                // Let a blocked `refresh` go, so the test fails instead of
                // waiting. If the bug came back, `write_entry`'s own open
                // would then block that thread until the test binary exits
                // (it does not keep the binary running).
                let _ = fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
                    .open(&fifo);
            }
            let (read, written) = answer.expect("opening a FIFO waited for a writer");
            assert_eq!(
                read,
                FileRead::Unusable(Reason::CannotBeRead.into()),
                "{path:?}"
            );
            assert_eq!(
                written,
                "Err(Unusable(\"secrets.toml cannot be used: it cannot be read\"))"
            );
        }
        assert!(
            fs::symlink_metadata(&fifo).unwrap().file_type().is_fifo(),
            "not written over"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_larger_than_1_mib_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        let entry = "[gh]\ntoken = { env = \"A\" }\n";
        // Exactly 1 MiB, a comment making up the size.
        let text = format!("{entry}#{}\n", " ".repeat(1024 * 1024 - entry.len() - 2));
        assert_eq!(text.len(), 1024 * 1024);
        write_private(&path, &text);
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(entries(&file)[&k("gh", "token")], Pointer::Env("A".into()));

        // One byte more, and a sparse file of 16 MiB.
        for len in [1024 * 1024 + 1, 16 * 1024 * 1024] {
            write_private(&path, entry);
            fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(len)
                .unwrap();
            assert!(file.refresh());
            let sentence = "secrets.toml cannot be used: it cannot be read";
            assert_eq!(
                file.current(),
                &FileRead::Unusable(Reason::CannotBeRead.into()),
                "{len}"
            );
            let set = Edit::Set {
                table: "gh",
                key: "other",
                pointer: &Pointer::Env("B".into()),
            };
            match write_entry(&path, set) {
                Err(WriteError::Unusable(message)) => assert_eq!(message, sentence),
                other => panic!("{other:?}"),
            }
            assert_eq!(fs::metadata(&path).unwrap().len(), len, "not written over");
        }
    }

    #[test]
    fn a_name_in_a_sentence_is_short_and_escaped() {
        let long = "k".repeat(5000);
        let err = parse(&format!("[lit-plug]\n\"{long}\" = \"literal-5ecret\"\n"))
            .unwrap_err()
            .text();
        assert_eq!(
            err,
            format!(
                "lit-plug.{}… must be {{ env = ... }}, {{ command = [...] }} or {{ provider = ..., reference = ... }}",
                "k".repeat(64)
            )
        );
        assert!(err.chars().count() < 200, "{}", err.len());
        let exactly = "k".repeat(64);
        let err = parse(&format!("[lit-plug]\n{exactly} = 1\n"))
            .unwrap_err()
            .text();
        assert!(
            err.starts_with(&format!("lit-plug.{exactly} must be")),
            "{err}"
        );

        // Controls, format characters (a bidi override) and separators.
        let err = parse("[\"a\\u202Eb\\u2028c\\u2029d\\u0007é\"]\nt = { env = \"X\" }\n")
            .unwrap_err()
            .text();
        assert_eq!(
            err,
            "[a\\u{202e}b\\u{2028}c\\u{2029}d\\u{7}é] is not a plugin id"
        );
        let err = parse("[lit-plug]\n\"zero\\u200Bwidth\\uFEFF\" = 1\n")
            .unwrap_err()
            .text();
        assert!(
            err.starts_with("lit-plug.zero\\u{200b}width\\u{feff} must be"),
            "{err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn removing_an_entry_keeps_the_text_that_is_not_its_own() {
        for (before, table, key, after) in [
            // The file's first line and a blank line, then a root entry
            // with dotted keys.
            (
                format!("{HEADER}\n\nfake-vault.config = {{ env = \"FV\" }}\n\n[github]\ntoken = {{ env = \"GH\" }}\n"),
                "fake-vault",
                "config",
                format!("{HEADER}\n\n\n[github]\ntoken = {{ env = \"GH\" }}\n"),
            ),
            // The same written inline.
            (
                format!("{HEADER}\n\nfake-vault = {{ config = {{ env = \"FV\" }} }}\n\n[github]\ntoken = {{ env = \"GH\" }}\n"),
                "fake-vault",
                "config",
                format!("{HEADER}\n\n\n[github]\ntoken = {{ env = \"GH\" }}\n"),
            ),
            // A root entry, the file's only one.
            (
                format!("{HEADER}\n\nfake-vault.config = {{ env = \"FV\" }}\n"),
                "fake-vault",
                "config",
                format!("{HEADER}\n\n"),
            ),
            // A paragraph, a blank line, the entry's own comment, then the
            // first key of a table: only the entry's own comment goes.
            (
                "[github]\n# about these\n# secrets\n\n# the token's own\ntoken = { env = \"A\" }\nother = { env = \"B\" }\n".into(),
                "github",
                "token",
                "[github]\n# about these\n# secrets\n\nother = { env = \"B\" }\n".into(),
            ),
            // The last key of a table, before another table.
            (
                "[github]\na = { env = \"A\" }\n# about b\n\nb = { env = \"B\" }\n[next]\nk = { env = \"K\" }\n".into(),
                "github",
                "b",
                "[github]\na = { env = \"A\" }\n# about b\n\n[next]\nk = { env = \"K\" }\n".into(),
            ),
            // A table removed with its last entry: the text above its header
            // and above the entry stay, in their order.
            (
                "# top\n\n[github]\n# para\n\n# own\ntoken = { env = \"A\" }\n\n[next]\nk = { env = \"K\" }\n".into(),
                "github",
                "token",
                "# top\n\n# para\n\n\n[next]\nk = { env = \"K\" }\n".into(),
            ),
        ] {
            edits_to(&before, Edit::Remove { table, key }, &after);
        }
    }

    #[cfg(unix)]
    #[test]
    fn every_layout_keeps_every_byte_outside_the_edited_entry() {
        let x = Pointer::Env("X".into());
        let set = |table, key| Edit::Set {
            table,
            key,
            pointer: &x,
        };
        let remove = |table, key| Edit::Remove { table, key };

        // Dotted keys in a table.
        let dotted = "# head\n\n[gh]\n# t\ntoken.env = \"A\"  # a\nother.env = \"B\"\n\n[next]\nk = { env = \"K\" }\n";
        edits_to(
            dotted,
            set("gh", "token"),
            "# head\n\n[gh]\n# t\ntoken = { env = \"X\" }  # a\nother.env = \"B\"\n\n[next]\nk = { env = \"K\" }\n",
        );
        edits_to(
            dotted,
            remove("gh", "token"),
            "# head\n\n[gh]\nother.env = \"B\"\n\n[next]\nk = { env = \"K\" }\n",
        );
        edits_to(
            dotted,
            set("gh", "new"),
            "# head\n\n[gh]\n# t\ntoken.env = \"A\"  # a\nother.env = \"B\"\nnew = { env = \"X\" }\n\n[next]\nk = { env = \"K\" }\n",
        );

        // A plugin's table with dotted keys at the root.
        let root_dotted = "# head\n\nfake-vault.config = { env = \"FV\" }\nfake-vault.other = { env = \"O\" }\n\n[gh]\nt = { env = \"A\" }\n";
        edits_to(
            root_dotted,
            set("fake-vault", "new"),
            "# head\n\nfake-vault.config = { env = \"FV\" }\nfake-vault.other = { env = \"O\" }\nfake-vault.new = { env = \"X\" }\n\n[gh]\nt = { env = \"A\" }\n",
        );
        edits_to(
            root_dotted,
            remove("fake-vault", "config"),
            "# head\n\nfake-vault.other = { env = \"O\" }\n\n[gh]\nt = { env = \"A\" }\n",
        );

        // A plugin's table written inline at the root.
        let inline = "# head\n\nfake-vault = { config = { env = \"FV\" }, other = { env = \"O\" } }  # both\n\n[gh]\nt = { env = \"A\" }\n";
        edits_to(
            inline,
            set("fake-vault", "new"),
            "# head\n\nfake-vault = { config = { env = \"FV\" }, other = { env = \"O\" }, new = { env = \"X\" } }  # both\n\n[gh]\nt = { env = \"A\" }\n",
        );
        edits_to(
            inline,
            set("fake-vault", "other"),
            "# head\n\nfake-vault = { config = { env = \"FV\" }, other = { env = \"X\" } }  # both\n\n[gh]\nt = { env = \"A\" }\n",
        );
        edits_to(
            inline,
            remove("fake-vault", "other"),
            "# head\n\nfake-vault = { config = { env = \"FV\" } }  # both\n\n[gh]\nt = { env = \"A\" }\n",
        );
        edits_to(
            inline,
            remove("fake-vault", "config"),
            "# head\n\nfake-vault = { other = { env = \"O\" } }  # both\n\n[gh]\nt = { env = \"A\" }\n",
        );

        // Quoted keys and a quoted table name.
        let quoted = "[\"gh\"]\n\"a b\" = { env = \"A\" }\n'lit' = { env = \"B\" }  # lit\n";
        edits_to(
            quoted,
            set("gh", "lit"),
            "[\"gh\"]\n\"a b\" = { env = \"A\" }\n'lit' = { env = \"X\" }  # lit\n",
        );
        edits_to(
            quoted,
            remove("gh", "a b"),
            "[\"gh\"]\n'lit' = { env = \"B\" }  # lit\n",
        );
        edits_to(
            quoted,
            set("gh", "c d"),
            "[\"gh\"]\n\"a b\" = { env = \"A\" }\n'lit' = { env = \"B\" }  # lit\n\"c d\" = { env = \"X\" }\n",
        );

        // CRLF throughout stays CRLF throughout.
        let crlf = "# head\r\n\r\n[gh]\r\na = { env = \"A\" }  # c\r\nb = { env = \"B\" }\r\n\r\n[other]\r\nk = { env = \"K\" }\r\n";
        edits_to(
            crlf,
            set("gh", "c"),
            "# head\r\n\r\n[gh]\r\na = { env = \"A\" }  # c\r\nb = { env = \"B\" }\r\nc = { env = \"X\" }\r\n\r\n[other]\r\nk = { env = \"K\" }\r\n",
        );
        edits_to(
            crlf,
            remove("gh", "a"),
            "# head\r\n\r\n[gh]\r\nb = { env = \"B\" }\r\n\r\n[other]\r\nk = { env = \"K\" }\r\n",
        );
        edits_to(
            crlf,
            set("new-plug", "k"),
            "# head\r\n\r\n[gh]\r\na = { env = \"A\" }  # c\r\nb = { env = \"B\" }\r\n\r\n[other]\r\nk = { env = \"K\" }\r\n\r\n[new-plug]\r\nk = { env = \"X\" }\r\n",
        );

        // A file without a final newline gains one after its last entry;
        // a comment that ends it is left as it is.
        let unended = "[gh]\na = { env = \"A\" }\nb = { env = \"B\" }";
        edits_to(
            unended,
            set("gh", "c"),
            "[gh]\na = { env = \"A\" }\nb = { env = \"B\" }\nc = { env = \"X\" }\n",
        );
        edits_to(unended, remove("gh", "a"), "[gh]\nb = { env = \"B\" }\n");
        edits_to(
            "[gh]\na = { env = \"A\" }\n# end",
            set("gh", "c"),
            "[gh]\na = { env = \"A\" }\nc = { env = \"X\" }\n# end",
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_pointer_written_as_a_sub_table_keeps_its_comments_when_set() {
        let y = Pointer::Env("Y".into());
        // Under a table of its own: the entry's own comment goes with it;
        // the blank line above it stays where it was written.
        edits_to(
            "[github]\nx = { env = \"X\" }\n\n# about token\n[github.token]\nenv = \"GH\"\n\n[other]\nk = { env = \"K\" }\n",
            Edit::Set {
                table: "github",
                key: "token",
                pointer: &y,
            },
            "[github]\nx = { env = \"X\" }\n# about token\ntoken = { env = \"Y\" }\n\n\n[other]\nk = { env = \"K\" }\n",
        );
        // A table written only through its sub-table gets a header where
        // the sub-table's was, below the text that is not the entry's.
        let only_sub = "# head\n\n# about token\n[github.token]\nenv = \"GH\"\n\n[other]\nk = { env = \"K\" }\n";
        edits_to(
            only_sub,
            Edit::Set {
                table: "github",
                key: "token",
                pointer: &y,
            },
            "# head\n\n[github]\n# about token\ntoken = { env = \"Y\" }\n\n[other]\nk = { env = \"K\" }\n",
        );
        edits_to(
            only_sub,
            Edit::Set {
                table: "github",
                key: "other",
                pointer: &y,
            },
            "# head\n\n[github]\nother = { env = \"Y\" }\n# about token\n[github.token]\nenv = \"GH\"\n\n[other]\nk = { env = \"K\" }\n",
        );
        edits_to(
            only_sub,
            Edit::Remove {
                table: "github",
                key: "token",
            },
            "# head\n\n\n[other]\nk = { env = \"K\" }\n",
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_sub_table_under_a_dotted_table_keeps_the_text_above_its_header() {
        // A plugin's table written with dotted keys at the root, and one of
        // its entries as a sub-table with a header.
        let layout = "fake-vault.config = { env = \"FV\" }\n\n# a paragraph\n\n# about other\n[fake-vault.other]\nenv = \"O\"\n\n[gh]\nt = { env = \"A\" }\n";
        let x = Pointer::Env("X".into());
        edits_to(
            layout,
            Edit::Set {
                table: "fake-vault",
                key: "new",
                pointer: &x,
            },
            "fake-vault.config = { env = \"FV\" }\nfake-vault.new = { env = \"X\" }\n\n# a paragraph\n\n# about other\n[fake-vault.other]\nenv = \"O\"\n\n[gh]\nt = { env = \"A\" }\n",
        );
        edits_to(
            layout,
            Edit::Set {
                table: "fake-vault",
                key: "other",
                pointer: &x,
            },
            "fake-vault.config = { env = \"FV\" }\n# about other\nfake-vault.other = { env = \"X\" }\n\n# a paragraph\n\n\n[gh]\nt = { env = \"A\" }\n",
        );
        edits_to(
            layout,
            Edit::Remove {
                table: "fake-vault",
                key: "config",
            },
            "\n# a paragraph\n\n# about other\n[fake-vault.other]\nenv = \"O\"\n\n[gh]\nt = { env = \"A\" }\n",
        );
        edits_to(
            layout,
            Edit::Remove {
                table: "fake-vault",
                key: "other",
            },
            "fake-vault.config = { env = \"FV\" }\n\n# a paragraph\n\n\n[gh]\nt = { env = \"A\" }\n",
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_write_larger_than_1_mib_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        let entry = "[gh]\ntoken = { env = \"A\" }\n";
        let added = "other = { env = \"B\" }\n";
        let set = Edit::Set {
            table: "gh",
            key: "other",
            pointer: &Pointer::Env("B".into()),
        };
        // A comment at the end makes up the size: the new line goes above it.
        let padded = |len: usize| format!("{entry}#{}\n", " ".repeat(len - entry.len() - 2));
        let max = 1024 * 1024;

        // The edit makes exactly 1 MiB: written, and read back.
        let before = padded(max - added.len());
        write_private(&path, &before);
        assert!(write_entry(&path, set).unwrap());
        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written.len(), max);
        assert_eq!(written, format!("{entry}{added}{}", &before[entry.len()..]));
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(entries(&file)[&k("gh", "other")], Pointer::Env("B".into()));

        // One byte more: refused, and the file is as it was.
        let before = padded(max - added.len() + 1);
        write_private(&path, &before);
        match write_entry(&path, set) {
            Err(WriteError::Io(e)) => {
                assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
                assert_eq!(
                    e.to_string(),
                    "the edit would make secrets.toml larger than 1 MiB"
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert_eq!(names(dir.path()), ["secrets.toml"]);
    }

    #[cfg(unix)]
    #[test]
    fn more_layouts_keep_every_byte_outside_the_edited_entry() {
        // A middle key of a table, with a paragraph and its own comment above.
        edits_to(
            "[gh]\na = { env = \"A\" }\n\n# a paragraph\n\n# about b\nb = { env = \"B\" }  # b's\nc = { env = \"C\" }\n",
            Edit::Remove {
                table: "gh",
                key: "b",
            },
            "[gh]\na = { env = \"A\" }\n\n# a paragraph\n\nc = { env = \"C\" }\n",
        );
        // A sub-table under a table with its own header.
        edits_to(
            "[github]\nx = { env = \"X\" }\n\n# a paragraph\n\n# about token\n[github.token]\nenv = \"GH\"\n\n[other]\nk = { env = \"K\" }\n",
            Edit::Remove {
                table: "github",
                key: "token",
            },
            "[github]\nx = { env = \"X\" }\n\n# a paragraph\n\n\n[other]\nk = { env = \"K\" }\n",
        );
        // An existing empty file starts as a new file does: its first line
        // is the comment, then a blank line.
        edits_to(
            "",
            Edit::Set {
                table: "github",
                key: "token",
                pointer: &Pointer::Env("GH".into()),
            },
            &format!("{HEADER}\n\n[github]\ntoken = {{ env = \"GH\" }}\n"),
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        write_private(&path, "");
        let remove = Edit::Remove {
            table: "github",
            key: "token",
        };
        assert!(!write_entry(&path, remove).unwrap(), "nothing to remove");
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
    }

    /// `dir/secrets.toml` holding `text`, mode 0600.
    fn private_file(dir: &Path, text: &str) -> PathBuf {
        let path = dir.join("secrets.toml");
        write_private(&path, text);
        path
    }

    /// The `[container_git].user` a file holding `text` is read with.
    fn git_user_of(text: &str) -> Option<String> {
        let tmp = tempfile::tempdir().unwrap();
        let mut file = SecretsFile::new(private_file(tmp.path(), text));
        file.refresh();
        file.git_user().map(str::to_owned)
    }

    #[test]
    fn the_container_git_table_is_read_with_its_rules() {
        let entries =
            parse("[container_git]\ntoken = { env = \"SA_PUSH_TOKEN\" }\nuser = \"octo-bot\"\n")
                .unwrap();
        assert_eq!(
            entries.get(&(CONTAINER_GIT.to_owned(), "token".to_owned())),
            Some(&Pointer::Env("SA_PUSH_TOKEN".into()))
        );
        assert_eq!(entries.len(), 1, "user is no pointer: it is not an entry");
        assert_eq!(
            git_user_of("[container_git]\ntoken = { env = \"T\" }\nuser = \"octo-bot\"\n"),
            Some("octo-bot".into())
        );
        assert_eq!(
            git_user_of("[container_git]\ntoken = { env = \"T\" }\n"),
            None
        );
        assert_eq!(git_user_of("[container_git]\nuser = \"x\nbad"), None);
        for (text, reason) in [
            (
                "[container_git]\nother = { env = \"T\" }\n",
                "container_git.other: the table holds only token, user and host",
            ),
            (
                "[container_git]\nuser = \"\"\n",
                "container_git.user must be 1 to 128 characters, none of them a control character",
            ),
            (
                "[container_git]\nuser = \"a\\u0007b\"\n",
                "container_git.user must be 1 to 128 characters, none of them a control character",
            ),
            (
                "[container_git]\nuser = { env = \"U\" }\n",
                "container_git.user must be 1 to 128 characters, none of them a control character",
            ),
            (
                "[container_git]\ntoken = \"pasted-value-9f\"\n",
                "container_git.token must be { env = ... }, { command = [...] } or { provider = ..., reference = ... }",
            ),
        ] {
            let why = parse(text).unwrap_err();
            assert_eq!(why.text(), reason);
            assert!(
                !format!("{why:?}").contains("pasted-value-9f")
                    && !why.class().contains("pasted-value-9f")
            );
        }
        let long = format!("[container_git]\nuser = \"{}\"\n", "u".repeat(129));
        assert!(parse(&long).is_err());
        let longest = format!("[container_git]\nuser = \"{}\"\n", "u".repeat(128));
        assert!(parse(&longest).is_ok());
        // Its two reasons log a class that names no key.
        assert_eq!(
            parse("[container_git]\nsecret-key = { env = \"T\" }\n")
                .unwrap_err()
                .class(),
            "a key of container_git is not known"
        );
        assert_eq!(
            parse("[container_git]\nuser = \"\"\n").unwrap_err().class(),
            "the container git user is not valid"
        );
    }

    /// The `[container_git].host` a file holding `text` is read with.
    fn git_host_of(text: &str) -> Option<String> {
        let tmp = tempfile::tempdir().unwrap();
        let mut file = SecretsFile::new(private_file(tmp.path(), text));
        file.refresh();
        file.git_host().map(str::to_owned)
    }

    #[test]
    fn the_container_git_host_is_read_defaulted_and_refused_when_bad() {
        let token = "token = { env = \"T\" }\n";
        assert_eq!(
            git_host_of(&format!(
                "[container_git]\n{token}host = \"git.example.org\"\n"
            )),
            Some("git.example.org".into())
        );
        assert_eq!(git_host_of(&format!("[container_git]\n{token}")), None);
        let longest = "h".repeat(253);
        assert!(parse(&format!("[container_git]\nhost = \"{longest}\"\n")).is_ok());
        let bad = [
            "".to_owned(),
            "h".repeat(254),
            "https://github.com".to_owned(),
            "github.com:8443".to_owned(),
            "github.com/octo".to_owned(),
            "user@github.com".to_owned(),
            "git hub.com".to_owned(),
            "gïthub.com".to_owned(),
        ];
        for host in bad {
            let why = parse(&format!("[container_git]\nhost = \"{host}\"\n")).unwrap_err();
            assert_eq!(why.text(), CONTAINER_GIT_HOST, "{host}");
            assert_eq!(why.class(), "the container git host is not valid");
            assert!(!why.text().contains("example"), "{host}");
        }
        let not_text = parse("[container_git]\nhost = { env = \"H\" }\n").unwrap_err();
        assert_eq!(not_text.text(), CONTAINER_GIT_HOST);
        // `host` is no entry, as `user` is none.
        let entries = parse(&format!("[container_git]\n{token}host = \"github.com\"\n")).unwrap();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn an_edit_of_another_table_keeps_container_git_as_written() {
        let tmp = tempfile::tempdir().unwrap();
        let path = private_file(
            tmp.path(),
            "# push\n[container_git]\ntoken = { env = \"SA_PUSH_TOKEN\" }\nuser = \"octo-bot\"\n",
        );
        assert!(write_entry(
            &path,
            Edit::Set {
                table: AGENT_ENV,
                key: "SA_ONE",
                pointer: &Pointer::Env("SA_ONE_SOURCE".into()),
            }
        )
        .unwrap());
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(
                "# push\n[container_git]\ntoken = { env = \"SA_PUSH_TOKEN\" }\nuser = \"octo-bot\"\n"
            ),
            "{text}"
        );
        assert!(parse(&text).is_ok());
    }
}
