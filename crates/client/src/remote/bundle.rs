//! The daemon's bundle: what the app copies to another machine to install
//! its daemon there.
//!
//! A bundle is a folder on this computer holding a `smithagentsd` and its
//! `plugins/` for one kind of machine; [`BundleRoots::find`] says which
//! folder. [`Bundle::read`] lists it and refuses anything that is not plainly
//! a file or a folder with a name of plain text. [`write_tar`] writes it as a
//! ustar stream that says nothing of this computer or its owner: owner and
//! group 0, no user or group name, times 0, device numbers 0, modes by one
//! rule, relative names only. [`tar_len`] is that stream's length.
//!
//! The other machine's `uname` names the kind of machine, so its words name a
//! folder here only when they are plain ([`BundleRoots::find`]).
//!
//! Only the format's limits apply. A file of 8 GiB or more is refused
//! ([`BundleError::TooLarge`]): ustar's size field holds eleven octal
//! digits. A whole bundle has no limit of its own (the free space on the
//! other machine is checked before a copy). The depth is bounded by the name
//! ustar can hold: a folder whose own name is already too long
//! ([`BundleError::TooLong`]) is not walked into, so no folder walked is
//! more than 124 below `plugins/` (each takes two bytes at least).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use smithagents_core::text;

/// The daemon's file in a bundle.
const DAEMON: &str = daemon_name!();
/// The folder of its built-in plugins in a bundle.
const PLUGINS: &str = plugins_name!();

/// The longest word of a kind of machine (an `os` or an `arch`).
const KIND_WORD_MAX: usize = 32;

/// The most characters of a name that is not plain text an error carries,
/// as shown text.
const SHOWN_NAME_MAX: usize = 128;

/// The largest file ustar's size field holds: eleven octal digits. The `tar`
/// crate writes GNU's binary number above it, which is not ustar.
const MAX_FILE_SIZE: u64 = 0o77_777_777_777;

/// A tar block: a header, and the unit data is padded to.
const BLOCK: u64 = 512;
/// The two zero blocks that end a tar stream.
const END: [u8; 1024] = [0; 1024];

/// The mode of `smithagentsd` and of every folder, as sent.
const OWNER_ALL: u32 = 0o700;
/// The mode of a file under `plugins/` with no execute bit, as sent.
const OWNER_READ_WRITE: u32 = 0o600;

/// The app's own daemon: this machine's kind and the folder its smithagentsd is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnDaemon {
    pub os: String,
    pub arch: String,
    pub folder: PathBuf,
}

/// Where bundles are looked for, in order: the app's own daemon, for a
/// machine of this one's kind, then `<daemons_dir>/<os>-<arch>/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRoots {
    pub own: Option<OwnDaemon>,
    pub daemons_dir: PathBuf,
}

impl BundleRoots {
    /// own: std::env::consts::{OS, ARCH} and `daemon_bin`'s folder; daemons_dir: the
    /// non-empty `daemons_dir_env` (SMITHAGENTS_DAEMONS_DIR, read by the caller), else <app home>/daemons.
    pub fn for_app(app_home: &Path, daemon_bin: &Path, daemons_dir_env: Option<OsString>) -> Self {
        let own = daemon_bin
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
            .map(|folder| OwnDaemon {
                os: std::env::consts::OS.to_owned(),
                arch: std::env::consts::ARCH.to_owned(),
                folder: folder.to_path_buf(),
            });
        let daemons_dir = match daemons_dir_env {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => app_home.join("daemons"),
        };
        Self { own, daemons_dir }
    }

    /// The own folder when os-arch is this machine's and it holds a smithagentsd, else
    /// <daemons_dir>/<os>-<arch>/ when it holds one, else NoBundle naming that folder. An os or
    /// an arch that is not 1 to 32 of a-z 0-9 _ names no folder: NoBundle { folder: None }.
    ///
    /// A folder holds a smithagentsd when anything of that name is there:
    /// what it is, [`Bundle::read`] says (a link there is refused, not
    /// passed over).
    pub fn find(&self, os: &str, arch: &str) -> Result<Bundle, BundleError> {
        if !plain_kind(os) || !plain_kind(arch) {
            return Err(BundleError::NoBundle { folder: None });
        }
        if let Some(own) = &self.own {
            if own.os == os && own.arch == arch && holds_daemon(&own.folder) {
                return Bundle::read(&own.folder);
            }
        }
        let folder = self.daemons_dir.join(format!("{os}-{arch}"));
        if holds_daemon(&folder) {
            return Bundle::read(&folder);
        }
        Err(BundleError::NoBundle {
            folder: Some(folder),
        })
    }
}

/// Whether `word` (an `os` or an `arch` the other machine printed) may name
/// a folder: 1 to 32 of `a-z 0-9 _`, as Rust's names of them are.
fn plain_kind(word: &str) -> bool {
    (1..=KIND_WORD_MAX).contains(&word.len())
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Whether anything is named `smithagentsd` in `folder`. A folder that
/// cannot be looked in (not a missing one) counts, so that the read says why.
fn holds_daemon(folder: &Path) -> bool {
    match fs::symlink_metadata(folder.join(DAEMON)) {
        Ok(_) => true,
        Err(e) => !matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        ),
    }
}

/// A file or a folder of a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleFile {
    /// Relative to the bundle's folder: `smithagentsd`, `plugins`, `plugins/...`.
    pub path: PathBuf,
    pub dir: bool,
    /// The file's length; 0 for a folder.
    pub size: u64,
    /// As sent: 0700 for smithagentsd and every folder; a file under
    /// `plugins/` 0700 when it has an execute bit in the bundle, else 0600.
    pub mode: u32,
}

/// What [`Bundle::read`] found in a bundle's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub folder: PathBuf,
    /// smithagentsd, then `plugins/` walked in name order, each folder before
    /// what it holds.
    pub files: Vec<BundleFile>,
    /// The files' total length.
    pub size: u64,
}

impl Bundle {
    /// The bundle in `folder`: its smithagentsd and its plugins/, read with symlink_metadata.
    ///
    /// Nothing else in `folder` is taken (the app's own folder holds the app
    /// too). A bundle without `plugins/` is its smithagentsd alone. A link, a
    /// pipe, a socket or a device is [`BundleError::NotAFile`]; a name that
    /// is not plain text is [`BundleError::BadName`], one that ustar cannot
    /// hold [`BundleError::TooLong`], and a folder of either is not walked
    /// into; a file of 8 GiB or more is [`BundleError::TooLarge`]. `folder`
    /// itself is the owner's to name, and may be reached through a link.
    ///
    /// It walks by path, one look at each: a folder swapped for a link
    /// after it was looked at is listed through that link. Only
    /// [`write_tar`] is safe against such a change: it opens each part
    /// from the folder before it without following a link, so what it
    /// sends never comes from outside the bundle's folder.
    pub fn read(folder: &Path) -> Result<Bundle, BundleError> {
        let mut reader = Reader {
            folder,
            files: Vec::new(),
        };
        let daemon = Path::new(DAEMON);
        let meta = reader.look(daemon)?;
        if !meta.file_type().is_file() {
            return Err(reader.not_a_file(daemon));
        }
        reader.take(daemon, &meta, OWNER_ALL)?;
        let plugins = Path::new(PLUGINS);
        match fs::symlink_metadata(folder.join(plugins)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(reader.io(plugins, e)),
            Ok(meta) if meta.file_type().is_dir() => {
                reader.take(plugins, &meta, OWNER_ALL)?;
                reader.walk(plugins)?;
            }
            Ok(_) => return Err(reader.not_a_file(plugins)),
        }
        let files = reader.files;
        let size = files.iter().filter(|f| !f.dir).map(|f| f.size).sum();
        Ok(Bundle {
            folder: folder.to_path_buf(),
            files,
            size,
        })
    }
}

/// Why a bundle could not be found or read. The `Display` of each names no
/// path (the app's sentence names the folder; a log line never holds a path
/// of the owner's home).
///
/// No variant carries a name that is not plain text as it is on disk. Only
/// [`BundleError::BadName`] can meet such a name, and its `file` holds it as
/// shown text only: converted lossily, cleaned by [`text::line`], at most
/// 128 characters. Every other variant's `file` is always the real path,
/// relative to the bundle's folder: names are checked before anything else
/// is done with them.
#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    /// No smithagentsd for that kind of machine; where it would go, when its names can name a folder.
    #[error("there is no daemon for that kind of machine")]
    NoBundle { folder: Option<PathBuf> },
    /// In the bundle `folder`, `file` (relative to it) is a symbolic link, or neither a regular
    /// file nor a folder.
    #[error("a file of the bundle is a symbolic link or a special file")]
    NotAFile { folder: PathBuf, file: PathBuf },
    /// In the bundle `folder`, `file` has a name ustar cannot hold.
    #[error("a file of the bundle has a name too long to copy")]
    TooLong { folder: PathBuf, file: PathBuf },
    /// In the bundle `folder`, `file` could not be read.
    #[error("a file of the bundle could not be read: {source}")]
    Io {
        folder: PathBuf,
        file: PathBuf,
        source: io::Error,
    },
    /// In the bundle `folder`, `file` has a name that is not plain text: not
    /// UTF-8, or with a hidden character ([`text::hidden`]: a control
    /// character, a line break, a reordering mark). `file` holds that name
    /// as shown text only, never as it is on disk.
    #[error("a file of the bundle has a name that is not plain text")]
    BadName { folder: PathBuf, file: PathBuf },
    /// In the bundle `folder`, `file` is 8 GiB or more, which ustar's size
    /// field cannot hold.
    #[error("a file of the bundle is too large to copy")]
    TooLarge { folder: PathBuf, file: PathBuf },
}

/// The walk of one bundle's folder.
struct Reader<'a> {
    folder: &'a Path,
    files: Vec<BundleFile>,
}

impl Reader<'_> {
    /// The metadata of `path`, relative to the bundle, without following a link.
    fn look(&self, path: &Path) -> Result<fs::Metadata, BundleError> {
        fs::symlink_metadata(self.folder.join(path)).map_err(|e| self.io(path, e))
    }

    /// Lists the folder `dir` (relative to the bundle) in name order, each
    /// folder before what it holds.
    fn walk(&mut self, dir: &Path) -> Result<(), BundleError> {
        let listing = fs::read_dir(self.folder.join(dir)).map_err(|e| self.io(dir, e))?;
        let mut names = Vec::new();
        for entry in listing {
            names.push(entry.map_err(|e| self.io(dir, e))?.file_name());
        }
        names.sort();
        for name in names {
            let path = dir.join(&name);
            if !plain_name(&name) {
                return Err(self.bad_name(&path));
            }
            let meta = self.look(&path)?;
            self.entry(&path, &meta)?;
        }
        Ok(())
    }

    /// Takes `path` by what `meta` says it is, walking a folder.
    fn entry(&mut self, path: &Path, meta: &fs::Metadata) -> Result<(), BundleError> {
        let kind = meta.file_type();
        if kind.is_dir() {
            self.take(path, meta, OWNER_ALL)?;
            self.walk(path)
        } else if kind.is_file() {
            let mode = if executable(meta) {
                OWNER_ALL
            } else {
                OWNER_READ_WRITE
            };
            self.take(path, meta, mode)
        } else {
            Err(self.not_a_file(path))
        }
    }

    /// Adds `path` (a regular file or a folder) with `mode` as sent, if
    /// ustar can hold its name and its size.
    fn take(&mut self, path: &Path, meta: &fs::Metadata, mode: u32) -> Result<(), BundleError> {
        let dir = meta.file_type().is_dir();
        if tar_name(path, dir).is_none_or(|name| !fits(&name)) {
            return Err(self.too_long(path));
        }
        let size = if dir { 0 } else { meta.len() };
        if size > MAX_FILE_SIZE {
            return Err(self.too_large(path));
        }
        self.files.push(BundleFile {
            path: path.to_path_buf(),
            dir,
            size,
            mode,
        });
        Ok(())
    }

    fn not_a_file(&self, file: &Path) -> BundleError {
        BundleError::NotAFile {
            folder: self.folder.to_path_buf(),
            file: carried(file),
        }
    }

    fn too_long(&self, file: &Path) -> BundleError {
        BundleError::TooLong {
            folder: self.folder.to_path_buf(),
            file: carried(file),
        }
    }

    fn io(&self, file: &Path, source: io::Error) -> BundleError {
        BundleError::Io {
            folder: self.folder.to_path_buf(),
            file: carried(file),
            source,
        }
    }

    fn bad_name(&self, file: &Path) -> BundleError {
        BundleError::BadName {
            folder: self.folder.to_path_buf(),
            file: carried(file),
        }
    }

    fn too_large(&self, file: &Path) -> BundleError {
        BundleError::TooLarge {
            folder: self.folder.to_path_buf(),
            file: carried(file),
        }
    }
}

/// `file` (relative to the bundle) as an error carries it: as it is when
/// each part is a plain name, else as shown text only, converted lossily,
/// cleaned and bounded by [`text::line`]. Names are checked before anything
/// else is done with them, so only [`BundleError::BadName`] meets one that
/// is not plain.
fn carried(file: &Path) -> PathBuf {
    if file
        .components()
        .all(|part| matches!(part, Component::Normal(name) if plain_name(name)))
    {
        file.to_path_buf()
    } else {
        PathBuf::from(text::line(&file.to_string_lossy(), SHOWN_NAME_MAX))
    }
}

/// Whether a name of a file or a folder is plain text: UTF-8, with no
/// hidden character ([`text::hidden`]: no control character, line break,
/// or character that draws nothing or reorders the text).
fn plain_name(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| !name.is_empty() && !name.chars().any(text::hidden))
}

/// The name of `path` in the tar stream: its parts joined with `/`, a
/// folder's ending in `/`. None unless every part is a plain name: no root,
/// no `.` or `..`, nothing empty.
fn tar_name(path: &Path, dir: bool) -> Option<String> {
    let mut name = String::new();
    for part in path.components() {
        let Component::Normal(part) = part else {
            return None;
        };
        if !plain_name(part) {
            return None;
        }
        if !name.is_empty() {
            name.push('/');
        }
        name.push_str(part.to_str()?);
    }
    if name.is_empty() {
        return None;
    }
    if dir {
        name.push('/');
    }
    Some(name)
}

/// Whether ustar can hold `name`: in its 100-byte name, or split at a `/`
/// into its 155-byte prefix and the name (the `tar` crate's own rule).
fn fits(name: &str) -> bool {
    tar::Header::new_ustar().set_path(name).is_ok()
}

#[cfg(unix)]
fn executable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

/// Without execute bits, no file under `plugins/` is a program.
#[cfg(not(unix))]
fn executable(_meta: &fs::Metadata) -> bool {
    false
}

/// The bundle's tar stream (ustar): smithagentsd 0700; a file under plugins/ 0700 when it has
/// an execute bit in the bundle, else 0600; folders 0700; owner and group 0, times 0, no names
/// but the bundle's own; written as it goes.
///
/// Every name is checked before a byte is written: a part that is not a
/// plain name (a root, `.`, `..`), or an entry that does not come after its
/// folder, refuses the whole bundle. Then each part is opened from the
/// folder before it without following a link, so nothing outside the
/// bundle's folder is opened whatever changes on disk; a file that is no
/// longer a regular file of the length read ends the stream with an error
/// before its header, and one that shrinks while it is sent ends it there.
/// The stream ends with its two end blocks only when all of it was written.
/// That does not make a stream cut short fail to unpack: one cut inside an
/// entry does (`tar` meets the end of that entry's data), but one cut
/// exactly at an entry's end unpacks with exit 0 under GNU tar, busybox tar
/// and bsdtar alike, which is why the copy is told how many entries to
/// expect. A mode is sent with its owner's bits only.
///
/// That promise holds on Unix, where each part is opened by its folder's
/// descriptor. Elsewhere a part is looked at, then opened by its path, so
/// a link put in its place between the two would be followed.
pub fn write_tar(bundle: &Bundle, mut out: impl Write) -> io::Result<()> {
    let names = checked_names(bundle)?;
    // The folders open now, from the bundle's own down to the last one
    // written: an entry's folder is among them, so it is opened from that.
    let root = open_bundle(&bundle.folder)
        .map_err(|e| io::Error::new(e.kind(), format!("the bundle's folder: {e}")))?;
    let mut open: Vec<(&Path, Folder)> = vec![(Path::new(""), root)];
    for (file, name) in bundle.files.iter().zip(&names) {
        let parent = file.path.parent().unwrap_or(Path::new(""));
        while open.last().is_some_and(|(path, _)| *path != parent) {
            open.pop();
        }
        let Some((_, folder)) = open.last() else {
            return Err(out_of_order(&file.path));
        };
        let part = file.path.file_name().unwrap_or_default();
        let header = header(file, name)?;
        if file.dir {
            let opened = open_folder(folder, part).map_err(|e| unreadable(&file.path, e))?;
            out.write_all(header.as_bytes())?;
            open.push((&file.path, opened));
        } else {
            let opened = open_file(folder, part).map_err(|e| unreadable(&file.path, e))?;
            let meta = opened.metadata().map_err(|e| unreadable(&file.path, e))?;
            if !meta.is_file() || meta.len() != file.size {
                return Err(changed(&file.path));
            }
            out.write_all(header.as_bytes())?;
            let sent = io::copy(&mut opened.take(file.size), &mut out)?;
            if sent != file.size {
                return Err(changed(&file.path));
            }
            out.write_all(&END[..padding(file.size) as usize])?;
        }
    }
    out.write_all(&END)
}

/// Each entry's name in the stream, if every one is plain and comes after
/// its folder.
fn checked_names(bundle: &Bundle) -> io::Result<Vec<String>> {
    let mut open: Vec<&Path> = vec![Path::new("")];
    let mut names = Vec::with_capacity(bundle.files.len());
    for file in &bundle.files {
        let name = tar_name(&file.path, file.dir).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "a file of the bundle has a name that cannot be copied",
            )
        })?;
        if !fits(&name) || (!file.dir && file.size > MAX_FILE_SIZE) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{name}: a tar header cannot hold it"),
            ));
        }
        let parent = file.path.parent().unwrap_or(Path::new(""));
        while open.last().is_some_and(|path| *path != parent) {
            open.pop();
        }
        if open.is_empty() {
            return Err(out_of_order(&file.path));
        }
        if file.dir {
            open.push(&file.path);
        }
        names.push(name);
    }
    Ok(names)
}

/// The ustar header of `file`, named `name`: nothing in it but the name, the
/// kind, the mode's owner bits and the size; every number else 0, the user
/// and group names empty.
fn header(file: &BundleFile, name: &str) -> io::Result<tar::Header> {
    let mut header = tar::Header::new_ustar();
    header.set_path(name)?;
    header.set_entry_type(if file.dir {
        tar::EntryType::Directory
    } else {
        tar::EntryType::Regular
    });
    header.set_mode(file.mode & OWNER_ALL);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mtime(0);
    header.set_size(if file.dir { 0 } else { file.size });
    header.set_device_major(0)?;
    header.set_device_minor(0)?;
    header.set_cksum();
    Ok(header)
}

/// The exact length of `write_tar`'s stream, headers, padding and end blocks included,
/// computed from the bundle's files without reading them: what a copy's progress counts to.
pub fn tar_len(bundle: &Bundle) -> u64 {
    bundle
        .files
        .iter()
        .map(|f| {
            if f.dir {
                BLOCK
            } else {
                BLOCK.saturating_add(f.size.saturating_add(padding(f.size)))
            }
        })
        .fold(END.len() as u64, u64::saturating_add)
}

/// The zero bytes after `size` bytes of data, to a whole block.
fn padding(size: u64) -> u64 {
    (BLOCK - size % BLOCK) % BLOCK
}

/// "48 MB": decimal megabytes, rounded, at least 1.
pub fn megabytes(bytes: u64) -> u64 {
    let whole = bytes / 1_000_000 + u64::from(bytes % 1_000_000 >= 500_000);
    whole.max(1)
}

fn changed(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{}: changed after the bundle was read",
            path.to_string_lossy()
        ),
    )
}

fn out_of_order(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{}: not after its folder", path.to_string_lossy()),
    )
}

/// `e`, saying which file of the bundle it is about (relative to it).
fn unreadable(path: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.to_string_lossy()))
}

/// An open folder of the bundle, which the next part is opened from.
#[cfg(unix)]
type Folder = fs::File;
/// Where a part cannot be opened from the folder before it, the folder's
/// path, each part looked at first.
#[cfg(not(unix))]
type Folder = PathBuf;

#[cfg(unix)]
fn open_bundle(folder: &Path) -> io::Result<Folder> {
    use rustix::fs::{open, Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    Ok(fs::File::from(open(folder, flags, Mode::empty())?))
}

/// The folder `name` in `folder`, not through a link.
#[cfg(unix)]
fn open_folder(folder: &Folder, name: &OsStr) -> io::Result<Folder> {
    use rustix::fs::{openat, Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    Ok(fs::File::from(openat(folder, name, flags, Mode::empty())?))
}

/// The file `name` in `folder`, not through a link, without waiting on a
/// pipe put in its place (its kind is checked once it is open) and without
/// a terminal put there becoming this process's own.
#[cfg(unix)]
fn open_file(folder: &Folder, name: &OsStr) -> io::Result<fs::File> {
    use rustix::fs::{openat, Mode, OFlags};
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    Ok(fs::File::from(openat(folder, name, flags, Mode::empty())?))
}

#[cfg(not(unix))]
fn open_bundle(folder: &Path) -> io::Result<Folder> {
    Ok(folder.to_path_buf())
}

#[cfg(not(unix))]
fn open_folder(folder: &Folder, name: &OsStr) -> io::Result<Folder> {
    let path = folder.join(name);
    if !fs::symlink_metadata(&path)?.file_type().is_dir() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a folder"));
    }
    Ok(path)
}

#[cfg(not(unix))]
fn open_file(folder: &Folder, name: &OsStr) -> io::Result<fs::File> {
    let path = folder.join(name);
    if !fs::symlink_metadata(&path)?.file_type().is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a file"));
    }
    fs::File::open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_is_not_plain() {
        use std::os::unix::ffi::OsStrExt;
        assert!(!plain_name(OsStr::from_bytes(b"\xff.so")));
        assert!(!plain_name(OsStr::from_bytes(b"lib\xc3.so")));
        assert!(tar_name(Path::new(OsStr::from_bytes(b"plugins/\xff")), false).is_none());
        assert!(plain_name(OsStr::new("lib.so")));
        assert!(plain_name(OsStr::new("ünïcode.toml")));
    }

    /// A name that is not UTF-8 is carried as shown text, never its bytes.
    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_plain_is_carried_as_shown_text() {
        use std::os::unix::ffi::OsStrExt;
        let reader = Reader {
            folder: Path::new("/path/to/bundle"),
            files: Vec::new(),
        };
        let raw = Path::new(OsStr::from_bytes(b"plugins/\xff\n\x1b[31m.so"));
        let BundleError::BadName { file, .. } = reader.bad_name(raw) else {
            unreachable!()
        };
        assert_eq!(file, Path::new("plugins/\u{fffd} [31m.so"));
        assert!(file.to_str().is_some());
        // A plain path is carried as it is.
        let BundleError::NotAFile { file, .. } = reader.not_a_file(Path::new("plugins/a b")) else {
            unreachable!()
        };
        assert_eq!(file, Path::new("plugins/a b"));
    }

    /// A name with a line break, a direction character (U+202E) and a byte
    /// that is not UTF-8: the error's `Debug` and `Display` hold none of
    /// them, nor an escape that would spell one out.
    #[cfg(unix)]
    #[test]
    fn a_bad_names_error_shows_none_of_its_raw_characters() {
        use std::os::unix::ffi::OsStrExt;
        let reader = Reader {
            folder: Path::new("/path/to/bundle"),
            files: Vec::new(),
        };
        let raw = Path::new(OsStr::from_bytes(b"plugins/a\n\xe2\x80\xae\xff.so"));
        let err = reader.bad_name(raw);
        let debug = format!("{err:?}");
        let display = err.to_string();
        for text in [&debug, &display] {
            for raw in ["\n", "\u{202e}", "\\n", "\\u{202e}", "\\xFF", "\\xff"] {
                assert!(!text.contains(raw), "{raw:?} in {text:?}");
            }
        }
        assert!(debug.contains("plugins/a \u{fffd}.so"), "{debug}");
    }

    #[test]
    fn hidden_characters_are_not_plain() {
        for name in [
            "a\nb",
            "a\rb",
            "a\tb",
            "\u{1b}[31m",
            "a\u{7f}",
            "a\u{85}b",
            "\u{202e}x",
            "a\u{200b}",
        ] {
            assert!(!plain_name(OsStr::new(name)), "{name:?}");
        }
        assert!(!plain_name(OsStr::new("")));
    }

    /// A device cannot be made without root; its metadata is read from one
    /// the system has, and refused as a pipe or a socket is.
    #[cfg(unix)]
    #[test]
    fn a_device_is_not_a_file() {
        let device = fs::symlink_metadata("/dev/null").unwrap();
        let mut reader = Reader {
            folder: Path::new("/path/to/bundle"),
            files: Vec::new(),
        };
        let err = reader
            .entry(Path::new("plugins/null"), &device)
            .unwrap_err();
        assert!(
            matches!(&err, BundleError::NotAFile { file, .. } if file == Path::new("plugins/null")),
            "{err:?}"
        );
        assert!(reader.files.is_empty());
    }

    #[test]
    fn ustar_holds_a_name_of_255_bytes_split_at_a_slash() {
        // A prefix of 155 bytes, a slash, a name of 100.
        let prefix = format!("plugins/{}", "p".repeat(147));
        assert!(fits(&format!("{prefix}/{}", "n".repeat(100))));
        assert!(!fits(&format!("{prefix}/{}", "n".repeat(101))));
        assert!(!fits(&format!("{prefix}p/{}", "n".repeat(100))));
        assert!(fits(&"n".repeat(100)));
        assert!(!fits(&"n".repeat(101)));
    }
}
