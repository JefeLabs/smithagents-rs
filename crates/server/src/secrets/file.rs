//! `<home>/secrets.toml`: read again when it changed, and edited one entry at
//! a time.
//!
//! One table per plugin id; each key one pointer: `{ env = "NAME" }`,
//! `{ command = ["program", "arg", ...] }` or
//! `{ provider = "<plugin id>", reference = "<text>" }`. A file that group or
//! others can write cannot be used, and neither can one with a mistake. The
//! file may hold a pasted token (a command's argument, or a value typed where
//! a pointer belongs), so a sentence about it names a table, a key or a line
//! and never quotes its text.

use std::collections::BTreeMap;
use std::fs::{File, Metadata};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use smithagents_core::secrets::{FileState, FileStatus};
use smithagents_plugin_protocol::PluginId;
use toml_edit::{DocumentMut, InlineTable, Item, RawString, Table, Value};

use super::pointer::{is_reference, is_variable_name, Pointer};
use crate::paths::write_private_file;

/// The first line of a file the daemon makes.
pub(crate) const HEADER: &str =
    "# Where SmithAgents finds secrets. Pointers only: never put a value here.";

const OTHERS_CAN_WRITE: &str = "it is writable by group or others";
const CANNOT_BE_READ: &str = "it cannot be read";

/// The most links a write follows to the file it replaces.
const MAX_LINKS: usize = 40;

/// The file's pointers by `(table, key)`.
pub(crate) type Entries = BTreeMap<(String, String), Pointer>;

/// What the last read found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileRead {
    /// There is no file: no entries.
    Missing,
    Read(Entries),
    /// The whole sentence: `secrets.toml cannot be used: REASON`.
    Unusable(String),
}

/// `secrets.toml` as it was last read.
#[derive(Debug)]
pub(crate) struct SecretsFile {
    path: PathBuf,
    /// The stamp of the last read; `None` before the first.
    stamp: Option<Stamp>,
    current: FileRead,
}

impl SecretsFile {
    /// Reads nothing: until the first [`SecretsFile::refresh`] the file is
    /// [`FileRead::Missing`].
    pub(crate) fn new(path: PathBuf) -> SecretsFile {
        SecretsFile {
            path,
            stamp: None,
            current: FileRead::Missing,
        }
    }

    /// Reads the file again when its stamp (modification time, size, Unix
    /// device, inode and permission bits; none when it is missing) differs
    /// from the last read. True when it read a changed file, false on the
    /// first read and when nothing changed.
    ///
    /// An edit in place within the clock's resolution that keeps the size is
    /// not seen; a file replaced by rename is, by its inode.
    pub(crate) fn refresh(&mut self) -> bool {
        let opened = Opened::open(&self.path);
        let stamp = opened.stamp();
        if self.stamp == Some(stamp) {
            return false;
        }
        let first = self.stamp.is_none();
        self.current = match opened
            .text()
            .and_then(|text| text.as_deref().map(parse).transpose())
        {
            Ok(None) => FileRead::Missing,
            Ok(Some(entries)) => FileRead::Read(entries),
            Err(reason) => FileRead::Unusable(unusable(&reason)),
        };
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
            FileRead::Unusable(sentence) => (FileState::Unusable, Some(sentence.clone())),
        };
        FileStatus { state, message }
    }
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
        match File::open(path) {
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

    /// The text, `None` when there is no file, or the REASON it cannot be used.
    fn text(self) -> Result<Option<String>, String> {
        let (mut file, meta) = match self {
            Opened::Missing => return Ok(None),
            Opened::Unopened => return Err(CANNOT_BE_READ.into()),
            Opened::File(file, meta) => (file, meta),
        };
        if !meta.is_file() {
            return Err(CANNOT_BE_READ.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o022 != 0 {
                return Err(OTHERS_CAN_WRITE.into());
            }
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|_| CANNOT_BE_READ.to_string())?;
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|e| not_toml(e.as_bytes(), Some(e.utf8_error().valid_up_to())))
    }
}

/// The file's sentence for `reason`.
fn unusable(reason: &str) -> String {
    format!("secrets.toml cannot be used: {reason}")
}

/// The entries, or the file's REASON (without "secrets.toml cannot be used: ").
pub(crate) fn parse(text: &str) -> Result<Entries, String> {
    document(text).map(|(_, entries)| entries)
}

/// The document, which keeps the file's layout for an edit, and its entries.
fn document(text: &str) -> Result<(DocumentMut, Entries), String> {
    // The parser's own message quotes what it did not expect: only the line
    // it points at is kept.
    let doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        not_toml(text.as_bytes(), e.span().map(|span| span.start))
    })?;
    let mut entries = Entries::new();
    for (table, item) in doc.iter() {
        if table.parse::<PluginId>().is_err() {
            return Err(format!("[{}] is not a plugin id", shown(table)));
        }
        let keys = item
            .as_table_like()
            .ok_or_else(|| format!("{} must be a table of secrets", shown(table)))?;
        for (key, value) in keys.iter() {
            let pointer = pointer(value).map_err(|mistake| mistake.reason(table, key))?;
            entries.insert((table.to_string(), key.to_string()), pointer);
        }
    }
    Ok((doc, entries))
}

/// What is wrong with one entry.
enum Mistake {
    Shape,
    VariableName,
    Reference,
    Provider,
}

impl Mistake {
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

/// `it is not valid TOML`, with the line `at` (a byte offset) is on.
fn not_toml(text: &[u8], at: Option<usize>) -> String {
    match at {
        Some(at) => {
            // As the parser counts it: an error at the very end is on the last line.
            let at = at.min(text.len().saturating_sub(1));
            let line = text[..at].iter().filter(|&&b| b == b'\n').count() + 1;
            format!("it is not valid TOML (line {line})")
        }
        None => "it is not valid TOML".to_string(),
    }
}

/// A table's or a key's name as a sentence shows it: control characters
/// escaped, so a name cannot break a line of the log.
fn shown(name: &str) -> String {
    let mut shown = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_control() {
            shown.extend(c.escape_default());
        } else {
            shown.push(c);
        }
    }
    shown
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
    /// The file cannot be used: its whole sentence.
    Unusable(String),
    Io(io::Error),
}

/// Reads the file again (refusing one that cannot be used, with its sentence),
/// applies `edit`, and replaces the file atomically with mode 0600 through any
/// link. False when there was nothing to change (removing what is not there).
///
/// Everything outside the edited entry is kept as it was written: comments,
/// blank lines, the order of keys and every other entry. A changed entry
/// keeps its place and its comments; a new table goes at the end, after the
/// comments that end the file; the comments above a removed table stay. A
/// file that did not exist starts with [`HEADER`] and a blank line.
pub(crate) fn write_entry(path: &Path, edit: Edit<'_>) -> Result<bool, WriteError> {
    let refused = |reason: String| WriteError::Unusable(unusable(&reason));
    let mut doc = match Opened::open(path).text().map_err(refused)? {
        Some(text) => document(&text).map_err(refused)?.0,
        None if matches!(edit, Edit::Remove { .. }) => return Ok(false),
        None => {
            let mut doc = DocumentMut::new();
            doc.set_trailing(format!("{HEADER}\n\n"));
            doc
        }
    };
    match edit {
        Edit::Set {
            table,
            key,
            pointer,
        } => set(&mut doc, table, key, pointer),
        Edit::Remove { table, key } => {
            if !remove(&mut doc, table, key) {
                return Ok(false);
            }
        }
    }
    let text = doc.to_string();
    // The daemon never writes a file it could not use (a table that is no
    // plugin id, a pointer against the rules): its callers check first.
    if parse(&text).is_err() {
        return Err(WriteError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the edit would leave secrets.toml unusable",
        )));
    }
    let target = link_target(path).map_err(WriteError::Io)?;
    write_private_file(&target, text.as_bytes()).map_err(WriteError::Io)?;
    Ok(true)
}

/// Points `table.key` at `pointer`.
fn set(doc: &mut DocumentMut, table: &str, key: &str, pointer: &Pointer) {
    let mut value = inline(pointer);
    if let Some(keys) = doc.get_mut(table).and_then(Item::as_table_like_mut) {
        match keys.get_mut(key) {
            Some(old) => {
                // In place: the key keeps its place and the comment above
                // it, the value the comment after it.
                if let Some(decor) = old.as_value().map(|old| old.decor().clone()) {
                    *value.decor_mut() = decor;
                }
                *old = Item::Value(value);
            }
            None => {
                keys.insert(key, Item::Value(value));
            }
        }
        return;
    }
    let mut keys = Table::new();
    keys.insert(key, Item::Value(value));
    // The comments that end the file stay above the new table.
    let trailing = doc.trailing().as_str().unwrap_or_default();
    if !trailing.trim().is_empty() {
        let mut prefix = trailing.to_string();
        if !prefix.ends_with('\n') {
            prefix.push('\n');
        }
        if !prefix.ends_with("\n\n") {
            prefix.push('\n');
        }
        keys.decor_mut().set_prefix(prefix);
        doc.set_trailing("");
    }
    doc.insert(table, Item::Table(keys));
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
    let Some(keys) = doc.get_mut(table).and_then(Item::as_table_like_mut) else {
        return false;
    };
    let Some(removed) = keys.remove(key) else {
        return false;
    };
    let emptied = keys.is_empty();
    keep_comments(doc, &removed);
    if emptied {
        if let Some(removed) = doc.remove(table) {
            keep_comments(doc, &removed);
        }
    }
    true
}

/// Keeps the comments above a removed table's header: they go above the
/// header that now follows, or to the end of the file.
fn keep_comments(doc: &mut DocumentMut, removed: &Item) {
    let Some(table) = removed
        .as_table()
        .filter(|table| !table.is_dotted() && !table.is_implicit())
    else {
        return;
    };
    let (Some(position), Some(prefix)) = (
        table.position(),
        table.decor().prefix().and_then(RawString::as_str),
    ) else {
        return;
    };
    if !prefix.contains('#') {
        return;
    }
    let next =
        next_position(doc.as_table(), position).and_then(|next| table_at(doc.as_table_mut(), next));
    match next {
        Some(next) => {
            let own = next
                .decor()
                .prefix()
                .and_then(RawString::as_str)
                .unwrap_or_default();
            // Its blank lines give way; its own comments stay, below.
            let merged = if own.contains('#') {
                format!("{prefix}{own}")
            } else {
                prefix.to_string()
            };
            next.decor_mut().set_prefix(merged);
        }
        None => {
            let trailing = doc.trailing().as_str().unwrap_or_default();
            let trailing = format!("{prefix}{trailing}");
            doc.set_trailing(trailing);
        }
    }
}

/// The position of the first header after `after` among `table`'s tables, at
/// any depth.
fn next_position(table: &Table, after: isize) -> Option<isize> {
    table
        .iter()
        .filter_map(|(_, item)| item.as_table())
        .flat_map(|sub| {
            let own = sub
                .position()
                .filter(|&at| at > after && !sub.is_dotted() && !sub.is_implicit());
            own.into_iter().chain(next_position(sub, after))
        })
        .min()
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
                "[agent_env]\nGH_TOKEN = { env = \"X\" }\n",
                "[agent_env] is not a plugin id",
            ),
            (
                "[\"a\\nb\"]\ntoken = { env = \"X\" }\n",
                "[a\\nb] is not a plugin id",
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
                "[lit-plug]\ntoken = { provider = \"fake-vault\", reference = \"-literal-5ecret\" }\n",
                "lit-plug.token: a reference is 1 to 1024 characters, holds no control character and does not begin with -",
            ),
            (
                "[lit-plug]\ntoken = { provider = \"Literal-5ecret\", reference = \"a\" }\n",
                "lit-plug.token: a provider is named by its plugin id",
            ),
        ] {
            let err = parse(text).unwrap_err();
            assert_eq!(err, reason, "{text:?}");
            assert!(
                !err.contains("literal-5ecret") && !err.contains("Literal-5ecret"),
                "{err}"
            );
        }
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
            &FileRead::Unusable(
                "secrets.toml cannot be used: it is not valid TOML (line 2)".into()
            )
        );

        // Something that is not a file cannot be read.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let mut file = SecretsFile::new(path.clone());
        file.refresh();
        assert_eq!(
            file.current(),
            &FileRead::Unusable("secrets.toml cannot be used: it cannot be read".into())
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
        assert_eq!(file.current(), &FileRead::Unusable(GROUP_OR_OTHERS.into()));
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
            "# mine\n[github]   # the CLI\ntoken = { command = [\"gh\", \"auth\", \"token\"] }\n"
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
    fn a_removed_table_leaves_the_comments_above_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.toml");
        write_private(
            &path,
            "# first\n[a-plug]\nkey = { env = \"A\" }\n\n# about b\n[b-plug]\nkey = { env = \"B\" }\n\n[c-plug]\nkey = { env = \"C\" }\n",
        );
        let remove = |table| Edit::Remove { table, key: "key" };
        assert!(write_entry(&path, remove("b-plug")).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# first\n[a-plug]\nkey = { env = \"A\" }\n\n# about b\n[c-plug]\nkey = { env = \"C\" }\n"
        );
        assert!(write_entry(&path, remove("c-plug")).unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# first\n[a-plug]\nkey = { env = \"A\" }\n\n# about b\n"
        );
        assert!(write_entry(&path, remove("a-plug")).unwrap());
        assert_eq!(fs::read_to_string(&path).unwrap(), "# first\n\n# about b\n");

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

        // A temporary file a crash left, of any mode, is not reused.
        write_private(&path, text);
        let tmp = home.join("secrets.toml.tmp");
        fs::write(&tmp, "left by a crash").unwrap();
        chmod(&tmp, 0o666);
        assert!(write_entry(&path, set).unwrap());
        assert_eq!(names(&home), ["secrets.toml"]);
        assert_eq!(mode(&path), 0o600);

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
}
